//! `Intl` in scripts: a sandboxed module's and `script.eval`'s default locale is
//! `luna.i18n`'s active language, `en` without it, and the host gives no clock.

use std::path::{Path, PathBuf};

use luna_app::App;
use luna_i18n::I18nModule;
use luna_script::ScriptHost;
use serde_json::{Value, json};

const MANIFEST: &str = "[module game.clock]\nversion = \"0.1.0\"\n";

/// A module that keeps a list format made at its load and formats in the default locale.
const SCRIPT: &str = r#"
import { capability } from "luna";

let early;

export function load() {
  early = new Intl.ListFormat();
  capability({ id: "clock.text.get", effects: "read_only", summary: "Text in the default locale." },
    () => ({
      number: (1234.5).toLocaleString(),
      locale: new Intl.NumberFormat().resolvedOptions().locale,
      date: new Intl.DateTimeFormat(undefined, { dateStyle: "long", timeZone: "UTC" }).format(0),
      list: new Intl.ListFormat().format(["a", "b"]),
      early: early.resolvedOptions().locale,
    }));
  capability({ id: "clock.now", effects: "read_only", summary: "A date without a date." },
    () => {
      try { return { text: new Intl.DateTimeFormat().format() }; }
      catch (e) { return { thrown: e.constructor.name, message: e.message }; }
    });
}
"#;

/// The module on disk.
fn module_dir(test: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("script-intl-{test}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("clock.luna"), MANIFEST).unwrap();
    std::fs::write(dir.join("clock.js"), SCRIPT).unwrap();
    dir
}

/// An App with the script host, sandboxing every module and running `script.eval`, and with
/// `luna.i18n` listing English and Chinese when `i18n`; the module loaded.
fn app(test: &str, i18n: bool) -> App {
    luna_i18n::testing::set_system_languages(&["en-US"]);
    let mut app = App::new();
    if i18n {
        app.add_module(I18nModule::default()).unwrap();
        luna_i18n::set_languages(&mut app.registry, &["en", "zh-CN"]);
    }
    app.add_module(ScriptHost).unwrap();
    let e = app.registry.find_singleton(luna_script::MODULE).unwrap();
    let settings = app
        .registry
        .get_mut::<luna_script::ScriptSettings>(e)
        .unwrap();
    settings.trust = luna_script::TRUST_NONE;
    settings.eval = 1;
    luna_script::load(&mut app, module_dir(test).join("clock.luna")).unwrap();
    app.update();
    app
}

fn switch(app: &mut App, tag: &str) {
    luna_i18n::set_language(&mut app.registry, tag).unwrap();
    app.update();
    assert_eq!(luna_i18n::language(&app.registry), tag);
}

/// What `script.eval` returns for `code`.
fn eval(app: &mut App, code: &str) -> Value {
    let out = app.invoke("script.eval", json!({ "code": code, "lang": "js" }));
    out.unwrap_or_else(|e| panic!("{e:?}"))["value"].clone()
}

const EVAL: &str = r#"return [(1234.5).toLocaleString(), new Intl.NumberFormat().resolvedOptions().locale, new Intl.DateTimeFormat(undefined, { dateStyle: "long", timeZone: "UTC" }).format(0), new Intl.ListFormat().format(["a", "b"])];"#;

#[test]
fn a_script_formats_in_the_active_language() {
    let mut app = app("active", true);
    switch(&mut app, "zh-CN");
    let text = app.invoke("clock.text.get", json!({})).unwrap();
    assert_eq!(text["locale"], "zh-CN");
    assert_eq!(text["number"], "1,234.5");
    assert_eq!(text["date"], "1970年1月1日");
    assert_eq!(text["list"], "a和b");
    assert_eq!(
        eval(&mut app, EVAL),
        json!(["1,234.5", "zh-CN", "1970年1月1日", "a和b"])
    );
}

#[test]
fn a_language_switch_changes_the_default_of_new_intl_objects() {
    let mut app = app("switch", true);
    let text = app.invoke("clock.text.get", json!({})).unwrap();
    assert_eq!(
        (&text["locale"], &text["early"]),
        (&json!("en"), &json!("en"))
    );
    assert_eq!(text["list"], "a and b");
    switch(&mut app, "zh-CN");
    let text = app.invoke("clock.text.get", json!({})).unwrap();
    assert_eq!(text["locale"], "zh-CN", "made after the switch");
    assert_eq!(text["early"], "en", "made before it");
    switch(&mut app, "en");
    let text = app.invoke("clock.text.get", json!({})).unwrap();
    assert_eq!(text["locale"], "en");
}

#[test]
fn an_app_without_luna_i18n_formats_in_en() {
    let mut app = app("no-i18n", false);
    let text = app.invoke("clock.text.get", json!({})).unwrap();
    assert_eq!(text["locale"], "en");
    assert_eq!(text["date"], "January 1, 1970");
    assert_eq!(
        eval(&mut app, EVAL),
        json!(["1,234.5", "en", "January 1, 1970", "a and b"])
    );
}

#[test]
fn date_time_format_without_a_date_fails_as_the_pruned_date_does() {
    let mut app = app("no-clock", true);
    let now = app.invoke("clock.now", json!({})).unwrap();
    assert_eq!(now["thrown"], "TypeError", "{now}");
    let message = now["message"].as_str().unwrap();
    assert!(message.contains("clock"), "{message}");
}

#[test]
fn the_intl_data_a_pack_holds_is_what_scripts_negotiate_over() {
    // A web pack's data, here as the project's file: English's alone.
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join("script-intl-pack");
    let _ = std::fs::remove_dir_all(&root);
    let blob = root.join(luna_scene::INTL_DATA);
    std::fs::create_dir_all(blob.parent().unwrap()).unwrap();
    std::fs::write(&blob, luna_js::intl::export_blob(&[]).unwrap()).unwrap();
    let mut app = App::new();
    app.add_module(luna_scene::SceneModule).unwrap();
    app.add_module(luna_scene::AssetsModule::new(root.to_str().unwrap()))
        .unwrap();
    app.add_module(ScriptHost).unwrap();
    let e = app.registry.find_singleton(luna_script::MODULE).unwrap();
    let settings = app
        .registry
        .get_mut::<luna_script::ScriptSettings>(e)
        .unwrap();
    settings.eval = 1;
    let code = r#"return [Intl.ListFormat.supportedLocalesOf(["en", "zh-CN", "fr"]).join(), new Intl.ListFormat("zh-CN").format(["a", "b"])];"#;
    assert_eq!(eval(&mut app, code), json!(["en", "a and b"]));
}

#[test]
fn every_script_runtime_shares_the_one_intl_data_of_the_project() {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join("script-intl-shared");
    let _ = std::fs::remove_dir_all(&root);
    let blob = root.join(luna_scene::INTL_DATA);
    std::fs::create_dir_all(blob.parent().unwrap()).unwrap();
    std::fs::write(&blob, luna_js::intl::export_blob(&[]).unwrap()).unwrap();
    let mut app = App::new();
    app.add_module(luna_scene::SceneModule).unwrap();
    app.add_module(luna_scene::AssetsModule::new(root.to_str().unwrap()))
        .unwrap();
    app.add_module(ScriptHost).unwrap();
    let first = luna_script::intl_data(&app.registry).unwrap();
    let again = luna_script::intl_data(&app.registry).unwrap();
    assert!(std::sync::Arc::ptr_eq(&first, &again), "read once");
    // Another file in its place is read again.
    std::fs::write(
        &blob,
        luna_js::intl::export_blob(&["fr".to_string()]).unwrap(),
    )
    .unwrap();
    let other = luna_script::intl_data(&app.registry).unwrap();
    assert!(!std::sync::Arc::ptr_eq(&first, &other), "the new file");
    let code = r#"return Intl.ListFormat.supportedLocalesOf(["fr"]).join();"#;
    let e = app.registry.find_singleton(luna_script::MODULE).unwrap();
    app.registry
        .get_mut::<luna_script::ScriptSettings>(e)
        .unwrap()
        .eval = 1;
    assert_eq!(eval(&mut app, code), json!("fr"));
}
