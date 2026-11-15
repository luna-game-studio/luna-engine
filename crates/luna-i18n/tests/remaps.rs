//! `[assets]` in a translation: the assets a language shows in place of others, written for
//! `luna.assets` on every switch, and the checks that keep them to imports of one importer.

mod common;

use common::*;
use luna_i18n::testing::{check_remaps, check_strings};

const TITLE: &str = "7n6g68cgg2";
const TITLE_ZH: &str = "4kq1v0d2xe";
const LOGO: &str = "w84e430t70";
const LOGO_ZH: &str = "2jcsb9g1a3";
const THEME: &str = "e4k62kd2pa";
const MENU: &str = "6x7v05xdyj";

fn bits(id: &str) -> u64 {
    luna_data::AssetId::parse(id).unwrap().bits()
}

/// A source and its description, which names its id and importer.
fn source(path: &str, id: &str, importer: &str) -> [(String, String); 2] {
    [
        (path.to_string(), "pixels".to_string()),
        (
            format!("{path}.import.toml"),
            format!("[import]\nid = \"{id}\"\nimporter = \"{importer}\"\n"),
        ),
    ]
}

/// A project with two textures and their Chinese versions, a sound, a scene and `tables`.
fn remap_project(test: &str, tables: &[(&str, &str)]) -> std::path::PathBuf {
    let mut files: Vec<(String, String)> = [
        source("textures/title.png", TITLE, "game.image"),
        source("textures/title.zh-CN.png", TITLE_ZH, "game.image"),
        source("textures/logo.png", LOGO, "game.image"),
        source("textures/logo.zh-CN.png", LOGO_ZH, "game.image"),
        source("sounds/theme.ogg", THEME, "game.sound"),
    ]
    .into_iter()
    .flatten()
    .collect();
    files.push((
        "scenes/menu.scene.toml".into(),
        format!("[scene]\nid = \"{MENU}\"\n"),
    ));
    files.extend(tables.iter().map(|(p, t)| (p.to_string(), t.to_string())));
    let files: Vec<(&str, &str)> = files.iter().map(|(p, t)| (&p[..], &t[..])).collect();
    project(&format!("remaps-{test}"), &files)
}

const EN: &str = "[menu.start]\ntext = \"Start\"\n";

/// The remaps blob on `luna.assets`' singleton, as (asset, shown instead) pairs.
fn remaps(app: &luna_app::App) -> Vec<(u64, u64)> {
    let blob = luna_app::state_blob(&app.registry, luna_scene::ASSETS, luna_scene::REMAPS_BLOB);
    let records = blob.unwrap_or_default().as_chunks::<16>().0.iter();
    let word = |b: &[u8]| u64::from_le_bytes(b.try_into().unwrap());
    records.map(|r| (word(&r[..8]), word(&r[8..]))).collect()
}

#[test]
fn the_active_language_s_remaps_are_written_sorted_on_every_switch() {
    // The logo's pair comes first and names its assets by path only.
    let zh = format!(
        "[assets]\n\"@textures/logo.png\" = \"@textures/logo.zh-CN.png\"\n\
         \"@textures/title.png#{TITLE}\" = \"@textures/title.zh-CN.png#{TITLE_ZH}\"\n"
    );
    let en = format!("{EN}\n[assets]\n\"@textures/title.png#{TITLE}\" = \"@textures/logo.png\"\n");
    let tables = [
        ("strings/en.strings.toml", en.as_str()),
        ("strings/zh-CN.strings.toml", zh.as_str()),
    ];
    let mut app = app(&remap_project("sorted", &tables));
    assert!(bits(TITLE) < bits(LOGO));
    assert_eq!(remaps(&app), [], "English shows its own assets");

    switch(&mut app, "zh-CN");
    let chinese = [(bits(TITLE), bits(TITLE_ZH)), (bits(LOGO), bits(LOGO_ZH))];
    assert_eq!(remaps(&app), chinese, "sorted by the asset's own id");

    switch(&mut app, "en");
    assert_eq!(remaps(&app), []);
    switch(&mut app, "zh-SG");
    assert_eq!(remaps(&app), chinese, "zh-SG shows zh-CN and its assets");
}

#[test]
fn assets_in_english_fail_the_check() {
    let en = format!(
        "{EN}\n[assets]\n\"@textures/title.png#{TITLE}\" = \"@textures/title.zh-CN.png#{TITLE_ZH}\"\n"
    );
    let root = remap_project("english", &[("strings/en.strings.toml", &en)]);
    let why = format!(
        "5:1: English shows its own assets; remap @textures/title.png#{TITLE} in a translation"
    );
    let file = root.join("strings/en.strings.toml").display().to_string();
    assert_eq!(
        check_strings(root.join("strings"), "").unwrap_err(),
        [format!("{file}:{why}")]
    );

    let app = app(&root);
    assert_eq!(
        check_remaps(&app.registry),
        [format!("strings/en.strings.toml:{why}")]
    );
}

#[test]
fn a_remap_between_two_importers_or_to_a_non_import_fails_the_check_with_its_position() {
    let zh = format!(
        "[assets]\n\"@textures/title.png#{TITLE}\" = \"@sounds/theme.ogg#{THEME}\"\n\
         \"@textures/logo.png\" = \"@scenes/menu.scene.toml#{MENU}\"\n\
         \"@scenes/menu.scene.toml\" = \"@textures/logo.zh-CN.png\"\n"
    );
    let tables = [
        ("strings/en.strings.toml", EN),
        ("strings/zh-CN.strings.toml", zh.as_str()),
    ];
    let app = app(&remap_project("importers", &tables));
    let at = "strings/zh-CN.strings.toml";
    assert_eq!(
        check_remaps(&app.registry),
        [
            format!(
                "{at}:2:1: sounds/theme.ogg is imported by game.sound, textures/title.png by game.image"
            ),
            format!(
                "{at}:3:1: scenes/menu.scene.toml is no import but a scene; [assets] shows one import in place of another"
            ),
            format!(
                "{at}:4:1: scenes/menu.scene.toml is no import but a scene; [assets] shows one import in place of another"
            ),
        ]
    );
}

#[test]
fn a_remap_reference_that_resolves_to_nothing_fails_the_check() {
    let zh = format!(
        "[assets]\n\"@textures/gone.png\" = \"@textures/title.png#{TITLE}\"\n\
         \"@textures/title.png#{TITLE}\" = \"@textures/title.zh-CN.png#4nqfxpn5nv\"\n\
         \"textures/logo.png\" = \"@textures/logo.zh-CN.png\"\n"
    );
    let tables = [
        ("strings/en.strings.toml", EN),
        ("strings/zh-CN.strings.toml", zh.as_str()),
    ];
    let mut app = app(&remap_project("nothing", &tables));
    let at = "strings/zh-CN.strings.toml";
    assert_eq!(
        check_remaps(&app.registry),
        [
            format!("{at}:2:1: @textures/gone.png names no asset of the project"),
            format!("{at}:3:1: @textures/title.zh-CN.png#4nqfxpn5nv names no asset of the project"),
            format!("{at}:4:1: textures/logo.png is no asset reference; write @path#id"),
        ]
    );

    switch(&mut app, "zh-CN");
    assert_eq!(
        remaps(&app),
        [],
        "a pair that resolves to nothing is left out"
    );
}

#[test]
fn the_runtime_leaves_out_every_pair_the_check_refuses() {
    let zh = format!(
        "[assets]\n\"@scenes/menu.scene.toml#{MENU}\" = \"@textures/title.zh-CN.png#{TITLE_ZH}\"\n\
         \"@textures/title.png#{TITLE}\" = \"@sounds/theme.ogg#{THEME}\"\n\
         \"@textures/logo.png#{LOGO}\" = \"@textures/logo.zh-CN.png#{LOGO_ZH}\"\n"
    );
    let tables = [
        ("strings/en.strings.toml", EN),
        ("strings/zh-CN.strings.toml", zh.as_str()),
    ];
    let mut app = app(&remap_project("refused", &tables));
    switch(&mut app, "zh-CN");
    assert_eq!(remaps(&app), [(bits(LOGO), bits(LOGO_ZH))]);
    assert_eq!(check_remaps(&app.registry).len(), 2);
}

#[test]
fn a_remap_to_an_asset_that_is_itself_remapped_fails_the_check_and_is_left_out() {
    let zh = format!(
        "[assets]\n\"@textures/title.png#{TITLE}\" = \"@textures/logo.png#{LOGO}\"\n\
         \"@textures/logo.png#{LOGO}\" = \"@textures/logo.zh-CN.png#{LOGO_ZH}\"\n"
    );
    let tables = [
        ("strings/en.strings.toml", EN),
        ("strings/zh-CN.strings.toml", zh.as_str()),
    ];
    let mut app = app(&remap_project("chain", &tables));
    assert_eq!(
        check_remaps(&app.registry),
        [format!(
            "strings/zh-CN.strings.toml:2:1: textures/logo.png is remapped too, to \
             textures/logo.zh-CN.png; name that asset here"
        )]
    );
    switch(&mut app, "zh-CN");
    assert_eq!(remaps(&app), [(bits(LOGO), bits(LOGO_ZH))]);
}

#[test]
fn asset_check_reports_the_remaps_the_check_refuses_with_their_positions() {
    let zh = format!("[assets]\n\"@textures/gone.png\" = \"@textures/title.png#{TITLE}\"\n");
    let tables = [
        ("strings/en.strings.toml", EN),
        ("strings/zh-CN.strings.toml", zh.as_str()),
    ];
    let mut app = app(&remap_project("asset-check", &tables));
    let out = app.invoke("asset.check", serde_json::json!({})).unwrap();
    assert_eq!(
        out["errors"],
        serde_json::json!([{
            "path": "strings/zh-CN.strings.toml",
            "line": 2,
            "col": 1,
            "message": "@textures/gone.png names no asset of the project",
        }])
    );
}

#[test]
fn a_target_added_to_the_project_is_shown_once_the_index_has_it() {
    let zh = "[assets]\n\"@textures/title.png\" = \"@textures/title.fr.png\"\n";
    let tables = [
        ("strings/en.strings.toml", EN),
        ("strings/zh-CN.strings.toml", zh),
    ];
    let root = remap_project("added", &tables);
    let mut app = app(&root);
    switch(&mut app, "zh-CN");
    assert_eq!(remaps(&app), []);

    let [source, description] = source("textures/title.fr.png", "4nqfxpn5nv", "game.image");
    write(
        &root,
        &[(&source.0, &source.1), (&description.0, &description.1)],
    );
    app.invoke("asset.check", serde_json::json!({})).unwrap();
    app.update();
    assert_eq!(remaps(&app), [(bits(TITLE), bits("4nqfxpn5nv"))]);
}

#[test]
fn i18n_check_reports_a_bad_remap_with_its_position() {
    let zh = format!("[assets]\n\"@textures/gone.png\" = \"@textures/title.png#{TITLE}\"\n");
    let tables = [
        ("strings/en.strings.toml", EN),
        ("strings/zh-CN.strings.toml", zh.as_str()),
    ];
    let mut app = app(&remap_project("i18n-check", &tables));
    let out = app.invoke("i18n.check", serde_json::json!({})).unwrap();
    assert_eq!(out["ok"], false);
    assert_eq!(
        out["problems"],
        serde_json::json!([{
            "at": "strings/zh-CN.strings.toml:2:1",
            "message": "@textures/gone.png names no asset of the project",
        }])
    );
    let other = serde_json::json!({ "language": "fr" });
    assert_eq!(
        app.invoke("i18n.check", other).unwrap()["ok"],
        true,
        "not asked for"
    );
}
