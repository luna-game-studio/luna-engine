//! A package's languages: its pack carries their string tables as JSON, and the language fonts
//! cut to the characters those tables hold.
#![cfg(not(target_arch = "wasm32"))]

use std::path::{Path, PathBuf};

use luna_app::App;
use luna_scene::{AssetsModule, Pack, Package, SceneModule};
use serde_json::{Value, json};

const WEB: &str = "[package web]\nplatform = web\nprofile = release\noutput = \"out/web.lpk\"\n";

const PROJECT: &str = "[project]\nname = \"Game\"\nlanguages = [en, zh-CN, fr]\n\
                       module_dirs = [\"modules\"]\n";

const EN: &str = r#"# The game's English.
[menu.start]
text = "Start"
description = "The main menu's first button."

[hud.keys]
one = "You found {count} key."
other = "You found {count} keys."
description = "Under the map."
"#;

const ZH: &str = r#"[menu.start]
text = "你好"
source = "0123456789abcdef"

[hud.keys]
other = "世界 {count}"
source = "fedcba9876543210"
"#;

const FR: &str = "[menu.start]\ntext = \"Départ\"\nsource = \"0123456789abcdef\"\n";

const TABLES: [(&str, &[u8]); 3] = [
    ("strings/en.strings.toml", EN.as_bytes()),
    ("strings/zh-CN.strings.toml", ZH.as_bytes()),
    ("strings/fr.strings.toml", FR.as_bytes()),
];

/// A fresh project root named after `test` holding `files` and `package` as
/// `packages/web.luna`.
fn root(test: &str, package: &str, files: &[(&str, &[u8])]) -> PathBuf {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("cook-languages-{test}"));
    let _ = std::fs::remove_dir_all(&root);
    let package = [("packages/web.luna", package.as_bytes())];
    for (path, bytes) in files.iter().chain(&package) {
        let file = root.join(path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, bytes).unwrap();
    }
    root
}

/// An App over the project `text` at `root` with `luna.assets` and luna-ui's font importer.
fn app(root: &Path, text: &str) -> App {
    let mut app = App::new();
    app.add_module(SceneModule).unwrap();
    let assets = AssetsModule::new(root.to_str().unwrap()).with_project(text);
    app.add_module(assets).unwrap();
    app.add_module(luna_ui::UiModule::default()).unwrap();
    app.add_module(luna_ui::UiImportModule).unwrap();
    app
}

/// Cooks the `web` package: the pack written and what `asset.pack` returned.
fn cook(app: &mut App, root: &Path) -> (Pack, Value) {
    let out = app.invoke("asset.pack", json!({ "package": "web" }));
    let out = out.unwrap_or_else(|e| panic!("{e}"));
    let bytes = std::fs::read(root.join("out/web.lpk")).unwrap();
    (Pack::read(bytes).unwrap(), out)
}

/// The text of the pack's entry at `path`.
fn text(pack: &Pack, path: &str) -> String {
    let entry = pack.get_path(path);
    let entry = entry.unwrap_or_else(|| panic!("the pack holds no {path}"));
    String::from_utf8(entry.data.to_vec()).unwrap()
}

/// The pack's paths below `prefix`, sorted.
fn paths(pack: &Pack, prefix: &str) -> Vec<String> {
    let mut paths: Vec<String> = pack.list(prefix).map(|e| e.path.to_string()).collect();
    paths.sort();
    paths
}

/// The `languages` the pack's project lists, as written.
fn listed(pack: &Pack) -> Option<String> {
    let doc = luna_format::parse(&text(pack, "project.luna")).unwrap();
    let line = doc.sections[0]
        .lines
        .iter()
        .find(|l| l.key == "languages")?;
    match &line.op {
        luna_format::Op::Set(v) => Some(v.to_text()),
        _ => None,
    }
}

#[test]
fn a_package_packs_the_tables_of_its_languages_as_sorted_json_without_descriptions() {
    let hud = "[game.hud.title]\ntext = \"Keys\"\ndescription = \"Above the count.\"\n";
    let mut files = TABLES.to_vec();
    files.extend([
        (
            "modules/hud/hud.luna",
            &b"[module game.hud]\nversion = \"0.1.0\"\n"[..],
        ),
        ("modules/hud/strings/en.strings.toml", hud.as_bytes()),
        ("modules/hud/strings/fr.strings.toml", hud.as_bytes()),
    ]);
    let package = format!("{WEB}languages = [en, zh-CN]\n");
    let root = root("tables", &package, &files);
    let mut app = app(&root, PROJECT);
    let (pack, out) = cook(&mut app, &root);

    let en = pack.get_path("strings/en.strings.json").unwrap();
    assert_eq!((en.kind, en.id), ("strings", 0));
    assert_eq!(
        text(&pack, "strings/en.strings.json"),
        r#"{"hud":{"keys":{"one":"You found {count} key.","other":"You found {count} keys."}},"menu":{"start":{"text":"Start"}}}"#
    );
    assert_eq!(
        text(&pack, "strings/zh-CN.strings.json"),
        r#"{"hud":{"keys":{"other":"世界 {count}","source":"fedcba9876543210"}},"menu":{"start":{"source":"0123456789abcdef","text":"你好"}}}"#
    );
    assert_eq!(
        text(&pack, "strings/game.hud/en.strings.json"),
        r#"{"game":{"hud":{"title":{"text":"Keys"}}}}"#,
        "a module's table, under its name"
    );
    assert_eq!(
        paths(&pack, "strings/"),
        [
            "strings/en.strings.json",
            "strings/game.hud/en.strings.json",
            "strings/zh-CN.strings.json"
        ],
        "only the package's languages"
    );
    let toml: Vec<&str> = pack.entries().map(|e| e.path).collect();
    assert!(!toml.iter().any(|p| p.ends_with(".toml")), "{toml:?}");
    assert_eq!(
        out["languages"],
        json!([
            { "language": "en", "messages": 3 },
            { "language": "zh-CN", "messages": 2 },
        ]),
        "the messages packed per language"
    );

    // A table that does not parse fails the cook at its line.
    std::fs::write(root.join("strings/zh-CN.strings.toml"), "[menu.start\n").unwrap();
    let refused = app.invoke("asset.pack", json!({ "package": "web" }));
    let message = refused.unwrap_err().message();
    assert!(
        message.starts_with("strings/zh-CN.strings.toml:1:"),
        "{message}"
    );
}

#[test]
fn a_package_without_languages_packs_the_project_s() {
    let root = root("project-s", WEB, &TABLES);
    let (pack, _) = cook(&mut app(&root, PROJECT), &root);
    let all = [
        "strings/en.strings.json",
        "strings/fr.strings.json",
        "strings/zh-CN.strings.json",
    ];
    assert_eq!(paths(&pack, "strings/"), all);
    assert_eq!(listed(&pack).as_deref(), Some("[en, zh-CN, fr]"));

    // The project lists two of the three tables it has.
    let project = "[project]\nname = \"Game\"\nlanguages = [en, fr]\n";
    let (pack, _) = cook(&mut app(&root, project), &root);
    assert_eq!(paths(&pack, "strings/"), [all[0], all[1]]);

    // A project that lists none ships every language a table of it is in.
    let project = "[project]\nname = \"Game\"\n";
    let (pack, _) = cook(&mut app(&root, project), &root);
    assert_eq!(paths(&pack, "strings/"), all);
    assert_eq!(listed(&pack), None);
}

#[test]
fn a_package_language_the_project_does_not_list_fails_the_cook() {
    let package = format!("{WEB}languages = [en, fr]\n");
    let root = root("not-listed", &package, &TABLES);
    let project = "[project]\nname = \"Game\"\nlanguages = [en, zh-CN]\n";
    let mut app = app(&root, project);
    let refused = app
        .invoke("asset.pack", json!({ "package": "web" }))
        .unwrap_err();
    assert_eq!(refused.status(), luna_abi::status::INVALID, "{refused}");
    assert_eq!(
        refused.message(),
        "package `languages` lists `fr`, which the project does not list; its languages are \
         en, zh-CN"
    );
    assert!(!root.join("out/web.lpk").exists(), "nothing is written");

    // The list is English first, each language spelled as the tables' file names spell it.
    for (list, why) in [
        ("[zh-CN, en]", "`languages` starts with en"),
        (
            "[en, zh-Hans]",
            "`languages` lists `zh-Hans`: write `zh-CN`",
        ),
        ("[en, zh_CN]", "`languages` lists `zh_CN`: write `zh-CN`"),
    ] {
        let refused = Package::from_text(&format!("{WEB}languages = {list}\n")).unwrap_err();
        assert!(refused.starts_with("5:1: "), "{refused}");
        assert!(refused.contains(why), "{refused}");
    }
    let package = Package::from_text(&format!("{WEB}languages = [en, zh-CN]\n")).unwrap();
    assert_eq!(package.languages, ["en", "zh-CN"]);
}

#[test]
fn the_packed_game_offers_only_the_package_s_languages() {
    let package = format!("{WEB}languages = [en, zh-CN]\n");
    let root = root("offers", &package, &TABLES);
    let (pack, _) = cook(&mut app(&root, PROJECT), &root);
    assert_eq!(listed(&pack).as_deref(), Some("[en, zh-CN]"));

    // The game on the pack alone: the languages its tables are in, and their text.
    luna_i18n::testing::set_system_languages(&["en-US"]);
    let mut game = App::new();
    game.add_module(SceneModule).unwrap();
    let nowhere = concat!(env!("CARGO_TARGET_TMPDIR"), "/no-such-project");
    let assets = AssetsModule::new(nowhere)
        .with_project(text(&pack, "project.luna"))
        .with_packs(vec![pack]);
    game.add_module(assets).unwrap();
    game.add_module(luna_i18n::I18nModule::default()).unwrap();
    assert_eq!(luna_i18n::languages(&game.registry), ["en", "zh-CN"]);
    let start = |game: &App| luna_i18n::text(&game.registry, "menu.start", Default::default());
    assert_eq!(start(&game), "Start");
    luna_i18n::set_language(&mut game.registry, "zh-CN").unwrap();
    game.update();
    assert_eq!(start(&game), "你好");
    luna_i18n::set_language(&mut game.registry, "fr").unwrap();
    game.update();
    assert_eq!(start(&game), "Start", "French was not packed");
}
