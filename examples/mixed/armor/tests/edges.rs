//! A module of Rust and TypeScript at the edges of what crosses between its parts, `t.edges`
//! (`tests/edges`), linked into the test and run compiled and interpreted: calls that nest
//! without end, exports that throw, end or return what their annotation does not say under a
//! Rust call, names the generated code uses too, and what the Rust part registers of its own.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::sync::atomic::Ordering;

use luna_app::{ApiRegistry, App, ModuleState};
use luna_script::{Form, Library, ScriptHost, ScriptSettings};
use luna_test_mixed_edges::{Probe, ROWS};
use serde_json::{Value, json};

const EDGES: &str = "t.edges";
const FORMS: [(Form, &str); 2] = [
    (Form::Compiled, "compiled"),
    (Form::Interpreted, "interpreted"),
];

/// The fixture crate's directory: the module's manifest and TypeScript.
fn edges_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/edges")
}

/// An App with `luna.script` without the typed tier and `t.edges` run in `form` from
/// `library`; `before` runs first.
fn edges_with(form: Form, library: Library, before: impl FnOnce(&mut App)) -> Result<App, String> {
    let mut app = App::new();
    app.add_module(ScriptHost).unwrap();
    let host = app.registry.find_singleton(luna_script::MODULE).unwrap();
    app.registry.get_mut::<ScriptSettings>(host).unwrap().jit = luna_script::JIT_OFF;
    before(&mut app);
    luna_script::add_library(&mut app, EDGES, library);
    luna_script::set_form(&mut app, EDGES, form).unwrap();
    luna_script::load(&mut app, edges_dir().join("module.toml")).map_err(|e| e.to_string())?;
    Ok(app)
}

fn edges(form: Form) -> App {
    let library = Library::Linked(luna_test_mixed_edges::linked());
    edges_with(form, library, |_| {}).unwrap()
}

/// `script.list`'s entry of module `name`.
fn listed(app: &mut App, name: &str) -> Value {
    let list = app.invoke("script.list", json!({})).unwrap();
    let scripts = list["scripts"].as_array().cloned().unwrap_or_default();
    let found = scripts.into_iter().find(|s| s["name"] == name);
    found.unwrap_or_else(|| panic!("no script module `{name}`"))
}

/// The form `script.describe` gives function `key` of `t.edges`.
fn form_of(app: &mut App, key: &str) -> Value {
    let d = app
        .invoke("script.describe", json!({ "module": EDGES }))
        .unwrap();
    let all = d["functions"].as_array().cloned().unwrap_or_default();
    let found = all.into_iter().find(|f| f["key"] == key);
    found.unwrap_or_else(|| panic!("no function `{key}` in {d}"))["form"].clone()
}

/// Spawns a probe whose row calls what `op` picks with `x`.
fn probe(app: &mut App, op: u32, x: f32) -> luna_ecs::Entity {
    let id = app.registry.component_id_by_name(Probe::NAME).unwrap();
    let p = Probe { x, op };
    // SAFETY: `Probe` is numbers laid out without padding.
    let bytes = unsafe { luna_abi::bytes_of(&p) };
    app.registry.spawn_raw(&[(id, bytes)]).unwrap()
}

/// The module's fault after an update of `app`, which must fault it.
fn fault(app: &mut App) -> String {
    app.update();
    assert_eq!(app.module_state(EDGES), Some(ModuleState::Faulted));
    listed(app, EDGES)["error"]
        .as_str()
        .unwrap_or_default()
        .to_string()
}

/// The 1-based line of `edges.ts` that holds `text`.
fn line_of(text: &str) -> usize {
    let source = std::fs::read_to_string(edges_dir().join("edges.ts")).unwrap();
    source.lines().position(|l| l.contains(text)).unwrap() + 1
}

/// The probe system's key.
const PROBE: &str = "edges.ts#load/system[t.edges.probe].run";

/// What each form faults with when a probe of `op` calls with `x`, both forms checked to be
/// the one they say they are (the probe system and the functions `keys`), compiled first.
fn each(op: u32, x: f32, keys: &[&str]) -> Vec<String> {
    let mut seen = Vec::new();
    for (form, name) in FORMS {
        let mut app = edges(form);
        assert_eq!(listed(&mut app, EDGES)["form"], name);
        for key in [PROBE].iter().chain(keys) {
            assert_eq!(form_of(&mut app, key), name, "{key}");
        }
        probe(&mut app, op, x);
        seen.push(fault(&mut app));
    }
    seen
}

/// [`each`], which must give the same text in both forms.
fn faults(op: u32, x: f32, keys: &[&str]) -> String {
    let mut seen = each(op, x, keys);
    assert_eq!(seen[0], seen[1], "the forms fault alike");
    seen.remove(0)
}

/// Runs `f` on a thread with a stack of `bytes`.
fn on_stack(bytes: usize, f: impl FnOnce() + Send + 'static) {
    let t = std::thread::Builder::new()
        .stack_size(bytes)
        .spawn(f)
        .unwrap();
    t.join().unwrap();
}

/// Calls that nest without end through the Rust part, in each form: the reason each form
/// faults for, the count's bound or the stack's.
fn nesting() -> Vec<String> {
    let mut reasons = Vec::new();
    for (form, name) in FORMS {
        let mut app = edges(form);
        assert_eq!(listed(&mut app, EDGES)["form"], name);
        assert_eq!(form_of(&mut app, "edges.ts#deep"), name);
        let deep = app.invoke("edges.deep.get", json!({ "n": 10 }));
        assert_eq!(deep, Ok(json!({ "depth": 10 })));
        let past = app.invoke("edges.deep.get", json!({ "n": 1_000_000 }));
        let past = past.unwrap_err();
        assert_eq!(past.status(), luna_abi::status::LIMIT, "{past:?}");
        assert_eq!(app.module_state(EDGES), Some(ModuleState::Faulted));
        reasons.push(
            past.message()
                .lines()
                .next()
                .unwrap_or_default()
                .to_string(),
        );
    }
    reasons
}

#[test]
fn calls_that_nest_through_the_rust_part_fault_the_module_past_a_bound_in_both_forms() {
    let reasons = nesting();
    assert_eq!(reasons[0], reasons[1], "the forms fault alike");
    assert!(reasons[0].contains("nest deeper than 64"), "{}", reasons[0]);
}

#[test]
fn calls_that_nest_through_the_rust_part_fault_the_module_on_a_small_thread_too() {
    // On 1 MiB the interpreter's frames take the stack the calls may use before 64 levels;
    // compiled code's take a fraction of a KiB a level.
    on_stack(1 << 20, || {
        let reasons = nesting();
        assert!(reasons[0].contains("nest deeper than 64"), "{}", reasons[0]);
        assert!(
            reasons[1].contains("of the thread's stack"),
            "{}",
            reasons[1]
        );
    });
}

#[test]
fn an_export_that_throws_under_a_rust_call_keeps_its_reason_in_both_forms() {
    let why = faults(2, -1.0, &["edges.ts#strict"]);
    assert!(why.starts_with("PANIC: RangeError: negative\n"), "{why}");
    let line = line_of("throw new RangeError(\"negative\")");
    assert!(
        why.contains(&format!("at strict (edges.ts:{line}:")),
        "{why}"
    );
}

#[test]
fn a_rust_status_is_not_blamed_on_a_host_call_the_rust_part_handled_in_both_forms() {
    let mut seen = Vec::new();
    for (form, name) in FORMS {
        let mut app = edges(form);
        assert_eq!(listed(&mut app, EDGES)["form"], name);
        // The first row's call fails a host call and handles it; the second's returns INVALID.
        probe(&mut app, 1, 7.0);
        probe(&mut app, 1, -1.0);
        seen.push(fault(&mut app));
    }
    assert_eq!(seen[0], seen[1], "the forms fault alike");
    assert!(
        seen[0].starts_with("INVALID: `checked` of the module's Rust part returned INVALID"),
        "{}",
        seen[0]
    );
}

#[test]
fn an_export_that_ends_without_returning_names_its_end_in_both_forms() {
    let why = faults(4, -1.0, &[]);
    assert!(
        why.starts_with(
            "PANIC: TypeError: `partial` returns a number to the module's Rust part, and \
             returned undefined"
        ),
        "{why}"
    );
    // The `}` that ends it.
    let line = line_of("if (x > 0) return x;") + 1;
    assert!(
        why.contains(&format!("at partial (edges.ts:{line}:1)")),
        "{why}"
    );
}

#[test]
fn an_entity_result_that_is_no_entity_faults_in_both_forms() {
    // Compiled, the Rust part's wrapper of `owner` refuses what the compiled body returns,
    // and names no line of it.
    for x in [-1.0, 1.5] {
        let seen = each(6, x, &[]);
        let want = format!(
            "PANIC: TypeError: `owner` returns an entity to the module's Rust part, and \
             returned {x}"
        );
        assert_eq!(seen[0], want);
        let line = line_of("return x as Entity;");
        assert_eq!(
            seen[1],
            format!("{want}\n    at owner (edges.ts:{line}:10)")
        );
    }
}

#[test]
fn names_of_the_rust_part_do_not_collide_with_the_generated_code_in_both_forms() {
    for (form, name) in FORMS {
        let mut app = edges(form);
        assert_eq!(listed(&mut app, EDGES)["form"], name);
        // `zoom(view, rust, type)` and `registered`, named as the binding's own names are.
        let z = app.invoke("edges.zoom.get", json!({ "v": 3 }));
        assert_eq!(z, Ok(json!({ "z": 10 })));
        // The Rust part calls `ts::twice`, whose parameter is named `host`.
        let y = app.invoke("edges.twice.get", json!({ "x": 4 }));
        assert_eq!(y, Ok(json!({ "y": 8 })));
        let files = luna_script::declarations(&mut app);
        let (_, d) = files
            .iter()
            .find(|(n, _)| n == "t.edges/rust.d.ts")
            .unwrap();
        assert!(
            d.contains(
                "export declare function zoom(view: number, rust: number, type: number): number;"
            ),
            "{d}"
        );
    }
}

#[test]
fn a_64_bit_field_of_a_rust_record_takes_a_number_in_both_forms() {
    for (form, _) in FORMS {
        let mut app = edges(form);
        let wide = app.invoke("edges.wide.get", json!({ "big": 5 }));
        assert_eq!(wide, Ok(json!({ "big": 5 })), "{form:?}");
    }
}

#[test]
fn the_rust_part_registers_systems_capabilities_and_api_tables_into_the_module() {
    for (form, name) in FORMS {
        let mut app = edges(form);
        assert_eq!(listed(&mut app, EDGES)["form"], name);
        let list = app.invoke("module.list", json!({})).unwrap();
        let modules = list["modules"].as_array().unwrap();
        let m = modules.iter().find(|m| m["name"] == EDGES).unwrap();
        let mut systems: Vec<&str> = (m["systems"].as_array().unwrap().iter())
            .filter_map(Value::as_str)
            .collect();
        systems.sort();
        assert_eq!(systems, ["t.edges.count", "t.edges.probe"], "{m}");
        let capabilities = m["capabilities"].as_array().unwrap();
        assert!(capabilities.contains(&json!("edges.twice.get")), "{m}");
        // Its system runs: three rows the probe system leaves alone.
        for _ in 0..3 {
            probe(&mut app, 0, 0.0);
        }
        let before = ROWS.load(Ordering::Relaxed);
        app.update();
        assert!(ROWS.load(Ordering::Relaxed) >= before + 3);
        assert_eq!(app.module_state(EDGES), Some(ModuleState::Enabled));
        // Its API table, which calls the TypeScript part's `twice`.
        let api = app.api("t.edges.v1").expect("the Rust part's table");
        let mut out = [0u8; 8];
        let input = 5.0f64.to_le_bytes();
        let registry = ApiRegistry::Exclusive(&mut app.registry);
        assert_eq!(api.call_raw(0, registry, &input, &mut out), 0);
        assert_eq!(f64::from_le_bytes(out), 10.0);
    }
}

#[test]
fn a_mixed_module_whose_library_cannot_run_says_why() {
    let linked = || Library::Linked(luna_test_mixed_edges::linked());
    let sandboxed = edges_with(Form::Compiled, linked(), |app| {
        let host = app.registry.find_singleton(luna_script::MODULE).unwrap();
        app.registry.get_mut::<ScriptSettings>(host).unwrap().trust = 1;
    });
    let why = sandboxed.err().unwrap_or_default();
    assert!(why.contains("t.edges/rust"), "{why}");
    assert!(why.contains("ScriptSettings.trust is 1"), "{why}");
    let missing = Path::new("/nonexistent/libt_edges.so").to_path_buf();
    let why = edges_with(Form::Compiled, Library::File(missing), |_| {});
    let why = why.err().unwrap_or_default();
    assert!(why.contains("/nonexistent/libt_edges.so"), "{why}");
}

#[test]
fn setting_a_form_needs_a_library() {
    let mut app = App::new();
    app.add_module(ScriptHost).unwrap();
    let set = luna_script::set_form(&mut app, "t.plain", Form::Interpreted);
    assert!(set.unwrap_err().contains("add_library"));
    let manifest = r#"{"module": {"name": "t.plain", "version": "0.1.0", "script": "p.js"}}"#;
    let code = "export function load() {}\n";
    luna_script::load_files(&mut app, manifest, [("p.js", code)]).unwrap();
    let l = listed(&mut app, "t.plain");
    assert_eq!(
        (l["library"].clone(), l["library_error"].clone()),
        (Value::Null, Value::Null),
        "{l}"
    );
}

/// The fixture crate built as a shared library with `features`, as a project opens it, copied
/// to a file of its own.
fn built(features: &str) -> PathBuf {
    static BUILDS: OnceLock<std::sync::Mutex<()>> = OnceLock::new();
    let _one = BUILDS.get_or_init(Default::default).lock().unwrap();
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let target = root.join("target/compiled-modules/armor");
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    let mut command = std::process::Command::new(cargo);
    command.current_dir(&root);
    command.args(["build", "-q", "-p", "luna-test-mixed-edges", "--target-dir"]);
    command.arg(&target);
    if !features.is_empty() {
        command.args(["--features", features]);
    }
    assert!(
        command.status().expect("cargo runs").success(),
        "building t.edges failed"
    );
    let (prefix, suffix) = (std::env::consts::DLL_PREFIX, std::env::consts::DLL_SUFFIX);
    let lib = target.join(format!("debug/{prefix}luna_test_mixed_edges{suffix}"));
    let kept = target.join(format!(
        "edges-{}{suffix}",
        if features.is_empty() {
            "narrow"
        } else {
            features
        }
    ));
    std::fs::copy(lib, &kept).unwrap();
    kept
}

#[test]
fn rebuilding_the_rust_part_reloads_the_module_and_migrates_its_layouts() {
    let (narrow, wide) = (built(""), built("wide"));
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../target/mixed-tests/rebuild");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir
        .join(narrow.file_name().unwrap())
        .with_file_name("libedges.so");
    std::fs::copy(&narrow, &file).unwrap();
    let mut app = edges_with(Form::Compiled, Library::File(file.clone()), |app| {
        let host = app.registry.find_singleton(luna_script::MODULE).unwrap();
        app.registry
            .get_mut::<ScriptSettings>(host)
            .unwrap()
            .watch_ms = 1;
    })
    .unwrap();
    assert_eq!(listed(&mut app, EDGES)["form"], "compiled");
    let e = probe(&mut app, 0, 3.0);
    app.update();
    let size = |app: &App| {
        let id = app.registry.component_id_by_name(Probe::NAME).unwrap();
        app.registry.component_desc(id).unwrap().size
    };
    assert_eq!(size(&app), 8);
    // The Rust part rebuilt with a wider `Probe`.
    std::fs::copy(&wide, &file).unwrap();
    for _ in 0..200 {
        std::thread::sleep(std::time::Duration::from_millis(5));
        app.update();
        if size(&app) == 16 {
            break;
        }
    }
    assert_eq!(size(&app), 16, "{}", listed(&mut app, EDGES));
    assert_eq!(app.module_state(EDGES), Some(ModuleState::Enabled));
    assert_eq!(listed(&mut app, EDGES)["form"], "compiled");
    // The row kept its fields by name; the new ones are zero.
    let id = app.registry.component_id_by_name(Probe::NAME).unwrap();
    let row = app.registry.get_raw(e, id).unwrap();
    // SAFETY: the row is the wide `Probe`'s four 4-byte fields.
    let row = unsafe { (row as *const [u32; 4]).read_unaligned() };
    assert_eq!(row, [3.0f32.to_bits(), 0, 0, 0]);
}

#[test]
fn an_exported_function_that_returns_another_type_faults_at_its_return() {
    // `label` returns a string past 1 to its Rust caller `labelled`. Neither form can make it
    // a number: the library runs it interpreted too, and the check is at its `return`.
    let why = faults(3, 2.0, &[]);
    assert!(
        why.starts_with(
            "PANIC: TypeError: `label` returns a number to the module's Rust part, and returned \"all\""
        ),
        "{why}"
    );
    let line = line_of("if (x > 1) return \"all\" as any;");
    assert!(
        why.contains(&format!("at label (edges.ts:{line}:")),
        "{why}"
    );
}

/// A script module of the test, `t.caller`, whose capability `caller.edges.check` calls back
/// into `edges.zoom.get`.
fn caller(app: &mut App) {
    let manifest = r#"{"module": {"name": "t.caller", "version": "0.1.0", "script": "c.js",
        "grants": {"invoke": ["edges"]}}}"#;
    let code = r#"import { capability } from "luna";
export function load() {
  capability({ id: "caller.edges.check", effects: "read_only", summary: "Calls back into the edges." },
    (cx) => cx.invoke("edges.zoom.get", { v: 1 }));
}
"#;
    luna_script::load_files(app, manifest, [("c.js", code)]).unwrap();
}

#[test]
fn a_call_back_from_another_module_is_wrong_phase() {
    // The handler of `edges.caller.check` calls into `t.caller`, which calls back into
    // `edges.zoom.get`: compiled in the compiled form, refused before it runs in both.
    let zoom = "edges.ts#load/capability[edges.zoom.get]";
    for (form, name) in FORMS {
        let library = Library::Linked(luna_test_mixed_edges::linked());
        let mut app = edges_with(form, library, caller).unwrap();
        assert_eq!(listed(&mut app, EDGES)["form"], name);
        assert_eq!(form_of(&mut app, zoom), name);
        let back = app.invoke("edges.caller.check", json!({})).unwrap_err();
        assert_eq!(back.status(), luna_abi::status::WRONG_PHASE, "{back:?}");
        assert!(
            back.message().contains("`t.edges` is in a call already"),
            "{back:?}"
        );
        assert_eq!(app.module_state(EDGES), Some(ModuleState::Enabled));
    }
}

/// A script module of the test that requires `t.edges`.
fn dependent(app: &mut App) {
    let manifest = r#"{"module": {"name": "t.dependent", "version": "0.1.0", "script": "d.js"},
        "requires": {"t.edges": "^0.1"}}"#;
    let code = "export function load() {}\n";
    luna_script::load_files(app, manifest, [("d.js", code)]).unwrap();
}

#[test]
fn a_fault_in_either_part_faults_the_module_and_suspends_its_dependents() {
    // The Rust part's `checked` returns INVALID, which the system throws; the system throws
    // of its own.
    let line = line_of("throw new RangeError(\"too much\")");
    let throw = format!("PANIC: RangeError: too much\n    at run (edges.ts:{line}:34)");
    for (op, x, starts) in [
        (
            1,
            -1.0,
            "INVALID: `checked` of the module's Rust part returned INVALID",
        ),
        (7, 0.0, throw.as_str()),
    ] {
        let mut seen = Vec::new();
        for (form, name) in FORMS {
            let library = Library::Linked(luna_test_mixed_edges::linked());
            let mut app = edges_with(form, library, |_| {}).unwrap();
            dependent(&mut app);
            assert_eq!(listed(&mut app, EDGES)["form"], name);
            assert_eq!(form_of(&mut app, PROBE), name);
            probe(&mut app, op, x);
            let why = fault(&mut app);
            assert_eq!(
                app.module_state("t.dependent"),
                Some(ModuleState::Suspended)
            );
            assert!(why.starts_with(starts), "{why}");
            seen.push(why);
        }
        // Interpreted, the system's throw also names the runtime's frame that called it.
        let first = |t: &String| t.lines().take(2).collect::<Vec<_>>().join("\n");
        assert_eq!(first(&seen[0]), first(&seen[1]), "the forms fault alike");
    }
}

/// A script module of the test, `t.user`, whose capability `user.api.get` calls entry `twice`
/// of the Rust part's table `t.edges.v1`, and `user.half.get` entry `half` of the TypeScript
/// part's `t.edges.ts.v1`, with `x`.
fn user(app: &mut App) {
    let manifest = r#"{"module": {"name": "t.user", "version": "0.1.0", "script": "u.js",
        "uses": {"apis": {"t.edges.v1": 0, "t.edges.ts.v1": 0}}, "grants": {"invoke": ["edges"]}},
        "requires": {"t.edges": "^0.1"}}"#;
    let code = r#"import { api, capability } from "luna";
export function load() {
  api.use("t.edges.v1");
  api.use("t.edges.ts.v1");
  capability({ id: "user.api.get", effects: "read_only", summary: "Calls the Rust table.", args: { x: "number" } },
    (cx, { x }) => cx.api("t.edges.v1").twice({ x }));
  capability({ id: "user.half.get", effects: "read_only", summary: "Calls the TypeScript table.", args: { x: "number" } },
    (cx, { x }) => cx.api("t.edges.ts.v1").half({ x }));
}
"#;
    luna_script::load_files(app, manifest, [("u.js", code)]).unwrap();
}

#[test]
fn a_call_back_through_the_typescript_parts_api_table_is_wrong_phase_in_both_forms() {
    // `edges.half.check` calls into `t.user`, which calls the TypeScript part's table back:
    // compiled in the compiled form, refused before it runs in both.
    let half = "edges.ts#load/api[t.edges.ts.v1].half";
    for (form, name) in FORMS {
        let mut app = edges(form);
        user(&mut app);
        assert_eq!(listed(&mut app, EDGES)["form"], name);
        assert_eq!(form_of(&mut app, half), name);
        let direct = app.invoke("user.half.get", json!({ "x": 3 })).unwrap();
        assert_eq!(direct["x"].as_f64(), Some(1.5), "{name}");
        let back = app.invoke("edges.half.check", json!({ "x": 3 }));
        let back = back.unwrap_err();
        assert_eq!(
            back.status(),
            luna_abi::status::WRONG_PHASE,
            "{name}: {back:?}"
        );
        assert_eq!(app.module_state(EDGES), Some(ModuleState::Enabled));
    }
}

#[test]
fn a_call_back_through_the_rust_parts_api_table_is_wrong_phase_in_both_forms() {
    // `edges.user.check` calls into `t.user`, which calls the Rust part's table back: refused
    // before the Rust part runs, whether its entry calls `twice` or `deep`.
    for (form, name) in FORMS {
        let mut app = edges(form);
        user(&mut app);
        assert_eq!(listed(&mut app, EDGES)["form"], name);
        for x in [3, 1003] {
            let back = app.invoke("edges.user.check", json!({ "x": x }));
            let back = back.unwrap_err();
            assert_eq!(
                back.status(),
                luna_abi::status::WRONG_PHASE,
                "{name} {x}: {back:?}"
            );
        }
        assert_eq!(app.module_state(EDGES), Some(ModuleState::Enabled));
    }
}

#[test]
fn the_rust_parts_api_table_calls_the_typescript_part_alike_in_both_forms() {
    // Entry `twice` of 1003 calls the TypeScript part's `deep(3)`, which calls the Rust part
    // back three times.
    let mut seen = Vec::new();
    for (form, name) in FORMS {
        let mut app = edges(form);
        user(&mut app);
        assert_eq!(listed(&mut app, EDGES)["form"], name);
        let twice = app.invoke("user.api.get", json!({ "x": 3 })).unwrap();
        let deep = app.invoke("user.api.get", json!({ "x": 1003 })).unwrap();
        let api = app.api("t.edges.v1").expect("the Rust part's table");
        let mut out = [0u8; 8];
        let registry = ApiRegistry::Exclusive(&mut app.registry);
        let status = api.call_raw(0, registry, &1003.0f64.to_le_bytes(), &mut out);
        let direct = (status, f64::from_le_bytes(out));
        assert_eq!(app.module_state(EDGES), Some(ModuleState::Enabled));
        seen.push((twice["x"].as_f64(), deep["x"].as_f64(), direct));
    }
    assert_eq!(seen[0], seen[1], "the forms call alike");
    assert_eq!(seen[0], (Some(6.0), Some(3.0), (0, 3.0)));
}

/// `n` levels of calls through the Rust part, each `k` script calls deep, in each form: the
/// module faults with `LIMIT` before the thread's stack runs out. The recursive `pad` runs
/// interpreted in both, so every level holds `k` interpreter frames.
fn padded_nesting() {
    let mut reasons = Vec::new();
    for (form, name) in FORMS {
        let mut app = edges(form);
        assert_eq!(listed(&mut app, EDGES)["form"], name);
        assert_eq!(form_of(&mut app, "edges.ts#pad"), "interpreted");
        let past = app.invoke("edges.padded.get", json!({ "n": 60, "k": 100 }));
        let past = past.unwrap_err();
        assert_eq!(past.status(), luna_abi::status::LIMIT, "{name}: {past:?}");
        assert_eq!(app.module_state(EDGES), Some(ModuleState::Faulted));
        let message = past.message();
        reasons.push(message.lines().next().unwrap_or_default().to_string());
    }
    assert_eq!(reasons[0], reasons[1], "the forms fault alike");
    assert!(
        reasons[0].contains("of the thread's stack"),
        "{}",
        reasons[0]
    );
}

#[test]
fn deep_script_calls_under_each_rust_call_fault_before_an_8_mib_thread_runs_out() {
    on_stack(8 << 20, padded_nesting);
}

#[test]
fn deep_script_calls_under_each_rust_call_fault_before_a_1_mib_thread_runs_out() {
    on_stack(1 << 20, padded_nesting);
}

#[test]
fn the_rust_part_has_the_functions_of_the_target_it_is_built_for_in_both_forms() {
    for (form, name) in FORMS {
        let mut app = edges(form);
        assert_eq!(listed(&mut app, EDGES)["form"], name);
        let y = app.invoke("edges.native.get", json!({ "x": 1 }));
        assert_eq!(y, Ok(json!({ "y": 2 })));
        let files = luna_script::declarations(&mut app);
        let (_, d) = (files.iter())
            .find(|(n, _)| n == "t.edges/rust.d.ts")
            .unwrap();
        assert!(d.contains("function native_only("), "{d}");
        assert!(!d.contains("web_only"), "{d}");
    }
}

#[test]
fn a_rust_status_after_a_handled_script_failure_of_that_status_is_the_rust_parts() {
    // `retried` calls `refuses`, which throws INVALID with its own reason; the Rust part goes
    // on and returns INVALID for a reason of its own.
    let why = faults(8, -1.0, &[]);
    assert!(
        why.starts_with("INVALID: `retried` of the module's Rust part returned INVALID"),
        "{why}"
    );
    assert!(!why.contains("the script's own reason"), "{why}");
}

#[test]
fn a_reload_that_fails_on_a_layout_conflict_leaves_the_rows_as_they_were() {
    let (now, old) = (built(""), built("old_mark"));
    let dir =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../target/mixed-tests/conflict");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir
        .join(now.file_name().unwrap())
        .with_file_name("libedges.so");
    std::fs::copy(&now, &file).unwrap();
    let mut app = edges_with(Form::Compiled, Library::File(file.clone()), |app| {
        let host = app.registry.find_singleton(luna_script::MODULE).unwrap();
        app.registry
            .get_mut::<ScriptSettings>(host)
            .unwrap()
            .watch_ms = 1;
    })
    .unwrap();
    let id = app.registry.component_id_by_name("t.edges::Mark").unwrap();
    let mark = [1.5f32.to_bits(), 2.5f32.to_bits()];
    // SAFETY: `Mark` is two `f32`s.
    let bytes = unsafe { luna_abi::bytes_of(&mark) };
    let e = app.registry.spawn_raw(&[(id, bytes)]).unwrap();
    app.update();
    // The Rust part rebuilt from before `Mark` had `w`: it registers `Mark` without it, and
    // the TypeScript part with it.
    std::fs::copy(&old, &file).unwrap();
    let mut why = String::new();
    for _ in 0..200 {
        std::thread::sleep(std::time::Duration::from_millis(5));
        app.update();
        why = listed(&mut app, EDGES)["error"]
            .as_str()
            .unwrap_or_default()
            .to_string();
        if !why.is_empty() {
            break;
        }
    }
    assert!(why.contains("different layouts"), "{why}");
    assert_eq!(app.registry.component_desc(id).unwrap().size, 8);
    let row = app.registry.get_raw(e, id).unwrap();
    // SAFETY: the row is `Mark`'s two 4-byte fields.
    let row = unsafe { (row as *const [u32; 2]).read_unaligned() };
    assert_eq!(row, mark);
}

#[test]
fn the_rust_part_provides_a_table_declared_with_luna_abi_api() {
    let declared: Value =
        serde_json::from_str(&luna_test_mixed_edges::t_edges_v1::table()).unwrap();
    // The TypeScript build still types the table from its file, so the two must agree.
    let text = std::fs::read_to_string(edges_dir().join("api/t.edges.v1.luna")).unwrap();
    let file = luna_tsc::api_description(&text).unwrap().to_string();
    let file = luna_app::ApiDesc::parse(&file).unwrap();
    assert_eq!(file.description(), &declared);
    for (form, _) in FORMS {
        let app = edges(form);
        let api = app.api("t.edges.v1").expect("the Rust part's table");
        assert_eq!(api.description(), &declared);
    }
}
