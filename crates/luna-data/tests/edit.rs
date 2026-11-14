//! Edits: a tool's write of an existing file keeps what it did not change byte for byte.

use luna_data::toml::{self, Width};
use luna_data::{Edit, Table, json};

/// A warehouse: prefab instances, overrides on their parts, removed parts and an added entity.
const WAREHOUSE: &str = r#"# A warehouse floor with crates and the ship: prefab instances, overrides on their parts,
# removed parts and components, and an entity added inside an instance.
[scene]
id = "sjmvgtf2de"
Transform = {}

[[entity]]
name = "floor"
RigidBody = { shape = "&floor_shape", motion_type = "static", layer = 0 }
MeshInstance = { mesh = "@cube.lvgm#14xjzccnr6", material = "&concrete" }
Transform = { translation = [0, -0.5, 0], scale = [20, 0.5, 30] }

[[entity]]
name = "floor_shape"
shape = { kind = "box", half_extents = [20, 0.5, 30] }

[[entity]]
name = "concrete"
Material = { base_color = [0.5, 0.5, 0.48, 1], roughness = 0.95 }

[[entity]]
name = "crate_1"
from = "@prefabs/crate.scene.toml#q5p7tre7gk"
Transform = { translation = [-2, 0.5, 0] }

# A label added under the first crate's lid.
[[entity]]
name = "label"
parent = "crate_1/lid"
MeshInstance.mesh = "@cube.lvgm#14xjzccnr6"
MeshInstance.material = "@materials/red.material.toml#e4k62kd2pa"
Transform = { translation = [0, 0.6, 0], scale = [0.3, 0.05, 0.3] }

# Only the lid of this one is painted.
[[entity]]
name = "crate_2"
from = "@prefabs/crate.scene.toml#q5p7tre7gk"
Transform = { translation = [0, 0.5, 0] }

[[entity]]
name = "crate_2/lid"
MeshInstance = { material = "@materials/red_glossy.material.toml#34ymbsdj8c" }

# A prop: no body, and no lid.
[[entity]]
name = "crate_3"
from = "@prefabs/crate.scene.toml#q5p7tre7gk"
without = ["RigidBody"]
Transform = { translation = [2, 0.5, 0] }

[[entity]]
name = "crate_3/lid"
removed = true

[[entity]]
name = "heavy"
from = "@prefabs/crate_heavy.scene.toml#8fmkxebgn4"
Transform = { translation = [0, 0.5, 3] }

[[entity]]
name = "ship"
from = "@models/ship.gltf#w84e430t70:scene"
Transform = { translation = [0, 0, -20] }
"#;

/// The demo's project file, converted.
const PROJECT: &str = r#"# The luna demo's project: the modules it runs, its first scene and the settings it starts with.
# The directory holding this file is the project root; asset paths are relative to it.
[project]
name = "Luna demo"
version = "0.1.0"
# The scene the demo opens with.
main_scene = "@demo.scene.toml#4nqfxpn5nv"   # the editor sets this
modules = [
    "luna.platform",
    "luna.scene",
]
# Native and script modules: each module's manifest is found below these directories.
module_dirs = ["modules"]

[singleton."luna.script"]
# Agents drive the demo, so they may run code in it.
ScriptSettings = { eval = 1 }
"#;

fn model(text: &str) -> Table {
    toml::parse(text).unwrap().as_table().unwrap().clone()
}

fn edited(text: &str, new: &Table) -> String {
    let mut edit = Edit::open(text, Width::F32).unwrap();
    edit.apply(new);
    edit.text()
}

/// `text` with `from` replaced by `to`, which must occur once.
fn with(text: &str, from: &str, to: &str) -> String {
    assert_eq!(text.matches(from).count(), 1, "{from:?} occurs once");
    text.replace(from, to)
}

#[test]
fn an_unchanged_model_gives_back_the_file_byte_for_byte() {
    for text in [WAREHOUSE, PROJECT] {
        assert_eq!(edited(text, &model(text)), text);
        let sent = json::parse(&json::write_sorted(&toml::parse(text).unwrap())).unwrap();
        assert_eq!(
            edited(text, sent.as_table().unwrap()),
            text,
            "the same model in another key order and without number text"
        );
    }
}

#[test]
fn a_changed_value_keeps_the_comments_above_and_after_it() {
    let new = with(
        PROJECT,
        "@demo.scene.toml#4nqfxpn5nv",
        "@warehouse.scene.toml#sjmvgtf2de",
    );
    assert_eq!(edited(PROJECT, &model(&new)), new);
    let mut edit = Edit::open(PROJECT, Width::F32).unwrap();
    edit.set(
        &["project", "main_scene"],
        &json::parse(r#""@warehouse.scene.toml#sjmvgtf2de""#).unwrap(),
    )
    .unwrap();
    assert_eq!(edit.text(), new, "a set keeps them too");
}

#[test]
fn a_changed_field_inside_an_inline_table_changes_only_that_value() {
    let new = with(
        WAREHOUSE,
        "scale = [20, 0.5, 30] }",
        "scale = [20, 0.5, 40] }",
    );
    assert_eq!(edited(WAREHOUSE, &model(&new)), new);
    let odd =
        "[scene]\nMeshInstance = {mesh=\"@cube.lvgm#14xjzccnr6\",   material = \"&concrete\"}\n";
    let new = with(odd, "&concrete", "&wood");
    assert_eq!(
        edited(odd, &model(&new)),
        new,
        "the other field keeps its spacing"
    );
}

#[test]
fn a_removed_entry_leaves_with_its_comments() {
    let crate_3 = r#"
# A prop: no body, and no lid.
[[entity]]
name = "crate_3"
from = "@prefabs/crate.scene.toml#q5p7tre7gk"
without = ["RigidBody"]
Transform = { translation = [2, 0.5, 0] }

[[entity]]
name = "crate_3/lid"
removed = true
"#;
    let new = with(WAREHOUSE, crate_3, "");
    assert_eq!(edited(WAREHOUSE, &model(&new)), new);
    let mut edit = Edit::open(WAREHOUSE, Width::F32).unwrap();
    assert!(edit.remove(&["entity", "7"]) && edit.remove(&["entity", "7"]));
    assert_eq!(edit.text(), new, "removed by index, the same");
    let new = with(
        PROJECT,
        "# The scene the demo opens with.\nmain_scene = \"@demo.scene.toml#4nqfxpn5nv\"   # the editor sets this\n",
        "",
    );
    assert_eq!(
        edited(PROJECT, &model(&new)),
        new,
        "a key leaves with its comments"
    );
}

#[test]
fn a_new_key_and_a_new_entry_go_to_their_canonical_places() {
    let lamp = "[[entity]]\nname = \"lamp\"\nPointLight = { range = 6, color = [1, 0.8, 0.4] }\n";
    let new = with(
        WAREHOUSE,
        "from = \"@prefabs/crate.scene.toml#q5p7tre7gk\"\nTransform = { translation = [-2, 0.5, 0] }\n",
        &format!(
            "from = \"@prefabs/crate.scene.toml#q5p7tre7gk\"\nwithout = [\"RigidBody\"]\n\
             Transform = {{ translation = [-2, 0.5, 0] }}\n\n{lamp}"
        ),
    );
    let new = with(&new, "layer = 0 }", "layer = 0, sensor = true }");
    assert_eq!(edited(WAREHOUSE, &model(&new)), new);
    let importer = "\n[importer.\"luna.render_import.image\"]\nImageImport = { max_size = 4096 }\n";
    let new = format!("{PROJECT}{importer}");
    assert_eq!(
        edited(PROJECT, &model(&new)),
        new,
        "a new table after the last kept one"
    );
    let mut edit = Edit::open(WAREHOUSE, Width::F32).unwrap();
    let entry = model(lamp);
    let entry = match &entry.get("entity").unwrap().value {
        luna_data::Value::Array(a) => a[0].as_table().unwrap().clone(),
        _ => unreachable!(),
    };
    edit.push_entry("entity", &entry).unwrap();
    assert_eq!(
        edit.text(),
        format!("{WAREHOUSE}\n{lamp}"),
        "a pushed entry goes last"
    );
}

#[test]
fn a_value_that_reads_as_the_new_value_at_its_width_is_kept_as_written() {
    let text = "[scene]\nRigidBody = { mass = 20, friction = 0.50 }\nTransform = { translation = [0.1, 1e1, 0] }\n";
    let new = json::parse(
        r#"{"scene": {"RigidBody": {"mass": 20.0, "friction": 0.5},
            "Transform": {"translation": [0.10000000149011612, 10.0, 0.0]}}}"#,
    )
    .unwrap();
    let new = new.as_table().unwrap();
    assert_eq!(edited(text, new), text);
    let mut edit = Edit::open(text, Width::F64).unwrap();
    edit.apply(new);
    assert_eq!(
        edit.text(),
        with(text, "[0.1, 1e1, 0]", "[0.10000000149011612, 10, 0]"),
        "an f64 field's 0.1 is another number"
    );
}

#[test]
fn entries_matched_by_name_keep_their_comments_when_the_order_changes() {
    let blocks: Vec<&str> = WAREHOUSE.trim_end().split("\n\n").collect();
    // The scene, then crate_2 and its lid, the ship, and the rest in their order.
    let order = [0, 6, 7, 11, 1, 2, 3, 4, 5, 8, 9, 10];
    let moved: Vec<&str> = order.iter().map(|&i| blocks[i]).collect();
    let new = moved.join("\n\n") + "\n";
    assert!(
        new.starts_with(blocks[0])
            && new.contains(
                "\n\n# Only the lid of this one is painted.\n[[entity]]\nname = \"crate_2\""
            )
    );
    assert_eq!(edited(WAREHOUSE, &model(&new)), new);
    let renamed = with(&new, "name = \"heavy\"", "name = \"heavy_1\"");
    assert_eq!(
        edited(WAREHOUSE, &model(&renamed)),
        renamed,
        "a renamed entry is a new one"
    );
}

#[test]
fn a_float_with_text_replaces_a_value_that_differs_only_past_f32_precision() {
    use luna_data::{Float, Item, Value};
    let text = "[scene]\nRange = { value = 0.12345679 }\n";
    let mut new = model(text);
    let range = new.get_mut("scene").unwrap();
    let Value::Table(scene) = &mut range.value else {
        unreachable!()
    };
    let Value::Table(r) = &mut scene.get_mut("Range").unwrap().value else {
        unreachable!()
    };
    let value = Float {
        value: 0.123_456_789_012_345,
        text: Some("0.123456789012345".into()),
    };
    r.insert("value", Item::new(Value::Float(value)));
    assert_eq!(
        edited(text, &new),
        "[scene]\nRange = { value = 0.123456789012345 }\n",
        "the text says which width the number has"
    );
}
