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
pub const DEFAULT_MARKER: &str = "vfx/hovl_markers/marker_1_arrows_loop.hovl";
const ARROW_SPEED: f32 = 0.7;
const LOOP_PERIOD: f32 = 1.0;
const SAFE_ZONE_OVERLAP: f32 = 0.3;

pub struct MarkerClip {
    pub min: Vec3,
    pub max: Vec3,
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

    /// Each new one-second emission can overlap the tail of the previous one.
    fn frames_at(&self, time: f32) -> impl Iterator<Item = ModelMeshId> + '_ {
        let cycle = (time / LOOP_PERIOD).floor();
        let count = if self.looping {
            (self.duration() / LOOP_PERIOD).ceil() as usize
        } else {
            1
        };
        (0..count).filter_map(move |cohort| {
            let age = if self.looping {
                let birth = cycle - cohort as f32;
                if birth < 0.0 {
                    return None;
                }
                time - birth * LOOP_PERIOD
            } else {
                time
            };
            if age < 0.0 || age >= self.duration() {
                return None;
            }
            let frame = (age * self.fps as f32).round() as usize;
            self.frames.get(frame).copied().flatten()
        })
    }

    pub fn append(
        &self,
        objects: &mut Vec<astrae_render::PbrObject<'_>>,
        material: PbrMaterialId,
        transform: Mat4,
        time: f32,
    ) {
        for mesh in self.frames_at(time) {
            let mut object = astrae_render::PbrObject::new(mesh, material, transform);
            object.billboards = true;
            objects.push(object);
        }
    }

    pub fn replay_time(&self, elapsed: f32) -> f32 {
        if self.looping {
            elapsed
        } else {
            elapsed % (self.duration() + 0.6)
        }
    }
}

pub struct HoloMarkers {
    pub arrows: MarkerClip,
    pub safe_zone: MarkerClip,
    pub material: PbrMaterialId,
}

impl HoloMarkers {
    pub fn load(assets: &mut Assets, root: &Path) -> Result<Option<Self>> {
        let markers = crate::asset_paths::Redirects::read(root)?;
        let arrows_path = root.join(markers.resolve("vfx/hovl_markers/marker_1_arrows.hovl")?);
        let zone_path =
            root.join(markers.resolve("vfx/hovl_markers/marker_8_safe_zone_loop.hovl")?);
        if !arrows_path.exists() || !zone_path.exists() {
            return Ok(None);
        }
        let material = load_material(assets, root)?;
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

pub fn load_material(assets: &mut Assets, root: &Path) -> Result<PbrMaterialId> {
    let path = crate::asset_paths::resolve_asset_path(root, ATLAS_PATH)?;
    let atlas = assets.load_texture_file(&root.join(path), true)?;
    Ok(assets.add_pbr_material(PbrMaterial {
        name: "Hologram marker".to_owned(),
        base_color: [1.0; 4],
        base_color_texture: Some(atlas),
        alpha_mode: AlphaMode::Blend,
        double_sided: true,
        unlit: true,
        ..Default::default()
    }))
}

pub fn load_clip(assets: &mut Assets, path: &Path) -> Result<MarkerClip> {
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
    if fps == 0
        || frame_count == 0
        || emitter_count == 0
        || frame_count.saturating_mul(emitter_count) > bytes.len() / 8
    {
        bail!("{}: invalid HOVL marker size", path.display());
    }
    // All emitters share their atlas and blend mode. Bake emission into the
    // vertex tint and batch a whole frame into a single draw per active cycle.
    let mut geometry: Vec<(Vec<ModelVertex>, Vec<u32>)> = vec![Default::default(); frame_count];
    let mut min = Vec3::splat(f32::INFINITY);
    let mut max = Vec3::splat(f32::NEG_INFINITY);
    for _ in 0..emitter_count {
        let name_size = reader.u32()? as usize;
        reader.take(name_size)?;
        let billboard = reader.u32()? != 0;
        let emission = reader.f32()?;
        for (vertices, indices) in &mut geometry {
            let vertex_count = reader.u32()? as usize;
            let index_count = reader.u32()? as usize;
            if vertex_count == 0 && index_count == 0 {
                continue;
            }
            if vertex_count == 0
                || index_count == 0
                || !index_count.is_multiple_of(3)
                || billboard && !vertex_count.is_multiple_of(4)
                || vertex_count > (reader.bytes.len() - reader.offset) / 36
            {
                bail!("{}: invalid HOVL frame geometry", path.display());
            }
            let base = vertices.len();
            for _ in 0..vertex_count {
                let position = reader.floats::<3>()?;
                min = min.min(position.into());
                max = max.max(position.into());
                vertices.push(ModelVertex {
                    position,
                    normal: position,
                    weights: [1.0, 0.0, 0.0, 0.0],
                    ..Default::default()
                });
            }
            let added = &mut vertices[base..];
            if billboard {
                for quad in added.chunks_exact_mut(4) {
                    let center = quad.iter().map(|v| Vec3::from(v.position)).sum::<Vec3>() * 0.25;
                    for vertex in quad {
                        vertex.normal = center.to_array();
                    }
                }
            }
            for vertex in &mut *added {
                vertex.uv = reader.floats::<2>()?;
            }
            for vertex in added {
                let [r, g, b, a] = reader.floats::<4>()?;
                vertex.color = [r * emission, g * emission, b * emission, a];
            }
            for _ in 0..index_count {
                let index = reader.u32()? as usize;
                if index >= vertex_count {
                    bail!("{}: HOVL index out of range", path.display());
                }
                indices.push((base + index).try_into()?);
            }
        }
    }
    if reader.offset != bytes.len() {
        bail!("{}: trailing HOVL data", path.display());
    }
    let visible_frames = geometry
        .iter()
        .rposition(|(vertices, _)| !vertices.is_empty())
        .map_or(0, |index| index + 1);
    if visible_frames == 0 {
        bail!("{}: HOVL marker has no visible frames", path.display());
    }
    let frames = geometry
        .into_iter()
        .take(visible_frames)
        .map(|(vertices, indices)| {
            if vertices.is_empty() {
                return None;
            }
            let radius = vertices
                .iter()
                .map(|v| Vec3::from(v.position).length_squared())
                .fold(0.0_f32, f32::max)
                .sqrt();
            Some(assets.add_model_mesh(ModelMesh {
                vertices,
                indices,
                radius,
                morph_targets: Vec::new(),
                default_weights: Vec::new(),
            }))
        })
        .collect();
    Ok(MarkerClip {
        min,
        max,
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overlapping_emissions_use_nearest_frames_and_stop_at_the_end() {
        let mut clip = MarkerClip {
            min: Vec3::ZERO,
            max: Vec3::ONE,
            fps: 10,
            visible_frames: 14,
            looping: true,
            frames: (0..14).map(|n| Some(ModelMeshId(n))).collect(),
        };
        assert!(clip.frames_at(-0.01).next().is_none());
        assert_eq!(clip.frames_at(0.06).next(), Some(ModelMeshId(1)));
        assert_eq!(
            clip.frames_at(1.09).collect::<Vec<_>>(),
            [ModelMeshId(1), ModelMeshId(11)]
        );
        assert_eq!(clip.frames_at(12.5).count(), 1);
        clip.looping = false;
        assert_eq!(clip.frames_at(1.09).count(), 1);
        assert_eq!(clip.frames_at(1.4).count(), 0);
    }

    #[test]
    fn all_marker_clips_have_geometry_and_match_baked_durations() {
        let root = crate::test_assets_root();
        let manifest: serde_json::Value = serde_json::from_slice(
            &std::fs::read(root.join("vfx/hovl_markers/manifest.json")).unwrap(),
        )
        .unwrap();
        for entry in manifest["clips"].as_array().unwrap() {
            let mut assets = Assets::default();
            let file = entry["file"].as_str().unwrap();
            let path = root.join("vfx/hovl_markers").join(file);
            let clip = load_clip(&mut assets, &path).unwrap();
            assert!(
                (clip.duration() - entry["visible_duration_seconds"].as_f64().unwrap() as f32)
                    .abs()
                    < 1e-5,
                "{file}"
            );
            assert!(clip.max.is_finite() && clip.min.is_finite() && clip.max != clip.min);
        }
    }
}
