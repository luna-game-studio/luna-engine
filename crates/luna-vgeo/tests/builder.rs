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

fn contains(outer: [f32; 4], inner: [f32; 4]) -> bool {
    let d = (0..3)
        .map(|k| (outer[k] - inner[k]).powi(2))
        .sum::<f32>()
        .sqrt();
    d + inner[3] <= outer[3] * 1.0001 + 1e-6
}
