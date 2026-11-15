//! The demo in English and Chinese: its string tables, the panel bound to them, the language
//! menu, the window title, the starting language, `en-XA`, and the web pack's languages and
//! cut Chinese font.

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
