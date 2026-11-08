//! API tables across hot modules: the example counter module provides `counter.v1` to a static
//! module, and with its `step_api` feature takes each increment from a static module's
//! `counter.step.v1` inside its chunks.

mod common;
use common::{Target, install, manifest};

/// The manifest tables of the `step_api` build, which uses `counter.step.v1`.
const USES_STEP: &str = "\n[uses]\napis = [{ name = \"counter.step.v1\", minor = 0 }]\n";

use luna_abi::status;
use luna_app::{ApiCall, App, Module, ModuleContext, ModuleError, ModuleManifest, ModuleState};
use luna_ecs::{Entity, Stage, World};

luna_ecs::component! {
    #[derive(Default)]
    pub struct Value { pub value: u32 }
}

luna_ecs::component! {
    pub struct Ref { pub entity: Entity }
}

luna_ecs::component! {
    pub struct Add { pub entity: Entity, pub amount: u32, pub pad: u32 }
}

luna_app::api_facade! {
    /// Typed calls into the counter module's API.
    pub mod counter_v1 = "counter.v1" {
        0 => fn value(Ref) -> Value;
        1 => fn add(Add) -> Value;
    }
}

fn spawn_counter(app: &mut App, value: u32) -> Entity {
    let id = app.world.component_id_by_name("counter::Counter").unwrap();
    app.world.spawn_raw(&[(id, &value.to_ne_bytes())]).unwrap()
}

fn counter(app: &App, e: Entity) -> u32 {
    let id = app.world.component_id_by_name("counter::Counter").unwrap();
    let p = app.world.get_raw(e, id).unwrap();
    // SAFETY: `counter::Counter` is a single u32.
    unsafe { (p as *const u32).read_unaligned() }
}

/// What the reader saw each update: the counter's value, the value after adding 10, and an
/// exclusive entry called with a shared World.
#[derive(Debug, PartialEq)]
struct Seen(Vec<[Result<Value, i32>; 3]>);

/// A static module using `counter.v1` on one entity after every update.
struct Reader(Entity);

impl Module for Reader {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new("counter.reader", "1.0.0").uses_api("counter.v1", 0)
    }
    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        let api = ctx.api("counter.v1")?;
        let entity = self.0;
        ctx.world().insert_resource(Seen(Vec::new()));
        ctx.add_system(Stage::PostUpdate, "reader.read", move |w: &mut World| {
            let value = counter_v1::value(&api, &*w, &Ref { entity });
            let add = Add {
                entity,
                amount: 10,
                pad: 0,
            };
            let shared = counter_v1::add(&api, &*w, &add);
            let added = counter_v1::add(&api, &mut *w, &add);
            w.resource_mut::<Seen>()
                .unwrap()
                .0
                .push([value, added, shared]);
        });
        Ok(())
    }
}

fn provides(test: &str, target: Target) {
    let path = install(test, target, "");
    let mut app = App::new();
    app.load_hot_module(&path).unwrap();
    let e = spawn_counter(&mut app, 1);
    app.add_module(Reader(e)).unwrap();
    app.update();
    let seen = &app.world.resource::<Seen>().unwrap().0;
    assert_eq!(
        seen,
        &[[
            Ok(Value { value: 2 }),
            Ok(Value { value: 12 }),
            Err(status::WRONG_PHASE)
        ]]
    );
    assert_eq!(counter(&app, e), 12);

    app.disable_module("counter").unwrap();
    assert_eq!(
        app.module_state("counter.reader"),
        Some(ModuleState::Suspended)
    );
}

#[test]
fn a_static_module_calls_the_api_a_native_hot_module_provides() {
    provides("api_native_provider", Target::Native);
}

#[test]
fn a_static_module_calls_the_api_a_wasm_hot_module_provides() {
    provides("api_wasm_provider", Target::Wasm);
}

const STEP: &str = r#"{
  "api": {"name": "counter.step.v1", "minor": 0},
  "functions": [
    {"name": "step", "since": 0, "thread": "chunk",
     "input": {"name": "Value", "size": 4, "align": 4,
               "fields": [{"name": "value", "offset": 0, "kind": "u32", "count": 1}]},
     "output": {"name": "Value", "size": 4, "align": 4,
                "fields": [{"name": "value", "offset": 0, "kind": "u32", "count": 1}]}}
  ]
}"#;

/// Provides `counter.step.v1`: a counter steps from `v` to `v * 3 + 1`.
struct Step;

impl Module for Step {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new("counter.step", "1.0.0").provides_api("counter.step.v1", 0)
    }
    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        ctx.provide_api(STEP, |call: &mut ApiCall| match call.input::<Value>() {
            Ok(v) => call.output(&Value {
                value: v.value * 3 + 1,
            }),
            Err(s) => s,
        })
    }
}

fn uses(test: &str, target: Target) {
    let path = install(test, target, "step_api");
    manifest(&path, USES_STEP);
    let mut app = App::new();
    app.add_module(Step).unwrap();
    app.load_hot_module(&path).unwrap();
    let e = spawn_counter(&mut app, 2);
    app.update();
    assert_eq!(counter(&app, e), 7);
    app.update();
    assert_eq!(counter(&app, e), 22);

    app.disable_module("counter.step").unwrap();
    assert_eq!(app.module_state("counter"), Some(ModuleState::Suspended));
    app.update();
    assert_eq!(counter(&app, e), 22);
    app.enable_module("counter.step").unwrap();
    assert_eq!(app.module_state("counter"), Some(ModuleState::Enabled));
}

#[test]
fn a_wasm_module_calls_a_static_modules_api_from_a_chunk() {
    uses("api_wasm_user", Target::Wasm);
}

#[test]
fn a_native_module_calls_a_static_modules_api_from_a_chunk() {
    uses("api_native_user", Target::Native);
}

#[test]
fn a_hot_module_using_an_api_no_module_provides_fails_to_load() {
    let path = install("api_missing", Target::Wasm, "step_api");
    manifest(&path, USES_STEP);
    let mut app = App::new();
    let err = app.load_hot_module(&path).unwrap_err().to_string();
    assert!(err.contains("counter.step.v1"), "{err}");
    assert_eq!(app.module_state("counter"), None);
}
