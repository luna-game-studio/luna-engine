//! Offline cluster LOD DAG builder on top of meshoptimizer's clusterlod.

use crate::{VgBvhNode, VgCluster, VgGroup, VgMesh, VgVertex, encode_oct_normal};
use meshopt::{
    ClodBounds, ClodMesh, VertexDataAdapter, clod_build, clod_build_hierarchy, clod_default_config,
    clod_local_indices, compute_cluster_bounds,
};

/// An indexed triangle mesh with one normal and one UV per vertex.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SourceMesh {
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    pub uvs: Vec<[f32; 2]>,
    pub indices: Vec<u32>,
}

const MAX_CLUSTER_TRIANGLES: usize = 128;
const BVH_WIDTH: usize = 8;

/// Splits `source` into Clusters and builds the LOD DAG and the per-level BVH forest over its groups.
///
/// Panics if the attribute arrays differ in length from `positions`, if the index count is not a
/// multiple of 3, or if an index is out of range.
pub fn build(source: &SourceMesh) -> VgMesh {
    let vertex_count = source.positions.len();
    assert!(
        source.normals.len() == vertex_count && source.uvs.len() == vertex_count,
        "normals ({}) and uvs ({}) must match positions ({vertex_count})",
        source.normals.len(),
        source.uvs.len()
    );
    assert!(
        source.indices.len().is_multiple_of(3),
        "index count must be a multiple of 3"
    );
    assert!(
        source.indices.iter().all(|&i| (i as usize) < vertex_count),
        "indices must be below the vertex count {vertex_count}"
    );

    let positions = VertexDataAdapter::new(bytemuck::cast_slice(&source.positions), 12, 0)
        .expect("positions are tightly packed float3");
    let attributes: Vec<[f32; 5]> = source
        .normals
        .iter()
        .zip(&source.uvs)
        .map(|(n, uv)| [n[0], n[1], n[2], uv[0], uv[1]])
        .collect();
    let mesh = ClodMesh {
        vertex_attributes: attributes.as_flattened(),
        vertex_attributes_stride: size_of::<[f32; 5]>(),
        attribute_weights: &[0.5, 0.5, 0.5, 1.0, 1.0],
        // Permissive simplification may only collapse across normal/UV seams where this is clear.
        attribute_protect_mask: 0b11111,
        ..ClodMesh::new(&source.indices, &positions)
    };

    let mut out = VgMesh::default();
    let mut clod_groups = Vec::new();
    clod_build(
        clod_default_config(MAX_CLUSTER_TRIANGLES),
        &mesh,
        |group, clusters| {
            let group_id = out.groups.len() as u32;
            out.groups.push(VgGroup {
                lod_sphere: sphere(&group.simplified),
                parent_error: group.simplified.error,
                first_cluster: out.clusters.len() as u32,
                cluster_count: clusters.len() as u32,
                depth: group.depth as u32,
            });
            clod_groups.push(group);

            for cluster in clusters {
                let (self_lod_sphere, self_error) = match cluster.refined {
                    -1 => (sphere(&cluster.bounds), 0.0),
                    refined => {
                        let producer = &out.groups[refined as usize];
                        (producer.lod_sphere, producer.parent_error)
                    }
                };
                let tight = compute_cluster_bounds(cluster.indices, &positions);
                let (local_vertices, local_triangles) = clod_local_indices(cluster.indices);

                out.clusters.push(VgCluster {
                    vertex_offset: out.vertices.len() as u32,
                    triangle_offset: out.triangles.len() as u32,
                    vertex_count: local_vertices.len() as u8,
                    triangle_count: (local_triangles.len() / 3) as u8,
                    group: group_id,
                    cull_sphere: [
                        tight.center[0],
                        tight.center[1],
                        tight.center[2],
                        tight.radius,
                    ],
                    self_lod_sphere,
                    self_error,
                    parent_error: group.simplified.error,
                    ..Default::default()
                });
                out.vertices.extend(local_vertices.iter().map(|&v| {
                    let v = v as usize;
                    VgVertex {
                        position: source.positions[v],
                        normal_oct: encode_oct_normal(source.normals[v]),
                        uv: source.uvs[v],
                    }
                }));
                out.triangles.extend_from_slice(&local_triangles);
            }
            group_id as i32
        },
    );
    out.triangles
        .resize(out.triangles.len().next_multiple_of(4), 0);

    out.level_count = out.groups.iter().map(|g| g.depth + 1).max().unwrap_or(0);
    out.nodes = clod_build_hierarchy(&clod_groups, BVH_WIDTH, out.level_count as usize)
        .iter()
        .map(|n| VgBvhNode {
            lod_sphere: sphere(&n.bounds),
            max_parent_error: n.bounds.error,
            child_offset: if n.group >= 0 { 0 } else { n.child_offset },
            child_count: if n.group >= 0 { 0 } else { n.child_count },
            group: if n.group >= 0 {
                n.group as u32
            } else {
                u32::MAX
            },
        })
        .collect();
    out
}

fn sphere(b: &ClodBounds) -> [f32; 4] {
    [b.center[0], b.center[1], b.center[2], b.radius]
}

/// A unit sphere made of six `n` x `n` quad grids projected from a cube, with per-face UVs.
pub fn cube_sphere(n: u32) -> SourceMesh {
    let faces: [([f32; 3], [f32; 3], [f32; 3]); 6] = [
        ([1., 0., 0.], [0., 1., 0.], [0., 0., 1.]),
        ([-1., 0., 0.], [0., 0., 1.], [0., 1., 0.]),
        ([0., 1., 0.], [0., 0., 1.], [1., 0., 0.]),
        ([0., -1., 0.], [1., 0., 0.], [0., 0., 1.]),
        ([0., 0., 1.], [1., 0., 0.], [0., 1., 0.]),
        ([0., 0., -1.], [0., 1., 0.], [1., 0., 0.]),
    ];
    let mut mesh = SourceMesh::default();
    for (d, u, v) in faces {
        let base = mesh.positions.len() as u32;
        for j in 0..=n {
            for i in 0..=n {
                let (s, t) = (i as f32 / n as f32, j as f32 / n as f32);
                let p: [f32; 3] =
                    std::array::from_fn(|k| d[k] + (2.0 * s - 1.0) * u[k] + (2.0 * t - 1.0) * v[k]);
                let len = (p[0] * p[0] + p[1] * p[1] + p[2] * p[2]).sqrt();
                let p = p.map(|c| c / len);
                mesh.positions.push(p);
                mesh.normals.push(p);
                mesh.uvs.push([s, t]);
            }
        }
        let row = n + 1;
        for j in 0..n {
            for i in 0..n {
                let a = base + j * row + i;
                mesh.indices
                    .extend_from_slice(&[a, a + 1, a + row + 1, a, a + row + 1, a + row]);
            }
        }
    }
    mesh
}
