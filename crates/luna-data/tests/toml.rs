//! Reading TOML: positions, number text, TOML 1.1, and messages that say what to write.

use luna_data::{Item, Pos, Value, toml};

/// The item at a path of keys and array indices.
fn get<'a>(item: &'a Item, path: &[&str]) -> &'a Item {
    path.iter().fold(item, |item, step| match &item.value {
        Value::Table(t) => t.get(step).unwrap_or_else(|| panic!("no key {step}")),
        Value::Array(a) => &a[step.parse::<usize>().unwrap()],
        v => panic!("{v:?} has no {step}"),
    })
}

fn pos(line: u32, col: u32) -> Pos {
    Pos { line, col }
}

/// The messages of a text that does not parse, each after its `line:col`.
fn errors(text: &str) -> Vec<String> {
    toml::parse(text)
        .expect_err("the text is refused")
        .iter()
        .map(|d| d.to_string())
        .collect()
}

#[test]
fn every_value_kind_reads_with_its_line_and_column() {
    let text = "\
[scene]
title = \"月光 sonata\"
n = 7
f = 0.5
b = true
list = [1, \"二\", 2.5]
T = { x = 1, y = \"中\", z = 3 }

[[entity]]
name = \"a\"
M.k = 9
";
    let root = toml::parse(text).unwrap();
    let scene = get(&root, &["scene"]);
    assert_eq!(scene.at, pos(1, 1), "a table is where its header is");
    let table = scene.as_table().unwrap();
    let keys: Vec<_> = table.iter().map(|(k, _)| (k.name.as_str(), k.at)).collect();
    assert_eq!(
        keys,
        [
            ("title", pos(2, 1)),
            ("n", pos(3, 1)),
            ("f", pos(4, 1)),
            ("b", pos(5, 1)),
            ("list", pos(6, 1)),
            ("T", pos(7, 1)),
        ],
        "keys in reading order, each at its line and column"
    );
    assert_eq!(get(&root, &["scene", "title"]).at, pos(2, 9));
    assert_eq!(
        get(&root, &["scene", "title"]).value,
        Value::String("月光 sonata".into())
    );
    assert_eq!(get(&root, &["scene", "n"]).value, Value::Int(7));
    assert_eq!(get(&root, &["scene", "n"]).at, pos(3, 5));
    assert_eq!(get(&root, &["scene", "f"]).at, pos(4, 5));
    assert_eq!(get(&root, &["scene", "b"]).value, Value::Bool(true));
    assert_eq!(get(&root, &["scene", "list"]).at, pos(6, 8));
    assert_eq!(get(&root, &["scene", "list", "2"]).at, pos(6, 17));
    assert_eq!(
        get(&root, &["scene", "T", "z"]).at,
        pos(7, 27),
        "columns count characters: 中 is one"
    );
    let entity = get(&root, &["entity", "0"]);
    assert_eq!(entity.at, pos(9, 1), "an entry is where its header is");
    assert_eq!(get(&root, &["entity", "0", "name"]).at, pos(10, 8));
    assert_eq!(get(&root, &["entity", "0", "M", "k"]).at, pos(11, 7));
}

#[test]
fn a_float_keeps_the_text_it_was_written_with() {
    let root = toml::parse("a = 0.50\nb = 1e-7\nc = 0.1\nd = -inf\ne = 3\n").unwrap();
    let float = |k: &str| match &get(&root, &[k]).value {
        Value::Float(f) => f.clone(),
        v => panic!("{k} is {v:?}"),
    };
    assert_eq!(float("a").text.as_deref(), Some("0.50"));
    assert_eq!(float("a").value, 0.5);
    assert_eq!(float("b").text.as_deref(), Some("1e-7"));
    assert_eq!(
        float("c").text.unwrap().parse::<f32>().unwrap(),
        0.1f32,
        "an f32 field reads the text itself, not the f64 rounded again"
    );
    assert_eq!(float("d").value, f64::NEG_INFINITY);
    assert_eq!(
        get(&root, &["e"]).value,
        Value::Int(3),
        "an integer stays one"
    );
}

#[test]
fn toml_1_1_inline_tables_over_several_lines_with_trailing_commas_are_read() {
    let root =
        toml::parse("[scene]\nRigidBody = {\n    shape = \"&crate_shape\",\n    mass = 20,\n}\n")
            .unwrap();
    assert_eq!(
        get(&root, &["scene", "RigidBody", "mass"]).value,
        Value::Int(20)
    );
    assert_eq!(get(&root, &["scene", "RigidBody", "mass"]).at, pos(4, 12));
}

#[test]
fn every_recoverable_syntax_error_is_reported_not_only_the_first() {
    let text = "\
[scene]
a = 1
a = 2
motion_type = static
luna-scene::Transform = {}
mass = 20kg
big = 9223372036854775808
b = [1, 2
";
    assert_eq!(
        errors(text),
        [
            "3:1: `a` is written twice: at 2:1 and 3:1",
            "4:15: a name is a string: write \"static\"",
            "5:1: a full component name is quoted: \"luna-scene::Transform\" = {}",
            "6:8: a number carries no unit: write 20, in the field's unit",
            "7:7: an integer is at most 9223372036854775807",
            "8:10: unclosed array, expected `]`",
        ]
    );
}

#[test]
fn an_inline_table_extended_by_a_dotted_key_says_which_form_to_keep() {
    let text = "\
[scene]
id = \"q5p7tre7gk\"
RigidBody = { mass = 20 }
Transform = { scale = [2, 2, 2] }
Transform.translation = [0, 1, 0]
";
    assert_eq!(
        errors(text),
        [
            "5:1: Transform is an inline table at 4:1; add translation inside its braces, \
          or write every field as Transform.<field> lines"
        ]
    );
}

#[test]
fn minus_zero_without_a_point_says_to_write_minus_zero_point_zero() {
    assert_eq!(
        errors("[scene]\nRigidBody = { mass = -0 }\nx = -0.0\n"),
        ["2:22: -0 is the integer 0; write -0.0 for negative zero"]
    );
}

#[test]
fn an_unquoted_reference_says_to_quote_it() {
    let text = "\
[scene]
MeshInstance = { mesh = @cube.lvgm#14xjzccnr6, material = \"&wood\" }
RigidBody = { shape = &crate_shape }
";
    assert_eq!(
        errors(text),
        [
            "2:25: a reference is a string: write \"@cube.lvgm#14xjzccnr6\"",
            "3:23: a reference is a string: write \"&crate_shape\"",
        ],
        "an unquoted `#` starts a comment, so the rest of its line says nothing more"
    );
}

#[test]
fn a_bare_none_or_a_null_says_to_write_the_empty_string_or_leave_the_key_out() {
    assert_eq!(
        errors("[scene]\nMeshInstance = { material = none }\nRigidBody.shape = null\n"),
        [
            "2:29: there is no none; write \"\" for no entity, or leave the key out for the default",
            "3:19: there is no null; write \"\" for no entity, or leave the key out for the default",
        ]
    );
}

#[test]
fn a_single_entity_table_says_to_write_double_brackets() {
    assert_eq!(
        errors("[scene]\nid = \"q5p7tre7gk\"\n\n[entity]\nname = \"lid\"\n"),
        ["4:2: entities are an array of tables: write [[entity]]"]
    );
}

#[test]
fn an_unquoted_dotted_module_name_in_a_header_says_to_quote_it() {
    let text = "\
[project]
name = \"demo\"

[singleton.luna.script]
ScriptSettings = { eval = 1 }

[importer.luna.render_import.image.when.web]
ImageImport = { max_size = 2048 }

[singleton.demo]
Looks = {}
";
    assert_eq!(
        errors(text),
        [
            "4:12: module names hold dots; quote them: [singleton.\"luna.script\"]",
            "7:11: importer names hold dots; quote them: \
             [importer.\"luna.render_import.image\".when.web]",
        ]
    );
}

#[test]
fn a_header_holding_a_double_colon_names_the_quoted_header() {
    let text = "\
[\"op.combat.damage_zone\"]
summary = \"放置一个伤害区域。\"

[luna-example-gameplay::Inside]
summary = \"区域内的可受伤实体。\"
";
    assert_eq!(
        errors(text),
        ["4:1: a name holding :: is quoted: [\"luna-example-gameplay::Inside\"]"]
    );
    assert_eq!(
        errors("[[game::Wave]]\nn = 1\n"),
        ["1:1: a name holding :: is quoted: [[\"game::Wave\"]]"]
    );
}

#[test]
fn a_date_is_refused_with_a_message_naming_strings_and_numbers() {
    assert_eq!(
        errors("[scene]\nborn = 1979-05-27\nat = 07:32:00\n"),
        [
            "2:8: luna takes no dates; write the value as a string or a number in the field's unit",
            "3:6: luna takes no dates; write the value as a string or a number in the field's unit",
        ]
    );
}
