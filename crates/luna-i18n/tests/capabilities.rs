//! What agents use: `i18n.check`, `i18n.missing.list` and `i18n.language.set`.

mod common;

use common::*;
use luna_abi::status;
use luna_ecs::Component;
use luna_i18n::I18nModule;
use serde_json::json;

const EN: &str = r#"# The menu's English.
[menu.start]
text = "Start"
description = "The main menu's first button."

[menu.quit]
text = "Quit"
description = "The main menu's last button."

[menu.saves]
one = "{count} save"
other = "{count} saves"
description = "How many saved games there are."
"#;

/// `menu.start`'s English hashes to this; `menu.quit`'s and `menu.saves`' to the others.
const START: &str = "87e8621085cbb69a";
const QUIT: &str = "c698d22f18a4924c";
const SAVES: &str = "12e150d61540addc";

/// `menu.start` fresh, `menu.saves` stale, `menu.quit` missing, and an id English lacks.
fn zh() -> String {
    format!(
        r#"[menu.start]
text = "开始"
source = "{START}"

[menu.saves]
other = "{{count}} 个存档"
source = "0000000000000000"

[menu.colums]
text = "列"
source = "{START}"
"#
    )
}

/// An App over a project with the menu's tables and the test module's.
fn menu(test: &str) -> luna_app::App {
    let mut app = app_with(
        test,
        &[
            ("strings/en.strings.toml", EN),
            ("strings/zh-CN.strings.toml", &zh()),
        ],
    );
    app.add_module(luna_test_i18n_module::TablesModule).unwrap();
    app
}

#[test]
fn i18n_check_reports_counts_per_module_and_language_and_problems_with_positions() {
    let mut app = menu("check");
    let out = app.invoke("i18n.check", json!({})).unwrap();
    assert_eq!(out["ok"], false, "{out:#}");
    assert_eq!(out["language"], "en");
    assert_eq!(out["languages"], json!(["en", "zh-CN"]));
    assert_eq!(
        out["tables"],
        json!([
            { "module": "project", "language": "en", "messages": 3, "missing": 0, "stale": 0,
              "path": "strings/en.strings.toml" },
            { "module": "project", "language": "zh-CN", "messages": 3, "missing": 1, "stale": 1,
              "path": "strings/zh-CN.strings.toml" },
            { "module": "test.i18n", "language": "en", "messages": 1, "missing": 0, "stale": 0,
              "path": "crates/luna-i18n/tests/module/strings/en.strings.toml" },
            { "module": "test.i18n", "language": "zh-CN", "messages": 1, "missing": 0, "stale": 0,
              "path": "crates/luna-i18n/tests/module/strings/zh-CN.strings.toml" },
        ]),
        "{out:#}"
    );
    assert_eq!(
        out["problems"],
        json!([{
            "at": "strings/zh-CN.strings.toml:9:1",
            "message": "English has no menu.colums; nearest: menu.quit",
        }]),
        "{out:#}"
    );

    // Narrowed to one module and one language.
    let out = app
        .invoke(
            "i18n.check",
            json!({ "module": "test.i18n", "language": "zh-CN" }),
        )
        .unwrap();
    assert_eq!(out["ok"], true, "{out:#}");
    assert_eq!(out["tables"].as_array().unwrap().len(), 1, "{out:#}");
    assert_eq!(out["problems"], json!([]));

    // A listed language needs a table.
    luna_i18n::set_languages(&mut app.registry, &["en", "zh-CN", "fr"]);
    app.update();
    let out = app
        .invoke("i18n.check", json!({ "language": "fr" }))
        .unwrap();
    assert_eq!(
        out["problems"],
        json!([{
            "at": "project",
            "message": "the game lists fr, which no table has; write strings/fr.strings.toml",
        }]),
        "{out:#}"
    );
}

#[test]
fn i18n_check_fails_on_a_bound_key_english_lacks() {
    fn bound(registry: &mut luna_ecs::Registry) -> Vec<(String, String)> {
        // Only the Registry this test marks binds anything.
        match registry.find_singleton("test.bound") {
            Some(_) => vec![
                ("entity hud/keys".into(), "menu.quiet".into()),
                ("entity hud/start".into(), "menu.start".into()),
            ],
            None => Vec::new(),
        }
    }
    let mut app = app_with("bound", &[("strings/en.strings.toml", EN)]);
    let _held = luna_i18n::check_bound_keys(&app.registry, "test.bound", bound);
    assert_eq!(app.invoke("i18n.check", json!({})).unwrap()["ok"], true);
    app.registry.singleton("test.bound");
    let out = app.invoke("i18n.check", json!({})).unwrap();
    assert_eq!(out["ok"], false, "{out:#}");
    assert_eq!(
        out["problems"],
        json!([{
            "at": "entity hud/keys",
            "message": "no message \"menu.quiet\"; nearest: menu.quit",
        }]),
        "{out:#}"
    );
}

#[test]
fn i18n_missing_list_gives_english_description_source_and_the_file_to_write() {
    let mut app = menu("missing");
    let out = app
        .invoke("i18n.missing.list", json!({ "language": "zh-CN" }))
        .unwrap();
    assert_eq!(
        out,
        json!({
            "entries": [
                { "id": "menu.quit", "state": "missing", "module": "project",
                  "write_to": "strings/zh-CN.strings.toml", "english": { "text": "Quit" },
                  "description": "The main menu's last button.", "source": QUIT },
                { "id": "menu.saves", "state": "stale", "module": "project",
                  "write_to": "strings/zh-CN.strings.toml",
                  "english": { "one": "{count} save", "other": "{count} saves" },
                  "description": "How many saved games there are.", "source": SAVES,
                  "translation": { "other": "{count} 个存档" } },
            ],
            "total": 2,
        })
    );
    let err = app.invoke("i18n.missing.list", json!({})).unwrap_err();
    assert_eq!(err.status(), status::INVALID, "{err:?}");
    let none = app
        .invoke(
            "i18n.missing.list",
            json!({ "language": "zh-CN", "module": "test.i18n" }),
        )
        .unwrap();
    assert_eq!(none, json!({ "entries": [], "total": 0 }));

    // A static module's translations go beside its English table, in its own crate.
    let out = app
        .invoke(
            "i18n.missing.list",
            json!({ "language": "fr", "module": "test.i18n" }),
        )
        .unwrap();
    assert_eq!(
        out["entries"][0]["write_to"], "crates/luna-i18n/tests/module/strings/fr.strings.toml",
        "{out:#}"
    );
}

#[test]
fn i18n_missing_list_with_stale_lists_stale_messages_with_their_translation() {
    let mut app = menu("stale");
    let out = app
        .invoke(
            "i18n.missing.list",
            json!({ "language": "zh-CN", "stale": true }),
        )
        .unwrap();
    assert_eq!(out["total"], 1, "{out:#}");
    let e = &out["entries"][0];
    assert_eq!(e["id"], "menu.saves");
    assert_eq!(e["state"], "stale");
    assert_eq!(e["source"], SAVES);
    assert_eq!(e["translation"], json!({ "other": "{count} 个存档" }));
}

#[test]
fn i18n_language_set_switches_at_once_and_returns_the_matched_language() {
    let mut app = menu("language-set");
    let channel = app
        .registry
        .channel_id(luna_i18n::LanguageChanged::NAME)
        .unwrap();
    let mut events = app.registry.channel_cursor(channel);
    let out = app
        .invoke("i18n.language.set", json!({ "language": "zh-Hans" }))
        .unwrap();
    assert_eq!(
        out,
        json!({ "requested": "zh-Hans", "language": "zh-CN", "from": "en" })
    );
    // No frame ran: the next one draws Chinese.
    assert_eq!(luna_i18n::language(&app.registry), "zh-CN");
    assert_eq!(text(&app.registry, "menu.start"), "开始");
    assert_eq!(app.registry.read_events(&mut events).unwrap().count(), 1);
    app.update();
    assert_eq!(app.registry.read_events(&mut events).unwrap().count(), 0);

    let out = app
        .invoke("i18n.language.set", json!({ "language": "" }))
        .unwrap();
    assert_eq!(
        out,
        json!({ "requested": "", "language": "en", "from": "zh-CN" })
    );
}

#[test]
fn i18n_language_set_refuses_a_posix_tag_naming_the_bcp47_form() {
    let mut app = menu("language-posix");
    let err = app
        .invoke("i18n.language.set", json!({ "language": "zh_CN" }))
        .unwrap_err();
    assert_eq!(err.status(), status::INVALID, "{err:?}");
    assert!(err.message().contains("zh-CN"), "{err:?}");
    assert_eq!(luna_i18n::language(&app.registry), "en");
}

#[test]
fn luna_i18n_passes_check_module() {
    let make = || {
        luna_i18n::testing::set_system_languages(&["en-US"]);
        let mut app = luna_app::App::new();
        app.add_module(I18nModule::default()).unwrap();
        app
    };
    luna_app::testing::check_module(make, "luna.i18n").unwrap();
    luna_app::testing::check_capabilities(make, "luna.i18n").unwrap();
    let report = luna_app::testing::check_docs(make, "luna.i18n").unwrap();
    assert_eq!(
        report.translations,
        [],
        "every doc entry has a fresh Chinese translation"
    );
}

#[test]
fn each_capability_refuses_arguments_of_the_wrong_type_and_runs_on() {
    let mut app = menu("hostile");
    let hostile = [
        ("i18n.check", json!({ "module": 5 })),
        ("i18n.check", json!({ "language": ["zh-CN"] })),
        (
            "i18n.missing.list",
            json!({ "language": { "tag": "zh-CN" } }),
        ),
        (
            "i18n.missing.list",
            json!({ "language": "zh-CN", "module": null, "stale": "yes" }),
        ),
        ("i18n.missing.list", json!({ "language": "zh_CN!" })),
        ("i18n.language.set", json!({ "language": 7 })),
        ("i18n.language.set", json!({ "language": "\u{0}" })),
        ("i18n.language.set", json!(["zh-CN"])),
    ];
    for (id, args) in hostile {
        let err = app.invoke(id, args.clone()).unwrap_err();
        assert_eq!(err.status(), status::INVALID, "{id} {args}: {err:?}");
    }
    assert_eq!(
        app.invoke("i18n.check", json!({})).unwrap()["language"],
        "en"
    );
}
