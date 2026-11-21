//! API tables from scripts: scripts call the tables other modules provide through generated
//! wrappers, provide tables Rust and scripts call, and capabilities invoke capabilities.

mod common;

use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, Ordering};

use common::*;
use luna_abi::status;
use luna_app::{ApiCall, Module, ModuleContext, ModuleError, ModuleManifest, ModuleState};
use luna_ecs::{Registry, Stage};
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
        ctx.provide(
            luna_app::ApiDesc::parse(MATH).map_err(ModuleError::Failed)?,
            move |call: &mut ApiCall| {
                let Ok(n) = call.input::<Number>() else {
                    return status::INVALID;
                };
                let value = match call.entry {
                    0 => n.value * 2,
                    _ => total.fetch_add(n.value, Ordering::Relaxed) + n.value,
                };
                call.output(&Number { value })
            },
        )
    }
}

const USES_MATH: &str = "uses.apis = { \"t.math.v1\" = 0 }\n";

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
        "uses.apis = { \"counter.v1\" = 0 }\n",
        r#"
        import { api, capability, component, entity, system, u32 } from "luna";
        import { counter, Counter } from "counter";
        const Watch = component("t.watch::Watch", { of: entity, seen: u32 });
        export function load() {
          const c = api.use(counter);
          // What the chunk entry reads of the Registry, the calling system declares.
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

luna_app::api! {
    mod boom = "t.boom.v1", minor 0 {
        0 => #[since(0)] #[thread(chunk)] fn poke(Number) -> Number;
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
        ctx.add_system(Stage::Update, "t.poker.poke", move |w: &mut Registry| {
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
    script(
        &mut app,
        "t.boom",
        "provides.apis = { \"t.boom.v1\" = 0 }\n",
        r#"
        import { api, record, u32 } from "luna";
        const Number = record("Number", { value: u32 });
        const Boom = api("t.boom.v1", { minor: 0 }, {
          poke: { since: 0, thread: "chunk", input: Number, output: Number },
        });
        export function load() {
          api.provide(Boom, {
            poke(cx, { value }) {
              if (value === 13) throw new Error("unlucky");
              return { value: value + 1 };
            },
          });
        }
        "#,
    )
    .unwrap();
    app.add_module(Poker).unwrap();
    script(
        &mut app,
        "t.also",
        "uses.apis = { \"t.boom.v1\" = 0 }\n",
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

luna_ecs::component! {
    #[derive(Default)]
    pub struct Probe { pub small: u8, pub at: [f32; 3], pub big: f64, pub who: Option<luna_ecs::Entity> }
}

luna_app::api! {
    mod shape = "t.shape.v1", minor 1 {
        0 => #[since(0)] #[thread(chunk)] #[status(OK, NOT_FOUND)] fn look(Probe) -> Number;
        1 => #[since(1)] #[thread(exclusive)] #[deprecated(note = "look instead")]
            fn poke(Number) -> Probe;
    }
}

/// `t.shape.v1` as a script declares it: the records and entries `shape` declares in Rust.
const SHAPE: &str = r#"
  import { api, array, entity, f32, f64, record, u8, u32 } from "luna";
  const Probe = record("luna-script::Probe", { small: u8, at: array(f32, 3), big: f64, who: entity });
  const Number = record("luna-script::Number", { value: u32 });
  const Shape = api("t.shape.v1", { minor: 1 }, {
    look: { since: 0, thread: "chunk", status: ["OK", "NOT_FOUND"], input: Probe, output: Number },
    poke: { since: 1, thread: "exclusive", deprecated: "look instead", input: Number, output: Probe },
  });
"#;

const PROVIDES_SHAPE: &str = "provides.apis = { \"t.shape.v1\" = 1 }\n";

#[test]
fn api_and_record_declare_a_table_with_the_description_shape_of_a_rust_table() {
    let mut app = app();
    let js = format!(
        "{SHAPE}export function load() {{ api.provide(Shape, {{ look() {{}}, poke() {{}} }}); }}"
    );
    script(&mut app, "t.shape", PROVIDES_SHAPE, &js).unwrap();

    let provided = app
        .api("t.shape.v1")
        .expect("the script provides the table");
    assert_eq!(provided.description(), shape::table().description());
    let entries = provided.description()["functions"].as_array().unwrap();
    assert!(entries.iter().all(|f| f.get("id").is_none()), "{entries:?}");
}

#[test]
fn record_lays_out_fields_as_component_does() {
    let mut app = app();
    script(
        &mut app,
        "t.lay",
        "provides.apis = { \"t.lay.v1\" = 0 }\n",
        r#"
        import { api, array, bool, component, entity, f32, f64, hint, i16, record, u8, u64 } from "luna";
        const fields = { on: bool, at: array(f32, 3), small: u8, wide: f64, tilt: i16,
                         who: entity, mass: hint(f32, { unit: "kg" }), big: u64 };
        const C = component("t.lay::Laid", fields);
        const R = record("t.lay::Laid", fields);
        const Lay = api("t.lay.v1", { minor: 0 }, {
          lay: { since: 0, thread: "chunk", input: R, output: R },
        });
        export function load() { api.provide(Lay, { lay() {} }); }
        "#,
    )
    .unwrap();

    let desc = app
        .registry
        .component_desc(id(&app, "t.lay::Laid"))
        .unwrap();
    let mut component = luna_app::reflect::describe(desc);
    for f in component["fields"].as_array_mut().unwrap() {
        f.as_object_mut().unwrap().remove("hint");
    }
    let table = app.api("t.lay.v1").unwrap();
    assert_eq!(table.description()["functions"][0]["input"], component);
    assert_eq!(component["size"], 64, "{component}");
}

#[test]
fn api_provide_takes_the_declared_table_and_checks_the_manifest_lists_it() {
    let provide = |table: &str| {
        format!(
            "{SHAPE}export function load() {{ api.provide({table}, {{ look() {{}}, poke() {{}} }}); }}"
        )
    };
    let mut unlisted_app = app();
    let unlisted = script(&mut unlisted_app, "t.shape", "", &provide("Shape")).unwrap_err();
    assert!(
        unlisted.to_string().contains("provides does not list"),
        "{unlisted}"
    );

    let mut app = app();
    let named = script(
        &mut app,
        "t.shape",
        PROVIDES_SHAPE,
        &provide("\"t.shape.v1\""),
    );
    let why = named.unwrap_err().to_string();
    assert!(why.contains("a table declared with api()"), "{why}");
    assert!(app.api("t.shape.v1").is_none());
}

#[test]
fn jsdoc_on_api_entries_is_not_read_into_the_description() {
    let mut app = app();
    script(
        &mut app,
        "t.doc",
        "provides.apis = { \"t.doc.v1\" = 0 }\n",
        r#"
        import { api, record, u32 } from "luna";
        /** A number. */
        const N = record("t.doc::N", { /** Its value. */ value: u32 });
        /** Doubles numbers. */
        const Doc = api("t.doc.v1", { minor: 0 }, {
          /** Doubles `value`. */
          double: { since: 0, thread: "any", input: N, output: N },
        });
        export function load() {
          api.provide(Doc, { double(cx, { value }) { return { value: value * 2 }; } });
        }
        "#,
    )
    .unwrap();

    let n = json!({ "name": "t.doc::N", "size": 4, "align": 4,
                    "fields": [{ "name": "value", "offset": 0, "kind": "u32", "count": 1 }] });
    assert_eq!(
        app.api("t.doc.v1").unwrap().description(),
        &json!({
            "api": { "name": "t.doc.v1", "minor": 0 },
            "functions": [{ "name": "double", "since": 0, "thread": "any", "input": n, "output": n }],
        })
    );
}

#[test]
fn a_capability_invokes_capabilities_its_grants_open() {
    let mut app = sandboxed_app();
    script(
        &mut app,
        "t.inv",
        "grants.invoke = [\"script\", \"inv\"]\n",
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

#[test]
fn a_sandboxed_module_cannot_invoke_debug_eval() {
    let mut app = sandboxed_app();
    enable_eval(&mut app);
    script(
        &mut app,
        "t.sandbox",
        "grants.invoke = [\"script\"]\n",
        r#"
        import { capability } from "luna";
        export function load() {
          capability({ id: "sandbox.evaluate", effects: "mutating", summary: "Invokes debug eval." },
            (cx) => cx.invoke("script.eval", { code: "return 1" }));
        }
        "#,
    )
    .unwrap();

    let denied = app.invoke("sandbox.evaluate", json!({})).unwrap_err();
    assert_eq!(denied.status(), status::DENIED, "{denied}");
    assert!(denied.message().contains("script.eval"), "{denied}");
}

#[test]
fn a_table_whose_record_field_lies_outside_the_record_is_refused() {
    let mut app = app();
    let forged = script(
        &mut app,
        "t.fg",
        "provides.apis = { \"t.fg.v1\" = 0 }\n",
        r#"
        import { api } from "luna";
        const forged = { name: "t.fg.v1", minor: 0, description: { api: { name: "t.fg.v1", minor: 0 }, functions: [
          { name: "f", since: 0, thread: "any",
            input: { name: "t.fg::In", size: 4, align: 4, fields: [{ name: "a", offset: 4096, kind: "u32", count: 1 }] },
            output: { name: "t.fg::Out", size: 4, align: 4, fields: [{ name: "r", offset: 0, kind: "u32", count: 1 }] } },
        ] } };
        export function load() { api.provide(forged, { f(cx, { a }) { return { r: a }; } }); }
        "#,
    );
    let why = forged.unwrap_err().to_string();
    assert!(why.contains("outside"), "{why}");
    assert!(app.api("t.fg.v1").is_none());
}
