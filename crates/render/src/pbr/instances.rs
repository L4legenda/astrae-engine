//! GPU geometry shared by the forward, shadow, motion and mirror passes.
use super::*;

pub(super) struct InstanceBuffers {
    pub(super) joints: wgpu::Buffer,
    pub(super) instances: wgpu::Buffer,
    pub(super) bounds: Vec<Option<MeshBounds>>,
    records: Vec<InstanceData>,
    palette: Vec<[[f32; 4]; 4]>,
}

// The low four instance flags describe geometry. Use the remaining bits to
// exclude distant point and spot lights from the mixed-light shader loop.
const LIGHT_MASK_SHIFT: u32 = 4;

fn excluded_lights(bounds: MeshBounds, lights: &[Light]) -> u32 {
    let mut mask = 0;
    for (i, light) in lights
        .iter()
        .take((u32::BITS - LIGHT_MASK_SHIFT) as usize)
        .enumerate()
    {
        if matches!(light.kind, LightKind::Point | LightKind::Spot { .. }) {
            let closest = light.position.clamp(bounds.min, bounds.max);
            // Leave a margin at grazing intersections, as for the view frustum.
            let radius = light.range + 0.001;
            if closest.distance_squared(light.position) > radius * radius {
                mask |= 1 << i;
            }
        }
    }
    mask
}

impl InstanceBuffers {
    pub(super) fn new(device: &wgpu::Device) -> Self {
        let joints_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("PBR joint matrices"),
            size: (JOINT_CAPACITY * size_of::<Mat4>()) as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let instances = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("PBR instances"),
            size: (size_of::<InstanceData>() * 256) as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Self {
            joints: joints_buffer,
            instances,
            bounds: Vec::new(),
            records: Vec::new(),
            palette: Vec::new(),
        }
    }

    pub(super) fn upload(
        &mut self,
        gpu: &Gpu,
        assets: &Assets,
        frame: &PbrFrame<'_>,
        geometry: Option<&StaticGeometry<'_>>,
    ) -> Result<()> {
        let objects = frame.objects;
        // A static instance buffer can outlive its light list. Only write
        // exclusions for buffers rebuilt with the current lights every frame.
        let filter_lights = geometry.is_none() && !frame.point_spot_only();
        self.records.clear();
        self.records.reserve(objects.len());
        let mut joint_data = JointUpload {
            matrices: std::mem::take(&mut self.palette),
            previous: None,
        };
        joint_data.matrices.clear();
        self.bounds.clear();
        self.bounds.reserve(objects.len());
        for (index, object) in objects.iter().enumerate() {
            let joints = match geometry {
                Some(geometry) => geometry.palettes[index].as_deref(),
                None => object.joints,
            };
            self.bounds.push(object_bounds(assets, object, joints));
            let (joint_base, mut flags) = joint_data.push(joints);
            if object.mirror {
                flags |= 2;
            }
            if object.outline_only {
                flags |= 4;
            }
            if object.billboards {
                flags |= 8;
            }
            if filter_lights && let Some(bounds) = self.bounds[index] {
                flags |= excluded_lights(bounds, frame.lights) << LIGHT_MASK_SHIFT;
            }
            let (indent, indent_normal) = indent_slots(object.indent);
            self.records.push(InstanceData {
                model: object.transform.to_cols_array_2d(),
                joint_base,
                flags,
                glow: object.glow,
                indent,
                indent_normal,
                effects: [
                    object.opacity,
                    object.paper_motion.map_or(0.0, |m| m.elapsed_seconds),
                    object.paper_motion.map_or(0.0, |m| m.strength),
                    object.assembly_progress.unwrap_or(-1.0),
                ],
            });
        }
        ensure!(
            joint_data.matrices.len() <= JOINT_CAPACITY,
            "skinned joints exceed the GPU palette capacity"
        );
        if !joint_data.matrices.is_empty() {
            gpu.queue
                .write_buffer(&self.joints, 0, bytemuck::cast_slice(&joint_data.matrices));
        }
        self.palette = joint_data.matrices;
        let bytes = bytemuck::cast_slice(&self.records);
        let needed = bytes.len() as u64;
        if needed > self.instances.size() {
            let capacity = needed.next_power_of_two();
            self.instances = gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("PBR instances"),
                size: capacity,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
        }
        if needed > 0 {
            gpu.queue.write_buffer(&self.instances, 0, bytes);
        }
        Ok(())
    }
}

fn back_to_front<K>(draws: &mut [(K, u32)], depth: impl Fn(usize) -> f32) {
    draws.sort_by(|a, b| depth(b.1 as usize).total_cmp(&depth(a.1 as usize)));
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Phase {
    All,
    Opaque,
    Transparent,
}

impl PbrRenderer {
    pub(super) fn draw_objects(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        frame: &PbrFrame<'_>,
        buffers: &InstanceBuffers,
        visible: &[bool],
        pipelines: &Pipelines,
        phase: Phase,
    ) {
        let reflected = std::ptr::eq(pipelines, &self.reflection_pipelines);
        let mut bound_mesh = None;
        let mut bound_material = None;
        // Keep discard out of the ordinary opaque pass. On tile-based GPUs this
        // lets the hardware remove occluded fragments before the lighting loop.
        let opaque = if frame.clip_plane == [0.0, 0.0, 0.0, 1.0] {
            &pipelines.opaque
        } else {
            &pipelines.mask
        };
        let mut stages: [Vec<_>; 6] = std::array::from_fn(|_| Vec::new());
        for (index, object) in frame.objects.iter().enumerate() {
            if !visible[index] || object.outline_only {
                continue;
            }
            let Some(material) = self.materials.get(&object.material) else {
                continue;
            };
            let stage = match material.alpha_mode_at(object.opacity) {
                AlphaMode::Opaque
                    if object.assembly_progress.is_some()
                        || material
                            .surface
                            .as_ref()
                            .is_some_and(|s| s.silhouette.is_some()) =>
                {
                    1
                }
                AlphaMode::Opaque => 0,
                AlphaMode::Mask => 1,
                AlphaMode::Blend => 2,
                AlphaMode::Add => 3,
            };
            if (phase == Phase::Opaque && stage >= 2) || (phase == Phase::Transparent && stage < 2)
            {
                continue;
            }
            let draw = ((object.mesh, object.material), index as u32);
            if material.surface.as_ref().is_some_and(|s| s.prepass) {
                stages[4].push(draw);
            }
            if material
                .surface
                .as_ref()
                .is_some_and(|s| s.silhouette.is_some())
            {
                stages[5].push(draw);
            }
            stages[stage].push(draw);
        }
        // Stable ordering preserves authored layers on coplanar surfaces.
        // Use each camera's depth, including orthographic and reflected views.
        back_to_front(&mut stages[2], |index| {
            let center = buffers.bounds[index].map_or_else(
                || frame.objects[index].transform.w_axis.truncate(),
                |b| (b.min + b.max) * 0.5,
            );
            frame.view_projection.project_point3(center).z
        });
        for draws in &mut stages {
            let priority = |((_, id), _): &((ModelMeshId, PbrMaterialId), u32)| {
                self.materials[id]
                    .surface
                    .as_ref()
                    .map_or(0, |s| s.priority)
            };
            if draws.iter().any(|d| priority(d) != 0) {
                draws.sort_by_key(priority);
            }
        }
        // Pre-fill the forward depth buffer only for ordinary opaque geometry.
        // Leave clipped views, reflected winding and custom depth/stencil rules
        // untouched. LessEqual in the colour pass preserves coplanar draw order.
        let [opaque_draws, masks, blends, adds, prepass, effects] = &stages;
        let prime = self.opaque_depth.as_ref().filter(|_| {
            !reflected
                && frame.clip_plane == [0.0, 0.0, 0.0, 1.0]
                && frame.active_contacts(true).is_some()
                && opaque_draws
                    .iter()
                    .all(|((_, id), _)| self.materials[id].surface.is_none())
        });
        #[derive(Clone, Copy)]
        enum DrawPhase {
            Surface,
            Depth,
            Silhouette,
        }
        let depth = prime.map(|pipelines| (opaque_draws, pipelines, true, DrawPhase::Surface));
        for (draws, pipelines, merge, phase) in depth.into_iter().chain([
            (opaque_draws, opaque, true, DrawPhase::Surface),
            (masks, &pipelines.mask, true, DrawPhase::Surface),
            (prepass, &pipelines.mask, true, DrawPhase::Depth),
            (blends, &pipelines.blend, false, DrawPhase::Surface),
            (adds, &pipelines.additive, false, DrawPhase::Surface),
            (effects, &pipelines.blend, false, DrawPhase::Silhouette),
        ]) {
            let mut bound_variant = None;
            let mut draws = draws.iter().copied().peekable();
            while let Some(((mesh_id, material_id), instances)) =
                next_instance_run(&mut draws, merge)
            {
                let Some(mesh) = self.meshes.get(&mesh_id) else {
                    continue;
                };
                let material = &self.materials[&material_id];
                let variant = usize::from(material.double_sided);
                if let Some(surface) = &material.surface {
                    let mut key = surface.key;
                    if frame.objects[instances.start as usize].opacity < 1. {
                        key = key.faded();
                    }
                    if reflected {
                        key = key.reflected();
                    }
                    key = match phase {
                        DrawPhase::Depth => key.prepass(),
                        DrawPhase::Silhouette => {
                            key.silhouette(surface.silhouette.unwrap_or_default())
                        }
                        DrawPhase::Surface => key,
                    };
                    pass.set_stencil_reference(surface.reference);
                    pass.set_pipeline(&self.surface_pipelines[&(key, surface.program_for(key))]);
                    bound_variant = None;
                } else if bound_variant != Some(variant) {
                    pass.set_pipeline(&pipelines[variant]);
                    bound_variant = Some(variant);
                }
                if bound_mesh != Some(mesh_id) {
                    pass.set_vertex_buffer(0, mesh.vertices.slice(..));
                    pass.set_index_buffer(mesh.indices.slice(..), wgpu::IndexFormat::Uint32);
                    bound_mesh = Some(mesh_id);
                }
                if bound_material != Some(material_id) {
                    pass.set_bind_group(1, &material.bind_group, &[]);
                    bound_material = Some(material_id);
                }
                if material.surface.as_ref().is_some_and(|s| s.key.points) {
                    draw_points(pass, mesh, buffers, instances);
                } else {
                    pass.draw_indexed(0..mesh.index_count, 0, instances);
                }
            }
        }
    }
}

pub(super) fn draw_points(
    pass: &mut wgpu::RenderPass<'_>,
    mesh: &GpuMesh,
    buffers: &InstanceBuffers,
    instances: std::ops::Range<u32>,
) {
    let vertices = (mesh.vertices.size() / size_of::<surface::Vertex>() as u64) as u32;
    for object in instances {
        let offset = u64::from(object) * size_of::<InstanceData>() as u64;
        pass.set_vertex_buffer(1, buffers.instances.slice(offset..));
        pass.draw(0..6, 0..vertices);
    }
    pass.set_vertex_buffer(1, buffers.instances.slice(..));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn light_mask_preserves_grazing_lights_and_never_wraps_to_slot_zero() {
        let bounds = MeshBounds {
            min: -Vec3::ONE,
            max: Vec3::ONE,
        };
        let distant = Light::point(Vec3::X * 4., Vec3::ONE, 1., 2.);
        let mut lights = vec![distant; 32];
        lights[0].position = Vec3::X * 3.;
        lights[1] = Light::directional(Vec3::X, Vec3::ONE, 1.);
        lights[2] = Light::rect(
            Vec3::X * 4.,
            -Vec3::X,
            Vec3::ONE,
            1.,
            2.,
            [Vec3::Y, Vec3::Z],
        );
        lights[3] = Light::spot(Vec3::X * 4., -Vec3::X, Vec3::ONE, 1., 2., [10., 30.]);
        assert_eq!(excluded_lights(bounds, &lights), 0x0fff_fff8);
    }

    #[test]
    fn translucent_objects_follow_the_camera_and_keep_equal_depth_order() {
        let mut draws = [("front", 0), ("back", 1), ("label", 2), ("liquid", 3)];
        let depths = [0.1, 0.8, 0.1, 0.6];
        back_to_front(&mut draws, |i| depths[i]);
        assert_eq!(draws.map(|d| d.0), ["back", "liquid", "front", "label"]);
        back_to_front(&mut draws, |i| 1.0 - depths[i]);
        assert_eq!(draws.map(|d| d.0), ["front", "label", "liquid", "back"]);
    }
}
