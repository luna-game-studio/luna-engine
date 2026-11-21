//! A package's languages: its pack carries their string tables as JSON, and the language fonts
//! cut to the characters those tables hold.
#![cfg(not(target_arch = "wasm32"))]

use std::path::{Path, PathBuf};

use luna_app::{App, Module, ModuleContext, ModuleError, ModuleManifest, StringsFile};
use luna_scene::{AssetsModule, Pack, Package, SceneModule};
use serde_json::{Value, json};

const WEB: &str =
    "[package]\nplatform = \"web\"\nprofile = \"release\"\noutput = \"out/web.lpk\"\n";

const PROJECT: &str = "[project]\nname = \"Game\"\nlanguages = [\"en\", \"zh-CN\", \"fr\"]\n\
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
    ("strings/en.strings", EN.as_bytes()),
    ("strings/zh-CN.strings", ZH.as_bytes()),
    ("strings/fr.strings", FR.as_bytes()),
];

/// A fresh project root named after `test` holding `files` and `package` as
/// `packages/web.package`.
fn root(test: &str, package: &str, files: &[(&str, &[u8])]) -> PathBuf {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("cook-languages-{test}"));
    let _ = std::fs::remove_dir_all(&root);
    let package = [("packages/web.package", package.as_bytes())];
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
    let project = luna_data::toml::parse(text).unwrap();
    let assets = AssetsModule::new(root.to_str().unwrap()).with_project(project);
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

/// The pack's project, `luna.json`.
fn packed_project(pack: &Pack) -> Value {
    serde_json::from_str(&text(pack, "luna.json")).unwrap()
}

/// The `languages` the pack's project lists, as JSON.
fn listed(pack: &Pack) -> Option<String> {
    let languages = &packed_project(pack)["project"]["languages"];
    (!languages.is_null()).then(|| languages.to_string())
}

#[test]
fn a_package_packs_the_tables_of_its_languages_as_sorted_json_without_descriptions() {
    let hud = "[game.hud.title]\ntext = \"Keys\"\ndescription = \"Above the count.\"\n";
    let mut files = TABLES.to_vec();
    files.extend([
        (
            "modules/hud/luna.module",
            &b"[module]\nname = \"game.hud\"\nversion = \"0.1.0\"\n"[..],
        ),
        ("modules/hud/strings/en.strings", hud.as_bytes()),
        ("modules/hud/strings/fr.strings", hud.as_bytes()),
    ]);
    let package = format!("{WEB}languages = [\"en\", \"zh-CN\"]\n");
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
    let paths: Vec<&str> = pack.entries().map(|e| e.path).collect();
    assert!(
        !paths.iter().any(|p| {
            p.ends_with(".strings")
                || p.ends_with(".docs")
                || p.ends_with(".module")
                || p.ends_with(".project")
        }),
        "{paths:?}"
    );
    assert_eq!(
        out["languages"],
        json!([
            { "language": "en", "messages": 3 },
            { "language": "zh-CN", "messages": 2 },
        ]),
        "the messages packed per language"
    );

    // A table that does not parse fails the cook at its line.
    std::fs::write(root.join("strings/zh-CN.strings"), "[menu.start\n").unwrap();
    let refused = app.invoke("asset.pack", json!({ "package": "web" }));
    let message = refused.unwrap_err().message();
    assert!(message.starts_with("strings/zh-CN.strings:1:"), "{message}");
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
    assert_eq!(listed(&pack).as_deref(), Some(r#"["en","zh-CN","fr"]"#));

    // What a tag would change is fixed as cooked: the web package's languages and fonts.
    let tagged = format!(
        "{PROJECT}\n[project.when.web]\nlanguages = [\"en\", \"fr\"]\n\n[project.when.native]\n\
         languages = [\"en\", \"zh-CN\"]\n"
    );
    let (pack, _) = cook(&mut app(&root, &tagged), &root);
    assert_eq!(paths(&pack, "strings/"), [all[0], all[1]]);
    let packed = text(&pack, "luna.json");
    assert_eq!(packed.matches("languages").count(), 1, "{packed}");
    assert_eq!(listed(&pack).as_deref(), Some(r#"["en","fr"]"#));

    // The project lists two of the three tables it has.
    let project = "[project]\nname = \"Game\"\nlanguages = [\"en\", \"fr\"]\n";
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
    let package = format!("{WEB}languages = [\"en\", \"fr\"]\n");
    let root = root("not-listed", &package, &TABLES);
    let project = "[project]\nname = \"Game\"\nlanguages = [\"en\", \"zh-CN\"]\n";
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
        ("[\"zh-CN\", \"en\"]", "`languages` starts with en"),
        (
            "[\"en\", \"zh-Hans\"]",
            "`languages` lists `zh-Hans`: write `zh-CN`",
        ),
        (
            "[\"en\", \"zh_CN\"]",
            "`languages` lists `zh_CN`: write `zh-CN`",
        ),
        (
            "[\"en\", \"fr\", \"zh-CN\", \"fr\"]",
            "`languages` lists `fr` twice",
        ),
    ] {
        let refused = Package::from_text(&format!("{WEB}languages = {list}\n")).unwrap_err();
        assert!(refused.starts_with("5:1: "), "{refused}");
        assert!(refused.contains(why), "{refused}");
    }
    let package = Package::from_text(&format!("{WEB}languages = [\"en\", \"zh-CN\"]\n")).unwrap();
    assert_eq!(package.languages, ["en", "zh-CN"]);
}

// `世你好界` and nothing else.
const CJK: &[u8] = include_bytes!("../../luna-text/tests/fonts/cjk_subset.ttf");
const INTER: &[u8] = include_bytes!("../../luna-text/tests/fonts/Inter_Regular.woff2");
const CFF: &[u8] = include_bytes!("../../luna-text/tests/fonts/inter_subset.otf");

const HELLO: &str = "[menu.start]\ntext = \"你好\"\n";

/// A project of English and Chinese with `fonts` as its `[fonts]` lines.
fn project(fonts: &str) -> String {
    format!(
        "[project]\nname = \"Game\"\nlanguages = [\"en\", \"zh-CN\", \"fr\"]\n\n[fonts]\n{fonts}"
    )
}

/// The files of a project with the three fonts, English, French, and `zh` as its Chinese.
fn files(zh: &'static str) -> Vec<(&'static str, &'static [u8])> {
    vec![
        ("strings/en.strings", EN.as_bytes()),
        ("strings/fr.strings", FR.as_bytes()),
        ("strings/zh-CN.strings", zh.as_bytes()),
        ("fonts/cjk.ttf", CJK),
        ("fonts/inter.woff2", INTER),
        ("fonts/cff.otf", CFF),
    ]
}

/// The font file the pack carries for `path`: what a game on the pack loads.
fn packed_font(pack: &Pack, path: &str) -> Vec<u8> {
    let mut game = App::new();
    game.add_module(SceneModule).unwrap();
    let nowhere = concat!(env!("CARGO_TARGET_TMPDIR"), "/no-such-project");
    let assets = AssetsModule::new(nowhere).with_packs(vec![pack.clone()]);
    game.add_module(assets).unwrap();
    game.add_module(luna_ui::UiModule::default()).unwrap();
    let font = luna_scene::load_path(&mut game.registry, path).unwrap();
    let data = game.registry.blob_id("luna-ui::font_data").unwrap();
    game.registry.blob(font, data).unwrap().to_vec()
}

/// Which of `chars` the font file has a glyph for.
fn has(font: &[u8], chars: &str) -> String {
    let mut db = luna_text::FontDb::new();
    let id = db.load(font.to_vec()).unwrap()[0];
    chars
        .chars()
        .filter(|&c| db.glyph_index(id, c) != 0)
        .collect()
}

/// A static module whose Chinese table says `界`.
struct Ui;

impl Module for Ui {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new("game.ui", "1.0.0")
    }
    fn load(&mut self, _: &mut ModuleContext) -> Result<(), ModuleError> {
        Ok(())
    }
    fn strings(&self) -> Vec<StringsFile> {
        let table = |path, json| StringsFile::Embedded(path, json);
        vec![
            table(
                "strings/zh-CN.strings",
                r#"{"game":{"ui":{"ok":{"text":"界"}}}}"#,
            ),
            table(
                "strings/fr.strings",
                r#"{"game":{"ui":{"ok":{"text":"世"}}}}"#,
            ),
        ]
    }
}

#[test]
fn a_language_font_is_packed_cut_to_every_packed_table_s_characters_and_the_base_set() {
    let package = format!("{WEB}languages = [\"en\", \"zh-CN\"]\n");
    let mut files = files(HELLO);
    files.extend([
        (
            "modules/hud/luna.module",
            &b"[module]\nname = \"game.hud\"\nversion = \"0.1.0\"\n"[..],
        ),
        (
            "modules/hud/strings/en.strings",
            "[game.hud.title]\ntext = \"Naïve\"\n".as_bytes(),
        ),
    ]);
    let root = root("cut", &package, &files);
    let text = project("zh-CN = [\"@fonts/cjk.ttf\", \"@fonts/inter.woff2\"]\n")
        .replace("[fonts]", "module_dirs = [\"modules\"]\n\n[fonts]");
    let mut app = app(&root, &text);
    app.add_module(Ui).unwrap();
    let (pack, out) = cook(&mut app, &root);

    // The project's Chinese and a static module's; `世` is in a table of a language left out.
    let cjk = packed_font(&pack, "fonts/cjk.ttf");
    assert_eq!(has(&cjk, "世你好界"), "你好界");
    assert!(cjk.len() < CJK.len(), "{} bytes", cjk.len());
    // English's letters, the `ï` of a module's table beside its manifest, the base set's `~`,
    // quotes, ellipsis, dash and the bullet a password field draws, and no `é` of French or
    // `ß` of no table.
    let inter = packed_font(&pack, "fonts/inter.woff2");
    assert_eq!(has(&inter, "Skyï~“”…—•éß"), "Skyï~“”…—•");
    assert!(inter.len() < 40_000, "{} bytes", inter.len());

    let fonts = out["fonts"].as_array().unwrap();
    let report = |i: usize| (&fonts[i]["key"], &fonts[i]["font"], &fonts[i]["kept"]);
    assert_eq!(fonts.len(), 2, "{fonts:?}");
    assert_eq!(fonts[0]["whole"], false);
    assert_eq!(
        report(0),
        (&json!("zh-CN"), &json!("fonts/cjk.ttf"), &json!(3))
    );
    assert_eq!(report(1).1, "fonts/inter.woff2");
    // Both were asked for the same characters: ASCII, CJK punctuation, full-width forms,
    // seven marks, four characters the engine draws by itself, `你好界`, and what luna.ui's
    // own tables say.
    let asked =
        |i: usize| fonts[i]["kept"].as_u64().unwrap() + fonts[i]["lacking"].as_u64().unwrap();
    assert_eq!(asked(0), asked(1));
    assert!(asked(0) >= 95 + 64 + 94 + 7 + 4 + 3, "{}", asked(0));
    assert!(fonts[1]["kept"].as_u64() > Some(95), "{fonts:?}");

    // The packed game names the fonts, so it loads and holds them.
    assert_eq!(
        packed_project(&pack)["fonts"],
        json!({ "zh-CN": ["@fonts/cjk.ttf", "@fonts/inter.woff2"] })
    );
}

#[test]
fn woff2_sources_are_decoded_before_they_are_cut() {
    // A script's fonts ship with every package, cut as a language's are.
    let root = root("woff2", WEB, &files(HELLO));
    let (pack, _) = cook(
        &mut app(&root, &project("Latn = [\"@fonts/inter.woff2\"]\n")),
        &root,
    );
    let inter = packed_font(&pack, "fonts/inter.woff2");
    assert_eq!(&INTER[..4], b"wOF2");
    assert_eq!(inter[..4], [0, 1, 0, 0], "an uncompressed font file");
    assert_eq!(has(&inter, "Départß"), "Départ");
}

#[test]
fn a_cut_is_cached_per_character_set() {
    let root = root("cached", WEB, &files(HELLO));
    let mut app = app(&root, &project("zh-CN = [\"@fonts/cjk.ttf\"]\n"));
    let (pack, out) = cook(&mut app, &root);
    assert_eq!(out["imported"], json!(["fonts/cjk.ttf"]));
    assert_eq!(
        has(&packed_font(&pack, "fonts/cjk.ttf"), "世你好界"),
        "你好"
    );

    let (_, out) = cook(&mut app, &root);
    assert_eq!(out["imported"], json!([]), "the same characters: no cut");

    let more = "[menu.start]\ntext = \"你好世\"\n";
    std::fs::write(root.join("strings/zh-CN.strings"), more).unwrap();
    let (pack, out) = cook(&mut app, &root);
    assert_eq!(out["imported"], json!(["fonts/cjk.ttf"]), "one more");
    assert_eq!(
        has(&packed_font(&pack, "fonts/cjk.ttf"), "世你好界"),
        "世你好"
    );

    // The whole font a game in development imports is cached beside the cut one: neither
    // import runs again for the other's sake.
    let import = |app: &mut App| {
        let out = app.invoke("asset.import", json!({ "path": "fonts/cjk.ttf" }));
        out.unwrap()["cached"].clone()
    };
    let project = project("zh-CN = [\"@fonts/cjk.ttf\"]\n");
    let mut later = self::app(&root, &project);
    assert_eq!(import(&mut later), true, "the whole font, from the cache");
    let (_, out) = cook(&mut later, &root);
    assert_eq!(out["imported"], json!([]), "the cut font, from the cache");
    assert_eq!(import(&mut self::app(&root, &project)), true);
}

#[test]
fn a_font_marked_full_is_packed_whole() {
    let root = root("full", WEB, &files(HELLO));
    let text = project(
        "zh-CN = { fonts = [\"@fonts/cjk.ttf\"], full = true }\nLatn = [\"@fonts/inter.woff2\"]\n",
    );
    let (pack, out) = cook(&mut app(&root, &text), &root);
    assert_eq!(packed_font(&pack, "fonts/cjk.ttf"), CJK);
    assert_eq!(
        out["fonts"][1],
        json!({ "key": "zh-CN", "font": "fonts/cjk.ttf", "whole": true, "kept": 0, "lacking": 0 })
    );
    let cut = &out["fonts"][0];
    assert_eq!(
        (&cut["font"], &cut["whole"]),
        (&json!("fonts/inter.woff2"), &json!(false))
    );

    // Whole under one key is whole, whatever another key says.
    let text = project(
        "zh-CN = { fonts = [\"@fonts/cjk.ttf\"], full = true }\nHani = [\"@fonts/cjk.ttf\"]\n",
    );
    let (pack, _) = cook(&mut app(&root, &text), &root);
    assert_eq!(packed_font(&pack, "fonts/cjk.ttf"), CJK);
}

#[test]
fn a_package_fonts_entry_replaces_the_project_s_for_its_key() {
    let package =
        format!("{WEB}\n[fonts]\nzh-cn = {{ fonts = [\"@fonts/sc.ttf\"], full = true }}\n");
    let mut files = files(HELLO);
    files.push(("fonts/sc.ttf", CJK));
    let root = root("override", &package, &files);
    let text = project("zh-CN = [\"@fonts/cjk.ttf\"]\nLatn = [\"@fonts/inter.woff2\"]\n");
    let (pack, _) = cook(&mut app(&root, &text), &root);
    assert_eq!(
        packed_font(&pack, "fonts/sc.ttf"),
        CJK,
        "the package's, whole"
    );
    assert!(pack.get_path("fonts/cjk.ttf").is_none(), "the project's");
    let inter = packed_font(&pack, "fonts/inter.woff2");
    assert_eq!(inter[..4], [0, 1, 0, 0], "a key the package leaves alone");
    assert_eq!(
        packed_project(&pack)["fonts"],
        json!({
            "Latn": ["@fonts/inter.woff2"],
            "zh-CN": { "fonts": ["@fonts/sc.ttf"], "full": true },
        })
    );

    // A language the package leaves out takes its fonts with it.
    let package = format!("{WEB}languages = [\"en\", \"fr\"]\n");
    std::fs::write(root.join("packages/web.package"), package).unwrap();
    let (pack, _) = cook(&mut app(&root, &text), &root);
    assert!(pack.get_path("fonts/cjk.ttf").is_none());
    assert_eq!(
        packed_project(&pack)["fonts"],
        json!({ "Latn": ["@fonts/inter.woff2"] })
    );

    // A package names fonts for its own languages only.
    let package =
        format!("{WEB}languages = [\"en\", \"fr\"]\n\n[fonts]\nzh-CN = [\"@fonts/sc.ttf\"]\n");
    std::fs::write(root.join("packages/web.package"), package).unwrap();
    let refused = app(&root, &text).invoke("asset.pack", json!({ "package": "web" }));
    assert_eq!(
        refused.unwrap_err().message(),
        "package `[fonts]` names `zh-CN`, which is not one of the languages it packs: en, fr"
    );
}

#[test]
fn characters_no_language_font_has_are_reported_per_language_and_message() {
    let zh = "[menu.start]\ntext = \"你好 OK\"\n\n[menu.render]\none = \"渲染你\"\n\
              other = \"渲染好 {count}\"\n";
    let root = root("lacking", WEB, &files(zh));
    // Chinese draws with two fonts; nothing is named for English or French.
    let text = project("zh-CN = [\"@fonts/cjk.ttf\", \"@fonts/inter.woff2\"]\n");
    let (_, out) = cook(&mut app(&root, &text), &root);
    let lacking = out["lacking"].as_array().unwrap();
    let of = |prefix: &str| -> Vec<&Value> {
        let starts = |l: &&Value| l["message"].as_str().unwrap().starts_with(prefix);
        lacking.iter().filter(starts).collect()
    };
    assert_eq!(
        of("menu."),
        [&json!({ "language": "zh-CN", "message": "menu.render", "characters": "渲染" })],
        "what neither font has; `OK` is in the second"
    );
    // The tables compiled into luna.ui are Chinese text of the game too.
    let copy = json!({ "language": "zh-CN", "message": "ui.edit.copy", "characters": "复制" });
    assert!(of("ui.").contains(&&copy), "{lacking:?}");
    assert_eq!(of("menu.").len() + of("ui.").len(), lacking.len());
    let cjk = &out["fonts"][0];
    assert_eq!(
        (&cjk["font"], &cjk["kept"]),
        (&json!("fonts/cjk.ttf"), &json!(2))
    );

    // With the Chinese font alone the Latin letters are in no font; a placeholder, a tag and
    // a space are not text a font lacks, and a doubled brace is one brace.
    let zh = "[menu.start]\ntext = \"你好 OK\"\n\n[menu.count]\n\
              other = \"[b]世界[/b] {count} [color=red]{{你}}[/color]\"\n";
    std::fs::write(root.join("strings/zh-CN.strings"), zh).unwrap();
    let text = project("zh-CN = [\"@fonts/cjk.ttf\"]\n");
    let (_, out) = cook(&mut app(&root, &text), &root);
    let lacking: Vec<&Value> = (out["lacking"].as_array().unwrap().iter())
        .filter(|l| l["message"].as_str().unwrap().starts_with("menu."))
        .collect();
    assert_eq!(
        lacking,
        [
            &json!({ "language": "zh-CN", "message": "menu.start", "characters": "OK" }),
            &json!({ "language": "zh-CN", "message": "menu.count", "characters": "{}" }),
        ]
    );
}

#[test]
fn a_cut_font_keeps_what_is_drawn_beside_the_tables_text() {
    // Nothing in a table: a scene's own text, capitals of what a table writes in small
    // letters, what a language's numbers are written with, and the pseudo-locale's letters.
    let scene = "[scene]\nid = \"4nqfxpn5nv\"\nTransform = {}\n\n[[entity]]\nname = \"世\"\n\
                 Transform = {}\n";
    let package = format!("{WEB}include = [\"@scenes/ui.scene#4nqfxpn5nv\"]\n");
    let mut files = files(HELLO);
    files.push(("scenes/ui.scene", scene.as_bytes()));
    let root = root("beside", &package, &files);
    let text = project("Hani = [\"@fonts/cjk.ttf\"]\nLatn = [\"@fonts/inter.woff2\"]\n").replace(
        r#"["en", "zh-CN", "fr"]"#,
        r#"["en", "zh-CN", "fr", "en-XA"]"#,
    );
    let mut app = app(&root, &text);
    app.add_module(luna_i18n::I18nModule::default()).unwrap();
    let (pack, _) = cook(&mut app, &root);
    let cjk = packed_font(&pack, "fonts/cjk.ttf");
    assert_eq!(
        has(&cjk, "世你好界"),
        "世你好",
        "the scene names an entity 世"
    );
    let inter = packed_font(&pack, "fonts/inter.woff2");
    // French writes `Départ`, and 1 234 567,5 with narrow no-break spaces.
    assert_eq!(has(&inter, "éÉ\u{202f}ŠÀ«»ß"), "éÉ\u{202f}ŠÀ«»");

    // Without luna.i18n nothing formats a number or shows the pseudo-locale.
    let (pack, _) = cook(&mut self::app(&root, &text), &root);
    let inter = packed_font(&pack, "fonts/inter.woff2");
    assert_eq!(has(&inter, "éÉ\u{202f}Š«"), "éÉ");
}

#[test]
fn fonts_a_packed_game_could_not_load_fail_the_cook() {
    let refused = |package: &str, fonts: &str| {
        let root = root("unloadable", package, &files(HELLO));
        let mut app = app(&root, &project(fonts));
        let refused = app.invoke("asset.pack", json!({ "package": "web" }));
        refused.unwrap_err().message()
    };
    // A field the project's reader does not know.
    assert_eq!(
        refused(
            WEB,
            "zh-CN = { fonts = [\"@fonts/cjk.ttf\"], ful = true }\n"
        ),
        "luna.project:6:39: `zh-CN` takes `fonts` and `full`, not `ful`"
    );
    assert_eq!(
        refused(
            WEB,
            "zh-CN = { fonts = [\"@fonts/cjk.ttf\"], full = \"yes\" }\n"
        ),
        "luna.project:6:1: `zh-CN` takes an array of font references ([\"@fonts/…\"]) or a table \
         of `fonts` and `full`"
    );
    let package =
        format!("{WEB}\n[fonts]\nzh-CN = {{ fonts = [\"@fonts/cjk.ttf\"], cut = false }}\n");
    assert_eq!(
        refused(&package, "Latn = [\"@fonts/inter.woff2\"]\n"),
        "packages/web.package:7:39: `zh-CN` takes `fonts` and `full`, not `cut`"
    );
    // A font the package leaves out.
    let package = format!("{WEB}exclude_paths = [\"fonts/c*\"]\n");
    assert_eq!(
        refused(&package, "zh-CN = [\"@fonts/cjk.ttf\"]\n"),
        "`fonts/cjk.ttf` of `[fonts]` is left out by `exclude_paths`; the packed game could \
         not load it"
    );

    // What reads the project when the game starts is asked about the one the cook wrote.
    let root = root("unreadable", WEB, &files(HELLO));
    let mut app = app(&root, &project("zh-CN = [\"@fonts/cjk.ttf\"]\n"));
    luna_scene::check_packed_project(&app.registry, |file, tags| {
        let fonts = &file.to_json()["fonts"];
        assert_eq!(*fonts, json!({ "zh-CN": ["@fonts/cjk.ttf"] }));
        assert_eq!(tags, ["web", "release"]);
        Err("6:1: no".into())
    });
    let refused = app.invoke("asset.pack", json!({ "package": "web" }));
    assert_eq!(
        refused.unwrap_err().message(),
        "the packed luna.json would not open: 6:1: no"
    );
    assert!(!root.join("out/web.lpk").exists(), "nothing is written");
}

#[test]
fn a_cff_font_in_a_cut_language_fails_the_cook() {
    let root = root("cff", WEB, &files(HELLO));
    let mut cut = app(&root, &project("zh-CN = [\"@fonts/cff.otf\"]\n"));
    let refused = cut
        .invoke("asset.pack", json!({ "package": "web" }))
        .unwrap_err();
    assert_eq!(
        refused.message(),
        "fonts/cff.otf: CFF outlines cannot be cut yet; use a TrueType build of the font or \
         keep it whole (full = true)"
    );
    let text = project("zh-CN = { fonts = [\"@fonts/cff.otf\"], full = true }\n");
    let (pack, _) = cook(&mut app(&root, &text), &root);
    assert_eq!(packed_font(&pack, "fonts/cff.otf"), CFF);
}

#[test]
fn a_collection_of_faces_in_a_cut_language_fails_the_cook() {
    let pair: &[u8] = include_bytes!("../../luna-text/tests/fonts/pair.ttc");
    let mut files = files(HELLO);
    files.push(("fonts/pair.ttc", pair));
    let root = root("collection", WEB, &files);
    let mut cut = app(&root, &project("zh-CN = [\"@fonts/pair.ttc\"]\n"));
    let refused = cut
        .invoke("asset.pack", json!({ "package": "web" }))
        .unwrap_err();
    assert_eq!(
        refused.message(),
        "fonts/pair.ttc: a collection of 2 faces cannot be cut, which would keep one of them; \
         keep it whole (full = true)"
    );
    let text = project("zh-CN = { fonts = [\"@fonts/pair.ttc\"], full = true }\n");
    let (pack, _) = cook(&mut app(&root, &text), &root);
    assert_eq!(packed_font(&pack, "fonts/pair.ttc"), pair);
}
