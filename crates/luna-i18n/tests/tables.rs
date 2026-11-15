//! String tables: where they come from, how ids are read, and which language a message shows.

mod common;

use common::*;

const EN: &str = r#"
[menu.start]
text = "Start"
description = "The main menu's first button."

[menu.quit]
text = "Quit"
description = "The main menu's last button."
"#;

const ZH: &str = r#"
[menu.start]
text = "开始"
source = "87e8621085cbb69a"
"#;

fn menu(test: &str) -> luna_app::App {
    app_with(
        test,
        &[
            ("strings/en.strings.toml", EN),
            ("strings/zh-CN.strings.toml", ZH),
        ],
    )
}

#[test]
fn a_plain_message_resolves_in_the_active_language() {
    let mut app = menu("plain");
    assert_eq!(text(&app.registry, "menu.start"), "Start");
    switch(&mut app, "zh-CN");
    assert_eq!(text(&app.registry, "menu.start"), "开始");
}

#[test]
fn a_message_missing_in_chinese_shows_its_english() {
    let mut app = menu("missing");
    switch(&mut app, "zh-CN");
    assert_eq!(text(&app.registry, "menu.start"), "开始");
    assert_eq!(text(&app.registry, "menu.quit"), "Quit");
}

#[test]
fn a_key_english_lacks_shows_the_key_and_logs_once() {
    let app = menu("no-key");
    start_log();
    assert_eq!(text(&app.registry, "menu.strat"), "menu.strat");
    assert_eq!(text(&app.registry, "menu.strat"), "menu.strat");
    assert_eq!(
        logged(),
        ["luna.i18n: no message \"menu.strat\"; nearest: menu.start"]
    );
}

#[test]
fn traditional_chinese_falls_back_to_english_never_to_simplified() {
    let mut app = menu("traditional");
    for tag in ["zh-TW", "zh-HK", "zh-Hant"] {
        switch(&mut app, tag);
        assert_eq!(luna_i18n::language(&app.registry), "en", "{tag}");
        assert_eq!(text(&app.registry, "menu.start"), "Start", "{tag}");
    }
}

#[test]
fn zh_zh_hans_zh_sg_and_zh_hans_cn_reach_zh_cn() {
    let mut app = menu("simplified");
    for tag in ["zh", "zh-Hans", "zh-SG", "zh-Hans-CN", "zh-CN"] {
        switch(&mut app, "en");
        switch(&mut app, tag);
        assert_eq!(luna_i18n::language(&app.registry), "zh-CN", "{tag}");
        assert_eq!(text(&app.registry, "menu.start"), "开始", "{tag}");
    }
}

#[test]
fn a_posix_tag_is_refused_naming_its_bcp47_form() {
    let root = project(
        "posix",
        &[
            ("strings/en.strings.toml", EN),
            ("strings/zh_CN.strings.toml", ZH),
        ],
    );
    start_log();
    let mut app = app(&root);
    assert_eq!(
        logged(),
        ["luna.i18n: strings/zh_CN.strings.toml: write the language as zh-CN"]
    );
    let refused = luna_i18n::set_language(&mut app.registry, "zh_CN").unwrap_err();
    assert_eq!(
        refused.to_string(),
        "write the language as a BCP 47 tag: zh-CN"
    );
    assert_eq!(luna_i18n::languages(&app.registry), ["en"]);
}

#[test]
fn a_table_named_zh_or_zh_hans_is_refused_naming_zh_cn() {
    for tag in ["zh", "zh-Hans", "zh-cn"] {
        let file = format!("strings/{tag}.strings.toml");
        let root = project(
            &format!("spelling-{tag}"),
            &[("strings/en.strings.toml", EN), (&file, ZH)],
        );
        start_log();
        let app = app(&root);
        assert_eq!(
            logged(),
            [format!("luna.i18n: {file}: write the language as zh-CN")]
        );
        assert_eq!(luna_i18n::languages(&app.registry), ["en"], "{tag}");
    }
}

/// Adds static module `name` whose tables are `files` below `root`.
fn add_tables(
    app: &mut luna_app::App,
    root: &std::path::Path,
    name: &'static str,
    files: &[(&str, &str)],
) {
    write(root, files);
    let files = files.iter().map(|(p, _)| root.join(p)).collect();
    app.add_module(Tables { name, files }).unwrap();
}

#[test]
fn a_project_id_replaces_the_same_module_id() {
    let root = project(
        "replace",
        &[(
            "strings/en.strings.toml",
            "[game.hud.title]\ntext = \"Heads-up\"\n",
        )],
    );
    let mut app = app(&root);
    let hud = "[game.hud.title]\ntext = \"HUD\"\n\n[game.hud.ammo]\ntext = \"Ammo\"\n";
    add_tables(
        &mut app,
        &root,
        "game.hud",
        &[("hud/strings/en.strings.toml", hud)],
    );
    assert_eq!(text(&app.registry, "game.hud.title"), "Heads-up");
    assert_eq!(text(&app.registry, "game.hud.ammo"), "Ammo");
}

#[test]
fn a_module_id_outside_its_prefix_is_refused_with_its_position() {
    let root = project("prefix", &[]);
    let mut app = app(&root);
    let hud = "[game.hud.title]\ntext = \"HUD\"\n\n[menu.start]\ntext = \"Start\"\n";
    start_log();
    add_tables(
        &mut app,
        &root,
        "game.hud",
        &[("hud/strings/en.strings.toml", hud)],
    );
    let file = root.join("hud/strings/en.strings.toml");
    assert_eq!(
        logged(),
        [format!(
            "luna.i18n: {}:4:1: game.hud's ids start with game.hud.; this one is menu.start",
            file.display()
        )]
    );
    assert_eq!(text(&app.registry, "game.hud.title"), "HUD");
    assert_eq!(text(&app.registry, "menu.start"), "menu.start");
}

#[test]
fn ids_nest_through_dotted_headers_and_a_quoted_dotted_header_is_refused() {
    let en = r#"[menu]
text = "Menu"

[menu.start]
text = "Start"
options.sound = { text = "Sound" }

["hud.keys"]
text = "Keys"
"#;
    start_log();
    let app = app_with("nest", &[("strings/en.strings.toml", en)]);
    assert_eq!(
        logged(),
        [
            "luna.i18n: strings/en.strings.toml:8:1: [\"hud.keys\"] is one key with dots in it; \
          write [hud.keys]"
        ]
    );
    assert_eq!(text(&app.registry, "menu"), "Menu");
    assert_eq!(text(&app.registry, "menu.start"), "Start");
    assert_eq!(text(&app.registry, "menu.start.options.sound"), "Sound");
    assert_eq!(text(&app.registry, "hud.keys"), "hud.keys");
}

#[test]
fn a_translation_whose_source_is_not_the_english_hash_is_shown_and_counted_stale() {
    // The English of the design's table of `source` values, `menu.start` changed after its
    // translation was made.
    let en = r#"
[menu.start]
text = "Begin"

[hud.keys]
one = "You found {count} key."
other = "You found {count} keys."

[demo.dialog.drop_spheres]
one = "Drop {count} more sphere into the scene?"
other = "Drop {count} more spheres into the scene?"

[ui.dialog.ok]
text = "OK"

[ui.progress.percent]
text = "{value}%"
"#;
    let zh = r#"
[menu.start]
text = "开始"
source = "87e8621085cbb69a"

[hud.keys]
other = "你找到了 {count} 把钥匙。"
source = "fccfa08c64f60f96"

[demo.dialog.drop_spheres]
other = "再往场景里投放 {count} 个球体？"
source = "90c472418f4eb77c"

[ui.dialog.ok]
text = "确定"
source = "923910ae231f594f"

[ui.progress.percent]
text = "{value}%"
source = "37a2bc9172b6fd67"
"#;
    let files = [
        ("strings/en.strings.toml", en),
        ("strings/zh-CN.strings.toml", zh),
    ];
    let mut app = app_with("stale", &files);
    switch(&mut app, "zh-CN");
    assert_eq!(text(&app.registry, "menu.start"), "开始");
    let begin = luna_data::toml::parse("text = \"Begin\"").unwrap().hash64();
    let report = luna_i18n::testing::report(&app.registry);
    assert_eq!(
        report.languages,
        [luna_i18n::testing::LanguageReport {
            module: "project".into(),
            language: "zh-CN".into(),
            missing: vec![],
            stale: vec![luna_i18n::testing::Behind {
                id: "menu.start".into(),
                source: format!("{begin:016x}"),
            }],
        }]
    );
}

#[test]
fn a_static_module_table_embedded_as_json_is_read() {
    use luna_app::{Module, StringsFile};
    use luna_test_i18n_module::TablesModule;
    for file in TablesModule.strings() {
        let StringsFile::Embedded(path, json) = file else {
            panic!("a static module embeds its tables");
        };
        assert!(path.ends_with(".strings.toml"), "{path}");
        assert!(json.starts_with('{'), "{path} is embedded as JSON: {json}");
    }
    let mut app = app_with("static", &[]);
    app.add_module(TablesModule).unwrap();
    assert_eq!(text(&app.registry, "test.i18n.greeting"), "Hello");
    switch(&mut app, "zh-CN");
    assert_eq!(text(&app.registry, "test.i18n.greeting"), "你好");
}

#[test]
fn the_project_tables_are_read_from_the_root_and_from_a_mounted_pack() {
    use luna_scene::{AssetsModule, Pack, PackEntry, SceneModule, write_pack};
    let root = project("pack", &[("strings/en.strings.toml", EN)]);
    let zh = r#"{"menu":{"start":{"source":"87e8621085cbb69a","text":"开始"}}}"#;
    let pack = write_pack(vec![PackEntry {
        id: 0,
        kind: "raw".into(),
        path: "strings/zh-CN.strings.json".into(),
        data: zh.as_bytes().to_vec(),
    }]);
    luna_i18n::testing::set_system_languages(&["en-US"]);
    let mut app = luna_app::App::new();
    app.add_module(SceneModule).unwrap();
    let assets = AssetsModule::new(root.to_str().unwrap());
    app.add_module(assets.with_packs(vec![Pack::read(pack).unwrap()]))
        .unwrap();
    app.add_module(luna_i18n::I18nModule::default()).unwrap();
    assert_eq!(luna_i18n::languages(&app.registry), ["en", "zh-CN"]);
    assert_eq!(text(&app.registry, "menu.quit"), "Quit");
    switch(&mut app, "zh-CN");
    assert_eq!(text(&app.registry, "menu.start"), "开始");
}

/// A script module named `game.hud`, as a pack's game loads it: its files in memory, its
/// tables in the pack.
struct PackedScript;

impl luna_app::Module for PackedScript {
    fn manifest(&self) -> luna_app::ModuleManifest {
        let mut m = luna_app::ModuleManifest::new("game.hud", "1.0.0");
        m.build = luna_app::Build::Script;
        m
    }
    fn load(&mut self, _: &mut luna_app::ModuleContext) -> Result<(), luna_app::ModuleError> {
        Ok(())
    }
}

#[test]
fn a_script_module_s_tables_are_read_from_its_directory_of_the_pack() {
    use luna_scene::{AssetsModule, Pack, PackEntry, SceneModule, write_pack};
    let root = project("script-pack", &[]);
    let entry = |path: &str, json: &str| PackEntry {
        id: 0,
        kind: "strings".into(),
        path: path.into(),
        data: json.as_bytes().to_vec(),
    };
    let pack = write_pack(vec![
        entry(
            "strings/game.hud/en.strings.json",
            r#"{"game":{"hud":{"keys":{"text":"Keys"}}}}"#,
        ),
        entry(
            "strings/game.hud/zh-CN.strings.json",
            r#"{"game":{"hud":{"keys":{"text":"钥匙"}}}}"#,
        ),
        entry(
            "strings/game.other/en.strings.json",
            r#"{"game":{"other":{"keys":{"text":"Other"}}}}"#,
        ),
    ]);
    luna_i18n::testing::set_system_languages(&["en-US"]);
    let mut app = luna_app::App::new();
    app.add_module(SceneModule).unwrap();
    let assets = AssetsModule::new(root.to_str().unwrap());
    app.add_module(assets.with_packs(vec![Pack::read(pack).unwrap()]))
        .unwrap();
    app.add_module(luna_i18n::I18nModule::default()).unwrap();
    assert_eq!(
        luna_i18n::languages(&app.registry),
        ["en"],
        "nothing reads them yet"
    );
    app.add_module(PackedScript).unwrap();
    assert_eq!(luna_i18n::languages(&app.registry), ["en", "zh-CN"]);
    assert_eq!(text(&app.registry, "game.hud.keys"), "Keys");
    assert_eq!(text(&app.registry, "game.other.keys"), "game.other.keys");
    switch(&mut app, "zh-CN");
    assert_eq!(text(&app.registry, "game.hud.keys"), "钥匙");
}
