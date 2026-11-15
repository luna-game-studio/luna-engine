//! The front: a script module's functions, each with a stable key and a fingerprint.
//!
//! A **key** names a function by where it is registered or declared, never by its position:
//! `combat.ts#load/system[game.combat.track].run` for the `run` of a system, `…/capability[id]`
//! for a capability's handler, `…/api[table].entry` for an entry of a table the module
//! provides, and `turret.ts#aim` or `turret.ts#load/aim` for a function declared (or bound to a
//! `const`) by name, at the top level or inside another keyed function. Functions with no such
//! name have no key: they are part of the function around them.
//!
//! A **fingerprint** is the 64-bit FNV-1a of the function's text, the declarations of the
//! bindings outside it that it reads (a top-level constant, a `load` local, an import), and the
//! same for every module function it calls or reads, transitively. A callback's text includes
//! the call that registers it (`system({…})`, `capability(…)`, `api.provide(…)`): its query,
//! order and arguments are what its body was compiled against. So it changes when the
//! function, its registration, a constant it reads or a callee changes, and not when the
//! function moves.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use oxc_allocator::Allocator;
use oxc_ast::AstKind;
use oxc_ast::ast::*;
use oxc_ast_visit::{Visit, walk};
use oxc_parser::Parser;
use oxc_semantic::{ScopeFlags, Semantic, SemanticBuilder, SymbolId};
use oxc_span::{GetSpan, SourceType};
use oxc_syntax::module_record::{ExportExportName, ExportLocalName};

/// A keyed function of a script module.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Function {
    /// `<file>#<path>`, see the module's docs.
    pub key: String,
    /// The file it is in, as given.
    pub file: String,
    /// Where its text starts and ends in the file, in bytes.
    pub start: u32,
    pub end: u32,
    pub fingerprint: u64,
    /// The bindings outside it that it reads and that are not module functions, by name.
    pub bindings: Vec<String>,
    /// The module functions it calls or reads, by key.
    pub calls: Vec<String>,
}

/// What a function reads from outside itself.
enum Free {
    /// A keyed function, by key.
    Function(String),
    /// Another binding: its name and its declaration's text.
    Text(String, String),
    /// A name imported from another file of the module: that file and the name.
    Import(String, String),
}

/// A function of one file, before fingerprints.
struct Found {
    function: Function,
    text: String,
    free: Vec<Free>,
}

/// What other files may import from one file: its top-level functions' keys and its other
/// top-level variables' declaration texts, by local name; its exports' local names, by the
/// name they are exported as (`export { scale as double }`: `double` is `scale`); and the files
/// it imports or re-exports from.
#[derive(Default)]
struct Top {
    keys: HashMap<String, String>,
    texts: HashMap<String, String>,
    exports: HashMap<String, String>,
    imports: Vec<String>,
}

/// Finds `eval(…)`, `Function(…)` and `new Function(…)` of the globals.
struct FromString<'s> {
    scoping: &'s oxc_semantic::Scoping,
    found: Option<(u32, &'static str)>,
}

impl FromString<'_> {
    fn global(&self, e: &Expression, name: &str) -> bool {
        let unbound = |id: &IdentifierReference| {
            (id.reference_id.get())
                .is_none_or(|r| self.scoping.get_reference(r).symbol_id().is_none())
        };
        matches!(e, Expression::Identifier(id) if id.name == name && unbound(id))
    }
}

impl<'a> Visit<'a> for FromString<'_> {
    fn visit_call_expression(&mut self, it: &CallExpression<'a>) {
        if self.found.is_none() {
            if self.global(&it.callee, "eval") {
                self.found = Some((it.span.start, EVAL));
            } else if self.global(&it.callee, "Function") {
                self.found = Some((it.span.start, FUNCTION));
            }
        }
        walk::walk_call_expression(self, it);
    }

    fn visit_new_expression(&mut self, it: &NewExpression<'a>) {
        if self.found.is_none() && self.global(&it.callee, "Function") {
            self.found = Some((it.span.start, FUNCTION));
        }
        walk::walk_new_expression(self, it);
    }
}

const EVAL: &str = "`eval` of a string is not allowed in a script module";
const FUNCTION: &str =
    "`Function`, which builds code from a string, is not allowed in a script module";

/// The first `eval(…)`, `Function(…)` or `new Function(…)` of the globals in `program`: where
/// it starts and why a script module may not run it. Neither form of a module can run code
/// built from a string as the other does.
pub fn code_from_string(
    program: &Program,
    scoping: &oxc_semantic::Scoping,
) -> Option<(u32, &'static str)> {
    let mut v = FromString {
        scoping,
        found: None,
    };
    v.visit_program(program);
    v.found
}

/// The keyed functions of a module's files (path and text, in the order the module's program
/// reads them), file by file in source order. `resolve(file, specifier)` gives the file a
/// relative import names. A file that does not parse is an error naming it.
pub fn functions(
    files: &[(&str, &str)],
    resolve: impl Fn(&str, &str) -> Option<String>,
) -> Result<Vec<Function>, String> {
    let mut found = Vec::new();
    let mut tops = HashMap::new();
    for (path, text) in files {
        let (f, top) = file(path, text, &resolve)?;
        found.extend(f);
        tops.insert(path.to_string(), top);
    }
    let by_key: HashMap<String, usize> = found
        .iter()
        .enumerate()
        .map(|(i, f)| (f.function.key.clone(), i))
        .collect();
    let texts: HashMap<&str, &str> = files.iter().copied().collect();
    // Every file `file` reaches through its imports and re-exports, itself included, hashed.
    let deep = |file: &str| {
        let mut seen = BTreeSet::new();
        let mut stack = vec![file.to_string()];
        while let Some(f) = stack.pop() {
            if let Some(t) = tops.get(f.as_str())
                && seen.insert(f.clone())
            {
                stack.extend(t.imports.iter().cloned());
            }
        }
        let mut h = Fnv::new();
        for f in &seen {
            h.write(f.as_bytes());
            h.write(&[0]);
            h.write(texts.get(f.as_str()).unwrap_or(&"").as_bytes());
            h.write(&[0]);
        }
        h.0
    };
    // A named import of a function or variable resolves to the other file's function or
    // declaration; any other import (a default or namespace import, a re-export, a class, enum
    // or type) reads as everything the other file reaches.
    for f in &mut found {
        for free in &mut f.free {
            if let Free::Import(file, name) = free {
                let top = tops.get(file.as_str());
                let local = top.and_then(|t| t.exports.get(name.as_str()));
                let key = local.and_then(|l| top?.keys.get(l));
                let text = local.and_then(|l| top?.texts.get(l));
                *free = match (key, text) {
                    (Some(key), _) => Free::Function(key.clone()),
                    (None, Some(text)) => Free::Text(name.clone(), text.clone()),
                    (None, None) => {
                        let text = format!("{file}#{:016x}", deep(file));
                        Free::Text(name.clone(), text)
                    }
                };
            }
        }
    }
    let bases: Vec<u64> = found.iter().map(base).collect();
    let calls: Vec<Vec<usize>> = found
        .iter()
        .map(|f| {
            let keys = f.free.iter().filter_map(|x| match x {
                Free::Function(k) => by_key.get(k).copied(),
                _ => None,
            });
            keys.collect()
        })
        .collect();
    let mut out = Vec::with_capacity(found.len());
    for (i, f) in found.iter().enumerate() {
        // Everything it reaches, by key, so the order of the walk does not matter.
        let mut reached = BTreeMap::new();
        let mut stack = calls[i].clone();
        while let Some(j) = stack.pop() {
            if j != i && reached.insert(&found[j].function.key, bases[j]).is_none() {
                stack.extend(&calls[j]);
            }
        }
        let mut h = Fnv::new();
        h.write(&bases[i].to_le_bytes());
        for (key, b) in reached {
            h.write(key.as_bytes());
            h.write(&[0]);
            h.write(&b.to_le_bytes());
        }
        let mut function = f.function.clone();
        function.fingerprint = h.0;
        out.push(function);
    }
    Ok(out)
}

/// A module cell: a `let` of a number that the module's functions write after it is
/// initialised, declared at the top level of a file or directly in its `load`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cell {
    pub name: String,
    /// The key of the `load` that declares it; `None` at the top level.
    pub function: Option<String>,
    /// Where its name starts in its declaration.
    pub declared: u32,
    /// Where its initialiser starts and ends.
    pub init: (u32, u32),
    /// Where each use of it starts.
    pub uses: Vec<u32>,
}

/// The module cells of the file at `path`, whose keyed functions are among `functions`, in
/// source order. A binding is a cell when it is a `let` of one name initialised to a number
/// literal, it is assigned somewhere, there is one of it per load of the module (it is
/// declared at the top level, or directly in `load` before it registers a callback or
/// returns), and every use of it is inside a keyed
/// function, so that every use can become a use of the cell. A file that does not parse has
/// none.
pub fn cells(path: &str, text: &str, functions: &[Function]) -> Vec<Cell> {
    let ty = if path.ends_with(".ts") {
        SourceType::ts()
    } else {
        SourceType::mjs()
    };
    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, text, ty.with_module(true)).parse();
    if parsed.diagnostics.errors().next().is_some() {
        return Vec::new();
    }
    let semantic = SemanticBuilder::new()
        .with_build_nodes(true)
        .build(&parsed.program)
        .semantic;
    let (scoping, nodes) = (semantic.scoping(), semantic.nodes());
    let inside =
        |at: u32| (functions.iter()).any(|f| f.file == path && f.start <= at && at < f.end);
    let load = format!("{path}#load");
    let load = functions.iter().find(|f| f.key == load);
    let mut out = Vec::new();
    for symbol in scoping.symbol_ids() {
        let node = semantic.symbol_declaration(symbol);
        let (AstKind::VariableDeclarator(d), AstKind::VariableDeclaration(list)) =
            (node.kind(), nodes.parent_kind(node.id()))
        else {
            continue;
        };
        let (BindingPattern::BindingIdentifier(id), Some(init)) = (&d.id, &d.init) else {
            continue;
        };
        let number = match init {
            Expression::NumericLiteral(_) => true,
            Expression::UnaryExpression(u) => {
                u.operator == UnaryOperator::UnaryNegation
                    && matches!(u.argument, Expression::NumericLiteral(_))
            }
            _ => false,
        };
        if list.kind != VariableDeclarationKind::Let || list.declare || !number {
            continue;
        }
        let scope = scoping.symbol_scope_id(symbol);
        let function = if scope == scoping.root_scope_id() {
            // Another file's uses of an exported binding are not uses of the cell.
            let exported = (parsed.module_record.local_export_entries.iter())
                .any(|e| matches!(&e.local_name, ExportLocalName::Name(l) if l.name == id.name));
            if exported {
                continue;
            }
            None
        } else {
            let start = nodes.get_node(scoping.get_node_id(scope)).span().start;
            match load {
                Some(l)
                    if scoping.scope_flags(scope).is_function()
                        && l.start == start
                        && !early(nodes, l.start, id.span.start) =>
                {
                    Some(l.key.clone())
                }
                _ => continue,
            }
        };
        // A use in a type is erased with the types. `({ name } = value)` names the binding and
        // the property at once, which no use of a cell can.
        let refs = || {
            scoping
                .get_resolved_references(symbol)
                .filter(|r| !r.is_type())
        };
        let short = refs().any(|r| {
            let parent = nodes.parent_kind(r.node_id());
            matches!(parent, AstKind::AssignmentTargetPropertyIdentifier(_))
        });
        let uses: Vec<(u32, bool)> = refs()
            .map(|r| (nodes.get_node(r.node_id()).span().start, r.is_write()))
            .collect();
        if short || !uses.iter().any(|(_, w)| *w) || !uses.iter().all(|(at, _)| inside(*at)) {
            continue;
        }
        out.push(Cell {
            name: id.name.to_string(),
            function,
            declared: id.span.start,
            init: (init.span().start, init.span().end),
            uses: uses.into_iter().map(|(at, _)| at).collect(),
        });
    }
    out.sort_by_key(|c| c.declared);
    out
}

/// Whether the `load` starting at `load` registers a callback or returns before `at`: a
/// callback may then run once `load` has ended without declaring what is declared at `at`.
fn early(nodes: &oxc_semantic::AstNodes, load: u32, at: u32) -> bool {
    nodes.iter().any(|n| {
        let start = n.span().start;
        if start < load || start >= at {
            return false;
        }
        match n.kind() {
            AstKind::CallExpression(c) => match &c.callee {
                Expression::Identifier(id) => id.name == "system" || id.name == "capability",
                Expression::StaticMemberExpression(m) => m.property.name == "provide",
                _ => false,
            },
            // A return of `load` itself, not of a function inside it.
            AstKind::ReturnStatement(_) => {
                let mut up = nodes.ancestors(n.id()).map(|a| (a.kind(), a.span().start));
                let around = up.find(|(k, _)| {
                    matches!(
                        k,
                        AstKind::Function(_) | AstKind::ArrowFunctionExpression(_)
                    )
                });
                around.is_some_and(|(_, s)| s == load)
            }
            _ => false,
        }
    })
}

/// The hash of a function's own text and the declarations it reads.
fn base(f: &Found) -> u64 {
    let mut h = Fnv::new();
    h.write(f.text.as_bytes());
    h.write(&[0]);
    let texts: BTreeSet<(&str, &str)> = f
        .free
        .iter()
        .filter_map(|x| match x {
            Free::Text(n, t) => Some((n.as_str(), t.as_str())),
            _ => None,
        })
        .collect();
    for (name, text) in texts {
        h.write(name.as_bytes());
        h.write(&[0]);
        h.write(text.as_bytes());
        h.write(&[0]);
    }
    h.0
}

/// 64-bit FNV-1a.
struct Fnv(u64);

impl Fnv {
    fn new() -> Fnv {
        Fnv(0xcbf2_9ce4_8422_2325)
    }

    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 = (self.0 ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
}

fn file(
    path: &str,
    text: &str,
    resolve: &impl Fn(&str, &str) -> Option<String>,
) -> Result<(Vec<Found>, Top), String> {
    let ty = if path.ends_with(".ts") {
        SourceType::ts()
    } else {
        SourceType::mjs()
    };
    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, text, ty.with_module(true)).parse();
    if let Some(e) = parsed.diagnostics.errors().next() {
        return Err(format!("{path}: {}", e.message));
    }
    let semantic = SemanticBuilder::new()
        .with_build_nodes(true)
        .build(&parsed.program)
        .semantic;
    let record = &parsed.module_record;
    let mut exports = HashMap::new();
    for e in &record.local_export_entries {
        if let (ExportExportName::Name(n), ExportLocalName::Name(l)) =
            (&e.export_name, &e.local_name)
        {
            exports.insert(n.name.to_string(), l.name.to_string());
        }
    }
    let requested = record.requested_modules.keys();
    let imports = requested.filter_map(|spec| resolve(path, spec)).collect();
    let mut v = Walk {
        semantic: &semantic,
        path: path.to_string(),
        names: HashMap::new(),
        stack: Vec::new(),
        found: Vec::new(),
        refs: Vec::new(),
        symbols: HashMap::new(),
        waiting: HashMap::new(),
        declared: HashMap::new(),
        decls: Vec::new(),
        declaration: None,
        top: Top {
            exports,
            imports,
            ..Top::default()
        },
        text,
    };
    v.visit_program(&parsed.program);
    let Walk {
        found,
        refs,
        symbols,
        decls,
        mut top,
        ..
    } = v;
    let scoping = semantic.scoping();
    let mut out = Vec::new();
    for ((mut f, refs), decl) in found.into_iter().zip(refs).zip(decls) {
        let (start, end) = (f.start, f.end);
        let mut free = Vec::new();
        let mut seen = BTreeSet::new();
        for symbol in refs {
            let at = scoping.symbol_span(symbol).start;
            if (start..end).contains(&at) || !seen.insert(symbol) {
                continue;
            }
            let name = scoping.symbol_name(symbol).to_string();
            free.push(match symbols.get(&symbol) {
                Some(key) => Free::Function(key.clone()),
                None => declaration(&semantic, symbol, name, path, text, resolve),
            });
        }
        f.calls = free
            .iter()
            .filter_map(|x| match x {
                Free::Function(k) => Some(k.clone()),
                _ => None,
            })
            .collect();
        f.bindings = free
            .iter()
            .filter_map(|x| match x {
                Free::Text(n, _) | Free::Import(_, n) => Some(n.clone()),
                Free::Function(_) => None,
            })
            .collect();
        let body = decl + &text[start as usize..end as usize];
        out.push(Found {
            function: f,
            text: body,
            free,
        });
    }
    for (symbol, key) in &symbols {
        if scoping.symbol_scope_id(*symbol) == scoping.root_scope_id() {
            let name = scoping.symbol_name(*symbol).to_string();
            top.keys.insert(name, key.clone());
        }
    }
    Ok((out, top))
}

/// What a binding that is not a keyed function means: its declaration's text (a variable's
/// with its `const`, `let` or `var`), or for an import from another file of the module, that
/// file and the imported name (`default` for a default import, `*` for a namespace).
fn declaration(
    semantic: &Semantic,
    symbol: SymbolId,
    name: String,
    path: &str,
    text: &str,
    resolve: &impl Fn(&str, &str) -> Option<String>,
) -> Free {
    let node = semantic.symbol_declaration(symbol);
    let span = |s: oxc_span::Span| text[s.start as usize..s.end as usize].to_string();
    let parent = semantic.nodes().parent_kind(node.id());
    let import = match parent {
        AstKind::ImportDeclaration(d) => Some(d),
        _ => None,
    };
    let from = |d: &ImportDeclaration| d.source.value.as_str().and_then(|s| resolve(path, s));
    match (node.kind(), import) {
        (AstKind::ImportSpecifier(s), Some(d)) => match from(d) {
            Some(file) => Free::Import(file, s.imported.name().to_string()),
            None => Free::Text(name, span(d.span)),
        },
        (kind, Some(d)) => match from(d) {
            Some(file) => {
                let star = matches!(kind, AstKind::ImportNamespaceSpecifier(_));
                Free::Import(file, if star { "*" } else { "default" }.to_string())
            }
            None => Free::Text(name, span(d.span)),
        },
        (AstKind::VariableDeclarator(_), None) => Free::Text(name, span(parent.span())),
        (kind, None) => Free::Text(name, span(kind.span())),
    }
}

/// Walks one file: names functions, keeps the stack of keyed functions around each node, and
/// what each of them references.
struct Walk<'s, 'a> {
    semantic: &'s Semantic<'a>,
    path: String,
    /// Names given to function nodes by where they appear, by the node's start.
    names: HashMap<u32, String>,
    /// The keyed functions around the node being visited, by index into `found`.
    stack: Vec<usize>,
    found: Vec<Function>,
    /// Per found function, the symbols referenced inside it.
    refs: Vec<Vec<SymbolId>>,
    /// The symbols bound to keyed functions.
    symbols: HashMap<SymbolId, String>,
    /// Symbols bound to functions not visited yet, by the function's start.
    waiting: HashMap<u32, Vec<SymbolId>>,
    /// The text of the call that registers a callback, by the callback's start.
    declared: HashMap<u32, String>,
    /// Per found function, the text of the call that registers it, or empty.
    decls: Vec<String>,
    /// The variable declaration being visited.
    declaration: Option<oxc_span::Span>,
    top: Top,
    text: &'s str,
}

/// A string literal's value.
fn literal<'a>(e: &Expression<'a>) -> Option<&'a str> {
    match e {
        Expression::StringLiteral(s) => s.value.as_str(),
        _ => None,
    }
}

/// The start of a function or arrow expression.
fn function_start(e: &Expression) -> Option<u32> {
    match e {
        Expression::FunctionExpression(f) => Some(f.span.start),
        Expression::ArrowFunctionExpression(f) => Some(f.span.start),
        _ => None,
    }
}

impl Walk<'_, '_> {
    /// Starts a keyed function named `name` inside the innermost keyed one.
    fn enter(&mut self, name: &str, span: oxc_span::Span) {
        let mut key = self
            .stack
            .last()
            .map(|&i| self.found[i].key.clone() + "/")
            .unwrap_or_else(|| format!("{}#", self.path));
        key.push_str(name);
        self.stack.push(self.found.len());
        self.refs.push(Vec::new());
        self.decls
            .push(self.declared.remove(&span.start).unwrap_or_default());
        self.found.push(Function {
            key,
            file: self.path.clone(),
            start: span.start,
            end: span.end,
            fingerprint: 0,
            bindings: Vec::new(),
            calls: Vec::new(),
        });
    }

    /// Names the functions among the properties of object literal `o`, registered by `call`:
    /// `<prefix>.<property>`.
    fn properties(&mut self, o: &ObjectExpression, prefix: &str, call: oxc_span::Span) {
        for p in &o.properties {
            if let ObjectPropertyKind::ObjectProperty(p) = p
                && let Some(name) = p.key.static_name()
                && let Some(start) = function_start(&p.value)
            {
                self.names
                    .insert(start, format!("{prefix}.{}", name.display()));
                self.declare(start, call);
            }
        }
    }

    /// Keeps the text of `call`, which registers the callback starting at `start`.
    fn declare(&mut self, start: u32, call: oxc_span::Span) {
        let text = &self.text[call.start as usize..call.end as usize];
        self.declared.insert(start, text.to_string());
    }
}

impl<'a> Visit<'a> for Walk<'_, 'a> {
    fn visit_call_expression(&mut self, it: &CallExpression<'a>) {
        let arg = |k: usize| it.arguments.get(k).and_then(Argument::as_expression);
        match &it.callee {
            Expression::Identifier(id) if id.name == "system" => {
                if let Some(Expression::ObjectExpression(o)) = arg(0) {
                    let name = o.properties.iter().find_map(|p| match p {
                        ObjectPropertyKind::ObjectProperty(p)
                            if p.key
                                .static_name()
                                .is_some_and(|n| n.as_str() == Some("name")) =>
                        {
                            literal(&p.value)
                        }
                        _ => None,
                    });
                    if let Some(name) = name {
                        self.properties(o, &format!("system[{name}]"), it.span);
                    }
                }
            }
            Expression::Identifier(id) if id.name == "capability" => {
                let id = match arg(0) {
                    Some(Expression::ObjectExpression(o)) => {
                        o.properties.iter().find_map(|p| match p {
                            ObjectPropertyKind::ObjectProperty(p)
                                if p.key
                                    .static_name()
                                    .is_some_and(|n| n.as_str() == Some("id")) =>
                            {
                                literal(&p.value)
                            }
                            _ => None,
                        })
                    }
                    _ => None,
                };
                if let (Some(id), Some(start)) = (id, arg(1).and_then(function_start)) {
                    self.names.insert(start, format!("capability[{id}]"));
                    self.declare(start, it.span);
                }
            }
            Expression::StaticMemberExpression(m)
                if m.property.name == "provide"
                    && matches!(&m.object, Expression::Identifier(o) if o.name == "api") =>
            {
                if let (Some(table), Some(Expression::ObjectExpression(o))) =
                    (arg(0).and_then(literal), arg(1))
                {
                    self.properties(o, &format!("api[{table}]"), it.span);
                }
            }
            _ => {}
        }
        walk::walk_call_expression(self, it);
    }

    fn visit_variable_declaration(&mut self, it: &VariableDeclaration<'a>) {
        let outer = self.declaration.replace(it.span);
        walk::walk_variable_declaration(self, it);
        self.declaration = outer;
    }

    fn visit_variable_declarator(&mut self, it: &VariableDeclarator<'a>) {
        if let Some(id) = it.id.get_binding_identifier() {
            let scoping = self.semantic.scoping();
            let symbol = id.symbol_id.get();
            match (symbol, it.init.as_ref().and_then(function_start)) {
                (Some(symbol), Some(start)) => {
                    // Keyed when its function is visited.
                    self.names.insert(start, id.name.to_string());
                    self.pending(symbol, start);
                }
                (Some(symbol), None)
                    if scoping.symbol_scope_id(symbol) == scoping.root_scope_id() =>
                {
                    let s = self.declaration.unwrap_or(it.span);
                    let text = self.text[s.start as usize..s.end as usize].to_string();
                    self.top.texts.insert(id.name.to_string(), text);
                }
                _ => {}
            }
        }
        walk::walk_variable_declarator(self, it);
    }

    fn visit_function(&mut self, it: &oxc_ast::ast::Function<'a>, flags: ScopeFlags) {
        let name = match &it.id {
            Some(id) if it.is_declaration() => {
                if let Some(symbol) = id.symbol_id.get() {
                    self.pending(symbol, it.span.start);
                }
                Some(id.name.to_string())
            }
            _ => self.names.remove(&it.span.start),
        };
        match name {
            Some(name) => {
                self.enter(&name, it.span);
                self.bind(it.span.start);
                walk::walk_function(self, it, flags);
                self.stack.pop();
            }
            None => walk::walk_function(self, it, flags),
        }
    }

    fn visit_arrow_function_expression(&mut self, it: &ArrowFunctionExpression<'a>) {
        match self.names.remove(&it.span.start) {
            Some(name) => {
                self.enter(&name, it.span);
                self.bind(it.span.start);
                walk::walk_arrow_function_expression(self, it);
                self.stack.pop();
            }
            None => walk::walk_arrow_function_expression(self, it),
        }
    }

    fn visit_identifier_reference(&mut self, it: &IdentifierReference<'a>) {
        let Some(r) = it.reference_id.get() else {
            return;
        };
        if let Some(symbol) = self.semantic.scoping().get_reference(r).symbol_id() {
            for &i in &self.stack {
                self.refs[i].push(symbol);
            }
        }
    }
}

impl Walk<'_, '_> {
    /// Remembers that `symbol` is bound to the function starting at `start`, keyed once visited.
    fn pending(&mut self, symbol: SymbolId, start: u32) {
        self.waiting.entry(start).or_default().push(symbol);
    }

    /// Binds the symbols waiting for the function starting at `start`, the one just entered, to
    /// its key.
    fn bind(&mut self, start: u32) {
        let key = &self.found.last().expect("a function was entered").key;
        for symbol in self.waiting.remove(&start).unwrap_or_default() {
            self.symbols.insert(symbol, key.clone());
        }
    }
}
