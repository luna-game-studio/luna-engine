//! Triangle soups and indexed triangle lists, and welding one into the other.

use crate::geometry::AABox;
use crate::math::{Vec3, Vec3A, highest_component_index, is_near_zero};

/// A triangle with its own vertices.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Triangle {
    pub v: [Vec3; 3],
    pub material_index: u32,
    /// Application data, e.g. the index of the triangle in the source mesh.
    pub user_data: u32,
}

impl Triangle {
    pub fn new(v1: impl Into<Vec3>, v2: impl Into<Vec3>, v3: impl Into<Vec3>) -> Self {
        Self {
            v: [v1.into(), v2.into(), v3.into()],
            ..Default::default()
        }
    }

    pub fn with_material(mut self, material_index: u32, user_data: u32) -> Self {
        self.material_index = material_index;
        self.user_data = user_data;
        self
    }
}

/// A triangle referencing three vertices of a vertex list.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct IndexedTriangle {
    pub idx: [u32; 3],
    pub material_index: u32,
    pub user_data: u32,
}

impl IndexedTriangle {
    pub fn new(i1: u32, i2: u32, i3: u32) -> Self {
        Self {
            idx: [i1, i2, i3],
            ..Default::default()
        }
    }

    pub fn with_material(mut self, material_index: u32, user_data: u32) -> Self {
        self.material_index = material_index;
        self.user_data = user_data;
        self
    }

    /// True when the triangle has (almost) no area.
    pub fn is_degenerate(&self, vertices: &[Vec3]) -> bool {
        let [v0, v1, v2] = self.idx.map(|i| Vec3A::from(vertices[i as usize]));
        is_near_zero((v1 - v0).cross(v2 - v0), 1.0e-12)
    }

    /// The same triangle with its vertices rotated so the lowest index comes first.
    pub fn lowest_index_first(&self) -> Self {
        let [a, b, c] = self.idx;
        let idx = if a < b {
            if a < c { [a, b, c] } else { [c, a, b] }
        } else if b < c {
            [b, c, a]
        } else {
            [c, a, b]
        };
        Self { idx, ..*self }
    }

    pub fn centroid(&self, vertices: &[Vec3]) -> Vec3A {
        self.idx
            .iter()
            .map(|&i| Vec3A::from(vertices[i as usize]))
            .sum::<Vec3A>()
            / 3.0
    }
}

/// Default distance below which [`indexify`] welds vertices.
pub const DEFAULT_VERTEX_WELD_DISTANCE: f32 = 1.0e-4;

/// Welds vertices closer than `weld_distance` and returns the vertex list and the triangles
/// indexing it. Triangles that become degenerate are dropped.
pub fn indexify(triangles: &[Triangle], weld_distance: f32) -> (Vec<Vec3>, Vec<IndexedTriangle>) {
    let num_vertices = triangles.len() * 3;
    let vertex = |i: u32| triangles[i as usize / 3].v[i as usize % 3];
    let mut indices: Vec<u32> = (0..num_vertices as u32).collect();
    let mut welded: Vec<u32> = indices.clone();
    let mut scratch = vec![0; num_vertices];
    weld_recursively(
        &vertex,
        &mut indices,
        &mut scratch,
        &mut welded,
        weld_distance,
        32,
    );

    // Link every vertex to the lowest vertex of its group (lower ones are already resolved).
    for i in 0..num_vertices {
        welded[i] = welded[welded[i] as usize];
    }
    let mut vertices = Vec::new();
    for i in 0..num_vertices {
        if welded[i] == i as u32 {
            welded[i] = vertices.len() as u32;
            vertices.push(vertex(i as u32));
        } else {
            welded[i] = welded[welded[i] as usize];
        }
    }

    let indexed = triangles
        .iter()
        .enumerate()
        .map(|(t, tri)| IndexedTriangle {
            idx: [0, 1, 2].map(|v| welded[t * 3 + v]),
            material_index: tri.material_index,
            user_data: tri.user_data,
        })
        .filter(|t| !t.is_degenerate(&vertices))
        .collect();
    (vertices, indexed)
}

fn weld_brute_force(
    vertex: &dyn Fn(u32) -> Vec3,
    indices: &[u32],
    welded: &mut [u32],
    weld_distance: f32,
) {
    let weld_dist_sq = weld_distance * weld_distance;
    let root = |welded: &[u32], mut i: u32| {
        while welded[i as usize] < i {
            i = welded[i as usize];
        }
        i
    };
    for (n, &i1) in indices.iter().enumerate() {
        let v1 = vertex(i1);
        if let Some(&i2) = indices[n + 1..]
            .iter()
            .find(|&&i2| (vertex(i2) - v1).length_squared() <= weld_dist_sq)
        {
            let (r1, r2) = (root(welded, i1), root(welded, i2));
            let (lowest, highest) = (r1.min(r2), r1.max(r2));
            welded[highest as usize] = lowest;
            // Also relink the starting vertices to keep the chains short.
            welded[i1 as usize] = lowest;
            welded[i2 as usize] = lowest;
        }
    }
}

/// Splits the vertices at the middle of their bounds (vertices near the plane go to both halves)
/// until few are left, then welds by brute force.
fn weld_recursively(
    vertex: &dyn Fn(u32) -> Vec3,
    indices: &mut [u32],
    scratch: &mut [u32],
    welded: &mut [u32],
    weld_distance: f32,
    max_recursion: u32,
) {
    let n = indices.len();
    if n <= 8 || max_recursion == 0 {
        weld_brute_force(vertex, indices, welded, weld_distance);
        return;
    }
    let mut bounds = AABox::EMPTY;
    for &i in indices.iter() {
        bounds.encapsulate(vertex(i).into());
    }
    let axis = highest_component_index(bounds.extent());
    let split = bounds.center()[axis];

    let (mut read, mut write, mut end, mut both) = (0, 0, n, 0);
    while read < end {
        let d = vertex(indices[read])[axis] - split;
        if d < -weld_distance {
            indices[write] = indices[read];
            read += 1;
            write += 1;
        } else if d > weld_distance {
            end -= 1;
            indices.swap(read, end);
        } else {
            scratch[both] = indices[read];
            both += 1;
            read += 1;
        }
    }
    if both == n {
        weld_brute_force(vertex, indices, welded, weld_distance);
        return;
    }
    let left = write;
    indices[write..write + both].copy_from_slice(&scratch[..both]);
    weld_recursively(
        vertex,
        &mut indices[..left + both],
        scratch,
        welded,
        weld_distance,
        max_recursion - 1,
    );
    weld_recursively(
        vertex,
        &mut indices[left..],
        scratch,
        welded,
        weld_distance,
        max_recursion - 1,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_and_nearby_vertices_are_welded() {
        let quad = [
            Triangle::new([0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 1.0]),
            Triangle::new([0.0, 0.0, 0.0], [1.0, 0.0, 1.00005], [1.0, 0.0, 0.0])
                .with_material(0, 7),
            // Collapses to a line once welded.
            Triangle::new([0.0, 0.0, 0.0], [0.00001, 0.0, 0.0], [1.0, 0.0, 0.0]),
        ];
        let (vertices, triangles) = indexify(&quad, DEFAULT_VERTEX_WELD_DISTANCE);
        assert_eq!(vertices.len(), 4);
        assert_eq!(triangles.len(), 2);
        assert_eq!(triangles[0].idx, [0, 1, 2]);
        assert_eq!(triangles[1].idx, [0, 2, 3]);
        assert_eq!(triangles[1].user_data, 7);
    }

    #[test]
    fn many_grid_vertices_weld_to_the_grid_points() {
        let n = 20;
        let mut tris = Vec::new();
        for z in 0..n {
            for x in 0..n {
                let (fx, fz) = (x as f32, z as f32);
                tris.push(Triangle::new(
                    [fx, 0.0, fz],
                    [fx, 0.0, fz + 1.0],
                    [fx + 1.0, 0.0, fz + 1.0],
                ));
                tris.push(Triangle::new(
                    [fx, 0.0, fz],
                    [fx + 1.0, 0.0, fz + 1.0],
                    [fx + 1.0, 0.0, fz],
                ));
            }
        }
        let (vertices, triangles) = indexify(&tris, DEFAULT_VERTEX_WELD_DISTANCE);
        assert_eq!(vertices.len(), (n + 1) * (n + 1));
        assert_eq!(triangles.len(), 2 * n * n);
    }
}
