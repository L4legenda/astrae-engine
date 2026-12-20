use std::path::PathBuf;

use astrae_assets::Assets;
use astrae_assets::model::{AlphaMode, ModelId, PbrMaterial, PbrMaterialId, Texture, TextureId};

fn sample_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join("assets")
}

#[test]
fn appending_remaps_models_materials_textures_and_paths() {
    let root = sample_root();
    let mut main = Assets::default();
    let crate_id = main.load_model(&root.join("crate.glb")).unwrap();
    let crate_meshes: Vec<_> = main
        .model(crate_id)
        .nodes
        .iter()
        .flat_map(|node| node.primitives.iter().map(|primitive| primitive.mesh))
        .collect();
    assert!(!crate_meshes.is_empty(), "crate.glb has primitives");

    let mut other = Assets::default();
    let orb_id = other.load_model(&root.join("orb.glb")).unwrap();
    let orb_primitives: Vec<_> = other
        .model(orb_id)
        .nodes
        .iter()
        .flat_map(|node| node.primitives.iter().cloned())
        .collect();
    assert!(!orb_primitives.is_empty(), "orb.glb has primitives");
    let texture = other.add_texture(Texture {
        label: "append-test".to_owned(),
        width: 1,
        height: 1,
        rgba: vec![255, 128, 64, 255],
        srgb: true,
    });
    let material = PbrMaterial {
        name: "append-material".to_owned(),
        base_color_texture: Some(texture),
        alpha_mode: AlphaMode::Blend,
        ..Default::default()
    };
    let material_id = other.add_pbr_material(material);

    let offsets = main.append(other);

    assert_eq!(offsets.model, 1);
    assert!(offsets.model_mesh > 0);
    assert!(offsets.pbr_material > 0);

    // Existing assets keep their IDs.
    let crate_after: Vec<_> = main
        .model(crate_id)
        .nodes
        .iter()
        .flat_map(|node| node.primitives.iter().map(|primitive| primitive.mesh))
        .collect();
    assert_eq!(crate_after, crate_meshes);

    // Appended model references the shifted mesh/material ranges.
    let shifted_orb = ModelId(orb_id.0 + offsets.model);
    let orb_after: Vec<_> = main
        .model(shifted_orb)
        .nodes
        .iter()
        .flat_map(|node| node.primitives.iter().cloned())
        .collect();
    assert_eq!(orb_after.len(), orb_primitives.len());
    for (before, after) in orb_primitives.iter().zip(&orb_after) {
        assert_eq!(after.mesh.0, before.mesh.0 + offsets.model_mesh);
        assert_eq!(after.material.0, before.material.0 + offsets.pbr_material);
        assert!(after.mesh.0 < main.model_mesh_ids().end);
        assert!(after.material.0 < main.pbr_material_ids().end);
    }

    // PBR texture references are shifted with the textures.
    let shifted_material = PbrMaterialId(material_id.0 + offsets.pbr_material);
    let appended_material = main.pbr_material(shifted_material);
    assert_eq!(appended_material.name, "append-material");
    assert_eq!(
        appended_material.base_color_texture,
        Some(TextureId(texture.0 + offsets.texture))
    );
    assert_eq!(
        main.texture(TextureId(texture.0 + offsets.texture)).label,
        "append-test"
    );

    // Path tables are shifted, so reloading returns the appended model.
    let reloaded = main.load_model(&root.join("orb.glb")).unwrap();
    assert_eq!(reloaded, shifted_orb);
}
