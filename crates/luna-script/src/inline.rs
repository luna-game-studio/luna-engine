//! Turns view accessor calls in a system's `run` into typed-array indexing, by edits of the
//! file's text.
//!
//! A component's layout is a literal (`component(name, { x: f32, … })` at the top of the file),
//! so the transform knows where each field sits: `p.x(i)` on a view `const p = chunk.write(P)`
//! becomes `<p's f32 column>[i * 3 + 0]`, the element the accessor itself indexes, and an
//! interpreter saves the call. The column arrays are taken once, right after the view's
//! declaration, from the runtime (`view.__luna_column(slot, write, rebind)`): null while the view
//! is not bound, so indexing throws a `TypeError` as the accessor does, and null for writing
//! unless the view is a plain write term. A host call can move the columns within the call (the
//! browser backend's, when it grows the engine's memory), so in a function that may reach the
//! host (it calls something other than view accessors and `chunk.read`/`chunk.write`, or uses
//! `new` or a tagged template) they are `let`s the runtime sets again through `rebind`, and to
//! null after the call. Elsewhere they are `const`s without `rebind`, which an engine keeps in
//! registers; should their memory move anyway (through a getter or a conversion calling the
//! host), the runtime throws rather than leave them on the old memory.
//!
//! In a `for` loop whose counter `i` starts at an integer and only counts up by one, `i` is an
//! integer for the whole body, so each element index `i * stride + offset` the body uses is
//! computed once per iteration, at the start of the body.
//!
//! Only what is certain is rewritten: views declared `const` from `chunk.read(H)` or
//! `chunk.write(H)`, where `chunk` is the first parameter of a `run` given to `luna`'s
//! `system()` and `H` a top-level `const` made by `luna`'s `component()` with a literal layout;
//! calls in the function that declares the view (not in functions nested in it, which may run
//! after the call, nor in async or generator functions), with the accessor's own arguments;
//! numeric fields only (`entity`, `bool`, `u64` and `i64` convert values in their accessors).
//! Setters only of views the system's literal query writes (a read term's setters deny, a
//! marked term's mark), and where the call is a statement, since an assignment has a value.

use std::collections::{HashMap, HashSet};

use luna_js::syntax::Analysis;
use luna_js::syntax::ast::*;
use luna_js::syntax::scope::SymbolId;
use luna_js::syntax::visit::{Visit, walk};

use crate::edit::Edits;

/// Element type slot of each kind the runtime's views index (`SLOT` in `luna.js`), with its
/// size; `None` for kinds whose accessors convert (`bool`, `entity`, `u64`, `i64`).
fn kind(name: &str) -> Option<(u32, Option<u32>)> {
    Some(match name {
        "u8" => (1, Some(0)),
        "i8" => (1, Some(1)),
        "u16" => (2, Some(2)),
        "i16" => (2, Some(3)),
        "u32" => (4, Some(4)),
        "i32" => (4, Some(5)),
        "f32" => (4, Some(6)),
        "f64" => (8, Some(7)),
        "bool" => (1, None),
        "entity" | "u64" | "i64" => (8, None),
        _ => return None,
    })
}

/// Where a numeric field's values sit in its slot's typed array: element `i * stride + offset`
/// (`+ k` for arrays).
#[derive(Clone, Copy)]
struct Field {
    slot: u32,
    stride: u32,
    offset: u32,
    array: bool,
}

/// What a view's property is, by name.
#[derive(Clone, Copy)]
enum Access {
    Get(Field),
    Set(Field),
    /// An accessor the rewrite leaves alone.
    Other,
}

struct Layout {
    access: HashMap<String, Access>,
    /// The slots of its numeric fields.
    slots: Vec<u32>,
}

/// A view declared in a function the rewrite may touch.
struct View {
    layout: SymbolId,
    frame: usize,
    /// Whether the system's query writes its term, unmarked.
    writes: bool,
    /// The column array per slot.
    columns: HashMap<u32, String>,
}

/// A `for` loop whose counter is an integer throughout its body.
struct Loop {
    counter: SymbolId,
    /// The element indices its body uses: stride, offset and the name holding the index.
    indices: Vec<(u32, u32, String)>,
}

/// How a system's query names a handle: `read`, `write` or `writeMarked`.
#[derive(Clone, Copy, PartialEq)]
enum Term {
    Read,
    Write,
    Marked,
}

/// The column declarations that follow a view's declaration: where they go, and per column
/// the view, its name, its slot and whether it is written.
type Columns = (u32, Vec<(String, String, u32, bool)>);

struct Inline<'s, 'a> {
    analysis: &'s Analysis<'a>,
    edits: &'s mut Edits,
    /// Local symbols of `luna`'s named imports, by their imported name.
    luna: HashMap<SymbolId, String>,
    /// Symbols imported from contract modules (not `luna`, not the module's own files): handles
    /// of their own, never another name for a handle of this file.
    contracts: HashSet<SymbolId>,
    layouts: HashMap<SymbolId, Layout>,
    /// First parameters of `run` functions given to `system()`, with the query's terms by
    /// handle when the query is a literal of handles.
    chunks: HashMap<SymbolId, Option<HashMap<SymbolId, Term>>>,
    views: HashMap<SymbolId, View>,
    /// Enclosing functions: id and whether views declared in it may be rewritten.
    frames: Vec<(usize, bool)>,
    next_frame: usize,
    /// Enclosing counted loops of the current function.
    loops: Vec<Loop>,
    names: usize,
    /// Frames with code that may reach the host (a call other than a view's or `chunk.read`
    /// and `chunk.write`, `new`, a tagged template), in them or in functions nested in them.
    calls: HashSet<usize>,
    /// The column declarations, with the frame of the view.
    columns: Vec<(usize, Columns)>,
    /// A `for` statement's initialiser is being walked: no statement follows it there.
    in_for_init: bool,
}

/// Writes as edits the rewrite of `program`'s view accessor calls; `text` is the source,
/// checked for the prefix of the names the rewrite adds.
pub(crate) fn views<'a>(
    edits: &mut Edits,
    program: &'a Program<'a>,
    analysis: &Analysis<'a>,
    text: &str,
) {
    if text.contains("__luna_") {
        return;
    }
    let mut inline = Inline {
        analysis,
        edits,
        luna: HashMap::new(),
        contracts: HashSet::new(),
        layouts: HashMap::new(),
        chunks: HashMap::new(),
        views: HashMap::new(),
        frames: vec![(0, false)],
        next_frame: 1,
        loops: Vec::new(),
        names: 0,
        calls: HashSet::new(),
        columns: Vec::new(),
        in_for_init: false,
    };
    inline.top_level(program);
    if inline.layouts.is_empty() {
        return;
    }
    inline.visit_program(program);
    // In a function that cannot reach the host the columns are `const`s without the rebind
    // callback: nothing can move their memory during the call, and an engine keeps a `const`
    // in a register where it reloads a variable a closure may set.
    for (frame, (at, columns)) in std::mem::take(&mut inline.columns) {
        let fixed = !inline.calls.contains(&frame);
        let each = columns.iter().map(|(view, name, slot, write)| match fixed {
            true => format!("{name} = {view}.__luna_column({slot}, {write})"),
            false => format!(
                "{name} = {view}.__luna_column({slot}, {write}, (__luna_to) => {name} = __luna_to)"
            ),
        });
        let kind = if fixed { "const" } else { "let" };
        let text = format!(";{kind} {};", each.collect::<Vec<_>>().join(", "));
        inline.edits.insert(at, text);
    }
}

/// The value of property `key` of an object literal, if it has it as a plain property.
fn property<'b, 'a>(o: &'b ObjectExpression<'a>, key: &str) -> Option<&'b Expression<'a>> {
    o.properties.iter().find_map(|p| match p {
        ObjectPropertyKind::ObjectProperty(p)
            if !p.computed
                && matches!(&p.key, PropertyKey::StaticIdentifier(k) if k.name == key) =>
        {
            Some(&p.value)
        }
        _ => None,
    })
}

/// A non-negative integer literal's value, up to 2^24 (rows and array indices).
fn whole(e: &Expression) -> Option<f64> {
    match e {
        Expression::NumericLiteral(n)
            if n.value.fract() == 0.0 && (0.0..=16_777_216.0).contains(&n.value) =>
        {
            Some(n.value)
        }
        _ => None,
    }
}

/// The identifier `a` is, as an argument.
fn identifier<'r, 'a>(a: &'r Argument<'a>) -> Option<&'r IdentifierReference<'a>> {
    match a {
        Argument::Expression(Expression::Identifier(id)) => Some(id),
        _ => None,
    }
}

/// What a rewritten call becomes: text, and the spans of its arguments kept between it.
enum Part {
    Text(String),
    Keep(Span),
}

impl<'s, 'a> Inline<'s, 'a> {
    /// The symbol `ident` refers to.
    fn symbol(&self, ident: &IdentifierReference) -> Option<SymbolId> {
        let r = ident.reference_id.get()?;
        self.analysis.get_reference(r).symbol
    }

    /// The `luna` export `e` names, if it is an identifier imported from `luna`.
    fn luna(&self, e: &Expression) -> Option<&str> {
        let Expression::Identifier(ident) = e else {
            return None;
        };
        self.luna.get(&self.symbol(ident)?).map(String::as_str)
    }

    /// Whether anything but its declaration assigns `symbol`.
    fn mutated(&self, symbol: SymbolId) -> bool {
        self.writes(symbol) > 0
    }

    /// How many references assign `symbol`.
    fn writes(&self, symbol: SymbolId) -> usize {
        let refs = self.analysis.references().map(|(_, r)| r);
        refs.filter(|r| !r.removed && r.symbol == Some(symbol) && r.is_write())
            .count()
    }

    /// `luna`'s imports, contract modules' imports, and the top-level component handles with
    /// literal layouts.
    fn top_level(&mut self, program: &Program<'a>) {
        for s in &program.body {
            let Statement::ImportDeclaration(d) = s else {
                continue;
            };
            let from = crate::transform::string(&d.source);
            let contract = !(from == "luna" || from.starts_with("./") || from.starts_with("../"));
            for spec in d.specifiers.iter().flatten() {
                if let ImportDeclarationSpecifier::ImportSpecifier(spec) = spec
                    && let Some(local) = spec.local.symbol_id.get()
                {
                    if from == "luna" {
                        self.luna.insert(local, spec.imported.name().into_owned());
                    } else if contract {
                        self.contracts.insert(local);
                    }
                }
            }
        }
        for s in &program.body {
            let d = match s {
                Statement::VariableDeclaration(d) => d,
                Statement::ExportDeclaration(e) => match &e.declaration {
                    Declaration::VariableDeclaration(d) => d,
                    _ => continue,
                },
                _ => continue,
            };
            if d.kind != VariableDeclarationKind::Const {
                continue;
            }
            for v in &d.declarations {
                if let BindingPattern::BindingIdentifier(id) = &v.id
                    && let Some(symbol) = id.symbol_id.get()
                    && let Some(Expression::CallExpression(call)) = &v.init
                    && self.luna(&call.callee) == Some("component")
                    && let Some(Argument::Expression(Expression::ObjectExpression(fields))) =
                        call.arguments.get(1)
                    && let Some(layout) = self.layout(fields)
                {
                    self.layouts.insert(symbol, layout);
                }
            }
        }
    }

    /// The layout `luna.js`'s `layout()` gives `fields`, if every field is a literal type.
    fn layout(&self, fields: &ObjectExpression) -> Option<Layout> {
        let mut parts: Vec<(String, u32, Option<u32>, u32)> = Vec::new();
        for p in &fields.properties {
            let ObjectPropertyKind::ObjectProperty(p) = p else {
                return None;
            };
            let PropertyKey::StaticIdentifier(key) = &p.key else {
                return None;
            };
            let name = key.name;
            let ascii = name.chars().next().is_some_and(|c| c.is_ascii());
            let clash = name == "__proto__" || parts.iter().any(|(n, ..)| n == name);
            if p.computed || p.method || !ascii || clash {
                return None;
            }
            // `hint(type, …)` keeps the type's layout.
            let value = match &p.value {
                Expression::CallExpression(c) if self.luna(&c.callee) == Some("hint") => {
                    c.arguments.first()?.as_expression()?
                }
                v => v,
            };
            let (t, count) = match value {
                Expression::CallExpression(c) if self.luna(&c.callee) == Some("array") => {
                    let [
                        Argument::Expression(Expression::Identifier(t)),
                        Argument::Expression(Expression::NumericLiteral(n)),
                    ] = &c.arguments[..]
                    else {
                        return None;
                    };
                    let count = n.value;
                    if count < 1.0 || count.fract() != 0.0 || count > 65536.0 {
                        return None;
                    }
                    (self.luna.get(&self.symbol(t)?)?, count as u32)
                }
                Expression::Identifier(t) => (self.luna.get(&self.symbol(t)?)?, 1),
                _ => return None,
            };
            let (size, slot) = kind(t)?;
            parts.push((name.to_string(), size, slot, count));
        }
        let (mut offset, mut align) = (0u32, 1u32);
        let mut placed = Vec::new();
        for (name, size, slot, count) in parts {
            offset = offset.div_ceil(size) * size;
            align = align.max(size);
            placed.push((name, size, slot, count, offset));
            offset += size * count;
        }
        let total = offset.div_ceil(align) * align;
        let mut layout = Layout {
            access: HashMap::new(),
            slots: Vec::new(),
        };
        // In field order, the setter after the getter: a later name wins, as on the view.
        for (name, size, slot, count, offset) in placed {
            let setter = format!("set{}{}", name[..1].to_ascii_uppercase(), &name[1..]);
            let (get, set) = match slot {
                Some(slot) => {
                    let field = Field {
                        slot,
                        stride: total / size,
                        offset: offset / size,
                        array: count > 1,
                    };
                    if !layout.slots.contains(&slot) {
                        layout.slots.push(slot);
                    }
                    (Access::Get(field), Access::Set(field))
                }
                None => (Access::Other, Access::Other),
            };
            layout.access.insert(name, get);
            layout.access.insert(setter, set);
        }
        if layout.access.contains_key("__luna_column") {
            return None;
        }
        Some(layout)
    }

    fn frame(&self) -> (usize, bool) {
        *self.frames.last().expect("the module frame")
    }

    fn name(&mut self, what: &str) -> String {
        self.names += 1;
        format!("__luna_{what}{}", self.names)
    }

    /// The view and accessor `call` calls, if the rewrite may replace the call.
    fn accessor(&self, call: &CallExpression<'a>) -> Option<(SymbolId, Access)> {
        let Expression::StaticMemberExpression(m) = &call.callee else {
            return None;
        };
        let Expression::Identifier(object) = &m.object else {
            return None;
        };
        let symbol = self.symbol(object)?;
        let view = self.views.get(&symbol)?;
        if call.optional || m.optional || view.frame != self.frame().0 {
            return None;
        }
        if call.arguments.iter().any(Argument::is_spread) {
            return None;
        }
        let access = self.layouts[&view.layout].access.get(m.property.name)?;
        let arity =
            |f: &Field, extra: usize| call.arguments.len() == 1 + usize::from(f.array) + extra;
        match access {
            Access::Get(f) if arity(f, 0) => Some((symbol, *access)),
            Access::Set(f) if arity(f, 1) && view.writes => Some((symbol, *access)),
            _ => None,
        }
    }

    /// The element `row * stride + offset (+ k)` the accessor indexes, as the parts of the
    /// index: a literal for a literal row and `k`; in a counted loop over `row`, a name the
    /// loop computes per iteration; else the accessor's own expression.
    fn index(&mut self, f: &Field, row: &Expression, k: Option<&Expression>) -> Vec<Part> {
        // Where the row is an integer (a literal, or a counted loop's counter) the index is
        // computed ahead, and a literal `k` joins the offset: the sums are exact.
        let k_literal = k.and_then(whole);
        let (offset, k) = match k_literal {
            Some(kv) => (f.offset + kv as u32, None),
            None => (f.offset, k),
        };
        let base = if let Some(r) = whole(row) {
            Some(format!(
                "{}",
                (r * f64::from(f.stride) + f64::from(offset)) as u64
            ))
        } else if let Expression::Identifier(i) = row
            && let Some(counter) = self.symbol(i)
            && let Some(at) = self.loops.iter().rposition(|l| l.counter == counter)
        {
            Some(self.loop_index(at, f.stride, offset))
        } else {
            None
        };
        let mut parts = match base {
            Some(base) => vec![Part::Text(base)],
            // Not known to be an integer: the accessor's own expression, `+ 0` left out, since
            // an index of -0 names the same element as 0.
            None => {
                let scaled = match f.offset {
                    0 => format!(") * {}", f.stride),
                    o => format!(") * {} + {o}", f.stride),
                };
                let k_text = match (k, k_literal) {
                    (None, Some(kv)) => format!(" + {}", kv as u64),
                    _ => String::new(),
                };
                vec![
                    Part::Text("(".into()),
                    Part::Keep(row.span()),
                    Part::Text(scaled + &k_text),
                ]
            }
        };
        if let Some(k) = k {
            parts.push(Part::Text(" + (".into()));
            parts.push(Part::Keep(k.span()));
            parts.push(Part::Text(")".into()));
        }
        parts
    }

    /// Replaces the text of `span` by `parts`: their text in place of what is between the
    /// expressions they keep.
    fn rewrite(&mut self, span: Span, parts: Vec<Part>) {
        let mut text = String::new();
        let mut at = span.start;
        for part in parts {
            match part {
                Part::Text(t) => text += &t,
                Part::Keep(kept) => {
                    self.edits
                        .replace(at, kept.start, std::mem::take(&mut text));
                    at = kept.end;
                }
            }
        }
        self.edits.replace(at, span.end, text);
    }

    /// The name holding `counter * stride + offset` in the body of loop `at`.
    fn loop_index(&mut self, at: usize, stride: u32, offset: u32) -> String {
        let found = self.loops[at]
            .indices
            .iter()
            .find(|(s, o, _)| (*s, *o) == (stride, offset));
        if let Some((_, _, name)) = found {
            return name.clone();
        }
        let name = self.name("at");
        self.loops[at].indices.push((stride, offset, name.clone()));
        name
    }

    /// The view a declarator declares (`const v = chunk.read(H)` or `chunk.write(H)`), its
    /// layout, and whether the system's query writes its term.
    fn declares(&self, d: &VariableDeclarator<'a>) -> Option<(SymbolId, SymbolId, bool)> {
        let BindingPattern::BindingIdentifier(id) = &d.id else {
            return None;
        };
        let Some(Expression::CallExpression(call)) = &d.init else {
            return None;
        };
        let Expression::StaticMemberExpression(m) = &call.callee else {
            return None;
        };
        let Expression::Identifier(chunk) = &m.object else {
            return None;
        };
        let [h] = &call.arguments[..] else {
            return None;
        };
        let h = identifier(h)?;
        let read_or_write = matches!(m.property.name, "read" | "write");
        let terms = self.chunks.get(&self.symbol(chunk)?)?;
        let h = self.symbol(h)?;
        let ok = read_or_write && !call.optional && !m.optional && self.layouts.contains_key(&h);
        let writes = terms.as_ref().and_then(|t| t.get(&h)) == Some(&Term::Write);
        ok.then_some((id.symbol_id.get()?, h, writes))
    }

    /// The first parameter of the `run` of a `system({ … })` call, and the terms of its query.
    #[allow(clippy::type_complexity)]
    fn run_parameter(
        &self,
        call: &CallExpression<'a>,
    ) -> Option<(SymbolId, Option<HashMap<SymbolId, Term>>)> {
        if self.luna(&call.callee) != Some("system") {
            return None;
        }
        let Some(Argument::Expression(Expression::ObjectExpression(desc))) = call.arguments.first()
        else {
            return None;
        };
        let params = match property(desc, "run")? {
            Expression::FunctionExpression(f) => &f.params,
            Expression::ArrowFunctionExpression(f) => &f.params,
            _ => return None,
        };
        let BindingPattern::BindingIdentifier(chunk) = &params.items.first()?.pattern else {
            return None;
        };
        let chunk = chunk.symbol_id.get()?;
        if self.mutated(chunk) {
            return None;
        }
        Some((chunk, self.terms(desc)))
    }

    /// The query's terms by handle, as the runtime keys its views (a later list wins), if every
    /// list is a literal of handles that cannot be another name for a handle of this file.
    fn terms(&self, desc: &ObjectExpression<'a>) -> Option<HashMap<SymbolId, Term>> {
        let mut terms = HashMap::new();
        let Some(query) = property(desc, "query") else {
            return Some(terms);
        };
        let Expression::ObjectExpression(query) = query else {
            return None;
        };
        let lists = [
            ("read", Term::Read),
            ("write", Term::Write),
            ("writeMarked", Term::Marked),
        ];
        for (key, term) in lists {
            let Some(list) = property(query, key) else {
                continue;
            };
            let Expression::ArrayExpression(list) = list else {
                return None;
            };
            for e in &list.elements {
                let ArrayExpressionElement::Expression(Expression::Identifier(h)) = e else {
                    return None;
                };
                let h = self.symbol(h)?;
                if !self.layouts.contains_key(&h) && !self.contracts.contains(&h) {
                    return None;
                }
                terms.insert(h, term);
            }
        }
        Some(terms)
    }

    /// The counter of a `for` loop whose counter is declared with `let` from an integer literal
    /// and changes only by the loop's update, `i++` or `++i`.
    fn counter(&self, it: &ForStatement<'a>) -> Option<SymbolId> {
        let Some(Expression::UpdateExpression(u)) = &it.update else {
            return None;
        };
        let SimpleAssignmentTarget::AssignmentTargetIdentifier(i) = &u.argument else {
            return None;
        };
        let counter = self.symbol(i)?;
        let Some(ForStatementInit::VariableDeclaration(init)) = &it.init else {
            return None;
        };
        let starts = init.declarations.iter().any(|d| {
            let named = matches!(&d.id, BindingPattern::BindingIdentifier(id)
                if id.symbol_id.get() == Some(counter));
            let integer = matches!(&d.init, Some(Expression::NumericLiteral(n))
                if n.value.fract() == 0.0);
            named && integer
        });
        let one_write = self.writes(counter) == 1;
        let up = u.operator == UpdateOperator::Increment;
        let ok = init.kind == VariableDeclarationKind::Let && starts && one_write && up;
        ok.then_some(counter)
    }

    /// Enters a function; returns the loops of the function it is nested in.
    fn push_frame(&mut self, rewritable: bool) -> Vec<Loop> {
        self.frames.push((self.next_frame, rewritable));
        self.next_frame += 1;
        std::mem::take(&mut self.loops)
    }

    fn pop_frame(&mut self, loops: Vec<Loop>) {
        self.frames.pop();
        self.loops = loops;
    }

    /// Whether `call` stays in the script: a call of a view's accessor, or `chunk.read` and
    /// `chunk.write` of a `run`'s chunk.
    fn stays(&self, call: &CallExpression<'a>) -> bool {
        let Expression::StaticMemberExpression(m) = &call.callee else {
            return false;
        };
        let Expression::Identifier(object) = &m.object else {
            return false;
        };
        let Some(symbol) = self.symbol(object) else {
            return false;
        };
        let term = matches!(m.property.name, "read" | "write");
        self.views.contains_key(&symbol) || (term && self.chunks.contains_key(&symbol))
    }

    /// Registers the views `declaration` declares, and the declaration of their columns, which
    /// follows it.
    fn views_declared(&mut self, declaration: &VariableDeclaration<'a>) {
        let (frame, rewritable) = self.frame();
        if declaration.kind != VariableDeclarationKind::Const || !rewritable {
            return;
        }
        let mut columns_of = Vec::new();
        for d in &declaration.declarations {
            let Some((symbol, layout, writes)) = self.declares(d) else {
                continue;
            };
            let view = self.analysis.symbol_name(symbol).to_string();
            let mut columns = HashMap::new();
            for slot in self.layouts[&layout].slots.clone() {
                let name = self.name("col");
                columns_of.push((view.clone(), name.clone(), slot, writes));
                columns.insert(slot, name);
            }
            let view = View {
                layout,
                frame,
                writes,
                columns,
            };
            self.views.insert(symbol, view);
        }
        if !columns_of.is_empty() {
            self.columns
                .push((frame, (declaration.span.end, columns_of)));
        }
    }
}

impl<'a> Visit<'a> for Inline<'_, 'a> {
    fn visit_call_expression(&mut self, it: &'a CallExpression<'a>) {
        if let Some((chunk, terms)) = self.run_parameter(it) {
            self.chunks.insert(chunk, terms);
        }
        walk::walk_call_expression(self, it);
    }

    fn visit_chain_expression(&mut self, it: &'a ChainExpression<'a>) {
        walk::walk_chain_expression(self, it);
        if matches!(it.expression, ChainElement::CallExpression(_)) {
            self.calls.extend(self.frames.iter().map(|(f, _)| *f));
        }
    }

    fn visit_function(&mut self, it: &'a Function<'a>) {
        let loops = self.push_frame(!it.r#async && !it.generator);
        walk::walk_function(self, it);
        self.pop_frame(loops);
    }

    fn visit_arrow_function_expression(&mut self, it: &'a ArrowFunctionExpression<'a>) {
        let loops = self.push_frame(!it.r#async);
        walk::walk_arrow_function_expression(self, it);
        self.pop_frame(loops);
    }

    fn visit_class(&mut self, it: &'a Class<'a>) {
        // Field initialisers and static blocks run when the class says, not in this call.
        let loops = self.push_frame(false);
        walk::walk_class(self, it);
        self.pop_frame(loops);
    }

    fn visit_for_statement(&mut self, it: &'a ForStatement<'a>) {
        let counter = self.counter(it);
        if let Some(init) = &it.init {
            self.in_for_init = true;
            self.visit_for_statement_init(init);
            self.in_for_init = false;
        }
        if let Some(test) = &it.test {
            self.visit_expression(test);
        }
        if let Some(update) = &it.update {
            self.visit_expression(update);
        }
        let Some(counter) = counter else {
            self.visit_statement(&it.body);
            return;
        };
        self.loops.push(Loop {
            counter,
            indices: Vec::new(),
        });
        self.visit_statement(&it.body);
        let indices = self.loops.pop().expect("this loop").indices;
        if indices.is_empty() {
            return;
        }
        let i = self.analysis.symbol_name(counter);
        let each = indices.iter().map(|(stride, offset, name)| match offset {
            0 => format!("{name} = {i} * {stride}"),
            o => format!("{name} = {i} * {stride} + {o}"),
        });
        let decl = format!("const {};", each.collect::<Vec<_>>().join(", "));
        let body = it.body.span();
        match &it.body {
            Statement::BlockStatement(_) => self.edits.insert(body.start + 1, decl),
            _ => {
                self.edits.insert(body.start, format!("{{{decl}"));
                self.edits.insert(body.end, "}");
            }
        }
    }

    fn visit_variable_declaration(&mut self, it: &'a VariableDeclaration<'a>) {
        let in_for_init = std::mem::take(&mut self.in_for_init);
        walk::walk_variable_declaration(self, it);
        if !in_for_init {
            self.views_declared(it);
        }
    }

    fn visit_expression(&mut self, it: &'a Expression<'a>) {
        walk::walk_expression(self, it);
        let host = match it {
            Expression::CallExpression(call) => !self.stays(call),
            Expression::NewExpression(_) | Expression::TaggedTemplateExpression(_) => true,
            _ => false,
        };
        if host {
            self.calls.extend(self.frames.iter().map(|(f, _)| *f));
        }
        let Expression::CallExpression(call) = it else {
            return;
        };
        let Some((symbol, Access::Get(f))) = self.accessor(call) else {
            return;
        };
        let column = self.views[&symbol].columns[&f.slot].clone();
        let mut args = call.arguments.iter().filter_map(Argument::as_expression);
        let row = args.next().expect("the row");
        let mut parts = vec![Part::Text(format!("{column}["))];
        parts.extend(self.index(&f, row, args.next()));
        parts.push(Part::Text("]".into()));
        self.rewrite(call.span, parts);
    }

    fn visit_expression_statement(&mut self, it: &'a ExpressionStatement<'a>) {
        walk::walk_expression_statement(self, it);
        let Expression::CallExpression(call) = &it.expression else {
            return;
        };
        let Some((symbol, Access::Set(f))) = self.accessor(call) else {
            return;
        };
        let column = self.views[&symbol].columns[&f.slot].clone();
        let mut args = call.arguments.iter().filter_map(Argument::as_expression);
        let row = args.next().expect("the row");
        let k = if f.array { args.next() } else { None };
        let value = args.next().expect("the value");
        let mut parts = vec![Part::Text(format!("{column}["))];
        parts.extend(self.index(&f, row, k));
        parts.push(Part::Text("] = ".into()));
        parts.push(Part::Keep(value.span()));
        self.rewrite(call.span, parts);
    }
}
