//! TypeScript to ES2022 JavaScript with oxc, as luna's script host transforms script modules,
//! and the bench script and luna's runtime as sources.

use std::path::Path;

use oxc_allocator::Allocator;
use oxc_codegen::Codegen;
use oxc_parser::Parser;
use oxc_semantic::SemanticBuilder;
use oxc_span::SourceType;
use oxc_transformer::{TransformOptions, Transformer};

/// The bench script module.
pub const BENCH_TS: &str = include_str!("../../scripts/bench.ts");
/// luna's `luna` runtime module, unchanged.
pub const LUNA_JS: &str = include_str!("../../../../crates/luna-script/src/runtime/luna.js");
/// luna's runtime with one line added: `system()` hands each `run` function to the raw object
/// (`raw.on_system(index, run)`), so the harness can find the closures a compiled module
/// replaces. Nothing else changes.
pub fn luna_js() -> String {
    let anchor = "  const sys = { name: d.name, run: d.run, views, chunk: null };\n";
    assert!(LUNA_JS.contains(anchor), "luna.js changed: update the hook");
    LUNA_JS.replace(
        anchor,
        &format!("{anchor}  if (raw.on_system) raw.on_system(index, d.run);\n"),
    )
}

/// The raw object the runtime takes, over the harness's host functions.
pub const RAW_JS: &str = include_str!("../../scripts/raw.js");

/// `text` (TypeScript) as JavaScript.
pub fn transform(path: &str, text: &str) -> String {
    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, text, SourceType::ts().with_module(true)).parse();
    assert!(
        parsed.diagnostics.errors().next().is_none(),
        "{path}: syntax error"
    );
    let mut program = parsed.program;
    let semantic = SemanticBuilder::new().with_enum_eval(true).build(&program);
    let scoping = semantic.semantic.into_scoping();
    let options = TransformOptions::from_target("es2022").expect("es2022 is a target");
    let done = Transformer::new(&allocator, Path::new(path), &options)
        .build_with_scoping(scoping, &mut program);
    assert!(
        done.diagnostics.errors().next().is_none(),
        "{path}: transform error"
    );
    Codegen::new().build(&program).code
}

/// The bench script as JavaScript.
pub fn bench_js() -> String {
    transform("bench.ts", BENCH_TS)
}
