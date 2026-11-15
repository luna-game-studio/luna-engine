//! Which JavaScript backend runs a script module, and calls between modules on different
//! backends.

mod common;

use common::*;
use luna_app::{App, ModuleState};
use luna_script::testing::{Backend, backends, check_script_module, with_backend};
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
fn a_trusted_module_runs_on_quickjs_ng_natively() {
    let mut app = app();
    counter(&mut app, "t.plain");
    assert_eq!(listed(&mut app, "t.plain")["backend"], "quickjs");
}

#[test]
fn the_backends_are_quickjs_ng_and_the_browsers() {
    assert_eq!(backends(), [Backend::QuickJs]);
    for backend in [Backend::QuickJs, Backend::Browser] {
        // The match names every backend there is.
        let name = match backend {
            Backend::QuickJs => "quickjs",
            Backend::Browser => "browser",
        };
        assert_eq!(backend.name(), name);
    }
    // In a process of its own, so the variable reaches no other test.
    let out = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "a_trusted_module_runs_on_quickjs_ng_natively"])
        .env("LUNA_SCRIPT_BACKEND", "v8")
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(!out.status.success(), "the module loaded: {text}");
    let why = "LUNA_SCRIPT_BACKEND is `v8`; it is `quickjs` or `browser`";
    assert!(text.contains(why), "{text}");
}

#[test]
fn check_script_module_runs_every_example_in_every_form_of_the_build() {
    type Setup = fn(&mut App);
    let examples: [(&str, Setup); 4] = [
        (
            "../../examples/demo/assets/modules/counter/counter.luna",
            |_| {},
        ),
        ("examples/orbit/orbit.luna", |_| {}),
        ("examples/guide/spin.luna", |app| {
            enable_eval(app);
            app.add_module(luna_scene::SceneModule).unwrap();
        }),
        ("examples/turret/turret.luna", |app| {
            app.add_module(luna_scene::SceneModule).unwrap();
            let physics = luna_physics_module::PhysicsModule::default();
            app.add_module(physics).unwrap();
        }),
    ];
    for (manifest, setup) in examples {
        // The form and backend of the module in every App the check runs it in.
        let runs = std::cell::RefCell::new(std::collections::BTreeSet::new());
        let make = || {
            let mut app = app();
            setup(&mut app);
            let name = luna_script::load(&mut app, manifest).unwrap();
            let listed = listed(&mut app, &name);
            let text = |key: &str| listed[key].as_str().unwrap().to_string();
            runs.borrow_mut()
                .insert(format!("{} on {}", text("form"), text("backend")));
            app
        };

        let dir = std::path::Path::new(manifest).parent().unwrap();
        check_script_module(make, dir).unwrap_or_else(|p| panic!("{manifest}: {p:#?}"));

        let runs: Vec<String> = runs.into_inner().into_iter().collect();
        let mut forms = vec!["compiled on quickjs", "interpreted on quickjs"];
        if cfg!(feature = "jit") {
            forms.push("jit on quickjs");
        }
        assert_eq!(runs, forms, "{manifest}");
    }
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

const TABLE: &str = r#"
[api t.add.v1 minor=0]

[function add since=0 thread=chunk]
input.name = Pair
input.size = 8
input.align = 4
input.fields = [{name = a, offset = 0, kind = u32, count = 1}, {name = b, offset = 4, kind = u32, count = 1}]
output.name = Sum
output.size = 4
output.align = 4
output.fields = [{name = sum, offset = 0, kind = u32, count = 1}]
"#;

/// A provider script on `provider` and a user script on `user` that calls it from a chunk and
/// from a capability.
fn script_to_script(provider: Backend, user: Backend) {
    let mut app = app();
    with_backend(provider, || {
        script_with(
            &mut app,
            "t.add",
            "provides.apis = [{name = \"t.add.v1\", minor = 0}]\n",
            r#"
            import { api } from "luna";
            export function load() { api.provide("t.add.v1", { add: (cx, { a, b }) => ({ sum: a + b }) }); }
            "#,
            &[("api/t.add.v1.luna", TABLE)],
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
            "uses.apis = [{name = \"t.add.v1\", minor = 0}]\n",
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
