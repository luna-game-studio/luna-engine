//! Schema types through documents, and `[when]` sections.

use luna_format::{Op, Value, from_document, parse, to_document, write};
use serde::{Deserialize, Serialize};

#[derive(Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    name: String,
    version: String,
    #[serde(default)]
    contract: Contract,
    #[serde(default)]
    requires: Vec<Requires>,
    docs: Option<String>,
}

#[derive(Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Contract {
    #[serde(serialize_with = "luna_format::word")]
    components: Vec<String>,
    #[serde(default, serialize_with = "luna_format::word")]
    channels: Vec<String>,
}

/// A lower-case serde name makes the type a section kind.
#[derive(Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename = "requires", deny_unknown_fields)]
struct Requires {
    name: String,
    #[serde(serialize_with = "luna_format::attr")]
    version: String,
}

#[derive(Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Docs {
    #[serde(default)]
    entry: Vec<Entry>,
}

#[derive(Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename = "entry", deny_unknown_fields)]
struct Entry {
    id: String,
    #[serde(serialize_with = "luna_format::attr")]
    kind: Kind,
    summary: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    fields: Vec<Field>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    examples: Vec<Example>,
}

#[derive(Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Kind {
    Component,
    Operation,
}

#[derive(Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Field {
    name: String,
    #[serde(rename = "type")]
    ty: String,
    count: Option<u32>,
}

#[derive(Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename = "example", deny_unknown_fields)]
struct Example {
    #[serde(serialize_with = "luna_format::attr_word")]
    lang: String,
    scale: f32,
    code: String,
}

const MANIFEST: &str = "// The combat module.\n[module game.combat]\nversion = \"0.1.0\"\n\
    contract.components = [luna-example-gameplay::Health, \"luna-example-gameplay::Inside\"]\n\
    contract.channels = [luna-example-gameplay::HitEvent]\n\n\
    [requires luna.physics version=\"^0.1\"]\n\n[requires luna.logic]\nversion = \"^0.2\"\n";

const DOCS: &str = "[docs]\n\n[entry op.combat.zone kind=operation]\nsummary = \"Place a zone.\"\n\n\
    [example lang=eval scale=0.1]\ncode = \"\"\"\n    luna.invoke(\"physics.step\");\n    \"\"\"\n\n\
    [entry Health kind=component]\nsummary = \"Health.\"\n\
    fields = [{name = current, type = f32}, {name = slots, type = \"entity[8]\", count = 8}]\n";

#[test]
fn a_schema_type_round_trips_through_sections() {
    let m: Manifest = from_document(&parse(MANIFEST).unwrap()).unwrap();
    assert_eq!(
        m,
        Manifest {
            name: "game.combat".into(),
            version: "0.1.0".into(),
            contract: Contract {
                components: vec![
                    "luna-example-gameplay::Health".into(),
                    "luna-example-gameplay::Inside".into()
                ],
                channels: vec!["luna-example-gameplay::HitEvent".into()],
            },
            requires: vec![
                Requires {
                    name: "luna.physics".into(),
                    version: "^0.1".into()
                },
                Requires {
                    name: "luna.logic".into(),
                    version: "^0.2".into()
                },
            ],
            docs: None,
        }
    );
    let text = write(&to_document(&m, "module").unwrap());
    assert_eq!(
        text,
        "[module game.combat]\nversion = \"0.1.0\"\ncontract.components = \
         [luna-example-gameplay::Health, luna-example-gameplay::Inside]\n\
         contract.channels = [luna-example-gameplay::HitEvent]\n\n\
         [requires luna.physics version=\"^0.1\"]\n\n[requires luna.logic version=\"^0.2\"]\n"
    );
    // The marks shape the text only: JSON sees plain strings.
    assert_eq!(
        serde_json::to_value(&m.requires[0]).unwrap(),
        serde_json::json!({"name": "luna.physics", "version": "^0.1"})
    );
    assert_eq!(
        serde_json::to_value(&m.contract).unwrap()["channels"],
        serde_json::json!(["luna-example-gameplay::HitEvent"])
    );
    assert_eq!(
        from_document::<Manifest>(&parse(&text).unwrap()).unwrap(),
        m
    );

    // `[example]` sections belong to the `[entry]` before them.
    let d: Docs = from_document(&parse(DOCS).unwrap()).unwrap();
    assert_eq!(d.entry.len(), 2);
    assert_eq!(d.entry[0].id, "op.combat.zone");
    assert_eq!(d.entry[0].kind, Kind::Operation);
    assert_eq!(
        d.entry[0].examples,
        [Example {
            lang: "eval".into(),
            scale: 0.1,
            code: "luna.invoke(\"physics.step\");\n".into()
        }]
    );
    assert!(d.entry[1].examples.is_empty());
    assert_eq!(d.entry[1].fields[1].ty, "entity[8]");
    assert_eq!(d.entry[1].fields[1].count, Some(8));
    let again = write(&to_document(&d, "docs").unwrap());
    assert!(
        again.contains(
            "\n[entry op.combat.zone kind=operation]\nsummary = \"Place a zone.\"\n\n\
             [example lang=eval]\nscale = 0.1\ncode = \"\"\"\n"
        ),
        "{again}"
    );
    assert_eq!(from_document::<Docs>(&parse(&again).unwrap()).unwrap(), d);
}

#[test]
fn unknown_fields_and_sections_are_refused_at_their_line() {
    let at = |text: &str| {
        let e = from_document::<Manifest>(&parse(text).unwrap()).unwrap_err();
        (e.line, e.col, e.message)
    };
    let (line, col, message) = at("[module m]\nversion = \"1\"\nverison = \"2\"\n");
    assert_eq!((line, col), (3, 1));
    assert!(message.contains("verison"), "{message}");
    let (line, _, message) = at("[module m]\nversion = \"1\"\ncontract.componets = []\n");
    assert_eq!(line, 3);
    assert!(message.contains("componets"), "{message}");
    let (line, _, message) = at("[module m]\nversion = \"1\"\n\n[needs x]\nversion = \"1\"\n");
    assert_eq!(line, 4);
    assert!(message.contains("needs"), "{message}");
    let (line, _, message) = at("[module m]\nversion = 1\n");
    assert_eq!(line, 2);
    assert!(message.contains("string"), "{message}");
    let (line, _, message) = at("[module m]\n\n[requires x]\n");
    assert_eq!(line, 3);
    assert!(message.contains("version"), "{message}");
}

#[test]
fn when_sections_apply_only_for_active_tags() {
    let doc = parse(
        "[project]\nsize = 1\ncolor = 1\n\n[when web]\nsize = 2\n\n[when web release]\nsize = 3\n\
         color = 3\n\n[when native]\nsize = 4\n\n[importer x]\nsize = 10\n\n[when web]\nsize = 11\n",
    )
    .unwrap();
    let values = |tags: &[&str]| -> Vec<(String, String, i64)> {
        let resolved = doc.resolve(tags);
        resolved
            .sections
            .iter()
            .flat_map(|s| {
                s.lines.iter().map(move |l| {
                    let Op::Set(Value::Int(v)) = l.op else {
                        panic!()
                    };
                    (s.kind.clone(), l.key.clone(), v)
                })
            })
            .collect()
    };
    let row = |k: &str, key: &str, v| (k.to_string(), key.to_string(), v);
    assert_eq!(
        values(&[]),
        [
            row("project", "size", 1),
            row("project", "color", 1),
            row("importer", "size", 10)
        ]
    );
    assert_eq!(
        values(&["web"]),
        [
            row("project", "size", 2),
            row("project", "color", 1),
            row("importer", "size", 11)
        ]
    );
    assert_eq!(
        values(&["release", "web"]),
        [
            row("project", "size", 3),
            row("project", "color", 3),
            row("importer", "size", 11)
        ]
    );
}
