//! API tables: a module provides a described table, another uses it through a typed facade,
//! and the host checks thread classes, sizes and that one module provides each name.

use luna_abi::status;
use luna_app::{
    ApiCall, ApiWorld, App, Module, ModuleContext, ModuleError, ModuleManifest, ModuleState,
};
use luna_ecs::{Stage, World};

luna_ecs::component! {
    #[derive(Default)]
    pub struct Number { pub value: u32 }
}

luna_app::api_facade! {
    /// Typed calls into `game.math.v1`.
    pub mod math = "game.math.v1" {
        /// Twice the number.
        0 => fn double(Number) -> Number;
        /// Adds the number to the `game.math` total and returns the new total.
        1 => fn add(Number) -> Number;
    }
}

const MATH: &str = r#"{
  "api": {"name": "game.math.v1", "minor": 0},
  "functions": [
    {"name": "double", "since": 0, "thread": "chunk",
     "input": {"name": "Number", "size": 4, "align": 4,
               "fields": [{"name": "value", "offset": 0, "kind": "u32", "count": 1}]},
     "output": {"name": "Number", "size": 4, "align": 4,
                "fields": [{"name": "value", "offset": 0, "kind": "u32", "count": 1}]}},
    {"name": "add", "since": 0, "thread": "exclusive",
     "input": {"name": "Number", "size": 4, "align": 4,
               "fields": [{"name": "value", "offset": 0, "kind": "u32", "count": 1}]},
     "output": {"name": "Number", "size": 4, "align": 4,
                "fields": [{"name": "value", "offset": 0, "kind": "u32", "count": 1}]}}
  ]
}"#;

struct Total(u32);

/// Provides `game.math.v1` under the name `name`.
struct Math(&'static str);

fn math(call: &mut ApiCall) -> i32 {
    let Ok(n) = call.input::<Number>() else {
        return status::INVALID;
    };
    let value = match call.entry {
        0 => n.value * 2,
        _ => {
            let Some(world) = call.world.write() else {
                return status::WRONG_PHASE;
            };
            let total = &mut world.resource_mut::<Total>().unwrap().0;
            *total += n.value;
            *total
        }
    };
    call.output(&Number { value })
}

impl Module for Math {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new(self.0, "1.0.0").provides_api("game.math.v1", 0)
    }
    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        ctx.world().insert_resource(Total(0));
        ctx.provide_api(MATH, math)
    }
}

struct Doubled(Vec<Result<Number, i32>>);

/// Calls `double` from a system each update and keeps the results.
struct User;

impl Module for User {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new("game.user", "1.0.0").uses_api("game.math.v1", 0)
    }
    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        let api = ctx.api("game.math.v1")?;
        ctx.world().insert_resource(Doubled(Vec::new()));
        ctx.add_system(Stage::Update, "user.double", move |w: &mut World| {
            let r = math::double(&api, &*w, &Number { value: 21 });
            w.resource_mut::<Doubled>().unwrap().0.push(r);
        });
        Ok(())
    }
}

#[test]
fn a_module_calls_another_modules_api_through_its_typed_facade() {
    let mut app = App::new();
    app.add_module(Math("game.math")).unwrap();
    app.add_module(User).unwrap();
    app.update();
    let got = &app.world.resource::<Doubled>().unwrap().0;
    assert_eq!(got, &[Ok(Number { value: 42 })]);
}

#[test]
fn an_exclusive_entry_called_with_a_shared_world_is_a_wrong_phase() {
    let mut app = App::new();
    app.add_module(Math("game.math")).unwrap();
    let api = app.api("game.math.v1").unwrap();
    let one = Number { value: 1 };
    assert_eq!(math::add(&api, &app.world, &one), Err(status::WRONG_PHASE));
    assert_eq!(
        math::add(&api, &mut app.world, &one),
        Ok(Number { value: 1 })
    );
    assert_eq!(
        math::add(&api, &mut app.world, &one),
        Ok(Number { value: 2 })
    );
    assert_eq!(
        math::double(&api, &mut app.world, &one),
        Ok(Number { value: 2 }),
        "a chunk entry may also be called exclusively"
    );
}

#[test]
fn input_and_output_buffers_must_fit_the_described_layouts() {
    let mut app = App::new();
    app.add_module(Math("game.math")).unwrap();
    let api = app.api("game.math.v1").unwrap();
    let call = |entry, input: &[u8], out: &mut [u8]| {
        api.call_raw(entry, ApiWorld::Chunk(&app.world), input, out)
    };
    let mut out = [0u8; 8];
    assert_eq!(call(0, &[1, 0, 0], &mut out), status::INVALID);
    assert_eq!(call(0, &[3, 0, 0, 0], &mut out[..3]), status::INVALID);
    assert_eq!(call(9, &[], &mut out), status::NOT_FOUND);
    assert_eq!(call(0, &[3, 0, 0, 0], &mut out), status::OK);
    assert_eq!(out, [6, 0, 0, 0, 0, 0, 0, 0]);
}

#[test]
fn one_module_provides_a_name_at_a_time_and_another_can_take_over() {
    let mut app = App::new();
    app.add_module(Math("game.math")).unwrap();
    app.add_module(User).unwrap();
    assert_eq!(
        app.add_module(Math("game.math2")).unwrap_err(),
        ModuleError::DuplicateApi {
            api: "game.math.v1".into(),
            owner: "game.math".into(),
        }
    );
    app.disable_module("game.math").unwrap();
    assert_eq!(app.module_state("game.user"), Some(ModuleState::Suspended));
    assert!(app.api("game.math.v1").is_none());
    app.enable_module("game.math2").unwrap();
    assert!(app.api("game.math.v1").is_some());
}

/// Asks for `game.math.v1` without listing it in its manifest.
struct Unlisted;

impl Module for Unlisted {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new("game.unlisted", "1.0.0")
    }
    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        ctx.api("game.math.v1").map(|_| ())
    }
}

#[test]
fn a_module_gets_handles_only_to_apis_its_manifest_uses() {
    let mut app = App::new();
    app.add_module(Math("game.math")).unwrap();
    let err = app.add_module(Unlisted).unwrap_err();
    assert!(err.to_string().contains("does not list"), "{err}");
}

/// Provides `game.math.v1` with an implementation that panics.
struct Panics;

impl Module for Panics {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new("game.panics", "1.0.0").provides_api("game.math.v1", 0)
    }
    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        ctx.provide_api(MATH, |_| panic!("provider bug"))
    }
}

#[test]
fn a_panicking_provider_returns_panic_to_its_caller_and_faults() {
    let mut app = App::new();
    app.add_module(Panics).unwrap();
    let api = app.api("game.math.v1").unwrap();
    let r = math::double(&api, &app.world, &Number { value: 1 });
    assert_eq!(r, Err(status::PANIC));
    let again = math::double(&api, &app.world, &Number { value: 1 });
    assert_eq!(again, Err(status::FAILED));
    app.update();
    assert_eq!(app.module_state("game.panics"), Some(ModuleState::Faulted));
    assert!(app.api("game.math.v1").is_none());
}
