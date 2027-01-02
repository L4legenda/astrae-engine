//! Previous poses for the opaque surfaces participating in temporal reprojection.

use std::{
    collections::HashMap,
    sync::atomic::{AtomicU64, Ordering},
};

use bytemuck::{Pod, Zeroable};
use glam::Mat4;

use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct MotionId(u64);

impl MotionId {
    /// Allocate an identity that stays with a render primitive as draw order changes.
    pub fn new() -> Self {
        static NEXT_ID: AtomicU64 = AtomicU64::new(1);
        Self(NEXT_ID.fetch_add(1, Ordering::Relaxed))
    }
}

impl Default for MotionId {
    /// Each primitive needs its own identity, including default-constructed ones.
    fn default() -> Self {
        Self::new()
    }
}

struct Pose {
    mesh: ModelMeshId,
    mesh_version: u64,
    material: PbrMaterialId,
    transform: Mat4,
    joint_base: u32,
    joint_count: usize,
    deformed: bool,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Instance {
    transform: [[f32; 4]; 4],
    kind: u32,
    joint_base: u32,
    padding: [u32; 2],
}

/// Each map indexes a single packed joint palette. Keep both frames alive
/// until the old one has been uploaded, including poses outside the frustum.
#[derive(Default)]
struct PoseFrame {
    poses: HashMap<MotionId, Pose>,
    palette: Vec<[[f32; 4]; 4]>,
}

#[derive(Default)]
struct History {
    current: PoseFrame,
    previous: PoseFrame,
    instances: Vec<Instance>,
}

impl History {
    fn reset(&mut self) {
        self.current.poses.clear();
        self.previous.poses.clear();
    }

    fn update(&mut self, assets: &Assets, objects: &[PbrObject<'_>], draws: &[u32]) {
        std::mem::swap(&mut self.previous, &mut self.current);
        self.current.poses.clear();
        // The shader indexes by the original instance number. Gaps are never drawn.
        let len = draws.last().map_or(0, |&last| last as usize + 1);
        self.instances.resize(len, Instance::zeroed());
        let mut upload = JointUpload {
            matrices: std::mem::take(&mut self.current.palette),
            previous: None,
        };
        upload.matrices.clear();
        for (index, object) in objects.iter().enumerate() {
            let Some(id) = object.motion_id else { continue };
            let (joint_base, _) = upload.push(object.joints);
            let pose = Pose {
                mesh: object.mesh,
                mesh_version: assets.model_mesh_version(object.mesh),
                material: object.material,
                transform: object.transform,
                joint_base,
                joint_count: object.joints.map_or(0, <[_]>::len),
                deformed: object.indent.is_some() || object.paper_motion.is_some(),
            };
            if let Some(instance) = self.instances.get_mut(index) {
                *instance = match self.previous.poses.get(&id) {
                    Some(old)
                        if old.mesh == pose.mesh
                            && old.mesh_version == pose.mesh_version
                            && old.material == pose.material
                            && old.joint_count == pose.joint_count
                            && !old.deformed
                            && !pose.deformed =>
                    {
                        Instance {
                            transform: old.transform.to_cols_array_2d(),
                            kind: if old.joint_count == 0 { 1 } else { 2 },
                            joint_base: old.joint_base,
                            padding: [0; 2],
                        }
                    }
                    _ => Instance {
                        transform: pose.transform.to_cols_array_2d(),
                        ..Instance::zeroed()
                    },
                };
            }
            self.current.poses.insert(id, pose);
        }
        self.current.palette = upload.matrices;
    }
}

pub(super) struct MotionPass {
    pipelines: [wgpu::RenderPipeline; 2],
    layout: wgpu::BindGroupLayout,
    instances: Option<wgpu::Buffer>,
    joints: Option<wgpu::Buffer>,
    target: Option<([u32; 2], wgpu::TextureView)>,
    history: History,
    group: Option<wgpu::BindGroup>,
}

impl MotionPass {
    pub(super) fn new(
        device: &wgpu::Device,
        shader: &wgpu::ShaderModule,
        frame_layout: &wgpu::BindGroupLayout,
        material_layout: &wgpu::BindGroupLayout,
    ) -> Self {
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("TAA previous geometry layout"),
            entries: &[0, 1].map(|binding| wgpu::BindGroupLayoutEntry {
                binding,
                visibility: wgpu::ShaderStages::VERTEX,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Storage { read_only: true },
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }),
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("TAA object motion pipeline layout"),
            bind_group_layouts: &[Some(frame_layout), Some(material_layout), Some(&layout)],
            immediate_size: 0,
        });
        let pipelines = [Some(wgpu::Face::Back), None].map(|cull_mode| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("TAA object motion"),
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState {
                    module: shader,
                    entry_point: Some("vs_motion"),
                    compilation_options: Default::default(),
                    buffers: &MODEL_BUFFERS,
                },
                fragment: Some(wgpu::FragmentState {
                    module: shader,
                    entry_point: Some("fs_motion"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: HDR_FORMAT,
                        blend: None,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                primitive: wgpu::PrimitiveState {
                    cull_mode,
                    ..Default::default()
                },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: FORWARD_DEPTH,
                    depth_write_enabled: Some(false),
                    depth_compare: Some(wgpu::CompareFunction::Equal),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: Default::default(),
                multiview_mask: None,
                cache: None,
            })
        });
        Self {
            pipelines,
            layout,
            instances: None,
            joints: None,
            target: None,
            history: History::default(),
            group: None,
        }
    }

    pub(super) fn reset(&mut self) {
        self.history.reset();
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn encode(
        &mut self,
        gpu: &Gpu,
        encoder: &mut wgpu::CommandEncoder,
        assets: &Assets,
        size: [u32; 2],
        depth: &wgpu::TextureView,
        frame_group: &wgpu::BindGroup,
        current_instances: &wgpu::Buffer,
        objects: &[PbrObject<'_>],
        draws: &[u32],
        materials: &[GpuMaterial],
        meshes: &[GpuMesh],
    ) -> &wgpu::TextureView {
        if self
            .target
            .as_ref()
            .is_none_or(|(previous_size, _)| *previous_size != size)
        {
            let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("TAA world displacements"),
                size: wgpu::Extent3d {
                    width: size[0],
                    height: size[1],
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: HDR_FORMAT,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING
                    | if cfg!(test) {
                        wgpu::TextureUsages::COPY_SRC
                    } else {
                        wgpu::TextureUsages::empty()
                    },
                view_formats: &[],
            });
            self.target = Some((size, texture.create_view(&Default::default())));
            self.reset();
        }
        self.history.update(assets, objects, draws);
        let view = &self.target.as_ref().expect("motion target allocated").1;
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("TAA object motion pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: depth,
                depth_ops: None,
                stencil_ops: None,
            }),
            ..Default::default()
        });
        if !draws.is_empty() {
            let instances = upload(
                gpu,
                &mut self.instances,
                "TAA previous object transforms",
                bytemuck::cast_slice(&self.history.instances),
                &mut self.group,
            );
            let joints = upload(
                gpu,
                &mut self.joints,
                "TAA previous joint poses",
                bytemuck::cast_slice(&self.history.previous.palette),
                &mut self.group,
            );
            let group = self.group.get_or_insert_with(|| {
                gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("TAA previous geometry"),
                    layout: &self.layout,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: instances.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: joints.as_entire_binding(),
                        },
                    ],
                })
            });
            pass.set_bind_group(0, frame_group, &[]);
            pass.set_bind_group(2, &*group, &[]);
            pass.set_vertex_buffer(1, current_instances.slice(..));
            let mut runs = draws
                .iter()
                .map(|&index| {
                    let object = &objects[index as usize];
                    ((object.mesh, object.material), index)
                })
                .peekable();
            while let Some(((mesh_id, material_id), range)) = next_instance_run(&mut runs, true) {
                let Some(mesh) = meshes.get(mesh_id.0) else {
                    continue;
                };
                let material = &materials[material_id.0];
                pass.set_pipeline(&self.pipelines[usize::from(material.double_sided)]);
                pass.set_bind_group(1, &material.bind_group, &[]);
                pass.set_vertex_buffer(0, mesh.vertices.slice(..));
                pass.set_index_buffer(mesh.indices.slice(..), wgpu::IndexFormat::Uint32);
                pass.draw_indexed(0..mesh.index_count, 0, range);
            }
        }
        drop(pass);
        view
    }
}

fn upload<'a>(
    gpu: &Gpu,
    buffer: &'a mut Option<wgpu::Buffer>,
    label: &str,
    bytes: &[u8],
    group: &mut Option<wgpu::BindGroup>,
) -> &'a wgpu::Buffer {
    // A rigid-only scene still needs a valid storage binding for the palette.
    let size = bytes.len().max(size_of::<Mat4>()) as u64;
    if buffer.as_ref().is_none_or(|buffer| buffer.size() < size) {
        *group = None;
        *buffer = Some(gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some(label),
            size: size.next_power_of_two(),
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        }));
    }
    let buffer = buffer.as_ref().expect("motion buffer allocated");
    if !bytes.is_empty() {
        gpu.queue.write_buffer(buffer, 0, bytes);
    }
    buffer
}

#[cfg(test)]
mod tests {
    use super::*;
    use astrae_assets::model::{ModelMesh, ModelVertex, PbrMaterial};

    fn test_quad(assets: &mut Assets) -> (ModelMeshId, PbrMaterialId) {
        let mesh = assets.add_model_mesh(ModelMesh {
            vertices: [
                [-0.4, -0.4, 0.5],
                [0.4, -0.4, 0.5],
                [0.4, 0.4, 0.5],
                [-0.4, 0.4, 0.5],
            ]
            .map(|position| ModelVertex {
                position,
                normal: [0.0, 0.0, 1.0],
                weights: [1.0, 0.0, 0.0, 0.0],
                color: [1.0; 4],
                ..Default::default()
            })
            .to_vec(),
            indices: vec![0, 1, 2, 0, 2, 3],
            radius: 1.0,
            morph_targets: vec![],
            default_weights: vec![],
        });
        let material = assets.add_pbr_material(PbrMaterial {
            unlit: true,
            double_sided: true,
            ..Default::default()
        });
        (mesh, material)
    }

    #[test]
    fn history_preserves_hidden_poses_and_shared_skins_across_reordering() {
        let mut assets = Assets::default();
        let (mesh, material) = test_quad(&mut assets);
        let a = MotionId::new();
        let b = MotionId::new();
        let x = Mat4::from_translation(Vec3::X);
        let y = Mat4::from_translation(Vec3::Y);
        let skin = [x, y];
        let object = |id, transform| {
            PbrObject::new(mesh, material, transform)
                .track_motion(id)
                .skinned(&skin)
        };
        let mut history = History::default();
        history.update(&assets, &[object(a, x), object(b, y)], &[]);
        assert!(history.instances.is_empty());
        assert_eq!(history.current.palette.len(), skin.len());
        history.update(&assets, &[object(b, x), object(a, y)], &[0, 1]);
        assert_eq!(history.instances[0].transform, y.to_cols_array_2d());
        assert_eq!(history.instances[1].transform, x.to_cols_array_2d());
        assert_eq!(history.previous.palette[0], x.to_cols_array_2d());
        for instance in &history.instances {
            assert_eq!((instance.kind, instance.joint_base), (2, 0));
        }
        history.update(&assets, &[object(a, x)], &[0]);
        history.update(&assets, &[object(b, y)], &[0]);
        assert_eq!(history.instances[0].kind, 0, "b was missing for a frame");
    }

    #[test]
    fn history_invalidates_previous_geometry_on_skin_mesh_and_camera_changes() {
        let mut assets = Assets::default();
        let (mesh, material) = test_quad(&mut assets);
        let id = MotionId::new();
        let object = PbrObject::new(mesh, material, Mat4::IDENTITY).track_motion(id);
        let mut history = History::default();
        let skin = [Mat4::IDENTITY];
        history.update(&assets, &[object.skinned(&skin)], &[0]);
        history.update(&assets, &[object], &[0]);
        assert_eq!(history.instances[0].kind, 0);
        history.update(&assets, &[object], &[0]);
        assert_eq!(history.instances[0].kind, 1);
        let mut changed = assets.model_mesh(mesh).clone();
        changed.vertices[0].position[0] -= 0.1;
        assert!(assets.replace_model_mesh(mesh, changed));
        history.update(&assets, &[object], &[0]);
        assert_eq!(history.instances[0].kind, 0);
        history.reset();
        history.update(&assets, &[object], &[0]);
        assert_eq!(history.instances[0].kind, 0);
    }

    #[test]
    #[ignore = "requires a headless GPU adapter"]
    fn motion_pass_records_previous_skin_and_model_transforms() {
        let instance = crate::platform_instance();
        let gpu = pollster::block_on(Gpu::new(&instance, None, false)).unwrap();
        let mut assets = Assets::default();
        let (mesh, material) = test_quad(&mut assets);
        let size = wgpu::Extent3d {
            width: 32,
            height: 32,
            depth_or_array_layers: 1,
        };
        let format = wgpu::TextureFormat::Rgba8UnormSrgb;
        let output = gpu
            .device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("TAA motion test target"),
                size,
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                view_formats: &[],
            })
            .create_view(&Default::default());
        let id = MotionId::new();
        let mut renderer = PbrRenderer::new(&gpu, format, size.width, size.height);
        for step in 0..3 {
            let joints = [Mat4::from_translation(
                Vec3::X * (0.1 * f32::from(step != 0)),
            )];
            let transform = Mat4::from_translation(Vec3::X * (0.2 * f32::from(step != 0)));
            let mut objects = vec![
                PbrObject::new(mesh, material, transform)
                    .skinned(&joints)
                    .track_motion(if step < 2 { id } else { MotionId::new() }),
            ];
            if step != 0 {
                // An inserted draw must not change the identity of the tracked actor.
                objects.insert(
                    0,
                    PbrObject::new(mesh, material, Mat4::from_translation(Vec3::X * 2.0)),
                );
            }
            let frame = PbrFrame {
                view_projection: Mat4::IDENTITY,
                camera_position: Vec3::NEG_Z * 2.0,
                ambient: [1.0; 3],
                clear: wgpu::Color::BLACK,
                lights: &[],
                objects: &objects,
                viewport: [32.0, 32.0],
                clip_plane: [0.0, 0.0, 0.0, 1.0],
                time: step as f32 / 60.0,
                post: PostProcess {
                    anti_aliasing: AntiAliasing::Taa,
                    ..Default::default()
                },
                environment: [0.0; 2],
            };
            let mut encoder = gpu.encoder();
            renderer
                .render_into(&gpu, &assets, &mut encoder, &output, &frame)
                .unwrap();
            let readback = gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("TAA motion test readback"),
                size: 256,
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });
            let view = &renderer.motion.as_ref().unwrap().target.as_ref().unwrap().1;
            encoder.copy_texture_to_buffer(
                wgpu::TexelCopyTextureInfo {
                    texture: view.texture(),
                    mip_level: 0,
                    origin: wgpu::Origin3d { x: 20, y: 16, z: 0 },
                    aspect: wgpu::TextureAspect::All,
                },
                wgpu::TexelCopyBufferInfo {
                    buffer: &readback,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: None,
                        rows_per_image: None,
                    },
                },
                wgpu::Extent3d {
                    width: 1,
                    height: 1,
                    depth_or_array_layers: 1,
                },
            );
            let submission = gpu.queue.submit([encoder.finish()]);
            let (send, receive) = std::sync::mpsc::sync_channel(1);
            let slice = readback.slice(..);
            slice.map_async(wgpu::MapMode::Read, move |result| {
                let _ = send.send(result);
            });
            gpu.wait(Some(submission)).unwrap();
            receive.recv().unwrap().unwrap();
            let bytes = slice.get_mapped_range().unwrap();
            let pixel = |channel: usize| {
                half::f16::from_le_bytes([bytes[channel * 2], bytes[channel * 2 + 1]]).to_f32()
            };
            if step == 1 {
                assert_eq!(pixel(3), 1.0);
                let displacement_x = -0.3;
                assert!(
                    (pixel(0) - displacement_x).abs() < 0.003,
                    "motion pixel x={}",
                    pixel(0)
                );
            } else {
                assert_eq!(pixel(3), -1.0, "a new draw has no previous pose");
            }
        }
    }

    #[test]
    #[ignore = "requires a headless GPU adapter"]
    fn temporal_upscale_tracks_cast_shadows_on_a_stationary_receiver() -> Result<()> {
        use crate::Capture;
        let gpu = pollster::block_on(Gpu::new(&crate::platform_instance(), None, false))?;
        let mut assets = Assets::default();
        let (mesh, white) = test_quad(&mut assets);
        let matte = assets.add_pbr_material(PbrMaterial {
            reflectance: 0.0,
            roughness: 1.0,
            ..Default::default()
        });
        let wall = PbrObject::new(mesh, matte, Mat4::from_scale(Vec3::new(3.0, 3.0, 1.0)));
        let caster = PbrObject::new(mesh, white, Mat4::IDENTITY).track_motion(MotionId::new());
        // Oblique light displaces the shadow by 0.55. The centre patch of
        // wall is always visible and has the same depth and zero velocity.
        let light = Light::directional(Vec3::new(0.55, 0.0, -0.8), Vec3::ONE, 0.32).with_shadows();
        let capture = Capture::new(&gpu, 96, 64);
        let mut renderer = PbrRenderer::new(&gpu, Capture::FORMAT, 48, 32);
        let mut draw = |step: u32, shadowed: bool, view: u32| -> Result<Vec<u8>> {
            let mut blocker = caster;
            let x = if shadowed { -0.55 } else { 0.55 };
            blocker.transform = Mat4::from_translation(Vec3::new(x, 0.0, 0.8))
                * Mat4::from_scale(Vec3::new(0.6, 0.6, 1.0));
            // Exercise both fixed-camera sampling and reprojection during a pan.
            let target = Vec3::X * (step.saturating_sub(6) as f32 * 0.01);
            let eye = target + Vec3::Z * 2.0;
            let frame = PbrFrame {
                view_projection: Mat4::orthographic_rh(-1.0, 1.0, -1.0, 1.0, 0.1, 4.0)
                    * Mat4::look_at_rh(eye, target, Vec3::Y),
                camera_position: eye,
                ambient: [0.6; 3],
                clear: wgpu::Color::BLACK,
                lights: &[light],
                objects: &[wall, blocker],
                viewport: [48.0, 32.0],
                clip_plane: [0.0, 0.0, 0.0, 1.0],
                time: step as f32 / 60.0,
                post: PostProcess {
                    tonemap: Tonemap::Linear,
                    anti_aliasing: AntiAliasing::Taa,
                    temporal_view: view,
                    ..Default::default()
                },
                environment: [0.0; 2],
            };
            let mut encoder = gpu.encoder();
            renderer.render_into(&gpu, &assets, &mut encoder, &capture.view, &frame)?;
            capture.copy(&mut encoder);
            gpu.queue.submit([encoder.finish()]);
            capture.rgba(&gpu)
        };
        // Switching views provides reference samples without history.
        let lit = draw(0, false, 0)?;
        let shade = draw(1, true, 1)?;
        for step in 2..=10 {
            let shadowed = step % 2 == 1;
            let frame = draw(step, shadowed, 1)?;
            let reference = if shadowed { &shade } else { &lit };
            for y in 29..35 {
                for x in 44..52 {
                    let i = (y * 96 + x) * 4;
                    assert!(lit[i].saturating_sub(shade[i]) > 8, "missing shadow");
                    assert!(
                        frame[i].abs_diff(reference[i]) <= 2,
                        "shadow lag at step {step}, ({x}, {y}): {} vs {}",
                        frame[i],
                        reference[i],
                    );
                }
            }
        }
        Ok(())
    }

    #[test]
    #[ignore = "requires a headless GPU adapter"]
    fn temporal_upscale_discards_revealed_pixels_and_survives_resize() -> Result<()> {
        use crate::Capture;
        let gpu = pollster::block_on(Gpu::new(&crate::platform_instance(), None, false))?;
        let mut assets = Assets::default();
        let (mesh, white) = test_quad(&mut assets);
        let black = assets.add_pbr_material(PbrMaterial {
            unlit: true,
            double_sided: true,
            base_color: [0.0, 0.0, 0.0, 1.0],
            ..Default::default()
        });
        let background = PbrObject::new(mesh, black, Mat4::from_scale(Vec3::new(4.0, 4.0, 1.5)));
        let actor = PbrObject::new(mesh, white, Mat4::IDENTITY).track_motion(MotionId::new());
        let mut renderer = PbrRenderer::new(&gpu, Capture::FORMAT, 32, 24);
        let mut draw = |step: u32,
                        output: [u32; 2],
                        offset: f32,
                        view: u32,
                        tint: [f32; 3]|
         -> Result<Vec<u8>> {
            let capture = Capture::new(&gpu, output[0], output[1]);
            let mut front = actor;
            front.transform = Mat4::from_translation(Vec3::X * offset);
            let frame = PbrFrame {
                view_projection: Mat4::IDENTITY,
                camera_position: Vec3::NEG_Z,
                ambient: [1.0; 3],
                clear: wgpu::Color::BLACK,
                lights: &[],
                objects: &[background, front],
                viewport: [32.0, 24.0],
                clip_plane: [0.0, 0.0, 0.0, 1.0],
                time: step as f32 / 60.0,
                post: PostProcess {
                    anti_aliasing: AntiAliasing::Taa,
                    temporal_view: view,
                    tint,
                    ..Default::default()
                },
                environment: [0.0; 2],
            };
            let mut encoder = gpu.encoder();
            renderer.render_into(&gpu, &assets, &mut encoder, &capture.view, &frame)?;
            capture.copy(&mut encoder);
            gpu.queue.submit([encoder.finish()]);
            capture.rgba(&gpu)
        };
        let red = [1.0, 0.0, 0.0];
        let blue = [0.0, 0.0, 1.0];
        for step in 0..8 {
            let pixels = draw(step, [64, 48], -0.5, 0, red)?;
            assert!(pixels[(24 * 64 + 16) * 4] > 210);
        }
        // No temporal trail when a previously covered wall is revealed.
        let moved = draw(8, [64, 48], 0.5, 0, red)?;
        assert!(moved[(24 * 64 + 48) * 4] > 210);
        let trail = moved[(24 * 64 + 16) * 4];
        assert!(trail < 4, "stale red channel {trail}");
        // Switching cameras at the same depth, changing only output extent,
        // then alternating between native AA and non-integral upscaling.
        for (step, size, tint) in [
            (9, [64, 48], blue),
            (10, [49, 37], red),
            (11, [32, 24], blue),
            (12, [53, 40], red),
        ] {
            let pixels = draw(step, size, 0.0, 1, tint)?;
            let mid = ((size[1] / 2 * size[0] + size[0] / 2) * 4) as usize;
            let channel = if tint == red { 0 } else { 2 };
            assert!(pixels[mid + channel] > 210 && pixels[mid + 2 - channel] < 4);
            assert!(pixels.chunks_exact(4).all(|pixel| pixel[3] == 255));
        }
        Ok(())
    }
}
