use super::*;
use astrae_assets::authoring::{
    Character, Document, Garment,
    hair::{Group, Parameter, Value},
    native,
};
use astrae_hair_ui::transfer::Outbox;

fn setup() -> Result<(tempfile::TempDir, Editor)> {
    let dir = tempfile::tempdir()?;
    let root = dir.path().join("assets");
    std::fs::create_dir(&root)?;
    let source = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets/crate.glb");
    std::fs::copy(source, root.join("actor.glb"))?;
    let mut editor = Editor::new(dir.path(), PathBuf::from("astrae"))?;
    let mut doc = Document::new("Actor".into());
    let mut node = Node::new(4, "Rig".into(), Some("actor.glb".into()));
    node.character = Some(Box::new(Character {
        model_scene: 0,
        cloth_physics: false,
        body_inertia: Default::default(),
        wardrobe: vec![Garment {
            node: "Hat".into(),
            label: "Hat".into(),
            worn: true,
        }],
        hair: settings(100),
    }));
    doc.nodes.push(node);
    editor.tabs[0] = Tab::new(editor.tabs[0].id, doc, None, None);
    Ok((dir, editor))
}

fn settings(strength: u16) -> Profile {
    let mut group = Group {
        name: "Curls".into(),
        roots: vec!["root".into()],
        ..Default::default()
    };
    group.set(
        Some("root"),
        Parameter::Inertia,
        Some(Value::constant(strength)),
    );
    group.set(None, Parameter::Angle, Some(Parameter::Angle.initial()));
    Profile {
        groups: vec![group],
    }
}

fn actor(tab: &Tab) -> &Character {
    tab.document.nodes[0].character.as_ref().unwrap()
}

fn open(editor: &Editor) -> Result<Session> {
    Session::open(&mut Command::new("preview"), &editor.root, &editor.tabs[0])?.context("session")
}

fn send(session: &mut Session, editor: &mut Editor, strength: u16) -> Result<()> {
    let proposal = Proposal {
        base: session.base.clone(),
        edited: settings(strength),
    };
    receive(
        editor,
        &session.source,
        &mut session.base,
        &mut session.manual,
        proposal,
    )
}

#[test]
fn hair_only_from_an_unsaved_snapshot_targets_launch_tab_undo_redo_and_save() -> Result<()> {
    let (_dir, mut editor) = setup()?;
    let mut session = open(&editor)?;
    assert!(!session.poll(&mut editor));
    assert_eq!(editor.tabs[0].undo_len(), 0);
    let tab = &mut editor.tabs[0];
    let before = tab.document.clone();
    tab.document.nodes[0].character.as_mut().unwrap().wardrobe[0].worn = false;
    tab.checkpoint(before);
    editor.create();
    assert_ne!(editor.active, 0);
    let other = editor.tab().document.clone();
    send(&mut session, &mut editor, 85)?;
    send(&mut session, &mut editor, 35)?;
    send(&mut session, &mut editor, 35)?;
    assert!(editor.tab().document == other);
    let tab = &mut editor.tabs[0];
    assert_eq!(tab.undo_len(), 3);
    assert!(!actor(tab).wardrobe[0].worn);
    assert_eq!(actor(tab).hair, settings(35));
    tab.undo();
    assert_eq!(actor(tab).hair, settings(85));
    tab.undo();
    assert_eq!(actor(tab).hair, settings(100));
    assert!(!actor(tab).wardrobe[0].worn);
    tab.redo();
    tab.redo();
    assert_eq!(actor(tab).hair, settings(35));
    editor.save(0, PathBuf::from("actor.scene"))?;
    let saved = native::open(&editor.root.join("actor.scene"), &editor.root)?;
    let saved = saved.nodes[0].character.as_ref().unwrap();
    assert_eq!(saved.hair, settings(35));
    assert!(!saved.wardrobe[0].worn && !saved.cloth_physics);
    send(&mut session, &mut editor, 55)?;
    assert_eq!(actor(&editor.tabs[0]).hair, settings(55));
    Ok(())
}

#[test]
fn hair_conflicts_survive_the_session_and_require_an_explicit_choice() -> Result<()> {
    let (_dir, mut editor) = setup()?;
    let mut session = open(&editor)?;
    apply(&mut editor.tabs[0], settings(140));
    assert!(send(&mut session, &mut editor, 90).is_err());
    assert!(send(&mut session, &mut editor, 90).is_err());
    assert_eq!(editor.hair_drafts.len(), 1);
    assert_eq!(actor(editor.tab()).hair, settings(140));
    editor.resolve_hair_draft(editor.hair_draft().unwrap(), false)?;
    assert_eq!(actor(editor.tab()).hair, settings(140));
    assert!(send(&mut session, &mut editor, 70).is_err());
    drop(session);
    editor.resolve_hair_draft(editor.hair_draft().unwrap(), true)?;
    assert_eq!(actor(editor.tab()).hair, settings(70));
    editor.tabs[0].undo();
    assert_eq!(actor(editor.tab()).hair, settings(140));
    assert!(editor.hair_draft().is_none());
    Ok(())
}

#[test]
fn hair_never_applies_to_reopened_tab_changed_model_or_external_revision() -> Result<()> {
    let (_dir, mut editor) = setup()?;
    editor.save(0, "actor.scene".into())?;
    let mut session = open(&editor)?;
    let original = editor.tabs[0].id;
    editor.tabs[0].id += 100;
    assert!(send(&mut session, &mut editor, 60).is_err());
    assert_eq!(actor(editor.tab()).hair, settings(100));
    editor.tabs[0].id = original;
    editor.tabs[0].document.nodes[0]
        .character
        .as_mut()
        .unwrap()
        .model_scene = 2;
    assert!(send(&mut session, &mut editor, 65).is_err());
    assert!(editor.hair_draft().is_none());
    editor.tabs[0].document.nodes[0]
        .character
        .as_mut()
        .unwrap()
        .model_scene = 0;
    std::fs::write(editor.root.join("actor.scene"), b"external change")?;
    assert!(send(&mut session, &mut editor, 70).is_err());
    assert!(
        editor
            .resolve_hair_draft(editor.hair_draft().unwrap(), true)
            .is_err()
    );
    assert_eq!(actor(editor.tab()).hair, settings(100));
    assert_eq!(editor.hair_drafts.len(), 3);
    Ok(())
}

// Run the current test binary as a separate, short-lived player. The parent
// waits for exit before polling, simulating closing F5 on the button frame.
#[test]
fn hair_preview_last_message_survives_real_process_exit() -> Result<()> {
    const CHILD: &str = "ASTRAE_TEST_HAIR_SENDER";
    if std::env::var_os(CHILD).is_some() {
        let mut outbox = Outbox::connect().context("preview connection")?;
        assert!(outbox.initial_selection(&settings(100)).is_some());
        return outbox.send(&settings(100), &settings(48));
    }
    let (_dir, mut editor) = setup()?;
    let mut layout = astrae_assets::authoring::hair::Layout::default();
    layout.joints.insert("root".into(), vec![3, 5]);
    layout.samples.insert("root".into(), vec![0., 1.]);
    let mut frame = egui::Context::default().run_ui(Default::default(), |ui| {
        let edit = astrae_hair_ui::show(ui, &mut settings(100), &layout, None);
        editor.tab().hair_highlight = Some((4, edit.highlight.unwrap()));
    });
    frame.textures_delta.clear();
    assert!(editor.tab().hair_highlight().is_some());
    assert_eq!(editor.tab().undo_len(), 0);
    let mut child = Command::new(std::env::current_exe()?);
    child
        .env(CHILD, "1")
        .arg("hair_preview_last_message_survives_real_process_exit");
    let mut session = Session::open(&mut child, &editor.root, &editor.tabs[0])?.unwrap();
    assert!(child.status()?.success());
    assert!(session.poll(&mut editor));
    assert!(!session.poll(&mut editor));
    assert_eq!(actor(editor.tab()).hair, settings(48));
    assert_eq!(editor.tab().undo_len(), 1);
    Ok(())
}
