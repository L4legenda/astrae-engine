"""Exercise the released editor's asset drawer and previews in disposable MCP copies."""
import json
import os
import shutil
import sys
from pathlib import Path

from PIL import Image, ImageDraw

from client import Client, checksums, editor, sandbox
from visual import inspect, lower_fixture, run, snap, wait


def click(target, button="left"):
    return {"op": "click", "button": button, "target": target}


def key(name):
    return {"op": "key", "key": name}


def screenshot(c, test, folder, label):
    reply = run(c, test, wait(8), snap(label))
    image = folder / (label + ".png")
    shutil.copyfile(reply["frames"][0]["path"], image)
    print(image, flush=True)


def browser(c, root, *, compact):
    size = (1110, 765) if compact else (1860, 1140)
    info = c.call("test_start", path="main.scene", width=size[0], height=size[1], scale=1.5)
    t = info["test_id"]
    (copy,) = Path(info["directory"]).glob("copy-*/project.astraengine")
    files = copy.parent / "assets"
    try:
        run(c, t, key("Ctrl+Space"), wait(28))
        assert "browser.search" in inspect(c, t)[1]
        if compact:
            # A filter gets the referenced file into the first row of the small grid.
            run(c, t, click("browser.search"), {"op": "text", "text": "crate"}, wait(6))
        model = "browser.asset.crate.glb"
        run(c, t, click(model), wait(6))
        screenshot(c, t, root, "compact" if compact else "browser")
        run(c, t, key("Delete"), wait(8))
        buttons = inspect(c, t)[1]
        assert "browser.delete.cancel" in buttons and "browser.delete.confirm" in buttons
        screenshot(c, t, root, "confirm-small" if compact else "confirm")
        run(c, t, key("Enter"), wait(8))
        assert "browser.delete.confirm" not in inspect(c, t)[1]
        assert (files / "crate.glb").is_file()
        run(c, t, click(model, "right"), wait(8))
        menu = inspect(c, t)[1]
        assert all(f"browser.menu.{item}" in menu for item in ("open", "primitive", "fog"))
        screenshot(c, t, root, "menu-small" if compact else "menu")
        assert "browser.menu.dialogues" in menu
        documents = {"browser.menu.dialogue", "browser.menu.character"}
        run(c, t, {"op": "hover", "target": "browser.menu.dialogues"}, wait(10))
        assert documents <= inspect(c, t)[1].keys()
        screenshot(c, t, root, "dialogues-small" if compact else "dialogues")
        run(c, t, {"op": "hover", "target": "browser.menu.scene"}, wait(18))
        assert documents.isdisjoint(inspect(c, t)[1])
        if compact:
            originals = {path: path.read_bytes() for path in files.glob("crate.*")}
            assert (files / "crate.glb") in originals
            assert (files / "crate.editdata" in originals) == (root / "project/assets/crate.editdata").exists()
            run(c, t, click("browser.menu.delete"), wait(8))
            run(c, t, click("browser.delete.confirm"), wait(90))
            assert all(not path.exists() for path in originals)
            # The renderer deliberately blocks captures of an incomplete scene.
            before, missing = inspect(c, t)
            assert model not in missing and "browser.missing" not in missing
            run(c, t, {"op": "hover", "target": "browser.panel"}, key("Ctrl+Z"), wait(45))
            after, restored = inspect(c, t)
            assert model in restored and "browser.missing" not in restored
            assert after["revision"] == before["revision"]
            assert all(path.read_bytes() == data for path, data in originals.items())
            screenshot(c, t, root, "restored")
            # The same camera must see the original instances after one undo.
            with Image.open(root / "compact.png") as old, Image.open(root / "restored.png") as new:
                region = (0, 220, 470, 358)
                assert old.crop(region).tobytes() == new.crop(region).tobytes()
            return
        run(c, t, {"op": "hover", "target": "browser.menu.primitive"}, wait(8))
        assert len([k for k in inspect(c, t)[1] if k.startswith("browser.menu.primitive.")]) == 8
        run(c, t, click("browser.menu.primitive.Torus"), wait(6))
        screenshot(c, t, root, "torus")
        run(c, t, click("browser.create.confirm"), wait(18))
        assert (files / "Тор.glb").is_file() and (files / "Тор.editdata").is_file()
        run(c, t, click("browser.search"), key("Ctrl+A"),
            {"op": "text", "text": "Тор."}, wait(8))
        visible = [k for k in inspect(c, t)[1] if k.startswith("browser.asset.")]
        assert visible == ["browser.asset.Тор.glb"], visible
        run(c, t, click(visible[0]), wait(4), key("F2"), wait(6))
        run(c, t, {"op": "text", "text": "Кольцо"}, key("Enter"), wait(12))
        assert (files / "Кольцо.glb").is_file() and (files / "Кольцо.editdata").is_file()
        assert not (files / "Тор.glb").exists() and not (files / "Тор.editdata").exists()
        renamed = inspect(c, t)[1]
        assert "browser.asset.Кольцо.glb" in renamed
        assert not any(key.endswith(".editdata") for key in renamed)
        screenshot(c, t, root, "renamed")
    finally:
        assert c.call("test_end", test_id=t)["copy_removed"]


def model_viewer(c, root):
    info = c.call("test_start", path="crate.glb", width=1440, height=900, scale=1.5)
    t = info["test_id"]
    try:
        (copy,) = Path(info["directory"]).glob("copy-*/project.astraengine")
        assets = copy.parent / "assets"
        original = checksums(assets)
        frame, controls = inspect(c, t)
        viewport = controls["scene.viewport"]["rect"]
        assert viewport[2] - viewport[0] >= 950, viewport
        assert "model.reset" in controls and "model.reveal" in controls
        screenshot(c, t, root, "model")
        zoom = {"op": "scroll", "target": "scene.viewport", "delta": [0, 180]}
        run(c, t, zoom, wait(4))
        screenshot(c, t, root, "model-zoom")
        run(c, t, key("F"), wait(4))
        screenshot(c, t, root, "model-reset")
        run(c, t, zoom, wait(4), click("model.reset"), wait(5))
        screenshot(c, t, root, "model-button")

        def center(label):
            with Image.open(root / (label + ".png")) as image:
                return image.crop((320, 240, 1120, 825)).tobytes()

        assert center("model-zoom") != center("model")
        assert center("model-reset") == center("model") == center("model-button")
        run(c, t, click("model.reveal"), wait(24))
        assert "browser.asset.crate.glb" in inspect(c, t)[1]
        run(c, t, click("browser.asset.crate.glb"), wait(6), key("Delete"), wait(30))
        after, controls = inspect(c, t)
        assert "browser.delete.confirm" not in controls
        assert "browser.asset.crate.glb" in controls
        assert frame["revision"] == after["revision"]
        assert checksums(assets) == original
    finally:
        assert c.call("test_end", test_id=t)["copy_removed"]


def image_viewer(c, root):
    t = c.call("test_start", path="Знак.png", width=1440, height=900, scale=1.5)["test_id"]
    try:
        frame, controls = inspect(c, t)
        assert controls["image.next"]["enabled"] and controls["image.previous"]["enabled"]
        x, y = (round(v * frame["scale"]) for v in controls["image.canvas"]["center"])

        def check_canvas(label, horizontal, vertical, diameter):
            # The transparent border shows the checker, with the dark canvas beyond it.
            with Image.open(root / (label + ".png")) as im:
                def blue(px, py):
                    return im.getpixel((px, py))[2]

                assert (blue(x + 200, y) > 32) == horizontal
                assert (blue(x, y + 200) > 32) == vertical
                dot = sum(blue(i, y) > 180 for i in range(x - 60, x + 60))
                assert abs(dot - diameter) <= 3, (label, dot)

        run(c, t, click("image.original"), wait(5))
        screenshot(c, t, root, "image-native")
        run(c, t, click("image.fit"), wait(5))
        screenshot(c, t, root, "image-fit")
        check_canvas("image-native", False, False, 65)
        check_canvas("image-fit", True, False, 98)
        for button, label in (("next", "image-next"), ("previous", "image-return")):
            run(c, t, click("image." + button), wait(8))
            screenshot(c, t, root, label)
            check_canvas(label, button == "previous", button == "next", 98)
            assert inspect(c, t)[0]["tab_id"] == frame["tab_id"]
        run(c, t, click("image.reveal"), wait(24))
        assert "browser.asset.Знак.png" in inspect(c, t)[1]
    finally:
        assert c.call("test_end", test_id=t)["copy_removed"]


def main(bins, root, pair=None):
    project, env = sandbox(root)
    assets = project / "assets"
    if pair is not None:
        # Use the exported test pair in place of the disposable demo cube.
        assert pair.suffix.lower() == ".glb"
        for suffix in [".glb", ".editdata"]:
            shutil.copyfile(pair.with_suffix(suffix), assets / ("crate" + suffix))
    im = Image.new("RGBA", (360, 200))
    pen = ImageDraw.Draw(im)
    pen.ellipse((104, 24, 256, 176), outline="#eab762", width=20)
    pen.ellipse((148, 68, 212, 132), fill="#4ba4ef")
    im.save(assets / "Знак.png")
    im.transpose(Image.Transpose.ROTATE_90).save(assets / "Поворот.png")
    suffix = ".exe" if os.name == "nt" else ""
    with editor(bins / ("astrae-editor" + suffix), project, env) as proc:
        c = Client(bins / ("astrae-mcp" + suffix), project, env)
        try:
            c.wait_for_editor(proc)
            lower_fixture(proc.pid)
            before = checksums(project)
            state = c.call("editor_state")
            browser(c, root, compact=False)
            browser(c, root, compact=True)
            model_viewer(c, root)
            image_viewer(c, root)
            assert before == checksums(project)
            assert state["tabs"] == c.call("editor_state")["tabs"]
            print("Browser, create, rename, confirmation, delete, undo, previews and isolation OK")
        finally:
            c.close()
            (root / "calls.json").write_text(json.dumps(c.log, indent=2, ensure_ascii=False), "utf8")


if __name__ == "__main__":
    main(*(Path(arg).resolve() for arg in sys.argv[1:]))
