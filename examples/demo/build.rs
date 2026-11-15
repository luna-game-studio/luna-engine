//! Cooks the demo meshes into virtual geometry assets at build time, so the browser build (which
//! has no mesh builder) embeds the same meshes as the native one, and lists the demo modules' doc
//! files for them to embed.

use luna_vgeo::builder::{SourceMesh, build, cube_sphere};

/// Grid cells per cube face edge: 12 * 128^2 = 196,608 triangles per sphere.
const SPHERE_SUBDIVISIONS: u32 = 128;
/// Grid cells per cube face edge.
const CUBE_CELLS: u32 = 8;

fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    luna_abi::docs::embed_files(&["docs", "docs/bodies", "docs/ui"]);
    let out = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let sphere = build(&cube_sphere(SPHERE_SUBDIVISIONS));
    std::fs::write(out.join("sphere.lvgm"), sphere.to_bytes()).unwrap();
    let cube = build(&cube(CUBE_CELLS));
    std::fs::write(out.join("cube.lvgm"), cube.to_bytes()).unwrap();
}

/// The cube from (-1, -1, -1) to (1, 1, 1) with flat faces, each `n` x `n` quads.
fn cube(n: u32) -> SourceMesh {
    let faces: [([f32; 3], [f32; 3], [f32; 3]); 6] = [
        ([1., 0., 0.], [0., 1., 0.], [0., 0., 1.]),
        ([-1., 0., 0.], [0., 0., 1.], [0., 1., 0.]),
        ([0., 1., 0.], [0., 0., 1.], [1., 0., 0.]),
        ([0., -1., 0.], [1., 0., 0.], [0., 0., 1.]),
        ([0., 0., 1.], [1., 0., 0.], [0., 1., 0.]),
        ([0., 0., -1.], [0., 1., 0.], [1., 0., 0.]),
    ];
    let mut mesh = SourceMesh::default();
    let row = n + 1;
    for (d, u, v) in faces {
        let base = mesh.positions.len() as u32;
        for j in 0..=n {
            for i in 0..=n {
                let (s, t) = (i as f32 / n as f32, j as f32 / n as f32);
                mesh.positions.push(std::array::from_fn(|k| {
                    d[k] + (2.0 * s - 1.0) * u[k] + (2.0 * t - 1.0) * v[k]
                }));
                mesh.normals.push(d);
                mesh.uvs.push([s, t]);
            }
        }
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
