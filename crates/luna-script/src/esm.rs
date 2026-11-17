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

use luna_js::syntax::ast::*;
use luna_js::syntax::scope::SymbolId;
use luna_js::syntax::visit::{Visit, walk};
use luna_js::syntax::{Analysis, Arena, Goal, Unbounded};

use crate::edit::{EditMap, Edits};
use crate::transform::string;

/// A module rewritten as a function.
pub(crate) struct FunctionModule {
    /// `(function (__luna_import, __luna_exports) { … })`, which evaluates to the module's body.
    pub(crate) code: String,
    /// The modules it imports, by the names `link` gave, in source order.
    pub(crate) imports: Vec<String>,
    map: EditMap,
}

const HEADER: &str = "(function (__luna_import, __luna_exports) {\"use strict\"; ";

fn quote(s: &str) -> String {
    serde_json::Value::from(s).to_string()
}

/// Rewrites every reference to an imported binding outside `removed` as the expression that
/// reads it.
struct References<'s, 'a> {
    analysis: &'s Analysis<'a>,
    imported: &'s HashMap<SymbolId, String>,
    removed: &'s [Span],
    edits: &'s mut Edits,
}

impl References<'_, '_> {
    /// The expression that reads the imported binding `id` refers to, where it is rewritten.
    fn value(&self, id: &IdentifierReference) -> Option<&String> {
        let r = id.reference_id.get()?;
        let value = self.imported.get(&self.analysis.get_reference(r).symbol?)?;
        let span = id.span;
        let removed = (self.removed.iter()).any(|s| s.start <= span.start && span.end <= s.end);
        (!removed).then_some(value)
    }
}

impl<'a> Visit<'a> for References<'_, 'a> {
    fn visit_object_property(&mut self, it: &'a ObjectProperty<'a>) {
        if let (true, Expression::Identifier(id)) = (it.shorthand, &it.value)
            && let Some(value) = self.value(id)
        {
            let text = format!("{}: {value}", id.name);
            self.edits.replace(it.span.start, it.span.end, text);
            return;
        }
        walk::walk_object_property(self, it);
    }

    fn visit_identifier_reference(&mut self, it: &'a IdentifierReference<'a>) {
        if let Some(value) = self.value(it) {
            let value = value.clone();
            self.edits.replace(it.span.start, it.span.end, value);
        }
    }
}

/// Rewrites `js`, ES module `name`, as a function; `link` names the module an import
/// specifier leads to.
pub(crate) fn function_module(
    name: &str,
    js: &str,
    link: impl Fn(&str) -> Option<String>,
) -> Result<FunctionModule, String> {
    let source = crate::transform::source(name, js)?;
    let arena = Arena::new();
    let parsed = crate::transform::parse(&arena, &source, name, Goal::Module, &mut Unbounded)?;
    let program = &parsed.program;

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
    let mut edits = Edits::default();
    let mut removed: Vec<Span> = Vec::new();
    // Local binding to the expression that reads it, by name and by symbol.
    let mut by_name: HashMap<String, String> = HashMap::new();
    let mut imported: HashMap<SymbolId, String> = HashMap::new();
    for s in &program.body {
        let Statement::ImportDeclaration(d) = s else {
            continue;
        };
        let k = import(&string(&d.source))?;
        removed.push(d.span);
        for s in d.specifiers.iter().flatten() {
            let value = match s {
                ImportDeclarationSpecifier::ImportSpecifier(s) => member(k, &s.imported.name()),
                ImportDeclarationSpecifier::ImportDefaultSpecifier(_) => member(k, "default"),
                ImportDeclarationSpecifier::ImportNamespaceSpecifier(_) => format!("__luna_i{k}"),
            };
            let local = s.local();
            by_name.insert(local.name.to_string(), value.clone());
            imported.insert(local.symbol_id(), value);
        }
    }

    // (exported name, expression), and modules whose exports are all re-exported.
    let mut exports: Vec<(String, String)> = Vec::new();
    let mut stars = Vec::new();
    let local = |name: &str| by_name.get(name).cloned().unwrap_or_else(|| name.into());
    for s in &program.body {
        match s {
            Statement::ExportDeclaration(d) => {
                let decl = &d.declaration;
                edits.replace(d.span.start, decl.span().start, "");
                let names: Vec<String> = match decl {
                    Declaration::VariableDeclaration(v) => (v.declarations.iter())
                        .flat_map(|d| d.id.get_binding_identifiers())
                        .map(|id| id.name.to_string())
                        .collect(),
                    Declaration::FunctionDeclaration(f) => {
                        f.id.iter().map(|id| id.name.to_string()).collect()
                    }
                    Declaration::ClassDeclaration(c) => {
                        c.id.iter().map(|id| id.name.to_string()).collect()
                    }
                };
                exports.extend(names.into_iter().map(|n| (n.clone(), n)));
            }
            Statement::ExportNamedDeclaration(d) => {
                removed.push(d.span);
                for s in &d.specifiers {
                    exports.push((s.exported.name().to_string(), local(&s.local.name())));
                }
            }
            Statement::ExportFromDeclaration(d) => {
                let k = import(&string(&d.source))?;
                removed.push(d.span);
                for s in &d.specifiers {
                    exports.push((s.exported.name().to_string(), member(k, &s.local.name())));
                }
            }
            Statement::ExportAllDeclaration(d) => {
                let k = import(&string(&d.source))?;
                removed.push(d.span);
                match &d.exported {
                    Some(n) => exports.push((n.name().to_string(), format!("__luna_i{k}"))),
                    None => stars.push(k),
                }
            }
            Statement::ExportDefaultDeclaration(d) => {
                let start = d.declaration.span().start;
                let id = match &d.declaration {
                    ExportDefaultDeclarationKind::FunctionDeclaration(f) => f.id.as_ref(),
                    ExportDefaultDeclarationKind::ClassDeclaration(c) => c.id.as_ref(),
                    _ => None,
                };
                if let Some(id) = id {
                    edits.replace(d.span.start, start, "");
                    exports.push(("default".into(), id.name.to_string()));
                } else {
                    edits.replace(d.span.start, start, "const __luna_default = ");
                    edits.insert(d.span.end, ";");
                    exports.push(("default".into(), "__luna_default".into()));
                }
            }
            _ => {}
        }
    }
    // A `;` in its place, so the statements around it end where they did.
    for s in &removed {
        edits.replace(s.start, s.end, ";");
    }
    References {
        analysis: &parsed.analysis,
        imported: &imported,
        removed: &removed,
        edits: &mut edits,
    }
    .visit_program(program);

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
    edits.insert(0, head);
    edits.insert(js.len() as u32, "\n})");
    let edited = edits.apply(js);
    Ok(FunctionModule {
        code: edited.code,
        imports,
        map: edited.map,
    })
}

impl FunctionModule {
    /// The position in the module's source of `line`, `col` in its function form; a position in
    /// code the rewrite added is the start of what it replaced.
    pub(crate) fn position(&self, line: u32, col: u32) -> Option<(u32, u32)> {
        self.map.position(line, col)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Evaluates the function forms of `modules` (imports by module name) on `luna-js` through a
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
        let mut rt = luna_js::Runtime::new();
        let mut cx = rt.context();
        let value = cx.eval("modules.js", &script);
        let value = value.unwrap_or_else(|e| panic!("{e:?}"));
        cx.text(&value)
    }

    #[test]
    fn a_removed_import_or_export_keeps_where_each_statement_ends() {
        let main = "import { n } from \"counter\"\nconst v = \"abc\"\n\
                    import { inc } from \"counter\"\n[0]\n\
                    let a = 1\nexport { a }\n-1\nexport function read() { return v + a; }";
        let counter = "export let n = 0;\nexport function inc() { n++; }";
        assert_eq!(
            run(&[("main", main), ("counter", counter)], "m.read()"),
            "abc1"
        );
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
            let (line, col) = crate::transform::line_col(&m.code, i as u32);
            (line as u32, col as u32)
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
