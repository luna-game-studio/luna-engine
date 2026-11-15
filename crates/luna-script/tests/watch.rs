//! Watching: with `ScriptSettings.watch_ms` set, a saved file reloads its script module at the
//! next frame boundary; a save that cannot load leaves the module running; and with the typed
//! tier the functions an edit did not touch keep their code.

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

/// What the module's `scaled` gives for 6 times 7: 42 as the fixture is written.
fn scaled(app: &mut App) -> Value {
    let args = json!({ "e": 7, "value": 6, "gain": 7 });
    app.invoke("counter_js.scaled", args).unwrap()["v"].clone()
}

/// Saves `counter.ts` with `scaled` adding `n` to its product.
fn save_plus(manifest: &Path, n: u32) {
    let path = manifest.with_extension("ts");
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
    frame(&mut app);
    assert_eq!(scaled(&mut app), 43);
}

#[test]
fn a_saved_file_reloads_its_module_at_the_next_frame_boundary() {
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
    frame(&mut app);
    assert_eq!(scaled(&mut app), 43);
    assert_eq!(state(&app, MODULE), Some(ModuleState::Enabled));
    // The Registry's state stays, and the frame that saw the save ran the old systems.
    assert_eq!(
        u32_of(&app, e, "example.counter_js::Counter"),
        Some(counted + 1)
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
    let path = manifest.with_extension("ts");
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
    assert!(why.contains("counter.ts:163:"), "{why}");

    // An import outside the rules is refused the same way.
    let outside = good.replacen(
        "import { gains, remember } from \"./lib/memory\";",
        "import { gains, remember } from \"./lib/memory\";\nimport { X } from \"luna.nowhere\";",
        1,
    );
    assert_ne!(outside, good);
    std::fs::write(&path, outside).unwrap();
    frame(&mut app);
    assert_eq!(state(&app, MODULE), Some(ModuleState::Enabled));
    let why = error(&mut app, MODULE);
    assert!(why.contains("does not require `luna.nowhere`"), "{why}");

    std::fs::write(
        &path,
        good.replacen("value * gain;", "value * gain + 1;", 1),
    )
    .unwrap();
    frame(&mut app);
    assert_eq!(scaled(&mut app), 43);
    assert_eq!(error(&mut app, MODULE), "");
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
    fn edited_functions_and_their_callers_run_interpreted_until_their_new_code_lands() {
        let _serial = serial();
        let (mut app, manifest) = with_jit(Jit::Wait, || watched("watch-edited"));
        spawned(&mut app);
        let all = calls_a_frame(&mut app);
        assert!(all >= 2, "{all} compiled calls a frame");
        with_jit(Jit::Hold, || {
            save_plus(&manifest, 1);
            frame(&mut app);
            // The edit runs, interpreted: `scaled`, and the `scale` system that calls it.
            let before = compiled_calls();
            assert_eq!(scaled(&mut app), 43);
            assert_eq!(compiled_calls(), before);
            assert_eq!(calls_a_frame(&mut app), all - 1);
            // What the edit did not touch runs its code: the frame's other systems, and
            // this handler.
            let before = compiled_calls();
            app.invoke("counter_js.gain.set", json!({ "gain": 3 }))
                .unwrap();
            assert_eq!(compiled_calls(), before + 1);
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
    fn functions_whose_fingerprint_did_not_change_keep_their_code_across_the_reload() {
        let _serial = serial();
        with_jit(Jit::Wait, || {
            let before = jit_compiles();
            let (mut app, manifest) = watched("watch-kept");
            let loaded = jit_compiles() - before;
            assert!(loaded >= 8, "{loaded} functions compiled");
            save_plus(&manifest, 1);
            frame(&mut app);
            assert_eq!(scaled(&mut app), 43);
            // `scaled`, the `scale` system and the `scaled_sum` handler, which call it.
            assert_eq!(jit_compiles() - before, loaded + 3);
            // A reload nobody saved for compiles everything again.
            app.reload_module(MODULE).unwrap();
            assert_eq!(jit_compiles() - before, 2 * loaded + 3);
        });
    }

    #[test]
    fn the_previous_load_s_code_is_freed_once_no_function_links_it() {
        let _serial = serial();
        let before = jit_modules();
        with_jit(Jit::Wait, || {
            let (mut app, manifest) = watched("watch-freed");
            assert_eq!(jit_modules(), before + 1);
            // The first load's code runs what the edit did not touch, the second's the rest.
            save_plus(&manifest, 1);
            frame(&mut app);
            assert_eq!((scaled(&mut app), jit_modules()), (json!(43), before + 2));
            // Another edit of the same functions: the second load's code links nothing now.
            save_plus(&manifest, 2);
            frame(&mut app);
            assert_eq!((scaled(&mut app), jit_modules()), (json!(44), before + 2));
            drop(app);
            assert_eq!(jit_modules(), before);
        });
    }

    #[test]
    fn two_saves_within_one_compile_link_only_the_newest_code() {
        let _serial = serial();
        let (mut app, manifest) = with_jit(Jit::Wait, || watched("watch-twice"));
        let before = jit_compiles();
        with_jit(Jit::Hold, || {
            save_plus(&manifest, 1);
            frame(&mut app);
            assert_eq!(scaled(&mut app), 43);
            save_plus(&manifest, 2);
            frame(&mut app);
            assert_eq!(scaled(&mut app), 44);
        });
        assert_eq!(jit_compiles(), before, "nothing landed while held");
        with_jit(Jit::Wait, || {
            frame(&mut app);
            let calls = compiled_calls();
            assert_eq!(scaled(&mut app), 44);
            assert_eq!(compiled_calls(), calls + 1);
            // The second save's three functions; the first save's code was never linked.
            assert_eq!(jit_compiles(), before + 3);
        });
    }
}
