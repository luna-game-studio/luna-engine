//! Turns view accessor calls in a system's `run` into typed-array indexing.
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
//! A float setter stores a NaN as the literal `NaN`, as the accessor does.

use std::collections::{HashMap, HashSet};

use oxc_allocator::{Allocator, TakeIn};
use oxc_ast::ast::*;
use oxc_ast::builder::AstBuilder;
use oxc_ast_visit::VisitMut;
use oxc_ast_visit::walk_mut;
use oxc_semantic::{ScopeFlags, Scoping, SymbolId};
use oxc_span::SPAN;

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
struct View<'a> {
    layout: SymbolId,
    frame: usize,
    /// Whether the system's query writes its term, unmarked.
    writes: bool,
    /// The column array per slot.
    columns: HashMap<u32, &'a str>,
    /// The variable its `f32` and `f64` setters hold their value in, to store a NaN as `NaN`.
    nan: Option<&'a str>,
}

/// A `for` loop whose counter is an integer throughout its body.
struct Loop<'a> {
    counter: SymbolId,
    /// The element indices its body uses: stride, offset and the name holding the index.
    indices: Vec<(u32, u32, &'a str)>,
}

/// How a system's query names a handle: `read`, `write` or `writeMarked`.
#[derive(Clone, Copy, PartialEq)]
enum Term {
    Read,
    Write,
    Marked,
}

struct Inline<'a, 's> {
    ast: AstBuilder<'a>,
    allocator: &'a Allocator,
    scoping: &'s Scoping,
    /// Local symbols of `luna`'s named imports, by their imported name.
    luna: HashMap<SymbolId, String>,
    /// Symbols imported from contract modules (not `luna`, not the module's own files): handles
    /// of their own, never another name for a handle of this file.
    contracts: HashSet<SymbolId>,
    layouts: HashMap<SymbolId, Layout>,
    /// First parameters of `run` functions given to `system()`, with the query's terms by
    /// handle when the query is a literal of handles.
    chunks: HashMap<SymbolId, Option<HashMap<SymbolId, Term>>>,
    views: HashMap<SymbolId, View<'a>>,
    /// Enclosing functions: id and whether views declared in it may be rewritten.
    frames: Vec<(usize, bool)>,
    next_frame: usize,
    /// Enclosing counted loops of the current function.
    loops: Vec<Loop<'a>>,
    names: usize,
    changed: bool,
    /// Frames with code that may reach the host (a call other than a view's or `chunk.read`
    /// and `chunk.write`, `new`, a tagged template), in them or in functions nested in them.
    calls: HashSet<usize>,
    /// The frame of each column name.
    columns: HashMap<&'a str, usize>,
}

/// Rewrites `program`'s view accessor calls; true if it changed anything. `text` is the
/// source, checked for the prefix of the names the rewrite adds.
pub(crate) fn views<'a>(
    allocator: &'a Allocator,
    program: &mut Program<'a>,
    scoping: &Scoping,
    text: &str,
) -> bool {
    if text.contains("__luna_") {
        return false;
    }
    let mut inline = Inline {
        ast: AstBuilder::new(allocator),
        allocator,
        scoping,
        luna: HashMap::new(),
        contracts: HashSet::new(),
        layouts: HashMap::new(),
        chunks: HashMap::new(),
        views: HashMap::new(),
        frames: vec![(0, false)],
        next_frame: 1,
        loops: Vec::new(),
        names: 0,
        changed: false,
        calls: HashSet::new(),
        columns: HashMap::new(),
    };
    inline.top_level(program);
    if inline.layouts.is_empty() {
        return false;
    }
    inline.visit_program(program);
    let fixed = inline
        .columns
        .iter()
        .filter(|(_, f)| !inline.calls.contains(f));
    let fixed = fixed.map(|(name, _)| *name).collect();
    Fixed { fixed }.visit_program(program);
    inline.changed
}

/// Makes the column `let`s of views in functions that cannot reach the host `const`s without
/// the rebind callback: nothing can move their memory during the call, and an engine keeps a
/// `const` in a register where it reloads a variable a closure may set.
struct Fixed<'a> {
    fixed: HashSet<&'a str>,
}

impl<'a> VisitMut<'a> for Fixed<'a> {
    fn visit_variable_declaration(&mut self, it: &mut VariableDeclaration<'a>) {
        walk_mut::walk_variable_declaration(self, it);
        let column = |d: &VariableDeclarator| match &d.id {
            BindingPattern::BindingIdentifier(id) => self.fixed.contains(id.name.as_str()),
            _ => false,
        };
        if it.kind != VariableDeclarationKind::Let || !it.declarations.iter().all(column) {
            return;
        }
        it.kind = VariableDeclarationKind::Const;
        for d in &mut it.declarations {
            if let Some(Expression::CallExpression(call)) = &mut d.init {
                call.arguments.truncate(2);
            }
        }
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

impl<'a> Inline<'a, '_> {
    /// The symbol `ident` refers to.
    fn symbol(&self, ident: &IdentifierReference) -> Option<SymbolId> {
        let r = ident.reference_id.get()?;
        self.scoping.get_reference(r).symbol_id()
    }

    /// The `luna` export `e` names, if it is an identifier imported from `luna`.
    fn luna(&self, e: &Expression) -> Option<&str> {
        let Expression::Identifier(ident) = e else {
            return None;
        };
        self.luna.get(&self.symbol(ident)?).map(String::as_str)
    }

    /// `luna`'s imports, contract modules' imports, and the top-level component handles with
    /// literal layouts.
    fn top_level(&mut self, program: &Program<'a>) {
        for s in &program.body {
            let Statement::ImportDeclaration(d) = s else {
                continue;
            };
            let from = d.source.value.as_str().unwrap_or("./");
            let contract = !(from == "luna" || from.starts_with("./") || from.starts_with("../"));
            for spec in d.specifiers.iter().flatten() {
                if let ImportDeclarationSpecifier::ImportSpecifier(spec) = spec
                    && let Some(local) = spec.local.symbol_id.get()
                {
                    if from == "luna" {
                        let name = spec.imported.name().as_str().to_string();
                        self.luna.insert(local, name);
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
                    && let Some(Argument::ObjectExpression(fields)) = call.arguments.get(1)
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
            let name = key.name.as_str();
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
                    let [Argument::Identifier(t), Argument::NumericLiteral(n)] = &c.arguments[..]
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

    fn name(&mut self, what: &str) -> &'a str {
        self.names += 1;
        self.allocator
            .alloc_str(&format!("__luna_{what}{}", self.names))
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
        if call
            .arguments
            .iter()
            .any(|a| matches!(a, Argument::SpreadElement(_)))
        {
            return None;
        }
        let access = self.layouts[&view.layout]
            .access
            .get(m.property.name.as_str())?;
        let arity =
            |f: &Field, extra: usize| call.arguments.len() == 1 + usize::from(f.array) + extra;
        match access {
            Access::Get(f) if arity(f, 0) => Some((symbol, *access)),
            Access::Set(f) if arity(f, 1) && view.writes => Some((symbol, *access)),
            _ => None,
        }
    }

    fn number(&self, n: f64) -> Expression<'a> {
        Expression::new_numeric_literal(SPAN, n, None, NumberBase::Decimal, &self.ast)
    }

    fn identifier(&self, name: &'a str) -> Expression<'a> {
        Expression::new_identifier(SPAN, name, &self.ast)
    }

    fn add(&self, left: Expression<'a>, right: Expression<'a>) -> Expression<'a> {
        let op = BinaryOperator::Addition;
        Expression::new_binary_expression(SPAN, left, op, right, &self.ast)
    }

    /// `row * stride + offset`; a `+ 0` is left out, since an index of -0 names the same
    /// element as 0.
    fn scaled(&self, stride: u32, offset: u32, row: Expression<'a>) -> Expression<'a> {
        let op = BinaryOperator::Multiplication;
        let stride = self.number(f64::from(stride));
        let mul = Expression::new_binary_expression(SPAN, row, op, stride, &self.ast);
        match offset {
            0 => mul,
            o => self.add(mul, self.number(f64::from(o))),
        }
    }

    /// The element `row * stride + offset (+ k)` the accessor indexes: a literal for a literal
    /// row and `k`; in a counted loop over `row`, a name the loop computes per iteration.
    fn index(
        &mut self,
        f: &Field,
        row: Expression<'a>,
        k: Option<Expression<'a>>,
    ) -> Expression<'a> {
        // Where the row is an integer (a literal, or a counted loop's counter) the index is
        // computed ahead, and a literal `k` joins the offset: the sums are exact.
        let k_literal = k.as_ref().and_then(whole);
        let (offset, k) = match k_literal {
            Some(kv) => (f.offset + kv as u32, None),
            None => (f.offset, k),
        };
        let base = if let Some(r) = whole(&row) {
            Some(self.number(r * f64::from(f.stride) + f64::from(offset)))
        } else if let Expression::Identifier(i) = &row
            && let Some(counter) = self.symbol(i)
            && let Some(at) = self.loops.iter().rposition(|l| l.counter == counter)
        {
            let name = self.loop_index(at, f.stride, offset);
            Some(self.identifier(name))
        } else {
            None
        };
        let (base, k) = match base {
            Some(base) => (base, k),
            // Not known to be an integer: the accessor's own expression.
            None => (
                self.scaled(f.stride, f.offset, row),
                k.or_else(|| k_literal.map(|kv| self.number(kv))),
            ),
        };
        match k {
            Some(k) => self.add(base, k),
            None => base,
        }
    }

    /// The name holding `counter * stride + offset` in the body of loop `at`.
    fn loop_index(&mut self, at: usize, stride: u32, offset: u32) -> &'a str {
        let found = self.loops[at]
            .indices
            .iter()
            .find(|(s, o, _)| (*s, *o) == (stride, offset));
        if let Some(&(_, _, name)) = found {
            return name;
        }
        let name = self.name("at");
        self.loops[at].indices.push((stride, offset, name));
        name
    }

    /// `name = view.__luna_column(slot, write, (__luna_to) => name = __luna_to)`.
    fn column(
        &self,
        view: &'a str,
        name: &'a str,
        slot: u32,
        write: bool,
    ) -> VariableDeclarator<'a> {
        let ast = &self.ast;
        let callee = Expression::new_static_member_expression(
            SPAN,
            self.identifier(view),
            IdentifierName::new(SPAN, "__luna_column", ast),
            false,
            ast,
        );
        let mut args = oxc_allocator::Vec::new_in(ast);
        args.push(Argument::from(self.number(f64::from(slot))));
        args.push(Argument::from(Expression::new_boolean_literal(
            SPAN, write, ast,
        )));
        // The runtime hands the column again through it when it rebinds the view in the call.
        let to = "__luna_to";
        let param = FormalParameter::new(
            SPAN,
            oxc_allocator::Vec::new_in(ast),
            BindingPattern::new_binding_identifier(SPAN, to, ast),
            None,
            None,
            false,
            None,
            false,
            false,
            ast,
        );
        let mut items = oxc_allocator::Vec::new_in(ast);
        items.push(param);
        let kind = FormalParameterKind::ArrowFormalParameters;
        let params = FormalParameters::boxed(SPAN, kind, items, None, ast);
        let target = AssignmentTarget::new_assignment_target_identifier(SPAN, name, ast);
        let assign = AssignmentOperator::Assign;
        let value = self.identifier(to);
        let body = ArrowFunctionBody::new_assignment_expression(SPAN, assign, target, value, ast);
        let rebind =
            Expression::new_arrow_function_expression(SPAN, false, None, params, None, body, ast);
        args.push(Argument::from(rebind));
        let init = Expression::new_call_expression(SPAN, callee, None, args, false, ast);
        let id = BindingPattern::new_binding_identifier(SPAN, name, ast);
        VariableDeclarator::new(SPAN, id, None, Some(init), false, ast)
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
        let [Argument::Identifier(h)] = &call.arguments[..] else {
            return None;
        };
        let read_or_write = matches!(m.property.name.as_str(), "read" | "write");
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
        let Some(Argument::ObjectExpression(desc)) = call.arguments.first() else {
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
        if self.scoping.symbol_is_mutated(chunk) {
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
                let ArrayExpressionElement::Identifier(h) = e else {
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
        let refs = self.scoping.get_resolved_references(counter);
        let one_write = refs.filter(|r| r.is_write()).count() == 1;
        let up = u.operator == UpdateOperator::Increment;
        let ok = init.kind == VariableDeclarationKind::Let && starts && one_write && up;
        ok.then_some(counter)
    }

    /// Enters a function; returns the loops of the function it is nested in.
    fn push_frame(&mut self, rewritable: bool) -> Vec<Loop<'a>> {
        self.frames.push((self.next_frame, rewritable));
        self.next_frame += 1;
        std::mem::take(&mut self.loops)
    }

    fn pop_frame(&mut self, loops: Vec<Loop<'a>>) {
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
        let term = matches!(m.property.name.as_str(), "read" | "write");
        self.views.contains_key(&symbol) || (term && self.chunks.contains_key(&symbol))
    }

    /// Registers the views `declaration` declares and returns the `let`s of their columns and
    /// of the variables their float setters use, which follow it.
    fn views_declared(&mut self, declaration: &VariableDeclaration<'a>) -> Vec<Statement<'a>> {
        let (frame, rewritable) = self.frame();
        if declaration.kind != VariableDeclarationKind::Const || !rewritable {
            return Vec::new();
        }
        let mut decls = oxc_allocator::Vec::new_in(&self.ast);
        let mut nans = oxc_allocator::Vec::new_in(&self.ast);
        for d in &declaration.declarations {
            let Some((symbol, layout, writes)) = self.declares(d) else {
                continue;
            };
            let view: &'a str = self.allocator.alloc_str(self.scoping.symbol_name(symbol));
            let mut columns = HashMap::new();
            for slot in self.layouts[&layout].slots.clone() {
                let name = self.name("col");
                decls.push(self.column(view, name, slot, writes));
                columns.insert(slot, name);
                self.columns.insert(name, frame);
            }
            let floats = self.layouts[&layout].slots.iter().any(|s| *s >= 6);
            let nan = (writes && floats).then(|| self.name("nan"));
            if let Some(name) = nan {
                let id = BindingPattern::new_binding_identifier(SPAN, name, &self.ast);
                nans.push(VariableDeclarator::new(
                    SPAN, id, None, None, false, &self.ast,
                ));
            }
            let view = View {
                layout,
                frame,
                writes,
                columns,
                nan,
            };
            self.views.insert(symbol, view);
        }
        let kind = VariableDeclarationKind::Let;
        [decls, nans]
            .into_iter()
            .filter(|d| !d.is_empty())
            .map(|d| Statement::new_variable_declaration(SPAN, kind, d, false, &self.ast))
            .collect()
    }

    /// `(nan = value) === nan ? nan : NaN`: a float setter's value, a NaN stored as `NaN`.
    fn nan_as_literal(&self, nan: &'a str, value: Expression<'a>) -> Expression<'a> {
        let ast = &self.ast;
        let target = AssignmentTarget::new_assignment_target_identifier(SPAN, nan, ast);
        let assign = AssignmentOperator::Assign;
        let set = Expression::new_assignment_expression(SPAN, assign, target, value, ast);
        let set = Expression::new_parenthesized_expression(SPAN, set, ast);
        let op = BinaryOperator::StrictEquality;
        let test = Expression::new_binary_expression(SPAN, set, op, self.identifier(nan), ast);
        let literal = self.identifier("NaN");
        Expression::new_conditional_expression(SPAN, test, self.identifier(nan), literal, ast)
    }

    /// `const <name> = counter * stride + offset, …` for the indices a loop's body uses.
    fn loop_indices(&self, counter: SymbolId, indices: Vec<(u32, u32, &'a str)>) -> Statement<'a> {
        let ast = &self.ast;
        let i: &'a str = self.allocator.alloc_str(self.scoping.symbol_name(counter));
        let mut decls = oxc_allocator::Vec::new_in(ast);
        for (stride, offset, name) in indices {
            let index = self.scaled(stride, offset, self.identifier(i));
            let id = BindingPattern::new_binding_identifier(SPAN, name, ast);
            decls.push(VariableDeclarator::new(
                SPAN,
                id,
                None,
                Some(index),
                false,
                ast,
            ));
        }
        let kind = VariableDeclarationKind::Const;
        Statement::new_variable_declaration(SPAN, kind, decls, false, ast)
    }
}

impl<'a> VisitMut<'a> for Inline<'a, '_> {
    fn visit_call_expression(&mut self, it: &mut CallExpression<'a>) {
        if let Some((chunk, terms)) = self.run_parameter(it) {
            self.chunks.insert(chunk, terms);
        }
        walk_mut::walk_call_expression(self, it);
    }

    fn visit_chain_expression(&mut self, it: &mut ChainExpression<'a>) {
        walk_mut::walk_chain_expression(self, it);
        if matches!(it.expression, ChainElement::CallExpression(_)) {
            self.calls.extend(self.frames.iter().map(|(f, _)| *f));
        }
    }

    fn visit_function(&mut self, it: &mut Function<'a>, flags: ScopeFlags) {
        let loops = self.push_frame(!it.r#async && !it.generator);
        walk_mut::walk_function(self, it, flags);
        self.pop_frame(loops);
    }

    fn visit_arrow_function_expression(&mut self, it: &mut ArrowFunctionExpression<'a>) {
        let loops = self.push_frame(!it.r#async);
        walk_mut::walk_arrow_function_expression(self, it);
        self.pop_frame(loops);
    }

    fn visit_class(&mut self, it: &mut Class<'a>) {
        // Field initialisers and static blocks run when the class says, not in this call.
        let loops = self.push_frame(false);
        walk_mut::walk_class(self, it);
        self.pop_frame(loops);
    }

    fn visit_for_statement(&mut self, it: &mut ForStatement<'a>) {
        let counter = self.counter(it);
        if let Some(init) = &mut it.init {
            self.visit_for_statement_init(init);
        }
        if let Some(test) = &mut it.test {
            self.visit_expression(test);
        }
        if let Some(update) = &mut it.update {
            self.visit_expression(update);
        }
        let Some(counter) = counter else {
            self.visit_statement(&mut it.body);
            return;
        };
        self.loops.push(Loop {
            counter,
            indices: Vec::new(),
        });
        self.visit_statement(&mut it.body);
        let indices = self.loops.pop().expect("this loop").indices;
        if indices.is_empty() {
            return;
        }
        let decl = self.loop_indices(counter, indices);
        let ast = &self.ast;
        match &mut it.body {
            Statement::BlockStatement(b) => b.body.insert(0, decl),
            body => {
                let one = body.take_in(ast);
                let mut stmts = oxc_allocator::Vec::new_in(ast);
                stmts.push(decl);
                stmts.push(one);
                *body = Statement::new_block_statement(SPAN, stmts, ast);
            }
        }
    }

    fn visit_statements(&mut self, it: &mut oxc_allocator::Vec<'a, Statement<'a>>) {
        let mut k = 0;
        while k < it.len() {
            self.visit_statement(&mut it[k]);
            let declared = match &it[k] {
                Statement::VariableDeclaration(d) => self.views_declared(d),
                _ => Vec::new(),
            };
            k += 1;
            for d in declared {
                it.insert(k, d);
                k += 1;
            }
        }
    }

    fn visit_expression(&mut self, it: &mut Expression<'a>) {
        walk_mut::walk_expression(self, it);
        let host = match &*it {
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
        let column = self.views[&symbol].columns[&f.slot];
        let Expression::CallExpression(call) = it.take_in(&self.ast) else {
            unreachable!()
        };
        let span = call.span;
        let mut args = call
            .unbox()
            .arguments
            .into_iter()
            .map(Argument::into_expression);
        let row = args.next().expect("the row");
        let index = self.index(&f, row, args.next());
        let object = self.identifier(column);
        *it = Expression::new_computed_member_expression(span, object, index, false, &self.ast);
        self.changed = true;
    }

    fn visit_expression_statement(&mut self, it: &mut ExpressionStatement<'a>) {
        walk_mut::walk_expression_statement(self, it);
        let Expression::CallExpression(call) = &it.expression else {
            return;
        };
        let Some((symbol, Access::Set(f))) = self.accessor(call) else {
            return;
        };
        let column = self.views[&symbol].columns[&f.slot];
        let nan = self.views[&symbol].nan.filter(|_| f.slot >= 6);
        let Expression::CallExpression(call) = it.expression.take_in(&self.ast) else {
            unreachable!()
        };
        let span = call.span;
        let mut args = call
            .unbox()
            .arguments
            .into_iter()
            .map(Argument::into_expression);
        let row = args.next().expect("the row");
        let k = if f.array { args.next() } else { None };
        let value = args.next().expect("the value");
        let value = match nan {
            Some(nan) => self.nan_as_literal(nan, value),
            None => value,
        };
        let index = self.index(&f, row, k);
        let ast = &self.ast;
        let object = self.identifier(column);
        let target =
            AssignmentTarget::new_computed_member_expression(SPAN, object, index, false, ast);
        let assign = AssignmentOperator::Assign;
        it.expression = Expression::new_assignment_expression(span, assign, target, value, ast);
        self.changed = true;
    }
}
