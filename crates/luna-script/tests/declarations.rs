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
            && text.contains("export declare const query: ApiTable<{")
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
