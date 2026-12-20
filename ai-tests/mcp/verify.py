r"""End-to-end acceptance suite. All output goes into a new directory outside the repo.

python ai-tests/mcp/verify.py G:\Astrae-Editor-Checks\mcp\target\release G:\Astrae-Editor-Checks\mcp\acceptance
"""

from __future__ import annotations

import argparse
import json
import os
import shutil
import time
from pathlib import Path

from client import REPO, Client, checksums, editor, sandbox
from visual import controls, graph, interruption, lower_fixture

SUFFIX = ".exe" if os.name == "nt" else ""


def legacy(binary, root, project, env):
    c = Client(binary, None, env)
    try:
        script = root / "steps.json"
        script.write_text('[{"ticks":2,"keys":["W"]}]', encoding="utf8")
        calls = {
            "scene_list": {"dir": str(project)},
            "scene_open": {"path": str(project / "assets/main.scene"), "width": 96, "height": 96},
            "scene_state": {},
            "camera_set": {"position": [0, 1, 5], "yaw_degrees": 10},
            "input": {"keys": ["W"], "ticks": 2},
            "step": {"ticks": 1},
            "run_script": {"path": str(script), "out": str(root / "shots")},
            "screenshot": {"path": str(project / "assets/avatar.png")},
        }
        assert set(calls) == c.schemas.keys()
        for tool, args in calls.items():
            reply = c.rpc("tools/call", {"name": tool, "arguments": args})
            assert not reply["isError"], (tool, reply)
        assert (project / "assets/avatar.png").read_bytes().startswith(b"\x89PNG")
    finally:
        c.close()


def addr(t):
    return {"tab_id": t["tab_id"], "expected_revision": t["revision"]}


def move(c, old, new):
    version = c.call("asset_refs", path=old)["revision"]
    return c.call("asset_move", **{"from": old, "to": new, "expected_asset_revision": version})


def sessions(c, exe, project, env):
    one = c.session
    with editor(exe, project, env) as second:
        two = c.wait_for_editor(second)
        assert two != one
        assert {one, two} <= {s["session_id"] for s in c.call("editor_sessions")["sessions"]}
        t = c.call("editor_state")["tab"]
        c.call("scene_select", **addr(t), targets=["camera"])
        assert c.call("editor_state")["tab"]["selection"] == ["camera"]
        c.session = one
        assert c.call("editor_state")["tab"]["selection"] == []
    c.fails("editor_state", session_id=two)
    c.fails("editor_state", "wrong_session", session_id="00000000000000000000000000000000")
    assert len(c.call("editor_sessions")["sessions"]) == 1


def scenes(c, assets):
    original = c.call("editor_state")["tab"]
    assert original["path"] == "main.scene"
    assert not original["dirty"] and not original["requires_save_as"]
    assert c.call("tab_open", path="main.scene") == original
    page = c.call("asset_list", limit=2)
    next_page = c.call("asset_list", limit=2, cursor=page["next_cursor"])
    assert page["revision"] == next_page["revision"]
    assert {item["path"] for item in page["assets"]}.isdisjoint(
        item["path"] for item in next_page["assets"]
    )
    c.fails("asset_list", "conflict", cursor=page["next_cursor"], query="fbx")
    c.fails("asset_create", path="../leak.scene", kind="scene")
    c.fails("asset_create", path="NUL.scene", kind="scene")
    c.fails("asset_create", path=".astrae-engine/trash", kind="folder")
    c.fails("asset_create", path="C:/leak.scene", kind="scene")
    c.fails("asset_list", folder="..")
    c.fails("asset_refs", path="../project.astraengine")
    assert not (assets.parent / "leak.scene").exists()
    t = c.call("asset_create", kind="scene", path="Room.scene")
    c.fails("asset_list", "conflict", cursor=page["next_cursor"])
    room = assets / t["path"]
    initial = room.read_bytes()
    uid = json.loads(initial)["id"]
    c.fails("asset_create", "name_conflict", kind="scene", path=t["path"])
    i = t["tab_id"]
    ops = [
        {"op": "add_model", "path": "crate.glb", "position": [0, 0.5, 2]},
        {"op": "add_node", "name": "Pivot", "position": [2, 0, 0]},
        {"op": "add_light", "kind": "point", "name": "Lamp", "position": [0, 3, 0]},
        {"op": "add_camera", "name": "Camera", "position": [0, 2, 6]},
        {"op": "add_model", "path": "triangle.fbx", "position": [-1, 0, 0]},
    ]
    c.fails("scene_edit", **addr(t), ops=[ops[0], {"op": "delete", "node_id": 999}])
    assert c.call("editor_state")["tab"] == t
    arg = dict(**addr(t), request_id="atomic-batch", ops=ops)
    t = c.call("scene_edit", **arg)
    assert c.call("scene_edit", **arg) == t
    c.fails("scene_edit", "request_conflict", **addr(t), request_id="atomic-batch", ops=ops[:1])
    c.fails("scene_edit", "conflict", tab_id=i, expected_revision=arg["expected_revision"], ops=ops)
    assert room.read_bytes() == initial
    assert c.call("tab_open", path="Room.scene")["dirty"]
    model, parent, light, cam, fbx = t["created_nodes"]
    page = c.call("scene_tree", tab_id=i, limit=1)
    assert page["next_cursor"]
    c.fails("scene_tree", "conflict", tab_id=i, parent_id=0, cursor=page["next_cursor"])
    t = c.call("tab_history", **addr(t), action="undo")
    assert not t["dirty"] and not t["undo"] and c.call("scene_tree", tab_id=i)["total"] == 0
    t = c.call("tab_history", **addr(t), action="redo")
    assert t["dirty"] and c.call("scene_tree", tab_id=i)["total"] == 5
    t = c.call(
        "scene_edit",
        **addr(t),
        ops=[
            {"op": "reparent", "node_id": model, "position": "inside", "target_id": parent},
            {"op": "reparent", "node_id": fbx, "position": "before", "target_id": model},
            {"op": "set_light", "node_id": light, "intensity": 3.0, "color": [1.0, 0.4, 0.1]},
            {"op": "set_camera", "node_id": cam, "active": True, "fov_degrees": 64.0},
            {"op": "set_environment", "ambient": 0.4},
            {"op": "set_visibility", "node_id": parent, "visible": False},
        ],
    )
    child = c.call("scene_tree", tab_id=i, node_id=model)["nodes"][0]
    assert child["world_position"] == [0, 0.5, 2] and child["parent"] == parent
    assert child["visible"] and not child["effective_visible"]
    assert [n["id"] for n in c.call("scene_tree", tab_id=i, parent_id=parent)["nodes"]] == [fbx, model]
    c.fails(
        "scene_edit",
        **addr(t),
        ops=[{"op": "reparent", "node_id": parent, "position": "inside", "target_id": model}],
    )
    t = c.call(
        "scene_edit",
        **addr(t),
        ops=[
            {"op": "set_visibility", "node_id": parent, "visible": True},
            {"op": "set_transform", "node_id": model, "space": "world", "translation": [0, 0.5, 1.25]},
            {"op": "set_transform", "node_id": fbx, "space": "local", "scale": [0.7, 0.9, 0.5]},
        ],
    )
    selected = c.call("scene_select", **addr(t), targets=[model], focus=True)
    assert selected["selection"] == [model] and selected["revision"] == t["revision"]
    assert c.call("scene_tree", tab_id=i, node_id=model)["nodes"][0]["selected"]
    view = c.call("scene_view", tab_id=i, mode="rendered", target=[0, 0, 0], position=[1, 3, 6])
    assert view["mode"] == "rendered" and all(
        abs(a - b) < 0.001 for a, b in zip(view["position"], [1, 3, 6], strict=True)
    )
    for bad in ("scene_view", "scene_tree", "scene_play"):
        c.fails(bad, tab_id=999, **({"action": "start"} if bad == "scene_play" else {}))
    try:
        played = c.call("scene_play", **addr(t), action="start")
        # F5 prepares assets asynchronously before starting the scene snapshot.
        deadline = time.monotonic() + 20
        while not played["playing"] or played.get("preparing"):
            if played.get("preparing"):
                assert played["playing"] and played["source"] == "snapshot", played
                assert played["revision"] == t["revision"] and played["tab_id"] == i, played
            assert time.monotonic() < deadline, f"F5 asset build timed out: {played}"
            time.sleep(0.1)
            played = c.call("scene_play", **addr(t), action="status")
        assert played["playing"] and played["source"] == "snapshot", played
        assert played["revision"] == t["revision"] and played["tab_id"] == i, played
        time.sleep(0.6)
        assert c.call("scene_play", tab_id=i, action="status")["playing"]
    finally:
        assert not c.call("scene_play", tab_id=i, action="stop")["playing"]
    assert room.read_bytes() == initial
    t = c.call("tab_save", **addr(t))
    body = json.loads(room.read_bytes())
    assert not t["dirty"] and body["id"] == uid
    c.call("tab_close", **addr(t))
    body["entities"][0].setdefault("components", {})["test.opaque"] = {"text": "keep", "value": 123}
    room.write_text(json.dumps(body), encoding="utf8")
    t = c.call("tab_open", path="Room.scene")
    first = next(n for n in c.call("scene_tree", tab_id=t["tab_id"])["nodes"] if n["name"] == "crate")
    t = c.call("scene_edit", **addr(t), ops=[{"op": "rename", "node_id": first["id"], "name": "Box"}])
    t = c.call("tab_save", **addr(t))
    body = json.loads(room.read_bytes())
    assert body["id"] == uid and body["entities"][0]["components"]["test.opaque"]["value"] == 123
    c.call("asset_create", kind="folder", path="models")
    c.fails(
        "asset_move",
        "conflict",
        **{"from": "crate.glb", "to": "models/box.glb", "expected_asset_revision": "stale"},
    )
    moved = move(c, "crate.glb", "models/box.glb")
    assert (
        moved["references"]
        and (assets / "models/box.glb").exists()
        and not (assets / "crate.glb").exists()
    )
    assert "models/box.glb" in room.read_text(encoding="utf8")
    meshes = {
        o["path"].replace("\\", "/")
        for o in json.loads((assets / "main.scene").read_bytes())["resources"].values()
    }
    assert "models/box.glb" in meshes and "crate.glb" not in meshes
    nodes = c.call("scene_tree", tab_id=t["tab_id"])["nodes"]
    assert any(n.get("mesh", "").replace("\\", "/") == "models/box.glb" for n in nodes if n.get("mesh"))
    folder = move(c, "models", "geometry")
    assert folder["references"] and (assets / "geometry/box.glb").is_file()
    assert not (assets / "models").exists()
    for path in (room, assets / "main.scene"):
        content = path.read_text(encoding="utf8").replace("\\\\", "/")
        assert "geometry/box.glb" in content and "models/box.glb" not in content
    for which in (original, t):
        open_nodes = c.call("scene_tree", tab_id=which["tab_id"])["nodes"]
        assert any(
            n.get("mesh", "").replace("\\", "/") == "geometry/box.glb"
            for n in open_nodes
            if n.get("mesh")
        )
    c.call("tab_activate", tab_id=original["tab_id"])
    c.fails("tab_activate", "tab_closed", tab_id=987654)
    c.fails("tab_open", path="missing.scene")
    c.fails("scene_select", tab_id=original["tab_id"], expected_revision=0, targets=[])
    return t["tab_id"]


def trash(c, assets):
    t = c.call("asset_create", kind="dialogue", path="Temporary.dialog")
    before = (assets / t["path"]).read_bytes()
    info = c.call("asset_refs", path=t["path"])
    args = {"path": t["path"], "expected_asset_revision": info["revision"]}
    c.fails("asset_trash", "in_use", **args)
    c.call("tab_close", **addr(t))
    c.fails("asset_trash", "conflict", path=t["path"], expected_asset_revision="stale")
    result = c.call("asset_trash", **args, request_id="trash-once")
    assert not (assets / t["path"]).exists()
    assert c.call("asset_trash", **args, request_id="trash-once") == result
    c.fails("asset_restore", "conflict", deletion_id="bad-id")
    temporary = assets / t["path"]
    temporary.write_bytes(b"new")
    c.fails("asset_restore", "name_conflict", deletion_id=result["deletion_id"])
    assert temporary.read_bytes() == b"new"
    temporary.unlink()
    c.call("asset_restore", deletion_id=result["deletion_id"])
    assert temporary.read_bytes() == before


def stories(c, assets):
    revision = c.call("variable_list")["catalog_revision"]
    first = c.call("variable_create", name="permit", default=False, expected_catalog_revision=revision)
    flag = first["variable_id"]
    c.fails(
        "variable_create", "conflict", name="stale", default=False, expected_catalog_revision=revision
    )
    second = c.call(
        "variable_create", name="level", default=0, expected_catalog_revision=first["catalog_revision"]
    )
    number = second["variable_id"]
    c.fails(
        "variable_save",
        variable_id=number,
        expected_catalog_revision=second["catalog_revision"],
        default=True,
    )
    c.call(
        "variable_save",
        variable_id=number,
        expected_catalog_revision=second["catalog_revision"],
        default=1,
    )
    assert c.call("variable_list", query="LEVEL")["variables"][0]["default"] == 1
    catalogue = (assets / ".dialogue-variables.json").read_bytes()
    person = c.call("asset_create", kind="character", path="Ada.dcharacter")
    person = c.call(
        "character_edit",
        **addr(person),
        ops=[
            {"op": "set_description", "description": "Portrait fixture"},
            {"op": "add_portrait", "path": "avatar.png", "label": "Default"},
        ],
    )
    person = c.call("tab_save", **addr(person))
    assert c.call("character_get", tab_id=person["tab_id"])["portraits"][0]["path"] == "avatar.png"
    # Changing an unused index is allowed and still forms exactly one history item.
    extra = c.call("character_edit", **addr(person), ops=[{"op": "delete_portrait", "index": 0}])
    assert not c.call("character_get", tab_id=extra["tab_id"])["portraits"]
    person = c.call("tab_history", **addr(extra), action="undo")
    assert not person["dirty"]
    picture = c.call("asset_refs", path="avatar.png")
    c.fails("asset_trash", "in_use", path="avatar.png", expected_asset_revision=picture["revision"])
    linked = c.call("asset_create", kind="dialogue", path="Linked.dialog")
    linked = c.call(
        "dialogue_edit",
        **addr(linked),
        ops=[
            {
                "op": "add_node",
                "kind": "line",
                "key": "outside",
                "position": [450, 160],
                "text": "Outside",
            },
            {"op": "link", "node_id": 0, "target": "outside"},
            {"op": "add_node", "kind": "end", "key": "end", "position": [880, 160]},
            {"op": "link", "node_id": "outside", "target": "end"},
        ],
    )
    c.call("tab_save", **addr(linked))
    t = c.call("asset_create", kind="dialogue", path="Gate.dialog")
    c.fails(
        "dialogue_edit",
        **addr(t),
        ops=[{"op": "set_title", "title": "No"}, {"op": "delete_node", "node_id": 0}],
    )
    assert c.call("editor_state")["tab"] == t

    def condition(key, op, val):
        return {"rules": [{"variable": key, "operator": op, "value": val}]}

    t = c.call(
        "dialogue_edit",
        **addr(t),
        ops=[
            {
                "op": "add_node",
                "key": "gate",
                "kind": "line",
                "position": [420, 180],
                "text": "Which way?",
            },
            {"op": "set_speaker", "node_id": "gate", "speaker": "Ada.dcharacter", "portrait": 0},
            {"op": "link", "node_id": 0, "target": "gate"},
            {
                "op": "add_node",
                "key": "closed",
                "kind": "line",
                "position": [420, 800],
                "text": "Closed",
            },
            {"op": "add_node", "key": "end", "kind": "end", "position": [900, 720]},
            {"op": "link", "node_id": "closed", "target": "end"},
            {"op": "set_condition", "node_id": "gate", "condition": condition(flag, "eq", True)},
            {"op": "link", "node_id": "gate", "otherwise": True, "target": "closed"},
            {"op": "add_answer", "node_id": "gate", "key": "bye", "text": "Goodbye"},
            {"op": "add_answer", "node_id": "gate", "key": "next", "text": "Continue"},
            {
                "op": "set_condition",
                "node_id": "gate",
                "answer": "next",
                "condition": condition(number, "ge", 3),
            },
            {"op": "move_answer", "node_id": "gate", "answer": "next", "to": 0},
            {"op": "link", "node_id": "gate", "answer": "next", "dialogue": "Linked.dialog"},
            {"op": "link", "node_id": "gate", "answer": "bye", "target": "end"},
        ],
    )
    i, line = t["tab_id"], t["created"]["gate"]
    graph = c.call("dialogue_get", tab_id=i, node_id=line)["nodes"][0]
    assert graph["choices"][0]["condition"]["rules"][0]["variable"] == number
    assert graph["choices"][0]["text"] == "Continue"
    assert c.call("dialogue_validate", tab_id=i)["graphs"] == 2
    c.fails("character_edit", "in_use", **addr(person), ops=[{"op": "delete_portrait", "index": 0}])
    t = c.call("tab_save", **addr(t))
    before = (assets / "Gate.dialog").read_bytes()
    t = c.call(
        "dialogue_edit",
        **addr(t),
        ops=[
            {"op": "add_answer", "node_id": line, "key": "third", "text": "Third"},
            {"op": "link", "node_id": line, "answer": "third", "target": graph["choices"][1]["target"]},
        ],
    )
    person = c.call("character_edit", **addr(person), ops=[{"op": "set_name", "name": "Ada Draft"}])
    c.fails("dialogue_get", tab_id=person["tab_id"])
    c.fails("character_get", tab_id=i)
    c.fails("dialogue_validate", tab_id=i, path="Gate.dialog")
    c.fails("tab_history", tab_id=i, expected_revision=0, action="undo")
    assert c.call("tab_activate", tab_id=i)["dirty"]
    for mode, expected in (("saved", 2), ("live", 3)):
        start = c.call(
            "test_start",
            **({"path": "Gate.dialog"} if mode == "saved" else {"mode": "live", **addr(t)}),
        )
        test = start["test_id"]
        if mode == "saved":
            assert any(tab["tab_id"] == i for tab in start["excluded_drafts"])
        val = c.call("dialogue_validate", test_id=test, path="Gate.dialog")
        assert val["valid"], val

        def show(action, *, test=test, **fields):
            return c.call("dialogue_preview", test_id=test, action=action, **fields)

        assert show("start")["text"] == "Closed"
        assert show("advance")["node_id"] == graph["choices"][1]["target"]
        assert len(show("restart", values={flag: True, number: 1})["choices"]) == expected - 1
        state = show("restart", values={flag: True, number: 4})
        assert len(state["choices"]) == expected and state["portrait"] == "avatar.png", state
        assert state["speaker"] == ("Ada Draft" if mode == "live" else "Ada"), state
        assert len(c.call("ui_inspect", test_id=test, area="preview")["elements"]) >= expected
        c.call("capture", test_id=test, target="window", after_frame=state["frame_id"])
        answer = state["choices"][0]["choice_id"]
        linked_state = show("choose", choice_id=answer)
        assert linked_state["text"] == "Outside" and linked_state["path"] == "Linked.dialog"
        c.fails("dialogue_preview", "stale_choice", test_id=test, action="choose", choice_id=answer)
        assert show("state")["text"] == "Outside"
        show("stop")
        report = c.call("test_end", test_id=test)
        assert Path(report["report"]).is_file()
        if mode == "saved":
            assert report["copy_removed"] and not list(Path(report["directory"]).glob("copy-*"))
    assert (assets / "Gate.dialog").read_bytes() == before
    assert (assets / ".dialogue-variables.json").read_bytes() == catalogue
    assert c.call("editor_state")["tab"]["revision"] == t["revision"]
    # Saving during a background run affects the next copy, never the running one.
    # Only the dialogue is saved here. The speaker's rename is still a draft.
    for expected in (2, 3):
        test = c.call("test_start", path="Gate.dialog")["test_id"]
        if expected == 2:
            t = c.call("tab_save", **addr(t))
            assert not t["dirty"] and (assets / "Gate.dialog").read_bytes() != before
        state = c.call("dialogue_preview", test_id=test, action="start", values={flag: True, number: 4})
        assert len(state["choices"]) == expected and state["speaker"] == "Ada", state
        assert c.call("test_end", test_id=test)["copy_removed"]
    c.call("tab_close", **addr(t))
    person = c.call("tab_save", **addr(person))
    assert person["path"] == "Ada Draft.dcharacter"
    assert b"Ada Draft.dcharacter" in (assets / "Gate.dialog").read_bytes()


def loss_of_client(c, exe, process, project, env):
    """A crashing stdio process must not strand a gesture or a copy in the editor."""
    before = checksums(project)
    for mode in ("saved", "live"):
        owner = Client(exe, project, env)
        try:
            owner.wait_for_editor(process)
            tab = owner.call("editor_state")["tab"]
            params = {"path": "Graph.dialog"} if mode == "saved" else {"mode": mode, **addr(tab)}
            info = owner.call("test_start", **params)
            assert len(c.call("editor_sessions")["sessions"]) == 1
            test = info["test_id"]
            c.fails("ui_inspect", "test_closed", test_id=test)
            job = owner.raw(
                "ui_run",
                test_id=test,
                frame_id=info["frame_id"],
                steps=[
                    {"op": "press", "target": "graph.1.answer.0.grip"},
                    {"op": "wait_for", "target": "never", "timeout_ms": 14000},
                ],
            )
            assert job["status"] == "accepted"
            time.sleep(0.12)
            owner.process.kill()
            owner.process.wait(timeout=8)
        finally:
            owner.close()
        result_path = Path(info["directory"]) / "report.json"
        deadline = time.monotonic() + 10
        while time.monotonic() < deadline:
            if mode == "saved" and result_path.is_file():
                # The shared report must never advertise success between the
                # worker finishing and the supervisor confirming cleanup.
                published = json.loads(result_path.read_bytes())
                assert published["copy_removed"] and published["status"] == "cancelled", published
                assert published["reason"] == "disconnect", published
            state = c.call("editor_state")
            if not state["busy"] and not state["tests"]:
                break
            time.sleep(0.075)
        assert not state["busy"] and not state["tests"], state
        assert state["tab"] == tab
        report = json.loads(result_path.read_bytes())
        assert report["reason"] == "disconnect", report
        if mode == "saved":
            assert report["copy_removed"]
        assert not list(Path(info["directory"]).glob("copy-*"))
        assert checksums(project) == before
    print("Live and saved clients crashed, both sessions cleaned up and project unchanged", flush=True)


def cancel_copy(c, project):
    # Make copying long enough to cancel before a worker is launched, including
    # on machines with a fast filesystem. This file belongs only to the fixture.
    blob = project / "assets" / "cancel-copy.bin"
    with blob.open("xb") as target:
        target.truncate(64 * 1024 * 1024)
    try:
        before = c.call("editor_state")["tabs"]
        start = c.raw("test_start", path="Room.scene")
        assert start["status"] == "accepted", start
        job = start["request_id"]
        result = c.finish(c.raw("job_cancel", request_id=job))
        assert result["status"] == "cancelled", result
        data = result["data"]
        assert data["start_request_id"] == job and data["session_id"] == c.session
        report = json.loads(Path(data["report"]).read_bytes())
        assert report["interrupted"] and report["status"] == "cancelled" and report["copy_removed"]
        assert not list(Path(report["directory"]).glob("copy-*"))
        assert c.call("editor_state")["tabs"] == before
    finally:
        blob.unlink()
    print("Cancelled snapshot reported and cleaned up", flush=True)


def legacy_scene_import(c, assets):
    settings = json.loads((assets / "main.scene").read_bytes())["settings"]
    source = assets / "scene.json"
    original = json.dumps({
        "version": 1,
        "camera": settings["astrae.camera.v1"],
        "light": settings["astrae.directional_light.v1"],
        "objects": [],
    }).encode()
    source.write_bytes(original)
    imported = c.call("tab_open", path=source.name)
    assert imported["requires_save_as"] and imported["dirty"]
    c.fails("tab_save", "save_as_required", **addr(imported))
    c.fails("tab_close", "unsaved_changes", **addr(imported))
    saved = c.call("tab_save", path="Imported.scene", **addr(imported))
    assert not saved["requires_save_as"] and source.read_bytes() == original
    assert json.loads((assets / "Imported.scene").read_bytes())["format"] == "bevy_scene"
    c.call("tab_close", **addr(saved))


def invalid_scene(c, project):
    assets = project / "assets"
    source = json.loads((assets / "main.scene").read_bytes())
    model = source["resources"][source["entities"][0]["model"]]
    model["path"] = "absent.glb"
    model.pop("uid", None)
    bad = assets / "Broken.scene"
    bad.write_text(json.dumps(source), encoding="utf8")
    before = checksums(project)
    failed = c.fails("test_start", path=bad.name)
    assert failed["error"]["code"] == "dependency_unavailable", failed
    assert failed["data"]["copy_removed"] and "absent.glb" in failed["error"]["message"]
    report = json.loads(Path(failed["data"]["report"]).read_bytes())
    assert report["session_id"] == c.session and report["status"] == "failed" and report["interrupted"]
    assert report["path"] == bad.name and report["copy_removed"]
    assert report["start_request_id"] == failed["request_id"] and report["disk_revision"]
    assert checksums(project) == before
    assert not c.call("editor_state")["tests"]
    print("Missing saved dependency was reported and test copy removed", flush=True)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("bin", type=Path)
    parser.add_argument("out", type=Path)
    args = parser.parse_args()
    root = args.out.resolve()
    project, env = sandbox(root)
    assets = project / "assets"
    shutil.copyfile(REPO / "crates/assets/tests/fixtures/triangle.fbx", assets / "triangle.fbx")
    exe = args.bin.resolve() / ("astrae-editor" + SUFFIX)
    server = args.bin.resolve() / ("astrae-mcp" + SUFFIX)
    legacy(server, root, project, env)
    print("8 standalone tools passed", flush=True)
    with editor(exe, project, env) as process:
        c = Client(server, project, env)
        try:
            c.wait_for_editor(process)
            sessions(c, exe, project, env)
            lower_fixture(process.pid)
            print("Session isolation passed", flush=True)
            room = scenes(c, assets)
            trash(c, assets)
            print("Scenes, history, F5, asset references, trash and restore passed", flush=True)
            stories(c, assets)
            print("Linked dialogue, variables, portraits, saved vs live passed", flush=True)
            lower_fixture(process.pid)
            controls(c, project, env, process, room)
            graph(c, assets)
            interruption(c, project)
            loss_of_client(c, server, process, project, env)
            cancel_copy(c, project)
            legacy_scene_import(c, assets)
            invalid_scene(c, project)
            assert set(c.calls) == c.schemas.keys(), set(c.schemas) - set(c.calls)
            print("All 34 editor tools + 8 standalone tools passed", flush=True)
        finally:
            c.close()
            (root / "calls.json").write_text(
                json.dumps(c.log, indent=2, ensure_ascii=False), encoding="utf8"
            )
            (root / "coverage.json").write_text(json.dumps(c.calls, indent=2), encoding="utf8")


if __name__ == "__main__":
    main()
