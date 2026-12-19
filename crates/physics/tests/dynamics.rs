use astrae_physics::*;
use glam::{Quat, Vec3};

fn floor(physics: &mut Physics) -> RigidId {
    physics
        .add_rigid(Rigid::new(
            Motion::Fixed,
            Shape::Box {
                half_extents: Vec3::new(5.0, 0.1, 5.0),
            },
            Vec3::NEG_Y * 0.1,
        ))
        .unwrap()
}

fn patch() -> Surface {
    Surface::grid(Vec3::Y, Vec3::X, Vec3::Z, [7, 7]).unwrap()
}

#[test]
fn rigid_motion_queries_and_stale_ids() {
    let mut p = Physics::default();
    floor(&mut p);
    let ball = Rigid::new(Motion::Dynamic, Shape::Sphere(0.2), Vec3::Y * 2.0);
    let id = p.add_rigid(ball).unwrap();
    for _ in 0..120 {
        p.step();
    }
    let center = p.rigid_matrix(id).unwrap().transform_point3(Vec3::ZERO);
    assert!((center.y - 0.2).abs() < 0.01, "{center:?}");
    let hit = p.raycast(Vec3::Y, -2.0 * Vec3::Y, 1.0).unwrap();
    assert_eq!(hit.body, Body::Rigid(id));
    assert!((hit.point.y - 0.4).abs() < 0.01);
    p.impulse(id, center, Vec3::Y * 4.0, 0.0).unwrap();
    p.step();
    assert!(p.rigid_matrix(id).unwrap().w_axis.y > 0.24);
    assert!(p.remove(id));
    let new = p.add_rigid(ball).unwrap();
    assert_ne!(id, new);
    assert!(!p.remove(id));
    assert!(p.rigid_matrix(new).is_some());
}

#[test]
fn pinned_cloth_sags_takes_wind_and_releases() {
    let mut p = Physics::default();
    let id = p.add_cloth(&patch(), Fabric::default(), &[0, 6]).unwrap();
    let soft = &p.world.soft_bodies[id];
    let total: f32 = soft.particles().iter().map(|v| v.mass()).sum();
    assert!((total - 0.25).abs() < 1e-5);
    for _ in 0..15 {
        p.step();
    }
    let pos: Vec<_> = p.positions(id).unwrap().collect();
    assert_eq!(pos[0], Vec3::Y);
    assert_eq!(pos[6], Vec3::X + Vec3::Y);
    assert!(pos[48].y < 0.85, "{:?}", pos[48]);
    for _ in 0..40 {
        p.wind(id, Vec3::Z * 6.0, 1.0).unwrap();
        p.step();
    }
    assert!(p.positions(id).unwrap().last().unwrap().z > 0.25);
    p.pin(id, 0, None).unwrap();
    p.pin(id, 6, None).unwrap();
    for _ in 0..60 {
        p.step();
    }
    assert!(p.positions(id).unwrap().all(|v| v.is_finite() && v.y < 0.0));
    assert!(p.remove(id));
    assert!(p.positions(id).is_err());
    assert!(p.world.colliders.is_empty());
}

#[test]
fn moving_collider_lifts_cloth() {
    let mut p = Physics::default();
    let center = Vec3::new(0.5, 0.65, 0.5);
    let ball = p
        .add_rigid(Rigid::new(Motion::Kinematic, Shape::Sphere(0.25), center))
        .unwrap();
    let sheet = p.add_cloth(&patch(), Fabric::default(), &[]).unwrap();
    for i in 1..=30 {
        p.move_kinematic(ball, center + Vec3::Y * (i as f32 * 0.01), Quat::IDENTITY)
            .unwrap();
        p.step();
    }
    let mid = p.positions(sheet).unwrap().nth(24).unwrap();
    assert!(mid.y > 1.15, "{mid:?}");
    let hit = p
        .raycast(Vec3::new(0.5, 2.0, 0.5), Vec3::NEG_Y, 2.0)
        .unwrap();
    assert_eq!(hit.body, Body::Soft(sheet));
}

#[test]
fn dynamic_ball_loads_a_suspended_sheet() {
    let mut p = Physics::default();
    let mut pins = Vec::new();
    for i in 0..49 {
        if !(7..42).contains(&i) || i % 7 == 0 || i % 7 == 6 {
            pins.push(i);
        }
    }
    let sheet = p.add_cloth(&patch(), Fabric::default(), &pins).unwrap();
    let ball = p
        .add_rigid(Rigid {
            mass: 0.18,
            ..Rigid::new(
                Motion::Dynamic,
                Shape::Sphere(0.17),
                Vec3::new(0.5, 1.45, 0.5),
            )
        })
        .unwrap();
    let mut lowest = 1.0f32;
    for _ in 0..90 {
        p.step();
        lowest = lowest.min(p.positions(sheet).unwrap().nth(24).unwrap().y);
    }
    let y = p.rigid_matrix(ball).unwrap().w_axis.y;
    assert!(lowest < 0.96 && (0.9..1.2).contains(&y), "{lowest} {y}");
}

#[test]
fn elastic_and_plastic_material_respond_differently() {
    let mut p = Physics::default();
    p.set_gravity(Vec3::ZERO).unwrap();
    let mut sets = Vec::new();
    for (x, yield_strain) in [(-1.0, 0.0), (1.0, 0.02)] {
        let center = Vec3::X * x;
        let block = Volume::cuboid(center, Vec3::splat(0.2), [3; 3]).unwrap();
        let id = p
            .add_solid(
                &block,
                Solid {
                    yield_strain,
                    creep: 15.0,
                    ..Default::default()
                },
            )
            .unwrap();
        let soft = &p.world.soft_bodies[id];
        assert!((soft.mass() - 0.4_f32.powi(3) * 120.0).abs() < 0.001);
        for (i, &v) in block.positions.iter().enumerate() {
            // Load only the two end faces so the interior can carry stress.
            if v.y.abs() < 0.19 {
                continue;
            }
            let compressed = center + (v - center) * Vec3::new(1.2, 0.7, 1.2);
            p.pin(id, i as u32, Some(compressed)).unwrap();
        }
        sets.push(id);
    }
    for _ in 0..60 {
        p.step();
    }
    for &id in &sets {
        for i in 0..27 {
            p.pin(id, i, None).unwrap();
        }
    }
    for _ in 0..120 {
        p.step();
    }
    let height = |id| {
        let v = p.positions(id).unwrap().collect::<Vec<_>>();
        v[3 * 2 + 9 + 1].distance(v[9 + 1])
    };
    let (elastic, plastic) = (height(sets[0]), height(sets[1]));
    assert!(
        (elastic - 0.4).abs() < 0.02 && plastic < elastic - 0.03,
        "{elastic} {plastic}"
    );
}

#[test]
fn invalid_geometry_and_inputs_are_rejected_before_insertion() {
    let mut p = Physics::default();
    assert!(Surface::grid(Vec3::ZERO, Vec3::Y, Vec3::Y, [2; 2]).is_err());
    assert!(Volume::cuboid(Vec3::ZERO, Vec3::ONE, [0, 1, 2]).is_err());
    assert!(p.add_cloth(&patch(), Fabric::default(), &[49]).is_err());
    for tri in [[0, 0, 1], [0, 1, 2], [50, 1, 2]] {
        let mut mesh = patch();
        mesh.triangles[0] = tri;
        assert!(p.add_cloth(&mesh, Fabric::default(), &[]).is_err());
    }
    let bad = Volume {
        positions: vec![Vec3::ZERO; 4],
        cells: vec![[0, 1, 2, 3]],
    };
    assert!(p.add_solid(&bad, Solid::default()).is_err());
    assert!(
        p.add_rigid(Rigid::new(
            Motion::Dynamic,
            Shape::Sphere(f32::NAN),
            Vec3::ZERO
        ))
        .is_err()
    );
    assert!(p.world.bodies.is_empty());
}

#[test]
fn clock_is_frame_rate_independent_and_bounds_catchup() {
    for frames in [30, 60, 144] {
        let mut clock = FixedClock::default();
        let mut ticks = 0;
        for _ in 0..frames {
            clock.advance(1.0 / frames as f64, |dt| {
                assert_eq!(dt, STEP);
                ticks += 1;
            });
        }
        assert_eq!(ticks, 60);
        clock.reset();
        assert_eq!(clock.ticks(2.0), (8, 0.0));
    }
}

#[test]
fn attachment_transfers_load_to_rigid_body_and_can_be_released() -> anyhow::Result<()> {
    let mut world = rapier::PhysicsWorld::new();
    world.integration_parameters.dt = 1.0 / 120.0;
    let mut p = Physics::from(world);
    assert_eq!(p.world.integration_parameters.dt, 1.0 / 120.0);
    p.set_gravity(Vec3::ZERO)?;
    let sheet = patch();
    let id = p.add_cloth(&sheet, Fabric::default(), &[])?;
    let pos = Vec3::Y * 1.1;
    let ball = p.add_rigid(Rigid::new(Motion::Dynamic, Shape::Sphere(0.04), pos))?;
    p.attach(id, 0, ball)?;
    p.impulse(id, Vec3::Y, -Vec3::Y * 0.05, 0.4)?;
    for _ in 0..20 {
        p.step();
    }
    assert!(p.rigid_matrix(ball).unwrap().w_axis.y < pos.y - 0.001);
    assert!(p.detach(id, 0)?);
    assert!(!p.detach(id, 0)?);
    p.attach(id, 0, ball)?;
    p.pin(id, 0, Some(Vec3::Y))?;
    assert!(p.world.soft_bodies[id].particle_attachments().is_empty());
    Ok(())
}

#[test]
fn self_contact_keeps_a_free_panel_above_a_pinned_lining() -> anyhow::Result<()> {
    let mut p = Physics::default();
    let mut lining = Surface::grid(Vec3::ZERO, Vec3::X, Vec3::Z, [7, 7])?;
    let front = Surface::grid(
        Vec3::new(0.15, 0.12, 0.15),
        Vec3::X * 0.7,
        Vec3::Z * 0.7,
        [5, 5],
    )?;
    let n = lining.positions.len() as u32;
    lining.positions.extend(front.positions);
    lining
        .triangles
        .extend(front.triangles.into_iter().map(|face| face.map(|i| i + n)));
    let fabric = Fabric {
        self_contact: true,
        radius: 0.008,
        ..Default::default()
    };
    let sheet = p.add_cloth(&lining, fabric, &(0..n).collect::<Vec<_>>())?;
    for _ in 0..90 {
        p.step();
    }
    let centre = p.positions(sheet)?.nth(n as usize + 12).unwrap();
    assert!((0.0..0.04).contains(&centre.y), "{centre:?}");
    Ok(())
}
