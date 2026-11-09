//! ES modules as functions, for an engine that cannot load a module in the middle of a call:
//! a browser loads ES modules only asynchronously, while a script module's top level and its
//! `load()` run inside `App::add_module`.
//!
//! A module becomes `(function (__luna_import, __luna_exports) { … })`. Its exports are getters
//! on `__luna_exports`, defined before anything else runs, so a module in an import cycle sees
//! the other's function declarations, as with ES modules. Its imports are calls of
//! `__luna_import(name)` in their source order, and every reference to an imported binding reads
//! the imported module's exports object, so bindings stay live.

use std::collections::HashMap;

use oxc_allocator::Allocator;
use oxc_ast::AstKind;
use oxc_ast::ast::{
    Declaration, ExportDefaultDeclarationKind, ImportDeclarationSpecifier, ModuleDeclaration,
    StringLiteral,
};
use oxc_parser::Parser;
use oxc_semantic::SemanticBuilder;
use oxc_span::{GetSpan, SourceType, Span};

/// A module rewritten as a function.
pub(crate) struct FunctionModule {
    /// `(function (__luna_import, __luna_exports) { … })`, which evaluates to the module's body.
    pub(crate) code: String,
    /// The modules it imports, by the names `link` gave, in source order.
    pub(crate) imports: Vec<String>,
    source: String,
    /// Per edit: its start and end in `source`, then in `code`.
    edits: Vec<[usize; 4]>,
}

const HEADER: &str = "(function (__luna_import, __luna_exports) {\"use strict\"; ";

fn quote(s: &str) -> String {
    serde_json::Value::from(s).to_string()
}

fn specifier(s: &StringLiteral) -> String {
    s.value.as_str().unwrap_or_default().to_string()
}

/// Rewrites `js`, ES module `name`, as a function; `link` names the module an import
/// specifier leads to.
pub(crate) fn function_module(
    name: &str,
    js: &str,
    link: impl Fn(&str) -> Option<String>,
) -> Result<FunctionModule, String> {
    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, js, SourceType::mjs()).parse();
    if let Some(e) = parsed.diagnostics.errors().next() {
        return Err(format!("{name}: {}", e.message));
    }
    let program = parsed.program;
    let semantic = SemanticBuilder::new()
        .with_build_nodes(true)
        .build(&program)
        .semantic;
    let declarations = || {
        program
            .body
            .iter()
            .filter_map(|s| s.as_module_declaration())
    };

    let mut imports: Vec<String> = Vec::new();
    let mut import = |spec: &str| -> Result<usize, String> {
        let target = link(spec).ok_or_else(|| format!("{name} imports `{spec}`, unresolved"))?;
        Ok(match imports.iter().position(|i| *i == target) {
            Some(k) => k,
            None => {
                imports.push(target);
                imports.len() - 1
            }
        })
    };
    let member = |k: usize, field: &str| format!("__luna_i{k}[{}]", quote(field));
    // (start, end, replacement) in `js`.
    let mut edits: Vec<(u32, u32, String)> = Vec::new();
    let mut removed: Vec<Span> = Vec::new();
    // Local binding name to the expression that reads it.
    let mut imported: HashMap<String, String> = HashMap::new();
    let mut symbols = Vec::new();
    for d in declarations() {
        let ModuleDeclaration::ImportDeclaration(d) = d else {
            continue;
        };
        let k = import(&specifier(&d.source))?;
        removed.push(d.span);
        for s in d.specifiers.iter().flatten() {
            let (local, value) = match s {
                ImportDeclarationSpecifier::ImportSpecifier(s) => {
                    (&s.local, member(k, &s.imported.name()))
                }
                ImportDeclarationSpecifier::ImportDefaultSpecifier(s) => {
                    (&s.local, member(k, "default"))
                }
                ImportDeclarationSpecifier::ImportNamespaceSpecifier(s) => {
                    (&s.local, format!("__luna_i{k}"))
                }
            };
            imported.insert(local.name.to_string(), value.clone());
            symbols.push((local.symbol_id(), value));
        }
    }

    // (exported name, expression), and modules whose exports are all re-exported.
    let mut exports: Vec<(String, String)> = Vec::new();
    let mut stars = Vec::new();
    let local = |name: &str| imported.get(name).cloned().unwrap_or_else(|| name.into());
    for d in declarations() {
        match d {
            ModuleDeclaration::ExportDeclaration(d) => {
                let decl = &d.declaration;
                edits.push((d.span.start, decl.span().start, String::new()));
                let ids = match decl {
                    Declaration::VariableDeclaration(v) => v
                        .declarations
                        .iter()
                        .flat_map(|d| d.id.get_binding_identifiers())
                        .collect(),
                    other => other.id().into_iter().collect::<Vec<_>>(),
                };
                exports.extend(
                    ids.iter()
                        .map(|id| (id.name.to_string(), id.name.to_string())),
                );
            }
            ModuleDeclaration::ExportNamedDeclaration(d) => {
                removed.push(d.span);
                for s in &d.specifiers {
                    exports.push((s.exported.name().to_string(), local(&s.local.name())));
                }
            }
            ModuleDeclaration::ExportFromDeclaration(d) => {
                let k = import(&specifier(&d.source))?;
                removed.push(d.span);
                for s in &d.specifiers {
                    exports.push((s.exported.name().to_string(), member(k, &s.local.name())));
                }
            }
            ModuleDeclaration::ExportAllDeclaration(d) => {
                let k = import(&specifier(&d.source))?;
                removed.push(d.span);
                match &d.exported {
                    Some(n) => exports.push((n.name().to_string(), format!("__luna_i{k}"))),
                    None => stars.push(k),
                }
            }
            ModuleDeclaration::ExportDefaultDeclaration(d) => {
                let start = d.declaration.span().start;
                let id = match &d.declaration {
                    ExportDefaultDeclarationKind::FunctionDeclaration(f) => f.id.as_ref(),
                    ExportDefaultDeclarationKind::ClassDeclaration(c) => c.id.as_ref(),
                    _ => None,
                };
                if let Some(id) = id {
                    edits.push((d.span.start, start, String::new()));
                    exports.push(("default".into(), id.name.to_string()));
                } else {
                    edits.push((d.span.start, start, "const __luna_default = ".into()));
                    edits.push((d.span.end, d.span.end, ";".into()));
                    exports.push(("default".into(), "__luna_default".into()));
                }
            }
            _ => {}
        }
    }
    edits.extend(removed.iter().map(|s| (s.start, s.end, String::new())));

    let nodes = semantic.nodes();
    for (symbol, value) in symbols {
        for r in semantic.symbol_references(symbol) {
            let span = semantic.reference_span(r);
            if removed
                .iter()
                .any(|s| s.start <= span.start && span.end <= s.end)
            {
                continue;
            }
            match nodes.parent_kind(r.node_id()) {
                AstKind::ObjectProperty(p) if p.shorthand => {
                    let name = semantic.reference_name(r);
                    edits.push((p.span.start, p.span.end, format!("{name}: {value}")));
                }
                _ => edits.push((span.start, span.end, value.clone())),
            }
        }
    }

    let mut head = HEADER.to_string();
    for (name, value) in &exports {
        head += &format!(
            "Object.defineProperty(__luna_exports, {}, {{ enumerable: true, get: () => {value} }}); ",
            quote(name)
        );
    }
    for (k, target) in imports.iter().enumerate() {
        head += &format!("const __luna_i{k} = __luna_import({}); ", quote(target));
    }
    for k in stars {
        head += &format!(
            "for (const k in __luna_i{k}) if (k !== \"default\" && !(k in __luna_exports)) \
             Object.defineProperty(__luna_exports, k, {{ enumerable: true, get: () => __luna_i{k}[k] }}); "
        );
    }
    let end = js.len() as u32;
    edits.push((0, 0, head));
    edits.push((end, end, "\n})".into()));
    edits.sort_by_key(|e| (e.0, e.1));

    let mut code = String::with_capacity(js.len() + 1024);
    let mut map = Vec::with_capacity(edits.len());
    let mut at = 0;
    for (start, end, text) in edits {
        let (start, end) = (start as usize, end as usize);
        if start < at {
            continue;
        }
        code.push_str(&js[at..start]);
        let from = code.len();
        code.push_str(&text);
        map.push([start, end, from, code.len()]);
        at = end;
    }
    code.push_str(&js[at..]);
    Ok(FunctionModule {
        code,
        imports,
        source: js.to_string(),
        edits: map,
    })
}

/// The byte offset of `line`, `col` (both from 1, the column in characters) in `text`.
fn offset(text: &str, line: u32, col: u32) -> Option<usize> {
    let start = if line <= 1 {
        0
    } else {
        text.match_indices('\n').nth(line as usize - 2)?.0 + 1
    };
    let rest = &text[start..];
    let at = rest.char_indices().nth(col.checked_sub(1)? as usize);
    Some(start + at.map_or(rest.len(), |(i, _)| i))
}

/// The line and column (both from 1, the column in characters) of byte `at` in `text`.
fn line_col(text: &str, at: usize) -> (u32, u32) {
    let before = &text[..at.min(text.len())];
    let line = before.matches('\n').count() + 1;
    let start = before.rfind('\n').map_or(0, |i| i + 1);
    (line as u32, before[start..].chars().count() as u32 + 1)
}

impl FunctionModule {
    /// The position in the module's source of `line`, `col` in its function form; a position in
    /// code the rewrite added is the start of what it replaced.
    pub(crate) fn position(&self, line: u32, col: u32) -> Option<(u32, u32)> {
        let at = offset(&self.code, line, col)?;
        let source = match self.edits.iter().rev().find(|e| e[2] <= at) {
            None => at,
            Some(&[start, _, _, to]) if at < to => start,
            Some(&[_, end, _, to]) => end + (at - to),
        };
        Some(line_col(&self.source, source))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Evaluates the function forms of `modules` (imports by module name) on QuickJS-NG through a
    /// loader that runs each once, and returns `expr` over `m`, the namespace of the first one.
    fn run(modules: &[(&str, &str)], expr: &str) -> String {
        let defs: Vec<String> = modules
            .iter()
            .map(|(name, js)| {
                let f = function_module(name, js, |s| Some(s.to_string())).unwrap();
                format!("{}: {}", quote(name), f.code)
            })
            .collect();
        let script = format!(
            "const defs = {{ {} }}; const cache = {{}};
             function imp(n) {{
               if (n in cache) return cache[n];
               const ns = Object.create(null); cache[n] = ns; defs[n](imp, ns); return ns;
             }}
             const m = imp({}); String({expr})",
            defs.join(",\n"),
            quote(modules[0].0)
        );
        let rt = rquickjs::Runtime::new().unwrap();
        let ctx = rquickjs::Context::full(&rt).unwrap();
        ctx.with(|ctx| {
            ctx.eval::<String, _>(script).unwrap_or_else(|_| {
                let e = ctx.catch();
                panic!("{e:?}")
            })
        })
    }

    #[test]
    fn imported_bindings_stay_live() {
        let main = r#"import { n, inc } from "counter";
import * as c from "counter";
export function read() { inc(); inc(); return [n, c.n].join(); }"#;
        let counter = "export let n = 0;\nexport function inc() { n++; }";
        assert_eq!(
            run(&[("main", main), ("counter", counter)], "m.read()"),
            "2,2"
        );
    }

    #[test]
    fn every_export_form_reaches_the_importer() {
        let main = r#"import d, { x, y, w, ax, all } from "b";
import named, { K } from "a";
export const out = [d, x, y, w, ax, all.x, named(), typeof K, { x }.x].join();"#;
        let a = "export const x = 1, y = 2;
export default function named() { return 3; }
export class K {}";
        let b = r#"const z = 4;
export { z as w };
export * from "a";
export * as all from "a";
export { x as ax } from "a";
export default (5 + 1);"#;
        let out = run(&[("main", main), ("a", a), ("b", b)], "m.out");
        assert_eq!(out, "6,1,2,4,1,1,3,function,1");
    }

    #[test]
    fn a_cycle_sees_the_other_modules_function_declarations() {
        let a = r#"import { b } from "b";
export function a() { return "a"; }
export const viaB = () => b();"#;
        let b = r#"import { a } from "a";
export function b() { return a() + "b"; }"#;
        assert_eq!(run(&[("a", a), ("b", b)], "m.viaB()"), "ab");
    }

    #[test]
    fn an_import_the_program_does_not_resolve_is_an_error() {
        let r = function_module("main", r#"import { x } from "nowhere";"#, |_| None);
        let err = r.err().expect("an unresolved import fails");
        assert!(err.contains("`nowhere`"), "{err}");
    }

    #[test]
    fn positions_in_the_function_map_back_to_the_module() {
        let js = "import { f } from \"a\";\nexport const v = f(1);\n  throw new Error(\"boom\");\n";
        let m = function_module("main", js, |s| Some(s.to_string())).unwrap();
        let at = |needle: &str| {
            let i = m.code.find(needle).unwrap();
            line_col(&m.code, i)
        };
        // Line 2 grew and lost its `export `; line 3 is as written.
        let (line, col) = at("throw");
        assert_eq!(m.position(line, col), Some((3, 3)));
        let (line, col) = at("(1)");
        assert_eq!(m.position(line, col), Some((2, 19)));
        // Inside the rewritten reference `f`: the reference's start.
        let (line, col) = at("__luna_i0[\"f\"](1)");
        assert_eq!(m.position(line, col + 3), Some((2, 18)));
    }
}
