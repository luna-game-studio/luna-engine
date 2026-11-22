//! The example script modules compiled: their systems and helpers run from their libraries,
//! and every test, result, fault and Registry is the same as when they run interpreted.

mod common;

use std::path::{Path, PathBuf};

use common::*;
use luna_app::{App, ModuleState};
use luna_js2rs::{Form, Reason};
use luna_script::Library;
use luna_script::testing::{build_library, check_script_module, compiled_calls};
use serde_json::{Value, json};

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
    luna_script::load(&mut app, format!("{COUNTER}/luna.module")).unwrap();
    app
}

#[test]
fn counter_orbit_spin_and_turret_pass_their_tests_in_every_form_with_equal_hashes() {
    for (make, dir) in example_modules() {
        let before = compiled_calls();
        check_script_module(make, dir).unwrap_or_else(|p| panic!("{dir}: {p:#?}"));
        assert!(compiled_calls() > before, "{dir}: nothing ran compiled");
    }
}

#[test]
fn every_callback_and_helper_of_the_example_modules_compiles() {
    // Registration (`load`) runs interpreted by rule; nothing else does.
    let modules: [(MakeApp, &str, usize); 4] = [
        (counter_app, COUNTER, 5),
        (orbit_app, "examples/orbit", 2),
        (spin_app, "examples/guide", 1),
        (turret_app, "examples/turret", 4),
    ];
    for (make, dir, compiled) in modules {
        let built = build_library(make, dir).unwrap();
        let report = built.output.report.json();
        let fallbacks: Vec<&Value> = (report["functions"].as_array().unwrap().iter())
            .filter(|f| f["form"] != "compiled" && !f["key"].as_str().unwrap().ends_with("#load"))
            .collect();
        assert!(fallbacks.is_empty(), "{dir}: {fallbacks:#?}");
        assert_eq!(report["compiled"], compiled, "{dir}: {report:#}");
        assert_eq!(report["interpreted"], 1, "{dir}: {report:#}");
        assert!(
            built.output.warnings.is_empty(),
            "{dir}: {:#?}",
            built.output.warnings
        );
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
        error_at(&e)
    };
    let interpreted = fault(false);
    assert!(
        interpreted.contains("RangeError: counter") && interpreted.contains("counter.js:"),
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
        "determinism = \"none\"\n"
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
            "counter.js#load",
            "counter.js#load/system[example.counter_js.increment].run",
            "counter.js#load/system[example.counter_js.scale].run",
            "counter.js#load/capability[counter_js.spawn]",
            "counter.js#load/capability[counter_js.gain.set]",
            "counter.js#load/capability[counter_js.gain.get]",
        ]
    );
    for f in functions {
        let compiled = f["form"] == "compiled";
        assert_eq!(f.get("reason").is_none(), compiled, "{f}");
        assert!(f["at"].as_str().unwrap().starts_with("counter.js:"), "{f}");
    }
    assert_eq!(
        (report["compiled"].clone(), report["interpreted"].clone()),
        (json!(5), json!(1))
    );
    assert_eq!(functions[0]["reason"], "construct");
}

#[test]
fn the_build_warns_once_per_fallback() {
    let code = r#"import { capability } from "luna";


function label(n) {
  return `${n}`.length;
}

export function load() {
  capability({ id: "t.warns.size", effects: "read_only", summary: "The digits of 7." },
    (cx) => ({ size: label(7) }));
}
"#;
    let built = build_ts("t.warns", code);
    let warnings = &built.output.warnings;
    assert_eq!(warnings.len(), 2, "{warnings:#?}");
    assert!(
        warnings[0].starts_with("main.js:4:1 'label' runs interpreted: uses a string"),
        "{}",
        warnings[0]
    );
    assert!(
        warnings[1].starts_with("main.js:10:5 'load/capability[t.warns.size]' runs interpreted"),
        "{}",
        warnings[1]
    );
}

/// Builds the one-file TypeScript module `name` of `code`.
fn build_ts(name: &str, code: &str) -> luna_js2rs::testing::Built {
    let module = luna_js2rs::Module {
        name: name.into(),
        files: vec![("main.js".into(), code.into())],
        contracts: vec![],
    };
    let manifest = format!("[module]\nname = \"{name}\"\nversion = \"0.1.0\"\n");
    luna_js2rs::testing::build(&module, &manifest).unwrap_or_else(|e| panic!("{e}"))
}

/// The error message with its first source position. V8's inferred method names differ from
/// the names emitted in generated Rust.
fn error_at(error: &str) -> String {
    let mut lines = error.lines();
    let message = lines.next().unwrap_or_default();
    let Some(frame) = lines
        .next()
        .and_then(|line| line.trim().strip_prefix("at "))
    else {
        return message.to_string();
    };
    let at = frame
        .rsplit_once(" (")
        .and_then(|(_, at)| at.strip_suffix(')'))
        .unwrap_or(frame);
    format!("{message}\n    at {at}")
}

/// The module's result, state, and error with its first source position.
type Outcome = (Value, Option<ModuleState>, String);

fn outcome(
    name: &str,
    code: &str,
    library: Option<&Path>,
    run: &dyn Fn(&mut App) -> Value,
) -> Outcome {
    let mut app = app();
    // A library that does not open leaves the module interpreted. Compiled modules use
    // luna.math even with `none`, which lets the tests exercise exponentiation rewrites.
    let library = library.unwrap_or(Path::new("no-library-for-the-interpreted-form"));
    luna_script::add_library(&mut app, name, Library::File(library.to_path_buf()));
    script(&mut app, name, "determinism = \"none\"\n", code).unwrap();
    let r = run(&mut app);
    let e = error(&mut app, name);
    (r, state(&app, name), error_at(&e))
}

/// Builds module `name` of `code`, checks that the functions `keys` compiled, and runs `run`
/// on it interpreted and compiled. Checks that the outcomes are equal and returns the outcome.
fn same_in_both_forms(
    name: &str,
    code: &str,
    keys: &[&str],
    run: impl Fn(&mut App) -> Value,
) -> Outcome {
    let built = build_ts(name, code);
    for key in keys {
        let entry = built.output.entry(key);
        let form = entry.map(|e| (e.form, e.reason, e.detail.clone()));
        assert_eq!(form, Some((Form::Compiled, None, String::new())), "{key}");
    }
    let interpreted = outcome(name, code, None, &run);
    let before = compiled_calls();
    let compiled = outcome(name, code, Some(&built.library), &run);
    assert!(compiled_calls() > before, "nothing ran compiled");
    assert_eq!(compiled, interpreted);
    interpreted
}

#[test]
fn not_on_an_optional_zero_or_false_is_true_in_both_forms() {
    let code = r#"import { bool, capability, component, u32 } from "luna";


export const Health = component("t.falsy::Health", { hp: u32 });
export const Flag = component("t.falsy::Flag", { on: bool });

export function load() {
  capability({ id: "t.falsy.hp", effects: "read_only", summary: "The hit points of `e`, or -1.",
    args: { e: "entity" } }, (cx, { e }) => {
    const hp = cx.registry.get(e, Health)?.hp;
    if (!hp) return { hp: -1 };
    return { hp };
  });
  capability({ id: "t.falsy.on", effects: "read_only", summary: "Whether `e`'s flag is on.",
    args: { e: "entity" } }, (cx, { e }) => {
    const on = cx.registry.get(e, Flag)?.on;
    if (!on) return { on: 0 };
    return { on: 1 };
  });
}
"#;
    let keys = [
        "main.js#load/capability[t.falsy.hp]",
        "main.js#load/capability[t.falsy.on]",
    ];
    let (r, ..) = same_in_both_forms("t.falsy", code, &keys, |app| {
        let zero = spawn(
            app,
            &[
                ("t.falsy::Health", &0u32.to_ne_bytes()),
                ("t.falsy::Flag", &[0]),
            ],
        );
        let five = spawn(
            app,
            &[
                ("t.falsy::Health", &5u32.to_ne_bytes()),
                ("t.falsy::Flag", &[1]),
            ],
        );
        let ask = |app: &mut App, id: &str, e: luna_ecs::Entity| {
            app.invoke(id, json!({ "e": e.to_bits() })).unwrap()
        };
        json!([
            ask(app, "t.falsy.hp", zero),
            ask(app, "t.falsy.hp", five),
            ask(app, "t.falsy.on", zero),
            ask(app, "t.falsy.on", five),
        ])
    });
    assert_eq!(
        r,
        json!([{ "hp": -1 }, { "hp": 5 }, { "on": 0 }, { "on": 1 }])
    );
}

#[test]
fn a_handler_returning_a_component_gives_the_same_json_in_both_forms() {
    let code = r#"import { array, bool, capability, component, entity, f32, i16, Status } from "luna";


export const Pose = component("t.rec::Pose", { x: f32, n: i16, on: bool, who: entity });
export const Path = component("t.rec::Path", { at: array(f32, 2) });

export function load() {
  capability({ id: "t.rec.put", effects: "mutating", summary: "Gives `e` a pose and a path.",
    args: { e: "entity" } }, (cx, { e }) => {
    cx.commands.insert(e, Pose, { x: 0.1, n: -3, on: true, who: e });
    cx.commands.insert(e, Path, { at: [0.5, 2] });
    return { done: true };
  });
  capability({ id: "t.rec.pose", effects: "read_only", summary: "The pose of `e`.",
    args: { e: "entity" } }, (cx, { e }) => {
    const p = cx.registry.get(e, Pose);
    if (!p) throw new Status("NOT_FOUND", "no pose");
    return p;
  });
  capability({ id: "t.rec.path", effects: "read_only", summary: "The path of `e`.",
    args: { e: "entity" } }, (cx, { e }) => {
    const p = cx.registry.get(e, Path);
    if (!p) throw new Status("NOT_FOUND", "no path");
    return p;
  });
}
"#;
    let built = build_ts("t.rec", code);
    let path = built
        .output
        .entry("main.js#load/capability[t.rec.path]")
        .unwrap();
    assert_eq!(
        (path.form, path.reason),
        (Form::Interpreted, Some(Reason::Construct))
    );
    let (r, ..) = same_in_both_forms(
        "t.rec",
        code,
        &["main.js#load/capability[t.rec.pose]"],
        |app| {
            let e = spawn(app, &[]);
            let bits = e.to_bits();
            app.invoke("t.rec.put", json!({ "e": bits })).unwrap();
            app.update();
            let pose = app.invoke("t.rec.pose", json!({ "e": bits })).unwrap();
            let path = app.invoke("t.rec.path", json!({ "e": bits })).unwrap();
            json!([pose, path, bits])
        },
    );
    let bits = r[2].clone();
    assert_eq!(
        r,
        json!([{ "x": 0.1f32 as f64, "n": -3, "on": true, "who": bits }, { "at": [0.5, 2] }, bits])
    );
}

#[test]
fn a_number_that_is_not_an_entity_fails_the_same_in_both_forms() {
    let code = r#"import { capability, component, system, u32 } from "luna";


export const Health = component("t.ent::Health", { hp: u32 });

export function load() {
  capability({ id: "t.ent.despawn", effects: "mutating", summary: "Despawns `e` plus `by`.",
    args: { e: "entity", by: "number" } }, (cx, { e, by }) => {
    cx.commands.despawn(e + by);
    return { done: true };
  });
  capability({ id: "t.ent.get", effects: "read_only", summary: "The hit points of `e` times `by` over `by`.",
    args: { e: "entity", by: "number" } }, (cx, { e, by }) => {
    return { hp: cx.registry.get(e * by / by, Health)?.hp ?? -1 };
  });
  capability({ id: "t.ent.edit", effects: "mutating", summary: "Edits `e` plus `by`.",
    args: { e: "entity", by: "number", op: "integer" } },
    (cx, { e, by, op }) => {
    const x = e + by;
    if (op === 0) cx.commands.insert(x, Health, { hp: 1 });
    if (op === 1) cx.commands.remove(x, Health);
    if (op === 2) cx.commands.attach(x, e);
    if (op === 3) cx.commands.attach(e, x);
    if (op === 4) cx.commands.detach(x);
    return { done: true };
  });
  system({ name: "t.ent.look", query: { read: [Health] }, reads: [Health],
    run(chunk) {
      for (let i = 0; i < chunk.len; i++) {
        if (chunk.get(chunk.entity(i) - 0.5, Health)) return;
      }
    },
  });
}
"#;
    let keys = [
        "main.js#load/capability[t.ent.despawn]",
        "main.js#load/capability[t.ent.get]",
        "main.js#load/capability[t.ent.edit]",
        "main.js#load/system[t.ent.look].run",
    ];
    let (r, ..) = same_in_both_forms("t.ent", code, &keys, |app| {
        let e = spawn(app, &[("t.ent::Health", &7u32.to_ne_bytes())]);
        let bits = e.to_bits() as f64;
        let mut out = Vec::new();
        let mut ask = |app: &mut App, id: &str, args: Value| {
            let r = app.invoke(id, args).map_err(|e| e.to_string());
            out.push(json!([id, format!("{r:?}")]));
        };
        ask(app, "t.ent.despawn", json!({ "e": bits, "by": 0.5 }));
        ask(app, "t.ent.despawn", json!({ "e": 0, "by": -1 }));
        ask(app, "t.ent.despawn", json!({ "e": bits, "by": -bits }));
        ask(app, "t.ent.get", json!({ "e": bits, "by": 0 }));
        ask(app, "t.ent.get", json!({ "e": bits, "by": 1 }));
        for op in 0..5 {
            ask(app, "t.ent.edit", json!({ "e": bits, "by": 0.5, "op": op }));
        }
        app.update();
        let alive = app.registry.contains(e);
        out.push(json!(["alive", alive, read(app, e, "t.ent::Health")]));
        json!(out)
    });
    let text = r.to_string();
    for x in [
        "7.5 is not an entity",
        "-1 is not an entity",
        "\"invalid arguments: 0 is not an entity",
        "NaN is not an entity",
    ] {
        assert!(text.contains(x), "{x}: {text}");
    }
    assert_eq!(
        r.as_array().unwrap().last().unwrap()[1],
        json!(true),
        "{text}"
    );
}

#[test]
fn direct_and_mutual_recursion_return_results_and_fault_on_stack_exhaustion() {
    let code = r#"import { capability } from "luna";


function depth(n) {
  return n <= 0 ? 0 : 1 + depth(n - 1);
}

function ping(n) {
  return n <= 0 ? true : pong(n - 1);
}

function pong(n) {
  if (n > 0) return ping(n - 1);
  return false;
}

export function load() {
  capability({ id: "t.rec.depth", effects: "read_only", summary: "How deep `n` recurses.",
    args: { n: "integer" } }, (cx, { n }) => {
    return { depth: depth(n) };
  });
  capability({ id: "t.rec.ping", effects: "read_only", summary: "Recurses `n` deep.",
    args: { n: "integer" } }, (cx, { n }) => {
    return { even: ping(n) };
  });
}
"#;
    let built = build_ts("t.recurse", code);
    for f in ["depth", "ping", "pong"] {
        let e = built.output.entry(&format!("main.js#{f}")).unwrap();
        assert_eq!(
            (e.form, e.reason),
            (Form::Compiled, None),
            "{f}: {}",
            e.detail
        );
    }
    // Each deep call gets its own App because a stack overflow faults the module.
    let calls = |deep| {
        move |app: &mut App| {
            let depth = app.invoke("t.rec.depth", json!({ "n": 10 })).unwrap();
            let odd = app.invoke("t.rec.ping", json!({ "n": 9 })).unwrap();
            let even = app.invoke("t.rec.ping", json!({ "n": 10 })).unwrap();
            let r = app.invoke(deep, json!({ "n": 1_000_000 })).unwrap_err();
            json!([
                depth,
                odd,
                even,
                format!("{r:?}").split("\\n").next().unwrap()
            ])
        }
    };
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(1)
        .stack_size(1 << 20)
        .build()
        .unwrap();
    pool.install(|| {
        for deep in ["t.rec.depth", "t.rec.ping"] {
            let run = calls(deep);
            let interpreted = outcome("t.recurse", code, None, &run);
            let before = compiled_calls();
            let compiled = outcome("t.recurse", code, Some(&built.library), &run);
            assert!(
                compiled_calls() > before,
                "nothing ran compiled: {compiled:?}"
            );
            assert_eq!(compiled.0, interpreted.0);
            assert_eq!(
                &compiled.0.as_array().unwrap()[..3],
                &[
                    json!({"depth": 10}),
                    json!({"even": false}),
                    json!({"even": true})
                ]
            );
            assert_eq!(compiled.1, Some(ModuleState::Faulted));
            assert_eq!(compiled.1, interpreted.1);
            assert_eq!(compiled.2.lines().next(), interpreted.2.lines().next());
            assert!(
                compiled
                    .2
                    .contains("RangeError: Maximum call stack size exceeded"),
                "{compiled:?}"
            );
            let line = |s: &str| code.lines().position(|l| l.contains(s)).unwrap() + 1;
            let calls: &[&str] = if deep == "t.rec.depth" {
                &["1 + depth"]
            } else {
                &[": pong", "return ping"]
            };
            assert!(
                calls
                    .iter()
                    .any(|call| compiled.2.contains(&format!("main.js:{}:", line(call)))),
                "{compiled:?}"
            );
        }
    });
}

#[test]
fn recursion_through_a_trampoline_faults_at_its_source_site() {
    let code = r#"import { capability } from "luna";
function again(n) {
  if (n > 0) relay(n - 1);
}
function relay(n) {
  String(n);
  again(n);
}
export function load() {
  capability({ id: "t.recurse.mixed", effects: "read_only", summary: "Recurses via JavaScript.",
    args: { n: "integer" } }, (cx, { n }) => {
    again(n);
    return { n };
  });
}
"#;
    let built = build_ts("t.mixed", code);
    assert_eq!(
        built.output.entry("main.js#again").unwrap().form,
        Form::Compiled
    );
    assert_eq!(
        built.output.entry("main.js#relay").unwrap().form,
        Form::Interpreted
    );
    let run = |app: &mut App| {
        let shallow = app.invoke("t.recurse.mixed", json!({ "n": 4 })).unwrap();
        assert_eq!(shallow, json!({ "n": 4 }));
        let fault = app.invoke("t.recurse.mixed", json!({ "n": 1_000_000 }));
        fault.unwrap_err();
        shallow
    };
    let interpreted = outcome("t.mixed", code, None, &run);
    let before = luna_script::testing::trampolines();
    let compiled = outcome("t.mixed", code, Some(&built.library), &run);
    assert!(luna_script::testing::trampolines() > before + 4);
    assert_eq!(compiled.1, Some(ModuleState::Faulted));
    assert_eq!(compiled.1, interpreted.1);
    assert_eq!(compiled.2.lines().next(), interpreted.2.lines().next());
    assert!(
        compiled
            .2
            .contains("RangeError: Maximum call stack size exceeded"),
        "{compiled:?}"
    );
    assert!(compiled.2.contains("main.js:3:"), "{compiled:?}");
}

#[test]
fn recursive_calls_observe_reassigned_function_bindings() {
    let source = r#"import { capability } from "luna";
export function load() {
  function depth(n) {
    return n <= 0 ? 0 : 1 + depth(n - 1);
  }
  function replacement(n) {
    return 100;
  }
  capability({ id: "t.rebound.depth", effects: "read_only", summary: "Calls the bound function.",
    args: { n: "integer" } }, (cx, { n }) => ({ depth: depth(n) }));
  REASSIGN
}
"#;
    for assignment in ["depth = replacement;", "var depth = replacement;"] {
        let code = source.replace("REASSIGN", assignment);
        let built = build_ts("t.rebound", &code);
        let run = |app: &mut App| app.invoke("t.rebound.depth", json!({ "n": 10 })).unwrap();
        let compiled = outcome("t.rebound", &code, Some(&built.library), &run);
        assert_eq!(compiled.0, json!({ "depth": 100 }), "{assignment}");
    }
}

#[test]
fn a_parallel_system_handles_recursion_and_reports_stack_exhaustion() {
    let code = r#"import { component, system, u32 } from "luna";
const R = component("t.worker::Row", { n: u32, depth: u32 });
function depth(n) {
  return n <= 0 ? 0 : 1 + depth(n - 1);
}
export function load() {
  system({ name: "t.worker.recurse", stage: "fixed", parallel: true,
    query: { write: [R] }, run(chunk) {
      const row = chunk.write(R);
      for (let i = 0; i < chunk.len; i++) row.setDepth(i, depth(row.n(i)));
    },
  });
}
"#;
    let built = build_ts("t.worker", code);
    for key in ["main.js#depth", "main.js#load/system[t.worker.recurse].run"] {
        assert_eq!(built.output.entry(key).unwrap().form, Form::Compiled);
    }
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(4)
        .stack_size(1 << 20)
        .build()
        .unwrap();
    let run = |app: &mut App| {
        let component = id(app, "t.worker::Row");
        let bytes = |n: u32| [n.to_ne_bytes(), [0; 4]].concat();
        let row = bytes(10);
        let first = app.registry.spawn_raw(&[(component, &row)]).unwrap();
        for _ in 1..40_000 {
            app.registry.spawn_raw(&[(component, &row)]).unwrap();
        }
        let caller = rayon::current_thread_index().unwrap();
        let before = rayon::broadcast(|_| compiled_calls());
        app.run_fixed(1);
        assert_eq!(state(app, "t.worker"), Some(ModuleState::Enabled));
        let after = rayon::broadcast(|_| compiled_calls());
        assert!(
            before
                .iter()
                .zip(after)
                .enumerate()
                .any(|(i, (&a, b))| i != caller && b > a),
            "the compiled system must run on other pool threads"
        );
        assert_eq!(
            read(app, first, "t.worker::Row").unwrap(),
            [10u32.to_ne_bytes(); 2].concat()
        );
        app.registry
            .insert_raw(first, &[(component, &bytes(1_000_000))])
            .unwrap();
        app.run_fixed(1);
        serde_json::Value::Null
    };
    let (_, state, error) = pool.install(|| outcome("t.worker", code, Some(&built.library), &run));
    assert_eq!(state, Some(ModuleState::Faulted));
    assert!(
        error.starts_with("PANIC: RangeError: Maximum call stack size exceeded"),
        "{error}"
    );
    assert!(error.contains("main.js:4:"), "{error}");
}

#[test]
fn names_that_mangle_alike_or_like_emitted_ones_stay_apart_in_both_forms() {
    let code = r#"import { capability, component, f64, system } from "luna";


export const P = component("t.names::P", { x: f64, x$: f64, xS: f64 });

function clamp(x, lo, hi) {
  return x < lo ? lo : x > hi ? hi : x;
}

export function load() {
  system({ name: "t.names.step", query: { write: [P] },
    run(chunk) {
      const p = chunk.write(P);
      for (let i = 0; i < chunk.len; i++) {
        const t0 = p.x(i) + 1;
        p.setX(i, t0);
        p.setX$(i, p.xS(i) + 2);
      }
    },
  });
  capability({ id: "t.names.mix", effects: "read_only", summary: "Names.",
    args: { a: "number" } }, (cx, { a }) => {
    const v$ = a + 1;
    const vS = a + 2;
    const _v = a + 3;
    const __v = a + 4;
    const f0_clamp = 5, f1_clamp = 6, f2_clamp = 7, f3_clamp = 8;
    const t0 = clamp(a, 0, 1);
    const Some = 9, None = 10;
    const as = 11, as_ = 12;
    return { v$, vS, _v, __v, f: f0_clamp + f1_clamp + f2_clamp + f3_clamp + clamp(a, 0, 10), t0, Some, None, as, as_ };
  });
}
"#;
    let keys = [
        "main.js#load/system[t.names.step].run",
        "main.js#load/capability[t.names.mix]",
    ];
    let (r, ..) = same_in_both_forms("t.names", code, &keys, |app| {
        let bytes: Vec<u8> = [1.0f64, 2.0, 3.0]
            .iter()
            .flat_map(|x| x.to_ne_bytes())
            .collect();
        let e = spawn(app, &[("t.names::P", &bytes)]);
        app.update();
        let p = read(app, e, "t.names::P").unwrap();
        let p: Vec<f64> = (p.chunks(8))
            .map(|b| f64::from_ne_bytes(b.try_into().unwrap()))
            .collect();
        json!([app.invoke("t.names.mix", json!({ "a": 4 })).unwrap(), p])
    });
    assert_eq!(
        r,
        json!([
            { "v$": 5, "vS": 6, "_v": 7, "__v": 8, "f": 30, "t0": 1, "Some": 9, "None": 10, "as": 11, "as_": 12 },
            [2.0, 5.0, 3.0]
        ])
    );
}

#[test]
fn a_compiled_system_gets_the_calls_of_run_the_interpreter_gets() {
    // Small chunks reach `run` batched into one call: what runs once per call (a `return`, a
    // send outside the row loop, `chunk.len`) runs as often in both forms.
    let code = r#"import { channel, component, f64, system, u32 } from "luna";


export const A = component("t.calls::A", { x: f64 });
export const B = component("t.calls::B", { y: u32 });
export const Calls = channel("t.calls::Calls", { rows: u32 });

export function load() {
  system({ name: "t.calls.each", stage: "fixed", query: { write: [A] }, sends: [Calls],
    run(chunk) {
      chunk.send(Calls, { rows: chunk.len });
      const a = chunk.write(A);
      for (let i = 0; i < chunk.len; i++) {
        a.setX(i, a.x(i) + chunk.len);
        if (a.x(i) > 10) return;
      }
    },
  });
}
"#;
    let (r, ..) = same_in_both_forms(
        "t.calls",
        code,
        &["main.js#load/system[t.calls.each].run"],
        |app| {
            let x = |v: f64| v.to_ne_bytes();
            let es = [
                spawn(app, &[("t.calls::A", &x(20.0))]),
                spawn(app, &[("t.calls::A", &x(0.0)), ("t.calls::B", &[0; 4])]),
                spawn(app, &[("t.calls::A", &x(1.0)), ("t.calls::B", &[0; 4])]),
            ];
            app.run_fixed(1);
            let xs: Vec<f64> = (es.iter())
                .map(|e| {
                    f64::from_ne_bytes(read(app, *e, "t.calls::A").unwrap().try_into().unwrap())
                })
                .collect();
            json!(xs)
        },
    );
    // One call of three rows, which ends at the first.
    assert_eq!(r, json!([23.0, 0.0, 1.0]));
}

#[test]
fn a_thrown_error_names_the_position_of_what_is_thrown_in_both_forms() {
    // Whatever the message's last operand is: a literal, an operator, a call or an accessor.
    let messages = [
        "`k ${1}`",
        "`k ${x + 1}`",
        "`k ${Math.abs(1)}`",
        "`k ${a.x(i)}`",
        "`k ${x ** 2}`",
        "\"plain\"",
        "`k ${x}`",
    ];
    let throws: String = (messages.iter().enumerate())
        .map(|(k, m)| format!("        if (x === {k}) throw new RangeError({m});\n"))
        .collect();
    let code = format!(
        r#"import {{ component, f64, system }} from "luna";


export const A = component("t.throw::A", {{ x: f64 }});

export function load() {{
  system({{ name: "t.throw.each", stage: "fixed", query: {{ read: [A] }},
    run(chunk) {{
      const a = chunk.read(A);
      for (let i = 0; i < chunk.len; i++) {{
        const x = a.x(i);
{throws}      }}
    }},
  }});
}}
"#
    );
    let built = build_ts("t.throw", &code);
    let key = "main.js#load/system[t.throw.each].run";
    assert_eq!(built.output.form(key), Some(Form::Compiled));
    for (k, _) in messages.iter().enumerate() {
        let run = |app: &mut App| {
            spawn(app, &[("t.throw::A", &(k as f64).to_ne_bytes())]);
            app.run_fixed(1);
            Value::Null
        };
        let interpreted = outcome("t.throw", &code, None, &run);
        let compiled = outcome("t.throw", &code, Some(&built.library), &run);
        assert_eq!(compiled, interpreted, "{}", messages[k]);
        // The `new` of line 12 + k, after `if (x === k) throw `.
        let at = format!("main.js:{}:28", 12 + k);
        assert!(
            interpreted.2.contains(&at),
            "{}: {}",
            messages[k],
            interpreted.2
        );
    }
}

#[test]
fn a_handler_result_parses_to_the_same_json_in_both_forms() {
    // `JSON.stringify` writes integers below 1e21 as digits, which parse as integers while they
    // fit 64 bits; any other number parses as a double.
    // A number whose shortest digits a JSON reader may read a unit in the last place off
    // (3.4028234663852886e38) reads the same in both forms too.
    let code = r#"import { capability } from "luna";


export function load() {
  capability({ id: "t.json.numbers", effects: "read_only", summary: "Numbers.",
    args: { x: "number" } }, (cx, { x }) => {
    return { a: 9007199254740992 * x, b: 1152921504606846976 * x, c: -0 * x, d: 1e21 * x,
      e: 0.1 * x, f: -9223372036854775808 * x, g: 18446744073709551616 * x, h: -9223372036854777856 * x,
      i: 3.4028234663852886e38 * x, j: 5e-324 * x, k: 1.7976931348623157e308 * x };
  });
}
"#;
    let (r, ..) = same_in_both_forms(
        "t.json",
        code,
        &["main.js#load/capability[t.json.numbers]"],
        |app| app.invoke("t.json.numbers", json!({ "x": 1 })).unwrap(),
    );
    assert_eq!(r["a"], json!(9007199254740992u64));
    assert_eq!(r["b"], json!(1152921504606847000u64));
}

#[test]
fn a_stored_nan_is_the_nan_literal_in_both_forms() {
    // 0 / 0 at run time, a NaN `Math.max` passes on from `luna.math`'s `log1p`, NaNs with a
    // sign and a payload read from the row, and the negative NaN of a square root of a negative
    // number, stored through the view, in a record and in an event.
    let code = r#"import { channel, component, f32, f64, system } from "luna";


export const A = component("t.nan::A", { x: f64, y: f32, z: f64, w: f32 });
export const B = component("t.nan::B", { x: f64, y: f32 });
export const C = component("t.nan::C", { x: f64, y: f32 });
export const Seen = channel("t.nan::Seen", { x: f64, y: f32 });

export function load() {
  system({ name: "t.nan.store", stage: "fixed", query: { write: [A] }, writes: [B, C], sends: [Seen],
    run(chunk) {
      const a = chunk.write(A);
      for (let i = 0; i < chunk.len; i++) {
        const x = a.x(i), y = a.y(i), z = a.z(i);
        a.setX(i, x / x);
        a.setY(i, y);
        a.setZ(i, Math.max(1, Math.log1p(-2 - x)));
        a.setW(i, z);
        chunk.commands.insert(chunk.entity(i), B, { x: z, y });
        chunk.send(Seen, { x: z, y });
        const s = Math.fround(Math.sin(0.1));
        chunk.commands.insert(chunk.entity(i), C, { x: Math.sqrt(0 - s), y: Math.sqrt(Math.fround(Math.fround(0) - s)) });
      }
    },
  });
}
"#;
    let (r, ..) = same_in_both_forms(
        "t.nan",
        code,
        &["main.js#load/system[t.nan.store].run"],
        |app| {
            let mut bytes = Vec::new();
            bytes.extend(0.0f64.to_ne_bytes());
            bytes.extend(0x7f80_0001u32.to_ne_bytes());
            bytes.extend([0; 4]);
            bytes.extend(0xfff8_0000_dead_beefu64.to_ne_bytes());
            bytes.extend(0xffc0_0000u32.to_ne_bytes());
            bytes.extend([0; 4]);
            let e = spawn(app, &[("t.nan::A", &bytes)]);
            app.run_fixed(1);
            let hex = |b: Vec<u8>| b.iter().map(|x| format!("{x:02x}")).collect::<String>();
            // The event's bytes are in the snapshot, without the host's blobs that name the form.
            let host = app.registry.find_singleton(luna_script::MODULE).unwrap();
            for name in [luna_script::SCRIPTS, luna_script::LIBRARIES] {
                let b = app.registry.blob_id(name).unwrap();
                app.registry.set_blob(host, b, Vec::new());
            }
            let snapshot = app.registry.snapshot(true);
            let event = [
                0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xf8, 0x7f, 0x00, 0x00, 0xc0, 0x7f,
            ];
            let has = snapshot.windows(event.len()).any(|w| w == event);
            let a = hex(read(app, e, "t.nan::A").unwrap());
            let c = hex(read(app, e, "t.nan::C").unwrap());
            json!([a, hex(read(app, e, "t.nan::B").unwrap()), has, c])
        },
    );
    // x: 7ff8…, y: 7fc0…, z: 7ff8…, w: 7fc0…, little-endian.
    assert_eq!(
        r[0],
        "000000000000f87f0000c07f00000000000000000000f87f0000c07f00000000"
    );
    assert_eq!(r[1], "000000000000f87f0000c07f00000000");
    assert_eq!(r[2], true);
    assert_eq!(r[3], "000000000000f87f0000c07f00000000");
}

#[test]
fn a_nan_a_system_does_not_store_keeps_its_bits_in_both_forms() {
    // `set` and `s32` are stored from NaNs with a sign and a payload; `kept` and `k32` never.
    let code = r#"import { component, f32, f64, system, u32 } from "luna";


export const R = component("t.kept::R", { x: f64, y: f32 });
export const A = component("t.kept::A", { set: f64, kept: f64, s32: f32, k32: f32 });
export const Tag = component("t.kept::Tag", { n: u32 });

export function load() {
  system({ name: "t.kept.store", stage: "fixed", query: { read: [R], write: [A] },
    run(chunk) {
      const r = chunk.read(R), a = chunk.write(A);
      for (let i = 0; i < chunk.len; i++) {
        a.setSet(i, r.x(i));
        a.setS32(i, r.y(i));
      }
    },
  });
}
"#;
    let (r, ..) = same_in_both_forms(
        "t.kept",
        code,
        &["main.js#load/system[t.kept.store].run"],
        |app| {
            let mut from = 0xfff8_0000_dead_beef_u64.to_ne_bytes().to_vec();
            from.extend(0xffc0_1234_u32.to_ne_bytes());
            from.extend([0; 4]);
            // One row whose unstored fields hold NaNs with payloads, copied into a call with
            // other small chunks' rows; 300 rows of numbers in a chunk of their own.
            let mut nans = 1.0f64.to_ne_bytes().to_vec();
            nans.extend(0x7ff8_0000_0000_0001_u64.to_ne_bytes());
            nans.extend(2.0f32.to_ne_bytes());
            nans.extend(0xffc0_0001_u32.to_ne_bytes());
            let one = spawn(app, &[("t.kept::R", &from), ("t.kept::A", &nans)]);
            let mut numbers = 1.0f64.to_ne_bytes().to_vec();
            numbers.extend(3.0f64.to_ne_bytes());
            numbers.extend(2.0f32.to_ne_bytes());
            numbers.extend(4.0f32.to_ne_bytes());
            let parts: [(&str, &[u8]); 3] = [
                ("t.kept::R", &from),
                ("t.kept::A", &numbers),
                ("t.kept::Tag", &[0; 4]),
            ];
            let many: Vec<_> = (0..300).map(|_| spawn(app, &parts)).collect();
            app.run_fixed(1);
            let hex = |b: Vec<u8>| b.iter().map(|x| format!("{x:02x}")).collect::<String>();
            let a = |e| hex(read(app, e, "t.kept::A").unwrap());
            let mut many: Vec<_> = many.into_iter().map(a).collect();
            many.dedup();
            json!([a(one), many])
        },
    );
    // set: 7ff8…, kept as it was, s32: 7fc0…, k32 as it was, little-endian.
    assert_eq!(r[0], "000000000000f87f010000000000f87f0000c07f0100c0ff");
    assert_eq!(
        r[1],
        json!(["000000000000f87f00000000000008400000c07f00008040"])
    );
}

/// The `f32`s of component `name` of `e`, as bits.
fn f32s(app: &App, e: luna_ecs::Entity, name: &str) -> Vec<u32> {
    let bytes = read(app, e, name).unwrap_or_default();
    let (fours, _) = bytes.as_chunks::<4>();
    fours.iter().map(|b| u32::from_ne_bytes(*b)).collect()
}

#[test]
fn a_record_written_after_it_is_stored_in_a_map_is_written_in_the_map() {
    let code = r#"import { capability, component, f32 } from "luna";


export const Health = component("t.alias::Health", { current: f32, max: f32 });

export function load() {
  capability({ id: "t.alias.hit", effects: "mutating", summary: "Hits `a`, `b` and `a` again.",
    args: { a: "entity", b: "entity", amount: "number" } },
    (cx, { a, b, amount }) => {
    const hurt = new Map();
    let hits = 0;
    for (const target of [a, b, a]) {
      const h = hurt.get(target) ?? cx.registry.get(target, Health);
      if (!h) continue;
      hurt.set(target, h);
      h.current = Math.max(0, Math.fround(h.current - amount));
      hits++;
    }
    for (const [target, h] of hurt) cx.commands.insert(target, Health, h);
    return { hits, hurt: hurt.size };
  });
}
"#;
    let keys = ["main.js#load/capability[t.alias.hit]"];
    let (r, ..) = same_in_both_forms("t.alias", code, &keys, |app| {
        let health = |c: f32, m: f32| [c.to_ne_bytes(), m.to_ne_bytes()].concat();
        let a = spawn(app, &[("t.alias::Health", &health(10.0, 10.0))]);
        let b = spawn(app, &[("t.alias::Health", &health(2.5, 10.0))]);
        let none = spawn(app, &[]);
        let hit = |app: &mut App, a: luna_ecs::Entity, b: luna_ecs::Entity| {
            let args = json!({ "a": a.to_bits(), "b": b.to_bits(), "amount": 3.1 });
            app.invoke("t.alias.hit", args).unwrap()
        };
        let results = [hit(app, a, b), hit(app, none, b)];
        app.update();
        json!([
            results,
            f32s(app, a, "t.alias::Health"),
            f32s(app, b, "t.alias::Health")
        ])
    });
    // `a` is hit twice through the one record the map and the local both hold.
    let bits = |x: f32| x.to_bits();
    let twice = 10.0f32 - 3.1 - 3.1;
    assert_eq!(
        r,
        json!([
            [{ "hits": 3, "hurt": 2 }, { "hits": 1, "hurt": 1 }],
            [bits(twice), bits(10.0)],
            [bits(0.0), bits(10.0)],
        ])
    );
}

#[test]
fn object_spread_of_a_known_shape_compiles() {
    let code = r#"import { array, bool, capability, component, entity, f32, u32 } from "luna";


export const Gun = component("t.spread::Gun", {
  range: f32, cooldown: f32, target: entity, shots: u32, on: bool, ids: array(u32, 3),
}, { default: { range: 20 } });

export function load() {
  capability({ id: "t.spread.reload", effects: "mutating", summary: "Sets the cooldown of `e`.",
    args: { e: "entity", cooldown: "number" } },
    (cx, { e, cooldown }) => {
    const t = cx.registry.get(e, Gun);
    if (!t) return { shots: -1, range: 0 };
    cx.commands.insert(e, Gun, { ...t, cooldown });
    const copy = { ...t, shots: t.shots + 1 };
    return { shots: copy.shots, range: copy.range };
  });
}
"#;
    let keys = ["main.js#load/capability[t.spread.reload]"];
    let (r, ..) = same_in_both_forms("t.spread", code, &keys, |app| {
        let mut gun = Vec::new();
        gun.extend(7.5f32.to_ne_bytes());
        gun.extend(f32::from_bits(0x7fc1_2345).to_ne_bytes());
        gun.extend(0x0000_0003_0000_0009u64.to_ne_bytes());
        gun.extend(41u32.to_ne_bytes());
        // A boolean byte that is neither 0 nor 1 reads true and is written back as 1.
        gun.extend([7, 0, 0, 0]);
        for id in [5u32, 6, 7, 0] {
            gun.extend(id.to_ne_bytes());
        }
        let e = spawn(app, &[("t.spread::Gun", &gun)]);
        let none = spawn(app, &[]);
        let ask = |app: &mut App, e: luna_ecs::Entity| {
            let args = json!({ "e": e.to_bits(), "cooldown": 0.25 });
            app.invoke("t.spread.reload", args).unwrap()
        };
        let results = [ask(app, e), ask(app, none)];
        app.update();
        json!([results, read(app, e, "t.spread::Gun")])
    });
    assert_eq!(
        r[0],
        json!([{ "shots": 42, "range": 7.5 }, { "shots": -1, "range": 0 }])
    );
    let bytes: Vec<u8> = serde_json::from_value(r[1].clone()).unwrap();
    assert_eq!(bytes[4..8], 0.25f32.to_ne_bytes());
    assert_eq!(bytes[20], 1, "{bytes:?}");
}

#[test]
fn array_methods_match_the_interpreter_at_edge_indices() {
    let code = r#"import { capability } from "luna";


/** The elements of `a` in order, as one number: NaN counts as 77 and -0 as 0.5. */
function sum(a) {
  let s = 0;
  for (const v of a) s = s * 31 + (v === v ? (v === 0 && 1 / v < 0 ? 0.5 : v) : 77);
  return s;
}

export function load() {
  capability({ id: "t.arrays.edges", effects: "read_only", summary: "Array methods at edge `i` and `j`.",
    args: { i: "integer", j: "integer" } },
    (cx, { i: ki, j: kj }) => {
    const edges = [0, -0, 1, 2, 3, -1, -2, 2.5, -7.5, 99, -99, NaN, Infinity, -Infinity];
    const i = edges[ki] ?? 0, j = edges[kj] ?? 0;
    const a = [1, NaN, -0, 2, 2];
    const sliced = a.slice(i, j), tail = a.slice(i);
    const index = a.indexOf(2, i), nan = a.indexOf(NaN), has = a.includes(NaN, i) ? 1 : 0;
    const zero = a.includes(0) ? 1 : 0;
    const removed = a.splice(i, j, 9, 8);
    const b = new Array(4).fill(i);
    const length = b.push(7);
    const popped = b.pop() ?? -1;
    b.fill(5, i, j);
    const c = [1, 2, 3];
    const cut = c.splice(i);
    const empty = [];
    const none = empty.pop() ?? -5;
    empty.push(i);
    let n = 0;
    if (n < c.length) c[n++] = 6;
    return {
      sliced: sum(sliced), tail: sum(tail), index, nan, has, zero, removed: sum(removed),
      a: sum(a), b: sum(b), length, popped, c: sum(c), cut: sum(cut), none, n,
      first: a[0] ?? -1, at: a[i] ?? -1, empty: sum(empty),
    };
  });
  capability({ id: "t.arrays.past", effects: "read_only", summary: "Writes past the end.",
    args: { i: "integer" } }, (cx, { i }) => {
    const known = new Map();
    known.set(1, 5);
    const a = [known.get(1), known.get(2)];
    a[i] = 3;
    a[i + 2] = 4;
    let seen = 0, holes = 0;
    for (const v of a) {
      if (v === undefined) {
        holes++;
        continue;
      }
      seen += v;
    }
    return { length: a.length, seen, holes, last: a[a.length - 1] ?? -1, at: a.indexOf(4),
      has: a.includes(3) ? 1 : 0, popped: a.pop() ?? -1 };
  });
  capability({ id: "t.arrays.length", effects: "read_only", summary: "An array of `n` zeros.",
    args: { n: "number" } }, (cx, { n }) => {
    return { length: new Array(n).fill(0).length };
  });
}
"#;
    let keys = [
        "main.js#sum",
        "main.js#load/capability[t.arrays.edges]",
        "main.js#load/capability[t.arrays.past]",
        "main.js#load/capability[t.arrays.length]",
    ];
    let (r, ..) = same_in_both_forms("t.arrays", code, &keys, |app| {
        let mut out = Vec::new();
        for i in 0..14 {
            for j in 0..14 {
                out.push(
                    app.invoke("t.arrays.edges", json!({ "i": i, "j": j }))
                        .unwrap(),
                );
            }
        }
        for i in [0, 1, 2, 3, 7] {
            out.push(app.invoke("t.arrays.past", json!({ "i": i })).unwrap());
        }
        for n in [
            json!(3),
            json!(0),
            json!(-1),
            json!(1.5),
            json!(4294967296.0),
        ] {
            let r = app.invoke("t.arrays.length", json!({ "n": n }));
            out.push(r.unwrap_or_else(|e| {
                let message = format!("{}: {}", e.status(), e.message());
                json!(error_at(&message).lines().collect::<Vec<_>>())
            }));
        }
        json!(out)
    });
    // `[1, NaN, -0, 2, 2]` with `i = 1`, `j = 2`.
    let one = &r[2 * 14 + 3];
    assert_eq!(one["index"], 3);
    assert_eq!(
        (one["nan"].clone(), one["has"].clone(), one["zero"].clone()),
        (json!(-1), json!(1), json!(1))
    );
    assert_eq!(one["length"], 5);
    assert_eq!(
        r[14 * 14 + 2],
        json!({ "length": 5, "seen": 12, "holes": 2, "last": 4, "at": 4, "has": 1, "popped": 4 })
    );
    assert_eq!(r[14 * 14 + 5], json!({ "length": 3 }));
    let fault = &r[14 * 14 + 7];
    assert!(
        fault[0]
            .as_str()
            .is_some_and(|e| e.contains("Invalid array length")),
        "{fault}"
    );
    assert!(
        fault[1]
            .as_str()
            .is_some_and(|e| e.contains("main.js:59:22")),
        "{fault}"
    );
}

#[test]
fn map_iterates_in_insertion_order_and_skips_entries_deleted_during_iteration() {
    let code = r#"import { capability } from "luna";


export function load() {
  capability({ id: "t.maps.walk", effects: "read_only", summary: "Walks a map that changes.",
    args: { gone: "integer", added: "integer" } },
    (cx, { gone, added }) => {
    const m = new Map();
    for (let k = 0; k < 5; k++) m.set(k, k * k);
    m.set(NaN, 50);
    m.set(-0, 60);
    let order = 0, steps = 0;
    for (const [k, v] of m) {
      order = order * 13 + (k === k ? k : 11) + v;
      if (steps === 1) {
        m.delete(gone);
        m.set(added, 7);
      }
      steps++;
      if (steps > 20) break;
    }
    const flags = new Map();
    flags.set(true, 1);
    flags.set(false, 2);
    flags.set(true, 3);
    return {
      order, steps, size: m.size, zero: m.get(0) ?? -1, nan: m.get(NaN) ?? -1,
      has: m.has(gone) ? 1 : 0, missing: m.get(77) ?? -1, deleted: m.delete(77) ? 1 : 0,
      flag: flags.get(true) ?? -1, flags: flags.size,
    };
  });
}
"#;
    let keys = ["main.js#load/capability[t.maps.walk]"];
    let (r, ..) = same_in_both_forms("t.maps", code, &keys, |app| {
        let mut out = Vec::new();
        for gone in 0..6 {
            for added in [0, 2, 4, 9] {
                let args = json!({ "gone": gone, "added": added });
                out.push(app.invoke("t.maps.walk", args).unwrap());
            }
        }
        json!(out)
    });
    // Deleting 3 at the second step and adding 9: 0, 1, 2, 4, NaN, 9 are visited, 0 being
    // the key -0 was set as.
    let one = &r[3 * 4 + 3];
    assert_eq!(
        (one["steps"].clone(), one["size"].clone()),
        (json!(6), json!(6))
    );
    assert_eq!(
        (one["zero"].clone(), one["nan"].clone()),
        (json!(60), json!(50))
    );
    assert_eq!(
        (one["flag"].clone(), one["flags"].clone()),
        (json!(3), json!(2))
    );
}

/// A module whose second system reads the events its first sends, from the cursor each row
/// holds.
const EVENTS: &str = r#"import { array, channel, component, entity, f32, f64, system, u32 } from "luna";


export const Hit = channel("t.ev::Hit", { target: entity, amount: f32, parts: array(u32, 2) });
export const Tally = component("t.ev::Tally", {
  cursor: f64, total: f64, seqs: f64, next: f64, count: u32, now: u32, resim: u32, mine: u32,
});

export function load() {
  system({ name: "t.ev.send", stage: "fixed", query: { read: [Tally] }, sends: [Hit],
    run(chunk) {
      for (let i = 0; i < chunk.len; i++) {
        chunk.send(Hit, { target: chunk.entity(i), amount: 1.5, parts: [3, 4] });
        chunk.send(Hit, { target: 0, amount: 2.25, parts: [5, 6] });
      }
    },
  });
  system({ name: "t.ev.read", stage: "fixed", after: ["t.ev.send"], query: { write: [Tally] },
    readsEvents: [Hit],
    run(chunk) {
      const t = chunk.write(Tally);
      for (let r = 0; r < chunk.len; r++) {
        const ev = chunk.events(Hit, t.cursor(r));
        let total = 0, seqs = 0, now = 0, resim = 0, mine = 0;
        for (let i = 0; i < ev.len; i++) {
          total += ev.amount(i) * ev.parts(i, 0) + ev.parts(i, 1) + i;
          seqs = seqs * 31 + ev.seq(i);
          if (ev.step(i) === chunk.step) now++;
          if (ev.resimulating(i)) resim++;
          if (ev.target(i) === chunk.entity(r)) mine++;
        }
        t.setTotal(r, total);
        t.setSeqs(r, seqs);
        t.setNext(r, ev.next);
        t.setCount(r, ev.len);
        t.setNow(r, now);
        t.setResim(r, resim);
        t.setMine(r, mine);
        t.setCursor(r, ev.next - 1);
      }
    },
  });
}
"#;

#[test]
fn a_system_reads_a_channel_s_events_from_a_cursor_the_same_in_both_forms() {
    let keys = [
        "main.js#load/system[t.ev.send].run",
        "main.js#load/system[t.ev.read].run",
    ];
    let tally = |cursor: f64| {
        let mut bytes = cursor.to_ne_bytes().to_vec();
        bytes.resize(48, 0);
        bytes
    };
    let (r, ..) = same_in_both_forms("t.ev", EVENTS, &keys, |app| {
        let e = spawn(app, &[("t.ev::Tally", &tally(0.0))]);
        let mut out = Vec::new();
        for _ in 0..2 {
            app.run_fixed(1);
            let b = read(app, e, "t.ev::Tally").unwrap();
            let f = |k: usize| f64::from_ne_bytes(b[8 * k..8 * k + 8].try_into().unwrap());
            let u = |k: usize| u32::from_ne_bytes(b[32 + 4 * k..36 + 4 * k].try_into().unwrap());
            out.push(json!([f(0), f(1), f(2), f(3), u(0), u(1), u(2), u(3)]));
        }
        json!(out)
    });
    // The first step reads both events; the second reads from the last one read on.
    let first = 1.5 * 3.0 + 4.0 + 2.25 * 5.0 + 6.0 + 1.0;
    assert_eq!(r[0], json!([1.0, first, 1.0, 2.0, 2, 2, 0, 1]));
    assert_eq!(r[1][3], json!(4.0));
    assert_eq!(r[1][4], json!(3));
    assert_eq!(r[1][5], json!(2));

    // A cursor that is no whole number from 0 up fails the system, as interpreted.
    let (_, state, error) = same_in_both_forms("t.ev", EVENTS, &keys, |app| {
        spawn(app, &[("t.ev::Tally", &tally(1.5))]);
        app.run_fixed(1);
        json!(null)
    });
    assert!(
        error.contains("1.5 is not an event cursor"),
        "{state:?} {error}"
    );
}

#[test]
fn events_read_again_under_the_same_name_inside_their_loop_are_not_read_by_its_number() {
    // The inner `ev` holds the events from cursor 1 on: fewer than the loop counts.
    let code = EVENTS.replace(
        "          total += ev.amount(i) * ev.parts(i, 0) + ev.parts(i, 1) + i;",
        "          const ev = chunk.events(Hit, 1);\n          total += ev.amount(i);",
    );
    assert_ne!(code, EVENTS);
    let code = code.replace("t.ev", "t.shadow");
    let built = build_ts("t.shadow", &code);
    let run = |app: &mut App| {
        let mut tally = 0f64.to_ne_bytes().to_vec();
        tally.resize(48, 0);
        let e = spawn(app, &[("t.shadow::Tally", &tally)]);
        app.run_fixed(1);
        let b = read(app, e, "t.shadow::Tally").unwrap();
        // The total is a NaN: `undefined` added to a number.
        json!(b[8..16])
    };
    let interpreted = outcome("t.shadow", &code, None, &run);
    assert_eq!(interpreted.1, Some(ModuleState::Enabled));
    assert_eq!(interpreted.0, json!(f64::NAN.to_ne_bytes()));
    assert_eq!(
        outcome("t.shadow", &code, Some(&built.library), &run),
        interpreted
    );
}

#[test]
fn a_captured_let_written_by_a_compiled_system_is_a_module_cell_reset_by_reload() {
    // `total` is the file's, `runs` is `load`'s; the system and `bump` write them compiled, and
    // `peek`, which builds a string, reads them interpreted.
    let code = r#"import { capability, component, f64, system } from "luna";


export const Seen = component("t.cell::Seen", { runs: f64, total: f64 });
let total = -0.5;

export function load() {
  let runs = 10, spare = 1;
  system({ name: "t.cell.count", stage: "fixed", query: { write: [Seen] },
    run(chunk) {
      const s = chunk.write(Seen);
      runs++;
      total += runs;
      for (let i = 0; i < chunk.len; i++) {
        s.setRuns(i, runs);
        s.setTotal(i, total);
      }
    },
  });
  capability({ id: "t.cell.bump", effects: "mutating", summary: "Adds to the runs.",
    args: { by: "number" } },
    (cx, { by }) => {
    runs += by;
    spare = runs / 0 - runs / 0;
    return { runs };
  });
  capability({ id: "t.cell.peek", effects: "read_only", summary: "The cells, as a script sees them." },
    (cx) => ({ runs, total, spare: `${spare}` }));
}
"#;
    let keys = [
        "main.js#load/system[t.cell.count].run",
        "main.js#load/capability[t.cell.bump]",
    ];
    let (r, ..) = same_in_both_forms("t.cell", code, &keys, |app| {
        let e = spawn(app, &[("t.cell::Seen", &[0; 16])]);
        let peek = |app: &mut App| app.invoke("t.cell.peek", json!({})).unwrap();
        let seen = |app: &App| {
            let b = read(app, e, "t.cell::Seen").unwrap();
            let f = |k: usize| f64::from_ne_bytes(b[8 * k..8 * k + 8].try_into().unwrap());
            json!([f(0), f(1)])
        };
        let mut out = vec![peek(app)];
        app.run_fixed(2);
        out.extend([seen(app), peek(app)]);
        out.push(app.invoke("t.cell.bump", json!({ "by": 2.5 })).unwrap());
        app.run_fixed(1);
        out.extend([seen(app), peek(app)]);
        // A reload declares the bindings again.
        app.reload_module("t.cell").unwrap();
        out.push(peek(app));
        app.run_fixed(1);
        out.extend([seen(app), peek(app)]);
        json!(out)
    });
    assert_eq!(r[0], json!({ "runs": 10, "total": -0.5, "spare": "1" }));
    assert_eq!(r[1], json!([12.0, 22.5]));
    assert_eq!(r[2], json!({ "runs": 12, "total": 22.5, "spare": "1" }));
    assert_eq!(r[3], json!({ "runs": 14.5 }));
    assert_eq!(r[4], json!([15.5, 38.0]));
    assert_eq!(r[5], json!({ "runs": 15.5, "total": 38, "spare": "NaN" }));
    assert_eq!(r[6], json!({ "runs": 10, "total": -0.5, "spare": "1" }));
    assert_eq!(r[7], json!([11.0, 10.5]));
}

#[test]
fn a_binding_an_interpreted_handler_assigns_a_boolean_is_no_cell_and_adds_as_one() {
    // `note` runs interpreted, since its argument is a string.
    let code = r#"import { capability } from "luna";


let last = 0;

export function load() {
  capability({ id: "t.last.note", effects: "mutating", summary: "Notes whether a word is long.",
    args: { s: "string" } },
    (cx, { s }) => {
    last = (s.length > 5);
    return { noted: 1 };
  });
  capability({ id: "t.last.bump", effects: "mutating", summary: "Adds one to the last." },
    (cx) => {
    last = last + 1;
    return { last };
  });
}
"#;
    let built = build_ts("t.last", code);
    let bump = built.output.entry("main.js#load/capability[t.last.bump]");
    let bump = bump.map(|e| (e.form, e.reason, e.detail.clone()));
    let detail = "captures 'last', which is assigned after it is initialised and is no module cell";
    assert_eq!(
        bump,
        Some((Form::Interpreted, Some(Reason::Capture), detail.into()))
    );
    let run = |app: &mut App| {
        let note = app.invoke("t.last.note", json!({ "s": "longword" }));
        let bump = app.invoke("t.last.bump", json!({}));
        json!([note.unwrap(), bump.unwrap()])
    };
    let interpreted = outcome("t.last", code, None, &run);
    assert_eq!(interpreted.0[1], json!({ "last": 2 }));
    assert_eq!(interpreted.1, Some(ModuleState::Enabled));
    assert_eq!(
        outcome("t.last", code, Some(&built.library), &run),
        interpreted
    );
}

#[test]
fn a_let_that_load_returns_before_declaring_is_uninitialised_in_both_forms() {
    let code = r#"import { capability } from "luna";


export function load() {
  capability({ id: "t.early.bump", effects: "mutating", summary: "Adds one." },
    (cx) => {
    n += 1;
    return { n };
  });
  const early = true;
  if (early) return;
  let n = 0;
}
"#;
    let built = build_ts("t.early", code);
    let bump = built.output.entry("main.js#load/capability[t.early.bump]");
    assert_eq!(bump.map(|e| e.form), Some(Form::Interpreted));
    let run = |app: &mut App| json!(app.invoke("t.early.bump", json!({})).is_ok());
    let interpreted = outcome("t.early", code, None, &run);
    assert_eq!(interpreted.0, json!(false));
    assert!(interpreted.2.contains("ReferenceError"), "{interpreted:?}");
    assert_eq!(
        outcome("t.early", code, Some(&built.library), &run),
        interpreted
    );
}

#[test]
fn a_record_s_array_field_reads_at_every_key_as_the_interpreter_does() {
    let code = r#"import { array, capability, component, f32 } from "luna";


export const Path = component("t.at::Path", { at: array(f32, 3) });

export function load() {
  capability({ id: "t.at.put", effects: "mutating", summary: "Gives `e` a path.",
    args: { e: "entity" } }, (cx, { e }) => {
    cx.commands.insert(e, Path, { at: [0.5, -0, 2.25] });
    return { done: true };
  });
  capability({ id: "t.at.read", effects: "read_only", summary: "The path at `i`.",
    args: { e: "entity", i: "number" } }, (cx, { e, i }) => {
    const p = cx.registry.get(e, Path);
    if (!p) return { at: -1, inv: 0, n: 0 };
    const at = p.at[i];
    return { at: at ?? -2, inv: 1 / (at ?? 1), n: p.at.length };
  });
}
"#;
    let (r, ..) = same_in_both_forms(
        "t.at",
        code,
        &["main.js#load/capability[t.at.read]"],
        |app| {
            let e = spawn(app, &[]).to_bits();
            app.invoke("t.at.put", json!({ "e": e })).unwrap();
            app.update();
            let keys = [-1.0, 0.0, -0.0, 1.0, 1.5, 2.0, 3.0, 4294967295.0];
            json!(keys.map(|i| app.invoke("t.at.read", json!({ "e": e, "i": i })).unwrap()))
        },
    );
    assert_eq!(r[1], json!({ "at": 0.5, "inv": 2, "n": 3 }));
    // -0 names element 0; element 1 is -0, whose inverse is -Infinity, which JSON has not.
    assert_eq!(r[2], r[1]);
    assert_eq!(r[3]["inv"], json!(null));
    assert_eq!(r[0], json!({ "at": -2, "inv": 1, "n": 3 }));
}

#[test]
fn try_finally_runs_finally_on_both_paths_and_a_rethrow_faults_at_its_throw() {
    let code = r#"import { capability, Status } from "luna";


let finals = 0;

function risky(mode) {
  if (mode === 1) throw new RangeError(`mode ${mode}`);
  if (mode === 2) throw new Status("NOT_FOUND", "nothing there");
  if (mode === 4) throw new Error("boom");
  return mode * 2;
}

export function load() {
  capability({ id: "t.try.run", effects: "read_only", summary: "Runs a mode.",
    args: { mode: "integer" } },
    (cx, { mode }) => {
    let log = 0, value = -1;
    try {
      value = risky(mode);
      log = log * 10 + 1;
      if (mode === 3) return { log, value: 100, inner: 0 };
    } catch (e) {
      log = log * 10 + 2;
      if (mode !== 1) throw e;
    } finally {
      log = log * 10 + 3;
      finals++;
    }
    let inner = 0;
    for (let k = 0; k < 3; k++) {
      try {
        try {
          inner += risky(k);
        } finally {
          inner += 100;
        }
      } catch {
        inner += 1000;
      }
    }
    try {
      risky(1);
    } catch (e) {
      try {
        inner += 0.5;
        throw e;
      } catch {
        inner += 0.25;
      } finally {
        finals++;
      }
    }
    return { log, value, inner };
  });
  capability({ id: "t.try.finals", effects: "read_only", summary: "How many finally blocks ran." },
    (cx) => ({ finals }));
}
"#;
    let keys = ["main.js#risky", "main.js#load/capability[t.try.run]"];
    let (r, state, error) = same_in_both_forms("t.try", code, &keys, |app| {
        let mut out = Vec::new();
        for mode in [0, 1, 3, 2, 4] {
            // A failure with the first frame of its stack, which is all a compiled one has.
            let first = |e: luna_app::CapError| {
                let text = format!("{e:?}");
                let lines = text.split("\\n").take(2);
                json!(lines.map(|l| l.trim_end_matches("\")")).collect::<Vec<_>>())
            };
            let r = app.invoke("t.try.run", json!({ "mode": mode }));
            out.push(r.unwrap_or_else(first));
            let finals = app.invoke("t.try.finals", json!({}));
            out.push(finals.unwrap_or_else(first));
        }
        json!(out)
    });
    // `inner`: 0 + 100, then two throws that run `finally` and are caught (100 + 1000 each),
    // and the error thrown again and caught inside the `catch`.
    assert_eq!(r[0], json!({ "log": 13, "value": 0, "inner": 2300.75 }));
    assert_eq!(r[1], json!({ "finals": 2 }));
    assert_eq!(r[2], json!({ "log": 23, "value": -1, "inner": 2300.75 }));
    assert_eq!(r[3], json!({ "finals": 4 }));
    // A `return` in the block leaves through `finally`.
    assert_eq!(r[4], json!({ "log": 1, "value": 100, "inner": 0 }));
    assert_eq!(r[5], json!({ "finals": 5 }));
    // The status thrown again is the caller's, and `finally` ran.
    assert_eq!(r[6], json!(["NotFound(\"nothing there"]));
    assert_eq!(r[7], json!({ "finals": 6 }));
    // An error thrown again faults the module where it was first thrown.
    assert_eq!(state, Some(ModuleState::Faulted));
    assert!(
        error.contains("Error: boom") && error.contains("main.js:9:25"),
        "{error}"
    );
}

#[test]
fn a_try_that_always_leaves_is_built_and_leaves_the_same_way_in_both_forms() {
    let code = r#"import { capability } from "luna";


let finals = 0;

function pick(k) {
  try {
    if (k > 0) throw new RangeError("x");
    return 1;
  } catch {
    return 2;
  }
}

function last(k) {
  let n = 0;
  for (let i = 0; i < 3; i++) {
    try {
      if (i === k) throw new RangeError("y");
      n += 1;
    } finally {
      n += 10;
      continue;
    }
  }
  return n;
}

export function load() {
  capability({ id: "t.leaves.pick", effects: "read_only", summary: "Leaves a try by both ways.",
    args: { k: "integer" } },
    (cx, { k }) => {
    try {
      if (k > 1) throw new RangeError("z");
      return { r: pick(k), n: last(k) };
    } catch {
      return { r: 3, n: last(k) };
    }
  });
  capability({ id: "t.leaves.twice", effects: "read_only", summary: "Returns through finally.",
    args: { k: "integer" } },
    (cx, { k }) => {
    try {
      return { v: k * 2, finals };
    } finally {
      finals++;
    }
  });
}
"#;
    let keys = [
        "main.js#pick",
        "main.js#last",
        "main.js#load/capability[t.leaves.pick]",
        "main.js#load/capability[t.leaves.twice]",
    ];
    let (r, state, _) = same_in_both_forms("t.leaves", code, &keys, |app| {
        let mut out = Vec::new();
        for k in [0, 1, 2] {
            out.push(app.invoke("t.leaves.pick", json!({ "k": k })).unwrap());
            out.push(app.invoke("t.leaves.twice", json!({ "k": k })).unwrap());
        }
        json!(out)
    });
    assert_eq!(state, Some(ModuleState::Enabled));
    assert_eq!(r[0], json!({ "r": 1, "n": 32 }));
    assert_eq!(r[1], json!({ "v": 0, "finals": 0 }));
    assert_eq!(r[2], json!({ "r": 2, "n": 32 }));
    assert_eq!(r[3], json!({ "v": 2, "finals": 1 }));
    assert_eq!(r[4], json!({ "r": 3, "n": 32 }));
    assert_eq!(r[5], json!({ "v": 4, "finals": 2 }));
}

#[test]
fn a_function_that_mutates_a_record_it_received_has_no_checked_entry() {
    // `hit` writes through the record it is given: compiled code calls it with the one object,
    // and nothing crosses to it from interpreted code, which runs its interpreted body.
    let code = r#"import { capability, component, f32 } from "luna";


export const Health = component("t.hit::Health", { current: f32, max: f32 });

function hit(h, amount) {
  h.current = Math.max(0, Math.fround(h.current - amount));
}

export function load() {
  capability({ id: "t.hit.twice", effects: "mutating", summary: "Hits `e` twice.",
    args: { e: "entity", amount: "number" } },
    (cx, { e, amount }) => {
    const h = cx.registry.get(e, Health);
    if (!h) return { left: -1 };
    hit(h, amount);
    hit(h, amount);
    cx.commands.insert(e, Health, h);
    return { left: h.current };
  });
  capability({ id: "t.hit.told", effects: "read_only", summary: "A hit, told.",
    args: { amount: "number" } },
    (cx, { amount }) => {
    const h = { current: 10, max: 10 };
    hit(h, amount);
    return { told: `${h.current} left` };
  });
}
"#;
    let keys = ["main.js#hit", "main.js#load/capability[t.hit.twice]"];
    let built = build_ts("t.hit", code);
    let told = built.output.entry("main.js#load/capability[t.hit.told]");
    assert_eq!(told.map(|e| e.form), Some(Form::Interpreted));
    let (r, ..) = same_in_both_forms("t.hit", code, &keys, |app| {
        let health = [10.0f32.to_ne_bytes(), 10.0f32.to_ne_bytes()].concat();
        let e = spawn(app, &[("t.hit::Health", &health)]);
        let args = json!({ "e": e.to_bits(), "amount": 3.25 });
        let twice = app.invoke("t.hit.twice", args).unwrap();
        app.update();
        // The interpreted handler's call of `hit` enters nothing compiled.
        let before = compiled_calls();
        let told = app.invoke("t.hit.told", json!({ "amount": 0.5 })).unwrap();
        assert_eq!(compiled_calls(), before);
        json!([twice, f32s(app, e, "t.hit::Health"), told])
    });
    assert_eq!(r[0], json!({ "left": 3.5 }));
    assert_eq!(r[1], json!([3.5f32.to_bits(), 10.0f32.to_bits()]));
    assert_eq!(r[2], json!({ "told": "9.5 left" }));
}

#[test]
fn a_handler_s_arguments_written_through_another_name_are_written_in_both_forms() {
    let code = r#"import { capability } from "luna";


function clamp(a) {
  a.amount = Math.max(0, a.amount);
}

export function load() {
  capability({ id: "t.args.named", effects: "read_only", summary: "Writes `x` by a second name.",
    args: { x: "number", amount: "number" } },
    (cx, args) => {
    const b = args;
    b.x = 99;
    return { ax: args.x };
  });
  capability({ id: "t.args.listed", effects: "read_only", summary: "Writes `x` in an array.",
    args: { x: "number", amount: "number" } },
    (cx, args) => {
    const list = [args];
    for (const each of list) each.x = 5;
    return { ax: args.x };
  });
  capability({ id: "t.args.clamped", effects: "read_only", summary: "Clamps `amount` in a helper.",
    args: { x: "number", amount: "number" } },
    (cx, args) => {
    clamp(args);
    return { amount: args.amount };
  });
  capability({ id: "t.args.direct", effects: "read_only", summary: "Writes `x` by its own name.",
    args: { x: "number", amount: "number" } },
    (cx, args) => {
    args.x += 1;
    return { ax: args.x };
  });
}
"#;
    let keys = [
        "main.js#clamp",
        "main.js#load/capability[t.args.named]",
        "main.js#load/capability[t.args.listed]",
        "main.js#load/capability[t.args.clamped]",
        "main.js#load/capability[t.args.direct]",
    ];
    let (r, ..) = same_in_both_forms("t.args", code, &keys, |app| {
        let args = json!({ "x": 1, "amount": -3 });
        let ids = ["named", "listed", "clamped", "direct"];
        let call = |id: &str| app.invoke(&format!("t.args.{id}"), args.clone()).unwrap();
        json!(ids.map(call))
    });
    assert_eq!(
        r,
        json!([{ "ax": 99 }, { "ax": 5 }, { "amount": 0 }, { "ax": 2 }])
    );
}

#[test]
fn a_helper_that_returns_the_record_it_received_returns_that_record() {
    let code = r#"import { capability, component, f64 } from "luna";


export const P = component("t.same::P", { x: f64, y: f64 });

function mk(v) {
  return { x: v };
}

function same(r) {
  return r;
}

function pick(r, other, first) {
  if (first) return r;
  return other;
}

export function load() {
  capability({ id: "t.same.made", effects: "read_only", summary: "Writes what a helper gave back.",
    args: { v: "number" } },
    (cx, { v }) => {
    const a = mk(v);
    const b = same(a);
    b.x = 99;
    return { ax: a.x, bx: b.x };
  });
  capability({ id: "t.same.read", effects: "read_only", summary: "The same of a component.",
    args: { e: "entity", first: "boolean" } },
    (cx, { e, first }) => {
    const p = cx.registry.get(e, P);
    const q = cx.registry.get(e, P);
    if (!p || !q) return { px: -1, qx: -1 };
    const got = pick(p, q, first);
    got.x += 10;
    return { px: p.x, qx: q.x };
  });
}
"#;
    let keys = [
        "main.js#mk",
        "main.js#same",
        "main.js#pick",
        "main.js#load/capability[t.same.made]",
        "main.js#load/capability[t.same.read]",
    ];
    let (r, ..) = same_in_both_forms("t.same", code, &keys, |app| {
        let p = [1.5f64.to_ne_bytes(), 2.5f64.to_ne_bytes()].concat();
        let e = spawn(app, &[("t.same::P", &p)]);
        let made = app.invoke("t.same.made", json!({ "v": 1 })).unwrap();
        let read = |app: &mut App, first: bool| {
            let args = json!({ "e": e.to_bits(), "first": first });
            app.invoke("t.same.read", args).unwrap()
        };
        json!([made, read(app, true), read(app, false)])
    });
    assert_eq!(r[0], json!({ "ax": 99, "bx": 99 }));
    assert_eq!(r[1], json!({ "px": 11.5, "qx": 1.5 }));
    assert_eq!(r[2], json!({ "px": 1.5, "qx": 11.5 }));
}

#[test]
fn a_spread_shares_the_arrays_of_the_record_it_copies() {
    let code = r#"import { array, capability, component, u32 } from "luna";


export const Gun = component("t.shallow::Gun", { shots: u32, ids: array(u32, 3) });

export function load() {
  capability({ id: "t.shallow.push", effects: "mutating", summary: "Changes a copy's array.",
    args: { e: "entity", z: "integer" } },
    (cx, { e, z }) => {
    const t = cx.registry.get(e, Gun);
    if (!t) return { n: -1, first: -1, shots: -1 };
    const copy = { ...t };
    copy.ids.push(9);
    if (z < copy.ids.length) copy.ids[z] = 77;
    copy.shots += 1;
    cx.commands.insert(e, Gun, { ...t, shots: copy.shots + 1 });
    return { n: t.ids.length, first: t.ids[0] ?? -1, shots: t.shots };
  });
}
"#;
    let keys = ["main.js#load/capability[t.shallow.push]"];
    let (r, ..) = same_in_both_forms("t.shallow", code, &keys, |app| {
        let mut gun = Vec::new();
        for id in [41u32, 5, 6, 7] {
            gun.extend(id.to_ne_bytes());
        }
        let e = spawn(app, &[("t.shallow::Gun", &gun)]);
        let args = json!({ "e": e.to_bits(), "z": 0 });
        let got = app.invoke("t.shallow.push", args).unwrap();
        app.update();
        json!([got, read(app, e, "t.shallow::Gun")])
    });
    // The array is the record's own; the number is the copy's.
    assert_eq!(r[0], json!({ "n": 4, "first": 77, "shots": 41 }));
    let bytes: Vec<u8> = serde_json::from_value(r[1].clone()).unwrap();
    let words: Vec<u32> = (bytes.as_chunks::<4>().0.iter())
        .map(|b| u32::from_ne_bytes(*b))
        .collect();
    assert_eq!(words, [43, 77, 6, 7]);
}

#[test]
fn new_array_checks_its_length_before_the_value_to_fill_with_is_evaluated() {
    let code = r#"import { capability } from "luna";


function boom(n) {
  if (n < 5) throw new Error("boom");
  return n;
}

export function load() {
  capability({ id: "t.fill.logged", effects: "read_only", summary: "Fills with what a push gives.",
    args: { n: "number" } },
    (cx, { n }) => {
    const log = [0];
    let made = -1;
    try {
      made = new Array(n).fill(log.push(1)).length;
    } catch {
      made = -2;
    }
    return { pushed: log.length, made };
  });
  capability({ id: "t.fill.thrown", effects: "read_only", summary: "Fills with what throws.",
    args: { n: "number" } },
    (cx, { n }) => {
    return { made: new Array(n).fill(boom(n)).length };
  });
}
"#;
    let keys = [
        "main.js#boom",
        "main.js#load/capability[t.fill.logged]",
        "main.js#load/capability[t.fill.thrown]",
    ];
    let (r, ..) = same_in_both_forms("t.fill", code, &keys, |app| {
        let logged = [-1.0, 1.5, 3.0].map(|n| {
            let r = app.invoke("t.fill.logged", json!({ "n": n }));
            r.unwrap()
        });
        json!(logged)
    });
    // No length: nothing is pushed. A length: the value is evaluated once.
    assert_eq!(r[0], json!({ "pushed": 1, "made": -2 }));
    assert_eq!(r[1], json!({ "pushed": 1, "made": -2 }));
    assert_eq!(r[2], json!({ "pushed": 2, "made": 3 }));
    // What is thrown is the length's error where there is no length, else the value's.
    for (n, thrown) in [
        (-1.0, "RangeError: Invalid array length"),
        (2.0, "Error: boom"),
    ] {
        let (_, state, error) = same_in_both_forms("t.fill", code, &keys, |app| {
            let _ = app.invoke("t.fill.thrown", json!({ "n": n }));
            json!(null)
        });
        assert_eq!(state, Some(ModuleState::Faulted));
        assert!(error.contains(thrown), "{n}: {error}");
    }
}

/// What `run` gives on module `name` of `edited`, run with the library built from `built`, and
/// the module's `script.list` counts.
fn with_old_library(
    name: &str,
    built: &str,
    edited: &str,
    run: impl Fn(&mut App) -> Value,
) -> (Value, Value) {
    let library = build_ts(name, built).library;
    let mut app = app();
    luna_script::add_library(&mut app, name, Library::File(library));
    script(&mut app, name, "", edited).unwrap();
    let r = run(&mut app);
    let listed = listed(&mut app, name);
    let counts = ["form", "compiled", "stale"].map(|k| listed[k].clone());
    (r, json!(counts))
}

#[test]
fn a_captured_let_that_an_edit_gives_a_writer_is_read_as_the_edit_writes_it() {
    let code = r#"import { capability } from "luna";


export function load() {
  let speed = 2;
  capability({ id: "t.speed.get", effects: "read_only", summary: "The speed." },
    (cx) => ({ speed }));
}
"#;
    let edited = code.replace(
        "\n}\n",
        r#"
  capability({ id: "t.speed.set", effects: "mutating", summary: "Sets the speed.",
    args: { v: "number" } }, (cx, { v }) => {
    speed = v;
    return { speed };
  });
}
"#,
    );
    let run = |app: &mut App| {
        let set = app.invoke("t.speed.set", json!({ "v": 40 })).ok();
        json!([set, app.invoke("t.speed.get", json!({})).unwrap()])
    };
    let (r, counts) = with_old_library("t.speed", code, code, run);
    assert_eq!(
        (r, counts),
        (json!([null, { "speed": 2 }]), json!(["compiled", 1, 0]))
    );
    let (r, counts) = with_old_library("t.speed", code, &edited, run);
    assert_eq!(r, json!([{ "speed": 40 }, { "speed": 40 }]));
    assert_eq!(counts, json!(["interpreted", 0, 1]));
}

#[test]
fn a_cell_whose_name_an_edit_declares_again_in_load_is_read_as_the_edit_declares_it() {
    let code = r#"import { capability } from "luna";


let count = 0;

function tick() {
  count++;
}

export function load() {
  capability({ id: "t.again.tick", effects: "mutating", summary: "Ticks." },
    (cx) => {
    tick();
    return { ticked: 1 };
  });
  capability({ id: "t.again.get", effects: "read_only", summary: "The count." },
    (cx) => ({ count }));
}
"#;
    let edited = code.replace(
        "export function load() {\n",
        "export function load() {\n  let count = 0;\n",
    );
    assert_ne!(edited, code);
    let run = |app: &mut App| {
        for _ in 0..2 {
            app.invoke("t.again.tick", json!({})).unwrap();
        }
        app.invoke("t.again.get", json!({})).unwrap()
    };
    let (r, counts) = with_old_library("t.again", code, code, run);
    assert_eq!(
        (r, counts),
        (json!({ "count": 2 }), json!(["compiled", 2, 0]))
    );
    let (r, counts) = with_old_library("t.again", code, &edited, run);
    assert_eq!(
        (r, counts),
        (json!({ "count": 0 }), json!(["interpreted", 0, 2]))
    );
}

/// A module with a function of every form once `EDITED` is loaded with the library of `FORMS`:
/// `step` compiles, `count` is edited, `label` builds a string, `words` captures one, `fresh` is
/// new, and the parallel `tally` writes a cell.
const FORMS: &str = r#"import { capability, component, f64, system } from "luna";


export const P = component("t.forms::P", { x: f64 });
let seen = 0;

export function load() {
  const names = ["a", "b"];
  system({ name: "t.forms.step", stage: "fixed", query: { write: [P] },
    run(chunk) {
      const p = chunk.write(P);
      for (let i = 0; i < chunk.len; i++) p.setX(i, p.x(i) + 1);
    },
  });
  system({ name: "t.forms.tally", stage: "fixed", parallel: true, query: { read: [P] },
    run(chunk) {
      seen += chunk.len;
    },
  });
  capability({ id: "t.forms.count", effects: "read_only", summary: "A count." },
    (cx) => ({ count: 1 }));
  capability({ id: "t.forms.label", effects: "read_only", summary: "A label." },
    (cx) => ({ label: `${seen}` }));
  capability({ id: "t.forms.words", effects: "read_only", summary: "How many names." },
    (cx) => ({ words: names.length }));
}
"#;

/// `FORMS` with `count` edited and `fresh` added.
fn edited_forms() -> String {
    let edited = FORMS.replace("({ count: 1 })", "({ count: 2 })");
    assert_ne!(edited, FORMS);
    edited + "\nexport function fresh(x) {\n  return x + 1;\n}\n"
}

/// An App with the module `t.forms`, `edited` or not, and the library of the one not edited.
fn forms_app(edited: bool) -> App {
    let built = build_ts("t.forms", FORMS);
    let mut app = app();
    luna_script::add_library(&mut app, "t.forms", Library::File(built.library));
    let code = if edited { edited_forms() } else { FORMS.into() };
    script(&mut app, "t.forms", "", &code).unwrap();
    app
}

/// `script.describe`'s functions of `t.forms`: key, position, form, reason and detail.
fn described_forms(app: &mut App) -> Vec<Value> {
    let d = app.invoke("script.describe", json!({ "module": "t.forms" }));
    let functions = d.unwrap()["functions"].clone();
    (functions.as_array().unwrap().iter())
        .map(|f| json!([f["key"], f["at"], f["form"], f["reason"], f["detail"]]))
        .collect()
}

#[test]
fn script_describe_lists_every_function_with_its_form_and_reason() {
    let at = |key: &str, at: &str, form: &str, reason: Value, detail: Value| {
        json!([
            format!("main.js#{key}"),
            format!("main.js:{at}"),
            form,
            reason,
            detail
        ])
    };
    let null = Value::Null;
    let stale = json!("compiled, but the module changed since the library was built");
    let interpreted = [
        at(
            "load",
            "7:8",
            "interpreted",
            json!("construct"),
            json!("registers the module, which runs interpreted"),
        ),
        at(
            "load/system[t.forms.tally].run",
            "16:8",
            "interpreted",
            json!("parallel_cell"),
            json!("a parallel system writes module cell 'seen'"),
        ),
        at(
            "load/capability[t.forms.label]",
            "23:5",
            "interpreted",
            json!("construct"),
            json!("uses a string outside a message (strings compile later)"),
        ),
        at(
            "load/capability[t.forms.words]",
            "25:5",
            "interpreted",
            json!("capture"),
            json!("captures 'names', an array"),
        ),
    ];
    let [load, tally, label, words] = interpreted;
    let step = |form: &str, detail: &Value| {
        at(
            "load/system[t.forms.step].run",
            "10:8",
            form,
            null.clone(),
            detail.clone(),
        )
    };
    let count = |form: &str, detail: &Value| {
        at(
            "load/capability[t.forms.count]",
            "21:5",
            form,
            null.clone(),
            detail.clone(),
        )
    };
    assert_eq!(
        described_forms(&mut forms_app(false)),
        [
            load.clone(),
            step("compiled", &null),
            tally.clone(),
            count("compiled", &null),
            label.clone(),
            words.clone(),
        ]
    );
    // An edit anywhere makes every function the library compiled stale.
    let fresh = at(
        "fresh",
        "28:8",
        "interpreted",
        null.clone(),
        json!("the library was built without it"),
    );
    assert_eq!(
        described_forms(&mut forms_app(true)),
        [
            load,
            step("stale", &stale),
            tally,
            count("stale", &stale),
            label,
            words,
            fresh
        ]
    );
}

#[test]
fn script_list_counts_compiled_interpreted_and_stale() {
    let counts = |app: &mut App| {
        let listed = listed(app, "t.forms");
        let counts = ["form", "compiled", "interpreted", "stale"].map(|k| listed[k].clone());
        json!(counts)
    };
    let mut app = forms_app(false);
    assert_eq!(counts(&mut app), json!(["compiled", 2, 4, 0]));
    let mut app = forms_app(true);
    assert_eq!(counts(&mut app), json!(["interpreted", 0, 5, 2]));
    // A stale function runs as its source says now.
    let count = app.invoke("t.forms.count", json!({})).unwrap();
    assert_eq!(count, json!({ "count": 2 }));
}

#[cfg(target_arch = "x86_64")]
#[test]
fn a_library_built_for_a_cpu_level_this_cpu_lacks_runs_interpreted_and_says_so() {
    let module = luna_script::testing::module(counter_app, COUNTER).unwrap();
    let manifest = std::fs::read_to_string(format!("{COUNTER}/luna.module")).unwrap();
    let built = luna_js2rs::testing::build_for(&module, &manifest, Some("x86-64-v3")).unwrap();
    let load = || {
        let mut app = app();
        let library = Library::File(built.library.clone());
        luna_script::add_library(&mut app, "example.counter_js", library);
        luna_script::load(&mut app, format!("{COUNTER}/luna.module")).unwrap();
        listed(&mut app, "example.counter_js")
    };
    use std::arch::is_x86_feature_detected as has;
    let v3 = has!("avx2") && has!("fma") && has!("bmi1") && has!("bmi2") && has!("lzcnt");
    if v3 && has!("movbe") {
        let runs = load();
        assert_eq!(runs["form"], "compiled", "{runs}");
    }
    let refused = luna_script::testing::with_cpu("baseline", load);
    assert_eq!(refused["form"], "interpreted", "{refused}");
    let why = refused["library_error"].as_str().unwrap_or_default();
    assert!(why.contains("x86-64-v3"), "{refused}");
}
