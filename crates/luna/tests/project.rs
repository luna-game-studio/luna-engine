//! The project file, `luna.project`: the modules a game runs, its module directories, its first
//! scene and the settings its modules start with.

use std::path::{Path, PathBuf};

use luna::luna_ecs::Symbol;
use luna::luna_scene::{KINDS_BLOB, Name};
use luna::{App, ModuleError, Project};

/// A fresh project directory named after `test` holding `files`; returns its `luna.project`.
fn project(test: &str, files: &[(&str, &str)]) -> PathBuf {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("project-{test}"));
    let _ = std::fs::remove_dir_all(&root);
    for (path, text) in files {
        let file = root.join(path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, text).unwrap();
    }
    root.join("luna.project")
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
const COUNTER: &str = "[module]\nname = \"counter\"\nversion = \"0.1.0\"\nabi = \"2.4\"\n\
                       provides.apis = { \"counter.v1\" = 0 }\n";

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
                "luna.project",
                "[project]\nname = \"Main\"\nversion = \"0.1.0\"\n\
                 main_scene = \"@scenes/main.scene#4nqfxpn5nv\"\n\
                 # listed before the modules it needs, which load first all the same\n\
                 modules = [\"luna.platform\", \"luna.logic\", \"luna.scene\", \"luna.assets\"]\n",
            ),
            (
                "scenes/main.scene",
                "[scene]\nid = \"4nqfxpn5nv\"\n\n[[entity]]\nname = \"marker\"\nTransform = {}\n",
            ),
            (
                "scenes/rules.scene",
                "[scene]\nid = \"4nqfxpn5nv\"\nStateMachineDef = {}\n",
            ),
            (
                "controls/game.input",
                "[input]\nid = \"5k6m7n8p9q\"\nActionSet = {}\n\
                 StateMachine = { def = \"@scenes/rules.scene#4nqfxpn5nv\" }\n",
            ),
        ],
    );
    let project = Project::open(&path).unwrap();
    assert_eq!(project.name, "Main");
    let add_logic = |app: &mut App| {
        app.add_module(luna::luna_logic::LogicModule)?;
        let id = luna_data::AssetId::parse("4nqfxpn5nv").unwrap().bits();
        assert_eq!(
            luna::luna_scene::asset_path(&app.registry, id).as_deref(),
            Some("scenes/main.scene"),
            "assets are available to modules during startup"
        );
        let checked = app.invoke("asset.check", serde_json::json!({})).unwrap();
        assert_eq!(checked["repairs"], serde_json::json!([]));
        assert!(!project.root.join(".luna-cache/index.json").exists());
        Ok(())
    };
    let mut app = project.app(&[("luna.logic", &add_logic)]).unwrap();
    for m in ["luna.scene", "luna.assets", "luna.platform", "luna.logic"] {
        assert!(app.module(m).is_some(), "{m} is added");
    }
    assert_eq!(named(&mut app, "marker"), 1, "the main scene is loaded");
    // `luna.platform` registers its data kind although the project lists it first.
    let kinds = luna::luna_app::state_blob(&app.registry, "luna.assets", KINDS_BLOB).unwrap();
    let kinds = String::from_utf8_lossy(kinds);
    assert!(kinds.lines().any(|l| l.starts_with("input ")), "{kinds}");

    let w = &mut app.registry;
    let input = luna::luna_scene::load_path(w, "controls/game.input").unwrap();
    let rules = luna::luna_scene::load_path(w, "scenes/rules.scene").unwrap();
    assert_eq!(
        w.get::<luna::luna_logic::StateMachine>(input).unwrap().def,
        Some(rules),
        "the reference in the input asset follows the scene's repaired id"
    );
}

#[test]
fn eval_reports_an_outside_edit_of_the_projects_live_main_scene() {
    let file = "scenes/main.scene";
    let scene = "[scene]\nid = \"4nqfxpn5nv\"\n\n[[entity]]\nname = \"original\"\nTransform = {}\n";
    let path = project(
        "watch-main",
        &[
            (
                "luna.project",
                "[project]\nname = \"Main\"\nmain_scene = \"@scenes/main.scene\"\n\
                 modules = [\"luna.scene\", \"luna.assets\", \"luna.script\"]\n",
            ),
            (file, scene),
        ],
    );
    let project = Project::open(&path).unwrap();
    let mut app = project.app(&[]).unwrap();
    let assets = app.registry.find_singleton("luna.assets").unwrap();
    app.registry
        .get_mut::<luna::luna_scene::AssetSettings>(assets)
        .unwrap()
        .watch_ms = 1;
    let script = app.registry.find_singleton("luna.script").unwrap();
    app.registry
        .get_mut::<luna::luna_script::ScriptSettings>(script)
        .unwrap()
        .eval = 1;
    assert_eq!(named(&mut app, "original"), 1);

    std::fs::write(
        project.root.join(file),
        scene.replace("original", "changed"),
    )
    .unwrap();
    for _ in 0..3 {
        app.update();
        std::thread::sleep(std::time::Duration::from_millis(3));
    }
    let code = r#"
        import { fromUtf8 } from "luna";
        import { ProjectFileChanged } from "luna.core";
        const events = luna.registry.events(ProjectFileChanged);
        const changes = [];
        for (let i = 0; i < events.len; i++) changes.push(JSON.parse(fromUtf8(events.payload(i))));
        return changes;
    "#;
    let reported = app
        .invoke("script.eval", serde_json::json!({ "code": code }))
        .unwrap();
    assert_eq!(
        reported["value"],
        serde_json::json!([{ "path": file, "reloaded": null }])
    );
    assert_eq!(named(&mut app, "original"), 1);
    assert_eq!(named(&mut app, "changed"), 0);
}

#[test]
fn enabling_luna_ui_adds_luna_i18n() {
    let text = "[project]\nname = \"Ui\"\nmodules = [\"luna.ui\"]\n";
    let project = Project::from_text(text, &luna::luna_app::builtin_tags()).unwrap();
    let app = project.app(&[]).unwrap();
    assert!(app.module("luna.i18n").is_some());
    assert!(app.module("luna.ui").is_some());
}

#[test]
fn an_unknown_module_name_in_a_project_is_an_error_listing_the_linked_ones() {
    let text = "[project]\nname = \"Unknown\"\nmodules = [\"luna.scene\", \"luna.nope\"]\n";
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
    let script_manifest = "[module]\nname = \"test.script\"\nversion = \"0.1.0\"\n\
                           script = \"main.js\"\n\n[module.when.tested]\nversion = \"0.2.0\"\n";
    let path = project(
        "module-dirs",
        &[
            (
                "luna.project",
                "[project]\nname = \"Dirs\"\ntags = [\"tested\"]\nmodules = [\"luna.script\"]\n\n\
                 [project.when.tested]\nmodule_dirs = [\"modules\"]\n",
            ),
            ("modules/script/luna.module", script_manifest),
            ("modules/script/main.js", "export function load() {}\n"),
            (
                "modules/native/luna.module",
                &format!("{COUNTER}library = \"counter\"\n"),
            ),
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

#[test]
fn a_module_toml_with_library_loads_the_native_library_beside_it() {
    let manifest = format!("{COUNTER}library = \"counting\"\n");
    let path = project(
        "module-library",
        &[
            (
                "luna.project",
                "[project]\nname = \"Library\"\nmodule_dirs = [\"mods\"]\n",
            ),
            ("mods/counting/luna.module", &manifest),
        ],
    );
    let (prefix, ext) = (
        std::env::consts::DLL_PREFIX,
        std::env::consts::DLL_EXTENSION,
    );
    let dir = path.parent().unwrap().join("mods/counting");
    // The library is the one `library` names, not one named after the module.
    std::fs::copy(
        counter_library(),
        dir.join(format!("{prefix}counting.{ext}")),
    )
    .unwrap();
    let app = Project::open(&path).unwrap().app(&[]).unwrap();
    let m = app.module("counter").unwrap().manifest;
    assert_eq!(
        (m.library.as_deref(), m.build),
        (Some("counting"), luna::luna_app::Build::Native)
    );

    std::fs::remove_file(dir.join(format!("{prefix}counting.{ext}"))).unwrap();
    let err = Project::open(&path).unwrap().app(&[]).err().unwrap();
    assert!(err.contains(&format!("{prefix}counting.{ext}")), "{err}");
}

#[test]
fn a_manifest_with_neither_script_nor_library_is_an_error_naming_both_keys() {
    let path = project(
        "module-neither",
        &[
            (
                "luna.project",
                "[project]\nname = \"Neither\"\nmodule_dirs = [\"mods\"]\n",
            ),
            (
                "mods/x/luna.module",
                "[module]\nname = \"t.x\"\nversion = \"0.1.0\"\n",
            ),
        ],
    );
    let err = Project::open(&path).unwrap().app(&[]).err().unwrap();
    assert!(
        err.contains("mods/x/luna.module") && err.contains("`script`") && err.contains("`library`"),
        "{err}"
    );
}

#[test]
fn a_manifest_with_both_script_and_library_is_an_error_naming_both_keys() {
    let path = project(
        "module-both",
        &[
            (
                "luna.project",
                "[project]\nname = \"Both\"\nmodules = [\"luna.script\"]\nmodule_dirs = [\"mods\"]\n",
            ),
            (
                "mods/x/luna.module",
                "[module]\nname = \"t.x\"\nversion = \"0.1.0\"\nscript = \"x.js\"\nlibrary = \"x\"\n",
            ),
            ("mods/x/x.js", "export function load() {}\n"),
        ],
    );
    let err = Project::open(&path).unwrap().app(&[]).err().unwrap();
    assert!(
        err.contains("mods/x/luna.module")
            && err.contains("both `script`")
            && err.contains("`library`"),
        "{err}"
    );
}

/// 你好世界, from Droid Sans Fallback.
const CJK: &[u8] = include_bytes!("../../luna-text/tests/fonts/cjk_subset.ttf");

/// A project of luna.ui and its font importer whose file ends in `tail`, with `fonts/cjk.ttf`.
fn chinese_project(test: &str, tail: &str) -> PathBuf {
    let text = format!(
        "[project]\nname = \"Chinese\"\nmodules = [\"luna.ui\", \"luna.ui_import\"]\n{tail}"
    );
    let path = project(test, &[("luna.project", &text)]);
    let fonts = path.parent().unwrap().join("fonts");
    std::fs::create_dir_all(&fonts).unwrap();
    std::fs::write(fonts.join("cjk.ttf"), CJK).unwrap();
    path
}

/// The records of `luna-i18n::fonts`: each font entity, its language (empty for a script) and
/// its script.
fn font_records(app: &App) -> Vec<(luna::luna_ecs::Entity, String, [u8; 4])> {
    let w = &app.registry;
    let blob = luna::luna_app::state_blob(w, luna::luna_i18n::I18N, luna::luna_i18n::FONTS_BLOB);
    (blob.unwrap_or_default().as_chunks::<16>().0.iter())
        .map(|r| {
            let bits = u64::from_le_bytes(r[..8].try_into().unwrap());
            let symbol = Symbol(u32::from_le_bytes(r[8..12].try_into().unwrap()));
            let language = w.symbol_name(symbol).filter(|_| symbol.0 != 0);
            (
                luna::luna_ecs::Entity::from_bits(bits).unwrap(),
                language.unwrap_or_default().to_string(),
                r[12..].try_into().unwrap(),
            )
        })
        .collect()
}

#[test]
fn languages_and_fonts_are_read_from_the_project_and_given_to_luna_i18n() {
    let path = chinese_project(
        "languages",
        "languages = [\"en\", \"zh-cn\"]\n\n[fonts]\nzh-CN = [\"@fonts/cjk.ttf\"]\nHani = [\"@fonts/cjk.ttf\"]\n",
    );
    let project = Project::open(&path).unwrap();
    assert_eq!(project.languages, ["en", "zh-CN"]);
    let mut app = project.app(&[]).unwrap();
    app.update();
    assert_eq!(luna::luna_i18n::languages(&app.registry), ["en", "zh-CN"]);
    let mut records = font_records(&app);
    records.sort_by_key(|r| r.1.clone());
    let font = records[0].0;
    assert_eq!(
        records,
        [
            (font, String::new(), *b"Hani"),
            (font, "zh-CN".into(), [0; 4])
        ],
        "one file, imported once, for the language and the script"
    );
    let data = app.registry.blob_id(luna::luna_ui::text::FONT_DATA_BLOB);
    assert_eq!(
        app.registry.blob(font, data.unwrap()),
        Some(CJK),
        "the font is loaded"
    );

    let id = app.registry.get::<luna::luna_scene::AssetId>(font).unwrap();
    let text = std::fs::read_to_string(&path).unwrap();
    std::fs::write(
        &path,
        text.replace("@fonts/cjk.ttf", &format!("@fonts/cjk.ttf#{id}")),
    )
    .unwrap();
    let root = path.parent().unwrap();
    std::fs::rename(root.join("fonts/cjk.ttf"), root.join("fonts/moved.ttf")).unwrap();
    let app = Project::open(&path).unwrap().app(&[]).unwrap();
    assert!(root.join("fonts/moved.ttf.import").is_file());
    assert_eq!(
        luna::luna_scene::asset_path(&app.registry, id.id).as_deref(),
        Some("fonts/moved.ttf"),
        "startup loads the moved font through its restored description"
    );

    std::fs::copy(root.join("fonts/moved.ttf"), root.join("fonts/copy.ttf")).unwrap();
    std::fs::copy(
        root.join("fonts/moved.ttf.import"),
        root.join("fonts/copy.ttf.import"),
    )
    .unwrap();
    std::fs::write(
        &path,
        text.replacen(
            "\"@fonts/cjk.ttf\"",
            "\"@fonts/copy.ttf\", \"@fonts/moved.ttf\"",
            1,
        )
        .replace("@fonts/cjk.ttf", &format!("@fonts/moved.ttf#{id}")),
    )
    .unwrap();
    let app = Project::open(&path).unwrap().app(&[]).unwrap();
    let mut paths: Vec<_> = font_records(&app)
        .iter()
        .map(|(font, _, _)| {
            let id = app
                .registry
                .get::<luna::luna_scene::AssetId>(*font)
                .unwrap();
            luna::luna_scene::asset_path(&app.registry, id.id).unwrap()
        })
        .collect();
    paths.sort();
    assert_eq!(
        paths,
        ["fonts/copy.ttf", "fonts/moved.ttf", "fonts/moved.ttf"]
    );
}

#[test]
fn a_language_list_without_english_first_fails_the_load() {
    for (languages, why) in [
        ("[\"zh-CN\", \"en\"]", "starts with en"),
        ("[\"zh-CN\"]", "starts with en"),
        (
            "[\"en\", \"zh_CN\"]",
            "write the language as a BCP 47 tag: zh-CN",
        ),
    ] {
        let text = format!("[project]\nname = \"Bad\"\nlanguages = {languages}\n");
        let err = Project::from_text(&text, &[]).err().unwrap();
        assert!(
            err.starts_with("3:1:") && err.contains(why),
            "{languages}: {err}"
        );
    }
}

#[test]
fn a_language_list_naming_chinese_otherwise_than_by_its_region_fails_the_load() {
    for (listed, spelled) in [
        ("zh-Hans", "zh-CN"),
        ("zh", "zh-CN"),
        ("zh-Hans-CN", "zh-CN"),
        ("zh-Hant", "zh-TW"),
    ] {
        let text = format!("[project]\nname = \"Bad\"\nlanguages = [\"en\", \"{listed}\"]\n");
        let err = Project::from_text(&text, &[]).err().unwrap();
        let why = format!("write the language as {spelled}");
        assert!(
            err.starts_with("3:1:") && err.contains(&why),
            "{listed}: {err}"
        );
    }
}

#[test]
fn a_fonts_entry_may_be_a_table_with_fonts_and_full() {
    let path = chinese_project(
        "fonts-table",
        "languages = [\"en\", \"zh-CN\"]\n\n[fonts]\n\
         zh-CN = { fonts = [\"@fonts/cjk.ttf\"], full = true }\nHani = [\"@fonts/cjk.ttf\"]\n",
    );
    let project = Project::open(&path).unwrap();
    let fonts = &project.fonts;
    assert_eq!(fonts["zh-CN"].fonts, ["@fonts/cjk.ttf"]);
    assert!(fonts["zh-CN"].full, "kept whole");
    assert!(!fonts["Hani"].full);
    let app = project.app(&[]).unwrap();
    assert_eq!(font_records(&app).len(), 2);

    let bad = "[project]\nname = \"Bad\"\n\n[fonts]\n\
               zh-CN = { fonts = [\"@fonts/cjk.ttf\"], cut = true }\n";
    let err = Project::from_text(bad, &[]).err().unwrap();
    assert!(err.starts_with("5:39:") && err.contains("`cut`"), "{err}");
}

#[test]
fn a_fonts_key_no_text_would_use_fails_at_its_line() {
    for (key, why) in [
        ("Hans", "write the script `Hani`, or the language `zh-CN`"),
        ("zh-Hans", "write `zh-CN`, which it falls back to"),
        ("fr", "not a language the game lists (en, zh-CN, zh-TW)"),
    ] {
        let text = format!(
            "[project]\nname = \"Bad\"\nlanguages = [\"en\", \"zh-CN\", \"zh-TW\"]\n\n[fonts]\n\
             zh-TW = [\"@fonts/tc.ttf\"]\n{key} = [\"@fonts/sc.ttf\"]\n"
        );
        let err = Project::from_text(&text, &[]).err().unwrap();
        assert!(err.starts_with("7:1:") && err.contains(why), "{key}: {err}");
    }
    // Keys are kept as luna.i18n reads them.
    let text = "[project]\nname = \"Ok\"\nlanguages = [\"en\", \"zh-CN\"]\n\n[fonts]\n\
                zh-cn = [\"@fonts/sc.ttf\"]\nhani = [\"@fonts/sc.ttf\"]\n";
    let project = Project::from_text(text, &[]).unwrap();
    let keys: Vec<&str> = project.fonts.keys().map(String::as_str).collect();
    assert_eq!(keys, ["Hani", "zh-CN"]);
}

#[test]
fn luna_project_is_the_project_and_its_directory_the_root() {
    let path = project(
        "root",
        &[
            (
                "luna.project",
                "[project]\nname = \"Rooted\"\nmodules = [\"luna.scene\", \"luna.assets\"]\n",
            ),
            ("scenes/a.scene", "[scene]\nid = \"4nqfxpn5nv\"\n"),
        ],
    );
    let project = Project::open(&path).unwrap();
    assert_eq!(project.name, "Rooted");
    assert_eq!(project.root, path.parent().unwrap());
    let app = project.app(&[]).unwrap();
    let id = luna_data::AssetId::parse("4nqfxpn5nv").unwrap().bits();
    assert_eq!(
        luna::luna_scene::asset_path(&app.registry, id).as_deref(),
        Some("scenes/a.scene"),
        "the files below its directory are the project's"
    );
    // A project file has its kind in its name.
    let other = path.with_file_name("luna.toml");
    std::fs::copy(&path, &other).unwrap();
    let err = Project::open(&other).unwrap_err();
    assert!(err.contains("luna.project"), "{err}");
}

#[test]
fn an_unknown_project_key_names_its_line_and_the_nearest_keys() {
    let text = "[project]\nname = \"Typo\"\nmodule_dir = [\"mods\"]\n";
    let err = Project::from_text(text, &[]).unwrap_err();
    assert!(
        err.starts_with("3:1: unknown key `module_dir`; nearest known: `module_dirs`"),
        "{err}"
    );
    let text = "[project]\nname = \"Typo\"\n\n[singletons.\"luna.script\"]\n";
    let err = Project::from_text(text, &[]).unwrap_err();
    assert!(
        err.starts_with("4:2:") && err.contains("`singletons`") && err.contains("`singleton`"),
        "{err}"
    );
}

#[test]
fn main_scene_takes_a_path_only_reference() {
    let path = project(
        "path-only",
        &[
            (
                "luna.project",
                "[project]\nname = \"Main\"\nmain_scene = \"@scenes/main.scene\"\n\
                 modules = [\"luna.scene\", \"luna.assets\"]\n",
            ),
            (
                "scenes/main.scene",
                "[scene]\nid = \"4nqfxpn5nv\"\n\n[[entity]]\nname = \"marker\"\nTransform = {}\n",
            ),
        ],
    );
    let mut app = Project::open(&path).unwrap().app(&[]).unwrap();
    assert_eq!(named(&mut app, "marker"), 1, "the main scene is loaded");

    let text = "[project]\nname = \"Bad\"\nmain_scene = \"scenes/main.scene\"\n";
    let err = Project::from_text(text, &[]).unwrap_err();
    assert!(
        err.starts_with("3:14:") && err.contains("`main_scene`"),
        "{err}"
    );
}

#[test]
fn singleton_tables_are_applied_each_time_their_module_loads() {
    use luna::luna_script::ScriptSettings;
    let text = "[project]\nname = \"Settings\"\ntags = [\"watching\"]\nmodules = [\"luna.script\"]\n\n\
                [singleton.\"luna.script\"]\nScriptSettings = { eval = 1 }\n\n\
                [singleton.\"luna.script\".when.watching]\nScriptSettings.watch_ms = 250\n";
    let mut app = Project::from_text(text, &[]).unwrap().app(&[]).unwrap();
    let settings = |app: &App| {
        let s = app.registry.find_singleton("luna.script").unwrap();
        let s = app.registry.get::<ScriptSettings>(s).unwrap();
        (s.eval, s.watch_ms)
    };
    assert_eq!(settings(&app), (1, 250), "the table and its `when` table");
    let s = app.registry.find_singleton("luna.script").unwrap();
    app.registry.get_mut::<ScriptSettings>(s).unwrap().eval = 0;
    app.reload_module("luna.script").unwrap();
    assert_eq!(settings(&app), (1, 250), "written again as it loads again");
}
