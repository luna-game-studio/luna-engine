use luna_vgeo::builder::{SourceMesh, build, cube_sphere};
use luna_vgeo::{VgMesh, select_cut};
use std::sync::OnceLock;

/// A 6 x 64 x 64 x 2 = 49152 triangle sphere with UV seams along the cube edges.
fn sphere() -> &'static (SourceMesh, VgMesh) {
    static SPHERE: OnceLock<(SourceMesh, VgMesh)> = OnceLock::new();
    SPHERE.get_or_init(|| {
        let source = cube_sphere(64);
        let mesh = build(&source);
        (source, mesh)
    })
}

#[test]
fn procedural_sphere_has_the_requested_triangle_count() {
    assert_eq!(sphere().0.indices.len() / 3, 49152);
}

#[test]
fn every_cluster_fits_128_triangles_and_128_vertices() {
    let (_, mesh) = sphere();
    assert!(!mesh.clusters.is_empty());
    for c in &mesh.clusters {
        assert!(c.triangle_count > 0 && c.triangle_count <= 128, "{c:?}");
        assert!(c.vertex_count > 0 && c.vertex_count <= 128, "{c:?}");
    }
}

#[test]
fn built_mesh_survives_a_bytes_round_trip() {
    let (_, mesh) = sphere();
    assert_eq!(&VgMesh::from_bytes(&mesh.to_bytes()).unwrap(), mesh);
}

#[test]
fn group_parent_error_is_at_least_every_member_self_error() {
    let (_, mesh) = sphere();
    for (g, group) in mesh.groups.iter().enumerate() {
        for c in members(mesh, g) {
            assert_eq!(c.group as usize, g);
            assert_eq!(c.parent_error, group.parent_error);
            assert!(group.parent_error >= c.self_error, "{group:?} {c:?}");
        }
    }
}

#[test]
fn group_lod_sphere_contains_every_member_lod_sphere() {
    let (_, mesh) = sphere();
    for (g, group) in mesh.groups.iter().enumerate() {
        for c in members(mesh, g) {
            assert!(
                contains(group.lod_sphere, c.self_lod_sphere),
                "{group:?} {c:?}"
            );
        }
    }
}

#[test]
fn dag_has_several_levels_ending_in_terminal_groups() {
    let (_, mesh) = sphere();
    assert!(mesh.level_count >= 4, "{}", mesh.level_count);
    let last = mesh.groups.last().unwrap();
    assert_eq!(last.depth + 1, mesh.level_count);
    assert_eq!(last.parent_error, f32::MAX);
}

fn cut_at(mesh: &VgMesh, threshold: f32) -> Vec<u32> {
    select_cut(mesh, |_sphere, error| error <= threshold)
}

fn triangles(mesh: &VgMesh, cut: &[u32]) -> usize {
    cut.iter()
        .map(|&c| mesh.clusters[c as usize].triangle_count as usize)
        .sum()
}

#[test]
fn cut_at_zero_error_draws_exactly_the_source_resolution_clusters() {
    let (source, mesh) = sphere();
    let finest: Vec<u32> = (0..mesh.clusters.len() as u32)
        .filter(|&c| mesh.groups[mesh.clusters[c as usize].group as usize].depth == 0)
        .collect();
    let cut = cut_at(mesh, 0.0);
    assert_eq!(cut, finest);
    assert_eq!(triangles(mesh, &cut), source.indices.len() / 3);
}

#[test]
fn cut_triangle_count_never_grows_as_the_threshold_grows() {
    let (_, mesh) = sphere();
    let mut previous = usize::MAX;
    for step in 0..=60 {
        let threshold = if step == 0 {
            0.0
        } else {
            1e-6 * 1.5f32.powi(step)
        };
        let count = triangles(mesh, &cut_at(mesh, threshold));
        assert!(
            count > 0 && count <= previous,
            "threshold {threshold}: {count} > {previous}"
        );
        previous = count;
    }
}

#[test]
fn coarsest_cut_is_a_small_fraction_of_the_source() {
    let (source, mesh) = sphere();
    let coarsest = triangles(mesh, &cut_at(mesh, 1e30));
    assert!(
        coarsest * 50 < source.indices.len() / 3,
        "{coarsest} triangles"
    );
}

#[test]
fn bvh_forest_has_one_leaf_per_group_and_conservative_nodes() {
    let (_, mesh) = sphere();
    let mut leaves = vec![0; mesh.groups.len()];
    for node in &mesh.nodes {
        if node.child_count == 0 {
            leaves[node.group as usize] += 1;
            assert_eq!(
                node.max_parent_error,
                mesh.groups[node.group as usize].parent_error
            );
            continue;
        }
        assert!(node.child_count <= 8);
        for child in &mesh.nodes[node.child_offset as usize..][..node.child_count as usize] {
            assert!(node.max_parent_error >= child.max_parent_error);
            assert!(
                contains(node.lod_sphere, child.lod_sphere),
                "{node:?} {child:?}"
            );
        }
    }
    assert!(leaves.iter().all(|&n| n == 1));
}

#[test]
fn bvh_traversal_finds_the_same_cut_as_testing_every_cluster() {
    let (_, mesh) = sphere();
    for threshold in [0.0, 1e-4, 1e-3, 1e-2, 1e-1, 1e30] {
        let mut found = Vec::new();
        let mut stack: Vec<usize> = (0..mesh.level_count as usize).collect();
        while let Some(n) = stack.pop() {
            let node = &mesh.nodes[n];
            if node.max_parent_error <= threshold {
                continue;
            }
            if node.child_count > 0 {
                stack.extend(
                    node.child_offset as usize..(node.child_offset + node.child_count) as usize,
                );
                continue;
            }
            let g = &mesh.groups[node.group as usize];
            found.extend(
                (g.first_cluster..g.first_cluster + g.cluster_count)
                    .filter(|&c| mesh.clusters[c as usize].self_error <= threshold),
            );
        }
        found.sort_unstable();
        assert_eq!(found, cut_at(mesh, threshold), "threshold {threshold}");
    }
}

fn members(mesh: &VgMesh, group: usize) -> &[luna_vgeo::VgCluster] {
    let g = &mesh.groups[group];
    &mesh.clusters[g.first_cluster as usize..(g.first_cluster + g.cluster_count) as usize]
}

#[test]
fn welding_lets_an_unindexed_triangle_soup_simplify_like_the_indexed_mesh() {
    let indexed = cube_sphere(16);
    let corner = |i: &u32| *i as usize;
    let soup = SourceMesh {
        positions: indexed
            .indices
            .iter()
            .map(|i| indexed.positions[corner(i)])
            .collect(),
        normals: indexed
            .indices
            .iter()
            .map(|i| indexed.normals[corner(i)])
            .collect(),
        uvs: indexed
            .indices
            .iter()
            .map(|i| indexed.uvs[corner(i)])
            .collect(),
        indices: (0..indexed.indices.len() as u32).collect(),
        ..Default::default()
    };
    let (a, b) = (build(&indexed), build(&soup));
    assert!(a.level_count >= 3, "{}", a.level_count);
    assert_eq!(b.level_count, a.level_count);
    assert_eq!(b.vertices.len(), a.vertices.len());
    assert_eq!(b.clusters.len(), a.clusters.len());
}

#[test]
fn the_cooked_sphere_is_a_quarter_smaller_than_with_float_vertices() {
    // 1 930 608 bytes when every vertex was a 24-byte float position, normal and UV.
    let bytes = sphere().1.to_bytes().len();
    assert!(bytes * 4 < 1_930_608 * 3, "{bytes} bytes");
}

/// Decoded corners of triangle `t` of cluster `c`.
fn corners(mesh: &VgMesh, c: &luna_vgeo::VgCluster, t: usize) -> [[f32; 3]; 3] {
    std::array::from_fn(|k| {
        let local = mesh.triangles[c.triangle_offset as usize + 3 * t + k];
        let vertex = &mesh.vertices[(c.vertex_offset + u32::from(local)) as usize];
        mesh.quantization.position(vertex)
    })
}

#[test]
fn every_triangle_of_a_cluster_facing_away_faces_away() {
    let (_, mesh) = sphere();
    let sub = |a: [f32; 3], b: [f32; 3]| [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
    for eye in [[0.0, 0.0, 1.5], [0.0, 0.0, 4.0], [3.0, -2.0, 30.0]] {
        let mut away = 0;
        for c in &mesh.clusters {
            if !c.faces_away_from(eye) {
                continue;
            }
            away += 1;
            for t in 0..c.triangle_count as usize {
                let [p0, p1, p2] = corners(mesh, c, t);
                let (e1, e2) = (sub(p1, p0), sub(p2, p0));
                let n = [
                    e1[1] * e2[2] - e1[2] * e2[1],
                    e1[2] * e2[0] - e1[0] * e2[2],
                    e1[0] * e2[1] - e1[1] * e2[0],
                ];
                let to = sub(p0, eye);
                let facing = n[0] * to[0] + n[1] * to[1] + n[2] * to[2];
                assert!(facing >= 0.0, "{c:?} {eye:?}");
            }
        }
        println!(
            "{away} of {} clusters face away from {eye:?}",
            mesh.clusters.len()
        );
        assert!(away * 4 > mesh.clusters.len(), "{away} from {eye:?}");
    }
}

#[test]
fn per_triangle_material_slots_end_up_in_clusters_of_one_material() {
    let n = 16;
    let mut source = cube_sphere(n);
    // Triangles of the +Z and -Z cube faces (the last two of six) get slot 1.
    let per_face = 2 * n * n;
    source.materials = (0..6 * per_face)
        .map(|t| u8::from(t / per_face >= 4))
        .collect();
    let mesh = build(&source);
    let mut finest = [0; 2];
    for c in &mesh.clusters {
        assert!(c.material <= 1, "{c:?}");
        if mesh.groups[c.group as usize].depth == 0 {
            finest[c.material as usize] += c.triangle_count as u32;
        }
        for t in 0..c.triangle_count as usize {
            let p = corners(&mesh, c, t);
            let centroid: [f32; 3] = std::array::from_fn(|k| (p[0][k] + p[1][k] + p[2][k]) / 3.0);
            // Triangles along the locked border may lie on it; the rest are clearly on one side.
            let beyond = centroid[2].abs() - centroid[0].abs().max(centroid[1].abs());
            if beyond.abs() > 1e-4 {
                assert_eq!(beyond > 0.0, c.material == 1, "{centroid:?} in {c:?}");
            }
        }
    }
    assert_eq!(finest, [4 * per_face, 2 * per_face]);
    assert!(mesh.level_count >= 3);
}

/// Whether every edge of the cut's triangles, by position, is shared by exactly two triangles.
fn watertight(mesh: &VgMesh, cut: &[u32]) -> bool {
    let mut edges = std::collections::HashMap::new();
    for &c in cut {
        let c = &mesh.clusters[c as usize];
        for t in 0..c.triangle_count as usize {
            let p: [[u16; 3]; 3] = std::array::from_fn(|k| {
                let local = mesh.triangles[c.triangle_offset as usize + 3 * t + k];
                mesh.vertices[(c.vertex_offset + u32::from(local)) as usize].position
            });
            for k in 0..3 {
                let (a, b) = (p[k], p[(k + 1) % 3]);
                *edges.entry((a.min(b), a.max(b))).or_insert(0) += 1;
            }
        }
    }
    edges.values().all(|&n| n == 2)
}

#[test]
fn cuts_stay_watertight_across_material_slot_borders() {
    let n = 16;
    let mut source = cube_sphere(n);
    let per_face = 2 * n * n;
    // Slots by cube face: 0, 1, 2, 0, 1, 2.
    source.materials = (0..6 * per_face)
        .map(|t| (t / per_face % 3) as u8)
        .collect();
    let single = build(&cube_sphere(n));
    let mesh = build(&source);
    for threshold in [0.0, 1e-3, 1e-2, 1e-1, 1e30] {
        assert!(
            watertight(&single, &cut_at(&single, threshold)),
            "one slot, {threshold}"
        );
        assert!(
            watertight(&mesh, &cut_at(&mesh, threshold)),
            "three slots, {threshold}"
        );
    }
}

fn contains(outer: [f32; 4], inner: [f32; 4]) -> bool {
    let d = (0..3)
        .map(|k| (outer[k] - inner[k]).powi(2))
        .sum::<f32>()
        .sqrt();
    d + inner[3] <= outer[3] * 1.0001 + 1e-6
}
