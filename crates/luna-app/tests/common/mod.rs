//! Builds the example counter hot module for tests.
#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Clone, Copy, PartialEq)]
pub enum Target {
    Native,
    Wasm,
}

pub fn workspace() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// Builds the example counter module with `features` and returns the built file.
pub fn build(target: Target, features: &str) -> PathBuf {
    let flavor = if features.is_empty() {
        "default"
    } else {
        features
    };
    let target_dir = workspace().join("target/hot-modules").join(flavor);
    let mut cmd = Command::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".into()));
    cmd.current_dir(workspace())
        .args([
            "build",
            "-q",
            "-p",
            "luna-example-hot-counter",
            "--target-dir",
        ])
        .arg(&target_dir);
    if !features.is_empty() {
        cmd.args(["--features", features]);
    }
    if target == Target::Wasm {
        cmd.args(["--target", "wasm32-unknown-unknown"]);
    }
    let status = cmd.status().expect("cargo runs");
    assert!(status.success(), "building the counter module failed");
    match target {
        Target::Native => target_dir.join("debug").join(format!(
            "{}luna_example_hot_counter{}",
            std::env::consts::DLL_PREFIX,
            std::env::consts::DLL_SUFFIX
        )),
        Target::Wasm => {
            target_dir.join("wasm32-unknown-unknown/debug/luna_example_hot_counter.wasm")
        }
    }
}

/// Copies a build of the module to `<dir>/counter.<ext>`, the file the App loads, its manifest
/// to `<dir>/counter.toml` and its docs to `<dir>/docs`.
pub fn install(test: &str, target: Target, features: &str) -> PathBuf {
    let dir = workspace().join("target/hot-modules/tests").join(test);
    std::fs::create_dir_all(&dir).unwrap();
    let ext = match target {
        Target::Native => std::env::consts::DLL_EXTENSION,
        Target::Wasm => "wasm",
    };
    let dst = dir.join(format!("counter.{ext}"));
    std::fs::copy(build(target, features), &dst).unwrap();
    manifest(&dst, "");
    let docs = workspace().join("crates/luna-example-hot-counter/docs");
    std::fs::create_dir_all(dir.join("docs")).unwrap();
    for f in std::fs::read_dir(docs).unwrap() {
        let f = f.unwrap().path();
        std::fs::copy(&f, dir.join("docs").join(f.file_name().unwrap())).unwrap();
    }
    dst
}

/// The counter module's manifest with the tables in `extra` appended.
pub fn manifest_text(extra: &str) -> String {
    let base = workspace().join("crates/luna-example-hot-counter/counter.toml");
    std::fs::read_to_string(base).unwrap() + extra
}

/// Writes the counter module's manifest, with `extra` appended, beside `module`.
pub fn manifest(module: &Path, extra: &str) {
    std::fs::write(module.with_extension("toml"), manifest_text(extra)).unwrap();
}
