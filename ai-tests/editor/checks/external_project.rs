//! Editor smoke test inputs. With no external project, generate a small textured
//! scene and dialogue in a temporary directory. Tests never edit the source.
use std::{
    fs,
    path::{Path, PathBuf},
};

use crate::documents::Content;
use crate::project_manifest::{FILE_NAME, Manifest};
use astrae_assets::authoring::{Document, Node, native, relative_asset};
use astrae_dialogue::NodeKind;

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Cases {
    pub scenes: Vec<String>,
    #[serde(default)]
    pub models: Vec<String>,
    #[serde(default)]
    pub min_dialogues: usize,
    #[serde(default)]
    pub min_characters: usize,
    #[serde(default)]
    pub min_cool_pixels: usize,
    #[serde(default)]
    pub require_probe: bool,
}

pub(crate) struct Fixture {
    pub root: PathBuf,
    pub extension: Option<String>,
    pub cases: Cases,
    _temporary: Option<tempfile::TempDir>,
}

pub(crate) fn fixture() -> Fixture {
    let Some(dir) = std::env::var_os("ASTRAE_TEST_PROJECT") else {
        return sample();
    };
    let dir = PathBuf::from(dir)
        .canonicalize()
        .expect("ASTRAE_TEST_PROJECT directory");
    let project = Manifest::read(&dir.join(FILE_NAME)).expect("test project manifest");
    let root = dir.join(project.asset_root).canonicalize().unwrap();
    assert!(root.starts_with(&dir));
    let cases: Cases = serde_json::from_slice(
        &fs::read(dir.join("tests/editor.json")).expect("test cases in tests/editor.json"),
    )
    .unwrap();
    assert!(
        !cases.scenes.is_empty(),
        "provide a textured scene in tests/editor.json"
    );
    for file in cases.scenes.iter().chain(&cases.models) {
        assert!(relative_asset(Path::new(file)));
        assert!(root.join(file).canonicalize().unwrap().starts_with(&root));
    }
    Fixture {
        root,
        extension: project.game,
        cases,
        _temporary: None,
    }
}

fn sample() -> Fixture {
    let (dir, root) = super::project();
    let image = root.join("swatch.png");
    image::RgbaImage::from_fn(32, 32, |x, y| {
        if (x / 8 + y / 8) % 2 == 0 {
            image::Rgba([25, 190, 152, 255])
        } else {
            image::Rgba([210, 85, 20, 255])
        }
    })
    .save(&image)
    .unwrap();
    let pixels = crate::editor::images::decode_rgba(&image, [32, 32]).unwrap();
    let model = "models/panel.glb";
    fs::write(
        root.join(model),
        crate::view::image_reference::plane(pixels).unwrap(),
    )
    .unwrap();
    let mut scene = Document::new("Sample".into());
    scene
        .nodes
        .push(Node::new(1, "Panel".into(), Some(model.into())));
    let file = "panel.scene";
    fs::write(root.join(file), native::save(&scene, true).unwrap().0).unwrap();
    let folder = Path::new("dialogue");
    fs::create_dir(root.join(folder)).unwrap();
    let character = astrae_dialogue::create(&root, folder, true).unwrap();
    let path = astrae_dialogue::create(&root, folder, false).unwrap();
    let mut graph = astrae_dialogue::Dialogue::new("Demo".into());
    let line = graph.add(NodeKind::Line, 0);
    let node = graph.node_mut(line).unwrap();
    node.text = "Начало".into();
    node.speaker = Some(character.to_string_lossy().replace('\\', "/"));
    graph.add(NodeKind::End, line);
    graph.extensions.insert(
        "sample".into(),
        serde_json::json!({"lines":{"1":{"id":"start"}}}),
    );
    Content::Dialogue(graph).save(&root, &path).unwrap();
    Fixture {
        root,
        extension: Some("sample".into()),
        cases: Cases {
            scenes: vec![file.into()],
            models: vec![model.into()],
            min_dialogues: 1,
            min_characters: 1,
            min_cool_pixels: 100,
            require_probe: false,
        },
        _temporary: Some(dir),
    }
}
