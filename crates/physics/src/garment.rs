mod proxy;
use proxy::Proxy;
use std::collections::HashMap;

use anyhow::{Context, Result, ensure};
use astrae_assets::{
    Assets,
    model::{ModelMesh, ModelVertex},
};
use glam::{Mat4, Quat, Vec3};

use crate::{
    DynamicMesh, Fabric, Motion, Physics, Rigid, RigidId, Shape, SoftId, Surface, rigid_pose,
    vector,
};

/// The same transform and joint palette used by a skinned Astrae PBR draw.
/// Joints already contain the inverse bind matrices.
#[derive(Clone, Copy)]
pub struct SkinPose<'a> {
    pub root: Mat4,
    pub joints: &'a [Mat4],
}

impl SkinPose<'_> {
    /// Static GLB/FBX imports use an identity joint at index zero.
    pub fn unskinned(root: Mat4) -> Self {
        Self {
            root,
            joints: &[Mat4::IDENTITY],
        }
    }

    /// Transform a bind-pose vertex to a world-space point with normalized joint weights.
    pub fn point(&self, vertex: &ModelVertex) -> Result<Vec3> {
        let bind = Vec3::from(vertex.position);
        let mut point = Vec3::ZERO;
        let mut sum = 0.0;
        for (joint, weight) in vertex.joints.into_iter().zip(vertex.weights) {
            if weight == 0.0 {
                continue;
            }
            ensure!(weight.is_finite() && weight > 0.0, "invalid skin weight");
            let matrix = self
                .joints
                .get(joint as usize)
                .context("joint missing from palette")?;
            point += matrix.transform_point3(bind) * weight;
            sum += weight;
        }
        let world = self
            .root
            .transform_point3(if sum > 0.0 { point / sum } else { bind });
        ensure!(world.is_finite(), "invalid skin transform");
        Ok(world)
    }
}

/// Prepared cloth topology and render-to-particle mapping shared by solvers.
pub struct Pattern {
    surface: Surface,
    vertices: Vec<ModelVertex>,
    indices: Vec<u32>,
    mapping: Vec<u32>,
    representatives: Vec<usize>,
    pins: Vec<u32>,
}

impl Pattern {
    /// Pins use the original render vertex indices. Weld coincident bind positions
    /// across UV seams. Disable welding for intentionally overlapping layers.
    pub fn new(mesh: &ModelMesh, skin: SkinPose<'_>, pins: &[u32], weld: bool) -> Result<Self> {
        ensure!(
            mesh.indices.len().is_multiple_of(3),
            "expected triangle indices"
        );
        ensure!(
            mesh.vertices.len() <= u32::MAX as usize,
            "too many vertices"
        );
        let mut unique = HashMap::new();
        let mut mapping = Vec::with_capacity(mesh.vertices.len());
        let mut representatives = Vec::new();
        let mut positions = Vec::new();
        for (i, vertex) in mesh.vertices.iter().enumerate() {
            let p = skin.point(vertex)?;
            let next = positions.len() as u32;
            let index = if weld {
                let key = vertex
                    .position
                    .map(|v| if v == 0.0 { 0 } else { v.to_bits() });
                *unique.entry(key).or_insert(next)
            } else {
                next
            };
            if index == next {
                positions.push(p);
                representatives.push(i);
            }
            mapping.push(index);
        }
        let particle = |i: u32| {
            mapping
                .get(i as usize)
                .copied()
                .context("invalid model vertex")
        };
        let triangles = mesh
            .indices
            .chunks_exact(3)
            .map(|t| Ok([particle(t[0])?, particle(t[1])?, particle(t[2])?]))
            .collect::<Result<Vec<_>>>()?;
        let mut pins = pins
            .iter()
            .map(|&i| particle(i))
            .collect::<Result<Vec<_>>>()?;
        pins.sort_unstable();
        pins.dedup();
        let surface = Surface {
            positions,
            triangles,
        };
        surface.masses(1.0)?;
        Ok(Self {
            surface,
            vertices: mesh.vertices.clone(),
            indices: mesh.indices.clone(),
            mapping,
            representatives,
            pins,
        })
    }

    pub fn surface(&self) -> &Surface {
        &self.surface
    }
    pub fn pins(&self) -> &[u32] {
        &self.pins
    }

    /// Replace the pin selection using render attributes and initial world positions.
    /// Selecting either side of a welded seam anchors the same physical particle.
    pub fn set_pins_by(&mut self, mut select: impl FnMut(&ModelVertex, Vec3) -> bool) {
        self.pins.clear();
        for (vertex, &i) in self.vertices.iter().zip(&self.mapping) {
            if select(vertex, self.surface.positions[i as usize]) {
                self.pins.push(i);
            }
        }
        self.pins.sort_unstable();
        self.pins.dedup();
    }

    /// Skin the entire surface in particle order, e.g. when teleporting a GPU garment.
    pub fn skinned_positions(&self, skin: SkinPose<'_>, out: &mut Vec<Vec3>) -> Result<()> {
        out.clear();
        for &i in &self.representatives {
            out.push(skin.point(&self.vertices[i])?);
        }
        Ok(())
    }

    /// Targets are ordered exactly like [Self::pins]. Only the pinned region
    /// needs CPU skinning during normal animation.
    pub fn targets(&self, skin: SkinPose<'_>, out: &mut Vec<Vec3>) -> Result<()> {
        out.clear();
        for &i in &self.pins {
            out.push(skin.point(&self.vertices[self.representatives[i as usize]])?);
        }
        Ok(())
    }

    pub fn render_mesh(&self, assets: &mut Assets) -> DynamicMesh {
        DynamicMesh::create(
            assets,
            self.surface.clone(),
            self.vertices.clone(),
            self.mapping.clone(),
            Some(self.indices.clone()),
        )
    }

    /// Preserve the imported render mesh while simulating a coarser tetrahedral
    /// cage. A closed, outward-wound surface without cloth pins is required.
    pub fn spawn_solid(
        self,
        physics: &mut Physics,
        assets: &mut Assets,
        cell_size: f32,
        material: crate::Solid,
    ) -> Result<(SoftId, DynamicMesh)> {
        ensure!(
            self.pins.is_empty(),
            "pin volume particles after creating the cage"
        );
        let volume = crate::Volume::fill(&self.surface, cell_size)?;
        let builder = Physics::solid_builder(&volume, material)?.skin(
            self.surface.positions.iter().copied().map(vector).collect(),
            self.surface.triangles.clone(),
        );
        let id = physics.world.insert_soft_body(builder);
        if !physics.world.soft_bodies[id]
            .meshes()
            .any(|m| m.is_skinned())
        {
            physics.remove(id);
            anyhow::bail!("could not embed mesh in volume");
        }
        let mut mesh = DynamicMesh::create(
            assets,
            self.surface,
            self.vertices,
            self.mapping,
            Some(self.indices),
        );
        mesh.embedded = true;
        Ok((id, mesh))
    }

    pub fn spawn(
        mut self,
        physics: &mut Physics,
        assets: &mut Assets,
        fabric: Fabric,
    ) -> Result<Garment> {
        let id = physics.add_cloth(&self.surface, fabric, &self.pins)?;
        let pins = std::mem::take(&mut self.pins);
        Ok(self.finish(assets, id, pins, None))
    }

    fn finish(
        self,
        assets: &mut Assets,
        id: SoftId,
        pins: Vec<u32>,
        proxy: Option<Proxy>,
    ) -> Garment {
        let particles = self
            .representatives
            .iter()
            .map(|&i| self.vertices[i])
            .collect();
        let mesh = DynamicMesh::create(
            assets,
            self.surface,
            self.vertices,
            self.mapping,
            Some(self.indices),
        );
        Garment {
            id,
            mesh,
            particles,
            pins,
            targets: Vec::new(),
            proxy,
        }
    }
}

/// A skinned region driving a simulated garment. The rest of the cloth is free.
pub struct Garment {
    id: SoftId,
    mesh: DynamicMesh,
    particles: Vec<ModelVertex>,
    pins: Vec<u32>,
    targets: Vec<Vec3>,
    proxy: Option<Proxy>,
}

impl Garment {
    pub fn body(&self) -> SoftId {
        self.id
    }
    pub fn mesh(&self) -> &DynamicMesh {
        &self.mesh
    }

    /// Call once per simulation tick before stepping.
    pub fn animate(&mut self, physics: &mut Physics, skin: SkinPose<'_>) -> Result<()> {
        self.targets.clear();
        if let Some(proxy) = &mut self.proxy {
            proxy.update(skin, &self.particles, &mut self.targets)?;
            self.targets.clear();
            self.targets
                .extend(self.pins.iter().map(|&i| proxy.position(i as usize)));
        } else {
            for &i in &self.pins {
                self.targets.push(skin.point(&self.particles[i as usize])?);
            }
        }
        let body = physics
            .world
            .soft_bodies
            .get_mut(self.id)
            .context("missing garment")?;
        ensure!(body.topology_version() == 0, "garment topology changed");
        for (&i, &target) in self.pins.iter().zip(&self.targets) {
            body.set_particle_kinematic_target(i as usize, vector(target));
        }
        Ok(())
    }

    /// On teleport or a hard animation cut, reset all particles without adding velocity.
    pub fn reset(&mut self, physics: &mut Physics, skin: SkinPose<'_>) -> Result<()> {
        self.targets.clear();
        if let Some(proxy) = &mut self.proxy {
            proxy.update(skin, &self.particles, &mut self.targets)?;
            self.targets.clear();
            self.targets
                .extend((0..proxy.source.len()).map(|i| proxy.position(i)));
        } else {
            for v in &self.particles {
                self.targets.push(skin.point(v)?);
            }
        }
        let body = physics
            .world
            .soft_bodies
            .get_mut(self.id)
            .context("missing garment")?;
        ensure!(body.topology_version() == 0, "garment topology changed");
        for (i, &p) in self.targets.iter().enumerate() {
            body.set_particle_position(i, vector(p));
            body.set_particle_velocity(i, vector(Vec3::ZERO));
        }
        body.wake_up();
        Ok(())
    }

    /// Publish the deformed mesh once per rendered frame, after all physics ticks.
    pub fn sync(&mut self, physics: &Physics, assets: &mut Assets) -> Result<()> {
        if let Some(proxy) = &mut self.proxy {
            self.mesh.write(assets, proxy.deform(physics, self.id)?)
        } else {
            self.mesh.sync(assets, physics, self.id)
        }
    }
}

/// A kinematic proxy driven by a node world matrix (without inverse bind).
/// Shape dimensions are in metres. The local offset follows the node's scale.
pub struct BoneCollider {
    pub body: RigidId,
    node: usize,
    local: Mat4,
}

impl BoneCollider {
    /// Fit a capsule to a rigid bone segment. Its centreline joins the two node
    /// origins at creation. The first node drives it thereafter, so the second
    /// should be a child with a fixed local offset (e.g. hip to knee).
    pub fn between(
        physics: &mut Physics,
        nodes: &[Mat4],
        root: Mat4,
        [start, end]: [usize; 2],
        radius: f32,
    ) -> Result<Self> {
        let a = root * *nodes.get(start).context("missing start node")?;
        let b = root * *nodes.get(end).context("missing end node")?;
        ensure!(
            a.is_finite() && a.determinant().abs() > 1e-15 && b.is_finite(),
            "invalid bone transform"
        );
        let tip = b.transform_point3(Vec3::ZERO);
        let offset = a.inverse().transform_point3(tip);
        let axis = offset.try_normalize().context("zero-length bone")?;
        let local =
            Mat4::from_rotation_translation(Quat::from_rotation_arc(Vec3::Y, axis), offset * 0.5);
        let half_length = a.transform_point3(Vec3::ZERO).distance(tip) * 0.5;
        Self::new(
            physics,
            nodes,
            root,
            start,
            local,
            Shape::Capsule {
                half_length,
                radius,
            },
        )
    }

    pub fn new(
        physics: &mut Physics,
        nodes: &[Mat4],
        root: Mat4,
        node: usize,
        local: Mat4,
        shape: Shape,
    ) -> Result<Self> {
        let (position, rotation) = bone_pose(nodes, root, node, local)?;
        let body = physics.add_rigid(Rigid {
            rotation,
            ..Rigid::new(Motion::Kinematic, shape, position)
        })?;
        Ok(Self { body, node, local })
    }

    pub fn animate(&self, physics: &mut Physics, nodes: &[Mat4], root: Mat4) -> Result<()> {
        let (position, rotation) = bone_pose(nodes, root, self.node, self.local)?;
        physics.move_kinematic(self.body, position, rotation)
    }

    pub fn reset(&self, physics: &mut Physics, nodes: &[Mat4], root: Mat4) -> Result<()> {
        let (position, rotation) = bone_pose(nodes, root, self.node, self.local)?;
        let body = physics
            .world
            .bodies
            .get_mut(self.body)
            .context("missing bone collider")?;
        body.set_position(rigid_pose(position, rotation), true);
        body.set_linvel(vector(Vec3::ZERO), true);
        body.set_angvel(vector(Vec3::ZERO), true);
        Ok(())
    }
}

fn bone_pose(nodes: &[Mat4], root: Mat4, node: usize, local: Mat4) -> Result<(Vec3, Quat)> {
    let matrix = root * *nodes.get(node).context("missing skeleton node")? * local;
    ensure!(
        matrix.is_finite() && matrix.determinant().abs() > 1e-15,
        "invalid bone matrix"
    );
    let (_, rotation, position) = matrix.to_scale_rotation_translation();
    ensure!(rotation.is_normalized(), "sheared bone matrix");
    Ok((position, rotation))
}
