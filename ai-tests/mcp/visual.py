"""Real editor render and interaction checks. Input is sent through MCP, never globally."""

from __future__ import annotations

import ctypes
import math
import os
import time
from pathlib import Path

from client import checksums
from PIL import Image


def address(t):
    return {"tab_id": t["tab_id"], "expected_revision": t["revision"]}


def wait(n):
    return {"op": "wait_for", "frames": n}


def snap(label):
    return {"op": "capture", "target": "window", "label": label}


def run(c, test, *steps):
    frame = c.call("ui_inspect", test_id=test)
    data = c.call("ui_run", test_id=test, frame_id=frame["frame_id"], steps=steps)
    assert data["completed_steps"] == len(steps), data
    captures = [a for a in data["actions"] if a["op"] == "capture"]
    for action, image in zip(captures, data["frames"], strict=True):
        for key in ("frame_id", "revision", "time", "path"):
            assert action[key] == image[key], (action, image)
        assert action["zoom"] == image["graph_zoom"]
    return data


def inspect(c, test):
    data = c.call("ui_inspect", test_id=test)
    return data, {i["id"]: i for i in data["elements"]}


def pixels(file, rect):
    with Image.open(file) as image:
        return [
            image.getpixel((x, y))[:3]
            for x in range(rect[0], rect[2], 2)
            for y in range(rect[1], rect[3], 2)
        ]


def compare(a, b, region):
    one, two = pixels(a, region), pixels(b, region)
    assert len(one) == len(two) > 0
    return sum(abs(x - y) for p, q in zip(one, two, strict=True) for x, y in zip(p, q, strict=True)) / (
        3 * len(one)
    )


def fixture_window(pid):
    """Find only the window belonging to the disposable editor, for the minimize test."""
    if os.name != "nt":
        return None
    from ctypes import wintypes as w

    api = ctypes.windll.user32
    result = []
    callback = ctypes.WINFUNCTYPE(w.BOOL, w.HWND, w.LPARAM)

    @callback
    def visit(hwnd, unused):
        owner = w.DWORD()
        api.GetWindowThreadProcessId(w.HWND(hwnd), ctypes.byref(owner))
        if owner.value == pid and api.IsWindowVisible(w.HWND(hwnd)):
            title = ctypes.create_unicode_buffer(256)
            api.GetWindowTextW(w.HWND(hwnd), title, len(title))
            if title.value == "Astrae Editor":
                result.append(w.HWND(hwnd))
        return True

    api.EnumWindows(visit, 0)
    assert len(result) == 1, result
    return result[0]


def lower_fixture(pid):
    """Keep only our temporary window behind the user's apps during live tests."""
    handle = fixture_window(pid)
    if handle:
        # HWND_BOTTOM, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE.
        assert ctypes.windll.user32.SetWindowPos(handle, 1, 0, 0, 0, 0, 0x13)


def minimize(handle, enabled):
    if handle is None:
        return
    api = ctypes.windll.user32
    # Do not activate the fixture when hiding or restoring it.
    api.ShowWindowAsync(handle, 7 if enabled else 4)
    for _ in range(60):
        if bool(api.IsIconic(handle)) == enabled:
            return
        time.sleep(0.03)
    raise AssertionError("Window did not change state")


def controls(c, project, env, process, room):
    tab = c.call("tab_activate", tab_id=room)
    c.fails("test_start", "not_saved", path="absent.scene")
    c.fails("test_start", "conflict", mode="live", tab_id=room, expected_revision=0)
    c.fails("test_end", "test_closed", test_id="no-such-test")
    c.fails("ui_inspect", "test_closed", test_id="no-such-test")
    c.fails("job_status", "unknown_request", request_id="no-such-job")
    c.fails("job_cancel", "unknown_request", request_id="no-such-job")
    c.call("scene_view", tab_id=room, mode="solid", position=[6, 4, 7], target=[0, 0, 0])
    # Reopening restores the same document camera that the saved renderer uses.
    c.call("tab_close", **address(tab))
    tab = c.call("tab_open", path="Room.scene")
    run_live = c.call("test_start", mode="live", **address(tab))
    t = run_live["test_id"]
    frame, entries = inspect(c, t)
    width, height = frame["size"]
    bounds = entries["scene.viewport"]["rect"]
    c.fails("ui_run", "stale_frame", test_id=t, frame_id=frame["frame_id"] + 100000, steps=[wait(1)])
    c.fails("capture", "capture_unavailable", test_id=t, target="camera", camera_id=9999999)
    live = {}
    for kind in ["window", "viewport", "camera"]:
        shot = c.call("capture", test_id=t, target=kind, after_frame=frame["frame_id"])
        assert shot["frame_id"] > frame["frame_id"]
        assert c.images[-1] == Path(shot["path"]).read_bytes()
        live[kind] = shot
    assert live["camera"]["width"] == 640
    assert run_live["session_id"] == c.session
    node = next(n for n in c.call("scene_tree", tab_id=tab["tab_id"])["nodes"] if n["name"] == "Pivot")
    tree = f"tree.{node['id']}"
    original = checksums(project)
    run(c, t, {"op": "click", "target": tree}, wait(4), snap("selected"))
    selected = c.call("scene_tree", tab_id=tab["tab_id"], node_id=node["id"])["nodes"][0]
    assert selected["selected"] and selected["effective_visible"]
    changed = run(c, t, {"op": "click", "target": tree + ".visibility"}, wait(4), snap("hidden"))
    children = c.call("scene_tree", tab_id=tab["tab_id"], parent_id=node["id"])["nodes"]
    assert changed["revision"] > tab["revision"] and len(children) == 2
    assert all(not child["effective_visible"] for child in children)
    c.fails("scene_edit", "conflict", **address(tab), ops=[{"op": "add_node", "name": "Old"}])
    run(c, t, {"op": "key", "key": "Ctrl+Z"}, wait(6))
    restored = c.call("scene_tree", tab_id=tab["tab_id"], node_id=node["id"])
    assert restored["nodes"][0]["effective_visible"] and not restored["dirty"]
    assert checksums(project) == original
    for target in (
        "scene.tool.move",
        "scene.shading.solid",
        "scene.local",
        "scene.snap",
        "tree.toggle",
        "tree.add",
        "tree.camera",
        "tree.environment",
    ):
        assert entries[target]["enabled"], (target, entries.get(target))
    data = run(
        c,
        t,
        {"op": "hover", "target": "footer.browser"},
        wait(5),
        {"op": "assert", "target": "footer.browser", "hovered": True, "pressed": False},
        snap("hover"),
        {"op": "press", "target": "footer.browser"},
        snap("press"),
        wait(4),
        snap("held"),
        {"op": "release", "target": "footer.browser"},
        snap("release"),
        wait(25),
        {"op": "assert", "target": "browser.panel", "enabled": True},
        snap("open"),
    )
    assert len(data["frames"]) == 5
    assert "footer.browser" in data["frames"][0]["pointer"]["hovered"]
    assert ["footer.browser" in s["pointer"]["pressed"] for s in data["frames"]] == [
        False,
        True,
        True,
        False,
        False,
    ]
    opened, elements = inspect(c, t)
    assert elements["scene.viewport"]["rect"] == bounds and elements["browser.search"]["enabled"]
    scale = opened["scale"]
    box = [round(x * scale) for x in elements["footer.browser"]["rect"]]
    differences = [
        compare(a["path"], b["path"], box)
        for a, b in zip(data["frames"], data["frames"][1:], strict=False)
    ]
    assert min(differences) > 0.05, differences
    run(
        c,
        t,
        {"op": "click", "target": "browser.search"},
        {"op": "key", "key": "Ctrl+A"},
        {"op": "text", "text": "triangle"},
        wait(6),
        {"op": "assert", "target": "browser.asset.triangle.fbx"},
        snap("typed"),
    )
    run(
        c,
        t,
        {"op": "key", "key": "Ctrl+Space"},
        wait(28),
        {"op": "assert", "target": "browser.panel", "visible": False},
    )
    before_disk = checksums(project)
    save = c.finish(
        c.raw(
            "ui_run",
            test_id=t,
            frame_id=inspect(c, t)[0]["frame_id"],
            steps=[{"op": "key", "key": "Ctrl+S"}],
        )
    )
    assert save["status"] == "failed" and save["error"]["code"] == "explicit_command_required", save
    assert checksums(project) == before_disk
    for key in ("Ctrl+W", "Ctrl+N"):
        c.fails(
            "ui_run",
            "explicit_command_required",
            test_id=t,
            frame_id=inspect(c, t)[0]["frame_id"],
            steps=[{"op": "key", "key": key}],
        )
        assert c.call("editor_state")["active_tab"] == tab["tab_id"]
    stale = c.finish(
        c.raw(
            "ui_run",
            test_id=t,
            frame_id=frame["frame_id"],
            steps=[{"op": "hover", "target": [350, 220]}],
        )
    )
    assert stale["status"] == "failed" and stale["error"]["code"] == "stale_frame", stale
    report = c.call("test_end", test_id=t)
    assert not report["interrupted"] and report["changed_tabs"] == [tab["tab_id"]], report
    state = c.call("editor_state")
    before_disk = checksums(project)
    recent = checksums(Path(env["APPDATA"]))
    hwnd = fixture_window(process.pid)
    minimize(hwnd, True)
    try:
        copied = c.call("test_start", path="Room.scene", width=width, height=height, scale=scale)
        t = copied["test_id"]
        assert copied["mode"] == "saved" and copied["session_id"] == c.session
        for kind in ("window", "viewport", "camera"):
            shot = c.call("capture", test_id=t, target=kind)
            if kind != "window":
                assert shot["blake3"] == live[kind]["blake3"], (kind, shot, live[kind])
            else:
                # Ignore stars and animation time in the chrome.
                box = [round(x * scale) for x in bounds]
                box = [box[0] + 60, box[1] + 180, box[2] - 180, box[3] - 60]
                assert compare(shot["path"], live[kind]["path"], box) < 0.05
        report = c.call("test_end", test_id=t)
        assert report["copy_removed"] and not list(Path(report["directory"]).glob("copy-*"))
        assert checksums(project) == before_disk
        assert checksums(Path(env["APPDATA"])) == recent
        assert state["tabs"] == c.call("editor_state")["tabs"]
        if hwnd:
            assert ctypes.windll.user32.IsIconic(hwnd)
    finally:
        minimize(hwnd, False)
    print(
        "Window, viewport, camera, overlay, typing, minimization and isolation passed",
        differences,
        flush=True,
    )


def graph(c, assets):
    t = c.call("asset_create", kind="dialogue", path="Graph.dialog")
    ops = [
        {"op": "add_node", "key": "line", "kind": "line", "text": "Route", "position": [450, 180]},
        {"op": "add_node", "key": "end", "kind": "end", "text": "Exit", "position": [860, 180]},
        {"op": "link", "node_id": 0, "target": "line"},
    ]
    for text in ("West", "East"):
        ops.extend(
            [
                {"op": "add_answer", "node_id": "line", "key": text, "text": text},
                {"op": "link", "node_id": "line", "answer": text, "target": "end"},
            ]
        )
    t = c.call("dialogue_edit", **address(t), ops=ops)
    t = c.call("tab_save", **address(t))
    initial = (assets / "Graph.dialog").read_bytes()
    original = c.call("dialogue_get", tab_id=t["tab_id"])
    assert original["revision"] == t["revision"] and not original["dirty"]
    for zoom, dpi in ((0.65, 1.25), (1.0, 1.0), (1.5, 1.5)):
        start = c.call(
            "test_start", path=t["path"], width=round(2240 * dpi), height=round(1180 * dpi), scale=dpi
        )
        test = start["test_id"]

        def preview(test=test):
            state = c.call("dialogue_preview", test_id=test, action="start")
            c.call("dialogue_preview", test_id=test, action="stop")
            return state

        run(
            c,
            test,
            wait(20),
            {"op": "click", "target": "graph.zoom.reset"},
            wait(4),
        )
        # The canvas center is inside the line's multiline editor, which gets
        # first use of the wheel. Zoom over the empty area below the start card.
        _, initial_controls = inspect(c, test)
        x = initial_controls["graph.0.header"]["center"][0]
        y = initial_controls["graph.canvas"]["center"][1]
        run(
            c,
            test,
            {"op": "scroll", "target": [x, y], "delta": [0, math.log(zoom) / 0.0024]},
            wait(70),
            snap("initial"),
        )
        frame, buttons = inspect(c, test)
        assert abs(frame["graph_zoom"] - zoom) < 0.002 and abs(frame["scale"] - dpi) < 0.002, frame
        assert buttons["graph.1.answer.0.grip"]["enabled"]
        assert all(
            buttons[i]["enabled"]
            for i in (
                "graph.play",
                "graph.variables",
                "graph.add.line",
                "graph.find",
                "story.save",
                "graph.fit",
            )
        )
        changed = run(
            c,
            test,
            dict(
                op="drag",
                **{"from": "graph.1.answer.0.grip", "to": "graph.1.answer.1.grip", "frames": 14},
            ),
            wait(20),
            snap("reordered"),
        )
        assert changed["revision"] > frame["revision"]
        assert [a["text"] for a in preview()["choices"]] == ["East", "West"]
        run(
            c,
            test,
            {"op": "hover", "target": "graph.0.out.0"},
            wait(6),
            snap("highlight"),
            dict(op="drag", **{"from": "graph.0.out.0", "to": "graph.2.in", "frames": 16}),
            wait(18),
            snap("link"),
        )
        assert preview()["node_id"] == 2
        run(
            c,
            test,
            {"op": "key", "key": "Ctrl+Z"},
            wait(14),
            {"op": "key", "key": "Ctrl+Z"},
            wait(14),
            snap("undo"),
        )
        assert [a["text"] for a in preview()["choices"]] == ["West", "East"]
        report = c.call("test_end", test_id=test)
        assert report["copy_removed"] and report["changed_tabs"]
        assert (assets / "Graph.dialog").read_bytes() == initial
        after = c.call("dialogue_get", tab_id=t["tab_id"])
        for key in ("nodes", "revision", "dirty"):
            assert after[key] == original[key], (key, original[key], after[key])
        print(f"Graph zoom {zoom:.0%}, scale {dpi:.0%}, links, reorder and undo passed", flush=True)
    c.call("tab_close", **address(t))


def interruption(c, project):
    t = c.call("test_start", path="Graph.dialog")["test_id"]
    f, _ = inspect(c, t)
    job = c.raw(
        "ui_run",
        test_id=t,
        frame_id=f["frame_id"],
        steps=[
            {"op": "press", "target": "graph.1.answer.0.grip"},
            {"op": "wait_for", "target": "nonexistent", "timeout_ms": 14000},
        ],
    )
    assert job["status"] == "accepted", job
    time.sleep(0.15)
    result = c.finish(c.raw("job_cancel", request_id=job["request_id"]))
    assert result["status"] in ("partial", "cancelled"), result
    assert result["error"]["code"] == "cancelled"
    assert c.call("test_end", test_id=t)["copy_removed"]
    state = c.call("editor_state")
    assert not state["busy"]
    t = c.call("tab_open", path="Graph.dialog")
    live = c.call("test_start", mode="live", **address(t))
    test = live["test_id"]
    job = c.raw(
        "ui_run",
        test_id=test,
        frame_id=live["frame_id"],
        steps=[
            {"op": "press", "target": "graph.1.answer.0.grip"},
            {"op": "move", "target": "graph.1.answer.1.grip"},
            {"op": "wait_for", "target": "nonexistent", "timeout_ms": 14000},
        ],
    )
    time.sleep(0.15)
    if os.name == "nt":
        session = next(s for s in c.call("editor_sessions")["sessions"] if s["session_id"] == c.session)
        hwnd = fixture_window(session["pid"])
        # Deliver a manual-input notification to the fixture's own window queue.
        # Do not move the desktop cursor or inject global keyboard/mouse events.
        assert ctypes.windll.user32.PostMessageW(hwnd, 0x0200, 0, 30 | (40 << 16))
        outcome = c.finish(job)
        assert outcome["error"]["code"] == "interrupted", outcome
    else:
        c.finish(c.raw("job_cancel", request_id=job["request_id"]))
    report = c.call("test_end", test_id=test)
    assert report["interrupted"]
    assert c.call("editor_state")["tab"]["revision"] == t["revision"]
    print("Cancellation, interruption and input release passed", flush=True)
