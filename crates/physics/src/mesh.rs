use anyhow::{Context, Result, ensure};
use astrae_assets::{
    Assets,
    model::{ModelMesh, ModelMeshId, ModelVertex},
};
use glam::Vec3;

use crate::{Physics, SoftId, Surface};

/// An instance-owned PBR mesh. Its vertices are already in world space.
/// Draw with an identity model transform and no joint palette.
pub struct DynamicMesh {
    id: ModelMeshId,
    store: u64,
    version: u64,
    topology_version: u32,
    pub(crate) embedded: bool,
    triangles: Vec<[u32; 3]>,
    // Multiple render vertices (e.g. either side of a UV seam) can share one particle.
    mapping: Vec<u32>,
    positions: Vec<Vec3>,
    normals: Vec<Vec3>,
}

impl DynamicMesh {
    /// Build a simple render mesh from a surface, retaining particle order.
    pub fn from_surface(assets: &mut Assets, surface: &Surface) -> Result<Self> {
        surface.masses(1.0)?;
        Ok(Self::plain(assets, surface.clone()))
    }

    /// Show the exterior of a cloth or volumetric body. Topology must stay fixed.
    pub fn from_body(assets: &mut Assets, physics: &Physics, id: SoftId) -> Result<Self> {
        let positions = physics.positions(id)?.collect();
        let triangles = physics.world.soft_bodies[id].boundary().to_vec();
        ensure!(!triangles.is_empty(), "body has no triangle surface");
        let mut mesh = Self::plain(
            assets,
            Surface {
                positions,
                triangles,
            },
        );
        mesh.topology_version = physics.world.soft_bodies[id].topology_version();
        Ok(mesh)
    }

    fn plain(assets: &mut Assets, surface: Surface) -> Self {
        let n = surface.positions.len();
        let vertices = vec![
            ModelVertex {
                color: [1.0; 4],
                ..Default::default()
            };
            n
        ];
        Self::create(assets, surface, vertices, (0..n as u32).collect(), None)
    }

    pub(crate) fn create(
        assets: &mut Assets,
        surface: Surface,
        mut vertices: Vec<ModelVertex>,
        mapping: Vec<u32>,
        indices: Option<Vec<u32>>,
    ) -> Self {
        let indices =
            indices.unwrap_or_else(|| surface.triangles.iter().flatten().copied().collect());
        let mut normals = vec![Vec3::ZERO; surface.positions.len()];
        write_vertices(
            &mut vertices,
            &mapping,
            &surface.triangles,
            &surface.positions,
            &mut normals,
        );
        let radius = surface
            .positions
            .iter()
            .map(|p| p.length_squared())
            .fold(0.0, f32::max)
            .sqrt();
        let id = assets.add_model_mesh(ModelMesh {
            vertices,
            indices,
            radius,
            morph_targets: Vec::new(),
            default_weights: Vec::new(),
        });
        Self {
            id,
            store: assets.pbr_id(),
            version: assets.model_mesh_version(id),
            topology_version: 0,
            embedded: false,
            triangles: surface.triangles,
            positions: surface.positions,
            normals,
            mapping,
        }
    }

    pub fn id(&self) -> ModelMeshId {
        self.id
    }

    /// Upload the current particle positions after stepping the simulation.
    pub fn sync(&mut self, assets: &mut Assets, physics: &Physics, body: SoftId) -> Result<()> {
        let soft = physics
            .world
            .soft_bodies
            .get(body)
            .context("missing soft body")?;
        ensure!(
            soft.topology_version() == self.topology_version,
            "topology changed, rebuild dynamic mesh"
        );
        if self.embedded {
            let skin = soft
                .meshes()
                .find(|mesh| mesh.is_skinned())
                .context("missing volume skin")?;
            self.write(assets, skin.vertex_positions(soft).map(crate::vec3))
        } else {
            self.write(assets, physics.positions(body)?)
        }
    }

    /// Update from any solver in the original particle order.
    pub fn write(
        &mut self,
        assets: &mut Assets,
        points: impl ExactSizeIterator<Item = Vec3>,
    ) -> Result<()> {
        ensure!(
            self.store == assets.pbr_id() && self.version == assets.model_mesh_version(self.id),
            "dynamic mesh replaced or wrong asset store"
        );
        ensure!(
            points.len() == self.positions.len(),
            "particle count changed"
        );
        for (p, point) in self.positions.iter_mut().zip(points) {
            ensure!(point.is_finite(), "non-finite particle position");
            *p = point;
        }
        ensure!(
            assets.edit_model_vertices(self.id, |vertices| {
                write_vertices(
                    vertices,
                    &self.mapping,
                    &self.triangles,
                    &self.positions,
                    &mut self.normals,
                );
            }),
            "missing mesh"
        );
        self.version = assets.model_mesh_version(self.id);
        Ok(())
    }
}

fn write_vertices(
    vertices: &mut [ModelVertex],
    mapping: &[u32],
    triangles: &[[u32; 3]],
    positions: &[Vec3],
    normals: &mut [Vec3],
) {
    normals.fill(Vec3::ZERO);
    for &face in triangles {
        let [a, b, c] = face.map(|i| positions[i as usize]);
        let area_normal = (b - a).cross(c - a);
        for i in face {
            normals[i as usize] += area_normal;
        }
    }
    for (vertex, &index) in vertices.iter_mut().zip(mapping) {
        let i = index as usize;
        vertex.position = positions[i].to_array();
        vertex.normal = normals[i].try_normalize().unwrap_or(Vec3::Y).to_array();
    }
}
