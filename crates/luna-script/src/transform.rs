//! TypeScript to JavaScript with oxc (parse, semantic, transform, codegen) to ES2022 with a
//! source map, and the import specifiers of every file from its module record.

use std::path::{Path, PathBuf};

use oxc_allocator::{Allocator, TakeIn};
use oxc_ast::ast::{
    Argument, AssignmentExpression, AssignmentOperator, AssignmentTarget, BinaryExpression,
    BinaryOperator, Expression, Function, NewExpression, ObjectExpression, ObjectProperty,
    ObjectPropertyKind, Program, SimpleAssignmentTarget, Statement, ThrowStatement,
    VariableDeclarator,
};
use oxc_ast::builder::AstBuilder;
use oxc_ast_visit::{Visit, VisitMut, walk, walk_mut};
use oxc_codegen::{Codegen, CodegenOptions};
use oxc_diagnostics::OxcDiagnostic;
use oxc_parser::Parser;
use oxc_semantic::{ScopeFlags, SemanticBuilder};
use oxc_sourcemap::SourceMap;
use oxc_span::{GetSpan, SPAN, SourceType, Span};
use oxc_transformer::{TransformOptions, Transformer};

/// A file of a script module as the JS engine runs it.
pub struct Transformed {
    /// The JavaScript: ES2022 for a `.ts` file, the text itself for a `.js` file whose view
    /// accessors were not inlined.
    pub code: String,
    /// The specifiers it imports at run time, in source order; `import type` is left out.
    pub imports: Vec<String>,
    /// Positions in `code` back to the source; `None` for JavaScript that runs as written.
    pub(crate) map: Option<SourceMap<'static>>,
    /// The source's `throw` statements and `new Array(…)` expressions.
    pub(crate) throws: Vec<Throw>,
    /// Line and column of the first `**` or `**=` in the source, which a `platform` module may
    /// not use: engines round it differently and it is no `Math` function to replace.
    pub(crate) power: Option<(usize, usize)>,
    /// Code built from a string (`eval`, `Function`) at `path:line:column`, which no script
    /// module may run.
    pub(crate) from_string: Option<String>,
    /// The URL of the file's source map comment, when it has one.
    pub(crate) map_url: Option<String>,
}

/// The URL in the last `//# sourceMappingURL=` comment after the code of `program`, whose text
/// is `text`: the comment a tool leaves at the end of the file it wrote. The same text in a
/// string or between statements names no map.
fn map_url(program: &Program, text: &str) -> Option<String> {
    let last = |spans: &mut dyn Iterator<Item = Span>| spans.last().map_or(0, |s| s.end);
    let code = last(&mut program.directives.iter().map(|d| d.span))
        .max(last(&mut program.body.iter().map(GetSpan::span)));
    let after = program.comments.iter().rev();
    after.take_while(|c| c.span.start >= code).find_map(|c| {
        let comment = &text[c.span.start as usize..c.span.end as usize];
        let url = comment.strip_prefix("//# sourceMappingURL=")?;
        Some(url.trim().to_string())
    })
}

/// Rewrites `a ** b` to `Math.pow(a, b)` and `x **= b` to `x = Math.pow(x, b)` for a variable
/// or a property of one; `refused` is where another `**=` target is.
struct Pow<'a> {
    allocator: &'a Allocator,
    ast: AstBuilder<'a>,
    refused: Option<u32>,
}

impl<'a> Pow<'a> {
    /// `Math.pow(<read>, 0)` parsed, its arguments to be replaced.
    fn call(&self, read: &str) -> Expression<'a> {
        let text = self.allocator.alloc_str(&format!("Math.pow({read}, 0)"));
        let parsed = Parser::new(self.allocator, text, SourceType::mjs()).parse_expression();
        let Ok(mut call) = parsed else {
            unreachable!("the call parses")
        };
        NoSpans.visit_expression(&mut call);
        call
    }
}

impl<'a> VisitMut<'a> for Pow<'a> {
    fn visit_expression(&mut self, it: &mut Expression<'a>) {
        walk_mut::walk_expression(self, it);
        match it {
            Expression::BinaryExpression(b) if b.operator == BinaryOperator::Exponential => {
                let (left, right) = (b.left.take_in(&self.ast), b.right.take_in(&self.ast));
                let mut call = self.call("0");
                if let Expression::CallExpression(c) = &mut call {
                    c.arguments[0] = Argument::from(left);
                    c.arguments[1] = Argument::from(right);
                }
                *it = call;
            }
            Expression::AssignmentExpression(a)
                if a.operator == AssignmentOperator::Exponential =>
            {
                let read = match &a.left {
                    AssignmentTarget::AssignmentTargetIdentifier(id) => Some(id.name.to_string()),
                    AssignmentTarget::StaticMemberExpression(m) => match &m.object {
                        Expression::Identifier(o) => {
                            Some(format!("{}.{}", o.name, m.property.name))
                        }
                        _ => None,
                    },
                    _ => None,
                };
                let Some(read) = read else {
                    self.refused.get_or_insert(a.span.start);
                    return;
                };
                let mut call = self.call(&read);
                if let Expression::CallExpression(c) = &mut call {
                    c.arguments[1] = Argument::from(a.right.take_in(&self.ast));
                }
                a.operator = AssignmentOperator::Assign;
                a.right = call;
            }
            _ => {}
        }
    }
}

/// Finds the first `**` or `**=`.
#[derive(Default)]
struct Power(Option<u32>);

impl<'a> Visit<'a> for Power {
    fn visit_binary_expression(&mut self, it: &BinaryExpression<'a>) {
        if it.operator == BinaryOperator::Exponential {
            self.0.get_or_insert(it.span.start);
        }
        walk::walk_binary_expression(self, it);
    }

    fn visit_assignment_expression(&mut self, it: &AssignmentExpression<'a>) {
        if it.operator == AssignmentOperator::Exponential {
            self.0.get_or_insert(it.span.start);
        }
        walk::walk_assignment_expression(self, it);
    }
}

/// A `throw` statement, by line and column (from 1): where it starts and ends, and where the
/// value it throws starts. An error built while it runs names that position, in both forms,
/// whatever position the engine records last within the statement. A `new Array(…)`, which
/// throws for a length that is none, is one too, named by its start.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Throw {
    from: (usize, usize),
    to: (usize, usize),
    at: (usize, usize),
}

/// The `throw` statements of a file, as byte spans: statement and thrown value's start.
struct Throws(Vec<(u32, u32, u32)>);

impl<'a> Visit<'a> for Throws {
    fn visit_throw_statement(&mut self, it: &ThrowStatement<'a>) {
        self.0
            .push((it.span.start, it.span.end, it.argument.span().start));
        walk::walk_throw_statement(self, it);
    }

    fn visit_new_expression(&mut self, it: &NewExpression<'a>) {
        if matches!(&it.callee, Expression::Identifier(id) if id.name == "Array") {
            self.0.push((it.span.start, it.span.end, it.span.start));
        }
        walk::walk_new_expression(self, it);
    }
}

/// Position `(line, col)` of a file with `throws`: the thrown value's of the innermost
/// statement that holds it, else itself.
pub(crate) fn snap(throws: &[Throw], line: usize, col: usize) -> (usize, usize) {
    let inside = throws
        .iter()
        .filter(|t| t.from <= (line, col) && (line, col) < t.to);
    inside.max_by_key(|t| t.from).map_or((line, col), |t| t.at)
}

/// Refuses `text`, file `path`, where parsing it could overflow the thread's stack: nested
/// past what the engine compiles, or deeper than the stack left holds where the platform
/// says how much is left. A JavaScript `module` is read by `luna-js`'s parser, which bounds
/// its own depth, and refused at its first error, which `luna-js` would refuse too.
/// TypeScript and the code of `script.eval`, which that parser cannot read, are scanned for
/// how deep they could make a parser recurse.
pub(crate) fn fits_the_stack(path: &str, text: &str, module: bool) -> Result<(), String> {
    use luna_js::syntax::{Arena, Context, Error, Exhausted, Goal, Source, Unbounded, parse};
    let left = luna_script_rt::stack_left();
    let most = left.and_then(luna_js::front::depth_for_stack);
    let overflow = || {
        Err(format!(
            "RangeError: Maximum call stack size exceeded: parsing {path} nests deeper than \
             the {} KiB left of the thread's stack hold",
            left.unwrap_or(0) >> 10
        ))
    };
    let syntax_error = |message: &str, offset: u32| {
        let (line, col) = line_col(text, offset);
        Err(format!(
            "SyntaxError: {message}\n    at {path}:{line}:{col}"
        ))
    };
    if !module || path.ends_with(".ts") {
        return match crate::nesting::deepest(text) {
            Err(e) => syntax_error(&e.message, e.offset),
            Ok(deepest) if most.is_some_and(|most| deepest > most) => overflow(),
            Ok(_) => Ok(()),
        };
    }
    let Ok(source) = Source::new(text) else {
        return syntax_error("the source is too long", 0);
    };
    let context = Context {
        max_depth: most,
        ..Context::default()
    };
    let arena = Arena::new();
    match parse(&arena, &source, Goal::Module, &context, &mut Unbounded) {
        Ok(_) => Ok(()),
        Err(Error::Syntax(e)) => syntax_error(&e.message, e.span.start),
        Err(Error::Exhausted(Exhausted::Stack)) => overflow(),
        Err(Error::Exhausted(why)) => Err(format!("parsing {path} stopped: {why:?}")),
    }
}

/// Line and column (both from 1) of byte `offset` in `text`.
pub(crate) fn line_col(text: &str, offset: u32) -> (usize, usize) {
    let before = &text[..(offset as usize).min(text.len())];
    let line = before.matches('\n').count() + 1;
    let start = before.rfind('\n').map_or(0, |i| i + 1);
    (line, before[start..].chars().count() + 1)
}

/// The first error as the JS engine words a syntax error: `SyntaxError: <why>` and its position.
fn first_error<'a>(
    path: &str,
    text: &str,
    mut errors: impl Iterator<Item = &'a OxcDiagnostic>,
) -> Result<(), String> {
    let Some(e) = errors.next() else {
        return Ok(());
    };
    let at = e.labels.first().map_or(0, |l| l.offset());
    let (line, col) = line_col(text, at);
    Err(format!(
        "SyntaxError: {}\n    at {path}:{line}:{col}",
        e.message
    ))
}

/// Transforms the file at `path` (relative to its module's directory): a `.ts` file to
/// ES2022 JavaScript with a source map, a `.js` file as written; in both, view accessor calls
/// whose layout the file declares become typed-array indexing (a `.js` file then gets a source
/// map too). A syntax error is `Err` with its position in the file.
pub fn transform(path: &str, text: &str) -> Result<Transformed, String> {
    transform_with(path, text, &[], false)
}

/// What linking a module library changes in a file, by where the TypeScript's functions start.
#[derive(Clone, Debug)]
pub(crate) enum Rewrite {
    /// The callback starting at `start` becomes `__luna_compiled(key, fn, () => [captures])`,
    /// which registers the library's body for it; a method stays one, and the object around
    /// it becomes `__luna_methods([[name, key, () => [captures]], …], object)`.
    Tag {
        start: u32,
        key: String,
        captures: Vec<String>,
    },
    /// The function starting at `start` begins with a checked entry into compiled function
    /// `id`, whose parameters and result `sig` gives. A `nested` function's captures are read
    /// at every entry: each call of the function around it makes a closure of its own.
    Entry {
        start: u32,
        id: u32,
        sig: String,
        captures: Vec<String>,
        nested: bool,
    },
    /// `__luna_script(id, sig, name)` after the file's code: the library calls `name` by `id`.
    Script { id: u32, sig: String, name: String },
    /// The binding whose initialiser starts at `init` is module cell `index`: its initialiser
    /// `v` becomes `__luna_cells[index] = v` and each use of it, starting at one of `uses`,
    /// `__luna_cells[index]`.
    Cell {
        index: u32,
        init: u32,
        uses: Vec<u32>,
    },
    /// Each `return` of the function starting at `start` (not of a function inside it) gives
    /// its value through `__luna_returns(value, code, name)`, which throws at the `return` when
    /// the value is not of type `code` (`n` a number, `e` an entity, `b` a boolean, `v`
    /// undefined): the function is exported to a module crate's Rust part, which calls it as
    /// its annotations say.
    Returns {
        start: u32,
        code: char,
        name: String,
    },
    /// `__luna_enum(id, () => name, members)` after the file's code: the runtime checks the
    /// object of the file's variable `name` against `members`, the JSON of the values the
    /// library holds for enum `id`, `[name, value]` each.
    Enum {
        id: u32,
        name: String,
        members: String,
    },
}

/// The runtime's glue a rewritten file imports.
const GLUE: &str = "import { compiled as __luna_compiled, methods as __luna_methods, enter as \
                    __luna_enter, script as __luna_script, enumOf as __luna_enum, cx as \
                    __luna_cx, f64 as __luna_f64, view as __luna_view, out as __luna_out, \
                    outView as __luna_outv, cells as __luna_cells, returns as __luna_returns } \
                    from \"luna:contract\";";

/// Gives every node of parsed glue an empty span: it maps to nothing in the source.
struct NoSpans;

impl<'a> VisitMut<'a> for NoSpans {
    fn visit_span(&mut self, it: &mut Span) {
        *it = SPAN;
    }
}

/// The statements of `text`, a function body.
fn statements<'a>(allocator: &'a Allocator, text: &str) -> oxc_allocator::Vec<'a, Statement<'a>> {
    let text = allocator.alloc_str(&format!("function f() {{ {text} }}"));
    let mut program = Parser::new(allocator, text, SourceType::mjs())
        .parse()
        .program;
    NoSpans.visit_program(&mut program);
    match program.body.pop() {
        Some(Statement::FunctionDeclaration(mut f)) => {
            f.body.take().expect("a body").unbox().statements
        }
        _ => unreachable!("the glue parses"),
    }
}

/// Applies a library's rewrites to a file's program.
struct Link<'a, 'p> {
    allocator: &'a Allocator,
    ast: AstBuilder<'a>,
    plan: &'p [Rewrite],
    /// How many uses and initialisers of cells were rewritten.
    cells: usize,
}

impl<'a> Link<'a, '_> {
    fn at(&self, start: u32) -> Option<&Rewrite> {
        self.plan.iter().find(|r| match r {
            Rewrite::Tag { start: s, .. } | Rewrite::Entry { start: s, .. } => *s == start,
            Rewrite::Script { .. }
            | Rewrite::Cell { .. }
            | Rewrite::Enum { .. }
            | Rewrite::Returns { .. } => false,
        })
    }

    /// `__luna_cells[k]` for the use of a cell that starts at `start`.
    fn cell(&mut self, start: u32) -> Option<Expression<'a>> {
        let index = self.plan.iter().find_map(|r| match r {
            Rewrite::Cell { index, uses, .. } if uses.contains(&start) => Some(*index),
            _ => None,
        })?;
        self.cells += 1;
        Some(self.parsed(&format!("__luna_cells[{index}]")))
    }

    /// The expression `text`, which maps to nothing in the source.
    fn parsed(&self, text: &str) -> Expression<'a> {
        let text = self.allocator.alloc_str(text);
        let parsed = Parser::new(self.allocator, text, SourceType::mjs()).parse_expression();
        let Ok(mut e) = parsed else {
            unreachable!("the glue parses")
        };
        NoSpans.visit_expression(&mut e);
        e
    }

    /// `__luna_compiled(key, 0, captures)` for a tagged callback starting at `start`, its
    /// argument 1 to be the callback.
    fn tag(&self, start: u32) -> Option<String> {
        let Some(Rewrite::Tag { key, captures, .. }) = self.at(start) else {
            return None;
        };
        let key = serde_json::to_string(key).expect("a string");
        Some(format!("__luna_compiled({key}, 0, {})", thunk(captures)))
    }

    /// `__luna_methods([[name, key, captures], …], 0)` for an object with tagged methods, its
    /// argument 1 to be the object.
    fn methods(&self, o: &ObjectExpression) -> Option<String> {
        let tagged: Vec<String> = (o.properties.iter())
            .filter_map(|p| match p {
                ObjectPropertyKind::ObjectProperty(p) if p.method => Some(p),
                _ => None,
            })
            .filter_map(|p| {
                let (Expression::FunctionExpression(f), Some(name)) =
                    (&p.value, p.key.static_name())
                else {
                    return None;
                };
                let Some(Rewrite::Tag { key, captures, .. }) = self.at(f.span.start) else {
                    return None;
                };
                let name = serde_json::to_string(name.as_str()?).expect("a string");
                let key = serde_json::to_string(key).expect("a string");
                Some(format!("[{name}, {key}, {}]", thunk(captures)))
            })
            .collect();
        (!tagged.is_empty()).then(|| format!("__luna_methods([{}], 0)", tagged.join(", ")))
    }
}

/// `() => [a, b]`, or `null` for no captures.
fn thunk(captures: &[String]) -> String {
    match captures {
        [] => "null".into(),
        c => format!("() => [{}]", c.join(", ")),
    }
}

impl<'a> VisitMut<'a> for Link<'a, '_> {
    fn visit_program(&mut self, it: &mut Program<'a>) {
        walk_mut::walk_program(self, it);
        let scripts = self.plan.iter().filter_map(|r| match r {
            Rewrite::Script { id, sig, name } => {
                Some(format!("__luna_script({id}, {sig:?}, {name});"))
            }
            Rewrite::Enum { id, name, members } => {
                Some(format!("__luna_enum({id}, () => {name}, {members});"))
            }
            _ => None,
        });
        let text = format!("{GLUE}\n{}", scripts.collect::<Vec<_>>().join("\n"));
        let text = self.allocator.alloc_str(&text);
        let mut glue = Parser::new(self.allocator, text, SourceType::mjs())
            .parse()
            .program;
        NoSpans.visit_program(&mut glue);
        let mut body = glue.body.into_iter();
        it.body.insert(0, body.next().expect("the import"));
        it.body.extend(body);
    }

    fn visit_expression(&mut self, it: &mut Expression<'a>) {
        walk_mut::walk_expression(self, it);
        if let Expression::Identifier(id) = it {
            if let Some(cell) = self.cell(id.span.start) {
                *it = cell;
            }
            return;
        }
        let text = match it {
            Expression::FunctionExpression(f) => self.tag(f.span.start),
            Expression::ArrowFunctionExpression(f) => self.tag(f.span.start),
            Expression::ObjectExpression(o) => self.methods(o),
            _ => return,
        };
        let Some(text) = text else {
            return;
        };
        let text = self.allocator.alloc_str(&text);
        let parsed = Parser::new(self.allocator, text, SourceType::mjs()).parse_expression();
        let Ok(mut call) = parsed else {
            unreachable!("the glue parses")
        };
        NoSpans.visit_expression(&mut call);
        if let Expression::CallExpression(c) = &mut call {
            c.arguments[1] = Argument::from(it.take_in(&self.ast));
        }
        *it = call;
    }

    fn visit_object_property(&mut self, it: &mut ObjectProperty<'a>) {
        // A method is not tagged in place, which would make it a function expression (no
        // `super`, a binding of its name in its body): the object around it is.
        match &mut it.value {
            Expression::FunctionExpression(f) if it.method => {
                self.visit_property_key(&mut it.key);
                self.visit_function(f, ScopeFlags::Function);
            }
            _ => walk_mut::walk_object_property(self, it),
        }
        // `{ name }` whose value became a cell is `{ name: cell }`.
        it.shorthand &= matches!(it.value, Expression::Identifier(_));
    }

    fn visit_simple_assignment_target(&mut self, it: &mut SimpleAssignmentTarget<'a>) {
        walk_mut::walk_simple_assignment_target(self, it);
        let SimpleAssignmentTarget::AssignmentTargetIdentifier(id) = it else {
            return;
        };
        if let Some(Expression::ComputedMemberExpression(m)) = self.cell(id.span.start) {
            *it = SimpleAssignmentTarget::ComputedMemberExpression(m);
        }
    }

    fn visit_variable_declarator(&mut self, it: &mut VariableDeclarator<'a>) {
        walk_mut::walk_variable_declarator(self, it);
        let Some(init) = &mut it.init else {
            return;
        };
        let start = init.span().start;
        let index = self.plan.iter().find_map(|r| match r {
            Rewrite::Cell { index, init, .. } if *init == start => Some(*index),
            _ => None,
        });
        let Some(index) = index else {
            return;
        };
        let mut set = self.parsed(&format!("__luna_cells[{index}] = 0"));
        if let Expression::AssignmentExpression(a) = &mut set {
            a.right = init.take_in(&self.ast);
        }
        *init = set;
        self.cells += 1;
    }

    fn visit_function(&mut self, it: &mut Function<'a>, flags: ScopeFlags) {
        walk_mut::walk_function(self, it, flags);
        let checked = self.plan.iter().find_map(|r| match r {
            Rewrite::Returns { start, code, name } if *start == it.span.start => {
                Some((*code, name.clone()))
            }
            _ => None,
        });
        if let (Some((code, name)), Some(body)) = (checked, &mut it.body) {
            let shown = serde_json::to_string(&name).expect("a string");
            let mut returns = Returns {
                link: self,
                code,
                name,
            };
            returns.visit_function_body(body);
            // Ending without a `return` returns `undefined`, checked at the closing brace.
            if code != 'v' {
                let text = format!("__luna_returns(undefined, \"{code}\", {shown});");
                let mut end = statements(self.allocator, &text);
                if let Some(Statement::ExpressionStatement(e)) = end.first_mut()
                    && let Expression::CallExpression(c) = &mut e.expression
                {
                    c.span = Span::new(body.span.end - 1, body.span.end);
                }
                body.statements.extend(end);
            }
        }
        let Some(Rewrite::Entry {
            id,
            sig,
            captures,
            nested,
            ..
        }) = self.at(it.span.start)
        else {
            return;
        };
        let names = it
            .params
            .items
            .iter()
            .map(|p| p.pattern.get_binding_identifier());
        let names: Option<Vec<String>> = names.map(|b| b.map(|b| b.name.to_string())).collect();
        let (Some(names), None, Some(body)) = (names, &it.params.rest, &mut it.body) else {
            // Only plain parameters cross: the interpreted body runs.
            return;
        };
        let Some(text) = entry(*id, sig, captures, *nested, &names) else {
            return;
        };
        let entry = statements(self.allocator, &text);
        body.statements.splice(0..0, entry);
    }
}

/// Wraps the value of each `return` of one function's body in `__luna_returns`, not those of
/// the functions inside it.
struct Returns<'l, 'a, 'p> {
    link: &'l Link<'a, 'p>,
    code: char,
    name: String,
}

impl<'a> VisitMut<'a> for Returns<'_, 'a, '_> {
    fn visit_function(&mut self, _: &mut Function<'a>, _: ScopeFlags) {}

    fn visit_arrow_function_expression(
        &mut self,
        _: &mut oxc_ast::ast::ArrowFunctionExpression<'a>,
    ) {
    }

    fn visit_class(&mut self, _: &mut oxc_ast::ast::Class<'a>) {}

    fn visit_return_statement(&mut self, it: &mut oxc_ast::ast::ReturnStatement<'a>) {
        let name = serde_json::to_string(&self.name).expect("a string");
        // Left of `??` the check is no tail call, so the function's frame stays on the stack
        // of what it throws (an engine with proper tail calls would drop it); it returns its
        // value, never `null`, and `undefined` only where `void 0` is the same.
        let mut checked = self.link.parsed(&format!(
            "__luna_returns(undefined, \"{}\", {name}) ?? void 0",
            self.code
        ));
        if let Expression::LogicalExpression(l) = &mut checked
            && let Expression::CallExpression(c) = &mut l.left
        {
            // The check throws where the value returned starts, or at a bare `return`: the
            // callee's span is what the source map takes the call's position from.
            c.span = it.span;
            if let Some(value) = it.argument.take() {
                c.span = value.span();
                c.arguments[0] = Argument::from(value);
            }
            let at = c.span;
            if let Expression::Identifier(callee) = &mut c.callee {
                callee.span = at;
            }
        }
        it.argument = Some(checked);
    }
}

/// A checked entry into compiled function `id` whose parameters, `names`, and result `sig`
/// gives (`"enn:n"`): when every argument is of its parameter's type it is written to the
/// runtime's argument buffer by the boundary encoding (little-endian, packed) and the
/// function returns the compiled result; otherwise, or when the function is not linked, the
/// interpreted body runs. `None` for a signature that does not cross.
fn entry(
    id: u32,
    sig: &str,
    captures: &[String],
    nested: bool,
    names: &[String],
) -> Option<String> {
    let (params, result) = sig.split_once(':')?;
    if params.len() != names.len() {
        return None;
    }
    let (mut checks, mut puts, mut at) = (Vec::new(), String::new(), 0);
    for (code, n) in params.chars().zip(names) {
        let (check, put, size) = match code {
            'n' | 'e' if at % 8 == 0 => (
                format!("typeof {n} === \"number\""),
                format!("__luna_f64[{}] = {n};", at / 8),
                8,
            ),
            'n' | 'e' => (
                format!("typeof {n} === \"number\""),
                format!("__luna_view.setFloat64({at}, {n}, true);"),
                8,
            ),
            'b' => (
                format!("typeof {n} === \"boolean\""),
                format!("__luna_view.setUint8({at}, {n} ? 1 : 0);"),
                1,
            ),
            'h' => (
                format!(
                    "{n} !== null && typeof {n} === \"object\" && typeof {n}.id === \"number\""
                ),
                format!("__luna_view.setUint32({at}, {n}.id, true);"),
                4,
            ),
            'c' => (
                format!("{n} === __luna_cx"),
                format!("__luna_view.setUint32({at}, 0, true);"),
                4,
            ),
            _ => return None,
        };
        checks.push(check);
        puts += &put;
        at += size;
    }
    let ret = match result {
        "n" | "e" => "return __luna_out[0];",
        "b" => "return __luna_outv.getUint8(0) !== 0;",
        "v" => "return;",
        _ => return None,
    };
    let checks = if checks.is_empty() {
        "true".to_string()
    } else {
        checks.join(" && ")
    };
    let fresh = if nested && !captures.is_empty() {
        ", true"
    } else {
        ""
    };
    Some(format!(
        "if ({checks}) {{ {puts} if (__luna_enter({id}, {at}, {}{fresh}) >= 0) {ret} }}",
        thunk(captures)
    ))
}

/// [`transform`], with a module library's rewrites applied after the views were inlined, and
/// with `**` as `Math.pow` when `pow` (a module that ships compiled, whose `Math.pow` is
/// luna.math's).
pub(crate) fn transform_with(
    path: &str,
    text: &str,
    plan: &[Rewrite],
    pow: bool,
) -> Result<Transformed, String> {
    let ts = path.ends_with(".ts");
    let source_type = if ts {
        SourceType::ts()
    } else {
        SourceType::mjs()
    }
    .with_module(true);
    fits_the_stack(path, text, true)?;
    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, text, source_type).parse();
    first_error(path, text, parsed.diagnostics.errors())?;
    let requested = parsed.module_record.requested_modules.iter();
    let mut imports: Vec<(u32, String)> = requested
        .filter_map(|(name, uses)| {
            let first = uses.iter().find(|u| !u.is_type)?;
            Some((first.span.start, name.to_string()))
        })
        .collect();
    imports.sort();
    let imports = imports.into_iter().map(|(_, n)| n).collect();
    let mut power = Power::default();
    power.visit_program(&parsed.program);
    let mut throws = Throws(Vec::new());
    throws.visit_program(&parsed.program);
    let throws: Vec<Throw> = (throws.0.iter())
        .map(|&(from, to, at)| Throw {
            from: line_col(text, from),
            to: line_col(text, to),
            at: line_col(text, at),
        })
        .collect();
    let rewrite_pow = pow && power.0.is_some();
    let power = power.0.map(|at| line_col(text, at));
    let mut program = parsed.program;
    let semantic = SemanticBuilder::new()
        .with_check_syntax_error(ts)
        .with_enum_eval(ts)
        .build(&program);
    let from_string = luna_tsc::front::code_from_string(&program, semantic.semantic.scoping());
    let from_string = from_string.map(|(at, why)| {
        let (line, col) = line_col(text, at);
        format!("{why}\n    at {path}:{line}:{col}")
    });
    let map_url = map_url(&program, text);
    let as_written = |imports| Transformed {
        code: text.to_string(),
        imports,
        map: None,
        throws: throws.clone(),
        power,
        from_string: from_string.clone(),
        map_url: map_url.clone(),
    };
    let scoping = if ts {
        first_error(path, text, semantic.diagnostics.errors())?;
        let options = TransformOptions::from_target("es2022").expect("es2022 is a target");
        let done = Transformer::new(&allocator, Path::new(path), &options)
            .build_with_scoping(semantic.semantic.into_scoping(), &mut program);
        first_error(path, text, done.diagnostics.errors())?;
        done.scoping
    } else if semantic.diagnostics.is_empty() {
        semantic.semantic.into_scoping()
    } else {
        // The engine reports the error where the file has it.
        return Ok(as_written(imports));
    };
    // JavaScript runs as written unless accessor calls were inlined or a library linked.
    let inlined = crate::inline::views(&allocator, &mut program, &scoping, text);
    if !inlined && !ts && plan.is_empty() && !rewrite_pow {
        return Ok(as_written(imports));
    }
    if rewrite_pow {
        let mut p = Pow {
            allocator: &allocator,
            ast: AstBuilder::new(&allocator),
            refused: None,
        };
        p.visit_program(&mut program);
        if let Some(at) = p.refused {
            let (line, col) = line_col(text, at);
            return Err(format!(
                "`**=` of this target does not become `Math.pow` (luna.math's) in a module that \
                 ships compiled: assign to a variable or a property of one\n    at {path}:{line}:{col}"
            ));
        }
    }
    if !plan.is_empty() {
        let mut link = Link {
            allocator: &allocator,
            ast: AstBuilder::new(&allocator),
            plan,
            cells: 0,
        };
        link.visit_program(&mut program);
        // Every use of a cell is a use of the one cell, or the forms would differ.
        let cells = plan.iter().map(|r| match r {
            Rewrite::Cell { uses, .. } => uses.len() + 1,
            _ => 0,
        });
        if link.cells != cells.sum::<usize>() {
            return Err(format!(
                "{path}: a variable the module's library keeps as a module cell is used where \
                 the cell cannot be"
            ));
        }
    }
    let out = Codegen::new()
        .with_options(CodegenOptions {
            source_map_path: Some(PathBuf::from(path)),
            ..CodegenOptions::default()
        })
        .build(&program);
    Ok(Transformed {
        code: out.code,
        imports,
        map: out.map.map(SourceMap::into_owned),
        throws,
        power,
        from_string,
        map_url,
    })
}

/// `text` with every `<path>:<line>:<col>` of the JavaScript of `path` replaced by the position
/// in the source that `map` gives (the same, for JavaScript that runs as written), a position
/// within a `throw` statement by its thrown value's, and that by the author's file and
/// position when the file came with a tool's source map, `tool`.
pub(crate) fn remap(
    text: &str,
    path: &str,
    map: Option<&SourceMap>,
    throws: &[Throw],
    tool: Option<&ToolMap>,
) -> String {
    let table = map.map(SourceMap::generate_lookup_table);
    remap_to(text, path, |line, col| {
        let (line, col) = match (map, &table) {
            (Some(map), Some(table)) => {
                let t =
                    map.lookup_token_approx(table, line.checked_sub(1)?, col.saturating_sub(1))?;
                (t.get_src_line() + 1, t.get_src_col() + 1)
            }
            _ => (line, col),
        };
        let (line, col) = snap(throws, line as usize, col as usize);
        let (line, col) = (line as u32, col as u32);
        Some(match tool.and_then(|t| author(t, line, col)) {
            // Marked, so no file of the module that has the author's file's name maps it again.
            Some((file, line, col)) => format!("{file}{}:{line}:{col}", crate::library::KEEP),
            None => format!("{path}:{line}:{col}"),
        })
    })
}

/// The source map a tool left for a `.js` file, and the file its relative sources are paths
/// from: the map's own file, or the `.js` file for a map inside it.
pub(crate) type ToolMap = (SourceMap<'static>, String);

/// Where the author wrote `(line, col)` (both from 1) of a `.js` file that a tool made with the
/// source map `tool`: the author's file, as a path from the module's directory, and the
/// position in it. `None` where the map has nothing for that line.
pub(crate) fn author(tool: &ToolMap, line: u32, col: u32) -> Option<(String, u32, u32)> {
    let (tool, from) = tool;
    let (line, col) = (line.checked_sub(1)?, col.saturating_sub(1));
    // The last token at or before the position: tokens are in the order of the file.
    let (mut low, mut high) = (0, tool.get_tokens().len() as u32);
    while low < high {
        let mid = (low + high) / 2;
        let t = tool.get_token(mid)?;
        if (t.get_dst_line(), t.get_dst_col()) <= (line, col) {
            low = mid + 1;
        } else {
            high = mid;
        }
    }
    let t = tool.get_token(low.checked_sub(1)?)?;
    let source = tool.get_source(t.get_source_id()?)?;
    if t.get_dst_line() != line {
        return None;
    }
    // The root goes before the source as it is: `webpack:///` keeps its slashes.
    let source = match tool.get_source_root() {
        Some(root) if root.is_empty() || root.ends_with('/') => format!("{root}{source}"),
        Some(root) => format!("{root}/{source}"),
        None => source.to_string(),
    };
    // A relative source is a path from the map.
    let file = if source.contains("://") || source.starts_with('/') {
        source
    } else {
        let mut parts: Vec<&str> = from.split('/').collect();
        parts.pop();
        for p in source.split('/') {
            match p {
                "." | "" => {}
                ".." if parts.last().is_some_and(|l| *l != "..") => {
                    parts.pop();
                }
                p => parts.push(p),
            }
        }
        parts.join("/")
    };
    Some((file, t.get_src_line() + 1, t.get_src_col() + 1))
}

/// The source map a tool left for a `.js` file whose source map comment gives `url`, with
/// the file the map is in when it is one: `Err` when the map cannot be had. `read` reads the
/// file a URL names, a path from the `.js` file, and gives its text and its path from the
/// module's directory.
pub(crate) fn tool_map(
    url: &str,
    read: impl FnOnce(&str) -> Result<(String, String), String>,
) -> Result<(SourceMap<'static>, Option<String>), String> {
    let (json, file, named) = match url.strip_prefix("data:") {
        Some(data) => {
            let payload = data
                .strip_prefix("application/json;")
                .and_then(|d| d.split_once("base64,"));
            let bytes = payload.and_then(|(_, b)| base64(b));
            let json = bytes.and_then(|b| String::from_utf8(b).ok());
            let why = "its inline source map is not base64 JSON in a `data:` URL";
            (json.ok_or(why)?, None, "inline source map".to_string())
        }
        None => {
            let path = percent_decoded(url);
            let (json, file) = read(&path).map_err(|why| format!("its source map: {why}"))?;
            (json, Some(file), format!("source map `{path}`"))
        }
    };
    match SourceMap::from_json_string(&json) {
        Ok(map) => Ok((map.into_owned(), file)),
        Err(e) => Err(format!("its {named} does not parse: {e}")),
    }
}

/// `url` with its percent escapes decoded (`%2E` is a dot); as it is where that is no UTF-8.
fn percent_decoded(url: &str) -> String {
    let (mut out, mut rest) = (Vec::with_capacity(url.len()), url.as_bytes());
    while let [b, tail @ ..] = rest {
        let hex = |k: usize| (tail.get(k).copied().map(char::from)?.to_digit(16)).map(|d| d as u8);
        match (b, hex(0), hex(1)) {
            (b'%', Some(high), Some(low)) => {
                out.push(high << 4 | low);
                rest = &tail[2..];
            }
            _ => {
                out.push(*b);
                rest = tail;
            }
        }
    }
    String::from_utf8(out).unwrap_or_else(|_| url.to_string())
}

/// The bytes of standard base64 `text`, padded or not; `None` for anything else.
fn base64(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len() / 4 * 3);
    let (mut bits, mut have) = (0u32, 0);
    for c in text.trim_end_matches('=').bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        };
        bits = bits << 6 | u32::from(v);
        have += 6;
        if have >= 8 {
            have -= 8;
            out.push((bits >> have) as u8);
        }
    }
    Some(out)
}

/// `text` with every `<path>:<line>:<col>` replaced by the position `to` gives for it (both
/// from 1); positions `to` has none for stay.
// Only the browser backend maps positions itself.
#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
pub(crate) fn remap_with(
    text: &str,
    path: &str,
    to: impl Fn(u32, u32) -> Option<(u32, u32)>,
) -> String {
    remap_to(text, path, |line, col| {
        to(line, col).map(|(l, c)| format!("{path}:{l}:{c}"))
    })
}

/// `text` with every `<path>:<line>:<col>` (both from 1) replaced by the text `to` gives for
/// it; positions `to` has none for stay.
fn remap_to(text: &str, path: &str, to: impl Fn(u32, u32) -> Option<String>) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    let pattern = format!("{path}:");
    while let Some(at) = rest.find(&pattern) {
        let path_char = |c: char| c.is_alphanumeric() || "/._-".contains(c);
        let whole = rest[..at].chars().next_back().is_none_or(|c| !path_char(c));
        let after = &rest[at + pattern.len()..];
        let digits = |s: &str| s.find(|c: char| !c.is_ascii_digit()).unwrap_or(s.len());
        let (n, tail) = after.split_at(digits(after));
        let pos = tail.strip_prefix(':').and_then(|t| {
            let (c, tail) = t.split_at(digits(t));
            Some((to(n.parse::<u32>().ok()?, c.parse::<u32>().ok()?)?, tail))
        });
        match pos {
            Some((mapped, tail)) if whole => {
                out.push_str(&rest[..at]);
                out.push_str(&mapped);
                rest = tail;
            }
            _ => {
                out.push_str(&rest[..at + pattern.len()]);
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}
