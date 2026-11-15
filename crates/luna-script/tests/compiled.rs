//! The example script modules compiled: their systems and helpers run from their libraries,
//! and every test, result, fault and Registry is the same as when they run interpreted.

mod common;

use std::path::{Path, PathBuf};

use common::*;
use luna_app::{App, ModuleState};
use luna_script::Library;
use luna_script::testing::{build_library, check_script_module, compiled_calls};
use luna_tsc::{Form, Reason};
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
    luna_script::load(&mut app, format!("{COUNTER}/counter.luna")).unwrap();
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

/// Debug builds check every function the typed tier generates before compiling it; a
/// function that fails the check fails its module's compile. A release build compiles without
/// the check, so there this test could not fail for a function the check refuses: it is
/// built only with debug assertions.
#[cfg(all(feature = "jit", debug_assertions))]
#[test]
fn the_verifier_accepts_every_function_of_the_example_modules() {
    use luna_script::testing::{Jit, jit_compile_times, jit_failures, with_jit};
    with_jit(Jit::Wait, || {
        for (make, dir) in example_modules() {
            let mut app = make();
            app.update();
            let functions = jit_compile_times().len();
            let listed = app.invoke("script.list", json!({})).unwrap();
            let jit = listed["scripts"][0]["jit"].as_u64().unwrap_or(0) as usize;
            assert!(jit > 0 && functions >= jit, "{dir}: {listed}, {functions}");
            assert_eq!(jit_failures(), Vec::<String>::new(), "{dir}");
        }
    });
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

/// Builds the one-file TypeScript module `name` of `code`.
fn build_ts(name: &str, code: &str) -> luna_tsc::testing::Built {
    let module = luna_tsc::Module {
        name: name.into(),
        files: vec![("main.ts".into(), code.into())],
        contracts: vec![],
        provides: vec![],
    };
    let manifest = format!("[module {name}]\nversion = \"0.1.0\"\n");
    luna_tsc::testing::build(&module, &manifest).unwrap_or_else(|e| panic!("{e}"))
}

/// What `run` returns on module `name` of `code`, linked to `library` or interpreted when
/// there is none, with the module's state and the first two lines of its error after.
type Outcome = (Value, Option<ModuleState>, String);

fn outcome(
    name: &str,
    code: &str,
    library: Option<&Path>,
    run: &dyn Fn(&mut App) -> Value,
) -> Outcome {
    let mut app = app();
    // The module ships compiled in both runs: a library that does not open leaves it
    // interpreted, as while its build is not done.
    let library = library.unwrap_or(Path::new("no-library-for-the-interpreted-form"));
    luna_script::add_library(&mut app, name, Library::File(library.to_path_buf()));
    ts(&mut app, name, "", code).unwrap();
    let r = run(&mut app);
    let e = error(&mut app, name);
    (
        r,
        state(&app, name),
        e.lines().take(2).collect::<Vec<_>>().join("\n"),
    )
}

/// Builds module `name` of `code`, checks that the functions `keys` compiled, and runs `run`
/// on it interpreted and compiled; the two outcomes must be equal. Returns the outcome.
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
import type { CapabilityContext, Entity } from "luna";

export const Health = component("t.falsy::Health", { hp: u32 });
export const Flag = component("t.falsy::Flag", { on: bool });

export function load(): void {
  capability({ id: "t.falsy.hp", effects: "read_only", summary: "The hit points of `e`, or -1.",
    args: { e: "entity" } }, (cx: CapabilityContext, { e }: { e: Entity }) => {
    const hp = cx.registry.get(e, Health)?.hp;
    if (!hp) return { hp: -1 };
    return { hp };
  });
  capability({ id: "t.falsy.on", effects: "read_only", summary: "Whether `e`'s flag is on.",
    args: { e: "entity" } }, (cx: CapabilityContext, { e }: { e: Entity }) => {
    const on = cx.registry.get(e, Flag)?.on;
    if (!on) return { on: 0 };
    return { on: 1 };
  });
}
"#;
    let keys = [
        "main.ts#load/capability[t.falsy.hp]",
        "main.ts#load/capability[t.falsy.on]",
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
import type { CapabilityContext, Entity } from "luna";

export const Pose = component("t.rec::Pose", { x: f32, n: i16, on: bool, who: entity });
export const Path = component("t.rec::Path", { at: array(f32, 2) });

export function load(): void {
  capability({ id: "t.rec.put", effects: "mutating", summary: "Gives `e` a pose and a path.",
    args: { e: "entity" } }, (cx: CapabilityContext, { e }: { e: Entity }) => {
    cx.commands.insert(e, Pose, { x: 0.1, n: -3, on: true, who: e });
    cx.commands.insert(e, Path, { at: [0.5, 2] });
    return { done: true };
  });
  capability({ id: "t.rec.pose", effects: "read_only", summary: "The pose of `e`.",
    args: { e: "entity" } }, (cx: CapabilityContext, { e }: { e: Entity }) => {
    const p = cx.registry.get(e, Pose);
    if (!p) throw new Status("NOT_FOUND", "no pose");
    return p;
  });
  capability({ id: "t.rec.path", effects: "read_only", summary: "The path of `e`.",
    args: { e: "entity" } }, (cx: CapabilityContext, { e }: { e: Entity }) => {
    const p = cx.registry.get(e, Path);
    if (!p) throw new Status("NOT_FOUND", "no path");
    return p;
  });
}
"#;
    let built = build_ts("t.rec", code);
    let path = built
        .output
        .entry("main.ts#load/capability[t.rec.path]")
        .unwrap();
    assert_eq!(
        (path.form, path.reason),
        (Form::Interpreted, Some(Reason::Construct))
    );
    let (r, ..) = same_in_both_forms(
        "t.rec",
        code,
        &["main.ts#load/capability[t.rec.pose]"],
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
import type { CapabilityContext, Chunk, Entity } from "luna";

export const Health = component("t.ent::Health", { hp: u32 });

export function load(): void {
  capability({ id: "t.ent.despawn", effects: "mutating", summary: "Despawns `e` plus `by`.",
    args: { e: "entity", by: "number" } }, (cx: CapabilityContext, { e, by }: { e: Entity; by: number }) => {
    cx.commands.despawn(e + by);
    return { done: true };
  });
  capability({ id: "t.ent.get", effects: "read_only", summary: "The hit points of `e` times `by` over `by`.",
    args: { e: "entity", by: "number" } }, (cx: CapabilityContext, { e, by }: { e: Entity; by: number }) => {
    return { hp: cx.registry.get(e * by / by, Health)?.hp ?? -1 };
  });
  capability({ id: "t.ent.edit", effects: "mutating", summary: "Edits `e` plus `by`.",
    args: { e: "entity", by: "number", op: "integer" } },
    (cx: CapabilityContext, { e, by, op }: { e: Entity; by: number; op: number }) => {
    const x = e + by;
    if (op === 0) cx.commands.insert(x, Health, { hp: 1 });
    if (op === 1) cx.commands.remove(x, Health);
    if (op === 2) cx.commands.attach(x, e);
    if (op === 3) cx.commands.attach(e, x);
    if (op === 4) cx.commands.detach(x);
    return { done: true };
  });
  system({ name: "t.ent.look", query: { read: [Health] }, reads: [Health],
    run(chunk: Chunk) {
      for (let i = 0; i < chunk.len; i++) {
        if (chunk.get(chunk.entity(i) - 0.5, Health)) return;
      }
    },
  });
}
"#;
    let keys = [
        "main.ts#load/capability[t.ent.despawn]",
        "main.ts#load/capability[t.ent.get]",
        "main.ts#load/capability[t.ent.edit]",
        "main.ts#load/system[t.ent.look].run",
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
fn a_function_that_calls_itself_runs_interpreted_and_overflows_as_the_interpreter_does() {
    let code = r#"import { capability } from "luna";
import type { CapabilityContext } from "luna";

function depth(n: number): number {
  return n <= 0 ? 0 : 1 + depth(n - 1);
}

function ping(n: number): void {
  if (n > 0) pong(n - 1);
}

function pong(n: number): void {
  if (n > 0) ping(n - 1);
}

export function load(): void {
  capability({ id: "t.rec.depth", effects: "read_only", summary: "How deep `n` recurses.",
    args: { n: "integer" } }, (cx: CapabilityContext, { n }: { n: number }) => {
    return { depth: depth(n) };
  });
  capability({ id: "t.rec.ping", effects: "read_only", summary: "Recurses `n` deep.",
    args: { n: "integer" } }, (cx: CapabilityContext, { n }: { n: number }) => {
    ping(n);
    return { n };
  });
}
"#;
    let built = build_ts("t.recurse", code);
    // An overflow faults the module, so each deep call runs in an App of its own. Its error
    // is the same but for the frame it names first: QuickJS-NG's limit counts the native frames
    // of the compiled caller too, so the recursion stops a call sooner or later.
    let calls = |calls: &'static [(&'static str, u32)]| {
        move |app: &mut App| {
            let ask = |&(id, n): &(&str, u32)| {
                let r = format!("{:?}", app.invoke(id, json!({ "n": n })));
                r.split("\\n").next().unwrap_or_default().to_string()
            };
            json!(calls.iter().map(ask).collect::<Vec<_>>())
        }
    };
    let first =
        |(r, state, e): Outcome| (r, state, e.lines().next().unwrap_or_default().to_string());
    let mut overflows = 0;
    for run in [
        calls(&[
            ("t.rec.ping", 10),
            ("t.rec.depth", 10),
            ("t.rec.ping", 1_000_000),
        ]),
        calls(&[("t.rec.ping", 10), ("t.rec.depth", 1_000_000)]),
    ] {
        let interpreted = first(outcome("t.recurse", code, None, &run));
        let before = compiled_calls();
        let compiled = first(outcome("t.recurse", code, Some(&built.library), &run));
        assert!(
            compiled_calls() > before,
            "nothing ran compiled: {compiled:?}"
        );
        assert_eq!(compiled, interpreted);
        overflows += usize::from(interpreted.2.contains("Maximum call stack size exceeded"));
    }
    assert_eq!(overflows, 2);
    for f in ["depth", "ping", "pong"] {
        let e = built.output.entry(&format!("main.ts#{f}")).unwrap();
        assert_eq!(
            (e.form, e.reason),
            (Form::Interpreted, Some(Reason::Construct)),
            "{f}: {}",
            e.detail
        );
        assert!(e.detail.contains("calls itself"), "{f}: {}", e.detail);
    }
}

#[test]
fn names_that_mangle_alike_or_like_emitted_ones_stay_apart_in_both_forms() {
    let code = r#"import { capability, component, f64, system } from "luna";
import type { CapabilityContext, Chunk } from "luna";

export const P = component("t.names::P", { x: f64, x$: f64, xS: f64 });

function clamp(x: number, lo: number, hi: number): number {
  return x < lo ? lo : x > hi ? hi : x;
}

export function load(): void {
  system({ name: "t.names.step", query: { write: [P] },
    run(chunk: Chunk) {
      const p = chunk.write(P);
      for (let i = 0; i < chunk.len; i++) {
        const t0 = p.x(i) + 1;
        p.setX(i, t0);
        p.setX$(i, p.xS(i) + 2);
      }
    },
  });
  capability({ id: "t.names.mix", effects: "read_only", summary: "Names.",
    args: { a: "number" } }, (cx: CapabilityContext, { a }: { a: number }) => {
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
        "main.ts#load/system[t.names.step].run",
        "main.ts#load/capability[t.names.mix]",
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
import type { Chunk } from "luna";

export const A = component("t.calls::A", { x: f64 });
export const B = component("t.calls::B", { y: u32 });
export const Calls = channel("t.calls::Calls", { rows: u32 });

export function load(): void {
  system({ name: "t.calls.each", stage: "fixed", query: { write: [A] }, sends: [Calls],
    run(chunk: Chunk) {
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
        &["main.ts#load/system[t.calls.each].run"],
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
import type {{ Chunk }} from "luna";

export const A = component("t.throw::A", {{ x: f64 }});

export function load(): void {{
  system({{ name: "t.throw.each", stage: "fixed", query: {{ read: [A] }},
    run(chunk: Chunk) {{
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
    let key = "main.ts#load/system[t.throw.each].run";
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
        let at = format!("main.ts:{}:28", 12 + k);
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
import type { CapabilityContext } from "luna";

export function load(): void {
  capability({ id: "t.json.numbers", effects: "read_only", summary: "Numbers.",
    args: { x: "number" } }, (cx: CapabilityContext, { x }: { x: number }) => {
    return { a: 9007199254740992 * x, b: 1152921504606846976 * x, c: -0 * x, d: 1e21 * x,
      e: 0.1 * x, f: -9223372036854775808 * x, g: 18446744073709551616 * x, h: -9223372036854777856 * x,
      i: 3.4028234663852886e38 * x, j: 5e-324 * x, k: 1.7976931348623157e308 * x };
  });
}
"#;
    let (r, ..) = same_in_both_forms(
        "t.json",
        code,
        &["main.ts#load/capability[t.json.numbers]"],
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
import type { Chunk } from "luna";

export const A = component("t.nan::A", { x: f64, y: f32, z: f64, w: f32 });
export const B = component("t.nan::B", { x: f64, y: f32 });
export const C = component("t.nan::C", { x: f64, y: f32 });
export const Seen = channel("t.nan::Seen", { x: f64, y: f32 });

export function load(): void {
  system({ name: "t.nan.store", stage: "fixed", query: { write: [A] }, writes: [B, C], sends: [Seen],
    run(chunk: Chunk) {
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
        &["main.ts#load/system[t.nan.store].run"],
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
import type { Chunk } from "luna";

export const R = component("t.kept::R", { x: f64, y: f32 });
export const A = component("t.kept::A", { set: f64, kept: f64, s32: f32, k32: f32 });
export const Tag = component("t.kept::Tag", { n: u32 });

export function load(): void {
  system({ name: "t.kept.store", stage: "fixed", query: { read: [R], write: [A] },
    run(chunk: Chunk) {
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
        &["main.ts#load/system[t.kept.store].run"],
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
