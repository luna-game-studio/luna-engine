//! Reading and writing documents and values.

use luna_format::{Op, Value, parse, write};

#[test]
fn a_messy_file_is_written_in_canonical_layout() {
    let messy = "// file\n[scene   id=4nqfxpn5nv]\n\n\nTransform.translation=(0,1,  2)   // up\n\
                 Looks.materials = [&a,\n   &b,]\n[entity a]\nMaterial.roughness =0.5\n\n\n\
                 shape = {kind=box,half_extents=(1,1,1),}\n\
                 tags = [\"the_first_long_tag\", \"the_second_long_tag\", \"the_third_long_tag\", \
                 \"the_fourth_long_tag\", \"the_fifth\"]\n// done\n\n";
    let doc = parse(messy).unwrap();
    assert_eq!(
        write(&doc),
        "// file\n[scene id=4nqfxpn5nv]\nTransform.translation = (0, 1, 2) // up\n\
         Looks.materials = [&a, &b]\n\n[entity a]\nMaterial.roughness = 0.5\n\
         shape = {kind = box, half_extents = (1, 1, 1)}\ntags = [\n    \"the_first_long_tag\",\n    \
         \"the_second_long_tag\",\n    \"the_third_long_tag\",\n    \"the_fourth_long_tag\",\n    \
         \"the_fifth\",\n]\n// done\n"
    );
}

#[test]
fn comments_stay_with_the_section_or_line_after_them() {
    let text = "// head\n[scene] // header\n// before a\na = 1 // after a\n// before b\n-b\n\n\
                // before entity\n[entity e]\nc\n// end\n";
    let doc = parse(text).unwrap();
    let [scene, entity] = &doc.sections[..] else {
        panic!("two sections")
    };
    assert_eq!(scene.comments, [" head"]);
    assert_eq!(scene.comment.as_deref(), Some(" header"));
    assert_eq!(scene.lines[0].comments, [" before a"]);
    assert_eq!(scene.lines[0].comment.as_deref(), Some(" after a"));
    assert_eq!(scene.lines[1].comments, [" before b"]);
    assert_eq!(scene.lines[1].op, Op::Remove);
    assert!(scene.end_comments.is_empty());
    assert_eq!(entity.comments, [" before entity"]);
    assert_eq!(entity.lines[0].op, Op::Add);
    assert_eq!(entity.end_comments, [" end"]);
    assert_eq!(write(&doc), text);
}

#[test]
fn errors_name_the_line_and_column() {
    let cases = [
        (
            "[scene]\nTransform.translation = (0, 1\n",
            "2:25",
            "unclosed `(`",
        ),
        (
            "[scene]\nRigidBody.mass = 5 kg\n",
            "2:20",
            "end of the line",
        ),
        ("[scene]\nMaterial.base_color = #12345\n", "2:23", "colour"),
        ("[scene]\nLooks.cube = @cube.lvgm#ABC\n", "2:25", "asset id"),
        ("[scene id=4nqfxpn5n]\n", "1:11", "asset id"),
        (
            "[scene]\nx = [1, // a comment\n 2]\n",
            "2:9",
            "comment inside a value",
        ),
        ("Transform\n", "1:1", "before the first section"),
        ("[scene]\nname = \"a\\qb\"\n", "2:10", "unknown escape"),
        ("[scene format=2]\n", "1:1", "format version 2"),
    ];
    for (text, at, message) in cases {
        let e = parse(text).expect_err(text).to_string();
        assert!(
            e.starts_with(&format!("{at}: ")) && e.contains(message),
            "{text:?}: {e}"
        );
    }
}

#[test]
fn a_bom_is_dropped_and_crlf_is_read_as_lf() {
    let doc = parse("\u{feff}[scene]\r\nTransform // up\r\n").unwrap();
    assert_eq!(write(&doc), "[scene]\nTransform // up\n");
}

#[test]
fn text_blocks_drop_the_closing_line_indentation() {
    let text = "[docs]\n\n[example]\ncode = \"\"\"\n    a\n\n      b\n    \"\"\"\n";
    let doc = parse(text).unwrap();
    assert_eq!(
        doc.sections[1].lines[0].op,
        Op::Set(Value::Text("a\n\n  b\n".into()))
    );
    assert_eq!(write(&doc), text);
}

#[test]
fn a_text_line_indented_less_than_its_closing_quotes_is_an_error() {
    let e = parse("[docs]\ncode = \"\"\"\n    a\n  b\n    \"\"\"\n").unwrap_err();
    assert_eq!((e.line, e.col), (4, 1), "{e}");
}

#[test]
fn every_value_form_reads_and_writes_back() {
    for text in [
        "true",
        "-3",
        "0.5",
        "-1e-3",
        "inf",
        "-inf",
        "nan",
        "5kg",
        "12m/s",
        "50%",
        "none",
        "static",
        "luna-scene::Transform",
        "root/scene/hull",
        "7n6g68cgg2",
        "\"a \\\"b\\\"\\n\\t\"",
        "#d93326",
        "#d9332680",
        "(0, 1.5, -2)",
        "[&red, &crate_2/lid]",
        "{kind = box, half_extents = (2, 1, 2)}",
        "@materials/red.luna#e4k62kd2pa",
        "@models/ship.gltf#w84e430t70:textures/hull_albedo",
        "@\"my dir/a.png\"#2jcsb9g1a3",
        "@cube.lvgm",
        "base64\"AAECAw==\"",
        "[]",
    ] {
        let v = Value::parse_one(text).unwrap_or_else(|e| panic!("{text}: {e}"));
        assert_eq!(v.to_text(), text);
    }
    let one = |t| Value::parse_one(t).unwrap();
    assert_eq!(one("0xff"), Value::Int(255));
    assert_eq!(one("0b101"), Value::Int(5));
    assert_eq!(one("1_000_000"), Value::Int(1_000_000));
    assert_eq!(one("\"\\u{1f600}\""), Value::Str("😀".into()));
    assert_eq!(
        one("5kg"),
        Value::Number {
            value: 5.0,
            unit: "kg".into()
        }
    );
    assert_eq!(
        one("#D9332680"),
        Value::Color([0xd9, 0x33, 0x26, 0x80], true)
    );
    assert_eq!(one("7n6g68cgg2"), Value::Word("7n6g68cgg2".into()));
    assert_eq!(one("base64\"AAECAw==\""), Value::Bytes(vec![0, 1, 2, 3]));
    assert_eq!(
        one("@\"my dir/a.png\"#2jcsb9g1a3:a/b"),
        Value::Asset {
            path: "my dir/a.png".into(),
            id: Some("2jcsb9g1a3".into()),
            part: Some("a/b".into())
        }
    );
    for bad in [
        "5kgs",
        "a%b",
        "1, 2",
        "@cube.lvgm#7n6g68cgg",
        "&",
        "base64\"AAE\"",
    ] {
        assert!(Value::parse_one(bad).is_err(), "{bad}");
    }
}

#[test]
fn floats_are_written_in_their_shortest_round_trip_form() {
    for (x, text) in [
        (0.0, "0"),
        (-0.0, "-0.0"),
        (1.0, "1"),
        (0.1, "0.1"),
        (-2.5, "-2.5"),
        (100.0, "100"),
        (1e-7, "1e-7"),
        (1e20, "1e20"),
        (f32::MAX, "3.4028235e38"),
        (f32::INFINITY, "inf"),
        (f32::NEG_INFINITY, "-inf"),
        (f32::NAN, "nan"),
    ] {
        assert_eq!(Value::float(x).to_text(), text);
    }
    let read = |v: Value| match v {
        Value::Int(i) => i as f32,
        Value::Float { text, value } => {
            let x: f32 = text.parse().unwrap();
            assert!(
                x.to_bits() == (value as f32).to_bits() || x.is_nan(),
                "{text}"
            );
            x
        }
        v => panic!("{v:?}"),
    };
    for bits in (0..=u32::MAX)
        .step_by(65_521)
        .chain([0x8000_0000, 1, 0x7f7f_ffff])
    {
        let x = f32::from_bits(bits);
        let text = Value::float(x).to_text();
        let back = read(Value::parse_one(&text).unwrap());
        assert!(
            back.to_bits() == x.to_bits() || (x.is_nan() && back.is_nan()),
            "{x:e} written as {text}"
        );
    }
}

#[test]
fn numbers_with_units_convert_to_the_base_unit() {
    let in_ = |t: &str, unit| Value::parse_one(t).unwrap().number_in(unit).unwrap();
    assert!((in_("90deg", "rad") - std::f64::consts::FRAC_PI_2).abs() < 1e-12);
    assert!((in_("1turn", "deg") - 360.0).abs() < 1e-9);
    assert!((in_("0.5s", "ms") - 500.0).abs() < 1e-9);
    assert_eq!(in_("5000kg", "kg"), 5000.0);
    assert_eq!(in_("36km", "m"), 36000.0);
    assert_eq!(in_("2.5", "kg"), 2.5);
    assert_eq!(in_("3", "px"), 3.0);
    assert_eq!(Value::number(5000.0, "kg").to_text(), "5000kg");
    assert_eq!(Value::number(0.1, "m").to_text(), "0.1m");
}

#[test]
fn a_unit_of_another_dimension_is_refused() {
    let e = Value::parse_one("5kg").unwrap().number_in("m").unwrap_err();
    assert!(e.contains("mass") && e.contains("length"), "{e}");
    assert!(Value::parse_one("5").unwrap().number_in("parsec").is_err());
    assert!(Value::parse_one("static").unwrap().number_in("m").is_err());
}
