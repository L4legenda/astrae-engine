"""Click through the project settings in disposable real editor windows."""

from __future__ import annotations

import json
import os
import shutil
import sys
from pathlib import Path

from client import Client, checksums, editor, sandbox
from visual import address, inspect, lower_fixture, run, snap, wait


def click(element):
    return {"op": "click", "target": element}


def select(option):
    return click("modal.settings." + option)


def key(value):
    return {"op": "key", "key": value}


def replace(field, value):
    return [
        select(field),
        key("Ctrl+A"),
        {"op": "text", "text": value},
    ]


def expand_music(c, t):
    run(c, t, click("footer.music"), wait(30))
    left, top, right, _ = inspect(c, t)[1]["music.panel"]["rect"]
    x = (left + right) / 2
    drag = {"op": "drag", "from": [x, top + 2], "to": [x, 28], "frames": 18}
    run(c, t, drag, wait(10))
    ui = inspect(c, t)[1]
    assert ui["project.settings"]["rect"][3] <= ui["music.panel"]["rect"][1] < top


def check(c, root, document, size, scale, label, full=False):
    info = c.call("test_start", path=document, width=size[0], height=size[1], scale=scale)
    t = info["test_id"]
    (manifest,) = Path(info["directory"]).glob("copy-*/project.astraengine")
    before = manifest.read_bytes()

    def steps(*actions):
        run(c, t, *actions)

    def capture(tag):
        # Refresh coordinates after layout changes and move the cursor out of the way.
        data = run(c, t, {"op": "hover", "target": [6, 8]}, wait(17), snap(tag))
        image = root / f"{label}-{tag}.png"
        shutil.copyfile(data["frames"][0]["path"], image)
        print(image)

    try:
        steps(wait(12))
        _, ui = inspect(c, t)
        _, top, right, bottom = ui["project.settings"]["rect"]
        assert right > size[0] / scale - 40 and top > 30 and bottom - top >= 28, ui["project.settings"]
        if full or label == "image":
            expand_music(c, t)
        capture("toolbar")
        steps(click("project.settings"), wait(12))
        capture("general")
        _, ui = inspect(c, t)
        assert "modal.settings.title" in ui and not ui["modal.settings.save"]["enabled"]
        assert ui["modal.settings"]["rect"][2] <= size[0] / scale
        steps(*replace("title", "   "), wait(3))
        assert not inspect(c, t)[1]["modal.settings.save"]["enabled"]
        steps(*replace("title", "Черновик"), wait(3))
        assert inspect(c, t)[1]["modal.settings.save"]["enabled"]
        steps(key("Escape"), wait(7))
        assert "modal.settings" not in inspect(c, t)[1]
        assert manifest.read_bytes() == before
        steps(click("project.settings"), wait(12))
        for page in ["startup", "window", "viewport"]:
            steps(select(page), wait(2))
            capture(page)
        if not full:
            steps(select("snap"), select("cancel"), wait(4))
            assert manifest.read_bytes() == before
            return
        steps(select("grid"), select("snap"), select("shading.3"), wait(5))
        steps(select("reset"), wait(3))
        assert not inspect(c, t)[1]["modal.settings.save"]["enabled"]
        steps(select("grid"), select("snap"), select("shading.3"), wait(3))
        steps(*replace("movement", "0,5"), key("Enter"), *replace("scale", "0.2"), key("Enter"))
        steps(select("window"), wait(3))
        steps(select("mode.2"), wait(4))
        assert not inspect(c, t)[1]["modal.settings.width"]["enabled"]
        steps(select("mode.0"), wait(2), *replace("width", "960"), key("Enter"), wait(2))
        steps(*replace("height", "540"), key("Enter"), select("vsync"), select("startup"), wait(4))
        steps(select("restore_tabs"), select("scene"), wait(4))
        capture("scenes")
        original = json.loads(before)
        index = next(i for i, scene in enumerate(original["scenes"]) if scene["file"] == "Welcome.scene")
        assert index != 0
        steps(select(f"scene.{index}"), wait(5), select("general"), wait(3))
        steps(*replace("title", "Звёздная гавань"))
        capture("edited")
        steps(select("save"), wait(6))
        assert "modal.settings" not in inspect(c, t)[1]
        saved = json.loads(manifest.read_bytes())
        assert saved["title"] == "Звёздная гавань"
        assert saved["scenes"][0] == original["scenes"][index]
        assert not saved["settings"]["restore_tabs"]
        assert not saved["settings"]["window"]["vsync"]
        assert saved["settings"]["window"]["width"] == 960
        assert saved["settings"]["window"]["height"] == 540
        v = saved["settings"]["viewport"]
        assert v["snap"] and not v["grid"] and v["shading"] == "lit"
        assert v["steps"]["movement"] == 0.5 and v["steps"]["scale"] == 0.2, v
        steps(click("project.settings"), wait(10))
        capture("saved")
        assert not inspect(c, t)[1]["modal.settings.save"]["enabled"]
        steps(select("close"), wait(4))
        assert "modal.settings" not in inspect(c, t)[1]
    finally:
        report = c.call("test_end", test_id=t)
        assert report["copy_removed"] and not manifest.exists()


def scene_search(c, root):
    for i in range(7):
        c.call("asset_create", kind="scene", path=f"Level-{i}.scene")
    info = c.call("test_start", path="Welcome.scene", width=1110, height=765, scale=1.5)
    t = info["test_id"]
    try:
        (manifest,) = Path(info["directory"]).glob("copy-*/project.astraengine")
        old = json.loads(manifest.read_bytes())
        index = next(i for i, scene in enumerate(old["scenes"]) if scene["file"] == "Level-6.scene")
        run(c, t, wait(8), click("project.settings"), wait(16), select("startup"), wait(6))
        assert "modal.settings.use_current" in inspect(c, t)[1]
        run(c, t, select("use_current"), wait(3))
        assert "modal.settings.use_current" not in inspect(c, t)[1]
        run(c, t, select("scene"), wait(12))
        ui = inspect(c, t)[1]
        assert "modal.settings.scene_search" in ui
        shot = run(c, t, *replace("scene_search", "level-6"), wait(12), snap("search"))
        shutil.copyfile(shot["frames"][0]["path"], root / "search.png")
        ui = inspect(c, t)[1]
        assert [k for k in ui if k.startswith("modal.settings.scene.")] == [f"modal.settings.scene.{index}"]
        run(c, t, select(f"scene.{index}"), wait(6), *replace("game", "bad game"), wait(4))
        assert not inspect(c, t)[1]["modal.settings.save"]["enabled"]
        run(c, t, *replace("game", "test-game"), wait(2), key("Ctrl+S"), wait(6))
        assert "modal.settings" not in inspect(c, t)[1]
        saved = json.loads(manifest.read_bytes())
        assert saved["scenes"][0] == old["scenes"][index] and saved["game"] == "test-game"
        print("Search and Ctrl+S OK")
    finally:
        assert c.call("test_end", test_id=t)["copy_removed"]


def live(c, project):
    tab = c.call("tab_open", path="Welcome.scene")
    before = checksums(project)
    t = c.call("test_start", mode="live", **address(tab))["test_id"]
    try:
        run(c, t, click("project.settings"), wait(14), *replace("title", "Title"), wait(3))
        c.fails(
            "ui_run",
            "explicit_command_required",
            test_id=t,
            frame_id=inspect(c, t)[0]["frame_id"],
            steps=[select("save")],
        )
        run(c, t, select("cancel"), wait(6))
        assert before == checksums(project)
        print("Live guard OK")
    finally:
        c.call("test_end", test_id=t)


def main(bins, root):
    project, env = sandbox(root)
    icon = Path(__file__).resolve().parents[2] / "crates/editor/art/settings.svg"
    shutil.copyfile(icon, project / "assets/Gear.svg")
    suffix = ".exe" if os.name == "nt" else ""
    with editor(bins / ("astrae-editor" + suffix), project, env) as proc:
        c = Client(bins / ("astrae-mcp" + suffix), project, env)
        try:
            c.wait_for_editor(proc)
            lower_fixture(proc.pid)
            c.call("asset_create", kind="scene", path="Welcome.scene")
            c.call("asset_create", kind="dialogue", path="Story.dialog")
            saved = checksums(project)
            tabs = c.call("editor_state")["tabs"]
            check(c, root, "main.scene", (1452, 900), 1.0, "scene", True)
            check(c, root, "Story.dialog", (1200, 825), 1.5, "story")
            check(c, root, "main.scene", (740, 510), 1.0, "compact")
            check(c, root, "Gear.svg", (1152, 756), 1.0, "image")
            assert saved == checksums(project)
            assert tabs == c.call("editor_state")["tabs"]
            scene_search(c, root)
            live(c, project)
            print("Project settings OK")
        finally:
            c.close()
            (root / "calls.json").write_text(json.dumps(c.log, indent=2, ensure_ascii=False), "utf8")


if __name__ == "__main__":
    main(*(Path(arg).resolve() for arg in sys.argv[1:]))
