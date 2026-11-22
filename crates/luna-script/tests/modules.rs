//! Script modules as modules: the contract, reload, layout migration and the host's lifecycle.

mod common;

use common::*;
use luna_app::testing::{check_capabilities, check_docs, check_module};
use luna_app::{App, ModuleState};
use luna_script::testing::{backends, check_script_module, run_script_tests};
use serde_json::json;

fn counter_app() -> App {
    let mut app = app();
    luna_script::load(
        &mut app,
        "../../examples/fps-and-replay/assets/modules/counter/luna.module",
    )
    .unwrap();
    app
}

#[test]
fn the_script_host_keeps_the_module_contract() {
    check_module(app, luna_script::MODULE).unwrap();
    check_docs(eval_app, luna_script::MODULE).unwrap();
    check_capabilities(eval_app, luna_script::MODULE).unwrap();
}

#[test]
fn a_script_module_registers_its_contract_and_systems() {
    check_script_module(
        counter_app,
        "../../examples/fps-and-replay/assets/modules/counter",
    )
    .unwrap();
    let app = counter_app();
    let m = app.module("example.counter_js").unwrap();
    assert_eq!(m.manifest.build, luna_app::Build::Script);
    assert!(m.manifest.requires.contains_key(luna_script::MODULE));
    assert_eq!(m.owned.channels, ["example.counter_js::Stepped"]);
    assert_eq!(
        m.systems,
        ["example.counter_js.increment", "example.counter_js.scale"]
    );
}

#[test]
fn a_script_manifest_loads_a_script_module_from_its_directory() {
    let m = counter_app().module("example.counter_js").unwrap().manifest;
    assert_eq!(
        (m.version.as_str(), m.script.as_deref()),
        ("0.1.0", Some("counter.js"))
    );
    assert_eq!(m.limits.memory_mb, 16);
    assert!(m.docs.unwrap().ends_with("modules/counter/docs"));

    let dir = std::env::temp_dir().join(format!("luna-script-entry-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("src")).unwrap();
    let manifest = "[module]\nname = \"t.entry\"\nversion = \"0.1.0\"\nscript = \"src/game.js\"\n";
    std::fs::write(dir.join("luna.module"), manifest).unwrap();
    let js = r#"import { capability } from "luna";
export function load() {
  capability({ id: "entry.get", effects: "read_only", summary: "Says hi." }, () => ({ hi: 1 }));
}
"#;
    std::fs::write(dir.join("src/game.js"), js).unwrap();
    let mut app = app();
    let old_path = dir.join("module.toml");
    std::fs::write(&old_path, manifest).unwrap();
    let why = luna_script::load(&mut app, &old_path)
        .unwrap_err()
        .to_string();
    assert!(why.contains("luna.module"), "{why}");

    assert_eq!(
        luna_script::load(&mut app, dir.join("luna.module")).unwrap(),
        "t.entry"
    );
    assert_eq!(
        app.invoke("entry.get", json!({})).unwrap(),
        json!({ "hi": 1 })
    );

    let manifest = "[module]\nname = \"t.none\"\nversion = \"0.1.0\"\n";
    std::fs::write(dir.join("luna.module"), manifest).unwrap();
    let why = luna_script::load(&mut app, dir.join("luna.module"))
        .unwrap_err()
        .to_string();
    assert!(why.contains("names no `script`"), "{why}");
    std::fs::remove_dir_all(&dir).unwrap();
}

const TESTED: &str = r#"
import { component, system, u32 } from "luna";
export const N = component("t.tested::N", { n: u32 });
export function load() {
  system({ name: "t.tested.count", stage: "fixed", query: { write: [N] }, run(chunk) {
    const n = chunk.write(N);
    for (let i = 0; i < chunk.len; i++) n.setN(i, n.n(i) + 1);
  } });
}
"#;

const TESTED_TESTS: &str = r#"
import { N } from "t.tested";

export function test_counts_fixed_steps(t) {
  const e = t.registry.spawn([[N, { n: 0 }]]);
  t.fixed(3);
  t.equal(t.registry.get(e, N)?.n, 3);
}

export function test_fails(t) {
  const two = 1 + 1;
  t.equal(two, 3, "arithmetic");
}
"#;

#[test]
fn a_script_test_failure_reports_its_typescript_position() {
    let make_app = || {
        let mut app = app();
        script(&mut app, "t.tested", "", TESTED).unwrap();
        app
    };
    let files = [("main.js", TESTED), ("main.test.js", TESTED_TESTS)];
    let problems = run_script_tests(make_app, "t.tested", files).unwrap_err();
    let line = TESTED_TESTS
        .lines()
        .position(|l| l.contains("\"arithmetic\""));
    let at = format!("main.test.js:{}:", line.unwrap() + 1);
    assert_eq!(problems.len(), backends().len(), "{problems:#?}");
    for p in &problems {
        assert!(p.contains("test_fails") && p.contains(&at), "{p}");
        assert!(p.contains("arithmetic: 2, expected 3"), "{p}");
    }
}

#[test]
fn the_example_counter_counts_scales_and_sends() {
    let mut app = counter_app();
    let spawned = app
        .invoke("counter_js.spawn", json!({ "count": 2 }))
        .unwrap();
    let e = luna_ecs::Entity::from_bits(spawned["entities"][0].as_u64().unwrap()).unwrap();
    app.invoke("counter_js.gain.set", json!({ "gain": 3 }))
        .unwrap();
    for _ in 0..4 {
        app.update();
    }
    assert_eq!(u32_of(&app, e, "example.counter_js::Counter"), Some(4));
    // The fixed stage runs before the update stage: the last scale saw the counter at 3.
    assert_eq!(u32_of(&app, e, "example.counter_js::Scaled"), Some(9));
    let gain = app.invoke("counter_js.gain.get", json!({})).unwrap();
    assert_eq!(gain, json!({ "gain": 3 }));
    let ch = app
        .registry
        .channel_id("example.counter_js::Stepped")
        .unwrap();
    let mut cursor = luna_ecs::EventCursor {
        channel: ch,
        next: 0,
    };
    assert_eq!(app.registry.read_events(&mut cursor).unwrap().count(), 8);
    assert_eq!(
        listed(&mut app, "example.counter_js")["entry"],
        "counter.js"
    );
}

#[test]
fn the_example_counter_faults_at_its_typescript_line_when_a_scaled_value_overflows() {
    let mut app = counter_app();
    app.invoke("counter_js.spawn", json!({ "count": 1 }))
        .unwrap();
    app.invoke("counter_js.gain.set", json!({ "gain": 1u64 << 31 }))
        .unwrap();
    for _ in 0..4 {
        app.update();
    }
    assert_eq!(
        state(&app, "example.counter_js"),
        Some(ModuleState::Faulted)
    );
    let ts = include_str!("../../../examples/fps-and-replay/assets/modules/counter/counter.js");
    let line = ts
        .lines()
        .position(|l| l.contains("throw new RangeError"))
        .unwrap()
        + 1;
    let error = listed(&mut app, "example.counter_js")["error"].to_string();
    assert!(error.contains("overflows u32"), "{error}");
    assert!(error.contains(&format!("counter.js:{line}:")), "{error}");
}

#[test]
fn reload_keeps_registry_state_and_drops_module_variables() {
    let mut app = app();
    script(
        &mut app,
        "t.reload",
        "",
        r#"
        import { capability, component, system, u32 } from "luna";
        const Count = component("t.reload::Count", { value: u32 });
        let calls = 0;
        export function load() {
          system({ name: "t.reload.tick", query: { write: [Count] }, run(chunk) {
            const c = chunk.write(Count);
            for (let i = 0; i < chunk.len; i++) c.setValue(i, c.value(i) + 1);
          }});
          capability({ id: "reload.calls.get", effects: "read_only", summary: "Counts its calls." },
            () => ({ calls: ++calls }));
        }
        "#,
    )
    .unwrap();
    let e = spawn(&mut app, &[("t.reload::Count", &[0; 4])]);
    app.update();
    app.update();
    app.invoke("reload.calls.get", json!({})).unwrap();
    let calls = app.invoke("reload.calls.get", json!({})).unwrap();
    assert_eq!(calls, json!({ "calls": 2 }));

    app.reload_module("t.reload").unwrap();
    app.update();

    assert_eq!(u32_of(&app, e, "t.reload::Count"), Some(3));
    let calls = app.invoke("reload.calls.get", json!({})).unwrap();
    assert_eq!(calls, json!({ "calls": 1 }));
}

#[test]
fn a_changed_layout_migrates_on_reload() {
    let dir = std::env::temp_dir().join(format!("luna-script-migrate-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let text = "[module]\nname = \"t.grow\"\nversion = \"0.1.0\"\n";
    let manifest = write_manifest(&dir, text, "grow.js");
    let js = dir.join("grow.js");
    let v1 = r#"
        import { component, u32 } from "luna";
        component("t.grow::Stat", { hp: u32 });
    "#;
    std::fs::write(&js, v1).unwrap();
    let mut app = app();
    luna_script::load(&mut app, &manifest).unwrap();
    let e = spawn(&mut app, &[("t.grow::Stat", &7u32.to_ne_bytes())]);

    let v2 = r#"
        import { component, f32, u32 } from "luna";
        component("t.grow::Stat", { speed: f32, hp: u32 }, { default: { speed: 2.5 } });
    "#;
    std::fs::write(&js, v2).unwrap();
    app.reload_module("t.grow").unwrap();

    let got = read(&app, e, "t.grow::Stat").unwrap();
    assert_eq!(got.len(), 8);
    assert_eq!(f32::from_ne_bytes(got[0..4].try_into().unwrap()), 2.5);
    assert_eq!(u32::from_ne_bytes(got[4..8].try_into().unwrap()), 7);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn disabling_luna_script_suspends_its_script_modules() {
    let mut app = counter_app();
    app.disable_module(luna_script::MODULE).unwrap();
    assert_eq!(
        state(&app, "example.counter_js"),
        Some(ModuleState::Suspended)
    );
    assert!(app.capabilities().get("counter_js.spawn").is_none());

    app.enable_module(luna_script::MODULE).unwrap();

    assert_eq!(
        state(&app, "example.counter_js"),
        Some(ModuleState::Enabled)
    );
    app.invoke("counter_js.spawn", json!({ "count": 1 }))
        .unwrap();
}

#[test]
fn a_script_module_needs_the_script_host() {
    let mut app = App::new();
    let r = script(&mut app, "t.alone", "", "");
    assert!(r.is_err(), "{r:?}");
}

#[test]
fn imports_reach_only_luna_and_the_modules_own_files() {
    let mut app = app();
    let files = [
        (
            "main.js",
            "import { twice } from \"./lib/math.js\"; export const four = twice(2);",
        ),
        ("lib/math.js", "export const twice = (x) => 2 * x;"),
    ];
    let manifest = "[module]\nname = \"t.files\"\nversion = \"0.1.0\"\n";
    load_toml(&mut app, manifest, "main.js", files).unwrap();

    let outside = script(&mut app, "t.out", "", "import \"../other/x.js\";");
    assert!(
        outside
            .unwrap_err()
            .to_string()
            .contains("leaves the module")
    );
    let bare = script(&mut app, "t.bare", "", "import \"fs\";");
    assert!(bare.unwrap_err().to_string().contains("only `luna`"));
}

#[test]
fn every_script_example_module_passes_check_docs() {
    fn turret() -> App {
        let mut app = app();
        app.add_module(luna_scene::SceneModule).unwrap();
        app.add_module(luna_physics_module::PhysicsModule::default())
            .unwrap();
        luna_script::load(&mut app, "examples/turret/luna.module").unwrap();
        app
    }
    fn orbit() -> App {
        let mut app = app();
        luna_script::load(&mut app, "examples/orbit/luna.module").unwrap();
        app
    }
    fn spin() -> App {
        let mut app = eval_app();
        app.add_module(luna_scene::SceneModule).unwrap();
        luna_script::load(&mut app, "examples/guide/luna.module").unwrap();
        app
    }
    let check = |make_app: fn() -> App, module: &str| {
        check_docs(make_app, module).unwrap_or_else(|p| panic!("{module}: {p:#?}"));
    };
    check(turret, "game.turret");
    check(orbit, "example.orbit");
    check(spin, "game.spin");
    check(counter_app, "example.counter_js");
}

/// A module laid out as `tsc` builds one: `luna.module` names `js/m.js`, and `tests` (path, text)
/// beside it. The module's directory.
fn compiled_layout(test: &str, tests: &[(&str, &str)]) -> std::path::PathBuf {
    let dir = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("compiled-layout")
        .join(test);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("js")).unwrap();
    let manifest = "[module]\nname = \"t.layout\"\nversion = \"0.1.0\"\n";
    write_manifest(&dir, manifest, "js/m.js");
    std::fs::write(dir.join("js/m.js"), "export function load() {}\n").unwrap();
    for (path, text) in tests {
        std::fs::write(dir.join(path), text).unwrap();
    }
    dir
}

#[test]
fn check_script_module_runs_the_tests_beside_the_entry() {
    let failing = "export function test_it_fails(t) { t.assert(false, \"failed here\"); }\n";
    let dir = compiled_layout("beside", &[("js/m.test.js", failing)]);
    let manifest = dir.join("luna.module");
    let make = move || {
        let mut app = app();
        luna_script::load(&mut app, &manifest).unwrap();
        app
    };
    let problems = check_script_module(make, dir.to_str().unwrap()).unwrap_err();
    let problems = problems.join("\n");
    assert!(problems.contains("test_it_fails"), "{problems}");
}

#[test]
fn check_script_module_without_tests_fails_saying_so() {
    let dir = compiled_layout("none", &[]);
    let manifest = dir.join("luna.module");
    let make = move || {
        let mut app = app();
        luna_script::load(&mut app, &manifest).unwrap();
        app
    };
    let problems = check_script_module(make, dir.to_str().unwrap()).unwrap_err();
    let problems = problems.join("\n");
    assert!(problems.contains("no tests"), "{problems}");
}
