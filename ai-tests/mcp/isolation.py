"""Verify that a saved editor never imports music from outside its snapshot."""

from __future__ import annotations

import argparse
import json
import os
import shutil
import wave
from pathlib import Path

from client import Client, checksums, editor, sandbox
from visual import address, inspect, lower_fixture, run, snap, wait


def silence(folder: Path, name: str):
    folder.mkdir(parents=True, exist_ok=True)
    with wave.open(str(folder / f"{name}.wav"), "wb") as out:
        out.setparams((1, 2, 16000, 0, "NONE", ""))
        out.writeframes(bytes(32000))


def check(client, mode):
    tab = client.call("editor_state")["tab"]
    args = (
        {"mode": mode, **address(tab)}
        if mode == "live"
        else {"path": "scene.json", "width": 1600, "height": 980}
    )
    test = client.call("test_start", **args)["test_id"]
    try:
        run(client, test, wait(6), {"op": "click", "target": "footer.music"}, wait(26))
        _, elements = inspect(client, test)
        assert "music.panel" in elements, elements.keys()
        if "music.list" in elements and "music.song.0" not in elements:
            run(client, test, {"op": "click", "target": "music.list"})
        run(client, test, {"op": "wait_for", "target": "music.song.0"}, wait(8), snap("library"))
        _, elements = inspect(client, test)
        songs = sorted(k for k in elements if k.startswith("music.song."))
        expected = ["music.song.0", "music.song.1"] if mode == "live" else ["music.song.0"]
        assert songs == expected, (mode, songs)
        print(mode, songs)
        run(client, test, {"op": "click", "target": "footer.music"}, wait(24))
    finally:
        report = client.call("test_end", test_id=test)
        assert not report["interrupted"]
        if mode == "saved":
            assert report["copy_removed"] and not list(Path(report["directory"]).glob("copy-*"))


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("bin", type=Path)
    parser.add_argument("out", type=Path)
    args = parser.parse_args()
    root, bins = args.out.resolve(), args.bin.resolve()
    project, env = sandbox(root)
    suffix = ".exe" if os.name == "nt" else ""
    # Reproduce checkout discovery without touching the user's real library.
    checkout, shared = root / "checkout", root / "external"
    exe = checkout / "target" / "release" / ("astrae-editor" + suffix)
    exe.parent.mkdir(parents=True)
    shutil.copy2(bins / exe.name, exe)
    silence(project / "assets" / "music", "in_project")
    silence(checkout / "Music", "auto_discovered")
    silence(shared, "configured")
    env["ASTRAE_MUSIC_ROOT"] = str(shared)
    with editor(exe, project, env) as process:
        c = Client(bins / ("astrae-mcp" + suffix), project, env)
        try:
            c.wait_for_editor(process)
            lower_fixture(process.pid)
            before = [checksums(path) for path in (project, shared, checkout / "Music")]
            for mode in ("live", "saved"):
                check(c, mode)
                assert before == [checksums(path) for path in (project, shared, checkout / "Music")]
        finally:
            c.close()
            (root / "calls.json").write_text(
                json.dumps(c.log, indent=2, ensure_ascii=False), encoding="utf8"
            )
    print("Both library overrides isolated and all source files unchanged")


if __name__ == "__main__":
    main()
