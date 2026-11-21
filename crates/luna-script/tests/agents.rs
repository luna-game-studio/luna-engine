//! `script.eval`: an agent's JavaScript runs at the invoke boundary in a fresh sandboxed
//! context, with the Registry, every API table and the capabilities its grants open.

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
fn eval_is_denied_until_the_policy_allows_it() {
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

    // Even with the area named.
    let r = eval_with(
        &mut app,
        r#"return luna.invoke("script.eval", { code: "return 1" });"#,
        json!({ "grants": { "invoke": ["script"] } }),
    );

    let e = r.unwrap_err();
    assert_eq!(e.status(), status::DENIED, "{e}");
    assert!(e.message().contains("does not invoke `script.eval`"), "{e}");
}

#[test]
fn eval_invokes_capabilities_that_change_the_engine_only_when_its_grants_name_the_area() {
    let mut app = eval_app();
    app.add_module(Math).unwrap();
    let set = r#"return luna.invoke("math.set", {});"#;

    assert!(eval(&mut app, r#"luna.invoke("ecs.symbol.list", {})"#).is_ok());
    let r = eval(&mut app, set).unwrap_err();
    assert_eq!(r.status(), status::DENIED, "{r}");
    assert!(r.message().contains("\"invoke\": [\"math\"]"), "{r}");
    let star = json!({ "grants": { "invoke": ["*"] } });
    let r = eval_with(&mut app, set, star).unwrap_err();
    assert_eq!(r.status(), status::DENIED, "{r}");

    let named = json!({ "grants": { "invoke": ["math"] } });
    assert_eq!(eval_with(&mut app, set, named).unwrap()["value"], true);
}

#[test]
fn eval_cannot_restore_a_registry_snapshot_even_with_the_ecs_area_named() {
    let mut app = eval_app();
    let grants = json!({ "grants": { "invoke": ["ecs"] } });

    let code = r#"luna.invoke("ecs.snapshot.restore", { snapshot: [] });"#;
    let r = eval_with(&mut app, code, grants).unwrap_err();

    assert_eq!(r.status(), status::DENIED, "{r}");
    assert!(
        r.message()
            .contains("does not invoke `ecs.snapshot.restore`"),
        "{r}"
    );
}

#[test]
fn eval_cannot_write_outputs_or_managed_components() {
    let mut app = eval_app();
    data_module(&mut app, "t.data");
    let e = spawn(&mut app, &[("t.data::N", &1u32.to_ne_bytes())]);
    let bits = e.to_bits();

    for code in [
        format!(
            r#"import {{ Out }} from "t.data"; luna.registry.insert({bits}, Out, {{ value: 1 }});"#
        ),
        format!(
            r#"import {{ Man }} from "t.data"; luna.registry.insert({bits}, Man, {{ value: 1 }});"#
        ),
        r#"import { Out } from "t.data"; luna.registry.spawn([[Out, { value: 1 }]]);"#.into(),
    ] {
        let r = eval(&mut app, &code).unwrap_err();
        assert_eq!(r.status(), status::DENIED, "{code}: {r}");
        assert!(r.message().contains("written by its owner only"), "{r}");
    }
    let wrote = eval(
        &mut app,
        &format!(r#"import {{ N }} from "t.data"; luna.registry.set({bits}, N, {{ value: 9 }});"#),
    );
    assert!(wrote.is_ok(), "{wrote:?}");
    assert_eq!(u32_of(&app, e, "t.data::N"), Some(9));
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
fn eval_grants_are_intersected_with_the_policy() {
    let mut app = eval_app();
    data_module(&mut app, "t.a");
    data_module(&mut app, "t.b");
    set_eval_grants(
        &mut app,
        json!({ "registry_write": ["t.a", "t.b"], "invoke": ["script"] }),
    );
    let e = spawn(&mut app, &[("t.a::N", &[0; 4]), ("t.b::N", &[0; 4])]);
    let bits = e.to_bits();
    let write = |m: &str| {
        format!(r#"import {{ N }} from "{m}"; luna.registry.set({bits}, N, {{ value: 3 }});"#)
    };
    let granted = |w: &[&str]| json!({ "grants": { "registry_write": w, "invoke": ["*"] } });

    // The policy alone: what it opens.
    assert!(eval(&mut app, &write("t.a")).is_ok());
    assert!(eval(&mut app, r#"luna.invoke("script.list", {})"#).is_ok());
    let r = eval(&mut app, r#"luna.invoke("ecs.symbol.list", {})"#).unwrap_err();
    assert_eq!(r.status(), status::DENIED, "{r}");

    // Asking for less narrows it; asking for more gets no more than the policy.
    let r = eval_with(&mut app, &write("t.b"), granted(&["t.a"])).unwrap_err();
    assert_eq!(r.status(), status::DENIED, "{r}");
    assert!(eval_with(&mut app, &write("t.b"), granted(&["*"])).is_ok());
    set_eval_grants(&mut app, json!({ "registry_write": ["t.a"] }));
    let r = eval_with(&mut app, &write("t.b"), granted(&["*"])).unwrap_err();
    assert_eq!(r.status(), status::DENIED, "{r}");
    let r = eval_with(
        &mut app,
        r#"luna.invoke("script.list", {})"#,
        granted(&["*"]),
    )
    .unwrap_err();
    assert_eq!(r.status(), status::DENIED, "{r}");
    assert_eq!(u32_of(&app, e, "t.a::N"), Some(3));
    assert_eq!(u32_of(&app, e, "t.b::N"), Some(3));
}

#[test]
fn eval_cannot_change_the_script_hosts_singleton() {
    let mut app = eval_app();

    for code in [
        r#"luna.registry.despawn(luna.registry.singleton("luna.script"));"#,
        r#"import { blob } from "luna";
           luna.registry.setBlob(luna.registry.singleton("luna.script"), blob("luna-script::eval_grants"),
             new Uint8Array([123, 125]));"#,
    ] {
        let r = eval(&mut app, code).unwrap_err();
        assert_eq!(r.status(), status::DENIED, "{code}: {r}");
    }
    assert_eq!(eval(&mut app, "return 2").unwrap()["value"], 2);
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
fn script_eval_awaits_and_observes_its_grants() {
    let mut app = eval_app();
    data_module(&mut app, "t.a");
    data_module(&mut app, "t.b");
    set_eval_grants(&mut app, json!({ "registry_write": ["t.a"] }));
    let e = spawn(&mut app, &[("t.a::N", &[0; 4]), ("t.b::N", &[0; 4])]);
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

    let write =
        format!(r#"import {{ N }} from "t.b"; luna.registry.set({bits}, N, {{ value: 3 }});"#);
    let r = eval(&mut app, &write).unwrap_err();
    assert_eq!(r.status(), status::DENIED, "{r}");
    assert_eq!(u32_of(&app, e, "t.a::N"), Some(5));
    assert_eq!(u32_of(&app, e, "t.b::N"), Some(0));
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
