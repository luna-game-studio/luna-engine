//! The project file: the modules a game runs, its module directories and its first scene.

use std::path::{Path, PathBuf};

use luna::luna_ecs::Symbol;
use luna::luna_scene::{KINDS_BLOB, Name};
use luna::{App, ModuleError, Project};

/// A fresh project directory named after `test` holding `files`; returns its `project.luna`.
fn project(test: &str, files: &[(&str, &str)]) -> PathBuf {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("project-{test}"));
    let _ = std::fs::remove_dir_all(&root);
    for (path, text) in files {
        let file = root.join(path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, text).unwrap();
    }
    root.join("project.luna")
}

/// Builds the example counter hot module and returns the library.
fn counter_library() -> PathBuf {
    let workspace = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let target = workspace.join("target/hot-modules/default");
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    let status = std::process::Command::new(cargo)
        .current_dir(&workspace)
        .args([
            "build",
            "-q",
            "-p",
            "luna-example-hot-counter",
            "--target-dir",
        ])
        .arg(&target)
        .status()
        .expect("cargo runs");
    assert!(status.success(), "building the counter module failed");
    let (prefix, suffix) = (std::env::consts::DLL_PREFIX, std::env::consts::DLL_SUFFIX);
    target.join(format!("debug/{prefix}luna_example_hot_counter{suffix}"))
}

/// The counter module's manifest without its docs.
const COUNTER: &str = "[module counter]\nversion = \"0.1.0\"\nabi = \"2.4\"\n\
                       provides.apis = [{name = counter.v1, minor = 0}]\n";

/// How many entities are named `name`.
fn named(app: &mut App, name: &str) -> usize {
    let mut names = vec![];
    let w = &mut app.registry;
    w.query::<&Name>().for_each(w, |n| names.push(n.name));
    let w = &app.registry;
    names
        .into_iter()
        .filter(|&s| w.symbol_name(Symbol(s)) == Some(name))
        .count()
}

#[test]
fn a_project_adds_its_modules_and_loads_its_main_scene() {
    let path = project(
        "main",
        &[
            (
                "project.luna",
                "[project]\nname = \"Main\"\nversion = \"0.1.0\"\n\
                 main_scene = @scenes/main.scene.toml#4nqfxpn5nv\n\
                 // listed before the modules it needs, which load first all the same\n\
                 modules = [luna.platform, luna.logic, luna.scene, luna.assets]\n",
            ),
            (
                "scenes/main.scene.toml",
                "[scene]\nid = \"4nqfxpn5nv\"\n\n[[entity]]\nname = \"marker\"\nTransform = {}\n",
            ),
        ],
    );
    let project = Project::open(&path).unwrap();
    assert_eq!(project.name, "Main");
    let mut app = project.app(&[]).unwrap();
    for m in ["luna.scene", "luna.assets", "luna.platform", "luna.logic"] {
        assert!(app.module(m).is_some(), "{m} is added");
    }
    assert_eq!(named(&mut app, "marker"), 1, "the main scene is loaded");
    // `luna.platform` registers its data kind although the project lists it first.
    let kinds = luna::luna_app::state_blob(&app.registry, "luna.assets", KINDS_BLOB).unwrap();
    let kinds = String::from_utf8_lossy(kinds);
    assert!(kinds.lines().any(|l| l.starts_with("input ")), "{kinds}");
}

#[test]
fn enabling_luna_ui_adds_luna_i18n() {
    let text = "[project]\nname = \"Ui\"\nmodules = [luna.ui]\n";
    let project = Project::from_text(text, &luna::luna_app::builtin_tags()).unwrap();
    let app = project.app(&[]).unwrap();
    assert!(app.module("luna.i18n").is_some());
    assert!(app.module("luna.ui").is_some());
}

#[test]
fn an_unknown_module_name_in_a_project_is_an_error_listing_the_linked_ones() {
    let text = "[project]\nname = \"Unknown\"\nmodules = [luna.scene, luna.nope]\n";
    let project = Project::from_text(text, &luna::luna_app::builtin_tags()).unwrap();
    let game = |app: &mut App| -> Result<(), ModuleError> {
        app.add_module(luna::luna_logic::LogicModule)
    };
    let err = project.app(&[("game", &game)]).err().unwrap();
    assert!(err.contains("`luna.nope`"), "{err}");
    for linked in [
        "game",
        "luna.scene",
        "luna.physics",
        "luna.renderer",
        "luna.script",
    ] {
        assert!(err.contains(linked), "{err}");
    }
}

#[test]
fn module_dirs_load_native_and_script_module_manifests() {
    let script_manifest = "[module test.script]\nversion = \"0.1.0\"\n\n\
                           [when tested]\nversion = \"0.2.0\"\n";
    let path = project(
        "module-dirs",
        &[
            (
                "project.luna",
                "[project]\nname = \"Dirs\"\ntags = [tested]\nmodules = [luna.script]\n\n\
                 [when tested]\nmodule_dirs = [\"modules\"]\n",
            ),
            ("modules/script/script.luna", script_manifest),
            ("modules/script/script.ts", "export function load() {}\n"),
            ("modules/script/docs/notes.luna", "[docs]\n"),
            ("modules/native/counter.luna", COUNTER),
        ],
    );
    let native = path.parent().unwrap().join(format!(
        "modules/native/counter.{}",
        std::env::consts::DLL_EXTENSION
    ));
    std::fs::copy(counter_library(), native).unwrap();

    let app = Project::open(&path).unwrap().app(&[]).unwrap();
    assert_eq!(app.module("test.script").unwrap().manifest.version, "0.2.0");
    assert!(app.module("counter").is_some());
}
