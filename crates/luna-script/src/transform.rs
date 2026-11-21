//! A script module's file as the JS engine runs it. Each `.js` file is parsed once by
//! `luna_js_syntax`, for its imports, its `throw`s, its first `**`, code built from strings
//! and its source map comment, and rewritten by edits of its text where luna rewrites it
//! (inlined view accessors, a module library's rewrites, `**` as `Math.pow`), with the map of
//! the edits back to the file. A `.ts` file is no script luna loads.

use luna_js_syntax::ast::*;
use luna_js_syntax::visit::{Visit, walk};
use luna_js_syntax::{Arena, Budget, Context, Error, Exhausted, Goal, Parsed, Source, Unbounded};

use crate::edit::{EditMap, Edits};
use crate::sourcemap::SourceMap;

/// A file of a script module as the JS engine runs it.
pub struct Transformed {
    /// The JavaScript: the file as written, or with luna's edits.
    pub code: String,
    /// The specifiers it imports, in source order.
    pub imports: Vec<String>,
    /// Where each import's specifier starts, in the order of `imports`.
    pub(crate) import_at: Vec<u32>,
    /// Positions in `code` back to the file; `None` for JavaScript that runs as written.
    pub(crate) map: Option<EditMap>,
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

/// The load error of `path`, a TypeScript file.
pub(crate) fn typescript(path: &str) -> String {
    format!(
        "{path} is TypeScript, which luna does not load: compile it to JavaScript with your tool \
         (tsc, esbuild, swc, …) and point the module at the `.js` it writes"
    )
}

/// Whether `path` names a TypeScript file.
pub(crate) fn is_typescript(path: &str) -> bool {
    [".ts", ".mts", ".cts", ".tsx"]
        .iter()
        .any(|e| path.ends_with(e))
}

/// Room a parse may take, at most `left` bytes more: a sandboxed module's files are read
/// within its memory cap.
pub(crate) struct Room {
    pub(crate) left: usize,
}

impl Budget for Room {
    fn take(&mut self, bytes: usize) -> Result<(), Exhausted> {
        self.left = self.left.checked_sub(bytes).ok_or(Exhausted::Memory)?;
        Ok(())
    }

    fn charge(&mut self, _: u64) -> Result<(), Exhausted> {
        Ok(())
    }
}

/// How each refusal for want of memory ends: what the module's memory cap leaves is less.
pub(crate) const PAST_CAP: &str = "than the module's memory cap leaves";

/// Parses `source`, the text of file `path`, as `goal`, with the parse's memory taken from
/// `budget` and no deeper than the thread's stack left holds. An error is the JS engine's
/// wording with the position in the file.
pub(crate) fn parse<'a>(
    arena: &'a Arena,
    source: &'a Source<'a>,
    path: &str,
    goal: Goal,
    budget: &mut dyn Budget,
) -> Result<Parsed<'a>, String> {
    let left = luna_script_rt::stack_left();
    let context = Context {
        max_depth: left.and_then(luna_js_syntax::depth_for_stack),
        ..Context::default()
    };
    let text = std::str::from_utf8(source.text()).unwrap_or_default();
    luna_js_syntax::parse(arena, source, goal, &context, budget).map_err(|e| match e {
        Error::Syntax(e) => {
            let (line, col) = line_col(text, e.span.start);
            format!("SyntaxError: {}\n    at {path}:{line}:{col}", e.message)
        }
        Error::Exhausted(Exhausted::Stack) => format!(
            "RangeError: Maximum call stack size exceeded: parsing {path} nests deeper than \
             the {} KiB left of the thread's stack hold",
            left.unwrap_or(0) >> 10
        ),
        Error::Exhausted(Exhausted::Memory) => {
            format!("{path} takes more memory to read {PAST_CAP}")
        }
        Error::Exhausted(why) => format!("parsing {path} stopped: {why:?}"),
    })
}

/// The source of `text`, file `path`; an error for a text past 4 GiB.
pub(crate) fn source<'t>(path: &str, text: &'t str) -> Result<Source<'t>, String> {
    Source::new(text).map_err(|_| format!("SyntaxError: the source is too long\n    at {path}"))
}

/// Line and column (both from 1, the column in characters) of byte `offset` in `text`.
pub(crate) fn line_col(text: &str, offset: u32) -> (usize, usize) {
    let before = &text[..(offset as usize).min(text.len())];
    let line = before.matches('\n').count() + 1;
    let start = before.rfind('\n').map_or(0, |i| i + 1);
    (line, before[start..].chars().count() + 1)
}

/// The URL in the last `//# sourceMappingURL=` comment after the code of `program`, whose text
/// is `text`: the comment a tool leaves at the end of the file it wrote. The same text in a
/// string or between statements names no map. The host reads the comments and removes
/// them from the code the engine compiles.
fn map_url(program: &Program, text: &str, edits: &mut Edits) -> Option<String> {
    let code = (program.directives.iter().map(|d| d.span.end))
        .chain(program.body.iter().map(|s| s.span().end))
        .max()
        .unwrap_or(0);
    let mut rest = &text[code as usize..];
    let mut url = None;
    loop {
        rest = rest.trim_start();
        if let Some(line) = rest.strip_prefix("//") {
            let end = line.find(['\n', '\r', '\u{2028}', '\u{2029}']);
            let (comment, after) = line.split_at(end.unwrap_or(line.len()));
            if let Some(u) = comment.strip_prefix("# sourceMappingURL=") {
                url = Some(u.trim().to_string());
                let from = (text.len() - rest.len()) as u32;
                let to = (text.len() - after.len()) as u32;
                edits.replace(from, to, "");
            }
            rest = after;
        } else if let Some(block) = rest.strip_prefix("/*") {
            rest = block.split_once("*/").map_or("", |(_, after)| after);
        } else {
            return url;
        }
    }
}

/// Where the operator `op` is between `from` and `to` of `text`, past spaces and comments.
fn operator(text: &str, from: u32, to: u32, op: &str) -> Option<u32> {
    let mut at = from as usize;
    while at < to as usize {
        let rest = &text[at..to as usize];
        if rest.starts_with(op) {
            return Some(at as u32);
        } else if let Some(line) = rest.strip_prefix("//") {
            at += 2 + line.find('\n').unwrap_or(line.len());
        } else if let Some(block) = rest.strip_prefix("/*") {
            at += 2 + block.find("*/")? + 2;
        } else {
            at += rest.chars().next()?.len_utf8();
        }
    }
    None
}

/// Finds the first `**` or `**=`.
#[derive(Default)]
struct Power(Option<u32>);

impl<'a> Visit<'a> for Power {
    fn visit_binary_expression(&mut self, it: &'a BinaryExpression<'a>) {
        if it.operator == BinaryOperator::Exponential {
            self.0.get_or_insert(it.span.start);
        }
        walk::walk_binary_expression(self, it);
    }

    fn visit_assignment_expression(&mut self, it: &'a AssignmentExpression<'a>) {
        if it.operator == AssignmentOperator::Exponential {
            self.0.get_or_insert(it.span.start);
        }
        walk::walk_assignment_expression(self, it);
    }
}

/// Rewrites `a ** b` to `Math.pow(a, b)` and `x **= b` to `x = Math.pow(x, b)` for a variable
/// or a property of one; `refused` is where another `**=` target is.
struct Pow<'e> {
    text: &'e str,
    edits: &'e mut Edits,
    refused: Option<u32>,
}

impl<'a> Visit<'a> for Pow<'_> {
    fn visit_binary_expression(&mut self, it: &'a BinaryExpression<'a>) {
        walk::walk_binary_expression(self, it);
        let (left, right) = (it.left.span(), it.right.span());
        if it.operator != BinaryOperator::Exponential {
            return;
        }
        if let Some(op) = operator(self.text, left.end, right.start, "**") {
            self.edits.insert(left.start, "Math.pow(");
            self.edits.replace(op, op + 2, ",");
            self.edits.insert(right.end, ")");
        }
    }

    fn visit_assignment_expression(&mut self, it: &'a AssignmentExpression<'a>) {
        walk::walk_assignment_expression(self, it);
        if it.operator != AssignmentOperator::Exponential {
            return;
        }
        let read = match &it.left {
            AssignmentTarget::AssignmentTargetIdentifier(id) => Some(id.name.to_string()),
            AssignmentTarget::StaticMemberExpression(m) => match &m.object {
                Expression::Identifier(o) => Some(format!("{}.{}", o.name, m.property.name)),
                _ => None,
            },
            _ => None,
        };
        let (left, right) = (it.left.span(), it.right.span());
        let op = operator(self.text, left.end, right.start, "**=");
        let (Some(read), Some(op)) = (read, op) else {
            self.refused.get_or_insert(it.span.start);
            return;
        };
        self.edits
            .replace(op, op + 3, format!("= Math.pow({read},"));
        self.edits.insert(right.end, ")");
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
    fn visit_throw_statement(&mut self, it: &'a ThrowStatement<'a>) {
        self.0
            .push((it.span.start, it.span.end, it.argument.span().start));
        walk::walk_throw_statement(self, it);
    }

    fn visit_new_expression(&mut self, it: &'a NewExpression<'a>) {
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

/// A string literal's value; a lone surrogate as U+FFFD.
pub(crate) fn string(s: &StringLiteral) -> String {
    match s.value() {
        luna_js_syntax::Cooked::Utf8(text) => text.into_owned(),
        luna_js_syntax::Cooked::Units(units) => String::from_utf16_lossy(&units),
    }
}

/// The specifiers `program` imports from, with where each starts, in source order.
fn imports(program: &Program) -> Vec<(u32, String)> {
    let mut found: Vec<(u32, String)> = Vec::new();
    for s in &program.body {
        let source = match s {
            Statement::ImportDeclaration(d) => &d.source,
            Statement::ExportFromDeclaration(d) => &d.source,
            Statement::ExportAllDeclaration(d) => &d.source,
            _ => continue,
        };
        let name = string(source);
        if !found.iter().any(|(_, n)| *n == name) {
            found.push((source.span.start, name));
        }
    }
    found
}

/// Transforms the file at `path` (relative to its module's directory): a `.js` file as
/// written, with its view accessor calls whose layout the file declares turned into
/// typed-array indexing by edits that a map takes back to the file. A syntax error is `Err`
/// with its position in the file; a TypeScript file is an error that says to compile it.
pub fn transform(path: &str, text: &str) -> Result<Transformed, String> {
    transform_with(path, text, &[], false, &mut Unbounded)
}

/// What linking a module library changes in a file, by where the source's functions start.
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
        native: bool,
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
    /// its declaration says.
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

/// `() => [a, b]`, or `null` for no captures.
fn thunk(captures: &[String]) -> String {
    match captures {
        [] => "null".into(),
        c => format!("() => [{}]", c.join(", ")),
    }
}

/// Writes a library's rewrites of a file as edits.
struct Link<'e> {
    edits: &'e mut Edits,
    plan: &'e [Rewrite],
    /// How many uses and initialisers of cells were rewritten.
    cells: usize,
}

impl Link<'_> {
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
    fn cell(&self, start: u32) -> Option<String> {
        self.plan.iter().find_map(|r| match r {
            Rewrite::Cell { index, uses, .. } if uses.contains(&start) => {
                Some(format!("__luna_cells[{index}]"))
            }
            _ => None,
        })
    }

    /// Wraps the callback with `span` in `__luna_compiled(key, …, captures)` when it is tagged
    /// at `start`.
    fn tag(&mut self, start: u32, span: Span) {
        let Some(Rewrite::Tag { key, captures, .. }) = self.at(start) else {
            return;
        };
        let key = serde_json::to_string(key).expect("a string");
        let after = format!(", {})", thunk(captures));
        self.edits
            .insert(span.start, format!("__luna_compiled({key}, "));
        self.edits.insert(span.end, after);
    }

    /// `__luna_methods([[name, key, captures], …], ` before an object with tagged methods.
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
                let name = serde_json::to_string(&name).expect("a string");
                let key = serde_json::to_string(key).expect("a string");
                Some(format!("[{name}, {key}, {}]", thunk(captures)))
            })
            .collect();
        (!tagged.is_empty()).then(|| format!("__luna_methods([{}], ", tagged.join(", ")))
    }

    /// Edits the `return`s of `body`, the body of a function whose results are checked.
    fn returns(&mut self, body: &FunctionBody, code: char, name: &str) {
        let name = serde_json::to_string(name).expect("a string");
        let mut returns = Returns(Vec::new());
        returns.visit_statements(&body.statements);
        for (span, value) in returns.0 {
            match value {
                // Left of `??` the check is no tail call, so the function's frame stays on
                // the stack of what it throws; it returns its value, never `null`, and
                // `undefined` only where `void 0` is the same. Its text maps to where the
                // value starts, where it throws.
                Some(value) => {
                    self.edits.insert(value.start, "__luna_returns((");
                    let after = format!("), \"{code}\", {name}) ?? void 0");
                    self.edits.insert(value.end, after);
                }
                // The whole statement, ended by a `;`: what follows a bare `return` on its
                // next line is a statement of its own.
                None => self.edits.replace(
                    span.start,
                    span.end,
                    format!("return __luna_returns(undefined, \"{code}\", {name}) ?? void 0;"),
                ),
            }
        }
        // Ending without a `return` returns `undefined`, checked at the closing brace.
        if code != 'v' {
            let end = body.span.end - 1;
            let text = format!(";__luna_returns(undefined, \"{code}\", {name});");
            self.edits.insert(end, text);
        }
    }
}

/// The `return`s of one function's body, not those of the functions inside it: each
/// statement's span and its value's.
struct Returns(Vec<(Span, Option<Span>)>);

impl Returns {
    fn visit_statements<'a>(&mut self, statements: &'a luna_js_syntax::Vec<'a, Statement<'a>>) {
        for s in statements {
            self.visit_statement(s);
        }
    }
}

impl<'a> Visit<'a> for Returns {
    fn visit_function(&mut self, _: &'a Function<'a>) {}

    fn visit_arrow_function_expression(&mut self, _: &'a ArrowFunctionExpression<'a>) {}

    fn visit_class(&mut self, _: &'a Class<'a>) {}

    fn visit_return_statement(&mut self, it: &'a ReturnStatement<'a>) {
        self.0
            .push((it.span, it.argument.as_ref().map(GetSpan::span)));
        walk::walk_return_statement(self, it);
    }
}

impl<'a> Visit<'a> for Link<'_> {
    fn visit_identifier_reference(&mut self, it: &'a IdentifierReference<'a>) {
        if let Some(cell) = self.cell(it.span.start) {
            self.edits.replace(it.span.start, it.span.end, cell);
            self.cells += 1;
        }
    }

    fn visit_expression(&mut self, it: &'a Expression<'a>) {
        match it {
            Expression::FunctionExpression(f) => self.tag(f.span.start, f.span),
            Expression::ArrowFunctionExpression(f) => self.tag(f.span.start, f.span),
            Expression::ObjectExpression(o) => {
                if let Some(text) = self.methods(o) {
                    self.edits.insert(o.span.start, text);
                    self.edits.insert(o.span.end, ")");
                }
            }
            _ => {}
        }
        walk::walk_expression(self, it);
    }

    fn visit_object_property(&mut self, it: &'a ObjectProperty<'a>) {
        // A method is not tagged in place, which would make it a function expression (no
        // `super`, a binding of its name in its body): the object around it is.
        match &it.value {
            Expression::FunctionExpression(f) if it.method => {
                self.visit_property_key(&it.key);
                self.visit_function(f);
            }
            // `{ name }` whose value is a cell is `{ name: cell }`.
            Expression::Identifier(id) if it.shorthand => match self.cell(id.span.start) {
                Some(cell) => {
                    let text = format!("{}: {cell}", id.name);
                    self.edits.replace(it.span.start, it.span.end, text);
                    self.cells += 1;
                }
                None => walk::walk_object_property(self, it),
            },
            _ => walk::walk_object_property(self, it),
        }
    }

    fn visit_variable_declarator(&mut self, it: &'a VariableDeclarator<'a>) {
        if let Some(init) = &it.init {
            let start = init.span().start;
            let index = self.plan.iter().find_map(|r| match r {
                Rewrite::Cell { index, init, .. } if *init == start => Some(*index),
                _ => None,
            });
            if let Some(index) = index {
                self.edits
                    .insert(start, format!("__luna_cells[{index}] = "));
                self.cells += 1;
            }
        }
        walk::walk_variable_declarator(self, it);
    }

    fn visit_function(&mut self, it: &'a Function<'a>) {
        walk::walk_function(self, it);
        let Some(body) = &it.body else {
            return;
        };
        let checked = self.plan.iter().find_map(|r| match r {
            Rewrite::Returns { start, code, name } if *start == it.span.start => {
                Some((*code, name.clone()))
            }
            _ => None,
        });
        if let Some((code, name)) = checked {
            self.returns(body, code, &name);
        }
        let Some(Rewrite::Entry {
            id,
            sig,
            captures,
            nested,
            native,
            ..
        }) = self.at(it.span.start)
        else {
            return;
        };
        let names = it
            .params
            .items
            .iter()
            .map(|p| p.pattern.get_identifier_name());
        let names: Option<Vec<String>> = names.map(|n| n.map(str::to_string)).collect();
        // Only plain parameters cross: the interpreted body runs.
        let (Some(names), None) = (names, &it.params.rest) else {
            return;
        };
        let Some(text) = entry(*id, sig, captures, *nested, *native, &names) else {
            return;
        };
        // After the body's directives, so that they stay its directives.
        let at = (body.directives.last()).map_or(body.span.start + 1, |d| d.span.end);
        self.edits.insert(at, format!(";{text}"));
    }
}

/// The registrations a library's `plan` adds after a file's code, which ends at `end`.
fn registrations(edits: &mut Edits, plan: &[Rewrite], end: u32) {
    let scripts = plan.iter().filter_map(|r| match r {
        Rewrite::Script { id, sig, name } => Some(format!("__luna_script({id}, {sig:?}, {name});")),
        Rewrite::Enum { id, name, members } => {
            Some(format!("__luna_enum({id}, () => {name}, {members});"))
        }
        _ => None,
    });
    let scripts: Vec<String> = scripts.collect();
    if !scripts.is_empty() {
        edits.insert(end, format!("\n;{}\n", scripts.join("\n")));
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
    native: bool,
    names: &[String],
) -> Option<String> {
    let (params, result) = sig.split_once(':')?;
    if params.len() != names.len() {
        return None;
    }
    if native {
        let mut local = "__luna_result".to_string();
        while names.contains(&local) {
            local.push('_');
        }
        let mut args = vec![id.to_string()];
        args.extend_from_slice(names);
        let args = args.join(", ");
        return Some(format!(
            "{{ const {local} = __luna_enter.scalar({args}); if ({local} !== null) return {local}; }}"
        ));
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

/// [`transform`], with a module library's rewrites applied after the views were inlined, with
/// `**` as `Math.pow` when `pow` (a module that ships compiled, whose `Math.pow` is
/// luna.math's), and with the parse's memory taken from `budget`.
pub(crate) fn transform_with(
    path: &str,
    text: &str,
    plan: &[Rewrite],
    pow: bool,
    budget: &mut dyn Budget,
) -> Result<Transformed, String> {
    if is_typescript(path) {
        return Err(typescript(path));
    }
    let source = source(path, text)?;
    let arena = Arena::new();
    let parsed = parse(&arena, &source, path, Goal::Module, budget)?;
    let program = &parsed.program;
    let (import_at, imports) = imports(program).into_iter().unzip();
    let mut power = Power::default();
    power.visit_program(program);
    let mut throws = Throws(Vec::new());
    throws.visit_program(program);
    let throws: Vec<Throw> = (throws.0.iter())
        .map(|&(from, to, at)| Throw {
            from: line_col(text, from),
            to: line_col(text, to),
            at: line_col(text, at),
        })
        .collect();
    let from_string = luna_tsc::front::code_from_string(program, &parsed.analysis);
    let from_string = from_string.map(|(at, why)| {
        let (line, col) = line_col(text, at);
        format!("{why}\n    at {path}:{line}:{col}")
    });
    let rewrite_pow = pow && power.0.is_some();
    let power = power.0.map(|at| line_col(text, at));

    let mut edits = Edits::default();
    let map_url = map_url(program, text, &mut edits);
    if !plan.is_empty() {
        // First, before any other edit at the start of the file.
        edits.insert(0, GLUE);
    }
    crate::inline::views(&mut edits, program, &parsed.analysis, text);
    if rewrite_pow {
        let mut p = Pow {
            text,
            edits: &mut edits,
            refused: None,
        };
        p.visit_program(program);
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
            edits: &mut edits,
            plan,
            cells: 0,
        };
        link.visit_program(program);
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
        registrations(&mut edits, plan, text.len() as u32);
    }
    // JavaScript runs as written unless luna edited it.
    let (code, map) = match edits.is_empty() {
        true => (text.to_string(), None),
        false => {
            let edited = edits.apply(text);
            (edited.code, Some(edited.map))
        }
    };
    Ok(Transformed {
        code,
        imports,
        import_at,
        map,
        throws,
        power,
        from_string,
        map_url,
    })
}

/// `text` with every `<path>:<line>:<col>` of the JavaScript of `path` replaced by the position
/// in the file that `map` gives (the same, for JavaScript that runs as written), a position
/// within a `throw` statement by its thrown value's, that by the position in the code the
/// file wraps when it wraps code (`wrapped`), and that by the author's file and position when
/// the file came with a tool's source map, `tool`.
pub(crate) fn remap(
    text: &str,
    path: &str,
    map: Option<&EditMap>,
    throws: &[Throw],
    wrapped: Option<&EditMap>,
    tool: Option<&ToolMap>,
) -> String {
    remap_to(text, path, |line, col| {
        let (line, col) = match map {
            Some(map) => map.position(line, col)?,
            None => (line, col),
        };
        let (line, col) = snap(throws, line as usize, col as usize);
        let (line, col) = (line as u32, col as u32);
        let (line, col) = match wrapped {
            Some(map) => map.position(line, col)?,
            None => (line, col),
        };
        Some(match tool.and_then(|t| author(t, line, col)) {
            // Marked, so no file of the module that has the author's file's name maps it again.
            Some((file, line, col)) => format!("{file}{}:{line}:{col}", crate::library::KEEP),
            None => format!("{path}:{line}:{col}"),
        })
    })
}

/// The source map a tool left for a `.js` file, and the file its relative sources are paths
/// from: the map's own file, or the `.js` file for a map inside it.
pub(crate) type ToolMap = (SourceMap, String);

/// Where the author wrote `(line, col)` (both from 1) of a `.js` file that a tool made with the
/// source map `tool`: the author's file, as a path from the module's directory, and the
/// position in it. `None` where the map has nothing for that line.
pub(crate) fn author(tool: &ToolMap, line: u32, col: u32) -> Option<(String, u32, u32)> {
    let (tool, from) = tool;
    let (source, src_line, src_col) = tool.lookup(line.checked_sub(1)?, col.saturating_sub(1))?;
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
    Some((file, src_line + 1, src_col + 1))
}

/// The source map a tool left for a `.js` file whose source map comment gives `url`, with
/// the file the map is in when it is one: `Err` when the map cannot be had. `read` reads the
/// file a URL names, a path from the `.js` file, charging its text to the budget it is given
/// before reading it, and gives its text and its path from the module's directory. An inline
/// map's text is charged to `budget` before it is decoded.
pub(crate) fn tool_map(
    url: &str,
    read: impl FnOnce(&str, &mut dyn Budget) -> Result<(String, String), String>,
    budget: &mut dyn Budget,
) -> Result<(SourceMap, Option<String>), String> {
    let (json, file, named) = match url.strip_prefix("data:") {
        Some(data) => {
            let payload = data
                .strip_prefix("application/json;")
                .and_then(|d| d.split_once("base64,"));
            if let Some((_, b)) = payload {
                let decoded = b.len() / 4 * 3;
                let charged = budget.take(decoded);
                charged.map_err(|_| "its inline source map is larger than the module's memory")?;
            }
            let bytes = payload.and_then(|(_, b)| base64(b));
            let json = bytes.and_then(|b| String::from_utf8(b).ok());
            let why = "its inline source map is not base64 JSON in a `data:` URL";
            (json.ok_or(why)?, None, "inline source map".to_string())
        }
        None => {
            let path = percent_decoded(url);
            let (json, file) =
                read(&path, budget).map_err(|why| format!("its source map: {why}"))?;
            (json, Some(file), format!("source map `{path}`"))
        }
    };
    match SourceMap::from_json(&json, budget) {
        Ok(map) => Ok((map, file)),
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

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;

    #[test]
    fn a_checked_bare_return_ends_its_statement_as_it_did() {
        let text = "function f(x) {\n  if (x) return\n  (x)\n  return 7;\n}\n\
                    function g(x) {\n  if (x) return\n  +5\n  return 7;\n}\n\
                    function h(x) { if (x) return; else return 2; }\n\
                    [f(1), f(0), g(1), g(0), h(1), h(0)].join();\n";
        let at = |name: &str| text.find(&format!("function {name}")).unwrap() as u32;
        let plan: Vec<Rewrite> = ["f", "g", "h"]
            .map(|name| Rewrite::Returns {
                start: at(name),
                code: 'n',
                name: name.into(),
            })
            .into();
        let out = transform_with("m.js", text, &plan, false, &mut Unbounded).unwrap();
        // The runtime's check, as a global: it passes every value through.
        let (_, code) = out.code.split_once("from \"luna:contract\";").unwrap();
        let code = format!("globalThis.__luna_returns = (v) => v;\n{code}");
        assert_eq!(crate::testing::eval_text(&code), ",7,,7,,2", "{}", out.code);
    }
}
