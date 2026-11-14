//! The model's hash: what a file holds, not how it is written.

use luna_data::{json, toml};

const RED: &str = "\
# The project's red paint. Everything that names this file shares one material entity.
[material]
id = \"e4k62kd2pa\"
Material = { base_color = [0.69387174, 0.033104766, 0.019382361, 1], roughness = 0.6 }
";

fn hash(text: &str) -> u128 {
    toml::parse(text).unwrap().hash()
}

#[test]
fn a_changed_value_changes_the_hash() {
    assert_ne!(hash(RED), hash(&RED.replace("0.6 }", "0.7 }")));
    assert_ne!(
        hash(RED),
        hash(&RED.replace(", 1]", ", 1.0]")),
        "an integer is no float"
    );
    assert_ne!(
        hash("a = [1, 2]"),
        hash("a = [2, 1]"),
        "array order is data"
    );
    assert_ne!(hash("a = \"b\"\nc = \"\""), hash("a = \"\"\nc = \"b\""));
    assert_ne!(hash("a = 0.0"), hash("a = -0.0"));
}

#[test]
fn comments_and_layout_do_not_change_the_hash() {
    let relaid = "\
[material]
id = 'e4k62kd2pa'    # its id
# A dotted form of the same component.
Material.base_color = [
    0.69387174,
    0.033104766,
    0.019382361,
    1,
]
Material.roughness = 0.6
";
    assert_eq!(hash(RED), hash(relaid));
}

#[test]
fn key_order_does_not_change_the_hash() {
    let reordered = "\
[material]
Material = { roughness = 0.6, base_color = [0.69387174, 0.033104766, 0.019382361, 1] }
id = \"e4k62kd2pa\"
";
    assert_eq!(hash(RED), hash(reordered));
    let json = r#"{"material": {"Material": {"roughness": 0.6,
        "base_color": [0.69387174, 0.033104766, 0.019382361, 1]}, "id": "e4k62kd2pa"}}"#;
    assert_eq!(
        hash(RED),
        json::parse(json).unwrap().hash(),
        "JSON hashes like TOML"
    );
}

#[test]
fn number_text_does_not_change_the_hash() {
    assert_eq!(hash(RED), hash(&RED.replace("0.6 }", "0.600 }")));
    assert_eq!(hash("a = 1e3\nb = 255"), hash("a = 1000.0\nb = 0xff"));
}
