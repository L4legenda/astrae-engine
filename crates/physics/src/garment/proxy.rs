//! Reduce the simulation mesh, keeping the detailed skinned mesh for rendering.
//! Clustering follows triangle adjacency so nearby disconnected layers stay separate.
use anyhow::{Result, ensure};
use glam::Vec3;
use rapier3d::parry::{query::PointQueryWithLocation, shape::Triangle};
use std::collections::HashSet;

use super::{Garment, Pattern, SkinPose};
use crate::{Fabric, Physics, SoftId, Surface, vector};
use astrae_assets::Assets;

struct Binding {
    corners: [u32; 3],
    weights: [f32; 3],
}

pub(super) struct Proxy {
    /// Physical vertex -> welded vertex on the detailed skin.
    pub(super) source: Vec<usize>,
    /// Detail vertex -> triangle on the physics mesh. None means purely skinned.
    bindings: Vec<Option<Binding>>,
    skinned: Vec<Vec3>,
    displacement: Vec<Vec3>,
}

impl Pattern {
    /// Cluster adjacent particles within a world-space radius. Retain the
    /// original surface, UVs and skin motion, simulating only a coarse free region.
    /// Fully pinned triangles and details smaller than a surviving triangle
    /// follow the animated skin without participating in collisions.
    pub fn spawn_coarse(
        self,
        physics: &mut Physics,
        assets: &mut Assets,
        fabric: Fabric,
        spacing: f32,
    ) -> Result<Garment> {
        ensure!(
            spacing.is_finite() && spacing > 0.0,
            "invalid particle spacing"
        );
        let fine = &self.surface;
        let mut pinned = vec![false; fine.positions.len()];
        for &p in &self.pins {
            pinned[p as usize] = true;
        }

        let mut neighbors = vec![Vec::new(); fine.positions.len()];
        let active = |face: &[u32; 3]| face.iter().any(|&v| !pinned[v as usize]);
        for &[a, b, c] in fine.triangles.iter().filter(|f| active(f)) {
            for (i, j) in [(a, b), (b, c), (c, a)] {
                neighbors[i as usize].push(j as usize);
                neighbors[j as usize].push(i as usize);
            }
        }
        let mut representative = vec![usize::MAX; neighbors.len()];
        let mut stack = Vec::new();
        for (seed, &point) in fine.positions.iter().enumerate() {
            if representative[seed] != usize::MAX {
                continue;
            }
            representative[seed] = seed;
            stack.push(seed);
            while let Some(i) = stack.pop() {
                for &j in &neighbors[i] {
                    if representative[j] == usize::MAX
                        && pinned[j] == pinned[seed]
                        && fine.positions[j].distance_squared(point) < spacing * spacing
                    {
                        representative[j] = seed;
                        stack.push(j);
                    }
                }
            }
        }
        let mut coarse = Surface {
            positions: Vec::new(),
            triangles: Vec::new(),
        };
        let mut source = Vec::new();
        let mut pins = Vec::new();
        let mut remap = vec![u32::MAX; neighbors.len()];
        let mut seen = HashSet::new();
        for face in fine.triangles.iter().filter(|f| active(f)) {
            let ids = face.map(|j| representative[j as usize]);
            let [a, b, c] = ids.map(|j| fine.positions[j]);
            let mut key = ids;
            key.sort_unstable();
            if (b - a).cross(c - a).length_squared() <= 4e-24 || !seen.insert(key) {
                continue;
            }
            let indices = ids.map(|j| {
                if remap[j] == u32::MAX {
                    let index = source.len() as u32;
                    source.push(j);
                    coarse.positions.push(fine.positions[j]);
                    if pinned[j] {
                        pins.push(index);
                    }
                    remap[j] = index;
                }
                remap[j]
            });
            coarse.triangles.push(indices);
        }
        ensure!(
            !coarse.triangles.is_empty() && (self.pins.is_empty() || !pins.is_empty()),
            "particle spacing too large for this garment"
        );

        // Limit projection to the patch around the representative. A global
        // nearest-triangle query can bind a sleeve to the torso behind it.
        let mut incident = vec![Vec::new(); source.len()];
        for &face in &coarse.triangles {
            for j in face {
                incident[j as usize].push(face);
            }
        }
        let bindings = fine
            .positions
            .iter()
            .enumerate()
            .map(|(i, &p)| {
                if pinned[i] {
                    return None;
                }
                let candidates = incident.get(remap[representative[i]] as usize)?;
                let point = vector(p);
                candidates
                    .iter()
                    .filter_map(|&corners| {
                        let [a, b, c] = corners.map(|j| vector(coarse.positions[j as usize]));
                        let (projection, loc) = Triangle::new(a, b, c)
                            .project_local_point_and_get_location(point, false);
                        Some((
                            point.distance_squared(projection.point),
                            Binding {
                                corners,
                                weights: loc.barycentric_coordinates()?,
                            },
                        ))
                    })
                    .min_by(|a, b| a.0.total_cmp(&b.0))
                    .map(|(_, binding)| binding)
            })
            .collect();
        let id = physics.add_cloth(&coarse, fabric, &pins)?;
        let proxy = Proxy {
            source,
            bindings,
            skinned: fine.positions.clone(),
            displacement: vec![Vec3::ZERO; coarse.positions.len()],
        };
        Ok(self.finish(assets, id, pins, Some(proxy)))
    }
}

impl Proxy {
    pub(super) fn update(
        &mut self,
        skin: SkinPose<'_>,
        vertices: &[astrae_assets::model::ModelVertex],
        scratch: &mut Vec<Vec3>,
    ) -> Result<()> {
        scratch.clear();
        for v in vertices {
            scratch.push(skin.point(v)?);
        }
        std::mem::swap(scratch, &mut self.skinned);
        Ok(())
    }

    pub(super) fn position(&self, i: usize) -> Vec3 {
        self.skinned[self.source[i]]
    }

    pub(super) fn deform(
        &mut self,
        physics: &Physics,
        id: SoftId,
    ) -> Result<impl ExactSizeIterator<Item = Vec3> + '_> {
        let points = physics.positions(id)?;
        ensure!(
            points.len() == self.source.len()
                && physics.world.soft_bodies[id].topology_version() == 0,
            "garment topology changed"
        );
        for (i, pos) in points.enumerate() {
            self.displacement[i] = pos - self.position(i);
        }
        Ok(self.skinned.iter().zip(&self.bindings).map(|(&p, link)| {
            let Some(binding) = link else {
                return p;
            };
            let [a, b, c] = binding.corners.map(|j| self.displacement[j as usize]);
            let [u, v, w] = binding.weights;
            p + a * u + b * v + c * w
        }))
    }
}
