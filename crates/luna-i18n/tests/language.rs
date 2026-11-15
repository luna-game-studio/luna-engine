//! Which language a game shows: the player's at load, a written setting from the next frame,
//! and the tables an agent saved while it runs.

mod common;

use std::sync::{Arc, Mutex};

use common::*;
use luna_app::{App, Module, ModuleContext, ModuleError, ModuleManifest};
use luna_ecs::{Registry, Stage};
use luna_i18n::{I18N, I18nModule, I18nSettings, LanguageChanged, language, languages};
use luna_scene::{AssetsModule, SceneModule};

const FILES: [(&str, &str); 2] = [
    (
        "strings/en.strings.toml",
        "[menu.start]\ntext = \"Start\"\n",
    ),
    (
        "strings/zh-CN.strings.toml",
        "[menu.start]\ntext = \"开始\"\nsource = \"87e8621085cbb69a\"\n",
    ),
];

/// A module that keeps the active language its load saw, and the one each `PreUpdate` sees.
struct Witness(Arc<Mutex<Vec<String>>>);

impl Module for Witness {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new("test.witness", "1.0.0")
    }
    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        let seen = self.0.clone();
        seen.lock().unwrap().push(language(ctx.registry()));
        ctx.add_system(Stage::PreUpdate, "test.witness", move |w| {
            seen.lock().unwrap().push(language(w));
        });
        Ok(())
    }
}

/// An App over a project holding [`FILES`], the system's languages `system`.
fn app_for(test: &str, system: &[&str]) -> App {
    let root = project(test, &FILES);
    luna_i18n::testing::set_system_languages(system);
    let mut app = App::new();
    app.add_module(SceneModule).unwrap();
    app.add_module(AssetsModule::new(root.to_str().unwrap()))
        .unwrap();
    app.add_module(I18nModule::default()).unwrap();
    app
}

/// The `LanguageChanged` events after `cursor`, as `(from, to)`.
fn changes(registry: &Registry, cursor: &mut luna_ecs::EventCursor) -> Vec<(String, String)> {
    let name = |b: &[u8]| {
        let s = u32::from_le_bytes(b.try_into().unwrap());
        registry
            .symbol_name(luna_ecs::Symbol(s))
            .unwrap()
            .to_string()
    };
    let events = registry.read_events(cursor).unwrap();
    events
        .map(|e| (name(&e.record[0..4]), name(&e.record[4..8])))
        .collect()
}

fn cursor(registry: &Registry) -> luna_ecs::EventCursor {
    let id = registry.channel_id(<LanguageChanged as luna_ecs::Component>::NAME);
    registry.channel_cursor(id.unwrap())
}

#[test]
fn the_first_system_language_that_reaches_a_listed_one_is_chosen_at_load() {
    let mut app = app_for("system", &["fr-FR", "zh-CN"]);
    assert_eq!(language(&app.registry), "zh-CN");
    let seen = Arc::new(Mutex::new(Vec::new()));
    app.add_module(Witness(seen.clone())).unwrap();
    assert_eq!(
        *seen.lock().unwrap(),
        ["zh-CN"],
        "a later module loads in it"
    );

    let app = app_for("system-english", &["en-GB", "zh-CN"]);
    assert_eq!(language(&app.registry), "en", "en-GB reaches English");
    let app = app_for("system-none", &["fr-FR", "zh-TW"]);
    assert_eq!(language(&app.registry), "en");
}

#[test]
fn without_a_project_list_the_languages_are_english_and_every_table_language() {
    let mut app = app_for("list", &["ja-JP"]);
    let root = project("list-module", &[]);
    let ja = "[game.hud.title]\ntext = \"HUD\"\nsource = \"0\"\n";
    write(&root, &[("strings/ja.strings.toml", ja)]);
    let files = vec![root.join("strings/ja.strings.toml")];
    app.add_module(Tables {
        name: "game.hud",
        files,
    })
    .unwrap();
    assert_eq!(languages(&app.registry), ["en", "ja", "zh-CN"]);
    assert_eq!(language(&app.registry), "ja");

    luna_i18n::set_languages(&mut app.registry, &["en", "zh-CN"]);
    app.update();
    assert_eq!(languages(&app.registry), ["en", "zh-CN"]);
    assert_eq!(language(&app.registry), "en", "ja is no longer listed");
}

#[test]
fn a_written_setting_switches_in_first_and_sends_language_changed() {
    let mut app = app_for("setting", &["en-US"]);
    let seen = Arc::new(Mutex::new(Vec::new()));
    app.add_module(Witness(seen.clone())).unwrap();
    let mut events = cursor(&app.registry);
    luna_i18n::set_language(&mut app.registry, "zh-CN").unwrap();
    assert_eq!(language(&app.registry), "en", "until the next First");
    assert_eq!(text(&app.registry, "menu.start"), "Start");
    app.update();
    assert_eq!(*seen.lock().unwrap(), ["en", "zh-CN"], "PreUpdate sees it");
    assert_eq!(text(&app.registry, "menu.start"), "开始");
    let changed = changes(&app.registry, &mut events);
    assert_eq!(changed, [("en".to_string(), "zh-CN".to_string())]);
    app.update();
    assert!(changes(&app.registry, &mut events).is_empty(), "once");
}

#[test]
fn a_posix_setting_is_logged_and_the_language_stays() {
    let mut app = app_for("posix-setting", &["en-US"]);
    let mut events = cursor(&app.registry);
    let posix = app.registry.intern("zh_CN").0;
    let e = app.registry.find_singleton(I18N).unwrap();
    start_log();
    app.registry.insert(e, (I18nSettings { language: posix },));
    app.update();
    app.update();
    assert_eq!(
        logged(),
        ["luna.i18n: I18nSettings.language: write the language as a BCP 47 tag: zh-CN"]
    );
    assert_eq!(language(&app.registry), "en");
    assert!(changes(&app.registry, &mut events).is_empty());
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_saved_table_in_the_active_chain_reloads_and_sends_language_changed_from_and_to_equal() {
    let root = project("watch", &FILES);
    let mut app = app(&root);
    let assets = app.registry.find_singleton(luna_scene::ASSETS).unwrap();
    app.registry
        .get_mut::<luna_scene::AssetSettings>(assets)
        .unwrap()
        .watch_ms = 1;
    switch(&mut app, "zh-CN");
    let mut events = cursor(&app.registry);
    let saved = "[menu.start]\ntext = \"开始游戏\"\nsource = \"87e8621085cbb69a\"\n";
    write(&root, &[("strings/zh-CN.strings.toml", saved)]);
    std::thread::sleep(std::time::Duration::from_millis(5));
    app.update();
    app.update();
    assert_eq!(text(&app.registry, "menu.start"), "开始游戏");
    let changed = changes(&app.registry, &mut events);
    assert_eq!(changed, [("zh-CN".to_string(), "zh-CN".to_string())]);

    // A table outside the chain is read without an event.
    let ja = "[menu.start]\ntext = \"スタート\"\nsource = \"87e8621085cbb69a\"\n";
    write(&root, &[("strings/ja.strings.toml", ja)]);
    std::thread::sleep(std::time::Duration::from_millis(5));
    app.update();
    app.update();
    assert!(changes(&app.registry, &mut events).is_empty());
    switch(&mut app, "ja");
    assert_eq!(text(&app.registry, "menu.start"), "スタート");
}

#[test]
fn fonts_are_named_for_a_language_or_a_script_and_a_key_that_is_neither_is_refused() {
    let mut w = Registry::new();
    let [a, b, c] = [(); 3].map(|_| w.spawn_empty());
    luna_i18n::set_languages(&mut w, &["en", "zh-CN", "zh-TW"]);
    luna_i18n::set_fonts(&mut w, "zh-cn", &[a, b]).unwrap();
    luna_i18n::set_fonts(&mut w, "Hani", &[c]).unwrap();
    // Naming a key again replaces its fonts.
    luna_i18n::set_fonts(&mut w, "zh-CN", &[b]).unwrap();
    let blob = luna_app::state_blob(&w, I18N, luna_i18n::FONTS_BLOB).unwrap();
    let records: Vec<(u64, &str, [u8; 4])> = (blob.as_chunks::<16>().0.iter())
        .map(|r| {
            let symbol = u32::from_le_bytes(r[8..12].try_into().unwrap());
            let language = match symbol {
                0 => "",
                s => w.symbol_name(luna_ecs::Symbol(s)).unwrap(),
            };
            let entity = u64::from_le_bytes(r[..8].try_into().unwrap());
            (entity, language, r[12..].try_into().unwrap())
        })
        .collect();
    assert_eq!(
        records,
        [(c.to_bits(), "", *b"Hani"), (b.to_bits(), "zh-CN", [0; 4])]
    );
    let refused = luna_i18n::set_fonts(&mut w, "zh_CN", &[a]).unwrap_err();
    assert_eq!(refused.0, "write the language as a BCP 47 tag: zh-CN");
    let refused = luna_i18n::set_fonts(&mut w, "Hans", &[a]).unwrap_err();
    assert!(refused.0.contains("`zh-CN`"), "{refused}");
}

#[test]
fn a_font_key_is_a_script_text_is_found_in_or_a_listed_language() {
    use luna_i18n::{FontKey, font_key};
    let listed = ["en", "zh-CN", "zh-TW"];
    assert_eq!(font_key("Hani", &listed), Ok(FontKey::Script(*b"Hani")));
    assert_eq!(font_key("thai", &listed), Ok(FontKey::Script(*b"Thai")));
    assert_eq!(
        font_key("zh-tw", &listed),
        Ok(FontKey::Language("zh-TW".into()))
    );
    // ISO 15924 codes for a writing system, which no character's script is.
    let refused = |key: &str| font_key(key, &listed).unwrap_err().0;
    assert_eq!(
        refused("Hans"),
        "`Hans` is not a script text is found in; write the script `Hani`, or the language \
         `zh-CN`"
    );
    assert!(refused("Hant").ends_with("`Hani`, or the language `zh-TW`"));
    assert!(refused("Jpan").ends_with("`Hani`, `Hira` and `Kana`, or the language `ja`"));
    assert!(refused("Kore").ends_with("`Hang` and `Hani`, or the language `ko`"));
    assert!(refused("Qaac").ends_with("write `Copt`"), "an alias");
    assert!(refused("Abcd").contains("such as `Hani`"));
    // A language must be one the game lists, so it is ordered by the list.
    assert_eq!(
        refused("zh-Hans"),
        "`zh-Hans` is not a language the game lists; write `zh-CN`, which it falls back to"
    );
    assert_eq!(
        refused("fr"),
        "`fr` is not a language the game lists (en, zh-CN, zh-TW)"
    );
}

#[test]
fn the_i18n_module_documents_everything_it_registers() {
    let make = || app(&project("documented", &FILES));
    luna_app::testing::check_docs(make, I18N).unwrap();
}
