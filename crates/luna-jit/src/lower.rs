//! The typed IR as the flat form: what the emitter writes as Rust, written as scalar
//! operations, loads, stores and calls of the runtime functions, operand by operand in the
//! IR's order. Both lowerings generate their code from the result, so every JavaScript rule
//! is decided once here.
//!
//! A record is the bytes of its layout behind a pointer (a value record: its numbers as `f64`
//! and its booleans as bytes, packed in field order, which is how one crosses the boundary).
//! Records are never written after they are built, so a binding shares the pointer. Each
//! function keeps the records it builds in a frame the caller hands it: no function calls
//! itself, so a call's frames are one block whose size is known when the module is lowered.

use std::collections::HashMap;

use luna_script_rt as rt;
use luna_tsc::Typed;
use luna_tsc::decl::{Kind as FieldKind, Layout};
use luna_tsc::ir::{
    Arith, Base, Bits, Capture, Cmd, Cmp, E, Expr, Function, Head, Kind, Method, N, Param, Part, S,
    Shape, Thrown, Ty, always_exits,
};
use serde_json::Value;

use crate::flat::{Bin, Callee, Entry, Func, Lowered, Mem, St, T, Un, X};
use crate::rt::Cx;

type R<V> = Result<V, String>;

/// Whether a value of `ty` is a reference to an object, an array or a map of the call's heap.
fn heap(ty: &Ty) -> bool {
    matches!(ty.real(), Ty::Arr(_) | Ty::Map(..) | Ty::Obj(_))
}

/// The kind of an array's elements or a map's values the runtime functions name: 0 a number,
/// 1 a boolean, 2 a reference, 3 to 5 the same or `undefined`.
fn kind(ty: &Ty) -> i32 {
    match ty.real() {
        Ty::Num(_) => 0,
        Ty::Bool => 1,
        Ty::Opt(t) => 3 + kind(&t),
        _ => 2,
    }
}

/// Whether a result of type `t` holds an array, which gives it no fixed size.
fn has_array(m: &Typed, t: &Ty) -> bool {
    match t.real() {
        Ty::Arr(_) => true,
        Ty::Obj(s) | Ty::Rec(s) => match &m.shapes[s] {
            Shape::Value { fields, .. } | Shape::Object { fields, .. } => {
                fields.iter().any(|(_, t)| has_array(m, t))
            }
            Shape::Layout { .. } => false,
        },
        _ => false,
    }
}

/// The type a field of `kind` reads as, before it is converted.
fn read_ty(kind: FieldKind) -> Ty {
    match kind {
        FieldKind::F32 => Ty::Num(N::F32),
        FieldKind::Bool => Ty::Bool,
        _ => Ty::NUM,
    }
}

/// Makes every check of a fault in `body` leave to `label` instead of returning: the
/// statements of a `try` block or a `catch` clause.
fn redirect(body: &mut [St], label: u32) {
    for s in body {
        match s {
            St::Check => *s = St::If(fault(), vec![St::Br(label)], vec![]),
            St::If(_, a, b) => {
                redirect(a, label);
                redirect(b, label);
            }
            St::Block(_, b) | St::Loop(_, b) => redirect(b, label),
            _ => {}
        }
    }
}

/// The kind of a map of `k` to `v` the runtime functions name.
fn map_kind(k: &Ty, v: &Ty) -> i32 {
    kind(k) * 6 + kind(v)
}

/// `ty` without `undefined`.
fn defined(ty: &Ty) -> Ty {
    match ty.real() {
        Ty::Opt(t) => *t,
        t => t,
    }
}

/// The element type of an array of type `ty`.
fn elem(ty: &Ty) -> R<Ty> {
    match ty.real() {
        Ty::Arr(t) => Ok(*t),
        t => Err(format!("{t:?} is no array")),
    }
}

/// Whether the call is failing: the flag a check reads.
fn fault() -> X {
    X::load(Mem::I32, X::Local(CX), 0)
}

/// The first locals of every function: the call, the function's frame and its captures.
const CX: u32 = 0;
const FP: u32 = 1;
const CAP: u32 = 2;

/// A value of the IR as the flat form holds it.
#[derive(Clone, Debug)]
enum V {
    Void,
    /// A number or a boolean (0 or 1).
    S(X),
    /// A record: the address of its bytes.
    Rec(X),
    /// Whether the value is defined, and the value, which is only read when it is.
    Opt(X, Box<V>),
}

/// Lowers every typed function of `m`, the functions numbered from `ids` up, for pointers of
/// type `pointer` (`I64` natively, `I32` in WebAssembly).
pub fn lower(m: &Typed, ids: u32, pointer: T) -> R<Lowered> {
    let mut texts = Vec::new();
    let mut funcs = Vec::new();
    let mut frames = Vec::new();
    let mut calls = Vec::new();
    let mut faults = Vec::new();
    for f in &m.functions {
        let mut fx = Fx::new(m, f, pointer, ids, &mut texts);
        funcs.push(fx.function()?);
        frames.push(fx.frame);
        calls.push(std::mem::take(&mut fx.callees));
        faults.push(fx.faults);
    }
    // A function may fault when it does itself or calls one that may; one that cannot needs
    // no check after its calls.
    loop {
        let more: Vec<usize> = (0..funcs.len())
            .filter(|&k| !faults[k] && calls[k].iter().any(|&c| faults[c]))
            .collect();
        if more.is_empty() {
            break;
        }
        more.into_iter().for_each(|k| faults[k] = true);
    }
    for f in &mut funcs {
        unchecked(&mut f.body, &faults);
    }
    // The frame a call of each function needs: its own and the largest of those it calls.
    // Typed functions never recurse (the typer keeps one that does interpreted), so the calls
    // hold no cycle; recursion compiled one day needs a frame of its own per activation.
    fn need(k: usize, frames: &[u32], calls: &[Vec<usize>], memo: &mut [Option<u32>]) -> u32 {
        if let Some(n) = memo[k] {
            return n;
        }
        let below = calls[k].iter().map(|&c| need(c, frames, calls, memo));
        let n = frames[k] + below.max().unwrap_or(0);
        memo[k] = Some(n);
        n
    }
    let mut memo = vec![None; funcs.len()];
    let mut entries = Vec::new();
    for (k, f) in m.functions.iter().enumerate() {
        let frame = need(k, &frames, &calls, &mut memo);
        let (captures, _) = capture_layout(&f.captures);
        let mut entry = Entry {
            func: None,
            system: f.kind == Kind::System,
            args: 0,
            out: 0,
            dynamic: false,
            frame,
            captures,
            site: f.entry_site,
        };
        if f.kind == Kind::System {
            entry.func = Some(k);
        } else if let Some(w) = wrapper(m, k, pointer)? {
            entry.func = Some(funcs.len());
            (entry.args, entry.out, entry.dynamic) = (w.args, w.out, w.dynamic);
            entry.frame += w.frame;
            funcs.push(w.func);
        }
        entries.push(entry);
    }
    Ok(Lowered {
        funcs,
        entries,
        texts,
    })
}

/// Removes the check after each call of a function that cannot fault.
fn unchecked(body: &mut Vec<St>, faults: &[bool]) {
    let mut k = 0;
    while k < body.len() {
        let safe = matches!(
            (&body[k], body.get(k + 1)),
            (St::Call { f: Callee::Fn(c), .. }, Some(St::Check)) if !faults[*c]
        );
        if safe {
            body.remove(k + 1);
        }
        match &mut body[k] {
            St::If(_, a, b) => {
                unchecked(a, faults);
                unchecked(b, faults);
            }
            St::Block(_, b) | St::Loop(_, b) => unchecked(b, faults),
            _ => {}
        }
        k += 1;
    }
}

fn pointer_bytes(p: T) -> u32 {
    if p == T::I64 { 8 } else { 4 }
}

fn pointer_mem(p: T) -> Mem {
    if p == T::I64 { Mem::I64 } else { Mem::I32 }
}

/// The bytes of a record of shape `s`.
fn shape_size(m: &Typed, s: usize) -> u32 {
    match &m.shapes[s] {
        Shape::Layout { layout, .. } => layout.size,
        // An object is held by reference, never by the tier.
        Shape::Value { fields, .. } | Shape::Object { fields, .. } => {
            fields.iter().map(|(_, t)| value_size(t)).sum()
        }
    }
}

/// The bytes of a value record's field: a number as an `f64`, a boolean as a byte, a
/// reference in eight bytes.
fn value_size(t: &Ty) -> u32 {
    if t.real() == Ty::Bool { 1 } else { 8 }
}

/// Where field `k` of a value record is.
fn value_offset(fields: &[(String, Ty)], k: usize) -> u32 {
    fields[..k].iter().map(|(_, t)| value_size(t)).sum()
}

/// The bytes of a capture record, and where each capture is: as the host encodes them, in
/// order.
fn capture_layout(captures: &[(String, Capture)]) -> (u32, Vec<u32>) {
    let mut at = 0;
    let offsets = captures.iter().map(|(_, c)| {
        let here = at;
        at += match c {
            Capture::Num | Capture::Entity => 8,
            Capture::Bool => 1,
            Capture::Handle => 4,
        };
        here
    });
    let offsets = offsets.collect();
    (at, offsets)
}

/// The type a value of `ty` has as one scalar.
fn scalar_type(ty: &Ty, pointer: T) -> T {
    match ty.real() {
        Ty::Num(N::Num | N::Int53(_)) => T::F64,
        Ty::Num(N::F32) => T::F32,
        Ty::Num(N::Index | N::I32 | N::U32) | Ty::Bool => T::I32,
        _ => pointer,
    }
}

/// The values a layout's sends, spawns and inserts start from: zeros, then each default as a
/// store of the constant writes it.
fn defaults(l: &Layout) -> Vec<u8> {
    let mut bytes = vec![0u8; l.size as usize];
    let Some(Value::Object(d)) = &l.default else {
        return bytes;
    };
    for f in &l.fields {
        let Some(v) = d.get(&f.name) else { continue };
        let one = |v: &Value| match (v, f.kind) {
            (Value::Bool(b), FieldKind::Bool) => Some(vec![u8::from(*b)]),
            (Value::Bool(b), _) => Some(constant(f.kind, f64::from(u8::from(*b)))),
            (Value::Number(n), _) => n.as_f64().map(|x| constant(f.kind, x)),
            _ => None,
        };
        let size = f.kind.size() as usize;
        let mut put = |j: usize, v: &Value| {
            if let Some(b) = one(v) {
                let at = f.offset as usize + j * size;
                bytes[at..at + size].copy_from_slice(&b);
            }
        };
        match v {
            Value::Array(a) if f.count > 1 => {
                (a.iter().enumerate().take(f.count as usize)).for_each(|(j, x)| put(j, x));
            }
            v if f.count == 1 => put(0, v),
            _ => {}
        }
    }
    bytes
}

/// Constant `x` as a field of `kind` stores it.
fn constant(kind: FieldKind, x: f64) -> Vec<u8> {
    let whole = x.fract() == 0.0;
    match kind {
        FieldKind::U8 | FieldKind::I8 => vec![rt::to_uint8(x)],
        FieldKind::U16 | FieldKind::I16 => rt::to_uint16(x).to_le_bytes().to_vec(),
        FieldKind::U32 | FieldKind::I32 => rt::to_uint32(x).to_le_bytes().to_vec(),
        FieldKind::F32 => (x as f32).to_le_bytes().to_vec(),
        FieldKind::F64 => x.to_le_bytes().to_vec(),
        FieldKind::U64 if whole && (0.0..18446744073709551616.0).contains(&x) => {
            (x as u64).to_le_bytes().to_vec()
        }
        FieldKind::I64 if whole && (-9223372036854775808.0..9223372036854775808.0).contains(&x) => {
            (x as i64).to_le_bytes().to_vec()
        }
        FieldKind::U64 | FieldKind::I64 => vec![0; 8],
        FieldKind::Entity => rt::Entity::from_number(x).0.to_le_bytes().to_vec(),
        FieldKind::Bool => vec![u8::from(rt::truthy(x))],
    }
}

/// One function being lowered.
struct Fx<'a> {
    m: &'a Typed,
    f: &'a Function,
    p: T,
    /// The first typed function's id; the interpreted functions the code calls follow them.
    ids: u32,
    /// The thrown messages' texts, which the code names by index.
    texts: &'a mut Vec<String>,
    locals: Vec<T>,
    /// The bindings in scope, innermost last.
    env: Vec<(String, V)>,
    /// The loops around: the IR's label, where a `break` goes and where a `continue` goes.
    labels: Vec<(String, u32, u32)>,
    next_label: u32,
    /// The bytes of the frame used so far.
    frame: u32,
    /// The statements of the block being written.
    out: Vec<St>,
    callees: Vec<usize>,
    /// Whether it can fault by itself.
    faults: bool,
    /// Per query term it takes a column of: the local holding the column and its shape.
    columns: HashMap<usize, (u32, usize)>,
    len: u32,
    entities: u32,
    clock: Option<(u32, u32)>,
    /// The local holding the end of the frame, which a called function's frame starts at.
    frame_end: Option<u32>,
    /// The local holding where a record result goes.
    result: Option<u32>,
    /// How many of the locals are its parameters, once known.
    params: usize,
    /// The `try` blocks and `catch` clauses around, innermost last: the label their faults
    /// and returns leave to, the local saying what they leave with (1 a return, 2 a fault),
    /// and how many map walks were around when they began.
    tries: Vec<(u32, u32, usize)>,
    /// The slots of the `catch` clauses around, innermost last: `throw e` throws the last's.
    catching: Vec<X>,
    /// The map iterations around: how many labels were around when each started, the map,
    /// its kind and the iteration's place.
    walks: Vec<(usize, X, i32, X)>,
    /// The local holding the value a `return` inside a `try` returns once `finally` ran.
    ret: Option<u32>,
}

impl<'a> Fx<'a> {
    fn new(m: &'a Typed, f: &'a Function, p: T, ids: u32, texts: &'a mut Vec<String>) -> Self {
        Fx {
            m,
            f,
            p,
            ids,
            texts,
            locals: vec![p, p, p],
            env: Vec::new(),
            labels: Vec::new(),
            next_label: 0,
            frame: 0,
            out: Vec::new(),
            callees: Vec::new(),
            faults: false,
            columns: HashMap::new(),
            len: 0,
            entities: 0,
            clock: None,
            frame_end: None,
            result: None,
            params: 0,
            tries: Vec::new(),
            catching: Vec::new(),
            walks: Vec::new(),
            ret: None,
        }
    }

    // ---- the function ----

    fn function(&mut self) -> R<Func> {
        let f = self.f;
        if f.kind == Kind::System {
            // The entry signature: its arguments and result, which a system has none of.
            self.local(self.p);
            self.local(self.p);
        } else if matches!(f.result, Ty::Rec(_)) {
            self.result = Some(self.local(self.p));
        }
        for p in &f.params {
            if let Param::Value(name, ty) = p {
                let l = self.local(scalar_type(ty, self.p));
                let v = match ty {
                    Ty::Rec(_) => V::Rec(X::Local(l)),
                    _ => V::S(X::Local(l)),
                };
                self.env.push((name.clone(), v));
            }
        }
        let params = self.locals.len();
        self.params = params;
        if f.kind == Kind::System {
            let (pm, pb) = (pointer_mem(self.p), pointer_bytes(self.p));
            self.len = self.local(T::I32);
            self.entities = self.local(self.p);
            let len = X::load(Mem::I32, X::Local(CX), Cx::LEN);
            self.out.push(St::Set(self.len, len));
            let entities = X::load(pm, X::Local(CX), Cx::ENTITIES);
            self.out.push(St::Set(self.entities, entities));
            for (term, shape, _) in &f.columns {
                let l = self.local(self.p);
                let columns = X::load(pm, X::Local(CX), Cx::columns(pb));
                self.out
                    .push(St::Set(l, X::load(pm, columns, *term as u32 * pb)));
                self.columns.insert(*term, (l, *shape));
            }
        }
        if let Some(site) = f.time {
            let at = self.alloc(16);
            let at = self.tmp(self.p, at);
            self.rt(
                "time",
                vec![X::Local(CX), X::I32(site as i32), at.clone()],
                None,
            )?;
            let (dt, step) = (self.local(T::F64), self.local(T::F64));
            self.out.push(St::Set(dt, X::load(Mem::F64, at.clone(), 0)));
            self.out.push(St::Set(step, X::load(Mem::F64, at, 8)));
            self.clock = Some((dt, step));
        }
        let body = self.block(&f.body)?;
        self.out.extend(body);
        if !always_exits(&f.body)
            && let (Some(to), Ty::Rec(s)) = (self.result, &f.result)
        {
            self.zero_fill(&X::Local(to), shape_size(self.m, *s));
        }
        let zero = self.zero_result();
        self.out.push(St::Return(zero));
        let mut body = std::mem::take(&mut self.out);
        if let Some(end) = self.frame_end {
            let end_at = self.padd(X::Local(FP), self.frame);
            body.insert(0, St::Set(end, end_at));
        }
        Ok(Func {
            params,
            locals: std::mem::take(&mut self.locals),
            result: self.result_type(),
            body,
        })
    }

    /// The scalar the function returns: none for nothing and for a record, which goes where
    /// the caller says.
    fn result_type(&self) -> Option<T> {
        match &self.f.result {
            Ty::Void | Ty::Rec(_) | Ty::Opt(_) => None,
            t => Some(scalar_type(t, self.p)),
        }
    }

    fn zero_result(&self) -> Option<X> {
        self.result_type().map(zero_of)
    }

    // ---- locals, memory and calls ----

    fn local(&mut self, t: T) -> u32 {
        self.locals.push(t);
        self.locals.len() as u32 - 1
    }

    /// `x` as an expression that can be read more than once: itself, or a new local set to it.
    fn tmp(&mut self, t: T, x: X) -> X {
        if x.is_simple() {
            return x;
        }
        let l = self.local(t);
        self.out.push(St::Set(l, x));
        X::Local(l)
    }

    fn pconst(&self, n: u32) -> X {
        if self.p == T::I64 {
            X::I64(i64::from(n))
        } else {
            X::I32(n as i32)
        }
    }

    fn padd(&self, at: X, n: u32) -> X {
        if n == 0 {
            at
        } else {
            X::bin(Bin::Add, self.p, at, self.pconst(n))
        }
    }

    /// The address `stride` bytes times row `row` past `at`.
    fn row(&self, at: X, row: X, stride: u32) -> X {
        let row = if self.p == T::I64 {
            X::un(Un::Extend, row)
        } else {
            row
        };
        let offset = X::bin(Bin::Mul, self.p, row, self.pconst(stride));
        X::bin(Bin::Add, self.p, at, offset)
    }

    /// `size` bytes of the frame: their address.
    fn alloc(&mut self, size: u32) -> X {
        let at = self.frame;
        self.frame += size.max(1).next_multiple_of(8);
        self.padd(X::Local(FP), at)
    }

    /// Stores `bytes` at `at` plus `offset`.
    fn fill(&mut self, at: &X, offset: u32, bytes: &[u8]) {
        let mut k = 0;
        while k < bytes.len() {
            let left = &bytes[k..];
            let (mem, n, v) = if let Some(b) = left.first_chunk::<8>() {
                (Mem::I64, 8, X::I64(i64::from_le_bytes(*b)))
            } else if let Some(b) = left.first_chunk::<4>() {
                (Mem::I32, 4, X::I32(i32::from_le_bytes(*b)))
            } else if let Some(b) = left.first_chunk::<2>() {
                (Mem::I16, 2, X::I32(i32::from(u16::from_le_bytes(*b))))
            } else {
                (Mem::U8, 1, X::I32(i32::from(left[0])))
            };
            self.out
                .push(St::Store(mem, at.clone(), offset + k as u32, v));
            k += n;
        }
    }

    fn zero_fill(&mut self, at: &X, size: u32) {
        self.fill(at, 0, &vec![0; size as usize]);
    }

    /// Copies `size` bytes from `from` to `to`.
    fn copy(&mut self, to: &X, from: &X, size: u32) {
        let mut k = 0;
        while k < size {
            let (mem, n) = match size - k {
                8.. => (Mem::I64, 8),
                4.. => (Mem::I32, 4),
                2.. => (Mem::U16, 2),
                _ => (Mem::U8, 1),
            };
            let v = X::load(mem, from.clone(), k);
            self.out.push(St::Store(mem, to.clone(), k, v));
            k += n;
        }
    }

    /// Calls runtime function `name`; its result, when it has one. One that takes the call
    /// can fault, so the call is checked.
    fn rt(&mut self, name: &str, args: Vec<X>, result: Option<T>) -> R<Option<X>> {
        let f = crate::rt::index(name).ok_or_else(|| format!("no runtime function `{name}`"))?;
        let dst = result.map(|t| self.local(t));
        self.out.push(St::Call {
            dst,
            f: Callee::Rt(f),
            args,
        });
        if crate::rt::RT[f].sig.starts_with('c') {
            self.faults = true;
            self.check();
        }
        Ok(dst.map(X::Local))
    }

    /// Returns when the call is failing; inside a `try`, the walks begun in it end first, as
    /// the fault leaves them for the `try`'s end.
    fn check(&mut self) {
        let from = self.tries.last().map_or(self.walks.len(), |t| t.2);
        if from == self.walks.len() {
            self.out.push(St::Check);
            return;
        }
        let mut ends = self.walk_ends(from);
        ends.push(St::Check);
        self.out.push(St::If(fault(), ends, vec![]));
    }

    /// A runtime function of numbers: its result.
    fn pure(&mut self, name: &str, args: Vec<X>, result: T) -> R<X> {
        Ok(self.rt(name, args, Some(result))?.expect("a result"))
    }

    /// Fault site `s` as generated code names it.
    fn site(&self, s: &u32) -> X {
        X::I32(*s as i32)
    }

    // ---- values ----

    fn lookup(&self, name: &str) -> R<V> {
        let found = self.env.iter().rev().find(|(n, _)| n == name);
        found
            .map(|(_, v)| v.clone())
            .ok_or_else(|| format!("`{}` reads `{name}`, which is not bound", self.f.key))
    }

    /// New locals for a value of `ty`.
    fn fresh(&mut self, ty: &Ty) -> V {
        match ty.real() {
            Ty::Void => V::Void,
            Ty::Opt(inner) => {
                let flag = self.local(T::I32);
                V::Opt(X::Local(flag), Box::new(self.fresh(&inner)))
            }
            Ty::Rec(_) => V::Rec(X::Local(self.local(self.p))),
            t => V::S(X::Local(self.local(scalar_type(&t, self.p)))),
        }
    }

    /// Sets the locals `to` holds to `v`.
    fn assign(&mut self, to: &V, v: V) {
        match (to, v) {
            (V::S(X::Local(l)), V::S(x)) | (V::Rec(X::Local(l)), V::Rec(x)) => {
                self.out.push(St::Set(*l, x));
            }
            (V::Opt(X::Local(l), to), V::Opt(flag, v)) => {
                self.out.push(St::Set(*l, flag));
                self.assign(to, *v);
            }
            _ => {}
        }
    }

    /// `v` in locals of its own.
    fn bind(&mut self, ty: &Ty, v: V) -> V {
        let to = self.fresh(ty);
        self.assign(&to, v);
        to
    }

    /// The value an undefined `ty` holds: nothing reads it.
    fn zero(&self, ty: &Ty) -> V {
        match ty.real() {
            Ty::Void => V::Void,
            Ty::Opt(inner) => V::Opt(X::I32(0), Box::new(self.zero(&inner))),
            Ty::Rec(_) => V::Rec(self.pconst(0)),
            t => V::S(zero_of(scalar_type(&t, self.p))),
        }
    }

    fn scalar(&mut self, e: &Expr) -> R<X> {
        match self.expr(e)? {
            V::S(x) => Ok(x),
            v => Err(format!("`{}`: {v:?} where a number is read", self.f.key)),
        }
    }

    fn record(&mut self, e: &Expr) -> R<(X, u32)> {
        let Ty::Rec(s) = e.ty.real() else {
            return Err(format!(
                "`{}`: {:?} where a record is read",
                self.f.key, e.ty
            ));
        };
        match self.expr(e)? {
            V::Rec(at) => Ok((self.tmp(self.p, at), shape_size(self.m, s))),
            v => Err(format!("`{}`: {v:?} where a record is read", self.f.key)),
        }
    }

    /// `e` as an `f64`.
    fn num(&mut self, e: &Expr) -> R<X> {
        match self.conv(e, &Ty::NUM)? {
            V::S(x) => Ok(x),
            v => Err(format!("`{}`: {v:?} where a number is read", self.f.key)),
        }
    }

    fn conv(&mut self, e: &Expr, to: &Ty) -> R<V> {
        let v = self.expr(e)?;
        self.convert(v, &e.ty, to)
    }

    /// `v`, a value of type `from`, as a value of type `to`, as JavaScript converts it.
    fn convert(&mut self, v: V, from: &Ty, to: &Ty) -> R<V> {
        Ok(match (from.real(), to.real(), v) {
            (Ty::Num(a), Ty::Num(b), V::S(x)) => V::S(self.number(x, a, b)?),
            (Ty::Opt(a), Ty::Opt(b), V::Opt(flag, v)) if a != b => {
                V::Opt(flag, Box::new(self.convert(*v, &a, &b)?))
            }
            // A defined value where one may be undefined.
            (a, Ty::Opt(b), v) if !matches!(a, Ty::Opt(_) | Ty::Void) => {
                V::Opt(X::I32(1), Box::new(self.convert(v, &a, &b)?))
            }
            (_, _, v) => v,
        })
    }

    fn number(&mut self, x: X, a: N, b: N) -> R<X> {
        let double = |x: X| match a {
            N::Index | N::U32 => X::un(Un::F64FromU32, x),
            N::I32 => X::un(Un::F64FromI32, x),
            N::F32 => widen(x),
            N::Num | N::Int53(_) => x,
        };
        Ok(match (a, b) {
            (_, N::Num | N::Int53(_)) => double(x),
            // An `i32` and a `u32` are the same bits.
            (N::I32 | N::U32, N::I32 | N::U32) | (N::F32, N::F32) | (_, N::Index) => x,
            (_, N::I32 | N::U32) => self.int32(double(x))?,
            (_, N::F32) => narrow(double(x)),
        })
    }

    /// ToInt32 of an `f64`, whose bits are ToUint32's.
    fn int32(&mut self, x: X) -> R<X> {
        match x {
            X::F64(bits) => Ok(X::I32(rt::to_int32(f64::from_bits(bits)))),
            x => self.pure("to_int32", vec![x], T::I32),
        }
    }

    /// Whether an `f64` is truthy: neither a zero nor NaN.
    fn truthy(&mut self, x: X) -> X {
        let x = self.tmp(T::F64, x);
        let nonzero = X::bin(Bin::Ne, T::F64, x.clone(), X::f64(0.0));
        let number = X::bin(Bin::Eq, T::F64, x.clone(), x);
        X::bin(Bin::And, T::I32, nonzero, number)
    }

    /// A float as a script's store writes it: every NaN as the NaN literal's bits.
    fn store_float(&mut self, t: T, x: X) -> X {
        let nan = if t == T::F64 {
            X::F64(f64::NAN.to_bits())
        } else {
            X::F32(f32::NAN.to_bits())
        };
        match x {
            X::F64(bits) if !f64::from_bits(bits).is_nan() => x,
            X::F32(bits) if !f32::from_bits(bits).is_nan() => x,
            X::F64(_) | X::F32(_) => nan,
            x => {
                let x = self.tmp(t, x);
                let is_nan = X::bin(Bin::Ne, t, x.clone(), x.clone());
                X::Select(Box::new(is_nan), Box::new(nan), Box::new(x))
            }
        }
    }

    /// What a field of `kind` holds of `v`, as a typed array stores it, and how it is stored.
    fn stored(&mut self, kind: FieldKind, v: &Expr) -> R<(Mem, X)> {
        let x = self.expr(v)?;
        self.stored_value(kind, x, &v.ty)
    }

    /// [`Fx::stored`] of `v`, a value of type `ty`.
    fn stored_value(&mut self, kind: FieldKind, v: V, ty: &Ty) -> R<(Mem, X)> {
        let to = |s: &mut Self, t: &Ty| match s.convert(v.clone(), ty, t)? {
            V::S(x) => Ok(x),
            v => Err(format!("`{}`: stores {v:?}", s.f.key)),
        };
        Ok(match kind {
            FieldKind::U8 | FieldKind::I8 => {
                let x = to(self, &Ty::NUM)?;
                (Mem::U8, self.int32(x)?)
            }
            FieldKind::U16 | FieldKind::I16 => {
                let x = to(self, &Ty::NUM)?;
                (Mem::U16, self.int32(x)?)
            }
            FieldKind::U32 | FieldKind::I32 => (Mem::I32, to(self, &Ty::Num(N::I32))?),
            FieldKind::F32 => {
                let x = to(self, &Ty::Num(N::F32))?;
                (Mem::F32, self.store_float(T::F32, x))
            }
            FieldKind::F64 => {
                let x = to(self, &Ty::NUM)?;
                (Mem::F64, self.store_float(T::F64, x))
            }
            FieldKind::Entity => {
                let x = to(self, &Ty::NUM)?;
                (Mem::I64, self.pure("entity", vec![x], T::I64)?)
            }
            FieldKind::Bool if ty.real() == Ty::Bool => (Mem::U8, to(self, &Ty::Bool)?),
            FieldKind::Bool => {
                let x = to(self, &Ty::NUM)?;
                (Mem::U8, self.truthy(x))
            }
            FieldKind::U64 | FieldKind::I64 => {
                return Err(format!("`{}` writes a 64-bit field", self.f.key));
            }
        })
    }

    /// The field of `kind` at `at` plus `offset`, as a script reads it.
    fn read(&self, kind: FieldKind, at: X, offset: u32) -> R<X> {
        let load = |m| X::load(m, at.clone(), offset);
        Ok(match kind {
            FieldKind::U8 => X::un(Un::F64FromI32, load(Mem::U8)),
            FieldKind::I8 => X::un(Un::F64FromI32, load(Mem::I8)),
            FieldKind::U16 => X::un(Un::F64FromI32, load(Mem::U16)),
            FieldKind::I16 => X::un(Un::F64FromI32, load(Mem::I16)),
            FieldKind::U32 => X::un(Un::F64FromU32, load(Mem::I32)),
            FieldKind::I32 => X::un(Un::F64FromI32, load(Mem::I32)),
            FieldKind::Entity => X::un(Un::F64FromU64, load(Mem::I64)),
            FieldKind::Bool => X::bin(Bin::Ne, T::I32, load(Mem::U8), X::I32(0)),
            FieldKind::F32 => load(Mem::F32),
            FieldKind::F64 => load(Mem::F64),
            FieldKind::U64 | FieldKind::I64 => {
                return Err(format!("`{}` reads a 64-bit field", self.f.key));
            }
        })
    }

    /// Field `k` of the record of shape `s` at `at`: a value record's, a layout's or an
    /// object's.
    fn field(&self, at: X, s: usize, k: usize) -> R<X> {
        match &self.m.shapes[s] {
            Shape::Value { fields, .. } => Ok(self.word(&fields[k].1, at, value_offset(fields, k))),
            Shape::Object { fields, .. } => Ok(self.word(&fields[k].1, at, 8 * k as u32)),
            Shape::Layout { layout, .. } => {
                let f = &layout.fields[k];
                self.read(f.kind, at, f.offset)
            }
        }
    }

    /// How a value record's or an object's field of type `t` is held: a boolean as a byte, a
    /// reference as a pointer, a number as an `f64`.
    fn value_mem(&self, t: &Ty) -> Mem {
        match t.real() {
            Ty::Bool => Mem::U8,
            t if heap(&t) => pointer_mem(self.p),
            _ => Mem::F64,
        }
    }

    /// The value of type `t` held at `at` plus `offset` as [`Fx::value_mem`] says.
    fn word(&self, t: &Ty, at: X, offset: u32) -> X {
        let x = X::load(self.value_mem(t), at, offset);
        match t.real() {
            Ty::Bool => X::bin(Bin::Ne, T::I32, x, X::I32(0)),
            _ => x,
        }
    }

    fn layout(&self, s: usize) -> R<&'a Layout> {
        let m = self.m;
        match &m.shapes[s] {
            Shape::Layout { layout, .. } => Ok(layout),
            _ => Err(format!("`{}`: a layout's record is read", self.f.key)),
        }
    }

    /// The captured handle `name`: its id.
    fn handle(&self, name: &str) -> R<X> {
        let (_, offsets) = capture_layout(&self.f.captures);
        let k = self.f.captures.iter().position(|(n, _)| n == name);
        let k = k.ok_or_else(|| format!("`{}` does not capture `{name}`", self.f.key))?;
        Ok(X::load(Mem::I32, X::Local(CAP), offsets[k]))
    }

    /// Builds the record literal of `shape` at `at`.
    fn build(&mut self, at: &X, shape: usize, fields: &[(usize, Vec<Expr>)], base: Base) -> R<()> {
        let m = self.m;
        match &m.shapes[shape] {
            Shape::Value { fields: names, .. } => {
                for (k, vs) in fields {
                    let (_, t) = &names[*k];
                    let V::S(x) = self.conv(&vs[0], t)? else {
                        return Err(format!("`{}`: a record holds a record", self.f.key));
                    };
                    let mem = self.value_mem(t);
                    self.out
                        .push(St::Store(mem, at.clone(), value_offset(names, *k), x));
                }
            }
            Shape::Layout { layout, .. } => {
                match base {
                    Base::Default if layout.default.is_some() => {
                        self.fill(at, 0, &defaults(layout))
                    }
                    _ => self.zero_fill(at, layout.size),
                }
                for (k, vs) in fields {
                    let f = &layout.fields[*k];
                    for (j, v) in vs.iter().enumerate() {
                        let offset = f.offset + j as u32 * f.kind.size();
                        let Ty::Opt(inner) = v.ty.real() else {
                            let (mem, x) = self.stored(f.kind, v)?;
                            self.out.push(St::Store(mem, at.clone(), offset, x));
                            continue;
                        };
                        // An element that may be `undefined` is stored as the runtime's
                        // encoder stores it.
                        let V::Opt(flag, x) = self.expr(v)? else {
                            return Err(format!("`{}`: an optional element", self.f.key));
                        };
                        let flag = self.tmp(T::I32, flag);
                        let some = self.within(|s| {
                            let (mem, x) = s.stored_value(f.kind, *x, &inner)?;
                            s.out.push(St::Store(mem, at.clone(), offset, x));
                            Ok(())
                        })?;
                        let none = self.within(|s| {
                            let (at_, bytes) = match f.kind {
                                FieldKind::Entity | FieldKind::Bool => {
                                    (f.offset, constant(f.kind, j as f64))
                                }
                                FieldKind::F32 => (offset, f32::NAN.to_le_bytes().to_vec()),
                                FieldKind::F64 => (offset, f64::NAN.to_le_bytes().to_vec()),
                                kind => (offset, vec![0; kind.size() as usize]),
                            };
                            s.fill(at, at_, &bytes);
                            Ok(())
                        })?;
                        self.out.push(St::If(flag, some, none));
                    }
                }
            }
            Shape::Object { .. } => {
                return Err(format!("`{}`: an object as a record", self.f.key));
            }
        }
        Ok(())
    }

    // ---- statements ----

    /// `stmts` as a block of their own: bindings made inside end with it.
    fn block(&mut self, stmts: &[S]) -> R<Vec<St>> {
        let scope = self.env.len();
        let outer = std::mem::take(&mut self.out);
        let r = stmts.iter().try_for_each(|s| self.stmt(s));
        self.env.truncate(scope);
        let body = std::mem::replace(&mut self.out, outer);
        r.map(|()| body)
    }

    /// What `f` writes, as a block.
    fn within(&mut self, f: impl FnOnce(&mut Self) -> R<()>) -> R<Vec<St>> {
        let outer = std::mem::take(&mut self.out);
        let r = f(self);
        let body = std::mem::replace(&mut self.out, outer);
        r.map(|()| body)
    }

    fn label(&mut self) -> u32 {
        self.next_label += 1;
        self.next_label
    }

    /// Where a `break` and a `continue` of `label` go, and the label's place among those
    /// around.
    fn target(&self, label: &str) -> R<(u32, u32, usize)> {
        let found = self.labels.iter().rposition(|(l, ..)| l == label);
        let k = found
            .ok_or_else(|| format!("`{}` leaves `{label}`, which is not around", self.f.key))?;
        let (_, b, c) = self.labels[k];
        Ok((b, c, k))
    }

    /// Ends the map iterations a jump to the loop of the label at `k` among those around
    /// leaves (all of them for `None`, a return); an iteration a loop's own end ends is not
    /// among them.
    fn end_walks(&mut self, k: Option<usize>) {
        let from = (self.walks.iter())
            .position(|w| k.is_none_or(|k| k < w.0))
            .unwrap_or(self.walks.len());
        let ends = self.walk_ends(from);
        self.out.extend(ends);
    }

    /// The calls that end the walks around from the one at `from` on, innermost first.
    fn walk_ends(&self, from: usize) -> Vec<St> {
        let end = crate::rt::index("map_end").expect("map_end");
        (self.walks[from..].iter().rev())
            .map(|(_, m, kind, w)| St::Call {
                dst: None,
                f: Callee::Rt(end),
                args: vec![m.clone(), X::I32(*kind), w.clone()],
            })
            .collect()
    }

    /// Leaves the function with `value`: through the `finally` blocks of the `try` blocks
    /// around, which return it once they ran. Only the walks begun inside the innermost `try`
    /// end on the way to its `finally`, which may go on with the others.
    fn leave(&mut self, value: Option<X>) {
        let from = self.tries.last().map_or(0, |t| t.2);
        let ends = self.walk_ends(from);
        self.out.extend(ends);
        match self.tries.last().copied() {
            None => self.out.push(St::Return(value)),
            Some((label, pending, _)) => {
                if let Some(x) = value {
                    let t = self.result_type().expect("a scalar result");
                    let ret = match self.ret {
                        Some(r) => r,
                        None => {
                            let r = self.local(t);
                            *self.ret.insert(r)
                        }
                    };
                    self.out.push(St::Set(ret, x));
                }
                self.out.push(St::Set(pending, X::I32(1)));
                self.out.push(St::Br(label));
            }
        }
    }

    /// After a `try` that a `return` left: leaves the function with what it returned.
    fn leave_returned(&mut self) {
        let value = self.ret.map(X::Local);
        let value = self.result_type().map(|t| value.unwrap_or(zero_of(t)));
        self.leave(value);
    }

    /// When the call is failing, takes the fault into `try` slot `slot` and sets `pending`
    /// to 2; a panic, which no `catch` takes, goes on failing.
    fn catch_fault(&mut self, slot: &X, pending: u32) -> R<()> {
        let take = self.within(|s| {
            let t = s.pure("try_take", vec![X::Local(CX), slot.clone()], T::I32)?;
            s.out
                .push(St::If(X::un(Un::Eqz, t), vec![St::Check], vec![]));
            s.out.push(St::Set(pending, X::I32(2)));
            Ok(())
        })?;
        self.out.push(St::If(fault(), take, vec![]));
        Ok(())
    }

    /// `body` as a block whose faults and returns leave to its end, with `pending` saying
    /// which.
    fn guarded(&mut self, body: &[S], pending: u32) -> R<()> {
        let label = self.label();
        self.tries.push((label, pending, self.walks.len()));
        let b = self.block(body);
        self.tries.pop();
        let mut b = b?;
        redirect(&mut b, label);
        self.out.push(St::Block(label, b));
        Ok(())
    }

    fn stmt(&mut self, s: &S) -> R<()> {
        let cx = || X::Local(CX);
        match s {
            S::Line(_) => {}
            S::SetField { obj, field, value } => {
                let Ty::Obj(s) = obj.ty.real() else {
                    return Err(format!("`{}` writes a field of no object", self.f.key));
                };
                let Shape::Object { fields, .. } = &self.m.shapes[s] else {
                    return Err(format!("`{}`: an object's shape", self.f.key));
                };
                let t = &fields[*field].1;
                let o = self.scalar(obj)?;
                let o = self.tmp(self.p, o);
                let V::S(x) = self.conv(value, t)? else {
                    return Err(format!("`{}` writes a field of no value", self.f.key));
                };
                let mem = self.value_mem(t);
                self.out.push(St::Store(mem, o, 8 * *field as u32, x));
            }
            S::SetIndex {
                arr,
                index,
                value,
                grow,
            } => {
                let el = elem(&arr.ty)?;
                let a = self.scalar(arr)?;
                let a = self.tmp(self.p, a);
                let k = self.num(index)?;
                let k = self.tmp(T::F64, k);
                let v = self.conv(value, &el)?;
                let v = self.put(v, &el);
                let kind = X::I32(kind(&el));
                match grow {
                    Some(site) => {
                        let args = vec![cx(), self.site(site), a, kind, k, v];
                        self.rt("arr_set_grow", args, None)?;
                    }
                    None => {
                        self.rt("arr_set", vec![a, kind, k, v], None)?;
                    }
                }
            }
            S::ForOf {
                var,
                array,
                label,
                body,
            } => {
                let el = elem(&array.ty)?;
                let a = self.scalar(array)?;
                let a = self.tmp(self.p, a);
                let kind = X::I32(kind(&el));
                let at = self.local(T::I32);
                self.out.push(St::Set(at, X::I32(0)));
                let slot = self.alloc(16);
                let slot = self.tmp(self.p, slot);
                let (leave, next, top) = (self.label(), self.label(), self.label());
                let turn = self.within(|s| {
                    let args = vec![a.clone(), kind.clone(), X::Local(at), slot.clone()];
                    let r = s.pure("arr_at", args, T::I32)?;
                    let r = s.tmp(T::I32, r);
                    s.out.push(St::If(
                        X::un(Un::Eqz, r.clone()),
                        vec![St::Br(leave)],
                        vec![],
                    ));
                    let step = X::bin(Bin::Add, T::I32, X::Local(at), X::I32(1));
                    s.out.push(St::Set(at, step));
                    let defined = X::bin(Bin::Eq, T::I32, r, X::I32(2));
                    let v = s.take(&slot, &el, Some(defined));
                    let v = s.bind(&el, v);
                    s.labels.push((label.clone(), leave, next));
                    s.env.push((var.clone(), v));
                    let body = s.block(body);
                    s.env.pop();
                    s.labels.pop();
                    s.out.push(St::Block(next, body?));
                    s.out.push(St::Br(top));
                    Ok(())
                })?;
                self.out.push(St::Block(leave, vec![St::Loop(top, turn)]));
            }
            S::ForMap {
                key,
                value,
                map,
                label,
                body,
            } => {
                let Ty::Map(kt, vt) = map.ty.real() else {
                    return Err(format!("`{}` walks no map", self.f.key));
                };
                let m = self.scalar(map)?;
                let m = self.tmp(self.p, m);
                let kind = X::I32(map_kind(&kt, &vt));
                let w = self.pure("map_start", vec![m.clone(), kind.clone()], T::I32)?;
                let w = self.tmp(T::I32, w);
                let (ks, vs) = (self.alloc(16), self.alloc(16));
                let (ks, vs) = (self.tmp(self.p, ks), self.tmp(self.p, vs));
                let (leave, next, top) = (self.label(), self.label(), self.label());
                let k = kind.clone();
                let opened = self.labels.len();
                let turn = self.within(|s| {
                    let args = vec![m.clone(), k, w.clone(), ks.clone(), vs.clone()];
                    let r = s.pure("map_next", args, T::I32)?;
                    let r = s.tmp(T::I32, r);
                    s.out.push(St::If(
                        X::un(Un::Eqz, r.clone()),
                        vec![St::Br(leave)],
                        vec![],
                    ));
                    let kv = s.take(&ks, &kt, None);
                    let kv = s.bind(&kt, kv);
                    let defined = X::bin(Bin::Eq, T::I32, r, X::I32(2));
                    let vv = s.take(&vs, &vt, Some(defined));
                    let vv = s.bind(&vt, vv);
                    s.labels.push((label.clone(), leave, next));
                    s.walks
                        .push((opened, m.clone(), map_kind(&kt, &vt), w.clone()));
                    s.env.push((key.clone(), kv));
                    s.env.push((value.clone(), vv));
                    let body = s.block(body);
                    s.env.truncate(s.env.len() - 2);
                    s.walks.pop();
                    s.labels.pop();
                    s.out.push(St::Block(next, body?));
                    s.out.push(St::Br(top));
                    Ok(())
                })?;
                self.out.push(St::Block(leave, vec![St::Loop(top, turn)]));
                self.rt("map_end", vec![m, kind, w], None)?;
            }
            S::Count {
                var,
                events,
                label,
                body,
            } => {
                let h = self.events(events)?;
                let n = self.pure("ev_len", vec![cx(), h], T::I32)?;
                let n = self.tmp(T::I32, n);
                let i = self.local(T::I32);
                self.out.push(St::Set(i, X::I32(0)));
                let (leave, next, top) = (self.label(), self.label(), self.label());
                let turn = self.within(|s| {
                    let more = X::bin(Bin::LtU, T::I32, X::Local(i), n.clone());
                    s.out
                        .push(St::If(X::un(Un::Eqz, more), vec![St::Br(leave)], vec![]));
                    let row = V::S(X::un(Un::F64FromU32, X::Local(i)));
                    let row = s.bind(&Ty::NUM, row);
                    s.labels.push((label.clone(), leave, next));
                    s.env.push((var.clone(), row));
                    let body = s.block(body);
                    s.env.pop();
                    s.labels.pop();
                    s.out.push(St::Block(next, body?));
                    let step = X::bin(Bin::Add, T::I32, X::Local(i), X::I32(1));
                    s.out.push(St::Set(i, step));
                    s.out.push(St::Br(top));
                    Ok(())
                })?;
                self.out.push(St::Block(leave, vec![St::Loop(top, turn)]));
            }
            S::Events {
                name,
                site,
                channel,
                shape,
                cursor,
            } => {
                let size = self.layout(*shape)?.size;
                let c = self.num(cursor)?;
                let c = self.tmp(T::F64, c);
                let args = vec![
                    cx(),
                    self.site(site),
                    self.handle(channel)?,
                    c,
                    X::I32(size as i32),
                ];
                let h = self.pure("ev_read", args, T::I32)?;
                let h = self.bind(&Ty::Num(N::U32), V::S(h));
                self.env.push((name.clone(), h));
            }
            S::SetCell(k, v) => {
                let x = self.num(v)?;
                let x = self.tmp(T::F64, x);
                let (site, n) = self.cells()?;
                let args = vec![cx(), site, n, X::I32(*k as i32), x];
                self.rt("cell_set", args, None)?;
            }
            S::Try {
                body,
                catch,
                finally,
            } => {
                // The slot of this activation's `try`, which holds the fault it caught.
                let slot = self.pure("try_open", vec![cx()], T::I32)?;
                let pending = self.local(T::I32);
                self.out.push(St::Set(pending, X::I32(0)));
                self.guarded(body, pending)?;
                self.catch_fault(&slot, pending)?;
                let is = |n: i32| X::bin(Bin::Eq, T::I32, X::Local(pending), X::I32(n));
                if let Some(c) = catch {
                    let caught = self.within(|s| {
                        s.out.push(St::Set(pending, X::I32(0)));
                        s.catching.push(slot.clone());
                        let r = s.guarded(c, pending);
                        s.catching.pop();
                        r?;
                        s.catch_fault(&slot, pending)
                    })?;
                    self.out.push(St::If(is(2), caught, vec![]));
                }
                let f = self.block(finally)?;
                self.out.extend(f);
                // What the block or the clause left with goes on after `finally`: a fault fails
                // the call again, and the slot closes.
                self.rt("try_end", vec![cx(), slot, X::Local(pending)], None)?;
                let returned = self.within(|s| {
                    s.leave_returned();
                    Ok(())
                })?;
                self.out.push(St::If(is(1), returned, vec![]));
            }
            S::Rethrow => {
                let slot = (self.catching.last().cloned())
                    .ok_or_else(|| format!("`{}` throws again outside a `catch`", self.f.key))?;
                self.rt("try_rethrow", vec![cx(), slot], None)?;
                self.check();
            }
            S::Let { name, ty, init, .. } => {
                let v = self.conv(init, ty)?;
                let v = self.bind(ty, v);
                self.env.push((name.clone(), v));
            }
            S::Set { name, value } => {
                let to = self.lookup(name)?;
                let v = self.expr(value)?;
                self.assign(&to, v);
            }
            S::Store {
                term,
                field,
                elem,
                row,
                value,
                mark,
            } => {
                let (column, shape) = self.columns[term];
                let layout = self.layout(shape)?;
                let f = &layout.fields[*field];
                let row = self.scalar(row)?;
                let (mem, x) = self.stored(f.kind, value)?;
                let at = self.row(X::Local(column), row.clone(), layout.size);
                let offset = f.offset + elem * f.kind.size();
                self.out.push(St::Store(mem, at, offset, x));
                if let Some(s) = mark {
                    self.rt("mark", vec![cx(), self.site(s), row], None)?;
                }
            }
            S::Eval(e) => {
                self.expr(e)?;
            }
            S::If { cond, then, els } => {
                let c = self.scalar(cond)?;
                let (then, els) = (self.block(then)?, self.block(els)?);
                self.out.push(St::If(c, then, els));
            }
            S::Rows { var, label, body } => {
                let i = self.local(T::I32);
                let (leave, next, top) = (self.label(), self.label(), self.label());
                self.labels.push((label.clone(), leave, next));
                self.env.push((var.clone(), V::S(X::Local(i))));
                let body = self.block(body);
                self.env.pop();
                self.labels.pop();
                // One test a turn, at its end: the loop is entered only with a row to run.
                let more = X::bin(Bin::LtU, T::I32, X::Local(i), X::Local(self.len));
                let step = X::bin(Bin::Add, T::I32, X::Local(i), X::I32(1));
                self.out.push(St::Set(i, X::I32(0)));
                let turn = vec![
                    St::Block(next, body?),
                    St::Set(i, step),
                    St::If(more.clone(), vec![St::Br(top)], vec![]),
                ];
                let rows = vec![St::If(more, vec![St::Loop(top, turn)], vec![])];
                self.out.push(St::Block(leave, rows));
            }
            S::Loop {
                label,
                cont,
                cond,
                post,
                body,
                update,
            } => {
                let (leave, top) = (self.label(), self.label());
                self.labels.push((label.clone(), leave, top));
                let inner = match cont {
                    Some(c) => {
                        let after = self.label();
                        self.labels.push((c.clone(), after, after));
                        let body = self.block(body);
                        self.labels.pop();
                        body.map(|b| vec![St::Block(after, b)])
                    }
                    None => self.block(body),
                };
                let update = self.block(update);
                self.labels.pop();
                let mut c = X::I32(0);
                let test = self.within(|s| {
                    c = s.scalar(cond)?;
                    Ok(())
                })?;
                let mut turn = Vec::new();
                if *post {
                    turn.extend(inner?);
                    turn.extend(update?);
                    turn.extend(test);
                    turn.push(St::If(c, vec![St::Br(top)], vec![]));
                } else {
                    turn.extend(test);
                    turn.push(St::If(X::un(Un::Eqz, c), vec![St::Br(leave)], vec![]));
                    turn.extend(inner?);
                    turn.extend(update?);
                    turn.push(St::Br(top));
                }
                self.out.push(St::Block(leave, vec![St::Loop(top, turn)]));
            }
            S::Break(l) => {
                let (leave, _, k) = self.target(l)?;
                self.end_walks(Some(k));
                self.out.push(St::Br(leave));
            }
            S::Continue(l) => {
                let (_, next, k) = self.target(l)?;
                self.end_walks(Some(k));
                self.out.push(St::Br(next));
            }
            S::Return(None) => self.leave(None),
            S::Return(Some(e)) => {
                let result = self.f.result.clone();
                match (&result, self.result) {
                    (Ty::Rec(s), Some(to)) => {
                        let to = X::Local(to);
                        match &e.e {
                            E::Record {
                                shape,
                                fields,
                                base,
                            } => self.build(&to, *shape, fields, *base)?,
                            _ => {
                                let (from, size) = self.record(e)?;
                                let _ = s;
                                self.copy(&to, &from, size);
                            }
                        }
                        self.leave(None);
                    }
                    _ => match self.conv(e, &result)? {
                        V::S(x) => self.leave(Some(x)),
                        _ => self.leave(None),
                    },
                }
            }
            S::Throw {
                site: s,
                thrown,
                message,
            } => {
                // The values first: a call among them may throw and catch, which takes the
                // message being put together.
                let mut pieces = Vec::new();
                for part in message {
                    pieces.push(match part {
                        Part::Text(t) => {
                            let texts = &mut *self.texts;
                            let n = texts.iter().position(|x| x == t).unwrap_or_else(|| {
                                texts.push(t.clone());
                                texts.len() - 1
                            });
                            ("msg_text", X::I32(n as i32))
                        }
                        Part::Value(v) => {
                            let (name, t, x) = match v.ty == Ty::Bool {
                                true => ("msg_bool", T::I32, self.scalar(v)?),
                                false => ("msg_num", T::F64, self.num(v)?),
                            };
                            // A local of its own: a later part may change what this one read.
                            let l = self.local(t);
                            self.out.push(St::Set(l, x));
                            (name, X::Local(l))
                        }
                    });
                }
                for (name, x) in pieces {
                    self.rt(name, vec![cx(), x], None)?;
                }
                match thrown {
                    Thrown::Error(kind) => {
                        let kinds = ["Error", "RangeError", "TypeError"];
                        let k = kinds.iter().position(|n| n == kind);
                        let k = k.ok_or_else(|| format!("`{}` throws a {kind}", self.f.key))?;
                        self.rt("throw", vec![cx(), self.site(s), X::I32(k as i32)], None)?;
                    }
                    Thrown::Status(name) => {
                        let all = luna_abi::status::ALL.iter();
                        let code = all.clone().find(|(_, n)| n == name).map(|(c, _)| *c);
                        let code =
                            code.ok_or_else(|| format!("`{}` throws status {name}", self.f.key))?;
                        self.rt("throw_status", vec![cx(), self.site(s), X::I32(code)], None)?;
                    }
                }
                // A throw always faults: the check after it is a return, unless a `try` is
                // around.
                if self.tries.is_empty() {
                    self.out.pop();
                    self.out.push(St::Return(None));
                }
            }
            S::Narrow { name, truthy, els } => {
                let V::Opt(flag, inner) = self.lookup(name)? else {
                    return Err(format!(
                        "`{}` narrows `{name}`, which is defined",
                        self.f.key
                    ));
                };
                let ok = self.local(T::I32);
                self.out.push(St::Set(ok, flag));
                // Whether it is truthy is asked of the defined value; the other path sees
                // the optional one.
                if let Some(t) = truthy {
                    self.env.push((name.clone(), (*inner).clone()));
                    let test = self.within(|s| {
                        let t = s.scalar(t)?;
                        s.out.push(St::Set(ok, t));
                        Ok(())
                    });
                    self.env.pop();
                    self.out.push(St::If(X::Local(ok), test?, vec![]));
                }
                let els = self.block(els)?;
                self.out
                    .push(St::If(X::un(Un::Eqz, X::Local(ok)), els, vec![]));
                self.env.push((name.clone(), *inner));
            }
            S::Command { site: s, cmd } => match cmd {
                Cmd::Insert {
                    entity,
                    handle,
                    record,
                } => {
                    let e = self.num(entity)?;
                    let e = self.tmp(T::F64, e);
                    let (at, size) = self.record(record)?;
                    let args = vec![
                        cx(),
                        self.site(s),
                        e,
                        self.handle(handle)?,
                        at,
                        X::I32(size as i32),
                    ];
                    self.rt("insert", args, None)?;
                }
                Cmd::Remove { entity, handle } => {
                    let e = self.num(entity)?;
                    self.rt(
                        "remove",
                        vec![cx(), self.site(s), e, self.handle(handle)?],
                        None,
                    )?;
                }
                Cmd::Despawn(e) => {
                    let e = self.num(e)?;
                    self.rt("despawn", vec![cx(), self.site(s), e], None)?;
                }
                Cmd::Attach { child, parent } => {
                    let c = self.num(child)?;
                    let c = self.tmp(T::F64, c);
                    let p = self.num(parent)?;
                    self.rt("attach", vec![cx(), self.site(s), c, p], None)?;
                }
                Cmd::Detach(e) => {
                    let e = self.num(e)?;
                    self.rt("detach", vec![cx(), self.site(s), e], None)?;
                }
            },
            S::Send {
                site: s,
                channel,
                record,
            } => {
                let (at, size) = self.record(record)?;
                let args = vec![
                    cx(),
                    self.site(s),
                    self.handle(channel)?,
                    at,
                    X::I32(size as i32),
                ];
                self.rt("send", args, None)?;
            }
            S::Block(b) => {
                let b = self.block(b)?;
                self.out.extend(b);
            }
        }
        Ok(())
    }

    // ---- expressions ----

    /// `a` or `b` by `c`, each evaluated only on its path, as a value of `ty`.
    fn choose(
        &mut self,
        c: X,
        ty: &Ty,
        a: impl FnOnce(&mut Self) -> R<V>,
        b: impl FnOnce(&mut Self) -> R<V>,
    ) -> R<V> {
        let to = self.fresh(ty);
        let then = self.within(|s| {
            let v = a(s)?;
            s.assign(&to, v);
            Ok(())
        })?;
        let els = self.within(|s| {
            let v = b(s)?;
            s.assign(&to, v);
            Ok(())
        })?;
        self.out.push(St::If(c, then, els));
        Ok(to)
    }

    fn expr(&mut self, x: &Expr) -> R<V> {
        let cx = || X::Local(CX);
        let (int, uint) = (Ty::Num(N::I32), Ty::Num(N::U32));
        Ok(match &x.e {
            E::With { name, value, body } => {
                let v = self.expr(value)?;
                let v = self.bind(&value.ty, v);
                self.env.push((name.clone(), v));
                let r = self.expr(body);
                self.env.pop();
                r?
            }
            E::Object { shape, fields } => {
                let Shape::Object { fields: names, .. } = &self.m.shapes[*shape] else {
                    return Err(format!("`{}`: an object's shape", self.f.key));
                };
                let words = X::I32(names.len() as i32);
                let o = self.pure("obj_new", vec![cx(), words], self.p)?;
                for (k, v) in fields {
                    let t = &names[*k].1;
                    let V::S(v) = self.conv(v, t)? else {
                        return Err(format!("`{}`: a field of no value", self.f.key));
                    };
                    let mem = self.value_mem(t);
                    self.out.push(St::Store(mem, o.clone(), 8 * *k as u32, v));
                }
                V::S(o)
            }
            E::ToObj(a) => {
                let (from, optional) = match a.ty.real() {
                    Ty::Opt(t) => (*t, true),
                    t => (t, false),
                };
                let (Ty::Rec(s), Ty::Obj(o)) = (from, defined(&x.ty)) else {
                    return Err(format!("`{}`: an object of no record", self.f.key));
                };
                match self.expr(a)? {
                    V::Opt(flag, v) if optional => {
                        let V::Rec(at) = *v else {
                            return Err(format!("`{}`: an object of no record", self.f.key));
                        };
                        self.choose(
                            flag,
                            &x.ty,
                            |f| Ok(V::Opt(X::I32(1), Box::new(V::S(f.object_of(at, s, o)?)))),
                            |f| Ok(f.zero(&x.ty)),
                        )?
                    }
                    V::Rec(at) => V::S(self.object_of(at, s, o)?),
                    v => return Err(format!("`{}`: an object of {v:?}", self.f.key)),
                }
            }
            E::FieldArray(r, k) => {
                let Ty::Rec(s) = r.ty.real() else {
                    return Err(format!("`{}`: an array field of no record", self.f.key));
                };
                let f = &self.layout(s)?.fields[*k];
                let (at, _) = self.record(r)?;
                V::S(self.field_array(&at, f, &elem(&x.ty)?)?)
            }
            E::Array(items) => {
                let el = elem(&x.ty)?;
                let kind = X::I32(kind(&el));
                let a = self.pure("arr_new", vec![cx(), kind.clone()], self.p)?;
                for item in items {
                    let v = self.conv(item, &el)?;
                    let slot = self.put(v, &el);
                    self.rt("arr_put", vec![a.clone(), kind.clone(), slot], None)?;
                }
                V::S(a)
            }
            E::Filled { site, len, value } => {
                let el = elem(&x.ty)?;
                // The length is checked before the value is evaluated.
                let n = self.num(len)?;
                let n = self.pure("arr_length", vec![cx(), self.site(site), n], T::I32)?;
                let v = self.conv(value, &el)?;
                let slot = self.put(v, &el);
                let args = vec![cx(), X::I32(kind(&el)), n, slot];
                V::S(self.pure("arr_filled", args, self.p)?)
            }
            E::NewMap => {
                let Ty::Map(k, v) = x.ty.real() else {
                    return Err(format!("`{}`: a map of {:?}", self.f.key, x.ty));
                };
                let kind = X::I32(map_kind(&k, &v));
                V::S(self.pure("map_new", vec![cx(), kind], self.p)?)
            }
            E::Method {
                op,
                recv,
                args,
                site,
            } => self.method(x, *op, recv, args, *site)?,
            E::EvLen(n) => {
                let h = self.events(n)?;
                let len = self.pure("ev_len", vec![cx(), h], T::I32)?;
                V::S(X::un(Un::F64FromU32, len))
            }
            E::EvNext(n) => {
                let h = self.events(n)?;
                V::S(self.pure("ev_next", vec![cx(), h], T::F64)?)
            }
            E::EvHead(n, head, row) => {
                let h = self.events(n)?;
                let row = self.num(row)?;
                let (name, t) = match head {
                    Head::Seq => ("ev_seq", T::F64),
                    Head::Step => ("ev_step", T::F64),
                    Head::Resimulating => ("ev_resim", T::I32),
                };
                V::S(self.pure(name, vec![cx(), h, row], t)?)
            }
            E::EvField {
                name,
                shape,
                field,
                elem,
                row,
            } => {
                let h = self.events(name)?;
                let f = &self.layout(*shape)?.fields[*field];
                let row = self.num(row)?;
                let at = self.pure("ev_record", vec![cx(), h, row], self.p)?;
                V::S(self.read(f.kind, at, f.offset + elem * f.kind.size())?)
            }
            E::Cell(k) => {
                let (site, n) = self.cells()?;
                let args = vec![cx(), site, n, X::I32(*k as i32)];
                V::S(self.pure("cell_get", args, T::F64)?)
            }
            E::Rust { .. } => {
                let key = &self.f.key;
                return Err(format!(
                    "`{key}` calls the module's Rust part, which it does not lower yet"
                ));
            }
            E::Num(v) => V::S(X::f64(*v)),
            E::Bool(b) => V::S(X::I32(i32::from(*b))),
            E::Undefined => self.zero(&x.ty),
            E::Local(n) => self.lookup(n)?,
            E::Cap(n) => {
                let (_, offsets) = capture_layout(&self.f.captures);
                let k = self.f.captures.iter().position(|(c, _)| c == n);
                let k = k.ok_or_else(|| format!("`{}` does not capture `{n}`", self.f.key))?;
                let at = X::Local(CAP);
                V::S(match self.f.captures[k].1 {
                    Capture::Bool => {
                        X::bin(Bin::Ne, T::I32, X::load(Mem::U8, at, offsets[k]), X::I32(0))
                    }
                    Capture::Handle => X::load(Mem::I32, at, offsets[k]),
                    Capture::Num | Capture::Entity => X::load(Mem::F64, at, offsets[k]),
                })
            }
            E::Neg(a) => V::S(X::un(Un::Neg, self.num(a)?)),
            E::Not(a) => V::S(X::un(Un::Eqz, self.scalar(a)?)),
            E::Truthy(a) => match a.ty {
                Ty::Num(N::I32 | N::U32 | N::Index) => {
                    V::S(X::bin(Bin::Ne, T::I32, self.scalar(a)?, X::I32(0)))
                }
                _ => {
                    let x = self.num(a)?;
                    V::S(self.truthy(x))
                }
            },
            E::Arith(op, a, b) => {
                let single = x.ty == Ty::Num(N::F32);
                let (t, a, b) = if single {
                    (T::F32, self.scalar(a)?, self.scalar(b)?)
                } else {
                    (T::F64, self.num(a)?, self.num(b)?)
                };
                let op = match op {
                    Arith::Add => Bin::Add,
                    Arith::Sub => Bin::Sub,
                    Arith::Mul => Bin::Mul,
                    Arith::Div => Bin::Div,
                    Arith::Rem => {
                        let name = if single { "rem_f32" } else { "rem" };
                        return Ok(V::S(self.pure(name, vec![a, b], t)?));
                    }
                };
                V::S(X::bin(op, t, a, b))
            }
            E::Bits(op, a, b) => {
                let (op, left) = match op {
                    Bits::Or => (Bin::Or, &int),
                    Bits::And => (Bin::And, &int),
                    Bits::Xor => (Bin::Xor, &int),
                    Bits::Shl => (Bin::Shl, &int),
                    Bits::Shr => (Bin::ShrS, &int),
                    Bits::UShr => (Bin::ShrU, &uint),
                };
                let (V::S(a), V::S(b)) = (self.conv(a, left)?, self.conv(b, &uint)?) else {
                    return Err(format!("`{}`: a bit operator of no numbers", self.f.key));
                };
                V::S(X::bin(op, T::I32, a, b))
            }
            E::BitNot(a) => match self.conv(a, &int)? {
                V::S(a) => V::S(X::bin(Bin::Xor, T::I32, a, X::I32(-1))),
                v => return Err(format!("`{}`: `~` of {v:?}", self.f.key)),
            },
            E::Cmp(c, a, b) => {
                let same = a.ty == b.ty;
                let (t, signed) = match &a.ty {
                    Ty::Num(N::I32) if same => (T::I32, true),
                    Ty::Bool | Ty::Num(N::Index | N::U32) if same => (T::I32, false),
                    Ty::Num(N::F32) if same => (T::F32, true),
                    _ => (T::F64, true),
                };
                let (a, b) = if t == T::F64 {
                    (self.num(a)?, self.num(b)?)
                } else {
                    (self.scalar(a)?, self.scalar(b)?)
                };
                let op = match (c, signed) {
                    (Cmp::Eq, _) => Bin::Eq,
                    (Cmp::Ne, _) => Bin::Ne,
                    (Cmp::Lt, true) => Bin::Lt,
                    (Cmp::Le, true) => Bin::Le,
                    (Cmp::Gt, true) => Bin::Gt,
                    (Cmp::Ge, true) => Bin::Ge,
                    (Cmp::Lt, false) => Bin::LtU,
                    (Cmp::Le, false) => Bin::LeU,
                    (Cmp::Gt, false) => Bin::GtU,
                    (Cmp::Ge, false) => Bin::GeU,
                };
                V::S(X::bin(op, t, a, b))
            }
            E::Logic(and, a, b) => {
                let t = self.local(T::I32);
                let a = self.scalar(a)?;
                self.out.push(St::Set(t, a));
                let rest = self.within(|s| {
                    let b = s.scalar(b)?;
                    s.out.push(St::Set(t, b));
                    Ok(())
                })?;
                let more = if *and {
                    X::Local(t)
                } else {
                    X::un(Un::Eqz, X::Local(t))
                };
                self.out.push(St::If(more, rest, vec![]));
                V::S(X::Local(t))
            }
            E::Pick(or, a, b) => {
                let t = self.local(T::F64);
                let a = self.num(a)?;
                self.out.push(St::Set(t, a));
                let rest = self.within(|s| {
                    let b = s.num(b)?;
                    s.out.push(St::Set(t, b));
                    Ok(())
                })?;
                let truthy = self.truthy(X::Local(t));
                let more = if *or { X::un(Un::Eqz, truthy) } else { truthy };
                self.out.push(St::If(more, rest, vec![]));
                V::S(X::Local(t))
            }
            E::Coalesce(a, b) => {
                let Ty::Opt(inner) = &a.ty.real() else {
                    return Err(format!("`{}`: `??` of a defined value", self.f.key));
                };
                let V::Opt(flag, v) = self.expr(a)? else {
                    return Err(format!("`{}`: `??` of a defined value", self.f.key));
                };
                self.choose(
                    flag,
                    &x.ty,
                    |s| s.convert(*v, inner, &x.ty),
                    |s| s.conv(b, &x.ty),
                )?
            }
            E::Cond(c, a, b) => {
                let c = self.scalar(c)?;
                self.choose(c, &x.ty, |s| s.conv(a, &x.ty), |s| s.conv(b, &x.ty))?
            }
            E::Field(r, k) => match r.ty.real() {
                Ty::Rec(s) => {
                    let (at, _) = self.record(r)?;
                    V::S(self.field(at, s, *k)?)
                }
                Ty::Obj(s) => {
                    let at = self.scalar(r)?;
                    V::S(self.field(at, s, *k)?)
                }
                _ => return Err(format!("`{}`: a field of no record", self.f.key)),
            },
            E::OptField(r, k) => {
                let (Ty::Opt(of), Ty::Opt(to)) = (r.ty.real(), x.ty.real()) else {
                    return Err(format!("`{}`: `?.` of a defined value", self.f.key));
                };
                let (Ty::Rec(shape) | Ty::Obj(shape), V::Opt(flag, v)) = (*of, self.expr(r)?)
                else {
                    return Err(format!("`{}`: `?.` of no record", self.f.key));
                };
                let (V::Rec(at) | V::S(at)) = *v else {
                    return Err(format!("`{}`: `?.` of no record", self.f.key));
                };
                let flag = self.tmp(T::I32, flag);
                // The field is read only of a record that is there.
                let field = self.fresh(&to);
                let read = self.within(|s| {
                    let v = V::S(s.field(at, shape, *k)?);
                    s.assign(&field, v);
                    Ok(())
                })?;
                self.out.push(St::If(flag.clone(), read, vec![]));
                V::Opt(flag, Box::new(field))
            }
            E::IsNone(a) => match self.expr(a)? {
                V::Opt(flag, _) => V::S(X::un(Un::Eqz, flag)),
                v => return Err(format!("`{}`: {v:?} is never undefined", self.f.key)),
            },
            E::Column {
                term,
                field,
                elem,
                row,
            } => {
                let (column, shape) = self.columns[term];
                let layout = self.layout(shape)?;
                let f = &layout.fields[*field];
                let row = self.scalar(row)?;
                let at = self.row(X::Local(column), row, layout.size);
                V::S(self.read(f.kind, at, f.offset + elem * f.kind.size())?)
            }
            E::Len => V::S(X::un(Un::F64FromU32, X::Local(self.len))),
            E::Dt | E::Step => {
                let (dt, step) = self
                    .clock
                    .ok_or_else(|| format!("`{}` reads a clock it has not", self.f.key))?;
                V::S(X::Local(if x.e == E::Dt { dt } else { step }))
            }
            E::EntityAt(row) => {
                let row = self.scalar(row)?;
                let at = self.row(X::Local(self.entities), row, 8);
                V::S(X::un(Un::F64FromU64, X::load(Mem::I64, at, 0)))
            }
            E::Math(name, xs) => V::S(self.math(name, xs)?),
            E::Fround(a) => V::S(narrow(self.num(a)?)),
            E::Call { f, args, .. } => {
                let k = *(self.m.callees.get(f)).ok_or_else(|| {
                    format!("`{}` calls a function that did not type", self.f.key)
                })?;
                let m = self.m;
                let callee = &m.functions[k];
                let end = match self.frame_end {
                    Some(l) => l,
                    None => {
                        let l = self.local(self.p);
                        *self.frame_end.insert(l)
                    }
                };
                let captures = self.captures_of(callee)?;
                let mut values = vec![cx(), X::Local(end), captures];
                let result = match &callee.result {
                    Ty::Rec(s) => {
                        let at = self.alloc(shape_size(self.m, *s));
                        let at = self.tmp(self.p, at);
                        values.push(at.clone());
                        V::Rec(at)
                    }
                    Ty::Void | Ty::Opt(_) => V::Void,
                    t => V::S(X::Local(self.local(scalar_type(t, self.p)))),
                };
                let params = callee.params.iter().filter_map(|p| match p {
                    Param::Value(_, t) => Some(t),
                    Param::Cx => None,
                });
                for (a, t) in args.iter().zip(params) {
                    match self.conv(a, t)? {
                        V::S(x) | V::Rec(x) => values.push(x),
                        v => return Err(format!("`{}` passes {v:?}", self.f.key)),
                    }
                }
                let dst = match &result {
                    V::S(X::Local(l)) => Some(*l),
                    _ => None,
                };
                self.out.push(St::Call {
                    dst,
                    f: Callee::Fn(k),
                    args: values,
                });
                self.check();
                self.callees.push(k);
                result
            }
            E::Script { id, args, site: s } => {
                let m = self.m;
                let params = (m.scripts.get(*id as usize))
                    .ok_or_else(|| format!("`{}` calls script {id}", self.f.key))?;
                let size = params.iter().map(|p| match p {
                    Param::Cx => 4,
                    Param::Value(_, Ty::Bool) => 1,
                    Param::Value(..) => 8,
                });
                let size: u32 = size.sum();
                let at = self.alloc(size);
                let at = self.tmp(self.p, at);
                let mut values = args.iter();
                let mut offset = 0;
                for p in params {
                    let (mem, v) = match p {
                        Param::Cx => (Mem::I32, X::I32(0)),
                        Param::Value(_, Ty::Bool) => {
                            let v = values.next().ok_or("an argument is missing")?;
                            (Mem::U8, self.scalar(v)?)
                        }
                        Param::Value(..) => {
                            let v = values.next().ok_or("an argument is missing")?;
                            (Mem::F64, self.num(v)?)
                        }
                    };
                    self.out.push(St::Store(mem, at.clone(), offset, v));
                    offset += mem.bytes();
                }
                let function = self.ids + (self.m.functions.len() as u32) + id;
                let args = vec![
                    cx(),
                    self.site(s),
                    X::I32(function as i32),
                    at,
                    X::I32(size as i32),
                ];
                self.rt("call_script", args, None)?;
                V::Void
            }
            E::Get {
                site: s,
                entity,
                handle,
                shape,
            } => {
                let size = shape_size(self.m, *shape);
                let e = self.num(entity)?;
                let at = self.alloc(size);
                let at = self.tmp(self.p, at);
                let args = vec![
                    cx(),
                    self.site(s),
                    e,
                    self.handle(handle)?,
                    at.clone(),
                    X::I32(size as i32),
                ];
                let found = self.rt("get", args, Some(T::I32))?.expect("a result");
                V::Opt(found, Box::new(V::Rec(at)))
            }
            E::Api {
                site: s,
                api,
                entry,
                input,
            } => {
                let Ty::Rec(out) = x.ty else {
                    return Err(format!("`{}`: an API call gives no record", self.f.key));
                };
                let out_size = shape_size(self.m, out);
                let (input, size) = self.record(input)?;
                let at = self.alloc(out_size);
                let at = self.tmp(self.p, at);
                let args = vec![
                    cx(),
                    self.site(s),
                    self.handle(api)?,
                    X::I32(*entry as i32),
                    input,
                    X::I32(size as i32),
                    at.clone(),
                    X::I32(out_size as i32),
                ];
                self.rt("api_call", args, None)?;
                V::Rec(at)
            }
            E::Spawn { site: s, parts } => {
                // The ids, the sizes, then the records back to back.
                let n = parts.len() as u32;
                let sizes: Vec<u32> = (parts.iter())
                    .map(|(_, r)| match r.ty {
                        Ty::Rec(s) => Ok(shape_size(self.m, s)),
                        _ => Err(format!("`{}` spawns no record", self.f.key)),
                    })
                    .collect::<R<_>>()?;
                let at = self.alloc(8 * n + sizes.iter().sum::<u32>());
                let at = self.tmp(self.p, at);
                let mut offset = 8 * n;
                for ((_, r), size) in parts.iter().zip(&sizes) {
                    let to = self.padd(at.clone(), offset);
                    let to = self.tmp(self.p, to);
                    match &r.e {
                        E::Record {
                            shape,
                            fields,
                            base,
                        } => self.build(&to, *shape, fields, *base)?,
                        _ => {
                            let (from, _) = self.record(r)?;
                            self.copy(&to, &from, *size);
                        }
                    }
                    offset += size;
                }
                for (k, ((handle, _), size)) in parts.iter().zip(&sizes).enumerate() {
                    let id = self.handle(handle)?;
                    let k = k as u32;
                    self.out.push(St::Store(Mem::I32, at.clone(), 4 * k, id));
                    let size = X::I32(*size as i32);
                    self.out
                        .push(St::Store(Mem::I32, at.clone(), 4 * (n + k), size));
                }
                let args = vec![
                    cx(),
                    self.site(s),
                    at.clone(),
                    X::I32(n as i32),
                    self.padd(at.clone(), 4 * n),
                    self.padd(at, 8 * n),
                ];
                V::S(self.rt("spawn", args, Some(T::F64))?.expect("a result"))
            }
            E::Conv(a) => self.conv(a, &x.ty)?,
            E::Record {
                shape,
                fields,
                base,
            } => {
                let at = self.alloc(shape_size(self.m, *shape));
                let at = self.tmp(self.p, at);
                self.build(&at, *shape, fields, *base)?;
                V::Rec(at)
            }
        })
    }

    // ---- the call's heap, events and cells ----

    /// `v`, a value of type `ty`, in a new slot of the frame (its value at 0, whether it is
    /// defined at 8): the slot's address.
    fn put(&mut self, v: V, ty: &Ty) -> X {
        let at = self.alloc(16);
        let at = self.tmp(self.p, at);
        self.put_at(&at, v, ty);
        at
    }

    fn put_at(&mut self, at: &X, v: V, ty: &Ty) {
        match (ty.real(), v) {
            (Ty::Opt(inner), V::Opt(flag, v)) => {
                self.out.push(St::Store(Mem::I32, at.clone(), 8, flag));
                self.put_at(at, *v, &inner);
            }
            (t, V::S(x)) => {
                let mem = self.value_mem(&t);
                self.out.push(St::Store(mem, at.clone(), 0, x));
            }
            _ => {}
        }
    }

    /// The value of type `ty` in the slot at `at`, in locals of its own; `defined` says
    /// whether an optional one is, else the slot does.
    fn take(&mut self, at: &X, ty: &Ty, defined: Option<X>) -> V {
        match ty.real() {
            Ty::Opt(inner) => {
                let flag = defined.unwrap_or_else(|| X::load(Mem::I32, at.clone(), 8));
                let flag = self.tmp(T::I32, flag);
                V::Opt(flag, Box::new(self.take(at, &inner, None)))
            }
            t => {
                let x = self.word(&t, at.clone(), 0);
                V::S(self.tmp(scalar_type(&t, self.p), x))
            }
        }
    }

    /// The handle of the events view held in local `name`.
    fn events(&self, name: &str) -> R<X> {
        match self.lookup(name)? {
            V::S(h) => Ok(h),
            v => Err(format!("`{}`: events {v:?}", self.f.key)),
        }
    }

    /// The site of taking the module's cells and how many it has.
    fn cells(&self) -> R<(X, X)> {
        let (site, _) = (self.f.cells.as_ref())
            .ok_or_else(|| format!("`{}` uses a cell it does not list", self.f.key))?;
        Ok((self.site(site), X::I32(self.m.cells as i32)))
    }

    /// The record of shape `s` at `at` as a new object of shape `o`: each field read as a
    /// script reads it, an array field as a new array.
    fn object_of(&mut self, at: X, s: usize, o: usize) -> R<X> {
        let m = self.m;
        let Shape::Object { fields, .. } = &m.shapes[o] else {
            return Err(format!("`{}`: an object's shape", self.f.key));
        };
        let words = X::I32(fields.len() as i32);
        let obj = self.pure("obj_new", vec![X::Local(CX), words], self.p)?;
        for (k, (_, t)) in fields.iter().enumerate() {
            let v = match &m.shapes[s] {
                Shape::Layout { layout, .. } => {
                    let f = &layout.fields[k];
                    match t.real() {
                        Ty::Arr(el) if f.count != 1 => self.field_array(&at, f, &el)?,
                        t => {
                            let x = V::S(self.read(f.kind, at.clone(), f.offset)?);
                            self.scalar_of(x, &read_ty(f.kind), &t)?
                        }
                    }
                }
                Shape::Value { fields: from, .. } => {
                    let x = V::S(self.field(at.clone(), s, k)?);
                    self.scalar_of(x, &from[k].1, t)?
                }
                Shape::Object { .. } => {
                    return Err(format!("`{}`: an object of an object", self.f.key));
                }
            };
            let mem = self.value_mem(t);
            self.out.push(St::Store(mem, obj.clone(), 8 * k as u32, v));
        }
        Ok(obj)
    }

    /// `v` of type `from` as one scalar of type `to`.
    fn scalar_of(&mut self, v: V, from: &Ty, to: &Ty) -> R<X> {
        match self.convert(v, from, to)? {
            V::S(x) => Ok(x),
            v => Err(format!("`{}`: {v:?} where a value is read", self.f.key)),
        }
    }

    /// The elements of array field `f` of the record at `at`, as a new array of `el`.
    fn field_array(&mut self, at: &X, f: &luna_tsc::decl::Field, el: &Ty) -> R<X> {
        let kind = X::I32(kind(el));
        let a = self.pure("arr_new", vec![X::Local(CX), kind.clone()], self.p)?;
        let slot = self.alloc(16);
        let slot = self.tmp(self.p, slot);
        for j in 0..f.count {
            let x = V::S(self.read(f.kind, at.clone(), f.offset + j * f.kind.size())?);
            let x = self.convert(x, &read_ty(f.kind), el)?;
            self.put_at(&slot, x, el);
            self.rt("arr_put", vec![a.clone(), kind.clone(), slot.clone()], None)?;
        }
        Ok(a)
    }

    /// Element `key` of array field `k` of record `rec` by value, or with no key its length,
    /// read from the record: the array a script reads there is new, so no other read sees it.
    fn field_element(&mut self, x: &Expr, rec: &Expr, k: usize, key: Option<&Expr>) -> R<V> {
        let Ty::Rec(s) = rec.ty.real() else {
            return Err(format!("`{}`: an array field of no record", self.f.key));
        };
        let f = &self.layout(s)?.fields[k];
        let Some(key) = key else {
            return Ok(V::S(X::f64(f64::from(f.count))));
        };
        // The record is read before the key, as the array is made before the key is read.
        let (at, _) = self.record(rec)?;
        let key = self.num(key)?;
        let count = X::I32(f.count as i32);
        let i = self.pure("field_index", vec![key, count], T::I32)?;
        let found = X::bin(Bin::Ge, T::I32, i.clone(), X::I32(0));
        let found = self.tmp(T::I32, found);
        let el = defined(&x.ty);
        let v = self.fresh(&el);
        let read = self.within(|s| {
            let at = s.row(at, i, f.kind.size());
            let e = V::S(s.read(f.kind, at, f.offset)?);
            let e = s.convert(e, &read_ty(f.kind), &el)?;
            s.assign(&v, e);
            Ok(())
        })?;
        self.out.push(St::If(found.clone(), read, vec![]));
        Ok(V::Opt(found, Box::new(v)))
    }

    /// Operation `op` of array or map `recv` with `args`, which gives a value of `x`'s type.
    fn method(&mut self, x: &Expr, op: Method, recv: &Expr, args: &[Expr], site: u32) -> R<V> {
        if let (E::FieldArray(rec, k), Method::Index | Method::Len) = (&recv.e, op) {
            return self.field_element(x, rec, *k, args.first());
        }
        let cx = || X::Local(CX);
        let (el, key, k) = match recv.ty.real() {
            Ty::Arr(t) => (*t.clone(), Ty::Void, kind(&t)),
            Ty::Map(k, v) => (*v.clone(), *k.clone(), map_kind(&k, &v)),
            t => return Err(format!("`{}`: a method of {t:?}", self.f.key)),
        };
        let r = self.scalar(recv)?;
        let r = self.tmp(self.p, r);
        let k = X::I32(k);
        let site = X::I32(site as i32);
        // A number argument, or the default when it is not given.
        let arg = |s: &mut Self, n: usize| -> R<Option<X>> {
            let Some(a) = args.get(n) else {
                return Ok(None);
            };
            let x = s.num(a)?;
            Ok(Some(s.tmp(T::F64, x)))
        };
        // A value of the element (or key) type in a slot.
        let value = |s: &mut Self, n: usize, t: &Ty| -> R<X> {
            let v = s.conv(&args[n], t)?;
            Ok(s.put(v, t))
        };
        // What a call writing a slot gives: whether it is defined, and its value.
        let given = |s: &mut Self, name: &str, mut a: Vec<X>| -> R<V> {
            let out = s.alloc(16);
            let out = s.tmp(s.p, out);
            a.push(out.clone());
            let d = s.pure(name, a, T::I32)?;
            let v = s.take(&out, &defined(&x.ty), None);
            Ok(V::Opt(d, Box::new(v)))
        };
        Ok(match op {
            Method::Len => V::S(self.pure("arr_len", vec![r, k], T::F64)?),
            Method::MapSize => V::S(self.pure("map_size", vec![r, k], T::F64)?),
            Method::Index => {
                let key = arg(self, 0)?.unwrap_or(X::f64(0.0));
                given(self, "arr_get", vec![r, k, key])?
            }
            Method::Pop => given(self, "arr_pop", vec![r, k])?,
            Method::Push => {
                let v = value(self, 0, &el)?;
                V::S(self.pure("arr_push", vec![cx(), site, r, k, v], T::F64)?)
            }
            Method::Slice => {
                let start = arg(self, 0)?.unwrap_or(X::f64(0.0));
                let end = arg(self, 1)?;
                let has = X::I32(i32::from(end.is_some()));
                let end = end.unwrap_or(X::f64(0.0));
                let a = vec![cx(), r, k, start, end, has];
                V::S(self.pure("arr_slice", a, self.p)?)
            }
            Method::Splice => {
                let start = arg(self, 0)?.unwrap_or(X::f64(0.0));
                let count = arg(self, 1)?;
                let has = X::I32(i32::from(count.is_some()));
                let count = count.unwrap_or(X::f64(0.0));
                let n = args.len().saturating_sub(2) as u32;
                let items = self.alloc(16 * n);
                let items = self.tmp(self.p, items);
                for (j, a) in args.iter().skip(2).enumerate() {
                    let v = self.conv(a, &el)?;
                    let at = self.padd(items.clone(), 16 * j as u32);
                    let at = self.tmp(self.p, at);
                    self.put_at(&at, v, &el);
                }
                let a = vec![cx(), site, r, k, start, count, has, items, X::I32(n as i32)];
                V::S(self.pure("arr_splice", a, self.p)?)
            }
            Method::IndexOf | Method::Includes => {
                let v = value(self, 0, &el)?;
                let from = arg(self, 1)?.unwrap_or(X::f64(0.0));
                match op {
                    Method::IndexOf => {
                        V::S(self.pure("arr_index_of", vec![r, k, v, from], T::F64)?)
                    }
                    _ => V::S(self.pure("arr_includes", vec![r, k, v, from], T::I32)?),
                }
            }
            Method::Fill => {
                let v = value(self, 0, &el)?;
                let start = arg(self, 1)?.unwrap_or(X::f64(0.0));
                let end = arg(self, 2)?;
                let has = X::I32(i32::from(end.is_some()));
                let end = end.unwrap_or(X::f64(0.0));
                self.rt("arr_fill", vec![r.clone(), k, v, start, end, has], None)?;
                V::S(r)
            }
            Method::MapGet => {
                let key = value(self, 0, &key)?;
                given(self, "map_get", vec![r, k, key])?
            }
            Method::MapHas => {
                let key = value(self, 0, &key)?;
                V::S(self.pure("map_has", vec![r, k, key], T::I32)?)
            }
            Method::MapDelete => {
                let key = value(self, 0, &key)?;
                V::S(self.pure("map_delete", vec![r, k, key], T::I32)?)
            }
            Method::MapSet => {
                let key = value(self, 0, &key)?;
                let v = value(self, 1, &el)?;
                self.rt("map_set", vec![cx(), site, r.clone(), k, key, v], None)?;
                V::S(r)
            }
        })
    }

    /// The capture record a call of `callee` passes: this function's own when it captures
    /// the same, else one built from this function's captures of the same names.
    fn captures_of(&mut self, callee: &Function) -> R<X> {
        if callee.captures.is_empty() {
            return Ok(self.pconst(0));
        }
        if callee.captures == self.f.captures {
            return Ok(X::Local(CAP));
        }
        let (size, to) = capture_layout(&callee.captures);
        let (_, from) = capture_layout(&self.f.captures);
        let at = self.alloc(size);
        let at = self.tmp(self.p, at);
        for (k, (name, c)) in callee.captures.iter().enumerate() {
            let mine = self.f.captures.iter().position(|(n, _)| n == name);
            let mine = mine.ok_or_else(|| format!("`{}` does not capture `{name}`", self.f.key))?;
            let mem = match c {
                Capture::Num | Capture::Entity => Mem::I64,
                Capture::Bool => Mem::U8,
                Capture::Handle => Mem::I32,
            };
            let v = X::load(mem, X::Local(CAP), from[mine]);
            self.out.push(St::Store(mem, at.clone(), to[k], v));
        }
        Ok(at)
    }

    fn math(&mut self, name: &str, xs: &[Expr]) -> R<X> {
        let (int, uint) = (Ty::Num(N::I32), Ty::Num(N::U32));
        let one = |op: Un, a: X| Ok(X::un(op, a));
        match name {
            "imul" => {
                let (V::S(a), V::S(b)) = (self.conv(&xs[0], &int)?, self.conv(&xs[1], &int)?)
                else {
                    return Err(format!("`{}`: `Math.imul` of no numbers", self.f.key));
                };
                return Ok(X::bin(Bin::Mul, T::I32, a, b));
            }
            "clz32" => {
                let V::S(a) = self.conv(&xs[0], &uint)? else {
                    return Err(format!("`{}`: `Math.clz32` of no number", self.f.key));
                };
                return Ok(X::un(Un::F64FromI32, X::un(Un::Clz, a)));
            }
            _ => {}
        }
        let mut a = Vec::new();
        for x in xs {
            let v = self.num(x)?;
            // Each operand is evaluated before the next one's calls.
            a.push(self.tmp(T::F64, v));
        }
        let arg = |k: usize| {
            (a.get(k).cloned())
                .ok_or_else(|| format!("`{}`: `Math.{name}` lacks an argument", self.f.key))
        };
        match name {
            "abs" => one(Un::Abs, arg(0)?),
            "sqrt" => one(Un::Sqrt, arg(0)?),
            "floor" => one(Un::Floor, arg(0)?),
            "ceil" => one(Un::Ceil, arg(0)?),
            "trunc" => one(Un::Trunc, arg(0)?),
            "round" => self.pure("js_round", vec![arg(0)?], T::F64),
            "isInteger" => self.pure("is_integer", vec![arg(0)?], T::I32),
            "min" | "max" => {
                let Some(first) = a.first().cloned() else {
                    let empty = if name == "min" {
                        f64::INFINITY
                    } else {
                        f64::NEG_INFINITY
                    };
                    return Ok(X::f64(empty));
                };
                a[1..].iter().try_fold(first, |acc, b| {
                    self.pure(name, vec![acc, b.clone()], T::F64)
                })
            }
            "pow" | "hypot" | "atan2" => self.pure(name, vec![arg(0)?, arg(1)?], T::F64),
            name => self.pure(name, vec![arg(0)?], T::F64),
        }
    }
}

fn zero_of(t: T) -> X {
    match t {
        T::I32 => X::I32(0),
        T::I64 => X::I64(0),
        T::F32 => X::F32(0),
        T::F64 => X::F64(0),
    }
}

/// An `f32` as an `f64`.
fn widen(x: X) -> X {
    match x {
        X::F32(bits) => X::f64(f64::from(f32::from_bits(bits))),
        x => X::un(Un::F64FromF32, x),
    }
}

/// An `f64` rounded to an `f32`.
fn narrow(x: X) -> X {
    match x {
        X::F64(bits) => X::F32((f64::from_bits(bits) as f32).to_bits()),
        x => X::un(Un::F32FromF64, x),
    }
}

/// The entry of a function that is no system: it reads the encoded arguments, calls the
/// function and writes the encoded result.
struct Wrapper {
    func: Func,
    args: u32,
    out: u32,
    /// Whether the result holds an array, so it has no fixed size.
    dynamic: bool,
    frame: u32,
}

/// The entry of typed function `k`; none for a helper that takes or returns a record, an
/// object, an array or a map, which crosses no boundary.
fn wrapper(m: &Typed, k: usize, p: T) -> R<Option<Wrapper>> {
    let f = &m.functions[k];
    let record = |t: &Ty| !matches!(t.real(), Ty::Num(_) | Ty::Bool | Ty::Void);
    let takes = (f.params.iter()).any(|p| matches!(p, Param::Value(_, t) if record(t)));
    if f.kind == Kind::Helper && (takes || record(&f.result)) {
        return Ok(None);
    }
    // A wrapper names no site, text, interpreted function or `try`.
    let mut texts = Vec::new();
    let mut fx = Fx::new(m, f, p, 0, &mut texts);
    let (args, out) = (fx.local(p), fx.local(p));
    let params = fx.locals.len();
    let (args, out) = (X::Local(args), X::Local(out));
    // The function's frame starts past the record it returns.
    let result = match f.result.real() {
        Ty::Rec(s) => Some((fx.alloc(shape_size(m, s)), s)),
        _ => None,
    };
    let mut values = vec![X::Local(CX), fx.padd(X::Local(FP), fx.frame), X::Local(CAP)];
    values.extend(result.iter().map(|(at, _)| at.clone()));
    let mut at = 0;
    for param in &f.params {
        match param {
            // The context's slot.
            Param::Cx => at += 4,
            Param::Value(_, t) => match t.real() {
                Ty::Bool => {
                    let byte = X::load(Mem::U8, args.clone(), at);
                    values.push(X::bin(Bin::Ne, T::I32, byte, X::I32(0)));
                    at += 1;
                }
                Ty::Rec(s) => {
                    values.push(fx.padd(args.clone(), at));
                    at += shape_size(m, s);
                }
                _ => {
                    values.push(X::load(Mem::F64, args.clone(), at));
                    at += 8;
                }
            },
        }
    }
    let scalar = match f.result.real() {
        Ty::Void | Ty::Rec(_) | Ty::Opt(_) => None,
        t => Some(fx.local(scalar_type(&t, p))),
    };
    fx.out.push(St::Call {
        dst: scalar,
        f: Callee::Fn(k),
        args: values,
    });
    fx.out.push(St::Check);
    let dynamic = has_array(m, &f.result);
    let mut sink = (!dynamic).then(|| (out.clone(), 0));
    match (f.result.real(), scalar, &result) {
        (Ty::Rec(s), _, Some((from, _))) => fx.encode_record(from.clone(), s, &mut sink)?,
        (Ty::Obj(s), Some(l), _) => fx.encode_record(X::Local(l), s, &mut sink)?,
        (t, Some(l), _) => fx.encode(X::Local(l), &t, &mut sink)?,
        _ => {}
    }
    fx.out.push(St::Return(None));
    Ok(Some(Wrapper {
        func: Func {
            params,
            locals: fx.locals,
            result: None,
            body: fx.out,
        },
        args: at,
        out: sink.map_or(0, |(_, w)| w),
        dynamic,
        frame: fx.frame,
    }))
}

/// Where a wrapper writes its function's encoded result: at an address plus the bytes written
/// so far, or through the runtime's writer for a result without a fixed size.
type Sink = Option<(X, u32)>;

impl Fx<'_> {
    /// Writes `v`, a value of type `ty`, to the result: a boolean, a number, or an array as
    /// its length and its elements.
    fn encode(&mut self, v: X, ty: &Ty, sink: &mut Sink) -> R<()> {
        let cx = X::Local(CX);
        let (mem, name, v) = match ty.real() {
            Ty::Bool => (Mem::U8, "out_bool", v),
            Ty::Num(n) => (Mem::F64, "out_num", self.number(v, n, N::Num)?),
            Ty::Arr(el) => {
                let kind = X::I32(kind(&el));
                let a = self.tmp(self.p, v);
                let n = self.pure("arr_count", vec![a.clone(), kind.clone()], T::I32)?;
                self.rt("out_len", vec![cx, n], None)?;
                let at = self.local(T::I32);
                let slot = self.alloc(16);
                let slot = self.tmp(self.p, slot);
                let (leave, top) = (self.label(), self.label());
                let turn = self.within(|s| {
                    let args = vec![a, kind, X::Local(at), slot.clone()];
                    let r = s.pure("arr_at", args, T::I32)?;
                    s.out
                        .push(St::If(X::un(Un::Eqz, r), vec![St::Br(leave)], vec![]));
                    let step = X::bin(Bin::Add, T::I32, X::Local(at), X::I32(1));
                    s.out.push(St::Set(at, step));
                    let V::S(x) = s.take(&slot, &el, None) else {
                        return Err(format!("`{}` returns an array of {el:?}", s.f.key));
                    };
                    s.encode(x, &el, sink)?;
                    s.out.push(St::Br(top));
                    Ok(())
                })?;
                self.out.push(St::Set(at, X::I32(0)));
                self.out.push(St::Block(leave, vec![St::Loop(top, turn)]));
                return Ok(());
            }
            t => return Err(format!("`{}` returns {t:?}", self.f.key)),
        };
        match sink {
            Some((out, written)) => {
                self.out.push(St::Store(mem, out.clone(), *written, v));
                *written += mem.bytes();
            }
            None => {
                self.rt(name, vec![cx, v], None)?;
            }
        }
        Ok(())
    }

    /// Writes the record or object of shape `s` at `at` to the result: an entry's output as
    /// its layout's bytes, anything else field by field as a script reads it.
    fn encode_record(&mut self, at: X, s: usize, sink: &mut Sink) -> R<()> {
        let m = self.m;
        match &m.shapes[s] {
            Shape::Layout { layout, .. } if self.f.kind == Kind::ApiEntry => {
                let Some((out, written)) = sink else {
                    return Err(format!("`{}`: an output of no size", self.f.key));
                };
                self.copy(out, &at, layout.size);
                *written = layout.size;
            }
            Shape::Layout { layout, .. } => {
                for field in &layout.fields {
                    let v = self.read(field.kind, at.clone(), field.offset)?;
                    let (v, t) = match field.kind {
                        FieldKind::Bool => (v, Ty::Bool),
                        FieldKind::F32 => (widen(v), Ty::NUM),
                        _ => (v, Ty::NUM),
                    };
                    self.encode(v, &t, sink)?;
                }
            }
            Shape::Value { fields, .. } | Shape::Object { fields, .. } => {
                for (j, (_, t)) in fields.iter().enumerate() {
                    let v = self.field(at.clone(), s, j)?;
                    self.encode(v, t, sink)?;
                }
            }
        }
        Ok(())
    }
}
