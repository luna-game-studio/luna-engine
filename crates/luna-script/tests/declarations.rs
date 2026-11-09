//! The generated TypeScript declarations: `luna.d.ts` against the runtime.

use std::collections::BTreeSet;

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
