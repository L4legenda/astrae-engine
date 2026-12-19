use std::collections::HashSet;

use anyhow::{Result, ensure};
use glam::Vec3;

use crate::{rapier::SoftBodyBuilder, vec3, vector};

/// World-space triangles. Indices are zero-based, with one particle per vertex.
#[derive(Clone, Debug)]
pub struct Surface {
    pub positions: Vec<Vec3>,
    pub triangles: Vec<[u32; 3]>,
}

/// World-space tetrahedra. Winding is corrected by the dynamics backend.
#[derive(Clone, Debug)]
pub struct Volume {
    pub positions: Vec<Vec3>,
    pub cells: Vec<[u32; 4]>,
}

fn grid_size(counts: &[usize]) -> Result<usize> {
    let mut n = 1;
    for &count in counts {
        ensure!(
            (2..=u32::MAX as usize / n).contains(&count),
            "invalid grid dimensions"
        );
        n *= count;
    }
    Ok(n)
}

impl Surface {
    /// A row-major patch. The two vectors span the entire sheet, not a single cell.
    /// The first row (indices 0..columns) lies along the first vector.
    pub fn grid(origin: Vec3, u: Vec3, v: Vec3, [columns, rows]: [usize; 2]) -> Result<Self> {
        let count = grid_size(&[columns, rows])?;
        ensure!(
            origin.is_finite() && u.cross(v).try_normalize().is_some(),
            "invalid sheet basis"
        );
        let mut positions = Vec::with_capacity(count);
        let mut triangles = Vec::with_capacity(2 * (columns - 1) * (rows - 1));
        for row in 0..rows {
            for column in 0..columns {
                positions.push(
                    origin
                        + u * (column as f32 / (columns - 1) as f32)
                        + v * (row as f32 / (rows - 1) as f32),
                );
                if row > 0 && column > 0 {
                    let d = (positions.len() - 1) as u32;
                    let b = d - columns as u32;
                    let (a, c) = (b - 1, d - 1);
                    // Alternate the bias of the shear edges.
                    triangles.extend(if (row + column) % 2 == 0 {
                        [[a, b, d], [a, d, c]]
                    } else {
                        [[a, b, c], [c, b, d]]
                    });
                }
            }
        }
        Ok(Self {
            positions,
            triangles,
        })
    }

    pub(crate) fn masses(&self, density: f32) -> Result<Vec<f32>> {
        lumped_masses(&self.positions, &self.triangles, density, |[a, b, c]| {
            0.5 * (b - a).cross(c - a).length()
        })
    }
}

impl Volume {
    /// Generate a tetrahedral cage for a closed, consistently wound surface.
    /// This is asset preparation work, not a per-frame operation.
    pub fn fill(surface: &Surface, cell_size: f32) -> Result<Self> {
        surface.masses(1.0)?;
        ensure!(
            cell_size.is_finite() && cell_size > 0.0,
            "invalid cell size"
        );
        let mut directed = HashSet::new();
        for &[a, b, c] in &surface.triangles {
            for edge in [(a, b), (b, c), (c, a)] {
                ensure!(
                    directed.insert(edge),
                    "non-manifold or inconsistent triangle winding"
                );
            }
        }
        ensure!(
            directed.iter().all(|&(a, b)| directed.contains(&(b, a))),
            "open surface"
        );
        let mut min = Vec3::splat(f32::INFINITY);
        let mut max = Vec3::splat(f32::NEG_INFINITY);
        for &p in &surface.positions {
            min = min.min(p);
            max = max.max(p);
        }
        let size = (max - min) / cell_size;
        ensure!(
            size.is_finite() && (size + Vec3::ONE).element_product() <= 1_000_000.0,
            "too many lattice cells, increase cell size"
        );
        let vertices: Vec<_> = surface.positions.iter().copied().map(vector).collect();
        let builder = SoftBodyBuilder::volumetric(&vertices, &surface.triangles, cell_size)
            .ok_or_else(|| anyhow::anyhow!("cannot fill surface at this cell size"))?;
        Ok(Self {
            positions: builder.positions.into_iter().map(vec3).collect(),
            cells: builder.cells,
        })
    }

    /// Tetrahedral block, specifying particle counts along each axis.
    pub fn cuboid(center: Vec3, half_extents: Vec3, counts: [usize; 3]) -> Result<Self> {
        grid_size(&counts)?;
        ensure!(
            center.is_finite() && half_extents.is_finite() && half_extents.min_element() > 0.0,
            "invalid block dimensions"
        );
        let [x, y, z] = counts;
        let builder = SoftBodyBuilder::cuboid(vector(center), vector(half_extents), x, y, z);
        Ok(Self {
            positions: builder.positions.into_iter().map(vec3).collect(),
            cells: builder.cells,
        })
    }

    pub(crate) fn masses(&self, density: f32) -> Result<Vec<f32>> {
        lumped_masses(&self.positions, &self.cells, density, |[a, b, c, d]| {
            (b - a).cross(c - a).dot(d - a).abs() / 6.0
        })
    }
}

// Integrate uniform surface/volume density over incident elements. This avoids
// concentrating mass on the more finely tessellated side of an imported mesh.
fn lumped_masses<const N: usize>(
    positions: &[Vec3],
    elements: &[[u32; N]],
    density: f32,
    measure: impl Fn([Vec3; N]) -> f32,
) -> Result<Vec<f32>> {
    ensure!(
        !elements.is_empty() && positions.len() <= u32::MAX as usize,
        "invalid mesh size"
    );
    ensure!(
        density.is_finite() && density > 0.0,
        "density must be positive"
    );
    let mut masses = vec![0.0; positions.len()];
    let mut seen = HashSet::with_capacity(elements.len());
    for (i, &element) in elements.iter().enumerate() {
        ensure!(
            element.iter().all(|&j| (j as usize) < positions.len()),
            "bad index in element {i}"
        );
        let mut key = element;
        key.sort_unstable();
        ensure!(seen.insert(key), "duplicate element {i}");
        let size = measure(element.map(|j| positions[j as usize]));
        // Rapier discards the rest inverse of cells below f32 epsilon.
        let threshold = if N == 4 { f32::EPSILON } else { 1e-12 };
        ensure!(
            size.is_finite() && size > threshold,
            "invalid or degenerate element {i}"
        );
        for j in element {
            masses[j as usize] += density * size / N as f32;
        }
    }
    ensure!(
        masses.iter().all(|m| m.is_finite() && *m > 0.0),
        "unused vertex or invalid mass"
    );
    Ok(masses)
}
