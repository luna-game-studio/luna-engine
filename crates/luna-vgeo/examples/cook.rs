//! Builds a procedural sphere into a virtual geometry mesh and prints its LOD statistics.
//!
//! `cargo run -p luna-vgeo --features builder --example cook -- [subdivisions] [out.lvgm]`

use luna_vgeo::builder::{build, cube_sphere};
use luna_vgeo::select_cut;
use std::time::Instant;

fn main() {
    let mut args = std::env::args().skip(1);
    let n: u32 = args
        .next()
        .map_or(64, |a| a.parse().expect("subdivisions must be a number"));
    let source = cube_sphere(n);

    let start = Instant::now();
    let mesh = build(&source);
    let elapsed = start.elapsed();

    println!(
        "source: {} vertices, {} triangles; built in {elapsed:.2?}",
        source.positions.len(),
        source.indices.len() / 3
    );
    println!(
        "dag: {} clusters, {} groups, {} levels, {} BVH nodes, {} vertices, {} triangle bytes",
        mesh.clusters.len(),
        mesh.groups.len(),
        mesh.level_count,
        mesh.nodes.len(),
        mesh.vertices.len(),
        mesh.triangles.len()
    );

    println!("depth  groups  clusters  triangles");
    for depth in 0..mesh.level_count {
        let groups: Vec<_> = mesh.groups.iter().filter(|g| g.depth == depth).collect();
        let clusters: u32 = groups.iter().map(|g| g.cluster_count).sum();
        let triangles: usize = groups
            .iter()
            .flat_map(|g| &mesh.clusters[g.first_cluster as usize..][..g.cluster_count as usize])
            .map(|c| c.triangle_count as usize)
            .sum();
        println!(
            "{depth:>5}  {:>6}  {clusters:>8}  {triangles:>9}",
            groups.len()
        );
    }

    println!("threshold  clusters  triangles");
    for threshold in [0.0, 1e-4, 1e-3, 1e-2, 1e-1, f32::MAX / 2.0] {
        let cut = select_cut(&mesh, |_, error| error <= threshold);
        let triangles: usize = cut
            .iter()
            .map(|&c| mesh.clusters[c as usize].triangle_count as usize)
            .sum();
        println!("{threshold:>9.0e}  {:>8}  {triangles:>9}", cut.len());
    }

    if let Some(path) = args.next() {
        let bytes = mesh.to_bytes();
        std::fs::write(&path, &bytes).expect("write output file");
        println!("wrote {} bytes to {path}", bytes.len());
    }
}
