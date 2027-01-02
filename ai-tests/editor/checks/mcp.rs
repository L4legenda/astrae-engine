//! Exercise the actual editor dispatch and the boundaries between asynchronous
//! preflight and commit, without depending on wall-clock sleeps or a GPU.
use super::*;
use crate::checks::project;
use jobs::Jobs;
use std::{fs, sync::Arc};

fn parse(name: &str, args: Value) -> Command {
    Command::parse(name, args).unwrap()
}

pub(super) fn context() -> (tempfile::TempDir, Workspace) {
    let (temp, _) = project();
    let editor = Editor::new(temp.path(), "unused".into()).unwrap();
    (
        temp,
        Workspace {
            editor,
            shell: Default::default(),
            view: Default::default(),
        },
    )
}

fn problem<T>(result: Result<T>) -> String {
    failure(result.err().expect("Expected an error"))
        .error
        .unwrap()
        .code
}

fn jobs() -> Jobs {
    Jobs::new(Arc::new(|| {}))
}

#[test]
fn dataset_creation_opens_a_distinct_document_and_refuses_overwrite() {
    let (_temp, mut work) = context();
    let cmd = parse(
        "asset_create",
        json!({"kind":"dataset","title":"Spells","path":"skills.dataset"}),
    );
    let reply = assets::run(&mut work.editor, &cmd).unwrap();
    assert_eq!(reply.data["kind"], "dataset");
    assert_eq!(reply.data["name"], "Spells");
    assert!(assets::run(&mut work.editor, &cmd).is_err());
    assert_eq!(work.editor.stories.tabs.len(), 1);
}

#[test]
fn command_schemas_match_editor_and_reject_ambiguous_or_untyped_input() {
    let mut names = std::collections::BTreeSet::new();
    for item in api::tools() {
        let name = item["name"].as_str().unwrap().to_owned();
        assert!(names.insert(name.clone()));
        let schema = &item["inputSchema"];
        assert_eq!(schema["type"], "object");
        assert_eq!(schema["additionalProperties"], false);
        assert_eq!(
            schema["properties"].get("session_id").is_some(),
            name != "editor_sessions"
        );
        assert!(Command::parse(&name, json!({"unknown":true})).is_err());
    }
    assert_eq!(names.len(), 34);
    assert!(
        Command::parse(
            "scene_edit",
            json!({"tab_id":1,"expected_revision":1,"ops":[{"op":"add_node","name":"A","bogus":1}]})
        )
        .is_err()
    );
    assert!(
        Command::parse(
            "ui_run",
            json!({"test_id":"t","frame_id":1,"steps":[{"op":"os_command"}]})
        )
        .is_err()
    );
    for invalid in ["/path", "a b", "foo\nbar", "", &"a".repeat(97)] {
        assert!(!api::valid_id(invalid));
    }
}

#[test]
fn ledger_is_bounded_cancel_is_cooperative_and_an_applied_request_stays_applied() {
    let mut q = jobs();
    let cmd = parse("tab_activate", json!({"tab_id":1}));
    assert!(q.begin("same", &cmd).unwrap().is_none());
    assert_eq!(
        q.begin("same", &cmd).unwrap().unwrap().status,
        Status::Accepted
    );
    let changed = parse("tab_activate", json!({"tab_id":2}));
    assert_eq!(problem(q.begin("same", &changed)), "request_conflict");
    let t = q.task("same");
    t.stage("preparing");
    assert_eq!(q.query("same", false).data["stage"], "preparing");
    assert_eq!(q.query("same", true).data["stage"], "cancelling");
    assert!(t.cancelled());
    t.finish(Reply::ok(json!({"actual":true})));
    t.finish(jobs::cancelled());
    assert_eq!(q.query("same", true).data["actual"], true);
    assert_eq!(
        q.begin("same", &cmd).unwrap().unwrap().status,
        Status::Succeeded
    );
    for n in 0..24 {
        q.begin(&format!("p{n}"), &cmd).unwrap();
    }
    assert_eq!(problem(q.begin("overflow", &cmd)), "busy");
    for n in 0..24 {
        q.update(&format!("p{n}"), jobs::cancelled());
    }
    for n in 0..300 {
        let id = format!("q{n}");
        q.begin(&id, &cmd).unwrap();
        q.update(&id, Reply::ok(json!({})));
    }
    assert_eq!(problem(q.begin("same", &cmd)), "unknown_request");
    assert_eq!(
        q.query("unknown", false).error.unwrap().code,
        "unknown_request"
    );
    q.begin("outstanding", &cmd).unwrap();
    let t = q.task("outstanding");
    drop(q);
    assert!(t.cancelled());
}

#[test]
fn analysis_rechecks_drafts_files_and_cancellation_before_any_move() {
    let (_temp, mut work) = context();
    let ed = &mut work.editor;
    let mut queue = jobs();
    let probe = parse("asset_refs", json!({"path":"models/crate.glb"}));
    queue.begin("refs", &probe).unwrap();
    let t = queue.task("refs");
    let analyze = |ed: &Editor, cmd: &Command| {
        assets::Scan::from_editor(ed, cmd)
            .unwrap()
            .unwrap()
            .analyze(&t)
            .unwrap()
    };
    let source = ed.root.join("models/crate.glb");
    let before = fs::read(&source).unwrap();
    let rev = analyze(ed, &probe).publish(ed, &probe).unwrap().data["revision"].clone();
    let cmd = parse(
        "asset_move",
        json!({"from":"models/crate.glb","to":"Moved.glb","expected_asset_revision":rev}),
    );
    let planned = analyze(ed, &cmd);
    ed.tab()
        .insert("Manual edit".into(), None, glam::Vec3::ZERO);
    assert_eq!(problem(planned.publish(ed, &cmd)), "conflict");
    let planned = analyze(ed, &cmd);
    ed.save(0, "Unrelated.scene".into()).unwrap();
    assert_eq!(problem(planned.publish(ed, &cmd)), "conflict");
    let planned = analyze(ed, &cmd);
    fs::write(ed.root.join("external.txt"), b"new").unwrap();
    assert_eq!(problem(planned.publish(ed, &cmd)), "conflict");
    t.cancel();
    let scan = assets::Scan::from_editor(ed, &cmd).unwrap().unwrap();
    assert_eq!(problem(scan.analyze(&t)), "cancelled");
    assert_eq!(fs::read(&source).unwrap(), before);
    assert!(!ed.root.join("Moved.glb").exists());
}

#[test]
fn browser_mcp_pairs_are_one_asset_with_one_revision_and_two_file_effects() {
    use crate::files::pair;
    use astrae_assets::registry;
    let (_temp, mut work) = context();
    let ed = &mut work.editor;
    let root = ed.root.clone();
    let source = "models/crate.glb";
    let target = "Box.glb";
    let game = fs::read(root.join(source)).unwrap();
    let n = u32::from_le_bytes(game[12..16].try_into().unwrap()) as usize;
    let doc = serde_json::from_slice(&game[20..20 + n]).unwrap();
    let mut edit = pair::encode(&game, doc, game.len() - 28 - n, &[]).unwrap();
    let side = root.join("models/crate.editdata");
    fs::write(&side, &edit).unwrap();
    ed.refresh().unwrap();
    let mut queue = jobs();
    let list = parse("asset_list", json!({"folder":"models"}));
    queue.begin("list", &list).unwrap();
    let task = queue.task("list");
    let Command::AssetList(args) = &list else {
        unreachable!()
    };
    let all = assets::list(&root, args, &task).unwrap();
    let entries = all.data["assets"].as_array().unwrap();
    assert!(
        !entries
            .iter()
            .any(|row| row["path"] == "models/crate.editdata")
    );
    let rev = entries.iter().find(|row| row["path"] == source).unwrap()["revision"].clone();
    let run = |ed: &mut Editor, cmd: Command| -> Result<_> {
        assets::Scan::from_editor(ed, &cmd)?
            .unwrap()
            .analyze(&task)?
            .publish(ed, &cmd)
    };
    let move_cmd = |rev: Value| {
        parse(
            "asset_move",
            json!({"from":source,"to":target,"expected_asset_revision":rev}),
        )
    };
    edit.push(b' ');
    fs::write(&side, &edit).unwrap();
    assert_eq!(problem(run(ed, move_cmd(rev.clone()))), "conflict");
    assert!(!root.join(target).exists());
    let refs = |path: &str| parse("asset_refs", json!({"path":path}));
    let new_rev = run(ed, refs(source)).unwrap().data["revision"].clone();
    assert_ne!(rev, new_rev);
    let reply = run(ed, move_cmd(new_rev)).unwrap();
    assert_eq!(
        reply.effects["moved"],
        json!([
            {"from":source,"to":target},{"from":"models/crate.editdata","to":"Box.editdata"}
        ])
    );
    let uid = registry::index(&root)
        .unwrap()
        .uid(target)
        .unwrap()
        .to_owned();
    ed.duplicate_file(std::path::Path::new(target)).unwrap();
    let rev = run(ed, refs(target)).unwrap().data["revision"].clone();
    let trash = || {
        parse(
            "asset_trash",
            json!({"path":target,"expected_asset_revision":rev}),
        )
    };
    ed.add_model(target.into(), glam::Vec3::ZERO).unwrap();
    assert_eq!(problem(run(ed, trash())), "in_use");
    ed.tab().undo();
    let reply = run(ed, trash()).unwrap();
    assert_eq!(reply.effects["trashed"], json!([target, "Box.editdata"]));
    assert!(!root.join("Box.editdata").exists());
    let restore = parse(
        "asset_restore",
        json!({"deletion_id":reply.data["deletion_id"]}),
    );
    let reply = assets::run(ed, &restore).unwrap();
    assert_eq!(
        reply.effects["written_files"],
        json!([target, "Box.editdata"])
    );
    assert_eq!(fs::read(root.join("Box.editdata")).unwrap(), edit);
    assert_eq!(
        registry::index(&root).unwrap().uid(target),
        Some(uid.as_str())
    );
}

#[test]
fn external_save_conflict_and_empty_edit_preserve_history_and_bytes() {
    let (_temp, mut work) = context();
    let ed = &mut work.editor;
    ed.tab().insert("A".into(), None, glam::Vec3::ONE);
    ed.save(0, "Room.scene".into()).unwrap();
    let id = ed.tab().id;
    let rev = ed.tab().draft_revision();
    let count = ed.tab().undo_len();
    let node = ed.tab().document.nodes[0].id;
    let noop = parse(
        "scene_edit",
        json!({"tab_id":id,"expected_revision":rev,"ops":[{"op":"rename","node_id":node,"name":"A"}]}),
    );
    assert_eq!(problem(dispatch(&mut work, &noop, true)), "busy");
    let result = dispatch(&mut work, &noop, false).unwrap();
    assert_eq!(result.data["revision"], rev);
    assert_eq!(work.editor.tab().undo_len(), count);
    let path = work.editor.root.join("Room.scene");
    let mut modified = fs::read(&path).unwrap();
    modified.push(b'\n');
    fs::write(&path, &modified).unwrap();
    let save = parse("tab_save", json!({"tab_id":id,"expected_revision":rev}));
    assert_eq!(problem(dispatch(&mut work, &save, false)), "conflict");
    assert_eq!(fs::read(&path).unwrap(), modified);
}

#[test]
fn scene_preparation_cannot_overwrite_a_new_selection_or_an_intervening_edit() {
    let (_temp, mut work) = context();
    let ed = &mut work.editor;
    let t = ed.tab();
    t.insert("Keep".into(), None, glam::Vec3::ZERO);
    let id = t.document.nodes[0].id;
    let Command::SceneEdit(edit) = parse(
        "scene_edit",
        json!({
            "tab_id":t.id,"expected_revision":t.draft_revision(),
            "ops":[{"op":"rename","node_id":id,"name":"Replace"}],
        }),
    ) else {
        unreachable!()
    };
    let prepare = |ed: &mut Editor| {
        scene::Batch::new(ed, &edit)
            .unwrap()
            .prepare(&edit, None)
            .unwrap()
    };
    let batch = prepare(ed);
    ed.tab()
        .selection
        .replace(Some(crate::selection::Target::Camera));
    assert_eq!(problem(batch.publish(ed, &edit)), "conflict");
    let batch = prepare(ed);
    ed.tab().insert("Manual".into(), None, glam::Vec3::ONE);
    assert_eq!(problem(batch.publish(ed, &edit)), "conflict");
    let t = ed.tab();
    assert_eq!(t.document.nodes[0].name, "Keep");
    assert_eq!(t.document.nodes[1].name, "Manual");
    assert_eq!(t.undo_len(), 2);
}

#[test]
fn reparent_can_keep_local_when_world_pose_would_need_shear() {
    let (_temp, mut work) = context();
    let t = work.editor.tab();
    t.insert("Parent".into(), None, glam::Vec3::ZERO);
    t.insert("Child".into(), None, glam::Vec3::ONE);
    let parent = t.document.nodes[0].id;
    let child = t.document.nodes[1].id;
    let id = t.id;
    let rev = t.draft_revision();
    let edit = |keep| {
        parse(
            "scene_edit",
            json!({
                "tab_id":id,"expected_revision":rev,
                "ops":[
                  {"op":"set_transform","space":"local","node_id":parent,
                   "rotation_degrees":[0,0,45],"scale":[2,1,1]},
                  {"op":"reparent","node_id":child,"position":"inside","target_id":parent,"keep_world":keep}
                ]
            }),
        )
    };
    assert!(dispatch(&mut work, &edit(true), false).is_err());
    assert_eq!(work.editor.tab().draft_revision(), rev);
    assert_eq!(work.editor.tab().document.nodes[1].parent, None);
    dispatch(&mut work, &edit(false), false).unwrap();
    let child = &work.editor.tab().document.nodes[1];
    assert_eq!(child.parent, Some(parent));
    assert_eq!(child.transform.translation, [1.; 3]);
    assert_eq!(work.editor.tab().undo_len(), 3);
}

#[test]
fn paths_and_cursors_stay_inside_one_revision() {
    let (_temp, mut work) = context();
    for path in [
        "../leak",
        "x/../dir",
        "C:\\bad",
        "x/./y",
        "foo:bar",
        "target/ignored",
        ".astrae-engine/asset",
        "a//b",
        "NUL.",
        "NUL.scene",
        "aux",
        "Lpt1.scene",
        "com2.glb",
        "conout$.dialog",
        "foo/",
    ] {
        assert!(assets::checked(&work.editor.root, path).is_err(), "{path}");
    }
    assert!(assets::checked(&work.editor.root, "composition.scene").is_ok());
    let first = page(&[1, 2, 3], "a", None, Some(1)).unwrap();
    assert_eq!(first.0, [1]);
    assert_eq!(
        problem(page(&[1, 2, 3], "b", first.1.as_deref(), Some(1))),
        "conflict"
    );
    let tab = work.editor.tab();
    tab.insert("test".into(), None, glam::Vec3::ZERO);
    let tree = parse("scene_tree", json!({"tab_id":tab.id,"node_id":999}));
    assert!(dispatch(&mut work, &tree, false).is_err());
    let tab = work.editor.tab();
    tab.insert("test2".into(), None, glam::Vec3::ONE);
    let id = tab.id;
    let list = parse("scene_tree", json!({"tab_id":id,"limit":1}));
    let cursor = dispatch(&mut work, &list, false).unwrap().data["next_cursor"].clone();
    assert!(cursor.is_string());
    for mut filter in [json!({"query":"test"}), json!({"parent_id":0})] {
        filter["tab_id"] = json!(id);
        filter["cursor"] = cursor.clone();
        assert_eq!(
            problem(dispatch(&mut work, &parse("scene_tree", filter), false)),
            "conflict"
        );
    }
}

#[test]
fn synthetic_live_input_cannot_close_a_clean_tab_or_write_a_project_file() {
    let (_temp, mut work) = context();
    let ed = &mut work.editor;
    ed.save(0, "Keep.scene".into()).unwrap();
    let before = fs::read(ed.root.join("Keep.scene")).unwrap();
    let ctx = egui::Context::default();
    let mut layout = inspect::Frame::default();
    inspect::begin(true, false);
    ed.ask_close(0);
    assert_eq!(ed.tabs.len(), 1);
    ed.create();
    assert_eq!(ed.tabs.len(), 1);
    assert!(ed.save(0, "Copy.scene".into()).is_err());
    assert!(ed.build_web().is_err());
    use crate::editor::WebOpen;
    for action in [WebOpen::Play, WebOpen::Stats, WebOpen::Folder] {
        assert!(ed.open_web(action).is_err());
    }
    assert!(!ed.building_game());
    assert!(layout.end(&ctx, ed, [1200, 720], 1.).is_some());
    assert!(!inspect::synthetic());
    assert!(!ed.root.join("Copy.scene").exists());
    assert_eq!(fs::read(ed.root.join("Keep.scene")).unwrap(), before);
    assert!(
        layout
            .locate(&api::Aim::Point([450., 320.]), Some(layout.id))
            .is_ok()
    );
    let old = layout.id;
    inspect::begin(true, false);
    layout.end(&ctx, ed, [1400, 720], 1.25);
    assert_eq!(
        problem(layout.locate(&api::Aim::Point([450., 320.]), Some(old))),
        "stale_frame"
    );
}
