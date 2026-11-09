//! wasm hot modules run within limits: fuel per frame, a memory cap and the host functions of
//! their grants. Running out faults the module with `LIMIT`; the frame and the engine go on.

mod common;
use common::{Target, install, manifest};

use luna_app::{App, CapError, Module, ModuleContext, ModuleError, ModuleManifest, ModuleState};
use luna_ecs::{Entity, Stage};
use serde_json::json;

struct Ticks(u32);

/// A static module counting updates, to show the frame goes on.
struct Ticker;

impl Module for Ticker {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new("ticker", "0.1.0")
    }
    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        ctx.world().insert_resource(Ticks(0));
        ctx.add_system(Stage::Last, "tick", |w| {
            w.resource_mut::<Ticks>().unwrap().0 += 1
        });
        Ok(())
    }
}

fn spawn_counter(app: &mut App, value: u32) -> Entity {
    let id = app.world.component_id_by_name("counter::Counter").unwrap();
    app.world.spawn_raw(&[(id, &value.to_ne_bytes())]).unwrap()
}

#[test]
fn a_looping_wasm_module_runs_out_of_fuel_faults_and_the_frame_ends() {
    let path = install("limits_fuel", Target::Wasm, "runaway");
    manifest(&path, "\n[limits]\nfuel_per_frame = 20_000_000\n");
    let mut app = App::new();
    app.add_module(Ticker).unwrap();
    app.load_hot_module(&path).unwrap();
    spawn_counter(&mut app, 0);
    app.update();
    assert_eq!(app.module_state("counter"), Some(ModuleState::Faulted));
    assert_eq!(app.world.resource::<Ticks>().unwrap().0, 1);
    app.update();
    assert_eq!(app.world.resource::<Ticks>().unwrap().0, 2);

    app.enable_module("counter").unwrap();
    let r = app.invoke("counter.total.get", json!({}));
    assert!(matches!(r, Err(CapError::Limit(_))), "{r:?}");
    assert_eq!(app.module_state("counter"), Some(ModuleState::Faulted));
}

#[test]
fn a_wasm_module_growing_its_memory_past_its_cap_faults_with_limit() {
    let path = install("limits_memory", Target::Wasm, "");
    manifest(&path, "\n[limits]\nmemory_mb = 4\n");
    let mut app = App::new();
    app.load_hot_module(&path).unwrap();
    // The sum query copies every counter into module memory: 12 bytes a row.
    for _ in 0..400_000 {
        spawn_counter(&mut app, 1);
    }
    let r = app.invoke("counter.total.get", json!({}));
    assert!(matches!(r, Err(CapError::Limit(_))), "{r:?}");
    assert_eq!(app.module_state("counter"), Some(ModuleState::Faulted));
}

#[test]
fn a_wasm_module_importing_the_api_functions_without_using_an_api_is_refused() {
    let path = install("limits_imports", Target::Wasm, "step_api");
    let mut app = App::new();
    let err = app.load_hot_module(&path).unwrap_err().to_string();
    assert!(
        err.contains("`use_api`") || err.contains("`api_call`"),
        "{err}"
    );
    assert!(err.contains("uses"), "{err}");
    assert_eq!(app.module_state("counter"), None);
}
