//! Fonts named per language or script: every listed language's fonts serve the characters a
//! text's own fonts lack, the active language's first, and they are held from the start, so a
//! switch loads none. Null backends; the residency test moves the clock of `luna.resource`.
#![cfg(not(target_arch = "wasm32"))]

use std::path::PathBuf;

use luna_app::{Module, ModuleContext, ModuleError, ModuleManifest, StringsFile};
use luna_ecs::Entity;
use luna_i18n::{I18nModule, msg};
use luna_resource::{ResourceModule, advance_clock};
use luna_scene::{ASSETS, Asset, AssetSettings, AssetsModule, SceneModule};
use luna_ui::testing::UiTestApp;
use luna_ui::text::*;
use luna_ui::*;
use serde_json::json;

/// 你好世界, from Droid Sans Fallback.
const CJK: &[u8] = include_bytes!("../../luna-text/tests/fonts/cjk_subset.ttf");
/// 简体中文, from Noto Sans CJK SC.
const NAME: &[u8] = include_bytes!("../../luna-text/tests/fonts/cjk_sc_subset.otf");
const INTER: &[u8] = include_bytes!("../../luna-text/tests/fonts/Inter_Regular.woff2");

/// The module `demo`: `demo.hello` reads 你好 in both Chinese scripts.
struct Demo;

impl Module for Demo {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new("demo", "1.0.0")
    }
    fn load(&mut self, _: &mut ModuleContext) -> Result<(), ModuleError> {
        Ok(())
    }
    fn strings(&self) -> Vec<StringsFile> {
        vec![
            StringsFile::Embedded(
                "strings/en.strings.json",
                r#"{"demo": {"hello": {"text": "Hello"}}}"#,
            ),
            StringsFile::Embedded(
                "strings/zh-Hans.strings.json",
                r#"{"demo": {"hello": {"text": "你好"}}}"#,
            ),
            StringsFile::Embedded(
                "strings/zh-Hant.strings.json",
                r#"{"demo": {"hello": {"text": "你好"}}}"#,
            ),
        ]
    }
}

/// The UI harness with `luna.i18n` listing `languages`, in English.
fn ui(languages: &[&str]) -> UiTestApp {
    luna_i18n::testing::set_system_languages(&["en-US"]);
    let mut ui = UiTestApp::new();
    ui.app.add_module(I18nModule::default()).unwrap();
    ui.app.add_module(Demo).unwrap();
    luna_i18n::set_languages(ui.registry(), languages);
    ui
}

/// Asks for `tag` and runs the frame that switches to it.
fn switch(ui: &mut UiTestApp, tag: &str) {
    luna_i18n::set_language(ui.registry(), tag).unwrap();
    ui.step();
    assert_eq!(luna_i18n::language(ui.registry()), tag);
}

/// A label showing `text` in `font`, or in the theme's font; both at the settings' size.
fn label(ui: &mut UiTestApp, text: impl Into<luna_i18n::Text>, font: Option<Entity>) -> Entity {
    let e = ui.spawn("label", ui.root);
    text::set_text(ui.registry(), e, text);
    let settings = ui.registry().spawn((UiLabelSettings {
        font,
        ..UiLabelSettings::default()
    },));
    ui.get_mut::<UiLabel>(e).settings = Some(settings);
    e
}

fn width(ui: &UiTestApp, e: Entity) -> f32 {
    ui.size(e)[0]
}

/// Two faces with the same characters: the second spaces its glyphs 8 px apart, so a label
/// drawn in it is 8 px wider per glyph after the first.
fn two_faces(ui: &mut UiTestApp) -> [Entity; 2] {
    let [a, b] = [(); 2].map(|_| spawn_font(ui.registry(), CJK.to_vec()));
    ui.get_mut::<UiFont>(b).spacing = [8.0, 0.0, 0.0, 0.0];
    [a, b]
}

#[test]
fn chinese_text_draws_with_the_language_font_without_hex_boxes() {
    let mut ui = ui(&["en", "zh-Hans"]);
    let font = spawn_font(ui.registry(), CJK.to_vec());
    let shown = label(&mut ui, "你好世界", None);
    let in_font = label(&mut ui, "你好世界", Some(font));
    ui.step();
    let boxes = width(&ui, shown);

    luna_i18n::set_fonts(ui.registry(), "zh-Hans", &[font]).unwrap();
    switch(&mut ui, "zh-Hans");
    assert_ne!(width(&ui, shown), boxes, "glyphs instead of hex boxes");
    assert_eq!(width(&ui, shown), width(&ui, in_font));
}

#[test]
fn a_switch_loads_no_font() {
    let mut ui = ui(&["en", "zh-Hans", "zh-Hant"]);
    let [hans, hant] = two_faces(&mut ui);
    luna_i18n::set_fonts(ui.registry(), "zh-Hans", &[hans]).unwrap();
    luna_i18n::set_fonts(ui.registry(), "zh-Hant", &[hant]).unwrap();
    label(&mut ui, msg("demo.hello"), None);
    label(&mut ui, "你好世界", None);
    ui.step();
    let loaded = text::font_loads(ui.registry()).unwrap();
    for tag in ["zh-Hans", "zh-Hant", "en", "zh-Hant"] {
        switch(&mut ui, tag);
        assert_eq!(
            text::font_loads(ui.registry()),
            Some(loaded),
            "switching to {tag}"
        );
    }
}

#[test]
fn listed_language_fonts_stay_loaded_while_no_label_uses_them() {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("ui-i18n-fonts-held");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let mut ui = ui(&["en", "zh-Hans"]);
    ui.app.add_module(ResourceModule::default()).unwrap();
    ui.app.add_module(SceneModule).unwrap();
    let assets = AssetsModule::new(root.to_str().unwrap());
    ui.app.add_module(assets).unwrap();
    ui.app.add_module(UiImportModule).unwrap();
    let s = ui.app.registry.find_singleton(ASSETS).unwrap();
    ui.get_mut::<AssetSettings>(s).watch_ms = 0;
    let import = |ui: &mut UiTestApp, path: &str, bytes: &[u8]| {
        std::fs::write(root.join(path), bytes).unwrap();
        let out = ui.app.invoke("asset.import", json!({ "path": path }));
        Entity::from_bits(out.unwrap()["asset"].as_u64().unwrap()).unwrap()
    };
    let chinese = import(&mut ui, "cjk.ttf", CJK);
    let han = import(&mut ui, "han.ttf", CJK);
    let unused = import(&mut ui, "inter.woff2", INTER);
    luna_i18n::set_fonts(ui.registry(), "zh-Hans", &[chinese]).unwrap();
    luna_i18n::set_fonts(ui.registry(), "Hani", &[han]).unwrap();

    // Each sweep after the idle time unloads the imports nothing uses.
    for _ in 0..2 {
        advance_clock(&ui.app.registry, 11_000);
        ui.step();
    }
    let state = |ui: &UiTestApp, e: Entity| ui.get::<Asset>(e).state;
    assert_eq!(state(&ui, chinese), Asset::READY);
    assert_eq!(state(&ui, han), Asset::READY);
    assert_eq!(state(&ui, unused), Asset::UNLOADED, "a font nothing names");
}

#[test]
fn the_active_language_face_wins_for_a_character_two_language_fonts_share() {
    let mut ui = ui(&["en", "zh-Hans", "zh-Hant"]);
    let faces = two_faces(&mut ui);
    luna_i18n::set_fonts(ui.registry(), "zh-Hans", &[faces[0]]).unwrap();
    luna_i18n::set_fonts(ui.registry(), "zh-Hant", &[faces[1]]).unwrap();
    let [hans, hant] = faces.map(|f| label(&mut ui, "你好", Some(f)));
    ui.step();
    assert_ne!(width(&ui, hans), width(&ui, hant));

    switch(&mut ui, "zh-Hant");
    let shown = label(&mut ui, "你好", None);
    ui.step();
    assert_eq!(width(&ui, shown), width(&ui, hant), "the Traditional face");
    switch(&mut ui, "zh-Hans");
    let shown = label(&mut ui, "你好", None);
    ui.step();
    assert_eq!(width(&ui, shown), width(&ui, hans), "the Simplified face");
}

#[test]
fn a_switch_redraws_text_that_stays_in_the_new_language_face() {
    let mut ui = ui(&["en", "zh-Hans", "zh-Hant"]);
    let faces = two_faces(&mut ui);
    luna_i18n::set_fonts(ui.registry(), "zh-Hans", &[faces[0]]).unwrap();
    luna_i18n::set_fonts(ui.registry(), "zh-Hant", &[faces[1]]).unwrap();
    let [hans, hant] = faces.map(|f| label(&mut ui, "你好", Some(f)));
    // A message whose text both languages share, and text written as is.
    let bound = label(&mut ui, msg("demo.hello"), None);
    let plain = label(&mut ui, "你好", None);
    switch(&mut ui, "zh-Hans");
    assert_eq!(text::shown(ui.registry(), bound), "你好");
    assert_eq!(width(&ui, bound), width(&ui, hans));
    assert_eq!(width(&ui, plain), width(&ui, hans));

    switch(&mut ui, "zh-Hant");
    assert_eq!(text::shown(ui.registry(), bound), "你好");
    assert_eq!(width(&ui, bound), width(&ui, hant), "the bound label");
    assert_eq!(width(&ui, plain), width(&ui, hant), "the plain label");
}

#[test]
fn another_listed_language_font_draws_a_name_in_its_script() {
    let mut ui = ui(&["en", "zh-Hans"]);
    let font = spawn_font(ui.registry(), NAME.to_vec());
    // A language menu's entry in an English game.
    let name = label(&mut ui, "简体中文", None);
    let in_font = label(&mut ui, "简体中文", Some(font));
    ui.step();
    let boxes = width(&ui, name);

    luna_i18n::set_fonts(ui.registry(), "zh-Hans", &[font]).unwrap();
    ui.step();
    assert_eq!(luna_i18n::language(ui.registry()), "en");
    assert_ne!(width(&ui, name), boxes, "glyphs instead of hex boxes");
    assert_eq!(width(&ui, name), width(&ui, in_font));
}

#[test]
fn a_script_key_joins_that_script_s_fallbacks() {
    let mut ui = ui(&["en"]);
    // 你 is in the font named for Han, 简 in a font pack for Han.
    let named = spawn_font(ui.registry(), CJK.to_vec());
    let pack = spawn_font(ui.registry(), NAME.to_vec());
    set_scripts(ui.registry(), pack, &[*b"Hani"]);
    let reference = spawn_font(ui.registry(), CJK.to_vec());
    set_fallbacks(ui.registry(), reference, &[pack]);
    let shown = label(&mut ui, "你简", None);
    let in_both = label(&mut ui, "你简", Some(reference));
    ui.step();
    let one_box = width(&ui, shown);

    luna_i18n::set_fonts(ui.registry(), "Hani", &[named]).unwrap();
    ui.step();
    assert_ne!(width(&ui, shown), one_box, "a glyph instead of a hex box");
    assert_eq!(width(&ui, shown), width(&ui, in_both));
}

#[test]
fn a_language_named_with_no_fonts_stops_serving_its_text() {
    let mut ui = ui(&["en", "zh-Hans"]);
    let font = spawn_font(ui.registry(), CJK.to_vec());
    let shown = label(&mut ui, "你好", None);
    ui.step();
    let boxes = width(&ui, shown);
    luna_i18n::set_fonts(ui.registry(), "zh-Hans", &[font]).unwrap();
    ui.step();
    assert_ne!(width(&ui, shown), boxes);

    luna_i18n::set_fonts(ui.registry(), "zh-Hans", &[]).unwrap();
    ui.step();
    assert_eq!(width(&ui, shown), boxes, "hex boxes again");
}
