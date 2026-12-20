use super::{files, project};
use base64::{Engine, engine::general_purpose::STANDARD};
use files::{model::import, pair};
use serde_json::{Value, json};
use std::{fs, path::Path};

/// Read the independent file format as Bevy Editor's EditData::restore_buffer
/// does, then decode actual pixel data from the reconstructed document.
struct Editable {
    doc: Value,
    bin: Vec<u8>,
}
impl Editable {
    fn load(path: &Path) -> Self {
        let (game, edit) = pair::read(path).unwrap().unwrap();
        astrae_assets::Assets::default()
            .load_mesh_preview(path)
            .unwrap();
        let json = |v: &Value| v.as_u64().unwrap() as usize;
        let metadata: Value = serde_json::from_slice(&edit).unwrap();
        assert_eq!(metadata["version"], 1);
        assert_eq!(
            metadata["game_digest"],
            json!(bevy_scene_format::content_digest(&game))
        );
        let len = u32::from_le_bytes(game[12..16].try_into().unwrap()) as usize;
        let runtime: Value = serde_json::from_slice(&game[20..20 + len]).unwrap();
        assert!(runtime["meshes"][0]["primitives"][0]["extras"]["bevy_editor_paint"].is_null());
        let source = &game[28 + len..];
        let extra = STANDARD
            .decode(metadata["editor_buffer"].as_str().unwrap())
            .unwrap();
        let mut bin = vec![];
        let mut offset = 0;
        for span in metadata["shared"].as_array().unwrap() {
            let n = json(&span["editable_offset"]) - bin.len();
            bin.extend_from_slice(&extra[offset..offset + n]);
            offset += n;
            let start = json(&span["game_offset"]);
            bin.extend_from_slice(&source[start..start + json(&span["len"])]);
        }
        bin.extend_from_slice(&extra[offset..]);
        let doc = metadata["document"].clone();
        assert_eq!(json(&doc["buffers"][0]["byteLength"]), bin.len());
        for view in doc["bufferViews"].as_array().unwrap() {
            assert!(json(&view["byteOffset"]) + json(&view["byteLength"]) <= bin.len());
        }
        if let Some(dir) = std::env::var_os("ASTRAE_BROWSER_PAIR_DIR") {
            let out = std::path::PathBuf::from(dir);
            fs::create_dir_all(&out).unwrap();
            let name = path.file_name().unwrap();
            fs::write(out.join(name), game).unwrap();
            fs::write(out.join(name).with_extension("editdata"), edit).unwrap();
        }
        Self { doc, bin }
    }
    fn surface(&self) -> &Value {
        let data = &self.doc["meshes"][0]["primitives"][0]["extras"]["bevy_editor_paint"];
        assert_eq!(data["version"], 1);
        assert_eq!(data["base"].as_array().unwrap().len(), 8);
        for layer in data["layers"].as_array().unwrap() {
            assert_eq!(layer["channels"].as_array().unwrap().len(), 8);
        }
        data
    }
    fn image(&self, id: &Value) -> image::RgbaImage {
        let view = &self.doc["bufferViews"][id.as_u64().unwrap() as usize];
        let pos = view["byteOffset"].as_u64().unwrap() as usize;
        let size = view["byteLength"].as_u64().unwrap() as usize;
        image::load_from_memory(&self.bin[pos..pos + size])
            .unwrap()
            .into_rgba8()
    }
    fn texture(&self, field: &str) -> image::RgbaImage {
        let tex = &self.doc["materials"][0]["pbrMetallicRoughness"][field];
        let i = tex["index"].as_u64().unwrap() as usize;
        let j = self.doc["textures"][i]["source"].as_u64().unwrap() as usize;
        self.image(&self.doc["images"][j]["bufferView"])
    }
}

#[test]
fn obj_mtl_texture_and_name_conflict_roundtrip() {
    let (temp, root) = project();
    let path = temp.path().join("Стул.obj");
    let obj=b"mtllib stool.mtl\no Stool\nv 0 0 0\nv 1 0 0\nv 1 1 0\nv 0 1 0\nvt 0 0\nvt 1 0\nvt 1 1\nvt 0 1\nusemtl Wood\nf 1/1 2/2 3/3 4/4\n";
    fs::write(&path, obj).unwrap();
    fs::write(
        temp.path().join("stool.mtl"),
        b"newmtl Wood\nKd 1 1 1\nmap_Kd wood.png\n",
    )
    .unwrap();
    image::RgbaImage::from_pixel(3, 4, image::Rgba([30, 20, 10, 255]))
        .save(temp.path().join("wood.png"))
        .unwrap();
    fs::write(root.join("models/Стул.editdata"), b"occupied").unwrap();
    let (to, notes) = import::run(&root, Path::new("models"), &path, false).unwrap();
    assert!(notes.is_empty(), "{notes:?}");
    assert_eq!(to, Path::new("models/Стул — копия.glb"));
    assert_eq!(fs::read(path).unwrap(), obj);
    assert_eq!(
        fs::read(root.join("models/Стул.editdata")).unwrap(),
        b"occupied"
    );
    let doc = Editable::load(&root.join(to));
    assert_eq!(
        doc.texture("baseColorTexture").get_pixel(1, 1).0,
        [30, 20, 10, 255]
    );
    assert_eq!(doc.doc["accessors"][3]["count"], 6);
}

fn mpp(paint: bool) -> Vec<u8> {
    let vertices: Vec<u8> = [[0., 0.], [1., 0.], [0., 1.]]
        .into_iter()
        .flat_map(|[x, y]| {
            [x, y, 0., 0., 0., 1., x, y, 1., 0., 0., 1.]
                .into_iter()
                .flat_map(f32::to_le_bytes)
        })
        .collect();
    let indices: Vec<u8> = [0u32, 1, 2]
        .into_iter()
        .flat_map(u32::to_le_bytes)
        .collect();
    let mut layers = vec![
        json!({"id":1,"name":"Imported pigment","content":{"kind":"fill","fill":{"color":[0.25,0.5,0.75]}}}),
    ];
    let mut blocks = vec![vertices, indices];
    if paint {
        layers.push(
            json!({"id":2,"name":"Over","content":{"kind":"paint","channels":[
            {"width":128,"height":128,"format":"Rgba8Unorm","blob":2}]},
            "mask":{"paint":{"width":128,"height":128,"format":"R8Unorm","blob":3}}}),
        );
        blocks.push([255, 0, 0, 255].repeat(128 * 128));
        blocks.push([vec![255; 128 * 64], vec![0; 128 * 64]].concat());
    }
    let manifest = serde_json::to_vec(&json!({"app":"Material Painter","version":3,
        "mesh":{"vertices":0,"indices":1},"texture_sets":[{"name":"Sample","tris":[0,1],
            "resolution":128,"layers_bottom_to_top":layers}]}))
    .unwrap();
    let mut out = b"MPPROJ\0\x01".to_vec();
    out.extend_from_slice(&(manifest.len() as u64).to_le_bytes());
    out.extend(manifest);
    out.extend_from_slice(&(blocks.len() as u64).to_le_bytes());
    for raw in blocks {
        let packed = lz4_flex::block::compress_prepend_size(&raw);
        out.extend_from_slice(&(packed.len() as u64).to_le_bytes());
        out.extend(packed);
    }
    out
}

#[test]
fn mpp_fill_painted_layer_and_mask_survive_edit_split() {
    let (temp, root) = project();
    for paint in [true, false] {
        let source = temp
            .path()
            .join(if paint { "mask.mpp" } else { "fill.mpp" });
        fs::write(&source, mpp(paint)).unwrap();
        let (file, notes) = import::run(&root, Path::new(""), &source, false).unwrap();
        assert!(notes.is_empty(), "{notes:?}");
        let doc = Editable::load(&root.join(file));
        let surface = doc.surface();
        let layer = &surface["layers"][0];
        assert_eq!(layer["name"], "Imported pigment");
        assert_eq!(
            doc.image(&layer["channels"][0]).get_pixel(0, 0).0,
            [64, 128, 191, 255]
        );
        let color = doc.texture("baseColorTexture");
        assert_eq!(color.get_pixel(1, 80).0, [64, 128, 191, 255]);
        if paint {
            assert_eq!(color.get_pixel(1, 1).0, [255, 0, 0, 255]);
            assert_eq!(
                doc.image(&surface["layers"][1]["mask"]).get_pixel(1, 80).0,
                [0, 0, 0, 255]
            );
        }
    }
}

#[test]
fn spp_texture_cache_and_original_layers_keep_row_order() {
    let (temp, root) = project();
    for (name, bytes) in [
        (
            "paint.spp",
            include_bytes!("../fixtures/paint.spp").as_slice(),
        ),
        (
            "bitmap.spp",
            include_bytes!("../fixtures/bitmap.spp").as_slice(),
        ),
        (
            "tiles.spp",
            include_bytes!("../fixtures/tiles.spp").as_slice(),
        ),
    ] {
        let path = temp.path().join(name);
        fs::write(&path, bytes).unwrap();
        let (file, notes) = import::run(&root, Path::new(""), &path, false).unwrap();
        let doc = Editable::load(&root.join(file));
        if name == "tiles.spp" {
            let tiles = doc.doc["materials"]
                .as_array()
                .unwrap()
                .iter()
                .filter_map(|m| m["extras"]["bevy_editor_udim"].as_u64())
                .collect::<Vec<_>>();
            assert_eq!(tiles.len(), 2, "{tiles:?} {notes:?}");
            continue;
        }
        let surface = doc.surface();
        let layers = surface["layers"].as_array().unwrap();
        let fill = layers.iter().find(|v| v["name"] == "Rust").unwrap();
        assert_eq!(fill["kind"], "Fill");
        assert_eq!(
            doc.image(&fill["channels"][0]).get_pixel(0, 0).0,
            [137, 188, 225, 255]
        );
        assert_eq!(layers.last().unwrap()["visible"], name == "bitmap.spp");
        let rough = doc.texture("metallicRoughnessTexture");
        if name == "paint.spp" {
            assert_eq!(surface["size"], 256);
            assert_eq!(rough.get_pixel(0, 0)[1], 40);
            assert_eq!(rough.get_pixel(255, 0)[1], 70);
            assert_eq!(rough.get_pixel(0, 255)[1], 0);
        } else {
            assert_eq!(rough.get_pixel(0, 0)[1], 204, "{notes:?}");
            assert_eq!(
                doc.texture("baseColorTexture").get_pixel(0, 0).0,
                [137, 188, 225, 255]
            );
        }
    }
}

#[test]
fn damaged_import_never_creates_half_of_a_pair() {
    let (temp, root) = project();
    let mut truncated = mpp(true);
    truncated.pop();
    for (file, bytes) in [
        ("a.mpp", truncated.as_slice()),
        ("b.spp", b"broken"),
        ("c.obj", b"o no_faces\n"),
        ("d.fbx", b"corrupt"),
    ] {
        let path = temp.path().join(file);
        fs::write(&path, bytes).unwrap();
        assert!(import::run(&root, Path::new(""), &path, true).is_err());
        assert_eq!(fs::read(&path).unwrap(), bytes);
        assert!(!root.join(file).with_extension("glb").exists());
        assert!(!root.join(file).with_extension("editdata").exists());
        assert!(!pair::pending(&root));
    }
}

#[test]
#[ignore = "requires the Bevy Editor FBX samples"]
fn fbx_keeps_external_textures_or_embeds_them_for_conversion() {
    let (_temp, root) = project();
    let dir = std::path::PathBuf::from(std::env::var_os("ASTRAE_BEVY_EDITOR").unwrap())
        .join("tests/fixtures/fbx");
    let external = dir.join("props_external.FBX");
    let (file, notes) = import::run(&root, Path::new("models"), &external, false).unwrap();
    assert!(notes.is_empty(), "{notes:?}");
    assert_eq!(
        fs::read(root.join(&file)).unwrap(),
        fs::read(&external).unwrap()
    );
    let texture = root.join("models/textures/checker.png");
    assert_eq!(
        fs::read(&texture).unwrap(),
        fs::read(dir.join("textures/checker.png")).unwrap()
    );
    assert!(crate::files::move_entry(&root, &file, Path::new("lonely.fbx")).is_err());
    assert!(
        crate::files::move_entry(
            &root,
            Path::new("models/textures/checker.png"),
            Path::new("other.png")
        )
        .is_err()
    );
    assert!(root.join(&file).is_file() && texture.is_file());
    crate::files::move_entry(&root, Path::new("models"), Path::new("complete")).unwrap();
    assert!(root.join("complete/textures/checker.png").is_file());
    crate::files::move_entry(&root, Path::new("complete"), Path::new("models")).unwrap();
    fs::write(&texture, b"keep mine").unwrap();
    let (_, notes) = import::run(&root, Path::new("models"), &external, false).unwrap();
    assert!(notes.iter().any(|s| s.contains("checker.png")), "{notes:?}");
    assert_eq!(fs::read(&texture).unwrap(), b"keep mine");
    for path in [
        external,
        dir.join("embedded/props_embedded.fbx"),
        dir.join("panel_ascii.fbx"),
    ] {
        let (file, notes) = import::run(&root, Path::new(""), &path, true).unwrap();
        let doc = Editable::load(&root.join(file));
        if path.file_name().unwrap() != "panel_ascii.fbx" {
            assert!(
                doc.doc["images"].as_array().is_some_and(|a| !a.is_empty()),
                "{} {notes:?}",
                path.display()
            );
        }
    }
}
