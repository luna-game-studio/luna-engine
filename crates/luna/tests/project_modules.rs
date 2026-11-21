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
            ui(Form::Interpreted)
        ]
    );
    assert_eq!(
        sections(&["web", "release"]),
        [
            combat(Form::Interpreted),
            armor(Form::Compiled),
            ui(Form::Interpreted)
        ]
    );
    // A debug build uses the script backend unless a matching condition names a form.
    assert_eq!(
        sections(&["native", "debug"]),
        [
            combat(Form::Interpreted),
            armor(Form::Compiled),
            ui(Form::Interpreted)
        ]
    );
    assert_eq!(
        sections(&["web", "debug"]),
        [
            combat(Form::Interpreted),
            armor(Form::Compiled),
            ui(Form::Interpreted)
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
        err.starts_with("6:1:") && err.contains("compiled or interpreted"),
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
            ("mods/listed/listed.js", entry),
            ("mods/other/listed.luna", broken),
            ("mods/other/listed.js", "syntax error ("),
            ("scripts/own/own.luna", &own),
            ("scripts/own/own.js", entry),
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
            ("scripts/x/x.js", entry),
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
            ("mods/dropped/dropped.js", entry),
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
        "scripts/counter/counter.js",
        include_str!("../../luna-script/tests/library/counter/counter.js"),
    ),
    (
        "scripts/counter/lib/memory.js",
        include_str!("../../luna-script/tests/library/counter/lib/memory.js"),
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
        ("scripts/user/user.js", "export function load() {}\n"),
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

/// A linked Rust module with the counter library's no-op Rust load.
fn linked_rust_module(manifest: &'static str) -> luna::LinkedModule {
    let mut module = luna_test_counter_library::linked();
    module.manifest = manifest;
    module.entries.compiled = None;
    module.entries.call = None;
    module
}

#[test]
fn a_linked_rust_module_loads_after_its_provider_even_if_listed_first() {
    let project = Project::from_text("[project]\nname = \"Dependencies\"\n", &[]).unwrap();
    let consumer = linked_rust_module(
        "[module t.consumer]\nversion = \"0.1.0\"\n\n[requires counter version=\"*\"]\n",
    );
    let app = project
        .app_with(&[], &[consumer, luna_example_hot_counter::linked()])
        .unwrap();
    assert_eq!(
        app.module_state("t.consumer"),
        Some(luna::luna_app::ModuleState::Enabled)
    );
}

#[test]
fn a_linked_rust_module_can_require_a_script_module() {
    let path = project(
        "linked-script-dependency",
        &[
            (
                "project.luna",
                "[project]\nname = \"Dependencies\"\nmodules = [luna.script]\n\n\
                 [module t.consumer]\npath = \"modules/consumer/consumer.luna\"\n\n\
                 [module t.provider]\npath = \"scripts/provider/provider.luna\"\n",
            ),
            (
                "scripts/provider/provider.luna",
                "[module t.provider]\nversion = \"0.1.0\"\n\n[requires counter version=\"*\"]\n",
            ),
            (
                "scripts/provider/provider.js",
                "export function load() {}\n",
            ),
        ],
    );
    let consumer = linked_rust_module(
        "[module t.consumer]\nversion = \"0.1.0\"\n\n[requires t.provider version=\"*\"]\n",
    );
    let app = Project::open(path)
        .unwrap()
        .app_with(&[], &[consumer, luna_example_hot_counter::linked()])
        .unwrap();
    for name in ["counter", "t.provider", "t.consumer"] {
        assert_eq!(
            app.module_state(name),
            Some(luna::luna_app::ModuleState::Enabled),
            "{name}"
        );
    }
}

#[test]
fn a_packaged_project_skips_linked_tooling_modules() {
    const PROJECT: &str = "[project]\nname = \"Tooling\"\n";
    let tooling = luna::LinkedModule {
        manifest: concat!(
            include_str!("../../../examples/hot-counter/counter.luna"),
            "\ntooling = true\n"
        ),
        ..luna_example_hot_counter::linked()
    };
    let project = Project::from_text(PROJECT, &[]).unwrap();
    assert!(
        project
            .app_with(&[], &[tooling])
            .unwrap()
            .module("counter")
            .is_some()
    );

    let pack = luna::luna_scene::write_pack(vec![luna::luna_scene::PackEntry {
        id: 0,
        kind: "project".into(),
        path: "project.luna".into(),
        data: PROJECT.as_bytes().to_vec(),
    }]);
    let app = Project::from_pack(pack)
        .unwrap()
        .app_with(&[], &[tooling])
        .unwrap();
    assert!(app.module("counter").is_none());
}

#[test]
fn a_compiled_module_whose_library_is_missing_runs_interpreted_and_says_why() {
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
fn a_compiled_module_of_a_pack_read_from_memory_says_its_library_is_not_linked() {
    let (manifest, ts) = script("t.packed");
    let project = "[project]\nname = \"Packed\"\nmodules = [luna.script]\n\n\
                   [module t.packed]\npath = \"scripts/packed/packed.luna\"\nform = compiled\n\n\
                   [when debug]\nform = compiled\n";
    let packed = |kind: &str, path: &str, data: &str| luna::luna_scene::PackEntry {
        id: 0,
        kind: kind.into(),
        path: path.into(),
        data: data.as_bytes().to_vec(),
    };
    let pack = luna::luna_scene::write_pack(vec![
        packed("project", "project.luna", project),
        packed("module", "scripts/packed/packed.luna", &manifest),
        packed("raw", "scripts/packed/packed.js", ts),
    ]);
    let mut app = Project::from_pack(pack).unwrap().app(&[]).unwrap();
    let listed = listed(&mut app, "t.packed");
    assert_ne!(listed["form"], "compiled", "{listed}");
    let why = listed["library_error"].as_str().unwrap_or_default();
    assert!(why.contains("not linked into this build"), "{listed}");
}

#[test]
fn a_legacy_jit_form_uses_the_script_backend() {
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
    assert_eq!(jit["form"], "interpreted", "{jit}");
    assert!(jit.get("jit").is_none(), "{jit}");
    let interpreted = form("interpreted");
    assert_eq!(interpreted["form"], "interpreted", "{interpreted}");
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
    assert!(out.contains("'combat.js#load' runs interpreted"), "{out}");
}

#[test]
fn luna_module_build_web_generates_the_linked_list() {
    let path = gameplay("web");
    let root = path.parent().unwrap();
    // A module crate of Rust and JavaScript, which the list links by its crate.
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
    std::fs::write(mixed.join("mixed.js"), "export function load() {}\n").unwrap();

    let (ok, out) = luna_module(&path, &["build", "--web", "--release"], &[]);
    assert!(ok, "{out}");
    // Source the web build compiles: beside the project, in no cache.
    let linked = root.join("linked-modules");
    let cargo = std::fs::read_to_string(linked.join("Cargo.toml")).unwrap();
    assert!(cargo.contains("name = \"luna-project-modules\""), "{cargo}");
    assert!(
        cargo.contains("t-mixed = { path = \"../modules/mixed\", features = [\"linked\"] }"),
        "{cargo}"
    );
    let all = "vec![m_luna_module_game_combat::linked(), t_mixed::linked()]";
    let lib = std::fs::read_to_string(linked.join("src/lib.rs")).unwrap();
    assert!(lib.contains(all), "{lib}");
    assert!(
        lib.contains("manifest = \"../scripts/combat/combat.luna\""),
        "{lib}"
    );
    // Building one module keeps the others in the list.
    let (ok, out) = luna_module(&path, &["build", "--web", "--release", "game.combat"], &[]);
    assert!(ok, "{out}");
    let lib = std::fs::read_to_string(linked.join("src/lib.rs")).unwrap();
    assert!(lib.contains(all), "{lib}");
    let compiled = linked.join("src/m_luna_module_game_combat.rs");
    let compiled = std::fs::read_to_string(compiled).unwrap();
    assert!(compiled.contains("pub const COMPILED: luna_abi::Compiled"));
    // No native library is built for the web.
    let native = luna::luna_scene::library_dir(root, "release");
    assert!(!native.exists());
}

fn partial_build_project(test: &str) -> PathBuf {
    project(
        test,
        &[
            (
                "project.luna",
                "[project]\nname = \"Partial\"\nmodules = [luna.script]\n\n\
                 [module t.chosen]\npath = \"chosen/chosen.luna\"\nform = compiled\n\n\
                 [when debug]\nform = compiled\n\n\
                 [module t.peer]\npath = \"peer/peer.luna\"\nform = compiled\n\n\
                 [when debug]\nform = compiled\n",
            ),
            (
                "chosen/chosen.luna",
                "[module t.chosen]\nversion = \"0.1.0\"\n",
            ),
            ("chosen/chosen.js", "export function load() {}\n"),
            ("peer/peer.luna", "[module t.peer]\nversion = \"0.1.0\"\n"),
            ("peer/peer.js", "export function load() {}\n"),
        ],
    )
}

#[test]
fn a_partial_linked_build_refreshes_rust_from_an_old_compiler() {
    let path = partial_build_project("partial-linked");
    let root = path.parent().unwrap();
    let peer = root.join(".luna-cache/modules/t.peer");
    std::fs::create_dir_all(&peer).unwrap();
    std::fs::write(
        peer.join("luna_compiled.rs"),
        "// luna-tsc. Generated: do not edit.\nuse luna_script_rt as rt;\n",
    )
    .unwrap();

    let (ok, out) = luna_module(&path, &["build", "--web", "t.chosen"], &[]);
    assert!(ok, "{out}");
    let rust =
        std::fs::read_to_string(root.join("linked-modules/src/m_luna_module_t_peer.rs")).unwrap();
    assert!(
        rust.contains("pub const COMPILED: luna_abi::Compiled"),
        "{rust}"
    );
    let (ok, out) = luna_module(&path, &["report", "t.peer"], &[]);
    assert!(
        ok && out.contains("t.peer: 0 compiled, 1 interpreted"),
        "{out}"
    );
}

#[test]
fn a_partial_linked_build_refreshes_other_scripts_and_their_imported_contracts() {
    let path = partial_build_project("partial-linked-current");
    let root = path.parent().unwrap();
    let text = std::fs::read_to_string(&path).unwrap()
        + "\n[module t.data]\npath = \"data/data.luna\"\nform = interpreted\n";
    std::fs::write(&path, text).unwrap();
    std::fs::write(
        root.join("peer/peer.luna"),
        WEARER[0]
            .1
            .replace("game.wearer", "t.peer")
            .replace("game.armor", "t.data"),
    )
    .unwrap();
    let peer = root.join("peer/peer.js");
    let script = WEARER[1]
        .1
        .replace("game.wearer", "t.peer")
        .replace("game.armor", "t.data");
    std::fs::write(&peer, &script).unwrap();
    std::fs::create_dir(root.join("data")).unwrap();
    std::fs::write(
        root.join("data/data.luna"),
        "[module t.data]\nversion = \"0.1.0\"\ncontract.components = [t.data::Health]\n",
    )
    .unwrap();
    let provider = root.join("data/data.js");
    let data = "import { component, f32 } from \"luna\";\n\
                export const Health = component(\"t.data::Health\", { current: f32 });\n\
                export function load() {}\n";
    std::fs::write(&provider, data).unwrap();

    let partial = || {
        let (ok, out) = luna_module(&path, &["build", "--linked", "t.chosen"], &[]);
        assert!(ok && out.contains("t.peer: 1 compiled"), "{out}");
        std::fs::read_to_string(root.join("linked-modules/src/m_luna_module_t_peer.rs")).unwrap()
    };
    let before = partial();
    std::fs::write(&peer, script.replace("let total = 0", "let total = 1")).unwrap();
    let with_source = partial();
    assert_ne!(
        before, with_source,
        "the linked module must include the script edit"
    );
    std::fs::write(
        &provider,
        data.replace("{ current: f32 }", "{ max: f32, current: f32 }"),
    )
    .unwrap();
    assert_ne!(
        with_source,
        partial(),
        "the linked module must read the updated component layout"
    );
}

#[test]
fn a_partial_native_build_ignores_an_old_generated_manifest() {
    let path = partial_build_project("partial-native");
    let root = path.parent().unwrap();
    let peer = root.join(".luna-cache/modules/t.peer");
    std::fs::create_dir_all(&peer).unwrap();
    let manifest = "# Generated by luna-module from the script module `t.peer`; every build writes it.\n\
                    [package]\nname = \"luna-module-t-peer\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\
                    [lib]\npath = \"lib.rs\"\n\
                    [dependencies]\nluna-script-rt = { path = \"../../../engine/crates/luna-script-rt\" }\n";
    std::fs::write(peer.join("Cargo.toml"), manifest).unwrap();
    std::fs::write(peer.join("lib.rs"), "include!(\"luna_compiled.rs\");\n").unwrap();

    // The linked build refreshes the Rust, while the legacy native manifest is still cached.
    let (ok, out) = luna_module(&path, &["build", "--web", "t.chosen"], &[]);
    assert!(ok, "{out}");
    let (profile, flags) = profile();
    let mut args = vec!["build", "t.chosen"];
    args.extend(flags);
    let (ok, out) = luna_module(&path, &args, &[]);
    assert!(ok, "{out}");
    let libraries = luna::luna_scene::library_dir(root, profile);
    let file = |name| libraries.join(luna::luna_scene::library_file(name));
    assert!(file("t.chosen").is_file());
    assert!(!file("t.peer").exists());
}

#[test]
fn a_linked_release_build_reads_the_release_modules_and_their_contracts() {
    let path = counter_crate_project("native-linked-release");
    let root = path.parent().unwrap();
    std::fs::write(
        &path,
        "[project]\nname = \"Release\"\nmodules = [luna.script]\n\n\
         [module counter]\npath = \"scripts/dev/counter.luna\"\n\n\
         [when release]\npath = \"modules/counter/counter.luna\"\n\n\
         [module t.reader]\npath = \"scripts/reader/reader.luna\"\nform = compiled\n",
    )
    .unwrap();
    let files = [
        (
            "dev/counter.luna",
            "[module counter]\nversion = \"0.0.1\"\n",
        ),
        ("dev/counter.js", "export function load() {}\n"),
        (
            "reader/reader.luna",
            "[module t.reader]\nversion = \"0.1.0\"\n\n[requires counter version=\"^0.1\"]\n",
        ),
        (
            "reader/reader.js",
            "import { Counter } from \"counter\";\nexport function load() { void Counter; }\n",
        ),
    ];
    for (file, text) in files {
        let file = root.join("scripts").join(file);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, text).unwrap();
    }
    let (ok, out) = luna_module(&path, &["build", "--linked", "--release"], &[]);
    assert!(ok, "{out}");
    let contract =
        std::fs::read_to_string(root.join(".luna-cache/contracts/counter.json")).unwrap();
    assert!(contract.contains("counter::Counter"), "{contract}");
    let linked = std::fs::read_to_string(root.join("linked-modules/src/lib.rs")).unwrap();
    assert!(
        linked.contains("luna_example_hot_counter::linked()"),
        "{linked}"
    );
}

#[test]
fn a_web_build_loads_the_web_release_modules_and_native_contract_providers() {
    let path = counter_crate_project("web-release");
    let root = path.parent().unwrap();
    let files = [
        (
            "project.luna",
            "[project]\nname = \"Web\"\n\n\
             [when web release]\nmodules = [luna.script]\n\n\
             [module counter]\npath = \"native/counter.luna\"\n\n\
             [when web release]\npath = \"modules/counter/counter.luna\"\n\n\
             [module t.reader]\npath = \"reader/reader.luna\"\nform = compiled\n",
        ),
        (
            "native/counter.luna",
            "[module counter]\nversion = \"0.0.1\"\n",
        ),
        ("native/counter.js", "export function load() {}\n"),
        (
            "reader/reader.luna",
            "[module t.reader]\nversion = \"0.1.0\"\n\n\
             [requires counter version=\"^0.1\"]\n",
        ),
        (
            "reader/reader.js",
            "import { Counter } from \"counter\";\nexport function load() { void Counter; }\n",
        ),
    ];
    for (file, text) in files {
        let file = root.join(file);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, text).unwrap();
    }
    let manifest = root.join("modules/counter/counter.luna");
    let text = std::fs::read_to_string(&manifest)
        .unwrap()
        .replace("version = \"0.1.0\"", "version = \"0.0.1\"")
        + "\n[when web release]\nversion = \"0.1.0\"\n";
    std::fs::write(manifest, text).unwrap();
    let native = luna::luna_scene::library_dir(root, "release");
    std::fs::create_dir_all(&native).unwrap();
    let library = native.join(luna::luna_scene::library_file("counter"));
    std::fs::write(&library, "native release library").unwrap();
    let (ok, out) = luna_module(&path, &["build", "--web", "--release"], &[]);
    assert!(ok, "{out}");
    assert!(
        std::fs::read(&library).unwrap() == b"native release library",
        "the web contract build overwrote the native release library"
    );
    let contract =
        std::fs::read_to_string(root.join(".luna-cache/contracts/counter.json")).unwrap();
    assert!(contract.contains("counter::Counter"), "{contract}");
    let linked = std::fs::read_to_string(root.join("linked-modules/src/lib.rs")).unwrap();
    assert!(
        linked.contains("luna_example_hot_counter::linked()"),
        "{linked}"
    );
}

#[test]
fn a_native_binary_runs_a_compiled_script_module_linked_into_it() {
    let path = gameplay("native-linked");
    let root = path.parent().unwrap();
    let (profile, flags) = profile();
    let mut args = vec!["build", "--linked"];
    args.extend(flags);
    let (ok, out) = luna_module(&path, &args, &[]);
    assert!(ok && out.contains("game.combat: 2 compiled"), "{out}");
    assert!(!luna::luna_scene::library_dir(root, profile).exists());

    let packages = root.join("packages");
    std::fs::create_dir(&packages).unwrap();
    std::fs::write(
        packages.join("game.luna"),
        format!(
            "[package game]\nplatform = {}\nprofile = {profile}\nlinked_modules = true\n\
             output = \"out/game.lpk\"\n",
            std::env::consts::OS,
        ),
    )
    .unwrap();

    let game = root.join("game");
    std::fs::create_dir_all(game.join("src")).unwrap();
    let engine = workspace().join("crates/luna");
    std::fs::write(
        game.join("Cargo.toml"),
        format!(
            "[package]\nname = \"linked-script-game\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\
             [dependencies]\nluna = {{ path = {engine:?} }}\nserde_json = \"1\"\n\
             luna-project-modules = {{ path = \"../linked-modules\" }}\n[workspace]\n"
        ),
    )
    .unwrap();
    std::fs::write(
        game.join("src/main.rs"),
        r#"use luna::Project;
use serde_json::json;

fn main() {
    let linked = luna_project_modules::linked();
    let project = Project::open("project.luna").unwrap();
    let mut app = project.app_with(&[], &linked).unwrap();
    let pack = app.invoke("asset.pack", json!({ "package": "game" })).unwrap();
    assert_eq!(pack["libraries"], json!([]));
    let project = Project::open("out/game.lpk").unwrap();
    let mut game = project.app_with(&[], &linked).unwrap();
    let list = game.invoke("script.list", json!({})).unwrap();
    let modules = list["scripts"].as_array().unwrap();
    let combat = modules.iter().find(|m| m["name"] == "game.combat").unwrap();
    assert_eq!(combat["backend"], "v8", "{combat}");
    assert_eq!(combat["library"], "game.combat", "{combat}");
    assert_eq!(combat["form"], "compiled", "{combat}");
    assert_eq!(combat["compiled"], 2, "{combat}");
    let calls = luna::luna_script::testing::compiled_calls();
    game.run_fixed(1);
    assert!(luna::luna_script::testing::compiled_calls() > calls);
}
"#,
    )
    .unwrap();
    let out = std::process::Command::new(std::env::var_os("CARGO").unwrap_or("cargo".into()))
        .current_dir(root)
        .args(["run", "--quiet", "--manifest-path"])
        .arg(game.join("Cargo.toml"))
        .arg("--target-dir")
        .arg(workspace().join("target"))
        .args(flags)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}

#[cfg(all(unix, target_arch = "x86_64"))]
#[test]
fn the_cpu_setting_of_the_build_reaches_the_library_alone() {
    use std::os::unix::fs::PermissionsExt;
    // What cargo is given when the project says `cpu` and luna-module builds with `args`: its
    // arguments, then RUSTFLAGS.
    let given = |cpu: &str, args: &[&str], test: &str| {
        let path = gameplay(test);
        let root = path.parent().unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        let text = text.replacen("\n\n[module", &format!("\n\n{cpu}\n[module"), 1);
        std::fs::write(&path, text).unwrap();
        // A cargo that writes down what it was given and builds nothing.
        let cargo = root.join("cargo.sh");
        let log = root.join("given");
        let script = format!(
            "#!/bin/sh\necho \"$*\" >> '{log}'\necho \"RUSTFLAGS=$RUSTFLAGS\" >> '{log}'\nexit 1\n",
            log = log.display()
        );
        std::fs::write(&cargo, script).unwrap();
        std::fs::set_permissions(&cargo, std::fs::Permissions::from_mode(0o755)).unwrap();
        let (ok, out) = luna_module(&path, args, &[("CARGO", &cargo)]);
        assert!(!ok, "{out}");
        std::fs::read_to_string(log).unwrap()
    };
    let v3 = given("cpu = \"x86-64-v3\"", &["build"], "cpu-v3");
    // The library's crate alone is built for it, and the flags cargo is configured with stay.
    assert!(
        v3.contains("rustc") && v3.contains("-- -C target-cpu=x86-64-v3"),
        "{v3}"
    );
    assert!(!v3.contains("RUSTFLAGS=-C"), "{v3}");
    let baseline = given("cpu = \"baseline\"", &["build"], "cpu-baseline");
    assert!(!baseline.contains("target-cpu"), "{baseline}");
    // `cpu` as the build's tags read it, not the tool's.
    let release = "[when release]\ncpu = \"x86-64-v3\"\n";
    let built = given(release, &["build", "--release"], "cpu-release");
    assert!(built.contains("target-cpu=x86-64-v3"), "{built}");
    let built = given(release, &["build"], "cpu-debug");
    assert!(!built.contains("target-cpu"), "{built}");
}

/// A project with the module crate `game.armor` (the mixed example, its crate on its own
/// outside the repository's workspace) at `modules/armor/`, and `project`, its file, which
/// names it; a package `linux` of this test's profile writes `out/game.lpk`.
fn armor_project(test: &str, project: &str, files: &[(&str, &str)]) -> PathBuf {
    let (profile, _) = profile();
    let package = format!(
        "[package linux]\nplatform = linux\nprofile = {profile}\noutput = \"out/game.lpk\"\n"
    );
    let mut all = vec![("project.luna", project), ("packages/linux.luna", &package)];
    all.extend(files);
    let path = self::project(test, &all);
    let root = path.parent().unwrap();
    let armor = root.join("modules/armor");
    for dir in ["src", "docs"] {
        copy_dir(&format!("examples/mixed/armor/{dir}"), &armor.join(dir));
    }
    for file in ["armor.luna", "armor.js", "build.rs"] {
        let from = workspace().join("examples/mixed/armor").join(file);
        std::fs::copy(from, armor.join(file)).unwrap();
    }
    let crates = workspace().join("crates");
    let cargo = format!(
        "[package]\nname = \"luna-example-armor\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n\
         [lib]\ncrate-type = [\"cdylib\", \"rlib\"]\n\n[features]\nlinked = []\n\n\
         [dependencies]\nluna-abi = {{ path = \"{c}/luna-abi\" }}\n\
         luna-js-rt = {{ path = \"{c}/luna-js-rt\" }}\n\n\
         [build-dependencies]\nluna-js2rs = {{ path = \"{c}/luna-js2rs\" }}\n\n[workspace]\n",
        c = crates.display()
    );
    std::fs::write(armor.join("Cargo.toml"), cargo).unwrap();
    path
}

/// `luna-module build` in this test's profile.
fn build(path: &Path) -> (bool, String) {
    let mut args = vec!["build"];
    args.extend(profile().1);
    luna_module(path, &args, &[])
}

#[test]
fn a_mixed_module_s_library_is_built_again_after_an_edit_of_its_rust_alone() {
    let path = armor_project(
        "mixed",
        "[project]\nname = \"Mixed\"\nmodules = [luna.script]\n\n\
         [module game.armor]\npath = \"modules/armor/armor.luna\"\nform = compiled\n\n\
         [when debug]\nform = compiled\n",
        &[],
    );
    let root = path.parent().unwrap();
    let armor = root.join("modules/armor");
    let library = luna::luna_scene::library_dir(root, profile().0)
        .join(luna::luna_scene::library_file("game.armor"));
    let (ok, out) = build(&path);
    assert!(ok, "{out}");
    let first = std::fs::read(&library).unwrap();
    assert!(out.contains("game.armor: 3 compiled"), "{out}");

    // A function added to the Rust part alone, which the script's sources do not show.
    let script = armor.join("src/script.rs");
    let text = std::fs::read_to_string(&script).unwrap()
        + "\n/// Twice `x`.\npub fn twice(x: f64) -> f64 {\n    x * 2.0\n}\n";
    std::fs::write(&script, text).unwrap();
    let (ok, out) = build(&path);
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

/// A script module that reads `game.armor`'s `Health`, which it imports.
const WEARER: [(&str, &str); 2] = [
    (
        "scripts/wearer/wearer.luna",
        "[module game.wearer]\nversion = \"0.1.0\"\n\n[requires game.armor version=\"*\"]\n",
    ),
    (
        "scripts/wearer/wearer.js",
        "import { system } from \"luna\";\n\
         import { Health } from \"game.armor\";\n\n\
         export function load() {\n  system({\n    name: \"game.wearer.tally\",\n    \
         query: { read: [Health] },\n    run(chunk) {\n      \
         const health = chunk.read(Health);\n      let total = 0;\n      \
         for (let i = 0; i < chunk.len; i++) total += health.current(i);\n    \
         },\n  });\n}\n",
    ),
];

/// The armor project with `game.wearer`, both in `form` in every build.
fn wearer_project(form: &str) -> String {
    format!(
        "[project]\nname = \"Wearer\"\nmodules = [luna.script]\n\n\
         [module game.armor]\npath = \"modules/armor/armor.luna\"\nform = {form}\n\n\
         [when debug]\nform = {form}\n\n\
         [module game.wearer]\npath = \"scripts/wearer/wearer.luna\"\nform = {form}\n\n\
         [when debug]\nform = {form}\n"
    )
}

#[test]
fn one_build_of_a_clean_project_compiles_a_module_that_imports_a_module_crate() {
    let path = armor_project("wearer", &wearer_project("compiled"), &WEARER);
    let root = path.parent().unwrap();
    // The module crate is built and loaded first, so its contract types the module after it.
    let (ok, out) = build(&path);
    assert!(ok, "{out}");
    assert!(out.contains("game.wearer: 1 compiled"), "{out}");
    let mut app = Project::open(&path).unwrap().app(&[]).unwrap();
    for module in ["game.armor", "game.wearer"] {
        let entry = listed(&mut app, module);
        assert_eq!(entry["form"], "compiled", "{entry}");
    }
    let pack =
        |app: &mut luna::App| app.invoke("asset.pack", serde_json::json!({ "package": "linux" }));
    let out = pack(&mut app).unwrap();
    assert_eq!(out["libraries"].as_array().unwrap().len(), 2, "{out}");

    // An edit after the build: the library is stale, and no pack ships it.
    let js = root.join("scripts/wearer/wearer.js");
    let text = std::fs::read_to_string(&js).unwrap() + "// healed every frame\n";
    std::fs::write(&js, text).unwrap();
    let err = pack(&mut app).unwrap_err().to_string();
    assert!(
        err.contains("`game.wearer`") && err.contains("luna-module build"),
        "{err}"
    );

    // Interpreted, a mixed module can ship its Rust part after a script edit.
    std::fs::write(&path, wearer_project("interpreted")).unwrap();
    let js = root.join("modules/armor/armor.js");
    let text = std::fs::read_to_string(&js).unwrap() + "// updated armor\n";
    std::fs::write(&js, text).unwrap();
    let mut app = Project::open(&path).unwrap().app(&[]).unwrap();
    let entry = listed(&mut app, "game.armor");
    assert_eq!(entry["form"], "interpreted", "{entry}");
    let why = entry["library_error"].as_str().unwrap_or_default();
    assert!(why.contains("the library is stale"), "{entry}");
    let out = pack(&mut app).unwrap();
    let shipped = out["libraries"].as_array().unwrap();
    let armor = luna::luna_scene::library_file("game.armor");
    assert!(
        shipped.len() == 1 && shipped[0].as_str().unwrap().ends_with(&armor),
        "{out}"
    );
}

#[test]
fn a_pack_refuses_a_mixed_module_library_with_an_old_description() {
    use luna::luna_scene::{AssetsModule, SceneModule};

    let project = "[project]\nname = \"Armor\"\nmodules = [luna.script]\n\n\
                   [module game.armor]\npath = \"modules/armor/armor.luna\"\nform = interpreted\n";
    let path = armor_project("pack-old-description", project, &[]);
    let root = path.parent().unwrap();
    // Build a real mixed library with the previous compiler's description field.
    std::fs::write(
        root.join("modules/armor/build.rs"),
        r#"
fn main() {
    luna_js2rs::build("armor.luna").unwrap();
    let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap()).join("luna_compiled.rs");
    let rust = std::fs::read_to_string(&out).unwrap();
    let legacy = rust.replace("\"luna_js2rs\"", "\"luna_tsc\"");
    assert_ne!(legacy, rust);
    std::fs::write(out, legacy).unwrap();
}
"#,
    )
    .unwrap();
    let (ok, out) = build(&path);
    assert!(ok, "{out}");

    let mut app = luna::App::new();
    app.add_module(SceneModule).unwrap();
    let assets = AssetsModule::new(root.to_str().unwrap()).with_project(project.to_owned());
    app.add_module(assets).unwrap();
    let err = app
        .invoke("asset.pack", serde_json::json!({ "package": "linux" }))
        .unwrap_err()
        .to_string();
    assert!(
        err.contains("`game.armor`")
            && err.contains("luna-js2rs")
            && err.contains("luna-module build"),
        "{err}"
    );
}

#[test]
fn luna_module_build_refuses_to_type_a_module_against_one_that_did_not_load() {
    let broken = "[module t.broken]\nversion = \"0.1.0\"\n";
    let user = "[module t.user]\nversion = \"0.1.0\"\n\n[requires t.broken version=\"*\"]\n";
    let path = project(
        "refused",
        &[
            (
                "project.luna",
                "[project]\nname = \"Refused\"\nmodules = [luna.script]\n\n\
                 [module t.broken]\npath = \"scripts/broken/broken.luna\"\n\n\
                 [module t.user]\npath = \"scripts/user/user.luna\"\nform = compiled\n\n\
                 [when debug]\nform = compiled\n",
            ),
            ("scripts/broken/broken.luna", broken),
            ("scripts/broken/broken.js", "syntax error ("),
            ("scripts/user/user.luna", user),
            (
                "scripts/user/user.js",
                "import { Thing } from \"t.broken\";\nexport function load() {}\n",
            ),
            // A contract file an earlier load left, which no longer says what `t.broken` is.
            (
                ".luna-cache/contracts/t.broken.json",
                "{\"contract\":\"t.broken\",\"components\":[],\"channels\":[],\"apis\":[]}",
            ),
        ],
    );
    let (ok, out) = build(&path);
    assert!(!ok, "{out}");
    assert!(
        out.contains("`t.user`") && out.contains("`t.broken`") && out.contains("did not load"),
        "{out}"
    );
}

/// The project with the Rust module crate `counter` (the hot-counter example, its crate on its
/// own) at `modules/counter/`.
fn counter_crate_project(test: &str) -> PathBuf {
    let (profile, _) = profile();
    let package = format!(
        "[package linux]\nplatform = linux\nprofile = {profile}\noutput = \"out/game.lpk\"\n"
    );
    let path = project(
        test,
        &[
            (
                "project.luna",
                "[project]\nname = \"Native\"\n\n\
                 [module counter]\npath = \"modules/counter/counter.luna\"\n",
            ),
            ("packages/linux.luna", &package),
        ],
    );
    write_counter_crate(&path.parent().unwrap().join("modules/counter"));
    path
}

fn write_counter_crate(counter: &Path) {
    for dir in ["src", "docs", "api"] {
        copy_dir(&format!("examples/hot-counter/{dir}"), &counter.join(dir));
    }
    for file in ["counter.luna", "build.rs"] {
        let from = workspace().join("examples/hot-counter").join(file);
        std::fs::copy(from, counter.join(file)).unwrap();
    }
    let crates = workspace().join("crates");
    let cargo = format!(
        "[package]\nname = \"luna-example-hot-counter\"\nversion = \"0.1.0\"\n\
         edition = \"2024\"\n\n[lib]\ncrate-type = [\"cdylib\", \"rlib\"]\n\n\
         [features]\nv2 = []\nwide = []\nundeclared = []\nstep_api = []\nold_abi = []\n\
         linked = []\n\n[dependencies]\nluna-abi = {{ path = \"{c}/luna-abi\" }}\n\n\
         [build-dependencies]\nluna-abi = {{ path = \"{c}/luna-abi\" }}\n\n[workspace]\n",
        c = crates.display()
    );
    std::fs::write(counter.join("Cargo.toml"), cargo).unwrap();
}

#[cfg(target_os = "linux")]
#[test]
fn a_rust_module_crate_in_a_section_is_built_loaded_and_shipped_from_its_library() {
    let path = counter_crate_project("rust-crate");
    let root = path.parent().unwrap();
    let (ok, out) = build(&path);
    assert!(ok, "{out}");
    let library = luna::luna_scene::library_dir(root, profile().0)
        .join(luna::luna_scene::library_file("counter"));
    assert!(library.is_file(), "{out}");
    let mut app = Project::open(&path).unwrap().app(&[]).unwrap();
    assert!(app.module("counter").is_some());
    let out = app
        .invoke("asset.pack", serde_json::json!({ "package": "linux" }))
        .unwrap();
    let shipped = root
        .join("out/modules")
        .join(luna::luna_scene::library_file("counter"));
    assert_eq!(
        out["libraries"],
        serde_json::json!([shipped.to_string_lossy()])
    );
    let packaged = Project::open(root.join("out/game.lpk")).unwrap();
    let app = packaged.app(&[]).unwrap();
    assert!(app.module("counter").is_some());
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
fn a_rust_module_crate_built_for_a_cpu_level_this_cpu_lacks_is_refused_before_it_loads() {
    let path = counter_crate_project("rust-crate-v3");
    let text = std::fs::read_to_string(&path).unwrap();
    let text = text.replacen("[project]\n", "[project]\ncpu = \"x86-64-v3\"\n", 1);
    std::fs::write(&path, text).unwrap();
    let (ok, out) = build(&path);
    assert!(ok, "{out}");
    let refused = luna::luna_app::cpu::with_level("baseline", || {
        Project::open(&path).unwrap().app(&[]).err()
    });
    let why = refused.expect("the library is refused");
    assert!(
        why.contains("`counter`") && why.contains("x86-64-v3"),
        "{why}"
    );
}

/// The Rust part of a test module crate that registers nothing.
const NOOP_RUST: &str = "//! A module crate that registers nothing in Rust.

/// The module's Rust part.
pub struct Library;

impl luna_abi::HotModule for Library {
    fn load(_: luna_abi::Host) -> Result<(), i32> {
        Ok(())
    }

    fn run_chunk(_: u32, _: luna_abi::Chunk<'_>) -> Result<(), i32> {
        Err(luna_abi::status::NOT_FOUND)
    }

    fn invoke(_: u32, _: luna_abi::Host, _: &str) -> Result<(), i32> {
        Err(luna_abi::status::NOT_FOUND)
    }
}
";

fn crate_imports_project(test: &str) -> PathBuf {
    let project = "[project]\nname = \"Crates\"\nmodules = [luna.script]\n\n\
                   [module game.plate]\npath = \"modules/plate/plate.luna\"\nform = compiled\n\n\
                   [when debug]\nform = compiled\n\n\
                   [module game.armor]\npath = \"modules/armor/armor.luna\"\nform = compiled\n\n\
                   [when debug]\nform = compiled\n";
    let path = armor_project(test, project, &[]);
    let root = path.parent().unwrap();
    // `game.armor` imports an engine module, and `game.plate`, listed first, imports it.
    let js = root.join("modules/armor/armor.js");
    let text = std::fs::read_to_string(&js).unwrap().replacen(
        "import {",
        "import { FixedTime } from \"luna.core\";\nvoid FixedTime;\nimport {",
        1,
    );
    std::fs::write(&js, text).unwrap();
    let manifest = root.join("modules/armor/armor.luna");
    let text =
        std::fs::read_to_string(&manifest).unwrap() + "\n[requires luna.core version=\"*\"]\n";
    std::fs::write(&manifest, text).unwrap();
    let plate = root.join("modules/plate");
    std::fs::create_dir_all(plate.join("src")).unwrap();
    let cargo = std::fs::read_to_string(root.join("modules/armor/Cargo.toml"))
        .unwrap()
        .replace("luna-example-armor", "luna-example-plate");
    let [manifest, script] = WEARER;
    let files = [
        ("Cargo.toml", cargo.as_str()),
        (
            "build.rs",
            "fn main() {\n    luna_js2rs::build(\"plate.luna\").unwrap();\n}\n",
        ),
        (
            "src/lib.rs",
            &format!(
                "{NOOP_RUST}\nluna_abi::luna_module!(Library, manifest = \"plate.luna\", script = \"plate.js\");\n"
            ),
        ),
        (
            "plate.luna",
            &manifest.1.replace("game.wearer", "game.plate"),
        ),
        ("plate.js", &script.1.replace("game.wearer", "game.plate")),
    ];
    for (file, text) in files {
        std::fs::write(plate.join(file), text).unwrap();
    }
    path
}

#[test]
fn one_build_of_a_clean_project_builds_module_crates_that_import_named_modules() {
    let path = crate_imports_project("crate-imports");
    let (ok, out) = build(&path);
    assert!(ok, "{out}");
    let mut app = Project::open(&path).unwrap().app(&[]).unwrap();
    for module in ["game.armor", "game.plate"] {
        let entry = listed(&mut app, module);
        assert_eq!(entry["form"], "compiled", "{entry}");
    }
}

#[test]
fn a_clean_linked_build_prepares_the_contracts_of_mixed_crates() {
    let path = crate_imports_project("linked-crate-imports");
    let root = path.parent().unwrap();
    let project = std::fs::read_to_string(&path).unwrap()
        + "\n[module counter]\npath = \"modules/counter/counter.luna\"\n\n\
           [module game.foundation]\npath = \"modules/foundation/foundation.luna\"\n";
    std::fs::write(&path, project).unwrap();
    let armor = root.join("modules/armor");
    let script = armor.join("armor.js");
    let source = "import { Counter } from \"counter\";\nvoid Counter;\n".to_string()
        + &std::fs::read_to_string(&script).unwrap();
    std::fs::write(script, source).unwrap();
    let manifest = armor.join("armor.luna");
    let source =
        std::fs::read_to_string(&manifest).unwrap() + "\n[requires counter version=\"*\"]\n";
    std::fs::write(manifest, source).unwrap();

    let counter = root.join("modules/counter");
    write_counter_crate(&counter);
    let manifest = counter.join("counter.luna");
    let source = std::fs::read_to_string(&manifest).unwrap()
        + "\n[when native]\nrequires = [{name = game.foundation, version = \"*\"}]\n";
    std::fs::write(manifest, source).unwrap();
    let foundation = root.join("modules/foundation");
    std::fs::create_dir_all(foundation.join("src")).unwrap();
    let cargo = std::fs::read_to_string(armor.join("Cargo.toml"))
        .unwrap()
        .replace("luna-example-armor", "luna-example-foundation");
    std::fs::write(foundation.join("Cargo.toml"), cargo).unwrap();
    std::fs::write(
        foundation.join("foundation.luna"),
        "[module game.foundation]\nversion = \"0.1.0\"\n",
    )
    .unwrap();
    std::fs::write(
        foundation.join("src/lib.rs"),
        format!("{NOOP_RUST}\nluna_abi::luna_module!(Library, manifest = \"foundation.luna\");\n"),
    )
    .unwrap();

    let (profile, flags) = profile();
    let mut args = vec!["build", "--linked", "game.plate"];
    args.extend(flags);
    let (ok, out) = luna_module(&path, &args, &[]);
    assert!(ok, "{out}");

    let game = root.join("game");
    std::fs::create_dir_all(game.join("src")).unwrap();
    std::fs::write(
        game.join("Cargo.toml"),
        "[package]\nname = \"linked-crate-game\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n\
         [dependencies]\nluna-project-modules = { path = \"../linked-modules\" }\n[workspace]\n",
    )
    .unwrap();
    std::fs::write(
        game.join("src/main.rs"),
        "fn main() { assert_eq!(luna_project_modules::linked().len(), 4); }\n",
    )
    .unwrap();
    let out = std::process::Command::new(std::env::var_os("CARGO").unwrap_or("cargo".into()))
        .args(["run", "--manifest-path"])
        .arg(game.join("Cargo.toml"))
        .arg("--target-dir")
        .arg(root.join(".luna-cache/modules/target"))
        .args(flags)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );

    let libs = luna::luna_scene::library_dir(root, profile);
    for name in ["game.armor", "counter", "game.foundation"] {
        assert!(libs.join(luna::luna_scene::library_file(name)).is_file());
    }
    assert!(
        !libs
            .join(luna::luna_scene::library_file("game.plate"))
            .exists()
    );
}
