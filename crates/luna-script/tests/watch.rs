//! Watching: with `ScriptSettings.watch_ms` set, a saved file reloads its script module at a
//! frame boundary once the watch has seen it the same twice. A save that cannot load leaves
//! the module running.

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
    let path = manifest.with_file_name("counter.js");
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
fn eval_reports_the_imported_file_that_changed_and_the_module_that_reloaded() {
    let (mut app, manifest) = watched("watch-report");
    enable_eval(&mut app);
    let file = manifest.parent().unwrap().join("lib/memory.js");
    let before = std::fs::read_to_string(&file).unwrap();
    std::fs::write(
        &file,
        before.replace("gains.push(gain)", "gains.push(gain * 8)"),
    )
    .unwrap();

    reloaded(&mut app);
    app.invoke("counter_js.gain.set", json!({ "gain": 3 }))
        .unwrap();
    assert_eq!(
        app.invoke("counter_js.gains", json!({})).unwrap(),
        json!({ "gains": [24] })
    );
    reloaded(&mut app);
    let code = r#"
        import { fromUtf8 } from "luna";
        import { ProjectFileChanged } from "luna.core";
        const events = luna.registry.events(ProjectFileChanged);
        const changes = [];
        for (let i = 0; i < events.len; i++) {
          const body = JSON.parse(fromUtf8(events.payload(i)));
          changes.push({ ...body, author: luna.registry.symbolName(events.author(i)) });
        }
        return changes;
    "#;
    let reported = app.invoke("script.eval", json!({ "code": code })).unwrap();
    assert_eq!(
        reported["value"],
        json!([{"path": file.display().to_string(), "author": "disk", "reloaded": MODULE}])
    );
}

#[test]
fn a_save_that_does_not_parse_leaves_the_module_running_and_script_list_names_the_error() {
    let (mut app, manifest) = watched("watch-broken");
    let path = manifest.with_file_name("counter.js");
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
    let path = manifest.with_file_name("counter.js");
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
    let path = manifest.with_file_name("counter.js");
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
    let path = manifest.with_file_name("counter.js");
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
