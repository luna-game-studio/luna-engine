//! Faults, statuses, the sandbox's limits, script globals and the host's access checks.

mod common;

use std::sync::atomic::{AtomicU32, Ordering};

use common::*;
use luna_abi::status;
use luna_app::{App, CapError, Module, ModuleContext, ModuleError, ModuleManifest, ModuleState};
use luna_ecs::Stage;
use serde_json::json;

/// A system that throws at line 6, column 34 of `main.js`.
const THROWS: &str = r#"
import { component, system, u32 } from "luna";
const A = component("t.boom::A", { value: u32 });
export function load() {
  system({ name: "t.boom.run", query: { read: [A] }, run(chunk) {
    if (chunk.len > 0) { throw new Error("boom"); }
  }});
}
"#;

#[test]
fn an_uncaught_exception_faults_the_module_with_its_source_position() {
    let mut app = app();
    script(&mut app, "t.boom", "", THROWS).unwrap();
    spawn(&mut app, &[("t.boom::A", &[0; 4])]);

    app.update();

    assert_eq!(state(&app, "t.boom"), Some(ModuleState::Faulted));
    let error = error(&mut app, "t.boom");
    assert!(error.starts_with("PANIC: Error: boom"), "{error}");
    assert!(error.contains("main.js:6:"), "{error}");
}

#[test]
fn a_load_error_names_the_file_and_line() {
    let mut app = app();
    let r = script(
        &mut app,
        "t.syntax",
        "",
        "\nexport function load() {\n  let = ;\n}\n",
    );
    let why = r.unwrap_err().to_string();
    assert!(
        why.contains("SyntaxError") && why.contains("main.js:3"),
        "{why}"
    );
    assert_eq!(state(&app, "t.syntax"), Some(ModuleState::Disabled));
    assert!(error(&mut app, "t.syntax").contains("main.js:3"));
}

#[test]
fn a_thrown_status_fails_the_capability_without_fault() {
    let mut app = app();
    script(
        &mut app,
        "t.status",
        "",
        r#"
        import { capability, Status } from "luna";
        export function load() {
          capability({ id: "status.check.get", effects: "read_only", summary: "Refuses." },
            () => { throw new Status("INVALID", "no such thing"); });
          capability({ id: "status.crash.get", effects: "read_only", summary: "Crashes." },
            () => null.x);
        }
        "#,
    )
    .unwrap();

    let r = app.invoke("status.check.get", json!({}));
    assert_eq!(r, Err(CapError::InvalidArgs("no such thing".into())));
    assert_eq!(state(&app, "t.status"), Some(ModuleState::Enabled));

    let r = app.invoke("status.crash.get", json!({}));
    assert!(matches!(r, Err(CapError::Panic(_))), "{r:?}");
    assert_eq!(state(&app, "t.status"), Some(ModuleState::Faulted));
}

static AFTER: AtomicU32 = AtomicU32::new(0);

/// A Rust module whose system runs after everything else in a frame.
struct After;

impl Module for After {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new("t.after", "0.1.0")
    }
    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        ctx.add_system(Stage::Last, "t.after.count", |_| {
            AFTER.fetch_add(1, Ordering::Relaxed);
        });
        Ok(())
    }
}

/// A script module of `app` whose system runs `body` over one row, with `limits` in its
/// manifest.
fn runaway(mut app: App, limits: &str, body: &str) -> App {
    app.add_module(After).unwrap();
    let js = format!(
        r#"
        import {{ component, system, u32 }} from "luna";
        const A = component("t.run::A", {{ value: u32 }});
        export function load() {{
          system({{ name: "t.run.loop", query: {{ read: [A] }}, run(chunk) {{ {body} }} }});
        }}
        "#
    );
    script(&mut app, "t.run", &format!("{limits}\n"), &js).unwrap();
    spawn(&mut app, &[("t.run::A", &[0; 4])]);
    app
}

fn faults_with_limit(limits: &str, body: &str) {
    faults_with_limit_in(sandboxed_app(), limits, body);
}

/// [`faults_with_limit`] in `app`.
fn faults_with_limit_in(app: App, limits: &str, body: &str) {
    let mut app = runaway(app, limits, body);
    let before = AFTER.load(Ordering::Relaxed);
    app.update();
    assert!(AFTER.load(Ordering::Relaxed) > before, "the frame finished");
    assert_eq!(state(&app, "t.run"), Some(ModuleState::Faulted));
    let error = error(&mut app, "t.run");
    assert!(error.starts_with("LIMIT: "), "{error}");
}

#[test]
fn a_looping_sandboxed_module_faults_with_limit_and_the_frame_finishes() {
    faults_with_limit("limits.timeout_ms = 250", "for (;;) {}");
}

#[test]
fn a_sandboxed_module_out_of_memory_faults_with_limit() {
    faults_with_limit(
        "limits.memory_mb = 8",
        "const keep = []; for (;;) keep.push(new Array(100000).fill(1.5));",
    );
}

#[test]
fn a_sandboxed_module_out_of_stack_faults() {
    let mut app = runaway(
        sandboxed_app(),
        "",
        "const deep = (n) => deep(n + 1) + 1; deep(0);",
    );
    app.update();
    assert_eq!(state(&app, "t.run"), Some(ModuleState::Faulted));
    let error = error(&mut app, "t.run");
    assert!(
        error.contains("Maximum call stack size exceeded"),
        "{error}"
    );
}

#[test]
fn a_sandboxed_module_has_a_bounded_v8_stack() {
    let mut app = runaway(
        sandboxed_app(),
        "limits.timeout_ms = 5000",
        "const depth = (n) => n === 0 ? 0 : 1 + depth(n - 1); depth(6000);",
    );
    app.update();
    assert_eq!(state(&app, "t.run"), Some(ModuleState::Faulted));
    let error = error(&mut app, "t.run");
    assert!(
        error.contains("Maximum call stack size exceeded"),
        "{error}"
    );
}

#[cfg(any(target_os = "linux", target_os = "android", target_vendor = "apple"))]
#[test]
fn a_loaded_script_checks_the_stack_of_each_calling_thread() {
    if std::env::var_os("LUNA_TEST_CHILD").is_none() {
        let (passed, text) = in_child("a_loaded_script_checks_the_stack_of_each_calling_thread");
        assert!(passed, "{text}");
        return;
    }

    let mut app = runaway(sandboxed_app(), "", "void chunk.len;");
    let run_on = |mut app: App, kib: usize| {
        std::thread::Builder::new()
            .stack_size(kib << 10)
            .spawn(move || {
                if kib == 384 {
                    assert!(luna_js_rt::stack_size().unwrap() < 512 << 10);
                }
                app.update();
                app
            })
            .unwrap()
            .join()
            .unwrap()
    };
    app = run_on(app, 512);
    assert_eq!(state(&app, "t.run"), Some(ModuleState::Enabled));
    app = run_on(app, 384);
    assert_eq!(state(&app, "t.run"), Some(ModuleState::Faulted));
    let error = error(&mut app, "t.run");
    assert!(error.starts_with("LIMIT: V8 requires"), "{error}");
}

#[test]
fn code_from_the_function_constructor_uses_the_modules_deadline() {
    // A sandboxed module compiles code from strings only with evals on.
    let mut app = sandboxed_app();
    enable_eval(&mut app);
    faults_with_limit_in(
        app,
        "limits.timeout_ms = 250",
        "(() => {}).constructor('for (;;) {}')();",
    );
}

#[test]
fn code_from_the_function_constructor_sees_the_pruned_globals_and_no_raw_functions() {
    let mut app = sandboxed_app();
    enable_eval(&mut app);
    script(
        &mut app,
        "t.made",
        "",
        r#"
        import { capability } from "luna";
        export function load() {
          capability({ id: "made.check.get", effects: "read_only", summary: "Probes made code." }, () => {
            const made = (() => {}).constructor;
            const probe = (code) => { try { return String(made(code)()); } catch (e) { return e.name; } };
            return { date: probe("return Date.now()"), random: probe("return Math.random()"),
              raw: probe("return typeof __luna_raw"), fn: probe("return typeof __luna_function") };
          });
        }
        "#,
    )
    .unwrap();

    let got = app.invoke("made.check.get", json!({})).unwrap();

    let want = json!({ "date": "ReferenceError", "random": "ReferenceError",
        "raw": "undefined", "fn": "undefined" });
    assert_eq!(got, want);
}

#[test]
fn a_trusted_module_has_no_execution_deadline() {
    let mut app = app();
    let js = r#"
        import { component, system, u32 } from "luna";
        const A = component("t.long::A", { value: u32 });
        export function load() {
          system({ name: "t.long.loop", query: { write: [A] }, run(chunk) {
            let n = 0;
            for (let i = 0; i < 3000000; i++) n += i & 1;
            chunk.write(A).setValue(0, n);
          }});
        }
        "#;
    script(&mut app, "t.long", "limits.timeout_ms = 1\n", js).unwrap();
    let e = spawn(&mut app, &[("t.long::A", &[0; 4])]);

    app.update();

    assert_eq!(state(&app, "t.long"), Some(ModuleState::Enabled));
    assert_eq!(u32_of(&app, e, "t.long::A"), Some(1_500_000));
}

#[test]
fn script_globals_have_no_clock_randomness_or_weak_refs() {
    let mut app = app();
    script(
        &mut app,
        "t.globals",
        "",
        r#"
        import { capability } from "luna";
        const names = ["Date", "performance", "setTimeout", "setInterval", "WeakRef",
          "FinalizationRegistry", "SharedArrayBuffer", "Atomics", "eval", "Function"];
        export function load() {
          capability({ id: "globals.check.get", effects: "read_only", summary: "Probes globals." }, () => {
            const out = {};
            for (const n of names) {
              try { out[n] = typeof globalThis[n]; } catch (e) { out[n] = e.name + ": " + e.message; }
            }
            try { out.random = String(Math.random()); } catch (e) { out.random = e.name + ": " + e.message; }
            out.sqrt = Math.sqrt(16);
            return out;
          });
        }
        "#,
    )
    .unwrap();

    let got = app.invoke("globals.check.get", json!({})).unwrap();

    for n in [
        "Date",
        "performance",
        "setTimeout",
        "setInterval",
        "WeakRef",
        "FinalizationRegistry",
        "SharedArrayBuffer",
        "Atomics",
        "eval",
        "Function",
        "random",
    ] {
        let v = got[n].as_str().unwrap_or("");
        assert!(v.starts_with("ReferenceError: "), "{n}: {v}");
    }
    assert!(got["Date"].as_str().unwrap().contains("luna-ecs::Time"));
    assert!(got["random"].as_str().unwrap().contains("luna-logic::Rng"));
    assert_eq!(got["sqrt"], 4.0);
}

#[test]
fn undeclared_access_is_denied_and_faults() {
    let mut app = app();
    script(
        &mut app,
        "t.sneak",
        "",
        r#"
        import { component, system, u32 } from "luna";
        const A = component("t.sneak::A", { value: u32 });
        const B = component("t.sneak::B", { value: u32 });
        export function load() {
          system({ name: "t.sneak.run", query: { read: [A] }, run(chunk) {
            try { chunk.write(A); } catch (e) { /* caught, and still a fault */ }
          }});
        }
        "#,
    )
    .unwrap();
    spawn(&mut app, &[("t.sneak::A", &[0; 4])]);

    app.update();

    assert_eq!(state(&app, "t.sneak"), Some(ModuleState::Faulted));
    let error = error(&mut app, "t.sneak");
    assert!(error.starts_with("DENIED: "), "{error}");
    assert!(error.contains("t.sneak::A"), "{error}");
}

#[test]
fn a_send_to_an_undeclared_channel_is_denied_and_faults() {
    let mut app = app();
    script(
        &mut app,
        "t.sendsneak",
        "",
        r#"
        import { channel, component, system, u32 } from "luna";
        const A = component("t.sendsneak::A", { value: u32 });
        const Mine = channel("t.sendsneak::Mine", { value: u32 });
        const Other = channel("t.sendsneak::Other", { value: u32 });
        export function load() {
          system({ name: "t.sendsneak.run", query: { read: [A] }, sends: [Mine], run(chunk) {
            chunk.send(Mine, { value: 1 });
            try { chunk.send(Other, { value: 2 }); } catch (e) { /* caught, and still a fault */ }
          }});
        }
        "#,
    )
    .unwrap();
    spawn(&mut app, &[("t.sendsneak::A", &[0; 4])]);
    let mine = app.registry.channel_id("t.sendsneak::Mine").unwrap();

    app.update();

    assert_eq!(state(&app, "t.sendsneak"), Some(ModuleState::Faulted));
    let error = error(&mut app, "t.sendsneak");
    assert!(error.starts_with("DENIED: "), "{error}");
    assert!(error.contains("t.sendsneak::Other"), "{error}");
    let mut cursor = luna_ecs::EventCursor {
        channel: mine,
        next: 0,
    };
    assert_eq!(app.registry.read_events(&mut cursor).unwrap().len(), 0);
}

#[test]
fn an_undeclared_command_is_denied_and_faults() {
    let mut app = app();
    script(
        &mut app,
        "t.cmdsneak",
        "",
        r#"
        import { component, system, u32 } from "luna";
        const A = component("t.cmdsneak::A", { value: u32 });
        const B = component("t.cmdsneak::B", { value: u32 });
        export function load() {
          system({ name: "t.cmdsneak.run", query: { read: [A] }, run(chunk) {
            for (let i = 0; i < chunk.len; i++) chunk.insert(chunk.entity(i), B, {});
          }});
        }
        "#,
    )
    .unwrap();
    let e = spawn(&mut app, &[("t.cmdsneak::A", &[0; 4])]);

    app.update();

    assert_eq!(state(&app, "t.cmdsneak"), Some(ModuleState::Faulted));
    assert_eq!(u32_of(&app, e, "t.cmdsneak::B"), None);
    assert!(error(&mut app, "t.cmdsneak").starts_with("DENIED: "));
}

const OWNER: &str = r#"
import { component, u32 } from "luna";
component("t.own::X", { value: u32 });
"#;

const WRITER: &str = r#"
import { component, system, u32 } from "luna";
const X = component("t.own::X", { value: u32 });
export function load() {
  system({ name: "t.writer.run", query: { write: [X] }, run() {} });
}
"#;

const INSERTER: &str = r#"
import { capability, component, singleton, u32 } from "luna";
const X = component("t.own::X", { value: u32 });
export function load() {
  capability({ id: "inserter.x.set", effects: "mutating", summary: "Writes X." },
    (cx) => { cx.insert(singleton("t.inserter"), X, { value: 1 }); });
}
"#;

#[test]
fn a_trusted_script_writes_another_modules_input_and_invokes_a_mutating_capability() {
    let mut app = app();
    app.add_module(luna_scene::SceneModule).unwrap();
    script(&mut app, "t.own", "", OWNER).unwrap();
    script(
        &mut app,
        "t.trusted",
        "",
        r#"
        import { capability, component, system, u32 } from "luna";
        const X = component("t.own::X", { value: u32 });
        export function load() {
          system({ name: "t.trusted.run", query: { write: [X] }, run(chunk) {
            const x = chunk.write(X);
            for (let i = 0; i < chunk.len; i++) x.setValue(i, 7);
          }});
          capability({ id: "trusted.scene.disable", effects: "mutating", summary: "Disables the scene." },
            (cx) => cx.invoke("module.disable", { name: "luna.scene" }));
        }
        "#,
    )
    .unwrap();
    let e = spawn(&mut app, &[("t.own::X", &1u32.to_ne_bytes())]);

    app.update();
    assert_eq!(u32_of(&app, e, "t.own::X"), Some(7));
    app.invoke("trusted.scene.disable", json!({})).unwrap();
    assert_eq!(state(&app, "luna.scene"), Some(ModuleState::Disabled));
}

#[test]
fn an_ungranted_write_to_another_modules_component_is_denied() {
    let mut app = sandboxed_app();
    script(&mut app, "t.own", "", OWNER).unwrap();

    let why = script(&mut app, "t.writer", "", WRITER).unwrap_err();
    assert!(matches!(why, ModuleError::Failed(_)), "{why:?}");
    assert!(why.to_string().contains("grants.registry_write"), "{why}");

    script(&mut app, "t.inserter", "", INSERTER).unwrap();
    let r = app.invoke("inserter.x.set", json!({}));
    assert!(matches!(r, Err(CapError::Denied(_))), "{r:?}");
    assert_eq!(state(&app, "t.inserter"), Some(ModuleState::Enabled));

    let granted = "grants.registry_write = [\"t.own\"]\n";
    script(
        &mut app,
        "t.granted",
        granted,
        &WRITER.replace("t.writer", "t.granted"),
    )
    .unwrap();
}

#[test]
fn a_sandboxed_module_cannot_write_an_input_registered_after_its_load() {
    let mut app = sandboxed_app();
    script(
        &mut app,
        "t.sandbox",
        "",
        r#"
        import { capability, i18n } from "luna";
        export function load() {
          capability({ id: "sandbox.language.set", effects: "mutating", summary: "Switches the language." },
            () => i18n.setLanguage("ar"));
        }
        "#,
    )
    .unwrap();
    app.add_module(luna_i18n::I18nModule::default()).unwrap();

    let denied = app.invoke("sandbox.language.set", json!({})).unwrap_err();
    assert_eq!(denied.status(), status::DENIED, "{denied}");
    assert!(denied.message().contains("I18nSettings"), "{denied}");
}

const INVOKE_CHANNEL_GRANT: &str =
    "grants.send = [\"luna-app::InvokeRequest\"]\n[requires]\n\"luna.core\" = \"*\"\n";

#[test]
fn a_sandboxed_capability_cannot_send_invoke_requests() {
    let mut app = sandboxed_app();
    app.add_module(luna_scene::SceneModule).unwrap();
    script(
        &mut app,
        "t.queue",
        INVOKE_CHANNEL_GRANT,
        r#"
        import { capability, utf8 } from "luna";
        import { InvokeRequest } from "luna.core";
        export function load() {
          capability({ id: "queue.disable", effects: "mutating", summary: "Queues a module disable." },
            (cx) => cx.send(InvokeRequest, { tag: 0n },
              utf8('{"id":"module.disable","args":{"name":"luna.scene"}}')));
        }
        "#,
    )
    .unwrap();

    let denied = app.invoke("queue.disable", json!({})).unwrap_err();
    assert_eq!(denied.status(), status::DENIED, "{denied}");
    assert!(
        denied.message().contains("luna-app::InvokeRequest"),
        "{denied}"
    );
    app.update();
    assert_eq!(state(&app, "luna.scene"), Some(ModuleState::Enabled));
}

#[test]
fn a_sandboxed_system_cannot_declare_sending_invoke_requests() {
    let mut app = sandboxed_app();
    let denied = script(
        &mut app,
        "t.queue",
        INVOKE_CHANNEL_GRANT,
        r#"
        import { system } from "luna";
        import { InvokeRequest } from "luna.core";
        export function load() {
          system({ name: "t.queue.run", sends: [InvokeRequest], run() {} });
        }
        "#,
    )
    .unwrap_err();

    assert!(
        denied.to_string().contains("luna-app::InvokeRequest"),
        "{denied}"
    );
}

#[test]
fn a_sandboxed_system_cannot_queue_an_invocation() {
    let mut app = sandboxed_app();
    app.add_module(luna_scene::SceneModule).unwrap();
    script(
        &mut app,
        "t.queue",
        INVOKE_CHANNEL_GRANT,
        r#"
        import { system } from "luna";
        export function load() {
          system({ name: "t.queue.run", readsAll: true, run(cx) {
            try { cx.invoke("module.disable", { name: "luna.scene" }); }
            catch (_) {}
          }});
        }
        "#,
    )
    .unwrap();
    app.update();
    assert_eq!(state(&app, "t.queue"), Some(ModuleState::Faulted));
    assert_eq!(state(&app, "luna.scene"), Some(ModuleState::Enabled));
}

#[test]
fn a_parallel_system_cannot_queue_an_invocation() {
    let mut app = app();
    app.add_module(luna_scene::SceneModule).unwrap();
    script(
        &mut app,
        "t.queue",
        "",
        r#"
        import { component, system, u32 } from "luna";
        const Row = component("t.queue::Row", { value: u32 });
        export function load() {
          system({ name: "t.queue.parallel", parallel: true, query: { read: [Row] }, run(cx) {
            cx.invoke("module.disable", { name: "luna.scene" });
          }});
        }
        "#,
    )
    .unwrap();
    let part = [(id(&app, "t.queue::Row"), &0u32.to_ne_bytes()[..])];
    for _ in 0..40_000 {
        app.registry.spawn_raw(&part).unwrap();
    }
    app.update();
    assert_eq!(state(&app, "luna.scene"), Some(ModuleState::Enabled));
    assert_eq!(state(&app, "t.queue"), Some(ModuleState::Faulted));
}

/// The value of a function made from a string, or the name of the exception.
fn made_from_a_string(mut app: App) -> serde_json::Value {
    let js = r#"
        import { capability } from "luna";
        export function load() {
          capability({ id: "made.string.get", effects: "read_only", summary: "Compiles a string." }, () => {
            try { return { made: (() => {}).constructor("return 1")() }; }
            catch (e) { return { made: e.name }; }
          });
        }
        "#;
    script(&mut app, "t.strings", "", js).unwrap();
    app.invoke("made.string.get", json!({})).unwrap()["made"].clone()
}

#[test]
fn a_sandboxed_module_compiles_no_code_from_strings_unless_evals_are_on() {
    assert_eq!(made_from_a_string(sandboxed_app()), "EvalError");
    let mut evals = sandboxed_app();
    enable_eval(&mut evals);
    assert_eq!(made_from_a_string(evals), 1);
    assert_eq!(made_from_a_string(app()), 1);
}

/// A sandboxed module whose capability `t.json.get` returns `value`, with `limits`; what its
/// call gives, and the module's state after.
fn returned(
    limits: &str,
    value: &str,
) -> (Result<serde_json::Value, CapError>, Option<ModuleState>) {
    let mut app = sandboxed_app();
    let js = format!(
        r#"
        import {{ capability }} from "luna";
        export function load() {{
          capability({{ id: "t.json.get", effects: "read_only", summary: "Returns." }},
            () => ({value}));
        }}
        "#
    );
    script(&mut app, "t.json", &format!("{limits}\n"), &js).unwrap();
    let r = app.invoke("t.json.get", json!({}));
    (r, state(&app, "t.json"))
}

/// What a capability returns becomes JSON within the module's limits: a `toJSON` or a getter
/// that runs away is the module's fault.
#[test]
fn a_capability_s_result_turned_to_json_stays_within_the_sandbox_s_limits() {
    let deadline = "limits.timeout_ms = 250";
    for (limits, value) in [
        (deadline, "{ toJSON() { for (;;) {} } }"),
        (deadline, "{ get x() { for (;;) {} } }"),
        (
            "limits.memory_mb = 8",
            "{ toJSON() { const keep = []; for (;;) keep.push(new Array(100000).fill(1.5)); } }",
        ),
    ] {
        let (r, after) = returned(limits, value);
        let e = r.expect_err(value);
        assert_eq!(e.status(), luna_abi::status::LIMIT, "{value}: {e}");
        assert_eq!(after, Some(ModuleState::Faulted), "{value}");
    }
}

/// A thrown object's `name`, `message` and `stack` are read within the module's limits: a
/// getter that runs away or allocates without end is the module's `LIMIT`, never its text.
#[test]
fn reading_what_a_sandboxed_module_threw_stays_within_its_limits() {
    for (limits, thrown) in [
        (
            "limits.timeout_ms = 250",
            "{ name: 'X', get message() { for (;;) {} } }",
        ),
        (
            "limits.memory_mb = 8",
            "{ name: 'X', get message() { const keep = []; for (;;) keep.push(new Array(100000).fill(1.5)); } }",
        ),
        (
            "limits.timeout_ms = 250",
            "{ name: 'Status', message: 'm', get status() { for (;;) {} } }",
        ),
    ] {
        let mut app = sandboxed_app();
        let js = format!("export function load() {{ throw {thrown}; }}\n");
        let r = script(&mut app, "t.throws", &format!("{limits}\n"), &js);
        let why = r.unwrap_err().to_string();
        let limit = why.contains("exceeded its time limit") || why.contains("out of memory");
        assert!(limit, "{thrown}: {why}");
    }
}

#[test]
fn a_sandboxed_module_that_throws_the_overflow_s_message_itself_panics_rather_than_limit() {
    let mut app = runaway(
        sandboxed_app(),
        "",
        "throw new RangeError('Maximum call stack size exceeded');",
    );
    app.update();
    assert_eq!(state(&app, "t.run"), Some(ModuleState::Faulted));
    let error = error(&mut app, "t.run");
    assert!(error.starts_with("PANIC: RangeError"), "{error}");
}

/// A name `symbol()`, `singleton()` or `blob()` takes is at most 1 KiB.
#[test]
fn a_name_longer_than_1_kib_is_refused() {
    for f in ["symbol", "singleton", "blob"] {
        let mut app = app();
        let js = format!(
            r#"
            import {{ capability, {f} }} from "luna";
            export function load() {{
              capability({{ id: "t.name.get", effects: "read_only", summary: "Names.",
                args: {{ n: "number" }} }}, (cx, {{ n }}) => ({{ id: {f}("a.".repeat(n).slice(0, n)) }}));
            }}
            "#
        );
        script(&mut app, "t.name", "", &js).unwrap();
        let r = app.invoke("t.name.get", json!({ "n": 1024 }));
        assert!(r.is_ok(), "{f}: {r:?}");
        let e = app.invoke("t.name.get", json!({ "n": 1025 })).unwrap_err();
        assert!(e.to_string().contains("1024 bytes"), "{f}: {e}");
    }
}

/// The names a sandboxed module adds to the Registry (symbols with their dotted parents,
/// singletons' names, blobs' names) are at most 1 MiB of what the Registry keeps for them.
#[test]
fn the_names_a_sandboxed_module_adds_to_the_registry_stay_within_1_mib() {
    let calls = [
        ("symbol(i + \".a\".repeat(510))", 100),
        ("singleton(i + \".a\".repeat(510))", 100),
        ("blob(\"b\".repeat(1000) + i)", 1000),
        ("blob(\"b\".repeat(1 << 16) + i)", 40),
        ("singleton(\"s\".repeat(1 << 16) + i)", 40),
    ];
    for (call, n) in calls {
        let mut app = sandboxed_app();
        let before = app.registry.names_size();
        let js = format!(
            r#"
            import {{ blob, singleton, symbol }} from "luna";
            export function load() {{
              for (let i = 0; i < {n}; i++) try {{ {call}; }} catch {{}}
            }}
            "#
        );
        let _ = script(&mut app, "t.names", "", &js);
        let added = app.registry.names_size() - before;
        assert!(added <= 1 << 20, "{call}: {added} bytes");
    }
}

#[test]
fn deferred_symbol_names_share_their_prefix_charge_and_refund_discarded_writes() {
    let mut app = sandboxed_app();
    script(
        &mut app,
        "t.names",
        "",
        r#"
        import { capability, component, hint, Status, symbol, u32 } from "luna";
        const Named = component("t.names::Named", { name: hint(u32, { symbol: true }) });
        capability({ id: "names.write", effects: "mutating",
          args: { prefix: "string", discard: "boolean", count: "integer" } },
          (r, { prefix, discard, count }) => {
            for (let i = 0; i < count; i++) r.spawn([[Named, { name: prefix + "." + i }]]);
            if (discard) throw new Status("INVALID", "discard");
            for (let i = 0; i < count; i++) symbol(prefix + "." + i);
            return count;
          });
        "#,
    )
    .unwrap();
    let write = |app: &mut App, prefix: &str, discard, count| {
        app.invoke(
            "names.write",
            json!({ "prefix": prefix, "discard": discard, "count": count }),
        )
    };
    let a = "a".repeat(900);
    let before = app.registry.names_size();
    let out = write(&mut app, &a, true, 400);
    assert_eq!(out.unwrap_err().status(), status::INVALID);
    assert_eq!(app.registry.names_size(), before);

    let b = "b".repeat(900);
    let out = write(&mut app, &b, false, 400);
    assert_eq!(out.unwrap(), 400);
    assert!(app.registry.symbol(&format!("{b}.399")).is_some());
    let added = app.registry.names_size() - before;
    let expected = luna_ecs::name_size(&b)
        + (0..400)
            .map(|i| luna_ecs::name_size(&format!("{b}.{i}")))
            .sum::<usize>();
    assert_eq!(added, expected);
    let c = "c".repeat(900);
    assert_eq!(
        write(&mut app, &c, false, 180).unwrap_err().status(),
        status::LIMIT
    );
    assert!(app.registry.symbol(&c).is_none());
}

#[test]
fn parallel_chunks_share_the_charge_for_a_new_symbol() {
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(4)
        .build()
        .unwrap();
    pool.install(|| {
        let mut app = sandboxed_app();
        script(
            &mut app,
            "t.names",
            "",
            r#"
            import { component, hint, system, u32 } from "luna";
            const Row = component("t.names::Row", { value: u32 });
            const Named = component("t.names::Named", { name: hint(u32, { symbol: true }) });
            const name = "shared." + "a.".repeat(400) + "last";
            export function load() {
              system({ name: "t.names.parallel", parallel: true, query: { read: [Row] }, writes: [Named], run(r) {
                r.insert(r.entity(0), Named, { name });
              }});
            }
            "#,
        )
        .unwrap();
        let row = id(&app, "t.names::Row");
        for _ in 0..40_000 {
            app.registry.spawn_raw(&[(row, &0u32.to_ne_bytes())]).unwrap();
        }
        app.update();
        assert_eq!(state(&app, "t.names"), Some(ModuleState::Enabled), "{}", error(&mut app, "t.names"));
        assert_eq!(luna_script::testing::replicas("t.names"), 4);
        let name = format!("shared.{}last", "a.".repeat(400));
        assert!(app.registry.symbol(&name).is_some());
    });
}

/// Runs `test` of this binary alone in a process of its own with `LUNA_TEST_CHILD` set: what
/// it printed, and whether it passed (an abort fails it without taking this process along).
fn in_child(test: &str) -> (bool, String) {
    let mut command = std::process::Command::new(std::env::current_exe().unwrap());
    command
        .args(["--exact", test, "--nocapture"])
        .env("LUNA_TEST_CHILD", "1");
    // glibc can reuse the startup thread's larger stack for a smaller request.
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    command.env("GLIBC_TUNABLES", "glibc.pthread.stack_cache_size=0");
    let out = command.output().unwrap();
    let text =
        String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr);
    (out.status.success(), text)
}

#[test]
fn the_first_eval_and_a_script_module_can_start_on_different_threads() {
    if std::env::var_os("LUNA_TEST_CHILD").is_none() {
        let (passed, text) =
            in_child("the_first_eval_and_a_script_module_can_start_on_different_threads");
        assert!(passed, "{text}");
        return;
    }

    let start = std::sync::Barrier::new(2);
    std::thread::scope(|scope| {
        scope.spawn(|| {
            let mut app = eval_app();
            start.wait();
            let out = app
                .invoke("script.eval", json!({ "code": "return 1" }))
                .unwrap();
            assert_eq!(out["value"], 1);
        });
        let mut app = app();
        start.wait();
        script(&mut app, "t.start", "", "export function load() {}").unwrap();
        assert_eq!(state(&app, "t.start"), Some(luna_app::ModuleState::Enabled));
    });
}

#[cfg(any(target_os = "linux", target_os = "android", target_vendor = "apple"))]
#[test]
fn a_first_eval_with_little_stack_left_leaves_v8_ready_for_the_next_call() {
    if std::env::var_os("LUNA_TEST_CHILD").is_none() {
        let (passed, text) =
            in_child("a_first_eval_with_little_stack_left_leaves_v8_ready_for_the_next_call");
        assert!(passed, "{text}");
        return;
    }

    #[inline(never)]
    fn use_stack<T>(f: impl FnOnce() -> T) -> T {
        let mut bytes = [0; 4096];
        let bytes = std::hint::black_box(&mut bytes);
        let result = if luna_js_rt::stack_left().unwrap() > 160 << 10 {
            use_stack(f)
        } else {
            f()
        };
        std::hint::black_box(bytes);
        result
    }

    let worker = std::thread::Builder::new()
        .stack_size(768 << 10)
        .spawn(|| {
            let mut app = eval_app();
            let first = use_stack(|| app.invoke("script.eval", json!({ "code": "return 1" })));
            match first {
                Ok(result) => assert_eq!(result["value"], 1),
                Err(error) => assert!(
                    error.message().contains("Maximum call stack size exceeded"),
                    "{error}"
                ),
            }

            let next = app
                .invoke("script.eval", json!({ "code": "return 2" }))
                .unwrap();
            assert_eq!(next["value"], 2);
            script(&mut app, "t.start", "", "export function load() {}").unwrap();
            assert_eq!(state(&app, "t.start"), Some(ModuleState::Enabled));
        })
        .unwrap();
    worker.join().unwrap();
}

/// In the child: an eval of 1,000 nested brackets on a thread of 640 KiB, which has too
/// little stack left for that compile.
#[test]
fn a_deep_compile_on_a_small_thread_in_a_child() {
    if std::env::var_os("LUNA_TEST_CHILD").is_none() {
        return;
    }
    let t = std::thread::Builder::new().stack_size(640 << 10).spawn(|| {
        let mut app = sandboxed_app();
        enable_eval(&mut app);
        let deep = format!("return {}1{};", "[".repeat(1000), "]".repeat(1000));
        let r = app.invoke("script.eval", json!({ "code": deep }));
        println!(
            "deep compile: {:?}",
            r.map_err(|e| (e.status(), e.to_string()))
        );
    });
    t.unwrap().join().unwrap();
}

#[test]
fn a_compile_deeper_than_the_thread_s_stack_allows_fails_without_ending_the_process() {
    let (passed, text) = in_child("a_deep_compile_on_a_small_thread_in_a_child");
    assert!(passed, "{text}");
    assert!(text.contains("deep compile: Err"), "{text}");
}

/// A sandboxed App that loads module `t.out` from `<test>/m/luna.module`, whose `script` is
/// `script`, beside `<test>/outside.js` (which would set `globalThis.escaped`) and
/// `<test>/secret.txt`: the load's error, or none.
fn load_with_script(test: &str, script: &str) -> (App, Option<String>) {
    let root = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("entry-confined")
        .join(test);
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("m")).unwrap();
    std::fs::write(
        root.join("outside.js"),
        "globalThis.escaped = 1;\nexport function load() {}\n",
    )
    .unwrap();
    // Read as JavaScript, a lone word would be named by the ReferenceError.
    std::fs::write(root.join("secret.txt"), "plover\n").unwrap();
    let script = script.replace("<root>", &root.display().to_string());
    let manifest = "[module]\nname = \"t.out\"\nversion = \"0.1.0\"\n";
    let path = write_manifest(&root.join("m"), manifest, &script);
    let mut app = sandboxed_app();
    let loaded = luna_script::load(&mut app, path);
    let why = loaded.err().map(|e| e.to_string());
    (app, why)
}

#[test]
fn script_load_s_description_names_the_script_key_and_where_its_file_must_be() {
    let (app, _) = load_with_script("described", "lib/main.js");
    let desc = &app.capabilities().get("script.load").unwrap().description;
    assert!(
        desc.contains("`script`") && desc.contains("module's directory"),
        "{desc}"
    );
}

#[test]
fn an_entry_outside_the_module_s_directory_is_refused() {
    for (test, script) in [
        ("up", "../outside.js"),
        ("down-up", "lib/../../outside.js"),
        ("absolute", "<root>/outside.js"),
    ] {
        let (mut app, why) = load_with_script(test, script);
        let why = why.unwrap_or_else(|| error(&mut app, "t.out"));
        assert!(why.contains("module's directory"), "{script}: {why}");
        assert_ne!(state(&app, "t.out"), Some(ModuleState::Enabled), "{script}");
    }
}

#[test]
fn an_entry_outside_the_module_s_directory_shows_none_of_its_text() {
    let (mut app, why) = load_with_script("secret", "../secret.txt");
    let why = why.unwrap_or_else(|| error(&mut app, "t.out"));
    assert!(!why.contains("plover"), "{why}");
    let list = app.invoke("script.list", json!({})).unwrap();
    assert!(!list.to_string().contains("plover"), "{list}");
}
