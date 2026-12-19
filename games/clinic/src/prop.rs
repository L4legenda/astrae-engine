pub use astrae_level::prop::ModelProp;

#[cfg(test)]
mod tests {
    use super::*;
    use astrae_assets::Assets;
    use glam::{Mat4, Vec3};

    #[test]
    fn pill_box_open_animation_moves_the_drawer() {
        let root = crate::test_assets_root();
        let mut assets = Assets::default();
        let mut prop = ModelProp::spawn(
            &mut assets,
            &root.join("models/pill_box/pill_box.glb"),
            Mat4::IDENTITY,
            None,
        )
        .unwrap();
        let rest = prop.node_matrices().to_vec();
        assert!(prop.set_animation(&assets, "Open", false));
        prop.advance(0.5, &mut assets);
        assert_ne!(prop.node_matrices(), rest, "the Drawer node is animated");
        assert!(prop.animation_time() > 0.0);
    }

    #[test]
    fn handbook_pairs_reverse_surfaces_without_losing_textures_or_morph_targets() {
        let root = crate::test_assets_root();
        let mut assets = Assets::default();
        let mut book = ModelProp::spawn(
            &mut assets,
            &root.join("scenes/desk_handbook.glb"),
            Mat4::IDENTITY,
            None,
        )
        .unwrap();
        let page_count = book
            .parts()
            .iter()
            .filter(|part| {
                assets
                    .pbr_material(part.material)
                    .name
                    .starts_with("Book page ")
            })
            .count();
        assert!(page_count > 0);
        let animated_meshes = book.morph_sources().keys().copied().collect::<Vec<_>>();
        book.pair_surfaces(&mut assets, "Book page ", 0.82, 0.22);
        let pages: Vec<_> = book
            .parts()
            .iter()
            .filter(|part| {
                assets
                    .pbr_material(part.material)
                    .name
                    .starts_with("Book page ")
            })
            .collect();
        assert_eq!(pages.len() * 2, page_count);
        let model = assets.model(book.model);
        assert!(
            pages
                .iter()
                .any(|part| book.morph_sources().contains_key(&part.mesh))
        );
        for part in pages {
            let material = assets.pbr_material(part.material);
            let reverse = model.nodes[part.node]
                .primitives
                .iter()
                .find(|other| {
                    assets
                        .model_mesh(other.mesh)
                        .vertices
                        .iter()
                        .all(|v| v.uv[0] < 0.)
                })
                .unwrap();
            assert!(material.double_sided);
            assert!(material.back_face_texture.is_some());
            assert_eq!(
                material.back_face_texture,
                assets.pbr_material(reverse.material).base_color_texture
            );
            assert_eq!(
                book.morph_sources().contains_key(&part.mesh),
                animated_meshes.contains(&part.mesh)
            );
        }
    }

    #[test]
    fn handbook_morph_targets_deform_the_book() {
        let root = crate::test_assets_root();
        let mut assets = Assets::default();
        let mut book = ModelProp::spawn(
            &mut assets,
            &root.join("scenes/desk_handbook.glb"),
            Mat4::IDENTITY,
            None,
        )
        .unwrap();
        assert!(
            !book.morph_sources().is_empty(),
            "the handbook has morph targets"
        );
        assert!(book.play(&assets, "Open", false, false));
        book.advance(0.75, &mut assets);
        assert!(
            book.morph_weight_sum() > 0.0,
            "the Open clip animates morph weights"
        );
        let moved = book.morph_sources().iter().any(|(mesh_id, base)| {
            let deformed = assets.model_mesh(*mesh_id);
            deformed
                .vertices
                .iter()
                .zip(&base.vertices)
                .any(|(after, before)| {
                    (Vec3::from_array(after.position) - Vec3::from_array(before.position)).length()
                        > 1e-4
                })
        });
        assert!(moved, "morph targets move the cover/sheet vertices");
    }

    #[test]
    fn morphs_are_instance_local_and_static_parts_are_shared() {
        let root = crate::test_assets_root();
        let mut assets = Assets::default();
        let path = root.join("scenes/desk_handbook.glb");
        let mut a = ModelProp::spawn(&mut assets, &path, Mat4::IDENTITY, None).unwrap();
        let b = ModelProp::spawn(&mut assets, &path, Mat4::IDENTITY, None).unwrap();
        assert!(!a.morph_sources().is_empty());
        for (x, y) in a.parts().iter().zip(b.parts()) {
            assert_eq!(x.mesh != y.mesh, a.morph_sources().contains_key(&x.mesh));
        }
        a.play(&assets, "Open", false, false);
        a.advance(0.75, &mut assets);
        for (id, base) in b.morph_sources() {
            assert!(
                base.vertices
                    .iter()
                    .zip(&assets.model_mesh(*id).vertices)
                    .all(|(a, b)| a.position == b.position)
            );
        }
    }
}
