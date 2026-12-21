"""Exercise the scene inspector in temporary copies with the real editor."""
import argparse
import json
import os
import shutil
import tempfile
from pathlib import Path

from PIL import Image

from client import Client, editor, sandbox


def prepare(project):
    # Same filename, different pixels. The rendered color identifies the selected path.
    for name, rgb in (("glass", (234, 176, 94)), ("metal", (45, 140, 213))):
        folder = project / "assets" / name
        folder.mkdir()
        Image.new("RGB", (16, 16), rgb).save(folder / "sample.png")
    (project / "assets/Jade.material3d").write_text(json.dumps({
        "version": 1,
        "material": {"base": {
            "name": "Нефрит", "albedo": [0.07, 0.44, 0.24], "roughness": 0.21,
            "clearcoat_enabled": True,
        }},
    }), encoding="utf-8")
    (project / "project.astraengine").write_text(
        json.dumps({"version": 1, "title": "Мастерская", "asset_root": "assets"}), encoding="utf-8"
    )
    path = project / "assets/main.scene"
    scene = json.loads(path.read_bytes())
    scene["name"] = "Материалы"
    scene["settings"]["astrae.camera.v1"].update(
        position=[0, 1.3, 6.0], pitch_degrees=-12.0, fov_degrees=42.0
    )
    scene["entities"] = []
    for index, (name, x, shape, color, metal, rough) in enumerate([
        ("Медный шар", 0, 1, [0.94, 0.44, 0.23], 1, 0.22),
        ("Эмаль", -2.25, 3, [0.025, 0.18, 0.28], 0.1, 0.19),
        ("Матовая керамика", 2.25, 2, [0.74, 0.69, 0.58], 0, 0.77),
    ], start=1):
        scene["entities"].append({
            "id": f"astrae_{index}", "name": name, "model": f"model_{shape}",
            "transform": {
                "translation": [x, 0, 0], "rotation": [0, 0.284, 0, 0.958826],
                "scale": [1, 1, 1],
            },
            "components": {
                "astrae.material.v1": {
                    "all": {"base": {"name": name, "albedo": color, "metallic": metal, "roughness": rough}}
                }
            },
        })
    scene["entities"][2]["components"]["astrae.material.v1"]["all"] = {
        "file": {"path": "Jade.material3d"}
    }
    scene["entities"][2]["name"] = "Нефритовая пирамида"
    path.write_text(json.dumps(scene, ensure_ascii=False), encoding="utf-8")
    return path


def check_render(folder, width, scale, viewport):
    # Probe the centers of the three meshes in this fixed camera setup. Horizontal
    # distances scale with viewport height because the vertical field of view is fixed.
    left, top, right, bottom = viewport
    height = bottom - top
    y = round((top + height * 0.54) * scale)
    xs = [round(((left + right) / 2 + dx * height) * scale) for dx in (-0.2, 0, 0.2)]

    def sample(label):
        with Image.open(folder / f"{width}-{label}.png") as screenshot:
            return [screenshot.getpixel((x, y))[:3] for x in xs]

    def delta(a, b):
        return max(abs(x - y) for x, y in zip(a, b))

    cube, copper, jade = sample("expanded")
    enamel = sample("enamel")[1]
    linked = sample("linked")[1]
    mapped = sample("mapped")[1]
    assert delta(copper, enamel) > 18, (copper, enamel)
    assert delta(linked, enamel) > 18, (linked, enamel)
    assert mapped[2] > mapped[0] and delta(mapped, copper) > 18, (mapped, copper)
    # A draft affects just the sphere. Publishing must update the pyramid as well.
    for label, sphere in (("undo", copper), ("unmapped", copper), ("draft", enamel),
                          ("revert", linked), ("publish", enamel)):
        left_color, center_color, right_color = sample(label)
        assert delta(left_color, cube) <= 5, (label, left_color, cube)
        assert delta(center_color, sphere) <= 5, (label, center_color, sphere)
        difference = delta(right_color, jade)
        assert (difference > 18 if label == "publish" else difference <= 5), (label, right_color, jade)


def exercise(client, folder, width, height, scale):
    info = client.call("test_start", path="main.scene", mode="saved", width=width, height=height, scale=scale)
    test = info["test_id"]

    def inspect():
        state = client.call("ui_inspect", test_id=test)
        return state["frame_id"], {item["id"]: item for item in state["elements"]}

    def frame(label, *events):
        steps = [*events, {"op": "wait_for", "frames": 16}, {"op": "capture", "label": label, "target": "window"}]
        data = client.call("ui_run", test_id=test, frame_id=inspect()[0], steps=steps)
        assert data["completed_steps"] == len(steps), data
        dest = folder / f"{width}-{label}.png"
        shutil.copyfile(data["frames"][0]["path"], dest)
        print(dest, flush=True)
        return inspect()[1]

    def click(target):
        return {"op": "click", "button": "left", "target": target}

    try:
        tree = frame("scene")
        build = tree["scene.build"]["rect"]
        play = tree["scene.play"]["rect"]
        assert 0 <= build[0] < build[2] <= play[0] < play[2] <= width / scale
        assert abs(build[1] + build[3] - play[1] - play[3]) < 2
        node = next(key for key in tree if key.startswith("tree.") and key[5:].isdigit())
        obj = frame("object", click(node))
        mat = frame("material", click("inspector.material"))
        assert mat["inspector.object"]["rect"] == obj["inspector.object"]["rect"]
        expanded = frame("expanded", click("inspector.expand"))
        assert "material.presets" in expanded, expanded.keys()
        frame("box", click("material.preview"))
        choices = frame("choices", click("material.presets"))
        assert "material.preset.3" in choices, choices.keys()
        frame("enamel", click("material.preset.3"))
        frame("undo", {"op": "key", "key": "Ctrl+Z"})
        maps = frame("textures", click("material.map.Albedo"))
        path = "inspector.texture.metal/sample.png"
        assert path in maps and "inspector.texture.glass/sample.png" in maps, maps.keys()
        frame("mapped", click(path))
        frame("unmapped", {"op": "key", "key": "Ctrl+Z"})
        filtered = frame("search", click("inspector.search"), {"op": "wait_for", "frames": 3},
                         {"op": "text", "text": "шероховатость"})
        assert "inspector.query" in filtered and "material.presets" not in filtered, filtered.keys()
        assert "material.map.Albedo" in filtered, filtered.keys()
        clear = frame("clear", {"op": "key", "key": "Escape"})
        assert "inspector.query" not in clear and "material.presets" in clear, clear.keys()
        menu = frame("resources", click("material.presets"))
        assert "material.link.Jade.material3d" in menu, menu.keys()
        linked = frame("linked", click("material.link.Jade.material3d"))
        assert "material.revert" not in linked and "material.presets" in linked, linked.keys()
        frame("change", click("material.presets"))
        draft = frame("draft", click("material.preset.3"))
        assert "material.revert" in draft and "material.publish" in draft, draft.keys()
        reverted = frame("revert", click("material.revert"))
        assert "material.publish" not in reverted, reverted.keys()
        frame("change-again", click("material.presets"))
        frame("second-draft", click("material.preset.3"))
        published = frame("publish", click("material.publish"))
        assert "material.revert" not in published, published.keys()
        frame("actions", click("material.actions"))
        check_render(folder, width, scale, expanded["scene.viewport"]["rect"])
    finally:
        assert client.call("test_end", test_id=test)["copy_removed"]


def main(binary, rpc, output):
    output.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix="ai-", dir=None if os.name == "nt" else "/tmp") as tmp:
        base = Path(tmp).resolve() / "sandbox"
        project, env = sandbox(base)
        env.update(HOME=str(base), TMPDIR=str(base / "TMP"))
        scene = prepare(project)
        original = scene.read_bytes()
        resource = project / "assets/Jade.material3d"
        saved = resource.read_bytes()
        with editor(binary, project, env) as worker:
            c = Client(rpc, project, env)
            try:
                c.wait_for_editor(worker)
                for size in [(1440, 900, 1.0), (740, 510, 1.0), (1560, 1060, 1.5), (1110, 765, 1.5)]:
                    exercise(c, output, *size)
                assert original == scene.read_bytes()
                assert resource.read_bytes() == saved
            finally:
                c.close()
                shutil.copyfile(base / "editor.log", output / "editor.log")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    extension = ".exe" if os.name == "nt" else ""
    parser.add_argument("binaries", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--rpc", type=Path)
    args = parser.parse_args()
    main((args.binaries / ("astrae-editor" + extension)).resolve(),
         (args.rpc or args.binaries / ("astrae-mcp" + extension)).resolve(), args.output.resolve())
