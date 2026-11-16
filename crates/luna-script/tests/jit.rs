//! The typed tier: at a trusted script module's load, the functions that type completely are
//! compiled in memory and linked as a module library's are, with the same Registry, events,
//! faults and statuses as on the interpreter and from a library.

#![cfg(not(target_arch = "wasm32"))]

mod common;

use std::sync::{Mutex, MutexGuard};

use common::*;
use luna_app::App;
use luna_script::testing::{Jit, compiled_calls, jit_modules, with_jit};

/// One test at a time: `jit_modules` counts the code of every thread.
fn serial() -> MutexGuard<'static, ()> {
    static LOCK: Mutex<()> = Mutex::new(());
    LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

/// The counter module without a library, installed for `test`.
fn tiered(test: &str) -> App {
    counter(&install(test).0, None)
}

#[cfg(not(feature = "jit"))]
#[test]
fn a_build_without_the_jit_feature_runs_typed_functions_interpreted() {
    let _serial = serial();
    with_jit(Jit::Wait, || {
        let mut app = tiered("no-feature");
        let before = compiled_calls();
        play(&mut app);
        assert_eq!(compiled_calls(), before);
        assert_eq!(jit_modules(), 0);
        let l = listed(&mut app, MODULE);
        assert_eq!(l["form"], "interpreted");
        assert!(l["jit"].is_null(), "{l}");
    });
}

#[cfg(feature = "jit")]
mod tier {
    use std::path::Path;

    use luna_app::ModuleState;
    use luna_script::testing::{captures_encoded, trampolines};
    use luna_script::{Library, ScriptSettings};
    use serde_json::{Value, json};

    use super::*;

    #[test]
    fn a_module_without_a_library_runs_its_typed_functions_through_the_typed_tier() {
        let _serial = serial();
        let mut tier = with_jit(Jit::Wait, || {
            let mut app = tiered("tier");
            for key in [INCREMENT, SCALE, CLOCK, SCALED, GAIN_SET] {
                assert_eq!(function(&mut app, key)["form"], "jit", "{key}");
            }
            let before = compiled_calls();
            play(&mut app);
            // Two systems a frame, from the first frame boundary on.
            assert!(compiled_calls() >= before + 20);
            app
        });
        let mut interpreted = with_jit(Jit::Off, || tiered("tier-interpreted"));
        let before = compiled_calls();
        play(&mut interpreted);
        assert_eq!(compiled_calls(), before);
        assert_eq!(hash(&mut tier), hash(&mut interpreted));
    }

    #[test]
    fn a_function_runs_interpreted_until_its_code_lands_and_switches_at_a_frame_boundary() {
        let _serial = serial();
        let before = compiled_calls();
        let scaled = |app: &mut App| {
            let args = json!({ "e": 7, "value": 6, "gain": 7 });
            assert_eq!(
                app.invoke("counter_js.scaled", args).unwrap(),
                json!({ "v": 42 })
            );
        };
        let mut app = with_jit(Jit::Hold, || {
            let mut app = tiered("lands");
            play(&mut app);
            scaled(&mut app);
            app
        });
        assert_eq!(compiled_calls(), before, "nothing landed");
        with_jit(Jit::Wait, || {
            // Between frames nothing is linked.
            scaled(&mut app);
            assert_eq!(compiled_calls(), before);
            app.update();
            let landed = compiled_calls();
            assert!(landed > before, "the frame's systems ran the code");
            scaled(&mut app);
            assert_eq!(compiled_calls(), landed + 1);
        });
        // Eleven frames in two forms leave what eleven interpreted frames leave.
        let mut interpreted = with_jit(Jit::Off, || tiered("lands-interpreted"));
        play(&mut interpreted);
        interpreted.update();
        assert_eq!(hash(&mut app), hash(&mut interpreted));
    }

    #[test]
    fn every_app_of_a_process_that_loads_the_module_records_the_same_statuses() {
        let _serial = serial();
        let (manifest, lib) = install("statuses");
        let statuses = |library: Option<&Path>| {
            let app = counter(&manifest, library.map(|l| Library::File(l.into())));
            let host = app.registry.find_singleton(luna_script::MODULE).unwrap();
            let blob = app.registry.blob_id(luna_script::SCRIPTS).unwrap();
            let mut all: Value =
                serde_json::from_slice(app.registry.blob(host, blob).unwrap()).unwrap();
            // Each load opens its own copy of the library file.
            all[MODULE].as_object_mut().unwrap().remove("shadow");
            all
        };
        with_jit(Jit::Wait, || {
            for library in [None, Some(lib.as_path())] {
                let first = statuses(library);
                assert_eq!(first, statuses(library), "{}", library.is_some());
            }
        });
    }

    #[test]
    fn a_stale_library_links_nothing_and_every_function_luna_tsc_types_goes_to_the_typed_tier() {
        let _serial = serial();
        let (manifest, lib) = install("stale-to-tier");
        edit(
            &manifest,
            "const v = value * gain;",
            "const v = value * gain + 1;",
        );
        with_jit(Jit::Wait, || {
            let mut app = counter(&manifest, Some(Library::File(lib)));
            // The edited function, the ones the edit left, and ones the library never compiled.
            for key in [
                SCALED,
                SCALE,
                INCREMENT,
                GAIN_SET,
                SCALED_SUM,
                SPAWN_COUNTER,
            ] {
                assert_eq!(function(&mut app, key)["form"], "jit", "{key}");
            }
            // The library is hand-written: `luna-tsc` does not type its `relayed`, which stays
            // as the stale library left it.
            assert_eq!(function(&mut app, "counter.ts#relayed")["form"], "stale");
            let l = listed(&mut app, MODULE);
            assert_eq!(
                (&l["form"], &l["compiled"], &l["stale"]),
                (&json!("jit"), &json!(0), &json!(11))
            );
            assert!(l["jit"].as_u64() >= Some(5), "{l}");
            let why = l["library_error"].as_str().unwrap_or_default();
            assert!(why.starts_with("the library is stale"), "{l}");
            let e = spawned(&mut app);
            app.invoke("counter_js.gain.set", json!({ "gain": 3 }))
                .unwrap();
            for _ in 0..10 {
                app.update();
            }
            // Scaled in the fixed stage before the frame's step: (11 - 1) * 3, plus the
            // edit's 1.
            assert_eq!(
                u32_of(&app, e, "example.counter_js::Scaled"),
                Some(10 * 3 + 1)
            );
        });
    }

    #[test]
    fn script_describe_gives_jit_as_the_form_of_a_function_the_typed_tier_compiled() {
        let _serial = serial();
        with_jit(Jit::Wait, || {
            let mut app = tiered("describe");
            let f = function(&mut app, SCALED);
            assert_eq!((&f["form"], &f["reason"]), (&json!("jit"), &Value::Null));
            assert!(f["at"].as_str().unwrap().starts_with("counter.ts:"), "{f}");
            // A function that does not type runs interpreted, as with a library.
            let d = app
                .invoke("script.describe", json!({ "module": MODULE }))
                .unwrap();
            let forms = d["functions"].as_array().unwrap().iter();
            let forms: Vec<&str> = forms.filter_map(|f| f["form"].as_str()).collect();
            assert!(forms.contains(&"interpreted"), "{forms:?}");
            assert!(!forms.contains(&"compiled"), "{forms:?}");
        });
    }

    #[test]
    fn script_list_counts_jit_functions() {
        let _serial = serial();
        with_jit(Jit::Wait, || {
            let mut app = tiered("list");
            let l = listed(&mut app, MODULE);
            let d = app
                .invoke("script.describe", json!({ "module": MODULE }))
                .unwrap();
            let all = d["functions"].as_array().unwrap();
            let jit = all.iter().filter(|f| f["form"] == "jit").count();
            assert!(jit >= 5, "{d}");
            assert_eq!((&l["form"], &l["library"]), (&json!("jit"), &Value::Null));
            assert_eq!(l["jit"], jit);
            assert_eq!(l["interpreted"], all.len() - jit);
        });
        let mut app = with_jit(Jit::Off, || tiered("list-off"));
        let l = listed(&mut app, MODULE);
        assert_eq!(
            (&l["form"], &l["jit"]),
            (&json!("interpreted"), &Value::Null)
        );
    }

    /// A system that stores `Src`'s number in an `f64` and an `f32` of each row.
    const NANS: &str = r#"
import { component, f32, f64, system } from "luna";
const Src = component("t.tnan::Src", { x: f64 });
const Dst = component("t.tnan::Dst", { d: f64, f: f32 });
export function load() {
  system({ name: "t.tnan.store", query: { read: [Src], write: [Dst] }, run(chunk) {
    const s = chunk.read(Src), d = chunk.write(Dst);
    for (let i = 0; i < chunk.len; i++) { d.setD(i, s.x(i)); d.setF(i, s.x(i)); }
  }});
}
"#;

    #[test]
    fn a_nan_a_tiered_module_stores_is_the_nan_literal_before_and_after_its_code_lands() {
        let _serial = serial();
        // A module that is neither `platform` nor shipped compiled: `Dst` after a frame over
        // a negative NaN with a payload, and the compiled calls the frame made.
        let stored = |mode: Jit| {
            with_jit(mode, || {
                let mut app = app();
                script(&mut app, "t.tnan", "", NANS).unwrap();
                let src = 0xfff8_0000_dead_beef_u64.to_ne_bytes();
                let parts: [(&str, &[u8]); 2] = [("t.tnan::Src", &src), ("t.tnan::Dst", &[0; 16])];
                let e = spawn(&mut app, &parts);
                let before = compiled_calls();
                app.update();
                let dst = read(&app, e, "t.tnan::Dst").unwrap();
                (dst, compiled_calls() - before)
            })
        };
        let mut literal = f64::NAN.to_ne_bytes().to_vec();
        literal.extend(f32::NAN.to_ne_bytes());
        literal.extend([0; 4]);
        assert_eq!(stored(Jit::Hold), (literal.clone(), 0), "interpreted");
        assert_eq!(stored(Jit::Wait), (literal, 1), "through its code");
        // Without the tier the same module keeps the bits its engine stores.
        assert_ne!(stored(Jit::Off).0[..8], f64::NAN.to_ne_bytes());
    }

    #[test]
    fn a_sandboxed_module_and_script_eval_never_get_the_typed_tier() {
        let _serial = serial();
        let (before, modules) = (compiled_calls(), jit_modules());
        with_jit(Jit::Wait, || {
            let mut app = sandboxed_app();
            let manifest = install("sandboxed").0;
            luna_script::load(&mut app, &manifest).unwrap();
            let l = listed(&mut app, MODULE);
            assert_eq!(
                (&l["form"], &l["jit"]),
                (&json!("interpreted"), &Value::Null)
            );
            play(&mut app);

            let mut app = eval_app();
            let code = "function twice(x: number): number { return x * 2; }\n\
                        let s = 0;\n\
                        for (let i = 0; i < 100; i++) s += twice(i);\n\
                        return s;";
            let r = app.invoke("script.eval", json!({ "code": code })).unwrap();
            assert_eq!(r["value"], 9900);
            app.update();
        });
        assert_eq!((compiled_calls(), jit_modules()), (before, modules));
    }

    /// How many compiled calls, trampolines and capture records this thread made.
    fn counts() -> [u64; 3] {
        [compiled_calls(), trampolines(), captures_encoded()]
    }

    /// What the counter's checked entries, trampolines, captures and faults give, and how
    /// many compiled calls, trampolines and capture records the load and each step took.
    fn scenario(manifest: &Path, library: Option<&Path>) -> (Vec<String>, Vec<[u64; 3]>) {
        let (mut log, mut took) = (Vec::new(), Vec::new());
        let since = |before: [u64; 3]| [0, 1, 2].map(|k| counts()[k] - before[k]);
        let before = counts();
        let mut app = counter(manifest, library.map(|l| Library::File(l.into())));
        // The typed tier's code lands.
        app.update();
        took.push(since(before));
        let mut results = Vec::new();
        let mut step = |app: &mut App, name: &str, args: Value| {
            let before = counts();
            let r = app.invoke(name, args.clone());
            took.push(since(before));
            results.push(format!("{name} {args} = {r:?}"));
        };
        step(&mut app, "counter_js.spawn", json!({ "count": 5 }));
        step(
            &mut app,
            "counter_js.scaled",
            json!({ "e": 7, "value": 6, "gain": 7 }),
        );
        for gain in [3, 5] {
            step(&mut app, "counter_js.gain.set", json!({ "gain": gain }));
        }
        step(&mut app, "counter_js.gains", json!({}));
        step(&mut app, "counter_js.relayed", json!({ "a": 1, "b": 2 }));
        for k in [1, 3] {
            step(&mut app, "counter_js.times", json!({ "k": k }));
        }
        step(&mut app, "counter_js.gain.set", json!({ "gain": -1 }));
        for _ in 0..3 {
            app.update();
        }
        let state = format!("{:x}", hash(&mut app));
        // An argument of another type runs the interpreted body, whose throw faults.
        let args = json!({ "e": "abc", "value": 4294967295u32, "gain": 2 });
        step(&mut app, "counter_js.scaled", args);
        log.extend(results);
        log.push(state);
        log.push(first_two_lines(&overflow_of(manifest, library)));
        (log, took)
    }

    /// As `overflow`, after the frame the typed tier's code lands at.
    fn overflow_of(manifest: &Path, library: Option<&Path>) -> String {
        let mut app = counter(manifest, library.map(|l| Library::File(l.into())));
        app.update();
        app.invoke("counter_js.spawn", json!({ "count": 1 }))
            .unwrap();
        app.invoke("counter_js.gain.set", json!({ "gain": 4294967295u32 }))
            .unwrap();
        for _ in 0..3 {
            app.update();
        }
        assert_eq!(state(&app, MODULE), Some(ModuleState::Faulted));
        error(&mut app, MODULE)
    }

    #[test]
    fn checked_entries_trampolines_captures_and_faults_behave_as_with_a_compiled_library() {
        let _serial = serial();
        let (manifest, lib) = install("as-a-library");
        let (library, _) = with_jit(Jit::Off, || scenario(&manifest, Some(&lib)));
        let (interpreted, none) = with_jit(Jit::Off, || scenario(&manifest, None));
        let (tier, took) = with_jit(Jit::Wait, || scenario(&manifest, None));
        assert_eq!(tier, library);
        assert_eq!(tier, interpreted);
        assert!(none.iter().all(|t| *t == [0, 0, 0]), "{none:?}");
        // What the steps are, so forms that all did nothing do not pass.
        let has = |k: usize, text: &str| assert!(tier[k].contains(text), "{}", tier[k]);
        has(1, "Object {\"v\": Number(42)}");
        has(4, "Array [Number(3), Number(5)]");
        has(5, "Object {\"v\": Number(3)}");
        has(7, "Object {\"v\": Number(6)}");
        has(8, "gain -1 is not a u32");
        has(9, "counter abc times 2 overflows u32");
        let fault = tier.last().unwrap();
        assert!(fault.starts_with("PANIC: RangeError: counter "), "{fault}");
        assert!(fault.contains("counter.ts:"), "{fault}");
        // The library is written by hand and links functions `luna-tsc` does not type; the
        // typed tier runs the ones it types. The load encodes its callbacks' capture
        // records; the helper `scaled` is entered through its checked entry; each
        // `gain.set` handler calls the interpreted `remember` through the trampoline; the
        // handler that throws a status runs compiled too; an argument of another type runs
        // the interpreted body.
        assert!(took[0][2] >= 5, "{took:?}");
        assert_eq!(took[2], [1, 0, 0]);
        assert_eq!((took[3], took[4]), ([1, 1, 0], [1, 1, 0]));
        assert_eq!(took[9], [1, 0, 0]);
        assert_eq!(took[10], [0, 0, 0]);
        // The whole fault, past its first two lines: the frame that faulted, as the library
        // gives it, where the interpreter gives the chain of calls.
        let tier = with_jit(Jit::Wait, || overflow_of(&manifest, None));
        let compiled = with_jit(Jit::Off, || overflow_of(&manifest, Some(&lib)));
        let interpreted = with_jit(Jit::Off, || overflow_of(&manifest, None));
        assert_eq!(tier, compiled);
        assert!(
            interpreted.lines().count() > tier.lines().count(),
            "{interpreted}\n{tier}"
        );
    }

    /// The counter module installed for `test` in an App whose script host has the settings
    /// `set` leaves, and its `script.list` entry. No test mode is set, so the settings decide.
    fn listed_with(test: &str, set: impl FnOnce(&mut ScriptSettings)) -> Value {
        let manifest = install(test).0;
        let mut app = App::new();
        app.add_module(luna_script::ScriptHost).unwrap();
        let e = app.registry.find_singleton(luna_script::MODULE).unwrap();
        set(app.registry.get_mut::<ScriptSettings>(e).unwrap());
        luna_script::load(&mut app, &manifest).unwrap();
        let listed = listed(&mut app, MODULE);
        // The code a load started compiling is in memory before the next test counts.
        with_jit(Jit::Wait, || app.update());
        listed
    }

    #[test]
    fn the_jit_setting_defaults_on_in_debug_builds_and_off_in_release() {
        let _serial = serial();
        let listed = listed_with("setting-default", |_| {});
        let form = if cfg!(debug_assertions) {
            "jit"
        } else {
            "interpreted"
        };
        assert_eq!(listed["form"], form);
    }

    #[test]
    fn an_explicit_jit_setting_wins_over_the_build() {
        let _serial = serial();
        let on = listed_with("setting-on", |s| s.jit = luna_script::JIT_ON);
        assert_eq!(on["form"], "jit");
        let off = listed_with("setting-off", |s| s.jit = luna_script::JIT_OFF);
        assert_eq!(
            (&off["form"], &off["jit"]),
            (&json!("interpreted"), &Value::Null)
        );
    }

    #[test]
    fn sandboxed_modules_and_evals_never_get_the_typed_tier_even_with_jit_on() {
        let _serial = serial();
        let (before, modules) = (compiled_calls(), jit_modules());
        let sandboxed = listed_with("setting-sandboxed", |s| {
            (s.jit, s.trust) = (luna_script::JIT_ON, luna_script::TRUST_NONE);
        });
        let (form, jit) = (&sandboxed["form"], &sandboxed["jit"]);
        assert_eq!((form, jit), (&json!("interpreted"), &Value::Null));
        assert_eq!(sandboxed["trust"], "none");

        let mut app = App::new();
        app.add_module(luna_script::ScriptHost).unwrap();
        let e = app.registry.find_singleton(luna_script::MODULE).unwrap();
        let settings = app.registry.get_mut::<ScriptSettings>(e).unwrap();
        (settings.jit, settings.eval) = (luna_script::JIT_ON, 1);
        let code = "function twice(x: number): number { return x * 2; }\nreturn twice(21);";
        let r = app.invoke("script.eval", json!({ "code": code })).unwrap();
        assert_eq!(r["value"], 42);
        app.update();
        assert_eq!((compiled_calls(), jit_modules()), (before, modules));
    }

    #[test]
    fn code_memory_is_freed_when_the_module_unloads_and_a_reload_compiles_again() {
        let _serial = serial();
        let before = jit_modules();
        with_jit(Jit::Wait, || {
            let mut app = tiered("freed");
            app.update();
            assert_eq!(jit_modules(), before + 1);
            app.unload_module(MODULE).unwrap();
            app.update();
            assert_eq!(jit_modules(), before);
            app.enable_module(MODULE).unwrap();
            let calls = compiled_calls();
            play(&mut app);
            assert_eq!(jit_modules(), before + 1);
            assert!(compiled_calls() >= calls + 20);
            app.reload_module(MODULE).unwrap();
            app.update();
            assert_eq!(jit_modules(), before + 1);
            drop(app);
            assert_eq!(jit_modules(), before);
        });
    }

    /// A module with a capability `t_big.<name>` of the number `a` per handler (name and
    /// result), whose helper `big` sums `terms` sines of `a` in statements of 100 terms.
    fn big_and_small(terms: usize, handlers: &[(&str, &str)]) -> String {
        let line = vec!["Math.sin(a)"; 100].join(" + ");
        let lines = vec![format!("  s += {line};\n"); terms / 100].concat();
        let handlers: String = (handlers.iter())
            .map(|(name, result)| {
                format!(
                    "  capability({{ id: \"t_big.{name}\", effects: \"mutating\", summary: \"Test.\", \
                     args: {{ a: \"number\" }} }}, (cx, {{ a }}) => ({{ v: {result} }}));\n"
                )
            })
            .collect();
        format!(
            "import {{ capability }} from \"luna\";\nfunction big(a) {{\n  let s = 0;\n{lines}  return s;\n}}\n\
             export function load() {{\n{handlers}}}\n"
        )
    }

    #[test]
    fn a_function_too_large_for_the_tier_and_its_callers_run_interpreted_and_the_rest_through_it() {
        let _serial = serial();
        let source = big_and_small(60_000, &[("big", "big(a)"), ("small", "a + 1")]);
        let run = |mode: Jit| {
            with_jit(mode, || {
                let mut app = app();
                script(&mut app, "t.big", "", &source).unwrap();
                let calls = compiled_calls();
                let big = app.invoke("t_big.big", json!({ "a": 1 })).unwrap();
                let small = app.invoke("t_big.small", json!({ "a": 1 })).unwrap();
                let d = app.invoke("script.describe", json!({ "module": "t.big" }));
                let l = listed(&mut app, "t.big");
                (big, small, compiled_calls() - calls, d.unwrap(), l)
            })
        };
        let (big, small, calls, d, l) = run(Jit::Wait);
        assert_eq!(l["jit_error"], Value::Null, "{l}");
        assert_eq!(calls, 1, "only `small` ran its code");
        let form = |key: &str| {
            let all = d["functions"].as_array().unwrap().iter();
            let f = all
                .clone()
                .find(|f| f["key"].as_str().unwrap().ends_with(key));
            f.unwrap_or_else(|| panic!("{key}: {d}")).clone()
        };
        let f = form("#big");
        assert_eq!(f["form"], "interpreted", "{f}");
        assert!(f["reason"].as_str().unwrap().contains("locals"), "{f}");
        let (big_off, small_off, ..) = run(Jit::Off);
        assert_eq!((big, small), (big_off, small_off));
    }

    #[test]
    fn objects_arrays_maps_cells_and_try_run_through_the_typed_tier() {
        let _serial = serial();
        let source = r#"import { capability } from "luna";
let n = 0;
function twice(a) {
  return a * 2;
}
function longest(a) {
  const xs = [a, a + 1];
  xs.push(a * 3);
  return xs.length;
}
export function load() {
  capability({ id: "t_heap.twice", effects: "mutating", summary: "Test.", args: { a: "number" } },
    (cx, { a }) => ({ v: twice(a) }));
  capability({ id: "t_heap.object", effects: "mutating", summary: "Test.", args: { a: "number" } },
    (cx, { a }) => {
      const o = { x: a };
      o.x += 1;
      return { v: o.x };
    });
  capability({ id: "t_heap.map", effects: "mutating", summary: "Test.", args: { a: "number" } },
    (cx, { a }) => {
      const m = new Map();
      m.set(a, 2);
      return { v: m.size };
    });
  capability({ id: "t_heap.calls", effects: "mutating", summary: "Test.", args: { a: "number" } },
    (cx, { a }) => ({ v: longest(a) }));
  capability({ id: "t_heap.cell", effects: "mutating", summary: "Test.", args: { a: "number" } },
    (cx, { a }) => {
      n += a;
      return { v: n };
    });
  capability({ id: "t_heap.try", effects: "mutating", summary: "Test.", args: { a: "number" } },
    (cx, { a }) => {
      let v = a;
      try {
        v += 1;
      } finally {
        v *= 2;
      }
      return { v };
    });
}
"#;
        let ids = ["twice", "object", "map", "calls", "cell", "try"];
        let run = |mode: Jit| {
            with_jit(mode, || {
                let mut app = app();
                script(&mut app, "t.heap", "", source).unwrap();
                let calls = compiled_calls();
                let results: Vec<Value> = (ids.iter())
                    .map(|id| {
                        app.invoke(&format!("t_heap.{id}"), json!({ "a": 2 }))
                            .unwrap()
                    })
                    .collect();
                let d = app.invoke("script.describe", json!({ "module": "t.heap" }));
                let l = listed(&mut app, "t.heap");
                (results, compiled_calls() - calls, d.unwrap(), l)
            })
        };
        let (results, calls, d, l) = run(Jit::Wait);
        assert_eq!(l["jit_error"], Value::Null, "{l}");
        let form = |key: &str| {
            let all = d["functions"].as_array().unwrap().iter();
            let f = all.clone().find(|f| f["key"] == format!("main.js#{key}"));
            let f = f.unwrap_or_else(|| panic!("{key}: {d}"));
            (f["form"].clone(), f["reason"].clone())
        };
        // What the typer left interpreted says why, as a library's description does.
        let load = d["functions"].as_array().unwrap().iter();
        let load = load.clone().find(|f| f["key"] == "main.js#load").unwrap();
        assert_eq!(load["reason"], "construct", "{load}");
        assert_eq!(form("twice"), (json!("jit"), Value::Null));
        assert_eq!(form("longest"), (json!("jit"), Value::Null));
        for id in ids {
            let key = format!("load/capability[t_heap.{id}]");
            assert_eq!(form(&key), (json!("jit"), Value::Null), "{key}");
        }
        // Every handler ran its code.
        assert_eq!(calls, ids.len() as u64);
        let (off, ..) = run(Jit::Off);
        assert_eq!(results, off);
    }

    /// What the page's side of the typed tier (`tier.js`) says of each compile of `modules`,
    /// the bytes of WebAssembly modules, under node, once each has ended; with
    /// `WebAssembly.compile` rejecting everything from module `refuse_from` on.
    fn page_states(modules: &[&[u8]], refuse_from: usize) -> Vec<i64> {
        let tier = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/runtime/tier.js");
        let script = format!(
            r#"import * as tier from "{}";
const table = new WebAssembly.Table({{ initial: 1, element: "anyfunc" }});
const memory = new WebAssembly.Memory({{ initial: 1 }});
const states = [];
for (const [k, bytes] of {}.entries()) {{
  if (k === {refuse_from}) WebAssembly.compile = () => Promise.reject(new WebAssembly.CompileError("refused"));
  const t = tier.luna_tier_compile(new Uint8Array(bytes), 0, "{{}}", table, memory);
  while (tier.luna_tier_state(t) === -1) await new Promise((r) => setTimeout(r, 1));
  states.push(tier.luna_tier_state(t));
}}
console.log(JSON.stringify(states));
"#,
            tier.display(),
            serde_json::to_string(modules).unwrap()
        );
        let node = std::env::var("LUNA_NODE").unwrap_or_else(|_| "node".into());
        let out = std::process::Command::new(&node)
            .args(["--input-type=module", "-e", &script])
            .output()
            .unwrap_or_else(|e| panic!("running `{node}` (set LUNA_NODE to node's path): {e}"));
        let text = String::from_utf8_lossy(&out.stdout);
        let err = String::from_utf8_lossy(&out.stderr);
        serde_json::from_str(text.trim()).unwrap_or_else(|e| panic!("{e}: {text}{err}"))
    }

    #[test]
    fn a_page_that_refuses_one_module_takes_the_next_and_one_that_refuses_webassembly_takes_none() {
        const EMPTY: &[u8] = b"\0asm\x01\0\0\0";
        // A section that ends past the module's end.
        const BROKEN: &[u8] = b"\0asm\x01\0\0\0\x01\x05";
        // In the table from its first free slot; this module only; WebAssembly at all.
        assert_eq!(
            page_states(&[EMPTY, BROKEN, EMPTY, EMPTY], 3),
            [1, -2, 1, -3]
        );
    }

    /// Module `name` of `code` run by `run` interpreted and through the typed tier, where the
    /// functions `keys` run their code: the two outcomes (what `run` gives and the module's
    /// state after), which must be equal.
    fn tier_and_interpreted(
        name: &str,
        code: &str,
        keys: &[&str],
        run: impl Fn(&mut App) -> Value,
    ) -> Value {
        let outcome = |jit: Jit| {
            with_jit(jit, || {
                let mut app = app();
                ts(&mut app, name, "", code).unwrap();
                if jit == Jit::Wait {
                    let d = app.invoke("script.describe", json!({ "module": name }));
                    let d = d.unwrap();
                    for key in keys {
                        let all = d["functions"].as_array().unwrap().iter();
                        let f = all.clone().find(|f| f["key"] == *key);
                        let f = f.unwrap_or_else(|| panic!("{key}: {d}"));
                        assert_eq!(f["form"], "jit", "{f}");
                    }
                }
                let r = run(&mut app);
                (r, state(&app, name))
            })
        };
        let before = compiled_calls();
        let tier = outcome(Jit::Wait);
        assert!(
            compiled_calls() > before,
            "nothing ran the typed tier's code"
        );
        let interpreted = outcome(Jit::Off);
        assert_eq!(tier, interpreted);
        tier.0
    }

    fn f32s(app: &App, e: luna_ecs::Entity, name: &str) -> Vec<u32> {
        let bytes = read(app, e, name).unwrap_or_default();
        let (fours, _) = bytes.as_chunks::<4>();
        fours.iter().map(|b| u32::from_ne_bytes(*b)).collect()
    }

    #[test]
    fn a_record_written_after_it_is_stored_in_a_map_is_written_in_the_map_through_the_typed_tier() {
        let _serial = serial();
        let code = r#"import { capability, component, f32 } from "luna";
import type { CapabilityContext, Entity } from "luna";

export const Health = component("t.alias::Health", { current: f32, max: f32 });

export function load(): void {
  capability({ id: "t.alias.hit", effects: "mutating", summary: "Hits `a`, `b` and `a` again.",
    args: { a: "entity", b: "entity", amount: "number" } },
    (cx: CapabilityContext, { a, b, amount }: { a: Entity; b: Entity; amount: number }) => {
    const hurt = new Map<Entity, { current: number; max: number }>();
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
        let keys = ["main.ts#load/capability[t.alias.hit]"];
        let r = tier_and_interpreted("t.alias", code, &keys, |app| {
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
    fn module_cells_written_by_typed_tier_code_are_seen_by_the_interpreted_body_and_reset_by_reload()
     {
        let _serial = serial();
        // `total` is the file's, `runs` is `load`'s; the system and `bump` write them through
        // the tier, and `peek`, which builds a string, reads them interpreted.
        let code = r#"import { capability, component, f64, system } from "luna";
import type { CapabilityContext, Chunk } from "luna";

export const Seen = component("t.cell::Seen", { runs: f64, total: f64 });
let total = -0.5;

export function load(): void {
  let runs = 10, spare = 1;
  system({ name: "t.cell.count", stage: "fixed", query: { write: [Seen] },
    run(chunk: Chunk) {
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
    (cx: CapabilityContext, { by }: { by: number }) => {
    runs += by;
    spare = runs / 0 - runs / 0;
    return { runs };
  });
  capability({ id: "t.cell.peek", effects: "read_only", summary: "The cells, as a script sees them." },
    (cx: CapabilityContext) => ({ runs, total, spare: `${spare}` }));
}
"#;
        let keys = [
            "main.ts#load/system[t.cell.count].run",
            "main.ts#load/capability[t.cell.bump]",
        ];
        let r = tier_and_interpreted("t.cell", code, &keys, |app| {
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
            // A reload declares the bindings again, and compiles the code again.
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
    fn every_callback_and_helper_of_the_example_modules_runs_through_the_typed_tier() {
        let _serial = serial();
        // Registration (`load`) runs interpreted by rule; nothing else does.
        let counts = [5, 2, 1, 4];
        with_jit(Jit::Wait, || {
            for ((make, dir), jit) in example_modules().into_iter().zip(counts) {
                let mut app = make();
                app.update();
                let list = app.invoke("script.list", json!({})).unwrap();
                let entry = &list["scripts"][0];
                let name = entry["name"].as_str().unwrap();
                let d = app.invoke("script.describe", json!({ "module": name }));
                let d = d.unwrap();
                let not: Vec<&Value> = (d["functions"].as_array().unwrap().iter())
                    .filter(|f| {
                        f["form"] != "jit" && !f["key"].as_str().unwrap().ends_with("#load")
                    })
                    .collect();
                assert!(not.is_empty(), "{dir}: {not:#?}");
                assert_eq!(entry["jit"], jit, "{dir}: {entry:#}");
                assert_eq!(entry["interpreted"], 1, "{dir}: {entry:#}");
                assert_eq!(entry["jit_error"], Value::Null, "{dir}: {entry:#}");
            }
        });
    }
}
