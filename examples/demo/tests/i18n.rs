//! The demo in English and Chinese: its string tables, the panel bound to them, the language
//! menu, the window title, the starting language, `en-XA`, and the web pack's languages and
//! cut Chinese font.

use luna::luna_renderer::{Backend, RendererConfig, Target};
use luna::luna_ui::text;
use luna::luna_ui::{UiNode, set_screen_size};
use luna::{App, Entity};

/// The demo's string tables.
const STRINGS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/assets/strings");

#[test]
fn the_demo_tables_pass_check_strings() {
    let report = luna::luna_i18n::testing::check_strings(STRINGS, "")
        .unwrap_or_else(|problems| panic!("{}", problems.join("\n")));
    let zh: Vec<_> = report
        .languages
        .iter()
        .filter(|l| l.language == "zh-CN")
        .collect();
    assert_eq!(zh.len(), 1, "a Chinese table: {report:?}");
    assert!(
        zh[0].missing.is_empty() && zh[0].stale.is_empty(),
        "every message is translated and fresh: {zh:?}"
    );
    let english = std::fs::read_to_string(format!("{STRINGS}/en.strings.toml")).unwrap();
    let undescribed: Vec<String> = messages(&english)
        .into_iter()
        .filter(|(_, m)| m.get("description").and_then(|d| d.as_str()).is_none())
        .map(|(id, _)| id)
        .collect();
    assert!(
        undescribed.is_empty(),
        "described in English: {undescribed:?}"
    );
}

/// Each message of a table's TOML, by id: the tables holding `text` or plural forms.
fn messages(toml: &str) -> Vec<(String, serde_json::Map<String, serde_json::Value>)> {
    let value = luna_data::toml::parse(toml).unwrap();
    let json: serde_json::Value = serde_json::from_str(&luna_data::json::write(&value)).unwrap();
    let mut out = Vec::new();
    let mut todo = vec![(String::new(), json)];
    while let Some((id, value)) = todo.pop() {
        let serde_json::Value::Object(fields) = value else {
            continue;
        };
        let form = |k: &str| {
            ["text", "zero", "one", "two", "few", "many", "other"].contains(&k)
        };
        if fields.iter().any(|(k, v)| form(k) && v.is_string()) {
            out.push((id.clone(), fields.clone()));
        }
        for (k, v) in fields {
            let id = if id.is_empty() { k } else { format!("{id}.{k}") };
            todo.push((id, v));
        }
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

/// The demo on the null renderer, its player's languages `system`, after three frames.
fn demo(system: &[&str]) -> App {
    luna::luna_i18n::testing::set_system_languages(system);
    let mut app = luna_demo::app(RendererConfig {
        target: Target::Offscreen {
            width: 1280,
            height: 720,
        },
        backend: Backend::Null,
        ..RendererConfig::default()
    });
    set_screen_size(&mut app.registry, [1280.0, 720.0], 1.0);
    for _ in 0..3 {
        app.update();
    }
    app
}

/// Asks for `tag` and runs the frames that switch to it and lay it out.
fn switch(app: &mut App, tag: &str) {
    luna::luna_i18n::set_language(&mut app.registry, tag).unwrap();
    for _ in 0..2 {
        app.update();
    }
}

/// The UI nodes.
fn nodes(app: &mut App) -> Vec<Entity> {
    let mut out = Vec::new();
    let w = &mut app.registry;
    w.query::<(Entity, &UiNode)>()
        .for_each(w, |(e, _)| out.push(e));
    out
}

/// What every UI node shows.
fn shown(app: &mut App) -> Vec<String> {
    let nodes = nodes(app);
    nodes
        .into_iter()
        .map(|e| text::shown(&app.registry, e))
        .filter(|s| !s.is_empty())
        .collect()
}

#[test]
fn the_demo_starts_in_the_first_system_language_it_has() {
    let mut app = demo(&["fr-FR", "zh-CN"]);
    assert_eq!(luna::luna_i18n::language(&app.registry), "zh-CN");
    let said = shown(&mut app);
    assert!(said.iter().any(|s| s == "luna 界面"), "{said:?}");
    drop(app);

    let mut app = demo(&["fr-FR", "de-DE"]);
    assert_eq!(luna::luna_i18n::language(&app.registry), "en");
    let said = shown(&mut app);
    assert!(said.iter().any(|s| s == "luna UI"), "{said:?}");
}
