//! API tables declared in TypeScript: an entry the typed tier compiled runs only against the
//! table the runtime built from the same declaration, so compiled and interpreted agree.

#![cfg(all(not(target_arch = "wasm32"), feature = "jit"))]

mod common;

use common::*;
use luna_app::{ApiRegistry, App};
use luna_script::testing::{Jit, with_jit};
use serde_json::json;

/// What module `name` of `code`, providing `table`, does in `jit`: its entry's form, reason and
/// detail, and what entry 0 gives for `input`, as u32s.
fn run(name: &str, table: &str, code: &str, input: &[u32], jit: Jit) -> (String, String, Vec<u32>) {
    with_jit(jit, || {
        let mut app: App = app();
        let extra = format!("provides.apis = {{ \"{table}\" = 0 }}\n");
        ts(&mut app, name, &extra, code).unwrap();
        let d = app
            .invoke("script.describe", json!({ "module": name }))
            .unwrap();
        let functions = d["functions"].as_array().cloned().unwrap_or_default();
        let entry = functions
            .iter()
            .find(|f| f["key"].as_str().unwrap().contains("/api["));
        let (form, reason) = match entry {
            Some(f) => (
                f["form"].to_string(),
                format!("{} {}", f["reason"], f["detail"]),
            ),
            None => ("unkeyed".into(), String::new()),
        };
        let api = app.api(table).unwrap();
        let bytes: Vec<u8> = input.iter().flat_map(|v| v.to_ne_bytes()).collect();
        let mut out = vec![0u8; 4];
        let s = api.call_raw(
            0,
            ApiRegistry::Exclusive(&mut app.registry),
            &bytes,
            &mut out,
        );
        assert!(s >= 0, "{name} {jit:?}: status {s}");
        let out = out
            .chunks(4)
            .map(|c| u32::from_ne_bytes(c.try_into().unwrap()));
        (form, reason, out.collect())
    })
}

/// Entry 0's output in the typed tier and interpreted, which must agree, and the typed tier's
/// form and reason for it.
fn compare(name: &str, table: &str, code: &str, input: &[u32]) -> (String, String, Vec<u32>) {
    let tier = run(name, table, code, input, Jit::Wait);
    let interpreted = run(name, table, code, input, Jit::Off);
    assert_eq!(
        tier.2, interpreted.2,
        "{name}: {tier:?} and {interpreted:?}"
    );
    tier
}

const ENTRY: &str =
    r#"{ f(cx: ApiContext, { a, b }: { a: number; b: number }) { return { r: a * 10 + b }; } }"#;

#[test]
fn a_table_two_api_calls_declare_runs_interpreted() {
    let code = format!(
        r#"import {{ api, record, u32 }} from "luna";
import type {{ ApiContext }} from "luna";
const AB = record("t.dup::AB", {{ a: u32, b: u32 }});
const BA = record("t.dup::BA", {{ b: u32, a: u32 }});
const Out = record("t.dup::Out", {{ r: u32 }});
const Old = api("t.dup.v1", {{ minor: 0 }}, {{ f: {{ since: 0, thread: "any", input: AB, output: Out }} }});
const New = api("t.dup.v1", {{ minor: 0 }}, {{ f: {{ since: 0, thread: "any", input: BA, output: Out }} }});
export function load(): void {{ api.provide(New, {ENTRY}); }}
"#
    );
    // `New`'s layout: b at 0, a at 4.
    let (form, reason, out) = compare("t.dup", "t.dup.v1", &code, &[2, 1]);
    assert_eq!(out, [12]);
    assert_eq!(form, "\"interpreted\"");
    assert!(reason.contains("more than one `api()`"), "{reason}");
}

#[test]
fn a_table_declared_inside_load_runs_interpreted() {
    let code = format!(
        r#"import {{ api, record, u32 }} from "luna";
import type {{ ApiContext }} from "luna";
const Out = record("t.sh::Out", {{ r: u32 }});
const T = api("t.sha.v1", {{ minor: 0 }}, {{ f: {{ since: 0, thread: "any", input: record("t.sh::AB", {{ a: u32, b: u32 }}), output: Out }} }});
export function load(): void {{
  const T = api("t.shb.v1", {{ minor: 0 }}, {{ f: {{ since: 0, thread: "any", input: record("t.sh::BA", {{ b: u32, a: u32 }}), output: Out }} }});
  api.provide(T, {ENTRY});
}}
"#
    );
    let (form, reason, out) = compare("t.sh", "t.shb.v1", &code, &[2, 1]);
    assert_eq!(out, [12]);
    assert_eq!(form, "\"interpreted\"");
    assert!(reason.contains("top-level `const`"), "{reason}");
}

#[test]
fn a_record_of_a_local_function_is_not_luna_s() {
    let code = format!(
        r#"import {{ api, record as rec, u32 }} from "luna";
import type {{ ApiContext }} from "luna";
function record(name: string, f: any): any {{ return rec(name, {{ pad: u32, ...f }}); }}
const AB = record("t.rec::AB", {{ a: u32, b: u32 }});
const Out = rec("t.rec::Out", {{ r: u32 }});
const T = api("t.rec.v1", {{ minor: 0 }}, {{ f: {{ since: 0, thread: "any", input: AB, output: Out }} }});
export function load(): void {{ api.provide(T, {ENTRY}); }}
"#
    );
    // The runtime's layout: pad at 0, a at 4, b at 8.
    let (form, reason, out) = compare("t.rec", "t.rec.v1", &code, &[0, 1, 2]);
    assert_eq!(out, [12]);
    assert_eq!(form, "\"interpreted\"");
    assert!(reason.contains("not a `record()`"), "{reason}");
}

#[test]
fn field_types_imported_under_other_names_are_luna_s() {
    let code = format!(
        r#"import {{ api, record, u16 as u32, u32 as u16 }} from "luna";
import type {{ ApiContext }} from "luna";
const AB = record("t.al::AB", {{ a: u32, b: u32 }});
const Out = record("t.al::Out", {{ r: u16 }});
const T = api("t.al.v1", {{ minor: 0 }}, {{ f: {{ since: 0, thread: "any", input: AB, output: Out }} }});
export function load(): void {{ api.provide(T, {ENTRY}); }}
"#
    );
    // Two u16s: a = 1 at 0, b = 2 at 2.
    let (form, _, out) = compare("t.al", "t.al.v1", &code, &[0x0002_0001]);
    assert_eq!(out, [12]);
    assert_eq!(form, "\"jit\"");
}

#[test]
fn an_entry_compiled_against_another_layout_than_the_runtime_s_runs_interpreted() {
    // JavaScript puts the field named `1` first, before `b`; luna lays fields out as written.
    let code = r#"import { api, record, u32 } from "luna";
import type { ApiContext } from "luna";
const AB = record("t.ik::AB", { b: u32, 1: u32 });
const Out = record("t.ik::Out", { r: u32 });
const T = api("t.ik.v1", { minor: 0 }, { f: { since: 0, thread: "any", input: AB, output: Out } });
export function load(): void {
  api.provide(T, { f(cx: ApiContext, { b }: { b: number }) { return { r: b }; } });
}
"#;
    let (form, reason, out) = compare("t.ik", "t.ik.v1", code, &[2, 1]);
    assert_eq!(out, [1]);
    assert_eq!(form, "\"interpreted\"");
    assert!(reason.contains("another layout of `t.ik.v1`"), "{reason}");
}

#[test]
fn a_declared_record_cannot_be_changed() {
    let code = format!(
        r#"import {{ api, record, u32 }} from "luna";
import type {{ ApiContext }} from "luna";
const AB = record("t.mu::AB", {{ a: u32, b: u32 }});
(AB.fields[0] as any).offset = 4;
const Out = record("t.mu::Out", {{ r: u32 }});
const T = api("t.mu.v1", {{ minor: 0 }}, {{ f: {{ since: 0, thread: "any", input: AB, output: Out }} }});
export function load(): void {{ api.provide(T, {ENTRY}); }}
"#
    );
    for jit in [Jit::Wait, Jit::Off] {
        let why = with_jit(jit, || {
            let mut app = app();
            ts(
                &mut app,
                "t.mu",
                "provides.apis = { \"t.mu.v1\" = 0 }\n",
                &code,
            )
            .unwrap_err()
        });
        assert!(why.to_string().contains("TypeError"), "{jit:?}: {why}");
    }
}
