//! Exercise the library with the real animation state machine, without
//! changing the regular game's choice of renderer or simulation.
use super::*;
use astrae_physics::{BoneCollider, Fabric, Pattern, Physics, STEP, SkinPose};

fn skin(character: &Character, slot: usize) -> SkinPose<'_> {
    SkinPose {
        root: character.root_matrix(),
        joints: &character.robe.as_ref().unwrap().joint_sets[slot],
    }
}

#[test]
fn walking_character_drives_robe_and_leg_colliders() -> Result<()> {
    let root = crate::test_assets_root();
    let mut assets = Assets::default();
    let mut hero = Character::spawn(
        &mut assets,
        &root.join("scenes/character/assembled.glb"),
        Vec3::ZERO,
        0.0,
        1.5,
    )?;
    hero.wear_robe(&mut assets, &root.join(ROBE_ASSET))?;
    let part = hero
        .robe
        .as_ref()
        .unwrap()
        .parts
        .iter()
        .find(|p| p.skin.is_some() && assets.pbr_material(p.material).name == "RobeMaterial")
        .copied()
        .unwrap();
    let slot = part.skin.unwrap();
    let source = assets.model_mesh(part.mesh);
    let pose = skin(&hero, slot);
    let mut pattern = Pattern::new(source, pose, &[], true)?;
    let positions = &pattern.surface().positions;
    let bottom = positions.iter().map(|p| p.y).fold(f32::INFINITY, f32::min);
    let top = positions
        .iter()
        .map(|p| p.y)
        .fold(f32::NEG_INFINITY, f32::max);
    let waist = bottom + 0.4 * (top - bottom);
    pattern.set_pins_by(|_, p| p.y > waist);
    let vertex_count = source.vertices.len();
    let collar = source
        .vertices
        .iter()
        .position(|v| pose.point(v).unwrap().y > top - 0.01)
        .unwrap();
    let hem = source
        .vertices
        .iter()
        .position(|v| pose.point(v).unwrap().y < bottom + 0.01)
        .unwrap();
    let mut physics = Physics::default();
    let mut legs = Vec::new();
    for leg in &hero.feet.as_ref().unwrap().legs {
        for (bones, radius) in [([leg.thigh, leg.calf], 0.07), ([leg.calf, leg.foot], 0.045)] {
            legs.push(BoneCollider::between(
                &mut physics,
                &hero.world,
                pose.root,
                bones,
                radius,
            )?);
        }
    }
    let mut robe = pattern.spawn_coarse(&mut physics, &mut assets, Fabric::default(), 0.0525)?;
    let particles = physics.positions(robe.body())?.len();
    assert!(particles < vertex_count / 4);
    let mut peak = 0.0_f32;
    hero.set_motion(Motion::Walk(0.8), &assets);
    for _ in 0..180 {
        hero.advance(STEP, &assets);
        let pose = skin(&hero, slot);
        for leg in &legs {
            leg.animate(&mut physics, &hero.world, pose.root)?;
        }
        robe.animate(&mut physics, pose)?;
        physics.step();
        robe.sync(&physics, &mut assets)?;
        let output = &assets.model_mesh(robe.mesh().id()).vertices;
        let source = &assets.model_mesh(part.mesh).vertices;
        assert_eq!(output.len(), vertex_count);
        let error =
            |i: usize| Vec3::from(output[i].position).distance(pose.point(&source[i]).unwrap());
        assert!(error(collar) < 0.0001);
        peak = peak.max(error(hem));
        assert!(
            output
                .iter()
                .all(|v| Vec3::from(v.position).distance(hero.position) < 3.0)
        );
    }
    eprintln!("robe: {particles} particles, {vertex_count} vertices, peak hem offset {peak:.3} m");
    assert!(peak > 0.01 && peak < 0.8);
    Ok(())
}
