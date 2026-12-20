"""Optional Python MCP SDK interoperability check (mcp 1.x and jsonschema 4)."""

from __future__ import annotations

import argparse
import asyncio
import base64
import json
import os
import re
import time
import uuid
from pathlib import Path

from client import REPO, checksums, editor, sandbox
from jsonschema import Draft202012Validator
from mcp import ClientSession, StdioServerParameters
from mcp.client.stdio import stdio_client
from mcp.shared.exceptions import McpError


async def verify(args):
    root = args.out.resolve()
    project, env = sandbox(root)
    suffix = ".exe" if os.name == "nt" else ""
    binaries = args.bin.resolve()
    server = StdioServerParameters(
        command=str(binaries / ("astrae-mcp" + suffix)),
        args=["--editor-project", str(project)],
        env=env,
    )
    with editor(binaries / ("astrae-editor" + suffix), project, env) as fixture:
        async with stdio_client(server) as (read, write), ClientSession(read, write) as client:
            hello = await client.initialize()
            assert hello.serverInfo.name == "astrae-editor-mcp"
            await client.send_ping()
            tools = (await client.list_tools()).tools
            assert len(tools) == 34
            validators = {}
            for tool in tools:
                Draft202012Validator.check_schema(tool.inputSchema)
                validators[tool.name] = Draft202012Validator(tool.inputSchema)
                try:
                    await client.call_tool(tool.name, {"wrong_field": True})
                except McpError as e:
                    assert e.error.code == -32602, (tool.name, e.error)
                else:
                    raise AssertionError(f"{tool.name} accepted an unknown argument")
            print("Validated schemas and rejected invalid inputs for all 34 tools", flush=True)
            guide = (REPO / "docs/mcp.md").read_text(encoding="utf8")
            examples = re.findall(r"^```json\n(.*?)^```", guide, re.MULTILINE | re.DOTALL)
            assert len(examples) >= 10 and all(f"`{name}`" in guide for name in validators)
            for example in examples:
                call = json.loads(example)
                validators[call["name"]].validate(call["arguments"])
            print(f"Validated {len(examples)} examples from docs/mcp.md", flush=True)
            if args.calls:
                log = json.loads(args.calls.read_bytes())
                for entry in log:
                    validators[entry["tool"]].validate(entry["args"])
                assert {e["tool"] for e in log} == validators.keys()
                print(f"All {len(log)} recorded calls matched their published input schema", flush=True)
            sid = None

            async def invoke(name, **kwargs):
                deadline = time.monotonic() + 60
                if sid:
                    kwargs.update(session_id=sid)
                if "request_id" in validators[name].schema.get("required", []):
                    kwargs.update(request_id=uuid.uuid4().hex)
                while time.monotonic() < deadline:
                    validators[name].validate(kwargs)
                    reply = await client.call_tool(name, kwargs)
                    result = reply.structuredContent
                    assert result == json.loads(reply.content[-1].text)
                    assert not reply.isError, (name, result)
                    if result["status"] == "succeeded":
                        return result["data"], reply
                    assert result["status"] in ("running", "accepted")
                    name, kwargs = "job_status", {"session_id": sid, "request_id": result["request_id"]}
                    await asyncio.sleep(0.035)
                raise TimeoutError(name)

            deadline = time.monotonic() + 30
            while time.monotonic() < deadline:
                sessions, _ = await invoke("editor_sessions")
                sid = next(
                    (s["session_id"] for s in sessions["sessions"] if s["pid"] == fixture.pid), None
                )
                if sid:
                    break
                assert fixture.poll() is None
                await asyncio.sleep(0.2)
            assert sid
            state, _ = await invoke("editor_state")
            tab = state["tab"]
            original = checksums(project)
            edit, _ = await invoke(
                "scene_edit",
                tab_id=tab["tab_id"],
                expected_revision=tab["revision"],
                ops=[{"op": "add_node", "name": "Лампа над столом", "position": [0, 2, 0]}],
            )
            tree, _ = await invoke("scene_tree", tab_id=tab["tab_id"], node_id=edit["created_nodes"][0])
            assert tree["nodes"][0]["name"] == "Лампа над столом"
            live, _ = await invoke(
                "test_start", mode="live", tab_id=tab["tab_id"], expected_revision=edit["revision"]
            )
            shot, reply = await invoke("capture", test_id=live["test_id"], target="window")
            assert reply.content[0].mimeType == "image/png"
            assert base64.b64decode(reply.content[0].data) == Path(shot["path"]).read_bytes()
            assert shot["revision"] == edit["revision"]
            await invoke("test_end", test_id=live["test_id"])
            assert checksums(project) == original
            print(
                f"MCP SDK {hello.protocolVersion} initialization, Unicode, draft and PNG passed",
                flush=True,
            )


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("bin", type=Path)
    parser.add_argument("out", type=Path)
    parser.add_argument("--calls", type=Path, help="Also validate the calls.json from verify.py")
    asyncio.run(verify(parser.parse_args()))
