//! Builds the example counter hot module for tests.
#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::process::Command;

pub fn workspace() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// Builds the example counter module with `features` and returns the built library.
pub fn build(features: &str) -> PathBuf {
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
    let status = cmd.status().expect("cargo runs");
    assert!(status.success(), "building the counter module failed");
    target_dir.join("debug").join(format!(
        "{}luna_example_hot_counter{}",
        std::env::consts::DLL_PREFIX,
        std::env::consts::DLL_SUFFIX
    ))
}

/// Copies a build of the module to `<dir>/counter.<ext>`, the file the App loads, its manifest
/// to `<dir>/counter.luna` and its docs to `<dir>/docs`.
pub fn install(test: &str, features: &str) -> PathBuf {
    let dir = workspace().join("target/hot-modules/tests").join(test);
    std::fs::create_dir_all(&dir).unwrap();
    let dst = dir.join(format!("counter.{}", std::env::consts::DLL_EXTENSION));
    std::fs::copy(build(features), &dst).unwrap();
    manifest(&dst, "");
    copy_dir(
        &workspace().join("examples/hot-counter/docs"),
        &dir.join("docs"),
    );
    dst
}

/// Copies directory `from` to `to`, its subdirectories (a docs directory's kind directories)
/// included.
fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for f in std::fs::read_dir(from).unwrap() {
        let f = f.unwrap().path();
        let into = to.join(f.file_name().unwrap());
        match f.is_dir() {
            true => copy_dir(&f, &into),
            false => drop(std::fs::copy(&f, into).unwrap()),
        }
    }
}

/// The counter module's manifest with the tables in `extra` appended.
pub fn manifest_text(extra: &str) -> String {
    let base = workspace().join("examples/hot-counter/counter.luna");
    std::fs::read_to_string(base).unwrap() + extra
}

/// Writes the counter module's manifest, with `extra` appended, beside `module`.
pub fn manifest(module: &Path, extra: &str) {
    std::fs::write(module.with_extension("luna"), manifest_text(extra)).unwrap();
}

/// How a test adds the counter module: built as a shared library and loaded from its own
/// directory under `target/hot-modules/tests`, or linked into the test binary.
#[derive(Clone, Copy, Debug)]
pub enum Form {
    Loaded(&'static str),
    Linked,
}

/// Adds the counter module in `form`. Tests adding it linked hold [`serial`] first.
pub fn add_counter(app: &mut luna_app::App, form: Form) -> Result<String, luna_app::ModuleError> {
    match form {
        Form::Loaded(test) => app.load_hot_module(install(test, "")),
        Form::Linked => app.add_linked_module(luna_example_hot_counter::linked()),
    }
}

/// Runs one linked-counter test at a time: a linked module's statics are shared by every App in
/// the process.
pub fn serial() -> std::sync::MutexGuard<'static, ()> {
    static SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());
    SERIAL.lock().unwrap_or_else(|e| e.into_inner())
}
