//! API tables across hot modules: the example counter module provides `counter.v1` to a static
//! module, and with its `step_api` feature takes each increment from a static module's
//! `counter.step.v1` inside its chunks.

mod common;
use common::{Form, add_counter, install, manifest};

use luna_abi::status;
use luna_app::{ApiCall, App, Module, ModuleContext, ModuleError, ModuleManifest, ModuleState};
use luna_ecs::{Entity, Registry, Stage};
use serde_json::json;

/// The manifest tables of the `step_api` build, which uses `counter.step.v1`.
const USES_STEP: &str = "\nuses.apis = { \"counter.step.v1\" = 0 }\n";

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

luna_app::api! {
    /// Typed calls into the counter module's API.
    pub mod counter_v1 = "counter.v1", minor 0 {
        0 => #[since(0)] #[thread(chunk)] #[status(OK, NOT_FOUND)] fn value(Ref) -> Value;
        1 => #[since(0)] #[thread(exclusive)] #[status(OK, NOT_FOUND)] fn add(Add) -> Value;
    }
}

fn spawn_counter(app: &mut App, value: u32) -> Entity {
    let id = app
        .registry
        .component_id_by_name("counter::Counter")
        .unwrap();
    app.registry
        .spawn_raw(&[(id, &value.to_ne_bytes())])
        .unwrap()
}

fn counter(app: &App, e: Entity) -> u32 {
    let id = app
        .registry
        .component_id_by_name("counter::Counter")
        .unwrap();
    let p = app.registry.get_raw(e, id).unwrap();
    // SAFETY: `counter::Counter` is a single u32.
    unsafe { (p as *const u32).read_unaligned() }
}

thread_local! {
    /// What the reader saw each update: the counter's value, the value after adding 10, and an
    /// exclusive entry called with a shared Registry.
    static SEEN: std::cell::RefCell<Vec<[Result<Value, i32>; 3]>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// A static module using `counter.v1` on one entity after every update.
struct Reader(Entity);

impl Module for Reader {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new("counter.reader", "1.0.0").uses_api("counter.v1", 0)
    }
    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        let api = ctx.api("counter.v1")?;
        let entity = self.0;
        ctx.add_system(Stage::PostUpdate, "reader.read", move |w: &mut Registry| {
            let value = counter_v1::value(&api, &*w, &Ref { entity });
            let add = Add {
                entity,
                amount: 10,
                pad: 0,
            };
            let shared = counter_v1::add(&api, &*w, &add);
            let added = counter_v1::add(&api, &mut *w, &add);
            SEEN.with_borrow_mut(|s| s.push([value, added, shared]));
        });
        Ok(())
    }
}

fn provides(form: Form) {
    let mut app = App::new();
    add_counter(&mut app, form).unwrap();
    let e = spawn_counter(&mut app, 1);
    app.add_module(Reader(e)).unwrap();
    app.update();
    let seen = &SEEN.take();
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
    provides(Form::Loaded("api_native_provider"));
}

#[test]
fn a_static_module_calls_the_api_a_linked_module_provides() {
    let _serial = common::serial();
    provides(Form::Linked);
}

luna_app::api! {
    /// The table the counter's `step_api` build uses.
    pub mod step_v1 = "counter.step.v1", minor 0 {
        0 => #[since(0)] #[thread(chunk)] fn step(Value) -> Value;
    }
}

/// Provides `counter.step.v1`: a counter steps from `v` to `v * 3 + 1`.
struct Step;

impl Module for Step {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new("counter.step", "1.0.0").provides_api("counter.step.v1", 0)
    }
    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        ctx.provide(step_v1::table(), |call: &mut ApiCall| {
            match call.input::<Value>() {
                Ok(v) => call.output(&Value {
                    value: v.value * 3 + 1,
                }),
                Err(s) => s,
            }
        })
    }
}

fn uses(test: &str) {
    let path = install(test, "step_api");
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
fn a_native_module_calls_a_static_modules_api_from_a_chunk() {
    uses("api_native_user");
}

#[test]
fn a_hot_module_using_an_api_no_module_provides_fails_to_load() {
    let path = install("api_missing", "step_api");
    manifest(&path, USES_STEP);
    let mut app = App::new();
    let err = app.load_hot_module(&path).unwrap_err().to_string();
    assert!(err.contains("counter.step.v1"), "{err}");
    assert_eq!(app.module_state("counter"), None);
}

#[test]
fn a_hot_module_declares_its_table_with_luna_abi_api_over_layout_records() {
    let _serial = common::serial();
    let make = || {
        let mut app = App::new();
        add_counter(&mut app, Form::Linked).unwrap();
        app
    };
    let app = make();
    let described = app.api("counter.v1").unwrap().description().clone();
    let field =
        |name, offset, kind| json!({"name": name, "offset": offset, "kind": kind, "count": 1});
    let value = json!({"name": "counter.v1::Value", "size": 4, "align": 4,
                       "fields": [field("value", 0, "u32")]});
    assert_eq!(
        described,
        json!({
            "api": {"name": "counter.v1", "minor": 0},
            "functions": [
                {"name": "value", "since": 0, "thread": "chunk", "status": ["OK", "NOT_FOUND"],
                 "input": {"name": "counter.v1::Ref", "size": 8, "align": 8,
                           "fields": [field("entity", 0, "entity")]},
                 "output": value},
                {"name": "add", "since": 0, "thread": "exclusive", "status": ["OK", "NOT_FOUND"],
                 "input": {"name": "counter.v1::Add", "size": 16, "align": 8,
                           "fields": [field("entity", 0, "entity"), field("amount", 8, "u32")]},
                 "output": value},
            ],
        })
    );
    let locks = common::workspace().join("examples/hot-counter/api");
    luna_app::testing::check_api_locks(make, "counter", &locks).unwrap();
}
