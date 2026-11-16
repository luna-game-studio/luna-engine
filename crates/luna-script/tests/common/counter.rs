//! The test counter module (`tests/library/counter`), installed per test with the library its
//! TypeScript was compiled to.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use luna_app::{App, ModuleState};
use luna_script::Library;
use serde_json::{Value, json};

use super::*;

pub const MODULE: &str = "example.counter_js";

pub const INCREMENT: &str = "counter.ts#load/system[example.counter_js.increment].run";

pub const SCALE: &str = "counter.ts#load/system[example.counter_js.scale].run";

pub const CLOCK: &str = "counter.ts#load/system[example.counter_js.clock].run";

pub const EDGES: &str = "counter.ts#load/system[example.counter_js.edges].run";

pub const GAIN_SET: &str = "counter.ts#load/capability[counter_js.gain.set]";

pub const SCALED: &str = "counter.ts#scaled";

pub const SCALED_SUM: &str = "counter.ts#load/capability[counter_js.scaled_sum]";

pub const SPAWN_COUNTER: &str = "counter.ts#spawnCounter";

pub fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// The test library built as a shared library, once per test binary.
pub fn built() -> &'static Path {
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
pub fn install(test: &str) -> (PathBuf, PathBuf) {
    let dir = root().join("target/compiled-modules/tests").join(test);
    std::fs::create_dir_all(&dir).unwrap();
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/library/counter");
    std::fs::create_dir_all(dir.join("lib")).unwrap();
    for f in ["module.toml", "counter.ts", "lib/memory.ts"] {
        std::fs::copy(fixture.join(f), dir.join(f)).unwrap();
    }
    let lib = dir.join(format!("counter.{}", std::env::consts::DLL_EXTENSION));
    std::fs::copy(built(), &lib).unwrap();
    (dir.join("module.toml"), lib)
}

/// An App with the counter module loaded from `manifest`, with `library` when given.
pub fn counter(manifest: &Path, library: Option<Library>) -> App {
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
pub fn function(app: &mut App, key: &str) -> Value {
    let d = app
        .invoke("script.describe", json!({ "module": MODULE }))
        .unwrap();
    let all = d["functions"].as_array().cloned().unwrap_or_default();
    let found = all.into_iter().find(|f| f["key"] == key);
    found.unwrap_or_else(|| panic!("no function `{key}` in {d}"))
}

/// The hash of the Registry without the script host's own blobs, which name the form.
pub fn hash(app: &mut App) -> u64 {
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
pub fn play(app: &mut App) {
    app.invoke("counter_js.spawn", json!({ "count": 3 }))
        .unwrap();
    app.invoke("counter_js.gain.set", json!({ "gain": 3 }))
        .unwrap();
    for _ in 0..10 {
        app.update();
    }
}

/// Replaces `from` with `to` in the installed `counter.ts` beside `manifest`.
pub fn edit(manifest: &Path, from: &str, to: &str) {
    let path = manifest.with_file_name("counter.ts");
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains(from), "counter.ts has no {from:?}");
    std::fs::write(&path, text.replacen(from, to, 1)).unwrap();
}

/// The module's fault after a counter's scaled value passes u32: one counter, gain
/// 4294967295, three frames (the fixed stage scales before the counter steps).
pub fn overflow(manifest: &Path, library: Option<Library>) -> String {
    let mut app = counter(manifest, library);
    app.invoke("counter_js.spawn", json!({ "count": 1 }))
        .unwrap();
    app.invoke("counter_js.gain.set", json!({ "gain": 4294967295u32 }))
        .unwrap();
    for _ in 0..3 {
        app.update();
    }
    assert_eq!(state(&app, MODULE), Some(ModuleState::Faulted));
    error(&mut app, MODULE)
}

/// The fault's message and the TypeScript position it names first.
pub fn first_two_lines(fault: &str) -> String {
    fault.lines().take(2).collect::<Vec<_>>().join("\n")
}

/// A counter the spawn capability makes.
pub fn spawned(app: &mut App) -> luna_ecs::Entity {
    let r = app
        .invoke("counter_js.spawn", json!({ "count": 1 }))
        .unwrap();
    app.update();
    let bits = r["entities"][0].as_u64().unwrap();
    luna_ecs::Entity::from_bits(bits).unwrap()
}
