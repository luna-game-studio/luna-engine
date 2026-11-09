//! Which JavaScript backend runs a script module, and calls between modules on different
//! backends.

mod common;

use common::*;
use luna_app::{App, ModuleState};
use luna_script::testing::{Backend, backends, with_backend};
use serde_json::json;

/// Counts in its system and doubles numbers through a capability.
const COUNTER: &str = r#"
import { capability, component, system, u32 } from "luna";
const N = component("NAME::N", { value: u32 });
export function load() {
  system({ name: "NAME.count", query: { write: [N] }, run(chunk) {
    const n = chunk.write(N);
    for (let i = 0; i < chunk.len; i++) n.setValue(i, n.value(i) + 1);
  }});
  capability({ id: "NAME.double.get", effects: "read_only", summary: "Doubles a number.",
    args: { value: "number" } }, (cx, { value }) => ({ value: value * 2 }));
}
"#;

fn counter(app: &mut App, name: &str) -> luna_ecs::Entity {
    script(app, name, "", &COUNTER.replace("NAME", name)).unwrap();
    spawn(app, &[(&format!("{name}::N"), &[0; 4])])
}

#[test]
#[cfg(not(feature = "v8"))]
fn the_default_build_has_no_v8() {
    assert_eq!(backends(), [Backend::QuickJs]);
    let mut app = app();
    counter(&mut app, "t.plain");
    assert_eq!(listed(&mut app, "t.plain")["backend"], "quickjs");

    let r = with_backend(Backend::V8, || {
        script(&mut app, "t.fast", "", "export function load() {}")
    });

    let why = r.unwrap_err().to_string();
    assert!(why.contains("feature `v8`"), "{why}");
}

#[test]
fn the_browser_backend_runs_only_in_the_web_build() {
    let mut app = app();

    let r = with_backend(Backend::Browser, || {
        script(&mut app, "t.page", "", "export function load() {}")
    });

    let why = r.unwrap_err().to_string();
    assert!(why.contains("only in the web build"), "{why}");
    assert!(!backends().contains(&Backend::Browser));
}

#[test]
#[cfg(feature = "v8")]
fn a_trusted_module_runs_on_v8_and_a_sandboxed_one_on_quickjs() {
    assert_eq!(backends(), [Backend::QuickJs, Backend::V8]);
    let mut app = app();
    let fast = counter(&mut app, "t.fast");
    let host = app.world.find_singleton(luna_script::MODULE).unwrap();
    let settings = app
        .world
        .get_mut::<luna_script::ScriptSettings>(host)
        .unwrap();
    settings.trust = luna_script::TRUST_NONE;
    let boxed = counter(&mut app, "t.boxed");

    app.update();
    app.update();

    assert_eq!(listed(&mut app, "t.fast")["backend"], "v8");
    assert_eq!(listed(&mut app, "t.boxed")["backend"], "quickjs");
    assert_eq!(u32_of(&app, fast, "t.fast::N"), Some(2));
    assert_eq!(u32_of(&app, boxed, "t.boxed::N"), Some(2));
    let doubled = app.invoke("t.fast.double.get", json!({ "value": 21 }));
    assert_eq!(doubled, Ok(json!({ "value": 42 })));
}

#[test]
fn every_built_backend_runs_the_same_module() {
    for backend in backends() {
        let mut app = app();
        let e = with_backend(backend, || counter(&mut app, "t.same"));
        app.update();
        let doubled = app.invoke("t.same.double.get", json!({ "value": 4 }));
        assert_eq!(listed(&mut app, "t.same")["backend"], backend.name());
        assert_eq!(u32_of(&app, e, "t.same::N"), Some(1), "{backend:?}");
        assert_eq!(doubled, Ok(json!({ "value": 8 })), "{backend:?}");
    }
}

#[test]
fn rows_of_small_and_large_chunks_are_written_on_every_backend() {
    let js = r#"
        import { component, system, u32, u8 } from "luna";
        const N = component("t.rows::N", { value: u32, twice: u32 });
        component("t.rows::A", { v: u8 });
        component("t.rows::B", { v: u8 });
        export function load() {
          system({ name: "t.rows.twice", query: { write: [N] }, run(chunk) {
            const n = chunk.write(N);
            for (let i = 0; i < chunk.len; i++) n.setTwice(i, n.value(i) * 2);
          }});
        }
        "#;
    for backend in backends() {
        let mut app = app();
        with_backend(backend, || script(&mut app, "t.rows", "", js).unwrap());
        // Two small archetypes and one large one, interleaved in spawn order.
        let mut all = Vec::new();
        for i in 0..1000u32 {
            let n: Vec<u8> = [i, 0].iter().flat_map(|v| v.to_ne_bytes()).collect();
            let tag = ["t.rows::A", "t.rows::B"][i as usize % 2];
            let parts: &[(&str, &[u8])] = if i < 20 {
                &[("t.rows::N", &n), (tag, &[0])]
            } else {
                &[("t.rows::N", &n)]
            };
            all.push((i, spawn(&mut app, parts)));
        }

        app.update();

        for (i, e) in all {
            let b = read(&app, e, "t.rows::N").unwrap();
            let twice = u32::from_ne_bytes(b[4..8].try_into().unwrap());
            assert_eq!(twice, i * 2, "{backend:?}, row {i}");
        }
    }
}

const TABLE: &str = r#"{
  "api": {"name": "t.add.v1", "minor": 0},
  "functions": [
    {"name": "add", "since": 0, "thread": "chunk",
     "input": {"name": "Pair", "size": 8, "align": 4, "fields": [
       {"name": "a", "offset": 0, "kind": "u32", "count": 1},
       {"name": "b", "offset": 4, "kind": "u32", "count": 1}]},
     "output": {"name": "Sum", "size": 4, "align": 4, "fields": [
       {"name": "sum", "offset": 0, "kind": "u32", "count": 1}]}}
  ]
}"#;

/// A provider script on `provider` and a user script on `user` that calls it from a chunk and
/// from a capability.
fn script_to_script(provider: Backend, user: Backend) {
    let mut app = app();
    with_backend(provider, || {
        script_with(
            &mut app,
            "t.add",
            "[provides]\napis = [{ name = \"t.add.v1\", minor = 0 }]\n",
            r#"
            import { api } from "luna";
            export function load() { api.provide("t.add.v1", { add: (cx, { a, b }) => ({ sum: a + b }) }); }
            "#,
            &[("api/t.add.v1.json", TABLE)],
        )
        .unwrap()
    });
    let user_js = r#"
        import { api, capability, component, system, u32 } from "luna";
        const N = component("t.user::N", { value: u32 });
        export function load() {
          const add = api.use("t.add.v1");
          system({ name: "t.user.add", query: { write: [N] }, run(chunk) {
            const n = chunk.write(N);
            for (let i = 0; i < chunk.len; i++) n.setValue(i, add.add({ a: n.value(i), b: 3 }).sum);
          }});
          capability({ id: "user.add.get", effects: "read_only", summary: "Adds.",
            args: { a: "number", b: "number" } }, (cx, { a, b }) => add.add({ a, b }));
        }
        "#;
    with_backend(user, || {
        script(
            &mut app,
            "t.user",
            "[uses]\napis = [{ name = \"t.add.v1\", minor = 0 }]\n",
            user_js,
        )
        .unwrap()
    });
    let e = spawn(&mut app, &[("t.user::N", &[0; 4])]);

    app.update();
    app.update();

    let how = format!("{provider:?} provider, {user:?} user");
    assert_eq!(u32_of(&app, e, "t.user::N"), Some(6), "{how}");
    let sum = app.invoke("user.add.get", json!({ "a": 2, "b": 5 }));
    assert_eq!(sum, Ok(json!({ "sum": 7 })), "{how}");
    assert_eq!(state(&app, "t.add"), Some(ModuleState::Enabled), "{how}");
}

#[test]
fn scripts_call_each_others_apis_on_every_pair_of_backends() {
    for provider in backends() {
        for user in backends() {
            script_to_script(provider, user);
        }
    }
}

#[test]
#[cfg(feature = "v8")]
fn a_runaway_allocation_on_v8_faults_the_module_with_limit() {
    let mut app = app();
    with_backend(Backend::V8, || {
        script(
            &mut app,
            "t.hog",
            "",
            r#"
            import { component, system, u32 } from "luna";
            const A = component("t.hog::A", { value: u32 });
            export function load() {
              system({ name: "t.hog.grow", query: { read: [A] }, run(chunk) {
                const all = [];
                for (;;) all.push(new Array(1 << 16).fill(chunk.len));
              }});
            }
            "#,
        )
        .unwrap();
    });
    spawn(&mut app, &[("t.hog::A", &[0; 4])]);

    app.update();

    assert_eq!(state(&app, "t.hog"), Some(ModuleState::Faulted));
    let error = error(&mut app, "t.hog");
    assert!(error.starts_with("LIMIT: out of memory"), "{error}");
}

/// Per entity, after one frame: which call of `run` saw it, that call's `len`, and its row.
fn chunk_calls(backend: Backend) -> Vec<[u32; 3]> {
    let js = r#"
        import { component, system, u32, u8 } from "luna";
        const N = component("t.calls::N", { call: u32, len: u32, row: u32 });
        component("t.calls::A", { v: u8 });
        component("t.calls::B", { v: u8 });
        let calls = 0;
        export function load() {
          system({ name: "t.calls.see", query: { write: [N] }, run(chunk) {
            calls++;
            const n = chunk.write(N);
            for (let i = 0; i < chunk.len; i++) {
              n.setCall(i, calls); n.setLen(i, chunk.len); n.setRow(i, i);
            }
          }});
        }
        "#;
    let mut app = app();
    with_backend(backend, || script(&mut app, "t.calls", "", js).unwrap());
    let all: Vec<_> = (0..1000)
        .map(|i| {
            let tag = ["t.calls::A", "t.calls::B"][i % 2];
            let parts: &[(&str, &[u8])] = if i < 20 {
                &[("t.calls::N", &[0; 12]), (tag, &[0])]
            } else {
                &[("t.calls::N", &[0; 12])]
            };
            spawn(&mut app, parts)
        })
        .collect();

    app.update();

    let field = |b: &[u8], k: usize| u32::from_ne_bytes(b[k * 4..k * 4 + 4].try_into().unwrap());
    let rows = all.iter().map(|&e| read(&app, e, "t.calls::N").unwrap());
    rows.map(|b| [field(&b, 0), field(&b, 1), field(&b, 2)])
        .collect()
}

#[test]
fn a_system_sees_the_same_calls_of_run_on_every_backend() {
    let quickjs = chunk_calls(Backend::QuickJs);
    assert!(quickjs.iter().any(|&[_, len, _]| len > 1), "{quickjs:?}");
    for backend in backends() {
        assert_eq!(chunk_calls(backend), quickjs, "{backend:?}");
    }
}

#[test]
fn a_get_of_a_component_the_query_writes_faults_on_every_backend() {
    for backend in backends() {
        let mut app = app();
        let js = r#"
            import { component, system, u32 } from "luna";
            const N = component("t.own::N", { value: u32 });
            export function load() {
              system({ name: "t.own.peek", query: { write: [N] }, reads: [N],
                run(chunk) {
                  const n = chunk.write(N);
                  for (let i = 0; i < chunk.len; i++) {
                    n.setValue(i, 1);
                    chunk.get(chunk.entity(0), N);
                  }
                }});
            }
            "#;
        with_backend(backend, || script(&mut app, "t.own", "", js).unwrap());
        spawn(&mut app, &[("t.own::N", &[0; 4])]);
        spawn(&mut app, &[("t.own::N", &[0; 4])]);

        app.update();

        assert_eq!(
            state(&app, "t.own"),
            Some(ModuleState::Faulted),
            "{backend:?}"
        );
        let error = error(&mut app, "t.own");
        assert!(error.starts_with("DENIED"), "{backend:?}: {error}");
    }
}
