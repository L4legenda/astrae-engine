//! Static effects encode gradient position in U and highlight strength in V.
//! Alpha stays authored, so recolouring does not alter coverage.
use super::*;
use crate::MeshId;

#[derive(Clone, Copy, Debug, PartialEq, Deserialize, serde::Serialize)]
pub struct ColorGradient {
    pub start: [f32; 3],
    pub middle: [f32; 3],
    pub end: [f32; 3],
    pub midpoint: f32,
}

impl ColorGradient {
    pub fn sample(&self, t: f32) -> [f32; 3] {
        let mid = self.midpoint.clamp(0.05, 0.95);
        let (a, b, f) = if t < mid {
            (self.start, self.middle, t / mid)
        } else {
            (self.middle, self.end, (t - mid) / (1. - mid))
        };
        Vec3::from_array(a)
            .lerp(b.into(), f.clamp(0., 1.))
            .to_array()
    }

    pub fn tint(&self, mesh: &mut ModelMesh) {
        for v in &mut mesh.vertices {
            let [position, highlight] = v.uv;
            let rgb =
                Vec3::from_array(self.sample(position)).lerp(Vec3::ONE, highlight.clamp(0., 1.));
            v.color[..3].copy_from_slice(&rgb.to_array());
        }
    }
}

/// A private copy of the static model for one scene node. Reuse the same
/// vertex buffers during colour drags without changing other instances.
pub struct GradientView {
    mesh: MeshId,
    color: ColorGradient,
}

impl GradientView {
    pub fn new(assets: &mut Assets, mesh: MeshId, color: ColorGradient) -> Option<Self> {
        let source = assets.scene_model(mesh)?;
        let model = assets.model(source);
        if !model.animations.is_empty() || !model.skins.is_empty() {
            return None;
        }
        let mut model = model.clone();
        for part in model.nodes.iter_mut().flat_map(|n| &mut n.primitives) {
            let mut data = assets.model_mesh(part.mesh).clone();
            color.tint(&mut data);
            part.mesh = assets.add_model_mesh(data);
        }
        let id = ModelId(assets.models.len());
        assets.models.push(StoredModel {
            model,
            clip_source: None,
            animation_file: None,
            order: assets.models[source.0].order.clone(),
            hidden_garments: Vec::new(),
        });
        let mesh = assets.add_mesh(assets.mesh(mesh).clone());
        assets.scene_models.insert(mesh, Some(id));
        assets.scene_geometry.insert(mesh, id);
        Some(Self { mesh, color })
    }

    pub fn update(&mut self, assets: &mut Assets, color: ColorGradient) -> MeshId {
        if self.color != color {
            let model = assets.scene_model(self.mesh).unwrap();
            let parts: Vec<_> = assets
                .model(model)
                .nodes
                .iter()
                .flat_map(|n| &n.primitives)
                .map(|p| p.mesh)
                .collect();
            for id in parts {
                let mut data = assets.model_mesh(id).clone();
                color.tint(&mut data);
                assets.replace_model_mesh(id, data);
            }
            self.color = color;
        }
        self.mesh
    }
}
