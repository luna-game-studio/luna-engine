//! A project's own modules: its `[module."<name>"]` tables, the form each takes per build, how
//! the App loads them, and `luna-module`, which builds their libraries.

use std::path::{Path, PathBuf};

use luna::Project;
use luna::luna_scene::{Form, ModuleSection};

/// A fresh project directory named after `test` holding `files`; returns its `luna.project`.
fn project(test: &str, files: &[(&str, &str)]) -> PathBuf {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("modules-{test}"));
    let _ = std::fs::remove_dir_all(&root);
    for (path, text) in files {
        let file = root.join(path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, text).unwrap();
    }
    root.join("luna.project")
}

const SECTIONS: &str = "[project]\nname = \"Sections\"\nmodules = [\"luna.script\"]\n\n\
                        [module.\"game.combat\"]\npath = \"scripts/combat\"\n\
                        form = \"compiled\"\n\n\
                        [module.\"game.combat\".when.web]\nform = \"interpreted\"\n\n\
                        [module.\"game.armor\"]\npath = \"modules/armor\"\n\
                        form = \"compiled\"\n\n\
                        [module.\"game.armor\".when.debug]\nform = \"compiled\"\n\n\
                        [module.\"game.ui\"]\npath = \"ui\"\n\n\
                        [module.\"game.ui\".when.release]\nform = \"jit\"\n";

fn sections(tags: &[&str]) -> Vec<(String, String, Form)> {
    let project = Project::from_text(SECTIONS, tags).unwrap();
    let all = project.module_sections.iter();
    let all = all.map(|ModuleSection { name, path, form }| (name.clone(), path.clone(), *form));
    all.collect()
}

#[test]
fn module_tables_name_a_module_directory_and_its_form_per_build() {
    let section = |name: &str, path: &str, form| (name.to_string(), path.to_string(), form);
    let combat = |form| section("game.combat", "scripts/combat", form);
    let armor = |form| section("game.armor", "modules/armor", form);
    let ui = |form| section("game.ui", "ui", form);
    // A release build takes each table's `form`, `interpreted` when it names none, and the
    // `when` tables that match its tags.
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
    // A debug build defaults to interpreted unless a matching `when` table names a form.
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
fn a_module_added_by_a_when_table_defaults_to_interpreted_in_its_build() {
    let text = "[project]\nname = \"Cheats\"\n\n\
                [module.when.debug.\"game.cheats\"]\npath = \"cheats\"\n";
    let sections = |tags: &[&str]| {
        let project = Project::from_text(text, tags).unwrap();
        let all = project.module_sections.into_iter();
        all.map(|s| (s.name, s.path, s.form)).collect::<Vec<_>>()
    };
    assert_eq!(
        sections(&["native", "debug"]),
        [(
            "game.cheats".to_string(),
            "cheats".to_string(),
            Form::Interpreted
        )]
    );
    assert_eq!(sections(&["native", "release"]), []);
}

#[test]
fn a_module_table_without_a_path_or_with_an_unknown_form_fails_at_its_line() {
    let text = "[project]\nname = \"Bad\"\n\n[module.\"game.x\"]\nform = \"compiled\"\n";
    let err = Project::from_text(text, &["native", "release"]).unwrap_err();
    assert!(err.starts_with("4:9:") && err.contains("`path`"), "{err}");
    let text = "[project]\nname = \"Bad\"\n\n[module.\"game.x\"]\npath = \"x\"\n\
                form = \"native\"\n";
    let err = Project::from_text(text, &["native", "release"]).unwrap_err();
    assert!(
        err.starts_with("6:8:") && err.contains("compiled or interpreted"),
        "{err}"
    );
}

/// The `script.list` entry of script module `name`.
fn listed(app: &mut luna::App, name: &str) -> serde_json::Value {
    let all = app.invoke("script.list", serde_json::json!({})).unwrap();
    let mut all = all["scripts"].as_array().unwrap().iter();
    all.find(|&s| s["name"] == name).cloned().expect("listed")
}

/// A script module's manifest, whose entry is `<last part of its name>.js`, and an entry that
/// registers nothing.
fn script(name: &str) -> (String, &'static str) {
    let entry = name.rsplit('.').next().unwrap();
    let manifest =
        format!("[module]\nname = \"{name}\"\nversion = \"0.1.0\"\nscript = \"{entry}.js\"\n");
    (manifest, "export function load() {}\n")
}

/// The JSON form of manifest `toml`, as a pack holds it.
fn json(toml: &str) -> String {
    luna_data::json::write(&luna_data::toml::parse(toml).unwrap())
}

#[test]
fn a_module_in_a_section_is_not_looked_for_in_module_dirs() {
    let (listed, entry) = script("t.listed");
    let (own, _) = script("t.own");
    // A second manifest of `t.listed` in the module directory, which would fail its load.
    let broken = "[module]\nname = \"t.listed\"\nversion = \"0.2.0\"\n";
    let path = project(
        "listed",
        &[
            (
                "luna.project",
                "[project]\nname = \"Listed\"\nmodules = [\"luna.script\"]\n\
                 module_dirs = [\"mods\"]\n\n\
                 [module.\"t.listed\"]\npath = \"mods/listed\"\n\n\
                 [module.\"t.own\"]\npath = \"scripts/own\"\n",
            ),
            ("mods/listed/luna.module", &listed),
            ("mods/listed/listed.js", entry),
            ("mods/other/luna.module", broken),
            ("mods/other/listed.js", "syntax error ("),
            ("scripts/own/luna.module", &own),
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
    let duplicate = "[scene]\nid = \"4nqfxpn5nv\"\n";
    let path = project(
        "misnamed",
        &[
            (
                "luna.project",
                "[project]\nname = \"Misnamed\"\nmodules = [\"luna.script\"]\n\n\
                 [module.\"t.listed\"]\npath = \"scripts/x\"\n",
            ),
            ("scripts/x/luna.module", &other),
            ("scripts/x/x.js", entry),
            ("scenes/a.scene", duplicate),
            ("scenes/b.scene", duplicate),
        ],
    );
    let err = Project::open(&path).unwrap().app(&[]).err().unwrap();
    assert!(
        err.contains("[module.\"t.listed\"]") && err.contains("`t.other`"),
        "{err}"
    );
    let root = path.parent().unwrap();
    assert_eq!(
        std::fs::read_to_string(root.join("scenes/b.scene")).unwrap(),
        duplicate
    );
    assert!(!root.join(".luna-cache/index.json").exists());
}

#[test]
fn module_dirs_still_load_dropped_in_modules_interpreted() {
    let (dropped, entry) = script("t.dropped");
    let path = project(
        "dropped",
        &[
            (
                "luna.project",
                "[project]\nname = \"Dropped\"\nmodules = [\"luna.script\"]\n\
                 module_dirs = [\"mods\"]\n",
            ),
            ("mods/dropped/luna.module", &dropped),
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
        "scripts/counter/luna.module",
        include_str!("../../luna-script/tests/library/counter/luna.module"),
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
    let user = "[module]\nname = \"t.user\"\nversion = \"0.1.0\"\nscript = \"user.js\"\n\n\
                [requires]\n\"counter\" = \"*\"\n";
    let mut files = vec![
        (
            "luna.project",
            "[project]\nname = \"Web\"\nmodules = [\"luna.script\"]\n\n\
             [module.\"t.user\"]\npath = \"scripts/user\"\n\n\
             [module.\"example.counter_js\"]\npath = \"scripts/counter\"\n\
             form = \"compiled\"\n\n\
             [module.\"example.counter_js\".when.debug]\nform = \"compiled\"\n",
        ),
        ("scripts/user/luna.module", user),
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

#[test]
fn a_compiled_module_whose_library_is_missing_runs_interpreted_and_says_why() {
    let mut files = vec![(
        "luna.project",
        "[project]\nname = \"Missing\"\nmodules = [\"luna.script\"]\n\n\
         [module.\"example.counter_js\"]\npath = \"scripts/counter\"\n\
         form = \"compiled\"\n\n\
         [module.\"example.counter_js\".when.debug]\nform = \"compiled\"\n",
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
    let project = serde_json::json!({
        "project": { "name": "Packed", "modules": ["luna.script"] },
        "module": { "t.packed": {
            "path": "scripts/packed", "form": "compiled",
            "when": { "debug": { "form": "compiled" } },
        } },
    })
    .to_string();
    let packed = |kind: &str, path: &str, data: &str| luna::luna_scene::PackEntry {
        id: 0,
        kind: kind.into(),
        path: path.into(),
        data: data.as_bytes().to_vec(),
    };
    let pack = luna::luna_scene::write_pack(vec![
        packed("project", "luna.json", &project),
        packed("module", "scripts/packed/module.json", &json(&manifest)),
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
            "[project]\nname = \"Forms\"\nmodules = [\"luna.script\"]\n\n\
             [module.\"example.counter_js\"]\npath = \"scripts/counter\"\n\
             form = \"{form}\"\n\n\
             [module.\"example.counter_js\".when.debug]\nform = \"{form}\"\n"
        );
        let mut files = vec![("luna.project", text.as_str())];
        files.extend(COUNTER_FILES);
        let path = project(&format!("form-{form}"), &files);
        let mut app = Project::open(&path).unwrap().app(&[]).unwrap();
        listed(&mut app, "example.counter_js")
    };
    let jit = form("jit");
    assert_eq!(jit["form"], "interpreted", "{jit}");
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
            "luna.project",
            "[project]\nname = \"Gameplay\"\n\
             modules = [\"luna.scene\", \"luna.physics\", \"luna.logic\", \"luna.script\"]\n\n\
             [module.\"game.combat\"]\npath = \"scripts/combat\"\nform = \"compiled\"\n\n\
             [module.\"game.combat\".when.debug]\nform = \"compiled\"\n",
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
fn luna_module_build_rejects_a_bad_manifest_when_its_module_is_requested() {
    let path = gameplay("bad-sibling");
    let root = path.parent().unwrap();
    let text = std::fs::read_to_string(&path).unwrap();
    let text = text + "\n[module.\"t.bad\"]\npath = \"mods/bad\"\nform = \"compiled\"\n";
    std::fs::write(&path, text).unwrap();
    let bad = "[module]\nname = \"t.bad\"\nversion = \"0.1.0\"\nscript = \"bad.js\"\n\
               grants.registry_wirte = [\"luna.physics\"]\n";
    std::fs::create_dir_all(root.join("mods/bad")).unwrap();
    std::fs::write(root.join("mods/bad/luna.module"), bad).unwrap();
    std::fs::write(root.join("mods/bad/bad.js"), "export function load() {}\n").unwrap();
    let (ok, out) = build(&path);
    assert!(ok, "{out}");
    assert!(
        out.contains("mods/bad/luna.module:5:8:") && out.contains("registry_write"),
        "{out}"
    );
    assert!(out.contains("game.combat: 2 compiled"), "{out}");

    let mut args = vec!["build", "t.bad"];
    args.extend(profile().1);
    let (ok, out) = luna_module(&path, &args, &[]);
    assert!(!ok, "{out}");
    assert!(
        out.contains("mods/bad/luna.module:5:8:") && out.contains("registry_write"),
        "{out}"
    );
}

#[test]
fn a_compiled_script_module_whose_sources_no_longer_read_ships_no_library() {
    let path = gameplay("outside-import");
    let root = path.parent().unwrap();
    let (profile, _) = profile();
    let platform = std::env::consts::OS;
    let package = format!(
        "[package]\nplatform = \"{platform}\"\nprofile = \"{profile}\"\noutput = \"out/game.lpk\"\n"
    );
    std::fs::create_dir_all(root.join("packages")).unwrap();
    std::fs::write(root.join("packages/linux.package"), package).unwrap();
    let (ok, out) = build(&path);
    assert!(ok, "{out}");
    // After the App loaded it, the script imports a file outside the module's directory.
    let mut app = Project::open(&path).unwrap().app(&[]).unwrap();
    let ts = root.join("scripts/combat/combat.js");
    let text =
        "import { up } from \"../up\";\n".to_string() + &std::fs::read_to_string(&ts).unwrap();
    std::fs::write(&ts, text).unwrap();
    let err = app
        .invoke("asset.pack", serde_json::json!({ "package": "linux" }))
        .unwrap_err()
        .to_string();
    assert!(
        err.contains("`game.combat` ships compiled")
            && err.contains("`../up` leaves the module's directory"),
        "{err}"
    );
}

#[test]
fn luna_module_build_web_generates_the_linked_list() {
    let path = gameplay("web");
    let root = path.parent().unwrap();
    // A module crate of Rust and TypeScript, which the list links by its crate.
    let text = std::fs::read_to_string(&path).unwrap()
        + "\n[module.\"t.mixed\"]\npath = \"modules/mixed\"\nform = \"interpreted\"\n";
    std::fs::write(&path, text).unwrap();
    let mixed = root.join("modules/mixed");
    std::fs::create_dir_all(&mixed).unwrap();
    std::fs::write(mixed.join("Cargo.toml"), "[package]\nname = \"t-mixed\"\n").unwrap();
    std::fs::write(
        mixed.join("luna.module"),
        "[module]\nname = \"t.mixed\"\nversion = \"0.1.0\"\nscript = \"mixed.js\"\n",
    )
    .unwrap();
    std::fs::write(mixed.join("mixed.js"), "export function load() {}\n").unwrap();

    let package = root.join("web.package");
    std::fs::write(
        &package,
        "[package]\nplatform = \"web\"\nprofile = \"release\"\noutput = \"out/game.lpk\"\n",
    )
    .unwrap();
    let (ok, out) = luna_module(
        &path,
        &["build", "--package", package.to_str().unwrap()],
        &[],
    );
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
    let embedded = "manifest_json = include_str!(\"m_luna_module_game_combat.module.json\")";
    assert!(lib.contains(embedded), "{lib}");
    let json = std::fs::read_to_string(linked.join("src/m_luna_module_game_combat.module.json"));
    assert!(json.unwrap().contains("\"name\":\"game.combat\""));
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

#[test]
fn a_native_package_build_requires_the_package_s_platform() {
    let host = std::env::consts::OS;
    let other = if host == "linux" { "windows" } else { "linux" };
    let package =
        format!("[package]\nplatform = \"{other}\"\nprofile = \"debug\"\noutput = \"game.lpk\"\n");
    let path = project(
        "other-platform",
        &[
            ("luna.project", "[project]\nname = \"Game\"\n"),
            ("game.package", &package),
        ],
    );
    let package = path.with_file_name("game.package");
    let old = package.with_extension("package.toml");
    std::fs::copy(&package, &old).unwrap();
    let (ok, out) = luna_module(&path, &["build", "--package", old.to_str().unwrap()], &[]);
    assert!(
        !ok && out.contains("a package file ends in .package"),
        "{out}"
    );

    let (ok, out) = luna_module(
        &path,
        &["build", "--package", package.to_str().unwrap()],
        &[],
    );
    assert!(
        !ok && out.contains(&format!("on {other}; this machine runs {host}")),
        "{out}"
    );
}

#[test]
fn a_web_build_uses_target_options_without_overwriting_native_contracts_or_libraries() {
    let path = counter_crate_project("web-release");
    let root = path.parent().unwrap();
    let files = [
        (
            "luna.project",
            "[project]\nname = \"Web\"\ntags = [\"reader\"]\n\n\
             [project.when.\"web+release\"]\nmodules = [\"luna.script\"]\n\n\
             [module.counter]\npath = \"native\"\n\n\
             [module.counter.when.\"web+release\"]\npath = \"modules/counter\"\n\n\
             [module.\"t.bridge\"]\npath = \"bridge\"\n\n\
             [module.\"t.reader\"]\npath = \"reader\"\nform = \"compiled\"\n",
        ),
        (
            "native/luna.module",
            "[module]\nname = \"counter\"\nversion = \"0.0.1\"\nscript = \"counter.js\"\n",
        ),
        ("native/counter.js", "export function load() {}\n"),
        (
            "bridge/luna.module",
            "[module]\nname = \"t.bridge\"\nversion = \"0.1.0\"\nscript = \"bridge.js\"\n\
             [requires]\ncounter = \"^0.1\"\n",
        ),
        (
            "bridge/bridge.js",
            "import { component, f32 } from \"luna\";\n\
             export const Reading = component(\"t.bridge::Reading\", { value: f32 });\n\
             export function load() {}\n",
        ),
        (
            "reader/luna.module",
            "[module]\nname = \"t.reader\"\nversion = \"0.1.0\"\nscript = \"reader.js\"\n\
             [module.when.\"web+reader\"]\nscript = \"web.js\"\n\
             [requires]\n\"t.bridge\" = \"*\"\n",
        ),
        ("reader/reader.js", "export function load() {}\n"),
        (
            "reader/web.js",
            "import { Reading } from \"t.bridge\";\nexport function load() { void Reading; }\n",
        ),
    ];
    for (file, text) in files {
        let file = root.join(file);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, text).unwrap();
    }
    let manifest = root.join("modules/counter/luna.module");
    let text = std::fs::read_to_string(&manifest)
        .unwrap()
        .replace("version = \"0.1.0\"", "version = \"0.0.1\"")
        + "\n[module.when.\"web+release\"]\nversion = \"0.1.0\"\n";
    std::fs::write(manifest, text).unwrap();
    let native = luna::luna_scene::library_dir(root, "release");
    std::fs::create_dir_all(&native).unwrap();
    let library = native.join(luna::luna_scene::library_file("counter"));
    std::fs::write(&library, "native release library").unwrap();
    let contract = root.join(".luna-cache/contracts/counter.json");
    std::fs::create_dir_all(contract.parent().unwrap()).unwrap();
    let native_contract = r#"{"contract":"counter","components":[]}"#;
    std::fs::write(&contract, native_contract).unwrap();

    let (ok, out) = luna_module(&path, &["build", "--web", "--release"], &[]);
    assert!(ok, "{out}");
    assert_eq!(std::fs::read(&library).unwrap(), b"native release library");
    assert_eq!(std::fs::read_to_string(contract).unwrap(), native_contract);
    let web = std::fs::read_to_string(root.join(".luna-cache/web/contracts/counter.json")).unwrap();
    assert!(web.contains("counter::Counter"), "{web}");
    let bridge =
        std::fs::read_to_string(root.join(".luna-cache/web/contracts/t.bridge.json")).unwrap();
    assert!(bridge.contains("t.bridge::Reading"), "{bridge}");
    let source = std::fs::read_to_string(root.join("linked-modules/src/lib.rs")).unwrap();
    assert!(
        source.contains("luna_example_hot_counter::linked()"),
        "{source}"
    );
    let report =
        std::fs::read_to_string(root.join(".luna-cache/web/modules/t.reader/report.json")).unwrap();
    assert!(report.contains("web.js"), "{report}");
    let (ok, out) = luna_module(&path, &["report", "t.reader"], &[]);
    assert!(ok && out.contains("web.js"), "{out}");
}

#[test]
fn a_native_game_runs_its_linked_module_from_a_pack() {
    let path = gameplay("native-linked");
    let root = path.parent().unwrap();
    let (profile, flags) = profile();
    let mut args = vec!["build", "--linked"];
    args.extend(flags);
    let (ok, out) = luna_module(&path, &args, &[]);
    assert!(ok && out.contains("game.combat: 2 compiled"), "{out}");

    let packages = root.join("packages");
    std::fs::create_dir(&packages).unwrap();
    std::fs::write(
        packages.join("game.package"),
        format!(
            "[package]\nplatform = \"{}\"\nprofile = \"{profile}\"\nlinked_modules = true\n\
             output = \"out/game.lpk\"\n",
            std::env::consts::OS,
        ),
    )
    .unwrap();

    run_linked_game(
        root,
        r#"use luna::Project;
use serde_json::json;

fn main() {
    let linked = luna_project_modules::linked();
    let project = Project::open("luna.project").unwrap();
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
        &[],
    );
}

#[test]
fn a_native_game_runs_the_package_s_tagged_linked_modules() {
    let config = r#"
[project]
name = "Tagged"
tags = ["development"]
modules = ["luna.scene", "luna.physics", "luna.logic", "luna.script"]

[module."game.combat"]
path = "scripts/dev"

[module."game.combat".when.ship]
path = "scripts/ship"
form = "compiled"

[module."game.combat".when."development+ship"]
form = "interpreted"

[module.when.ship."game.armor"]
path = "modules/armor"
form = "compiled"

[module.when.ship."game.wearer"]
path = "scripts/wearer"
form = "compiled"
"#;
    let (profile, _) = profile();
    let os = std::env::consts::OS;
    let package = format!(
        "[package]\nplatform = \"{os}\"\nprofile = \"{profile}\"\ntags = [\"ship\"]\n\
         linked_modules = true\noutput = \"out/game.lpk\"\n"
    );
    let mut files = vec![
        ("packages/game.package", package.as_str()),
        (
            "scripts/dev/luna.module",
            "[module]\nname = \"game.combat\"\nversion = \"0.1.0\"\nscript = \"dev.js\"\n",
        ),
        ("scripts/dev/dev.js", "export function load() {}\n"),
    ];
    files.extend(WEARER);
    let path = armor_project("tagged-linked", config, &files);
    let root = path.parent().unwrap();
    let combat = root.join("scripts/ship");
    copy_dir("examples/gameplay/scripts/combat", &combat);
    copy_dir("examples/gameplay/docs", &root.join("docs"));
    for (dir, entry, default) in [
        (combat, "combat.js", "fallback.js"),
        (root.join("modules/armor"), "armor.js", "fallback.js"),
    ] {
        let file = dir.join("luna.module");
        let manifest = std::fs::read_to_string(&file).unwrap().replace(
            &format!("script = {entry:?}"),
            &format!("script = {default:?}"),
        );
        std::fs::write(
            file,
            manifest + &format!("\n[module.when.ship]\nscript = {entry:?}\nversion = \"0.2.0\"\n"),
        )
        .unwrap();
        std::fs::write(dir.join(default), "export function load() {}\n").unwrap();
    }

    let package = root.join("packages/game.package");
    let (ok, out) = luna_module(
        &path,
        &["build", "--package", package.to_str().unwrap()],
        &[],
    );
    assert!(ok && out.contains("game.combat: 2 compiled"), "{out}");

    let config = std::fs::read_to_string(root.join("linked-modules/cargo-config.toml")).unwrap();
    let config = luna_data::toml::parse(&config).unwrap();
    let config: serde_json::Value = serde_json::from_str(&luna_data::json::write(&config)).unwrap();
    let contracts = root.join(config["env"]["LUNA_CONTRACTS"]["value"].as_str().unwrap());
    assert!(
        contracts.starts_with(root.join(".luna-cache/packages")),
        "{contracts:?}"
    );
    assert!(contracts.join("game.armor.json").is_file());
    assert!(!root.join(".luna-cache/contracts/game.armor.json").exists());
    let file = luna::luna_scene::library_file("game.armor");
    assert!(
        contracts
            .with_file_name("libraries")
            .join(profile)
            .join(&file)
            .is_file()
    );
    assert!(
        !luna::luna_scene::library_dir(root, profile)
            .join(file)
            .exists()
    );

    run_linked_game(
        root,
        r#"use luna::Project;
use serde_json::json;

fn main() {
    let mut app = Project::open("luna.project").unwrap().app(&[]).unwrap();
    let tags = app.tags();
    assert!(tags.iter().any(|tag| tag == "development"), "{tags:?}");
    let pack = app.invoke("asset.pack", json!({ "package": "game" })).unwrap();
    assert_eq!(pack["libraries"], json!([]));
    assert_eq!(app.tags(), tags);

    let project = Project::from_pack(std::fs::read("out/game.lpk").unwrap()).unwrap();
    let mut game = project.app_with(&[], &luna_project_modules::linked()).unwrap();
    assert_eq!(project.tags, ["ship"]);
    let list = game.invoke("script.list", json!({})).unwrap();
    for (name, compiled, version) in [("game.combat", 2, "0.2.0"), ("game.armor", 3, "0.2.0"), ("game.wearer", 1, "0.1.0")] {
        let m = list["scripts"].as_array().unwrap().iter().find(|m| m["name"] == name).unwrap();
        assert_eq!(m["form"], "compiled", "{m}");
        assert_eq!(m["compiled"], compiled, "{m}");
        assert_eq!(game.module(name).unwrap().manifest.version, version);
    }
}
"#,
        &["--config", "linked-modules/cargo-config.toml"],
    );
}

fn run_linked_game(root: &Path, source: &str, cargo_args: &[&str]) {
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
    std::fs::write(game.join("src/main.rs"), source).unwrap();
    let out = std::process::Command::new(std::env::var_os("CARGO").unwrap_or("cargo".into()))
        .current_dir(root)
        .args(cargo_args)
        .args(["run", "--quiet", "--manifest-path"])
        .arg(game.join("Cargo.toml"))
        .arg("--target-dir")
        .arg(workspace().join("target"))
        .args(profile().1)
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
    let release = "[project.when.release]\ncpu = \"x86-64-v3\"\n";
    let built = given(release, &["build", "--release"], "cpu-release");
    assert!(built.contains("target-cpu=x86-64-v3"), "{built}");
    let built = given(release, &["build"], "cpu-debug");
    assert!(!built.contains("target-cpu"), "{built}");
}

/// A project with the module crate `game.armor` (the mixed example, its crate on its own
/// outside the repository's workspace) at `modules/armor/`, and `project`, its file, which
/// names it; a package `linux` of this test's platform and profile writes `out/game.lpk`.
fn armor_project(test: &str, project: &str, files: &[(&str, &str)]) -> PathBuf {
    let (profile, _) = profile();
    let platform = std::env::consts::OS;
    let package = format!(
        "[package]\nplatform = \"{platform}\"\nprofile = \"{profile}\"\noutput = \"out/game.lpk\"\n"
    );
    let mut all = vec![
        ("luna.project", project),
        ("packages/linux.package", &package),
    ];
    all.extend(files);
    let path = self::project(test, &all);
    let root = path.parent().unwrap();
    let armor = root.join("modules/armor");
    for dir in ["src", "docs"] {
        copy_dir(&format!("examples/mixed/armor/{dir}"), &armor.join(dir));
    }
    for file in ["luna.module", "armor.js", "build.rs"] {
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
        "[project]\nname = \"Mixed\"\nmodules = [\"luna.script\"]\n\n\
         [module.\"game.armor\"]\npath = \"modules/armor\"\nform = \"compiled\"\n\n\
         [module.\"game.armor\".when.debug]\nform = \"compiled\"\n",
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
        "scripts/wearer/luna.module",
        "[module]\nname = \"game.wearer\"\nversion = \"0.1.0\"\nscript = \"wearer.js\"\n\n\
         [requires]\n\"game.armor\" = \"*\"\n",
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
        "[project]\nname = \"Wearer\"\nmodules = [\"luna.script\"]\n\n\
         [module.\"game.armor\"]\npath = \"modules/armor\"\nform = \"{form}\"\n\n\
         [module.\"game.armor\".when.debug]\nform = \"{form}\"\n\n\
         [module.\"game.wearer\"]\npath = \"scripts/wearer\"\nform = \"{form}\"\n\n\
         [module.\"game.wearer\".when.debug]\nform = \"{form}\"\n"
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
    let ts = root.join("scripts/wearer/wearer.js");
    let text = std::fs::read_to_string(&ts).unwrap() + "// healed every frame\n";
    std::fs::write(&ts, text).unwrap();
    let err = pack(&mut app).unwrap_err().to_string();
    assert!(
        err.contains("`game.wearer`") && err.contains("luna-module build"),
        "{err}"
    );

    // Interpreted, a module crate still runs its Rust part from its library, which ships.
    std::fs::write(&path, wearer_project("interpreted")).unwrap();
    let mut app = Project::open(&path).unwrap().app(&[]).unwrap();
    let entry = listed(&mut app, "game.armor");
    assert_eq!(entry["form"], "interpreted", "{entry}");
    assert!(entry["library"].is_string(), "{entry}");
    let out = pack(&mut app).unwrap();
    let shipped = out["libraries"].as_array().unwrap();
    let armor = luna::luna_scene::library_file("game.armor");
    assert!(
        shipped.len() == 1 && shipped[0].as_str().unwrap().ends_with(&armor),
        "{out}"
    );
}

#[test]
fn a_native_package_uses_its_own_module_contracts_and_libraries() {
    let config = "[project]\nname = \"Wearer\"\ntags = [\"development\"]\nmodules = [\"luna.script\"]\n\n\
                  [module.\"game.armor\"]\npath = \"scripts/armor\"\n\n\
                  [module.\"game.wearer\"]\npath = \"scripts/wearer\"\nform = \"compiled\"\n\n\
                  [module.\"game.wearer\".when.debug]\nform = \"compiled\"\n";
    let platform = std::env::consts::OS;
    let (profile, _) = profile();
    let package = format!(
        "[package]\nplatform = \"{platform}\"\nprofile = \"{profile}\"\ntags = [\"ship\"]\n\
         output = \"out/ship.lpk\"\n"
    );
    let provider = "import { component, f32 } from \"luna\";\n\
                    export const Health = component(\"game.armor::Health\", { current: f32 });\n\
                    export function load() {}\n";
    let ship = provider.replace("{ current: f32 }", "{ shield: f32, current: f32 }");
    let mut files = vec![
        ("luna.project", config),
        ("packages/ship.package", &package),
        (
            "scripts/armor/luna.module",
            "[module]\nname = \"game.armor\"\nversion = \"0.1.0\"\nscript = \"armor.js\"\n\n\
             [module.when.ship]\nscript = \"ship.js\"\n",
        ),
        ("scripts/armor/armor.js", provider),
        ("scripts/armor/ship.js", &ship),
    ];
    files.extend(WEARER);
    let path = project("tagged-shared", &files);
    let root = path.parent().unwrap();
    let package = root.join("packages/ship.package");

    let (ok, out) = build(&path);
    assert!(ok, "{out}");
    let pack =
        |app: &mut luna::App| app.invoke("asset.pack", serde_json::json!({ "package": "ship" }));
    let mut dev = Project::open(&path).unwrap().app(&[]).unwrap();
    let err = pack(&mut dev).unwrap_err().to_string();
    assert!(
        err.contains("luna-module build --package") && err.contains("ship.package"),
        "{err}"
    );

    let (ok, out) = luna_module(
        &path,
        &["build", "--package", package.to_str().unwrap()],
        &[],
    );
    assert!(ok && out.contains("game.wearer: 1 compiled"), "{out}");

    let health_size = |app: &luna::App| {
        let id = app
            .registry
            .component_id_by_name("game.armor::Health")
            .unwrap();
        app.registry.component_desc(id).unwrap().size
    };
    let cook = || {
        let mut dev = Project::open(&path).unwrap().app(&[]).unwrap();
        assert_eq!(health_size(&dev), 4);
        let out = pack(&mut dev).unwrap();
        assert_eq!(out["libraries"].as_array().unwrap().len(), 1, "{out}");

        let mut shipped = Project::open(root.join("out/ship.lpk"))
            .unwrap()
            .app(&[])
            .unwrap();
        assert_eq!(health_size(&shipped), 8);
        let entry = listed(&mut shipped, "game.wearer");
        assert_eq!(entry["form"], "compiled", "{entry}");
    };
    cook();

    let (ok, out) = build(&path);
    assert!(ok, "{out}");
    cook();
}

#[test]
fn luna_module_build_refuses_to_type_a_module_against_one_that_did_not_load() {
    let broken = "[module]\nname = \"t.broken\"\nversion = \"0.1.0\"\nscript = \"broken.js\"\n";
    let user = "[module]\nname = \"t.user\"\nversion = \"0.1.0\"\nscript = \"user.js\"\n\n\
                [requires]\n\"t.broken\" = \"*\"\n";
    let path = project(
        "refused",
        &[
            (
                "luna.project",
                "[project]\nname = \"Refused\"\nmodules = [\"luna.script\"]\n\n\
                 [module.\"t.broken\"]\npath = \"scripts/broken\"\n\n\
                 [module.\"t.user\"]\npath = \"scripts/user\"\nform = \"compiled\"\n\n\
                 [module.\"t.user\".when.debug]\nform = \"compiled\"\n",
            ),
            ("scripts/broken/luna.module", broken),
            ("scripts/broken/broken.js", "syntax error ("),
            ("scripts/user/luna.module", user),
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
        "[package]\nplatform = \"linux\"\nprofile = \"{profile}\"\noutput = \"out/game.lpk\"\n"
    );
    let path = project(
        test,
        &[
            (
                "luna.project",
                "[project]\nname = \"Native\"\n\n\
                 [module.\"counter\"]\npath = \"modules/counter\"\n",
            ),
            ("packages/linux.package", &package),
        ],
    );
    let counter = path.parent().unwrap().join("modules/counter");
    for dir in ["src", "docs", "api"] {
        copy_dir(&format!("examples/hot-counter/{dir}"), &counter.join(dir));
    }
    for file in ["luna.module", "build.rs"] {
        let from = workspace().join("examples/hot-counter").join(file);
        std::fs::copy(from, counter.join(file)).unwrap();
    }
    let crates = workspace().join("crates");
    let cargo = format!(
        "[package]\nname = \"luna-example-hot-counter\"\nversion = \"0.1.0\"\n\
         edition = \"2024\"\n\n[lib]\ncrate-type = [\"cdylib\", \"rlib\"]\n\n\
         [features]\nv2 = []\nwide = []\nundeclared = []\nstep_api = []\nold_abi = []\n\
         linked = []\n\n[dependencies]\nluna-abi = {{ path = \"{c}/luna-abi\" }}\n\n\
         [build-dependencies]\nluna-abi = {{ path = \"{c}/luna-abi\" }}\n\
         luna-data = {{ path = \"{c}/luna-data\" }}\n\n[workspace]\n",
        c = crates.display()
    );
    std::fs::write(counter.join("Cargo.toml"), cargo).unwrap();
    path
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

/// The Rust part of the module crate `game.plate`: nothing of its own.
const PLATE_RUST: &str = "//! The Rust part of `game.plate`: nothing of its own.

/// The module's Rust part.
pub struct PlateRust;

impl luna_abi::HotModule for PlateRust {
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

luna_abi::luna_module!(PlateRust, manifest = \"luna.module\", script = \"plate.js\");
";

#[test]
fn one_build_of_a_clean_project_builds_module_crates_that_import_named_modules() {
    let project = "[project]\nname = \"Crates\"\nmodules = [\"luna.script\"]\n\n\
                   [module.\"game.plate\"]\npath = \"modules/plate\"\nform = \"compiled\"\n\n\
                   [module.\"game.plate\".when.debug]\nform = \"compiled\"\n\n\
                   [module.\"game.armor\"]\npath = \"modules/armor\"\nform = \"compiled\"\n\n\
                   [module.\"game.armor\".when.debug]\nform = \"compiled\"\n";
    let path = armor_project("crate-imports", project, &[]);
    let root = path.parent().unwrap();
    // `game.armor` imports an engine module, and `game.plate`, listed first, imports it.
    let ts = root.join("modules/armor/armor.js");
    let text = std::fs::read_to_string(&ts).unwrap().replacen(
        "import {",
        "import { FixedTime } from \"luna.core\";\nvoid FixedTime;\nimport {",
        1,
    );
    std::fs::write(&ts, text).unwrap();
    let manifest = root.join("modules/armor/luna.module");
    let text =
        std::fs::read_to_string(&manifest).unwrap() + "\n[requires]\n\"luna.core\" = \"*\"\n";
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
            "fn main() {\n    luna_js2rs::build(\"luna.module\").unwrap();\n}\n",
        ),
        ("src/lib.rs", PLATE_RUST),
        ("luna.module", &manifest.1.replace("wearer", "plate")),
        ("plate.js", &script.1.replace("game.wearer", "game.plate")),
    ];
    for (file, text) in files {
        std::fs::write(plate.join(file), text).unwrap();
    }
    let (ok, out) = build(&path);
    assert!(ok, "{out}");
    let mut app = Project::open(&path).unwrap().app(&[]).unwrap();
    for module in ["game.armor", "game.plate"] {
        let entry = listed(&mut app, module);
        assert_eq!(entry["form"], "compiled", "{entry}");
    }
}
