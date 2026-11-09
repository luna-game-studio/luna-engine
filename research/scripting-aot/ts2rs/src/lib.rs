//! Prototype B: a typed TypeScript subset of a luna script module to a Rust source module, from
//! oxc's syntax tree, with no JavaScript engine at run time.
//!
//! The module's shape comes from its literal declarations: `component(name, { field: type })`
//! and `channel(...)` give layouts (laid out as luna's runtime lays them out), top-level
//! `const`s with constant initializers are folded, `new Float64Array(n)` and `let x = <number>`
//! at top level become the module's state, and each `system({ ... })` in `load()` gives a
//! system descriptor and its `run(chunk)`.
//!
//! A `run` body is translated statement by statement. Every value has a static type: `Nat`
//! (an integer known to be >= 0 and below 2^53, kept in an `i64`), `Int` (an integer below
//! 2^53 in magnitude), `Num` (any number, an `f64`), `Bool`, and the runtime objects: a view of
//! a query term, a row from `chunk.get`, the events of `chunk.events`. A variable's type is the
//! join of everything assigned to it, found by re-translating until no type widens. Integer
//! types never hold -0, so operations that can produce it (negation, products with a possibly
//! negative factor, `%` by a non-constant) give `Num`. Arithmetic then has JavaScript's results
//! bit for bit; integers are not checked for overflow past 2^53.
//!
//! Anything outside the subset is an error naming the construct and its position.

use std::collections::HashMap;
use std::fmt::Write;

use oxc_allocator::Allocator;
use oxc_ast::ast::*;
use oxc_parser::Parser;
use oxc_span::{GetSpan, SourceType, Span};
use oxc_syntax::operator::{
    AssignmentOperator, BinaryOperator, LogicalOperator, UnaryOperator, UpdateOperator,
};

type R<T> = Result<T, String>;

#[derive(Clone, Debug)]
struct Field {
    name: String,
    offset: usize,
    kind: String,
}

#[derive(Clone, Debug)]
struct Layout {
    name: String,
    size: usize,
    fields: Vec<Field>,
}

enum Global {
    Const(f64),
    Handle(usize),
    F64Array(usize),
    Num(usize),
}

enum State {
    F64Array(usize),
    Num(f64),
}

struct Sys<'a> {
    name: String,
    /// (layout, writes), reads first, as luna's runtime orders a query's terms.
    terms: Vec<(usize, bool)>,
    sends: Vec<usize>,
    reads_events: Vec<usize>,
    run: &'a Function<'a>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Ty {
    Nat,
    Int,
    Num,
    Bool,
    /// A view of query term `term`.
    View(usize),
    /// `chunk.get`'s result for a layout: a row or undefined.
    Row(usize),
    Events(usize),
    Undef,
}

fn join(a: Ty, b: Ty) -> Option<Ty> {
    use Ty::*;
    Some(match (a, b) {
        _ if a == b => a,
        (Nat, Int) | (Int, Nat) => Int,
        (Nat | Int | Num, Nat | Int | Num) => Num,
        _ => return None,
    })
}

fn rust_ty(t: Ty) -> &'static str {
    match t {
        Ty::Nat | Ty::Int => "i64",
        Ty::Num => "f64",
        Ty::Bool => "bool",
        Ty::Row(_) => "Option<*const u8>",
        Ty::Events(_) => "bench::Events",
        Ty::View(_) | Ty::Undef => "()",
    }
}

fn coerce(code: String, from: Ty, to: Ty) -> R<String> {
    Ok(match (from, to) {
        _ if from == to => code,
        (Ty::Nat, Ty::Int) => code,
        (Ty::Nat | Ty::Int, Ty::Num) => format!("(({code}) as f64)"),
        _ => return Err(format!("cannot use a {from:?} as a {to:?}")),
    })
}

fn num_lit(v: f64) -> (String, Ty) {
    if v.fract() == 0.0 && v.abs() < 9007199254740992.0 && !(v == 0.0 && v.is_sign_negative()) {
        (
            format!("{}i64", v as i64),
            if v >= 0.0 { Ty::Nat } else { Ty::Int },
        )
    } else {
        (f64_lit(v), Ty::Num)
    }
}

fn f64_lit(v: f64) -> String {
    if v.is_nan() {
        "f64::NAN".into()
    } else if v.is_infinite() {
        if v > 0.0 {
            "f64::INFINITY".into()
        } else {
            "f64::NEG_INFINITY".into()
        }
    } else {
        format!("{v:?}f64")
    }
}

fn type_size(kind: &str) -> Option<usize> {
    Some(match kind {
        "u8" | "i8" | "bool" => 1,
        "u16" | "i16" => 2,
        "u32" | "i32" | "f32" => 4,
        "f64" | "u64" | "i64" | "entity" => 8,
        _ => return None,
    })
}

struct Module<'a> {
    src: &'a str,
    globals: HashMap<String, Global>,
    layouts: Vec<Layout>,
    state: Vec<(String, State)>,
    systems: Vec<Sys<'a>>,
}

fn at(src: &str, span: Span) -> String {
    let before = &src[..span.start as usize];
    let line = before.matches('\n').count() + 1;
    let col = before.len() - before.rfind('\n').map_or(0, |i| i + 1) + 1;
    format!("{line}:{col}")
}

fn unwrap_ts<'b, 'a>(e: &'b Expression<'a>) -> &'b Expression<'a> {
    match e {
        Expression::ParenthesizedExpression(p) => unwrap_ts(&p.expression),
        Expression::TSAsExpression(x) => unwrap_ts(&x.expression),
        Expression::TSSatisfiesExpression(x) => unwrap_ts(&x.expression),
        _ => e,
    }
}

impl<'a> Module<'a> {
    fn err<T>(&self, span: Span, what: &str) -> R<T> {
        Err(format!("bench.ts:{}: {what}", at(self.src, span)))
    }

    /// A constant initializer folded to a number.
    fn fold(&self, e: &Expression) -> Option<f64> {
        Some(match unwrap_ts(e) {
            Expression::NumericLiteral(n) => n.value,
            Expression::Identifier(id) => match self.globals.get(id.name.as_str())? {
                Global::Const(v) => *v,
                _ => return None,
            },
            Expression::UnaryExpression(u) if u.operator == UnaryOperator::UnaryNegation => {
                -self.fold(&u.argument)?
            }
            Expression::BinaryExpression(b) => {
                let (l, r) = (self.fold(&b.left)?, self.fold(&b.right)?);
                match b.operator {
                    BinaryOperator::Addition => l + r,
                    BinaryOperator::Subtraction => l - r,
                    BinaryOperator::Multiplication => l * r,
                    BinaryOperator::Division => l / r,
                    BinaryOperator::ShiftLeft => {
                        ((l as i64 as i32) << ((r as i64 as u32) & 31)) as f64
                    }
                    _ => return None,
                }
            }
            _ => return None,
        })
    }

    fn layout(&self, name: &Expression, fields: &Expression) -> R<Layout> {
        let Expression::StringLiteral(name) = name else {
            return self.err(name.span(), "a layout needs a string name");
        };
        let Expression::ObjectExpression(o) = fields else {
            return self.err(fields.span(), "fields must be an object literal");
        };
        let (mut offset, mut align, mut out) = (0usize, 1usize, Vec::new());
        for p in &o.properties {
            let ObjectPropertyKind::ObjectProperty(p) = p else {
                return self.err(o.span, "no spread in a layout");
            };
            let PropertyKey::StaticIdentifier(k) = &p.key else {
                return self.err(p.span, "field names are identifiers");
            };
            let Expression::Identifier(t) = &p.value else {
                return self.err(p.span, "a field type is f32, u32, entity, ...");
            };
            let size = type_size(t.name.as_str())
                .ok_or_else(|| format!("unknown field type {}", t.name))?;
            offset = offset.div_ceil(size) * size;
            align = align.max(size);
            out.push(Field {
                name: k.name.to_string(),
                offset,
                kind: t.name.to_string(),
            });
            offset += size;
        }
        Ok(Layout {
            name: name.value.as_str().unwrap_or_default().to_string(),
            size: offset.div_ceil(align) * align,
            fields: out,
        })
    }

    fn top(&mut self, d: &'a VariableDeclaration<'a>) -> R<()> {
        for v in &d.declarations {
            let BindingPattern::BindingIdentifier(id) = &v.id else {
                return self.err(v.span, "no destructuring at top level");
            };
            let name = id.name.to_string();
            let Some(init) = &v.init else {
                return self.err(v.span, "a top-level variable needs an initializer");
            };
            let init = unwrap_ts(init);
            if let Expression::CallExpression(c) = init
                && let Expression::Identifier(f) = &c.callee
                && (f.name.as_str() == "component" || f.name.as_str() == "channel")
            {
                let (Some(n), Some(fields)) = (c.arguments.first(), c.arguments.get(1)) else {
                    return self.err(c.span, "component(name, fields)");
                };
                let l = self.layout(n.to_expression(), fields.to_expression())?;
                self.layouts.push(l);
                self.globals
                    .insert(name, Global::Handle(self.layouts.len() - 1));
                continue;
            }
            if let Expression::NewExpression(n) = init
                && let Expression::Identifier(f) = &n.callee
                && f.name.as_str() == "Float64Array"
                && let Some(len) = n
                    .arguments
                    .first()
                    .and_then(|a| self.fold(a.to_expression()))
            {
                self.state
                    .push((name.clone(), State::F64Array(len as usize)));
                self.globals
                    .insert(name, Global::F64Array(self.state.len() - 1));
                continue;
            }
            let Some(value) = self.fold(init) else {
                return self.err(
                    v.span,
                    "a top-level value must be a constant, a layout or a Float64Array",
                );
            };
            if d.kind == VariableDeclarationKind::Const {
                self.globals.insert(name, Global::Const(value));
            } else {
                self.state.push((name.clone(), State::Num(value)));
                self.globals.insert(name, Global::Num(self.state.len() - 1));
            }
        }
        Ok(())
    }

    fn handles(&self, e: &Expression) -> R<Vec<usize>> {
        let Expression::ArrayExpression(a) = unwrap_ts(e) else {
            return self.err(e.span(), "an access list is an array literal of handles");
        };
        a.elements
            .iter()
            .map(|x| match x {
                ArrayExpressionElement::Identifier(id) => {
                    match self.globals.get(id.name.as_str()) {
                        Some(Global::Handle(h)) => Ok(*h),
                        _ => self.err(id.span, "not a component or channel of this module"),
                    }
                }
                _ => self.err(a.span, "an access list holds identifiers of handles"),
            })
            .collect()
    }

    fn system(&mut self, o: &'a ObjectExpression<'a>) -> R<()> {
        let (mut name, mut reads, mut writes, mut sends, mut reads_events, mut run) =
            (None, vec![], vec![], vec![], vec![], None);
        for p in &o.properties {
            let ObjectPropertyKind::ObjectProperty(p) = p else {
                return self.err(o.span, "no spread in a system descriptor");
            };
            let PropertyKey::StaticIdentifier(k) = &p.key else {
                return self.err(p.span, "a descriptor key is an identifier");
            };
            match k.name.as_str() {
                "name" => match &p.value {
                    Expression::StringLiteral(s) => {
                        name = Some(s.value.as_str().unwrap_or_default().to_string())
                    }
                    _ => return self.err(p.span, "the name is a string literal"),
                },
                "query" => {
                    let Expression::ObjectExpression(q) = &p.value else {
                        return self.err(p.span, "the query is an object literal");
                    };
                    for t in &q.properties {
                        let ObjectPropertyKind::ObjectProperty(t) = t else {
                            return self.err(q.span, "no spread in a query");
                        };
                        let PropertyKey::StaticIdentifier(k) = &t.key else {
                            return self.err(t.span, "a query key is an identifier");
                        };
                        match k.name.as_str() {
                            "read" => reads = self.handles(&t.value)?,
                            "write" => writes = self.handles(&t.value)?,
                            other => {
                                return self
                                    .err(t.span, &format!("query.{other} is not in the subset"));
                            }
                        }
                    }
                }
                "sends" => sends = self.handles(&p.value)?,
                "readsEvents" => reads_events = self.handles(&p.value)?,
                "stage" | "parallel" | "after" | "before" | "labels" | "reads" => {}
                "run" => match &p.value {
                    Expression::FunctionExpression(f) => run = Some(&**f),
                    _ => return self.err(p.span, "run is a method or function expression"),
                },
                other => return self.err(p.span, &format!("system.{other} is not in the subset")),
            }
        }
        let (Some(name), Some(run)) = (name, run) else {
            return self.err(o.span, "a system needs a name and run");
        };
        let terms = reads
            .iter()
            .map(|&r| (r, false))
            .chain(writes.iter().map(|&w| (w, true)))
            .collect();
        self.systems.push(Sys {
            name,
            terms,
            sends,
            reads_events,
            run,
        });
        Ok(())
    }
}

struct Var {
    rust: String,
    ty: Ty,
}

/// One `run` being translated.
struct Fx<'m, 'a> {
    m: &'m Module<'a>,
    sys: &'m Sys<'a>,
    chunk: String,
    scopes: Vec<HashMap<String, usize>>,
    vars: Vec<Var>,
    /// Each declaration's type from the last pass.
    prior: Vec<Ty>,
    changed: bool,
    /// The labels of the loops being translated, innermost last.
    loops: Vec<usize>,
    next_label: usize,
}

impl<'m, 'a> Fx<'m, 'a> {
    fn err<T>(&self, span: Span, what: &str) -> R<T> {
        self.m
            .err(span, &format!("in system `{}`: {what}", self.sys.name))
    }

    fn lookup(&self, name: &str) -> Option<usize> {
        self.scopes.iter().rev().find_map(|s| s.get(name).copied())
    }

    fn declare(&mut self, name: &str, ty: Ty) -> usize {
        let id = self.vars.len();
        let ty = self.prior.get(id).and_then(|&p| join(p, ty)).unwrap_or(ty);
        self.vars.push(Var {
            rust: format!("v{id}_{name}"),
            ty,
        });
        self.scopes.last_mut().unwrap().insert(name.into(), id);
        id
    }

    /// Widens variable `id` to hold `ty`; the pass is repeated when a type changed.
    fn widen(&mut self, id: usize, ty: Ty, span: Span) -> R<Ty> {
        let old = self.vars[id].ty;
        let Some(new) = join(old, ty) else {
            return self.err(
                span,
                &format!("`{}` holds a {old:?} and a {ty:?}", self.vars[id].rust),
            );
        };
        if new != old {
            self.vars[id].ty = new;
            self.changed = true;
        }
        Ok(new)
    }

    fn is_chunk(&self, e: &Expression) -> bool {
        matches!(unwrap_ts(e), Expression::Identifier(id) if id.name.as_str() == self.chunk && self.lookup(&self.chunk).is_none())
    }

    fn handle(&self, e: &Argument) -> R<usize> {
        match e.as_expression().map(unwrap_ts) {
            Some(Expression::Identifier(id)) => match self.m.globals.get(id.name.as_str()) {
                Some(Global::Handle(h)) => Ok(*h),
                _ => self.err(id.span, "not a component or channel handle of this module"),
            },
            _ => self.err(e.span(), "a handle must be named directly"),
        }
    }

    fn arg(&mut self, args: &[Argument<'a>], k: usize, span: Span) -> R<(String, Ty)> {
        match args.get(k).and_then(|a| a.as_expression()) {
            Some(e) => self.expr(e),
            None => self.err(span, "missing argument"),
        }
    }

    /// An index argument as an `i64` (an index that is not an integer reads nothing).
    fn index(&mut self, args: &[Argument<'a>], k: usize, span: Span) -> R<String> {
        let (c, t) = self.arg(args, k, span)?;
        Ok(match t {
            Ty::Nat | Ty::Int => c,
            Ty::Num => format!("aot::index({c})"),
            _ => return self.err(span, "an index must be a number"),
        })
    }

    fn num(&mut self, e: &Expression<'a>) -> R<String> {
        let (c, t) = self.expr(e)?;
        coerce(c, t, Ty::Num).or_else(|w| self.err(e.span(), &w))
    }

    fn test(&mut self, e: &Expression<'a>) -> R<String> {
        let (c, t) = self.expr(e)?;
        Ok(match t {
            Ty::Bool => c,
            Ty::Num => format!("aot::truthy({c})"),
            Ty::Nat | Ty::Int => format!("(({c}) != 0)"),
            Ty::Row(_) => format!("({c}).is_some()"),
            _ => return self.err(e.span(), "not a condition"),
        })
    }

    fn field<'l>(&self, layout: usize, name: &str, span: Span) -> R<&'m Field> {
        let l = &self.m.layouts[layout];
        match l.fields.iter().find(|f| f.name == name) {
            Some(f) => Ok(f),
            None => self.err(span, &format!("{} has no field `{name}`", l.name)),
        }
    }

    fn call(&mut self, c: &CallExpression<'a>) -> R<(String, Ty)> {
        let Expression::StaticMemberExpression(callee) = unwrap_ts(&c.callee) else {
            return self.err(
                c.span,
                "only calls of chunk, view, event and Math members are in the subset",
            );
        };
        let method = callee.property.name.as_str();
        let args = &c.arguments[..];
        if self.is_chunk(&callee.object) {
            return match method {
                "read" | "write" => {
                    let h = self.handle(&args[0])?;
                    let write = method == "write";
                    match self
                        .sys
                        .terms
                        .iter()
                        .position(|&(l, w)| l == h && (w || !write))
                    {
                        Some(t) => Ok((String::new(), Ty::View(t))),
                        None => self.err(
                            c.span,
                            &format!(
                                "the system does not {method} {} in its query",
                                self.m.layouts[h].name
                            ),
                        ),
                    }
                }
                "get" => {
                    let e = self.arg(args, 0, c.span)?;
                    let e = coerce(e.0, e.1, Ty::Num).or_else(|w| self.err(c.span, &w))?;
                    let h = self.handle(&args[1])?;
                    Ok((format!("aot::get({e}, m.ids[{h}])"), Ty::Row(h)))
                }
                "entity" => {
                    let i = self.index(args, 0, c.span)?;
                    Ok((format!("ents.entity({i}, 0)"), Ty::Num))
                }
                "events" => {
                    let h = self.handle(&args[0])?;
                    if !self.sys.reads_events.contains(&h) {
                        return self.err(c.span, "the system does not read these events");
                    }
                    let since = match args.get(1).and_then(|a| a.as_expression()) {
                        Some(e) => self.num(e)?,
                        None => "0.0".into(),
                    };
                    Ok((
                        format!("bench::host_events(m.ids[{h}], {since})"),
                        Ty::Events(h),
                    ))
                }
                "send" => {
                    let h = self.handle(&args[0])?;
                    if !self.sys.sends.contains(&h) {
                        return self.err(c.span, "the system does not send to this channel");
                    }
                    let l = &self.m.layouts[h];
                    let Some(Expression::ObjectExpression(o)) =
                        args.get(1).and_then(|a| a.as_expression())
                    else {
                        return self.err(c.span, "a record is an object literal");
                    };
                    let mut code = format!("{{ let mut rec = [0u8; {}];", l.size);
                    for p in &o.properties {
                        let ObjectPropertyKind::ObjectProperty(p) = p else {
                            return self.err(o.span, "no spread in a record");
                        };
                        let PropertyKey::StaticIdentifier(k) = &p.key else {
                            return self.err(p.span, "record keys are identifiers");
                        };
                        let f = self.field(h, k.name.as_str(), p.span)?;
                        let v = self.num(&p.value)?;
                        let put = match f.kind.as_str() {
                            "f32" => "put_f32",
                            "u32" => "put_u32",
                            "entity" => "put_entity",
                            k => {
                                return self.err(
                                    p.span,
                                    &format!("a {k} record field is not in the subset"),
                                );
                            }
                        };
                        write!(code, " aot::{put}(&mut rec, {}, {v});", f.offset).unwrap();
                    }
                    code.push_str(&format!(" bench::host_send(m.ids[{h}], &rec); }}"));
                    Ok((code, Ty::Undef))
                }
                _ => self.err(c.span, &format!("chunk.{method} is not in the subset")),
            };
        }
        if let Expression::Identifier(obj) = unwrap_ts(&callee.object) {
            if obj.name.as_str() == "Math" && self.lookup("Math").is_none() {
                let mut nums = Vec::new();
                for a in args {
                    match a.as_expression() {
                        Some(e) => nums.push(self.num(e)?),
                        None => return self.err(c.span, "no spread"),
                    }
                }
                let one = |f: &str| format!("({}).{f}()", nums[0]);
                return Ok((
                    match (method, nums.len()) {
                        ("sqrt", 1) => one("sqrt"),
                        ("abs", 1) => one("abs"),
                        ("floor", 1) => one("floor"),
                        ("ceil", 1) => one("ceil"),
                        ("trunc", 1) => one("trunc"),
                        ("fround", 1) => format!("(({}) as f32 as f64)", nums[0]),
                        ("max", 2) => format!("aot::js_max({}, {})", nums[0], nums[1]),
                        ("min", 2) => format!("aot::js_min({}, {})", nums[0], nums[1]),
                        _ => {
                            return self.err(
                                c.span,
                                &format!(
                                    "Math.{method} with {} arguments is not in the subset",
                                    nums.len()
                                ),
                            );
                        }
                    },
                    Ty::Num,
                ));
            }
            if let Some(id) = self.lookup(obj.name.as_str()) {
                match self.vars[id].ty {
                    Ty::View(t) => return self.view_call(t, method, args, c.span),
                    Ty::Events(h) => {
                        let f = self.field(h, method, c.span)?;
                        if f.kind != "f32" {
                            return self.err(c.span, "only f32 event fields are in the subset");
                        }
                        let i = self.index(args, 0, c.span)?;
                        let size = self.m.layouts[h].size;
                        let ev = self.vars[id].rust.clone();
                        return Ok((
                            format!("aot::rec_f32(&{ev}.records, {size}, {i}, {})", f.offset),
                            Ty::Num,
                        ));
                    }
                    _ => {}
                }
            }
        }
        self.err(c.span, "this call is not in the subset")
    }

    fn view_call(
        &mut self,
        t: usize,
        method: &str,
        args: &[Argument<'a>],
        span: Span,
    ) -> R<(String, Ty)> {
        let (layout, write) = self.sys.terms[t];
        let col = format!("t{t}");
        if let Some(rest) = method.strip_prefix("set")
            && rest.chars().next().is_some_and(|c| c.is_ascii_uppercase())
        {
            let name = rest[..1].to_ascii_lowercase() + &rest[1..];
            let f = self.field(layout, &name, span)?;
            if !write {
                return self.err(
                    span,
                    &format!(
                        "{} is a read term; write it through chunk.write",
                        self.m.layouts[layout].name
                    ),
                );
            }
            let (i, at) = self.row(args, span)?;
            let (v, vt) = self.arg(args, 1, span)?;
            let v = coerce(v, vt, Ty::Num).or_else(|w| self.err(span, &w))?;
            let set = match f.kind.as_str() {
                "f32" => "set_f32",
                "u32" => "set_u32",
                k => return self.err(span, &format!("setting a {k} field is not in the subset")),
            };
            return Ok((
                format!("{col}.{set}{at}({i}, {}, {v})", f.offset),
                Ty::Undef,
            ));
        }
        let f = self.field(layout, method, span)?;
        let (i, at) = self.row(args, span)?;
        let get = match (f.kind.as_str(), at) {
            ("f32", _) => "f32",
            ("u32", _) => "u32",
            ("entity", "") => "entity",
            (k, _) => {
                return self.err(
                    span,
                    &format!("reading a {k} field with this row is not in the subset"),
                );
            }
        };
        Ok((format!("{col}.{get}{at}({i}, {})", f.offset), Ty::Num))
    }

    /// A view accessor's row: an `i64`, or an `f64` read through the `_at` accessors, which
    /// index elements as the typed array does for a row that is not an integer.
    fn row(&mut self, args: &[Argument<'a>], span: Span) -> R<(String, &'static str)> {
        let (c, t) = self.arg(args, 0, span)?;
        Ok(match t {
            Ty::Nat | Ty::Int => (c, ""),
            Ty::Num => (c, "_at"),
            _ => return self.err(span, "a row must be a number"),
        })
    }

    fn expr(&mut self, e: &Expression<'a>) -> R<(String, Ty)> {
        Ok(match e {
            Expression::ParenthesizedExpression(p) => self.expr(&p.expression)?,
            Expression::TSAsExpression(x) => self.expr(&x.expression)?,
            Expression::TSNonNullExpression(x) => self.expr(&x.expression)?,
            Expression::NumericLiteral(n) => num_lit(n.value),
            Expression::BooleanLiteral(b) => (b.value.to_string(), Ty::Bool),
            Expression::Identifier(id) => {
                let name = id.name.as_str();
                if let Some(v) = self.lookup(name) {
                    let v = &self.vars[v];
                    return Ok((v.rust.clone(), v.ty));
                }
                match (self.m.globals.get(name), name) {
                    (Some(Global::Const(v)), _) => num_lit(*v),
                    (Some(Global::Num(s)), _) => (format!("m.s{s}"), Ty::Num),
                    (None, "Infinity") => ("f64::INFINITY".into(), Ty::Num),
                    (None, "NaN") => ("f64::NAN".into(), Ty::Num),
                    (None, "undefined") => ("()".into(), Ty::Undef),
                    _ => {
                        return self
                            .err(id.span, &format!("`{name}` cannot be used as a value here"));
                    }
                }
            }
            Expression::StaticMemberExpression(s) => {
                let prop = s.property.name.as_str();
                if self.is_chunk(&s.object) {
                    return Ok(match prop {
                        "len" => ("(c.len as i64)".into(), Ty::Nat),
                        "dt" => ("c.dt".into(), Ty::Num),
                        "step" => ("(c.step as i64)".into(), Ty::Nat),
                        _ => {
                            return self.err(s.span, &format!("chunk.{prop} is not in the subset"));
                        }
                    });
                }
                let (obj, t) = self.expr(&s.object)?;
                match t {
                    Ty::Row(h) => {
                        let f = self.field(h, prop, s.span)?;
                        if f.kind != "f32" {
                            return self.err(
                                s.span,
                                "only f32 fields of chunk.get's result are in the subset",
                            );
                        }
                        let what = format!("TypeError: cannot read property '{prop}' of undefined");
                        (
                            format!(
                                "(match {obj} {{ Some(p) => aot::row_f32(p, {}), None => return Err({what:?}.into()) }})",
                                f.offset
                            ),
                            Ty::Num,
                        )
                    }
                    Ty::Events(h) => match prop {
                        "len" => (
                            format!(
                                "(({obj}).records.len() / {}) as i64",
                                self.m.layouts[h].size
                            ),
                            Ty::Nat,
                        ),
                        "next" => (format!("({obj}).next"), Ty::Num),
                        _ => {
                            return self
                                .err(s.span, &format!("events.{prop} is not in the subset"));
                        }
                    },
                    _ => return self.err(s.span, "this member is not in the subset"),
                }
            }
            Expression::ComputedMemberExpression(m) => {
                let s = self.state_array(&m.object, m.span)?;
                let (i, it) = self.expr(&m.expression)?;
                let i = match it {
                    Ty::Nat | Ty::Int => i,
                    Ty::Num => format!("aot::index({i})"),
                    _ => return self.err(m.span, "an index must be a number"),
                };
                (
                    format!(
                        "usize::try_from({i}).ok().and_then(|k| m.s{s}.get(k)).copied().unwrap_or(f64::NAN)"
                    ),
                    Ty::Num,
                )
            }
            Expression::CallExpression(c) => self.call(c)?,
            Expression::UnaryExpression(u) => match u.operator {
                UnaryOperator::UnaryNegation => (format!("(-{})", self.num(&u.argument)?), Ty::Num),
                UnaryOperator::UnaryPlus => (self.num(&u.argument)?, Ty::Num),
                UnaryOperator::LogicalNot => (format!("(!{})", self.test(&u.argument)?), Ty::Bool),
                _ => return self.err(u.span, "this unary operator is not in the subset"),
            },
            Expression::BinaryExpression(b) => self.binary(b)?,
            Expression::LogicalExpression(l) => {
                let op = match l.operator {
                    LogicalOperator::And => "&&",
                    LogicalOperator::Or => "||",
                    LogicalOperator::Coalesce => {
                        return self.err(l.span, "?? is not in the subset");
                    }
                };
                let (a, at) = self.expr(&l.left)?;
                let (b, bt) = self.expr(&l.right)?;
                if at != Ty::Bool || bt != Ty::Bool {
                    return self.err(l.span, "&& and || take conditions in the subset");
                }
                (format!("({a} {op} {b})"), Ty::Bool)
            }
            Expression::ConditionalExpression(c) => {
                let test = self.test(&c.test)?;
                let (a, at) = self.expr(&c.consequent)?;
                let (b, bt) = self.expr(&c.alternate)?;
                let Some(t) = join(at, bt) else {
                    return self.err(c.span, "the branches have different types");
                };
                let a = coerce(a, at, t).or_else(|w| self.err(c.span, &w))?;
                let b = coerce(b, bt, t).or_else(|w| self.err(c.span, &w))?;
                (format!("(if {test} {{ {a} }} else {{ {b} }})"), t)
            }
            Expression::AssignmentExpression(a) => (self.assign(a)?, Ty::Undef),
            Expression::UpdateExpression(u) => {
                let SimpleAssignmentTarget::AssignmentTargetIdentifier(id) = &u.argument else {
                    return self.err(u.span, "++ and -- apply to variables in the subset");
                };
                let Some(v) = self.lookup(id.name.as_str()) else {
                    return self.err(u.span, "not a local variable");
                };
                let inc = u.operator == UpdateOperator::Increment;
                let ty = match (self.vars[v].ty, inc) {
                    (Ty::Nat, true) => Ty::Nat,
                    (Ty::Nat | Ty::Int, _) => self.widen(v, Ty::Int, u.span)?,
                    (Ty::Num, _) => Ty::Num,
                    _ => return self.err(u.span, "++ and -- apply to numbers"),
                };
                let one = if ty == Ty::Num { "1.0" } else { "1" };
                let op = if inc { "+=" } else { "-=" };
                (
                    format!("{{ {} {op} {one}; }}", self.vars[v].rust),
                    Ty::Undef,
                )
            }
            _ => return self.err(e.span(), "this expression is not in the subset"),
        })
    }

    fn state_array(&self, e: &Expression, span: Span) -> R<usize> {
        match unwrap_ts(e) {
            Expression::Identifier(id) if self.lookup(id.name.as_str()).is_none() => {
                match self.m.globals.get(id.name.as_str()) {
                    Some(Global::F64Array(s)) => Ok(*s),
                    _ => self.err(span, "only the module's Float64Arrays can be indexed"),
                }
            }
            _ => self.err(span, "only the module's Float64Arrays can be indexed"),
        }
    }

    fn binary(&mut self, b: &BinaryExpression<'a>) -> R<(String, Ty)> {
        use BinaryOperator as B;
        use Ty::*;
        let (l, lt) = self.expr(&b.left)?;
        let (r, rt) = self.expr(&b.right)?;
        let span = b.span;
        let num = |s: &Self, c: String, t: Ty| coerce(c, t, Num).or_else(|w| s.err(span, &w));
        let ints = matches!(lt, Nat | Int) && matches!(rt, Nat | Int);
        if matches!(
            b.operator,
            B::StrictEquality | B::StrictInequality | B::Equality | B::Inequality
        ) {
            let eq = matches!(b.operator, B::StrictEquality | B::Equality);
            let ne = if eq { "" } else { "!" };
            return Ok(match (lt, rt) {
                (Row(_), Undef) => (format!("({ne}{l}.is_none())"), Bool),
                (Undef, Row(_)) => (format!("({ne}{r}.is_none())"), Bool),
                (Bool, Bool) => (format!("({l} {} {r})", if eq { "==" } else { "!=" }), Bool),
                _ if ints => (format!("({l} {} {r})", if eq { "==" } else { "!=" }), Bool),
                _ => (
                    format!(
                        "({} {} {})",
                        num(self, l, lt)?,
                        if eq { "==" } else { "!=" },
                        num(self, r, rt)?
                    ),
                    Bool,
                ),
            });
        }
        let cmp = match b.operator {
            B::LessThan => Some("<"),
            B::LessEqualThan => Some("<="),
            B::GreaterThan => Some(">"),
            B::GreaterEqualThan => Some(">="),
            _ => None,
        };
        if let Some(op) = cmp {
            return Ok(if ints {
                (format!("({l} {op} {r})"), Bool)
            } else {
                (
                    format!("({} {op} {})", num(self, l, lt)?, num(self, r, rt)?),
                    Bool,
                )
            });
        }
        let const_r = matches!(&b.right, Expression::NumericLiteral(_))
            || r.ends_with("i64") && !r.contains(' ');
        Ok(match b.operator {
            B::Addition if ints => (
                format!("({l} + {r})"),
                if lt == Nat && rt == Nat { Nat } else { Int },
            ),
            B::Subtraction if ints => (format!("({l} - {r})"), Int),
            B::Multiplication if lt == Nat && rt == Nat => (format!("({l} * {r})"), Nat),
            // A constant positive divisor keeps an integer result integral and its sign.
            B::Remainder if lt == Nat && rt == Nat && const_r && r != "0i64" => {
                (format!("({l} % {r})"), Nat)
            }
            B::Addition | B::Subtraction | B::Multiplication | B::Division | B::Remainder => {
                let op = match b.operator {
                    B::Addition => "+",
                    B::Subtraction => "-",
                    B::Multiplication => "*",
                    B::Division => "/",
                    _ => "%",
                };
                let (x, y) = (num(self, l, lt)?, num(self, r, rt)?);
                (
                    if op == "%" {
                        format!("aot::rem({x}, {y})")
                    } else {
                        format!("({x} {op} {y})")
                    },
                    Num,
                )
            }
            _ => return self.err(span, "this operator is not in the subset"),
        })
    }

    fn assign(&mut self, a: &AssignmentExpression<'a>) -> R<String> {
        let op = match a.operator {
            AssignmentOperator::Assign => "",
            AssignmentOperator::Addition => "+",
            AssignmentOperator::Subtraction => "-",
            AssignmentOperator::Multiplication => "*",
            AssignmentOperator::Division => "/",
            _ => return self.err(a.span, "this assignment operator is not in the subset"),
        };
        let (v, vt) = self.expr(&a.right)?;
        match &a.left {
            AssignmentTarget::AssignmentTargetIdentifier(id) => {
                let name = id.name.as_str();
                if let Some(var) = self.lookup(name) {
                    let cur = self.vars[var].ty;
                    let rhs_ty = if op.is_empty() {
                        vt
                    } else {
                        // `x op= v` as `x = x op v`: the result's type as the binary operator gives it.
                        match (cur, vt, op) {
                            (Ty::Nat, Ty::Nat, "+" | "*") => Ty::Nat,
                            (Ty::Nat | Ty::Int, Ty::Nat | Ty::Int, "+" | "-") => Ty::Int,
                            _ => Ty::Num,
                        }
                    };
                    let t = self.widen(var, rhs_ty, a.span)?;
                    let rust = self.vars[var].rust.clone();
                    let rhs = if op.is_empty() {
                        coerce(v, vt, t).or_else(|w| self.err(a.span, &w))?
                    } else {
                        let x = coerce(rust.clone(), cur, t).or_else(|w| self.err(a.span, &w))?;
                        let y = coerce(v, vt, t).or_else(|w| self.err(a.span, &w))?;
                        format!("({x} {op} {y})")
                    };
                    return Ok(format!("{{ {rust} = {rhs}; }}"));
                }
                match self.m.globals.get(name) {
                    Some(Global::Num(s)) => {
                        let v = coerce(v, vt, Ty::Num).or_else(|w| self.err(a.span, &w))?;
                        Ok(if op.is_empty() {
                            format!("{{ m.s{s} = {v}; }}")
                        } else {
                            format!("{{ m.s{s} = m.s{s} {op} {v}; }}")
                        })
                    }
                    _ => self.err(a.span, &format!("`{name}` cannot be assigned")),
                }
            }
            AssignmentTarget::ComputedMemberExpression(m) => {
                let s = self.state_array(&m.object, m.span)?;
                let (i, it) = self.expr(&m.expression)?;
                let i = match it {
                    Ty::Nat | Ty::Int => i,
                    Ty::Num => format!("aot::index({i})"),
                    _ => return self.err(m.span, "an index must be a number"),
                };
                if !op.is_empty() {
                    return self.err(
                        a.span,
                        "compound assignment to an array element is not in the subset",
                    );
                }
                let v = coerce(v, vt, Ty::Num).or_else(|w| self.err(a.span, &w))?;
                Ok(format!(
                    "{{ let v = {v}; if let Some(x) = usize::try_from({i}).ok().and_then(|k| m.s{s}.get_mut(k)) {{ *x = v; }} }}"
                ))
            }
            _ => self.err(a.span, "this assignment target is not in the subset"),
        }
    }

    fn block(&mut self, stmts: &[Statement<'a>], out: &mut String) -> R<()> {
        self.scopes.push(HashMap::new());
        for s in stmts {
            self.stmt(s, out)?;
        }
        self.scopes.pop();
        Ok(())
    }

    fn declaration(&mut self, d: &VariableDeclaration<'a>, out: &mut String) -> R<()> {
        if d.kind == VariableDeclarationKind::Var {
            return self.err(d.span, "use let or const");
        }
        for v in &d.declarations {
            let BindingPattern::BindingIdentifier(id) = &v.id else {
                return self.err(v.span, "no destructuring in the subset");
            };
            if let Some(t) = &v.type_annotation
                && !matches!(t.type_annotation, TSType::TSNumberKeyword(_))
            {
                return self.err(t.span, "only `number` annotations are in the subset");
            }
            let Some(init) = &v.init else {
                return self.err(v.span, "a variable needs an initializer");
            };
            let (c, t) = self.expr(init)?;
            if t == Ty::Undef {
                return self.err(v.span, "this value cannot be kept in a variable");
            }
            let var = self.declare(id.name.as_str(), t);
            let (rust, ty) = (self.vars[var].rust.clone(), self.vars[var].ty);
            if let Ty::View(_) = ty {
                continue;
            }
            let c = coerce(c, t, ty).or_else(|w| self.err(v.span, &w))?;
            let mutable = if d.kind == VariableDeclarationKind::Let {
                "mut "
            } else {
                ""
            };
            writeln!(out, "let {mutable}{rust}: {} = {c};", rust_ty(ty)).unwrap();
        }
        Ok(())
    }

    fn stmt(&mut self, s: &Statement<'a>, out: &mut String) -> R<()> {
        match s {
            Statement::VariableDeclaration(d) => self.declaration(d, out)?,
            Statement::ExpressionStatement(e) => {
                let (c, _) = self.expr(&e.expression)?;
                writeln!(out, "{c};").unwrap();
            }
            Statement::BlockStatement(b) => {
                out.push_str("{\n");
                self.block(&b.body, out)?;
                out.push_str("}\n");
            }
            Statement::IfStatement(i) => {
                let t = self.test(&i.test)?;
                writeln!(out, "if {t} {{").unwrap();
                self.block(std::slice::from_ref(&i.consequent), out)?;
                out.push('}');
                if let Some(e) = &i.alternate {
                    out.push_str(" else {\n");
                    self.block(std::slice::from_ref(e), out)?;
                    out.push('}');
                }
                out.push('\n');
            }
            Statement::ForStatement(f) => {
                let n = self.next_label;
                self.next_label += 1;
                self.scopes.push(HashMap::new());
                out.push_str("{\n");
                match &f.init {
                    Some(ForStatementInit::VariableDeclaration(d)) => self.declaration(d, out)?,
                    Some(e) => {
                        let (c, _) = self.expr(e.to_expression())?;
                        writeln!(out, "{c};").unwrap();
                    }
                    None => {}
                }
                writeln!(out, "'l{n}: loop {{").unwrap();
                if let Some(t) = &f.test {
                    let t = self.test(t)?;
                    writeln!(out, "if !{t} {{ break; }}").unwrap();
                }
                writeln!(out, "'c{n}: {{").unwrap();
                self.loops.push(n);
                self.block(std::slice::from_ref(&f.body), out)?;
                self.loops.pop();
                out.push_str("}\n");
                if let Some(u) = &f.update {
                    let (c, _) = self.expr(u)?;
                    writeln!(out, "{c};").unwrap();
                }
                out.push_str("}\n}\n");
                self.scopes.pop();
            }
            Statement::ContinueStatement(c) if c.label.is_none() => match self.loops.last() {
                Some(n) => writeln!(out, "break 'c{n};").unwrap(),
                None => return self.err(c.span, "continue outside a loop"),
            },
            Statement::BreakStatement(b) if b.label.is_none() => match self.loops.last() {
                Some(n) => writeln!(out, "break 'l{n};").unwrap(),
                None => return self.err(b.span, "break outside a loop"),
            },
            Statement::ReturnStatement(r) => match &r.argument {
                Some(e) => {
                    let v = self.num(e)?;
                    writeln!(out, "return Ok({v});").unwrap();
                }
                None => out.push_str("return Ok(0.0);\n"),
            },
            Statement::EmptyStatement(_) => {}
            _ => return self.err(s.span(), "this statement is not in the subset"),
        }
        Ok(())
    }
}

fn run_fn(m: &Module, k: usize) -> R<String> {
    let sys = &m.systems[k];
    let f = sys.run;
    if f.r#async || f.generator {
        return m.err(
            f.span,
            "async and generator functions are not in the subset",
        );
    }
    let chunk = match f.params.items.as_slice() {
        [p] => match &p.pattern {
            BindingPattern::BindingIdentifier(id) => id.name.to_string(),
            _ => return m.err(p.span, "run takes `chunk`"),
        },
        _ => return m.err(f.span, "run takes one parameter, the chunk"),
    };
    let body = f.body.as_ref().unwrap();
    let mut fx = Fx {
        m,
        sys,
        chunk,
        scopes: vec![],
        vars: vec![],
        prior: vec![],
        changed: true,
        loops: vec![],
        next_label: 0,
    };
    let mut code = String::new();
    for _ in 0..8 {
        if !fx.changed {
            break;
        }
        fx.changed = false;
        fx.vars.clear();
        fx.next_label = 0;
        code.clear();
        fx.block(&body.statements, &mut code)?;
        fx.prior = fx.vars.iter().map(|v| v.ty).collect();
    }
    let mut out = String::new();
    writeln!(out, "/// `{}`", sys.name).unwrap();
    writeln!(out, "#[inline(never)]\n#[allow(unused, unused_mut, unused_parens, unused_labels, unreachable_code, clippy::all)]").unwrap();
    writeln!(
        out,
        "fn sys_{k}(m: &mut Module, c: &Chunk) -> Result<f64, String> {{"
    )
    .unwrap();
    writeln!(
        out,
        "let ents = Col {{ base: c.entities as *mut u8, len: c.len, stride: 8 }};"
    )
    .unwrap();
    for (t, &(l, _)) in sys.terms.iter().enumerate() {
        writeln!(
            out,
            "let t{t} = Col {{ base: c.cols[{t}], len: c.len, stride: {} }};",
            m.layouts[l].size
        )
        .unwrap();
    }
    out.push_str(&code);
    out.push_str("Ok(0.0)\n}\n\n");
    Ok(out)
}

/// Translates a script module's TypeScript to a Rust source module (see the crate docs).
pub fn translate(src: &str) -> R<String> {
    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, src, SourceType::ts().with_module(true)).parse();
    if parsed.diagnostics.errors().next().is_some() {
        return Err("bench.ts: syntax error".into());
    }
    let program: &Program = allocator.alloc(parsed.program);
    let mut m = Module {
        src,
        globals: HashMap::new(),
        layouts: vec![],
        state: vec![],
        systems: vec![],
    };
    for s in &program.body {
        match s {
            Statement::ImportDeclaration(_) => {}
            Statement::VariableDeclaration(d) => m.top(d)?,
            Statement::ExportDeclaration(e) => match &e.declaration {
                Declaration::VariableDeclaration(d) => m.top(d)?,
                Declaration::FunctionDeclaration(f)
                    if f.id.as_ref().is_some_and(|id| id.name.as_str() == "load") =>
                {
                    for s in &f.body.as_ref().unwrap().statements {
                        if let Statement::ExpressionStatement(e) = s
                            && let Expression::CallExpression(c) = &e.expression
                            && let Expression::Identifier(callee) = &c.callee
                            && callee.name.as_str() == "system"
                            && let Some(Expression::ObjectExpression(o)) =
                                c.arguments.first().and_then(|a| a.as_expression())
                        {
                            m.system(o)?;
                        } else {
                            return m
                                .err(s.span(), "load() may only register systems in the subset");
                        }
                    }
                }
                _ => return m.err(e.span, "this export is not in the subset"),
            },
            _ => return m.err(s.span(), "this top-level statement is not in the subset"),
        }
    }
    let mut out = String::from(
        "// @generated by ts2rs from scripts/bench.ts: the module's systems as Rust over the chunk's\n\
         // columns. Do not edit.\n\nuse bench::aot::{self, Col};\nuse bench::{Chunk, SysDesc};\n\n",
    );
    out.push_str("/// The module's state and the World ids of its components and channels.\npub struct Module {\n");
    writeln!(out, "    ids: [u32; {}],", m.layouts.len()).unwrap();
    for (k, (name, s)) in m.state.iter().enumerate() {
        match s {
            State::F64Array(n) => writeln!(out, "    /// `{name}`\n    s{k}: [f64; {n}],").unwrap(),
            State::Num(_) => writeln!(out, "    /// `{name}`\n    s{k}: f64,").unwrap(),
        }
    }
    out.push_str("}\n\nimpl Module {\n    /// Resolves the layouts' ids, as the module's load registers them.\n    pub fn new() -> Module {\n        Module {\n");
    let ids: Vec<String> = m
        .layouts
        .iter()
        .map(|l| format!("bench::host_id({:?}) as u32", l.name))
        .collect();
    writeln!(out, "            ids: [{}],", ids.join(", ")).unwrap();
    for (k, (_, s)) in m.state.iter().enumerate() {
        match s {
            State::F64Array(n) => writeln!(out, "            s{k}: [0.0; {n}],").unwrap(),
            State::Num(v) => writeln!(out, "            s{k}: {},", f64_lit(*v)).unwrap(),
        }
    }
    out.push_str("        }\n    }\n\n    pub fn systems() -> Vec<SysDesc> {\n        vec![\n");
    for s in &m.systems {
        let terms: Vec<String> = s
            .terms
            .iter()
            .map(|&(l, w)| format!("({:?}.into(), {w})", m.layouts[l].name))
            .collect();
        writeln!(
            out,
            "            SysDesc {{ name: {:?}.into(), terms: vec![{}] }},",
            s.name,
            terms.join(", ")
        )
        .unwrap();
    }
    out.push_str("        ]\n    }\n\n    pub fn run(&mut self, sys: usize, c: &Chunk) -> Result<f64, String> {\n        match sys {\n");
    for k in 0..m.systems.len() {
        writeln!(out, "            {k} => sys_{k}(self, c),").unwrap();
    }
    out.push_str("            _ => unreachable!(),\n        }\n    }\n}\n\n");
    for k in 0..m.systems.len() {
        out.push_str(&run_fn(&m, k)?);
    }
    Ok(out)
}
