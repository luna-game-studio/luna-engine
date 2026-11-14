//! The doc schema matches the parser, and every function `abi.json` describes has a doc entry.

use std::collections::BTreeSet;

use luna_app::{DocEntry, DocError, DocExample, DocField, parse_doc_file};
use serde_json::{Value, json};

fn read_json(file: &str) -> Value {
    let path = format!("{}/{file}", env!("CARGO_MANIFEST_DIR"));
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

fn keys(v: &Value) -> BTreeSet<String> {
    v.as_object().unwrap().keys().cloned().collect()
}

#[test]
fn the_doc_schema_lists_what_the_parser_reads() {
    let schema = read_json("docs.schema.json");
    let s = |v: &str| v.to_string();
    let field = DocField {
        name: s("x"),
        ty: s("f32"),
        unit: s("m"),
        summary: s("x"),
    };
    let full = DocEntry {
        id: s("a"),
        kind: s("operation"),
        summary: s("a"),
        details: s("a"),
        keywords: vec![s("a")],
        params: vec![field.clone()],
        fields: vec![field.clone()],
        returns: s("a"),
        errors: vec![DocError {
            status: s("INVALID"),
            when: s("a"),
        }],
        examples: vec![DocExample {
            title: s("a"),
            lang: s("json"),
            code: s("{}"),
        }],
        since: s("0.1.0"),
        deprecated: Some(s("a")),
        see_also: vec![s("a")],
        goal: s("a"),
        steps: vec![s("a")],
        refs: vec![s("a")],
        lang: s("zh-Hans"),
        stale: true,
    };
    let entry = &schema["$defs"]["entry"]["properties"];
    assert_eq!(keys(entry), keys(&json!(full)));
    assert_eq!(
        keys(&schema["$defs"]["field"]["properties"]),
        keys(&json!(field))
    );
    assert_eq!(entry["kind"]["enum"], json!(luna_abi::docs::KINDS));
    let errors: Vec<&str> = luna_abi::status::ALL[1..].iter().map(|s| s.1).collect();
    assert_eq!(
        entry["errors"]["items"]["properties"]["status"]["enum"],
        json!(errors)
    );
}

#[test]
fn every_host_and_c_function_has_a_doc_entry_and_every_entry_a_function() {
    let abi = read_json("abi.json");
    let mut wanted = BTreeSet::new();
    for f in abi["functions"].as_array().unwrap() {
        let name = f["name"].as_str().unwrap().to_string();
        for surface in f["surfaces"].as_array().unwrap() {
            let kind = match surface.as_str().unwrap() {
                "host" => "host_function",
                _ => "c_function",
            };
            wanted.insert((kind.to_string(), name.clone()));
        }
    }
    let mut documented = BTreeSet::new();
    for (path, text) in luna_abi::DOCS {
        let entries = parse_doc_file(text).unwrap_or_else(|e| panic!("{path}: {e}"));
        documented.extend(entries.into_iter().map(|e| (e.kind, e.id)));
    }
    let missing: Vec<_> = wanted.difference(&documented).collect();
    let unknown: Vec<_> = documented.difference(&wanted).collect();
    assert!(
        missing.is_empty(),
        "functions without a doc entry: {missing:?}"
    );
    assert!(
        unknown.is_empty(),
        "doc entries naming no function: {unknown:?}"
    );
}
