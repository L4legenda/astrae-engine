use std::path::Path;

fn main() -> anyhow::Result<()> {
    let mut assets = astrae_assets::Assets::default();
    for path in std::env::args().skip(1) {
        let id = assets.load_model(Path::new(&path))?;
        let model = assets.model(id);
        let primitives: usize = model.nodes.iter().map(|node| node.primitives.len()).sum();
        let vertices: usize = model
            .nodes
            .iter()
            .flat_map(|node| node.primitives.iter())
            .map(|primitive| assets.model_mesh(primitive.mesh).vertices.len())
            .sum();
        println!(
            "{path}: nodes={} meshes={} prims={} verts={} skins={} anims={}",
            model.nodes.len(),
            assets.model_mesh_ids().len(),
            primitives,
            vertices,
            model.skins.len(),
            model.animations.len()
        );
        for animation in &model.animations {
            println!(
                "  animation {:?}: channels={} duration={}",
                animation.name,
                animation.channels.len(),
                model.animation_duration(
                    model
                        .animations
                        .iter()
                        .position(|a| std::ptr::eq(a, animation))
                        .unwrap()
                )
            );
        }
        for skin in &model.skins {
            println!("  skin joints={}", skin.joints.len());
        }
    }
    println!(
        "total: models={} meshes={} materials={} textures={}",
        assets.model_ids().len(),
        assets.model_mesh_ids().len(),
        assets.pbr_material_ids().len(),
        assets.texture_ids().len()
    );
    Ok(())
}
