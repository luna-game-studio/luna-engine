//! Typing the values JavaScript holds by reference: records that are written or aliased, arrays
//! and maps. They live in the call's heap; a record that is only read stays a value.

use super::*;
use crate::ir::{Method, Var};

/// The most elements an array of compiled code holds, as `luna_script_rt::MAX_LEN`.
const MAX_LEN: f64 = 16777216.0;

/// `if (index < array.length)` around the first statement of its consequent: there, writing
/// `array[index]` stays within the array.
pub(super) struct Guard {
    /// Where the guarded statement starts.
    at: u32,
    array: String,
    index: String,
}

impl<'c, 'a> Fx<'c, 'a> {
    /// The text of `e` when it is a path: a name, or fields of one. Evaluating it changes
    /// nothing, and evaluating it twice gives one value while nothing is written between.
    fn path(&self, e: &Expression) -> Option<&'a str> {
        let mut at = strip(e);
        loop {
            match at {
                Expression::Identifier(_) => break,
                Expression::StaticMemberExpression(m) if !m.optional => at = strip(&m.object),
                _ => return None,
            }
        }
        let s = strip(e).span();
        Some(&self.file.text[s.start as usize..s.end as usize])
    }

    /// A new temporary's name.
    pub(super) fn temp(&mut self) -> String {
        self.temps += 1;
        format!("__o{}", self.temps)
    }

    /// A type not known yet, of `what`.
    fn var(&mut self, what: &str) -> Ty {
        let v = Var::default();
        self.vars.push((v.clone(), what.to_string()));
        Ty::Var(v)
    }

    /// The shape of an object of the heap with `fields`, made if new.
    fn object_shape(&mut self, fields: Vec<(String, Ty)>) -> usize {
        let all = self.cx.shapes.iter().chain(&self.new_shapes);
        let mut n = 0;
        for (i, s) in all.enumerate() {
            if let Shape::Object { fields: f, .. } = s
                && *f == fields
            {
                return i;
            }
            n += 1;
        }
        self.new_shapes.push(Shape::Object {
            rust: format!("Object{n}"),
            fields,
        });
        n
    }

    /// The object shape a record of shape `s` has in the heap: each field as a script reads it.
    fn object_of(&mut self, s: usize) -> R<usize> {
        let fields = match self.shape(s).clone() {
            Shape::Object { .. } => return Ok(s),
            Shape::Value { fields, .. } => (fields.iter())
                .map(|(n, t)| (n.clone(), t.stored()))
                .collect(),
            Shape::Layout { layout, .. } => {
                let mut fields = Vec::new();
                for f in &layout.fields {
                    let t = read_type(f.kind).ok_or_else(|| Why {
                        reason: Reason::Construct,
                        detail: format!("keeps 64-bit field `{}`, which holds a BigInt", f.name),
                    })?;
                    let t = t.stored();
                    let t = if f.count == 1 {
                        t
                    } else {
                        Ty::Arr(Box::new(t))
                    };
                    fields.push((f.name.clone(), t));
                }
                fields
            }
        };
        Ok(self.object_shape(fields))
    }

    /// The type an array, a map or an object's field holds a value of type `ty` as.
    fn storable(&mut self, ty: &Ty) -> R<Ty> {
        Ok(match ty.real() {
            Ty::Rec(s) => Ty::Obj(self.object_of(s)?),
            Ty::Opt(t) => Ty::Opt(Box::new(self.storable(&t)?)),
            Ty::Void => return construct("keeps `undefined` where a value is needed"),
            t => t.stored(),
        })
    }

    /// A record by value, or an optional one, as an object of the heap.
    pub(super) fn on_heap(&mut self, e: Expr) -> R<Expr> {
        let ty = match e.ty.real() {
            Ty::Rec(s) => Ty::Obj(self.object_of(s)?),
            Ty::Opt(t) => match *t {
                Ty::Rec(s) => Ty::Opt(Box::new(Ty::Obj(self.object_of(s)?))),
                _ => return Ok(e),
            },
            _ => return Ok(e),
        };
        Ok(Expr::new(ty, E::ToObj(Box::new(e))))
    }

    /// The type values of `a` and of `b` are both held as: a record by value with an object
    /// of its fields is the object, and a type not known yet is the other.
    pub(super) fn meet(&mut self, a: &Ty, b: &Ty) -> R<Option<Ty>> {
        let (a, b) = (a.real(), b.real());
        Ok(match (&a, &b) {
            (Ty::Var(x), Ty::Var(y)) if x == y => Some(a.clone()),
            (Ty::Var(v), t) | (t, Ty::Var(v)) => {
                let t = self.storable(t)?;
                v.set(t.clone());
                // An array of itself has no type.
                (!t.unknown()).then_some(t)
            }
            (Ty::Rec(r), Ty::Obj(o)) | (Ty::Obj(o), Ty::Rec(r)) => {
                (self.object_of(*r)? == *o).then_some(Ty::Obj(*o))
            }
            (Ty::Opt(x), Ty::Opt(y)) => self.meet(x, y)?.map(|t| Ty::Opt(Box::new(t))),
            (Ty::Arr(x), Ty::Arr(y)) if x.unknown() || y.unknown() => {
                self.meet(x, y)?.map(|t| Ty::Arr(Box::new(t)))
            }
            _ => join(&a, &b),
        })
    }

    /// `v` as what holds elements of type `elem` keeps it; `elem` learns its type from `v` when
    /// it is not known yet. `what` names the holder.
    fn store_as(&mut self, v: Expr, elem: &Ty, what: &str) -> R<Expr> {
        let elem = elem.real();
        if let Ty::Var(var) = &elem {
            let t = self.storable(&v.ty)?;
            if t.unknown() {
                return construct(format!(
                    "puts a value whose type is not known yet in {what}"
                ));
            }
            var.set(t.clone());
            return Ok(self.convert(v, &t));
        }
        let fits = match (&v.ty.real(), &elem) {
            (Ty::Void, Ty::Opt(_)) => true,
            (from, to) => {
                let from = self.storable(from)?;
                from == *to || matches!(to, Ty::Opt(inner) if **inner == from)
            }
        };
        if !fits {
            return construct(format!(
                "puts {} in {what} of {}",
                self.ts_name(&v.ty),
                self.ts_name(&elem)
            ));
        }
        Ok(self.convert(v, &elem))
    }

    // ---- which records need the heap ----

    /// Whether the record local `sym` of `file`, of shape `shape`, must be an object of the
    /// heap: it is written through, an array of it is changed, or another name may come to
    /// hold it. A record that is only read stays a value.
    pub(super) fn needs_heap(
        &self,
        file: usize,
        sym: SymbolId,
        shape: usize,
        depth: usize,
    ) -> bool {
        let f = &self.cx.files[file];
        let nodes = f.semantic.nodes();
        let is_array = |name: &str| match self.shape(shape) {
            Shape::Layout { layout, .. } => layout
                .field(name)
                .is_some_and(|k| layout.fields[k].count != 1),
            Shape::Value { fields, .. } | Shape::Object { fields, .. } => fields
                .iter()
                .any(|(n, t)| n == name && matches!(t, Ty::Arr(_))),
        };
        let has_array = match self.shape(shape) {
            Shape::Layout { layout, .. } => layout.fields.iter().any(|f| f.count != 1),
            Shape::Value { fields, .. } | Shape::Object { fields, .. } => {
                fields.iter().any(|(_, t)| matches!(t, Ty::Arr(_)))
            }
        };
        // The node around `id`, past parentheses and `!`.
        let around = |mut id| loop {
            id = nodes.parent_id(id);
            match nodes.kind(id) {
                AstKind::ParenthesizedExpression(_) | AstKind::TSNonNullExpression(_) => {}
                kind => return (id, kind),
            }
        };
        let written = |id, span: Span| match around(id).1 {
            AstKind::AssignmentExpression(a) => a.left.span() == span,
            AstKind::UpdateExpression(_) => true,
            _ => false,
        };
        f.scoping().get_resolved_references(sym).any(|r| {
            let at = nodes.get_node(r.node_id()).span();
            let (id, kind) = around(r.node_id());
            match kind {
                AstKind::StaticMemberExpression(m) if m.object.span().contains_inclusive(at) => {
                    if written(id, m.span) {
                        return true;
                    }
                    if !is_array(m.property.name.as_str()) {
                        return false;
                    }
                    // An array field: read in place, or it may be changed or shared.
                    let (outer, kind) = around(id);
                    match kind {
                        AstKind::StaticMemberExpression(m2)
                            if m2.object.span().contains_inclusive(m.span) =>
                        {
                            let call = matches!(around(outer).1, AstKind::CallExpression(c)
                                if c.callee.span().contains_inclusive(m2.span));
                            match m2.property.name.as_str() {
                                "length" => written(outer, m2.span),
                                "slice" | "indexOf" | "includes" => !call,
                                _ => true,
                            }
                        }
                        AstKind::ComputedMemberExpression(c)
                            if c.object.span().contains_inclusive(m.span) =>
                        {
                            written(outer, c.span)
                        }
                        AstKind::ForOfStatement(_) => false,
                        _ => true,
                    }
                }
                AstKind::UnaryExpression(u) => u.operator != UnaryOperator::LogicalNot,
                AstKind::BinaryExpression(_) => false,
                AstKind::IfStatement(i) => i.test.span() != at,
                // A spread copies numbers and shares arrays, unless the host takes the literal.
                AstKind::SpreadElement(_) => {
                    let to_host = matches!(around(around(id).0).1, AstKind::CallExpression(c)
                        if matches!(&c.callee, Expression::StaticMemberExpression(m)
                            if matches!(m.property.name.as_str(), "insert" | "send")));
                    has_array && !to_host
                }
                // What a function returns of its own is the caller's alone; a parameter it
                // returns is the caller's argument.
                AstKind::ReturnStatement(_) => {
                    let decl = f.semantic.symbol_declaration(sym);
                    matches!(decl.kind(), AstKind::FormalParameter(_))
                }
                AstKind::CallExpression(c) => {
                    let Some(k) =
                        (c.arguments.iter()).position(|a| a.span().contains_inclusive(at))
                    else {
                        return true;
                    };
                    match &c.callee {
                        // The host copies what it is handed.
                        Expression::StaticMemberExpression(m) => {
                            !matches!(m.property.name.as_str(), "insert" | "send")
                        }
                        Expression::Identifier(g) => {
                            let callee = (g.reference_id.get())
                                .and_then(|r| f.scoping().get_reference(r).symbol_id())
                                .and_then(|s| f.bound.get(&s))
                                .and_then(|start| self.cx.by_start.get(&(file, *start)));
                            let param = callee.and_then(|g| {
                                let p = self.cx.funs[*g].node.params().items.get(k)?;
                                p.pattern.get_binding_identifier()?.symbol_id.get()
                            });
                            match param {
                                Some(p) if depth < 8 => self.needs_heap(file, p, shape, depth + 1),
                                _ => true,
                            }
                        }
                        _ => true,
                    }
                }
                _ => true,
            }
        })
    }

    // ---- literals ----

    /// `[a, b, …]`.
    pub(super) fn array(&mut self, a: &'a ArrayExpression<'a>) -> R<Expr> {
        let mut items = Vec::new();
        for el in &a.elements {
            let Some(el) = el.as_expression() else {
                return construct("builds an array with holes or spreads");
            };
            items.push(self.expr(el)?);
        }
        let mut elem = self.var("an array");
        for v in &items {
            let t = self.storable(&v.ty)?;
            let Some(m) = self.meet(&elem, &t)? else {
                return construct("builds an array of values of different types");
            };
            elem = m;
        }
        let items = items.into_iter().map(|v| self.convert(v, &elem)).collect();
        Ok(Expr::new(Ty::Arr(Box::new(elem)), E::Array(items)))
    }

    /// `{ a, b, ...c }` as a new object of the heap.
    pub(super) fn object(&mut self, o: &'a ObjectExpression<'a>) -> R<Expr> {
        let spreads =
            (o.properties.iter()).any(|p| matches!(p, ObjectPropertyKind::SpreadProperty(_)));
        // Each field's name, value and whether a spread gave it; and what is evaluated first,
        // in source order, when a spread is.
        let mut fields: Vec<(String, Expr, bool)> = Vec::new();
        let mut first: Vec<(String, Expr)> = Vec::new();
        for p in &o.properties {
            match p {
                ObjectPropertyKind::SpreadProperty(s) => {
                    let src = self.expr(&s.argument)?;
                    let (tmp, parts) = self.spread(src, &mut first)?;
                    let _ = tmp;
                    for (name, v) in parts {
                        match fields.iter_mut().find(|(n, ..)| *n == name) {
                            Some(slot) => (slot.1, slot.2) = (v, true),
                            None => fields.push((name, v, true)),
                        }
                    }
                }
                ObjectPropertyKind::ObjectProperty(p) => {
                    let Some(name) = key_name(&p.key).filter(|_| !p.computed && !p.method) else {
                        return construct("builds an object with a computed name or a method");
                    };
                    let v = self.expr(&p.value)?;
                    let v = if spreads {
                        let tmp = self.temp();
                        let local = Expr::new(v.ty.clone(), E::Local(tmp.clone()));
                        first.push((tmp, v));
                        local
                    } else {
                        v
                    };
                    match fields.iter_mut().find(|(n, ..)| *n == name) {
                        Some((_, _, false)) => {
                            return construct("builds an object with a field twice");
                        }
                        Some(slot) => (slot.1, slot.2) = (v, false),
                        None => fields.push((name, v, false)),
                    }
                }
            }
        }
        let mut shape = Vec::new();
        let mut values = Vec::new();
        for (k, (name, v, _)) in fields.into_iter().enumerate() {
            let t = self.storable(&v.ty)?;
            if t.unknown() || matches!(t, Ty::Opt(_)) {
                return construct(format!(
                    "builds an object whose field `{name}` may be undefined or has no type yet"
                ));
            }
            values.push((k, self.convert(v, &t)));
            shape.push((name, t));
        }
        let shape = self.object_shape(shape);
        let object = Expr::new(
            Ty::Obj(shape),
            E::Object {
                shape,
                fields: values,
            },
        );
        Ok(with(first, object))
    }

    /// The fields a spread of `src` gives, read from a temporary `first` gains: each field's
    /// name and value as a script reads it.
    fn spread(
        &mut self,
        src: Expr,
        first: &mut Vec<(String, Expr)>,
    ) -> R<(String, Vec<(String, Expr)>)> {
        let ty = src.ty.real();
        let (Ty::Rec(s) | Ty::Obj(s)) = ty else {
            return construct(format!("spreads {}", self.ts_name(&ty)));
        };
        let tmp = self.temp();
        first.push((tmp.clone(), src));
        let local = Expr::new(ty, E::Local(tmp.clone()));
        let names: Vec<String> = (self.shape(s).names().iter())
            .map(|n| n.to_string())
            .collect();
        let mut parts = Vec::new();
        for (k, name) in names.into_iter().enumerate() {
            let v = self.field(local.clone(), k)?;
            // An array a record by value holds is made once.
            let v = if matches!(v.e, E::FieldArray(..)) {
                let tmp = self.temp();
                let local = Expr::new(v.ty.clone(), E::Local(tmp.clone()));
                first.push((tmp, v));
                local
            } else {
                v
            };
            parts.push((name, v));
        }
        Ok((tmp, parts))
    }

    /// A record of layout shape `shape` from `arg`: an object literal, which may spread
    /// records, or a record, whose fields the layout has are written as the runtime's encoder
    /// writes them.
    pub(super) fn record_of(
        &mut self,
        arg: &'a Expression<'a>,
        shape: usize,
        base: Base,
    ) -> R<Expr> {
        let Shape::Layout { layout, .. } = self.shape(shape).clone() else {
            unreachable!("records written by layout")
        };
        let literal = match strip(arg) {
            Expression::ObjectExpression(o) => Some(o),
            _ => None,
        };
        if let Some(o) = literal
            && !(o.properties.iter()).any(|p| matches!(p, ObjectPropertyKind::SpreadProperty(_)))
        {
            return self.record(o, shape, base);
        }
        let mut first: Vec<(String, Expr)> = Vec::new();
        // The values given, by name, in source order.
        let mut given: Vec<(String, Expr)> = Vec::new();
        match literal {
            None => {
                let src = self.expr(arg)?;
                given = self.spread(src, &mut first)?.1;
            }
            Some(o) => {
                for p in &o.properties {
                    match p {
                        ObjectPropertyKind::SpreadProperty(s) => {
                            let src = self.expr(&s.argument)?;
                            given.extend(self.spread(src, &mut first)?.1);
                        }
                        ObjectPropertyKind::ObjectProperty(p) => {
                            let Some(name) = key_name(&p.key).filter(|_| !p.computed && !p.method)
                            else {
                                return construct(
                                    "builds an object with a computed name or a method",
                                );
                            };
                            let v = self.expr(&p.value)?;
                            let tmp = self.temp();
                            let local = Expr::new(v.ty.clone(), E::Local(tmp.clone()));
                            first.push((tmp, v));
                            given.push((name, local));
                        }
                    }
                }
            }
        }
        let mut fields = Vec::new();
        for (name, v) in given {
            // The encoder writes the fields the layout has.
            let Some(k) = layout.field(&name) else {
                continue;
            };
            let f = &layout.fields[k];
            let values = match (f.count, v.ty.real()) {
                (1, _) => vec![self.store_value(v, f.kind)?],
                (n, Ty::Arr(elem)) => {
                    if !matches!(*elem, Ty::Num(_) | Ty::Bool) {
                        return construct(format!(
                            "writes array field `{name}` from an array of {}",
                            self.ts_name(&elem)
                        ));
                    }
                    let mut vs = Vec::new();
                    for j in 0..n {
                        let at = Expr::num(f64::from(j));
                        let el = Expr::new(
                            Ty::Opt(elem.clone()),
                            E::Method {
                                op: Method::Index,
                                recv: Box::new(v.clone()),
                                args: vec![at],
                                site: 0,
                            },
                        );
                        self.store_value(Expr::new(*elem.clone(), E::Undefined), f.kind)?;
                        vs.push(el);
                    }
                    vs
                }
                (_, t) => {
                    return construct(format!(
                        "writes array field `{name}` from {}",
                        self.ts_name(&t)
                    ));
                }
            };
            fields.push((k, values));
        }
        let record = Expr::new(
            Ty::Rec(shape),
            E::Record {
                shape,
                fields,
                base,
            },
        );
        Ok(with(first, record))
    }

    /// `new Map()`.
    pub(super) fn new_object(&mut self, n: &'a NewExpression<'a>) -> R<Expr> {
        let name = match &n.callee {
            Expression::Identifier(id) if self.symbol(id).is_none() => id.name.as_str(),
            _ => return construct("constructs an object of a class"),
        };
        match (name, n.arguments.len()) {
            ("Map", 0) => {
                let (k, v) = (self.var("a Map"), self.var("a Map"));
                Ok(Expr::new(Ty::Map(Box::new(k), Box::new(v)), E::NewMap))
            }
            ("Map", _) => construct("makes a Map from entries"),
            ("Array", _) => construct(
                "makes an array with `new Array` other than `new Array(n).fill(x)`, whose elements would be holes",
            ),
            _ => construct(format!("constructs `{name}`")),
        }
    }

    // ---- reads ----

    /// `object[index]` of an array: the element, or undefined.
    pub(super) fn index(&mut self, c: &'a ComputedMemberExpression<'a>) -> R<Expr> {
        let object = self.expr(&c.object)?;
        let Ty::Arr(elem) = object.ty.real() else {
            return construct(format!("indexes {}", self.ts_name(&object.ty)));
        };
        if elem.unknown() {
            return construct("reads an element of an array whose elements have no type yet");
        }
        let at = self.number(&c.expression)?;
        let ty = match *elem {
            Ty::Opt(t) => Ty::Opt(t),
            t => Ty::Opt(Box::new(t)),
        };
        Ok(Expr::new(
            ty,
            E::Method {
                op: Method::Index,
                recv: Box::new(object),
                args: vec![at],
                site: 0,
            },
        ))
    }

    /// `.length` of an array or `.size` of a map; `None` for another property.
    pub(super) fn heap_property(&mut self, v: &Expr, p: &str) -> Option<Expr> {
        let op = match (v.ty.real(), p) {
            (Ty::Arr(_), "length") => Method::Len,
            (Ty::Map(..), "size") => Method::MapSize,
            _ => return None,
        };
        Some(Expr::new(
            Ty::Num(N::Int53(MAX_LEN)),
            E::Method {
                op,
                recv: Box::new(v.clone()),
                args: Vec::new(),
                site: 0,
            },
        ))
    }

    /// `new Array(n).fill(x)`; `None` when the call is another.
    pub(super) fn filled(&mut self, c: &'a CallExpression<'a>) -> R<Option<Expr>> {
        let Expression::StaticMemberExpression(m) = &c.callee else {
            return Ok(None);
        };
        let Expression::NewExpression(n) = strip(&m.object) else {
            return Ok(None);
        };
        let array = matches!(&n.callee, Expression::Identifier(id)
            if id.name == "Array" && self.symbol(id).is_none());
        if !array || m.property.name != "fill" {
            return Ok(None);
        }
        let (Some(len), 1, Some(x), 1) = (
            n.arguments.first().and_then(Argument::as_expression),
            n.arguments.len(),
            c.arguments.first().and_then(Argument::as_expression),
            c.arguments.len(),
        ) else {
            return construct("makes an array with `new Array` other than `new Array(n).fill(x)`");
        };
        let len = self.number(len)?;
        let x = self.expr(x)?;
        let elem = self.storable(&x.ty)?;
        if elem.unknown() {
            return construct("fills an array with a value whose type is not known yet");
        }
        let x = self.convert(x, &elem);
        let site = self.site(c.span.start);
        Ok(Some(Expr::new(
            Ty::Arr(Box::new(elem)),
            E::Filled {
                site,
                len: Box::new(len),
                value: Box::new(x),
            },
        )))
    }

    /// `recv.p(args)` of an array or a map.
    pub(super) fn method(
        &mut self,
        recv: Expr,
        p: &str,
        args: &[&'a Expression<'a>],
        span: Span,
    ) -> R<Expr> {
        let ty = recv.ty.real();
        // The array a record by value holds is made anew at each read: changing it changes
        // nothing a later read sees.
        if matches!(recv.e, E::FieldArray(..)) && matches!(p, "push" | "pop" | "splice" | "fill") {
            return construct(format!(
                "calls `.{p}` of an array a record luna holds by value has"
            ));
        }
        let site = self.site(span.start);
        let int = Ty::Num(N::Int53(MAX_LEN));
        let (op, values, result) = match (&ty, p) {
            (Ty::Arr(elem), "push") => {
                let [x] = args else {
                    return construct("calls `push` with other than one value");
                };
                let x = self.expr(x)?;
                (Method::Push, vec![self.store_as(x, elem, "an array")?], int)
            }
            (Ty::Arr(elem), "pop") if args.is_empty() => {
                let t = match elem.real() {
                    Ty::Opt(t) => Ty::Opt(t),
                    t => Ty::Opt(Box::new(t)),
                };
                (Method::Pop, Vec::new(), t)
            }
            (Ty::Arr(_), "slice") if args.len() <= 2 => {
                let mut vs = Vec::new();
                for a in args {
                    vs.push(self.number(a)?);
                }
                (Method::Slice, vs, ty.clone())
            }
            (Ty::Arr(elem), "splice") if !args.is_empty() => {
                let mut vs = Vec::new();
                for (k, a) in args.iter().enumerate() {
                    vs.push(if k < 2 {
                        self.number(a)?
                    } else {
                        let x = self.expr(a)?;
                        self.store_as(x, elem, "an array")?
                    });
                }
                (Method::Splice, vs, ty.clone())
            }
            (Ty::Arr(elem), "indexOf" | "includes") if matches!(args.len(), 1 | 2) => {
                let x = self.expr(args[0])?;
                if matches!(x.ty.real(), Ty::Opt(_) | Ty::Void) {
                    return construct(format!(
                        "searches an array with `{p}` for a value that may be undefined"
                    ));
                }
                let mut vs = vec![self.store_as(x, elem, "an array")?];
                if let Some(from) = args.get(1) {
                    vs.push(self.number(from)?);
                }
                if p == "indexOf" {
                    (Method::IndexOf, vs, Ty::Num(N::Int53(MAX_LEN)))
                } else {
                    (Method::Includes, vs, Ty::Bool)
                }
            }
            (Ty::Arr(elem), "fill") if matches!(args.len(), 1..=3) => {
                let x = self.expr(args[0])?;
                let mut vs = vec![self.store_as(x, elem, "an array")?];
                for a in &args[1..] {
                    vs.push(self.number(a)?);
                }
                (Method::Fill, vs, ty.clone())
            }
            (Ty::Map(k, v), "get" | "has" | "delete") if args.len() == 1 => {
                let key = self.expr(args[0])?;
                let key = self.map_key(key, k)?;
                let (op, t) = match p {
                    "get" => {
                        let t = match v.real() {
                            Ty::Opt(t) => Ty::Opt(t),
                            t => Ty::Opt(Box::new(t)),
                        };
                        (Method::MapGet, t)
                    }
                    "has" => (Method::MapHas, Ty::Bool),
                    _ => (Method::MapDelete, Ty::Bool),
                };
                (op, vec![key], t)
            }
            (Ty::Map(k, v), "set") if args.len() == 2 => {
                let key = self.expr(args[0])?;
                let key = self.map_key(key, k)?;
                let value = self.expr(args[1])?;
                let value = self.store_as(value, v, "a Map")?;
                (Method::MapSet, vec![key, value], ty.clone())
            }
            _ => {
                return construct(format!(
                    "calls `.{p}` of {} in a way that does not compile",
                    self.ts_name(&ty)
                ));
            }
        };
        Ok(Expr::new(
            result,
            E::Method {
                op,
                recv: Box::new(recv),
                args: values,
                site,
            },
        ))
    }

    /// `key` as a key of a map whose keys are of type `k`: a number or a boolean.
    fn map_key(&mut self, key: Expr, k: &Ty) -> R<Expr> {
        let key = self.store_as(key, k, "a Map's keys")?;
        if !matches!(key.ty.real(), Ty::Num(_) | Ty::Bool) {
            return construct(format!(
                "uses {} as a Map's key (a number or a boolean compiles)",
                self.ts_name(&key.ty)
            ));
        }
        Ok(key)
    }

    // ---- writes ----

    /// `object.field op= value` of an object of the heap.
    pub(super) fn assign_field(
        &mut self,
        m: &'a StaticMemberExpression<'a>,
        op: Option<BinaryOperator>,
        value: Expr,
    ) -> R<Vec<S>> {
        let p = m.property.name.as_str();
        let obj = self.expr(&m.object)?;
        let Ty::Obj(s) = obj.ty.real() else {
            return construct(format!(
                "writes `.{p}` of {}, which is no object luna holds in the heap",
                self.ts_name(&obj.ty)
            ));
        };
        let Some(k) = self.shape(s).names().iter().position(|n| *n == p) else {
            return construct(format!(
                "writes `.{p}`, which `{}` does not have",
                self.record_name(s)
            ));
        };
        let Shape::Object { fields, .. } = self.shape(s) else {
            unreachable!("an object's shape")
        };
        let ty = fields[k].1.clone();
        let value = match op {
            None => value,
            Some(op) => {
                // `o.f op= e` reads `o.f` before `e`, and `o` once: a path reads the same twice.
                if self.path(&m.object).is_none() {
                    return construct("updates a field of an object that is not a variable's");
                }
                let current = self.field(obj.clone(), k)?;
                self.binary(op, current, value)?
            }
        };
        let value = self.store_as(value, &ty, "a field")?;
        Ok(vec![S::SetField {
            obj,
            field: k,
            value,
        }])
    }

    /// `array[index] = value`, and `array[index++] = value`. An array of `T | undefined` grows
    /// to the index; any other is written only where `if (index < array.length)` holds.
    pub(super) fn assign_index(
        &mut self,
        c: &'a ComputedMemberExpression<'a>,
        a: &'a AssignmentExpression<'a>,
    ) -> R<Vec<S>> {
        if a.operator != AssignmentOperator::Assign {
            return construct("updates an array element in place");
        }
        let arr = self.expr(&c.object)?;
        let Ty::Arr(elem) = arr.ty.real() else {
            return construct(format!("writes an element of {}", self.ts_name(&arr.ty)));
        };
        if matches!(arr.e, E::FieldArray(..)) {
            return construct("writes an element of an array a record luna holds by value has");
        }
        // `a[i++] = v`: the index is read, then incremented, then `v` evaluated.
        let (index, bump) = match strip(&c.expression) {
            Expression::UpdateExpression(u) if !u.prefix => (u.argument.span(), Some(u)),
            e => (e.span(), None),
        };
        let index_text = &self.file.text[index.start as usize..index.end as usize];
        let mut out = Vec::new();
        let at = match bump {
            None => self.number(&c.expression)?,
            Some(u) => {
                let tmp = self.temp();
                let old = match &u.argument {
                    SimpleAssignmentTarget::AssignmentTargetIdentifier(id) => {
                        let (rust, ty) = self.assignable(id)?;
                        Expr::new(ty, E::Local(rust))
                    }
                    SimpleAssignmentTarget::StaticMemberExpression(m) => {
                        let obj = self.expr(&m.object)?;
                        self.field_of(obj, m.property.name.as_str(), false, m.span)?
                    }
                    _ => return construct("increments something that is not a variable"),
                };
                if !old.ty.is_num() {
                    return construct("increments something that is not a number");
                }
                out.push(S::Let {
                    name: tmp.clone(),
                    ty: Ty::NUM,
                    init: old,
                    mutable: false,
                });
                out.extend(self.update(u)?);
                Expr::new(Ty::NUM, E::Local(tmp))
            }
        };
        let value = self.expr(&a.right)?;
        let value = self.store_as(value, &elem, "an array")?;
        let grow = match elem.real() {
            Ty::Opt(_) => Some(self.site(a.span.start)),
            _ => {
                let array = self.path(&c.object);
                let guarded = self.guards.last().is_some_and(|g| {
                    g.at == a.span.start && Some(g.array.as_str()) == array && g.index == index_text
                });
                if !guarded || !simple(&a.right) {
                    return why(
                        Reason::Unsound,
                        format!(
                            "writes an array element at {} where luna cannot prove the index is below the array's length (`if (i < a.length) a[i] = …` proves it)",
                            self.at(c.span)
                        ),
                    );
                }
                None
            }
        };
        out.push(S::SetIndex {
            arr,
            index: at,
            value,
            grow,
        });
        Ok(out)
    }

    /// The guard an `if` with `test` gives the first statement of `then`.
    pub(super) fn guard(&self, test: &Expression, then: &Statement) -> Option<Guard> {
        let Expression::BinaryExpression(b) = strip(test) else {
            return None;
        };
        if b.operator != BinaryOperator::LessThan {
            return None;
        }
        let Expression::StaticMemberExpression(m) = strip(&b.right) else {
            return None;
        };
        if m.property.name != "length" {
            return None;
        }
        let first = match then {
            Statement::BlockStatement(b) => b.body.first()?,
            s => s,
        };
        let Statement::ExpressionStatement(e) = first else {
            return None;
        };
        Some(Guard {
            at: e.expression.span().start,
            array: self.path(&m.object)?.to_string(),
            index: self.path(&b.left)?.to_string(),
        })
    }

    // ---- iteration ----

    /// `for (const x of array)` and `for (const [k, v] of map)`.
    pub(super) fn for_of(&mut self, f: &'a ForOfStatement<'a>, label: Option<String>) -> R<Vec<S>> {
        if f.r#await {
            return construct("is async");
        }
        let ForStatementLeft::VariableDeclaration(d) = &f.left else {
            return construct("iterates into something that is not a new variable");
        };
        let [decl] = d.declarations.as_slice() else {
            return construct("iterates into something that is not a new variable");
        };
        let over = self.expr(&f.right)?;
        let bind = |fx: &mut Self, id: &BindingIdentifier, ty: Ty| -> R<String> {
            let sym = id.symbol_id.get().expect("bound");
            if fx.mutated(sym) {
                return construct(format!(
                    "assigns to `{}`, which an iteration gives",
                    id.name
                ));
            }
            if ty.unknown() {
                return construct("iterates values whose type is not known yet");
            }
            let rust = local(&id.name);
            fx.local_types.insert(id.name.to_string(), ty.clone());
            fx.env.insert(
                sym,
                Bind::Val {
                    rust: rust.clone(),
                    ty,
                    mutable: false,
                },
            );
            Ok(rust)
        };
        let rust_label = self.new_label();
        let looped = Loop {
            label,
            rust: rust_label.clone(),
            cont: None,
        };
        match (over.ty.real(), &decl.id) {
            (Ty::Arr(elem), BindingPattern::BindingIdentifier(id)) => {
                let var = bind(self, id, *elem)?;
                self.loops.push(looped);
                let body = self.nested(&f.body);
                self.loops.pop();
                Ok(vec![S::ForOf {
                    var,
                    array: over,
                    label: rust_label,
                    body: body?,
                }])
            }
            (Ty::Map(k, v), BindingPattern::ArrayPattern(p)) => {
                let [
                    Some(BindingPattern::BindingIdentifier(key)),
                    Some(BindingPattern::BindingIdentifier(value)),
                ] = p.elements.as_slice()
                else {
                    return construct("iterates a Map into other than `[key, value]`");
                };
                if p.rest.is_some() {
                    return construct("iterates a Map into other than `[key, value]`");
                }
                let key = bind(self, key, *k)?;
                let value = bind(self, value, *v)?;
                self.loops.push(looped);
                let body = self.nested(&f.body);
                self.loops.pop();
                Ok(vec![S::ForMap {
                    key,
                    value,
                    map: over,
                    label: rust_label,
                    body: body?,
                }])
            }
            (t, _) => construct(format!(
                "iterates {} in a way that does not compile",
                self.ts_name(&t)
            )),
        }
    }

    /// Fails when an array or map the function made empty never learned what it holds.
    pub(super) fn all_known(&self) -> R<()> {
        match self.vars.iter().find(|(v, _)| v.get().is_none()) {
            Some((_, what)) => construct(format!(
                "makes {what} and never puts a value in it, so luna cannot tell its type"
            )),
            None => Ok(()),
        }
    }
}

/// `body` after the bindings `first`, in order.
fn with(first: Vec<(String, Expr)>, body: Expr) -> Expr {
    first.into_iter().rev().fold(body, |body, (name, value)| {
        Expr::new(
            body.ty.clone(),
            E::With {
                name,
                value: Box::new(value),
                body: Box::new(body),
            },
        )
    })
}

/// Whether evaluating `e` calls nothing and writes nothing: names, literals, fields and
/// operators of them.
fn simple(e: &Expression) -> bool {
    match strip(e) {
        Expression::Identifier(_)
        | Expression::NumericLiteral(_)
        | Expression::BooleanLiteral(_) => true,
        Expression::StaticMemberExpression(m) => simple(&m.object),
        Expression::UnaryExpression(u) => simple(&u.argument),
        Expression::BinaryExpression(b) => simple(&b.left) && simple(&b.right),
        _ => false,
    }
}
