//! The front: a script module's functions, each with a stable key.
//!
//! A **key** names a function by where it is registered or declared, never by its position:
//! `combat.js#load/system[game.combat.track].run` for the `run` of a system, `…/capability[id]`
//! for a capability's handler, `…/api[table].entry` for an entry of a table the module
//! provides, and `turret.js#aim` or `turret.js#load/aim` for a function declared (or bound to a
//! `const`) by name, at the top level or inside another keyed function. Functions with no such
//! name have no key: they are part of the function around them.

use std::collections::HashMap;

use luna_js_syntax::ast::*;
use luna_js_syntax::visit::{AstKind, Visit, walk};
use luna_js_syntax::{Analysis, Arena};

use crate::check::File;
use crate::decl::{self, Declared};
use crate::sema::{self, AstNodes, Semantic};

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
}

/// Finds `eval(…)`, `Function(…)` and `new Function(…)` of the globals.
struct FromString<'s, 'a> {
    analysis: &'s Analysis<'a>,
    found: Option<(u32, &'static str)>,
}

impl FromString<'_, '_> {
    fn global(&self, e: &Expression, name: &str) -> bool {
        let unbound = |id: &IdentifierReference| {
            (id.reference_id.get())
                .is_none_or(|r| self.analysis.get_reference(r).symbol_id().is_none())
        };
        matches!(e.without_parentheses(), Expression::Identifier(id) if id.name == name && unbound(id))
    }
}

impl<'a> Visit<'a> for FromString<'_, 'a> {
    fn visit_call_expression(&mut self, it: &'a CallExpression<'a>) {
        if self.found.is_none() {
            if self.global(&it.callee, "eval") {
                self.found = Some((it.span.start, EVAL));
            } else if self.global(&it.callee, "Function") {
                self.found = Some((it.span.start, FUNCTION));
            }
        }
        walk::walk_call_expression(self, it);
    }

    fn visit_new_expression(&mut self, it: &'a NewExpression<'a>) {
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
pub fn code_from_string<'a>(
    program: &'a Program<'a>,
    analysis: &Analysis<'a>,
) -> Option<(u32, &'static str)> {
    let mut v = FromString {
        analysis,
        found: None,
    };
    v.visit_program(program);
    v.found
}

/// The keyed functions of a module's files (path and text, in the order the module's program
/// reads them), file by file in source order. A file that does not parse is an error naming
/// it.
pub fn functions(files: &[(&str, &str)]) -> Result<Vec<Function>, String> {
    let mut found = Vec::new();
    for (path, text) in files {
        let arena = Arena::new();
        let source = sema::source(path, text)?;
        let parsed = sema::parse(&arena, &source, path)?;
        let semantic = Semantic::new(&arena, &parsed, path)?;
        let tables = decl::tables(&semantic);
        found.extend(functions_of(path, &semantic, &tables));
    }
    Ok(found)
}

/// The keyed functions of the file at `path`, in source order.
pub(crate) fn functions_of<'a>(
    path: &str,
    semantic: &Semantic<'a>,
    tables: &[Declared],
) -> Vec<Function> {
    let mut v = Walk {
        path: path.to_string(),
        semantic,
        tables,
        names: HashMap::new(),
        stack: Vec::new(),
        found: Vec::new(),
    };
    v.visit_program(semantic.program());
    v.found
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
    let arena = Arena::new();
    let Ok(source) = sema::source(path, text) else {
        return Vec::new();
    };
    let Ok(parsed) = sema::parse(&arena, &source, path) else {
        return Vec::new();
    };
    let Ok(file) = File::new(&arena, &parsed, path, text) else {
        return Vec::new();
    };
    cells_of(&file, functions)
}

/// [`cells`] of a file parsed already.
pub(crate) fn cells_of(file: &File, functions: &[Function]) -> Vec<Cell> {
    let path = file.path.as_str();
    let semantic = file.semantic();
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
        if list.kind != VariableDeclarationKind::Let || !number {
            continue;
        }
        let scope = scoping.symbol_scope_id(symbol);
        let function = if scope == scoping.root_scope_id() {
            // Another file's uses of an exported binding are not uses of the cell.
            let exported = file.exports.values().any(|l| l == id.name);
            if exported {
                continue;
            }
            None
        } else {
            let start = scoping
                .function_node(scope)
                .map(|n| nodes.get_node(n).span().start);
            match load {
                Some(l)
                    if scoping.scope_flags(scope).is_function()
                        && Some(l.start) == start
                        && !early(nodes, l.start, id.span.start) =>
                {
                    Some(l.key.clone())
                }
                _ => continue,
            }
        };
        // `({ name } = value)` names the binding and the property at once, which no use of a
        // cell can.
        let refs = || scoping.get_resolved_references(symbol);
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
fn early(nodes: AstNodes, load: u32, at: u32) -> bool {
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

/// Walks one file: names functions and keeps the stack of keyed functions around each node.
struct Walk<'s, 'a> {
    path: String,
    semantic: &'s Semantic<'a>,
    tables: &'s [Declared],
    /// Names given to function nodes by where they appear, by the node's start.
    names: HashMap<u32, String>,
    /// The keyed functions around the node being visited, by index into `found`.
    stack: Vec<usize>,
    found: Vec<Function>,
}

/// A string literal's value, when it has no lone surrogate.
pub(crate) fn literal<'a>(e: &Expression<'a>) -> Option<std::borrow::Cow<'a, str>> {
    match e {
        Expression::StringLiteral(s) => match s.value() {
            luna_js_syntax::Cooked::Utf8(text) => Some(text),
            luna_js_syntax::Cooked::Units(_) => None,
        },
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
    fn enter(&mut self, name: &str, span: Span) {
        let mut key = self
            .stack
            .last()
            .map(|&i| self.found[i].key.clone() + "/")
            .unwrap_or_else(|| format!("{}#", self.path));
        key.push_str(name);
        self.stack.push(self.found.len());
        self.found.push(Function {
            key,
            file: self.path.clone(),
            start: span.start,
            end: span.end,
        });
    }

    /// Names the functions among the properties of object literal `o`: `<prefix>.<property>`.
    fn properties(&mut self, o: &ObjectExpression, prefix: &str) {
        for p in &o.properties {
            if let ObjectPropertyKind::ObjectProperty(p) = p
                && let Some(name) = p.key.static_name()
                && let Some(start) = function_start(&p.value)
            {
                self.names.insert(start, format!("{prefix}.{name}"));
            }
        }
    }
}

impl<'a> Visit<'a> for Walk<'_, 'a> {
    fn visit_call_expression(&mut self, it: &'a CallExpression<'a>) {
        let arg = |k: usize| it.arguments.get(k).and_then(Argument::as_expression);
        match &it.callee {
            Expression::Identifier(id) if id.name == "system" => {
                if let Some(Expression::ObjectExpression(o)) = arg(0) {
                    let name = o.properties.iter().find_map(|p| match p {
                        ObjectPropertyKind::ObjectProperty(p)
                            if p.key.static_name().is_some_and(|n| n == "name") =>
                        {
                            literal(&p.value)
                        }
                        _ => None,
                    });
                    if let Some(name) = name {
                        self.properties(o, &format!("system[{name}]"));
                    }
                }
            }
            Expression::Identifier(id) if id.name == "capability" => {
                let id = match arg(0) {
                    Some(Expression::ObjectExpression(o)) => {
                        o.properties.iter().find_map(|p| match p {
                            ObjectPropertyKind::ObjectProperty(p)
                                if p.key.static_name().is_some_and(|n| n == "id") =>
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
                }
            }
            _ => {
                if let Some((table, o)) = decl::provided(self.semantic, self.tables, it) {
                    let table = &self.tables[table].name;
                    self.properties(o, &format!("api[{table}]"));
                }
            }
        }
        walk::walk_call_expression(self, it);
    }

    fn visit_variable_declarator(&mut self, it: &'a VariableDeclarator<'a>) {
        if let BindingPattern::BindingIdentifier(id) = &it.id
            && let Some(start) = it.init.as_ref().and_then(function_start)
        {
            // Keyed when its function is visited.
            self.names.insert(start, id.name.to_string());
        }
        walk::walk_variable_declarator(self, it);
    }

    fn visit_function(&mut self, it: &'a luna_js_syntax::ast::Function<'a>) {
        let name = match &it.id {
            Some(id) if !it.is_expression() => Some(id.name.to_string()),
            _ => self.names.remove(&it.span.start),
        };
        match name {
            Some(name) => {
                self.enter(&name, it.span);
                walk::walk_function(self, it);
                self.stack.pop();
            }
            None => walk::walk_function(self, it),
        }
    }

    fn visit_arrow_function_expression(&mut self, it: &'a ArrowFunctionExpression<'a>) {
        match self.names.remove(&it.span.start) {
            Some(name) => {
                self.enter(&name, it.span);
                walk::walk_arrow_function_expression(self, it);
                self.stack.pop();
            }
            None => walk::walk_arrow_function_expression(self, it),
        }
    }
}
