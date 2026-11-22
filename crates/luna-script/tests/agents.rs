//! `script.eval`: an agent's JavaScript runs at the invoke boundary in a fresh sandboxed
//! context, with the Registry, every API table and every capability.

mod common;

use std::sync::atomic::{AtomicU32, Ordering};

use common::*;
use luna_abi::status;
use luna_app::{
    ApiCall, App, CapError, CapabilityDesc, Effects, Module, ModuleContext, ModuleError,
    ModuleManifest,
};
use serde_json::{Value, json};

luna_ecs::component! {
    #[derive(Default)]
    pub struct Number { pub value: u32 }
}

const MATH: &str = r#"{
  "api": {"name": "t.math.v1", "minor": 0},
  "functions": [
    {"name": "add", "since": 0, "thread": "exclusive",
     "input": {"name": "Number", "size": 4, "align": 4,
               "fields": [{"name": "value", "offset": 0, "kind": "u32", "count": 1}]},
     "output": {"name": "Number", "size": 4, "align": 4,
                "fields": [{"name": "value", "offset": 0, "kind": "u32", "count": 1}]}}
  ]
}"#;

/// Provides `t.math.v1`, whose exclusive `add` adds to a running total, and the mutating
/// capability `math.set`.
struct Math;

impl Module for Math {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new("t.math", "1.0.0").provides_api("t.math.v1", 0)
    }
    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        ctx.capability(
            CapabilityDesc::new("math.set", Effects::Mutating),
            |_, _| Ok(json!(true)),
        )?;
        let total = AtomicU32::new(0);
        ctx.provide(
            luna_app::ApiDesc::parse(MATH).map_err(ModuleError::Failed)?,
            move |call: &mut ApiCall| {
                let Ok(n) = call.input::<Number>() else {
                    return status::INVALID;
                };
                let value = total.fetch_add(n.value, Ordering::Relaxed) + n.value;
                call.output(&Number { value })
            },
        )
    }
}

/// Runs `code` through `script.eval` with the other arguments `more`.
fn eval_with(app: &mut App, code: &str, more: Value) -> Result<Value, CapError> {
    let mut args = json!({ "code": code });
    args.as_object_mut()
        .unwrap()
        .extend(more.as_object().unwrap().clone());
    app.invoke("script.eval", args)
}

fn eval(app: &mut App, code: &str) -> Result<Value, CapError> {
    eval_with(app, code, json!({}))
}

/// Script module `t.data` with an input `N`, an output `Out` and a managed `Man`.
fn data_module(app: &mut App, name: &str) {
    script(
        app,
        name,
        "",
        &format!(
            r#"
            import {{ component, u32 }} from "luna";
            export const N = component("{name}::N", {{ value: u32 }});
            export const Out = component("{name}::Out", {{ value: u32 }}, {{ flags: ["output"] }});
            export const Man = component("{name}::Man", {{ value: u32 }}, {{ flags: ["managed"] }});
            "#
        ),
    )
    .unwrap();
}

#[test]
fn eval_is_denied_until_script_settings_enable_it() {
    let mut app = app();

    let denied = eval(&mut app, "return 1").unwrap_err();
    assert_eq!(denied.status(), status::DENIED, "{denied}");
    assert!(denied.message().contains("eval"), "{denied}");

    enable_eval(&mut app);
    assert_eq!(
        eval(&mut app, "return 1"),
        Ok(json!({ "value": 1, "logs": [] }))
    );
}

#[test]
fn eval_passes_json_arguments_to_the_same_code() {
    let mut app = eval_app();
    let code = "return [args.count + 2, args.text];";
    let first = json!({ "args": { "count": 1, "text": "line\n\"); throw 'outside';" } });
    let second = json!({ "args": { "count": 5, "text": "second" } });
    assert_eq!(
        eval_with(&mut app, code, first).unwrap()["value"],
        json!([3, "line\n\"); throw 'outside';"])
    );
    assert_eq!(
        eval_with(&mut app, code, second).unwrap()["value"],
        json!([7, "second"])
    );
}

#[test]
fn eval_runs_a_serialized_function_with_luna_and_args() {
    let mut app = eval_app();
    for code in [
        "(luna, { cap }) => luna.invoke(cap).symbols.length",
        "function (luna, { cap }) { return luna.invoke(cap).symbols.length; }",
        "(function count(luna, { cap }) { return luna.invoke(cap).symbols.length; })",
    ] {
        let n = app.registry.symbols().count();
        assert_eq!(
            eval_with(
                &mut app,
                code,
                json!({ "args": { "cap": "ecs.symbol.list" } })
            )
            .unwrap()["value"],
            n
        );
    }
}

#[test]
fn eval_leaves_a_named_function_declaration_uncalled() {
    let mut app = eval_app();
    let out = eval(&mut app, "function helper() { throw new Error('called'); }").unwrap();
    assert_eq!(out["value"], Value::Null);
}

#[test]
fn eval_reflects_the_components_of_an_existing_entity_by_name() {
    let mut app = eval_app();
    data_module(&mut app, "t.foreign");
    let e = spawn(
        &mut app,
        &[
            ("t.foreign::N", &7u32.to_ne_bytes()),
            ("t.foreign::Out", &9u32.to_ne_bytes()),
        ],
    );
    let code = r#"
        const { registry: r } = luna;
        const names = r.components(args.entity).sort();
        const handle = r.handle(args.component);
        return { names, value: r.get(args.entity, handle).value, field: handle.desc.fields[0].name };
    "#;
    let out = eval_with(
        &mut app,
        code,
        json!({
            "args": { "entity": e.to_bits(), "component": "t.foreign::N" }
        }),
    )
    .unwrap();
    assert_eq!(
        out["value"],
        json!({
            "names": ["t.foreign::N", "t.foreign::Out"], "value": 7, "field": "value",
        })
    );
}

#[test]
fn a_reads_all_system_runs_once_and_reads_data_registered_after_it() {
    let mut app = eval_app();
    script(
        &mut app,
        "t.reader",
        "",
        r#"
        import { capability, system } from "luna";
        let runs = 0, result;
        export function load() {
          system({ name: "t.reader.run", readsAll: true, run(cx) {
            runs++;
            const r = cx.registry;
            const handle = r.handle("t.data::N");
            const [e] = r.query(handle);
            const events = r.events("t.data::Signal");
            result = [
              r.components(e).includes(handle.name), r.get(e, handle).value,
              r.blob(e, "t.data.bytes")[0], events.code(0),
              r.singleton("luna.core") > 0,
            ];
          }});
          capability({ id: "reader.get", effects: "read_only" }, () => ({ runs, result }));
        }
    "#,
    )
    .unwrap();
    script(
        &mut app,
        "t.data",
        "",
        r#"
        import { component, channel, blob, system, u32 } from "luna";
        const N = component("t.data::N", { value: u32 });
        const Signal = channel("t.data::Signal", { code: u32 });
        const Bytes = blob("t.data.bytes");
        export function load() {
          system({ name: "t.data.write", stage: "pre_update", writes: [N],
            blobWrites: [Bytes], sends: [Signal], run(cx) {
              const e = cx.commands.spawn([[N, { value: 7 }]]);
              cx.commands.setBlob(e, Bytes, new Uint8Array([42]));
              cx.send(Signal, { code: 3 });
            }
          });
        }
    "#,
    )
    .unwrap();

    app.update();
    assert_eq!(
        app.invoke("reader.get", json!({})).unwrap(),
        json!({ "runs": 1, "result": [true, 7, 42, 3, true] })
    );
    let schedule = app.invoke("schedule.list", json!({})).unwrap();
    let reader = schedule["stages"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|stage| stage["systems"].as_array().unwrap())
        .find(|system| system["name"] == "t.reader.run")
        .unwrap();
    assert_eq!(reader["access"]["reads_all"], true);
    assert_eq!(reader["exclusive"], false);
}

#[test]
fn scripts_receive_their_tagged_invocations_at_the_next_frame() {
    let mut app = eval_app();
    script(
        &mut app,
        "t.reader",
        "",
        r#"
        import { capability, system, fromUtf8 } from "luna";
        const tags = [], values = [];
        let done = false;
        export function load() {
          system({ name: "t.reader.ask", readsAll: true, run(cx) {
            if (done) return;
            done = true;
            tags.push(cx.invoke("script.eval", { code: "return args + 1", args: 5 }));
          }});
          system({ name: "t.reader.chunk", run(cx) {
            if (tags.length !== 1) return;
            tags.push(cx.invoke("script.eval", { code: "return args + 1", args: 8 }));
          }});
          system({ name: "t.reader.collect", stage: "first", readsAll: true, run(cx) {
            const events = cx.registry.events("luna-app::InvokeResult");
            for (let i = 0; i < events.len; i++) {
              if (!tags.includes(events.tag(i))) continue;
              if (events.status(i) !== 0) throw new Error(fromUtf8(events.payload(i)));
              values.push(JSON.parse(fromUtf8(events.payload(i))).value);
            }
          }});
          capability({ id: "reader.values", effects: "read_only" }, () => values);
        }
    "#,
    )
    .unwrap();
    app.update();
    assert_eq!(app.invoke("reader.values", json!({})).unwrap(), json!([]));
    app.update();
    assert_eq!(
        app.invoke("reader.values", json!({})).unwrap(),
        json!([6, 9])
    );
}

#[test]
fn eval_spawns_reads_back_and_returns_json() {
    let mut app = eval_app();
    app.add_module(luna_scene::SceneModule).unwrap();

    let out = eval(
        &mut app,
        r#"
        import { Transform } from "luna.scene";
        const e = luna.registry.spawn([[Transform, { translation: [1, 2, 3] }]]);
        luna.registry.set(e, Transform, { scale: [2, 2, 2] });
        console.log("spawned", e);
        console.warn({ big: 5n > 4n });
        await Promise.resolve();
        return { e, t: luna.registry.get(e, Transform), found: luna.registry.query(Transform).includes(e), big: 5n };
        "#,
    )
    .unwrap();

    let value = &out["value"];
    let e = luna_ecs::Entity::from_bits(value["e"].as_u64().unwrap()).unwrap();
    assert_eq!(value["t"]["translation"], json!([1, 2, 3]));
    assert_eq!(value["t"]["scale"], json!([2, 2, 2]));
    assert_eq!(value["found"], true);
    assert_eq!(value["big"], "5");
    assert_eq!(
        out["logs"],
        json!([format!("spawned {}", value["e"]), "warn: {\"big\":true}"])
    );
    let t = app.registry.get::<luna_scene::Transform>(e).unwrap();
    assert_eq!((t.translation, t.scale), ([1.0, 2.0, 3.0], [2.0; 3]));
}

#[test]
fn eval_imports_the_current_layout_after_a_component_migrates() {
    let mut app = eval_app();
    data_module(&mut app, "t.data");
    let entity = spawn(&mut app, &[("t.data::N", &7u32.to_ne_bytes())]);
    let code = r#"
        import { N } from "t.data";
        return luna.registry.get(args.entity, N);
    "#;
    let args = json!({ "args": { "entity": entity.to_bits() } });
    let first = eval_with(&mut app, code, args.clone()).unwrap();
    assert_eq!(first["value"], json!({ "value": 7 }));

    let descriptor = json!({
        "name": "t.data::N", "align": 4, "size": 8,
        "fields": [
            { "name": "extra", "kind": "u32", "offset": 0, "count": 1 },
            { "name": "value", "kind": "u32", "offset": 4, "count": 1 }
        ]
    });
    let descriptor = luna_app::reflect::parse_descriptor(&descriptor).unwrap();
    app.registry.migrate_component(descriptor).unwrap();

    let next = eval_with(&mut app, code, args).unwrap();
    assert_eq!(next["value"], json!({ "value": 7, "extra": 0 }));
}

#[test]
fn eval_imports_named_exports_and_full_contract_namespaces() {
    let mut app = eval_app();
    data_module(&mut app, "t.data");
    let named = eval(
        &mut app,
        r#"
        import { N as Input } from "t.data";
        import { Out } from "t.data";
        return [Input.name, Out.name];
    "#,
    )
    .unwrap();
    assert_eq!(named["value"], json!(["t.data::N", "t.data::Out"]));
    let namespace = eval(
        &mut app,
        r#"
        import * as Data from "t.data";
        return Object.keys(Data);
    "#,
    )
    .unwrap();
    assert_eq!(namespace["value"], json!(["Man", "N", "Out"]));
}

#[test]
fn eval_calls_an_api_table_and_a_capability() {
    let mut app = eval_app();
    app.add_module(Math).unwrap();

    let out = eval(
        &mut app,
        r#"
        const math = luna.api("t.math.v1");
        const first = math.add({ value: 5 }).value;
        const second = math.add({ value: 2 }).value;
        const settings = luna.invoke("script.list", {});
        return [first, second, settings.scripts.length];
        "#,
    );

    assert_eq!(out, Ok(json!({ "value": [5, 7, 0], "logs": [] })));
    let missing = eval(&mut app, r#"luna.api("t.nothing.v1")"#).unwrap_err();
    assert_eq!(missing.status(), status::NOT_FOUND, "{missing}");
}

#[test]
fn eval_turns_text_into_utf8_bytes_and_back() {
    let mut app = eval_app();

    let out = eval(
        &mut app,
        r#"
        import { utf8, fromUtf8 } from "luna";
        const bytes = utf8("añ月🌙");
        return { bytes: Array.from(bytes), text: fromUtf8(bytes) };
        "#,
    );

    let bytes = [0x61, 0xc3, 0xb1, 0xe6, 0x9c, 0x88, 0xf0, 0x9f, 0x8c, 0x99];
    assert_eq!(
        out.unwrap()["value"],
        json!({ "bytes": bytes, "text": "añ月🌙" })
    );
}

#[test]
fn eval_cannot_call_eval() {
    let mut app = eval_app();

    let r = eval(
        &mut app,
        r#"return luna.invoke("script.eval", { code: "return 1" });"#,
    );

    let e = r.unwrap_err();
    assert_eq!(e.status(), status::DENIED, "{e}");
    assert!(e.message().contains("does not invoke `script.eval`"), "{e}");
}

#[test]
fn eval_enables_a_disabled_module() {
    let mut app = eval_app();
    app.add_module(Math).unwrap();
    app.disable_module("t.math").unwrap();

    eval(
        &mut app,
        r#"luna.invoke("module.enable", { name: "t.math" });"#,
    )
    .unwrap();

    assert_eq!(
        app.module_state("t.math"),
        Some(luna_app::ModuleState::Enabled)
    );
}

#[test]
fn eval_restores_a_registry_snapshot() {
    let mut app = eval_app();
    data_module(&mut app, "t.data");
    let e = spawn(&mut app, &[("t.data::N", &7u32.to_ne_bytes())]);

    let value = eval(
        &mut app,
        &format!(
            r#"import {{ N }} from "t.data";
               const saved = luna.invoke("ecs.snapshot.save");
               luna.registry.set({e}, N, {{ value: 9 }});
               luna.invoke("ecs.snapshot.restore", saved);
               return luna.registry.get({e}, N).value;"#,
            e = e.to_bits()
        ),
    )
    .unwrap();

    assert_eq!(value["value"], 7);
    assert_eq!(u32_of(&app, e, "t.data::N"), Some(7));
}

#[test]
fn eval_writes_outputs_and_respects_managed_components() {
    let mut app = eval_app();
    data_module(&mut app, "t.data");
    let out = eval(
        &mut app,
        r#"import { Out } from "t.data";
           return luna.registry.spawn([[Out, { value: 9 }]]);"#,
    )
    .unwrap();
    let e = luna_ecs::Entity::from_bits(out["value"].as_u64().unwrap()).unwrap();
    assert_eq!(u32_of(&app, e, "t.data::Out"), Some(9));

    let r = eval(
        &mut app,
        &format!(
            r#"import {{ Man }} from "t.data"; luna.registry.insert({}, Man, {{ value: 1 }});"#,
            e.to_bits()
        ),
    )
    .unwrap_err();
    assert_eq!(r.status(), status::DENIED, "{r}");
}

#[test]
fn eval_repairs_the_data_of_a_module_that_is_not_running() {
    let mut app = eval_app();
    data_module(&mut app, "t.data");
    let e = spawn(&mut app, &[("t.data::N", &1u32.to_ne_bytes())]);
    app.disable_module("t.data").unwrap();

    let code = format!(
        r#"import {{ N }} from "t.data"; luna.registry.set({}, N, {{ value: 7 }});"#,
        e.to_bits()
    );
    let wrote = eval(&mut app, &code);
    assert!(wrote.is_ok(), "{wrote:?}");
    assert_eq!(u32_of(&app, e, "t.data::N"), Some(7));
}

#[test]
fn eval_can_turn_itself_off_in_script_settings() {
    let mut app = eval_app();
    eval(
        &mut app,
        r#"import { ScriptSettings } from "luna.script";
           luna.registry.set(luna.registry.singleton("luna.script"), ScriptSettings, { eval: 0 });"#,
    )
    .unwrap();

    let r = eval(&mut app, "return 2").unwrap_err();
    assert_eq!(r.status(), status::DENIED, "{r}");
}

#[test]
fn a_looping_eval_ends_with_limit_and_keeps_earlier_writes() {
    let mut app = eval_app();
    data_module(&mut app, "t.data");
    let e = spawn(&mut app, &[("t.data::N", &[0; 4])]);
    let bits = e.to_bits();

    let r = eval_with(
        &mut app,
        &format!(
            r#"import {{ N }} from "t.data";
               luna.registry.set({bits}, N, {{ value: 7 }});
               await Promise.resolve();
               for (;;) {{}}"#
        ),
        json!({ "timeout_ms": 100 }),
    );

    let r = r.unwrap_err();
    assert_eq!(r.status(), status::LIMIT, "{r}");
    assert!(r.message().contains("100 ms"), "{r}");
    assert_eq!(u32_of(&app, e, "t.data::N"), Some(7));
    assert_eq!(eval(&mut app, "return 3").unwrap()["value"], 3);
}

#[test]
fn an_eval_error_names_its_line() {
    let mut app = eval_app();

    let r = eval(&mut app, "const a = 1;\nthrow new Error(\"no \" + a);").unwrap_err();

    assert_eq!(r.status(), status::PANIC, "{r}");
    assert!(r.message().contains("Error: no 1"), "{r}");
    assert!(r.message().contains("eval.js:2:7"), "{r}");
    let r = eval(&mut app, "return luna.registry.get(1, 2)").unwrap_err();
    assert_eq!(r.status(), status::INVALID, "{r}");
}

#[test]
fn script_eval_runs_javascript() {
    let mut app = eval_app();
    let code = "const twice = (x) => 2 * x;\nreturn [twice(2), typeof luna.registry];";
    let out = eval(&mut app, code).unwrap();
    assert_eq!(out["value"], json!([4, "object"]));
    // `lang` is no argument: it is not read.
    let out = eval_with(&mut app, "return 1;", json!({ "lang": "ts" })).unwrap();
    assert_eq!(out["value"], 1);
}

#[test]
fn each_eval_starts_with_fresh_globals_and_prototypes() {
    let mut app = eval_app();
    let code = r#"
        if (args.write) {
            globalThis.marker = 1;
            Object.prototype.marker = 2;
        }
        return [globalThis.marker ?? null, ({}).marker ?? null];
    "#;
    let first = eval_with(&mut app, code, json!({ "args": { "write": true } })).unwrap();
    assert_eq!(first["value"], json!([1, 2]));
    let second = eval_with(&mut app, code, json!({ "args": { "write": false } })).unwrap();
    assert_eq!(second["value"], json!([null, null]));
}

#[test]
fn eval_disables_clocks_and_shared_memory_globals() {
    let mut app = eval_app();
    let code = r#"
        return args.map(name => {
            try { return typeof globalThis[name]; }
            catch (e) { return e.name; }
        });
    "#;
    let names = [
        "Date",
        "Temporal",
        "performance",
        "Atomics",
        "SharedArrayBuffer",
    ];
    let out = eval_with(&mut app, code, json!({ "args": names })).unwrap();
    assert_eq!(out["value"], json!(vec!["ReferenceError"; names.len()]));
}

#[test]
fn a_failed_eval_leaves_no_microtasks_for_the_next_eval() {
    let mut app = eval_app();
    data_module(&mut app, "t.data");
    let entity = spawn(&mut app, &[("t.data::N", &[0; 4])]);
    let code = r#"
        import { N } from "t.data";
        throw {
            name: "Error",
            get message() {
                Promise.resolve().then(() => luna.registry.set(args.entity, N, { value: 9 }));
                return "thrown";
            }
        };
    "#;
    let failure = eval_with(
        &mut app,
        code,
        json!({ "args": { "entity": entity.to_bits() } }),
    )
    .unwrap_err();
    assert_eq!(failure.status(), status::PANIC, "{failure}");
    assert_eq!(eval(&mut app, "return 1").unwrap()["value"], 1);
    assert_eq!(u32_of(&app, entity, "t.data::N"), Some(0));
}

#[test]
fn script_eval_with_typescript_syntax_is_a_syntax_error() {
    let mut app = eval_app();
    let r = eval(&mut app, "\nlet a: number = 1;\nreturn a;").unwrap_err();
    assert_eq!(r.status(), status::INVALID, "{r}");
    assert!(
        r.message().contains("SyntaxError") && r.message().contains("eval.js:2:6"),
        "{r}"
    );
}

#[test]
fn an_eval_s_positions_are_exact_on_its_first_line() {
    let mut app = eval_app();
    let r = eval(&mut app, "let a = 1; throw new Error(\"at \" + a);").unwrap_err();
    assert!(r.message().contains("eval.js:1:18"), "{r}");
    let r = eval(&mut app, "import { N } from \"t.none\"; return 1;").unwrap_err();
    assert_eq!(r.status(), status::INVALID, "{r}");
    let r = eval(&mut app, "let a = 1; let a = 2;").unwrap_err();
    assert!(r.message().contains("eval.js:1:16"), "{r}");
}

#[test]
fn javascript_evals_keep_the_first_1000_log_lines() {
    let mut app = eval_app();

    let out = eval_with(
        &mut app,
        "for (let i = 0; i < 1500; i++) console.log(i); return 'done';",
        json!({}),
    )
    .unwrap();

    let logs = out["logs"].as_array().unwrap();
    assert_eq!((logs.len(), &logs[999]), (1000, &json!("999")));
    assert_eq!(out["value"], "done");
}

#[test]
fn script_eval_requires_positive_deadlines() {
    let mut app = eval_app();
    for timeout in [json!(0), json!(-1), json!(1.5), json!("1")] {
        let r = eval_with(&mut app, "return 1", json!({ "timeout_ms": timeout })).unwrap_err();
        assert_eq!(r.status(), status::INVALID, "{r}");
        assert!(r.message().contains("`timeout_ms`"), "{r}");
    }
}

#[test]
fn script_eval_awaits_and_reads_its_earlier_writes() {
    let mut app = eval_app();
    data_module(&mut app, "t.a");
    let e = spawn(&mut app, &[("t.a::N", &[0; 4])]);
    let bits = e.to_bits();

    let out = eval(
        &mut app,
        &format!(
            r#"import {{ N }} from "t.a";
               luna.registry.set({bits}, N, {{ value: 5 }});
               console.log("set", 5);
               await Promise.resolve();
               return {{ read: luna.registry.get({bits}, N).value }};"#
        ),
    )
    .unwrap();
    assert_eq!(out, json!({ "value": { "read": 5 }, "logs": ["set 5"] }));
    assert_eq!(u32_of(&app, e, "t.a::N"), Some(5));
}

#[test]
fn an_eval_workload_that_exceeds_its_heap_returns_limit() {
    let mut app = eval_app();
    let code = "return Array.from({ length: 32 }, (_, page) => Array(128000).fill(page + 0.5));";
    let r = eval_with(&mut app, code, json!({ "memory_mb": 8 })).unwrap_err();
    assert_eq!(r.status(), status::LIMIT, "{r}");
    assert!(r.message().contains("out of memory"), "{r}");
    assert_eq!(eval(&mut app, "return 3").unwrap()["value"], 3);
}

#[test]
fn an_eval_recovers_after_exceeding_its_default_heap_limit() {
    let mut app = eval_app();
    assert_eq!(eval(&mut app, "return 1").unwrap()["value"], 1);
    let code = "return Array.from({ length: 128 }, (_, page) => Array(128000).fill(page + 0.5));";
    let r = eval(&mut app, code).unwrap_err();
    assert_eq!(r.status(), status::LIMIT, "{r}");
    assert!(r.message().contains("64 MiB"), "{r}");
    assert_eq!(eval(&mut app, "return 3").unwrap()["value"], 3);
}

#[test]
fn an_eval_that_throws_an_object_whose_message_runs_away_is_limit() {
    let mut app = eval_app();
    let code = "throw { name: 'X', get message() { for (;;) {} } };";
    let r = eval_with(&mut app, code, json!({ "timeout_ms": 100 })).unwrap_err();
    assert_eq!(r.status(), status::LIMIT, "{r}");
}

#[test]
fn an_import_between_statements_keeps_where_each_ends() {
    let mut app = eval_app();
    let code = "const v = \"abc\"\nimport { utf8 } from \"luna\"\n[0]\nreturn v";
    assert_eq!(eval(&mut app, code).unwrap()["value"], "abc");
    let code = "let a = 1\nimport \"luna\"\n-1\nreturn a";
    assert_eq!(eval(&mut app, code).unwrap()["value"], 1);
}

#[test]
fn eval_code_starting_with_a_hashbang_is_refused_saying_so() {
    let mut app = eval_app();
    let why = eval(&mut app, "#!/usr/bin/env luna\nreturn 1")
        .unwrap_err()
        .to_string();
    assert!(
        why.contains("hashbang") && why.contains("eval code"),
        "{why}"
    );
}

#[test]
fn an_eval_whose_code_takes_more_memory_to_read_than_it_has_hits_a_limit() {
    let mut app = eval_app();
    let code = "(() => 0);".repeat(150_000);
    let why = eval_with(&mut app, &code, json!({ "memory_mb": 1 })).unwrap_err();
    assert!(matches!(why, CapError::Limit(_)), "{why:?}");
    assert!(why.to_string().contains("memory"), "{why}");
}
