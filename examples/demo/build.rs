//! Cooks the demo meshes into virtual geometry assets at build time, so the browser build (which
//! has no mesh builder) embeds the same meshes as the native one, lists the demo modules' doc
//! files for them to embed, and for the browser build writes the JSON form of the script modules'
//! manifests it embeds.

use luna_vgeo::builder::{SourceMesh, build, cube_sphere};

/// Grid cells per cube face edge: 12 * 128^2 = 196,608 triangles per sphere.
const SPHERE_SUBDIVISIONS: u32 = 128;
/// Grid cells per cube face edge.
const CUBE_CELLS: u32 = 8;

fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    // The typed tier puts a script module's functions into the engine module's function
    // table as the page compiles them, so the web build's table must be able to grow.
    if std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() == Ok("wasm32") {
        println!("cargo::rustc-link-arg-cdylib=--growable-table");
        // The compiled form of three script modules, linked into the web build for its page
        // checks to compare the typed tier with.
        let orbit = "../../crates/luna-script/examples/orbit/orbit.ts";
        compile("gate", "gate.js", "src/gate/gate.js", "gate_compiled.rs");
        compile("example.orbit", "orbit.ts", orbit, "orbit_compiled.rs");
        compile("heap", "heap.js", "src/heap/heap.js", "heap_compiled.rs");
        // The project's compiled module (`[module."example.counter_js"]` of
        // `assets/luna.toml`), which the web build runs from its library.
        let counter = "assets/modules/counter/counter.ts";
        compile(
            "example.counter_js",
            "counter.ts",
            counter,
            "counter_compiled.rs",
        );
        // The manifests of the script modules the web build runs, as JSON: it reads no TOML.
        for manifest in [
            "src/gate/module.toml",
            "src/heap/module.toml",
            "assets/modules/counter/module.toml",
            "../../crates/luna-script/examples/orbit/module.toml",
            "../gameplay/scripts/combat/module.toml",
        ] {
            luna_data::build::json(manifest);
        }
    }
    luna_abi::docs::embed_files(&["docs/bodies", "docs/ui"]);
    let out = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let sphere = build(&cube_sphere(SPHERE_SUBDIVISIONS));
    std::fs::write(out.join("sphere.lvgm"), sphere.to_bytes()).unwrap();
    let cube = build(&cube(CUBE_CELLS));
    std::fs::write(out.join("cube.lvgm"), cube.to_bytes()).unwrap();
}

/// Writes the Rust `luna-tsc` emits for script module `module`, whose only file `file` is at
/// `path`, to `out` in the build's output directory.
fn compile(module: &str, file: &str, path: &str, out: &str) {
    println!("cargo::rerun-if-changed={path}");
    let text = std::fs::read_to_string(path).unwrap();
    let module = luna_tsc::Module {
        name: module.into(),
        files: vec![(file.into(), text)],
        contracts: Vec::new(),
        provides: Vec::new(),
    };
    let rust = luna_tsc::compile(&module).unwrap().rust;
    let out = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap()).join(out);
    std::fs::write(out, rust).unwrap();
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
