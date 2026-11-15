//! Module libraries: a script module whose library compiled some of its functions runs those
//! from the library and the rest on the interpreter, with the same Registry, events, faults and
//! statuses either way.

mod common;

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use common::*;
use luna_app::{App, ModuleState};
use luna_script::Library;
use luna_script::testing::{
    captures_encoded, compiled_calls, libraries_opened, replicas, trampolines,
};
use serde_json::{Value, json};

const MODULE: &str = "example.counter_js";
const INCREMENT: &str = "counter.ts#load/system[example.counter_js.increment].run";
const SCALE: &str = "counter.ts#load/system[example.counter_js.scale].run";
const CLOCK: &str = "counter.ts#load/system[example.counter_js.clock].run";
const EDGES: &str = "counter.ts#load/system[example.counter_js.edges].run";
const GAIN_SET: &str = "counter.ts#load/capability[counter_js.gain.set]";
const SCALED: &str = "counter.ts#scaled";
const SPAWN_COUNTER: &str = "counter.ts#spawnCounter";
/// Some of the functions the test library compiled, of every kind.
const COMPILED: [&str; 7] = [
    INCREMENT,
    SCALE,
    CLOCK,
    EDGES,
    GAIN_SET,
    SCALED,
    SPAWN_COUNTER,
];
/// Above the row count at which a parallel system goes to the pool.
const ROWS: usize = 40_000;

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// The test library built as a shared library, once per test binary.
fn built() -> &'static Path {
    static BUILT: OnceLock<PathBuf> = OnceLock::new();
    BUILT.get_or_init(|| {
        let target = root().join("target/compiled-modules");
        let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
        let status = std::process::Command::new(cargo)
            .current_dir(root())
            .args([
                "build",
                "-q",
                "-p",
                "luna-test-counter-library",
                "--target-dir",
            ])
            .arg(&target)
            .status()
            .expect("cargo runs");
        assert!(status.success(), "building the test library failed");
        let (prefix, suffix) = (std::env::consts::DLL_PREFIX, std::env::consts::DLL_SUFFIX);
        target.join(format!("debug/{prefix}luna_test_counter_library{suffix}"))
    })
}

/// The module's files and its library copied to `target/compiled-modules/tests/<test>/`: the
/// manifest's path and the library's.
fn install(test: &str) -> (PathBuf, PathBuf) {
    let dir = root().join("target/compiled-modules/tests").join(test);
    std::fs::create_dir_all(&dir).unwrap();
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/library/counter");
    std::fs::create_dir_all(dir.join("lib")).unwrap();
    for f in ["counter.luna", "counter.ts", "lib/memory.ts"] {
        std::fs::copy(fixture.join(f), dir.join(f)).unwrap();
    }
    let lib = dir.join(format!("counter.{}", std::env::consts::DLL_EXTENSION));
    std::fs::copy(built(), &lib).unwrap();
    (dir.join("counter.luna"), lib)
}

/// An App with the counter module loaded from `manifest`, with `library` when given.
fn counter(manifest: &Path, library: Option<Library>) -> App {
    let mut app = app();
    match library {
        Some(l) => luna_script::add_library(&mut app, MODULE, l),
        // The same blobs in the same order in both forms, for `hash`.
        None => {
            let host = app.registry.find_singleton(luna_script::MODULE).unwrap();
            let b = app.registry.blob_id(luna_script::LIBRARIES).unwrap();
            app.registry.set_blob(host, b, b"{}".to_vec());
        }
    }
    luna_script::load(&mut app, manifest).unwrap();
    app
}

/// `script.describe`'s entry for function `key` of the counter module.
fn function(app: &mut App, key: &str) -> Value {
    let d = app
        .invoke("script.describe", json!({ "module": MODULE }))
        .unwrap();
    let all = d["functions"].as_array().cloned().unwrap_or_default();
    let found = all.into_iter().find(|f| f["key"] == key);
    found.unwrap_or_else(|| panic!("no function `{key}` in {d}"))
}

/// The hash of the Registry without the script host's own blobs, which name the form.
fn hash(app: &mut App) -> u64 {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let host = app.registry.find_singleton(luna_script::MODULE).unwrap();
    for name in [luna_script::SCRIPTS, luna_script::LIBRARIES] {
        if let Some(b) = app.registry.blob_id(name) {
            app.registry.set_blob(host, b, Vec::new());
        }
    }
    let mut h = DefaultHasher::new();
    app.registry.snapshot(true).hash(&mut h);
    h.finish()
}

/// Three counters with gain 3, then 10 frames.
fn play(app: &mut App) {
    app.invoke("counter_js.spawn", json!({ "count": 3 }))
        .unwrap();
    app.invoke("counter_js.gain.set", json!({ "gain": 3 }))
        .unwrap();
    for _ in 0..10 {
        app.update();
    }
}

#[test]
fn a_library_built_from_the_module_as_it_is_loaded_runs_every_function_it_compiled() {
    let (manifest, lib) = install("runs");
    let mut compiled = counter(&manifest, Some(Library::File(lib)));
    // The test library is written by hand: its description holds the fingerprint this names
    // as the module's when `counter.ts`, `lib/memory.ts` or the compiler's version changed.
    let listed = listed(&mut compiled, MODULE);
    assert_eq!(listed["library_error"], Value::Null, "{listed}");
    for key in COMPILED {
        assert_eq!(function(&mut compiled, key)["form"], "compiled", "{key}");
    }
    assert_eq!(
        (listed["compiled"].clone(), listed["stale"].clone()),
        (json!(11), json!(0))
    );
    let before = compiled_calls();
    play(&mut compiled);
    assert!(compiled_calls() >= before + 10);
    let mut interpreted = counter(&manifest, None);
    play(&mut interpreted);
    assert_eq!(hash(&mut compiled), hash(&mut interpreted));
}

/// Replaces `from` with `to` in the installed `counter.ts` beside `manifest`.
fn edit(manifest: &Path, from: &str, to: &str) {
    let path = manifest.with_extension("ts");
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains(from), "counter.ts has no {from:?}");
    std::fs::write(&path, text.replacen(from, to, 1)).unwrap();
}

/// `counter.ts` with function `scaled` (and its doc comment) moved to the end of the file.
fn move_scaled_down(manifest: &Path) {
    let path = manifest.with_extension("ts");
    let text = std::fs::read_to_string(&path).unwrap();
    let start = text.find("/** Counter `e`'s value times").unwrap();
    let end = start + text[start..].find("\n}\n").unwrap() + 3;
    let moved = format!("{}{}\n{}", &text[..start], &text[end..], &text[start..end]);
    std::fs::write(&path, moved).unwrap();
}

/// The module's fault after a counter's scaled value passes u32: one counter, gain
/// 4294967295, three frames (the fixed stage scales before the counter steps).
fn overflow(manifest: &Path, library: Option<Library>) -> String {
    let mut app = counter(manifest, library);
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

/// The fault's message and the TypeScript position it names first.
fn first_two_lines(fault: &str) -> String {
    fault.lines().take(2).collect::<Vec<_>>().join("\n")
}

/// Every function the library compiled is stale, and `script.list` says the library is.
fn all_stale(app: &mut App) {
    for key in COMPILED {
        assert_eq!(function(app, key)["form"], "stale", "{key}");
    }
    let listed = listed(app, MODULE);
    assert_eq!(listed["form"], "interpreted", "{listed}");
    assert_eq!(
        (listed["compiled"].clone(), listed["stale"].clone()),
        (json!(0), json!(11)),
        "{listed}"
    );
    let why = listed["library_error"].as_str().unwrap_or_default();
    assert!(why.starts_with("the library is stale"), "{listed}");
}

#[test]
fn an_edit_of_one_function_makes_the_whole_library_stale() {
    let (manifest, lib) = install("edited");
    edit(
        &manifest,
        "const v = value * gain;",
        "const v = value * gain + 1;",
    );
    let before = compiled_calls();
    let mut app = counter(&manifest, Some(Library::File(lib)));
    all_stale(&mut app);
    let e = spawned(&mut app);
    app.invoke("counter_js.gain.set", json!({ "gain": 3 }))
        .unwrap();
    for _ in 0..10 {
        app.update();
    }
    // Scaled in the fixed stage before the frame's step: (11 - 1) * 3, plus the edit's 1.
    assert_eq!(
        u32_of(&app, e, "example.counter_js::Scaled"),
        Some(10 * 3 + 1)
    );
    assert_eq!(compiled_calls(), before);
}

#[test]
fn a_comment_a_space_or_an_edit_of_another_file_makes_the_whole_library_stale() {
    // The fingerprint is of the files' bytes: what an edit means is not looked at.
    let body = "const v = value * gain;";
    let edits = [
        (
            "comment",
            "counter.ts",
            body,
            "const v = value * gain; // scaled",
        ),
        ("space", "counter.ts", body, "const v = value  * gain;"),
        ("other", "lib/memory.ts", "export", "/* kept */ export"),
    ];
    for (name, file, from, to) in edits {
        let (manifest, lib) = install(name);
        let path = manifest.with_file_name(file);
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains(from), "{file} has no {from:?}");
        std::fs::write(&path, text.replacen(from, to, 1)).unwrap();
        let before = compiled_calls();
        let mut app = counter(&manifest, Some(Library::File(lib)));
        all_stale(&mut app);
        play(&mut app);
        assert_eq!(compiled_calls(), before, "{name}");
    }
}

/// A counter the spawn capability makes.
fn spawned(app: &mut App) -> luna_ecs::Entity {
    let r = app
        .invoke("counter_js.spawn", json!({ "count": 1 }))
        .unwrap();
    app.update();
    let bits = r["entities"][0].as_u64().unwrap();
    luna_ecs::Entity::from_bits(bits).unwrap()
}

#[test]
fn a_system_whose_query_changed_but_whose_run_did_not_makes_the_library_stale() {
    let (manifest, lib) = install("query");
    let clock = "name: \"example.counter_js.clock\",\n    query: { write: [Clock] },";
    let both = "name: \"example.counter_js.clock\",\n    query: { write: [Counter, Clock] },";
    edit(&manifest, clock, both);
    let mut app = counter(&manifest, Some(Library::File(lib)));
    all_stale(&mut app);
    let parts: [(&str, &[u8]); 2] = [
        ("example.counter_js::Counter", &[0; 4]),
        ("example.counter_js::Clock", &[0; 32]),
    ];
    let k = spawn(&mut app, &parts);
    let core = app.registry.singleton(luna_ecs::CORE);
    let time = luna_ecs::Time {
        delta: 0.05,
        elapsed: 1.0,
        frame: 7,
    };
    app.registry.insert(core, (time,));
    app.update();
    let clock = read(&app, k, "example.counter_js::Clock").unwrap();
    assert_eq!(
        clock[..16],
        [0.05f64.to_ne_bytes(), 7.0f64.to_ne_bytes()].concat()
    );
    assert_eq!(u32_of(&app, k, "example.counter_js::Counter"), Some(1));
}

#[test]
fn a_function_moved_among_other_code_makes_the_library_stale() {
    // The code around the compiled functions is no longer what the library was built from.
    let (manifest, lib) = install("moved");
    move_scaled_down(&manifest);
    let mut app = counter(&manifest, Some(Library::File(lib.clone())));
    all_stale(&mut app);
    let before = compiled_calls();
    let linked = overflow(&manifest, Some(Library::File(lib)));
    assert_eq!(compiled_calls(), before);
    let interpreted = overflow(&manifest, None);
    assert!(linked.contains("overflows u32"), "{linked}");
    assert_eq!(first_two_lines(&linked), first_two_lines(&interpreted));
}

#[test]
fn an_interpreted_caller_enters_a_compiled_helper_through_its_checked_entry() {
    let (manifest, lib) = install("entry");
    let mut app = counter(&manifest, Some(Library::File(lib)));
    let before = compiled_calls();
    let r = app
        .invoke("counter_js.spawn", json!({ "count": 5 }))
        .unwrap();
    assert_eq!(compiled_calls(), before + 5);
    for e in r["entities"].as_array().unwrap() {
        let e = luna_ecs::Entity::from_bits(e.as_u64().unwrap()).unwrap();
        assert_eq!(u32_of(&app, e, "example.counter_js::Counter"), Some(0));
    }
    let args = json!({ "e": 7, "value": 6, "gain": 7 });
    let r = app.invoke("counter_js.scaled", args).unwrap();
    assert_eq!(r, json!({ "v": 42 }));
    assert_eq!(compiled_calls(), before + 6);
}

#[test]
fn an_argument_of_another_type_runs_the_interpreted_body() {
    let (manifest, lib) = install("mismatch");
    let mut app = counter(&manifest, Some(Library::File(lib)));
    let before = compiled_calls();
    let args = json!({ "e": "abc", "value": 4294967295u32, "gain": 2 });
    let r = app.invoke("counter_js.scaled", args);
    let why = format!("{r:?}");
    assert!(why.contains("counter abc times 2 overflows u32"), "{why}");
    assert_eq!(compiled_calls(), before);
}

#[test]
fn a_compiled_function_calls_an_interpreted_one_in_a_subdirectory_through_the_trampoline() {
    let (manifest, lib) = install("trampoline");
    let mut app = counter(&manifest, Some(Library::File(lib)));
    let (calls, jumps) = (compiled_calls(), trampolines());
    for gain in [3, 5] {
        app.invoke("counter_js.gain.set", json!({ "gain": gain }))
            .unwrap();
    }
    assert_eq!((compiled_calls(), trampolines()), (calls + 2, jumps + 2));
    let r = app.invoke("counter_js.gains", json!({})).unwrap();
    assert_eq!(r, json!({ "gains": [3, 5] }));
}

#[test]
fn a_trampoline_that_enters_another_checked_entry_keeps_the_outer_arguments() {
    let (manifest, lib) = install("relayed");
    let mut app = counter(&manifest, Some(Library::File(lib)));
    let (calls, jumps) = (compiled_calls(), trampolines());
    let r = app
        .invoke("counter_js.relayed", json!({ "a": 1, "b": 2 }))
        .unwrap();
    assert_eq!(r, json!({ "v": 3 }));
    // `relayed`, and the `scaled` that `relay` enters from the trampoline.
    assert_eq!((compiled_calls(), trampolines()), (calls + 2, jumps + 1));
}

#[test]
fn a_nested_helper_reads_the_captures_of_the_closure_it_is_called_as() {
    let (manifest, lib) = install("nested");
    let mut app = counter(&manifest, Some(Library::File(lib)));
    let before = compiled_calls();
    for (k, v) in [(1, 2), (3, 6)] {
        let r = app.invoke("counter_js.times", json!({ "k": k })).unwrap();
        assert_eq!(r, json!({ "v": v }), "k = {k}");
    }
    assert_eq!(compiled_calls(), before + 2);
}

#[test]
fn a_fault_in_compiled_code_names_the_typescript_file_line_and_column() {
    let (manifest, lib) = install("fault");
    let compiled = overflow(&manifest, Some(Library::File(lib)));
    let interpreted = overflow(&manifest, None);
    assert!(
        compiled.starts_with("PANIC: RangeError: counter "),
        "{compiled}"
    );
    assert!(compiled.contains("at scaled (counter.ts:"), "{compiled}");
    assert_eq!(first_two_lines(&compiled), first_two_lines(&interpreted));
}

#[test]
fn a_status_thrown_by_a_compiled_handler_reaches_the_caller_with_its_message() {
    let (manifest, lib) = install("status");
    let mut both = Vec::new();
    for l in [Some(Library::File(lib)), None] {
        let mut app = counter(&manifest, l);
        let r = app.invoke("counter_js.gain.set", json!({ "gain": -1 }));
        both.push(format!("{r:?}"));
        assert_eq!(state(&app, MODULE), Some(ModuleState::Enabled));
    }
    assert!(both[0].contains("gain -1 is not a u32"), "{}", both[0]);
    assert_eq!(both[0], both[1]);
}

#[test]
fn a_panic_in_the_library_faults_the_module_with_panic() {
    let (manifest, lib) = install("panic");
    let mut app = counter(&manifest, Some(Library::File(lib)));
    let e = spawned(&mut app);
    let c = id(&app, "example.counter_js::Counter");
    app.registry
        .insert_raw(e, &[(c, &u32::MAX.to_ne_bytes())])
        .unwrap();
    app.update();
    assert_eq!(state(&app, MODULE), Some(ModuleState::Faulted));
    let why = error(&mut app, MODULE);
    assert!(why.starts_with("PANIC: "), "{why}");
    assert!(why.contains(INCREMENT), "{why}");
}

#[test]
fn commands_spawn_returns_the_reserved_entity_in_both_forms() {
    let (manifest, lib) = install("spawn");
    let mut both = Vec::new();
    for l in [Some(Library::File(lib)), None] {
        let mut app = counter(&manifest, l);
        let r = app
            .invoke("counter_js.spawn", json!({ "count": 2 }))
            .unwrap();
        for e in r["entities"].as_array().unwrap() {
            let e = luna_ecs::Entity::from_bits(e.as_u64().unwrap()).unwrap();
            assert_eq!(u32_of(&app, e, "example.counter_js::Scaled"), Some(0));
        }
        both.push(r);
    }
    assert_eq!(both[0], both[1]);
}

#[test]
fn chunk_dt_and_step_are_the_same_in_both_forms() {
    let (manifest, lib) = install("clock");
    let mut both = Vec::new();
    for l in [Some(Library::File(lib)), None] {
        let mut app = counter(&manifest, l);
        let k = spawn(&mut app, &[("example.counter_js::Clock", &[0; 32])]);
        let core = app.registry.singleton(luna_ecs::CORE);
        let time = luna_ecs::Time {
            delta: 0.05,
            elapsed: 1.0,
            frame: 7,
        };
        app.registry.insert(core, (time,));
        app.update();
        app.update();
        app.run_fixed(2);
        both.push(read(&app, k, "example.counter_js::Clock").unwrap());
    }
    let f64s = |b: &[u8]| -> Vec<f64> {
        b.chunks(8)
            .map(|c| f64::from_ne_bytes(c.try_into().unwrap()))
            .collect()
    };
    let clock = f64s(&both[0]);
    assert_eq!(clock[..2], [0.05, 7.0]);
    assert!(clock[2] > 0.0 && clock[3] > 1.0, "{clock:?}");
    assert_eq!(clock, f64s(&both[1]));
}

#[test]
fn captures_are_encoded_once_when_the_system_is_registered() {
    let (manifest, lib) = install("captures");
    let before = captures_encoded();
    let mut app = counter(&manifest, Some(Library::File(lib)));
    // Five systems and two handlers registered from the library.
    assert_eq!(captures_encoded(), before + 7);
    play(&mut app);
    // `spawnCounter`'s, at its first checked entry.
    assert_eq!(captures_encoded(), before + 8);
    play(&mut app);
    assert_eq!(captures_encoded(), before + 8);
}

#[test]
fn a_compiled_method_stays_a_method() {
    // `edges`'s `run` reads `super`, which only a method has.
    let (manifest, lib) = install("method");
    let mut app = counter(&manifest, Some(Library::File(lib)));
    assert_eq!(function(&mut app, EDGES)["form"], "compiled");
}

#[test]
fn captured_negative_zero_infinity_and_nan_keep_their_bits() {
    let (manifest, lib) = install("edges");
    let mut both = Vec::new();
    for l in [Some(Library::File(lib)), None] {
        let compiled = l.is_some();
        let mut app = counter(&manifest, l);
        if compiled {
            assert_eq!(function(&mut app, EDGES)["form"], "compiled");
        }
        let e = spawn(&mut app, &[("example.counter_js::Edges", &[0; 24])]);
        app.update();
        both.push(read(&app, e, "example.counter_js::Edges").unwrap());
    }
    let bits = |b: &[u8]| -> Vec<u64> {
        let bits = b
            .chunks(8)
            .map(|c| u64::from_ne_bytes(c.try_into().unwrap()));
        bits.collect()
    };
    let compiled = bits(&both[0]);
    assert_eq!(compiled[0], (-0.0f64).to_bits());
    assert_eq!(compiled[1], f64::NEG_INFINITY.to_bits());
    assert!(f64::from_bits(compiled[2]).is_nan());
    assert_eq!(compiled, bits(&both[1]));
}

fn on_threads<R: Send>(threads: usize, f: impl FnOnce() -> R + Send) -> R {
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(threads)
        .build()
        .unwrap();
    pool.install(f)
}

#[test]
fn a_compiled_parallel_system_matches_one_thread_without_replicas() {
    let (manifest, lib) = install("parallel");
    let run = |threads| {
        let lib = lib.clone();
        on_threads(threads, || {
            let mut app = counter(&manifest, Some(Library::File(lib)));
            for i in 0..ROWS as u32 {
                let parts: [(&str, &[u8]); 2] = [
                    ("example.counter_js::Counter", &(i % 1000).to_ne_bytes()),
                    ("example.counter_js::Scaled", &[0; 4]),
                ];
                spawn(&mut app, &parts);
            }
            for _ in 0..3 {
                app.update();
            }
            assert_eq!(state(&app, MODULE), Some(ModuleState::Enabled));
            (hash(&mut app), replicas(MODULE))
        })
    };
    let (one, eight) = (run(1), run(8));
    assert_eq!(one, eight);
    assert_eq!(eight.1, 0);
}

#[test]
fn a_sandboxed_app_runs_the_module_interpreted_and_says_why() {
    let (manifest, lib) = install("sandboxed");
    let mut app = sandboxed_app();
    luna_script::add_library(&mut app, MODULE, Library::File(lib));
    luna_script::load(&mut app, &manifest).unwrap();
    let before = compiled_calls();
    play(&mut app);
    assert_eq!(compiled_calls(), before);
    let listed = listed(&mut app, MODULE);
    assert_eq!(listed["form"], "interpreted");
    let why = listed["library_error"].as_str().unwrap_or_default();
    assert!(why.contains("sandboxes"), "{listed}");
}

#[test]
fn a_sandboxed_app_never_opens_the_library() {
    let (manifest, lib) = install("sandbox_open");
    let before = libraries_opened();
    let mut app = sandboxed_app();
    luna_script::add_library(&mut app, MODULE, Library::File(lib.clone()));
    luna_script::load(&mut app, &manifest).unwrap();
    assert_eq!(libraries_opened(), before);
    counter(&manifest, Some(Library::File(lib)));
    assert_eq!(libraries_opened(), before + 1);
}

/// A description for another module.
unsafe extern "C" fn other_module(out_len: *mut u32) -> *const u8 {
    const D: &str = r#"{"luna_tsc": 0, "build": "1", "module": "example.other", "functions": []}"#;
    unsafe { *out_len = D.len() as u32 };
    D.as_ptr()
}

/// The test library's description with `Gain`'s value an `f64`, as a library built when the
/// component had that layout would describe it.
unsafe extern "C" fn other_layout(out_len: *mut u32) -> *const u8 {
    static DESCRIPTION: OnceLock<String> = OnceLock::new();
    let d = DESCRIPTION.get_or_init(|| {
        let real = luna_test_counter_library::linked()
            .entries
            .compiled
            .unwrap();
        let mut len = 0;
        // SAFETY: the library's description is `len` bytes of UTF-8 that live as long as it.
        let real = unsafe { std::slice::from_raw_parts(real(&mut len), len as usize) };
        let real = std::str::from_utf8(real).unwrap();
        let gain = "{\"name\": \"example.counter_js::Gain\", \"size\": 4, \"align\": 4,\n       \
                    \"fields\": [{\"name\": \"value\", \"offset\": 0, \"kind\": \"u32\"";
        assert!(real.contains(gain), "{real}");
        let other = gain.replace("4", "8").replace("u32", "f64");
        real.replacen(gain, &other, 1)
    });
    unsafe { *out_len = d.len() as u32 };
    d.as_ptr()
}

#[test]
fn a_library_typed_against_another_layout_runs_the_module_interpreted() {
    let (manifest, _) = install("layout");
    let mut linked = luna_test_counter_library::linked();
    linked.entries.compiled = Some(other_layout);
    let before = compiled_calls();
    let mut app = counter(&manifest, Some(Library::Linked(linked)));
    let listed = listed(&mut app, MODULE);
    assert_eq!(listed["form"], "interpreted");
    let why = listed["library_error"].as_str().unwrap_or_default();
    assert!(why.contains("`example.counter_js::Gain`"), "{listed}");
    assert_eq!(listed["compiled"], 0, "{listed}");
    for key in [INCREMENT, CLOCK, EDGES, SPAWN_COUNTER] {
        assert_eq!(function(&mut app, key)["form"], "interpreted", "{key}");
    }
    play(&mut app);
    // `edges` runs its method's interpreted body, `super` and all.
    let e = spawn(&mut app, &[("example.counter_js::Edges", &[0; 24])]);
    app.update();
    let edges = read(&app, e, "example.counter_js::Edges").unwrap();
    let zero = f64::from_ne_bytes(edges[..8].try_into().unwrap());
    assert_eq!(zero.to_bits(), (-0.0f64).to_bits());
    assert_eq!(compiled_calls(), before);
}

#[test]
fn a_library_built_for_another_module_links_nothing() {
    let (manifest, _) = install("other");
    let mut linked = luna_test_counter_library::linked();
    linked.entries.compiled = Some(other_module);
    let mut app = counter(&manifest, Some(Library::Linked(linked)));
    let before = compiled_calls();
    play(&mut app);
    assert_eq!(compiled_calls(), before);
    let listed = listed(&mut app, MODULE);
    assert_eq!(listed["form"], "interpreted");
    let why = listed["library_error"].as_str().unwrap_or_default();
    assert!(
        why.contains("built for module \"example.other\""),
        "{listed}"
    );
}

#[test]
fn a_reload_opens_a_fresh_shadow_copy_of_the_library() {
    let (manifest, lib) = install("reload");
    let mut app = counter(&manifest, Some(Library::File(lib)));
    let first = listed(&mut app, MODULE)["shadow"].clone();
    app.reload_module(MODULE).unwrap();
    let second = listed(&mut app, MODULE)["shadow"].clone();
    assert!(first.is_string() && second.is_string(), "{first} {second}");
    assert_ne!(first, second);
    assert!(!Path::new(first.as_str().unwrap()).exists());
    let before = compiled_calls();
    play(&mut app);
    assert!(compiled_calls() > before);
}

#[test]
fn a_linked_library_is_found_by_module_name() {
    let (manifest, _) = install("linked");
    let linked = Library::Linked(luna_test_counter_library::linked());
    let mut compiled = counter(&manifest, Some(linked));
    assert_eq!(listed(&mut compiled, MODULE)["library"], MODULE);
    assert_eq!(function(&mut compiled, INCREMENT)["form"], "compiled");
    let before = compiled_calls();
    play(&mut compiled);
    assert!(compiled_calls() >= before + 10);
    let mut interpreted = counter(&manifest, None);
    play(&mut interpreted);
    assert_eq!(hash(&mut compiled), hash(&mut interpreted));
}

#[test]
fn script_list_gives_form_library_build_and_counts() {
    let (manifest, lib) = install("list");
    let mut app = counter(&manifest, Some(Library::File(lib.clone())));
    let listed = listed(&mut app, MODULE);
    assert_eq!(listed["form"], "compiled");
    assert_eq!(listed["library"], lib.display().to_string());
    assert_eq!(listed["build"], "5c1a2b3c4d5e6f70");
    // Compiled: five systems, two handlers and four helpers; interpreted: `load`, six
    // capabilities, `remember` and `relay`.
    assert_eq!(
        (listed["compiled"].clone(), listed["interpreted"].clone()),
        (json!(11), json!(9))
    );
    assert_eq!(listed["stale"], 0);
    assert!(listed.get("functions").is_none(), "{listed}");
    let mut plain = counter(&manifest, None);
    let listed = common::listed(&mut plain, MODULE);
    assert_eq!(
        (listed["form"].clone(), listed["library"].clone()),
        (json!("interpreted"), Value::Null)
    );
}

/// Microseconds per call of `scaled` from the interpreter, over a million calls.
fn us_per_call(app: &mut App) -> f64 {
    let n = 1_000_000;
    let mut times: Vec<f64> = (0..5)
        .map(|_| {
            let t = std::time::Instant::now();
            let r = app
                .invoke("counter_js.scaled_sum", json!({ "n": n }))
                .unwrap();
            let s = r["s"].as_f64().unwrap();
            let elapsed = t.elapsed().as_secs_f64();
            assert_eq!(s, 2.0 * n as f64);
            elapsed * 1e6 / n as f64
        })
        .collect();
    times.sort_by(f64::total_cmp);
    times[times.len() / 2]
}

/// Release, pinned:
/// `taskset -c 0-11 cargo test --release -p luna-script --test library -- --ignored --nocapture`.
#[test]
#[ignore = "timing gate: release build, pinned"]
fn a_checked_entry_with_scalar_arguments_costs_at_most_1_us() {
    let (manifest, _) = install("gate");
    let linked = Library::Linked(luna_test_counter_library::linked());
    let mut compiled = counter(&manifest, Some(linked));
    let before = compiled_calls();
    let entry = us_per_call(&mut compiled);
    let interpreted = us_per_call(&mut counter(&manifest, None));
    println!(
        "scaled from QuickJS-NG: {entry:.3} us through its checked entry, {interpreted:.3} us interpreted"
    );
    assert!(compiled_calls() >= before + 5_000_000);
    assert!(entry <= 1.0, "a checked entry costs {entry:.3} us");
}
