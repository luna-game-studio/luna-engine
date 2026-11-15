//! The front: a script module's functions, each with a stable key.
//!
//! A **key** names a function by where it is registered or declared, never by its position:
//! `combat.ts#load/system[game.combat.track].run` for the `run` of a system, `…/capability[id]`
//! for a capability's handler, `…/api[table].entry` for an entry of a table the module
//! provides, and `turret.ts#aim` or `turret.ts#load/aim` for a function declared (or bound to a
//! `const`) by name, at the top level or inside another keyed function. Functions with no such
//! name have no key: they are part of the function around them.

use std::collections::HashMap;

use oxc_allocator::Allocator;
use oxc_ast::ast::*;
use oxc_ast_visit::{Visit, walk};
use oxc_semantic::ScopeFlags;

use crate::check::File;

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
/// reads them), file by file in source order. A file that does not parse is an error naming
/// it.
pub fn functions(files: &[(&str, &str)]) -> Result<Vec<Function>, String> {
    let allocator = Allocator::default();
    let mut found = Vec::new();
    for (path, text) in files {
        let parsed = File::parse(&allocator, path, text)?;
        let mut v = Walk {
            path: path.to_string(),
            names: HashMap::new(),
            stack: Vec::new(),
            found: Vec::new(),
        };
        v.visit_program(parsed.semantic().nodes().program());
        found.extend(v.found);
    }
    Ok(found)
}

/// Walks one file: names functions and keeps the stack of keyed functions around each node.
struct Walk {
    path: String,
    /// Names given to function nodes by where they appear, by the node's start.
    names: HashMap<u32, String>,
    /// The keyed functions around the node being visited, by index into `found`.
    stack: Vec<usize>,
    found: Vec<Function>,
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

impl Walk {
    /// Starts a keyed function named `name` inside the innermost keyed one.
    fn enter(&mut self, name: &str, span: oxc_span::Span) {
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
                self.names
                    .insert(start, format!("{prefix}.{}", name.display()));
            }
        }
    }
}

impl<'a> Visit<'a> for Walk {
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
                        self.properties(o, &format!("system[{name}]"));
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
                }
            }
            Expression::StaticMemberExpression(m)
                if m.property.name == "provide"
                    && matches!(&m.object, Expression::Identifier(o) if o.name == "api") =>
            {
                if let (Some(table), Some(Expression::ObjectExpression(o))) =
                    (arg(0).and_then(literal), arg(1))
                {
                    self.properties(o, &format!("api[{table}]"));
                }
            }
            _ => {}
        }
        walk::walk_call_expression(self, it);
    }

    fn visit_variable_declarator(&mut self, it: &VariableDeclarator<'a>) {
        if let Some(id) = it.id.get_binding_identifier()
            && let Some(start) = it.init.as_ref().and_then(function_start)
        {
            // Keyed when its function is visited.
            self.names.insert(start, id.name.to_string());
        }
        walk::walk_variable_declarator(self, it);
    }

    fn visit_function(&mut self, it: &oxc_ast::ast::Function<'a>, flags: ScopeFlags) {
        let name = match &it.id {
            Some(id) if it.is_declaration() => Some(id.name.to_string()),
            _ => self.names.remove(&it.span.start),
        };
        match name {
            Some(name) => {
                self.enter(&name, it.span);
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
                walk::walk_arrow_function_expression(self, it);
                self.stack.pop();
            }
            None => walk::walk_arrow_function_expression(self, it),
        }
    }
}
