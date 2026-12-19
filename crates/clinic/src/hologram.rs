//! HOVL hologram markers: baked per-frame geometry, the shared atlas and the
//! destination marker state machine (ported from the original
//! `hologram_marker.rs` / `office_markers.rs`).

use std::path::Path;

use anyhow::{Result, bail};
use astrae_assets::Assets;
use astrae_assets::model::{
    AlphaMode, ModelMesh, ModelMeshId, ModelVertex, PbrMaterial, PbrMaterialId,
};
use glam::{Mat4, Quat, Vec3};

const ATLAS_PATH: &str = "textures/hovl_studio/UnitySource/HSFiles/Textures/MarkersAtlas1.png";
const ARROW_SPEED: f32 = 0.7;
const SAFE_ZONE_OVERLAP: f32 = 0.3;

pub struct MarkerClip {
    pub fps: u32,
    pub visible_frames: usize,
    pub looping: bool,
    pub frames: Vec<Option<ModelMeshId>>,
}

impl MarkerClip {
    pub fn duration(&self) -> f32 {
        if self.fps == 0 {
            0.0
        } else {
            self.visible_frames as f32 / self.fps as f32
        }
    }

    pub fn frame_at(&self, time: f32) -> Option<ModelMeshId> {
        if time < 0.0 || time >= self.duration() || self.visible_frames == 0 {
            return None;
        }
        let index = ((time * self.fps as f32).round() as usize).min(self.visible_frames - 1);
        self.frames.get(index).copied().flatten()
    }

    pub fn loop_frame_at(&self, time: f32) -> Option<ModelMeshId> {
        if self.visible_frames == 0 {
            return None;
        }
        let index = ((time.max(0.0) * self.fps as f32).floor() as usize) % self.visible_frames;
        self.frames.get(index).copied().flatten()
    }
}

pub struct HoloMarkers {
    pub arrows: MarkerClip,
    pub safe_zone: MarkerClip,
    pub material: PbrMaterialId,
}

impl HoloMarkers {
    pub fn load(assets: &mut Assets, root: &Path) -> Result<Option<Self>> {
        let markers = root.join("vfx/hovl_markers");
        let arrows_path = markers.join("marker_1_arrows.hovl");
        let zone_path = markers.join("marker_8_safe_zone_loop.hovl");
        if !arrows_path.exists() || !zone_path.exists() {
            return Ok(None);
        }
        let atlas = assets.load_texture_file(&root.join(ATLAS_PATH), true)?;
        let material = assets.add_pbr_material(PbrMaterial {
            name: "Hologram marker".to_owned(),
            base_color: [6.0, 6.0, 6.0, 1.0],
            metallic: 0.0,
            roughness: 1.0,
            reflectance: 0.5,
            emissive: [0.0; 3],
            base_color_texture: Some(atlas),
            back_face_texture: None,
            metallic_roughness_texture: None,
            emissive_texture: None,
            normal_texture: None,
            alpha_mode: AlphaMode::Blend,
            double_sided: true,
            unlit: true,
            tile_grid: None,
            print_filter: false,
            hover_border_width: 0.0,
            woven_pattern: false,
        });
        let arrows = load_clip(assets, &arrows_path)?;
        let safe_zone = load_clip(assets, &zone_path)?;
        Ok(Some(Self {
            arrows,
            safe_zone,
            material,
        }))
    }

    pub fn arrows_transform(destination: glam::Vec2) -> Mat4 {
        Mat4::from_scale_rotation_translation(
            Vec3::splat(0.5),
            Quat::IDENTITY,
            Vec3::new(destination.x, 0.035, destination.y),
        )
    }

    pub fn zone_transform(destination: glam::Vec2) -> Mat4 {
        Mat4::from_scale_rotation_translation(
            Vec3::splat(0.2),
            Quat::IDENTITY,
            Vec3::new(destination.x, 0.035, destination.y),
        )
    }

    pub fn safe_zone_delay(&self) -> f32 {
        (self.arrows.duration() / ARROW_SPEED - SAFE_ZONE_OVERLAP).max(0.0)
    }
}

#[derive(Default)]
pub struct MarkerState {
    pub destination: Option<glam::Vec2>,
    pub elapsed: f32,
}

impl MarkerState {
    pub fn update(&mut self, destination: Option<glam::Vec2>, dt: f32) {
        if destination != self.destination {
            self.destination = destination;
            self.elapsed = 0.0;
        } else if destination.is_some() {
            self.elapsed += dt;
        }
    }

    pub fn arrow_time(&self) -> f32 {
        self.elapsed * ARROW_SPEED
    }
}

fn load_clip(assets: &mut Assets, path: &Path) -> Result<MarkerClip> {
    let bytes = std::fs::read(path)?;
    let mut reader = Reader {
        bytes: &bytes,
        offset: 0,
    };
    if reader.u32()? != 0x484f_564c {
        bail!("{}: invalid HOVL geometry bake", path.display());
    }
    let fps = reader.u32()?;
    let frame_count = reader.u32()? as usize;
    let emitter_count = reader.u32()? as usize;
    if fps == 0 || frame_count == 0 || emitter_count == 0 {
        bail!("{}: empty HOVL marker", path.display());
    }
    let mut frame_positions: Vec<Vec<[f32; 3]>> = vec![Vec::new(); frame_count];
    let mut frame_uvs: Vec<Vec<[f32; 2]>> = vec![Vec::new(); frame_count];
    let mut frame_colors: Vec<Vec<[f32; 4]>> = vec![Vec::new(); frame_count];
    let mut frame_indices: Vec<Vec<u32>> = vec![Vec::new(); frame_count];
    for _ in 0..emitter_count {
        let name_size = reader.u32()? as usize;
        reader.take(name_size)?;
        let _billboard = reader.u32()? != 0;
        let _emission = reader.f32()?;
        for frame in 0..frame_count {
            let vertex_count = reader.u32()? as usize;
            let index_count = reader.u32()? as usize;
            if vertex_count == 0 && index_count == 0 {
                continue;
            }
            if vertex_count == 0 || index_count == 0 || index_count % 3 != 0 {
                bail!("{}: invalid HOVL frame geometry", path.display());
            }
            let base = frame_positions[frame].len() as u32;
            for _ in 0..vertex_count {
                frame_positions[frame].push(reader.floats::<3>()?);
            }
            for _ in 0..vertex_count {
                frame_uvs[frame].push(reader.floats::<2>()?);
            }
            for _ in 0..vertex_count {
                frame_colors[frame].push(reader.floats::<4>()?);
            }
            for _ in 0..index_count {
                let index = reader.u32()?;
                if index as usize >= vertex_count {
                    bail!("{}: HOVL index out of range", path.display());
                }
                frame_indices[frame].push(base + index);
            }
        }
    }
    if reader.offset != bytes.len() {
        bail!("{}: trailing HOVL data", path.display());
    }
    let visible_frames = frame_positions
        .iter()
        .rposition(|positions| !positions.is_empty())
        .map_or(0, |index| index + 1);
    if visible_frames == 0 {
        bail!("{}: HOVL marker has no visible frames", path.display());
    }
    let mut frames = Vec::with_capacity(visible_frames);
    for frame in 0..visible_frames {
        if frame_positions[frame].is_empty() {
            frames.push(None);
            continue;
        }
        let mut vertices = Vec::with_capacity(frame_positions[frame].len());
        let mut radius = 0.0f32;
        for index in 0..frame_positions[frame].len() {
            let position = frame_positions[frame][index];
            radius = radius.max(Vec3::from_array(position).length());
            vertices.push(ModelVertex {
                position,
                normal: [0.0, 1.0, 0.0],
                uv: frame_uvs[frame][index],
                joints: [0; 4],
                weights: [1.0, 0.0, 0.0, 0.0],
                color: frame_colors[frame][index],
            });
        }
        let mesh = assets.add_model_mesh(ModelMesh {
            vertices,
            indices: frame_indices[frame].clone(),
            radius,
            morph_targets: Vec::new(),
            default_weights: Vec::new(),
        });
        frames.push(Some(mesh));
    }
    Ok(MarkerClip {
        fps,
        visible_frames,
        looping: path
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.ends_with("_loop.hovl")),
        frames,
    })
}

struct Reader<'a> {
    bytes: &'a [u8],
    offset: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, count: usize) -> Result<&'a [u8]> {
        let end = self
            .offset
            .checked_add(count)
            .filter(|end| *end <= self.bytes.len());
        let Some(end) = end else {
            bail!("truncated HOVL file");
        };
        let slice = &self.bytes[self.offset..end];
        self.offset = end;
        Ok(slice)
    }

    fn u32(&mut self) -> Result<u32> {
        let bytes = self.take(4)?;
        Ok(u32::from_le_bytes(bytes.try_into().unwrap()))
    }

    fn f32(&mut self) -> Result<f32> {
        let bytes = self.take(4)?;
        let value = f32::from_le_bytes(bytes.try_into().unwrap());
        if !value.is_finite() {
            bail!("non-finite HOVL float");
        }
        Ok(value)
    }

    fn floats<const N: usize>(&mut self) -> Result<[f32; N]> {
        let mut values = [0.0; N];
        for value in &mut values {
            *value = self.f32()?;
        }
        Ok(values)
    }
}
