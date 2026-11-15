//! The generated TypeScript declarations: `luna.d.ts` against the runtime, and
//! `script.describe`, which hands them to agents.

mod common;

use std::collections::BTreeSet;

use serde_json::json;

use oxc_allocator::Allocator;
use oxc_ast::ast::{Declaration, Statement};
use oxc_parser::Parser;
use oxc_span::SourceType;

/// The values (not types) a module exports by declaration.
fn value_exports(path: &str, text: &str) -> BTreeSet<String> {
    let allocator = Allocator::default();
    let source_type = SourceType::from_path(path).unwrap();
    let parsed = Parser::new(&allocator, text, source_type).parse();
    let errors: Vec<_> = parsed.diagnostics.errors().map(|e| e.to_string()).collect();
    assert!(errors.is_empty(), "{path}: {errors:?}");
    let mut names = BTreeSet::new();
    for s in &parsed.program.body {
        let Statement::ExportDeclaration(e) = s else {
            continue;
        };
        match &e.declaration {
            Declaration::VariableDeclaration(v) => {
                let ids = v
                    .declarations
                    .iter()
                    .filter_map(|d| d.id.get_identifier_name());
                names.extend(ids.map(|n| n.to_string()));
            }
            Declaration::FunctionDeclaration(f) => {
                names.extend(f.id.as_ref().map(|i| i.name.to_string()));
            }
            Declaration::ClassDeclaration(c) => {
                names.extend(c.id.as_ref().map(|i| i.name.to_string()));
            }
            _ => {}
        }
    }
    names
}

#[test]
fn luna_d_ts_matches_the_runtime() {
    let runtime = value_exports("luna.js", include_str!("../src/runtime/luna.js"));
    let declared = value_exports("luna.d.ts", luna_script::LUNA_D_TS);
    assert!(runtime.contains("component") && runtime.contains("Status"));
    assert_eq!(runtime, declared);
}

#[test]
fn describe_returns_the_declarations_of_luna_physics_query() {
    let mut app = common::app();
    app.add_module(luna_scene::SceneModule).unwrap();
    app.add_module(luna_physics_module::PhysicsModule::default())
        .unwrap();

    let d = app
        .invoke("script.describe", json!({ "api": "luna.physics.query.v1" }))
        .unwrap();

    let text = d["declarations"].as_str().unwrap();
    assert!(
        text.contains("import { query } from \"luna.physics\"")
            && text.contains("export declare const query: ApiTable<QueryEntries>;")
            && text.contains("  raycast(input: { origin: [number, number, number];"),
        "{text}"
    );
    let docs = d["docs"].as_array().unwrap();
    let raycast = docs
        .iter()
        .find(|e| e["id"] == "luna.physics.query.v1.raycast")
        .unwrap_or_else(|| panic!("{docs:?}"));
    let summary = raycast["summary"].as_str().unwrap();
    assert!(
        summary.starts_with("The first body a ray hits"),
        "{summary}"
    );

    let runtime = app.invoke("script.describe", json!({})).unwrap();
    assert_eq!(runtime["declarations"], luna_script::LUNA_D_TS);
    let one = app.invoke(
        "script.describe",
        json!({ "component": "luna-scene::Transform" }),
    );
    let one = one.unwrap()["declarations"].as_str().unwrap().to_string();
    assert!(
        one.contains("export interface Transform {") && !one.contains("raycast"),
        "{one}"
    );
    for (name, interface) in [
        ("luna-scene::AssetId", "export interface AssetId {"),
        ("luna-scene::Name", "export interface Name {"),
    ] {
        let d = app.invoke("script.describe", json!({ "component": name }));
        let d = d.unwrap()["declarations"].as_str().unwrap().to_string();
        assert!(d.contains(interface), "{d}");
    }
    let none = app.invoke("script.describe", json!({ "channel": "t.none::X" }));
    assert_eq!(none.unwrap_err().status(), luna_abi::status::NOT_FOUND);
}

#[test]
fn script_describe_takes_api_entry_summaries_from_docs_get() {
    let mut app = common::app();
    app.add_module(luna_scene::SceneModule).unwrap();
    app.add_module(luna_physics_module::PhysicsModule::default())
        .unwrap();
    let got = app.invoke("docs.get", json!({ "id": "luna.physics.query.v1.raycast" }));
    let summary = got.unwrap()["entry"]["summary"]
        .as_str()
        .unwrap()
        .to_string();
    let d = app
        .invoke("script.describe", json!({ "api": "luna.physics.query.v1" }))
        .unwrap();
    let text = d["declarations"].as_str().unwrap();
    let line = format!("  /** {summary} (chunk) */\n  raycast(input: {{");
    assert!(text.contains(&line), "{line}\nin\n{text}");
}

#[test]
fn cx_api_and_api_use_of_a_table_name_are_typed_by_the_table() {
    let d = luna_script::LUNA_D_TS;
    assert!(d.contains("export interface ApiTables {}"), "{d}");
    // A table's name gives its entries through `ApiTables`, in load and in a capability.
    assert!(
        d.contains("  use<N extends keyof ApiTables>(table: N): ApiTables[N];"),
        "{d}"
    );
    assert!(
        d.contains("  api<N extends keyof ApiTables>(table: N): ApiTables[N];"),
        "{d}"
    );

    let mut app = common::app();
    app.add_module(luna_scene::SceneModule).unwrap();
    app.add_module(luna_physics_module::PhysicsModule::default())
        .unwrap();
    let text = luna_script::contract_declarations(&mut app, "luna.physics").unwrap();
    // The contract module's declarations extend `ApiTables` with each of its tables.
    let augment = "declare module \"luna\" {\n  interface ApiTables {\n    \"luna.physics.query.v1\": QueryEntries;\n  }\n}\n";
    assert!(text.contains(augment), "{text}");
    assert!(
        text.contains("export declare const query: ApiTable<QueryEntries>;"),
        "{text}"
    );
    assert!(text.contains("export interface QueryEntries {\n"), "{text}");
    value_exports("luna.physics.d.ts", &text);
}

#[test]
fn channel_options_take_a_default() {
    let d = luna_script::LUNA_D_TS;
    let start = d.find("export declare function channel<").unwrap();
    let channel = &d[start..start + d[start..].find(";\n").unwrap()];
    assert!(
        channel.contains(
            "opts?: { capacity?: number; payloadBytes?: number; default?: Partial<Values<F>> }"
        ),
        "{channel}"
    );
}
