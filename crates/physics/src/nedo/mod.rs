//! Optional GPU-only cloth solve using the original 96-channel NeDO network.
//! External colliders are one-way. Use [crate::Physics] for coupled dynamics.
use std::sync::mpsc::sync_channel;
use std::time::Duration;

use anyhow::{Context, Result, ensure};
use bytemuck::{Pod, Zeroable};
use glam::Vec3;
use wgpu::{Buffer, BufferUsages as Uses, Device, Queue, util::DeviceExt};

use crate::{Fabric, STEP, Surface, rapier::SoftBodyBuilder, vector};

/// A world-space capsule, or a sphere when a == b.
#[derive(Clone, Copy, Debug)]
pub struct Capsule {
    pub a: Vec3,
    pub b: Vec3,
    pub radius: f32,
}

/// A moving rest pose for a free particle, e.g. a sample on a curved lock of hair.
/// The spring damps velocity relative to the animation, not relative to the room.
#[derive(Clone, Copy, Debug)]
pub struct Guide {
    pub position: Vec3,
    /// Velocity of the animated sample in m/s.
    pub velocity: Vec3,
    pub frequency_hz: f32,
    /// Maximum distance from the sample in metres, before collision projection.
    pub max_distance: f32,
}

pub struct Frame<'a> {
    /// Combined gravity and external acceleration, m/s².
    pub acceleration: Vec3,
    pub floor_y: Option<f32>,
    pub capsules: &'a [Capsule],
    /// In the same order as the pins passed to [Nedo::cloth].
    pub targets: &'a [Vec3],
    pub iterations: u32,
}

impl Default for Frame<'_> {
    fn default() -> Self {
        Self {
            acceleration: Vec3::Y * -9.81,
            floor_y: None,
            capsules: &[],
            targets: &[],
            iterations: 10,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Uniforms {
    acceleration_dt: [f32; 4],
    count: u32,
    free: u32,
    capsule_count: u32,
    guide_damping: f32,
    contact: [f32; 4],
    capsules: [[[f32; 4]; 2]; 16],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Spring {
    other: u32,
    rest: f32,
    stiffness: f32,
}

/// Share one program and one set of weights across all garments on a device.
#[derive(Clone)]
pub struct Nedo {
    layout: wgpu::BindGroupLayout,
    weights: Buffer,
    predict: wgpu::ComputePipeline,
    iterations: [wgpu::ComputePipeline; 6],
    finish: wgpu::ComputePipeline,
    device: Device,
    queue: Queue,
}

pub struct GpuCloth {
    program: Nedo,
    bindings: wgpu::BindGroup,
    points: Buffer,
    history: Buffer,
    upload_points: Vec<[f32; 4]>,
    uniforms: Buffer,
    anchors: Buffer,
    targets: Vec<[f32; 4]>,
    frame: Uniforms,
}

fn upload(device: &Device, label: &str, bytes: &[u8], usage: Uses) -> Buffer {
    device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some(label),
        contents: bytes,
        usage,
    })
}

fn buffer(device: &Device, label: &str, size: u64, usage: Uses) -> Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size,
        usage,
        mapped_at_creation: false,
    })
}

impl Nedo {
    /// Uses an existing Astrae device, without vendor-specific extensions.
    pub fn new(device: &Device, queue: &Queue) -> Result<Self> {
        let limits = device.limits();
        ensure!(
            limits.max_storage_buffers_per_shader_stage >= 8
                && limits.max_compute_invocations_per_workgroup >= 96
                && limits.max_compute_workgroup_size_x >= 96
                && limits.max_compute_workgroup_storage_size >= 6400,
            "NeDO requires 8 storage buffers, 96 threads and 6400 bytes of workgroup memory"
        );
        let weights = upload(
            device,
            "NeDO FP32",
            include_bytes!("weights.bin"),
            Uses::STORAGE,
        );
        let entries = std::array::from_fn::<_, 9, _>(|i| wgpu::BindGroupLayoutEntry {
            binding: i as u32,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::Buffer {
                ty: if i == 8 {
                    wgpu::BufferBindingType::Uniform
                } else {
                    wgpu::BufferBindingType::Storage { read_only: i < 4 }
                },
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("NeDO cloth"),
            entries: &entries,
        });
        let pipeline = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("NeDO"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let module = device.create_shader_module(wgpu::include_wgsl!("solver.wgsl"));
        let kernel = |entry| {
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some(entry),
                layout: Some(&pipeline),
                module: &module,
                entry_point: Some(entry),
                compilation_options: Default::default(),
                cache: None,
            })
        };
        Ok(Self {
            layout,
            weights,
            predict: kernel("predict"),
            iterations: [
                "gradient",
                "rms",
                "encode",
                "graph",
                "controller",
                "apply_update",
            ]
            .map(kernel),
            finish: kernel("finish"),
            device: device.clone(),
            queue: queue.clone(),
        })
    }

    pub fn cloth(&self, surface: &Surface, fabric: Fabric, pins: &[u32]) -> Result<GpuCloth> {
        fabric.validate()?;
        ensure!(
            !fabric.self_contact,
            "use the coupled CPU solver for self-contact"
        );
        let masses = surface.masses(fabric.density)?;
        let count = masses.len();
        let device = &self.device;
        let limits = device.limits();
        ensure!(
            count <= limits.max_compute_workgroups_per_dimension as usize
                && count * 96 * 8 <= limits.max_storage_buffer_binding_size as usize,
            "sheet exceeds GPU limits"
        );
        ensure!(pins.len() < count, "at least one free vertex required");
        let mut rows = vec![[0u32, 0, 0, u32::MAX]; count];
        for (anchor, &pin) in pins.iter().enumerate() {
            let row = rows.get_mut(pin as usize).context("invalid pin index")?;
            ensure!(row[3] == u32::MAX, "duplicate pin");
            row[3] = anchor as u32;
        }
        let mesh = SoftBodyBuilder::trimesh(
            surface.positions.iter().copied().map(vector).collect(),
            surface.triangles.clone(),
        )
        .context("empty surface")?;
        let mut edges = vec![Vec::new(); count];
        let mut bends = vec![Vec::new(); count];
        let mut shortest = f32::INFINITY;
        let spring = |i: u32, j: u32, hz: f32| {
            let (a, b) = (i as usize, j as usize);
            let rest = surface.positions[a].distance(surface.positions[b]);
            let effective_mass = masses[a] * masses[b] / (masses[a] + masses[b]);
            let stiffness = (std::f32::consts::TAU * hz).powi(2) * effective_mass;
            Spring {
                other: j,
                rest,
                stiffness,
            }
        };
        for [a, b] in mesh.edges {
            for (i, j) in [(a, b), (b, a)] {
                let link = spring(i, j, fabric.stretch_hz);
                shortest = shortest.min(link.rest);
                edges[i as usize].push(link);
            }
        }
        for [_, _, a, b] in mesh.dihedrals {
            for (i, j) in [(a, b), (b, a)] {
                bends[i as usize].push(spring(i, j, fabric.bend_hz));
            }
        }
        let mut links = Vec::new();
        for (i, row) in rows.iter_mut().enumerate() {
            row[0] = links.len() as u32;
            links.append(&mut edges[i]);
            row[1] = links.len() as u32;
            links.append(&mut bends[i]);
            row[2] = links.len() as u32;
        }
        ensure!(
            size_of_val(links.as_slice()) <= limits.max_storage_buffer_binding_size as usize,
            "spring buffer exceeds device limits"
        );
        let initial: Vec<_> = surface
            .positions
            .iter()
            .zip(masses)
            .map(|(p, m)| p.extend(m).to_array())
            .collect();
        let points = upload(
            device,
            "positions and masses",
            bytemuck::cast_slice(&initial),
            Uses::STORAGE | Uses::COPY_SRC | Uses::COPY_DST | Uses::VERTEX,
        );
        let rows = upload(
            device,
            "graph rows",
            bytemuck::cast_slice(&rows),
            Uses::STORAGE,
        );
        let springs = upload(
            device,
            "elastic links",
            bytemuck::cast_slice(&links),
            Uses::STORAGE,
        );
        // Keep soft guides and hard pins in one binding so this also works
        // on devices limited to eight storage buffers per stage.
        let anchors = buffer(
            device,
            "pins and optional pose guides",
            16 * (pins.len() + 2 * count) as u64,
            Uses::STORAGE | Uses::COPY_DST,
        );
        let nodes = buffer(
            device,
            "history",
            112 * count as u64,
            Uses::STORAGE | Uses::COPY_DST,
        );
        let features = buffer(device, "features", 96 * 8 * count as u64, Uses::STORAGE);
        let stats = buffer(device, "step scales", 16, Uses::STORAGE);
        let uniforms = buffer(
            device,
            "frame",
            size_of::<Uniforms>() as u64,
            Uses::UNIFORM | Uses::COPY_DST,
        );
        let resources = [
            &self.weights,
            &rows,
            &springs,
            &anchors,
            &nodes,
            &features,
            &stats,
            &points,
            &uniforms,
        ];
        let entries = std::array::from_fn::<_, 9, _>(|i| wgpu::BindGroupEntry {
            binding: i as u32,
            resource: resources[i].as_entire_binding(),
        });
        let bindings = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("NeDO cloth"),
            layout: &self.layout,
            entries: &entries,
        });
        let mut frame = Uniforms::zeroed();
        frame.count = count as u32;
        frame.free = (count - pins.len()) as u32;
        frame.contact = [0.0, fabric.radius, fabric.friction, shortest * 0.25];
        Ok(GpuCloth {
            program: self.clone(),
            bindings,
            points,
            history: nodes,
            upload_points: initial,
            uniforms,
            anchors,
            targets: Vec::with_capacity(pins.len()),
            frame,
        })
    }
}

impl GpuCloth {
    /// Teleport all particles without injecting velocity. Rest lengths, masses
    /// and pin indices stay fixed. Provide fresh pin targets on the next step.
    pub fn reset(&mut self, positions: &[Vec3]) -> Result<()> {
        ensure!(
            positions.len() == self.upload_points.len() && positions.iter().all(|v| v.is_finite()),
            "invalid garment positions"
        );
        for (point, p) in self.upload_points.iter_mut().zip(positions) {
            *point = p.extend(point[3]).to_array();
        }
        let program = &self.program;
        program
            .queue
            .write_buffer(&self.points, 0, bytemuck::cast_slice(&self.upload_points));
        let mut encoder = program.device.create_command_encoder(&Default::default());
        encoder.clear_buffer(&self.history, 0, None);
        program.queue.submit([encoder.finish()]);
        Ok(())
    }

    /// Submit one 60 Hz tick. No CPU readback or wait is performed.
    pub fn step(&mut self, params: &Frame<'_>) -> Result<()> {
        self.advance(params, None)
    }

    /// As [Self::step], with a soft animated target for every vertex in surface
    /// order. Pins still use `params.targets`. A damping ratio of 1 is critical.
    pub fn step_guided(
        &mut self,
        params: &Frame<'_>,
        guides: &[Guide],
        damping_ratio: f32,
    ) -> Result<()> {
        ensure!(
            guides.len() == self.frame.count as usize,
            "guide count mismatch"
        );
        ensure!(
            damping_ratio.is_finite() && damping_ratio >= 0.0,
            "invalid guide damping"
        );
        self.advance(params, Some((guides, damping_ratio)))
    }

    fn advance(&mut self, params: &Frame<'_>, guides: Option<(&[Guide], f32)>) -> Result<()> {
        ensure!(
            params.acceleration.is_finite() && params.floor_y.is_none_or(f32::is_finite),
            "invalid acceleration or floor"
        );
        ensure!(
            (1..=64).contains(&params.iterations),
            "expected 1..=64 solver iterations"
        );
        ensure!(
            params.targets.len() == (self.frame.count - self.frame.free) as usize,
            "pin target count mismatch"
        );
        ensure!(params.capsules.len() <= 16, "at most 16 capsule colliders");
        self.targets.clear();
        for &p in params.targets {
            ensure!(p.is_finite(), "invalid pin target");
            self.targets.push(p.extend(0.0).to_array());
        }
        self.frame.guide_damping = -1.0;
        if let Some((guides, ratio)) = guides {
            self.frame.guide_damping = ratio;
            for g in guides {
                let w = std::f32::consts::TAU * STEP * g.frequency_hz;
                ensure!(
                    g.position.is_finite()
                        && g.velocity.is_finite()
                        && w >= 0.0
                        && (1.0 + w * (w + 2.0 * ratio)).is_finite()
                        && g.max_distance >= 0.0
                        && g.max_distance.is_finite(),
                    "invalid pose guide"
                );
                self.targets
                    .push(g.position.extend(g.max_distance).to_array());
                self.targets.push((STEP * g.velocity).extend(w).to_array());
            }
        }
        for (out, c) in self.frame.capsules.iter_mut().zip(params.capsules) {
            ensure!(
                c.radius.is_finite() && c.radius > 0.0 && c.a.is_finite() && c.b.is_finite(),
                "invalid capsule"
            );
            *out = [c.a.extend(c.radius).to_array(), c.b.extend(0.0).to_array()];
        }
        self.frame.capsule_count = params.capsules.len() as u32;
        self.frame.acceleration_dt = params.acceleration.extend(STEP).to_array();
        self.frame.contact[0] = params.floor_y.unwrap_or(-1e20);

        let program = &self.program;
        if !self.targets.is_empty() {
            program
                .queue
                .write_buffer(&self.anchors, 0, bytemuck::cast_slice(&self.targets));
        }
        program
            .queue
            .write_buffer(&self.uniforms, 0, bytemuck::bytes_of(&self.frame));
        let mut encoder = program.device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("NeDO simulation"),
                timestamp_writes: None,
            });
            pass.set_bind_group(0, &self.bindings, &[]);
            let n = self.frame.count;
            let blocks = n.div_ceil(64);
            let batches = n.div_ceil(4);
            let mut run = |pipeline: &wgpu::ComputePipeline, count| {
                pass.set_pipeline(pipeline);
                pass.dispatch_workgroups(count, 1, 1);
            };
            run(&program.predict, blocks);
            for _ in 0..params.iterations {
                for (kernel, groups) in program
                    .iterations
                    .iter()
                    .zip([blocks, 1, batches, batches, 1, blocks])
                {
                    run(kernel, groups);
                }
            }
            run(&program.finish, blocks);
        }
        program.queue.submit([encoder.finish()]);
        Ok(())
    }

    /// GPU output in particle order, one `vec4<f32>` per particle (xyz in metres, w in kg).
    pub fn buffer(&self) -> &Buffer {
        &self.points
    }

    /// Blocking diagnostic readback. Render directly from [Self::buffer] for GPU-only draws.
    pub fn read_positions(&self) -> Result<Vec<Vec3>> {
        let device = &self.program.device;
        let staging = buffer(
            device,
            "NeDO readback",
            self.points.size(),
            Uses::COPY_DST | Uses::MAP_READ,
        );
        let mut encoder = device.create_command_encoder(&Default::default());
        encoder.copy_buffer_to_buffer(&self.points, 0, &staging, 0, self.points.size());
        let submission = self.program.queue.submit([encoder.finish()]);
        let (send, receive) = sync_channel(1);
        staging.slice(..).map_async(wgpu::MapMode::Read, move |r| {
            let _ = send.send(r);
        });
        device.poll(wgpu::PollType::Wait {
            submission_index: Some(submission),
            timeout: Some(Duration::from_secs(30)),
        })?;
        receive.try_recv().context("missing GPU map result")??;
        let data = staging.slice(..).get_mapped_range()?;
        let values = bytemuck::cast_slice::<_, [f32; 4]>(&data)
            .iter()
            .map(|p| Vec3::new(p[0], p[1], p[2]))
            .collect();
        drop(data);
        staging.unmap();
        Ok(values)
    }
}
