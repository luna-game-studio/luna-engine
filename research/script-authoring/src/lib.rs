//! Desugars the sketched authoring API into today's `luna` calls, so that luna's own transform
//! (oxc, then the accessor inliner) and runtime run it unchanged.
//!
//! The input is a script module written against the sketch: a registry from `module(name)`,
//! components and channels registered on it, and systems built on it whose `each` callback takes
//! one row per query term:
//!
//! ```ts
//! const m = module("t.gate");
//! const P = m.component("P", { x: f32, y: f32, z: f32 });
//! m.system("integrate").write(P).read(V).each((p, v, it) => { p.x += v.x * it.dt; });
//! ```
//!
//! The output registers the same names with today's functions and turns each `each` into the
//! chunk loop a person writes today, which the inliner then turns into typed-array indexing:
//!
//! ```ts
//! const P = $component("t.gate::P", { x: f32, y: f32, z: f32 });
//! $system({ name: "t.gate.integrate", query: { read: [V], write: [P] }, run($chunk) {
//!   const p = $chunk.write(P), v = $chunk.read(V);
//!   for (let $i = 0; $i < $chunk.len; $i++) { p.setX($i, p.x($i) + (v.x($i) * $chunk.dt)); }
//! } });
//! ```
//!
//! The rewrite works on text: oxc parses and resolves the source, the rewrite records which
//! spans become which text, and the output is the source with those spans replaced (nested
//! replacements are emitted recursively). What it rejects is a compile error with the position.
//!
//! shortcut: covers what the measured examples use (components, channels, `single`, `each`,
//! `chunks`, capabilities); the sketch's `run`, observers, API tables and derived docs are
//! described in the research document only. Upgrade by moving the rewrite into luna-script's
//! transform, which already parses and resolves every file.

use std::collections::{BTreeSet, HashMap};
use std::fmt;

use oxc_allocator::Allocator;
use oxc_ast::ast::*;
use oxc_ast_visit::{Visit, walk};
use oxc_parser::Parser;
use oxc_semantic::{ScopeFlags, Scoping, SemanticBuilder, SymbolId};
use oxc_span::{GetSpan, SourceType, Span};

/// A compile error of the sketch, at a line and column of the file (1-based).
#[derive(Debug, Clone, PartialEq)]
pub struct Error {
    pub line: usize,
    pub column: usize,
    pub message: String,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "{}:{}: {}", self.line, self.column, self.message)
    }
}

/// Text that replaces a span: literal text and spans of the source, which are emitted with their
/// own replacements.
enum Part {
    Text(String),
    Src(Span),
}

struct Edit {
    span: Span,
    parts: Vec<Part>,
}

/// A component or channel handle registered in this file, with its fields: name to array or not.
struct Handle {
    full: String,
    fields: HashMap<String, Option<u32>>,
    /// The `default` option's text, if any.
    default: Option<Span>,
}

#[derive(Clone, Copy, PartialEq)]
enum TermKind {
    Read,
    Write,
    Marked,
    Single,
}

struct Desugar<'s> {
    src: &'s str,
    scoping: Scoping,
    edits: Vec<Edit>,
    errors: Vec<Error>,
    module: String,
    registry: Option<SymbolId>,
    handles: HashMap<SymbolId, Handle>,
    /// Statements to add after the registry's declaration (singletons, defaults).
    prelude: Vec<String>,
    /// Owner module singletons already declared, by module name.
    singletons: HashMap<String, String>,
    used_self: bool,
}

/// Desugars `src`, a TypeScript script module written against the sketch, into today's API.
/// A file that does not call `module()` from `luna` is returned as it is.
pub fn desugar(src: &str) -> Result<String, Vec<Error>> {
    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, src, SourceType::ts()).parse();
    if let Some(e) = parsed.diagnostics.errors().next() {
        let at = e.labels.first().map_or(0, |l| l.offset());
        return Err(vec![error_at(src, at as u32, e.message.to_string())]);
    }
    let program = parsed.program;
    let scoping = SemanticBuilder::new()
        .build(&program)
        .semantic
        .into_scoping();
    let mut d = Desugar {
        src,
        scoping,
        edits: Vec::new(),
        errors: Vec::new(),
        module: String::new(),
        registry: None,
        handles: HashMap::new(),
        prelude: Vec::new(),
        singletons: HashMap::new(),
        used_self: false,
    };
    let Some(registry_decl) = d.find_registry(&program) else {
        return Ok(src.to_string());
    };
    d.statements(&program);
    let mut selfs = SelfUses { d: &mut d };
    selfs.visit_program(&program);
    if !d.errors.is_empty() {
        return Err(d.errors);
    }
    let mut decl = Vec::new();
    if d.used_self {
        decl.push(format!("const $self = $singleton({:?});", d.module));
    }
    decl.append(&mut d.prelude);
    d.edits.push(Edit {
        span: registry_decl,
        parts: vec![Part::Text(decl.join("\n"))],
    });
    d.edits
        .sort_by(|a, b| (a.span.start, b.span.end).cmp(&(b.span.start, a.span.end)));
    Ok(d.emit(0, src.len() as u32))
}

fn error_at(src: &str, at: u32, message: String) -> Error {
    let before = &src[..at as usize];
    let line = before.matches('\n').count() + 1;
    let column = before.len() - before.rfind('\n').map_or(0, |n| n + 1) + 1;
    Error {
        line,
        column,
        message,
    }
}

fn setter(field: &str) -> String {
    let mut c = field.chars();
    let first = c.next().map(|f| f.to_uppercase().collect::<String>());
    format!("set{}{}", first.unwrap_or_default(), c.as_str())
}

fn string(e: Option<&Argument>) -> Option<String> {
    match e? {
        Argument::StringLiteral(s) => Some(s.value.as_str()?.to_string()),
        _ => None,
    }
}

impl<'s> Desugar<'s> {
    fn error(&mut self, at: u32, message: impl Into<String>) {
        let e = error_at(self.src, at, message.into());
        self.errors.push(e);
    }

    fn text(&self, span: Span) -> &'s str {
        &self.src[span.start as usize..span.end as usize]
    }

    fn symbol(&self, ident: &IdentifierReference) -> Option<SymbolId> {
        let r = ident.reference_id.get()?;
        self.scoping.get_reference(r).symbol_id()
    }

    fn is_registry(&self, e: &Expression) -> bool {
        matches!(e, Expression::Identifier(i) if self.registry.is_some() && self.symbol(i) == self.registry)
    }

    /// Rewrites `luna`'s import (dropping `module`, adding today's functions as `$` names) and
    /// finds `const m = module("name")`; returns that declaration's span.
    fn find_registry(&mut self, program: &Program) -> Option<Span> {
        let mut module_fn = None;
        for s in &program.body {
            let Statement::ImportDeclaration(d) = s else {
                continue;
            };
            if d.source.value.as_str() != Some("luna") || d.import_kind.is_type() {
                continue;
            }
            let mut kept = Vec::new();
            for spec in d.specifiers.iter().flatten() {
                if let ImportDeclarationSpecifier::ImportSpecifier(spec) = spec
                    && spec.imported.name().as_str() == "module"
                {
                    module_fn = spec.local.symbol_id.get();
                } else {
                    kept.push(self.text(spec.span()).to_string());
                }
            }
            if module_fn.is_some() {
                let added = "component as $component, channel as $channel, system as $system, \
                             singleton as $singleton, capability as $capability";
                kept.push(added.to_string());
                self.edits.push(Edit {
                    span: d.span,
                    parts: vec![Part::Text(format!(
                        "import {{ {} }} from \"luna\";",
                        kept.join(", ")
                    ))],
                });
            }
        }
        let module_fn = module_fn?;
        for s in &program.body {
            let Statement::VariableDeclaration(d) = s else {
                continue;
            };
            for v in &d.declarations {
                if let Some(Expression::CallExpression(call)) = &v.init
                    && let Expression::Identifier(callee) = &call.callee
                    && self.symbol(callee) == Some(module_fn)
                    && let BindingPattern::BindingIdentifier(id) = &v.id
                {
                    let Some(name) = string(call.arguments.first()) else {
                        self.error(
                            call.span.start,
                            "module() takes the module's name as a string",
                        );
                        return None;
                    };
                    self.module = name;
                    self.registry = id.symbol_id.get();
                    return Some(d.span);
                }
            }
        }
        None
    }

    /// The full name of a component or channel: `name` if it has an owner, else this module's.
    fn full(&self, name: &str) -> String {
        if name.contains("::") {
            name.to_string()
        } else {
            format!("{}::{}", self.module, name)
        }
    }

    fn statements(&mut self, program: &Program) {
        for s in &program.body {
            let decl = match s {
                Statement::VariableDeclaration(d) => d,
                Statement::ExportDeclaration(e) => match &e.declaration {
                    Declaration::VariableDeclaration(d) => d,
                    _ => continue,
                },
                Statement::ExpressionStatement(e) => {
                    self.registration(&e.expression, e.span);
                    continue;
                }
                _ => continue,
            };
            for v in &decl.declarations {
                if let Some(Expression::CallExpression(call)) = &v.init {
                    self.handle(&**call, &v.id);
                }
            }
        }
    }

    /// `const X = m.component("Name", fields, opts)` or `m.channel(…)`.
    fn handle(&mut self, call: &CallExpression, id: &BindingPattern) {
        let Expression::StaticMemberExpression(callee) = &call.callee else {
            return;
        };
        if !self.is_registry(&callee.object) {
            return;
        }
        let what = callee.property.name.as_str();
        if what != "component" && what != "channel" {
            self.error(
                callee.span.start,
                format!("`{what}` registers nothing a handle names"),
            );
            return;
        }
        let (Some(name), Some(Argument::ObjectExpression(fields))) =
            (string(call.arguments.first()), call.arguments.get(1))
        else {
            self.error(
                call.span.start,
                format!("{what}() takes a literal name and fields"),
            );
            return;
        };
        let full = self.full(&name);
        let mut layout = HashMap::new();
        for p in &fields.properties {
            let ObjectPropertyKind::ObjectProperty(p) = p else {
                self.error(p.span().start, "fields are literal `name: type` pairs");
                continue;
            };
            let PropertyKey::StaticIdentifier(key) = &p.key else {
                self.error(p.span.start, "fields are literal `name: type` pairs");
                continue;
            };
            let key = key.name.as_str();
            let count = match &p.value {
                Expression::CallExpression(c) => match c.arguments.get(1) {
                    Some(Argument::NumericLiteral(n)) => Some(n.value as u32),
                    _ => None,
                },
                _ => None,
            };
            layout.insert(key.to_string(), count);
        }
        let default = match call.arguments.get(2) {
            Some(Argument::ObjectExpression(o)) => o.properties.iter().find_map(|p| match p {
                ObjectPropertyKind::ObjectProperty(p)
                    if matches!(&p.key, PropertyKey::StaticIdentifier(k) if k.name == "default") =>
                {
                    Some(p.value.span())
                }
                _ => None,
            }),
            _ => None,
        };
        let f = if what == "component" {
            "$component"
        } else {
            "$channel"
        };
        // `m.component("Name"` becomes `$component("<module>::Name"`.
        let name_span = call.arguments[0].span();
        self.edits.push(Edit {
            span: Span::new(callee.span.start, name_span.end),
            parts: vec![Part::Text(format!("{f}({full:?}"))],
        });
        if let BindingPattern::BindingIdentifier(b) = id
            && let Some(sym) = b.symbol_id.get()
        {
            self.handles.insert(
                sym,
                Handle {
                    full,
                    fields: layout,
                    default,
                },
            );
        }
    }

    /// A top-level `m.system(…)…each(…)` chain or `m.capability(…)`.
    fn registration(&mut self, e: &Expression, stmt: Span) {
        let Expression::CallExpression(call) = e else {
            return;
        };
        // The chain from its root: (method, call).
        let mut chain: Vec<(&str, &CallExpression)> = Vec::new();
        let mut at = call;
        loop {
            let Expression::StaticMemberExpression(m) = &at.callee else {
                return;
            };
            chain.push((m.property.name.as_str(), at));
            if self.is_registry(&m.object) {
                break;
            }
            let Expression::CallExpression(inner) = &m.object else {
                return;
            };
            at = inner;
        }
        chain.reverse();
        match chain[0].0 {
            "system" => self.system(&chain, call.span),
            "capability" if chain.len() == 1 => self.capability(chain[0].1, stmt),
            other => self.error(call.span.start, format!("the registry has no `{other}`")),
        }
    }

    /// The JSDoc comment right before `at`, as one line of text.
    fn jsdoc(&self, at: u32) -> Option<String> {
        let before = self.src[..at as usize].trim_end();
        let body = before.strip_suffix("*/")?;
        let start = body.rfind("/**")?;
        let text = body[start + 3..]
            .lines()
            .map(|l| l.trim().trim_start_matches('*').trim())
            .filter(|l| !l.is_empty())
            .collect::<Vec<_>>()
            .join(" ");
        Some(text)
    }

    /// `m.capability("name", desc, handler)`: the id is the module's area (the part after its
    /// last `.`) and the name; the summary is the JSDoc comment above it.
    fn capability(&mut self, call: &CallExpression, stmt: Span) {
        let (Some(name), Some(desc), Some(handler)) = (
            string(call.arguments.first()),
            call.arguments.get(1),
            call.arguments.get(2),
        ) else {
            self.error(
                call.span.start,
                "capability() takes a name, a descriptor and a handler",
            );
            return;
        };
        let area = self.module.rsplit('.').next().unwrap_or_default();
        let Some(summary) = self.jsdoc(stmt.start) else {
            self.error(
                call.span.start,
                "a capability's summary is the JSDoc comment above it",
            );
            return;
        };
        self.edits.push(Edit {
            span: call.span,
            parts: vec![
                Part::Text(format!(
                    "$capability({{ id: {:?}, summary: {summary:?}, ...",
                    format!("{area}.{name}")
                )),
                Part::Src(desc.span()),
                Part::Text(" }, ".into()),
                Part::Src(handler.span()),
                Part::Text(")".into()),
            ],
        });
    }

    fn handle_arg(&mut self, a: &Argument) -> Option<(SymbolId, String)> {
        let Argument::Identifier(id) = a else {
            self.error(a.span().start, "a term is a handle's name");
            return None;
        };
        let sym = self.symbol(id);
        Some((sym?, id.name.as_str().to_string()))
    }

    fn strings(&mut self, call: &CallExpression) -> Vec<String> {
        let mut out = Vec::new();
        for a in &call.arguments {
            match string(Some(a)) {
                Some(s) => out.push(s),
                None => self.error(a.span().start, "labels are string literals"),
            }
        }
        out
    }

    /// The singleton entity `$single…` of `owner`, declared once at the top.
    fn singleton_of(&mut self, owner: &str) -> String {
        if let Some(v) = self.singletons.get(owner) {
            return v.clone();
        }
        let v = format!("$single{}", self.singletons.len());
        self.prelude
            .push(format!("const {v} = $singleton({owner:?});"));
        self.singletons.insert(owner.to_string(), v.clone());
        v
    }

    fn system(&mut self, chain: &[(&str, &CallExpression)], whole: Span) {
        let root = chain[0].1;
        let Some(local) = string(root.arguments.first()) else {
            self.error(
                root.span.start,
                "system() takes the system's name as a string",
            );
            return;
        };
        let name = format!("{}.{local}", self.module);
        let mut props: Vec<String> = vec![format!("name: {name:?}")];
        let mut terms: Vec<(TermKind, SymbolId, String)> = Vec::new();
        let mut lists: HashMap<&str, Vec<String>> = HashMap::new();
        let mut terminal = None;
        for (i, (method, call)) in chain.iter().enumerate().skip(1) {
            let last = i == chain.len() - 1;
            match *method {
                "stage" => {
                    let s = self.strings(call);
                    props.push(format!(
                        "stage: {:?}",
                        s.first().cloned().unwrap_or_default()
                    ));
                }
                "fixed" => props.push("stage: \"fixed\"".into()),
                "parallel" => props.push("parallel: true".into()),
                "after" | "before" | "labels" => {
                    let s = self.strings(call);
                    let s: Vec<String> = s.iter().map(|x| format!("{x:?}")).collect();
                    props.push(format!("{method}: [{}]", s.join(", ")));
                }
                "read" | "write" | "writeMarked" | "single" => {
                    let kind = match *method {
                        "read" => TermKind::Read,
                        "write" => TermKind::Write,
                        "writeMarked" => TermKind::Marked,
                        _ => TermKind::Single,
                    };
                    let [a] = &call.arguments[..] else {
                        self.error(call.span.start, format!("{method}() takes one handle"));
                        continue;
                    };
                    if let Some((sym, text)) = self.handle_arg(a) {
                        if terms.iter().any(|t| t.1 == sym) {
                            self.error(a.span().start, format!("`{text}` is a term already"));
                        }
                        terms.push((kind, sym, text));
                    }
                }
                "with" | "without" | "changed" | "reads" | "writes" | "sends" => {
                    for a in &call.arguments {
                        if let Some((_, text)) = self.handle_arg(a) {
                            lists.entry(method).or_default().push(text);
                        }
                    }
                }
                "each" | "chunks" if last => terminal = Some((*method, *call)),
                other => self.error(
                    call.span.start,
                    if last || other == "each" || other == "chunks" {
                        format!("`{other}` must end the system's chain")
                    } else {
                        format!("a system has no `{other}`")
                    },
                ),
            }
        }
        let Some((how, call)) = terminal else {
            self.error(whole.start, "a system ends with .each(…) or .chunks(…)");
            return;
        };
        let mut query = Vec::new();
        for (key, kind) in [
            ("read", TermKind::Read),
            ("write", TermKind::Write),
            ("writeMarked", TermKind::Marked),
        ] {
            let of: Vec<&str> = terms
                .iter()
                .filter(|t| t.0 == kind)
                .map(|t| t.2.as_str())
                .collect();
            if !of.is_empty() {
                query.push(format!("{key}: [{}]", of.join(", ")));
            }
        }
        for key in ["with", "without", "changed"] {
            if let Some(l) = lists.get(key) {
                query.push(format!("{key}: [{}]", l.join(", ")));
            }
        }
        if !query.is_empty() {
            props.push(format!("query: {{ {} }}", query.join(", ")));
        }
        let Some(f) = call.arguments.first() else {
            self.error(call.span.start, format!("{how}() takes a function"));
            return;
        };
        let mut parts = Vec::new();
        if how == "chunks" {
            for key in ["reads", "writes", "sends"] {
                if let Some(l) = lists.get(key) {
                    props.push(format!("{key}: [{}]", l.join(", ")));
                }
            }
            parts.push(Part::Text(format!(
                "$system({{ {}, run: ",
                props.join(", ")
            )));
            parts.push(Part::Src(f.span()));
            parts.push(Part::Text(" })".into()));
            self.edits.push(Edit { span: whole, parts });
            return;
        }
        let (params, body, flags) = match f {
            Argument::ArrowFunctionExpression(a) => (&a.params, a.body.span(), a.r#async),
            Argument::FunctionExpression(fun) if fun.body.is_some() => (
                &fun.params,
                fun.body.as_ref().unwrap().span,
                fun.r#async || fun.generator,
            ),
            _ => {
                self.error(f.span().start, "each() takes a function written in place");
                return;
            }
        };
        if flags {
            self.error(
                f.span().start,
                "an each callback runs within the chunk: no async or generator",
            );
            return;
        }
        let expression = !self.text(body).starts_with('{');
        // Parameters: one per term, then optionally `it`.
        let mut rows: HashMap<SymbolId, (TermKind, SymbolId)> = HashMap::new();
        let mut views = Vec::new();
        let mut singles = Vec::new();
        let mut it = None;
        let mut reads: BTreeSet<String> =
            lists.get("reads").into_iter().flatten().cloned().collect();
        if params.rest.is_some() || params.items.len() > terms.len() + 1 {
            self.error(
                params.span.start,
                format!(
                    "each() gets one parameter per term ({}) and then the row's `it`",
                    terms.len()
                ),
            );
            return;
        }
        for (k, p) in params.items.iter().enumerate() {
            let BindingPattern::BindingIdentifier(b) = &p.pattern else {
                self.error(p.span.start, "a row parameter is a plain name");
                return;
            };
            let Some(sym) = b.symbol_id.get() else {
                return;
            };
            let pname = b.name.as_str();
            if k == terms.len() {
                it = Some(sym);
                continue;
            }
            let (kind, h, htext) = &terms[k];
            match kind {
                TermKind::Single => {
                    let Some(handle) = self.handles.get(h) else {
                        self.error(p.span.start, "single() of a handle registered in this file");
                        return;
                    };
                    let mut zero: Vec<String> = handle
                        .fields
                        .iter()
                        .map(|(f, n)| match n {
                            Some(n) => format!("{f}: new Array({n}).fill(0)"),
                            None => format!("{f}: 0"),
                        })
                        .collect();
                    zero.sort();
                    if let Some(d) = handle.default {
                        zero.push(format!("...{}", self.text(d)));
                    }
                    let owner = handle
                        .full
                        .split("::")
                        .next()
                        .unwrap_or_default()
                        .to_string();
                    let owner = if owner == self.module {
                        self.module.clone()
                    } else {
                        owner
                    };
                    let e = self.singleton_of(&owner);
                    let dflt = format!("$default{}", self.prelude.len());
                    self.prelude.push(format!(
                        "const {dflt} = Object.freeze({{ {} }});",
                        zero.join(", ")
                    ));
                    singles.push(format!(
                        "const {pname} = $chunk.get({e}, {htext}) ?? {dflt};"
                    ));
                    reads.insert(htext.clone());
                }
                _ => {
                    let f = if *kind == TermKind::Read {
                        "read"
                    } else {
                        "write"
                    };
                    views.push(format!("{pname} = $chunk.{f}({htext})"));
                    rows.insert(sym, (*kind, *h));
                }
            }
        }
        let mut rv = Rows {
            d: self,
            rows: &rows,
            it,
            depth: 0,
            label: false,
            sends: lists.get("sends").into_iter().flatten().cloned().collect(),
            reads,
        };
        // The callback itself is depth 1: a `return` there ends the row.
        match f {
            Argument::ArrowFunctionExpression(a) => rv.visit_arrow_function_expression(a),
            Argument::FunctionExpression(fun) => rv.visit_function(fun, ScopeFlags::Function),
            _ => unreachable!(),
        }
        let (label, sends, reads) = (rv.label, rv.sends, rv.reads);
        for (key, l) in [("reads", reads), ("sends", sends)] {
            if !l.is_empty() {
                props.push(format!(
                    "{key}: [{}]",
                    l.into_iter().collect::<Vec<_>>().join(", ")
                ));
            }
        }
        if let Some(l) = lists.get("writes") {
            props.push(format!("writes: [{}]", l.join(", ")));
        }
        let mut head = format!("$system({{ {}, run($chunk) {{\n", props.join(", "));
        if !views.is_empty() {
            head += &format!("const {};\n", views.join(", "));
        }
        for s in &singles {
            head += s;
            head += "\n";
        }
        head += if label { "$row: " } else { "" };
        head += "for (let $i = 0; $i < $chunk.len; $i++) {\n";
        parts.push(Part::Text(head));
        let inner = if expression {
            body
        } else {
            Span::new(body.start + 1, body.end - 1)
        };
        parts.push(Part::Src(inner));
        parts.push(Part::Text(
            if expression { ";\n} } })" } else { "\n} } })" }.into(),
        ));
        self.edits.push(Edit { span: whole, parts });
    }

    fn emit(&self, start: u32, end: u32) -> String {
        let mut out = String::new();
        let mut at = start;
        for e in &self.edits {
            if e.span.start < at || e.span.end > end {
                continue;
            }
            out.push_str(&self.src[at as usize..e.span.start as usize]);
            for p in &e.parts {
                match p {
                    Part::Text(t) => out.push_str(t),
                    Part::Src(s) => out.push_str(&self.emit(s.start, s.end)),
                }
            }
            at = e.span.end;
        }
        out.push_str(&self.src[at as usize..end as usize]);
        out
    }
}

/// `m.singleton` anywhere: this module's singleton entity.
struct SelfUses<'d, 's> {
    d: &'d mut Desugar<'s>,
}

impl<'a> Visit<'a> for SelfUses<'_, '_> {
    fn visit_static_member_expression(&mut self, it: &StaticMemberExpression<'a>) {
        if self.d.is_registry(&it.object) && it.property.name == "singleton" {
            self.d.used_self = true;
            self.d.edits.push(Edit {
                span: it.span,
                parts: vec![Part::Text("$self".into())],
            });
            return;
        }
        walk::walk_static_member_expression(self, it);
    }
}

/// The body of an `each`: rows' fields become view accessor calls on row `$i`, `it` the chunk.
struct Rows<'r, 'd, 's> {
    d: &'d mut Desugar<'s>,
    rows: &'r HashMap<SymbolId, (TermKind, SymbolId)>,
    it: Option<SymbolId>,
    /// Function depth: the callback is 1, and a `return` there ends the row.
    depth: u32,
    label: bool,
    sends: BTreeSet<String>,
    reads: BTreeSet<String>,
}

/// A field of a row: the row's term, handle, field name and the index expression of an array.
struct Target<'b, 'a> {
    row: (TermKind, SymbolId),
    view: &'b str,
    field: &'b str,
    index: Option<&'b Expression<'a>>,
    at: u32,
}

impl<'a> Rows<'_, '_, '_> {
    fn row<'b>(&self, e: &'b Expression<'_>) -> Option<((TermKind, SymbolId), &'b str)> {
        let Expression::Identifier(i) = e else {
            return None;
        };
        let sym = self.d.symbol(i)?;
        self.rows.get(&sym).map(|r| (*r, i.name.as_str()))
    }

    fn is_it(&self, e: &Expression) -> bool {
        matches!(e, Expression::Identifier(i) if self.it.is_some() && self.d.symbol(i) == self.it)
    }

    fn static_target<'b>(&self, m: &'b StaticMemberExpression<'a>) -> Option<Target<'b, 'a>> {
        let (row, view) = self.row(&m.object)?;
        Some(Target {
            row,
            view,
            field: m.property.name.as_str(),
            index: None,
            at: m.span.start,
        })
    }

    fn computed_target<'b>(&self, m: &'b ComputedMemberExpression<'a>) -> Option<Target<'b, 'a>> {
        let Expression::StaticMemberExpression(inner) = &m.object else {
            return None;
        };
        let mut t = self.static_target(inner)?;
        t.index = Some(&m.expression);
        Some(t)
    }

    fn assign_target<'b>(&self, t: &'b SimpleAssignmentTarget<'a>) -> Option<Target<'b, 'a>> {
        match t {
            SimpleAssignmentTarget::StaticMemberExpression(m) => self.static_target(m),
            SimpleAssignmentTarget::ComputedMemberExpression(m) => self.computed_target(m),
            _ => None,
        }
    }

    /// Checks the field against the handle's layout, where it is in this file.
    fn check(&mut self, t: &Target) -> bool {
        let fields = self
            .d
            .handles
            .get(&t.row.1)
            .map(|h| (h.full.clone(), &h.fields));
        if let Some((name, fields)) = fields {
            match fields.get(t.field) {
                None => {
                    self.d
                        .error(t.at, format!("`{name}` has no field `{}`", t.field));
                    return false;
                }
                Some(Some(_)) if t.index.is_none() => {
                    self.d
                        .error(t.at, format!("`{}` is an array: index it", t.field));
                    return false;
                }
                Some(None) if t.index.is_some() => {
                    self.d.error(t.at, format!("`{}` is not an array", t.field));
                    return false;
                }
                _ => {}
            }
        }
        true
    }

    /// `view.field($i[, k])`.
    fn read_parts(&self, t: &Target) -> Vec<Part> {
        match t.index {
            None => vec![Part::Text(format!("{}.{}($i)", t.view, t.field))],
            Some(k) => vec![
                Part::Text(format!("{}.{}($i, ", t.view, t.field)),
                Part::Src(k.span()),
                Part::Text(")".into()),
            ],
        }
    }

    /// A statement that sets a field: `p.x = v`, `p.x += v`, `p.x++`.
    fn write(&mut self, t: &Target, op: Option<&str>, value: Option<&Expression<'a>>, span: Span) {
        if t.row.0 == TermKind::Read {
            let msg = format!(
                "`{}` is a read term: write it with .write() or .writeMarked()",
                t.view
            );
            self.d.error(t.at, msg);
            return;
        }
        if !self.check(t) {
            return;
        }
        if op.is_some()
            && let Some(k) = t.index
            && !matches!(k, Expression::Identifier(_) | Expression::NumericLiteral(_))
        {
            self.d.error(
                k.span().start,
                "a compound assignment indexes with a name or a number",
            );
            return;
        }
        let mut parts = vec![Part::Text(format!("{}.{}($i, ", t.view, setter(t.field)))];
        if let Some(k) = t.index {
            parts.push(Part::Src(k.span()));
            parts.push(Part::Text(", ".into()));
        }
        match (op, value) {
            (None, Some(v)) => parts.push(Part::Src(v.span())),
            (Some(op), v) => {
                parts.extend(self.read_parts(t));
                parts.push(Part::Text(format!(" {op} (")));
                match v {
                    Some(v) => parts.push(Part::Src(v.span())),
                    None => parts.push(Part::Text("1".into())),
                }
                parts.push(Part::Text(")".into()));
            }
            (None, None) => unreachable!(),
        }
        parts.push(Part::Text(")".into()));
        self.d.edits.push(Edit { span, parts });
        if let Some(v) = value {
            self.visit_expression(v);
        }
        if let Some(k) = t.index {
            self.visit_expression(k);
        }
    }
}

impl<'a> Visit<'a> for Rows<'_, '_, '_> {
    fn visit_expression_statement(&mut self, it: &ExpressionStatement<'a>) {
        match &it.expression {
            Expression::AssignmentExpression(a) => {
                if let Some(t) = a
                    .left
                    .as_simple_assignment_target()
                    .and_then(|s| self.assign_target(s))
                {
                    let op = match a.operator {
                        AssignmentOperator::Assign => None,
                        o if o.is_arithmetic() || o.is_bitwise() => {
                            Some(o.as_str().trim_end_matches('='))
                        }
                        _ => {
                            self.d.error(
                                a.span.start,
                                "a field takes `=` or an arithmetic assignment",
                            );
                            return;
                        }
                    };
                    self.write(&t, op, Some(&a.right), a.span);
                    return;
                }
            }
            Expression::UpdateExpression(u) => {
                if let Some(t) = self.assign_target(&u.argument) {
                    let op = if u.operator == UpdateOperator::Increment {
                        "+"
                    } else {
                        "-"
                    };
                    self.write(&t, Some(op), None, u.span);
                    return;
                }
            }
            _ => {}
        }
        walk::walk_expression_statement(self, it);
    }

    fn visit_assignment_expression(&mut self, it: &AssignmentExpression<'a>) {
        if it
            .left
            .as_simple_assignment_target()
            .and_then(|s| self.assign_target(s))
            .is_some()
        {
            self.d
                .error(it.span.start, "set a row's field as a statement of its own");
            return;
        }
        walk::walk_assignment_expression(self, it);
    }

    fn visit_update_expression(&mut self, it: &UpdateExpression<'a>) {
        if self.assign_target(&it.argument).is_some() {
            self.d
                .error(it.span.start, "set a row's field as a statement of its own");
            return;
        }
        walk::walk_update_expression(self, it);
    }

    fn visit_computed_member_expression(&mut self, it: &ComputedMemberExpression<'a>) {
        if let Some(t) = self.computed_target(it) {
            if self.check(&t) {
                let parts = self.read_parts(&t);
                self.d.edits.push(Edit {
                    span: it.span,
                    parts,
                });
            }
            self.visit_expression(&it.expression);
            return;
        }
        walk::walk_computed_member_expression(self, it);
    }

    fn visit_static_member_expression(&mut self, it: &StaticMemberExpression<'a>) {
        if let Some(t) = self.static_target(it) {
            if self.check(&t) {
                let parts = self.read_parts(&t);
                self.d.edits.push(Edit {
                    span: it.span,
                    parts,
                });
            }
            return;
        }
        if self.is_it(&it.object) {
            let text = match it.property.name.as_str() {
                "entity" => "$chunk.entity($i)".to_string(),
                p @ ("dt" | "step" | "get" | "send" | "commands" | "blob" | "events") => {
                    format!("$chunk.{p}")
                }
                p => {
                    self.d
                        .error(it.span.start, format!("a row's `it` has no `{p}`"));
                    return;
                }
            };
            self.d.edits.push(Edit {
                span: it.span,
                parts: vec![Part::Text(text)],
            });
            return;
        }
        walk::walk_static_member_expression(self, it);
    }

    fn visit_call_expression(&mut self, it: &CallExpression<'a>) {
        // What the body sends and reads joins the system's declaration.
        if let Expression::StaticMemberExpression(m) = &it.callee
            && self.is_it(&m.object)
        {
            let arg = match m.property.name.as_str() {
                "send" => it.arguments.first().map(|a| (a, true)),
                "get" => it.arguments.get(1).map(|a| (a, false)),
                _ => None,
            };
            if let Some((Argument::Identifier(h), send)) = arg {
                let set = if send {
                    &mut self.sends
                } else {
                    &mut self.reads
                };
                set.insert(h.name.as_str().to_string());
            }
        }
        walk::walk_call_expression(self, it);
    }

    fn visit_identifier_reference(&mut self, it: &IdentifierReference<'a>) {
        let sym = self.d.symbol(it);
        if sym.is_some() && (self.rows.contains_key(&sym.unwrap()) || sym == self.it) {
            let msg = format!(
                "`{}` is a row, not a value: read or set its fields",
                it.name
            );
            self.d.error(it.span.start, msg);
        }
    }

    fn visit_return_statement(&mut self, it: &ReturnStatement<'a>) {
        if self.depth == 1 {
            if let Some(a) = &it.argument {
                self.d
                    .error(a.span().start, "an each callback returns nothing");
                return;
            }
            self.label = true;
            self.d.edits.push(Edit {
                span: it.span,
                parts: vec![Part::Text("continue $row;".into())],
            });
            return;
        }
        walk::walk_return_statement(self, it);
    }

    fn visit_function(&mut self, it: &Function<'a>, flags: ScopeFlags) {
        self.depth += 1;
        walk::walk_function(self, it, flags);
        self.depth -= 1;
    }

    fn visit_arrow_function_expression(&mut self, it: &ArrowFunctionExpression<'a>) {
        self.depth += 1;
        walk::walk_arrow_function_expression(self, it);
        self.depth -= 1;
    }
}
