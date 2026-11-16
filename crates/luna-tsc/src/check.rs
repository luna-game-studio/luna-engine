//! The checker and typer: each keyed function of a module, typed from luna's declarations and
//! proofs into the typed IR, or the reason it runs interpreted.
//!
//! Callbacks (a system's `run`, a capability's handler, an entry of a provided table) are typed
//! from their registration: the query's terms, the capability's `args`, the table's
//! description. A helper is typed from its compiled callers' arguments: one instance when they
//! agree, `polymorphic` when they do not. Helpers' results and parameters depend on each other,
//! so every function is typed again until nothing changes.

use std::collections::{BTreeMap, HashMap, HashSet};

use oxc_allocator::Allocator;
use oxc_ast::AstKind;
use oxc_ast::ast::*;
use oxc_parser::Parser;
use oxc_semantic::{NodeId, ScopeId, Semantic, SemanticBuilder, SymbolId};
use oxc_span::{GetSpan, SourceType, Span};
use oxc_syntax::module_record::{ExportExportName, ExportLocalName};
use oxc_syntax::operator::{
    AssignmentOperator, BinaryOperator, LogicalOperator, UnaryOperator, UpdateOperator,
};
use serde_json::{Value, json};

use crate::decl::{Kind as FieldKind, Layout, Table};
use crate::ir::{
    Arith, Base, Bits, Capture, Cmd, Cmp, E, Expr, Function, Kind, N, Param, Part, S, Shape,
    Thrown, Ty, always_exits,
};
use crate::{Contract, Reason};

mod events;
mod heap;
mod tries;

/// 2^53: integers below it are exact doubles.
const P53: f64 = 9007199254740992.0;

/// Why a function runs interpreted.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Why {
    pub(crate) reason: Reason,
    pub(crate) detail: String,
}

/// How deep a function's statements and expressions may nest for it to be typed: a deeper
/// one runs interpreted. The typer, the emitter and the typed tier's lowerings follow a
/// function's nesting on the stack of the thread that loads the module.
pub const NESTING: usize = 256;

fn why<T>(reason: Reason, detail: impl Into<String>) -> R<T> {
    Err(Why {
        reason,
        detail: detail.into(),
    })
}

fn construct<T>(detail: impl Into<String>) -> R<T> {
    why(Reason::Construct, detail)
}

type R<T> = Result<T, Why>;

/// A function or arrow function node.
#[derive(Clone, Copy)]
pub(crate) enum Node<'a> {
    Fn(&'a oxc_ast::ast::Function<'a>),
    Arrow(&'a ArrowFunctionExpression<'a>),
}

impl<'a> Node<'a> {
    fn params(self) -> &'a FormalParameters<'a> {
        match self {
            Node::Fn(f) => &f.params,
            Node::Arrow(a) => &a.params,
        }
    }

    fn scope(self) -> Option<ScopeId> {
        match self {
            Node::Fn(f) => f.scope_id.get(),
            Node::Arrow(a) => a.scope_id.get(),
        }
    }
}

/// How a callback is registered.
#[derive(Clone)]
pub(crate) enum Reg<'a> {
    System {
        desc: &'a ObjectExpression<'a>,
        call: Span,
    },
    Capability {
        desc: &'a ObjectExpression<'a>,
        call: Span,
    },
    Api {
        table: String,
        entry: String,
        call: Span,
        /// Why luna does not read the table's declaration.
        refused: Option<String>,
    },
}

impl Reg<'_> {
    fn call(&self) -> Span {
        match self {
            Reg::System { call, .. } | Reg::Capability { call, .. } | Reg::Api { call, .. } => {
                *call
            }
        }
    }
}

/// A parsed file of the module.
pub(crate) struct File<'a> {
    pub(crate) path: String,
    pub(crate) text: &'a str,
    semantic: Semantic<'a>,
    /// Function nodes by their start.
    nodes: HashMap<u32, Node<'a>>,
    /// Registered callbacks by their start.
    regs: HashMap<u32, Reg<'a>>,
    /// Symbols bound to a function, with the function's start.
    bound: HashMap<SymbolId, u32>,
    /// Exported names to local names.
    pub(crate) exports: HashMap<String, String>,
    /// The calls that make enums as tools write them, by the variable each fills; `None` for
    /// a variable two calls fill.
    enums: HashMap<SymbolId, Option<(NodeId, &'a CallExpression<'a>)>>,
    /// The API tables the file declares.
    pub(crate) tables: Vec<crate::decl::Declared>,
}

impl<'a> File<'a> {
    /// The file at `path`, parsed into `allocator`; a file that does not parse is an error
    /// naming it.
    pub(crate) fn parse(
        allocator: &'a Allocator,
        path: &str,
        text: &'a str,
    ) -> Result<File<'a>, String> {
        let ty = if path.ends_with(".ts") {
            SourceType::ts()
        } else {
            SourceType::mjs()
        };
        let parsed = Parser::new(allocator, text, ty.with_module(true)).parse();
        if let Some(e) = parsed.diagnostics.errors().next() {
            return Err(format!("{path}: {}", e.message));
        }
        let record = &parsed.module_record;
        let mut exports = HashMap::new();
        for e in &record.local_export_entries {
            if let (ExportExportName::Name(n), ExportLocalName::Name(l)) =
                (&e.export_name, &e.local_name)
            {
                exports.insert(n.name.to_string(), l.name.to_string());
            }
        }
        let program = allocator.alloc(parsed.program);
        let semantic = SemanticBuilder::new()
            .with_build_nodes(true)
            .build(program)
            .semantic;
        let mut file = File {
            path: path.to_string(),
            text,
            semantic,
            nodes: HashMap::new(),
            regs: HashMap::new(),
            bound: HashMap::new(),
            exports,
            enums: HashMap::new(),
            tables: Vec::new(),
        };
        file.tables = crate::decl::tables(&file.semantic);
        file.collect();
        Ok(file)
    }

    /// Function nodes, registrations and the symbols bound to functions.
    fn collect(&mut self) {
        let start = |e: &Expression<'a>| match e {
            Expression::FunctionExpression(f) => Some(f.span.start),
            Expression::ArrowFunctionExpression(f) => Some(f.span.start),
            _ => None,
        };
        let props = |o: &'a ObjectExpression<'a>| {
            o.properties.iter().filter_map(move |p| match p {
                ObjectPropertyKind::ObjectProperty(p) => {
                    let name = key_name(&p.key)?;
                    Some((name, start(&p.value)?))
                }
                _ => None,
            })
        };
        let mut regs = Vec::new();
        for node in self.semantic.nodes().iter() {
            match node.kind() {
                AstKind::Function(f) => {
                    self.nodes.insert(f.span.start, Node::Fn(f));
                    if let Some(id) = &f.id
                        && f.is_declaration()
                        && let Some(s) = id.symbol_id.get()
                    {
                        self.bound.insert(s, f.span.start);
                    }
                }
                AstKind::ArrowFunctionExpression(a) => {
                    self.nodes.insert(a.span.start, Node::Arrow(a));
                }
                AstKind::VariableDeclarator(d) => {
                    if let (Some(id), Some(s)) = (
                        d.id.get_binding_identifier(),
                        d.init.as_ref().and_then(start),
                    ) && let Some(sym) = id.symbol_id.get()
                    {
                        self.bound.insert(sym, s);
                    }
                }
                AstKind::CallExpression(c) => {
                    let filled = crate::decl::enum_variable(c)
                        .and_then(|(id, _)| id.reference_id.get())
                        .and_then(|r| self.semantic.scoping().get_reference(r).symbol_id());
                    if let Some(sym) = filled {
                        let calls = self.enums.entry(sym);
                        calls
                            .and_modify(|c| *c = None)
                            .or_insert(Some((node.id(), c)));
                    }
                    let arg = |k: usize| c.arguments.get(k).and_then(Argument::as_expression);
                    match &c.callee {
                        Expression::Identifier(id) if id.name == "system" => {
                            if let Some(Expression::ObjectExpression(o)) = arg(0) {
                                for (name, s) in props(o) {
                                    if name == "run" {
                                        regs.push((
                                            s,
                                            Reg::System {
                                                desc: o,
                                                call: c.span,
                                            },
                                        ));
                                    }
                                }
                            }
                        }
                        Expression::Identifier(id) if id.name == "capability" => {
                            if let (Some(Expression::ObjectExpression(o)), Some(s)) =
                                (arg(0), arg(1).and_then(start))
                            {
                                regs.push((
                                    s,
                                    Reg::Capability {
                                        desc: o,
                                        call: c.span,
                                    },
                                ));
                            }
                        }
                        Expression::StaticMemberExpression(m)
                            if m.property.name == "provide"
                                && matches!(&m.object, Expression::Identifier(o) if o.name == "api") =>
                        {
                            let scoping = self.semantic.scoping();
                            let named = |t| crate::decl::table_name(&self.tables, scoping, t);
                            if let (Some((t, refused)), Some(Expression::ObjectExpression(o))) =
                                (arg(0).and_then(named), arg(1))
                            {
                                for (entry, s) in props(o) {
                                    regs.push((
                                        s,
                                        Reg::Api {
                                            table: t.clone(),
                                            entry,
                                            call: c.span,
                                            refused: refused.clone(),
                                        },
                                    ));
                                }
                            }
                        }
                        _ => {}
                    }
                }
                _ => {}
            }
        }
        self.regs.extend(regs);
    }

    pub(crate) fn line_col(&self, offset: u32) -> (usize, usize) {
        let before = &self.text[..(offset as usize).min(self.text.len())];
        let line = before.matches('\n').count() + 1;
        let start = before.rfind('\n').map_or(0, |i| i + 1);
        (line, before[start..].chars().count() + 1)
    }

    pub(crate) fn at(&self, offset: u32) -> String {
        let (l, c) = self.line_col(offset);
        format!("{}:{l}:{c}", self.path)
    }

    /// The text of the line holding `offset`, trimmed.
    fn line_text(&self, offset: u32) -> &'a str {
        let o = (offset as usize).min(self.text.len());
        let start = self.text[..o].rfind('\n').map_or(0, |i| i + 1);
        let end = self.text[o..].find('\n').map_or(self.text.len(), |i| o + i);
        self.text[start..end].trim()
    }

    pub(crate) fn scoping(&self) -> &oxc_semantic::Scoping {
        self.semantic.scoping()
    }

    /// Whether node `id` is a statement of the file itself, exported or not, or the
    /// declarator of one.
    fn top_level(&self, id: NodeId) -> bool {
        let mut up = (self.semantic.nodes().ancestor_kinds(id))
            .skip_while(|k| matches!(k, AstKind::VariableDeclaration(_)));
        match up.next() {
            Some(AstKind::ExportDeclaration(_)) => matches!(up.next(), Some(AstKind::Program(_))),
            Some(AstKind::Program(_)) => true,
            _ => false,
        }
    }

    /// Why no function captures variable `sym` whatever its value is: a capture is read once,
    /// when the function is registered or first entered, so the variable must hold one value
    /// from its declaration on. A `var` is assigned by every declaration of it, and holds
    /// `undefined` until the one that runs; inside a block or a loop that may be never.
    fn unfit(&self, sym: SymbolId) -> Option<&'static str> {
        let scoping = self.scoping();
        if scoping.get_resolved_references(sym).any(|r| r.is_write()) {
            return Some("which is assigned after it is initialised and is no module cell");
        }
        if !scoping.symbol_flags(sym).is_function_scoped_declaration() {
            return None;
        }
        if !scoping.symbol_redeclarations(sym).is_empty() {
            return Some("which is declared with `var` more than once");
        }
        let nodes = self.semantic.nodes();
        let declarator = scoping.symbol_declaration(sym);
        let own = match nodes.ancestor_kinds(declarator).nth(1) {
            Some(AstKind::FunctionBody(_)) => true,
            _ => self.top_level(declarator),
        };
        (!own).then_some("which is declared with `var` inside a block or a loop")
    }

    /// The semantics of the file's program.
    pub(crate) fn semantic(&self) -> &Semantic<'a> {
        &self.semantic
    }
}

/// What a keyed function is.
#[derive(Clone, Copy, Debug, PartialEq)]
enum FunKind {
    Load,
    System,
    Handler,
    Api,
    Helper,
}

/// A keyed function of the module.
pub(crate) struct Fun<'a> {
    pub(crate) key: String,
    pub(crate) file: usize,
    pub(crate) start: u32,
    end: u32,
    node: Node<'a>,
    reg: Option<Reg<'a>>,
    kind: FunKind,
    /// Declared inside another function.
    nested: bool,
}

/// A context's kind.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum CxKind {
    Capability,
    Api { exclusive: bool },
}

/// A helper's parameter type.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum PTy {
    Cx(CxKind),
    Val(Ty),
}

/// A captured binding: its name where the thunk lists it, the symbol it must resolve to there,
/// and how it crosses.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Cap {
    pub(crate) name: String,
    file: usize,
    sym: SymbolId,
    pub(crate) ty: Capture,
    /// Declared in `load`, ending at this offset: a callback registered before it would read it
    /// before it is initialised.
    in_load: Option<u32>,
}

/// A compile-time object: what a binding or expression is when it is no runtime value.
#[derive(Clone, Debug)]
enum Obj {
    Chunk,
    Cx(CxKind),
    /// The view of a query term.
    View(usize),
    Commands,
    Registry,
    /// A wrapper `api.use` made, captured by `cap`.
    Api {
        cap: Cap,
        table: usize,
    },
    /// A component or channel handle; `cap` when its id can be captured.
    Handle {
        layout: Layout,
        channel: bool,
        cap: Option<Cap>,
    },
    /// An API table constant of a contract module.
    Table(usize),
    Fn(usize),
    /// A public function of the module's Rust part, by its index among the module's.
    Rust(usize),
    /// A TypeScript enum as tools write it: its members' values by name.
    Enum(Vec<(String, f64)>),
    /// A name imported from `luna`.
    Luna(String),
    /// A global: `Math`, `Number`, `RangeError`, …
    Global(String),
    /// The events a `chunk.events` read: the binding and the local that hold them, and their
    /// record's shape.
    Events {
        sym: SymbolId,
        rust: String,
        shape: usize,
    },
    /// What a `catch` caught.
    Caught,
}

/// A typed expression or a compile-time object.
enum V {
    Val(Expr),
    Obj(Obj),
}

/// What a binding is inside a function.
#[derive(Clone, Debug)]
enum Bind {
    Val { rust: String, ty: Ty, mutable: bool },
    Obj(Obj),
}

/// A helper's signature as its compiled callers give it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Sig {
    params: Vec<PTy>,
    /// Where the first call that gave it is.
    at: String,
    poly: Option<String>,
}

/// What one round of typing leaves for the next.
#[derive(Clone, Debug, Default, PartialEq)]
struct State {
    sigs: HashMap<usize, Sig>,
    /// The functions that compiled: their result, captures and enums.
    done: HashMap<usize, (Ty, Vec<Cap>, Vec<crate::ir::Enum>)>,
}

/// A function typed, with its captures, or why it runs interpreted.
type Typing = R<(Function, Vec<Cap>)>;

/// What a round collects beside the functions.
#[derive(Default)]
struct Round {
    sites: Vec<(String, u32)>,
    /// Interpreted functions compiled code calls through the trampoline, with the parameters
    /// they are called with; the id is the index.
    scripts: Vec<(usize, Vec<PTy>)>,
    /// Helper calls: caller, callee, the parameters it passes, where.
    calls: Vec<(usize, usize, Vec<PTy>, String)>,
    warnings: Vec<String>,
    /// The assignments to module cells typed as numbers: file and where the name starts.
    cell_writes: HashSet<(usize, u32)>,
}

/// The module being compiled.
pub(crate) struct Ctx<'a> {
    pub(crate) files: Vec<File<'a>>,
    pub(crate) funs: Vec<Fun<'a>>,
    by_start: HashMap<(usize, u32), usize>,
    contracts: &'a [Contract],
    /// Contracts' tables, then those the module's files declare.
    tables: Vec<Table>,
    /// Record shapes: only ever added to, so an index means the same in every round.
    pub(crate) shapes: Vec<Shape>,
    /// Helpers that call themselves through other functions, which run interpreted.
    recursive: HashSet<usize>,
    /// The module's cells: each one's file, binding, name and the key of the `load` that
    /// declares it.
    pub(crate) cells: Vec<(usize, SymbolId, String, Option<String>)>,
    enums: Enums,
    /// The public functions of the module's Rust part, with the contract module of each.
    rust: Vec<(String, crate::rust::RustFn)>,
    /// The parameters the Rust part calls each function the entry file exports with: what
    /// a compiled caller gives a helper.
    pub(crate) seeds: HashMap<usize, Sig>,
}

/// A module's enums as tools write them, by the file and symbol of the variable each fills:
/// its members' values by name, or why its readers run interpreted.
pub(crate) type Enums = HashMap<(usize, SymbolId), R<crate::decl::Members>>;

/// The typed module.
pub(crate) struct Typed {
    pub(crate) functions: Vec<(usize, Function)>,
    /// Trampoline targets: function index and parameters.
    pub(crate) scripts: Vec<(usize, Vec<PTy>)>,
    pub(crate) sites: Vec<(String, u32)>,
    /// Per function, why it runs interpreted.
    pub(crate) why: HashMap<usize, Why>,
    pub(crate) warnings: Vec<String>,
}

impl<'a> Ctx<'a> {
    pub(crate) fn new(
        files: Vec<File<'a>>,
        front: &[crate::front::Function],
        contracts: &'a [Contract],
    ) -> Ctx<'a> {
        let mut funs = Vec::new();
        let mut by_start = HashMap::new();
        for f in front {
            let Some(file) = files.iter().position(|x| x.path == f.file) else {
                continue;
            };
            let Some(&node) = files[file].nodes.get(&f.start) else {
                continue;
            };
            let reg = files[file].regs.get(&f.start).cloned();
            let path = &f.key[f.file.len() + 1..];
            let kind = match reg {
                Some(Reg::System { .. }) => FunKind::System,
                Some(Reg::Capability { .. }) => FunKind::Handler,
                Some(Reg::Api { .. }) => FunKind::Api,
                None if path == "load" => FunKind::Load,
                None => FunKind::Helper,
            };
            by_start.insert((file, f.start), funs.len());
            funs.push(Fun {
                key: f.key.clone(),
                file,
                start: f.start,
                end: f.end,
                node,
                reg,
                kind,
                nested: path.contains('/'),
            });
        }
        let used = contracts.iter().flat_map(|c| c.apis.iter().map(|(_, d)| d));
        let declared = files.iter().flat_map(|f| f.tables.iter());
        let declared = declared.filter_map(|d| d.table.as_ref().ok());
        let tables = used.chain(declared).filter_map(Table::from_json).collect();
        let mut cells = Vec::new();
        for (i, file) in files.iter().enumerate() {
            for c in crate::front::cells(&file.path, file.text, front) {
                let scoping = file.scoping();
                let sym =
                    (scoping.symbol_ids()).find(|s| scoping.symbol_span(*s).start == c.declared);
                cells.extend(sym.map(|sym| (i, sym, c.name, c.function)));
            }
        }
        Ctx {
            cells,
            enums: enums(&files),
            rust: crate::rust::functions(contracts),
            seeds: HashMap::new(),
            files,
            funs,
            by_start,
            contracts,
            tables,
            shapes: Vec::new(),
            recursive: HashSet::new(),
        }
    }

    /// Types function `key` with parameters of `params` (`n` a number or entity, `b` a
    /// boolean), as a compiled caller would.
    pub(crate) fn seed(&mut self, key: &str, params: &[char]) {
        let Some(g) = self.funs.iter().position(|f| f.key == key) else {
            return;
        };
        let params = (params.iter())
            .map(|c| PTy::Val(if *c == 'b' { Ty::Bool } else { Ty::NUM }))
            .collect();
        let at = "the Rust part".to_string();
        self.seeds.insert(
            g,
            Sig {
                params,
                at,
                poly: None,
            },
        );
    }

    /// The layouts of the components the module's files declare at their top level with
    /// `component(…)` literals.
    pub(crate) fn components(&self) -> Vec<Layout> {
        if self.funs.is_empty() {
            return Vec::new();
        }
        let (state, mut round) = (State::default(), Round::default());
        let mut fx = Fx::new(self, &state, &mut round, 0);
        let mut out = Vec::new();
        for (file, f) in self.files.iter().enumerate() {
            for s in &f.semantic.nodes().program().body {
                let d = match s {
                    Statement::VariableDeclaration(d) => &**d,
                    Statement::ExportDeclaration(e) => match &e.declaration {
                        Declaration::VariableDeclaration(d) => &**d,
                        _ => continue,
                    },
                    _ => continue,
                };
                for v in &d.declarations {
                    let Some(Expression::CallExpression(c)) = v.init.as_ref().map(strip) else {
                        continue;
                    };
                    if fx.luna_call(file, &c.callee).as_deref() == Some("component")
                        && let Ok(layout) = fx.literal_layout(file, c)
                    {
                        out.push(layout);
                    }
                }
            }
        }
        out
    }

    /// Types every function, round after round until nothing changes.
    pub(crate) fn check(&mut self) -> Typed {
        let mut numbers = HashSet::new();
        loop {
            let (results, round) = self.settle();
            // A cell holds numbers only: a binding that something assigns another value is no
            // cell, and the module is typed again without it. Assignments typed once stay
            // typed, so a function that stops compiling takes no other cell with it.
            numbers.extend(round.cell_writes.iter().copied());
            let before = self.cells.len();
            let keep: Vec<bool> = (0..before)
                .map(|k| self.numbers_only(k, &numbers))
                .collect();
            let mut keep = keep.into_iter();
            self.cells.retain(|_| keep.next().unwrap_or(true));
            if self.cells.len() < before {
                continue;
            }
            // Recursion in compiled code would use the native stack, which no check bounds: a
            // deep one would abort the process where QuickJS-NG faults the module. Every helper
            // on a cycle of calls runs interpreted, and the module is typed again without them.
            let cyclic = on_cycles(round.calls.iter().map(|&(f, g, ..)| (f, g)));
            if cyclic.is_subset(&self.recursive) {
                return self.typed(results, round);
            }
            self.recursive.extend(cyclic);
        }
    }

    /// Types every function, round after round until nothing changes: each one's result and
    /// the last round.
    fn settle(&mut self) -> (Vec<Typing>, Round) {
        let mut state = State {
            sigs: self.seeds.clone(),
            ..State::default()
        };
        let mut last = None;
        for _ in 0..self.funs.len() + 4 {
            let mut round = Round::default();
            let results: Vec<Typing> = (0..self.funs.len())
                .map(|f| self.function(&state, &mut round, f))
                .collect();
            let mut next = State {
                sigs: state.sigs.clone(),
                done: HashMap::new(),
            };
            // Every call luna typed types its helper: a caller that runs interpreted still
            // passes the arguments luna gave types.
            for (_, g, params, at) in &round.calls {
                merge(&mut next.sigs, *g, params, at);
            }
            for (f, r) in results.iter().enumerate() {
                if let Ok((func, caps)) = r {
                    let done = (func.result.clone(), caps.clone(), func.enums.clone());
                    next.done.insert(f, done);
                }
            }
            let settled = next == state;
            state = next;
            last = Some((results, round));
            if settled {
                break;
            }
        }
        last.expect("one round")
    }

    fn typed(&self, results: Vec<Typing>, round: Round) -> Typed {
        let mut functions = Vec::new();
        let mut why = HashMap::new();
        for (f, r) in results.into_iter().enumerate() {
            match r {
                Ok((func, _)) => functions.push((f, func)),
                Err(w) => {
                    why.insert(f, w);
                }
            }
        }
        Typed {
            functions,
            scripts: round.scripts,
            sites: round.sites,
            why,
            warnings: round.warnings,
        }
    }

    /// Types function `f`.
    fn function(&mut self, state: &State, round: &mut Round, f: usize) -> Typing {
        let fun = &self.funs[f];
        if fun.kind == FunKind::Load {
            return construct("registers the module, which runs interpreted");
        }
        if self.recursive.contains(&f) {
            return calls_itself();
        }
        let node = fun.node;
        let generator = matches!(node, Node::Fn(x) if x.generator);
        let asynchronous = match node {
            Node::Fn(x) => x.r#async,
            Node::Arrow(x) => x.r#async,
        };
        if generator {
            return construct("is a generator");
        }
        if asynchronous {
            return construct("is async");
        }
        let mut fx = Fx::new(self, state, round, f);
        let r = fx.run();
        let new_shapes = std::mem::take(&mut fx.new_shapes);
        let caps = fx.caps.clone();
        let out = r.map(|func| (func, caps));
        self.shapes.extend(new_shapes);
        out
    }

    /// Whether every assignment to cell `k` stores a number, as luna types its right-hand
    /// side: in a function that compiled (`typed`), or alone in the function that makes it,
    /// where the module's cells are numbers.
    fn numbers_only(&self, k: usize, typed: &HashSet<(usize, u32)>) -> bool {
        let (file, sym, ..) = self.cells[k];
        let f = &self.files[file];
        let nodes = f.semantic.nodes();
        let state = State::default();
        let mut writes = f.scoping().get_resolved_references(sym);
        writes.all(|r| {
            let at = nodes.get_node(r.node_id()).span().start;
            if !r.is_write() || r.is_type() || typed.contains(&(file, at)) {
                return true;
            }
            let a = match nodes.parent_kind(r.node_id()) {
                // Whatever a number held, an increment of it is a number.
                AstKind::UpdateExpression(_) => return true,
                AstKind::AssignmentExpression(a) if a.left.span().start == at => a,
                _ => return false,
            };
            let around = (self.funs.iter().enumerate())
                .filter(|(_, g)| g.file == file && g.start <= at && at < g.end)
                .max_by_key(|(_, g)| g.start);
            let Some((me, _)) = around else {
                return false;
            };
            let mut round = Round::default();
            let mut fx = Fx::new(self, &state, &mut round, me);
            fx.any_cell = true;
            let value = compound(a.operator).and_then(|op| {
                let value = fx.expr(&a.right)?;
                match op {
                    Some(op) => fx.binary(op, Expr::new(Ty::NUM, E::Cell(k)), value),
                    None => Ok(value),
                }
            });
            value.is_ok_and(|v| matches!(v.ty, Ty::Num(_)))
        })
    }
}

impl<'c, 'a> Fx<'c, 'a> {
    fn new(cx: &'c Ctx<'a>, state: &'c State, round: &'c mut Round, me: usize) -> Fx<'c, 'a> {
        Fx {
            cx,
            state,
            round,
            me,
            file: &cx.files[cx.funs[me].file],
            any_cell: false,
            env: HashMap::new(),
            caps: Vec::new(),
            enums: Vec::new(),
            terms: Vec::new(),
            columns: BTreeMap::new(),
            time: None,
            loops: Vec::new(),
            labels: 0,
            local_types: BTreeMap::new(),
            result: None,
            last_line: 0,
            api_calls: HashMap::new(),
            calls_functions: false,
            narrowed: Vec::new(),
            cx_kind: None,
            new_shapes: Vec::new(),
            handles: Vec::new(),
            depth: 0,
            unset: HashSet::new(),
            vars: Vec::new(),
            temps: 0,
            guards: Vec::new(),
            event_rows: HashMap::new(),
            cells: None,
            tries: Vec::new(),
        }
    }
}

/// The operator `x op= e` applies, `None` for `=`.
fn compound(op: AssignmentOperator) -> R<Option<BinaryOperator>> {
    Ok(match op {
        AssignmentOperator::Assign => None,
        AssignmentOperator::Addition => Some(BinaryOperator::Addition),
        AssignmentOperator::Subtraction => Some(BinaryOperator::Subtraction),
        AssignmentOperator::Multiplication => Some(BinaryOperator::Multiplication),
        AssignmentOperator::Division => Some(BinaryOperator::Division),
        AssignmentOperator::Remainder => Some(BinaryOperator::Remainder),
        AssignmentOperator::Exponential => Some(BinaryOperator::Exponential),
        AssignmentOperator::BitwiseOR => Some(BinaryOperator::BitwiseOR),
        AssignmentOperator::BitwiseAnd => Some(BinaryOperator::BitwiseAnd),
        AssignmentOperator::BitwiseXOR => Some(BinaryOperator::BitwiseXOR),
        AssignmentOperator::ShiftLeft => Some(BinaryOperator::ShiftLeft),
        AssignmentOperator::ShiftRight => Some(BinaryOperator::ShiftRight),
        AssignmentOperator::ShiftRightZeroFill => Some(BinaryOperator::ShiftRightZeroFill),
        _ => return construct("assigns with a logical operator"),
    })
}

/// Merges a call of helper `g` with `params` at `at` into its signature.
fn merge(sigs: &mut HashMap<usize, Sig>, g: usize, params: &[PTy], at: &str) {
    let Some(sig) = sigs.get_mut(&g) else {
        sigs.insert(
            g,
            Sig {
                params: params.to_vec(),
                at: at.to_string(),
                poly: None,
            },
        );
        return;
    };
    if sig.poly.is_some() {
        return;
    }
    let joined: Option<Vec<PTy>> = (sig.params.len() == params.len())
        .then(|| {
            sig.params
                .iter()
                .zip(params)
                .map(|(a, b)| match (a, b) {
                    (PTy::Val(a), PTy::Val(b)) => join(a, b).map(PTy::Val),
                    // An entry's context joins to the one with less: `chunk` below exclusive.
                    (
                        PTy::Cx(CxKind::Api { exclusive: x }),
                        PTy::Cx(CxKind::Api { exclusive: y }),
                    ) => Some(PTy::Cx(CxKind::Api {
                        exclusive: *x && *y,
                    })),
                    (a, b) if a == b => Some(a.clone()),
                    _ => None,
                })
                .collect()
        })
        .flatten();
    match joined {
        Some(j) => sig.params = j,
        None => {
            let say = |p: &[PTy]| p.iter().map(describe).collect::<Vec<_>>().join(", ");
            sig.poly = Some(format!(
                "called with ({}) at {} and ({}) at {at}",
                say(&sig.params),
                sig.at,
                say(params)
            ));
        }
    }
}

/// The types a value of `a` and one of `b` can both be held as: numbers join to `num`.
fn join(a: &Ty, b: &Ty) -> Option<Ty> {
    match (a, b) {
        (Ty::Num(x), Ty::Num(y)) if x == y => Some(a.clone()),
        (Ty::Num(_), Ty::Num(_)) => Some(Ty::NUM),
        (Ty::Opt(x), Ty::Opt(y)) => join(x, y).map(|t| Ty::Opt(Box::new(t))),
        _ if a == b => Some(a.clone()),
        _ => None,
    }
}

fn describe(p: &PTy) -> String {
    match p {
        PTy::Cx(_) => "a context".into(),
        PTy::Val(Ty::Num(_)) => "number".into(),
        PTy::Val(Ty::Bool) => "boolean".into(),
        PTy::Val(Ty::Rec(_)) => "a record".into(),
        PTy::Val(Ty::Opt(_)) => "a value or undefined".into(),
        PTy::Val(Ty::Void) => "undefined".into(),
        PTy::Val(Ty::Obj(_)) => "an object".into(),
        PTy::Val(Ty::Arr(_)) => "an array".into(),
        PTy::Val(Ty::Map(..)) => "a Map".into(),
        PTy::Val(Ty::Var(_)) => "a value of no type yet".into(),
    }
}

/// TypeScript name `name` with `_` as `__` and `$` as `_S`, which keeps distinct names distinct.
fn escape(name: &str) -> String {
    let mut s = String::with_capacity(name.len());
    for c in name.chars() {
        match c {
            '_' => s.push_str("__"),
            '$' => s.push_str("_S"),
            c => s.push(c),
        }
    }
    s
}

/// The Rust name of field or capture `name`: escaped, with a `_` after a Rust keyword.
pub(crate) fn ident(name: &str) -> String {
    const KEYWORDS: &[&str] = &[
        "as", "break", "const", "continue", "crate", "else", "enum", "extern", "false", "fn",
        "for", "if", "impl", "in", "let", "loop", "match", "mod", "move", "mut", "pub", "ref",
        "return", "self", "Self", "static", "struct", "super", "trait", "true", "type", "unsafe",
        "use", "where", "while", "async", "await", "dyn", "abstract", "become", "box", "do",
        "final", "macro", "override", "priv", "typeof", "unsized", "virtual", "yield", "try",
        "gen", "union",
    ];
    let mut s = escape(name);
    if KEYWORDS.contains(&s.as_str()) {
        s.push('_');
    }
    s
}

/// The Rust name of local `name`: `l_` and the escaped name, which no name the emitted code
/// makes up starts with.
fn local(name: &str) -> String {
    format!("l_{}", escape(name))
}

/// The loop a `break` or `continue` names.
struct Loop {
    /// Its JavaScript label.
    label: Option<String>,
    rust: String,
    /// The block a `continue` leaves, when it is not the loop's next iteration.
    cont: Option<String>,
}

/// Types one function.
struct Fx<'c, 'a> {
    cx: &'c Ctx<'a>,
    state: &'c State,
    round: &'c mut Round,
    me: usize,
    file: &'c File<'a>,
    /// Types a module cell as a number wherever it is used, to type what is assigned to one
    /// outside a function that compiles.
    any_cell: bool,
    env: HashMap<SymbolId, Bind>,
    caps: Vec<Cap>,
    /// The enums it and its callees read.
    enums: Vec<crate::ir::Enum>,
    /// A system's query terms: the component's layout name, its shape and how it is accessed.
    terms: Vec<(String, usize, Access)>,
    /// The columns the function takes: term → written.
    columns: BTreeMap<usize, bool>,
    time: Option<u32>,
    loops: Vec<Loop>,
    labels: usize,
    /// Its locals' types by name, for tests.
    local_types: BTreeMap<String, Ty>,
    /// The type its returns give so far.
    result: Option<Ty>,
    last_line: usize,
    /// API entries called, by table and entry.
    api_calls: HashMap<(usize, u32), usize>,
    calls_functions: bool,
    /// Bindings a narrowing replaced, to restore at the end of their block.
    narrowed: Vec<(SymbolId, Bind)>,
    cx_kind: Option<CxKind>,
    /// Shapes made while typing, added to the module's when the function is done.
    new_shapes: Vec<Shape>,
    handles: Vec<(Layout, bool)>,
    /// The types not known when they were made, with what each is of.
    vars: Vec<(crate::ir::Var, String)>,
    temps: usize,
    /// The `if (i < a.length)` tests around the statement being typed.
    guards: Vec<heap::Guard>,
    /// The variables of loops that count a channel's events, with the events' binding.
    event_rows: HashMap<SymbolId, SymbolId>,
    /// The site of taking the module's cells and the cells used, once one is.
    cells: Option<(u32, Vec<usize>)>,
    /// The `try` blocks and `catch` clauses around the statement being typed.
    tries: Vec<tries::Try>,
    /// How many statements and expressions around the one being typed are being typed.
    depth: usize,
    /// Variables declared without a value, as tools declare their temporaries: one holds a
    /// value only inside the `?.` or `??` a tool wrote out with it.
    unset: HashSet<SymbolId>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Access {
    Read,
    Write,
    Marked,
}

impl<'c, 'a> Fx<'c, 'a> {
    fn fun(&self) -> &'c Fun<'a> {
        &self.cx.funs[self.me]
    }

    fn at(&self, span: Span) -> String {
        self.file.at(span.start)
    }

    /// A new fallible site at `offset` in the file.
    fn site(&mut self, offset: u32) -> u32 {
        let fun = self.fun();
        let rel = offset.saturating_sub(fun.start);
        self.round.sites.push((fun.key.clone(), rel));
        (self.round.sites.len() - 1) as u32
    }

    fn shape(&self, n: usize) -> &Shape {
        let all = self.cx.shapes.len();
        if n < all {
            &self.cx.shapes[n]
        } else {
            &self.new_shapes[n - all]
        }
    }

    /// The shape of `layout`, made if new.
    fn layout_shape(&mut self, layout: &Layout) -> usize {
        let all = self.cx.shapes.iter().chain(&self.new_shapes);
        let mut taken = Vec::new();
        for (i, s) in all.enumerate() {
            if let Shape::Layout { layout: l, .. } = s
                && l == layout
            {
                return i;
            }
            taken.push(s.rust().to_string());
        }
        let last = layout.name.rsplit("::").next().unwrap_or(&layout.name);
        let base: String = last
            .chars()
            .map(|c| if c.is_alphanumeric() { c } else { '_' })
            .collect();
        let mut rust = base.clone();
        let mut k = 2;
        while taken.contains(&rust) || rust == "Caps" {
            rust = format!("{base}{k}");
            k += 1;
        }
        self.new_shapes.push(Shape::Layout {
            rust,
            layout: layout.clone(),
        });
        self.cx.shapes.len() + self.new_shapes.len() - 1
    }

    /// The shape of a record of values with `fields`, made if new.
    fn value_shape(&mut self, fields: Vec<(String, Ty)>) -> usize {
        let all = self.cx.shapes.iter().chain(&self.new_shapes);
        let mut n = 0;
        for (i, s) in all.enumerate() {
            if let Shape::Value { fields: f, .. } = s
                && *f == fields
            {
                return i;
            }
            n += 1;
        }
        self.new_shapes.push(Shape::Value {
            rust: format!("Record{n}"),
            fields,
        });
        n
    }

    fn run(&mut self) -> R<Function> {
        let fun = self.fun();
        let node = fun.node;
        let params = node.params();
        if params.rest.is_some() {
            return construct("takes rest parameters");
        }
        let mut sig = Vec::new();
        let mut prologue = Vec::new();
        let kind = match fun.kind {
            FunKind::System => {
                self.system(params)?;
                Kind::System
            }
            FunKind::Handler => {
                self.cx_kind = Some(CxKind::Capability);
                sig = self.handler(params, &mut prologue)?;
                Kind::Handler
            }
            FunKind::Api => {
                sig = self.api_entry(params, &mut prologue)?;
                Kind::ApiEntry
            }
            FunKind::Helper => {
                sig = self.helper(params, &mut prologue)?;
                Kind::Helper
            }
            FunKind::Load => unreachable!("load is interpreted"),
        };
        let mut body = prologue;
        let exits = match node {
            Node::Fn(f) => {
                let b = f.body.as_ref().ok_or_else(|| Why {
                    reason: Reason::Construct,
                    detail: "has no body".into(),
                })?;
                let stmts = self.block(&b.statements)?;
                let exits = always_exits(&stmts);
                body.extend(stmts);
                exits
            }
            Node::Arrow(a) => match a.get_expression() {
                Some(e) => {
                    self.line(e.span());
                    let s = self.ret(Some(e), e.span())?;
                    body.push(self.lines_then(s));
                    true
                }
                None => {
                    let b = a.get_function_body().expect("a block body");
                    let stmts = self.block(&b.statements)?;
                    let exits = always_exits(&stmts);
                    body.extend(stmts);
                    exits
                }
            },
        };
        self.all_known()?;
        let result = self.result.clone().unwrap_or(Ty::Void).real();
        if !exits && result != Ty::Void && kind != Kind::ApiEntry {
            return construct("may end without returning a value");
        }
        if kind == Kind::System && result != Ty::Void {
            return construct("returns a value from a system");
        }
        let mut seen = std::collections::HashSet::new();
        let fun = self.fun();
        if let Some((what, _)) = self.api_calls.iter().find(|(_, n)| **n > 1) {
            let entry = &self.cx.tables[what.0].entries[what.1 as usize].name;
            return construct(format!(
                "calls API entry `{entry}` twice: the wrapper hands both calls the same output record"
            ));
        }
        if !self.api_calls.is_empty() && self.calls_functions {
            return construct(
                "calls an API entry and module functions: the wrapper's output record is shared",
            );
        }
        // The thunk lists each capture by name: it must be the captured binding there.
        let scoping = self.file.scoping();
        let scope = match fun.kind {
            FunKind::Helper => fun.node.scope(),
            _ => fun.node.scope().and_then(|s| scoping.scope_parent_id(s)),
        };
        let reg_start = fun.reg.as_ref().map(|r| r.call().start);
        for c in &self.caps {
            if !seen.insert(c.name.clone()) {
                return why(
                    Reason::Capture,
                    format!("captures two bindings named '{}'", c.name),
                );
            }
            let found = scope.and_then(|s| scoping.find_binding(s, c.name.as_str().into()));
            if c.file != fun.file || found != Some(c.sym) {
                return why(
                    Reason::Capture,
                    format!(
                        "captures '{}', which another binding of that name hides where it is registered",
                        c.name
                    ),
                );
            }
            if let (Some(end), Some(reg)) = (c.in_load, reg_start)
                && end > reg
            {
                return why(
                    Reason::Capture,
                    format!(
                        "captures '{}', which `load` declares after registering it",
                        c.name
                    ),
                );
            }
            // A function declaration is hoisted: `load` may call it above the declaration.
            let nodes = self.file.semantic.nodes();
            let declares = scoping.symbol_scope_id(c.sym);
            let hoisted = |s: ScopeId| matches!(nodes.kind(scoping.get_node_id(s)), AstKind::Function(f) if f.is_declaration());
            let around = scope.into_iter().flat_map(|s| scoping.scope_ancestors(s));
            if c.in_load.is_some()
                && reg_start.is_some()
                && around.take_while(|s| *s != declares).any(hoisted)
            {
                return why(
                    Reason::Capture,
                    format!(
                        "captures '{}', which `load` declares, from a function that `load` may \
                         call before the declaration",
                        c.name
                    ),
                );
            }
        }
        let captures = self.caps.iter().map(|c| (c.name.clone(), c.ty)).collect();
        let columns = self
            .columns
            .iter()
            .map(|(&t, &w)| (t, self.terms[t].1, w))
            .collect();
        let entry_site = self.site(self.fun().start);
        Ok(Function {
            key: fun.key.clone(),
            kind,
            params: sig,
            captures,
            result,
            body,
            columns,
            time: self.time,
            entry_site,
            locals: (self.local_types.iter())
                .map(|(n, t)| (n.clone(), self.type_name(t)))
                .collect(),
            handles: std::mem::take(&mut self.handles),
            cells: self.cells.take(),
            enums: std::mem::take(&mut self.enums),
        })
    }

    /// Wraps `s` so a line comment pushed just before it stays above it.
    fn lines_then(&mut self, s: Vec<S>) -> S {
        S::Block(s)
    }

    /// A system's chunk parameter and query terms.
    fn system(&mut self, params: &'a FormalParameters<'a>) -> R<()> {
        let Some(Reg::System { desc, .. }) = self.fun().reg.clone() else {
            unreachable!("a system has its registration")
        };
        if params.items.len() > 1 {
            return construct("takes more than the chunk");
        }
        if let Some(p) = params.items.first() {
            let sym = self.binding(&p.pattern)?;
            self.annotation(p.type_annotation.as_deref(), "Chunk", p.span);
            self.env.insert(sym, Bind::Obj(Obj::Chunk));
        }
        let query = desc.properties.iter().find_map(|p| match p {
            ObjectPropertyKind::ObjectProperty(p)
                if key_name(&p.key).as_deref() == Some("query") =>
            {
                Some(&p.value)
            }
            _ => None,
        });
        let Some(query) = query else {
            return Ok(());
        };
        let Expression::ObjectExpression(q) = query else {
            return construct("has a query that is not an object literal");
        };
        for (list, access) in [
            ("read", Access::Read),
            ("write", Access::Write),
            ("writeMarked", Access::Marked),
        ] {
            let found = q.properties.iter().find_map(|p| match p {
                ObjectPropertyKind::ObjectProperty(p)
                    if key_name(&p.key).as_deref() == Some(list) =>
                {
                    Some(&p.value)
                }
                _ => None,
            });
            let Some(found) = found else { continue };
            let Expression::ArrayExpression(a) = found else {
                return construct(format!(
                    "has a query whose `{list}` is not an array literal"
                ));
            };
            for el in &a.elements {
                let Some(Expression::Identifier(id)) = el.as_expression() else {
                    return construct(format!("has a query whose `{list}` is not a list of names"));
                };
                let Some(Obj::Handle {
                    layout,
                    channel: false,
                    ..
                }) = self.free_ident(id)?.obj()
                else {
                    return construct(format!(
                        "has a query term `{}` that is not a component",
                        id.name
                    ));
                };
                let shape = self.layout_shape(&layout);
                self.uses(&layout, false);
                self.terms.push((layout.name.clone(), shape, access));
            }
        }
        Ok(())
    }

    /// A capability handler's context and argument record; returns its parameters.
    fn handler(
        &mut self,
        params: &'a FormalParameters<'a>,
        prologue: &mut Vec<S>,
    ) -> R<Vec<Param>> {
        let Some(Reg::Capability { desc, .. }) = self.fun().reg.clone() else {
            unreachable!("a handler has its registration")
        };
        let mut sig = Vec::new();
        let mut items = params.items.iter();
        if let Some(p) = items.next() {
            let sym = self.binding(&p.pattern)?;
            self.annotation(p.type_annotation.as_deref(), "CapabilityContext", p.span);
            self.env.insert(sym, Bind::Obj(Obj::Cx(CxKind::Capability)));
            sig.push(Param::Cx);
        }
        let Some(p) = items.next() else {
            return Ok(sig);
        };
        if items.next().is_some() {
            return construct("takes more than its context and arguments");
        }
        let args = desc.properties.iter().find_map(|p| match p {
            ObjectPropertyKind::ObjectProperty(p)
                if key_name(&p.key).as_deref() == Some("args") =>
            {
                Some(&p.value)
            }
            _ => None,
        });
        let Some(Expression::ObjectExpression(args)) = args else {
            return construct("reads arguments its capability declares with no literal `args`");
        };
        let mut fields = Vec::new();
        for a in &args.properties {
            let ObjectPropertyKind::ObjectProperty(a) = a else {
                return construct("has `args` that are not plain properties");
            };
            let (Some(name), Expression::StringLiteral(t)) = (key_name(&a.key), &a.value) else {
                return construct("has `args` that are not names of types");
            };
            let ty = match t.value.as_str() {
                Some("integer" | "number" | "entity") => Ty::NUM,
                Some("boolean") => Ty::Bool,
                Some(other) => return construct(format!("takes an argument of type `{other}`")),
                None => return construct("has `args` that are not names of types"),
            };
            fields.push((name.to_string(), ty));
        }
        let shape = self.value_shape(fields);
        sig.push(Param::Value("args".into(), Ty::Rec(shape)));
        self.destructure(&p.pattern, "args", shape, prologue)?;
        Ok(sig)
    }

    /// An API entry's context and input record; returns its parameters.
    fn api_entry(
        &mut self,
        params: &'a FormalParameters<'a>,
        prologue: &mut Vec<S>,
    ) -> R<Vec<Param>> {
        let Some(Reg::Api {
            table,
            entry,
            refused,
            ..
        }) = self.fun().reg.clone()
        else {
            unreachable!("an entry has its registration")
        };
        if let Some(why) = refused {
            return construct(format!("serves `{table}`, {why}"));
        }
        let found = self.cx.tables.iter().position(|t| t.name == table);
        let Some(t) = found else {
            return construct(format!(
                "serves `{table}`, whose description luna does not have"
            ));
        };
        let Some(e) = self.cx.tables[t].entries.iter().find(|e| e.name == entry) else {
            return construct(format!(
                "serves `{entry}`, which `{table}` does not describe"
            ));
        };
        let (exclusive, input, output) = (e.exclusive, e.input.clone(), e.output.clone());
        let kind = CxKind::Api { exclusive };
        self.cx_kind = Some(kind);
        let mut sig = Vec::new();
        let mut items = params.items.iter();
        if let Some(p) = items.next() {
            let sym = self.binding(&p.pattern)?;
            self.annotation(p.type_annotation.as_deref(), "ApiContext", p.span);
            self.env.insert(sym, Bind::Obj(Obj::Cx(kind)));
        }
        sig.push(Param::Cx);
        let shape = self.layout_shape(&input);
        sig.push(Param::Value("input".into(), Ty::Rec(shape)));
        let out = self.layout_shape(&output);
        self.result = Some(Ty::Rec(out));
        if let Some(p) = items.next() {
            self.destructure(&p.pattern, "input", shape, prologue)?;
        }
        if items.next().is_some() {
            return construct("takes more than its context and input");
        }
        Ok(sig)
    }

    /// A helper's parameters, typed by its compiled callers.
    fn helper(&mut self, params: &'a FormalParameters<'a>, prologue: &mut Vec<S>) -> R<Vec<Param>> {
        let n = params.items.len();
        let sig = match self.state.sigs.get(&self.me) {
            Some(Sig { poly: Some(p), .. }) => return why(Reason::Polymorphic, p.clone()),
            Some(sig) => sig.params.clone(),
            None if n == 0 => Vec::new(),
            None => return construct("has no compiled caller to give its parameters' types"),
        };
        if sig.len() != n {
            return construct("is called with another number of arguments than it takes");
        }
        let mut out = Vec::new();
        for (p, t) in params.items.iter().zip(sig) {
            if p.initializer.is_some() {
                return construct("has a parameter with a default");
            }
            let sym = self.binding(&p.pattern)?;
            let ts = self.file.scoping().symbol_name(sym);
            let name = local(ts);
            match t {
                PTy::Cx(k) => {
                    self.env.insert(sym, Bind::Obj(Obj::Cx(k)));
                    out.push(Param::Cx);
                }
                PTy::Val(ty) => {
                    self.check_annotation(p.type_annotation.as_deref(), &ty, ts, p.span);
                    out.push(Param::Value(name.clone(), ty.clone()));
                    // A record it writes or shares is an object of the heap from here on: the
                    // caller passed its own object, or a value no other name holds.
                    let ty = match ty {
                        Ty::Rec(s) if self.needs_heap(self.fun().file, sym, s, 0) => {
                            let held = Expr::new(Ty::Rec(s), E::Local(name.clone()));
                            let held = self.on_heap(held)?;
                            let ty = held.ty.clone();
                            prologue.push(S::Let {
                                name: name.clone(),
                                ty: ty.clone(),
                                init: held,
                                mutable: false,
                            });
                            ty
                        }
                        ty => ty,
                    };
                    self.local_types.insert(ts.to_string(), ty.clone());
                    self.env.insert(
                        sym,
                        Bind::Val {
                            rust: name,
                            ty,
                            mutable: false,
                        },
                    );
                }
            }
            if self.mutated(sym) {
                return construct("assigns to a parameter");
            }
        }
        Ok(out)
    }

    /// Binds the fields `pattern` destructures from record `name` of `shape`.
    fn destructure(
        &mut self,
        pattern: &'a BindingPattern<'a>,
        name: &str,
        shape: usize,
        prologue: &mut Vec<S>,
    ) -> R<()> {
        let record = Expr::new(Ty::Rec(shape), E::Local(name.into()));
        match pattern {
            BindingPattern::BindingIdentifier(id) => {
                let sym = id.symbol_id.get().expect("a bound identifier");
                let rust = local(&id.name);
                // A record the function writes or shares is an object of the heap from here
                // on: no other name holds what the host handed over.
                let init = if self.needs_heap(self.fun().file, sym, shape, 0) {
                    self.on_heap(record)?
                } else {
                    record
                };
                let ty = init.ty.clone();
                prologue.push(S::Let {
                    name: rust.clone(),
                    ty: ty.clone(),
                    init,
                    mutable: false,
                });
                self.local_types.insert(id.name.to_string(), ty.clone());
                self.env.insert(
                    sym,
                    Bind::Val {
                        rust,
                        ty,
                        mutable: false,
                    },
                );
                Ok(())
            }
            BindingPattern::ObjectPattern(o) => {
                if o.rest.is_some() {
                    return construct("collects the rest of its arguments");
                }
                for p in &o.properties {
                    let Some(key) = key_name(&p.key) else {
                        return construct("destructures a computed name");
                    };
                    let BindingPattern::BindingIdentifier(id) = &p.value else {
                        return construct("destructures with a default or a nested pattern");
                    };
                    let names = self.shape(shape).names();
                    let Some(field) = names.iter().position(|n| *n == key.as_str()) else {
                        return construct(format!("reads argument `{key}`, which is not declared"));
                    };
                    let value = self.field(record.clone(), field)?;
                    let sym = id.symbol_id.get().expect("a bound identifier");
                    let rust = local(&id.name);
                    self.local_types
                        .insert(id.name.to_string(), value.ty.clone());
                    self.env.insert(
                        sym,
                        Bind::Val {
                            rust: rust.clone(),
                            ty: value.ty.clone(),
                            mutable: false,
                        },
                    );
                    prologue.push(S::Let {
                        name: rust,
                        ty: value.ty.clone(),
                        init: value,
                        mutable: false,
                    });
                }
                Ok(())
            }
            _ => construct("destructures an array"),
        }
    }

    fn binding(&self, p: &BindingPattern) -> R<SymbolId> {
        match p {
            BindingPattern::BindingIdentifier(id) => Ok(id.symbol_id.get().expect("bound")),
            _ => construct("destructures a parameter"),
        }
    }

    /// Whether `sym` is assigned anywhere after its declaration.
    fn mutated(&self, sym: SymbolId) -> bool {
        self.file
            .scoping()
            .get_resolved_references(sym)
            .any(|r| r.is_write())
    }

    // ---- annotations ----

    /// Warns when annotation `a` is not `expected`, a luna type name.
    fn annotation(&mut self, a: Option<&TSTypeAnnotation>, expected: &str, span: Span) {
        let Some(a) = a else { return };
        if let TSType::TSTypeReference(r) = &a.type_annotation
            && let TSTypeName::IdentifierReference(id) = &r.type_name
            && id.name == expected
        {
            return;
        }
        if matches!(a.type_annotation, TSType::TSAnyKeyword(_)) {
            return;
        }
        let text = &self.file.text
            [a.type_annotation.span().start as usize..a.type_annotation.span().end as usize];
        let at = self.at(span);
        self.round
            .warnings
            .push(format!("{at}: annotated {text}, luna says {expected}"));
    }

    /// Warns when annotation `a` of `name` disagrees with luna's type `ty`; the type stays.
    fn check_annotation(&mut self, a: Option<&TSTypeAnnotation>, ty: &Ty, name: &str, span: Span) {
        let Some(a) = a else { return };
        if self.agrees(&a.type_annotation, ty) != Some(false) {
            return;
        }
        let ts = &a.type_annotation;
        let text = &self.file.text[ts.span().start as usize..ts.span().end as usize];
        let at = self.at(span);
        let luna = self.ts_name(ty);
        self.round.warnings.push(format!(
            "{at}: '{name}' is annotated {text}, luna says {luna}"
        ));
    }

    /// Whether TypeScript type `t` agrees with luna's `ty`; `None` when luna cannot tell.
    fn agrees(&self, t: &TSType, ty: &Ty) -> Option<bool> {
        Some(match t {
            TSType::TSNumberKeyword(_) => ty.is_num(),
            TSType::TSBooleanKeyword(_) => *ty == Ty::Bool,
            TSType::TSStringKeyword(_)
            | TSType::TSBigIntKeyword(_)
            | TSType::TSSymbolKeyword(_) => false,
            TSType::TSUndefinedKeyword(_) | TSType::TSVoidKeyword(_) => *ty == Ty::Void,
            TSType::TSParenthesizedType(p) => return self.agrees(&p.type_annotation, ty),
            TSType::TSUnionType(u) => {
                let undefined = u
                    .types
                    .iter()
                    .any(|t| matches!(t, TSType::TSUndefinedKeyword(_)));
                let rest: Vec<&TSType> = u
                    .types
                    .iter()
                    .filter(|t| !matches!(t, TSType::TSUndefinedKeyword(_)))
                    .collect();
                match (ty, undefined, rest.as_slice()) {
                    (Ty::Opt(inner), true, [one]) => return self.agrees(one, inner),
                    (Ty::Opt(_), false, _) => false,
                    (_, _, [one]) if !matches!(ty, Ty::Opt(_)) => return self.agrees(one, ty),
                    _ => return None,
                }
            }
            TSType::TSTypeReference(r) => match &r.type_name {
                TSTypeName::IdentifierReference(id) if id.name == "Entity" => ty.is_num(),
                _ => return None,
            },
            _ => return None,
        })
    }

    /// Luna's type as TypeScript names it.
    fn ts_name(&self, ty: &Ty) -> String {
        match ty {
            Ty::Num(_) => "number".into(),
            Ty::Bool => "boolean".into(),
            Ty::Rec(s) => self.record_name(*s),
            Ty::Opt(t) => format!("{} | undefined", self.ts_name(t)),
            Ty::Void => "undefined".into(),
            Ty::Obj(s) => self.record_name(*s),
            Ty::Arr(t) => format!("{}[]", self.ts_name(t)),
            Ty::Map(k, v) => format!("Map<{}, {}>", self.ts_name(k), self.ts_name(v)),
            Ty::Var(v) => match v.get() {
                Some(t) => self.ts_name(&t),
                None => "a value of no type yet".into(),
            },
        }
    }

    fn record_name(&self, s: usize) -> String {
        match self.shape(s) {
            Shape::Layout { layout, .. } => layout
                .name
                .rsplit("::")
                .next()
                .unwrap_or(&layout.name)
                .to_string(),
            Shape::Value { fields, .. } | Shape::Object { fields, .. } => {
                let fs: Vec<String> = fields
                    .iter()
                    .map(|(n, t)| format!("{n}: {}", self.ts_name(t)))
                    .collect();
                format!("{{ {} }}", fs.join("; "))
            }
        }
    }

    /// A type's name in the tests' listing of locals.
    fn type_name(&self, ty: &Ty) -> String {
        match ty {
            Ty::Num(N::Num) => "num".into(),
            Ty::Num(N::Int53(_)) => "int53".into(),
            Ty::Num(N::Index) => "index".into(),
            Ty::Num(N::I32) => "int32".into(),
            Ty::Num(N::U32) => "uint32".into(),
            Ty::Num(N::F32) => "f32".into(),
            Ty::Bool => "bool".into(),
            Ty::Rec(s) => self.record_name(*s),
            Ty::Opt(t) => format!("{} | undefined", self.type_name(t)),
            Ty::Void => "undefined".into(),
            Ty::Obj(s) => format!("object {}", self.record_name(*s)),
            Ty::Arr(t) => format!("{}[]", self.type_name(t)),
            Ty::Map(k, v) => format!("Map<{}, {}>", self.type_name(k), self.type_name(v)),
            Ty::Var(v) => match v.get() {
                Some(t) => self.type_name(&t),
                None => "unknown".into(),
            },
        }
    }

    // ---- statements ----

    /// Comments `span`'s line if it is a new one.
    fn line(&mut self, span: Span) -> Option<S> {
        let (line, _) = self.file.line_col(span.start);
        if line == self.last_line {
            return None;
        }
        self.last_line = line;
        Some(S::Line(self.file.line_text(span.start).to_string()))
    }

    fn block(&mut self, stmts: &'a [Statement<'a>]) -> R<Vec<S>> {
        let mark = self.narrowed.len();
        let mut out = Vec::new();
        for s in stmts {
            if let Some(l) = self.line(s.span()) {
                out.push(l);
            }
            out.extend(self.stmt(s)?);
        }
        while self.narrowed.len() > mark {
            let (sym, bind) = self.narrowed.pop().expect("a narrowing");
            self.env.insert(sym, bind);
        }
        Ok(out)
    }

    /// The statements of `s` as a block of its own.
    fn nested(&mut self, s: &'a Statement<'a>) -> R<Vec<S>> {
        match s {
            Statement::BlockStatement(b) => self.block(&b.body),
            s => self.block(std::slice::from_ref(s)),
        }
    }

    /// Types what `inside` types one level deeper, unless that is past [`NESTING`].
    fn nest<T>(&mut self, inside: impl FnOnce(&mut Self) -> R<T>) -> R<T> {
        if self.depth == NESTING {
            return construct(format!(
                "is nested deeper than {NESTING} levels of statements and expressions"
            ));
        }
        self.depth += 1;
        let typed = inside(self);
        self.depth -= 1;
        typed
    }

    fn stmt(&mut self, s: &'a Statement<'a>) -> R<Vec<S>> {
        self.nest(|fx| fx.stmt_inside(s))
    }

    fn stmt_inside(&mut self, s: &'a Statement<'a>) -> R<Vec<S>> {
        match s {
            Statement::VariableDeclaration(d) => self.declaration(d),
            Statement::ExpressionStatement(e) => self.expr_stmt(&e.expression),
            Statement::IfStatement(i) => self.if_stmt(i),
            Statement::BlockStatement(b) => Ok(vec![S::Block(self.block(&b.body)?)]),
            Statement::ForStatement(f) => self.for_stmt(f, None),
            Statement::WhileStatement(w) => self.while_stmt(&w.test, &w.body, false, None),
            Statement::DoWhileStatement(w) => self.while_stmt(&w.test, &w.body, true, None),
            Statement::LabeledStatement(l) => {
                let label = Some(l.label.name.to_string());
                match &l.body {
                    Statement::ForStatement(f) => self.for_stmt(f, label),
                    Statement::WhileStatement(w) => self.while_stmt(&w.test, &w.body, false, label),
                    Statement::DoWhileStatement(w) => {
                        self.while_stmt(&w.test, &w.body, true, label)
                    }
                    Statement::ForOfStatement(f) => self.for_of(f, label),
                    _ => construct("labels a statement that is not a loop"),
                }
            }
            Statement::ReturnStatement(r) => self.ret(r.argument.as_ref(), r.span),
            Statement::ThrowStatement(t) => self.throw(&t.argument),
            Statement::BreakStatement(b) => {
                let l = self.target(b.label.as_ref().map(|l| l.name.as_str()))?;
                Ok(vec![S::Break(l.rust.clone())])
            }
            Statement::ContinueStatement(c) => {
                let l = self.target(c.label.as_ref().map(|l| l.name.as_str()))?;
                Ok(vec![match &l.cont {
                    Some(block) => S::Break(block.clone()),
                    None => S::Continue(l.rust.clone()),
                }])
            }
            Statement::EmptyStatement(_) => Ok(Vec::new()),
            Statement::FunctionDeclaration(_) => {
                construct("declares a function inside it (closures compile later)")
            }
            Statement::TSTypeAliasDeclaration(_) | Statement::TSInterfaceDeclaration(_) => {
                Ok(Vec::new())
            }
            Statement::TryStatement(t) => self.try_stmt(t),
            Statement::SwitchStatement(_) => construct("uses `switch`"),
            Statement::ForOfStatement(f) => self.for_of(f, None),
            Statement::ForInStatement(_) => construct("uses `for … in`"),
            Statement::ClassDeclaration(_) => construct("uses a class"),
            _ => construct("uses a statement that does not compile"),
        }
    }

    /// The loop a `break` or `continue` with `label` leaves.
    fn target(&self, label: Option<&str>) -> R<&Loop> {
        let found = match label {
            None => self.loops.len().checked_sub(1),
            Some(l) => (self.loops.iter()).rposition(|x| x.label.as_deref() == Some(l)),
        };
        let Some(found) = found else {
            return construct("breaks out of a block that is not a loop");
        };
        if !self.stays(found) {
            return construct(
                "leaves a `try` block or a `catch` clause with `break` or `continue`",
            );
        }
        Ok(&self.loops[found])
    }

    /// Whether the `var` that `decl` declares is a local of the block it is in, as a `let`
    /// there would be: declared once, and read and written only after it, inside that block.
    /// A statement of a block runs only after the ones before it, so such a variable holds
    /// the declaration's value wherever it is used.
    fn var_is_local(&self, decl: &VariableDeclarator, sym: SymbolId) -> R<()> {
        let scoping = self.file.scoping();
        let name = scoping.symbol_name(sym);
        if !scoping.symbol_redeclarations(sym).is_empty() {
            return construct(format!("declares `{name}` with `var` more than once"));
        }
        let nodes = self.file.semantic.nodes();
        let declarator = self.file.semantic.symbol_declaration(sym).id();
        let block = match nodes.ancestor_kinds(declarator).nth(1) {
            Some(AstKind::FunctionBody(b)) => b.span,
            Some(AstKind::BlockStatement(b)) => b.span,
            Some(AstKind::ForStatement(f)) => f.span,
            _ => return construct(format!("declares `{name}` with `var` outside a block")),
        };
        for r in scoping.get_resolved_references(sym) {
            let at = nodes.get_node(r.node_id()).span();
            if at.start < decl.span.end {
                return construct(format!("reads `{name}` before its `var`"));
            }
            if at.start < block.start || block.end < at.end {
                return construct(format!("reads `{name}` outside the block its `var` is in"));
            }
        }
        Ok(())
    }

    fn declaration(&mut self, d: &'a VariableDeclaration<'a>) -> R<Vec<S>> {
        let mut out = Vec::new();
        for decl in &d.declarations {
            let BindingPattern::BindingIdentifier(id) = &decl.id else {
                return construct("destructures in a declaration");
            };
            let sym = id.symbol_id.get().expect("bound");
            if d.kind == VariableDeclarationKind::Var {
                self.var_is_local(decl, sym)?;
            }
            let Some(init) = &decl.init else {
                self.unset.insert(sym);
                continue;
            };
            let mutable = self.mutated(sym);
            let rust = local(&id.name);
            if !mutable && let Some((read, events)) = self.events_decl(sym, &id.name, init)? {
                out.push(read);
                self.env.insert(sym, Bind::Obj(events));
                continue;
            }
            match self.value(init)? {
                V::Obj(Obj::Caught) => {
                    return construct("keeps what a `catch` caught in a variable");
                }
                // The events are read through the one name that read them.
                V::Obj(Obj::Events { .. }) => {
                    return construct("gives a channel's events another name");
                }
                V::Obj(o) => {
                    if mutable {
                        return construct(format!(
                            "assigns to `{}`, which holds a luna object",
                            id.name
                        ));
                    }
                    self.env.insert(sym, Bind::Obj(o));
                }
                V::Val(e) => {
                    // A record that is written through or that another name may come to hold
                    // is an object of the heap.
                    let e = match e.ty.real() {
                        Ty::Rec(s) if self.needs_heap(self.fun().file, sym, s, 0) => {
                            self.on_heap(e)?
                        }
                        Ty::Opt(t) => match *t {
                            Ty::Rec(s) if self.needs_heap(self.fun().file, sym, s, 0) => {
                                self.on_heap(e)?
                            }
                            _ => e,
                        },
                        _ => e,
                    };
                    let ty = match (&e.ty, mutable) {
                        (Ty::Num(_), true) => Ty::NUM,
                        (Ty::Bool, _) => Ty::Bool,
                        (t, false) => t.clone(),
                        (t, true) if t.heap() => t.clone(),
                        (Ty::Void, _) => return construct("keeps `undefined` in a variable"),
                        _ => {
                            return construct(format!(
                                "assigns to `{}`, which holds a record",
                                id.name
                            ));
                        }
                    };
                    if ty == Ty::Void {
                        return construct("keeps `undefined` in a variable");
                    }
                    self.check_annotation(
                        decl.type_annotation.as_deref(),
                        &e.ty,
                        &id.name,
                        decl.span,
                    );
                    self.local_types.insert(id.name.to_string(), ty.clone());
                    let init = if mutable { self.convert(e, &ty) } else { e };
                    out.push(S::Let {
                        name: rust.clone(),
                        ty: ty.clone(),
                        init,
                        mutable,
                    });
                    self.env.insert(sym, Bind::Val { rust, ty, mutable });
                }
            }
        }
        Ok(out)
    }

    /// `e` as a value of `ty`: numbers become `f64` for a `num`, a record by value an object
    /// of the heap, a value an optional one.
    fn convert(&self, e: Expr, ty: &Ty) -> Expr {
        let (from, ty) = (e.ty.real(), ty.real());
        if from == ty {
            return e;
        }
        match (&from, &ty) {
            (Ty::Num(_), Ty::Num(_)) => Expr::new(ty, E::Conv(Box::new(e))),
            (Ty::Rec(_), Ty::Obj(_)) => Expr::new(ty, E::ToObj(Box::new(e))),
            (Ty::Opt(a), Ty::Opt(b)) if matches!((&**a, &**b), (Ty::Rec(_), Ty::Obj(_))) => {
                Expr::new(ty, E::ToObj(Box::new(e)))
            }
            (Ty::Void, Ty::Opt(_)) => Expr::new(ty, E::Undefined),
            (Ty::Opt(_), _) => e,
            (_, Ty::Opt(inner)) => {
                let e = self.convert(e, inner);
                Expr::new(ty, E::Conv(Box::new(e)))
            }
            _ => e,
        }
    }

    fn expr_stmt(&mut self, e: &'a Expression<'a>) -> R<Vec<S>> {
        match e {
            Expression::ParenthesizedExpression(p) => self.expr_stmt(&p.expression),
            Expression::CallExpression(c) => self.call_stmt(c),
            Expression::AssignmentExpression(a) => self.assign(a),
            Expression::UpdateExpression(u) => self.update(u),
            e => {
                let v = self.expr(e)?;
                Ok(vec![S::Eval(v)])
            }
        }
    }

    fn assign(&mut self, a: &'a AssignmentExpression<'a>) -> R<Vec<S>> {
        let op = compound(a.operator)?;
        let id = match &a.left {
            AssignmentTarget::AssignmentTargetIdentifier(id) => id,
            AssignmentTarget::StaticMemberExpression(m) => {
                let value = self.expr(&a.right)?;
                return self.assign_field(m, op, value);
            }
            AssignmentTarget::ComputedMemberExpression(c) => return self.assign_index(c, a),
            _ => return construct("assigns to something that is not a variable"),
        };
        let file = self.fun().file;
        let cell = (self.local(id).is_none())
            .then(|| self.symbol(id))
            .flatten()
            .and_then(|sym| self.cx.cells.iter().position(|c| (c.0, c.1) == (file, sym)));
        if let Some(k) = cell {
            // What is assigned is typed first: whether a binding is a cell depends on it,
            // wherever the function that assigns it runs.
            let value = self.expr(&a.right)?;
            let value = match op {
                Some(op) => self.binary(op, Expr::new(Ty::NUM, E::Cell(k)), value)?,
                None => value,
            };
            if matches!(value.ty, Ty::Num(_)) {
                self.round.cell_writes.insert((file, id.span.start));
            }
            self.cell_target(id)?;
            return self.set_cell(k, None, value);
        }
        // Why a binding outside the function is no cell.
        self.cell_target(id)?;
        let (rust, ty) = self.assignable(id)?;
        let value = self.expr(&a.right)?;
        let current = Expr::new(ty.clone(), E::Local(rust.clone()));
        // `x op= e` reads `x` before it evaluates `e`, as JavaScript does.
        let value = match op {
            Some(op) => self.binary(op, current, value)?,
            None => value,
        };
        self.set(rust, ty, value)
    }

    /// Assigns `value` to local `rust` of type `ty`.
    fn set(&mut self, rust: String, ty: Ty, value: Expr) -> R<Vec<S>> {
        let ok = matches!(
            (&ty, &value.ty),
            (Ty::Num(_), Ty::Num(_)) | (Ty::Bool, Ty::Bool)
        ) || (ty.heap() && ty.real() == value.ty.real());
        if !ok {
            return construct(format!(
                "assigns {} to a {} variable",
                self.ts_name(&value.ty),
                self.ts_name(&ty)
            ));
        }
        let value = self.convert(value, &ty);
        Ok(vec![S::Set { name: rust, value }])
    }

    /// The local `id` names, which must be a variable that may be assigned.
    fn assignable(&mut self, id: &IdentifierReference) -> R<(String, Ty)> {
        let sym = self.symbol(id);
        match sym.and_then(|s| self.env.get(&s)) {
            Some(Bind::Val {
                rust,
                ty,
                mutable: true,
            }) => Ok((rust.clone(), ty.clone())),
            _ if sym.is_some_and(|s| self.unset.contains(&s)) => unset(&id.name),
            _ => construct(format!(
                "assigns to `{}`, which is not a local variable",
                id.name
            )),
        }
    }

    fn update(&mut self, u: &'a UpdateExpression<'a>) -> R<Vec<S>> {
        let op = match u.operator {
            UpdateOperator::Increment => BinaryOperator::Addition,
            UpdateOperator::Decrement => BinaryOperator::Subtraction,
        };
        let id = match &u.argument {
            SimpleAssignmentTarget::AssignmentTargetIdentifier(id) => id,
            SimpleAssignmentTarget::StaticMemberExpression(m) => {
                return self.assign_field(m, Some(op), Expr::num(1.0));
            }
            _ => return construct("increments something that is not a variable"),
        };
        if let Some(k) = self.cell_target(id)? {
            return self.set_cell(k, Some(op), Expr::num(1.0));
        }
        let (rust, ty) = self.assignable(id)?;
        let current = Expr::new(ty.clone(), E::Local(rust.clone()));
        let value = self.binary(op, current, Expr::num(1.0))?;
        self.set(rust, ty, value)
    }

    /// The module cell `id` names, to assign to.
    fn cell_target(&mut self, id: &IdentifierReference) -> R<Option<usize>> {
        let (None, Some(sym)) = (self.local(id), self.symbol(id)) else {
            return Ok(None);
        };
        let file = self.fun().file;
        let cell = self.cell(file, sym, &id.name, true)?;
        if cell.is_none() {
            // Why the binding outside the function is no cell.
            self.free(file, sym, &id.name)?;
        }
        Ok(cell)
    }

    /// The module cell that binding `sym` of `file` is, used by this function: a registered
    /// callback, which runs after the module's load declared the cell, and none that runs on
    /// replicas, each of which has the module's variables for itself.
    fn cell(&mut self, file: usize, sym: SymbolId, name: &str, write: bool) -> R<Option<usize>> {
        let mut cells = self.cx.cells.iter();
        let Some(k) = cells.position(|(f, s, ..)| (*f, *s) == (file, sym)) else {
            return Ok(None);
        };
        if self.any_cell {
            return Ok(Some(k));
        }
        let fun = self.fun();
        match &fun.reg {
            None => why(
                Reason::Capture,
                format!(
                    "captures '{name}', which is assigned after it is initialised, outside a registered callback"
                ),
            ),
            Some(Reg::System { desc, .. }) if parallel(desc) => why(
                Reason::ParallelCell,
                format!(
                    "a parallel system {} module cell '{name}'",
                    if write { "writes" } else { "reads" }
                ),
            ),
            Some(_) => {
                let site = self.cells.as_ref().map(|(site, _)| *site);
                let site = site.unwrap_or_else(|| self.site(fun.start));
                let (_, used) = self.cells.get_or_insert((site, Vec::new()));
                if !used.contains(&k) {
                    used.push(k);
                }
                Ok(Some(k))
            }
        }
    }

    /// `cell = value`, or `cell op= value`.
    fn set_cell(&mut self, k: usize, op: Option<BinaryOperator>, value: Expr) -> R<Vec<S>> {
        // `x op= e` reads `x` before it evaluates `e`, as JavaScript does.
        let value = match op {
            Some(op) => self.binary(op, Expr::new(Ty::NUM, E::Cell(k)), value)?,
            None => value,
        };
        if !matches!(value.ty, Ty::Num(_)) {
            return construct(format!(
                "assigns {} to '{}', which holds a number",
                self.ts_name(&value.ty),
                self.cx.cells[k].2
            ));
        }
        Ok(vec![S::SetCell(k, self.convert(value, &Ty::NUM))])
    }

    fn if_stmt(&mut self, i: &'a IfStatement<'a>) -> R<Vec<S>> {
        self.if_test(i, &i.test)
    }

    /// Whether `e` tests a local that may be undefined for it.
    fn narrows(&self, e: &Expression) -> bool {
        undefined_test(e).is_some_and(|(id, _)| {
            let bind = self.symbol(id).and_then(|s| self.env.get(&s));
            matches!(bind, Some(Bind::Val { ty, mutable: false, .. }) if matches!(ty.real(), Ty::Opt(_)))
        })
    }

    /// Whether a disjunct of `e` narrows.
    fn narrows_in(&self, e: &Expression) -> bool {
        match strip(e) {
            Expression::LogicalExpression(l) if l.operator == LogicalOperator::Or => {
                self.narrows_in(&l.left) || self.narrows_in(&l.right)
            }
            e => self.narrows(e),
        }
    }

    /// `if (test) <consequent of i>`, with `i`'s alternate.
    fn if_test(&mut self, i: &'a IfStatement<'a>, test: &'a Expression<'a>) -> R<Vec<S>> {
        // `if (a || b) <leaves>` is `if (a) <leaves>` then `if (b) <leaves>`, where `b` and
        // what follows see what `a` narrowed.
        if i.alternate.is_none()
            && let Expression::LogicalExpression(l) = strip(test)
            && l.operator == LogicalOperator::Or
            && self.narrows_in(&l.left)
        {
            let mark = self.narrowed.len();
            let mut out = self.if_test(i, &l.left)?;
            out.extend(self.if_test(i, &l.right)?);
            // The same, as long as every part leaves.
            let leaves = out.iter().all(|s| match s {
                S::Narrow { .. } => true,
                S::If { then, els, .. } => always_exits(then) && els.is_empty(),
                _ => false,
            });
            if leaves {
                return Ok(out);
            }
            while self.narrowed.len() > mark {
                let (sym, bind) = self.narrowed.pop().expect("a narrowing");
                self.env.insert(sym, bind);
            }
        }
        // `if (x === undefined) <leaves>`: `x` is defined after it; after `if (!x) <leaves>` it
        // is also truthy, which a defined number or boolean need not be.
        if i.alternate.is_none()
            && let Some((id, not)) = undefined_test(test)
            && let Some(sym) = self.symbol(id)
            && let Some(Bind::Val {
                rust,
                ty,
                mutable: false,
            }) = self.env.get(&sym).cloned()
            && let Ty::Opt(inner) = ty.real()
        {
            let els = self.nested(&i.consequent)?;
            if always_exits(&els) {
                let truthy = match not && !matches!(*inner, Ty::Rec(_)) && !inner.heap() {
                    true => Some(self.truthy(Expr::new(*inner.clone(), E::Local(rust.clone())))?),
                    false => None,
                };
                self.narrowed.push((sym, self.env[&sym].clone()));
                self.env.insert(
                    sym,
                    Bind::Val {
                        rust: rust.clone(),
                        ty: *inner,
                        mutable: false,
                    },
                );
                return Ok(vec![S::Narrow {
                    name: rust,
                    truthy,
                    els,
                }]);
            }
        }
        let cond = self.expr(test)?;
        let cond = self.truthy(cond)?;
        let guard = self.guard(test, &i.consequent);
        let guarded = guard.is_some();
        self.guards.extend(guard);
        let then = self.nested(&i.consequent);
        if guarded {
            self.guards.pop();
        }
        let then = then?;
        let els = match &i.alternate {
            Some(a) => self.nested(a)?,
            None => Vec::new(),
        };
        Ok(vec![S::If { cond, then, els }])
    }

    fn new_label(&mut self) -> String {
        self.labels += 1;
        format!("'l{}", self.labels)
    }

    fn for_stmt(&mut self, f: &'a ForStatement<'a>, label: Option<String>) -> R<Vec<S>> {
        if let Some((var, events)) = self.rows_loop(f) {
            let rust_label = self.new_label();
            self.loops.push(Loop {
                label,
                rust: rust_label.clone(),
                cont: None,
            });
            let body = self.nested(&f.body);
            self.loops.pop();
            let (label, body) = (rust_label, body?);
            return Ok(vec![match events {
                Some(events) => S::Count {
                    var,
                    events,
                    label,
                    body,
                },
                None => S::Rows { var, label, body },
            }]);
        }
        let mut out = Vec::new();
        match &f.init {
            Some(ForStatementInit::VariableDeclaration(d)) => out.extend(self.declaration(d)?),
            Some(init) => {
                let e = init.as_expression().expect("an expression");
                out.extend(self.expr_stmt(e)?);
            }
            None => {}
        }
        let cond = match &f.test {
            Some(t) => {
                let c = self.expr(t)?;
                self.truthy(c)?
            }
            None => Expr::new(Ty::Bool, E::Bool(true)),
        };
        let rust_label = self.new_label();
        let cont = f.update.is_some().then(|| self.new_label());
        self.loops.push(Loop {
            label,
            rust: rust_label.clone(),
            cont: cont.clone(),
        });
        let body = self.nested(&f.body);
        self.loops.pop();
        let update = match &f.update {
            Some(u) => self.expr_stmt(u)?,
            None => Vec::new(),
        };
        out.push(S::Loop {
            label: rust_label,
            cont,
            cond,
            post: false,
            body: body?,
            update,
        });
        Ok(vec![S::Block(out)])
    }

    /// `for (let i = 0; i < chunk.len; i++)` whose body never assigns `i`: the loop's variable.
    /// The same over a channel's events (`i < events.len`): the variable and the events' local.
    fn rows_loop(&mut self, f: &'a ForStatement<'a>) -> Option<(String, Option<String>)> {
        let Some(ForStatementInit::VariableDeclaration(d)) = &f.init else {
            return None;
        };
        let [decl] = d.declarations.as_slice() else {
            return None;
        };
        let BindingPattern::BindingIdentifier(id) = &decl.id else {
            return None;
        };
        let zero = matches!(&decl.init, Some(Expression::NumericLiteral(n)) if n.value == 0.0);
        let sym = id.symbol_id.get()?;
        let var = d.kind == VariableDeclarationKind::Var;
        if !zero || (var && self.var_is_local(decl, sym).is_err()) {
            return None;
        }
        let Some(Expression::BinaryExpression(t)) = &f.test else {
            return None;
        };
        let left = matches!(&t.left, Expression::Identifier(l) if self.symbol(l) == Some(sym));
        let over = match &t.right {
            Expression::StaticMemberExpression(m) if m.property.name == "len" => match &m.object {
                Expression::Identifier(c) => match self.local(c) {
                    Some(Bind::Obj(Obj::Chunk)) => Some(None),
                    Some(Bind::Obj(Obj::Events { sym, rust, .. })) => {
                        Some(Some((*sym, rust.clone())))
                    }
                    _ => None,
                },
                _ => None,
            },
            _ => None,
        };
        if !left || t.operator != BinaryOperator::LessThan {
            return None;
        }
        let events = over?;
        let update = f.update.as_ref()?;
        let steps = match update {
            Expression::UpdateExpression(u) => {
                u.operator == UpdateOperator::Increment
                    && matches!(&u.argument, SimpleAssignmentTarget::AssignmentTargetIdentifier(x) if self.symbol(x) == Some(sym))
            }
            Expression::AssignmentExpression(a) => {
                a.operator == AssignmentOperator::Addition
                    && matches!(&a.left, AssignmentTarget::AssignmentTargetIdentifier(x) if self.symbol(x) == Some(sym))
                    && matches!(&a.right, Expression::NumericLiteral(n) if n.value == 1.0)
            }
            _ => false,
        };
        if !steps {
            return None;
        }
        // Written only by the update.
        let u = update.span();
        let nodes = self.file.semantic.nodes();
        let only = self.file.scoping().get_resolved_references(sym).all(|r| {
            let at = nodes.get_node(r.node_id()).span();
            !r.is_write() || (u.start <= at.start && at.end <= u.end)
        });
        if !only {
            return None;
        }
        let rust = local(&id.name);
        // A row of the chunk is an index of its columns; an event's number is a number that
        // only its own events take.
        let ty = match &events {
            Some((events, _)) => {
                self.event_rows.insert(sym, *events);
                Ty::Num(N::Int53(4294967296.0))
            }
            None => Ty::Num(N::Index),
        };
        self.local_types.insert(id.name.to_string(), ty.clone());
        self.env.insert(
            sym,
            Bind::Val {
                rust: rust.clone(),
                ty,
                mutable: false,
            },
        );
        Some((rust, events.map(|(_, rust)| rust)))
    }

    fn while_stmt(
        &mut self,
        test: &'a Expression<'a>,
        body: &'a Statement<'a>,
        post: bool,
        label: Option<String>,
    ) -> R<Vec<S>> {
        let rust_label = self.new_label();
        let cont = post.then(|| self.new_label());
        let cond = if post {
            None
        } else {
            let c = self.expr(test)?;
            Some(self.truthy(c)?)
        };
        self.loops.push(Loop {
            label,
            rust: rust_label.clone(),
            cont: cont.clone(),
        });
        let body = self.nested(body);
        self.loops.pop();
        let body = body?;
        let cond = match cond {
            Some(c) => c,
            None => {
                let c = self.expr(test)?;
                self.truthy(c)?
            }
        };
        Ok(vec![S::Loop {
            label: rust_label,
            cont,
            cond,
            post,
            body,
            update: Vec::new(),
        }])
    }

    fn ret(&mut self, arg: Option<&'a Expression<'a>>, span: Span) -> R<Vec<S>> {
        let kind = self.fun().kind;
        let Some(arg) = arg else {
            return match &self.result {
                Some(Ty::Void) | None if kind != FunKind::Api => {
                    self.result = Some(Ty::Void);
                    Ok(vec![S::Return(None)])
                }
                _ => construct("returns nothing on one path and a value on another"),
            };
        };
        let _ = span;
        let value = match kind {
            FunKind::Api => {
                let Some(Ty::Rec(out)) = self.result.clone() else {
                    unreachable!("an entry's result is its output")
                };
                let Expression::ObjectExpression(o) = strip(arg) else {
                    return construct(
                        "returns something other than an object literal from an API entry",
                    );
                };
                self.record(o, out, Base::Zero)?
            }
            FunKind::Handler | FunKind::Helper => match strip(arg) {
                Expression::ObjectExpression(o)
                    if !(o.properties.iter())
                        .any(|p| matches!(p, ObjectPropertyKind::SpreadProperty(_))) =>
                {
                    self.value_record(o)?
                }
                _ => {
                    let e = self.expr(arg)?;
                    if e.ty.unknown() {
                        return construct("returns a value whose type is not known yet");
                    }
                    // A handler's result crosses as numbers, booleans and arrays of them.
                    let plain = |t: &Ty| match t.real() {
                        Ty::Num(_) | Ty::Bool => true,
                        Ty::Arr(el) => matches!(*el, Ty::Num(_) | Ty::Bool),
                        _ => false,
                    };
                    match &e.ty {
                        Ty::Num(_) => self.convert(e, &Ty::NUM),
                        Ty::Void | Ty::Opt(_) => {
                            return construct("returns a value that may be undefined");
                        }
                        Ty::Obj(s)
                            if kind == FunKind::Handler
                                && let Shape::Object { fields, .. } = self.shape(*s)
                                && !fields.iter().all(|(_, t)| plain(t)) =>
                        {
                            return construct(
                                "returns an object holding other than numbers, booleans and arrays of them",
                            );
                        }
                        t @ (Ty::Arr(_) | Ty::Map(..)) if kind == FunKind::Handler && !plain(t) => {
                            return construct(format!("returns {}", self.ts_name(t)));
                        }
                        // A handler's result crosses as numbers and booleans, field by field.
                        Ty::Rec(s)
                            if kind == FunKind::Handler
                                && let Shape::Layout { layout, .. } = self.shape(*s)
                                && (layout.fields.iter()).any(|f| {
                                    f.count != 1
                                        || matches!(f.kind, FieldKind::U64 | FieldKind::I64)
                                }) =>
                        {
                            return construct(
                                "returns a record with an array or a 64-bit integer field",
                            );
                        }
                        _ => e,
                    }
                }
            },
            _ => return construct("returns a value from a system"),
        };
        if kind != FunKind::Api {
            match &self.result {
                None => self.result = Some(value.ty.clone()),
                Some(t) if *t == value.ty => {}
                Some(t) => {
                    let (a, b) = (self.ts_name(t), self.ts_name(&value.ty));
                    return construct(format!("returns {a} on one path and {b} on another"));
                }
            }
        }
        Ok(vec![S::Return(Some(value))])
    }

    fn throw(&mut self, arg: &'a Expression<'a>) -> R<Vec<S>> {
        if let Some(again) = self.rethrow(arg)? {
            return Ok(again);
        }
        let Expression::NewExpression(n) = strip(arg) else {
            return construct("throws something other than a new error");
        };
        let Expression::Identifier(callee) = &n.callee else {
            return construct("throws an error of a computed class");
        };
        let thrown = match self.free_ident(callee)?.obj() {
            Some(Obj::Global(g)) if g == "Error" => Thrown::Error("Error"),
            Some(Obj::Global(g)) if g == "RangeError" => Thrown::Error("RangeError"),
            Some(Obj::Global(g)) if g == "TypeError" => Thrown::Error("TypeError"),
            Some(Obj::Luna(l)) if l == "Status" => {
                let code = n.arguments.first().and_then(Argument::as_expression);
                match code.map(strip) {
                    Some(Expression::StringLiteral(s)) => match s.value.as_str() {
                        Some(name) if STATUSES.contains(&name) => Thrown::Status(name.into()),
                        _ => return construct("throws a status of an unknown name"),
                    },
                    _ => return construct("throws a status whose code is not a name"),
                }
            }
            _ => return construct(format!("throws a `{}`", callee.name)),
        };
        let msg_at = usize::from(matches!(thrown, Thrown::Status(_)));
        if n.arguments.len() > msg_at + 1 {
            return construct("passes an error more than a message");
        }
        let msg = n.arguments.get(msg_at).and_then(Argument::as_expression);
        let message = match msg.map(strip) {
            None => match &thrown {
                Thrown::Status(name) => vec![Part::Text(name.clone())],
                Thrown::Error(_) => return construct("throws an error without a message"),
            },
            Some(Expression::StringLiteral(s)) => {
                let text = s.value.as_str().ok_or_else(|| Why {
                    reason: Reason::Construct,
                    detail: "throws a message with lone surrogates".into(),
                })?;
                vec![Part::Text(text.into())]
            }
            Some(Expression::TemplateLiteral(t)) => {
                let mut parts = Vec::new();
                for (k, q) in t.quasis.iter().enumerate() {
                    let cooked = q.value.cooked.as_ref().and_then(|c| c.as_str());
                    let Some(text) = cooked else {
                        return construct("throws a message with an invalid escape");
                    };
                    if !text.is_empty() {
                        parts.push(Part::Text(text.into()));
                    }
                    if let Some(e) = t.expressions.get(k) {
                        let v = self.expr(e)?;
                        if !matches!(v.ty, Ty::Num(_) | Ty::Bool) {
                            return construct("formats a value that is not a number or a boolean");
                        }
                        parts.push(Part::Value(v));
                    }
                }
                parts
            }
            Some(_) => return construct("throws a message that is not a literal"),
        };
        // An error names the position of the value thrown, as `luna.script` maps the
        // interpreter's.
        let site = self.site(arg.span().start);
        Ok(vec![S::Throw {
            site,
            thrown,
            message,
        }])
    }

    // ---- calls in statement position ----

    fn call_stmt(&mut self, c: &'a CallExpression<'a>) -> R<Vec<S>> {
        if let Expression::StaticMemberExpression(m) = &c.callee {
            let p = m.property.name.as_str();
            match self.value(&m.object)? {
                V::Obj(Obj::View(term)) if p.starts_with("set") && p.len() > 3 => {
                    return self.setter(term, p, c);
                }
                V::Obj(Obj::Chunk) if p == "send" => return self.send(c),
                V::Obj(Obj::Cx(k)) if p == "send" => {
                    if k == (CxKind::Api { exclusive: false }) {
                        return why(
                            Reason::Unsound,
                            "sends from a `chunk` API entry, which has no `send`",
                        );
                    }
                    return self.send(c);
                }
                V::Obj(Obj::Commands) if p != "spawn" => return self.command(p, c),
                _ => {}
            }
        }
        let e = self.call(c, false)?;
        Ok(vec![S::Eval(e)])
    }

    /// `view.setField(row, [k,] value)`.
    fn setter(&mut self, term: usize, name: &str, c: &'a CallExpression<'a>) -> R<Vec<S>> {
        let (_, shape, access) = self.terms[term].clone();
        let Shape::Layout { layout, .. } = self.shape(shape).clone() else {
            unreachable!("a term's shape is its layout")
        };
        let field_name = {
            let rest = &name[3..];
            let mut cs = rest.chars();
            let first = cs
                .next()
                .map(|c| c.to_lowercase().to_string())
                .unwrap_or_default();
            first + cs.as_str()
        };
        let Some(field) = layout.field(&field_name) else {
            return construct(format!(
                "calls `{name}`, which `{}` has no field for",
                layout.name
            ));
        };
        if access == Access::Read {
            return construct(format!("writes `{}` through a read term", layout.name));
        }
        let f = &layout.fields[field];
        let args = self.args(c)?;
        let (row, elem, value) = match (f.count, args.as_slice()) {
            (1, [row, value]) => (row, None, value),
            (_, [row, k, value]) => (row, Some(k), value),
            _ => return construct(format!("calls `{name}` with arguments it does not take")),
        };
        let row = self.row(row, &layout.name)?;
        let elem = match elem {
            None => 0,
            Some(k) => self.element(k, f.count)?,
        };
        let value = self.expr(value)?;
        let value = self.store_value(value, f.kind)?;
        self.columns.insert(term, true);
        let mark = (access == Access::Marked).then(|| self.site(c.span.start));
        Ok(vec![S::Store {
            term,
            field,
            elem,
            row,
            value,
            mark,
        }])
    }

    /// A value a field of `kind` can store, as a typed array stores it.
    fn store_value(&mut self, v: Expr, kind: FieldKind) -> R<Expr> {
        match kind {
            FieldKind::Bool if matches!(v.ty, Ty::Bool | Ty::Num(_)) => Ok(v),
            FieldKind::Bool => {
                construct(format!("stores {} in a boolean field", self.ts_name(&v.ty)))
            }
            FieldKind::U64 | FieldKind::I64 => {
                construct("writes a 64-bit field, which holds a BigInt")
            }
            _ if v.ty.is_num() => Ok(v),
            _ => construct(format!("stores {} in a number field", self.ts_name(&v.ty))),
        }
    }

    /// A row argument: the index of a chunk loop.
    fn row(&mut self, e: &'a Expression<'a>, what: &str) -> R<Expr> {
        let r = self.expr(e)?;
        if r.ty != Ty::Num(N::Index) {
            return why(
                Reason::Unsound,
                format!(
                    "indexes `{what}` at {} with a row luna cannot prove is in the chunk",
                    self.at(e.span())
                ),
            );
        }
        Ok(r)
    }

    /// An array field's element: a literal below `count`.
    fn element(&mut self, e: &'a Expression<'a>, count: u32) -> R<u32> {
        match strip(e) {
            Expression::NumericLiteral(n)
                if n.value.fract() == 0.0 && n.value >= 0.0 && n.value < f64::from(count) =>
            {
                Ok(n.value as u32)
            }
            _ => why(
                Reason::Unsound,
                format!(
                    "indexes an array field at {} with an element luna cannot prove",
                    self.at(e.span())
                ),
            ),
        }
    }

    fn args(&self, c: &'a CallExpression<'a>) -> R<Vec<&'a Expression<'a>>> {
        c.arguments
            .iter()
            .map(|a| {
                a.as_expression().ok_or_else(|| Why {
                    reason: Reason::Construct,
                    detail: "spreads arguments".into(),
                })
            })
            .collect()
    }

    /// `chunk.send(ch, record)` or `cx.send(ch, record)`.
    fn send(&mut self, c: &'a CallExpression<'a>) -> R<Vec<S>> {
        let args = self.args(c)?;
        let [ch, rec] = args.as_slice() else {
            return construct("sends with a payload");
        };
        let Some(Obj::Handle {
            layout,
            channel: true,
            cap,
        }) = self.value(ch)?.obj()
        else {
            return construct("sends to something that is not a channel");
        };
        let handle = self.capture_handle(cap, &layout.name)?;
        self.uses(&layout, true);
        let shape = self.layout_shape(&layout);
        let record = self.record_of(rec, shape, Base::Default)?;
        let site = self.site(c.span.start);
        Ok(vec![S::Send {
            site,
            channel: handle,
            record,
        }])
    }

    /// `commands.<op>(…)` other than `spawn`.
    fn command(&mut self, op: &str, c: &'a CallExpression<'a>) -> R<Vec<S>> {
        let args = self.args(c)?;
        let site = self.site(c.span.start);
        let cmd = match (op, args.as_slice()) {
            ("insert", [e, h, rest @ ..]) if rest.len() <= 1 => {
                let entity = self.number(e)?;
                let (layout, handle) = self.component(h)?;
                let shape = self.layout_shape(&layout);
                let record = match rest.first().map(|r| strip(r)) {
                    None => Expr::new(
                        Ty::Rec(shape),
                        E::Record {
                            shape,
                            fields: Vec::new(),
                            base: Base::Default,
                        },
                    ),
                    Some(_) => self.record_of(rest[0], shape, Base::Default)?,
                };
                Cmd::Insert {
                    entity,
                    handle,
                    record,
                }
            }
            ("remove", [e, h]) => {
                let entity = self.number(e)?;
                let (_, handle) = self.component(h)?;
                Cmd::Remove { entity, handle }
            }
            ("despawn", [e]) => Cmd::Despawn(self.number(e)?),
            ("attach", [child, parent]) => {
                let child = self.number(child)?;
                Cmd::Attach {
                    child,
                    parent: self.number(parent)?,
                }
            }
            ("detach", [e]) => Cmd::Detach(self.number(e)?),
            _ => {
                return construct(format!(
                    "calls `commands.{op}` in a way that does not compile"
                ));
            }
        };
        Ok(vec![S::Command { site, cmd }])
    }

    /// A component handle argument: its layout and the capture of its id.
    fn component(&mut self, e: &'a Expression<'a>) -> R<(Layout, String)> {
        let Some(Obj::Handle {
            layout,
            channel: false,
            cap,
        }) = self.value(e)?.obj()
        else {
            return construct("passes something that is not a component where one is needed");
        };
        let handle = self.capture_handle(cap, &layout.name)?;
        self.uses(&layout, false);
        Ok((layout, handle))
    }

    /// Notes that the function uses the component or channel of `layout`.
    fn uses(&mut self, layout: &Layout, channel: bool) {
        if !self
            .handles
            .iter()
            .any(|(l, c)| l == layout && *c == channel)
        {
            self.handles.push((layout.clone(), channel));
        }
    }

    /// The capture of a handle's id.
    fn capture_handle(&mut self, cap: Option<Cap>, name: &str) -> R<String> {
        let Some(cap) = cap else {
            return why(
                Reason::Capture,
                format!("uses the id of `{name}`, which it cannot capture"),
            );
        };
        Ok(self.capture(cap))
    }

    /// Notes that the function's Rust holds the values of `read`'s members.
    fn reads_enum(&mut self, read: crate::ir::Enum) {
        if !self.enums.contains(&read) {
            self.enums.push(read);
        }
    }

    /// Captures `cap`; its Rust field's name.
    fn capture(&mut self, cap: Cap) -> String {
        let rust = ident(&cap.name);
        if !self.caps.contains(&cap) {
            self.caps.push(cap);
        }
        rust
    }

    fn number(&mut self, e: &'a Expression<'a>) -> R<Expr> {
        let v = self.expr(e)?;
        if !v.ty.is_num() {
            return construct(format!(
                "passes {} where a number is needed",
                self.ts_name(&v.ty)
            ));
        }
        Ok(v)
    }

    /// An object literal as a record of `shape`.
    fn record(&mut self, o: &'a ObjectExpression<'a>, shape: usize, base: Base) -> R<Expr> {
        let Shape::Layout { layout, .. } = self.shape(shape).clone() else {
            unreachable!("records written by layout")
        };
        let mut fields = Vec::new();
        for p in &o.properties {
            let ObjectPropertyKind::ObjectProperty(p) = p else {
                return construct("spreads an object (records of known shapes compile later)");
            };
            if p.computed || p.method {
                return construct("builds an object with a computed name or a method");
            }
            let Some(name) = key_name(&p.key) else {
                return construct("builds an object with a computed name");
            };
            let Some(k) = layout.field(&name) else {
                return construct(format!(
                    "writes field `{name}`, which `{}` does not have",
                    layout.name
                ));
            };
            let f = &layout.fields[k];
            let values = if f.count == 1 {
                let v = self.expr(&p.value)?;
                vec![self.store_value(v, f.kind)?]
            } else {
                let Expression::ArrayExpression(a) = strip(&p.value) else {
                    return construct(format!(
                        "writes array field `{name}` from something other than an array literal"
                    ));
                };
                if a.elements.len() != f.count as usize {
                    return construct(format!(
                        "writes {} values to array field `{name}` of {}",
                        a.elements.len(),
                        f.count
                    ));
                }
                let mut vs = Vec::new();
                for el in &a.elements {
                    let Some(el) = el.as_expression() else {
                        return construct("writes an array with holes or spreads");
                    };
                    let v = self.expr(el)?;
                    vs.push(self.store_value(v, f.kind)?);
                }
                vs
            };
            fields.push((k, values));
        }
        Ok(Expr::new(
            Ty::Rec(shape),
            E::Record {
                shape,
                fields,
                base,
            },
        ))
    }

    /// An object literal returned by a handler or helper: a record of values.
    fn value_record(&mut self, o: &'a ObjectExpression<'a>) -> R<Expr> {
        let mut fields = Vec::new();
        let mut values = Vec::new();
        for p in &o.properties {
            let ObjectPropertyKind::ObjectProperty(p) = p else {
                return construct("spreads an object (records of known shapes compile later)");
            };
            let Some(name) = key_name(&p.key).filter(|_| !p.computed && !p.method) else {
                return construct("builds an object with a computed name or a method");
            };
            let v = self.expr(&p.value)?;
            let v = match v.ty.real() {
                Ty::Num(_) => self.convert(v, &Ty::NUM),
                Ty::Bool => v,
                Ty::Arr(el) if matches!(*el, Ty::Num(_) | Ty::Bool) => v,
                _ => {
                    return construct(
                        "returns a record holding a value other than a number, a boolean or an array of them",
                    );
                }
            };
            if fields.iter().any(|(n, _)| *n == name.as_str()) {
                return construct("builds an object with a field twice");
            }
            fields.push((name.to_string(), v.ty.clone()));
            values.push(v);
        }
        let shape = self.value_shape(fields);
        let fields = values
            .into_iter()
            .enumerate()
            .map(|(k, v)| (k, vec![v]))
            .collect();
        Ok(Expr::new(
            Ty::Rec(shape),
            E::Record {
                shape,
                fields,
                base: Base::None,
            },
        ))
    }

    // ---- expressions ----

    fn expr(&mut self, e: &'a Expression<'a>) -> R<Expr> {
        match self.value(e)? {
            V::Val(v) => Ok(v),
            V::Obj(o) => construct(format!("uses {} as a value", obj_name(&o))),
        }
    }

    fn symbol(&self, id: &IdentifierReference) -> Option<SymbolId> {
        let r = id.reference_id.get()?;
        self.file.scoping().get_reference(r).symbol_id()
    }

    fn local(&self, id: &IdentifierReference) -> Option<&Bind> {
        self.env.get(&self.symbol(id)?)
    }

    /// An identifier outside the function: what it is here.
    fn free_ident(&mut self, id: &IdentifierReference) -> R<V> {
        match self.symbol(id) {
            Some(sym) => self.free(self.fun().file, sym, &id.name),
            None => Ok(V::Obj(Obj::Global(id.name.to_string()))),
        }
    }

    /// Binding `sym` of file `file`, declared outside the function, named `name` here.
    fn free(&mut self, file: usize, sym: SymbolId, name: &str) -> R<V> {
        let f = &self.cx.files[file];
        if let Some(start) = f.bound.get(&sym)
            && let Some(&g) = self.cx.by_start.get(&(file, *start))
        {
            return Ok(V::Obj(Obj::Fn(g)));
        }
        let decl = f.semantic.symbol_declaration(sym);
        let parent = f.semantic.nodes().parent_kind(decl.id());
        let cap = |ty: Capture, in_load: Option<u32>| Cap {
            name: name.to_string(),
            file,
            sym,
            ty,
            in_load,
        };
        match (decl.kind(), parent) {
            (AstKind::ImportSpecifier(s), AstKind::ImportDeclaration(d)) => {
                let source = d.source.value.as_str().unwrap_or_default();
                let imported = s.imported.name().to_string();
                self.import(file, source, &imported, cap(Capture::Handle, None))
            }
            (AstKind::ImportDefaultSpecifier(_) | AstKind::ImportNamespaceSpecifier(_), _) => {
                construct(format!("uses `{name}`, a default or namespace import"))
            }
            (AstKind::VariableDeclarator(d), _) => {
                if let Some(k) = self.cell(file, sym, name, false)? {
                    return Ok(V::Val(Expr::new(Ty::NUM, E::Cell(k))));
                }
                if let Some(members) = self.cx.enums.get(&(file, sym)) {
                    let members = members.clone()?;
                    // The host checks the enum's object against these when it links.
                    let name = f.scoping().symbol_name(sym).to_string();
                    let (file, members) = (f.path.clone(), members.clone());
                    self.reads_enum(crate::ir::Enum {
                        file,
                        name,
                        members: members.clone(),
                    });
                    return Ok(V::Obj(Obj::Enum(members)));
                }
                if let Some(what) = f.unfit(sym) {
                    return why(Reason::Capture, format!("captures '{name}', {what}"));
                }
                let in_load = match self.declared_in(file, d.span.start) {
                    None => None,
                    Some(g) if self.cx.funs[g].kind == FunKind::Load => Some(d.span.end),
                    Some(_) => {
                        return why(
                            Reason::Capture,
                            format!(
                                "captures '{name}', a local of the function around it (closures compile later)"
                            ),
                        );
                    }
                };
                let Some(init) = &d.init else {
                    return why(
                        Reason::Capture,
                        format!("captures '{name}', which has no value"),
                    );
                };
                self.initial(file, init, name, |ty| cap(ty, in_load))
            }
            (AstKind::FormalParameter(_), _) => why(
                Reason::Capture,
                format!(
                    "captures '{name}', a parameter of the function around it (closures compile later)"
                ),
            ),
            _ => why(
                Reason::Capture,
                format!("captures '{name}', which luna cannot type"),
            ),
        }
    }

    /// The innermost keyed function of `file` around `offset`.
    fn declared_in(&self, file: usize, offset: u32) -> Option<usize> {
        let funs = self.cx.funs.iter().enumerate();
        funs.filter(|(_, g)| g.file == file && g.start <= offset && offset < g.end)
            .max_by_key(|(_, g)| g.start)
            .map(|(i, _)| i)
    }

    /// What a binding initialised to `init` in `file` is: a handle, a wrapper or a captured
    /// value.
    fn initial(
        &mut self,
        file: usize,
        init: &'a Expression<'a>,
        name: &str,
        cap: impl Fn(Capture) -> Cap,
    ) -> R<V> {
        let value = |v: f64| Ok(V::Val(Expr::new(Expr::num(v).ty, E::Cap(ident(name)))));
        match strip(init) {
            Expression::NumericLiteral(n) => {
                self.capture(cap(Capture::Num));
                value(n.value)
            }
            Expression::UnaryExpression(u)
                if u.operator == UnaryOperator::UnaryNegation
                    && matches!(strip(&u.argument), Expression::NumericLiteral(_)) =>
            {
                self.capture(cap(Capture::Num));
                Ok(V::Val(Expr::new(Ty::NUM, E::Cap(ident(name)))))
            }
            Expression::BooleanLiteral(_) => {
                self.capture(cap(Capture::Bool));
                Ok(V::Val(Expr::new(Ty::Bool, E::Cap(ident(name)))))
            }
            Expression::CallExpression(c) => {
                let callee = self.luna_call(file, &c.callee);
                let arg = |k: usize| c.arguments.get(k).and_then(Argument::as_expression);
                match callee.as_deref() {
                    Some("component") | Some("channel") => {
                        let channel = callee.as_deref() == Some("channel");
                        let layout = self.literal_layout(file, c)?;
                        Ok(V::Obj(Obj::Handle {
                            layout,
                            channel,
                            cap: Some(cap(Capture::Handle)),
                        }))
                    }
                    Some("singleton") => {
                        self.capture(cap(Capture::Entity));
                        Ok(V::Val(Expr::new(Ty::NUM, E::Cap(ident(name)))))
                    }
                    // A symbol is the number the Registry gave its name.
                    Some("symbol") => {
                        self.capture(cap(Capture::Num));
                        Ok(V::Val(Expr::new(Ty::NUM, E::Cap(ident(name)))))
                    }
                    Some("api.use") => {
                        let table = match arg(0).map(strip) {
                            Some(Expression::StringLiteral(s)) => {
                                let t = s.value.as_str().unwrap_or_default();
                                self.cx.tables.iter().position(|x| x.name == t)
                            }
                            Some(Expression::Identifier(id)) => {
                                let sym = id.reference_id.get().and_then(|r| {
                                    self.cx.files[file].scoping().get_reference(r).symbol_id()
                                });
                                match sym.map(|s| self.free(file, s, &id.name)) {
                                    Some(Ok(V::Obj(Obj::Table(t)))) => Some(t),
                                    _ => None,
                                }
                            }
                            _ => None,
                        };
                        let Some(table) = table else {
                            return why(
                                Reason::Capture,
                                format!("captures '{name}', a table luna has no description of"),
                            );
                        };
                        Ok(V::Obj(Obj::Api {
                            cap: cap(Capture::Handle),
                            table,
                        }))
                    }
                    _ => why(
                        Reason::Capture,
                        format!("captures '{name}', which luna cannot type"),
                    ),
                }
            }
            init => {
                // What the binding holds, when its initialiser says.
                let what = match init {
                    Expression::StringLiteral(_) | Expression::TemplateLiteral(_) => "a string",
                    Expression::ArrayExpression(_) => "an array",
                    Expression::ObjectExpression(_) => "an object",
                    Expression::ArrowFunctionExpression(_) | Expression::FunctionExpression(_) => {
                        "a function luna has no key for"
                    }
                    Expression::NewExpression(_) => "an object",
                    _ => "which luna cannot type",
                };
                why(Reason::Capture, format!("captures '{name}', {what}"))
            }
        }
    }

    /// The `luna` function `callee` names in `file`: `component`, `api.use`, …
    fn luna_call(&mut self, file: usize, callee: &Expression) -> Option<String> {
        let resolve = |id: &IdentifierReference| {
            let r = id.reference_id.get()?;
            let sym = self.cx.files[file].scoping().get_reference(r).symbol_id()?;
            let f = &self.cx.files[file];
            let decl = f.semantic.symbol_declaration(sym);
            match (decl.kind(), f.semantic.nodes().parent_kind(decl.id())) {
                (AstKind::ImportSpecifier(s), AstKind::ImportDeclaration(d))
                    if d.source.value.as_str() == Some("luna") =>
                {
                    Some(s.imported.name().to_string())
                }
                _ => None,
            }
        };
        match callee {
            Expression::Identifier(id) => resolve(id),
            Expression::StaticMemberExpression(m) => match &m.object {
                Expression::Identifier(o) if resolve(o).as_deref() == Some("api") => {
                    Some(format!("api.{}", m.property.name))
                }
                _ => None,
            },
            _ => None,
        }
    }

    /// The layout of a `component(name, fields, opts?)` or `channel(…)` literal.
    fn literal_layout(&mut self, file: usize, c: &'a CallExpression<'a>) -> R<Layout> {
        let arg = |k: usize| {
            c.arguments
                .get(k)
                .and_then(Argument::as_expression)
                .map(strip)
        };
        let (Some(Expression::StringLiteral(name)), Some(Expression::ObjectExpression(o))) =
            (arg(0), arg(1))
        else {
            return construct("uses a component or channel declared without literals");
        };
        let mut fields = Vec::new();
        for p in &o.properties {
            let ObjectPropertyKind::ObjectProperty(p) = p else {
                return construct("uses a layout with spread fields");
            };
            let Some(field) = key_name(&p.key) else {
                return construct("uses a layout with computed fields");
            };
            let (kind, count) = self.field_type(file, &p.value)?;
            fields.push((field.to_string(), kind, count));
        }
        let default = match arg(2) {
            Some(Expression::ObjectExpression(opts)) => {
                let d = opts.properties.iter().find_map(|p| match p {
                    ObjectPropertyKind::ObjectProperty(p)
                        if key_name(&p.key).as_deref() == Some("default") =>
                    {
                        Some(&p.value)
                    }
                    _ => None,
                });
                match d {
                    Some(d) => Some(json_literal(d).ok_or_else(|| Why {
                        reason: Reason::Construct,
                        detail: "uses a layout whose default is not a literal".into(),
                    })?),
                    None => None,
                }
            }
            _ => None,
        };
        let name = name.value.as_str().unwrap_or_default();
        Ok(Layout::literal(name, &fields, default))
    }

    /// A field type expression: `u32`, `array(f32, 3)`, `hint(t, …)`.
    fn field_type(&mut self, file: usize, e: &'a Expression<'a>) -> R<(FieldKind, u32)> {
        match strip(e) {
            Expression::Identifier(id) => {
                let r = id.reference_id.get();
                let sym =
                    r.and_then(|r| self.cx.files[file].scoping().get_reference(r).symbol_id());
                let luna = sym.map(|s| {
                    let f = &self.cx.files[file];
                    let decl = f.semantic.symbol_declaration(s);
                    match (decl.kind(), f.semantic.nodes().parent_kind(decl.id())) {
                        (AstKind::ImportSpecifier(s), AstKind::ImportDeclaration(d))
                            if d.source.value.as_str() == Some("luna") =>
                        {
                            Some(s.imported.name().to_string())
                        }
                        _ => None,
                    }
                });
                match luna.flatten().as_deref().and_then(FieldKind::parse) {
                    Some(k) => Ok((k, 1)),
                    None => construct(format!("uses a layout with field type `{}`", id.name)),
                }
            }
            Expression::CallExpression(c) => {
                let name = self.luna_call(file, &c.callee);
                let arg = |k: usize| c.arguments.get(k).and_then(Argument::as_expression);
                match (name.as_deref(), arg(0), arg(1).map(strip)) {
                    (Some("array"), Some(t), Some(Expression::NumericLiteral(n))) => {
                        let (k, _) = self.field_type(file, t)?;
                        Ok((k, n.value as u32))
                    }
                    (Some("hint"), Some(t), _) => self.field_type(file, t),
                    _ => construct("uses a layout with a computed field type"),
                }
            }
            _ => construct("uses a layout with a computed field type"),
        }
    }

    /// Imported name `imported` from `source` in `file`.
    fn import(&mut self, file: usize, source: &str, imported: &str, cap: Cap) -> R<V> {
        if source == "luna" {
            return Ok(V::Obj(Obj::Luna(imported.to_string())));
        }
        if source.starts_with("./") || source.starts_with("../") {
            let from = &self.cx.files[file].path;
            let Some(target) = resolve(
                &self
                    .cx
                    .files
                    .iter()
                    .map(|f| f.path.as_str())
                    .collect::<Vec<_>>(),
                from,
                source,
            ) else {
                return construct(format!("imports `{source}`, which luna does not have"));
            };
            let j = self
                .cx
                .files
                .iter()
                .position(|f| f.path == target)
                .expect("resolved");
            let other = &self.cx.files[j];
            // Only a binding the file declares and exports is the import's: a name it passes
            // on from another file is that file's, whatever this one declares under it.
            let Some(local) = other.exports.get(imported).cloned() else {
                return construct(format!(
                    "imports `{imported}`, which `{target}` does not export from its own top \
                     level (a name a file exports from another is not followed)"
                ));
            };
            let root = other.scoping().root_scope_id();
            let Some(sym) = other.scoping().get_binding(root, local.as_str().into()) else {
                return construct(format!(
                    "imports `{imported}`, which `{target}` does not declare at its top level"
                ));
            };
            // A function or handle resolves to the other file's; a value is captured here, by
            // the name this file imports it as.
            return match self.free(j, sym, &local)? {
                V::Obj(Obj::Handle {
                    layout, channel, ..
                }) => Ok(V::Obj(Obj::Handle {
                    layout,
                    channel,
                    cap: Some(cap),
                })),
                V::Obj(Obj::Api { table, .. }) => Ok(V::Obj(Obj::Api { cap, table })),
                V::Obj(o) => Ok(V::Obj(o)),
                V::Val(v) => {
                    // The other file's capture is replaced by this file's binding.
                    self.caps.retain(|c| !(c.file == j && c.sym == sym));
                    let ty = match v.ty {
                        Ty::Bool => Capture::Bool,
                        _ => Capture::Num,
                    };
                    let rust = self.capture(Cap { ty, ..cap });
                    Ok(V::Val(Expr::new(v.ty, E::Cap(rust))))
                }
            };
        }
        let Some(contract) = self.cx.contracts.iter().find(|c| c.module == source) else {
            return construct(format!(
                "imports `{source}`, whose contract luna does not have"
            ));
        };
        let find = |list: &[(String, Value)]| {
            list.iter()
                .find(|(n, _)| n == imported)
                .map(|(_, d)| d.clone())
        };
        if let Some(d) = find(&contract.components) {
            let layout = Layout::from_json(&d).ok_or_else(|| Why {
                reason: Reason::Construct,
                detail: format!("imports `{imported}`, whose layout luna cannot read"),
            })?;
            return Ok(V::Obj(Obj::Handle {
                layout,
                channel: false,
                cap: Some(cap),
            }));
        }
        if let Some(d) = find(&contract.channels) {
            let record = d.get("record").unwrap_or(&d);
            let layout = Layout::from_json(record).ok_or_else(|| Why {
                reason: Reason::Construct,
                detail: format!("imports `{imported}`, whose layout luna cannot read"),
            })?;
            return Ok(V::Obj(Obj::Handle {
                layout,
                channel: true,
                cap: Some(cap),
            }));
        }
        let mut rust = self.cx.rust.iter();
        if let Some(k) = rust.position(|(m, f)| *m == source && f.name == imported) {
            return Ok(V::Obj(Obj::Rust(k)));
        }
        if let Some(d) = find(&contract.apis) {
            let name = d["api"]["name"].as_str().unwrap_or_default();
            if let Some(t) = self.cx.tables.iter().position(|t| t.name == name) {
                return Ok(V::Obj(Obj::Table(t)));
            }
        }
        construct(format!(
            "imports `{imported}` from `{source}`, which luna cannot type"
        ))
    }

    fn value(&mut self, e: &'a Expression<'a>) -> R<V> {
        let mut v = self.nest(|fx| fx.value_inside(e))?;
        // A type learned since the value's was written is the value's now.
        if let V::Val(x) = &mut v {
            x.ty = x.ty.real();
        }
        Ok(v)
    }

    fn value_inside(&mut self, e: &'a Expression<'a>) -> R<V> {
        Ok(match e {
            Expression::ParenthesizedExpression(p) => return self.value(&p.expression),
            Expression::NumericLiteral(n) => V::Val(Expr::num(n.value)),
            Expression::BooleanLiteral(b) => V::Val(Expr::new(Ty::Bool, E::Bool(b.value))),
            Expression::Identifier(id) => return self.identifier(id),
            Expression::StaticMemberExpression(m) => return self.member(m, false),
            Expression::ChainExpression(c) => match &c.expression {
                ChainElement::StaticMemberExpression(m) if m.optional => {
                    return self.member(m, true);
                }
                _ => return construct("uses optional chaining beyond one field"),
            },
            Expression::TSNonNullExpression(n) => return self.non_null(&n.expression, n.span),
            Expression::TSAsExpression(a) => {
                return self.cast(&a.expression, &a.type_annotation, a.span);
            }
            Expression::TSTypeAssertion(a) => {
                return self.cast(&a.expression, &a.type_annotation, a.span);
            }
            Expression::TSSatisfiesExpression(s) => return self.value(&s.expression),
            e if void_0(e) => V::Val(Expr::new(Ty::Void, E::Undefined)),
            Expression::UnaryExpression(u) => V::Val(self.unary(u)?),
            Expression::BinaryExpression(b) => V::Val(self.binary_expr(b)?),
            Expression::LogicalExpression(l) => V::Val(self.logical(l)?),
            Expression::ConditionalExpression(c) => {
                if let Some(v) = self.written_out(c)? {
                    return Ok(V::Val(v));
                }
                let test = self.expr(&c.test)?;
                let test = self.truthy(test)?;
                let a = self.expr(&c.consequent)?;
                let b = self.expr(&c.alternate)?;
                let Some(ty) = self.meet(&a.ty, &b.ty)? else {
                    return construct("chooses between values of different types");
                };
                let (a, b) = (self.convert(a, &ty), self.convert(b, &ty));
                V::Val(Expr::new(
                    ty,
                    E::Cond(Box::new(test), Box::new(a), Box::new(b)),
                ))
            }
            Expression::CallExpression(c) => match self.view(c)? {
                Some(term) => V::Obj(Obj::View(term)),
                None => V::Val(self.call(c, true)?),
            },
            Expression::ArrayExpression(a) => V::Val(self.array(a)?),
            Expression::ObjectExpression(o) => V::Val(self.object(o)?),
            Expression::StringLiteral(_) | Expression::TemplateLiteral(_) => {
                return construct("uses a string outside a message (strings compile later)");
            }
            Expression::NewExpression(n) => V::Val(self.new_object(n)?),
            Expression::ArrowFunctionExpression(_) | Expression::FunctionExpression(_) => {
                return construct("declares a function inside it (closures compile later)");
            }
            Expression::AssignmentExpression(_) | Expression::UpdateExpression(_) => {
                return construct("assigns inside an expression");
            }
            Expression::ThisExpression(_) => return construct("uses `this`"),
            Expression::Super(_) => return construct("uses `super`"),
            Expression::NullLiteral(_) => return construct("uses `null`"),
            Expression::AwaitExpression(_) => return construct("is async"),
            Expression::ComputedMemberExpression(c) => V::Val(self.index(c)?),
            _ => return construct("uses an expression that does not compile"),
        })
    }

    fn identifier(&mut self, id: &'a IdentifierReference<'a>) -> R<V> {
        if let Some(sym) = self.symbol(id) {
            if let Some(b) = self.env.get(&sym) {
                return Ok(match b {
                    Bind::Val { rust, ty, .. } => {
                        V::Val(Expr::new(ty.clone(), E::Local(rust.clone())))
                    }
                    Bind::Obj(o) => V::Obj(o.clone()),
                });
            }
            if self.unset.contains(&sym) {
                return unset(&id.name);
            }
            let fun = self.fun();
            let declared = self.file.scoping().symbol_span(sym).start;
            if self.file.bound.get(&sym) == Some(&fun.start) {
                return calls_itself();
            }
            if fun.start <= declared && declared < fun.end {
                let flags = self.file.scoping().symbol_flags(sym);
                return construct(if flags.is_function_scoped_declaration() {
                    format!("reads `{}` before its `var`", id.name)
                } else {
                    format!("uses `{}` before it is declared", id.name)
                });
            }
            return self.free_ident(id);
        }
        Ok(match id.name.as_str() {
            "undefined" => V::Val(Expr::new(Ty::Void, E::Undefined)),
            "Infinity" => V::Val(Expr::num(f64::INFINITY)),
            "NaN" => V::Val(Expr::num(f64::NAN)),
            name => V::Obj(Obj::Global(name.to_string())),
        })
    }

    fn member(&mut self, m: &'a StaticMemberExpression<'a>, optional: bool) -> R<V> {
        let p = m.property.name.as_str();
        let object = self.value(&m.object)?;
        let o = match object {
            V::Val(v) => return self.field_of(v, p, optional, m.span).map(V::Val),
            V::Obj(o) => o,
        };
        if optional {
            return construct("uses optional chaining on a luna object");
        }
        let num = |v: f64| Ok(V::Val(Expr::new(Ty::NUM, E::Num(v))));
        match (&o, p) {
            (Obj::Enum(members), _) => match members.iter().rev().find(|(n, _)| n == p) {
                Some((_, v)) => Ok(V::Val(Expr::num(*v))),
                None => construct(format!("reads `.{p}`, which its enum does not have")),
            },
            (Obj::Chunk, "len") => Ok(V::Val(Expr::new(Ty::Num(N::Int53(4294967296.0)), E::Len))),
            (Obj::Chunk, "dt") => {
                self.clock();
                Ok(V::Val(Expr::new(Ty::NUM, E::Dt)))
            }
            (Obj::Chunk, "step") => {
                self.clock();
                Ok(V::Val(Expr::new(Ty::NUM, E::Step)))
            }
            (Obj::Chunk, "commands") => Ok(V::Obj(Obj::Commands)),
            (Obj::Events { rust, .. }, _) => self.events_member(rust, p).map(V::Val),
            (Obj::Cx(_), "registry") => Ok(V::Obj(Obj::Registry)),
            (Obj::Cx(CxKind::Capability), "commands") => Ok(V::Obj(Obj::Commands)),
            (Obj::Cx(CxKind::Api { exclusive: true }), "commands") => Ok(V::Obj(Obj::Commands)),
            (Obj::Cx(CxKind::Api { exclusive: false }), "commands") => why(
                Reason::Unsound,
                format!(
                    "uses `cx.commands` at {}, which a `chunk` entry does not have",
                    self.at(m.span)
                ),
            ),
            (Obj::Global(g), _) if g == "Math" => match p {
                "PI" => num(std::f64::consts::PI),
                "E" => num(std::f64::consts::E),
                "LN2" => num(std::f64::consts::LN_2),
                "LN10" => num(std::f64::consts::LN_10),
                "LOG2E" => num(std::f64::consts::LOG2_E),
                "LOG10E" => num(std::f64::consts::LOG10_E),
                "SQRT1_2" => num(std::f64::consts::FRAC_1_SQRT_2),
                "SQRT2" => num(std::f64::consts::SQRT_2),
                _ => construct(format!("reads `Math.{p}`")),
            },
            (Obj::Global(g), _) if g == "Number" => match p {
                "MAX_SAFE_INTEGER" => num(P53 - 1.0),
                "MIN_SAFE_INTEGER" => num(1.0 - P53),
                "EPSILON" => num(f64::EPSILON),
                "MAX_VALUE" => num(f64::MAX),
                "MIN_VALUE" => num(5e-324),
                "POSITIVE_INFINITY" => num(f64::INFINITY),
                "NEGATIVE_INFINITY" => num(f64::NEG_INFINITY),
                "NaN" => num(f64::NAN),
                _ => construct(format!("reads `Number.{p}`")),
            },
            _ => construct(format!("reads `.{p}` of {}", obj_name(&o))),
        }
    }

    /// Notes that the function reads the chunk's clock.
    fn clock(&mut self) {
        if self.time.is_none() {
            let start = self.fun().start;
            self.time = Some(self.site(start));
        }
    }

    /// Field `p` of value `v`.
    fn field_of(&mut self, v: Expr, p: &str, optional: bool, span: Span) -> R<Expr> {
        if let Some(e) = self.heap_property(&v, p) {
            return Ok(e);
        }
        match (&v.ty, optional) {
            (Ty::Rec(s) | Ty::Obj(s), false) => {
                let Some(k) = self.shape(*s).names().iter().position(|n| *n == p) else {
                    return construct(format!(
                        "reads `.{p}`, which `{}` does not have",
                        self.record_name(*s)
                    ));
                };
                self.field(v, k)
            }
            (Ty::Opt(inner), true) => {
                let (Ty::Rec(s) | Ty::Obj(s)) = **inner else {
                    return construct("reads a field of a value that is not a record");
                };
                let Some(k) = self.shape(s).names().iter().position(|n| *n == p) else {
                    return construct(format!(
                        "reads `.{p}`, which `{}` does not have",
                        self.record_name(s)
                    ));
                };
                let probe = Expr::new(*inner.clone(), E::Undefined);
                let ty = self.field(probe, k)?.ty;
                Ok(Expr::new(
                    Ty::Opt(Box::new(ty)),
                    E::OptField(Box::new(v), k),
                ))
            }
            (Ty::Rec(s) | Ty::Obj(s), true) => {
                let Some(k) = self.shape(*s).names().iter().position(|n| *n == p) else {
                    return construct(format!(
                        "reads `.{p}`, which `{}` does not have",
                        self.record_name(*s)
                    ));
                };
                self.field(v, k)
            }
            (Ty::Opt(_), false) => why(
                Reason::Unsound,
                format!(
                    "reads `.{p}` at {} of a value that may be undefined",
                    self.at(span)
                ),
            ),
            _ => construct(format!("reads `.{p}` of {}", self.ts_name(&v.ty))),
        }
    }

    /// Field `k` of record `v`, read as JavaScript reads it.
    fn field(&mut self, v: Expr, k: usize) -> R<Expr> {
        let (Ty::Rec(s) | Ty::Obj(s)) = v.ty else {
            unreachable!("a record")
        };
        let ty = match self.shape(s) {
            Shape::Value { fields, .. } | Shape::Object { fields, .. } => fields[k].1.clone(),
            Shape::Layout { layout, .. } => {
                let f = &layout.fields[k];
                let ty = read_type(f.kind).ok_or_else(|| Why {
                    reason: Reason::Construct,
                    detail: format!("reads 64-bit field `{}`, which holds a BigInt", f.name),
                })?;
                if f.count != 1 {
                    // The array a script reads from the record: made anew here, so only for
                    // a read.
                    let ty = Ty::Arr(Box::new(ty.stored()));
                    return Ok(Expr::new(ty, E::FieldArray(Box::new(v), k)));
                }
                ty
            }
        };
        Ok(Expr::new(ty, E::Field(Box::new(v), k)))
    }

    fn non_null(&mut self, inner: &'a Expression<'a>, span: Span) -> R<V> {
        // `cx.commands!` in an exclusive entry: luna's declarations prove it.
        if let Expression::StaticMemberExpression(m) = strip(inner)
            && m.property.name == "commands"
            && let V::Obj(Obj::Cx(CxKind::Api { exclusive: true })) = self.value(&m.object)?
        {
            return Ok(V::Obj(Obj::Commands));
        }
        match self.value(inner) {
            Ok(V::Val(v)) if !matches!(v.ty, Ty::Opt(_)) => Ok(V::Val(v)),
            Ok(V::Obj(o)) => Ok(V::Obj(o)),
            _ => why(
                Reason::Unsound,
                format!("asserts non-null with '!' at {}", self.at(span)),
            ),
        }
    }

    fn cast(&mut self, inner: &'a Expression<'a>, t: &TSType<'a>, span: Span) -> R<V> {
        let unsound = |fx: &Self| {
            why(
                Reason::Unsound,
                format!("casts with 'as' at {}", fx.at(span)),
            )
        };
        if matches!(t, TSType::TSAnyKeyword(_) | TSType::TSUnknownKeyword(_)) {
            return unsound(self);
        }
        if let TSType::TSTypeReference(r) = t
            && matches!(&r.type_name, TSTypeName::IdentifierReference(id) if id.name == "const")
        {
            return self.value(inner);
        }
        match self.value(inner)? {
            V::Val(v) if self.agrees(t, &v.ty) == Some(true) => Ok(V::Val(v)),
            _ => unsound(self),
        }
    }

    fn unary(&mut self, u: &'a UnaryExpression<'a>) -> R<Expr> {
        let v = self.expr(&u.argument)?;
        match u.operator {
            UnaryOperator::UnaryNegation if v.ty.is_num() => {
                let ty = match v.ty {
                    Ty::Num(N::Int53(b)) => Ty::Num(N::Int53(b)),
                    Ty::Num(N::Index) => Ty::Num(N::Int53(4294967296.0)),
                    _ => Ty::NUM,
                };
                Ok(Expr::new(ty, E::Neg(Box::new(v))))
            }
            UnaryOperator::UnaryPlus if v.ty.is_num() => Ok(v),
            UnaryOperator::LogicalNot => {
                let t = self.truthy(v)?;
                Ok(Expr::new(Ty::Bool, E::Not(Box::new(t))))
            }
            UnaryOperator::BitwiseNot if v.ty.is_num() => {
                Ok(Expr::new(Ty::Num(N::I32), E::BitNot(Box::new(v))))
            }
            _ => construct(format!(
                "uses `{}` on {}",
                u.operator.as_str(),
                self.ts_name(&v.ty)
            )),
        }
    }

    /// Whether `v` is truthy.
    fn truthy(&mut self, v: Expr) -> R<Expr> {
        match &v.ty {
            Ty::Bool => Ok(v),
            Ty::Num(_) => Ok(Expr::new(Ty::Bool, E::Truthy(Box::new(v)))),
            Ty::Opt(inner) if matches!(**inner, Ty::Rec(_)) || inner.heap() => {
                let none = Expr::new(Ty::Bool, E::IsNone(Box::new(v)));
                Ok(Expr::new(Ty::Bool, E::Not(Box::new(none))))
            }
            _ => construct(format!("tests whether {} is truthy", self.ts_name(&v.ty))),
        }
    }

    fn binary_expr(&mut self, b: &'a BinaryExpression<'a>) -> R<Expr> {
        let eq = matches!(
            b.operator,
            BinaryOperator::StrictEquality
                | BinaryOperator::StrictInequality
                | BinaryOperator::Equality
                | BinaryOperator::Inequality
        );
        // `x === undefined` of an optional value.
        if eq {
            let undefined = |e: &Expression| {
                void_0(e)
                    || matches!(strip(e), Expression::Identifier(id) if id.name == "undefined" && id.reference_id.get().and_then(|r| self.file.scoping().get_reference(r).symbol_id()).is_none())
            };
            let other = if undefined(&b.right) {
                Some(&b.left)
            } else if undefined(&b.left) {
                Some(&b.right)
            } else {
                None
            };
            if let Some(other) = other {
                let v = self.expr(other)?;
                if !matches!(v.ty, Ty::Opt(_)) {
                    return construct("compares a value that is never undefined with undefined");
                }
                let none = Expr::new(Ty::Bool, E::IsNone(Box::new(v)));
                let ne = matches!(
                    b.operator,
                    BinaryOperator::StrictInequality | BinaryOperator::Inequality
                );
                return Ok(if ne {
                    Expr::new(Ty::Bool, E::Not(Box::new(none)))
                } else {
                    none
                });
            }
        }
        let l = self.expr(&b.left)?;
        let r = self.expr(&b.right)?;
        self.binary(b.operator, l, r)
    }

    fn binary(&mut self, op: BinaryOperator, l: Expr, r: Expr) -> R<Expr> {
        use BinaryOperator as B;
        let cmp = |c: Cmp| {
            Ok(Expr::new(
                Ty::Bool,
                E::Cmp(c, Box::new(l.clone()), Box::new(r.clone())),
            ))
        };
        let nums = l.ty.is_num() && r.ty.is_num();
        let bools = l.ty == Ty::Bool && r.ty == Ty::Bool;
        match op {
            B::StrictEquality | B::Equality if nums || bools => cmp(Cmp::Eq),
            B::StrictInequality | B::Inequality if nums || bools => cmp(Cmp::Ne),
            B::LessThan if nums => cmp(Cmp::Lt),
            B::LessEqualThan if nums => cmp(Cmp::Le),
            B::GreaterThan if nums => cmp(Cmp::Gt),
            B::GreaterEqualThan if nums => cmp(Cmp::Ge),
            B::Addition | B::Subtraction | B::Multiplication | B::Division | B::Remainder
                if nums =>
            {
                let a = match op {
                    B::Addition => Arith::Add,
                    B::Subtraction => Arith::Sub,
                    B::Multiplication => Arith::Mul,
                    B::Division => Arith::Div,
                    _ => Arith::Rem,
                };
                let bound = |t: &Ty| match t {
                    Ty::Num(N::Int53(b)) => Some(*b),
                    Ty::Num(N::Index) => Some(4294967296.0),
                    Ty::Num(N::I32) => Some(2147483648.0),
                    Ty::Num(N::U32) => Some(4294967295.0),
                    _ => None,
                };
                let ty = match (a, bound(&l.ty), bound(&r.ty)) {
                    (Arith::Add | Arith::Sub, Some(x), Some(y)) if x + y < P53 => {
                        Ty::Num(N::Int53(x + y))
                    }
                    (Arith::Mul, Some(x), Some(y)) if x * y < P53 => Ty::Num(N::Int53(x * y)),
                    _ => Ty::NUM,
                };
                Ok(Expr::new(ty, E::Arith(a, Box::new(l), Box::new(r))))
            }
            B::Exponential if nums => Ok(Expr::new(Ty::NUM, E::Math("pow", vec![l, r]))),
            B::BitwiseOR
            | B::BitwiseAnd
            | B::BitwiseXOR
            | B::ShiftLeft
            | B::ShiftRight
            | B::ShiftRightZeroFill
                if nums =>
            {
                let (bits, ty) = match op {
                    B::BitwiseOR => (Bits::Or, N::I32),
                    B::BitwiseAnd => (Bits::And, N::I32),
                    B::BitwiseXOR => (Bits::Xor, N::I32),
                    B::ShiftLeft => (Bits::Shl, N::I32),
                    B::ShiftRight => (Bits::Shr, N::I32),
                    _ => (Bits::UShr, N::U32),
                };
                Ok(Expr::new(
                    Ty::Num(ty),
                    E::Bits(bits, Box::new(l), Box::new(r)),
                ))
            }
            B::Addition if !nums => construct("builds a string with + (strings compile later)"),
            _ => construct(format!(
                "uses `{}` on {} and {}",
                op.as_str(),
                self.ts_name(&l.ty),
                self.ts_name(&r.ty)
            )),
        }
    }

    fn logical(&mut self, l: &'a LogicalExpression<'a>) -> R<Expr> {
        let a = self.expr(&l.left)?;
        if l.operator == LogicalOperator::Coalesce {
            return self.coalesce(a, &l.right);
        }
        let b = self.expr(&l.right)?;
        let and = l.operator == LogicalOperator::And;
        match (&a.ty, &b.ty) {
            (Ty::Bool, Ty::Bool) => {
                Ok(Expr::new(Ty::Bool, E::Logic(and, Box::new(a), Box::new(b))))
            }
            (Ty::Num(_), Ty::Num(_)) => {
                let (a, b) = (self.convert(a, &Ty::NUM), self.convert(b, &Ty::NUM));
                Ok(Expr::new(Ty::NUM, E::Pick(!and, Box::new(a), Box::new(b))))
            }
            _ => construct(format!(
                "uses `{}` on {} and {}",
                l.operator.as_str(),
                self.ts_name(&a.ty),
                self.ts_name(&b.ty)
            )),
        }
    }

    /// `a ?? right`.
    fn coalesce(&mut self, a: Expr, right: &'a Expression<'a>) -> R<Expr> {
        let Ty::Opt(inner) = a.ty.clone() else {
            // Never undefined: the right side never runs.
            return Ok(a);
        };
        let b = self.expr(right)?;
        // `a ?? b` of two optional values is optional.
        let (other, optional) = match b.ty.real() {
            Ty::Opt(t) => (*t, true),
            t => (t, false),
        };
        let Some(ty) = self.meet(&inner, &other)? else {
            return construct("defaults with `??` to a value of another type");
        };
        let opt = Ty::Opt(Box::new(ty.clone()));
        let a = self.convert(a, &opt);
        let ty = if optional { opt } else { ty };
        let b = self.convert(b, &ty);
        Ok(Expr::new(ty, E::Coalesce(Box::new(a), Box::new(b))))
    }

    /// A `?.` or `??` as tools write it out for targets that lack the operators:
    /// `x == null ? void 0 : x.f` is `x?.f` and `x != null ? x : d` is `x ?? d`, where `tsc`
    /// tests `x === null || x === void 0`, and `x` is a variable or a temporary the test
    /// assigns, `(_a = e)`. `None` for any other conditional.
    fn written_out(&mut self, c: &'a ConditionalExpression<'a>) -> R<Option<Expr>> {
        let null = |e: &Expression| matches!(strip(e), Expression::NullLiteral(_));
        // The operand compared with `null` or `void 0` by `op`.
        let compared = |e: &'a Expression<'a>, op: BinaryOperator, with_null: bool| match strip(e) {
            Expression::BinaryExpression(b)
                if b.operator == op
                    && if with_null {
                        null(&b.right)
                    } else {
                        void_0(&b.right)
                    } =>
            {
                Some(&b.left)
            }
            _ => None,
        };
        use BinaryOperator as B;
        let both = |l: &'a LogicalExpression<'a>, op: B| {
            Some((
                compared(&l.left, op, true)?,
                Some(compared(&l.right, op, false)?),
            ))
        };
        let tested = match strip(&c.test) {
            Expression::LogicalExpression(l) if l.operator == LogicalOperator::Or => {
                both(l, B::StrictEquality).map(|t| (t, true))
            }
            Expression::LogicalExpression(l) if l.operator == LogicalOperator::And => {
                both(l, B::StrictInequality).map(|t| (t, false))
            }
            test => (compared(test, B::Equality, true).map(|x| ((x, None), true)))
                .or_else(|| compared(test, B::Inequality, true).map(|x| ((x, None), false))),
        };
        let Some(((first, again), nullish)) = tested else {
            return Ok(None);
        };
        // The variable tested, and the value a temporary is given first.
        let (id, given) = match strip(first) {
            Expression::Identifier(id) => (self.symbol(id), None),
            Expression::AssignmentExpression(a) if a.operator == AssignmentOperator::Assign => {
                match &a.left {
                    AssignmentTarget::AssignmentTargetIdentifier(id) => {
                        let sym = self.symbol(id).filter(|s| self.unset.contains(s));
                        (sym, Some(&a.right))
                    }
                    _ => (None, None),
                }
            }
            _ => (None, None),
        };
        let is = |e: &Expression| matches!(strip(e), Expression::Identifier(x) if id.is_some() && self.symbol(x) == id);
        if !again.is_none_or(is) {
            return Ok(None);
        }
        // `x?.f` reads `f` of the variable; `x ?? d` gives the variable.
        let field = match strip(&c.alternate) {
            Expression::StaticMemberExpression(m) if !m.optional && is(&m.object) => Some(m),
            _ => None,
        };
        let undefined = |e: &Expression| {
            void_0(e)
                || matches!(strip(e), Expression::Identifier(x) if x.name == "undefined" && self.symbol(x).is_none())
        };
        let chain = nullish && undefined(&c.consequent) && field.is_some();
        if !chain && (nullish || !is(&c.consequent)) {
            return Ok(None);
        }
        let v = self.expr(given.unwrap_or(first))?;
        Ok(Some(match field {
            Some(m) if chain => self.field_of(v, m.property.name.as_str(), true, m.span)?,
            _ => self.coalesce(v, &c.alternate)?,
        }))
    }

    // ---- calls ----

    /// A call in an expression; `used` when its value is.
    fn call(&mut self, c: &'a CallExpression<'a>, used: bool) -> R<Expr> {
        if c.optional {
            return construct("calls optionally");
        }
        if let Some(e) = self.filled(c)? {
            return Ok(e);
        }
        let args = self.args(c)?;
        match &c.callee {
            Expression::Identifier(id) => match self.identifier(id)? {
                V::Obj(Obj::Fn(g)) => self.call_function(g, &args, used, c.span),
                V::Obj(Obj::Rust(k)) => self.call_rust(k, &args),
                V::Obj(Obj::Luna(name)) => construct(format!("calls `{name}`")),
                V::Obj(Obj::Global(name)) => construct(format!("calls `{name}`")),
                _ => construct(format!(
                    "calls `{}`, which is not a module function",
                    id.name
                )),
            },
            Expression::StaticMemberExpression(m) => {
                let p = m.property.name.as_str();
                match self.value(&m.object)? {
                    V::Obj(Obj::Global(g)) if g == "Math" => self.math(p, &args, c.span),
                    V::Obj(Obj::Global(g)) if g == "Number" && p == "isInteger" => {
                        let [x] = args.as_slice() else {
                            return construct(
                                "calls `Number.isInteger` with other than one argument",
                            );
                        };
                        let x = self.number(x)?;
                        Ok(Expr::new(Ty::Bool, E::Math("isInteger", vec![x])))
                    }
                    V::Obj(Obj::View(term)) => self.accessor(term, p, &args),
                    V::Obj(Obj::Chunk) => self.chunk_call(p, &args, c.span),
                    V::Obj(Obj::Events { sym, rust, shape }) => {
                        self.events_call(sym, &rust, shape, p, &args)
                    }
                    V::Obj(Obj::Registry) if p == "get" => self.get(&args, c.span),
                    V::Obj(Obj::Commands) if p == "spawn" => self.spawn(&args, c.span),
                    V::Obj(Obj::Api { cap, table }) => self.api_call(cap, table, p, &args, c.span),
                    V::Obj(o) => construct(format!("calls `.{p}` of {}", obj_name(&o))),
                    V::Val(v) => self.method(v, p, &args, c.span),
                }
            }
            _ => construct("calls a computed function"),
        }
    }

    /// `view.field(row[, k])`.
    fn accessor(&mut self, term: usize, p: &str, args: &[&'a Expression<'a>]) -> R<Expr> {
        let (_, shape, _) = self.terms[term].clone();
        let Shape::Layout { layout, .. } = self.shape(shape).clone() else {
            unreachable!("a term's shape is its layout")
        };
        let Some(field) = layout.field(p) else {
            return construct(format!("calls `.{p}` of the view of `{}`", layout.name));
        };
        let f = layout.fields[field].clone();
        let (row, elem) = match (f.count, args) {
            (1, [row]) => (*row, None),
            (n, [row, k]) if n > 1 => (*row, Some(*k)),
            _ => return construct(format!("reads `{p}` with arguments it does not take")),
        };
        let row = self.row(row, &layout.name)?;
        let elem = match elem {
            Some(k) => self.element(k, f.count)?,
            None => 0,
        };
        let ty = read_type(f.kind).ok_or_else(|| Why {
            reason: Reason::Construct,
            detail: format!("reads 64-bit field `{}`, which holds a BigInt", f.name),
        })?;
        self.columns.entry(term).or_insert(false);
        Ok(Expr::new(
            ty,
            E::Column {
                term,
                field,
                elem,
                row: Box::new(row),
            },
        ))
    }

    /// `chunk.read(H)` or `chunk.write(H)`: the query term it views.
    fn view(&mut self, c: &'a CallExpression<'a>) -> R<Option<usize>> {
        let Expression::StaticMemberExpression(m) = &c.callee else {
            return Ok(None);
        };
        let p = m.property.name.as_str();
        if !matches!(p, "read" | "write") {
            return Ok(None);
        }
        let Expression::Identifier(o) = &m.object else {
            return Ok(None);
        };
        if !matches!(self.local(o), Some(Bind::Obj(Obj::Chunk))) {
            return Ok(None);
        }
        let args = self.args(c)?;
        let [h] = args.as_slice() else {
            return construct(format!("calls `chunk.{p}` with other than a component"));
        };
        let Some(Obj::Handle {
            layout,
            channel: false,
            ..
        }) = self.value(h)?.obj()
        else {
            return construct(format!(
                "calls `chunk.{p}` of something that is not a component"
            ));
        };
        let Some(term) = self.terms.iter().position(|(n, _, _)| *n == layout.name) else {
            return construct(format!(
                "views `{}`, which its query does not have",
                layout.name
            ));
        };
        if p == "write" && self.terms[term].2 == Access::Read {
            return construct(format!("writes `{}`, which its query reads", layout.name));
        }
        Ok(Some(term))
    }

    fn chunk_call(&mut self, p: &str, args: &[&'a Expression<'a>], span: Span) -> R<Expr> {
        match (p, args) {
            ("entity", [row]) => {
                let row = self.row(row, "chunk.entity")?;
                Ok(Expr::new(Ty::NUM, E::EntityAt(Box::new(row))))
            }
            ("get", _) => self.get(args, span),
            ("events", _) => construct("reads events other than into a `const`"),
            ("blob", _) => construct("reads a blob (blobs compile later)"),
            _ => construct(format!("calls `chunk.{p}` in a way that does not compile")),
        }
    }

    /// `chunk.get(e, H)`, `cx.registry.get(e, H)`.
    fn get(&mut self, args: &[&'a Expression<'a>], span: Span) -> R<Expr> {
        let [e, h] = args else {
            return construct("calls `get` with other than an entity and a component");
        };
        let entity = self.number(e)?;
        let (layout, handle) = self.component(h)?;
        let shape = self.layout_shape(&layout);
        let site = self.site(span.start);
        Ok(Expr::new(
            Ty::Opt(Box::new(Ty::Rec(shape))),
            E::Get {
                site,
                entity: Box::new(entity),
                handle,
                shape,
            },
        ))
    }

    /// `commands.spawn([[H, values], …])`.
    fn spawn(&mut self, args: &[&'a Expression<'a>], span: Span) -> R<Expr> {
        let [Expression::ArrayExpression(list)] =
            args.iter().map(|a| strip(a)).collect::<Vec<_>>().as_slice()
        else {
            return construct("spawns from something other than a list literal");
        };
        let mut parts = Vec::new();
        for el in &list.elements {
            let Some(Expression::ArrayExpression(pair)) = el.as_expression().map(strip) else {
                return construct(
                    "spawns from something other than pairs of a component and values",
                );
            };
            let items: Vec<&Expression> = pair
                .elements
                .iter()
                .filter_map(|e| e.as_expression())
                .collect();
            if items.len() != pair.elements.len() {
                return construct("spawns from pairs with holes or spreads");
            }
            let (h, values) = match items.as_slice() {
                [h] => (*h, None),
                [h, v] => (*h, Some(*v)),
                _ => {
                    return construct(
                        "spawns from something other than pairs of a component and values",
                    );
                }
            };
            let (layout, handle) = self.component(h)?;
            let shape = self.layout_shape(&layout);
            let record = match values.map(strip) {
                None => Expr::new(
                    Ty::Rec(shape),
                    E::Record {
                        shape,
                        fields: Vec::new(),
                        base: Base::Default,
                    },
                ),
                Some(_) => self.record_of(values.expect("values"), shape, Base::Default)?,
            };
            parts.push((handle, record));
        }
        let site = self.site(span.start);
        Ok(Expr::new(Ty::NUM, E::Spawn { site, parts }))
    }

    /// An entry of a wrapper `api.use` made.
    fn api_call(
        &mut self,
        cap: Cap,
        table: usize,
        p: &str,
        args: &[&'a Expression<'a>],
        span: Span,
    ) -> R<Expr> {
        let t = &self.cx.tables[table];
        let Some(entry) = t.entries.iter().position(|e| e.name == p) else {
            return construct(format!("calls `{p}`, which `{}` does not describe", t.name));
        };
        let (input, output) = (
            t.entries[entry].input.clone(),
            t.entries[entry].output.clone(),
        );
        let [arg] = args else {
            return construct(format!("calls `{p}` with other than its input record"));
        };
        let api = self.capture(cap);
        let in_shape = self.layout_shape(&input);
        let input = self.record_of(arg, in_shape, Base::Zero)?;
        let out_shape = self.layout_shape(&output);
        *self.api_calls.entry((table, entry as u32)).or_default() += 1;
        let site = self.site(span.start);
        Ok(Expr::new(
            Ty::Rec(out_shape),
            E::Api {
                site,
                api,
                entry: entry as u32,
                input: Box::new(input),
            },
        ))
    }

    fn math(&mut self, p: &str, args: &[&'a Expression<'a>], span: Span) -> R<Expr> {
        let _ = span;
        // `Math.fround(a op b)` of `f32` operands: `f32` arithmetic, the same bits.
        if p == "fround"
            && let [Expression::BinaryExpression(b)] =
                args.iter().map(|a| strip(a)).collect::<Vec<_>>().as_slice()
            && matches!(
                b.operator,
                BinaryOperator::Addition
                    | BinaryOperator::Subtraction
                    | BinaryOperator::Multiplication
                    | BinaryOperator::Division
            )
        {
            let l = self.expr(&b.left)?;
            let r = self.expr(&b.right)?;
            if l.ty == Ty::Num(N::F32) && r.ty == Ty::Num(N::F32) {
                let a = match b.operator {
                    BinaryOperator::Addition => Arith::Add,
                    BinaryOperator::Subtraction => Arith::Sub,
                    BinaryOperator::Multiplication => Arith::Mul,
                    _ => Arith::Div,
                };
                return Ok(Expr::new(
                    Ty::Num(N::F32),
                    E::Arith(a, Box::new(l), Box::new(r)),
                ));
            }
            let e = self.binary(b.operator, l, r)?;
            return Ok(Expr::new(Ty::Num(N::F32), E::Fround(Box::new(e))));
        }
        let mut xs = Vec::new();
        for a in args {
            xs.push(self.number(a)?);
        }
        let n = xs.len();
        let (name, arity, ty): (&'static str, Option<usize>, Ty) = match p {
            "abs" => ("abs", Some(1), Ty::NUM),
            "sqrt" => ("sqrt", Some(1), Ty::NUM),
            "floor" => ("floor", Some(1), Ty::NUM),
            "ceil" => ("ceil", Some(1), Ty::NUM),
            "trunc" => ("trunc", Some(1), Ty::NUM),
            "round" => ("round", Some(1), Ty::NUM),
            "sign" => ("sign", Some(1), Ty::NUM),
            "fround" => {
                let [x] = xs.as_slice() else {
                    return construct("calls `Math.fround` with other than one argument");
                };
                return Ok(Expr::new(Ty::Num(N::F32), E::Fround(Box::new(x.clone()))));
            }
            "min" => ("min", None, Ty::NUM),
            "max" => ("max", None, Ty::NUM),
            "imul" => ("imul", Some(2), Ty::Num(N::I32)),
            "clz32" => ("clz32", Some(1), Ty::Num(N::Int53(32.0))),
            "atan2" => ("atan2", Some(2), Ty::NUM),
            "pow" => ("pow", Some(2), Ty::NUM),
            "hypot" => ("hypot", Some(2), Ty::NUM),
            "sin" => ("sin", Some(1), Ty::NUM),
            "cos" => ("cos", Some(1), Ty::NUM),
            "tan" => ("tan", Some(1), Ty::NUM),
            "asin" => ("asin", Some(1), Ty::NUM),
            "acos" => ("acos", Some(1), Ty::NUM),
            "atan" => ("atan", Some(1), Ty::NUM),
            "exp" => ("exp", Some(1), Ty::NUM),
            "expm1" => ("expm1", Some(1), Ty::NUM),
            "log" => ("log", Some(1), Ty::NUM),
            "log1p" => ("log1p", Some(1), Ty::NUM),
            "log2" => ("log2", Some(1), Ty::NUM),
            "log10" => ("log10", Some(1), Ty::NUM),
            "cbrt" => ("cbrt", Some(1), Ty::NUM),
            "sinh" => ("sinh", Some(1), Ty::NUM),
            "cosh" => ("cosh", Some(1), Ty::NUM),
            "tanh" => ("tanh", Some(1), Ty::NUM),
            "asinh" => ("asinh", Some(1), Ty::NUM),
            "acosh" => ("acosh", Some(1), Ty::NUM),
            "atanh" => ("atanh", Some(1), Ty::NUM),
            _ => return construct(format!("calls `Math.{p}`")),
        };
        if arity.is_some_and(|a| a != n) {
            return construct(format!("calls `Math.{p}` with {n} arguments"));
        }
        Ok(Expr::new(ty, E::Math(name, xs)))
    }

    /// A call of module function `g`: its typed entry when it compiled, else the trampoline
    /// when its result is not used.
    /// A call of public function `k` of the module's Rust part: numbers convert as the Rust
    /// parameter's type takes them (`f32` rounds as `Math.fround`, `i32` and `u32` wrap), a
    /// `layout!` struct is built from a record of its component.
    fn call_rust(&mut self, k: usize, args: &[&'a Expression<'a>]) -> R<Expr> {
        use crate::rust::RustTy;
        let f = self.cx.rust[k].1.clone();
        if args.len() != f.params.len() {
            return construct(format!(
                "calls Rust function `{}` with {} arguments, where it takes {}",
                f.name,
                args.len(),
                f.params.len()
            ));
        }
        let number = |t: &str| match t {
            "f32" => Ty::Num(N::F32),
            "i32" => Ty::Num(N::I32),
            "u32" => Ty::Num(N::U32),
            _ => Ty::NUM,
        };
        let mut values = Vec::new();
        for (a, (name, t)) in args.iter().zip(&f.params) {
            let v = match t {
                RustTy::Num(n) => {
                    let v = self.number(a)?;
                    self.convert(v, &number(n))
                }
                RustTy::Bool => {
                    let v = self.expr(a)?;
                    if v.ty.real() != Ty::Bool {
                        return construct(format!(
                            "passes Rust function `{}` a value that is not a boolean as `{name}`",
                            f.name
                        ));
                    }
                    v
                }
                RustTy::Layout { name: layout, .. } => {
                    let all = self.cx.contracts.iter().flat_map(|c| &c.components);
                    let found = all.clone().find(|(n, _)| n == layout);
                    let Some(layout) = found.and_then(|(_, d)| Layout::from_json(d)) else {
                        return construct(format!(
                            "passes `{layout}`, whose layout luna cannot read"
                        ));
                    };
                    let shape = self.layout_shape(&layout);
                    self.record_of(a, shape, Base::Default)?
                }
                RustTy::Unit => return construct("passes a value of no type"),
            };
            values.push(v);
        }
        let ty = match f.result {
            RustTy::Num(n) => number(n),
            RustTy::Bool => Ty::Bool,
            _ => Ty::Void,
        };
        Ok(Expr::new(ty, E::Rust { f: k, args: values }))
    }

    fn call_function(
        &mut self,
        g: usize,
        args: &[&'a Expression<'a>],
        used: bool,
        span: Span,
    ) -> R<Expr> {
        self.calls_functions = true;
        let mut values = Vec::new();
        let mut params = Vec::new();
        for a in args {
            match self.value(a)? {
                V::Val(v) => {
                    let p = match &v.ty {
                        Ty::Num(_) => Ty::NUM,
                        Ty::Opt(_) | Ty::Void => {
                            return construct("passes a value that may be undefined to a function");
                        }
                        t if t.unknown() => {
                            return construct(
                                "passes a function a value whose type is not known yet",
                            );
                        }
                        t => t.clone(),
                    };
                    params.push(PTy::Val(p));
                    values.push(Some(v));
                }
                V::Obj(Obj::Cx(k)) => {
                    params.push(PTy::Cx(k));
                    values.push(None);
                }
                V::Obj(o) => return construct(format!("passes {} to a function", obj_name(&o))),
            }
        }
        let callee = &self.cx.funs[g];
        let at = self.at(span);
        if callee.kind == FunKind::Helper {
            self.round.calls.push((self.me, g, params.clone(), at));
        }
        let name = callee
            .key
            .rsplit(['#', '/'])
            .next()
            .unwrap_or(&callee.key)
            .to_string();
        if let Some((result, caps, enums)) = self.state.done.get(&g)
            && callee.kind == FunKind::Helper
            && self.state.sigs.get(&g).is_some_and(|s| s.poly.is_none())
        {
            let sig = &self.state.sigs[&g].params;
            if sig.len() != values.len() {
                return construct(format!(
                    "calls '{name}' with another number of arguments than it takes"
                ));
            }
            let mut out = Vec::new();
            for (v, p) in values.into_iter().zip(sig) {
                match (v, p) {
                    (Some(v), PTy::Val(t)) => out.push(self.convert(v, t)),
                    (None, PTy::Cx(_)) => {}
                    _ => {
                        return construct(format!(
                            "calls '{name}' with arguments of other types than it compiled for"
                        ));
                    }
                }
            }
            let mut names = Vec::new();
            for c in caps.clone() {
                names.push(self.capture(c));
            }
            for e in enums.clone() {
                self.reads_enum(e);
            }
            return Ok(Expr::new(
                result.clone(),
                E::Call {
                    f: g,
                    args: out,
                    caps: names,
                },
            ));
        }
        if used {
            return why(
                Reason::UntypedResult,
                format!("uses the result of '{name}', which runs interpreted"),
            );
        }
        // The trampoline: interpreted code, nested in this call.
        if callee.nested || callee.kind != FunKind::Helper {
            return construct(format!(
                "calls '{name}', which runs interpreted and is declared inside another function"
            ));
        }
        for (v, p) in values.iter().zip(&params) {
            let ok = match (v, p) {
                (Some(v), _) => matches!(v.ty, Ty::Num(_) | Ty::Bool),
                (None, PTy::Cx(CxKind::Capability)) => self.cx_kind == Some(CxKind::Capability),
                _ => false,
            };
            if !ok {
                return construct(format!(
                    "passes '{name}', which runs interpreted, a value that does not cross"
                ));
            }
        }
        let id = match self.round.scripts.iter().position(|(f, _)| *f == g) {
            Some(i) if self.round.scripts[i].1 == params => i,
            Some(_) => {
                return construct(format!(
                    "calls '{name}', which runs interpreted, with other types than another call"
                ));
            }
            None => {
                self.round.scripts.push((g, params.clone()));
                self.round.scripts.len() - 1
            }
        };
        let site = self.site(span.start);
        let args = values
            .into_iter()
            .flatten()
            .map(|v| match v.ty {
                Ty::Num(_) => self.convert(v, &Ty::NUM),
                _ => v,
            })
            .collect();
        Ok(Expr::new(
            Ty::Void,
            E::Script {
                id: id as u32,
                args,
                site,
            },
        ))
    }
}

impl V {
    fn obj(self) -> Option<Obj> {
        match self {
            V::Obj(o) => Some(o),
            V::Val(_) => None,
        }
    }
}

/// A property key's name when it is static and UTF-8.
fn key_name(k: &PropertyKey) -> Option<String> {
    k.static_name()?.as_str().map(str::to_string)
}

/// The status names a `Status` takes.
const STATUSES: &[&str] = &[
    "INVALID",
    "NOT_FOUND",
    "WRONG_PHASE",
    "DENIED",
    "CONFLICT",
    "LIMIT",
    "FAILED",
    "PANIC",
];

fn unset<T>(name: &str) -> R<T> {
    construct(format!("uses `{name}`, which is declared without a value"))
}

fn calls_itself<T>() -> R<T> {
    construct(
        "calls itself, directly or through other functions (recursion compiles later: native \
         code would overflow the stack where the interpreter faults)",
    )
}

/// The functions on a cycle of the calls `edges` (caller, callee).
fn on_cycles(edges: impl Iterator<Item = (usize, usize)>) -> HashSet<usize> {
    let mut next: HashMap<usize, Vec<usize>> = HashMap::new();
    for (f, g) in edges {
        next.entry(f).or_default().push(g);
    }
    let reaches_itself = |f: usize| {
        let mut seen = HashSet::new();
        let mut todo = next.get(&f).cloned().unwrap_or_default();
        while let Some(g) = todo.pop() {
            if g == f {
                return true;
            }
            if seen.insert(g) {
                todo.extend(next.get(&g).into_iter().flatten());
            }
        }
        false
    };
    next.keys()
        .copied()
        .filter(|&f| reaches_itself(f))
        .collect()
}

/// The enums of `files`: each a variable declared at its file's top level, once, and the call
/// that fills it, `var E;` and then the statement `(function (E) { … })(E || (E = {}));` or
/// `var E = ((E2) => { …; return E2; })(E || {});`. An enum is its members' values wherever it
/// is read only when every member is a number literal and every other use of the variable, in
/// any file, reads a member by name; an exported one, also only when no file imports
/// dynamically.
pub(crate) fn enums(files: &[File]) -> Enums {
    let paths: Vec<&str> = files.iter().map(|f| f.path.as_str()).collect();
    let mut out = HashMap::new();
    for (j, file) in files.iter().enumerate() {
        for (&sym, call) in &file.enums {
            let scoping = file.scoping();
            let name = scoping.symbol_name(sym);
            let declarator = scoping.symbol_declaration(sym);
            let nodes = file.semantic.nodes();
            let AstKind::VariableDeclarator(d) = nodes.kind(declarator) else {
                continue;
            };
            // As tools write it: a `var`, which holds `undefined` until the call has run.
            if !scoping.symbol_flags(sym).is_function_scoped_declaration()
                || !scoping.symbol_redeclarations(sym).is_empty()
                || !file.top_level(declarator)
            {
                continue;
            }
            let capture = |what: &str| why(Reason::Capture, format!("captures '{name}', {what}"));
            let written = "an enum that is written or handed on after its declaration";
            let Some((id, call)) = *call else {
                out.insert((j, sym), capture(written));
                continue;
            };
            let assigns = crate::decl::enum_variable(call).is_some_and(|(_, assigns)| assigns);
            let members = crate::decl::enum_members(call);
            let returns = crate::decl::enum_returned(call);
            // The variable's value is the call's: `var E = call`, whose function returns the
            // object, or `var E;` and the call as a statement of the file, which assigns it.
            let filled = match &d.init {
                Some(init) => strip(init).span() == call.span && !assigns && returns,
                None => {
                    let mut up = (nodes.ancestor_kinds(id))
                        .skip_while(|k| matches!(k, AstKind::ParenthesizedExpression(_)));
                    let statement = matches!(up.next(), Some(AstKind::ExpressionStatement(_)));
                    assigns && statement && matches!(up.next(), Some(AstKind::Program(_)))
                }
            };
            if !filled {
                continue;
            }
            let members = match members {
                Ok(members) => members,
                Err(what) => {
                    out.insert((j, sym), capture(what));
                    continue;
                }
            };
            let names: Vec<&str> = members.iter().map(|(n, _)| n.as_str()).collect();
            let exported: Vec<&str> = (file.exports.iter())
                .filter(|(_, local)| *local == name)
                .map(|(exported, _)| exported.as_str())
                .collect();
            // A dynamic import gives a file's namespace to code these rules do not follow.
            let dynamic = |f: &File| {
                let mut kinds = f.semantic.nodes().iter().map(|n| n.kind());
                kinds.any(|k| matches!(k, AstKind::ImportExpression(_)))
            };
            let untouched = only_reads_members(file, sym, &names, Some(call.span))
                && (exported.is_empty()
                    || !files.iter().any(dynamic)
                        // Every file, the enum's own too: it may import from itself.
                        && files.iter().all(|other| {
                            imports_only_read_members(other, &paths, &file.path, &exported, &names)
                        }));
            let members = match untouched {
                true => Ok(members),
                false => capture(written),
            };
            out.insert((j, sym), members);
        }
    }
    out
}

/// Whether every use of `sym` in `file` outside `own` reads one of the members `names`:
/// `E.Name` where its value is known to be read. Any other use, one whose place these rules
/// do not know among them, may write the enum or hand it on. In the file that declares the
/// enum, which gives its call as `own`, a use may also export the binding; a file that
/// imports it and exports it hands it on.
fn only_reads_members(file: &File, sym: SymbolId, names: &[&str], own: Option<Span>) -> bool {
    let nodes = file.semantic.nodes();
    file.scoping().get_resolved_references(sym).all(|r| {
        let at = nodes.get_node(r.node_id()).span();
        if own.is_some_and(|o| o.start <= at.start && at.end <= o.end) {
            return true;
        }
        let mut up = nodes.ancestor_kinds(r.node_id());
        match up.next() {
            Some(AstKind::ExportSpecifier(_)) => own.is_some(),
            Some(AstKind::StaticMemberExpression(m))
                if names.contains(&m.property.name.as_str()) =>
            {
                // Parentheses and what only tells TypeScript a type leave the member in the
                // place they are in.
                let mut at = m.span;
                for parent in up {
                    at = match parent {
                        AstKind::ParenthesizedExpression(e) => e.span,
                        AstKind::TSNonNullExpression(e) => e.span,
                        AstKind::TSAsExpression(e) => e.span,
                        AstKind::TSTypeAssertion(e) => e.span,
                        AstKind::TSSatisfiesExpression(e) => e.span,
                        _ => return reads_value(parent, at),
                    };
                }
                false
            }
            _ => false,
        }
    })
}

/// Whether `parent` only reads the value of the expression at `at`, one of its children:
/// the places these rules know to use a value and write nothing through it.
fn reads_value(parent: AstKind, at: Span) -> bool {
    let is = |e: &Expression| e.span().start <= at.start && at.end <= e.span().end;
    match parent {
        AstKind::BinaryExpression(_)
        | AstKind::LogicalExpression(_)
        | AstKind::ConditionalExpression(_)
        | AstKind::SequenceExpression(_)
        | AstKind::TemplateLiteral(_)
        | AstKind::ArrayExpression(_)
        | AstKind::ObjectProperty(_)
        | AstKind::StaticMemberExpression(_)
        | AstKind::ComputedMemberExpression(_)
        | AstKind::ExpressionStatement(_)
        | AstKind::ReturnStatement(_)
        | AstKind::ThrowStatement(_)
        | AstKind::IfStatement(_)
        | AstKind::WhileStatement(_)
        | AstKind::DoWhileStatement(_)
        | AstKind::ForStatement(_)
        | AstKind::SwitchStatement(_)
        | AstKind::SwitchCase(_) => true,
        AstKind::UnaryExpression(u) => u.operator != UnaryOperator::Delete,
        AstKind::AssignmentExpression(a) => is(&a.right),
        AstKind::VariableDeclarator(d) => d.init.as_ref().is_some_and(is),
        AstKind::AssignmentPattern(p) => is(&p.right),
        AstKind::FormalParameter(p) => p.initializer.as_deref().is_some_and(is),
        AstKind::PropertyDefinition(p) => p.value.as_ref().is_some_and(is),
        AstKind::ForInStatement(f) => is(&f.right),
        AstKind::ForOfStatement(f) => is(&f.right),
        AstKind::CallExpression(c) => c
            .arguments
            .iter()
            .any(|a| a.as_expression().is_some_and(is)),
        AstKind::NewExpression(c) => c
            .arguments
            .iter()
            .any(|a| a.as_expression().is_some_and(is)),
        _ => false,
    }
}

/// Whether `file` only reads the members `names` of the enum that the file at `from` exports
/// as `exported`: it imports it by one of those names (`default` is one when the enum is the
/// file's default export) and reads members, and neither imports that file as a namespace nor
/// exports the enum again.
fn imports_only_read_members(
    file: &File,
    paths: &[&str],
    from: &str,
    exported: &[&str],
    names: &[&str],
) -> bool {
    let from_there = |source: &StringLiteral| {
        let source = source.value.as_str().unwrap_or_default();
        resolve(paths, &file.path, source).as_deref() == Some(from)
    };
    let reads = |imported: &str, local: &BindingIdentifier| {
        !exported.contains(&imported)
            || (local.symbol_id.get()).is_some_and(|sym| only_reads_members(file, sym, names, None))
    };
    file.semantic.nodes().iter().all(|node| match node.kind() {
        AstKind::ImportDeclaration(d) if from_there(&d.source) => {
            d.specifiers.iter().flatten().all(|s| match s {
                ImportDeclarationSpecifier::ImportSpecifier(s) => {
                    reads(s.imported.name().as_str(), &s.local)
                }
                ImportDeclarationSpecifier::ImportDefaultSpecifier(s) => reads("default", &s.local),
                ImportDeclarationSpecifier::ImportNamespaceSpecifier(_) => false,
            })
        }
        AstKind::ExportFromDeclaration(d) if from_there(&d.source) => {
            (d.specifiers.iter()).all(|s| !exported.contains(&s.local.name().as_str()))
        }
        AstKind::ExportAllDeclaration(d) => !from_there(&d.source),
        _ => true,
    })
}

/// The type a field of `kind` reads as; `None` for 64-bit integers, which read as BigInts.
pub(crate) fn read_type(kind: FieldKind) -> Option<Ty> {
    Some(match kind {
        FieldKind::U8 => Ty::Num(N::Int53(255.0)),
        FieldKind::I8 => Ty::Num(N::Int53(128.0)),
        FieldKind::U16 => Ty::Num(N::Int53(65535.0)),
        FieldKind::I16 => Ty::Num(N::Int53(32768.0)),
        FieldKind::U32 => Ty::Num(N::Int53(4294967295.0)),
        FieldKind::I32 => Ty::Num(N::Int53(2147483648.0)),
        FieldKind::F32 => Ty::Num(N::F32),
        FieldKind::F64 | FieldKind::Entity => Ty::NUM,
        FieldKind::Bool => Ty::Bool,
        FieldKind::U64 | FieldKind::I64 => return None,
    })
}

/// Whether a system's descriptor says `parallel`; anything but a literal `false` there does.
fn parallel(desc: &ObjectExpression) -> bool {
    desc.properties.iter().any(|p| match p {
        ObjectPropertyKind::ObjectProperty(p)
            if key_name(&p.key).as_deref() == Some("parallel") =>
        {
            !matches!(&p.value, Expression::BooleanLiteral(b) if !b.value)
        }
        ObjectPropertyKind::ObjectProperty(_) => false,
        ObjectPropertyKind::SpreadProperty(_) => true,
    })
}

fn obj_name(o: &Obj) -> String {
    match o {
        Obj::Chunk => "the chunk".into(),
        Obj::Cx(_) => "the context".into(),
        Obj::View(_) => "a view".into(),
        Obj::Commands => "commands".into(),
        Obj::Registry => "the registry".into(),
        Obj::Api { .. } => "an API wrapper".into(),
        Obj::Handle { layout, .. } => format!("handle `{}`", layout.name),
        Obj::Table(_) => "an API table".into(),
        Obj::Fn(_) => "a function".into(),
        Obj::Rust(_) => "a Rust function".into(),
        Obj::Enum(_) => "an enum".into(),
        Obj::Luna(n) => format!("`{n}`"),
        Obj::Global(n) => format!("`{n}`"),
        Obj::Events { .. } => "a channel's events".into(),
        Obj::Caught => "what a `catch` caught".into(),
    }
}

/// `e` without parentheses and type-only wrappers that change nothing.
fn strip<'b, 'a>(e: &'b Expression<'a>) -> &'b Expression<'a> {
    match e {
        Expression::ParenthesizedExpression(p) => strip(&p.expression),
        Expression::TSSatisfiesExpression(s) => strip(&s.expression),
        _ => e,
    }
}

/// `void 0`, which tools write for `undefined`.
fn void_0(e: &Expression) -> bool {
    matches!(strip(e), Expression::UnaryExpression(u)
        if u.operator == UnaryOperator::Void
            && matches!(strip(&u.argument), Expression::NumericLiteral(_)))
}

/// `!x`, `x === undefined` or `x == null`: the `x` an `if` tests for undefined, and whether the
/// test is `!x`, which also holds for a falsy `x`.
fn undefined_test<'b, 'a>(e: &'b Expression<'a>) -> Option<(&'b IdentifierReference<'a>, bool)> {
    match strip(e) {
        Expression::UnaryExpression(u) if u.operator == UnaryOperator::LogicalNot => {
            match strip(&u.argument) {
                Expression::Identifier(id) => Some((id, true)),
                _ => None,
            }
        }
        Expression::BinaryExpression(b)
            if matches!(
                b.operator,
                BinaryOperator::StrictEquality | BinaryOperator::Equality
            ) =>
        {
            let undef = |e: &Expression| {
                matches!(strip(e), Expression::Identifier(id) if id.name == "undefined")
                    || void_0(e)
                    || (b.operator == BinaryOperator::Equality
                        && matches!(strip(e), Expression::NullLiteral(_)))
            };
            match (strip(&b.left), strip(&b.right)) {
                (Expression::Identifier(id), r) if undef(r) => Some((id, false)),
                (l, Expression::Identifier(id)) if undef(l) => Some((id, false)),
                _ => None,
            }
        }
        _ => None,
    }
}

/// A literal as JSON: numbers, booleans, arrays and objects of them.
fn json_literal(e: &Expression) -> Option<Value> {
    Some(match strip(e) {
        Expression::NumericLiteral(n) => json!(n.value),
        Expression::UnaryExpression(u) if u.operator == UnaryOperator::UnaryNegation => {
            json!(-json_literal(&u.argument)?.as_f64()?)
        }
        Expression::BooleanLiteral(b) => json!(b.value),
        Expression::ArrayExpression(a) => Value::Array(
            a.elements
                .iter()
                .map(|x| json_literal(x.as_expression()?))
                .collect::<Option<_>>()?,
        ),
        Expression::ObjectExpression(o) => {
            let mut m = serde_json::Map::new();
            for p in &o.properties {
                let ObjectPropertyKind::ObjectProperty(p) = p else {
                    return None;
                };
                m.insert(key_name(&p.key)?.to_string(), json_literal(&p.value)?);
            }
            Value::Object(m)
        }
        _ => return None,
    })
}

/// The file a relative import of `name` from `base` names among `files`: the path itself, or
/// with `.ts` or `.js` added, or a `.js` path's `.ts` file.
pub(crate) fn resolve(files: &[&str], base: &str, name: &str) -> Option<String> {
    let mut parts: Vec<&str> = base.split('/').collect();
    parts.pop();
    for p in name.split('/') {
        match p {
            "." | "" => {}
            ".." => {
                parts.pop()?;
            }
            p => parts.push(p),
        }
    }
    let path = parts.join("/");
    let ts = path.strip_suffix(".js").map(|p| format!("{p}.ts"));
    [
        Some(path.clone()),
        Some(format!("{path}.ts")),
        Some(format!("{path}.js")),
        ts,
    ]
    .into_iter()
    .flatten()
    .find(|p| files.contains(&p.as_str()))
}
