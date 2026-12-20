use super::*;
use serde_json::{Value, json};
use std::{collections::BTreeSet, fs};

struct Fixture {
    _temp: tempfile::TempDir,
    root: PathBuf,
    file: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let project = temp.path().canonicalize().unwrap();
        let root = project.join("content/library");
        fs::create_dir_all(root.join("set/parts")).unwrap();
        fs::write(
            project.join("project.astraengine"),
            br#"{"version":1,"asset_root":"content/library"}"#,
        )
        .unwrap();
        let file = root.join("set/parts/Panel.fbx");
        fs::write(
            &file,
            include_bytes!("../../../../../ai-tests/assets/panel.fbx"),
        )
        .unwrap();
        Self {
            _temp: temp,
            root,
            file,
        }
    }

    fn json(&self, name: &str, data: Value) -> PathBuf {
        let path = self.root.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, serde_json::to_vec(&data).unwrap()).unwrap();
        path
    }

    fn material<'a>(&self, assets: &'a mut Assets) -> &'a PbrMaterial {
        let id = assets.load_model(&self.file).unwrap();
        let primitive = assets
            .model(id)
            .nodes
            .iter()
            .flat_map(|n| &n.primitives)
            .next()
            .unwrap();
        assets.pbr_material(primitive.material)
    }
}

#[test]
fn nearest_settings_apply_in_order_and_exact_palette_entries_take_precedence() {
    let f = Fixture::new();
    let mut assets = Assets::default();
    assert_eq!(f.material(&mut assets).name, "Metal_Blue");
    assert!(assets.load_model_scene(&f.file, 1).is_err());
    let file = f.json(
        "fbx.import.json",
        json!({"version":1,"materials":[
            {"prefix":"Metal", "model":"Other", "roughness":0.1},
            {"name":"metal_bw", "roughness":0.2},
            {"prefix":"METAL_", "model":"Panel","roughness":0.3,"alpha_mode":"add","unlit":true},
            {"name":"metal_blue", "roughness":0.4}
        ]}),
    );
    assert!(
        assets
            .invalidate_files(&BTreeSet::from([file]))
            .contains(&f.file)
    );
    let m = f.material(&mut assets);
    assert_eq!(m.alpha_mode, AlphaMode::Add);
    assert!(m.unlit);
    assert_eq!(m.roughness, 0.3);
    let nearer = f.json(
        "set/fbx.import.json",
        json!({"version":1,"materials":[{"name":"metal_BLUE","roughness":0.7}]}),
    );
    assets.invalidate_files(&BTreeSet::from([nearer]));
    assert_eq!(f.material(&mut assets).roughness, 0.7);
    let palette = f.json(
        "set/parts/materials.json",
        json!({"Metal_Blue":{"base_color":[1,0,0,1],"roughness":0.9}}),
    );
    assets.invalidate_files(&BTreeSet::from([palette]));
    assert_eq!(f.material(&mut assets).roughness, 0.9);
}

#[test]
fn texture_rules_respect_colour_space_and_geometry_only_imports() {
    let f = Fixture::new();
    f.json(
        "set/fbx.import.json",
        json!({"version":1,"materials":[{
            "name":"Metal_Blue","base_color_texture":"map.png","emissive_texture":"map.png",
            "normal_texture":"map.png","metallic_roughness_texture":"map.png"
        }]}),
    );
    let mut assets = Assets::default();
    assets
        .load_canonical_model(&f.file, ModelPayload::Geometry)
        .unwrap();
    assert!(assets.texture_ids().is_empty());
    assert!(assets.load_model(&f.file).is_err());
    let map = f.root.join("map.png");
    image::RgbaImage::from_pixel(1, 1, image::Rgba([45, 100, 220, 255]))
        .save(&map)
        .unwrap();
    let material = f.material(&mut assets).clone();
    assert_eq!(material.base_color_texture, material.emissive_texture);
    assert_eq!(material.normal_texture, material.metallic_roughness_texture);
    assert!(assets.texture(material.base_color_texture.unwrap()).srgb);
    assert!(!assets.texture(material.normal_texture.unwrap()).srgb);
    assert!(
        assets
            .invalidate_files(&BTreeSet::from([map]))
            .contains(&f.file)
    );
}

#[test]
fn assembly_profiles_are_project_data_and_can_address_more_than_one_scene() {
    let f = Fixture::new();
    f.json(
        "set/fbx.import.json",
        json!({"version":1,"profiles":"assemblies"}),
    );
    let mut assets = Assets::default();
    assert!(assets.load_model(&f.file).is_err());
    let profile =
        |x| json!({"translation":[x,0,0],"rotation":[0,0,0,1],"scale":[1,1,1],"nodes":[1]});
    let file = f.json("assemblies/Panel.json", json!([profile(0), profile(4)]));
    let id = assets.load_model_scene(&f.file, 1).unwrap();
    let node = &assets.model(id).nodes[0];
    assert_eq!(node.name, "Panel");
    assert!((node.mesh_transform.w_axis.x - 4.).abs() < 1e-5);
    assert!(assets.load_model_scene(&f.file, 2).is_err());
    assert!(
        assets
            .invalidate_files(&BTreeSet::from([file]))
            .contains(&f.file)
    );
    f.json(
        "assemblies/Panel.json",
        json!([{"translation":[0,0,0],"rotation":[0,0,0,0],"scale":[1,1,1],"nodes":[1]}]),
    );
    assert!(assets.load_model(&f.file).is_err());
}

#[test]
fn invalid_import_settings_never_fall_back_to_a_different_material() {
    let f = Fixture::new();
    for settings in [
        json!({"version":2}),
        json!({"version":1,"unknown":1}),
        json!({"version":1,"profiles":"../elsewhere"}),
        json!({"version":1,"materials":[{"prefix":""}]}),
        json!({"version":1,"materials":[{"prefix":"a","name":"b"}]}),
        json!({"version":1,"materials":[{"prefix":"a","roughness":2}]}),
        json!({"version":1,"materials":[{"name":"a","normal_texture":"../map.png"}]}),
    ] {
        f.json("fbx.import.json", settings.clone());
        assert!(Assets::default().load_model(&f.file).is_err(), "{settings}");
    }
}

#[cfg(unix)]
#[test]
fn a_symlink_cannot_redirect_an_import_to_another_project() {
    let f = Fixture::new();
    let outside = f._temp.path().join("other.json");
    fs::write(&outside, br#"{"version":1}"#).unwrap();
    std::os::unix::fs::symlink(outside, f.root.join("fbx.import.json")).unwrap();
    assert!(Assets::default().load_model(&f.file).is_err());
}
