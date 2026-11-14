//! JSON in and out: the same model as TOML, refusing null, errors at their JSON Pointer.

use luna_data::{Where, json, toml};

/// The damage zone of the gameplay example as a file.
const ZONE_TOML: &str = r#"
# A damage zone: a static sensor that hurts what stands in it each time its repeating timer
# fires, every half second, with a 4 x 2 x 4 box as its shape.
[scene]
id = "56b0vwtj4b"
DamageZone = { damage = 5 }
Timer = { remaining = 0.5, period = 0.50, flags = ["repeat"] }
RigidBody = { shape = "&zone_shape", motion_type = "static", layer = 0, sensor = true }
Transform = {}

[[entity]]
name = "zone_shape"
shape.kind = "box"
shape.half_extents = [2, 1, 2]
"#;

/// The same file as the JSON an `invoke` example sends, its keys in another order.
const ZONE_JSON: &str = r#"
{ "entity": [{ "shape": { "half_extents": [2, 1, 2], "kind": "box" }, "name": "zone_shape" }],
  "scene": { "Transform": {}, "id": "56b0vwtj4b", "DamageZone": { "damage": 5 },
             "Timer": { "remaining": 0.5, "period": 0.5, "flags": ["repeat"] },
             "RigidBody": { "shape": "&zone_shape", "motion_type": "static", "layer": 0, "sensor": true } } }
"#;

#[test]
fn json_and_toml_of_one_file_give_equal_models() {
    let from_toml = toml::parse(ZONE_TOML).unwrap();
    let from_json = json::parse(ZONE_JSON).unwrap();
    assert_eq!(from_toml, from_json);
    let value: serde_json::Value = serde_json::from_str(ZONE_JSON).unwrap();
    assert_eq!(json::from_value(&value).unwrap(), from_toml);
    assert_eq!(
        from_toml.to_json(),
        value,
        "the model as JSON is the file's JSON"
    );
    let other = json::parse(&ZONE_JSON.replace("\"damage\": 5", "\"damage\": 6")).unwrap();
    assert_ne!(other, from_toml, "a changed value makes another model");
}

#[test]
fn json_null_is_refused_naming_the_empty_string() {
    let text = r#"{"scene": {"MeshInstance": {"material": null}}}"#;
    let errors = json::parse(text).unwrap_err();
    assert_eq!(errors.len(), 1);
    assert!(
        errors[0]
            .message
            .contains(r#"write "" for no entity, or leave the key out"#),
        "{}",
        errors[0]
    );
    let value: serde_json::Value = serde_json::from_str(text).unwrap();
    assert_eq!(json::from_value(&value).unwrap_err(), errors);
}

#[test]
fn a_json_error_names_its_pointer() {
    let text = r#"{"entity": [{"name": "a"}, {"name": "b", "RigidBody": {"shape": null}}]}"#;
    let errors = json::parse(text).unwrap_err();
    assert_eq!(
        errors[0].at,
        Where::Pointer("/entity/1/RigidBody/shape".into())
    );
    assert_eq!(
        errors[0].to_string(),
        "/entity/1/RigidBody/shape: there is no null; write \"\" for no entity, or leave the key \
         out for the default"
    );
    let value: serde_json::Value =
        serde_json::from_str(r#"{"a/b": [null, 1, null], "n": 18446744073709551615}"#).unwrap();
    let pointers: Vec<_> = json::from_value(&value)
        .unwrap_err()
        .into_iter()
        .map(|d| d.at)
        .collect();
    assert_eq!(
        pointers,
        [
            Where::Pointer("/a~1b/0".into()),
            Where::Pointer("/a~1b/2".into()),
            Where::Pointer("/n".into()),
        ],
        "every error, `/` in a key escaped"
    );
    let twice = json::parse(r#"{"scene": {"Transform": {}, "Transform": {"scale": [2, 2, 2]}}}"#);
    assert_eq!(
        twice.unwrap_err()[0].to_string(),
        "/scene/Transform: `Transform` is written twice",
        "keys are unique"
    );
    let syntax = json::parse("{\n  \"a\": [1, 2\n}").unwrap_err();
    assert_eq!(
        syntax[0].at,
        Where::Pos(luna_data::Pos { line: 3, col: 1 }),
        "a syntax error is at its line and column"
    );
}

#[test]
fn sorted_compact_json_of_one_model_is_the_same_bytes_whatever_the_key_order() {
    let one = json::parse(r#"{"b": {"y": 1, "x": [true, "s"]}, "a": 0.5}"#).unwrap();
    let two = json::parse(r#"{"a": 0.5, "b": {"x": [true, "s"], "y": 1}}"#).unwrap();
    assert_ne!(
        json::write(&one),
        json::write(&two),
        "plain JSON keeps the model's order"
    );
    assert_eq!(
        json::write_sorted(&one),
        r#"{"a":0.5,"b":{"x":[true,"s"],"y":1}}"#
    );
    assert_eq!(json::write_sorted(&one), json::write_sorted(&two));
}
