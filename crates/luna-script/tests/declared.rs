//! API tables declared in JavaScript: a compiled entry runs only against the
//! table the runtime built from the same declaration, so compiled and interpreted agree.

#![cfg(not(target_arch = "wasm32"))]

mod common;

use common::*;
use luna_app::ApiRegistry;
use luna_script::Library;
use serde_json::json;
use std::sync::OnceLock;

/// The API entry's form, reason and detail, and its output for `input`.
fn run(
    name: &str,
    table: &str,
    code: &str,
    input: &[u32],
    library: Option<Library>,
) -> (String, String, Vec<u32>) {
    let mut app = app();
    if let Some(library) = library {
        luna_script::add_library(&mut app, name, library);
    }
    let extra = format!("provides.apis = {{ \"{table}\" = 0 }}\n");
    script(&mut app, name, &extra, code).unwrap();
    let d = app
        .invoke("script.describe", json!({ "module": name }))
        .unwrap();
    let entry = d["functions"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|f| f["key"].as_str().unwrap().contains("/api["));
    let (form, reason) = match entry {
        Some(f) => (
            f["form"].as_str().unwrap().to_string(),
            format!("{} {}", f["reason"], f["detail"]),
        ),
        None => ("unkeyed".into(), String::new()),
    };
    let api = app.api(table).unwrap();
    let bytes: Vec<u8> = input.iter().flat_map(|v| v.to_ne_bytes()).collect();
    let mut out = [0u8; 4];
    let status = api.call_raw(
        0,
        ApiRegistry::Exclusive(&mut app.registry),
        &bytes,
        &mut out,
    );
    assert!(status >= 0, "{name}: status {status}");
    (form, reason, vec![u32::from_ne_bytes(out)])
}

fn build(name: &str, table: &str, code: &str) -> luna_js2rs::testing::Built {
    let module = luna_js2rs::Module {
        name: name.into(),
        files: vec![("main.js".into(), code.into())],
        contracts: Vec::new(),
    };
    let manifest = format!(
        "[module]\nname = \"{name}\"\nversion = \"0.1.0\"\nscript = \"main.js\"\nprovides.apis = {{ \"{table}\" = 0 }}\n"
    );
    luna_js2rs::testing::build(&module, &manifest).unwrap()
}

/// The output must agree with and without a library. Returns the entry's form and reason.
fn compare(name: &str, table: &str, code: &str, input: &[u32]) -> (String, String, Vec<u32>) {
    let built = build(name, table, code);
    let linked = run(name, table, code, input, Some(Library::File(built.library)));
    let interpreted = run(name, table, code, input, None);
    assert_eq!(
        linked.2, interpreted.2,
        "{name}: {linked:?} and {interpreted:?}"
    );
    linked
}

const ENTRY: &str = r#"{ f(cx, { a, b }) { return { r: a * 10 + b }; } }"#;

#[test]
fn a_table_two_api_calls_declare_runs_interpreted() {
    let code = format!(
        r#"import {{ api, record, u32 }} from "luna";
const AB = record("t.dup::AB", {{ a: u32, b: u32 }});
const BA = record("t.dup::BA", {{ b: u32, a: u32 }});
const Out = record("t.dup::Out", {{ r: u32 }});
const Old = api("t.dup.v1", {{ minor: 0 }}, {{ f: {{ since: 0, thread: "any", input: AB, output: Out }} }});
const New = api("t.dup.v1", {{ minor: 0 }}, {{ f: {{ since: 0, thread: "any", input: BA, output: Out }} }});
export function load() {{ api.provide(New, {ENTRY}); }}
"#
    );
    // `New`'s layout: b at 0, a at 4.
    let (form, reason, out) = compare("t.dup", "t.dup.v1", &code, &[2, 1]);
    assert_eq!(out, [12]);
    assert_eq!(form, "interpreted");
    assert!(reason.contains("more than one `api()`"), "{reason}");
}

#[test]
fn a_table_declared_inside_load_runs_interpreted() {
    let code = format!(
        r#"import {{ api, record, u32 }} from "luna";
const Out = record("t.sh::Out", {{ r: u32 }});
const T = api("t.sha.v1", {{ minor: 0 }}, {{ f: {{ since: 0, thread: "any", input: record("t.sh::AB", {{ a: u32, b: u32 }}), output: Out }} }});
export function load() {{
  const T = api("t.shb.v1", {{ minor: 0 }}, {{ f: {{ since: 0, thread: "any", input: record("t.sh::BA", {{ b: u32, a: u32 }}), output: Out }} }});
  api.provide(T, {ENTRY});
}}
"#
    );
    let (form, reason, out) = compare("t.sh", "t.shb.v1", &code, &[2, 1]);
    assert_eq!(out, [12]);
    assert_eq!(form, "interpreted");
    assert!(reason.contains("top-level `const`"), "{reason}");
}

#[test]
fn a_record_of_a_local_function_is_not_luna_s() {
    let code = format!(
        r#"import {{ api, record as rec, u32 }} from "luna";
function record(name, f) {{ return rec(name, {{ pad: u32, ...f }}); }}
const AB = record("t.rec::AB", {{ a: u32, b: u32 }});
const Out = rec("t.rec::Out", {{ r: u32 }});
const T = api("t.rec.v1", {{ minor: 0 }}, {{ f: {{ since: 0, thread: "any", input: AB, output: Out }} }});
export function load() {{ api.provide(T, {ENTRY}); }}
"#
    );
    // The runtime's layout: pad at 0, a at 4, b at 8.
    let (form, reason, out) = compare("t.rec", "t.rec.v1", &code, &[0, 1, 2]);
    assert_eq!(out, [12]);
    assert_eq!(form, "interpreted");
    assert!(reason.contains("not a `record()`"), "{reason}");
}

#[test]
fn field_types_imported_under_other_names_are_luna_s() {
    let code = format!(
        r#"import {{ api, record, u16 as u32, u32 as u16 }} from "luna";
const AB = record("t.al::AB", {{ a: u32, b: u32 }});
const Out = record("t.al::Out", {{ r: u16 }});
const T = api("t.al.v1", {{ minor: 0 }}, {{ f: {{ since: 0, thread: "any", input: AB, output: Out }} }});
export function load() {{ api.provide(T, {ENTRY}); }}
"#
    );
    // Two u16s: a = 1 at 0, b = 2 at 2.
    let (form, _, out) = compare("t.al", "t.al.v1", &code, &[0x0002_0001]);
    assert_eq!(out, [12]);
    assert_eq!(form, "compiled");
}

#[test]
fn an_entry_compiled_against_another_layout_than_the_runtime_s_runs_interpreted() {
    const NAME: &str = "t.ik";
    const TABLE: &str = "t.ik.v1";
    let code = r#"import { api, record, u32 } from "luna";
const AB = record("t.ik::AB", { a: u32, b: u32 });
const Out = record("t.ik::Out", { r: u32 });
const T = api("t.ik.v1", { minor: 0 }, { f: { since: 0, thread: "any", input: AB, output: Out } });
export function load() {
  api.provide(T, { f(cx, { b }) { return { r: b }; } });
}
"#;
    let built = build(NAME, TABLE, code);
    let file = luna_app::NativeLibrary::open(&built.library).unwrap();
    let mut description: serde_json::Value =
        serde_json::from_slice(file.compiled().unwrap()).unwrap();
    let fields = &mut description["layouts"]["apis"][0]["functions"][0]["input"]["fields"];
    fields[0]["name"] = json!("b");
    fields[1]["name"] = json!("a");

    static DESCRIPTION: OnceLock<Vec<u8>> = OnceLock::new();
    DESCRIPTION
        .set(serde_json::to_vec(&description).unwrap())
        .unwrap();
    unsafe extern "C" fn other_layout(out_len: *mut u32) -> *const u8 {
        let description = DESCRIPTION.get().unwrap();
        // SAFETY: the host supplies a writable length and the bytes live as long as the test.
        unsafe { *out_len = description.len() as u32 };
        description.as_ptr()
    }
    unsafe extern "C" fn wrong_layout_call(
        _: u32,
        _: u64,
        _: *const u8,
        _: u32,
        _: *mut u8,
        _: u32,
    ) -> i32 {
        luna_abi::status::INVALID
    }

    let input = &[1, 2];
    let good = run(NAME, TABLE, code, input, Some(Library::File(built.library)));
    assert_eq!(good.0, "compiled");
    assert_eq!(good.2, [2]);
    let mut linked = luna_test_counter_library::linked();
    linked.entries.compiled = Some(other_layout);
    linked.entries.call = Some(wrong_layout_call);
    let before = luna_script::testing::compiled_calls();
    let (form, reason, out) = run(NAME, TABLE, code, input, Some(Library::Linked(linked)));
    assert_eq!(out, [2]);
    assert_eq!(luna_script::testing::compiled_calls(), before);
    assert_eq!(form, "interpreted");
    assert!(reason.contains("another layout of `t.ik.v1`"), "{reason}");
}

#[test]
fn a_declared_record_cannot_be_changed() {
    let code = format!(
        r#"import {{ api, record, u32 }} from "luna";
const AB = record("t.mu::AB", {{ a: u32, b: u32 }});
AB.fields[0].offset = 4;
const Out = record("t.mu::Out", {{ r: u32 }});
const T = api("t.mu.v1", {{ minor: 0 }}, {{ f: {{ since: 0, thread: "any", input: AB, output: Out }} }});
export function load() {{ api.provide(T, {ENTRY}); }}
"#
    );
    let why = script(
        &mut app(),
        "t.mu",
        "provides.apis = { \"t.mu.v1\" = 0 }\n",
        &code,
    )
    .unwrap_err();
    assert!(why.to_string().contains("TypeError"), "{why}");
}
