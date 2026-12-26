use crate::{editor::Editor, preview::PreviewScene};
use astrae_assets::authoring::{Character, Garment};
use glam::Vec3;
#[path = "../../assets/animated.rs"]
mod model;

pub(crate) fn fixture() -> (tempfile::TempDir, Editor, PreviewScene) {
    let (dir, root) = crate::checks::project();
    std::fs::write(root.join("actor.glb"), model::animated_glb()).unwrap();
    let mut editor = Editor::new(dir.path(), "astrae".into()).unwrap();
    let tab = editor.tab();
    for x in [0., -1.5] {
        tab.insert("Actor".into(), Some("actor.glb".into()), Vec3::X * x);
        tab.document.nodes.last_mut().unwrap().character = Some(Box::new(Character {
            model_scene: 0,
            cloth_physics: false,
            body_inertia: Default::default(),
            hair: Default::default(),
            wardrobe: vec![Garment {
                node: "Hat".into(),
                label: "Hat".into(),
                worn: false,
            }],
        }));
    }
    let mut scene = PreviewScene::default();
    scene.sync_tab(tab, &root, false).unwrap();
    assert!(scene.render_error().is_none(), "{:?}", scene.render_error());
    (dir, editor, scene)
}
