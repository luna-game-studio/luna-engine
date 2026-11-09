//! A hot module's compute pass in the `simulate` slot writes a GPU buffer whose readback the
//! module reads frames later. Runs on wgpu; without an adapter it prints a skip message.
#![cfg(not(target_arch = "wasm32"))]

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

use luna_app::{App, ModuleError};
use luna_renderer::*;
use serde_json::{Value, json};

/// Builds the example GPU counter natively and installs it with its manifest as
/// `gpu_counter.<ext>`, the file the App loads, once per test run: tests run in parallel.
fn install() -> PathBuf {
    static INSTALLED: OnceLock<PathBuf> = OnceLock::new();
    INSTALLED.get_or_init(build_and_install).clone()
}

fn build_and_install() -> PathBuf {
    let workspace = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let target_dir = workspace.join("target/hot-modules/gpu_counter");
    let status = Command::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".into()))
        .current_dir(&workspace)
        .args(["build", "-q", "-p", "luna-example-hot-gpu", "--target-dir"])
        .arg(&target_dir)
        .status()
        .expect("cargo runs");
    assert!(status.success(), "building the GPU counter failed");
    let built = target_dir.join("debug").join(format!(
        "{}luna_example_hot_gpu{}",
        std::env::consts::DLL_PREFIX,
        std::env::consts::DLL_SUFFIX
    ));
    let dir = target_dir.join("installed");
    std::fs::create_dir_all(&dir).unwrap();
    let dst = dir.join(format!("gpu_counter.{}", std::env::consts::DLL_EXTENSION));
    std::fs::copy(built, &dst).unwrap();
    let manifest = workspace.join("crates/luna-example-hot-gpu/gpu_counter.toml");
    std::fs::copy(manifest, dst.with_extension("toml")).unwrap();
    let docs = dir.join("docs");
    std::fs::create_dir_all(&docs).unwrap();
    for f in std::fs::read_dir(workspace.join("crates/luna-example-hot-gpu/docs")).unwrap() {
        let f = f.unwrap().path();
        std::fs::copy(&f, docs.join(f.file_name().unwrap())).unwrap();
    }
    dst
}

fn words(app: &mut App) -> Option<Vec<u32>> {
    let read = app.invoke("gpu_counter.read", json!({})).unwrap();
    serde_json::from_value::<Option<Vec<u32>>>(read["words"].clone()).unwrap()
}

#[test]
fn a_hot_modules_compute_pass_counts_in_a_buffer_it_reads_back_frames_later() {
    let mut app = App::new();
    let config = RendererConfig {
        target: Target::Offscreen {
            width: 16,
            height: 16,
        },
        backend: Backend::WebGpu,
        ..RendererConfig::default()
    };
    match app.add_module(RendererModule::new(config)) {
        Err(ModuleError::Failed(e)) if e.contains("adapter") => {
            println!("skipping: {e}");
            return;
        }
        r => r.unwrap(),
    }
    app.load_hot_module(install()).unwrap();
    app.invoke("gpu_counter.create", json!({})).unwrap();
    assert_eq!(words(&mut app), None, "nothing ran yet");

    let mut seen: Vec<Vec<u32>> = vec![];
    for _ in 0..30 {
        app.update();
        if let Some(w) = words(&mut app)
            && seen.last() != Some(&w)
        {
            seen.push(w);
        }
    }
    let stats: Value = app.invoke("render.stats", json!({})).unwrap();
    assert_eq!(stats["error"], json!(null));
    assert!(seen.len() >= 2, "readbacks keep arriving: {seen:?}");
    for w in &seen {
        assert_eq!(w.len(), 16);
        // After n frames word i holds n * (i + 1).
        let n = w[0];
        assert!((1..=30).contains(&n), "{w:?}");
        assert_eq!(*w, (1..=16).map(|i| n * i).collect::<Vec<_>>());
    }
    assert!(seen.windows(2).all(|p| p[0][0] < p[1][0]), "{seen:?}");
}

#[test]
fn the_gpu_counter_module_documents_everything_it_registers() {
    let path = install();
    let make_app = || {
        let mut app = App::new();
        let config = RendererConfig {
            target: Target::Offscreen {
                width: 16,
                height: 16,
            },
            backend: Backend::Null,
            ..RendererConfig::default()
        };
        app.add_module(RendererModule::new(config)).unwrap();
        app.load_hot_module(&path).unwrap();
        app
    };
    luna_app::testing::check_docs(make_app, "gpu_counter").unwrap();
}
