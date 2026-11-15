//! The window title as a message: given a key, it shows the active language and follows a
//! switch; `platform.get` reads what is shown.

use luna_app::{App, Module, ModuleContext, ModuleError, ModuleManifest, StringsFile};
use luna_i18n::{I18nModule, args, msg};
use luna_platform_module::PlatformModule;
use serde_json::json;

const EN: &str = r#"{"demo": {
    "title": {"text": "luna demo"},
    "scene": {"text": "luna demo: {scene}"}
}}"#;

const ZH: &str = r#"{"demo": {
    "title": {"text": "luna 演示"},
    "scene": {"text": "luna 演示：{scene}"}
}}"#;

/// The module `demo`, whose tables hold the titles.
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
            StringsFile::Embedded("strings/en.strings.json", EN),
            StringsFile::Embedded("strings/zh-CN.strings.json", ZH),
        ]
    }
}

fn app() -> App {
    luna_i18n::testing::set_system_languages(&["en-US"]);
    let mut app = App::new();
    app.add_module(PlatformModule).unwrap();
    app.add_module(I18nModule::default()).unwrap();
    app.add_module(Demo).unwrap();
    app
}

fn switch(app: &mut App, tag: &str) {
    luna_i18n::set_language(&mut app.registry, tag).unwrap();
    app.update();
}

fn title(app: &mut App) -> String {
    let info = app.invoke("platform.get", json!({})).unwrap();
    info["title"].as_str().unwrap().to_string()
}

#[test]
fn a_title_given_a_key_follows_the_language() {
    let mut app = app();
    luna_platform_module::set_title(&app.registry, msg("demo.title"));
    assert_eq!(title(&mut app), "luna demo");
    switch(&mut app, "zh-CN");
    assert_eq!(title(&mut app), "luna 演示");

    // Through the capability, with arguments.
    let out = app
        .invoke(
            "platform.title.set",
            json!({ "key": "demo.scene", "args": { "scene": "level 1" } }),
        )
        .unwrap();
    assert_eq!(out, json!({ "title": "luna 演示：level 1" }));
    switch(&mut app, "en");
    assert_eq!(title(&mut app), "luna demo: level 1");

    // Plain text is shown as written and stays.
    luna_platform_module::set_title(&app.registry, "my game");
    switch(&mut app, "zh-CN");
    assert_eq!(title(&mut app), "my game");
    for bad in [
        json!({ "title": "a", "key": "demo.title" }),
        json!({}),
        json!({ "title": "a", "args": {} }),
        json!({ "key": "demo.scene", "args": true }),
        json!({ "key": "demo.scene", "args": null }),
        json!({ "key": "demo.scene", "args": { "scene": true } }),
        json!({ "key": "demo.scene", "args": { "scene": null } }),
        json!({ "key": "demo.scene", "args": { "scene": { "name": "x" } } }),
        json!({ "key": 3 }),
    ] {
        let err = app.invoke("platform.title.set", bad.clone()).unwrap_err();
        assert_eq!(err.status(), luna_abi::status::INVALID, "{bad}: {err:?}");
    }
    assert_eq!(title(&mut app), "my game", "a refused call changes nothing");
}

#[test]
fn platform_get_returns_the_shown_title() {
    let mut app = app();
    assert_eq!(title(&mut app), luna_platform::DEFAULT_TITLE);
    let out = app
        .invoke("platform.title.set", json!({ "title": "luna demo" }))
        .unwrap();
    assert_eq!(out, json!({ "title": "luna demo" }));
    assert_eq!(title(&mut app), "luna demo");
    luna_platform_module::set_title(&app.registry, msg("demo.scene").with(args! { scene: "a" }));
    assert_eq!(title(&mut app), "luna demo: a");
}

#[test]
fn i18n_check_names_a_title_key_english_lacks() {
    let mut app = app();
    let title = msg("demo.titel").with(args! { scene: msg("demo.scen") });
    luna_platform_module::set_title(&app.registry, title);
    let out = app.invoke("i18n.check", json!({})).unwrap();
    let title: Vec<_> = (out["problems"].as_array().unwrap().iter())
        .filter(|p| p["at"] == "window title")
        .collect();
    assert_eq!(
        json!(title),
        json!([
            { "at": "window title", "message": "no message \"demo.titel\"; nearest: demo.title" },
            { "at": "window title", "message": "no message \"demo.scen\"; nearest: demo.scene" },
        ]),
        "{out:#}"
    );
}

#[test]
fn a_title_follows_its_table_edited_while_the_game_runs() {
    let root = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("platform-title-table");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("strings")).unwrap();
    let table = |t: &str| format!("[demo.title]\ntext = \"{t}\"\n");
    std::fs::write(root.join("strings/en.strings.toml"), table("luna demo")).unwrap();
    luna_i18n::testing::set_system_languages(&["en-US"]);
    let mut app = App::new();
    app.add_module(PlatformModule).unwrap();
    app.add_module(luna_scene::SceneModule).unwrap();
    app.add_module(luna_scene::AssetsModule::new(root.to_str().unwrap()))
        .unwrap();
    let assets = app.registry.find_singleton(luna_scene::ASSETS).unwrap();
    let settings = app.registry.get_mut::<luna_scene::AssetSettings>(assets);
    settings.unwrap().watch_ms = 1;
    app.add_module(I18nModule::default()).unwrap();
    luna_platform_module::set_title(&app.registry, msg("demo.title"));
    app.update();
    assert_eq!(title(&mut app), "luna demo");
    std::fs::write(root.join("strings/en.strings.toml"), table("luna showcase")).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(5));
    app.update();
    app.update();
    assert_eq!(title(&mut app), "luna showcase");
}

#[test]
fn a_title_set_before_the_window_opens_shows_on_it_and_follows_the_language() {
    // A game sets its title while its modules load; the runner attaches the window's host after.
    let mut app = app();
    luna_platform_module::set_title(&app.registry, msg("demo.title"));
    let window = luna_platform_module::PlatformHost::new(None, luna_platform::Services::default());
    luna_platform_module::attach(&app.registry, &window);
    app.update();
    assert_eq!(title(&mut app), "luna demo");
    switch(&mut app, "zh-CN");
    assert_eq!(title(&mut app), "luna 演示");
}

#[test]
fn a_host_attached_where_no_title_was_set_keeps_its_own() {
    // The new host already shows a title (on the web, the page's own `<title>`); the replaced
    // host only ever held the default, which nobody set.
    let elsewhere = app();
    let window = luna_platform_module::PlatformHost::new(None, luna_platform::Services::default());
    luna_platform_module::attach(&elsewhere.registry, &window);
    luna_platform_module::set_title(&elsewhere.registry, "the page's title");
    let mut app = app();
    luna_platform_module::attach(&app.registry, &window);
    app.update();
    assert_eq!(title(&mut app), "the page's title");
}
