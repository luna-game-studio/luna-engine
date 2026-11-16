//! A project's own modules: its `[module <name>]` sections, the form each takes per build, how
//! the App loads them, and `luna-module`, which builds their libraries.

use std::path::{Path, PathBuf};

use luna::Project;
use luna::luna_scene::{Form, ModuleSection};

/// A fresh project directory named after `test` holding `files`; returns its `project.luna`.
fn project(test: &str, files: &[(&str, &str)]) -> PathBuf {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("modules-{test}"));
    let _ = std::fs::remove_dir_all(&root);
    for (path, text) in files {
        let file = root.join(path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, text).unwrap();
    }
    root.join("project.luna")
}

const SECTIONS: &str = "[project]\nname = \"Sections\"\nmodules = [luna.script]\n\n\
                        [module game.combat]\npath = \"scripts/combat/combat.luna\"\n\
                        form = compiled\n\n\
                        [when web]\nform = interpreted\n\n\
                        [module game.armor]\npath = \"modules/armor/armor.luna\"\n\
                        form = compiled\n\n\
                        [when debug]\nform = compiled\n\n\
                        [module game.ui]\npath = \"ui/ui.luna\"\n\n\
                        [when release]\nform = jit\n";

fn sections(tags: &[&str]) -> Vec<(String, String, Form)> {
    let project = Project::from_text(SECTIONS, tags).unwrap();
    let all = project.module_sections.iter();
    let all = all.map(|ModuleSection { name, path, form }| (name.clone(), path.clone(), *form));
    all.collect()
}

#[test]
fn module_sections_give_each_module_its_path_and_form_per_build() {
    let section = |name: &str, path: &str, form| (name.to_string(), path.to_string(), form);
    let combat = |form| section("game.combat", "scripts/combat/combat.luna", form);
    let armor = |form| section("game.armor", "modules/armor/armor.luna", form);
    let ui = |form| section("game.ui", "ui/ui.luna", form);
    // A release build takes each section's `form`, `interpreted` when it names none, and the
    // `[when]` sections that match its tags.
    assert_eq!(
        sections(&["native", "release"]),
        [
            combat(Form::Compiled),
            armor(Form::Compiled),
            ui(Form::Jit)
        ]
    );
    assert_eq!(
        sections(&["web", "release"]),
        [
            combat(Form::Interpreted),
            armor(Form::Compiled),
            ui(Form::Jit)
        ]
    );
    // A debug build runs each module through the typed tier unless a `[when]` names its form.
    assert_eq!(
        sections(&["native", "debug"]),
        [combat(Form::Jit), armor(Form::Compiled), ui(Form::Jit)]
    );
    assert_eq!(
        sections(&["web", "debug"]),
        [
            combat(Form::Interpreted),
            armor(Form::Compiled),
            ui(Form::Jit)
        ]
    );
}

#[test]
fn a_module_section_without_a_path_or_with_an_unknown_form_fails_at_its_line() {
    let text = "[project]\nname = \"Bad\"\n\n[module game.x]\nform = compiled\n";
    let err = Project::from_text(text, &["native", "release"]).unwrap_err();
    assert!(err.starts_with("4:1:") && err.contains("`path`"), "{err}");
    let text = "[project]\nname = \"Bad\"\n\n[module game.x]\npath = \"x/x.luna\"\n\
                form = native\n";
    let err = Project::from_text(text, &["native", "release"]).unwrap_err();
    assert!(err.starts_with("6:1:") && err.contains("compiled, jit or interpreted"), "{err}");
}

/// The `script.list` entry of script module `name`.
fn listed(app: &mut luna::App, name: &str) -> serde_json::Value {
    let all = app.invoke("script.list", serde_json::json!({})).unwrap();
    let all = all["scripts"].as_array().unwrap().iter();
    all.cloned().find(|s| s["name"] == name).expect("listed")
}

/// A script module's manifest and an entry that registers nothing.
fn script(name: &str) -> (String, &'static str) {
    let manifest = format!("[module {name}]\nversion = \"0.1.0\"\n");
    (manifest, "export function load() {}\n")
}

#[test]
fn a_module_in_a_section_is_not_looked_for_in_module_dirs() {
    let (listed, entry) = script("t.listed");
    let (own, _) = script("t.own");
    // A second manifest of `t.listed` in the module directory, which would fail its load.
    let broken = "[module t.listed]\nversion = \"0.2.0\"\n";
    let path = project(
        "listed",
        &[
            (
                "project.luna",
                "[project]\nname = \"Listed\"\nmodules = [luna.script]\n\
                 module_dirs = [\"mods\"]\n\n\
                 [module t.listed]\npath = \"mods/listed/listed.luna\"\n\n\
                 [module t.own]\npath = \"scripts/own/own.luna\"\n",
            ),
            ("mods/listed/listed.luna", &listed),
            ("mods/listed/listed.ts", entry),
            ("mods/other/listed.luna", broken),
            ("mods/other/listed.ts", "syntax error ("),
            ("scripts/own/own.luna", &own),
            ("scripts/own/own.ts", entry),
        ],
    );
    let app = Project::open(&path).unwrap().app(&[]).unwrap();
    assert_eq!(app.module("t.listed").unwrap().manifest.version, "0.1.0");
    assert!(app.module("t.own").is_some());
}

#[test]
fn a_section_whose_manifest_names_another_module_fails_the_load() {
    let (other, entry) = script("t.other");
    let path = project(
        "misnamed",
        &[
            (
                "project.luna",
                "[project]\nname = \"Misnamed\"\nmodules = [luna.script]\n\n\
                 [module t.listed]\npath = \"scripts/x/x.luna\"\n",
            ),
            ("scripts/x/x.luna", &other),
            ("scripts/x/x.ts", entry),
        ],
    );
    let err = Project::open(&path).unwrap().app(&[]).err().unwrap();
    assert!(err.contains("[module t.listed]") && err.contains("`t.other`"), "{err}");
}

#[test]
fn module_dirs_still_load_dropped_in_modules_interpreted() {
    let (dropped, entry) = script("t.dropped");
    let path = project(
        "dropped",
        &[
            (
                "project.luna",
                "[project]\nname = \"Dropped\"\nmodules = [luna.script]\n\
                 module_dirs = [\"mods\"]\n",
            ),
            ("mods/dropped/dropped.luna", &dropped),
            ("mods/dropped/dropped.ts", entry),
        ],
    );
    let mut app = Project::open(&path).unwrap().app(&[]).unwrap();
    let entry = listed(&mut app, "t.dropped");
    assert_eq!(entry["form"], "interpreted", "{entry}");
    assert!(entry["library"].is_null(), "{entry}");
}

/// The test counter library's script module: its manifest and files, which its library was
/// built from.
const COUNTER_FILES: [(&str, &str); 3] = [
    (
        "scripts/counter/counter.luna",
        include_str!("../../luna-script/tests/library/counter/counter.luna"),
    ),
    (
        "scripts/counter/counter.ts",
        include_str!("../../luna-script/tests/library/counter/counter.ts"),
    ),
    (
        "scripts/counter/lib/memory.ts",
        include_str!("../../luna-script/tests/library/counter/lib/memory.ts"),
    ),
];

#[test]
fn project_run_adds_linked_modules_before_loading_script_modules() {
    // `t.user` requires the native module `counter`, which the build links.
    let user = "[module t.user]\nversion = \"0.1.0\"\n\n[requires counter version=\"*\"]\n";
    let mut files = vec![
        (
            "project.luna",
            "[project]\nname = \"Web\"\nmodules = [luna.script]\n\n\
             [module t.user]\npath = \"scripts/user/user.luna\"\n\n\
             [module example.counter_js]\npath = \"scripts/counter/counter.luna\"\n\
             form = compiled\n\n\
             [when debug]\nform = compiled\n",
        ),
        ("scripts/user/user.luna", user),
        ("scripts/user/user.ts", "export function load() {}\n"),
    ];
    files.extend(COUNTER_FILES);
    let path = project("linked", &files);
    let natives = [
        luna_example_hot_counter::linked(),
        luna_test_counter_library::linked(),
    ];
    let project = Project::open(&path).unwrap();
    let mut app = project.app_with(&[], &natives).unwrap();
    assert!(app.module("t.user").is_some());
    // The module library linked in is the counter script module's, and runs compiled.
    let entry = listed(&mut app, "example.counter_js");
    assert_eq!(entry["form"], "compiled", "{entry}");
    assert_eq!(entry["library"], "example.counter_js", "{entry}");
}

#[test]
fn a_compiled_module_whose_library_is_missing_runs_interpreted_and_says_so() {
    let mut files = vec![(
        "project.luna",
        "[project]\nname = \"Missing\"\nmodules = [luna.script]\n\n\
         [module example.counter_js]\npath = \"scripts/counter/counter.luna\"\n\
         form = compiled\n\n\
         [when debug]\nform = compiled\n",
    )];
    files.extend(COUNTER_FILES);
    let path = project("missing", &files);
    let mut app = Project::open(&path).unwrap().app(&[]).unwrap();
    let entry = listed(&mut app, "example.counter_js");
    assert_eq!(entry["form"], "interpreted", "{entry}");
    let profile = if cfg!(debug_assertions) { "debug" } else { "release" };
    let file = path.parent().unwrap().join(".luna-cache/libraries").join(profile);
    let file = file.join(luna::luna_scene::library_file("example.counter_js"));
    assert_eq!(entry["library"], file.display().to_string(), "{entry}");
    let why = entry["library_error"].as_str().unwrap_or_default();
    assert!(!why.is_empty(), "{entry}");
}

#[test]
fn a_module_s_form_sets_whether_the_typed_tier_compiles_it() {
    let form = |form: &str| {
        let text = format!(
            "[project]\nname = \"Forms\"\nmodules = [luna.script]\n\n\
             [module example.counter_js]\npath = \"scripts/counter/counter.luna\"\n\
             form = {form}\n\n\
             [when debug]\nform = {form}\n"
        );
        let mut files = vec![("project.luna", text.as_str())];
        files.extend(COUNTER_FILES);
        let path = project(&format!("form-{form}"), &files);
        let mut app = Project::open(&path).unwrap().app(&[]).unwrap();
        listed(&mut app, "example.counter_js")
    };
    let jit = form("jit");
    assert_eq!(jit["form"], "jit", "{jit}");
    assert!(jit["jit"].as_u64() > Some(0), "{jit}");
    let interpreted = form("interpreted");
    assert_eq!(interpreted["form"], "interpreted", "{interpreted}");
    assert_eq!(interpreted["jit"].as_u64().unwrap_or(0), 0, "{interpreted}");
}
