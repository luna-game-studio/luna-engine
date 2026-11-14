//! Module libraries: a script module whose library compiled some of its functions runs those
//! from the library and the rest on the interpreter, with the same Registry, events, faults and
//! statuses either way.

mod common;

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use common::*;
use luna_app::App;
use luna_script::Library;
use serde_json::{Value, json};

const MODULE: &str = "example.counter_js";
const INCREMENT: &str = "counter.ts#load/system[example.counter_js.increment].run";

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// The test library built as a shared library, once per test binary.
fn built() -> &'static Path {
    static BUILT: OnceLock<PathBuf> = OnceLock::new();
    BUILT.get_or_init(|| {
        let target = root().join("target/compiled-modules");
        let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
        let status = std::process::Command::new(cargo)
            .current_dir(root())
            .args([
                "build",
                "-q",
                "-p",
                "luna-test-counter-library",
                "--target-dir",
            ])
            .arg(&target)
            .status()
            .expect("cargo runs");
        assert!(status.success(), "building the test library failed");
        let (prefix, suffix) = (std::env::consts::DLL_PREFIX, std::env::consts::DLL_SUFFIX);
        target.join(format!("debug/{prefix}luna_test_counter_library{suffix}"))
    })
}

/// The module's files and its library copied to `target/compiled-modules/tests/<test>/`: the
/// manifest's path and the library's.
fn install(test: &str) -> (PathBuf, PathBuf) {
    let dir = root().join("target/compiled-modules/tests").join(test);
    std::fs::create_dir_all(&dir).unwrap();
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/library/counter");
    for f in ["counter.luna", "counter.ts"] {
        std::fs::copy(fixture.join(f), dir.join(f)).unwrap();
    }
    let lib = dir.join(format!("counter.{}", std::env::consts::DLL_EXTENSION));
    std::fs::copy(built(), &lib).unwrap();
    (dir.join("counter.luna"), lib)
}

/// An App with the counter module loaded from `manifest`, with `library` when given.
fn counter(manifest: &Path, library: Option<Library>) -> App {
    let mut app = app();
    match library {
        Some(l) => luna_script::add_library(&mut app, MODULE, l),
        // The same blobs in the same order in both forms, for `hash`.
        None => {
            let host = app.registry.find_singleton(luna_script::MODULE).unwrap();
            let b = app.registry.blob_id(luna_script::LIBRARIES).unwrap();
            app.registry.set_blob(host, b, b"{}".to_vec());
        }
    }
    luna_script::load(&mut app, manifest).unwrap();
    app
}

/// `script.describe`'s entry for function `key` of the counter module.
fn function(app: &mut App, key: &str) -> Value {
    let d = app
        .invoke("script.describe", json!({ "module": MODULE }))
        .unwrap();
    let all = d["functions"].as_array().cloned().unwrap_or_default();
    let found = all.into_iter().find(|f| f["key"] == key);
    found.unwrap_or_else(|| panic!("no function `{key}` in {d}"))
}

/// The hash of the Registry without the script host's own blobs, which name the form.
fn hash(app: &mut App) -> u64 {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let host = app.registry.find_singleton(luna_script::MODULE).unwrap();
    for name in [luna_script::SCRIPTS, luna_script::LIBRARIES] {
        if let Some(b) = app.registry.blob_id(name) {
            app.registry.set_blob(host, b, Vec::new());
        }
    }
    let mut h = DefaultHasher::new();
    app.registry.snapshot(true).hash(&mut h);
    h.finish()
}

/// Three counters with gain 3, then 10 frames.
fn play(app: &mut App) {
    app.invoke("counter_js.spawn", json!({ "count": 3 }))
        .unwrap();
    app.invoke("counter_js.gain.set", json!({ "gain": 3 }))
        .unwrap();
    for _ in 0..10 {
        app.update();
    }
}

#[test]
fn a_system_whose_fingerprint_matches_runs_from_the_library() {
    let (manifest, lib) = install("runs");
    let mut compiled = counter(&manifest, Some(Library::File(lib)));
    assert_eq!(function(&mut compiled, INCREMENT)["form"], "compiled");
    let before = luna_script::testing::compiled_calls();
    play(&mut compiled);
    assert!(luna_script::testing::compiled_calls() >= before + 10);
    let mut interpreted = counter(&manifest, None);
    play(&mut interpreted);
    assert_eq!(hash(&mut compiled), hash(&mut interpreted));
}
