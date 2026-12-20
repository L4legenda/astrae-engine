"""Capture the editor at two UI scales and exercise the separate preview window on Windows."""
import argparse
import ctypes
from ctypes import wintypes
import importlib.util
import json
import math
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import time

sys.dont_write_bytecode = True
ROOT = Path(__file__).resolve().parents[2]
spec = importlib.util.spec_from_file_location("astrae_window", ROOT / "ai-tests/room/window-smoke.py")
window = importlib.util.module_from_spec(spec)
spec.loader.exec_module(window)
USER = window.USER
USER.GetWindowTextW.argtypes = wintypes.HWND, wintypes.LPWSTR, ctypes.c_int
USER.WindowFromPoint.argtypes = (wintypes.POINT,)
USER.WindowFromPoint.restype = wintypes.HWND
USER.SetForegroundWindow.argtypes = (wintypes.HWND,)
USER.GetForegroundWindow.restype = wintypes.HWND
USER.IsZoomed.argtypes = (wintypes.HWND,)
USER.GetWindowRect.argtypes = wintypes.HWND, ctypes.POINTER(wintypes.RECT)
USER.AttachThreadInput.argtypes = (wintypes.DWORD, wintypes.DWORD, wintypes.BOOL)


def activate(hwnd):
    if USER.GetForegroundWindow() == hwnd:
        return
    foreground = USER.GetWindowThreadProcessId(USER.GetForegroundWindow(), None)
    current = ctypes.windll.kernel32.GetCurrentThreadId()
    attached = foreground and foreground != current and USER.AttachThreadInput(current, foreground, True)
    try:
        USER.SetForegroundWindow(hwnd)
    finally:
        if attached:
            USER.AttachThreadInput(current, foreground, False)
USER.GetAncestor.argtypes = (wintypes.HWND, wintypes.UINT)
USER.GetAncestor.restype = wintypes.HWND


def wait_for(check, reason):
    until = time.monotonic() + 8
    while time.monotonic() < until:
        result = check()
        if result:
            return result
        time.sleep(0.06)
    raise RuntimeError(reason)


def titled(title, pid=None):
    result = []
    @window.WINDOW_CALLBACK
    def callback(hwnd, _):
        buffer = ctypes.create_unicode_buffer(256)
        if USER.IsWindowVisible(hwnd) and USER.GetWindowTextW(hwnd, buffer, len(buffer)):
            owner, size = wintypes.DWORD(), wintypes.RECT()
            USER.GetWindowThreadProcessId(hwnd, ctypes.byref(owner))
            USER.GetClientRect(hwnd, ctypes.byref(size))
            if buffer.value == title and (pid is None or pid == owner.value) and size.right > 0 and size.bottom > 0:
                result.append(hwnd)
        return True
    USER.EnumWindows(callback, 0)
    return set(result)


def key(hwnd, virtual_key, scan):
    activate(hwnd)
    USER.keybd_event(virtual_key, scan, 0, 0)
    try:
        time.sleep(.10)
    finally:
        USER.keybd_event(virtual_key, scan, 2, 0)


def click(hwnd, x, y, during_hover=None, during_press=None, after_release=None, hold=.12):
    target, original = wintypes.POINT(x, y), wintypes.POINT()
    USER.GetCursorPos(ctypes.byref(original))
    assert USER.ClientToScreen(hwnd, ctypes.byref(target))
    hit = USER.WindowFromPoint(target)
    assert hit == hwnd or USER.GetAncestor(hit, 2) == hwnd, "editor is not visible at the test point"
    activate(hwnd)
    try:
        USER.SetCursorPos(target.x, target.y)
        time.sleep(.14)
        if during_hover:
            during_hover()
        USER.SetCursorPos(target.x, target.y)
        USER.mouse_event(0x0002, 0, 0, 0, 0)
        try:
            time.sleep(hold)
            if during_press:
                during_press()
        finally:
            USER.SetCursorPos(target.x, target.y)
            USER.mouse_event(0x0004, 0, 0, 0, 0)
        if after_release:
            after_release()
        time.sleep(.25)
    finally:
        USER.SetCursorPos(original.x, original.y)


def chord(hwnd, virtual_key, modifier, during=None):
    USER.SetForegroundWindow(hwnd)
    USER.keybd_event(modifier, 0, 0, 0)
    try:
        USER.keybd_event(virtual_key, 0, 0, 0)
        time.sleep(.10)
        sample = during() if during else None
    finally:
        USER.keybd_event(virtual_key, 0, 2, 0)
        USER.keybd_event(modifier, 0, 2, 0)
    time.sleep(.25)
    return sample


def drag(hwnd, start, end):
    origin, original = wintypes.POINT(), wintypes.POINT()
    assert USER.ClientToScreen(hwnd, ctypes.byref(origin))
    USER.GetCursorPos(ctypes.byref(original))
    activate(hwnd)
    USER.SetCursorPos(origin.x+start[0], origin.y+start[1])
    time.sleep(.12)
    USER.SetCursorPos(origin.x+start[0], origin.y+start[1])
    USER.mouse_event(0x0002, 0, 0, 0, 0)
    try:
        time.sleep(.18)
        for step in range(1, 16):
            x = round(start[0]+(end[0]-start[0])*step/15)
            y = round(start[1]+(end[1]-start[1])*step/15)
            USER.SetCursorPos(origin.x+x, origin.y+y)
            time.sleep(.045)
    finally:
        USER.SetCursorPos(origin.x+end[0], origin.y+end[1])
        USER.mouse_event(0x0004, 0, 0, 0, 0)
        time.sleep(.3)
        USER.SetCursorPos(original.x, original.y)


def setup(output):
    project = output / "TestProject"
    assets = project / "assets"
    assets.mkdir(parents=True, exist_ok=True)
    (assets / "Модели").mkdir(exist_ok=True)
    from PIL import Image
    Image.new("RGB", (64, 40), (231, 23, 197)).save(assets / "BrowserCheck.png")
    shutil.copyfile(ROOT / "assets/crate.glb", assets / "Модели/Куб.glb")
    shutil.copyfile(ROOT / "assets/spire.glb", assets / "Модели/Пирамида.glb")
    angle = math.radians(-16) / 2
    scene = {
        "format": "bevy_scene", "version": 1, "name": "Главная сцена",
        "id": "6d634ab0-c44a-4d9e-9fa5-5e227da6f9db",
        "settings": {
            "astrae.camera.v1": {"position": [5, 3, 6], "yaw_degrees": -40, "pitch_degrees": -22, "near": .1, "far": 200, "fov_degrees": 54},
            "astrae.directional_light.v1": {"direction": [.4, -.75, -.55], "color": [1., .94, .84]},
        },
        "resources": {
            "cube": {"kind": "model", "path": "Модели/Куб.glb"},
            "spire": {"kind": "model", "path": "Модели/Пирамида.glb"},
        },
        "entities": [
            {"id": "cube", "name": "Куб", "model": "cube",
             "components": {"astrae.display.v1": {"color": [1.,.34,.08], "visible": True}},
             "transform": {"translation": [0.,.9,0.], "rotation": [0., math.sin(angle), 0., math.cos(angle)], "scale": [1.55]*3}},
            {"id": "spire", "name": "Пирамида", "order": 1, "model": "spire",
             "components": {"astrae.display.v1": {"color": [.68,.74,.92], "visible": True}},
             "transform": {"translation": [-1.6,.6,0.], "scale": [.8]*3}},
        ],
    }
    source = assets / "main.scene"
    source.write_text(json.dumps(scene, ensure_ascii=False), encoding="utf-8")
    return project, source


def scene_nodes(path):
    scene = json.loads(path.read_text(encoding="utf-8"))
    return sorted(scene["entities"], key=lambda e: e.get("order", 0))


def check_top_edge(hwnd):
    # Client screenshots alone miss a top strip painted by Windows outside the client area.
    outer, origin = wintypes.RECT(), wintypes.POINT()
    assert USER.GetWindowRect(hwnd, ctypes.byref(outer))
    assert USER.ClientToScreen(hwnd, ctypes.byref(origin))
    assert origin.y == outer.top, f"unexpected system border of {origin.y - outer.top}px"


def manager_smoke(binary, output):
    # A console executable can open another window when launched from Explorer.
    with binary.open("rb") as exe:
        exe.seek(0x3C)
        pe = int.from_bytes(exe.read(4), "little")
        exe.seek(pe + 24 + 68)  # IMAGE_OPTIONAL_HEADER.Subsystem
        assert int.from_bytes(exe.read(2), "little") == 2, "expected a Windows GUI executable"

    with tempfile.TemporaryDirectory(prefix="astrae-manager-") as temp:
        project, _ = setup(Path(temp))
        store = Path(temp) / "AstraeEditor"
        store.mkdir()
        entry = {"path": str(project), "name": project.name, "opened": 1, "favorite": False}
        (store / "recent-projects.astraedata").write_text(
            json.dumps({"entries": [entry]}), encoding="utf-8")
        with subprocess.Popen([binary, "--manager"], cwd=ROOT,
                              env=dict(os.environ, APPDATA=temp)) as proc:
            try:
                manager = "Astrae Editor — проекты"
                hwnd = wait_for(lambda: next(iter(titled(manager, proc.pid)), None),
                                "manager did not appear")
                time.sleep(.8)
                check_top_edge(hwnd)
                # Open the first recent project without sending keys to another app.
                USER.PostMessageW(hwnd, 0x100, 0x0D, 0x001C0001)
                USER.PostMessageW(hwnd, 0x101, 0x0D, 0xC01C0001)
                editors = wait_for(lambda: titled("Astrae Editor", proc.pid), "workspace did not appear")
                assert len(editors) == 1 and hwnd not in editors, "workspace needs its own window"
                wait_for(lambda: not titled(manager, proc.pid), "manager stayed open")
                hwnd = next(iter(editors))
                time.sleep(.8)
                assert titled("Astrae Editor", proc.pid) == {hwnd}
                check_top_edge(hwnd)
                window.screenshot(hwnd).save(output / "manager-to-editor.png")
                USER.PostMessageW(hwnd, 0x10, 0, 0)
                assert proc.wait(timeout=8) == 0
            finally:
                if proc.poll() is None:
                    proc.terminate()


def smoke(binary, output, zoom):
    project, source = setup(output)
    original = source.read_bytes()
    with subprocess.Popen([binary, "--project", project, "--open", source.name, "--ui-scale", str(zoom)],
                          cwd=ROOT, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                          creationflags=subprocess.CREATE_NO_WINDOW) as proc:
        preview = set()
        try:
            hwnd = wait_for(lambda: next(iter(titled("Astrae Editor", proc.pid)), None), "editor window did not appear")
            assert USER.SetWindowPos(hwnd, ctypes.c_void_p(-1), 35, 25, 0, 0, 0x11)
            time.sleep(.9)
            check_top_edge(hwnd)
            shot = window.screenshot(hwnd)
            shot.save(output / f"editor-{int(zoom*100)}.png")
            width, height = shot.size
            drawer_top = height-round(34*zoom)-round(height*.46)
            def footer_has(image, color):
                return color in image.crop((
                    width-round(125*zoom), height-round(33*zoom), width, height,
                )).get_flattened_data()
            assert footer_has(shot, (121, 205, 172)), "saved indicator is missing from the footer"
            header = shot.load()
            for y in range(round(14*zoom), round(90*zoom)):
                samples = [header[x, y] for x in range(width//3, width*2//3, 10)]
                assert sum(10 < max(pixel) < 80 for pixel in samples) > .9*len(samples), "the header has a bright strip or a black gap"
            if zoom == 1.0:
                heading = (width-278, 100, width-145, 124)
                drag(hwnd, (heading[0], 115), (heading[2], 115))
                assert (57, 47, 34) not in window.screenshot(hwnd).crop(heading).get_flattened_data(), "static text was selected"
                activate(hwnd)
                assert USER.GetForegroundWindow() == hwnd
                def sample():
                    return window.screenshot(hwnd)
                opening = chord(hwnd, 0x20, 0x11, sample)  # Ctrl+Space
            else:
                # Sample the button's background above the label and below its top border.
                area = (round(40*zoom), height-round(30*zoom),
                        round(220*zoom), height-round(23*zoom))
                def capture_footer_effect(name):
                    frame = window.screenshot(hwnd)
                    frame.crop((0, height-round(34*zoom), round(248*zoom), height)).save(
                        output / f"footer-{name}.png",
                    )
                def hover():
                    point = wintypes.POINT(round(102*zoom), height-round(17*zoom))
                    USER.ClientToScreen(hwnd, ctypes.byref(point))
                    USER.SetCursorPos(point.x, point.y)
                    time.sleep(.3)
                    capture_footer_effect("hover")
                    USER.SetCursorPos(point.x, point.y)
                    time.sleep(.25)
                    capture_footer_effect("hover-later")
                click(hwnd, round(102*zoom), height-round(17*zoom),
                      during_hover=hover, during_press=lambda: capture_footer_effect("pressed"))
                time.sleep(.5)
                marker = width//2, height-round(105*zoom)
                if window.screenshot(hwnd).getpixel(marker) == shot.getpixel(marker):
                    click(hwnd, round(102*zoom), height-round(17*zoom))
                    time.sleep(.5)
            pane = window.screenshot(hwnd)
            pane.save(output / f"browser-{int(zoom*100)}.png")
            assert pane.getpixel((width//2, height-round(105*zoom))) != shot.getpixel((width//2, height-round(105*zoom))), "file browser did not open"
            footer_edge = (round(3*zoom), height-round(25*zoom))
            assert pane.getpixel(footer_edge) != shot.getpixel(footer_edge), "file browser highlight should reach the left edge of the footer"
            viewport_sample = (32, round(180*zoom), width*3//5, drawer_top-16)
            assert pane.crop(viewport_sample).tobytes() == shot.crop(viewport_sample).tobytes(), "opening the drawer moved the scene"
            if zoom == 1.0:
                def image_preview():
                    image = sample()
                    r, g, b = image.getpixel((516, drawer_top+145))
                    return image if r > 200 and g < 70 and b > 150 else None
                thumb = wait_for(
                    image_preview,
                    "image preview did not appear in the asset card",
                )
                thumb.save(output / "browser-thumbnails.png")
                click(hwnd, 355, drawer_top+65)
                key(hwnd, 0x5A, 0x2c)
                time.sleep(.4)
                assert image_preview() is None, "search should hide cards that do not match"
                click(hwnd, 703, drawer_top+65)
                wait_for(image_preview, "clearing search should restore cards")
                closing = chord(hwnd, 0x20, 0x11, sample)
                closed = sample()
                def dark_rows(image):
                    return sum(max(image.getpixel((width*7//10, y))) < 85 for y in range(drawer_top-8, height-35))
                assert dark_rows(shot) == dark_rows(closed) == 0, "the drawer did not close"
                for direction, frame in (("opening", opening), ("closing", closing)):
                    frame.save(output / f"drawer-{direction}.png")
                    assert 8 < dark_rows(frame) < dark_rows(pane)-8, f"no intermediate drawer frame while {direction}"
                    assert frame.crop(viewport_sample).tobytes() == shot.crop(viewport_sample).tobytes(), f"the scene moved while {direction} the drawer"
                assert closed.crop(viewport_sample).tobytes() == shot.crop(viewport_sample).tobytes(), "closing the drawer moved the scene"
                chord(hwnd, 0x20, 0x11)
                time.sleep(.45)
                def model_cards():
                    image = sample()
                    r, g, b = image.getpixel((516, drawer_top+145))
                    return image if min(r, g, b) > 100 else None

                for _ in range(3):
                    click(hwnd, 84, drawer_top+129)  # models folder
                    if model_cards():
                        break
                wait_for(model_cards, "model preview did not appear in the folder").save(output / "browser-models.png")
                center = (width//2, (drawer_top+94)//2)
                drag(hwnd, (326, drawer_top+145), (width//2, drawer_top+175))
                drag(hwnd, (326, drawer_top+145), center)
                window.screenshot(hwnd).save(output / "after-drag.png")
                click(hwnd, 54, 59)  # move tool
                click(hwnd, 199, 66)  # magnet
                gizmo = window.screenshot(hwnd)
                gizmo.save(output / "gizmo.png")
                red = (244, 81, 83)
                pixels = gizmo.load()
                endpoints = [
                    (x, y)
                    for x in range(center[0]-75, center[0]+75)
                    for y in range(center[1]-75, center[1]+75)
                    if all(abs(a-b)<10 for a, b in zip(pixels[x, y], red))
                ]
                assert endpoints, "move gizmo did not appear"
                def distance(point):
                    return ((point[0]-center[0])**2+(point[1]-center[1])**2)**.5
                end = max(endpoints, key=distance)
                radius = distance(end)
                assert radius > 10
                drag(hwnd, end, tuple(round(e + 70*(e-c)/radius) for e, c in zip(end, center)))
                assert source.read_bytes() == original
                snapshots = set(Path(tempfile.gettempdir()).glob("*/preview.scene"))
                title = "Astrae Engine v0.2"
                prior = titled(title)
                key(hwnd, 0x74, 0x3f)  # F5
                preview = wait_for(lambda: titled(title)-prior, "F5 did not open a preview window")
                created = set(Path(tempfile.gettempdir()).glob("*/preview.scene")) - snapshots
                assert len(created) == 1
                nodes = scene_nodes(created.pop())
                assert len(nodes) == 3, "only the GLB dropped above the drawer should be added"
                key(hwnd, 0x74, 0x3f)
                wait_for(lambda: not (titled(title)-prior), "F5 did not close the preview window")
                preview.clear()
                assert source.read_bytes() == original
                chord(hwnd, 0x53, 0x11)  # Ctrl+S
                assert scene_nodes(source) == nodes
                assert footer_has(sample(), (121, 205, 172)), "saving should turn the footer indicator green"
                chord(hwnd, 0x5A, 0x11)  # Ctrl+Z
                assert footer_has(sample(), (255, 198, 110)), "editing after saving should turn the footer indicator amber"
                chord(hwnd, 0x53, 0x11)
                restored = scene_nodes(source)
                assert len(restored) == 3, "undo must preserve the dropped GLB"
                moved_x, moved_y, moved_z = nodes[-1]["transform"]["translation"]
                start_x, start_y, start_z = restored[-1]["transform"]["translation"]
                assert moved_x-start_x > .2 and (moved_y, moved_z) == (start_y, start_z), (nodes[-1], restored[-1], center, end)
                steps = (moved_x-start_x)/.25
                assert math.isclose(steps, round(steps), abs_tol=1e-4), "magnet did not snap movement to a quarter unit"
                chord(hwnd, 0x59, 0x11)  # Ctrl+Y
                chord(hwnd, 0x53, 0x11)
                assert scene_nodes(source) == nodes
                viewport_right = width-round(min(316*zoom, width-320*zoom))
                scene_region = (width//4, 170, width*3//4, drawer_top-20)
                shading_results = set()
                previous_mode = sample().crop(scene_region).tobytes()
                for offset, mode in [(124, "wire"), (93, "solid"), (62, "material"), (31, "lit")]:
                    for _ in range(3):
                        click(hwnd, viewport_right-offset, 123)
                        assert proc.poll() is None, f"editor exited on {mode}"
                        frame = sample()
                        rendered = frame.crop(scene_region).tobytes()
                        if rendered != previous_mode:
                            break
                    assert rendered != previous_mode, f"switching to {mode} should change the scene"
                    previous_mode = rendered
                    shading_results.add(rendered)
                    frame.save(output / f"shading-{mode}.png")
                assert len(shading_results) == 4, "each shading mode should change the scene"
                before_focus = sample().crop(scene_region).tobytes()
                key(hwnd, 0x46, 0x21)  # F focuses over half a second
                mid_focus = sample().crop(scene_region).tobytes()
                time.sleep(.5)
                end_focus = sample()
                assert len({before_focus, mid_focus, end_focus.crop(scene_region).tobytes()}) == 3, "camera focus should animate"
                end_focus.save(output / "focus.png")
                assert scene_nodes(source) == nodes
            else:
                assert source.read_bytes() == original
                toolbar_top = next(y for y in range(drawer_top-12, drawer_top+140)
                                   if max(pane.getpixel((width//2, y))) < 85)
                click(hwnd, width-round(58*zoom), toolbar_top+round(22*zoom))
                marker = width//2, height-round(105*zoom)
                wait_for(lambda: window.screenshot(hwnd).getpixel(marker) == shot.getpixel(marker),
                         "collapse button did not close the drawer")
                # A short, completed click must have a visible afterglow even after the cursor leaves.
                samples = []
                def capture_release():
                    time.sleep(.04)
                    origin = wintypes.POINT(width//2, height//2)
                    USER.ClientToScreen(hwnd, ctypes.byref(origin))
                    USER.SetCursorPos(origin.x, origin.y)
                    for delay, name in ((.05, "released"), (.12, "travelling"), (.58, "settled")):
                        time.sleep(delay)
                        frame = window.screenshot(hwnd)
                        samples.append(frame.crop(area))
                        frame.crop((0, height-round(34*zoom), round(248*zoom), height)).save(
                            output / f"footer-{name}.png",
                        )
                click(hwnd, round(114*zoom), height-round(17*zoom), after_release=capture_release, hold=.045)
                bright = [sum(map(sum, image.get_flattened_data())) for image in samples]
                assert bright[0] > bright[2] + 5*samples[0].width*samples[0].height, "click highlight should remain visible after release"
                assert samples[0].tobytes() != samples[1].tobytes(), "released highlight should keep moving"
                grip_x = width//2
                grip_y = toolbar_top+round(3*zoom)
                shrink = round(150*zoom)
                drag(hwnd, (grip_x, grip_y), (grip_x, grip_y+shrink))
                resized = window.screenshot(hwnd)
                resized.save(output / "drawer-resized.png")
                probe = (grip_x, toolbar_top+round(90*zoom))
                assert resized.getpixel(probe) == shot.getpixel(probe), "dragging the drawer grip did not uncover the scene"
                assert resized.crop(viewport_sample).tobytes() == shot.crop(viewport_sample).tobytes(), "resizing the drawer moved the scene"
                sidebar_x = width-round(316*zoom)//2
                grip_color = (166, 168, 181)
                inspector_grip = next(y for y in range(toolbar_top, toolbar_top+shrink)
                                      if all(shot.getpixel((x,y)) == grip_color for x in range(sidebar_x-6, sidebar_x+7)))
                assert all(resized.getpixel((x,inspector_grip)) == grip_color for x in range(sidebar_x-6, sidebar_x+7)), "resizing the drawer moved the inspector"
                click(hwnd, width-round(62*zoom), round(25*zoom))
                wait_for(lambda: USER.IsZoomed(hwnd), "maximize button did not work")
                maximized = window.screenshot(hwnd)
                maximized.save(output / "editor-maximized.png")
                click(hwnd, maximized.width-round(62*zoom), round(25*zoom))
                wait_for(lambda: not USER.IsZoomed(hwnd), "restore button did not work")
                check_top_edge(hwnd)
            USER.PostMessageW(hwnd, 0x10, 0, 0)
            stdout, stderr = proc.communicate(timeout=6)
            assert proc.returncode == 0, (stdout, stderr)
            (output / f"window-{int(zoom*100)}.log").write_bytes(stdout + stderr)
        finally:
            for child in preview:
                USER.PostMessageW(child, 0x10, 0, 0)
            if proc.poll() is None:
                proc.terminate()
                out, err = proc.communicate(timeout=5)
                (output / "window-failure.log").write_bytes(out + err)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("binary", type=Path)
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    args.output.mkdir(parents=True, exist_ok=True)
    manager_smoke(args.binary.resolve(), args.output.resolve())
    for zoom in (1., 1.5):
        smoke(args.binary.resolve(), args.output.resolve(), zoom)
        print(f"Editor window at {int(zoom*100)}% passed")


if __name__ == "__main__":
    main()

