//! A game of several modules, in JavaScript, TypeScript and Rust, one of them from outside:
//! the layout `luna-module new` scaffolds, the author's `tsc -b` over it, and the rules that
//! hold between the modules.

use std::path::{Path, PathBuf};
use std::process::Command;

use luna::Project;

/// The repository's root.
fn workspace() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}

/// A fresh directory of this test's own.
fn fresh(test: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("game-layout")
        .join(test);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Copies directory `from` to `to`.
fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for item in std::fs::read_dir(from).unwrap().flatten() {
        let path = item.path();
        match path.is_dir() {
            true => copy_dir(&path, &to.join(item.file_name())),
            false => drop(std::fs::copy(&path, to.join(item.file_name())).unwrap()),
        }
    }
}

/// The sample game copied for test `test`, its Rust module's crate pointed at luna's: the
/// project file.
fn sample_game(test: &str) -> PathBuf {
    let root = fresh(test);
    copy_dir(&workspace().join("crates/luna/tests/sample-game"), &root);
    let cargo = root.join("modules/regen/Cargo.toml");
    let text = std::fs::read_to_string(&cargo).unwrap();
    let abi = workspace().join("crates/luna-abi");
    let text = text.replace("../../../../../luna-abi", &abi.display().to_string());
    std::fs::write(cargo, text).unwrap();
    root.join("project.luna")
}

/// Runs `luna-module` with `args` on the project at `path`: whether it succeeded, and what
/// it printed.
fn luna_module(path: &Path, args: &[&str]) -> (bool, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_luna-module"))
        .arg("--project")
        .arg(path)
        .args(args)
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    (
        out.status.success(),
        text + &String::from_utf8_lossy(&out.stderr),
    )
}

/// Runs the pinned `tsc` with `args` in `dir`: whether it succeeded, and what it printed.
fn tsc(dir: &Path, args: &[&str]) -> (bool, String) {
    let tsc = luna_js2rs::testing::tsc().unwrap_or_else(|e| panic!("{e}"));
    let out = Command::new(tsc)
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    (
        out.status.success(),
        text + &String::from_utf8_lossy(&out.stderr),
    )
}

#[cfg(target_os = "linux")]
#[test]
fn the_sample_game_s_typescript_builds_with_tsc_b_and_its_modules_load() {
    let path = sample_game("sample");
    let root = path.parent().unwrap();
    // The Rust module's library and the declarations of what loads; the TypeScript modules
    // have no JavaScript yet.
    let (ok, out) = luna_module(&path, &["build"]);
    assert!(ok, "{out}");
    for file in ["luna.d.ts", "game.combat.d.ts", "game.regen.d.ts"] {
        assert!(
            root.join(".luna-cache/types").join(file).is_file(),
            "{file}: {out}"
        );
    }
    let (ok, out) = tsc(root, &["-b"]);
    assert!(ok, "{out}");
    for js in ["modules/turret/js/turret.js", "addons/tween/js/tween.js"] {
        assert!(root.join(js).is_file(), "{js}");
    }
    let app = Project::open(&path).unwrap().app(&[]).unwrap();
    for module in ["game.combat", "game.regen", "game.turret", "ext.tween"] {
        assert_eq!(
            app.module_state(module),
            Some(luna_app::ModuleState::Enabled),
            "{module}"
        );
    }
}

#[test]
fn the_generated_tsconfig_carries_types_only() {
    let mut app = luna::App::new();
    app.add_module(luna::luna_scene::SceneModule).unwrap();
    app.add_module(luna_script::ScriptHost).unwrap();
    let files = luna_script::declarations(&mut app);
    let (_, text) = files.iter().find(|(f, _)| f == "tsconfig.json").unwrap();
    let tsconfig: serde_json::Value = serde_json::from_str(text).unwrap();
    let options = tsconfig["compilerOptions"].as_object().unwrap();
    // A project that extends it emits: neither of these may be set there.
    for emits in ["noEmit", "allowImportingTsExtensions"] {
        assert!(!options.contains_key(emits), "{tsconfig}");
    }
    assert_eq!(options["noLib"], true, "{tsconfig}");
    assert_eq!(tsconfig["files"], serde_json::json!(["lib.luna.d.ts"]));
    assert_eq!(
        options["paths"]["luna.scene"],
        serde_json::json!(["./luna.scene.d.ts"])
    );
}

/// A fresh game for test `test` with `project` as its project file, which holds the engine's
/// scene and script modules: the project file.
fn game(test: &str, project: &str) -> PathBuf {
    let root = fresh(test);
    let text =
        format!("[project]\nname = \"Game\"\nmodules = [luna.scene, luna.script]\n{project}");
    std::fs::write(root.join("project.luna"), text).unwrap();
    root.join("project.luna")
}

/// The text of file `path` below `root`.
fn read(root: &Path, path: &str) -> String {
    std::fs::read_to_string(root.join(path)).unwrap_or_else(|e| panic!("{path}: {e}"))
}

/// Whether module `name` is enabled once the project at `path` loads.
fn enabled(path: &Path, name: &str) -> bool {
    let app = Project::open(path).unwrap().app(&[]).unwrap();
    app.module_state(name) == Some(luna_app::ModuleState::Enabled)
}

#[test]
fn the_scaffold_writes_a_typescript_module_as_a_project_of_its_own_in_the_solution() {
    let path = game("new-ts", "");
    let root = path.parent().unwrap();
    let (ok, out) = luna_module(&path, &["new", "ts", "game.shop"]);
    assert!(ok, "{out}");
    let manifest = read(root, "modules/shop/shop.luna");
    assert!(manifest.contains("[module game.shop]"), "{manifest}");
    assert!(manifest.contains("script = \"js/shop.js\""), "{manifest}");
    for file in ["ts/shop.ts", "ts/shop.test.ts", "docs/component/Shop.md"] {
        assert!(root.join("modules/shop").join(file).is_file(), "{file}");
    }
    assert_eq!(read(root, "modules/shop/.gitignore"), "js/\n");
    let module: serde_json::Value =
        serde_json::from_str(&read(root, "modules/shop/tsconfig.json")).unwrap();
    assert_eq!(module["extends"], "../../tsconfig.base.json");
    let solution: serde_json::Value = serde_json::from_str(&read(root, "tsconfig.json")).unwrap();
    assert_eq!(solution["files"], serde_json::json!([]));
    assert_eq!(
        solution["references"],
        serde_json::json!([{ "path": "modules/shop" }])
    );
    assert!(root.join("tsconfig.base.json").is_file());
    assert!(
        read(root, "project.luna")
            .contains("[module game.shop]\npath = \"modules/shop/shop.luna\"")
    );
    // What it wrote builds and loads as it is.
    let (ok, out) = luna_module(&path, &["build"]);
    assert!(ok, "{out}");
    let (ok, out) = tsc(root, &["-b"]);
    assert!(ok, "{out}");
    assert!(enabled(&path, "game.shop"));
}

#[test]
fn the_scaffold_writes_a_javascript_module_with_a_jsconfig_for_completion_only() {
    let path = game("new-js", "");
    let root = path.parent().unwrap();
    let (ok, out) = luna_module(&path, &["new", "js", "game.shop"]);
    assert!(ok, "{out}");
    let manifest = read(root, "modules/shop/shop.luna");
    assert!(!manifest.contains("script ="), "{manifest}");
    for file in ["shop.js", "shop.test.js", "docs/component/Shop.md"] {
        assert!(root.join("modules/shop").join(file).is_file(), "{file}");
    }
    let jsconfig: serde_json::Value =
        serde_json::from_str(&read(root, "modules/shop/jsconfig.json")).unwrap();
    assert_eq!(jsconfig["extends"], "../../.luna-cache/types/tsconfig.json");
    assert_eq!(jsconfig["compilerOptions"]["checkJs"], false);
    // A JavaScript module is no TypeScript project: the game gets no solution for it.
    for file in [
        "tsconfig.json",
        "tsconfig.base.json",
        "modules/shop/tsconfig.json",
    ] {
        assert!(!root.join(file).exists(), "{file}");
    }
    assert!(enabled(&path, "game.shop"));
}

#[test]
fn the_scaffold_puts_an_imported_module_under_addons_and_lists_it_like_any_other() {
    let path = game("new-addon", "");
    let root = path.parent().unwrap();
    let (ok, out) = luna_module(&path, &["new", "ts", "ext.tween", "--addon"]);
    assert!(ok, "{out}");
    assert!(root.join("addons/tween/tween.luna").is_file());
    assert!(!root.join("modules").exists());
    let project = read(root, "project.luna");
    assert!(
        project.contains("[module ext.tween]\npath = \"addons/tween/tween.luna\""),
        "{project}"
    );
    let solution: serde_json::Value = serde_json::from_str(&read(root, "tsconfig.json")).unwrap();
    assert_eq!(
        solution["references"],
        serde_json::json!([{ "path": "addons/tween" }])
    );
}

#[test]
fn the_scaffold_leaves_files_that_exist_as_they_are() {
    let path = game(
        "new-again",
        "\n[module game.shop]\npath = \"modules/shop/shop.luna\"\n",
    );
    let root = path.parent().unwrap();
    std::fs::create_dir_all(root.join("modules/shop/ts")).unwrap();
    std::fs::write(root.join("modules/shop/ts/shop.ts"), "// mine\n").unwrap();
    let solution = "{\n  \"files\": [],\n  \"references\": [{ \"path\": \"modules/other\" }]\n}\n";
    std::fs::write(root.join("tsconfig.json"), solution).unwrap();
    std::fs::write(root.join("tsconfig.base.json"), "{}\n").unwrap();
    let (ok, out) = luna_module(&path, &["new", "ts", "game.shop"]);
    assert!(ok, "{out}");
    assert_eq!(read(root, "modules/shop/ts/shop.ts"), "// mine\n");
    assert_eq!(read(root, "tsconfig.base.json"), "{}\n");
    let project = read(root, "project.luna");
    assert_eq!(
        project.matches("[module game.shop]").count(),
        1,
        "{project}"
    );
    // The solution keeps what it had and gains the module's reference once.
    let (ok, out) = luna_module(&path, &["new", "ts", "game.shop"]);
    assert!(ok, "{out}");
    let solution: serde_json::Value = serde_json::from_str(&read(root, "tsconfig.json")).unwrap();
    assert_eq!(
        solution["references"],
        serde_json::json!([{ "path": "modules/other" }, { "path": "modules/shop" }])
    );
    assert!(root.join("modules/shop/ts/shop.test.ts").is_file());
}

/// Writes the JavaScript module `name` (`<owner>.<area>`) to `<dir>/<area>/` below the project
/// at `path`: its manifest with `requires`, and an entry with `top` above an empty `load`
/// that registers the component `<name>::Part`.
fn js_module(path: &Path, dir: &str, name: &str, requires: &[&str], top: &str) {
    let area = name.rsplit_once('.').unwrap().1;
    let at = path.parent().unwrap().join(dir).join(area);
    std::fs::create_dir_all(&at).unwrap();
    let mut manifest =
        format!("[module {name}]\nversion = \"0.1.0\"\ncontract.components = [{name}::Part]\n");
    for r in requires {
        manifest += &format!("\n[requires {r} version=\"^0.1\"]\n");
    }
    std::fs::write(at.join(format!("{area}.luna")), manifest).unwrap();
    let entry = format!(
        "import {{ component, f32 }} from \"luna\";\n{top}\n\
         export const Part = component(\"{name}::Part\", {{ value: f32 }});\n\
         export function load() {{}}\n"
    );
    std::fs::write(at.join(format!("{area}.js")), entry).unwrap();
}

/// A project section for module `name` in `<dir>/<area>/`.
fn section(dir: &str, name: &str) -> String {
    let area = name.rsplit_once('.').unwrap().1;
    format!("\n[module {name}]\npath = \"{dir}/{area}/{area}.luna\"\n")
}

#[test]
fn a_module_under_addons_loads_after_the_modules_it_requires() {
    // Listed first, and requiring the game's module listed after it.
    let project = section("addons", "ext.tween") + &section("modules", "game.combat");
    let path = game("addon-order", &project);
    js_module(
        &path,
        "addons",
        "ext.tween",
        &["game.combat"],
        "import { Part as Combat } from \"game.combat\";",
    );
    js_module(&path, "modules", "game.combat", &[], "");
    let app = Project::open(&path).unwrap().app(&[]).unwrap();
    for name in ["ext.tween", "game.combat"] {
        assert_eq!(
            app.module_state(name),
            Some(luna_app::ModuleState::Enabled),
            "{name}"
        );
    }
}

#[test]
fn a_cycle_through_a_module_under_addons_is_an_error_naming_the_cycle() {
    let project = section("addons", "ext.tween") + &section("modules", "game.combat");
    let path = game("addon-cycle", &project);
    js_module(&path, "addons", "ext.tween", &["game.combat"], "");
    js_module(&path, "modules", "game.combat", &["ext.tween"], "");
    let Err(why) = Project::open(&path).unwrap().app(&[]) else {
        panic!("a cycle loaded");
    };
    assert!(
        why.contains("ext.tween") && why.contains("game.combat"),
        "{why}"
    );
    assert!(why.contains("cycle"), "{why}");
}

#[test]
fn a_script_importing_a_module_it_does_not_require_fails_at_load_naming_the_fix() {
    let project = section("modules", "game.combat") + &section("addons", "ext.tween");
    let path = game("addon-undeclared", &project);
    js_module(&path, "modules", "game.combat", &[], "");
    js_module(
        &path,
        "addons",
        "ext.tween",
        &[],
        "import { Part as Combat } from \"game.combat\";",
    );
    let Err(why) = Project::open(&path).unwrap().app(&[]) else {
        panic!("an undeclared import loaded");
    };
    assert!(why.contains("game.combat"), "{why}");
    assert!(why.contains("[requires game.combat"), "{why}");
}

#[test]
fn the_scaffold_refuses_a_directory_another_module_has_and_writes_nothing() {
    let path = game("new-clash", "");
    let root = path.parent().unwrap();
    let (ok, out) = luna_module(&path, &["new", "js", "game.combat"]);
    assert!(ok, "{out}");
    let project = read(root, "project.luna");
    let (ok, out) = luna_module(&path, &["new", "js", "ext.combat"]);
    assert!(!ok, "{out}");
    assert!(
        out.contains("game.combat") && out.contains("modules/combat"),
        "{out}"
    );
    assert_eq!(read(root, "project.luna"), project);
    // Under addons/, its own directory, it is a module of its own.
    let (ok, out) = luna_module(&path, &["new", "js", "ext.combat", "--addon"]);
    assert!(ok, "{out}");
}

#[test]
fn the_scaffold_refuses_a_directory_holding_any_module_s_manifest() {
    let path = game("new-hand-written", "");
    let root = path.parent().unwrap();
    std::fs::create_dir_all(root.join("modules/player")).unwrap();
    let hero = "[module game.hero]\nversion = \"0.1.0\"\n";
    std::fs::write(root.join("modules/player/hero.luna"), hero).unwrap();
    let project = read(root, "project.luna");
    let (ok, out) = luna_module(&path, &["new", "js", "game.player"]);
    assert!(!ok, "{out}");
    assert!(
        out.contains("game.hero") && out.contains("modules/player"),
        "{out}"
    );
    assert_eq!(read(root, "project.luna"), project);
    let files: Vec<_> = std::fs::read_dir(root.join("modules/player"))
        .unwrap()
        .collect();
    assert_eq!(files.len(), 1);
}

#[test]
fn the_scaffold_refuses_a_name_that_makes_no_identifier() {
    let path = game("new-name", "");
    let root = path.parent().unwrap();
    for name in ["game.1x", "game.x-y", "1game.x", "game"] {
        let (ok, out) = luna_module(&path, &["new", "ts", name]);
        assert!(!ok, "{name}: {out}");
        assert!(out.contains(name), "{out}");
    }
    assert!(!root.join("modules").exists());
    assert!(!root.join("tsconfig.json").exists());
}

#[test]
fn a_deep_web_of_requirements_that_does_not_load_fails_at_once_naming_no_cycle() {
    // 24 layers of two modules, each requiring both of the layer below; the last layer
    // requires a module the game does not have.
    let name = |layer: usize, k: usize| format!("game.l{layer}m{k}");
    let mut project = String::new();
    for layer in 0..24 {
        for k in 0..2 {
            project += &section("modules", &name(layer, k));
        }
    }
    let path = game("deep-web", &project);
    for layer in 0..24 {
        let below: Vec<String> = match layer {
            23 => vec!["game.missing".into()],
            _ => (0..2).map(|k| name(layer + 1, k)).collect(),
        };
        let below: Vec<&str> = below.iter().map(String::as_str).collect();
        for k in 0..2 {
            js_module(&path, "modules", &name(layer, k), &below, "");
        }
    }
    let started = std::time::Instant::now();
    let Err(why) = Project::open(&path).unwrap().app(&[]) else {
        panic!("a module without its requirement loaded");
    };
    let took = started.elapsed();
    assert!(!why.contains("cycle"), "{why}");
    // Measured: 15 s while the search for a cycle walked every path, doubling per layer.
    assert!(took < std::time::Duration::from_secs(2), "{took:?}");
}

#[test]
fn the_scaffold_adds_its_reference_to_the_solution_keeping_the_rest_of_its_text() {
    let path = game("solution-text", "");
    let root = path.parent().unwrap();
    let solution =
        "{\n  \"references\": [\n    { \"path\": \"modules/other\" }\n  ],\n  \"files\": []\n}\n";
    std::fs::write(root.join("tsconfig.json"), solution).unwrap();
    let (ok, out) = luna_module(&path, &["new", "ts", "game.shop"]);
    assert!(ok, "{out}");
    assert_eq!(
        read(root, "tsconfig.json"),
        "{\n  \"references\": [\n    { \"path\": \"modules/other\" },\n    \
         { \"path\": \"modules/shop\" }\n  ],\n  \"files\": []\n}\n"
    );
    // A solution without references gains them last.
    std::fs::write(root.join("tsconfig.json"), "{\n  \"files\": []\n}\n").unwrap();
    let (ok, out) = luna_module(&path, &["new", "ts", "game.shop"]);
    assert!(ok, "{out}");
    assert_eq!(
        read(root, "tsconfig.json"),
        "{\n  \"files\": [],\n  \"references\": [{ \"path\": \"modules/shop\" }]\n}\n"
    );
}

#[test]
fn the_scaffold_refuses_a_solution_whose_references_key_it_cannot_find_in_the_text() {
    let path = game("solution-escaped", "");
    let root = path.parent().unwrap();
    // `"references"` written with an escape: JSON reads the key, a search of the text would
    // not, and adding another would lose the first.
    let solution =
        "{\n  \"files\": [],\n  \"\\u0072eferences\": [{ \"path\": \"modules/other\" }]\n}\n";
    std::fs::write(root.join("tsconfig.json"), solution).unwrap();
    let (ok, out) = luna_module(&path, &["new", "ts", "game.shop"]);
    assert!(!ok, "{out}");
    assert!(out.contains("by hand"), "{out}");
    assert!(!root.join("modules").exists());
    assert_eq!(read(root, "tsconfig.json"), solution);
}

#[test]
fn the_scaffold_keeps_the_solution_s_crlf_line_endings() {
    let path = game("solution-crlf", "");
    let root = path.parent().unwrap();
    let solution = "{\r\n  \"files\": [],\r\n  \"references\": [\r\n    { \"path\": \"modules/other\" }\r\n  ]\r\n}\r\n";
    std::fs::write(root.join("tsconfig.json"), solution).unwrap();
    let (ok, out) = luna_module(&path, &["new", "ts", "game.shop"]);
    assert!(ok, "{out}");
    assert_eq!(
        read(root, "tsconfig.json"),
        "{\r\n  \"files\": [],\r\n  \"references\": [\r\n    { \"path\": \"modules/other\" },\r\n    \
         { \"path\": \"modules/shop\" }\r\n  ]\r\n}\r\n"
    );
    // A solution without references gains them on a line ended as its others are.
    std::fs::write(root.join("tsconfig.json"), "{\r\n  \"files\": []\r\n}\r\n").unwrap();
    let (ok, out) = luna_module(&path, &["new", "ts", "game.shop"]);
    assert!(ok, "{out}");
    assert_eq!(
        read(root, "tsconfig.json"),
        "{\r\n  \"files\": [],\r\n  \"references\": [{ \"path\": \"modules/shop\" }]\r\n}\r\n"
    );
}

#[test]
fn the_scaffold_refuses_a_solution_it_cannot_edit_and_writes_nothing() {
    let path = game("solution-comments", "");
    let root = path.parent().unwrap();
    let solution = "// The game's TypeScript.\n{ \"files\": [], \"references\": [] }\n";
    std::fs::write(root.join("tsconfig.json"), solution).unwrap();
    let project = read(root, "project.luna");
    let (ok, out) = luna_module(&path, &["new", "ts", "game.shop"]);
    assert!(!ok, "{out}");
    assert!(
        out.contains("tsconfig.json") && out.contains("by hand"),
        "{out}"
    );
    assert!(!root.join("modules").exists());
    assert!(!root.join("tsconfig.base.json").exists());
    assert_eq!(read(root, "project.luna"), project);
    assert_eq!(read(root, "tsconfig.json"), solution);
}
