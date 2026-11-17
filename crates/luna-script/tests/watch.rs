//! Watching: with `ScriptSettings.watch_ms` set, a saved file reloads its script module at a
//! frame boundary once the watch has seen it the same twice; a save that cannot load leaves
//! the module running; and with the typed tier every function is compiled again from the
//! saved source, so no code of the load before runs after a save.

#![cfg(not(target_arch = "wasm32"))]

mod common;

use std::path::Path;
use std::time::Duration;

use common::*;
use luna_app::{App, ModuleState};
use luna_script::ScriptSettings;
use serde_json::{Value, json};

/// The counter module without a library, installed for `test`, in an App that looks at its
/// files every millisecond: the App and the manifest's path.
fn watched(test: &str) -> (App, std::path::PathBuf) {
    let manifest = install(test).0;
    let mut app = counter(&manifest, None);
    watch(&mut app, 1);
    (app, manifest)
}

fn watch(app: &mut App, ms: u32) {
    let e = app.registry.find_singleton(luna_script::MODULE).unwrap();
    app.registry.get_mut::<ScriptSettings>(e).unwrap().watch_ms = ms;
}

/// A frame that starts later than the watch's interval after the last one.
fn frame(app: &mut App) {
    std::thread::sleep(Duration::from_millis(3));
    app.update();
}

/// The frames a save takes to run: the watch sees the files changed, sees them the same
/// again, and the module reloads at that frame's end.
fn reloaded(app: &mut App) {
    frame(app);
    frame(app);
}

/// What the module's `scaled` gives for 6 times 7: 42 as the fixture is written.
fn scaled(app: &mut App) -> Value {
    let args = json!({ "e": 7, "value": 6, "gain": 7 });
    app.invoke("counter_js.scaled", args).unwrap()["v"].clone()
}

/// Saves `counter.js` with `scaled` adding `n` to its product.
fn save_plus(manifest: &Path, n: u32) {
    let path = manifest.with_extension("js");
    let text = std::fs::read_to_string(&path).unwrap();
    let line = text.lines().find(|l| l.contains("const v = value * gain"));
    let new = format!("  const v = value * gain + {n};");
    std::fs::write(&path, text.replacen(line.unwrap(), &new, 1)).unwrap();
}

#[test]
fn watching_is_off_until_watch_ms_is_set() {
    let manifest = install("watch-off").0;
    let mut app = counter(&manifest, None);
    save_plus(&manifest, 1);
    for _ in 0..3 {
        frame(&mut app);
    }
    assert_eq!(scaled(&mut app), 42);
    watch(&mut app, 1);
    reloaded(&mut app);
    assert_eq!(scaled(&mut app), 43);
}

#[test]
fn a_saved_file_reloads_its_module_at_the_frame_boundary_after_two_looks_see_it_the_same() {
    let (mut app, manifest) = watched("watch-reload");
    let e = spawned(&mut app);
    app.invoke("counter_js.gain.set", json!({ "gain": 3 }))
        .unwrap();
    for _ in 0..4 {
        frame(&mut app);
    }
    let counted = u32_of(&app, e, "example.counter_js::Counter").unwrap();
    let gains = |app: &mut App| app.invoke("counter_js.gains", json!({})).unwrap();
    assert_eq!(gains(&mut app), json!({ "gains": [3] }));

    save_plus(&manifest, 1);
    // The save is on disk; the module that runs is the one that was loaded.
    assert_eq!(scaled(&mut app), 42);
    // The first look sees the file changed, and waits for it to stay as it is.
    frame(&mut app);
    assert_eq!(scaled(&mut app), 42);
    frame(&mut app);
    assert_eq!(scaled(&mut app), 43);
    assert_eq!(state(&app, MODULE), Some(ModuleState::Enabled));
    // The Registry's state stays, and both frames ran the old systems.
    assert_eq!(
        u32_of(&app, e, "example.counter_js::Counter"),
        Some(counted + 2)
    );
    assert_eq!(
        app.invoke("counter_js.gain.get", json!({})).unwrap(),
        json!({ "gain": 3 })
    );
    // The module's variables are the new load's.
    assert_eq!(gains(&mut app), json!({ "gains": [] }));
    // Nothing reloads again until the next save.
    app.invoke("counter_js.gain.set", json!({ "gain": 5 }))
        .unwrap();
    for _ in 0..3 {
        frame(&mut app);
    }
    assert_eq!(gains(&mut app), json!({ "gains": [5] }));
}

#[test]
fn a_save_that_does_not_parse_leaves_the_module_running_and_script_list_names_the_error() {
    let (mut app, manifest) = watched("watch-broken");
    let path = manifest.with_extension("js");
    let good = std::fs::read_to_string(&path).unwrap();
    let broken = good.replacen("const v = value * gain;", "const v = value * ;", 1);
    assert_ne!(broken, good);
    std::fs::write(&path, broken).unwrap();
    for _ in 0..3 {
        frame(&mut app);
    }
    assert_eq!(state(&app, MODULE), Some(ModuleState::Enabled));
    assert_eq!(scaled(&mut app), 42);
    let why = error(&mut app, MODULE);
    assert!(why.contains("counter.js:162:"), "{why}");

    // An import outside the rules is refused the same way.
    let outside = good.replacen(
        "import { gains, remember } from \"./lib/memory\";",
        "import { gains, remember } from \"./lib/memory\";\nimport { X } from \"luna.nowhere\";",
        1,
    );
    assert_ne!(outside, good);
    std::fs::write(&path, outside).unwrap();
    reloaded(&mut app);
    assert_eq!(state(&app, MODULE), Some(ModuleState::Enabled));
    let why = error(&mut app, MODULE);
    assert!(why.contains("does not require `luna.nowhere`"), "{why}");

    std::fs::write(
        &path,
        good.replacen("value * gain;", "value * gain + 1;", 1),
    )
    .unwrap();
    reloaded(&mut app);
    assert_eq!(scaled(&mut app), 43);
    assert_eq!(error(&mut app, MODULE), "");
}

#[test]
fn a_file_written_in_two_steps_reloads_once_it_is_whole() {
    let (mut app, manifest) = watched("watch-two-steps");
    let path = manifest.with_extension("js");
    let whole = std::fs::read_to_string(&path).unwrap();
    let whole = whole.replacen("value * gain;", "value * gain + 1;", 1);
    // An editor truncates the file, and writes it a moment later.
    std::fs::write(&path, "").unwrap();
    frame(&mut app);
    std::fs::write(&path, whole).unwrap();
    frame(&mut app);
    // The empty file was never loaded: the module runs as it was, with its capabilities.
    assert_eq!(state(&app, MODULE), Some(ModuleState::Enabled));
    assert_eq!(scaled(&mut app), 42);
    assert_eq!(error(&mut app, MODULE), "");
    frame(&mut app);
    assert_eq!(scaled(&mut app), 43);
}

#[test]
fn a_tool_rewriting_a_js_file_and_its_map_reloads_the_module_once() {
    let manifest = install("watch-tool").0;
    let path = manifest.with_extension("js");
    let map = path.with_extension("js.map");
    let js = std::fs::read_to_string(&path).unwrap() + "//# sourceMappingURL=counter.js.map\n";
    std::fs::write(&path, &js).unwrap();
    std::fs::write(&map, moved_down(&js, "old.ts", 0)).unwrap();
    let mut app = counter(&manifest, None);
    watch(&mut app, 1);
    // The tool writes the JavaScript, and its map a look later.
    let js = js.replacen("value * gain;", "value * gain + 1;", 1);
    std::fs::write(&path, &js).unwrap();
    frame(&mut app);
    std::fs::write(&map, moved_down(&js, "new.ts", 10)).unwrap();
    frame(&mut app);
    // The look after the map changed has not seen both the same twice.
    assert_eq!(scaled(&mut app), 42);
    frame(&mut app);
    assert_eq!(scaled(&mut app), 43);
    app.invoke("counter_js.spawn", json!({ "count": 1 }))
        .unwrap();
    app.invoke("counter_js.gain.set", json!({ "gain": 4294967295u32 }))
        .unwrap();
    for _ in 0..3 {
        frame(&mut app);
    }
    let fault = error(&mut app, MODULE);
    assert!(fault.contains("(new.ts:"), "{fault}");
}

#[test]
fn a_save_whose_load_throws_leaves_the_module_watched_and_the_next_good_save_loads_it() {
    let (mut app, manifest) = watched("watch-throws");
    let path = manifest.with_extension("js");
    let good = std::fs::read_to_string(&path).unwrap();
    let load = "export function load() {";
    let throws = good.replacen(load, &format!("{load}\n  throw new Error(\"no\");"), 1);
    std::fs::write(&path, &throws).unwrap();
    reloaded(&mut app);
    assert_ne!(state(&app, MODULE), Some(ModuleState::Enabled));
    std::fs::write(
        &path,
        good.replacen("value * gain;", "value * gain + 1;", 1),
    )
    .unwrap();
    reloaded(&mut app);
    assert_eq!(state(&app, MODULE), Some(ModuleState::Enabled));
    assert_eq!(scaled(&mut app), 43);
}

#[cfg(feature = "jit")]
mod tier {
    use luna_script::testing::{Jit, compiled_calls, jit_compiles, jit_modules, with_jit};

    use super::*;

    /// One test at a time: `jit_modules` counts the code of every thread.
    fn serial() -> std::sync::MutexGuard<'static, ()> {
        static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
        LOCK.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// How many compiled calls a frame of `app` makes.
    fn calls_a_frame(app: &mut App) -> u64 {
        let before = compiled_calls();
        frame(app);
        compiled_calls() - before
    }

    #[test]
    fn after_a_save_the_module_runs_interpreted_until_its_new_code_lands_never_old_code() {
        let _serial = serial();
        let (mut app, manifest) = with_jit(Jit::Wait, || watched("watch-edited"));
        spawned(&mut app);
        let all = calls_a_frame(&mut app);
        assert!(all >= 2, "{all} compiled calls a frame");
        with_jit(Jit::Hold, || {
            save_plus(&manifest, 1);
            reloaded(&mut app);
            // The edit runs, and nothing runs code: not the edited `scaled`, not the systems,
            // not a handler the save did not touch.
            let before = compiled_calls();
            assert_eq!(scaled(&mut app), 43);
            assert_eq!(calls_a_frame(&mut app), 0);
            app.invoke("counter_js.gain.set", json!({ "gain": 3 }))
                .unwrap();
            assert_eq!(compiled_calls(), before);
        });
        with_jit(Jit::Wait, || {
            frame(&mut app);
            let before = compiled_calls();
            assert_eq!(scaled(&mut app), 43);
            assert_eq!(compiled_calls(), before + 1);
            assert_eq!(calls_a_frame(&mut app), all);
        });
    }

    #[test]
    fn after_a_save_every_typed_function_runs_code_compiled_from_the_saved_source() {
        let _serial = serial();
        with_jit(Jit::Wait, || {
            let before = jit_compiles();
            let (mut app, manifest) = watched("watch-recompiled");
            let loaded = jit_compiles() - before;
            assert!(loaded >= 8, "{loaded} functions compiled");
            save_plus(&manifest, 1);
            reloaded(&mut app);
            assert_eq!(scaled(&mut app), 43);
            // Every function again, the ones the save did not edit among them.
            assert_eq!(jit_compiles() - before, 2 * loaded);
            app.reload_module(MODULE).unwrap();
            assert_eq!(jit_compiles() - before, 3 * loaded);
        });
    }

    #[test]
    fn the_previous_load_s_code_is_freed_when_a_save_reloads_the_module() {
        let _serial = serial();
        let before = jit_modules();
        with_jit(Jit::Wait, || {
            let (mut app, manifest) = watched("watch-freed");
            assert_eq!(jit_modules(), before + 1);
            for n in [1, 2] {
                save_plus(&manifest, n);
                reloaded(&mut app);
                assert_eq!(
                    (scaled(&mut app), jit_modules()),
                    (json!(42 + n), before + 1)
                );
            }
            drop(app);
            assert_eq!(jit_modules(), before);
        });
    }

    #[test]
    fn two_saves_within_one_compile_link_only_the_newest_code() {
        let _serial = serial();
        let (mut app, manifest) = with_jit(Jit::Wait, || watched("watch-twice"));
        let loaded = with_jit(Jit::Wait, || {
            let before = jit_compiles();
            app.reload_module(MODULE).unwrap();
            jit_compiles() - before
        });
        let before = jit_compiles();
        with_jit(Jit::Hold, || {
            save_plus(&manifest, 1);
            reloaded(&mut app);
            assert_eq!(scaled(&mut app), 43);
            save_plus(&manifest, 2);
            reloaded(&mut app);
            assert_eq!(scaled(&mut app), 44);
        });
        assert_eq!(jit_compiles(), before, "nothing landed while held");
        with_jit(Jit::Wait, || {
            frame(&mut app);
            let calls = compiled_calls();
            assert_eq!(scaled(&mut app), 44);
            assert_eq!(compiled_calls(), calls + 1);
            // The second save's functions; the first save's code was never linked.
            assert_eq!(jit_compiles(), before + loaded);
        });
    }

    /// Module `t.resaved` with `source` as its only file, in a directory of its own for
    /// `test`: its manifest's path.
    fn module(test: &str, source: &str) -> std::path::PathBuf {
        let dir = root().join("target/compiled-modules/tests").join(test);
        std::fs::create_dir_all(&dir).unwrap();
        let manifest = dir.join("resaved.luna");
        std::fs::write(&manifest, "[module t.resaved]\nversion = \"0.1.0\"\n").unwrap();
        std::fs::write(dir.join("resaved.js"), source).unwrap();
        manifest
    }

    /// What each of `calls` gives: after `second` is saved over `first` in a watched module
    /// whose code ran, in a fresh load of `second` through the typed tier, and in one that
    /// runs interpreted. The first two with the compiled calls they made.
    fn resaved(test: &str, first: &str, second: &str, calls: &[(&str, Value)]) -> [Vec<String>; 3] {
        let run = |app: &mut App| -> Vec<String> {
            let all = calls.iter();
            all.map(|(id, args)| format!("{:?}", app.invoke(id, args.clone())))
                .collect()
        };
        let counted = |app: &mut App| {
            let before = compiled_calls();
            let mut results = run(app);
            results.push(format!("{} compiled calls", compiled_calls() - before));
            results
        };
        let load = |manifest: &Path| {
            let mut app = app();
            luna_script::load(&mut app, manifest).unwrap();
            app
        };
        let after = with_jit(Jit::Wait, || {
            let manifest = module(test, first);
            let mut app = load(&manifest);
            watch(&mut app, 1);
            run(&mut app);
            std::fs::write(manifest.with_extension("js"), second).unwrap();
            reloaded(&mut app);
            assert_eq!(state(&app, "t.resaved"), Some(ModuleState::Enabled));
            counted(&mut app)
        });
        let fresh = module(&format!("{test}-fresh"), second);
        let tier = with_jit(Jit::Wait, || counted(&mut load(&fresh)));
        let interpreted = with_jit(Jit::Off, || run(&mut load(&fresh)));
        [after, tier, interpreted]
    }

    /// A capability `t_resaved.<name>` of the number `a` that runs `body`, statements that
    /// end with its result.
    fn handler(name: &str, body: &str) -> String {
        format!(
            "  capability({{ id: \"t_resaved.{name}\", effects: \"mutating\", summary: \"Test.\", args: {{ a: \"number\" }} }},\n    \
             (cx, {{ a }}) => {{ {body} }});\n"
        )
    }

    /// A module of `helpers` and the handlers `handlers` (name and body).
    fn source(helpers: &str, handlers: &[(&str, &str)]) -> String {
        let handlers: String = handlers.iter().map(|(n, b)| handler(n, b)).collect();
        format!(
            "import {{ capability }} from \"luna\";\n\n\
             {helpers}\nexport function load() {{\n{handlers}}}\n"
        )
    }

    /// The calls of `id` with 1, 5 and 0.
    fn calls(id: &'static str) -> Vec<(&'static str, Value)> {
        [1, 5, 0].map(|a| (id, json!({ "a": a }))).to_vec()
    }

    #[test]
    fn a_helper_whose_caller_s_save_changes_its_parameter_s_type_runs_as_in_a_fresh_load() {
        let _serial = serial();
        let pick = "export function pick(a) { return a ? 10 : 20; }";
        let first = source(pick, &[("run", "return { v: pick(a) };")]);
        let second = source(pick, &[("run", "return { v: pick(a > 2) };")]);
        let [after, tier, interpreted] =
            resaved("resaved-type", &first, &second, &calls("t_resaved.run"));
        assert_eq!(
            tier[..3],
            [
                "Ok(Object {\"v\": Number(20)})",
                "Ok(Object {\"v\": Number(10)})",
                "Ok(Object {\"v\": Number(20)})"
            ]
        );
        assert_eq!(tier[3], "3 compiled calls");
        assert_eq!(after, tier);
        assert_eq!(tier[..3], interpreted[..]);
    }

    #[test]
    fn a_helper_whose_caller_s_save_changes_its_result_record_runs_as_in_a_fresh_load() {
        let _serial = serial();
        let mk = "function mk(a) { return { v: a, w: a, x: a, y: a, z: a, p: a, q: a, r: a }; }";
        let first = source(mk, &[("run", "return { v: mk(a).r };")]);
        let second = source(mk, &[("run", "return { v: mk(a > 2).r ? 1 : 0 };")]);
        let [after, tier, interpreted] =
            resaved("resaved-record", &first, &second, &calls("t_resaved.run"));
        assert_eq!(tier[3], "3 compiled calls");
        assert_eq!(after, tier);
        assert_eq!(tier[..3], interpreted[..]);
    }

    #[test]
    fn a_helper_a_save_makes_typed_is_called_as_in_a_fresh_load_by_handlers_the_save_left() {
        let _serial = serial();
        // Two callers that pass different types leave `note` interpreted, and `pa` calls
        // it through the trampoline; the save makes them agree, so it is typed.
        let note = "function note(x) { return x ? 3 : 4; }";
        let pa = ("pa", "note(a); return { v: 3 };");
        let first = source(note, &[pa, ("pb", "note(a > 0); return { v: 4 };")]);
        let second = source(note, &[pa, ("pb", "note(a); return { v: 4 };")]);
        let [after, tier, interpreted] =
            resaved("resaved-typed", &first, &second, &calls("t_resaved.pa"));
        assert_eq!(tier[3], "3 compiled calls");
        assert_eq!(after, tier);
        assert_eq!(tier[..3], interpreted[..]);
    }
}
