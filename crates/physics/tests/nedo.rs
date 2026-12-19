#![cfg(feature = "nedo")]

use astrae_physics::{
    Fabric, Surface,
    nedo::{Capsule, Frame, Nedo},
};
use glam::Vec3;

#[test]
#[ignore = "requires a native wgpu adapter"]
fn metal_or_vulkan_neural_cloth() -> anyhow::Result<()> {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let adapter = pollster::block_on(instance.request_adapter(&Default::default()))?;
    let (device, queue) = pollster::block_on(adapter.request_device(&Default::default()))?;
    eprintln!("GPU: {}", adapter.get_info().name);
    let program = Nedo::new(&device, &queue)?;
    let mesh = Surface::grid(Vec3::ZERO, Vec3::X * 0.5, Vec3::Z * 0.5, [2; 2])?;
    let mut cloth = program.cloth(&mesh, Fabric::default(), &[0, 1])?;
    assert!(cloth.step(&Frame::default()).is_err());
    let pins = [Vec3::Y * 0.02, Vec3::new(0.5, 0.02, 0.0)];
    cloth.step(&Frame {
        targets: &pins,
        iterations: 3,
        ..Frame::default()
    })?;
    let x = cloth.read_positions()?;
    assert_eq!(&x[..2], &pins);
    // Independent NumPy evaluation of network.py (FP64, original checkpoint)
    // on the same graph after three successive gradient/history updates.
    let expected = [
        Vec3::new(-0.00010212555, -0.0026785746, 0.4995346),
        Vec3::new(0.49989983, -0.0027361515, 0.4996026),
    ];
    for (point, reference) in x[2..].iter().zip(expected) {
        assert!(
            point.distance(reference) < 2e-6,
            "{point:?} vs {reference:?}"
        );
    }

    // A teleport must remove the previous velocity without losing masses.
    assert!(cloth.reset(&mesh.positions[1..]).is_err());
    assert!(cloth.reset(&[Vec3::NAN; 4]).is_err());
    assert_eq!(cloth.read_positions()?, x);
    let translated: Vec<_> = mesh.positions.iter().map(|&p| p + 2.0 * Vec3::Y).collect();
    cloth.reset(&translated)?;
    assert_eq!(cloth.read_positions()?, translated);
    let rest_frame = Frame {
        acceleration: Vec3::ZERO,
        targets: &translated[..2],
        ..Frame::default()
    };
    let mut at_rest = mesh.clone();
    at_rest.positions.clone_from(&translated);
    let mut fresh = program.cloth(&at_rest, Fabric::default(), &[0, 1])?;
    fresh.step(&rest_frame)?;
    cloth.step(&rest_frame)?;
    let reset_points = cloth.read_positions()?;
    let fresh_points = fresh.read_positions()?;
    for ((point, initial), &rest) in reset_points.iter().zip(&fresh_points).zip(&translated) {
        assert!(point.distance(*initial) < 2e-6, "{point:?} vs {initial:?}");
        assert!(point.distance(rest) < 2e-6, "{point:?} vs {rest:?}");
    }
    for _ in 1..60 {
        cloth.step(&rest_frame)?;
    }
    for (point, rest) in cloth.read_positions()?.iter().zip(translated) {
        assert!(point.distance(rest) < 2e-6, "drift: {point:?} vs {rest:?}");
    }
    cloth.reset(&mesh.positions)?;
    cloth.step(&Frame {
        targets: &pins,
        iterations: 3,
        ..Frame::default()
    })?;
    for (point, reference) in cloth.read_positions()?.iter().zip(&x) {
        assert!(point.distance(*reference) < 2e-6);
    }

    let mesh = Surface::grid(Vec3::Y, Vec3::X, Vec3::Z, [9, 9])?;
    let mut cloth = program.cloth(&mesh, Fabric::default(), &[0, 8])?;
    let center = Vec3::new(0.5, 0.45, 0.5);
    let capsule = Capsule {
        a: center,
        b: center,
        radius: 0.26,
    };
    let mut targets = [Vec3::Y, Vec3::Y + Vec3::X];
    for tick in 0..120 {
        targets[1].y = 1.0 + 0.05 * (tick as f32 * 0.05).sin();
        cloth.step(&Frame {
            targets: &targets,
            floor_y: Some(0.0),
            capsules: &[capsule],
            ..Frame::default()
        })?;
    }
    let x = cloth.read_positions()?;
    assert_eq!(x[0], targets[0]);
    assert_eq!(x[8], targets[1]);
    assert!(
        x.iter()
            .all(|v| v.is_finite() && v.distance(center) >= 0.2649 && v.y >= 0.0049)
    );
    let stretch = mesh
        .triangles
        .iter()
        .flat_map(|&[a, b, c]| [(a, b), (b, c), (a, c)])
        .map(|(i, j)| {
            let (i, j) = (i as usize, j as usize);
            x[i].distance(x[j]) / mesh.positions[i].distance(mesh.positions[j])
        })
        .fold(0.0, f32::max);
    eprintln!("hem={:?}, max stretch={stretch}", x[76]);
    assert!(x[76].y < 0.85 && stretch < 1.25);
    Ok(())
}
