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
    let both = json!({ "title": "a", "key": "demo.title" });
    assert!(app.invoke("platform.title.set", both).is_err());
    assert!(app.invoke("platform.title.set", json!({})).is_err());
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
    luna_platform_module::set_title(&app.registry, msg("demo.titel"));
    let out = app.invoke("i18n.check", json!({})).unwrap();
    let title: Vec<_> = (out["problems"].as_array().unwrap().iter())
        .filter(|p| p["at"] == "window title")
        .collect();
    assert_eq!(
        json!(title),
        json!([{ "at": "window title", "message": "no message \"demo.titel\"; nearest: demo.title" }]),
        "{out:#}"
    );
}
