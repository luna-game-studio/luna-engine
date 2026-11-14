//! New text in the canonical layout.

use luna_data::toml::{self, Width};
use luna_data::{Item, json};

/// A model built from JSON, which keeps its keys in the order written.
fn model(json: &str) -> Item {
    json::parse(json).unwrap()
}

fn write(item: &Item) -> String {
    toml::write(item.as_table().unwrap(), Width::F32)
}

#[test]
fn new_text_follows_the_canonical_order_and_forms() {
    let project = model(
        r#"{"project": {"name": "Luna demo", "version": "0.1.0",
              "main_scene": "@demo.scene.toml#4nqfxpn5nv", "modules": ["luna.platform", "luna.scene"],
              "module_dirs": ["modules"]},
            "singleton": {"luna.script": {"ScriptSettings": {"eval": 1}}},
            "importer": {"luna.render_import.image": {"ImageImport": {"max_size": 4096},
              "when": {"web": {"ImageImport": {"max_size": 2048}}, "web+debug": {"ImageImport": {"max_size": 512}}}}},
            "requires": {"luna.scene": "*"}}"#,
    );
    assert_eq!(
        write(&project),
        r#"[project]
name = "Luna demo"
version = "0.1.0"
main_scene = "@demo.scene.toml#4nqfxpn5nv"
modules = ["luna.platform", "luna.scene"]
module_dirs = ["modules"]

[singleton."luna.script"]
ScriptSettings = { eval = 1 }

[importer."luna.render_import.image"]
ImageImport = { max_size = 4096 }

[importer."luna.render_import.image".when.web]
ImageImport = { max_size = 2048 }

[importer."luna.render_import.image".when."web+debug"]
ImageImport = { max_size = 512 }

[requires]
"luna.scene" = "*"
"#
    );
    let prefab = model(
        r#"{"scene": {"id": "q5p7tre7gk", "RigidBody": {"shape": "&crate_shape", "mass": 20.0},
              "Transform": {"scale": [0.5, 0.5, 0.5]}},
            "entity": [{"name": "crate_shape", "shape": {"kind": "box", "half_extents": [0.5, 0.5, 0.5]}},
                       {"name": "lid", "Camera": {}, "Transform": {"translation": [0.0, 1.100000023841858, 0.0]}}]}"#,
    );
    assert_eq!(
        write(&prefab),
        r#"[scene]
id = "q5p7tre7gk"
RigidBody = { shape = "&crate_shape", mass = 20 }
Transform = { scale = [0.5, 0.5, 0.5] }

[[entity]]
name = "crate_shape"
shape = { kind = "box", half_extents = [0.5, 0.5, 0.5] }

[[entity]]
name = "lid"
Camera = {}
Transform = { translation = [0, 1.1, 0] }
"#
    );
}

#[test]
fn a_component_over_100_characters_is_written_as_dotted_lines() {
    let paints = model(
        r#"{"entity": [
            {"name": "paint_0_0", "Material": {"base_color": [0.85, 0.2, 0.15, 1], "roughness": 0.15,
              "base_color_tex": "@checker.png#7n6g68cgg2"}},
            {"name": "paint_0_1", "Material": {"base_color": [0.95, 0.65, 0.15, 1], "roughness": 0.325}}]}"#,
    );
    assert_eq!(
        write(&paints),
        r#"[[entity]]
name = "paint_0_0"
Material.base_color = [0.85, 0.2, 0.15, 1]
Material.roughness = 0.15
Material.base_color_tex = "@checker.png#7n6g68cgg2"

[[entity]]
name = "paint_0_1"
Material = { base_color = [0.95, 0.65, 0.15, 1], roughness = 0.325 }
"#
    );
}

#[test]
fn a_long_array_is_written_one_element_per_line() {
    let project = model(
        r#"{"project": {"modules": ["luna.platform", "luna.scene", "luna.assets", "luna.renderer",
              "luna.resource", "luna.render_import"], "module_dirs": ["modules"]}}"#,
    );
    assert_eq!(
        write(&project),
        r#"[project]
modules = [
    "luna.platform",
    "luna.scene",
    "luna.assets",
    "luna.renderer",
    "luna.resource",
    "luna.render_import",
]
module_dirs = ["modules"]
"#
    );
}

#[test]
fn f32_values_are_written_as_their_shortest_round_trip_text() {
    let values: [f32; 9] = [
        0.1, 1.1, 0.69387174, 1e-7, 3.0, -2.0, 16777216.0, 1e20, 123456.79,
    ];
    let texts = [
        "0.1",
        "1.1",
        "0.69387174",
        "1e-7",
        "3",
        "-2",
        "16777216",
        "1e20",
        "123456.79",
    ];
    let array: Vec<String> = values.iter().map(|v| (*v as f64).to_string()).collect();
    let item = model(&format!(r#"{{"a": [{}]}}"#, array.join(", ")));
    assert_eq!(write(&item), format!("a = [{}]\n", texts.join(", ")));
    for (v, t) in values.iter().zip(texts) {
        assert_eq!(t.parse::<f32>().unwrap(), *v, "{t} reads back");
    }
    assert_eq!(
        toml::write(
            model(r#"{"a": 0.10000000149011612}"#).as_table().unwrap(),
            Width::F64
        ),
        "a = 0.10000000149011612\n",
        "an f64 field keeps every digit an f64 needs"
    );
}

#[test]
fn negative_zero_inf_and_nan_are_written_as_toml_floats() {
    let item = toml::parse("a = [-0.0, inf, -inf, nan, +inf, 0.0]\n").unwrap();
    assert_eq!(write(&item), "a = [-0.0, inf, -inf, nan, inf, 0]\n");
}

#[test]
fn written_text_uses_no_toml_1_1_syntax() {
    let item = model(
        r#"{"scene": {"Note": {"text": "escape \u001b and tab\t", "lines": "one\ntwo"},
              "Long": {"a": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", "b": "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
                       "c": {"d": [1, 2]}}},
            "title": "a key of the root after a table",
            "odd keys": {"a b": 1, "ü": 2, "": 3}}"#,
    );
    let text = write(&item);
    let read: toml_1_0::Table = toml_1_0::from_str(&text).unwrap_or_else(|e| panic!("{e}\n{text}"));
    assert_eq!(
        read["title"].as_str(),
        Some("a key of the root after a table")
    );
    assert_eq!(
        toml::parse(&text).unwrap(),
        item,
        "the text reads back as the model"
    );
}

#[test]
fn a_string_with_newlines_is_a_multi_line_literal_unless_it_holds_three_quotes() {
    let item = model(
        r#"{"scene": {"shader": "fn main() {\n    let a = \"b\\c\";\n}\n",
              "quotes": "it says '''\nthen \"\"\" too",
              "plain": "a \"b\" \\ c"}}"#,
    );
    let text = write(&item);
    assert_eq!(
        text,
        r#"[scene]
shader = '''
fn main() {
    let a = "b\c";
}
'''
quotes = """
it says '''
then \"\"\" too"""
plain = "a \"b\" \\ c"
"#
    );
    assert_eq!(toml::parse(&text).unwrap(), item);
}

#[test]
fn a_float_with_text_is_written_as_its_text_whatever_the_width() {
    use luna_data::{Float, Table, Value};
    let mut t = Table::new();
    let precise = Float {
        value: 0.123_456_789_012_345,
        text: Some("0.123456789012345".into()),
    };
    t.insert("a", Item::new(Value::Float(precise)));
    assert_eq!(toml::write(&t, Width::F32), "a = 0.123456789012345\n");
}
