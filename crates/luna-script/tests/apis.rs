//! API tables from scripts: scripts call the tables other modules provide through generated
//! wrappers, provide tables Rust and scripts call, and capabilities invoke capabilities.

mod common;

use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, Ordering};

use common::*;
use luna_abi::status;
use luna_app::{ApiCall, Module, ModuleContext, ModuleError, ModuleManifest, ModuleState};
use luna_ecs::{Stage, World};
use serde_json::json;

luna_ecs::component! {
    #[derive(Default)]
    pub struct Number { pub value: u32 }
}

const MATH: &str = r#"{
  "api": {"name": "t.math.v1", "minor": 0},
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

/// Provides `t.math.v1`: `double` from any chunk, `add` (to a running total) exclusively.
struct Math;

impl Module for Math {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new("t.math", "1.0.0").provides_api("t.math.v1", 0)
    }
    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        let total = AtomicU32::new(0);
        ctx.provide_api(MATH, move |call: &mut ApiCall| {
            let Ok(n) = call.input::<Number>() else {
                return status::INVALID;
            };
            let value = match call.entry {
                0 => n.value * 2,
                _ => total.fetch_add(n.value, Ordering::Relaxed) + n.value,
            };
            call.output(&Number { value })
        })
    }
}

const USES_MATH: &str = "[uses]\napis = [{ name = \"t.math.v1\", minor = 0 }]\n";

#[test]
fn a_script_calls_a_chunk_entry_from_a_chunk_and_an_exclusive_one_from_a_capability() {
    let mut app = app();
    app.add_module(Math).unwrap();
    script(
        &mut app,
        "t.calc",
        USES_MATH,
        r#"
        import { api, capability, component, system, u32 } from "luna";
        const N = component("t.calc::N", { value: u32 });
        export function load() {
          const math = api.use("t.math.v1");
          system({ name: "t.calc.double", query: { write: [N] }, run(chunk) {
            const n = chunk.write(N);
            for (let i = 0; i < chunk.len; i++) n.setValue(i, math.double({ value: n.value(i) }).value);
          }});
          capability({ id: "calc.add", effects: "mutating", summary: "Adds to the total.", args: { value: "integer" } },
            (cx, { value }) => cx.api("t.math.v1").add({ value }));
        }
        "#,
    )
    .unwrap();
    let e = spawn(&mut app, &[("t.calc::N", &3u32.to_ne_bytes())]);

    app.update();
    app.update();

    assert_eq!(u32_of(&app, e, "t.calc::N"), Some(12));
    assert_eq!(
        app.invoke("calc.add", json!({ "value": 5 })),
        Ok(json!({ "value": 5 }))
    );
    assert_eq!(
        app.invoke("calc.add", json!({ "value": 2 })),
        Ok(json!({ "value": 7 }))
    );
}

#[test]
fn an_exclusive_entry_from_a_chunk_is_wrong_phase() {
    let mut app = app();
    app.add_module(Math).unwrap();
    script(
        &mut app,
        "t.calc",
        USES_MATH,
        r#"
        import { api, component, system, u32 } from "luna";
        const N = component("t.calc::N", { value: u32 });
        export function load() {
          const math = api.use("t.math.v1");
          system({ name: "t.calc.add", query: { read: [N] }, run(chunk) {
            for (let i = 0; i < chunk.len; i++) math.add({ value: 1 });
          }});
        }
        "#,
    )
    .unwrap();
    spawn(&mut app, &[("t.calc::N", &[0; 4])]);

    app.update();

    assert_eq!(state(&app, "t.calc"), Some(ModuleState::Faulted));
    let error = error(&mut app, "t.calc");
    assert!(
        error.starts_with("WRONG_PHASE: ")
            && error.contains("`t.math.v1.add` is an exclusive entry"),
        "{error}"
    );
}

#[test]
fn a_table_the_manifest_does_not_use_is_denied_at_load() {
    let mut app = app();
    app.add_module(Math).unwrap();
    let r = script(
        &mut app,
        "t.calc",
        "",
        r#"import { api } from "luna"; export function load() { api.use("t.math.v1"); }"#,
    );
    let why = r.unwrap_err().to_string();
    assert!(why.contains("does not list API `t.math.v1`"), "{why}");
}

#[test]
fn a_script_calls_a_native_modules_api() {
    let mut app = app();
    app.load_hot_module(counter_library("script_calls_native"))
        .unwrap();
    script(
        &mut app,
        "t.watch",
        "[uses]\napis = [{ name = \"counter.v1\", minor = 0 }]\n",
        r#"
        import { api, capability, component, entity, system, u32 } from "luna";
        import { counter, Counter } from "counter";
        const Watch = component("t.watch::Watch", { of: entity, seen: u32 });
        export function load() {
          const c = api.use(counter);
          // What the chunk entry reads of the World, the calling system declares.
          system({ name: "t.watch.look", query: { write: [Watch] }, reads: [Counter], run(chunk) {
            const w = chunk.write(Watch);
            for (let i = 0; i < chunk.len; i++) w.setSeen(i, c.value({ entity: w.of(i) }).value);
          }});
          capability({ id: "watch.add", effects: "mutating", summary: "Adds to a counter.",
            args: { entity: "entity", amount: "integer" } },
            (cx, { entity, amount }) => cx.api(counter).add({ entity, amount }));
        }
        "#,
    )
    .unwrap();
    let counted = spawn(&mut app, &[("counter::Counter", &5u32.to_ne_bytes())]);
    let watch = spawn(
        &mut app,
        &[(
            "t.watch::Watch",
            &[counted.to_bits().to_ne_bytes(), [0; 8]].concat(),
        )],
    );

    app.update();

    let now = u32_of(&app, counted, "counter::Counter").unwrap();
    assert!(now > 5, "the counter counted");
    assert_eq!(
        read(&app, watch, "t.watch::Watch").unwrap()[8..12],
        now.to_ne_bytes()
    );
    let added = app.invoke(
        "watch.add",
        json!({ "entity": counted.to_bits(), "amount": 10 }),
    );
    assert_eq!(added, Ok(json!({ "value": now + 10 })));
    assert_eq!(u32_of(&app, counted, "counter::Counter"), Some(now + 10));
}

const BOOM: &str = r#"{
  "api": {"name": "t.boom.v1", "minor": 0},
  "functions": [
    {"name": "poke", "since": 0, "thread": "chunk",
     "input": {"name": "Number", "size": 4, "align": 4,
               "fields": [{"name": "value", "offset": 0, "kind": "u32", "count": 1}]},
     "output": {"name": "Number", "size": 4, "align": 4,
                "fields": [{"name": "value", "offset": 0, "kind": "u32", "count": 1}]}}
  ]
}"#;

luna_app::api_facade! {
    mod boom = "t.boom.v1" {
        0 => fn poke(Number) -> Number;
    }
}

static POKE: AtomicU32 = AtomicU32::new(0);
static POKED: Mutex<Vec<Result<Number, i32>>> = Mutex::new(Vec::new());

/// Pokes `t.boom.v1` with `POKE` every update and keeps the results.
struct Poker;

impl Module for Poker {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new("t.poker", "1.0.0").uses_api("t.boom.v1", 0)
    }
    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        let api = ctx.api("t.boom.v1")?;
        ctx.add_system(Stage::Update, "t.poker.poke", move |w: &mut World| {
            let input = Number {
                value: POKE.load(Ordering::Relaxed),
            };
            POKED.lock().unwrap().push(boom::poke(&api, &*w, &input));
        });
        Ok(())
    }
}

#[test]
fn the_provider_script_faulting_suspends_its_users() {
    let mut app = app();
    script_with(
        &mut app,
        "t.boom",
        "[provides]\napis = [{ name = \"t.boom.v1\", minor = 0 }]\n",
        r#"
        import { api } from "luna";
        export function load() {
          api.provide("t.boom.v1", {
            poke(cx, { value }) {
              if (value === 13) throw new Error("unlucky");
              return { value: value + 1 };
            },
          });
        }
        "#,
        &[("api/t.boom.v1.json", BOOM)],
    )
    .unwrap();
    app.add_module(Poker).unwrap();
    script(
        &mut app,
        "t.also",
        "[uses]\napis = [{ name = \"t.boom.v1\", minor = 0 }]\n",
        r#"import { api } from "luna"; export function load() { api.use("t.boom.v1"); }"#,
    )
    .unwrap();

    POKE.store(1, Ordering::Relaxed);
    app.update();
    assert_eq!(POKED.lock().unwrap().pop(), Some(Ok(Number { value: 2 })));

    POKE.store(13, Ordering::Relaxed);
    app.update();
    assert_eq!(POKED.lock().unwrap().pop(), Some(Err(status::PANIC)));
    assert_eq!(state(&app, "t.boom"), Some(ModuleState::Faulted));
    assert_eq!(state(&app, "t.poker"), Some(ModuleState::Suspended));
    assert_eq!(state(&app, "t.also"), Some(ModuleState::Suspended));
    let error = error(&mut app, "t.boom");
    assert!(error.starts_with("PANIC: Error: unlucky"), "{error}");
}

#[test]
fn a_provided_table_needs_its_description_beside_the_manifest() {
    let mut app = app();
    let r = script(
        &mut app,
        "t.boom",
        "[provides]\napis = [{ name = \"t.boom.v1\", minor = 0 }]\n",
        r#"import { api } from "luna"; export function load() { api.provide("t.boom.v1", {}); }"#,
    );
    let why = r.unwrap_err().to_string();
    assert!(why.contains("api/t.boom.v1.json"), "{why}");
}

#[test]
fn a_capability_invokes_capabilities_its_grants_open() {
    let mut app = app();
    script(
        &mut app,
        "t.inv",
        "[grants]\ninvoke = [\"script\", \"inv\"]\n",
        r#"
        import { capability } from "luna";
        export function load() {
          capability({ id: "inv.scripts.get", effects: "read_only", summary: "Counts script modules." },
            (cx) => ({ count: cx.invoke("script.list").scripts.length }));
          capability({ id: "inv.modules.get", effects: "read_only", summary: "Lists modules." },
            (cx) => cx.invoke("module.list"));
          capability({ id: "inv.again.get", effects: "read_only", summary: "Calls itself." },
            (cx) => cx.invoke("inv.scripts.get"));
        }
        "#,
    )
    .unwrap();

    assert_eq!(
        app.invoke("inv.scripts.get", json!({})),
        Ok(json!({ "count": 1 }))
    );
    let denied = app.invoke("inv.modules.get", json!({})).unwrap_err();
    assert_eq!(denied.status(), status::DENIED, "{denied:?}");
    assert!(denied.message().contains("grants.invoke"), "{denied:?}");
    let again = app.invoke("inv.again.get", json!({})).unwrap_err();
    assert_eq!(again.status(), status::WRONG_PHASE, "{again:?}");
    assert_eq!(state(&app, "t.inv"), Some(ModuleState::Enabled));
}
