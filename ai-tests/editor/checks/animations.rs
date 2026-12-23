use super::*;
use crate::checks::animated::fixture;

fn sample(tab: &Tab, scene: &PreviewScene, index: usize, clip: usize) -> AnimationSample {
    AnimationSample {
        tab: tab.id,
        rig: scene.animation_targets(tab)[index].rig,
        clip,
        time: 1.,
    }
}

#[test]
fn animation_outfit_uses_shared_tracks_with_independent_poses_and_picking() {
    let (_dir, mut editor, mut scene) = fixture();
    let tab = editor.tab();
    let original = tab.document.clone();
    let tracks = scene.animation_targets(tab);
    assert_eq!(tracks.len(), 2);
    assert_eq!(tracks[0].clips.len(), 4);
    assert_eq!(tracks[0].clips[0].name, tracks[0].clips[3].name);
    assert_eq!(tracks[0].clips[2].name, "Анимация 3");
    assert_eq!(tracks[0].clips[2].duration, 0.);
    assert!(Arc::ptr_eq(&tracks[0].clips, &tracks[1].clips));
    let a = tracks[0].rig.node;
    let b = tracks[1].rig.node;
    let pick = |s: &PreviewScene, x, y| s.pick(Vec3::new(x, y, 4.), -Vec3::Z);
    assert_eq!(pick(&scene, 0., 0.2), Some(a));
    assert_eq!(pick(&scene, 0., 3.2), None);
    let walk = sample(tab, &scene, 0, 0);
    scene.set_animation(Some(walk), EditorShading::Material);
    assert_eq!(pick(&scene, 0., 0.2), None);
    assert_eq!(pick(&scene, 1.5, 0.2), Some(a));
    assert_eq!(pick(&scene, -1.5, 0.2), Some(b));
    let revision = scene.revision;
    scene.set_animation(Some(walk), EditorShading::Material);
    assert_eq!(scene.revision, revision);
    let morph = sample(tab, &scene, 0, 1);
    scene.set_animation(Some(morph), EditorShading::Lit);
    assert_eq!(pick(&scene, 0., 1.7), Some(a));
    assert_eq!(pick(&scene, 1.5, 0.2), None);
    assert_eq!(pick(&scene, -1.5, 0.2), Some(b));
    scene.set_animation(Some(walk), EditorShading::Solid);
    assert_eq!(pick(&scene, 1.5, 0.2), Some(a));
    let pose = sample(tab, &scene, 1, 2);
    scene.set_animation(Some(pose), EditorShading::Wire);
    assert_eq!(pick(&scene, 1.5, 0.2), None);
    assert_eq!(pick(&scene, -1.5, 0.2), None);
    scene.set_animation(None, EditorShading::Wire);
    assert_eq!(pick(&scene, 0., 0.2), Some(a));
    assert_eq!(pick(&scene, -1.5, 0.2), Some(b));
    assert_eq!(tab.document, original);
}

#[test]
fn animation_focus_frames_the_pose_in_both_narrow_and_wide_viewports() {
    use crate::navigation::{CameraView, FocusFlight, aspect};
    use egui::{Pos2, Rect, vec2};

    let (_dir, mut editor, mut scene) = fixture();
    let tab = editor.tab();
    let original = tab.document.clone();
    let walk = sample(tab, &scene, 0, 0);
    scene.set_animation(Some(walk), EditorShading::Material);
    let bounds = scene.animation_bounds(&scene.animation_targets(tab)[0]);
    for size in [vec2(410., 720.), vec2(1100., 480.)] {
        let rect = Rect::from_min_size(Pos2::ZERO, size);
        let mut camera = CameraView::default();
        let direction = camera.back();
        let mut flight = FocusFlight::fit(camera, tab, rect, bounds);
        assert!(flight.advance(&mut camera, tab, 1.));
        assert_eq!(camera.back(), direction);
        assert!((camera.pivot.x - 1.5).abs() < 1e-4);
        let view = camera.matrix(aspect(rect));
        for x in [bounds.min.x, bounds.max.x] {
            for y in [bounds.min.y, bounds.max.y] {
                let point = view.project_point3(Vec3::new(x, y, 0.));
                assert!(point.x.abs() < 1. && point.y.abs() < 1.);
            }
        }
    }
    assert_eq!(tab.document, original);
}

#[test]
fn animation_uses_remapped_tracks_and_reuses_deformed_geometry() {
    let (_dir, _editor, scene) = fixture();
    let (_seed_dir, _seed_editor, mut seeded) = fixture();
    let target = &scene.animations.targets[0];
    let assets = &mut seeded.assets;
    let offsets = assets.append(scene.assets);
    assert!(offsets.model > 0);
    let model = ModelId(target.model.0 + offsets.model);
    assert_eq!(
        assets.animation_source(model),
        ModelId(target.rig.source.0 + offsets.model)
    );
    let source = assets.model(model).nodes[0].primitives[0].mesh;
    let mut pose = ModelPose::new(assets, model);
    pose.sample(assets, 1, 1.);
    let dynamic = pose.mesh(0, source);
    assert_ne!(source, dynamic);
    let vertices = assets.model_mesh(dynamic).vertices.as_ptr();
    assert_eq!(assets.model_mesh(dynamic).vertices[0].position[1], 1.5);
    pose.sample(assets, 1, 0.5);
    assert_eq!(pose.mesh(0, source), dynamic);
    assert_eq!(assets.model_mesh(dynamic).vertices.as_ptr(), vertices);
    assert_eq!(assets.model_mesh(dynamic).vertices[0].position[1], 0.75);
    let version = assets.model_mesh_version(dynamic);
    pose.sample(assets, 1, 0.5);
    assert_eq!(assets.model_mesh_version(dynamic), version);
    pose.sample(assets, 0, 1.);
    assert_eq!(pose.mesh(0, source), source);
    assert_eq!(assets.model_mesh(source).vertices[0].position[1], 0.);
}

#[test]
fn animation_rebinds_after_an_outfit_edit_and_rejects_stale_samples() {
    let (_dir, mut editor, mut scene) = fixture();
    let root = editor.root.clone();
    let tab = editor.tab();
    let walk = sample(tab, &scene, 0, 0);
    let accessory = sample(tab, &scene, 0, 3);
    let id = walk.rig.node;
    tab.document.nodes[0].character.as_mut().unwrap().wardrobe[0].worn = true;
    tab.mark_scene_changed();
    scene.sync_tab(tab, &root, false).unwrap();
    assert_eq!(scene.pick(Vec3::new(0., 3.2, 1.), -Vec3::Z), Some(id));
    scene.set_animation(Some(accessory), EditorShading::Material);
    assert_eq!(scene.pick(Vec3::new(1.5, 0.2, 1.), -Vec3::Z), Some(id));
    scene.set_animation(Some(walk), EditorShading::Material);
    assert_eq!(scene.pick(Vec3::new(0., 3.2, 1.), -Vec3::Z), Some(id));
    tab.document.nodes[0].visible = false;
    tab.mark_scene_changed();
    scene.sync_tab(tab, &root, false).unwrap();
    scene.set_animation(Some(walk), EditorShading::Material);
    assert!(scene.animations.applied.is_none());
    assert_eq!(scene.animation_targets(tab).len(), 1);
    tab.document.nodes[0].visible = true;
    tab.mark_scene_changed();
    scene.sync_tab(tab, &root, true).unwrap();
    scene.set_animation(Some(walk), EditorShading::Material);
    assert!(scene.animations.applied.is_none());
    let from_scene = sample(tab, &scene, 0, 0);
    editor.open_model("actor.glb".into()).unwrap();
    let preview = editor.tab();
    scene.sync_tab(preview, &root, false).unwrap();
    assert_eq!(scene.animation_targets(preview)[0].clips.len(), 4);
    scene.set_animation(Some(from_scene), EditorShading::Lit);
    assert!(scene.animations.applied.is_none());
    let current = sample(preview, &scene, 0, 0);
    scene.set_animation(Some(current), EditorShading::Lit);
    assert!(scene.animations.applied.is_some());
    assert!(!preview.dirty());
}

#[test]
#[ignore = "requires a GPU"]
fn animation_preview_moves_only_the_target_in_all_four_views_and_restores_it() {
    use crate::{
        navigation::CameraView,
        preview::{FORMAT, PreviewTarget, ViewSettings},
    };
    use astrae_render::{Capture, platform_instance};

    let (_dir, mut editor, mut scene) = fixture();
    let walk = sample(editor.tab(), &scene, 0, 0);
    let morph = sample(editor.tab(), &scene, 0, 1);
    let gpu = pollster::block_on(Gpu::new(&platform_instance(), None, false)).unwrap();
    let mut ui = egui_wgpu::Renderer::new(&gpu.device, FORMAT, Default::default());
    let mut target = PreviewTarget::new(&gpu, &mut ui, [256, 256]);
    let capture = Capture::new(&gpu, 256, 256);
    let camera = CameraView::from_camera(
        astrae_assets::Camera {
            position: [0., 0.9, 5.],
            yaw_degrees: 0.,
            pitch_degrees: 0.,
            fov_degrees: 50.,
            near: 0.05,
            far: 100.,
        },
        5.,
    );
    let mut render = |request, shading| {
        scene.set_animation(request, shading);
        scene.upload_pose(&gpu, &mut target.renderer);
        let mut encoder = gpu.encoder();
        target
            .encode(
                &gpu,
                &mut encoder,
                &scene.assets,
                &scene.frame,
                &scene.lighting,
                scene.static_revision,
                &mut scene.materials_main,
                None,
                &capture.view,
                ViewSettings {
                    camera,
                    aspect: 1.,
                    shading,
                    grid: false,
                },
            )
            .unwrap();
        capture.copy(&mut encoder);
        gpu.queue.submit([encoder.finish()]);
        capture.rgba(&gpu).unwrap()
    };
    for mode in [
        EditorShading::Material,
        EditorShading::Lit,
        EditorShading::Solid,
        EditorShading::Wire,
    ] {
        let rest = render(None, mode);
        let moved = render(Some(walk), mode);
        let deformed = render(Some(morph), mode);
        let reset = render(None, mode);
        let differences = |a: &[u8], b: &[u8]| {
            a.chunks_exact(4)
                .zip(b.chunks_exact(4))
                .filter(|(a, b)| a != b)
                .count()
        };
        assert!(differences(&rest, &moved) > 25, "{mode:?} skinning");
        assert!(differences(&rest, &deformed) > 25, "{mode:?} weights");
        assert!(differences(&moved, &deformed) > 25, "{mode:?} clip change");
        assert_eq!(differences(&rest, &reset), 0, "{mode:?} stop");
        for y in 0..256 {
            let other = (y * 256 * 4)..((y * 256 + 94) * 4);
            assert_eq!(
                differences(&rest[other.clone()], &moved[other]),
                0,
                "{mode:?} other instance"
            );
        }
    }
}

#[test]
fn fbx_preview_binds_to_one_instance_without_embedded_clips_and_survives_edits() {
    let (dir, root) = crate::checks::project();
    let fbx = include_str!("../../assets/animated.fbx");
    let model = root.join("actor.fbx");
    let motion = root.join("reach.fbx");
    std::fs::write(&model, fbx.replace("C: \"OP\",8,5,\"Lcl Translation\"", "")).unwrap();
    std::fs::write(&motion, fbx).unwrap();
    let mut editor = crate::editor::Editor::new(dir.path(), "astrae".into()).unwrap();
    let tab = editor.tab();
    tab.insert("First".into(), Some("actor.fbx".into()), Vec3::ZERO);
    tab.insert("Second".into(), Some("actor.fbx".into()), Vec3::X * 3.);
    let mut scene = PreviewScene::default();
    scene.sync_tab(tab, &root, false).unwrap();
    let original = tab.document.clone();
    let targets = scene.animation_targets(tab);
    assert_eq!(targets.len(), 2, "{:?}", scene.render_error());
    assert!(targets[0].skinned && targets[0].clips.is_empty());
    let rig = targets[0].rig;
    let skeleton = scene.motion_target(&targets[0]);
    let load = || skeleton.load_fbx(&motion).unwrap();
    assert!(
        scene
            .attach_fbx(tab.id + 1, rig, motion.clone(), load())
            .is_none()
    );
    for _ in 0..2 {
        assert_eq!(
            scene.attach_fbx(tab.id, rig, motion.clone(), load()),
            Some(0)
        );
    }
    assert_eq!(scene.animation_targets(tab)[0].clips.len(), 1);
    assert!(scene.animation_targets(tab)[1].clips.is_empty());
    let frozen = scene.node_vertices(&scene.nodes[1])[0].position;
    let rest = scene.node_vertices(&scene.nodes[0])[0].position;
    let request = sample(tab, &scene, 0, 0);
    scene.set_animation(Some(request), EditorShading::Material);
    assert_ne!(scene.node_vertices(&scene.nodes[0])[0].position, rest);
    assert_eq!(scene.node_vertices(&scene.nodes[1])[0].position, frozen);
    scene.set_animation(None, EditorShading::Material);
    assert_eq!(scene.node_vertices(&scene.nodes[0])[0].position, rest);
    assert_eq!(tab.document, original);
    tab.mark_scene_changed();
    scene.sync_tab(tab, &root, false).unwrap();
    assert_eq!(
        scene.animation_targets(tab)[0].clips[0].name,
        "reach · Reach"
    );
    scene.sync_tab(tab, &root, true).unwrap();
    assert!(scene.animation_targets(tab)[0].clips.is_empty());
    assert!(
        scene
            .attach_fbx(tab.id, rig, motion.clone(), load())
            .is_none()
    );
}

#[test]
fn animation_delete_updates_both_instances_and_keeps_attached_takes() {
    let (_dir, mut editor, mut scene) = fixture();
    let root = editor.root.clone();
    let tab = editor.tab();
    let actor = &scene.animation_targets(tab)[0];
    let rig = actor.rig;
    let motion = scene.assets.model(rig.source).animations[0].clone();
    let file = root.join("test.fbx");
    let attach = |scene: &mut PreviewScene| {
        scene.attach_fbx(
            tab.id,
            rig,
            file.clone(),
            vec![motion.clone(), motion.clone()],
        )
    };
    assert_eq!(attach(&mut scene), Some(4));
    assert!(!scene.detach_motion(tab.id, rig, 0));
    assert!(!scene.detach_motion(tab.id + 1, rig, 4));
    assert!(scene.detach_motion(tab.id, rig, 4));
    assert_eq!(scene.animation_targets(tab)[0].clips.len(), 5);
    let edit = scene
        .embedded_removal(&scene.animation_targets(tab)[0], 0)
        .unwrap();
    let (saved, lock) = edit.save(&root).unwrap();
    drop(lock);
    assert!(!root.join(".astrae-engine/animation-backups").exists());
    scene.animation_saved(&saved);
    let targets = scene.animation_targets(tab);
    assert_eq!(targets[0].clips.len(), 4);
    assert_eq!(targets[1].clips.len(), 3);
    assert_eq!(targets[0].clips[0].name, "morph");
    assert_eq!(targets[0].clips[1].name, "Анимация 2");
    assert_eq!(targets[0].clips[2].name, "test");
    assert!(targets[0].clips[3].is_external());
    let morph = sample(tab, &scene, 0, 0);
    scene.set_animation(Some(morph), EditorShading::Material);
    assert_eq!(scene.pick(Vec3::new(0., 1.7, 4.), -Vec3::Z), Some(rig.node));
    assert!(scene.detach_motion(tab.id, rig, 3));
    assert_eq!(attach(&mut scene), Some(3));
    scene.sync_tab(tab, &root, true).unwrap();
    assert!(scene.render_error().is_none());
    assert!(
        scene
            .animation_targets(tab)
            .iter()
            .all(|t| t.clips.len() == 3)
    );
    let actor = &scene.animation_targets(tab)[0];
    let remaining = &scene.assets.model(actor.rig.source).animations;
    assert_eq!(
        remaining[2].channels[0].node, 1,
        "second clip named test survives"
    );
}

#[test]
fn animation_delete_rejects_stale_and_paired_model() {
    let (_dir, mut editor, scene) = fixture();
    let target = &scene.animation_targets(editor.tab())[0];
    let edit = || scene.embedded_removal(target, 1).unwrap();
    let path = edit().path;
    let before = std::fs::read(&path).unwrap();
    std::fs::write(path.with_extension("editdata"), b"paired").unwrap();
    assert!(edit().save(&editor.root).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), before);
    std::fs::write(&path, b"new version").unwrap();
    assert!(
        edit()
            .save(&editor.root)
            .err()
            .unwrap()
            .to_string()
            .contains("изменилась")
    );
    assert_eq!(std::fs::read(path).unwrap(), b"new version");
    assert!(
        !editor
            .root
            .join(".astrae-engine/animation-backups")
            .exists()
    );
}

#[test]
fn animation_delete_last_glb_clip_keeps_binary_and_can_load_again() {
    let (_dir, mut editor, mut scene) = fixture();
    let root = editor.root.clone();
    let tab = editor.tab();
    let path = root.join("actor.glb");
    let original = std::fs::read(&path).unwrap();
    let end = |bytes: &[u8]| 20 + u32::from_le_bytes(bytes[12..16].try_into().unwrap()) as usize;
    for count in (1..=4).rev() {
        let target = &scene.animation_targets(tab)[0];
        let edit = scene.embedded_removal(target, count - 1).unwrap();
        let (saved, _lock) = edit.save(&root).unwrap();
        scene.animation_saved(&saved);
    }
    let edited = std::fs::read(&path).unwrap();
    assert_eq!(original[end(&original)..], edited[end(&edited)..]);
    let doc: serde_json::Value = serde_json::from_slice(&edited[20..end(&edited)]).unwrap();
    assert!(doc.get("animations").is_none());
    scene.sync_tab(tab, &root, true).unwrap();
    assert!(scene.render_error().is_none());
    assert!(scene.animation_targets(tab)[0].clips.is_empty());
}

#[test]
fn animation_delete_fbx_preserves_a_shared_layer_and_removes_the_last_take() {
    use crate::checks::project;
    let (dir, root) = project();
    let source = include_str!("../../assets/animated.fbx")
        .replace(
            "    AnimationLayer:",
            "    AnimationStack: 11, \"AnimStack::Other\", \"\" { }\n    AnimationLayer:",
        )
        .replace("    C: \"OO\",7,6", "    C: \"OO\",7,6\n    C: \"OO\",7,11");
    let path = root.join("actor.fbx");
    std::fs::write(&path, &source).unwrap();
    let mut editor = crate::editor::Editor::new(dir.path(), "astrae".into()).unwrap();
    editor.open_model("actor.fbx".into()).unwrap();
    let mut scene = PreviewScene::default();
    let tab = editor.tab();
    for n in [2, 1] {
        scene.sync_tab(tab, &root, true).unwrap();
        assert!(scene.render_error().is_none(), "{:?}", scene.render_error());
        let target = &scene.animation_targets(tab)[0];
        assert_eq!(target.clips.len(), n);
        if n == 1 {
            assert_eq!(target.clips[0].name, "Other");
        }
        let edit = scene.embedded_removal(target, 0).unwrap();
        edit.save(&root).unwrap();
    }
    assert!(!root.join(".astrae-engine/animation-backups").exists());
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(!text.contains("AnimationStack") && !text.contains("AnimationCurve"));
    scene.sync_tab(tab, &root, true).unwrap();
    assert!(scene.render_error().is_none());
    assert!(scene.animation_targets(tab)[0].clips.is_empty());
}
