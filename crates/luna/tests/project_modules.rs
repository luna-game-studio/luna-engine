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
        [combat(Form::Compiled), armor(Form::Compiled), ui(Form::Jit)]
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
    assert!(
        err.starts_with("6:1:") && err.contains("compiled, jit or interpreted"),
        "{err}"
    );
}

/// The `script.list` entry of script module `name`.
fn listed(app: &mut luna::App, name: &str) -> serde_json::Value {
    let all = app.invoke("script.list", serde_json::json!({})).unwrap();
    let mut all = all["scripts"].as_array().unwrap().iter();
    all.find(|&s| s["name"] == name).cloned().expect("listed")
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
    assert!(
        err.contains("[module t.listed]") && err.contains("`t.other`"),
        "{err}"
    );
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
    let profile = if cfg!(debug_assertions) {
        "debug"
    } else {
        "release"
    };
    let file = path
        .parent()
        .unwrap()
        .join(".luna-cache/libraries")
        .join(profile);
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

/// The repository's root.
fn workspace() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}

/// Copies the files below `from` (a directory of the repository) to `to`.
fn copy_dir(from: &str, to: &Path) {
    fn walk(from: &Path, to: &Path) {
        std::fs::create_dir_all(to).unwrap();
        for item in std::fs::read_dir(from).unwrap().flatten() {
            let path = item.path();
            match path.is_dir() {
                true => walk(&path, &to.join(item.file_name())),
                false => drop(std::fs::copy(&path, to.join(item.file_name())).unwrap()),
            }
        }
    }
    walk(&workspace().join(from), to);
}

/// Runs `luna-module` with `args` on the project at `path`, with `env` set: whether it
/// succeeded, and what it printed.
fn luna_module(path: &Path, args: &[&str], env: &[(&str, &Path)]) -> (bool, String) {
    let mut c = std::process::Command::new(env!("CARGO_BIN_EXE_luna-module"));
    c.arg("--project").arg(path).args(args);
    for (k, v) in env {
        c.env(k, v);
    }
    let out = c.output().unwrap();
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    (
        out.status.success(),
        text + &String::from_utf8_lossy(&out.stderr),
    )
}

/// The profile of this test's build, which the App looks for libraries of.
fn profile() -> (&'static str, &'static [&'static str]) {
    match cfg!(debug_assertions) {
        true => ("debug", &[]),
        false => ("release", &["--release"]),
    }
}

/// The gameplay project with `game.combat` compiled in every build.
fn gameplay(test: &str) -> PathBuf {
    let path = project(
        test,
        &[(
            "project.luna",
            "[project]\nname = \"Gameplay\"\n\
             modules = [luna.scene, luna.physics, luna.logic, luna.script]\n\n\
             [module game.combat]\npath = \"scripts/combat/combat.luna\"\nform = compiled\n\n\
             [when debug]\nform = compiled\n",
        )],
    );
    let root = path.parent().unwrap();
    copy_dir(
        "examples/gameplay/scripts/combat",
        &root.join("scripts/combat"),
    );
    copy_dir("examples/gameplay/docs", &root.join("docs"));
    path
}

#[test]
fn luna_module_build_refreshes_contracts_generates_crates_and_builds_each_compiled_module() {
    let path = gameplay("build");
    let root = path.parent().unwrap();
    let (profile, flags) = profile();
    let mut args = vec!["build"];
    args.extend(flags);
    let (ok, out) = luna_module(&path, &args, &[]);
    assert!(ok, "{out}");
    assert!(
        out.contains("game.combat: 2 compiled, 1 interpreted"),
        "{out}"
    );

    // The modules `game.combat` imports wrote their contract files, channels included.
    let physics = root.join(".luna-cache/contracts/luna.physics.json");
    let physics: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(physics).unwrap()).unwrap();
    let channels = physics["channels"].as_array().unwrap();
    assert!(
        channels
            .iter()
            .any(|c| c["name"] == "luna-physics-module::TriggerEvent"),
        "{channels:?}"
    );
    // Its crate is generated, its report copied, its library where the App looks for it.
    let generated = root.join(".luna-cache/modules/game.combat");
    assert!(generated.join("Cargo.toml").is_file());
    let report = std::fs::read_to_string(generated.join("report.json")).unwrap();
    let report: serde_json::Value = serde_json::from_str(&report).unwrap();
    assert_eq!(report["compiled"], 2, "{report}");
    let library = luna::luna_scene::library_dir(root, profile);
    assert!(
        library
            .join(luna::luna_scene::library_file("game.combat"))
            .is_file()
    );
    let types = root.join(".luna-cache/types");
    assert!(types.join("luna.physics.d.ts").is_file());

    // The project runs it compiled: the library is of the module the App loads.
    let mut app = Project::open(&path).unwrap().app(&[]).unwrap();
    let entry = listed(&mut app, "game.combat");
    assert_eq!(
        (&entry["form"], &entry["compiled"]),
        (&"compiled".into(), &2.into()),
        "{entry}"
    );

    let (ok, out) = luna_module(&path, &["report", "game.combat"], &[]);
    assert!(
        ok && out.contains("game.combat: 2 compiled, 1 interpreted"),
        "{out}"
    );
    assert!(out.contains("'combat.ts#load' runs interpreted"), "{out}");
}

#[test]
fn luna_module_build_web_generates_the_linked_list() {
    let path = gameplay("web");
    let root = path.parent().unwrap();
    // A module crate of Rust and TypeScript, which the list links by its crate.
    let text = std::fs::read_to_string(&path).unwrap()
        + "\n[module t.mixed]\npath = \"modules/mixed/mixed.luna\"\nform = interpreted\n";
    std::fs::write(&path, text).unwrap();
    let mixed = root.join("modules/mixed");
    std::fs::create_dir_all(&mixed).unwrap();
    std::fs::write(mixed.join("Cargo.toml"), "[package]\nname = \"t-mixed\"\n").unwrap();
    std::fs::write(
        mixed.join("mixed.luna"),
        "[module t.mixed]\nversion = \"0.1.0\"\n",
    )
    .unwrap();
    std::fs::write(mixed.join("mixed.ts"), "export function load() {}\n").unwrap();

    let (ok, out) = luna_module(&path, &["build", "--web", "--release"], &[]);
    assert!(ok, "{out}");
    let linked = root.join(".luna-cache/modules/linked");
    let cargo = std::fs::read_to_string(linked.join("Cargo.toml")).unwrap();
    assert!(cargo.contains("name = \"luna-project-modules\""), "{cargo}");
    assert!(
        cargo.contains("t-mixed = { path = \"../../../modules/mixed\", features = [\"linked\"] }"),
        "{cargo}"
    );
    let lib = std::fs::read_to_string(linked.join("src/lib.rs")).unwrap();
    assert!(
        lib.contains("vec![m_luna_module_game_combat::linked(), t_mixed::linked()]"),
        "{lib}"
    );
    assert!(
        lib.contains("manifest = \"../../../scripts/combat/combat.luna\""),
        "{lib}"
    );
    let compiled = linked.join("src/m_luna_module_game_combat.rs");
    let compiled = std::fs::read_to_string(compiled).unwrap();
    assert!(compiled.contains("pub const COMPILED: luna_abi::Compiled"));
    // No native library is built for the web.
    let native = luna::luna_scene::library_dir(root, "release");
    assert!(!native.exists());
}

#[cfg(all(unix, target_arch = "x86_64"))]
#[test]
fn the_cpu_setting_reaches_the_build_of_native_module_libraries() {
    use std::os::unix::fs::PermissionsExt;
    let flags = |cpu: &str, test: &str| {
        let path = gameplay(test);
        let root = path.parent().unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        let text = text.replacen("[project]\n", &format!("[project]\n{cpu}"), 1);
        std::fs::write(&path, text).unwrap();
        // A cargo that writes down the flags it was given and builds nothing.
        let cargo = root.join("cargo.sh");
        let log = root.join("rustflags");
        let script = format!(
            "#!/bin/sh\necho \"$RUSTFLAGS\" >> '{}'\nexit 1\n",
            log.display()
        );
        std::fs::write(&cargo, script).unwrap();
        std::fs::set_permissions(&cargo, std::fs::Permissions::from_mode(0o755)).unwrap();
        let (ok, out) = luna_module(&path, &["build"], &[("CARGO", &cargo)]);
        assert!(!ok, "{out}");
        std::fs::read_to_string(log).unwrap()
    };
    let v3 = flags("cpu = \"x86-64-v3\"\n", "cpu-v3");
    assert!(v3.contains("-C target-cpu=x86-64-v3"), "{v3}");
    let baseline = flags("cpu = \"baseline\"\n", "cpu-baseline");
    assert!(!baseline.contains("target-cpu"), "{baseline}");
}

#[test]
fn a_mixed_module_s_library_is_built_again_after_an_edit_of_its_rust_alone() {
    let path = project(
        "mixed",
        &[(
            "project.luna",
            "[project]\nname = \"Mixed\"\nmodules = [luna.script]\n\n\
             [module game.armor]\npath = \"modules/armor/armor.luna\"\nform = compiled\n\n\
             [when debug]\nform = compiled\n",
        )],
    );
    let root = path.parent().unwrap();
    let armor = root.join("modules/armor");
    for dir in ["src", "docs"] {
        copy_dir(&format!("examples/mixed/armor/{dir}"), &armor.join(dir));
    }
    for file in ["armor.luna", "armor.ts", "build.rs"] {
        let from = workspace().join("examples/mixed/armor").join(file);
        std::fs::copy(from, armor.join(file)).unwrap();
    }
    // The example's crate on its own, outside the repository's workspace.
    let crates = workspace().join("crates");
    let cargo = format!(
        "[package]\nname = \"luna-example-armor\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n\
         [lib]\ncrate-type = [\"cdylib\", \"rlib\"]\n\n[features]\nlinked = []\n\n\
         [dependencies]\nluna-abi = {{ path = \"{c}/luna-abi\" }}\n\
         luna-script-rt = {{ path = \"{c}/luna-script-rt\" }}\n\n\
         [build-dependencies]\nluna-tsc = {{ path = \"{c}/luna-tsc\" }}\n\n[workspace]\n",
        c = crates.display()
    );
    std::fs::write(armor.join("Cargo.toml"), cargo).unwrap();

    let (profile, flags) = profile();
    let mut args = vec!["build"];
    args.extend(flags);
    let library = luna::luna_scene::library_dir(root, profile)
        .join(luna::luna_scene::library_file("game.armor"));
    let (ok, out) = luna_module(&path, &args, &[]);
    assert!(ok, "{out}");
    let first = std::fs::read(&library).unwrap();
    assert!(out.contains("game.armor: 3 compiled"), "{out}");

    // A function added to the Rust part alone, which the script's sources do not show.
    let script = armor.join("src/script.rs");
    let text = std::fs::read_to_string(&script).unwrap()
        + "\n/// Twice `x`.\npub fn twice(x: f64) -> f64 {\n    x * 2.0\n}\n";
    std::fs::write(&script, text).unwrap();
    let (ok, out) = luna_module(&path, &args, &[]);
    assert!(ok, "{out}");
    assert_ne!(
        std::fs::read(&library).unwrap(),
        first,
        "the library was built again"
    );

    let mut app = Project::open(&path).unwrap().app(&[]).unwrap();
    let entry = listed(&mut app, "game.armor");
    assert_eq!(entry["form"], "compiled", "{entry}");
}
