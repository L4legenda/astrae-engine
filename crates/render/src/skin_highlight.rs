//! Optional preview of the skin influenced by a set of model nodes. This pass
//! never changes the model, materials, shadows or motion history. Only the
//! triangles touched by the current selection are reskinned for the overlay.
use crate::{Gpu, PbrObject};
use astrae_assets::{
    Assets,
    model::{ModelId, ModelMesh, ModelMeshId, ModelVertex},
};
use glam::{Mat4, Vec2, Vec3, Vec4};
use std::ops::Range;
use wgpu::util::DeviceExt;

type Vertex = [f32; 6];

#[derive(Default)]
pub struct SkinHighlight {
    model: Option<ModelId>,
    joints: Vec<usize>,
    through: bool,
    parts: Vec<Part>,
    vertices: Vec<Vertex>,
    indices: Vec<u32>,
    buffers: Option<(wgpu::Buffer, wgpu::Buffer)>,
    pass: Option<Pass>,
}

struct Part {
    mesh: ModelMeshId,
    /// Original vertex index and influence for the reduced triangle set.
    samples: Vec<(usize, f32)>,
    offset: usize,
    range: Range<u32>,
    visible: bool,
}

fn influence(vertex: &ModelVertex, selected: &[bool]) -> f32 {
    let mut sum = 0.;
    for (&joint, &weight) in vertex.joints.iter().zip(&vertex.weights) {
        if selected.get(usize::from(joint)) == Some(&true) {
            sum += weight;
        }
    }
    // Suppress traces of neighbouring joints while keeping the root blended
    // where a strand shares its weights with the head or the torso.
    let t = ((sum - 0.025) / 0.30).clamp(0., 1.);
    t * t * (3. - 2. * t)
}

fn project(vertex: &ModelVertex, palette: &[Mat4], transform: Mat4) -> Vec4 {
    let pos = Vec3::from_array(vertex.position).extend(1.);
    let mut skinned = Vec4::ZERO;
    for (&joint, &weight) in vertex.joints.iter().zip(&vertex.weights) {
        if weight > 0.
            && let Some(m) = palette.get(usize::from(joint))
        {
            skinned += (*m * pos) * weight;
        }
    }
    transform * skinned
}

// Most selections occupy only a small fraction of the viewport. The tint
// shader samples five texels per pixel, so restrict it to this projection.
struct Bounds {
    min: Vec2,
    max: Vec2,
}

impl Bounds {
    fn empty() -> Self {
        Self {
            min: Vec2::ONE,
            max: Vec2::NEG_ONE,
        }
    }

    fn include(&mut self, p: Vec4) {
        if p.w > 0. {
            let v = Vec2::new(p.x, -p.y) / p.w;
            self.min = self.min.min(v);
            self.max = self.max.max(v);
        } else {
            // A triangle crossing the eye plane needs homogeneous clipping.
            self.min = Vec2::NEG_ONE;
            self.max = Vec2::ONE;
        }
    }

    fn scissor(&self, width: u32, height: u32) -> Option<[u32; 4]> {
        let half = Vec2::new(width as f32, height as f32) * 0.5;
        let to_screen = |ndc: Vec2| (Vec2::ONE + ndc.clamp(Vec2::NEG_ONE, Vec2::ONE)) * half;
        let min = to_screen(self.min).floor().as_uvec2();
        let max = to_screen(self.max).ceil().as_uvec2();
        min.cmplt(max)
            .all()
            .then(|| [min.x, min.y, max.x - min.x, max.y - min.y])
    }
}

impl SkinHighlight {
    pub fn active(&self) -> bool {
        !self.parts.is_empty()
    }

    pub fn clear(&mut self) -> bool {
        let active = self.active();
        self.reset_geometry();
        // Release both the mask and the reference to the old scene depth
        // when closing the tool. Keep the shader pipelines for next time.
        if let Some(pass) = &mut self.pass {
            pass.mask = None;
        }
        active
    }

    fn reset_geometry(&mut self) {
        self.model = None;
        self.joints.clear();
        self.parts.clear();
        self.vertices.clear();
        self.indices.clear();
        self.buffers = None;
    }

    /// Returns whether the viewport must be repainted. Model node indices are
    /// converted to palette slots separately for each skin.
    pub fn select(
        &mut self,
        assets: &Assets,
        id: ModelId,
        joints: &[usize],
        through: bool,
    ) -> bool {
        let changed = self.through != through;
        self.through = through;
        if self.model == Some(id) && self.joints == joints {
            return changed;
        }
        self.reset_geometry();
        self.model = Some(id);
        self.joints.extend_from_slice(joints);
        let model = assets.model(id);
        let mut mask = vec![false; model.nodes.len()];
        for &index in joints {
            if let Some(value) = mask.get_mut(index) {
                *value = true;
            }
        }
        for (skin_id, skin) in model.skins.iter().enumerate() {
            let selected: Vec<_> = skin
                .joints
                .iter()
                .map(|&node| mask.get(node).copied().unwrap_or(false))
                .collect();
            if !selected.contains(&true) {
                continue;
            }
            for node in &model.nodes {
                if node.skin == Some(skin_id) && node.visible {
                    for primitive in &node.primitives {
                        self.add_part(primitive.mesh, assets.model_mesh(primitive.mesh), &selected);
                    }
                }
            }
        }
        true
    }

    fn add_part(&mut self, id: ModelMeshId, mesh: &ModelMesh, selected: &[bool]) {
        let weights: Vec<_> = mesh
            .vertices
            .iter()
            .map(|v| influence(v, selected))
            .collect();
        if !weights.iter().any(|&w| w > 0.) {
            return;
        }
        let mut remap = vec![u32::MAX; weights.len()];
        let mut samples = Vec::new();
        let offset = self.vertices.len();
        let start = self.indices.len() as u32;
        for triangle in mesh.indices.chunks_exact(3) {
            if !triangle.iter().any(|&i| weights[i as usize] > 0.) {
                continue;
            }
            for &i in triangle {
                let i = i as usize;
                if remap[i] == u32::MAX {
                    remap[i] = (offset + samples.len()) as u32;
                    samples.push((i, weights[i]));
                }
                self.indices.push(remap[i]);
            }
        }
        if !samples.is_empty() {
            self.vertices.resize(offset + samples.len(), [0.; 6]);
            self.parts.push(Part {
                mesh: id,
                samples,
                offset,
                range: start..self.indices.len() as u32,
                visible: false,
            });
        }
    }

    /// Pass only the draw calls of the selected instance. The source mesh id
    /// is stable even when animation swaps in a morphed vertex stream.
    #[allow(clippy::too_many_arguments)]
    pub fn draw<'a>(
        &mut self,
        gpu: &Gpu,
        assets: &Assets,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        format: wgpu::TextureFormat,
        depth: &wgpu::TextureView,
        view_projection: Mat4,
        objects: impl Iterator<Item = (ModelMeshId, PbrObject<'a>)>,
    ) {
        if !self.active() {
            return;
        }
        for part in &mut self.parts {
            part.visible = false;
        }
        let mut bounds = Bounds::empty();
        for (source, object) in objects {
            let Some(palette) = object.joints else {
                continue;
            };
            let Some(part) = self
                .parts
                .iter_mut()
                .find(|p| p.mesh == source && !p.visible)
            else {
                continue;
            };
            let vertices = &assets.model_mesh(object.mesh).vertices;
            let matrix = view_projection * object.transform;
            for (out, &(index, weight)) in
                self.vertices[part.offset..].iter_mut().zip(&part.samples)
            {
                let clip = project(&vertices[index], palette, matrix);
                bounds.include(clip);
                *out = [
                    clip.x,
                    clip.y,
                    clip.z,
                    clip.w,
                    weight,
                    if self.through { weight } else { 0. },
                ];
            }
            part.visible = true;
        }
        let size = depth.texture().size();
        let Some([x, y, width, height]) = bounds.scissor(size.width, size.height) else {
            return;
        };
        let (vertices, indices) = self.buffers.get_or_insert_with(|| {
            let vertices = gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("Selected skin vertices"),
                size: std::mem::size_of_val(self.vertices.as_slice()) as u64,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            let indices = gpu
                .device
                .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("Selected skin triangles"),
                    contents: bytemuck::cast_slice(&self.indices),
                    usage: wgpu::BufferUsages::INDEX,
                });
            (vertices, indices)
        });
        gpu.queue
            .write_buffer(vertices, 0, bytemuck::cast_slice(&self.vertices));
        if self.pass.as_ref().is_none_or(|p| p.format != format) {
            self.pass = Some(Pass::new(&gpu.device, format));
        }
        let pass = self.pass.as_mut().unwrap();
        pass.prepare(&gpu.device, depth);
        let mask = pass.mask.as_ref().unwrap();
        let mut draw = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("Skin influence mask"),
            color_attachments: &[Some(attachment(
                &mask.view,
                wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
            ))],
            ..Default::default()
        });
        draw.set_pipeline(&pass.raster);
        draw.set_bind_group(0, &mask.sample_depth, &[]);
        draw.set_vertex_buffer(0, vertices.slice(..));
        draw.set_index_buffer(indices.slice(..), wgpu::IndexFormat::Uint32);
        for part in &self.parts {
            if part.visible {
                draw.draw_indexed(part.range.clone(), 0, 0..1);
            }
        }
        drop(draw);
        let mut overlay = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("Skin influence tint"),
            color_attachments: &[Some(attachment(target, wgpu::LoadOp::Load))],
            ..Default::default()
        });
        overlay.set_pipeline(&pass.tint);
        overlay.set_bind_group(0, &mask.sample_mask, &[]);
        overlay.set_scissor_rect(x, y, width, height);
        overlay.draw(0..3, 0..1);
    }
}

fn attachment(
    view: &wgpu::TextureView,
    load: wgpu::LoadOp<wgpu::Color>,
) -> wgpu::RenderPassColorAttachment<'_> {
    wgpu::RenderPassColorAttachment {
        view,
        resolve_target: None,
        depth_slice: None,
        ops: wgpu::Operations {
            load,
            store: wgpu::StoreOp::Store,
        },
    }
}

struct Mask {
    view: wgpu::TextureView,
    depth: wgpu::TextureView,
    sample_depth: wgpu::BindGroup,
    sample_mask: wgpu::BindGroup,
}

struct Pass {
    format: wgpu::TextureFormat,
    raster: wgpu::RenderPipeline,
    tint: wgpu::RenderPipeline,
    mask: Option<Mask>,
}

impl Pass {
    fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("Skin influence"),
            source: wgpu::ShaderSource::Wgsl(include_str!("skin_highlight.wgsl").into()),
        });
        let pipeline =
            |vertex, fragment, buffers: &[Option<wgpu::VertexBufferLayout>], format, blend| {
                device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                    label: Some("Skin influence"),
                    layout: None,
                    vertex: wgpu::VertexState {
                        module: &shader,
                        entry_point: Some(vertex),
                        compilation_options: Default::default(),
                        buffers,
                    },
                    primitive: Default::default(),
                    depth_stencil: None,
                    multisample: Default::default(),
                    fragment: Some(wgpu::FragmentState {
                        module: &shader,
                        entry_point: Some(fragment),
                        compilation_options: Default::default(),
                        targets: &[Some(wgpu::ColorTargetState {
                            format,
                            blend: Some(blend),
                            write_mask: wgpu::ColorWrites::ALL,
                        })],
                    }),
                    multiview_mask: None,
                    cache: None,
                })
            };
        let max = wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::One,
            dst_factor: wgpu::BlendFactor::One,
            operation: wgpu::BlendOperation::Max,
        };
        Self {
            format,
            raster: pipeline(
                "vertex",
                "coverage",
                &[Some(wgpu::VertexBufferLayout {
                    array_stride: size_of::<Vertex>() as u64,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &wgpu::vertex_attr_array![0 => Float32x4, 1 => Float32x2],
                })],
                wgpu::TextureFormat::Rg8Unorm,
                wgpu::BlendState {
                    color: max,
                    alpha: max,
                },
            ),
            tint: pipeline(
                "screen",
                "tint",
                &[],
                format,
                wgpu::BlendState::ALPHA_BLENDING,
            ),
            mask: None,
        }
    }

    fn prepare(&mut self, device: &wgpu::Device, depth: &wgpu::TextureView) {
        if self.mask.as_ref().is_some_and(|m| &m.depth == depth) {
            return;
        }
        let view = device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("Skin influence coverage"),
                size: depth.texture().size(),
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rg8Unorm,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            })
            .create_view(&Default::default());
        let bind = |pipe: &wgpu::RenderPipeline, binding, texture| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("Skin influence input"),
                layout: &pipe.get_bind_group_layout(0),
                entries: &[wgpu::BindGroupEntry {
                    binding,
                    resource: wgpu::BindingResource::TextureView(texture),
                }],
            })
        };
        self.mask = Some(Mask {
            sample_depth: bind(&self.raster, 0, depth),
            sample_mask: bind(&self.tint, 1, &view),
            view,
            depth: depth.clone(),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selection_uses_all_joint_slots_and_the_whole_skin_pose() {
        let v = ModelVertex {
            position: [1., 2., 3.],
            joints: [3, 2, 0, 1],
            weights: [0.02, 0.63, 0.175, 0.175],
            ..Default::default()
        };
        assert_eq!(influence(&v, &[]), 0.);
        assert_eq!(influence(&v, &[false, false, false, true]), 0.);
        assert!((influence(&v, &[false, true]) - 0.5).abs() < 1e-5);
        assert_eq!(influence(&v, &[true, true]), 1.);
        let mut palette = [Mat4::IDENTITY; 4];
        palette[2] = Mat4::from_translation(Vec3::Y);
        palette[0] = Mat4::from_translation(Vec3::X);
        let projected = project(&v, &palette, Mat4::from_scale(Vec3::splat(2.)));
        assert!(projected.abs_diff_eq(Vec4::new(2.35, 5.26, 6., 1.), 1e-5));
    }

    #[test]
    fn tint_is_cropped_to_visible_pixels_including_near_plane_crossings() {
        let mut bounds = Bounds::empty();
        assert_eq!(bounds.scissor(640, 480), None);
        bounds.include(Vec4::new(-2., 0.6, 0.7, 1.));
        bounds.include(Vec4::new(-1.5, 1., 0.7, 1.));
        assert_eq!(bounds.scissor(640, 480), None);
        bounds.include(Vec4::new(1., -1., 0.7, 2.));
        assert_eq!(bounds.scissor(640, 480), Some([0, 0, 480, 360]));
        bounds.include(Vec4::new(0., 0., 1., -0.5));
        assert_eq!(bounds.scissor(320, 240), Some([0, 0, 320, 240]));
    }
}
