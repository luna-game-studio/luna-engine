//! The doc schema matches what `docs.get` returns, and every function `abi.json` describes has
//! its doc file, joined with its declaration there.

use std::collections::BTreeSet;
use std::path::Path;

use luna_app::{App, DocEntry, DocError, DocExample, DocField};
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
        title: s("a"),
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
        lang: s("zh-CN"),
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

fn get(app: &mut App, id: &str) -> Value {
    app.invoke("docs.get", json!({ "id": id })).unwrap()["entry"].clone()
}

#[test]
fn a_c_function_file_gives_its_param_descriptions_with_c_types_from_abi_json() {
    let e = get(&mut App::new(), "luna_docs_get");
    assert_eq!(e["kind"], "c_function");
    assert_eq!(
        e["params"],
        json!([
            {"name": "app", "type": "LunaApp*", "summary": "The App."},
            {"name": "id", "type": "const char*", "summary": "The id."},
            {"name": "id_len", "type": "size_t", "summary": "Length of `id` in bytes."},
            {"name": "out", "type": "LunaBuf*",
             "summary": "Receives the JSON; release it with `luna_buf_free`."},
        ])
    );
    assert_eq!(e["returns"], "LunaStatus");
    assert_eq!(e["since"], "2.5");
    assert_eq!(
        e["errors"],
        json!([{"status": "NOT_FOUND", "when": "no loaded module documents `id`"}])
    );
}

#[test]
fn a_host_function_file_gives_its_param_descriptions_with_c_types_from_abi_json() {
    let mut app = App::new();
    let e = get(&mut app, "log");
    assert_eq!(e["kind"], "host_function");
    assert_eq!(
        e["params"][0],
        json!({"name": "level", "type": "uint32_t", "summary": "0 error, 1 warn, 2 info, 3 debug."})
    );
    assert_eq!(
        (&e["returns"], &e["since"]),
        (&json!("void"), &json!("2.0"))
    );
    let e = get(&mut app, "get");
    assert_eq!(e["deprecated"], "use read_component", "from abi.json");
}

#[test]
fn every_abi_json_function_has_its_file_and_every_file_names_one() {
    let abi = read_json("abi.json");
    let mut wanted = BTreeSet::new();
    for f in abi["functions"].as_array().unwrap() {
        let name = f["name"].as_str().unwrap().to_string();
        for surface in f["surfaces"].as_array().unwrap() {
            let kind = match surface.as_str().unwrap() {
                "host" => "host_function",
                _ => "c_function",
            };
            wanted.insert(format!("{kind}/{name}.md"));
        }
    }
    let docs = Path::new(env!("CARGO_MANIFEST_DIR")).join("docs");
    let files: BTreeSet<String> = luna_abi::docs::kind_files(&docs).into_iter().collect();
    let missing: Vec<_> = wanted.difference(&files).collect();
    let unknown: Vec<_> = files.difference(&wanted).collect();
    assert!(
        missing.is_empty(),
        "functions without a doc file: {missing:?}"
    );
    assert!(
        unknown.is_empty(),
        "doc files naming no function: {unknown:?}"
    );
    luna_app::testing::check_docs(App::new, luna_app::CORE).unwrap();
}

/// An App reading the core's doc files from a docs root holding `files` (path under the root,
/// text) and no other.
fn rooted(name: &str, files: &[(&str, String)]) -> impl Fn() -> App + use<> {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&root);
    for (path, text) in files {
        std::fs::create_dir_all(root.join(path).parent().unwrap()).unwrap();
        std::fs::write(root.join(path), text).unwrap();
    }
    move || {
        let mut app = App::new();
        app.set_docs_root(Some(root.clone()));
        app
    }
}

fn file(path: &str) -> String {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    std::fs::read_to_string(root.join(path)).unwrap()
}

const LOG: &str = "crates/luna-abi/docs/host_function/log.md";
const DOCS_GET: &str = "crates/luna-abi/docs/c_function/luna_docs_get.md";

#[test]
fn a_c_function_s_doc_comment_and_a_host_function_s_abi_json_doc_are_not_read() {
    let log = file(LOG).replace("summary = \"Logs", "summary = \"Writes");
    let get_doc = file(DOCS_GET).replace("summary = \"Writes", "summary = \"Puts");
    let app = rooted("abi-docs-files", &[(LOG, log), (DOCS_GET, get_doc)]);
    let mut app = app();
    let summary = get(&mut app, "log")["summary"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(summary.starts_with("Writes a UTF-8 message"), "{summary}");
    let doc = read_json("abi.json")["functions"][0]["doc"].clone();
    assert!(
        doc.as_str().unwrap().starts_with("Logs"),
        "abi.json keeps its own: {doc}"
    );
    let summary = get(&mut app, "luna_docs_get")["summary"].clone();
    assert!(
        summary.as_str().unwrap().starts_with("Puts the doc entry"),
        "{summary}"
    );
    // The `///` cbindgen copies into `luna.h` still says "Writes": the file was served.
    let capi = file("crates/luna-capi/src/module.rs");
    let before = &capi[..capi
        .find("pub unsafe extern \"C\" fn luna_docs_get(")
        .unwrap()];
    let comment = before.rsplit("\n\n").next().unwrap();
    assert!(
        comment.starts_with("/// Writes the doc entry `id`"),
        "luna_docs_get's comment: {comment}"
    );
}

#[test]
fn a_host_or_c_function_errors_item_takes_a_status_of_the_status_table() {
    let get_doc = file(DOCS_GET).replace("- `NOT_FOUND`:", "- `MISSING`:");
    let app = rooted("abi-docs-status", &[(DOCS_GET, get_doc.clone())]);
    let problems = luna_app::testing::check_docs(app, luna_app::CORE).unwrap_err();
    let line = get_doc
        .lines()
        .position(|l| l.contains("`MISSING`"))
        .unwrap()
        + 1;
    let statuses: Vec<&str> = luna_abi::status::ALL[1..].iter().map(|s| s.1).collect();
    assert_eq!(
        problems,
        [format!(
            "`luna.core`: doc file {DOCS_GET}:{line}:3: \"MISSING\" is not a status; the \
             statuses: {}",
            statuses.join(", ")
        )]
    );
}
