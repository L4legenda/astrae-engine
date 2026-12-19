#![cfg(feature = "engine")]

use astrae_assets::{Assets, model::*};
use astrae_ecs::World;
use astrae_physics::{
    ecs::{PhysicsPose, PhysicsScene},
    *,
};
use glam::{Mat4, Quat, Vec3};

#[test]
fn ecs_drives_render_poses_and_reclaims_only_owned_bodies() {
    let mut world = World::default();
    let mut scene = PhysicsScene::default();
    let entity = world.spawn();
    let cloth = world.spawn();
    let id = scene
        .physics
        .add_rigid(Rigid::new(Motion::Dynamic, Shape::Sphere(0.1), Vec3::Y))
        .unwrap();
    let patch = Surface::grid(Vec3::ZERO, Vec3::X, Vec3::Z, [2, 2]).unwrap();
    let soft = scene
        .physics
        .add_cloth(&patch, Fabric::default(), &[])
        .unwrap();
    scene.bind(&mut world, entity, id).unwrap();
    assert!(scene.bind(&mut world, cloth, id).is_err());
    scene.bind(&mut world, cloth, soft).unwrap();
    scene.step(&mut world);
    let pose = *world.get::<PhysicsPose>(entity).unwrap();
    assert_eq!(pose.previous.w_axis.y, 1.0);
    assert!(pose.current.w_axis.y < pose.interpolate(0.5).w_axis.y);
    assert_eq!(scene.owner(id), Some(entity));
    world.despawn(entity);
    let reused = world.spawn();
    world.remove::<Body>(cloth);
    scene.step(&mut world);
    assert!(world.get::<PhysicsPose>(reused).is_none());
    assert!(scene.physics.world.bodies.is_empty());
    assert!(scene.physics.world.soft_bodies.is_empty());
    assert!(scene.owner(id).is_none());
}

fn character() -> Model {
    let joint = |parent| ModelNode {
        name: String::new(),
        parent,
        translation: Vec3::ZERO,
        rotation: Quat::IDENTITY,
        scale: Vec3::ONE,
        mesh_transform: Mat4::IDENTITY,
        primitives: vec![],
        skin: None,
        visible: true,
        weights: vec![],
    };
    Model {
        name: String::new(),
        nodes: vec![joint(None), joint(Some(0))],
        skins: vec![ModelSkin {
            joints: vec![0, 1],
            inverse_bind: vec![Mat4::IDENTITY; 2],
        }],
        animations: vec![ModelAnimation {
            name: "lift".into(),
            channels: vec![AnimationChannel {
                node: 1,
                times: vec![0.0, 1.0],
                values: AnimationValues::Translations(vec![Vec3::ZERO, Vec3::Z * 0.4]),
                interpolation: AnimationInterpolation::Linear,
            }],
        }],
    }
}

fn cape() -> ModelMesh {
    let vertices = [Vec3::Y, Vec3::X + Vec3::Y, Vec3::ZERO, Vec3::X, Vec3::Y]
        .into_iter()
        .enumerate()
        .map(|(i, v)| ModelVertex {
            position: v.to_array(),
            joints: [0, 1, 0, 0],
            weights: [0.25, 0.75, 0.0, 0.0],
            uv: [i as f32, 0.0],
            color: [1.0; 4],
            ..Default::default()
        })
        .collect();
    ModelMesh {
        vertices,
        indices: vec![0, 2, 3, 4, 3, 1],
        radius: 2.0,
        morph_targets: vec![],
        default_weights: vec![],
    }
}

#[test]
fn attribute_pins_select_welded_seams_and_skin_unique_points() -> anyhow::Result<()> {
    let mesh = cape();
    let joints = [Mat4::IDENTITY, Mat4::from_translation(Vec3::Z)];
    let skin = SkinPose {
        root: Mat4::IDENTITY,
        joints: &joints,
    };
    let mut pattern = Pattern::new(&mesh, skin, &[1], true)?;
    pattern.set_pins_by(|vertex, p| vertex.uv[0] > 3.0 && p.y > 0.5);
    assert_eq!(pattern.pins(), &[0]);
    let mut points = Vec::new();
    pattern.skinned_positions(skin, &mut points)?;
    assert_eq!(points, pattern.surface().positions);
    assert_eq!(points[0], Vec3::new(0.0, 1.0, 0.75));
    pattern.set_pins_by(|_, p| p.y > 0.5);
    assert_eq!(pattern.pins(), &[0, 1]);
    Ok(())
}

#[test]
fn capsule_between_bones_tracks_parent_rotation_and_character_scale() -> anyhow::Result<()> {
    let mut p = Physics::default();
    let root = Mat4::from_scale_rotation_translation(
        Vec3::splat(1.5),
        Quat::from_rotation_y(0.5),
        Vec3::X,
    );
    let segment = |angle| {
        let parent = Mat4::from_rotation_translation(Quat::from_rotation_z(angle), Vec3::Y);
        [parent, parent * Mat4::from_translation(Vec3::X * 0.4)]
    };
    let nodes = segment(0.0);
    assert!(BoneCollider::between(&mut p, &nodes, root, [0, 0], 0.05).is_err());
    assert!(BoneCollider::between(&mut p, &nodes, root, [0, 2], 0.05).is_err());
    assert!(p.world.bodies.is_empty());
    let capsule = BoneCollider::between(&mut p, &nodes, root, [0, 1], 0.05)?;
    for angle in [0.0, 0.75] {
        let nodes = segment(angle);
        capsule.animate(&mut p, &nodes, root)?;
        p.step();
        let matrix = p.rigid_matrix(capsule.body).unwrap();
        for (node, end) in nodes.into_iter().zip([-0.3, 0.3]) {
            let point = matrix.transform_point3(Vec3::Y * end);
            let joint = (root * node).transform_point3(Vec3::ZERO);
            assert!(point.distance(joint) < 1e-5);
        }
    }
    Ok(())
}

#[test]
fn skinning_drives_welded_pins_and_bone_colliders_without_double_transforms() {
    let mut assets = Assets::default();
    let source = assets.add_model_mesh(cape());
    let mut p = Physics::default();
    let model = character();
    let mut local = model.rest_pose();
    let nodes = model.world_matrices(&local);
    let root = Mat4::from_translation(Vec3::X * 4.0);
    let skin = SkinPose {
        root,
        joints: &model.joint_matrices(0, &nodes),
    };
    let pattern = Pattern::new(assets.model_mesh(source), skin, &[0, 1, 4], true).unwrap();
    assert_eq!(pattern.pins(), &[0, 1]);
    assert_eq!(pattern.surface().positions.len(), 4);
    let mut cape = pattern
        .spawn(&mut p, &mut assets, Fabric::default())
        .unwrap();
    let proxy = BoneCollider::new(
        &mut p,
        &nodes,
        root,
        1,
        Mat4::from_translation(-Vec3::X),
        Shape::Sphere(0.2),
    )
    .unwrap();
    let output = cape.mesh().id();
    assert_ne!(source, output);
    for i in 1..=60 {
        model.sample_animation(0, i as f32 / 60.0, &mut local);
        let nodes = model.world_matrices(&local);
        let joints = model.joint_matrices(0, &nodes);
        cape.animate(
            &mut p,
            SkinPose {
                root,
                joints: &joints,
            },
        )
        .unwrap();
        proxy.animate(&mut p, &nodes, root).unwrap();
        p.step();
    }
    cape.sync(&p, &mut assets).unwrap();
    let verts = &assets.model_mesh(output).vertices;
    assert!(Vec3::from(verts[0].position).distance(Vec3::new(4.0, 1.0, 0.3)) < 1e-4);
    assert_eq!(verts[0].position, verts[4].position);
    assert_ne!(verts[0].uv, verts[4].uv);
    assert!(verts.iter().all(|v| Vec3::from(v.normal).is_normalized()));
    assert_eq!(assets.model_mesh_version(source), 0);
    assert_eq!(assets.model_mesh_version(output), 1);
    assert_eq!(
        assets.model_mesh(source).vertices[0].position,
        Vec3::Y.to_array()
    );
    let bounds = assets.model_mesh_bounds(output, None).unwrap();
    assert!(bounds.max.z >= 0.299 && bounds.min.x > 3.0);
    let collider = p.rigid_matrix(proxy.body).unwrap().w_axis.truncate();
    assert!(collider.distance(Vec3::new(3.0, 0.0, 0.4)) < 1e-4);
    assert!(
        cape.animate(&mut p, SkinPose { root, joints: &[] })
            .is_err()
    );
    cape.reset(
        &mut p,
        SkinPose {
            root: Mat4::IDENTITY,
            ..skin
        },
    )
    .unwrap();
    proxy.reset(&mut p, &nodes, Mat4::IDENTITY).unwrap();
    assert!(p.positions(cape.body()).unwrap().all(|x| x.z == 0.0));
    assert!(
        p.world.soft_bodies[cape.body()]
            .particle_velocities()
            .all(|v| v.length() == 0.0)
    );
    p.step();
    assert!(
        p.positions(cape.body())
            .unwrap()
            .next()
            .unwrap()
            .distance(Vec3::Y)
            < 1e-5
    );
}

#[test]
fn dynamic_mesh_checks_store_and_retains_topology() {
    let mut assets = Assets::default();
    let mut p = Physics::default();
    let block = Volume::cuboid(Vec3::Y, Vec3::splat(0.25), [3; 3]).unwrap();
    let id = p.add_solid(&block, Solid::default()).unwrap();
    let mut mesh = DynamicMesh::from_body(&mut assets, &p, id).unwrap();
    assert_eq!(assets.model_mesh(mesh.id()).indices.len(), 6 * 4 * 2 * 3);
    let ptr = assets.model_mesh(mesh.id()).vertices.as_ptr();
    p.step();
    assert!(mesh.sync(&mut Assets::default(), &p, id).is_err());
    mesh.sync(&mut assets, &p, id).unwrap();
    assert_eq!(ptr, assets.model_mesh(mesh.id()).vertices.as_ptr());
    assert!(assets.model_mesh_bounds(mesh.id(), None).unwrap().max.y < 1.25);
}

#[test]
fn dynamic_mesh_can_be_rebuilt_after_a_topology_change() -> anyhow::Result<()> {
    let mut assets = Assets::default();
    let mut p = Physics::default();
    let cloth = Surface::grid(Vec3::Y, Vec3::X, Vec3::Z, [5; 2])?;
    let id = p.add_cloth(&cloth, Fabric::default(), &[])?;
    let mut old = DynamicMesh::from_body(&mut assets, &p, id)?;
    let soft = &p.world.soft_bodies[id];
    let edge = soft
        .edges()
        .iter()
        .position(|e| matches!(e.vertices, [12, 13] | [13, 12]))
        .unwrap();
    assert!(p.world.tear_soft_body(id, &[edge as u32], &[]).is_some());
    assert!(old.sync(&mut assets, &p, id).is_err());
    let mut rebuilt = DynamicMesh::from_body(&mut assets, &p, id)?;
    p.step();
    rebuilt.sync(&mut assets, &p, id)?;
    assert_eq!(
        assets.model_mesh(rebuilt.id()).vertices.len(),
        p.positions(id)?.len()
    );
    Ok(())
}

#[test]
fn imported_glb_follows_embedded_volume_and_retains_render_indices() -> anyhow::Result<()> {
    let mut assets = Assets::default();
    let id = assets.load_model(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../assets/crate.glb")
            .as_path(),
    )?;
    let source = assets.model(id).nodes[0].primitives[0].mesh;
    let mut p = Physics::default();
    let pose = SkinPose::unskinned(Mat4::from_translation(Vec3::Y));
    let pattern = Pattern::new(assets.model_mesh(source), pose, &[], true)?;
    assert_eq!(pattern.surface().positions.len(), 8);
    let (id, mut mesh) = pattern.spawn_solid(&mut p, &mut assets, 0.38, Solid::default())?;
    assert!(!p.world.soft_bodies[id].cells().is_empty());
    let before = assets.model_mesh(mesh.id()).vertices[0].position;
    for _ in 0..12 {
        p.step();
    }
    mesh.sync(&mut assets, &p, id)?;
    let drawn = assets.model_mesh(mesh.id());
    assert_eq!(drawn.indices, assets.model_mesh(source).indices);
    assert!((before[1] - drawn.vertices[0].position[1] - 0.2).abs() < 0.015);
    assert!(Volume::fill(&Surface::grid(Vec3::ZERO, Vec3::X, Vec3::Z, [3; 2])?, 0.3).is_err());
    Ok(())
}

#[test]
fn coarse_garment_tracks_dense_skin_over_ten_seconds() -> anyhow::Result<()> {
    let mut assets = Assets::default();
    let mut physics = Physics::default();
    let sheet = Surface::grid(Vec3::Y, Vec3::X, Vec3::NEG_Y, [33, 33])?;
    let mut model = ModelMesh {
        vertices: sheet
            .positions
            .iter()
            .map(|&p| ModelVertex {
                position: p.to_array(),
                joints: [0, 1, 0, 0],
                weights: [1.0 - p.x, p.x, 0.0, 0.0],
                uv: [p.x, p.y],
                ..Default::default()
            })
            .collect(),
        indices: sheet.triangles.into_iter().flatten().collect(),
        radius: 2.0,
        morph_targets: vec![],
        default_weights: vec![],
    };
    // Split one UV corner on the free edge and verify that it never opens.
    let last = model.vertices.len() - 1;
    let mut seam = model.vertices[last];
    seam.uv = [0.25, 0.75];
    model.vertices.push(seam);
    *model
        .indices
        .iter_mut()
        .find(|i| **i == last as u32)
        .unwrap() = (last + 1) as u32;
    let skin = SkinPose {
        root: Mat4::IDENTITY,
        joints: &[Mat4::IDENTITY; 2],
    };
    let pins: Vec<_> = (0..33 * 5).collect();
    let pattern = Pattern::new(&model, skin, &pins, true)?;
    let mut garment = pattern.spawn_coarse(&mut physics, &mut assets, Fabric::default(), 0.14)?;
    let count = physics.positions(garment.body())?.len();
    assert!(count < 150 && count > 15, "{count}");
    let mut max_swing = 0.0f32;
    for i in 0..600 {
        let t = i as f32 * STEP;
        let root = Mat4::from_rotation_translation(
            Quat::from_rotation_y(0.15 * (t * 3.0).sin()),
            Vec3::X * (t * 2.0).sin() * 0.15,
        );
        let joints = [
            Mat4::IDENTITY,
            Mat4::from_translation(Vec3::Z * 0.05 * (t * 2.0).sin()),
        ];
        garment.animate(
            &mut physics,
            SkinPose {
                root,
                joints: &joints,
            },
        )?;
        physics.wind(garment.body(), Vec3::Z * 2.0, 1.0)?;
        physics.step();
        garment.sync(&physics, &mut assets)?;
        let drawn = assets.model_mesh(garment.mesh().id());
        assert_eq!(drawn.vertices.len(), model.vertices.len());
        assert_eq!(
            drawn.vertices[last].position,
            drawn.vertices[last + 1].position
        );
        let top = Vec3::from(drawn.vertices[32].position);
        assert!(top.distance((root * joints[1]).transform_point3(Vec3::X + Vec3::Y)) < 1e-5);
        let free = Vec3::from(drawn.vertices[last].position);
        assert!(
            free.is_finite() && free.length() < 2.5,
            "tick {i}: {free:?}"
        );
        max_swing = max_swing.max(free.z);
    }
    assert!(max_swing > 0.3);
    garment.reset(&mut physics, skin)?;
    garment.sync(&physics, &mut assets)?;
    for (v, rest) in assets
        .model_mesh(garment.mesh().id())
        .vertices
        .iter()
        .zip(&model.vertices)
    {
        assert_eq!(v.position, rest.position);
        assert_eq!(v.uv, rest.uv);
    }
    Ok(())
}
