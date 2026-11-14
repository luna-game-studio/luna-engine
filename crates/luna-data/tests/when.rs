//! Feature overrides: `when` sub-tables, the one naming more tags winning.

use luna_data::{Item, json, toml, when};

const PROJECT: &str = r#"
[project]
name = "Luna demo"

[importer."luna.render_import.image"]
ImageImport = { max_size = 4096, format = "bc7" }

[importer."luna.render_import.image".when."web+debug"]
ImageImport = { max_size = 512 }

[importer."luna.render_import.image".when.web]
ImageImport = { max_size = 2048 }
"#;

/// The file resolved for `tags`, as compact JSON.
fn resolved(text: &str, tags: &[&str]) -> String {
    json::write(&when::resolve(&toml::parse(text).unwrap(), tags).unwrap())
}

fn model(json: &str) -> Item {
    json::parse(json).unwrap()
}

#[test]
fn the_override_naming_more_tags_wins() {
    let image = |max: u32| {
        format!(
            r#"{{"project":{{"name":"Luna demo"}},"importer":{{"luna.render_import.image":{{"ImageImport":{{"max_size":{max},"format":"bc7"}}}}}}}}"#
        )
    };
    assert_eq!(resolved(PROJECT, &[]), image(4096));
    assert_eq!(resolved(PROJECT, &["web"]), image(2048));
    assert_eq!(resolved(PROJECT, &["debug"]), image(4096));
    assert_eq!(
        resolved(PROJECT, &["debug", "web"]),
        image(512),
        "web+debug wins over web, though it is written first"
    );
}

#[test]
fn an_override_merges_tables_and_replaces_arrays() {
    let file = model(
        r#"{"package": {"include_paths": ["fonts/**", "video/**"], "Docs": {"on": true, "depth": 2},
            "when": {"web": {"include_paths": ["fonts/**"], "Docs": {"depth": 1}, "output": "web.lpk"}}}}"#,
    );
    let web = when::resolve(&file, &["web"]).unwrap();
    assert_eq!(
        web,
        model(
            r#"{"package": {"include_paths": ["fonts/**"], "Docs": {"on": true, "depth": 1},
                "output": "web.lpk"}}"#
        )
    );
    assert_eq!(
        when::resolve(&file, &["release"]).unwrap(),
        model(
            r#"{"package": {"include_paths": ["fonts/**", "video/**"], "Docs": {"on": true, "depth": 2}}}"#
        ),
        "an override that is not active goes, with its `when`"
    );
}

#[test]
fn two_overrides_with_as_many_tags_setting_one_key_are_an_error_naming_both() {
    let text = r#"[importer."luna.render_import.image"]
ImageImport = { max_size = 4096, format = "bc7" }

[importer."luna.render_import.image".when.web]
ImageImport = { max_size = 2048 }

[importer."luna.render_import.image".when.debug]
ImageImport = { max_size = 1024, format = "rgba8" }
"#;
    let item = toml::parse(text).unwrap();
    let errors: Vec<_> = when::resolve(&item, &["web", "debug"])
        .unwrap_err()
        .iter()
        .map(|d| d.to_string())
        .collect();
    assert_eq!(
        errors,
        [
            "7:43: ImageImport.max_size is set by when.web (line 4) and when.debug (line 7) with \
          web and debug both active; give one of them both tags (when.\"web+debug\")"
        ]
    );
    assert!(
        when::resolve(&item, &["debug"]).is_ok(),
        "one of them alone is no tie"
    );
}

#[test]
fn conflicts_are_found_for_tag_combinations_a_build_does_not_have() {
    let file = model(
        r#"{"preset": {"ImageImport": {"max_size": 1024},
            "when": {"web": {"ImageImport": {"max_size": 512}}, "mobile": {"ImageImport": {"max_size": 256}},
                     "debug": {"ImageImport": {"mips": false}}}}}"#,
    );
    assert!(when::resolve(&file, &["web", "debug"]).is_ok());
    let found: Vec<_> = when::conflicts(&file)
        .into_iter()
        .map(|d| d.message)
        .collect();
    assert_eq!(
        found,
        [
            "ImageImport.max_size is set by when.web and when.mobile with web and mobile both \
          active; give one of them both tags (when.\"web+mobile\")"
        ]
    );
}
