//! Offline cluster LOD DAG builder on top of meshoptimizer's clusterlod.

use crate::{VgBvhNode, VgCluster, VgGroup, VgMesh, VgQuantization, VgVertex, encode_oct_normal};
use meshopt::{
    ClodBounds, ClodMesh, SimplifyVertex, VertexDataAdapter, clod_build, clod_build_hierarchy,
    clod_default_config, clod_local_indices, compute_cluster_bounds, generate_position_remap,
    generate_vertex_remap, remap_index_buffer, remap_vertex_buffer,
};

/// An indexed triangle mesh with one normal and one UV per vertex.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SourceMesh {
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    pub uvs: Vec<[f32; 2]>,
    pub indices: Vec<u32>,
    /// Material slot per triangle; empty means slot 0 everywhere.
    pub materials: Vec<u8>,
}

const MAX_CLUSTER_TRIANGLES: usize = 128;
const BVH_WIDTH: usize = 8;

/// Splits `source` into Clusters and builds the LOD DAG and the per-level BVH forest over its groups.
///
/// Bit-identical vertices are welded first. Each material slot is clustered and simplified on its
/// own, so every cluster has one material; vertices on slot borders are locked. Positions and UVs are
/// quantized to 16 bits inside the mesh's bounds; bounds, normal cones and errors are computed on
/// the decoded positions the GPU draws.
///
/// Panics if the attribute arrays differ in length from `positions`, if the index count is not a
/// multiple of 3, if an index is out of range, or if `materials` is neither empty nor one slot
/// per triangle.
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
    let triangle_count = source.indices.len() / 3;
    assert!(
        source.materials.is_empty() || source.materials.len() == triangle_count,
        "materials ({}) must be empty or one per triangle ({triangle_count})",
        source.materials.len()
    );

    // Position, normal and UV of each vertex; bit-identical ones are welded.
    let corners: Vec<[f32; 8]> = (0..vertex_count)
        .map(|v| {
            let (p, n, uv) = (source.positions[v], source.normals[v], source.uvs[v]);
            [p[0], p[1], p[2], n[0], n[1], n[2], uv[0], uv[1]]
        })
        .collect();
    let (unique, remap) = generate_vertex_remap(&corners, Some(&source.indices));
    let indices = remap_index_buffer(Some(&source.indices), unique, &remap);
    let corners = remap_vertex_buffer(&corners, unique, &remap);

    let positions: Vec<[f32; 3]> = corners.iter().map(|c| [c[0], c[1], c[2]]).collect();
    let uvs: Vec<[f32; 2]> = corners.iter().map(|c| [c[6], c[7]]).collect();
    let quantization = VgQuantization::covering(&positions, &uvs);
    let vertices: Vec<VgVertex> = corners
        .iter()
        .map(|c| VgVertex {
            position: quantization.quantize_position([c[0], c[1], c[2]]),
            _pad: 0,
            normal_oct: encode_oct_normal([c[3], c[4], c[5]]),
            uv: quantization.quantize_uv([c[6], c[7]]),
        })
        .collect();
    let decoded: Vec<[f32; 3]> = vertices.iter().map(|v| quantization.position(v)).collect();
    let positions = VertexDataAdapter::new(bytemuck::cast_slice(&decoded), 12, 0)
        .expect("positions are tightly packed float3");
    let attributes: Vec<[f32; 5]> = corners
        .iter()
        .map(|c| [c[3], c[4], c[5], c[6], c[7]])
        .collect();

    let mut out = VgMesh {
        quantization,
        ..VgMesh::default()
    };
    let mut clod_groups = Vec::new();
    let slot_of = |t: usize| source.materials.get(t).copied().unwrap_or(0);
    let slots = (0..triangle_count)
        .map(slot_of)
        .max()
        .map_or(0, |m| m as usize + 1);
    // Vertices at a position that triangles of several slots use stay put, so the slots, built
    // apart, keep meeting without cracks.
    let same_position = generate_position_remap(&positions);
    let mut first_slot = vec![None; unique];
    let mut border = vec![false; unique];
    for (t, tri) in indices.chunks(3).enumerate() {
        for &v in tri {
            let p = same_position[v as usize] as usize;
            match first_slot[p] {
                None => first_slot[p] = Some(slot_of(t)),
                Some(s) if s != slot_of(t) => border[p] = true,
                Some(_) => {}
            }
        }
    }
    let locks: Vec<SimplifyVertex> = (0..unique)
        .map(|v| match border[same_position[v] as usize] {
            true => SimplifyVertex::Lock,
            false => SimplifyVertex::None,
        })
        .collect();
    for slot in 0..slots as u8 {
        let part: Vec<u32> = indices
            .chunks(3)
            .enumerate()
            .filter(|&(t, _)| slot_of(t) == slot)
            .flat_map(|(_, tri)| tri.iter().copied())
            .collect();
        if part.is_empty() {
            continue;
        }
        let mesh = ClodMesh {
            vertex_attributes: attributes.as_flattened(),
            vertex_attributes_stride: size_of::<[f32; 5]>(),
            attribute_weights: &[0.5, 0.5, 0.5, 1.0, 1.0],
            // Permissive simplification may only collapse across normal/UV seams where this is clear.
            attribute_protect_mask: 0b11111,
            vertex_lock: (slots > 1).then_some(&locks[..]),
            ..ClodMesh::new(&part, &positions)
        };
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
                    let [ax, ay, az] = tight.cone_axis_s8;

                    out.clusters.push(VgCluster {
                        vertex_offset: out.vertices.len() as u32,
                        triangle_offset: out.triangles.len() as u32,
                        vertex_count: local_vertices.len() as u8,
                        triangle_count: (local_triangles.len() / 3) as u8,
                        material: slot,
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
                        cone: [ax, ay, az, tight.cone_cutoff_s8],
                        ..Default::default()
                    });
                    out.vertices
                        .extend(local_vertices.iter().map(|&v| vertices[v as usize]));
                    out.triangles.extend_from_slice(&local_triangles);
                }
                group_id as i32
            },
        );
    }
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
