//! Cooks the demo meshes into virtual geometry assets at build time, so the browser build (which
//! has no mesh builder) embeds the same meshes as the native one.

use luna_vgeo::builder::{SourceMesh, build, cube_sphere};

/// Grid cells per cube face edge: 12 * 128^2 = 196,608 triangles per sphere.
const SPHERE_SUBDIVISIONS: u32 = 128;
const GROUND_CELLS: u32 = 64;

fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    let out = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let sphere = build(&cube_sphere(SPHERE_SUBDIVISIONS));
    std::fs::write(out.join("sphere.lvgm"), sphere.to_bytes()).unwrap();
    let ground = build(&plane(GROUND_CELLS));
    std::fs::write(out.join("ground.lvgm"), ground.to_bytes()).unwrap();
}

/// The square from (-1, 0, -1) to (1, 0, 1) facing +Y, as `n` x `n` quads.
fn plane(n: u32) -> SourceMesh {
    let mut mesh = SourceMesh::default();
    for j in 0..=n {
        for i in 0..=n {
            let (s, t) = (i as f32 / n as f32, j as f32 / n as f32);
            mesh.positions.push([2.0 * s - 1.0, 0.0, 2.0 * t - 1.0]);
            mesh.normals.push([0.0, 1.0, 0.0]);
            mesh.uvs.push([s, t]);
        }
    }
    let row = n + 1;
    for j in 0..n {
        for i in 0..n {
            let a = j * row + i;
            mesh.indices
                .extend_from_slice(&[a, a + row, a + row + 1, a, a + row + 1, a + 1]);
        }
    }
    mesh
}
