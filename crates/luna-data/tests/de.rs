//! Schema types read from the model through serde, errors at their positions.

use luna_data::{Where, from_item, json, toml};
use serde::Deserialize;

#[derive(Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Project {
    name: String,
    version: String,
    #[serde(default)]
    modules: Vec<String>,
    #[serde(default)]
    module_dirs: Vec<String>,
    main_scene: Option<String>,
    #[serde(default)]
    time_scale: f32,
}

#[derive(Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct File {
    project: Project,
}

fn read(text: &str) -> Result<File, Vec<String>> {
    from_item(&toml::parse(text).unwrap()).map_err(|e| e.iter().map(|d| d.to_string()).collect())
}

#[test]
fn from_item_reports_an_unknown_key_with_its_position_and_the_nearest_keys() {
    let text =
        "[project]\nname = \"demo\"\nversion = \"0.1.0\"\ntime_scale = 0.1\nmodules = [\"a\"]\n";
    assert_eq!(
        read(text).unwrap(),
        File {
            project: Project {
                name: "demo".into(),
                version: "0.1.0".into(),
                modules: vec!["a".into()],
                module_dirs: Vec::new(),
                main_scene: None,
                time_scale: 0.1,
            }
        }
    );
    assert_eq!(
        read(&text.replace("modules", "modle")),
        Err(vec![
            "5:1: unknown key `modle`; nearest known: `modules`".to_string()
        ])
    );
    assert_eq!(
        read(&text.replace("modules", "colour")),
        Err(vec![
            "5:1: unknown key `colour`; known keys: `name`, `version`, `modules`, `module_dirs`, \
             `main_scene`, `time_scale`"
                .to_string()
        ])
    );
}

#[test]
fn from_item_reports_a_wrong_type_with_its_position() {
    assert_eq!(
        read("[project]\nname = \"demo\"\nversion = 1\n"),
        Err(vec![
            "3:11: invalid type: integer `1`, expected a string".to_string()
        ])
    );
    assert_eq!(
        read("[project]\nversion = \"1\"\n"),
        Err(vec!["1:1: missing field `name`".to_string()]),
        "a missing key is reported at its table"
    );
    let sent = json::parse(r#"{"project": {"name": "demo", "version": "1", "modules": ["a", 2]}}"#)
        .unwrap();
    let errors = from_item::<File>(&sent).unwrap_err();
    assert_eq!(errors[0].at, Where::Pointer("/project/modules/1".into()));
}
