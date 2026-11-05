//! Hot modules: the example counter module built as a native library and as wasm, loaded,
//! updated, unloaded and reloaded against the same World.

use std::path::{Path, PathBuf};
use std::process::Command;

use luna_app::{App, Module, ModuleContext, ModuleError, ModuleManifest, ModuleState};
use luna_ecs::{ComponentId, Entity, Stage};
use serde_json::json;

#[derive(Clone, Copy, PartialEq)]
enum Target {
    Native,
    Wasm,
}

fn workspace() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// Builds the example counter module with `features` and returns the built file.
fn build(target: Target, features: &str) -> PathBuf {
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
fn install(test: &str, target: Target, features: &str) -> PathBuf {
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

fn counter_id(app: &App) -> ComponentId {
    app.world.component_id_by_name("counter::Counter").unwrap()
}

fn spawn_counter(app: &mut App, value: u32) -> Entity {
    let id = counter_id(app);
    app.world.spawn_raw(&[(id, &value.to_ne_bytes())]).unwrap()
}

fn counter(app: &App, e: Entity) -> u32 {
    let p = app.world.get_raw(e, counter_id(app)).unwrap();
    // SAFETY: `counter::Counter` is a single u32.
    unsafe { (p as *const u32).read_unaligned() }
}

/// load → update → invoke → unload (data stays, system stops) → reload new code → continues.
fn lifecycle(test: &str, target: Target) {
    let path = install(test, target, "");
    let mut app = App::new();
    app.load_hot_module(&path).unwrap();
    assert_eq!(app.module_state("counter"), Some(ModuleState::Enabled));
    assert_eq!(app.invoke("counter.spawn", json!({})).unwrap(), json!({}));
    let found = app
        .invoke("ecs.query", json!({ "components": ["counter::Counter"] }))
        .unwrap();
    let a = Entity::from_bits(found["entities"][0].as_u64().unwrap()).unwrap();
    let b = spawn_counter(&mut app, 10);
    for _ in 0..3 {
        app.update();
    }
    assert_eq!((counter(&app, a), counter(&app, b)), (3, 13));
    assert_eq!(
        app.invoke("counter.total", json!({})).unwrap(),
        json!({ "total": 16 })
    );

    app.unload_module("counter").unwrap();
    assert_eq!(app.module_state("counter"), Some(ModuleState::Disabled));
    assert!(app.invoke("counter.total", json!({})).is_err());
    app.update();
    assert_eq!((counter(&app, a), counter(&app, b)), (3, 13));

    install(test, target, "v2");
    app.reload_module("counter").unwrap();
    app.update();
    assert_eq!((counter(&app, a), counter(&app, b)), (5, 15));
    assert_eq!(
        app.invoke("counter.total", json!({})).unwrap(),
        json!({ "total": 20 })
    );
}

#[test]
fn a_native_hot_module_loads_unloads_and_reloads_new_code_keeping_world_data() {
    lifecycle("native_lifecycle", Target::Native);
}

#[test]
fn a_wasm_hot_module_loads_unloads_and_reloads_new_code_keeping_world_data() {
    lifecycle("wasm_lifecycle", Target::Wasm);
}

struct Ticks(u32);

/// A static module counting updates, to show other modules keep running.
struct Ticker;

impl Module for Ticker {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new("ticker", "0.1.0", &[])
    }
    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        ctx.world().insert_resource(Ticks(0));
        ctx.add_system(Stage::Update, "tick", |w| {
            w.resource_mut::<Ticks>().unwrap().0 += 1
        });
        Ok(())
    }
}

/// A counter at `u32::MAX` makes the module's system panic on overflow.
fn panic_in_run_chunk(test: &str, target: Target) {
    let path = install(test, target, "");
    let mut app = App::new();
    app.add_module(Ticker).unwrap();
    app.load_hot_module(&path).unwrap();
    let e = spawn_counter(&mut app, u32::MAX);
    app.update();
    assert_eq!(app.module_state("counter"), Some(ModuleState::Faulted));
    assert!(app.invoke("counter.total", json!({})).is_err());
    app.update();
    assert_eq!(app.world.resource::<Ticks>().unwrap().0, 2);
    assert_eq!(counter(&app, e), u32::MAX);
}

#[test]
fn a_native_hot_module_that_panics_in_run_chunk_is_faulted_and_the_engine_keeps_running() {
    panic_in_run_chunk("native_panic", Target::Native);
}

#[test]
fn a_wasm_hot_module_that_traps_in_run_chunk_is_faulted_and_the_engine_keeps_running() {
    panic_in_run_chunk("wasm_panic", Target::Wasm);
}

#[test]
fn reloading_with_a_changed_component_layout_fails_and_leaves_the_module_unloaded() {
    let path = install("layout_change", Target::Native, "");
    let mut app = App::new();
    app.add_module(Ticker).unwrap();
    app.load_hot_module(&path).unwrap();
    let e = spawn_counter(&mut app, 7);

    install("layout_change", Target::Native, "wide");
    let err = app.reload_module("counter").unwrap_err().to_string();
    assert!(err.contains("different layout"), "{err}");
    assert_eq!(app.module_state("counter"), Some(ModuleState::Disabled));
    assert!(app.invoke("counter.total", json!({})).is_err());
    app.update();
    assert_eq!(counter(&app, e), 7);
    assert_eq!(app.world.resource::<Ticks>().unwrap().0, 1);
}

#[test]
fn the_counter_module_describes_its_capabilities_for_agents() {
    let path = install("capabilities", Target::Wasm, "");
    let make_app = || {
        let bytes = std::fs::read(&path).unwrap();
        let mut app = App::new();
        app.load_hot_module_wasm("counter", bytes).unwrap();
        app
    };
    luna_app::testing::check_capabilities(make_app, "counter").unwrap();
}

#[test]
fn a_file_that_is_not_a_hot_module_fails_to_load_and_is_not_registered() {
    let dir = workspace().join("target/hot-modules/tests/not_a_module");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("junk.wasm");
    std::fs::write(&path, b"not wasm").unwrap();
    let mut app = App::new();
    assert!(app.load_hot_module(&path).is_err());
    assert_eq!(app.module_state("junk"), None);
}

#[test]
fn a_native_hot_module_registers_a_system_that_runs_on_update() {
    let path = install("native_update", Target::Native, "");
    let mut app = App::new();
    assert_eq!(app.load_hot_module(&path).unwrap(), "counter");
    let a = spawn_counter(&mut app, 0);
    let b = spawn_counter(&mut app, 10);
    for _ in 0..3 {
        app.update();
    }
    assert_eq!((counter(&app, a), counter(&app, b)), (3, 13));
}
