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

/// Copies a build of the module to `<dir>/counter.<ext>`, the file the App loads.
pub fn install(test: &str, target: Target, features: &str) -> PathBuf {
    let dir = workspace().join("target/hot-modules/tests").join(test);
    std::fs::create_dir_all(&dir).unwrap();
    let ext = match target {
        Target::Native => std::env::consts::DLL_EXTENSION,
        Target::Wasm => "wasm",
    };
    let dst = dir.join(format!("counter.{ext}"));
    std::fs::copy(build(target, features), &dst).unwrap();
    dst
}
