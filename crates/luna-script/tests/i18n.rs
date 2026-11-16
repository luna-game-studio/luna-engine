//! Scripts and `luna.i18n`: `i18n.text`, `language`, `languages` and `setLanguage` give what
//! the Rust functions give, `LanguageChanged` comes through the `luna.i18n` contract module, and
//! a script module's own `strings/` loads with it.

use std::path::{Path, PathBuf};

use luna_abi::status;
use luna_app::App;
use luna_i18n::{Args, I18nModule};
use luna_script::ScriptHost;
use serde_json::{Value, json};

const EN: &str = r#"
[game.hud.keys]
one = "{count} key"
other = "{count} keys"
description = "The keys the player holds."

[game.hud.score]
text = "Score: {points}"

[game.hud.settings]
text = "{title} settings"

[game.hud.physics]
text = "Physics"
"#;

const ZH: &str = r#"
[game.hud.keys]
other = "{count} 把钥匙"

[game.hud.score]
text = "得分：{points}"

[game.hud.settings]
text = "{title}设置"

[game.hud.physics]
text = "物理"
"#;

const AR: &str = r#"
[game.hud.score]
text = "النتيجة: {points}"
"#;

/// The module's manifest; switching the language writes `luna.i18n`'s settings, which its
/// grants open.
const MANIFEST: &str = "[module]\nname = \"game.hud\"\nversion = \"0.1.0\"\nscript = \"hud.js\"\ngrants.registry_write = [\"luna.i18n\"]\n\n\
                        [requires]\n\"luna.i18n\" = \"*\"\n";

const SCRIPT: &str = r#"
import { blob, capability, component, f64, i18n, system, u32, utf8 } from "luna";
import { I18nSettings, LanguageChanged } from "luna.i18n";

const Seen = component("game.hud::Seen", { next: f64, count: u32, to: u32 });
const Menu = component("game.hud::Menu", { pick: u32, reached: u32, refused: u32 });
const LINE = blob("game.hud::line");
const SPECIAL = { "NaN": NaN, "Infinity": Infinity, "-Infinity": -Infinity, "-0": -0 };

export function load() {
  capability({ id: "hud.text.get", effects: "read_only", summary: "A message in the active language." },
    (cx, a) => ({ text: i18n.text(a.key, a.args), language: i18n.language(), languages: i18n.languages() }));
  capability({ id: "hud.language.set", effects: "mutating", summary: "Asks for a language." },
    (cx, a) => ({ reaches: i18n.setLanguage(a.tag) }));
  capability({ id: "hud.score.get", effects: "read_only", summary: "The score line for a number JSON lacks." },
    (cx, a) => ({ text: i18n.text("game.hud.score", { points: SPECIAL[a.which] }) }));
  // A menu built as a system: a picked row asks for Chinese, deferred to the stage's end.
  system({ name: "game.hud.menu", query: { write: [Menu] }, writes: [I18nSettings], run(chunk) {
      const m = chunk.write(Menu);
      for (let i = 0; i < chunk.len; i++) {
        if (m.pick(i) !== 1) continue;
        m.setPick(i, 0);
        m.setReached(i, i18n.setLanguage("zh-Hans") === "zh-CN" ? 1 : 2);
        try { i18n.setLanguage("zh_CN"); } catch (e) { m.setRefused(i, e.code === "INVALID" ? 1 : 2); }
      }
    } });
  // The HUD line is built in code, so it is built again on each LanguageChanged.
  system({ name: "game.hud.rebuild", query: { write: [Seen] }, readsEvents: [LanguageChanged],
    blobWrites: [LINE], run(chunk) {
      const s = chunk.write(Seen);
      for (let i = 0; i < chunk.len; i++) {
        const ev = chunk.events(LanguageChanged, s.next(i));
        for (let k = 0; k < ev.len; k++) s.setTo(i, ev.to(k));
        if (ev.len > 0) {
          chunk.commands.setBlob(chunk.entity(i), LINE, utf8(i18n.text("game.hud.keys", { count: 3 })));
        }
        s.setCount(i, s.count(i) + ev.len);
        s.setNext(i, ev.next);
      }
    } });
}
"#;

/// The script module `game.hud` on disk, with its tables in `strings/` beside its manifest.
fn module_dir(test: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("script-i18n-{test}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("strings")).unwrap();
    std::fs::write(dir.join("module.toml"), MANIFEST).unwrap();
    std::fs::write(dir.join("hud.js"), SCRIPT).unwrap();
    std::fs::write(dir.join("strings/en.strings.toml"), EN).unwrap();
    std::fs::write(dir.join("strings/zh-CN.strings.toml"), ZH).unwrap();
    std::fs::write(dir.join("strings/ar.strings.toml"), AR).unwrap();
    dir
}

/// An App with `luna.i18n`, the script host and `game.hud`, in English.
fn app(test: &str) -> App {
    luna_i18n::testing::set_system_languages(&["en-US"]);
    let mut app = App::new();
    app.add_module(I18nModule::default()).unwrap();
    app.add_module(ScriptHost).unwrap();
    luna_script::load(&mut app, module_dir(test).join("module.toml")).unwrap();
    app
}

fn switch(app: &mut App, tag: &str) {
    luna_i18n::set_language(&mut app.registry, tag).unwrap();
    app.update();
}

/// What the script's `i18n.text(key, args)` gives, with its language and languages.
fn script_text(app: &mut App, key: &str, args: Value) -> Value {
    app.invoke("hud.text.get", json!({ "key": key, "args": args }))
        .unwrap()
}

/// What the script gives and what Rust gives for `key` with `args`, the script's first.
fn both(app: &mut App, key: &str, args: Value) -> (String, String) {
    let script = script_text(app, key, args.clone())["text"]
        .as_str()
        .unwrap()
        .to_string();
    let rust = luna_i18n::text(&app.registry, key, Args::from_json(&args));
    (script, rust)
}

#[test]
fn a_script_gets_the_rust_result_for_plain_plural_and_number_messages() {
    let mut app = app("rust-result");
    let cases = [
        ("game.hud.physics", json!({})),
        ("game.hud.keys", json!({ "count": 1 })),
        ("game.hud.keys", json!({ "count": 12345 })),
        ("game.hud.keys", json!({ "count": 1.5 })),
        ("game.hud.score", json!({ "points": 1234.5 })),
        ("game.hud.nothing", json!({})),
    ];
    let english = [
        "Physics",
        "1 key",
        "12,345 keys",
        "1.5 keys",
        "Score: 1,234.5",
        "game.hud.nothing",
    ];
    for ((key, args), want) in cases.iter().zip(english) {
        let (script, rust) = both(&mut app, key, args.clone());
        assert_eq!(script, rust, "{key} {args}");
        assert_eq!(script, want, "{key} {args}");
    }
    let got = script_text(&mut app, "game.hud.physics", json!({}));
    assert_eq!(got["language"], "en");
    assert_eq!(got["languages"], json!(["en", "ar", "zh-CN"]));

    switch(&mut app, "zh-CN");
    let chinese = [
        "物理",
        "1 把钥匙",
        "12,345 把钥匙",
        "1.5 把钥匙",
        "得分：1,234.5",
        "game.hud.nothing",
    ];
    for ((key, args), want) in cases.iter().zip(chinese) {
        let (script, rust) = both(&mut app, key, args.clone());
        assert_eq!(script, rust, "{key} {args}");
        assert_eq!(script, want, "{key} {args}");
    }
    assert_eq!(
        script_text(&mut app, "game.hud.physics", json!({}))["language"],
        "zh-CN"
    );
}

#[test]
fn a_script_passes_a_message_argument_as_an_object_with_a_key() {
    let mut app = app("message-argument");
    let title = json!({ "title": { "key": "game.hud.physics" } });
    let (script, rust) = both(&mut app, "game.hud.settings", title.clone());
    assert_eq!(
        (script.as_str(), rust.as_str()),
        ("Physics settings", "Physics settings")
    );
    switch(&mut app, "zh-CN");
    let (script, rust) = both(&mut app, "game.hud.settings", title);
    assert_eq!((script.as_str(), rust.as_str()), ("物理设置", "物理设置"));

    for bad in [
        json!({ "title": true }),
        json!({ "title": null }),
        json!({ "title": [1] }),
        json!({ "title": { "key": "game.hud.physics", "args": {} } }),
        json!({ "title": { "key": 3 } }),
        json!(5),
    ] {
        let args = json!({ "key": "game.hud.settings", "args": bad });
        let err = app.invoke("hud.text.get", args).unwrap_err();
        assert_eq!(err.status(), status::INVALID, "{bad}: {err:?}");
    }
}

#[test]
fn set_language_with_a_posix_tag_throws_invalid() {
    let mut app = app("posix");
    let err = app
        .invoke("hud.language.set", json!({ "tag": "zh_CN" }))
        .unwrap_err();
    assert_eq!(err.status(), status::INVALID, "{err:?}");
    assert!(err.message().contains("zh-CN"), "{err:?}");
    app.update();
    assert_eq!(luna_i18n::language(&app.registry), "en");

    // Any BCP 47 form is asked for, and applied from the next frame.
    app.invoke("hud.language.set", json!({ "tag": "zh-Hans" }))
        .unwrap();
    assert_eq!(luna_i18n::language(&app.registry), "en");
    app.update();
    assert_eq!(luna_i18n::language(&app.registry), "zh-CN");
}

#[test]
fn a_script_reads_language_changed_through_the_luna_i18n_contract_module() {
    let mut app = app("language-changed");
    let seen = app.registry.component_id_by_name("game.hud::Seen").unwrap();
    let e = app.registry.spawn_raw(&[(seen, &[0; 16])]).unwrap();
    let line = app.registry.blob_id("game.hud::line").unwrap();
    let row = |app: &App| {
        let p = app.registry.get_raw(e, seen).unwrap();
        // SAFETY: the row holds the component's 16 bytes.
        let b = unsafe { std::slice::from_raw_parts(p, 16) };
        let count = u32::from_ne_bytes(b[8..12].try_into().unwrap());
        let to = u32::from_ne_bytes(b[12..16].try_into().unwrap());
        let to = app.registry.symbol_name(luna_ecs::Symbol(to)).unwrap_or("");
        (count, to.to_string())
    };
    let built =
        |app: &App| String::from_utf8(app.registry.blob(e, line).unwrap().to_vec()).unwrap();
    // The module's tables arriving in the active language was the first change.
    app.update();
    assert_eq!(row(&app), (1, "en".to_string()));
    assert_eq!(built(&app), "3 keys");
    app.update();
    assert_eq!(row(&app).0, 1, "no change in a frame without one");

    switch(&mut app, "zh-CN");
    assert_eq!(row(&app), (2, "zh-CN".to_string()));
    assert_eq!(built(&app), "3 把钥匙");
}

#[test]
fn a_script_module_s_strings_directory_loads_with_the_module() {
    let mut app = app("strings-dir");
    assert_eq!(luna_i18n::languages(&app.registry), ["en", "ar", "zh-CN"]);
    let text = |app: &App| luna_i18n::text(&app.registry, "game.hud.physics", Args::default());
    assert_eq!(text(&app), "Physics");
    switch(&mut app, "zh-CN");
    assert_eq!(text(&app), "物理");

    // Reloading the module reads its tables again.
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("script-i18n-strings-dir");
    let zh = ZH.replace("text = \"物理\"", "text = \"物理学\"");
    std::fs::write(dir.join("strings/zh-CN.strings.toml"), zh).unwrap();
    app.reload_module("game.hud").unwrap();
    app.update();
    assert_eq!(text(&app), "物理学");
}

#[test]
fn a_one_field_argument_object_without_key_is_invalid_and_the_module_runs_on() {
    let mut app = app("hostile-arguments");
    for bad in [
        json!({ "points": { "name": "x" } }),
        json!({ "points": { "key": "game.hud.physics", "name": "x" } }),
        json!({ "points": {} }),
        json!({ "points": { "#number": "1" } }),
        json!({ "points": { "key": 5 } }),
        json!({ "points": true }),
        json!({ "points": null }),
        json!({ "points": [1] }),
    ] {
        let args = json!({ "key": "game.hud.score", "args": bad });
        let err = app.invoke("hud.text.get", args).unwrap_err();
        assert_eq!(err.status(), status::INVALID, "{bad}: {err:?}");
        assert!(err.message().contains("points"), "{err:?}");
    }
    for (key, args) in [(json!(5), json!({})), (json!("game.hud.score"), json!([1]))] {
        let args = json!({ "key": key, "args": args });
        let err = app.invoke("hud.text.get", args.clone()).unwrap_err();
        assert_eq!(err.status(), status::INVALID, "{args}: {err:?}");
    }
    let err = app
        .invoke("hud.language.set", json!({ "tag": 5 }))
        .unwrap_err();
    assert_eq!(err.status(), status::INVALID, "{err:?}");
    for tag in [
        "",
        "\u{0}",
        "@",
        "x".repeat(10_000).as_str(),
        "zh-CN-u-nu-arab-x-",
    ] {
        let r = app.invoke("hud.language.set", json!({ "tag": tag }));
        assert!(
            r.is_ok() || r.as_ref().unwrap_err().status() == status::INVALID,
            "{tag:?}: {r:?}"
        );
    }
    app.update();
    assert_eq!(
        app.module_state("game.hud"),
        Some(luna_app::ModuleState::Enabled)
    );
}

#[test]
fn non_finite_numbers_and_negative_zero_give_the_rust_result() {
    use luna_i18n::Arg;
    let mut app = app("special-numbers");
    let special = [
        ("NaN", f64::NAN),
        ("Infinity", f64::INFINITY),
        ("-Infinity", f64::NEG_INFINITY),
        ("-0", -0.0),
    ];
    for language in ["en", "ar"] {
        switch(&mut app, language);
        for (which, n) in special {
            let script = app
                .invoke("hud.score.get", json!({ "which": which }))
                .unwrap()["text"]
                .as_str()
                .unwrap()
                .to_string();
            let args = Args::from(vec![("points".to_string(), Arg::Number(n))]);
            let rust = luna_i18n::text(&app.registry, "game.hud.score", args);
            assert_eq!(script, rust, "{language} {which}");
        }
    }
}

#[test]
fn set_language_needs_the_grant_that_opens_luna_i18n_s_settings() {
    let mut app = app("grant");
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("script-i18n-grant-none");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let manifest = "[module]\nname = \"game.bare\"\nversion = \"0.1.0\"\nscript = \"bare.js\"\n\n[requires]\n\"luna.i18n\" = \"*\"\n";
    std::fs::write(dir.join("module.toml"), manifest).unwrap();
    let js = r#"import { capability, i18n } from "luna";
export function load() {
  capability({ id: "bare.language.set", effects: "mutating", summary: "Asks for a language." },
    (cx, a) => ({ reaches: i18n.setLanguage(a.tag) }));
}
"#;
    std::fs::write(dir.join("bare.js"), js).unwrap();
    luna_script::load(&mut app, dir.join("module.toml")).unwrap();

    let err = app
        .invoke("bare.language.set", json!({ "tag": "ar" }))
        .unwrap_err();
    assert_eq!(err.status(), status::DENIED, "{err:?}");
    assert!(err.message().contains("grants.registry_write"), "{err:?}");
    app.update();
    assert_eq!(luna_i18n::language(&app.registry), "en");

    let out = app
        .invoke("hud.language.set", json!({ "tag": "ar" }))
        .unwrap();
    assert_eq!(out, json!({ "reaches": "ar" }));
    app.update();
    assert_eq!(luna_i18n::language(&app.registry), "ar");
}

#[test]
fn script_eval_switches_the_language_only_with_the_grant() {
    let mut app = app("eval-grant");
    let e = app.registry.find_singleton(luna_script::MODULE).unwrap();
    app.registry
        .get_mut::<luna_script::ScriptSettings>(e)
        .unwrap()
        .eval = 1;
    let b = app.registry.blob_id(luna_script::EVAL_GRANTS).unwrap();
    let policy = |w: &[&str]| json!({ "registry_write": w }).to_string().into_bytes();
    let code = json!({ "code": r#"import { i18n } from "luna"; return i18n.setLanguage("ar");"# });
    app.registry.set_blob(e, b, policy(&[]));
    let err = app.invoke("script.eval", code.clone()).unwrap_err();
    assert_eq!(err.status(), status::DENIED, "{err:?}");
    app.update();
    assert_eq!(luna_i18n::language(&app.registry), "en");
    app.registry.set_blob(e, b, policy(&["luna.i18n"]));
    assert_eq!(app.invoke("script.eval", code).unwrap()["value"], "ar");
    app.update();
    assert_eq!(luna_i18n::language(&app.registry), "ar");
}

#[test]
fn set_language_in_a_system_is_deferred_to_the_end_of_its_stage() {
    let mut app = app("system");
    let menu = app.registry.component_id_by_name("game.hud::Menu").unwrap();
    let e = app
        .registry
        .spawn_raw(&[(menu, &[1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0])])
        .unwrap();
    app.update();
    let row = |app: &App| {
        let p = app.registry.get_raw(e, menu).unwrap();
        // SAFETY: the row holds the component's three u32s.
        unsafe { *(p as *const [u32; 3]) }
    };
    assert_eq!(
        row(&app),
        [0, 1, 1],
        "returned zh-CN; the POSIX tag threw INVALID at once"
    );
    assert_eq!(
        luna_i18n::language(&app.registry),
        "en",
        "applied from the next frame"
    );
    app.update();
    assert_eq!(luna_i18n::language(&app.registry), "zh-CN");
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_table_added_to_or_removed_from_a_script_module_s_strings_is_read_while_the_game_runs() {
    let dir = module_dir("watch");
    std::fs::remove_file(dir.join("strings/ar.strings.toml")).unwrap();
    luna_i18n::testing::set_system_languages(&["en-US"]);
    let mut app = App::new();
    app.add_module(luna_scene::SceneModule).unwrap();
    let root = dir.with_file_name("script-i18n-watch-project");
    std::fs::create_dir_all(&root).unwrap();
    app.add_module(luna_scene::AssetsModule::new(root.to_str().unwrap()))
        .unwrap();
    let assets = app.registry.find_singleton(luna_scene::ASSETS).unwrap();
    let settings = app.registry.get_mut::<luna_scene::AssetSettings>(assets);
    settings.unwrap().watch_ms = 1;
    app.add_module(I18nModule::default()).unwrap();
    app.add_module(ScriptHost).unwrap();
    luna_script::load(&mut app, dir.join("module.toml")).unwrap();
    app.update();
    assert_eq!(luna_i18n::languages(&app.registry), ["en", "zh-CN"]);

    let saved = |app: &mut App| {
        std::thread::sleep(std::time::Duration::from_millis(5));
        app.update();
        app.update();
    };
    std::fs::write(dir.join("strings/ar.strings.toml"), AR).unwrap();
    saved(&mut app);
    assert_eq!(luna_i18n::languages(&app.registry), ["en", "ar", "zh-CN"]);
    switch(&mut app, "ar");
    let (script, _) = both(&mut app, "game.hud.score", json!({ "points": 5 }));
    assert_eq!(script, "النتيجة: 5");

    std::fs::remove_file(dir.join("strings/zh-CN.strings.toml")).unwrap();
    saved(&mut app);
    assert_eq!(luna_i18n::languages(&app.registry), ["en", "ar"]);
}

#[test]
fn a_script_module_reloaded_without_tables_drops_its_old_ones() {
    let mut app = app("reload");
    switch(&mut app, "zh-CN");
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("script-i18n-reload");
    std::fs::remove_dir_all(dir.join("strings")).unwrap();
    app.reload_module("game.hud").unwrap();
    app.update();
    assert_eq!(luna_i18n::languages(&app.registry), ["en"]);
    let shown = luna_i18n::text(&app.registry, "game.hud.physics", Args::default());
    assert_eq!(shown, "game.hud.physics");
}
