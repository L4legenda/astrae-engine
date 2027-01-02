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
}
