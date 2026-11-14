//! The example script modules compiled: their systems and helpers run from their libraries,
//! and every test, result, fault and Registry is the same as when they run interpreted.

mod common;

use std::path::PathBuf;

use common::*;
use luna_app::{App, ModuleState};
use luna_script::Library;
use luna_script::testing::{build_library, check_script_module, compiled_calls};
use luna_tsc::{Form, Reason};
use serde_json::{Value, json};

const COUNTER: &str = "../../examples/demo/assets/modules/counter";

type MakeApp = fn() -> App;

fn counter_app() -> App {
    let mut app = app();
    luna_script::load(&mut app, format!("{COUNTER}/counter.luna")).unwrap();
    app
}

fn orbit_app() -> App {
    let mut app = app();
    luna_script::load(&mut app, "examples/orbit/orbit.luna").unwrap();
    app
}

fn spin_app() -> App {
    let mut app = eval_app();
    app.add_module(luna_scene::SceneModule).unwrap();
    luna_script::load(&mut app, "examples/guide/spin.luna").unwrap();
    app
}

fn turret_app() -> App {
    let mut app = app();
    app.add_module(luna_scene::SceneModule).unwrap();
    app.add_module(luna_physics_module::PhysicsModule::default())
        .unwrap();
    luna_script::load(&mut app, "examples/turret/turret.luna").unwrap();
    app
}

/// The counter's library, built once per test binary.
fn counter_library() -> PathBuf {
    static BUILT: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    BUILT
        .get_or_init(|| build_library(counter_app, COUNTER).unwrap().library)
        .clone()
}

/// The counter module, with its library when `compiled`.
fn counter(compiled: bool) -> App {
    let mut app = app();
    if compiled {
        luna_script::add_library(
            &mut app,
            "example.counter_js",
            Library::File(counter_library()),
        );
    }
    luna_script::load(&mut app, format!("{COUNTER}/counter.luna")).unwrap();
    app
}

#[test]
fn counter_orbit_spin_and_turret_pass_their_tests_in_both_forms_with_equal_hashes() {
    let modules: [(MakeApp, &str); 4] = [
        (counter_app, COUNTER),
        (orbit_app, "examples/orbit"),
        (spin_app, "examples/guide"),
        (turret_app, "examples/turret"),
    ];
    for (make, dir) in modules {
        let before = compiled_calls();
        check_script_module(make, dir).unwrap_or_else(|p| panic!("{dir}: {p:#?}"));
        assert!(compiled_calls() > before, "{dir}: nothing ran compiled");
    }
}

#[test]
fn their_systems_and_helpers_compile() {
    let form = |make: fn() -> App, dir: &str, key: &str| {
        let built = build_library(make, dir).unwrap();
        let e = built
            .output
            .entry(key)
            .unwrap_or_else(|| panic!("no {key}"))
            .clone();
        (e.form, e.reason, e.detail)
    };
    let compiled = (Form::Compiled, None, String::new());
    for key in [
        "counter.ts#load/system[example.counter_js.increment].run",
        "counter.ts#load/system[example.counter_js.scale].run",
        "counter.ts#load/capability[counter_js.gain.set]",
        "counter.ts#load/capability[counter_js.gain.get]",
    ] {
        assert_eq!(form(counter_app, COUNTER, key), compiled, "{key}");
    }
    let orbit = "orbit.ts#load/system[example.orbit.step].run";
    assert_eq!(form(orbit_app, "examples/orbit", orbit), compiled);
    let spin = "spin.ts#load/system[game.spin.rotate].run";
    assert_eq!(form(spin_app, "examples/guide", spin), compiled);
    for key in [
        "turret.ts#load/system[game.turret.aim].run",
        "turret.ts#turret",
        "turret.ts#load/api[game.turret.v1].state",
    ] {
        assert_eq!(form(turret_app, "examples/turret", key), compiled, "{key}");
    }
    for (make, dir, key) in [
        (
            counter_app as fn() -> App,
            COUNTER,
            "counter.ts#load/capability[counter_js.spawn]",
        ),
        (
            orbit_app,
            "examples/orbit",
            "orbit.ts#load/capability[orbit.spawn]",
        ),
    ] {
        let (f, reason, detail) = form(make, dir, key);
        assert_eq!(
            (f, reason),
            (Form::Interpreted, Some(Reason::Construct)),
            "{key}"
        );
        assert!(detail.contains("array"), "{key}: {detail}");
    }
}

#[test]
fn a_capability_result_is_the_same_json_in_both_forms() {
    let results = |compiled: bool| {
        let mut app = counter(compiled);
        let before = compiled_calls();
        let set = app
            .invoke("counter_js.gain.set", json!({ "gain": 3 }))
            .unwrap();
        app.update();
        let get = app.invoke("counter_js.gain.get", json!({})).unwrap();
        assert_eq!(compiled_calls() > before, compiled);
        (set, get)
    };
    let interpreted = results(false);
    assert_eq!(interpreted, (json!({ "gain": 3 }), json!({ "gain": 3 })));
    assert_eq!(results(true), interpreted);
}

#[test]
fn a_fault_has_the_same_status_message_and_position_in_both_forms() {
    let fault = |compiled: bool| {
        let mut app = counter(compiled);
        app.invoke("counter_js.spawn", json!({ "count": 1 }))
            .unwrap();
        app.invoke("counter_js.gain.set", json!({ "gain": 4294967295u32 }))
            .unwrap();
        for _ in 0..3 {
            app.update();
        }
        assert_eq!(
            state(&app, "example.counter_js"),
            Some(ModuleState::Faulted)
        );
        let e = error(&mut app, "example.counter_js");
        e.lines().take(2).collect::<Vec<_>>().join("\n")
    };
    let interpreted = fault(false);
    assert!(
        interpreted.contains("RangeError: counter") && interpreted.contains("counter.ts:"),
        "{interpreted}"
    );
    assert_eq!(fault(true), interpreted);
}

/// A module whose capability tells whether `Math.sin` and `Math.pow` are `luna.math`'s and
/// whether its `**` became `Math.pow`; with a library named for it when `ships`.
fn math_module(ships: bool, platform: bool) -> Result<Value, String> {
    let mut app = app();
    if ships {
        let lib = PathBuf::from("no-such-library.so");
        luna_script::add_library(&mut app, "t.math", Library::File(lib));
    }
    let extra = if platform {
        "determinism = \"platform\"\n"
    } else {
        ""
    };
    let js = r#"import { capability, math } from "luna";
function power(a, b) { let c = a ** b; c **= 1; return c; }
export function load() {
  capability({ id: "t.math.check", effects: "read_only", summary: "What Math is." }, () => ({
    sin: Math.sin === math.sin,
    pow: Math.pow === math.pow,
    rewritten: String(power).includes("Math.pow"),
    value: power(2, 0.5) === math.pow(2, 0.5),
  }));
}
"#;
    script(&mut app, "t.math", extra, js).map_err(|e| e.to_string())?;
    Ok(app.invoke("t.math.check", json!({})).unwrap())
}

#[test]
fn a_module_that_ships_compiled_uses_luna_math_in_its_interpreted_runs() {
    let r = math_module(true, false).unwrap();
    assert_eq!(
        (r["sin"].clone(), r["pow"].clone()),
        (json!(true), json!(true)),
        "{r}"
    );
    let r = math_module(false, false).unwrap();
    assert_eq!(r["sin"], json!(false), "{r}");
    // Spin's interpreted run under its library gives the compiled run's Registry.
    check_script_module(spin_app, "examples/guide").unwrap();
}

#[test]
fn star_star_in_a_module_that_ships_compiled_is_math_pow() {
    let r = math_module(true, false).unwrap();
    assert_eq!(
        (r["rewritten"].clone(), r["value"].clone()),
        (json!(true), json!(true)),
        "{r}"
    );
    assert_eq!(
        math_module(false, false).unwrap()["rewritten"],
        json!(false)
    );
    // A platform module still refuses it, with its position.
    let e = math_module(true, true).unwrap_err();
    assert!(e.contains("main.js:2:32"), "{e}");
}

#[test]
fn the_build_report_lists_every_function_with_its_form_and_reason() {
    let built = build_library(counter_app, COUNTER).unwrap();
    let text = std::fs::read_to_string(built.dir.join("report.json")).unwrap();
    let report: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(report["module"], "example.counter_js");
    let functions = report["functions"].as_array().unwrap();
    let keys: Vec<&str> = functions
        .iter()
        .map(|f| f["key"].as_str().unwrap())
        .collect();
    assert_eq!(
        keys,
        [
            "counter.ts#load",
            "counter.ts#load/system[example.counter_js.increment].run",
            "counter.ts#load/system[example.counter_js.scale].run",
            "counter.ts#load/capability[counter_js.spawn]",
            "counter.ts#load/capability[counter_js.gain.set]",
            "counter.ts#load/capability[counter_js.gain.get]",
        ]
    );
    for f in functions {
        let compiled = f["form"] == "compiled";
        assert_eq!(f.get("reason").is_none(), compiled, "{f}");
        assert!(f["at"].as_str().unwrap().starts_with("counter.ts:"), "{f}");
    }
    assert_eq!(
        (report["compiled"].clone(), report["interpreted"].clone()),
        (json!(4), json!(2))
    );
    assert_eq!(functions[3]["reason"], "construct");
}

#[test]
fn the_build_warns_once_per_fallback() {
    let built = build_library(counter_app, COUNTER).unwrap();
    let warnings = &built.output.warnings;
    assert_eq!(warnings.len(), 1, "{warnings:#?}");
    assert!(
        warnings[0].starts_with(
            "counter.ts:56:6 'load/capability[counter_js.spawn]' runs interpreted: uses an array"
        ),
        "{}",
        warnings[0]
    );
}
