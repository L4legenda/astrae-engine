"""A stdio client and disposable projects for black-box tests of Astrae Editor."""

from __future__ import annotations

import base64
import collections
import contextlib
import hashlib
import json
import os
import queue
import shutil
import subprocess
import sys
import threading
import time
import uuid
from pathlib import Path

REPO = Path(__file__).resolve().parents[2]
FLAGS = getattr(subprocess, "CREATE_NO_WINDOW", 0)


def sandbox(root: Path):
    root = root.resolve()
    if root == REPO or root.is_relative_to(REPO):
        raise ValueError("Use a new test directory outside the engine repository")
    root.mkdir(parents=True, exist_ok=False)
    project = root / "project"
    assets = project / "assets"
    assets.mkdir(parents=True)
    for source in (REPO / "assets").iterdir():
        if (
            source.is_file()
            and source.suffix in {".scene", ".glb", ".fbx"}
            and not source.name.startswith(".")
        ):
            shutil.copyfile(source, assets / source.name)
    env = os.environ.copy()
    env["ASTRAE_MUSIC_ROOT"] = str(project / "Music" / "RustStudio")
    for key in (
        "APPDATA",
        "LOCALAPPDATA",
        "TEMP",
        "TMP",
        "XDG_CONFIG_HOME",
        "XDG_RUNTIME_DIR",
        "ASTRAE_MCP_RUNS",
    ):
        folder = root / key
        folder.mkdir(mode=0o700)
        env[key] = str(folder)
    return project, env


def checksums(root: Path):
    return {
        path.relative_to(root).as_posix(): hashlib.sha256(path.read_bytes()).hexdigest()
        for path in root.rglob("*")
        if path.is_file()
    }


class Client:
    def __init__(self, exe: Path, project: Path | None, env: dict):
        args = [exe]
        if project:
            args += ["--editor-project", project]
        self.process = subprocess.Popen(
            args,
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=sys.stderr,
            env=env,
            creationflags=FLAGS,
        )
        self.response = queue.Queue()
        self.serial = 0
        self.session = None
        self.log = []
        self.images = []
        self.calls = collections.Counter()
        threading.Thread(target=self.reader, daemon=True).start()
        self.rpc(
            "initialize",
            {
                "protocolVersion": "2025-06-18",
                "clientInfo": {"name": "Astrae-Checks", "version": "1"},
                "capabilities": {},
            },
        )
        self.send({"jsonrpc": "2.0", "method": "notifications/initialized"})
        tools = self.rpc("tools/list", {})["tools"]
        assert len(tools) == (34 if project else 8)
        self.schemas = {tool["name"]: tool["inputSchema"] for tool in tools}
        assert len(tools) == len(self.schemas)

    def reader(self):
        for line in self.process.stdout:
            self.response.put(line)
        self.response.put(None)

    def send(self, payload):
        self.process.stdin.write((json.dumps(payload, ensure_ascii=False) + "\n").encode())
        self.process.stdin.flush()

    def rpc(self, method, params):
        self.serial += 1
        self.send({"jsonrpc": "2.0", "id": self.serial, "method": method, "params": params})
        line = self.response.get(timeout=20)
        if line is None:
            raise AssertionError(f"MCP stopped ({self.process.poll()})")
        response = json.loads(line)
        assert response.get("id") == self.serial and "result" in response, response
        return response["result"]

    def raw(self, name, /, **args):
        self.calls[name] += 1
        if "session_id" in self.schemas[name].get("properties", {}):
            args.setdefault("session_id", self.session)
        if "request_id" in self.schemas[name].get("required", []):
            args.setdefault("request_id", uuid.uuid4().hex)
        result = self.rpc("tools/call", {"name": name, "arguments": args})
        assert "structuredContent" in result, result
        payload = result["structuredContent"]
        assert json.loads(result["content"][-1]["text"]) == payload
        assert bool(result["isError"]) == (payload["status"] in ("failed", "partial", "cancelled"))
        for item in result["content"]:
            if item["type"] == "image":
                assert item["mimeType"] == "image/png"
                png = base64.b64decode(item["data"], validate=True)
                assert png.startswith(b"\x89PNG\r\n\x1a\n")
                self.images.append(png)
        if name != "job_status" or payload["status"] not in ("accepted", "running"):
            self.log.append({"tool": name, "args": args, "response": payload})
        return payload

    def finish(self, reply, timeout=60):
        deadline = time.monotonic() + timeout
        while reply["status"] in ("accepted", "running"):
            assert time.monotonic() < deadline, reply
            time.sleep(0.025)
            reply = self.raw("job_status", request_id=reply["request_id"])
        return reply

    def call(self, name, /, **args):
        reply = self.finish(self.raw(name, **args))
        assert reply["status"] == "succeeded", (name, args, reply)
        return reply["data"]

    def fails(self, name, /, code=None, **args):
        reply = self.finish(self.raw(name, **args))
        assert reply["status"] == "failed", (name, args, reply)
        if code is not None:
            assert reply["error"]["code"] == code, (name, reply)
        return reply

    def wait_for_editor(self, process):
        deadline = time.monotonic() + 40
        while time.monotonic() < deadline:
            sessions = self.call("editor_sessions")["sessions"]
            for session in sessions:
                if session["pid"] == process.pid:
                    self.session = session["session_id"]
                    return self.session
            assert process.poll() is None, f"editor exited ({process.returncode})"
            time.sleep(0.1)
        raise TimeoutError("No session registered for this project")

    def close(self):
        if not self.process.stdin.closed:
            self.process.stdin.close()
        try:
            self.process.wait(timeout=5)
        except subprocess.TimeoutExpired:
            self.process.kill()
            self.process.wait()


@contextlib.contextmanager
def editor(exe: Path, project: Path, env: dict, *flags, mcp=True, document="main.scene"):
    args = [exe, "--project", project]
    if document:
        args.extend(["--open", document])
    if mcp:
        args.append("--mcp")
    startup = None
    if os.name == "nt":
        # Keep the real surface visible without taking keyboard focus on launch.
        startup = subprocess.STARTUPINFO()
        startup.dwFlags |= subprocess.STARTF_USESHOWWINDOW
        startup.wShowWindow = 4  # SW_SHOWNOACTIVATE
    with (project.parent / "editor.log").open("ab") as log:
        p = subprocess.Popen(
            [*args, *flags],
            cwd=project,
            env=env,
            creationflags=FLAGS,
            startupinfo=startup,
            stdin=subprocess.DEVNULL,
            stdout=log,
            stderr=log,
        )
        try:
            yield p
        finally:
            # If an assertion interrupted a saved test, the client has just
            # disconnected. Give the supervisor time to stop its worker and
            # remove the copy before terminating this disposable window.
            runs = project.parent / "ASTRAE_MCP_RUNS"
            pending = {copy.parent for copy in runs.glob("*/copy-*")}
            pending.update(source.parent for source in runs.glob("*/source.json"))
            # A worker exchange can take up to 35 s under load. The final
            # report is published by the supervisor after closing the copy.
            deadline = time.monotonic() + 45
            while pending and p.poll() is None and time.monotonic() < deadline:
                pending = {run for run in pending if not (run / "report.json").is_file()}
                if pending:
                    time.sleep(0.05)
            # Only this disposable process, never another editor window.
            if p.poll() is None:
                p.terminate()
            # Windows may still be releasing the rendering device under load.
            p.wait(timeout=45)


@contextlib.contextmanager
def fixture(bin_dir: Path, root: Path, *flags, document="main.scene"):
    project, env = sandbox(root)
    suffix = ".exe" if os.name == "nt" else ""
    with editor(
        bin_dir / ("astrae-editor" + suffix), project, env, *flags, document=document
    ) as process:
        client = Client(bin_dir / ("astrae-mcp" + suffix), project, env)
        try:
            client.wait_for_editor(process)
            yield client, project, env
        finally:
            client.close()
            (root / "calls.json").write_text(
                json.dumps(client.log, indent=2, ensure_ascii=False), encoding="utf8"
            )
