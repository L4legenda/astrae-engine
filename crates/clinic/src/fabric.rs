//! Animated, standalone fabric sample from the Bevy project.

use std::{f32::consts::FRAC_PI_2, path::Path};

use anyhow::Result;
use astrae_assets::{
    Assets,
    model::{ModelMesh, ModelMeshId, ModelVertex, PbrMaterial, PbrMaterialId},
};
use astrae_render::{Gpu, Light, PbrFrame, PbrObject, PbrRenderer, PostProcess, Tonemap};
use glam::{Mat4, Vec3};

use crate::scene::srgb_to_linear;

pub struct Swatch {
    assets: Assets,
    mesh: ModelMeshId,
    material: PbrMaterialId,
    pub time: f32,
}

impl Swatch {
    pub fn new(time: f32) -> Self {
        let mut assets = Assets::default();
        let mesh = assets.add_model_mesh(mesh());
        let [r, g, b] = srgb_to_linear([0.07, 0.65, 0.68]);
        let material = assets.add_pbr_material(PbrMaterial {
            name: "Woven fabric".to_owned(),
            base_color: [r, g, b, 1.0],
            roughness: 0.8,
            double_sided: true,
            woven_pattern: true,
            ..Default::default()
        });
        Self {
            assets,
            mesh,
            material,
            time,
        }
    }

    pub fn render(
        &self,
        gpu: &Gpu,
        renderer: &mut PbrRenderer,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        size: [u32; 2],
    ) -> Result<()> {
        let [width, height] = size.map(|value| value as f32);
        let eye = Vec3::new(0.0, 0.25, 3.8);
        let view = Mat4::look_at_rh(eye, Vec3::ZERO, Vec3::Y);
        let projection = Mat4::perspective_rh(FRAC_PI_2 / 2.0, width / height, 0.05, 100.0);
        let objects = [PbrObject::new(
            self.mesh,
            self.material,
            Mat4::from_rotation_y(FRAC_PI_2 * 0.15 + self.time * 0.45),
        )];
        let lights = [Light::directional(
            Vec3::new(-0.9, -1.5, -1.5),
            Vec3::ONE,
            5.0,
        )];
        let [r, g, b] = srgb_to_linear([0.012, 0.018, 0.032]);
        renderer.render_into(
            gpu,
            &self.assets,
            encoder,
            target,
            &PbrFrame {
                view_projection: projection * view,
                camera_position: eye,
                ambient: [0.68; 3],
                clear: wgpu::Color {
                    r: r.into(),
                    g: g.into(),
                    b: b.into(),
                    a: 1.0,
                },
                lights: &lights,
                objects: &objects,
                viewport: [width, height],
                clip_plane: [0.0, 0.0, 0.0, 1.0],
                time: self.time,
                post: PostProcess {
                    tonemap: Tonemap::AgX,
                    ..Default::default()
                },
                environment: [0.0; 2],
            },
        )
    }
}

pub fn screenshot(time: f32, size: [u32; 2], path: &Path) -> Result<()> {
    let fabric = Swatch::new(time);
    crate::capture_scene(size, path, |gpu, renderer, encoder, target| {
        fabric.render(gpu, renderer, encoder, target, size)
    })
}

fn mesh() -> ModelMesh {
    const CELLS: u32 = 49;
    const STRIDE: u32 = CELLS + 1;
    let mut vertices = Vec::with_capacity((STRIDE * STRIDE) as usize);
    let mut indices = Vec::with_capacity((CELLS * CELLS * 6) as usize);
    let mut radius = 0.0_f32;
    for row in 0..STRIDE {
        for column in 0..STRIDE {
            let u = column as f32 / CELLS as f32;
            let v = row as f32 / CELLS as f32;
            let x = (u - 0.5) * 2.35;
            let y = (0.5 - v) * 1.65;
            let wave = 3.8 * x + y;
            let position = Vec3::new(x, y, wave.sin() * 0.10);
            let slope = wave.cos() * 0.10;
            let normal = Vec3::new(-3.8 * slope, -slope, 1.0).normalize();
            radius = radius.max(position.length());
            vertices.push(ModelVertex {
                position: position.to_array(),
                normal: normal.to_array(),
                uv: [u, v],
                color: [1.0; 4],
                ..Default::default()
            });
            if row < CELLS && column < CELLS {
                let top = row * STRIDE + column;
                let bottom = top + STRIDE;
                indices.extend([top, bottom, top + 1, top + 1, bottom, bottom + 1]);
            }
        }
    }
    ModelMesh {
        vertices,
        indices,
        radius,
        morph_targets: vec![],
        default_weights: vec![],
    }
}
