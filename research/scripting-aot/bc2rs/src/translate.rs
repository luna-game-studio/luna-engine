//! One `run(chunk)` closure's bytecode to a Rust function.
//!
//! The translator runs with the script module loaded, so it knows what each captured variable
//! holds when it translates: a luna component or channel handle (its layout), a number in a
//! `const` (folded), a number in a `let` (read and written in place through the closure's
//! `JSVarRef`), or a `Float64Array` in a `const` (its elements, in place). The generated
//! function checks at entry what can change (a `let`'s type, the global `Math`) and returns
//! [`Exit::Fallback`] when a check fails, so the call runs interpreted instead.
//!
//! Each value on QuickJS's operand stack has a static type at each pc (QuickJS guarantees the
//! depth is a function of the pc), found by a forward data-flow pass over the basic blocks;
//! locals have one type over the whole function (the join of what is stored in them). Numbers
//! are typed as in prototype B: `Nat` and `Int` are integers below 2^53 held in an `i64` that
//! never hold -0, `Num` is an `f64`; so results are bit for bit QuickJS's. Runtime objects of
//! the luna API (the chunk, views and their accessors, rows from `chunk.get`, events) are
//! compile-time types whose operations become loads, stores and host calls. Anything else
//! (other opcodes, objects, strings, calls of JavaScript functions, try/catch, generators)
//! rejects the function: it stays interpreted.
//!
//! The basic blocks are put back into nested labeled blocks and loops ([`Cfg`]): a `loop` over
//! a `match` on the block number ran `flock` about twice as slow, as LLVM did not thread it.

use std::collections::{BTreeMap, HashMap};
use std::fmt::Write;

use crate::decode::Insn;

type R<T> = Result<T, String>;

#[derive(Clone, Debug)]
pub struct Layout {
    pub name: String,
    pub size: usize,
    /// (name, offset, kind)
    pub fields: Vec<(String, usize, String)>,
}

/// What a captured variable held when the module was translated.
#[derive(Clone, Debug)]
pub enum Cv {
    /// A component or channel handle: its layout.
    Handle(usize),
    /// A number in a `const`.
    Const(f64),
    /// A number in a `let`.
    MutNum,
    /// A `Float64Array` in a `const`, of this length.
    F64Arr(usize),
    Other(String),
}

pub struct Input<'a> {
    pub name: &'a str,
    pub insns: &'a [Insn],
    pub atoms: &'a HashMap<u32, String>,
    pub cvs: &'a [Cv],
    /// The constant pool's numbers (`None` for anything else).
    pub cpool: &'a [Option<f64>],
    pub layouts: &'a [Layout],
    /// The system's query terms: (layout, writes).
    pub terms: &'a [(usize, bool)],
    pub var_count: usize,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Src {
    Slot(usize),
    Local(usize),
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum T {
    Nat,
    Int,
    Num,
    Bool,
    Undef,
    Chunk,
    ChunkMethod(&'static str),
    /// A handle: layout, captured variable.
    Handle(usize, usize),
    View(usize),
    /// A view accessor: term, field, setter.
    Acc(usize, usize, bool),
    Row(usize),
    Ev(usize, Src),
    EvAcc(usize, usize, Src),
    Math,
    MathFn(&'static str),
    /// A `Float64Array` captured variable.
    Arr(usize),
    /// An object literal under construction, by the pc that made it.
    Obj(usize),
}

fn join(a: T, b: T) -> Option<T> {
    use T::*;
    Some(match (a, b) {
        _ if a == b => a,
        (Nat, Int) | (Int, Nat) => Int,
        (Nat | Int | Num, Nat | Int | Num) => Num,
        (Ev(l, _), Ev(m, _)) if l == m => a,
        _ => return None,
    })
}

/// The Rust variable kind a type needs, if any.
fn kind(t: T) -> Option<char> {
    Some(match t {
        T::Nat | T::Int => 'i',
        T::Num => 'f',
        T::Bool => 'b',
        T::Row(_) => 'r',
        T::Ev(_, Src::Slot(_)) => 'e',
        _ => return None,
    })
}

fn rust_ty(k: char) -> &'static str {
    match k {
        'i' => "i64",
        'f' => "f64",
        'b' => "bool",
        'r' => "Option<*const u8>",
        _ => "bench::Events",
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

/// A number literal and its type.
fn num(v: f64) -> (String, T) {
    if v.fract() == 0.0 && v.abs() < 9007199254740992.0 && !(v == 0.0 && v.is_sign_negative()) {
        (
            format!("{}i64", v as i64),
            if v >= 0.0 { T::Nat } else { T::Int },
        )
    } else {
        (f64_lit(v), T::Num)
    }
}

#[derive(Clone, Debug)]
struct St {
    stack: Vec<T>,
    /// Locals known to be initialized.
    init: u128,
    /// Object literals: their fields' names and value types (values in `o{pc}_{name}`).
    objs: BTreeMap<usize, Vec<(String, T)>>,
}

fn join_st(a: &St, b: &St) -> Option<St> {
    if a.stack.len() != b.stack.len() || !a.objs.is_empty() || !b.objs.is_empty() {
        return None;
    }
    let stack = a
        .stack
        .iter()
        .zip(&b.stack)
        .map(|(&x, &y)| join(x, y))
        .collect::<Option<Vec<_>>>()?;
    Some(St {
        stack,
        init: a.init & b.init,
        objs: BTreeMap::new(),
    })
}

struct Tr<'a> {
    i: &'a Input<'a>,
    /// Locals' types over the function.
    locals: Vec<Option<T>>,
    locals_changed: bool,
    /// Basic blocks: leader pcs in order.
    leaders: Vec<usize>,
    entry: HashMap<usize, St>,
    /// Slot variables used: (depth, kind).
    slots: std::collections::BTreeSet<(usize, char)>,
    /// Object field temporaries used: (name, kind).
    temps: std::collections::BTreeSet<(String, char)>,
    uses_math: bool,
    mut_nums: std::collections::BTreeSet<usize>,
    arrs: std::collections::BTreeSet<usize>,
    handles: std::collections::BTreeSet<usize>,
}

/// What a block ends with.
enum End {
    Fall(usize),
    Jump(usize),
    Branch {
        cond: String,
        taken: usize,
        not: usize,
    },
    Return(String),
}

impl<'a> Tr<'a> {
    fn atom(&self, a: u32) -> &str {
        self.i.atoms.get(&a).map_or("?", |s| s.as_str())
    }

    fn widen_local(&mut self, k: usize, t: T) -> R<T> {
        let new = match self.locals[k] {
            None => t,
            Some(old) => {
                join(old, t).ok_or_else(|| format!("local {k} holds a {old:?} and a {t:?}"))?
            }
        };
        if self.locals[k] != Some(new) {
            self.locals[k] = Some(new);
            self.locals_changed = true;
        }
        Ok(new)
    }

    /// Slot `d`'s variable for type `t`.
    fn sv(&mut self, d: usize, t: T) -> String {
        match kind(t) {
            Some(k) => {
                self.slots.insert((d, k));
                format!("s{d}{k}")
            }
            None => String::new(),
        }
    }

    /// The code reading a value of type `t` at slot `d` (or where an `Ev` lives).
    fn rd(&mut self, d: usize, t: T) -> String {
        match t {
            T::Ev(_, Src::Local(k)) => format!("l{k}"),
            T::Ev(_, Src::Slot(s)) => format!("s{s}e"),
            T::EvAcc(_, _, Src::Local(k)) => format!("l{k}"),
            T::EvAcc(_, _, Src::Slot(s)) => format!("s{s}e"),
            _ => self.sv(d, t),
        }
    }

    fn coerce(code: String, from: T, to: T) -> R<String> {
        Ok(match (from, to) {
            _ if from == to => code,
            (T::Nat, T::Int) => code,
            (T::Nat | T::Int, T::Num) => format!("({code} as f64)"),
            (T::Ev(..), T::Ev(..)) => code,
            _ => return Err(format!("cannot use a {from:?} as a {to:?}")),
        })
    }

    fn as_num(&mut self, d: usize, t: T) -> R<String> {
        let c = self.rd(d, t);
        Self::coerce(c, t, T::Num)
    }

    /// An index operand as an `i64` element/row index, or `None` when it is a `Num`.
    fn int(&mut self, d: usize, t: T) -> R<Option<String>> {
        Ok(match t {
            T::Nat | T::Int => Some(self.rd(d, t)),
            T::Num => None,
            _ => return Err(format!("an index of type {t:?}")),
        })
    }

    fn truthy(&mut self, d: usize, t: T) -> R<String> {
        let c = self.rd(d, t);
        Ok(match t {
            T::Bool => c,
            T::Nat | T::Int => format!("({c} != 0)"),
            T::Num => format!("aot::truthy({c})"),
            T::Row(_) => format!("{c}.is_some()"),
            T::Undef => "false".into(),
            _ => return Err(format!("{t:?} as a condition")),
        })
    }

    fn field(&self, layout: usize, name: &str) -> R<usize> {
        let l = &self.i.layouts[layout];
        l.fields
            .iter()
            .position(|f| f.0 == name)
            .ok_or_else(|| format!("{} has no field `{name}`", l.name))
    }

    /// Simulates one instruction on `st`, writing its code to `out`. Returns how the block
    /// ends if the instruction ends it.
    fn step(&mut self, n: &Insn, st: &mut St, out: &mut String) -> R<Option<End>> {
        macro_rules! push {
            ($t:expr, $code:expr) => {{
                let t = $t;
                let d = st.stack.len();
                let v = self.sv(d, t);
                let code: String = $code;
                if !v.is_empty() {
                    writeln!(out, "{v} = {code};").unwrap();
                }
                st.stack.push(t);
            }};
        }
        let top = st.stack.len();
        let pop = |st: &mut St, k: usize| -> R<Vec<T>> {
            if st.stack.len() < k {
                return Err("stack underflow".into());
            }
            Ok(st.stack.split_off(st.stack.len() - k))
        };
        match n.op {
            "nop" => {}
            "set_loc_uninitialized" => st.init &= !(1u128 << n.a),
            "get_loc" | "get_loc_check" => {
                let k = n.a as usize;
                if st.init & (1 << k) == 0 {
                    return Err(format!("local {k} may be read before it is set"));
                }
                let t = self.locals[k].ok_or("a local read before any store")?;
                let t = match t {
                    T::Ev(l, _) => T::Ev(l, Src::Local(k)),
                    t => t,
                };
                push!(t, format!("l{k}"));
            }
            "get_loc0_loc1" => {
                for k in 0..2 {
                    let t = self.locals[k].ok_or("a local read before any store")?;
                    push!(t, format!("l{k}"));
                }
            }
            "put_loc" | "put_loc_check" | "put_loc_check_init" | "set_loc" => {
                let k = n.a as usize;
                if k >= 128 {
                    return Err("more than 128 locals".into());
                }
                let t = *st.stack.last().ok_or("stack underflow")?;
                let lt = self.widen_local(k, t)?;
                match t {
                    T::Ev(_, Src::Slot(s)) => {
                        writeln!(out, "l{k} = std::mem::take(&mut s{s}e);").unwrap()
                    }
                    T::Ev(_, Src::Local(j)) if j != k => {
                        return Err("events copied between locals".into());
                    }
                    _ if kind(lt).is_some() => {
                        let c = self.rd(top - 1, t);
                        writeln!(out, "l{k} = {};", Self::coerce(c, t, lt)?).unwrap();
                    }
                    _ if lt != t => return Err(format!("local {k} holds a {lt:?} and a {t:?}")),
                    _ => {}
                }
                st.init |= 1 << k;
                if n.op != "set_loc" {
                    st.stack.pop();
                }
            }
            "get_arg" => {
                if n.a != 0 {
                    return Err("only the chunk argument".into());
                }
                st.stack.push(T::Chunk);
            }
            "get_var_ref" | "get_var_ref_check" => {
                let k = n.a as usize;
                match &self.i.cvs[k] {
                    Cv::Handle(l) => {
                        self.handles.insert(k);
                        st.stack.push(T::Handle(*l, k));
                    }
                    Cv::Const(v) => {
                        let (c, t) = num(*v);
                        push!(t, c);
                    }
                    Cv::MutNum => {
                        self.mut_nums.insert(k);
                        push!(T::Num, format!("cx.num({k})"));
                    }
                    Cv::F64Arr(_) => {
                        self.arrs.insert(k);
                        st.stack.push(T::Arr(k));
                    }
                    Cv::Other(what) => return Err(format!("captured variable {k} holds {what}")),
                }
            }
            "put_var_ref" | "put_var_ref_check" | "set_var_ref" => {
                let k = n.a as usize;
                if !matches!(self.i.cvs[k], Cv::MutNum) {
                    return Err(format!("a write to captured variable {k}"));
                }
                self.mut_nums.insert(k);
                let t = *st.stack.last().ok_or("stack underflow")?;
                let v = self.as_num(top - 1, t)?;
                writeln!(out, "cx.set_num({k}, {v});").unwrap();
                if n.op != "set_var_ref" {
                    st.stack.pop();
                }
            }
            "get_var" => match self.atom(n.atom) {
                "undefined" => st.stack.push(T::Undef),
                "Infinity" => push!(T::Num, "f64::INFINITY".into()),
                "NaN" => push!(T::Num, "f64::NAN".into()),
                "Math" => {
                    self.uses_math = true;
                    st.stack.push(T::Math);
                }
                g => return Err(format!("the global `{g}`")),
            },
            "push_i32" => {
                let (c, t) = num(n.a as f64);
                push!(t, c);
            }
            "push_const" => match self.i.cpool.get(n.a as usize).copied().flatten() {
                Some(v) => {
                    let (c, t) = num(v);
                    push!(t, c);
                }
                None => return Err("a constant that is not a number".into()),
            },
            "undefined" => st.stack.push(T::Undef),
            "push_true" | "push_false" => push!(T::Bool, (n.op == "push_true").to_string()),
            "drop" => {
                pop(st, 1)?;
            }
            "dup" => {
                let t = *st.stack.last().ok_or("stack underflow")?;
                if let T::Ev(_, Src::Slot(_)) = t {
                    return Err("events duplicated".into());
                }
                let c = self.rd(top - 1, t);
                push!(t, c);
            }
            "swap" => {
                let v = pop(st, 2)?;
                let (a, b) = (v[0], v[1]);
                let (d0, d1) = (top - 2, top - 1);
                let (ra, rb) = (self.rd(d0, a), self.rd(d1, b));
                let (wb, wa) = (self.sv(d0, b), self.sv(d1, a));
                if matches!(a, T::Ev(_, Src::Slot(_))) || matches!(b, T::Ev(_, Src::Slot(_))) {
                    return Err("events swapped".into());
                }
                let mut code = String::new();
                if !ra.is_empty() {
                    write!(code, "let ta = {ra}; ").unwrap();
                }
                if !rb.is_empty() {
                    write!(code, "{wb} = {rb}; ").unwrap();
                }
                if !ra.is_empty() {
                    write!(code, "{wa} = ta;").unwrap();
                }
                if !code.is_empty() {
                    writeln!(out, "{{ {code} }}").unwrap();
                }
                st.stack.push(b);
                st.stack.push(a);
            }
            "to_propkey" => {
                let t = *st.stack.last().ok_or("stack underflow")?;
                if !matches!(t, T::Nat | T::Int | T::Num) {
                    return Err(format!("a property key of type {t:?}"));
                }
            }
            "is_undefined_or_null" => {
                let t = pop(st, 1)?[0];
                let c = match t {
                    T::Undef => "true".into(),
                    T::Row(_) => format!("{}.is_none()", self.rd(top - 1, t)),
                    T::Nat
                    | T::Int
                    | T::Num
                    | T::Bool
                    | T::Arr(_)
                    | T::Handle(..)
                    | T::Chunk
                    | T::View(_)
                    | T::Math => "false".into(),
                    _ => return Err(format!("is_undefined_or_null of {t:?}")),
                };
                push!(T::Bool, c);
            }
            "get_field" => {
                let t = pop(st, 1)?[0];
                let name = self.atom(n.atom).to_string();
                match t {
                    T::Chunk => match name.as_str() {
                        "len" => push!(T::Nat, "(c.len as i64)".into()),
                        "dt" => push!(T::Num, "c.dt".into()),
                        "step" => push!(T::Nat, "(c.step as i64)".into()),
                        _ => return Err(format!("chunk.{name}")),
                    },
                    T::Row(l) => {
                        let f = self.field(l, &name)?;
                        let (_, off, k) = &self.i.layouts[l].fields[f];
                        if k != "f32" {
                            return Err(format!("a {k} field of chunk.get's result"));
                        }
                        let r = self.rd(top - 1, t);
                        let why = format!("cannot read property '{name}' of undefined");
                        push!(
                            T::Num,
                            format!(
                                "match {r} {{ Some(p) => aot::row_f32(p, {off}), None => return Err(Exit::type_error({why:?})) }}"
                            )
                        );
                    }
                    T::Ev(l, src) => {
                        let e = match src {
                            Src::Local(k) => format!("l{k}"),
                            Src::Slot(s) => format!("s{s}e"),
                        };
                        match name.as_str() {
                            "len" => push!(
                                T::Nat,
                                format!("({e}.records.len() / {}) as i64", self.i.layouts[l].size)
                            ),
                            "next" => push!(T::Num, format!("{e}.next")),
                            _ => return Err(format!("events.{name}")),
                        }
                    }
                    _ => return Err(format!("property `{name}` of {t:?}")),
                }
            }
            "get_field2" => {
                let t = *st.stack.last().ok_or("stack underflow")?;
                let name = self.atom(n.atom).to_string();
                let m = match t {
                    T::Chunk => match name.as_str() {
                        "read" => T::ChunkMethod("read"),
                        "write" => T::ChunkMethod("write"),
                        "get" => T::ChunkMethod("get"),
                        "entity" => T::ChunkMethod("entity"),
                        "send" => T::ChunkMethod("send"),
                        "events" => T::ChunkMethod("events"),
                        _ => return Err(format!("chunk.{name}")),
                    },
                    T::View(term) => {
                        let layout = self.i.terms[term].0;
                        let (fname, set) = match name.strip_prefix("set") {
                            Some(r) if r.starts_with(|c: char| c.is_ascii_uppercase()) => {
                                (r[..1].to_ascii_lowercase() + &r[1..], true)
                            }
                            _ => (name.clone(), false),
                        };
                        T::Acc(term, self.field(layout, &fname)?, set)
                    }
                    T::Ev(l, src) => T::EvAcc(l, self.field(l, &name)?, src),
                    T::Math => match name.as_str() {
                        "sqrt" => T::MathFn("sqrt"),
                        "abs" => T::MathFn("abs"),
                        "floor" => T::MathFn("floor"),
                        "ceil" => T::MathFn("ceil"),
                        "trunc" => T::MathFn("trunc"),
                        "fround" => T::MathFn("fround"),
                        "min" => T::MathFn("min"),
                        "max" => T::MathFn("max"),
                        _ => return Err(format!("Math.{name}")),
                    },
                    _ => return Err(format!("method `{name}` of {t:?}")),
                };
                st.stack.push(m);
            }
            "call_method" => {
                let argc = n.a as usize;
                let v = pop(st, argc + 2)?;
                let (this, method, args) = (v[0], v[1], &v[2..]);
                let base = top - argc - 2;
                let ad = |k: usize| base + 2 + k;
                match method {
                    T::ChunkMethod(m @ ("read" | "write")) => {
                        let [T::Handle(l, _)] = args else {
                            return Err(format!("chunk.{m} of {args:?}"));
                        };
                        let term = self
                            .i
                            .terms
                            .iter()
                            .position(|&(tl, w)| tl == *l && (w || m == "read"));
                        match term {
                            Some(t) => st.stack.push(T::View(t)),
                            None => {
                                return Err(format!(
                                    "chunk.{m} of {} outside the query",
                                    self.i.layouts[*l].name
                                ));
                            }
                        }
                    }
                    T::ChunkMethod("get") => {
                        let [e, T::Handle(l, cv)] = args else {
                            return Err(format!("chunk.get of {args:?}"));
                        };
                        let e = self.as_num(ad(0), *e)?;
                        push!(T::Row(*l), format!("aot::get({e}, id{cv})"));
                    }
                    T::ChunkMethod("entity") => {
                        let i = match self.int(ad(0), args[0])? {
                            Some(i) => format!("ents.entity({i}, 0)"),
                            None => {
                                format!("ents.entity(aot::index({}), 0)", self.rd(ad(0), args[0]))
                            }
                        };
                        push!(T::Num, i);
                    }
                    T::ChunkMethod("events") => {
                        let [T::Handle(l, cv), since] = args else {
                            return Err(format!("chunk.events of {args:?}"));
                        };
                        let s = self.as_num(ad(1), *since)?;
                        let d = st.stack.len();
                        push!(
                            T::Ev(*l, Src::Slot(d)),
                            format!("bench::host_events(id{cv}, {s})")
                        );
                    }
                    T::ChunkMethod("send") => {
                        let [T::Handle(l, cv), T::Obj(o)] = args else {
                            return Err(format!("chunk.send of {args:?}"));
                        };
                        let fields = st.objs.remove(o).ok_or("a record built in another block")?;
                        let layout = &self.i.layouts[*l];
                        let mut code = format!("{{ let mut rec = [0u8; {}];", layout.size);
                        for (name, t) in &fields {
                            let Some((_, off, k)) = layout.fields.iter().find(|f| &f.0 == name)
                            else {
                                continue;
                            };
                            let v = Self::coerce(format!("o{o}_{name}"), *t, T::Num)?;
                            let put = match k.as_str() {
                                "f32" => "put_f32",
                                "u32" => "put_u32",
                                "entity" => "put_entity",
                                k => return Err(format!("a {k} record field")),
                            };
                            write!(code, " aot::{put}(&mut rec, {off}, {v});").unwrap();
                        }
                        writeln!(out, "{code} bench::host_send(id{cv}, &rec); }}").unwrap();
                        st.stack.push(T::Undef);
                    }
                    T::Acc(term, f, set) => {
                        let (layout, write) = self.i.terms[term];
                        let (_, off, k) = self.i.layouts[layout].fields[f].clone();
                        let col = format!("t{term}");
                        if set {
                            if !write {
                                return Err("a setter of a read term".into());
                            }
                            let [it, vt] = args else {
                                return Err("a setter takes (i, v)".into());
                            };
                            let v = self.as_num(ad(1), *vt)?;
                            let call = match (k.as_str(), self.int(ad(0), *it)?) {
                                ("f32", Some(i)) => format!("{col}.set_f32({i}, {off}, {v})"),
                                ("u32", Some(i)) => format!("{col}.set_u32({i}, {off}, {v})"),
                                ("f32", None) => {
                                    format!("{col}.set_f32_at({}, {off}, {v})", self.rd(ad(0), *it))
                                }
                                ("u32", None) => {
                                    format!("{col}.set_u32_at({}, {off}, {v})", self.rd(ad(0), *it))
                                }
                                (k, _) => return Err(format!("setting a {k} field")),
                            };
                            writeln!(out, "{call};").unwrap();
                            st.stack.push(T::Undef);
                        } else {
                            let [it] = args else {
                                return Err("a getter takes (i)".into());
                            };
                            let call = match (k.as_str(), self.int(ad(0), *it)?) {
                                ("f32", Some(i)) => format!("{col}.f32({i}, {off})"),
                                ("u32", Some(i)) => format!("{col}.u32({i}, {off})"),
                                ("entity", Some(i)) => format!("{col}.entity({i}, {off})"),
                                ("f32", None) => {
                                    format!("{col}.f32_at({}, {off})", self.rd(ad(0), *it))
                                }
                                ("u32", None) => {
                                    format!("{col}.u32_at({}, {off})", self.rd(ad(0), *it))
                                }
                                (k, _) => {
                                    return Err(format!(
                                        "reading a {k} field with a fractional index"
                                    ));
                                }
                            };
                            push!(T::Num, call);
                        }
                    }
                    T::EvAcc(l, f, src) => {
                        let (_, off, k) = self.i.layouts[l].fields[f].clone();
                        if k != "f32" {
                            return Err(format!("a {k} event field"));
                        }
                        let [it] = args else {
                            return Err("an event accessor takes (i)".into());
                        };
                        let i = match self.int(ad(0), *it)? {
                            Some(i) => i,
                            None => format!("aot::index({})", self.rd(ad(0), *it)),
                        };
                        let e = match src {
                            Src::Local(k) => format!("l{k}"),
                            Src::Slot(s) => format!("s{s}e"),
                        };
                        push!(
                            T::Num,
                            format!(
                                "aot::rec_f32(&{e}.records, {}, {i}, {off})",
                                self.i.layouts[l].size
                            )
                        );
                    }
                    T::MathFn(f) => {
                        let a: Vec<String> = (0..argc)
                            .map(|k| self.as_num(ad(k), args[k]))
                            .collect::<R<_>>()?;
                        let c = match (f, argc) {
                            ("fround", 1) => format!("({} as f32 as f64)", a[0]),
                            ("min", 2) => format!("aot::js_min({}, {})", a[0], a[1]),
                            ("max", 2) => format!("aot::js_max({}, {})", a[0], a[1]),
                            (f, 1) if f != "min" && f != "max" => format!("{}.{f}()", a[0]),
                            _ => return Err(format!("Math.{f} with {argc} arguments")),
                        };
                        push!(T::Num, c);
                    }
                    _ => return Err(format!("calling {method:?} on {this:?}")),
                }
            }
            "object" => {
                st.objs.insert(n.pc, vec![]);
                st.stack.push(T::Obj(n.pc));
            }
            "define_field" => {
                let v = pop(st, 2)?;
                let T::Obj(o) = v[0] else {
                    return Err("define_field on a non-literal".into());
                };
                let name = self.atom(n.atom).to_string();
                let k = kind(v[1]).ok_or_else(|| format!("a record field of type {:?}", v[1]))?;
                if k != 'i' && k != 'f' {
                    return Err("a record field that is not a number".into());
                }
                let c = self.rd(top - 1, v[1]);
                self.temps.insert((format!("o{o}_{name}"), k));
                writeln!(out, "o{o}_{name} = {c};").unwrap();
                st.objs.get_mut(&o).ok_or("record lost")?.push((name, v[1]));
                st.stack.push(T::Obj(o));
            }
            "get_array_el" => {
                let v = pop(st, 2)?;
                let T::Arr(a) = v[0] else {
                    return Err(format!("indexing a {:?}", v[0]));
                };
                let i = match self.int(top - 1, v[1])? {
                    Some(i) => i,
                    None => format!("aot::index({})", self.rd(top - 1, v[1])),
                };
                push!(T::Num, format!("aot::arr_get(a{a}, {i})"));
            }
            "put_array_el" => {
                let v = pop(st, 3)?;
                let T::Arr(a) = v[0] else {
                    return Err(format!("storing into a {:?}", v[0]));
                };
                let i = match self.int(top - 2, v[1])? {
                    Some(i) => i,
                    None => format!("aot::index({})", self.rd(top - 2, v[1])),
                };
                let x = self.as_num(top - 1, v[2])?;
                writeln!(out, "aot::arr_set(a{a}, {i}, {x});").unwrap();
            }
            "neg" => {
                let t = pop(st, 1)?[0];
                let x = self.as_num(top - 1, t)?;
                push!(T::Num, format!("-{x}"));
            }
            "plus" => {
                let t = pop(st, 1)?[0];
                let x = self.as_num(top - 1, t)?;
                push!(T::Num, x);
            }
            "inc" | "dec" | "post_inc" | "post_dec" => {
                let t = pop(st, 1)?[0];
                let x = self.rd(top - 1, t);
                let up = n.op.ends_with("inc");
                let r = match (t, up) {
                    (T::Nat, true) => T::Nat,
                    (T::Nat | T::Int, _) => T::Int,
                    (T::Num, _) => T::Num,
                    _ => return Err(format!("{} of {t:?}", n.op)),
                };
                let one = if r == T::Num { "1.0" } else { "1" };
                let op = if up { "+" } else { "-" };
                let x = Self::coerce(x, t, r)?;
                if n.op.starts_with("post") {
                    // The old value stays below the new one.
                    let old = x.clone();
                    push!(r, old);
                    push!(r, format!("{x} {op} {one}"));
                } else {
                    push!(r, format!("{x} {op} {one}"));
                }
            }
            "add" | "sub" | "mul" | "div" | "mod" => {
                let v = pop(st, 2)?;
                let (a, b) = (v[0], v[1]);
                let ints = matches!(a, T::Nat | T::Int) && matches!(b, T::Nat | T::Int);
                let (x, y) = (self.rd(top - 2, a), self.rd(top - 1, b));
                let const_b = y.ends_with("i64") && !y.contains(' ');
                let (code, t) = match n.op {
                    "add" if ints => (
                        format!("{x} + {y}"),
                        if a == T::Nat && b == T::Nat {
                            T::Nat
                        } else {
                            T::Int
                        },
                    ),
                    "sub" if ints => (format!("{x} - {y}"), T::Int),
                    "mul" if a == T::Nat && b == T::Nat => (format!("{x} * {y}"), T::Nat),
                    "mod" if a == T::Nat && b == T::Nat && const_b && y != "0i64" => {
                        (format!("{x} % {y}"), T::Nat)
                    }
                    op => {
                        let (x, y) = (Self::coerce(x, a, T::Num)?, Self::coerce(y, b, T::Num)?);
                        let sym = match op {
                            "add" => "+",
                            "sub" => "-",
                            "mul" => "*",
                            "div" => "/",
                            _ => "%",
                        };
                        (
                            if sym == "%" {
                                format!("aot::rem({x}, {y})")
                            } else {
                                format!("{x} {sym} {y}")
                            },
                            T::Num,
                        )
                    }
                };
                push!(t, code);
            }
            "lt" | "lte" | "gt" | "gte" | "strict_eq" | "strict_neq" | "eq" | "neq" => {
                let v = pop(st, 2)?;
                let (a, b) = (v[0], v[1]);
                let sym = match n.op {
                    "lt" => "<",
                    "lte" => "<=",
                    "gt" => ">",
                    "gte" => ">=",
                    "strict_eq" | "eq" => "==",
                    _ => "!=",
                };
                let neg = sym == "!=";
                let code = match (a, b) {
                    (T::Row(_), T::Undef) | (T::Undef, T::Row(_)) if matches!(sym, "==" | "!=") => {
                        let r = if let T::Row(_) = a {
                            self.rd(top - 2, a)
                        } else {
                            self.rd(top - 1, b)
                        };
                        format!("{}{r}.is_none()", if neg { "!" } else { "" })
                    }
                    (T::Bool, T::Bool) if matches!(sym, "==" | "!=") => {
                        format!("{} {sym} {}", self.rd(top - 2, a), self.rd(top - 1, b))
                    }
                    (T::Nat | T::Int, T::Nat | T::Int) => {
                        format!("{} {sym} {}", self.rd(top - 2, a), self.rd(top - 1, b))
                    }
                    (T::Nat | T::Int | T::Num, T::Nat | T::Int | T::Num) => {
                        format!(
                            "{} {sym} {}",
                            self.as_num(top - 2, a)?,
                            self.as_num(top - 1, b)?
                        )
                    }
                    _ => return Err(format!("{} of {a:?} and {b:?}", n.op)),
                };
                push!(T::Bool, code);
            }
            "lnot" => {
                let t = pop(st, 1)?[0];
                let c = self.truthy(top - 1, t)?;
                push!(T::Bool, format!("!{c}"));
            }
            "if_true" | "if_false" => {
                let t = pop(st, 1)?[0];
                let c = self.truthy(top - 1, t)?;
                let cond = if n.op == "if_true" {
                    c
                } else {
                    format!("!({c})")
                };
                return Ok(Some(End::Branch {
                    cond,
                    taken: n.target,
                    not: n.next,
                }));
            }
            "goto" => return Ok(Some(End::Jump(n.target))),
            "return" => {
                let t = pop(st, 1)?[0];
                let v = match t {
                    T::Undef => "0.0".into(),
                    _ => self.as_num(top - 1, t)?,
                };
                return Ok(Some(End::Return(v)));
            }
            "return_undef" => return Ok(Some(End::Return("0.0".into()))),
            op => return Err(format!("opcode `{op}`")),
        }
        Ok(None)
    }

    fn block_of(&self, pc: usize) -> usize {
        self.leaders.binary_search(&pc).unwrap()
    }

    /// Code moving the state's values into the variables block `to` expects.
    fn edge(&mut self, st: &St, to: usize) -> R<String> {
        let want = self
            .entry
            .get(&to)
            .ok_or("a jump into an unreached block")?
            .clone();
        let mut code = String::new();
        for (d, (&have, &need)) in st.stack.iter().zip(&want.stack).enumerate() {
            if have != need {
                let c = self.rd(d, have);
                let v = self.sv(d, need);
                let c = Self::coerce(c, have, need)?;
                if !v.is_empty() {
                    write!(code, "{v} = {c}; ").unwrap();
                }
            }
        }
        Ok(code)
    }

    /// Runs block `b` from its entry state. With `emit`, returns its code.
    fn run_block(&mut self, b: usize, emit: bool) -> R<(String, Vec<(usize, St)>)> {
        let start = self.leaders[b];
        let end = self.leaders.get(b + 1).copied().unwrap_or(usize::MAX);
        let mut st = self.entry[&start].clone();
        let mut out = String::new();
        let mut fuel = 0;
        let mut succ = vec![];
        let first = self.i.insns.iter().position(|n| n.pc == start).unwrap();
        let mut ended = None;
        for n in &self.i.insns[first..] {
            if n.pc >= end {
                ended = Some(End::Fall(n.pc));
                break;
            }
            if let Some(e) = self.step(n, &mut st, &mut out)? {
                if matches!(e, End::Jump(_) | End::Branch { .. }) {
                    fuel += 1;
                }
                ended = Some(e);
                break;
            }
        }
        let ended = ended.ok_or("the function runs off its end")?;
        if !st.objs.is_empty() && !matches!(ended, End::Return(_)) {
            return Err("a record built across blocks".into());
        }
        match &ended {
            End::Fall(t) | End::Jump(t) => succ.push((*t, st.clone())),
            End::Branch { taken, not, .. } => {
                succ.push((*taken, st.clone()));
                succ.push((*not, st.clone()));
            }
            End::Return(_) => {}
        }
        if emit {
            if fuel > 0 {
                out.push_str("fuel!(cx);\n");
            }
            // Transfers are placeholders the structuring pass fills in.
            match ended {
                End::Fall(t) | End::Jump(t) => {
                    let e = self.edge(&st, t)?;
                    writeln!(out, "{e}{}", goto(self.block_of(t))).unwrap();
                }
                End::Branch { cond, taken, not } => {
                    let (et, en) = (self.edge(&st, taken)?, self.edge(&st, not)?);
                    let (bt, bn) = (self.block_of(taken), self.block_of(not));
                    writeln!(
                        out,
                        "if {cond} {{\n{et}{}}} else {{\n{en}{}}}",
                        goto(bt),
                        goto(bn)
                    )
                    .unwrap();
                }
                End::Return(v) => writeln!(out, "return Ok({v});").unwrap(),
            }
        }
        Ok((out, succ))
    }

    /// The data-flow pass: every block's entry state.
    fn analyze(&mut self) -> R<()> {
        for _ in 0..16 {
            self.locals_changed = false;
            self.entry.clear();
            self.entry.insert(
                0,
                St {
                    stack: vec![],
                    init: 0,
                    objs: BTreeMap::new(),
                },
            );
            let mut work = vec![0usize];
            while let Some(pc) = work.pop() {
                let b = self.block_of(pc);
                let (_, succ) = self.run_block(b, false)?;
                for (t, st) in succ {
                    let new = match self.entry.get(&t) {
                        None => st,
                        Some(old) => {
                            let j = join_st(old, &st)
                                .ok_or_else(|| format!("states that do not join at {t}"))?;
                            if j.stack == old.stack && j.init == old.init {
                                continue;
                            }
                            j
                        }
                    };
                    self.entry.insert(t, new);
                    work.push(t);
                }
            }
            if !self.locals_changed {
                return Ok(());
            }
        }
        Err("local types do not settle".into())
    }
}

/// A transfer to block `b`, filled in by [`Cfg::tree`].
fn goto(b: usize) -> String {
    format!("\u{1}{b}\u{2}\n")
}

/// The blocks' control-flow graph turned back into nested Rust: a merge point (a block with two
/// or more forward edges into it) becomes a labeled block that its predecessors `break` out of,
/// right before the merge point's code; a loop header becomes a labeled `loop` its back edges
/// `continue`; any other block is placed inside its only predecessor (Ramsey, "Beyond
/// Relooper", 2022). QuickJS-NG's bytecode for code without `finally` is reducible.
struct Cfg {
    code: Vec<String>,
    rpo: Vec<usize>,
    children: Vec<Vec<usize>>,
    header: Vec<bool>,
    merge: Vec<bool>,
}

impl Cfg {
    fn new(code: Vec<String>, succ: &[Vec<usize>]) -> R<Cfg> {
        let n = code.len();
        // Reverse postorder from block 0.
        let mut order = vec![];
        let mut seen = vec![false; n];
        let mut stack = vec![(0usize, 0usize)];
        seen[0] = true;
        while let Some((b, k)) = stack.pop() {
            if let Some(&s) = succ[b].get(k) {
                stack.push((b, k + 1));
                if !seen[s] {
                    seen[s] = true;
                    stack.push((s, 0));
                }
            } else {
                order.push(b);
            }
        }
        order.reverse();
        let mut rpo = vec![usize::MAX; n];
        for (i, &b) in order.iter().enumerate() {
            rpo[b] = i;
        }
        let mut preds = vec![vec![]; n];
        for (b, ss) in succ.iter().enumerate() {
            for &s in ss {
                preds[s].push(b);
            }
        }
        // Dominators (Cooper, Harvey and Kennedy).
        let mut idom = vec![usize::MAX; n];
        idom[0] = 0;
        let mut changed = true;
        while changed {
            changed = false;
            for &b in &order[1..] {
                let mut new = usize::MAX;
                for &p in &preds[b] {
                    if idom[p] == usize::MAX {
                        continue;
                    }
                    new = if new == usize::MAX {
                        p
                    } else {
                        let (mut x, mut y) = (p, new);
                        while x != y {
                            while rpo[x] > rpo[y] {
                                x = idom[x];
                            }
                            while rpo[y] > rpo[x] {
                                y = idom[y];
                            }
                        }
                        x
                    };
                }
                if idom[b] != new {
                    idom[b] = new;
                    changed = true;
                }
            }
        }
        let mut children = vec![vec![]; n];
        let (mut header, mut merge) = (vec![false; n], vec![false; n]);
        for &b in &order[1..] {
            children[idom[b]].push(b);
        }
        for (b, ss) in succ.iter().enumerate() {
            for &s in ss {
                if rpo[s] <= rpo[b] {
                    // A back edge must go to a block that dominates its source.
                    let mut d = b;
                    while d != s && d != 0 {
                        d = idom[d];
                    }
                    if d != s {
                        return Err("irreducible control flow".into());
                    }
                    header[s] = true;
                }
            }
        }
        for b in 0..n {
            merge[b] = preds[b].iter().filter(|&&p| rpo[p] < rpo[b]).count() >= 2;
        }
        Ok(Cfg {
            code,
            rpo,
            children,
            header,
            merge,
        })
    }

    fn tree(&self, x: usize) -> String {
        let mut ys: Vec<usize> = self.children[x]
            .iter()
            .copied()
            .filter(|&c| self.merge[c])
            .collect();
        ys.sort_by_key(|&y| std::cmp::Reverse(self.rpo[y]));
        let inner = self.within(x, &ys);
        if self.header[x] {
            format!("'l{x}: loop {{\n{inner}}}\n")
        } else {
            inner
        }
    }

    fn within(&self, x: usize, ys: &[usize]) -> String {
        match ys {
            [] => {
                let mut out = String::new();
                let mut rest = self.code[x].as_str();
                while let Some(at) = rest.find('\u{1}') {
                    out.push_str(&rest[..at]);
                    let end = rest[at..].find('\u{2}').unwrap() + at;
                    let t: usize = rest[at + 1..end].parse().unwrap();
                    out.push_str(&self.branch(x, t));
                    rest = &rest[end + 1..];
                }
                out.push_str(rest);
                out
            }
            [y, rest @ ..] => format!("'b{y}: {{\n{}}}\n{}", self.within(x, rest), self.tree(*y)),
        }
    }

    fn branch(&self, from: usize, to: usize) -> String {
        if self.rpo[to] <= self.rpo[from] {
            format!("continue 'l{to};")
        } else if self.merge[to] {
            format!("break 'b{to};")
        } else {
            self.tree(to)
        }
    }
}

/// The Rust function `sys_{index}` for one `run`, or why it is not translated.
pub fn translate(i: &Input, index: usize) -> R<String> {
    let mut leaders: Vec<usize> = vec![0];
    for n in i.insns {
        if matches!(n.op, "if_true" | "if_false" | "goto" | "catch" | "gosub") {
            leaders.push(n.target);
            leaders.push(n.next);
        }
        if matches!(n.op, "return" | "return_undef" | "throw" | "ret") {
            leaders.push(n.next);
        }
    }
    let code_end = i.insns.last().map_or(0, |n| n.next);
    leaders.retain(|&p| p < code_end);
    leaders.sort();
    leaders.dedup();
    let mut tr = Tr {
        i,
        locals: vec![None; i.var_count],
        locals_changed: false,
        leaders,
        entry: HashMap::new(),
        slots: Default::default(),
        temps: Default::default(),
        uses_math: false,
        mut_nums: Default::default(),
        arrs: Default::default(),
        handles: Default::default(),
    };
    tr.analyze()?;
    let n = tr.leaders.len();
    let (mut code, mut succ) = (vec![String::new(); n], vec![vec![]; n]);
    for b in 0..n {
        if !tr.entry.contains_key(&tr.leaders[b]) {
            continue;
        }
        let (c, s) = tr.run_block(b, true)?;
        code[b] = c;
        succ[b] = s.iter().map(|(pc, _)| tr.block_of(*pc)).collect();
    }
    let body = Cfg::new(code, &succ)?.tree(0);
    let mut out = String::new();
    writeln!(out, "/// `{}`", i.name).unwrap();
    writeln!(out, "#[inline(never)]\n#[allow(unused, unused_mut, unused_parens, unused_assignments, unreachable_code, clippy::all)]").unwrap();
    writeln!(
        out,
        "pub fn sys_{index}<const FUEL: bool>(cx: &mut Cx<FUEL>, c: &Chunk) -> Result<f64, Exit> {{"
    )
    .unwrap();
    if tr.uses_math {
        out.push_str("if !cx.math_is_builtin() { return Err(Exit::Fallback); }\n");
    }
    for k in &tr.mut_nums {
        writeln!(out, "if !cx.is_num({k}) {{ return Err(Exit::Fallback); }}").unwrap();
    }
    for k in &tr.handles {
        writeln!(out, "let id{k} = cx.id({k});").unwrap();
    }
    for k in &tr.arrs {
        writeln!(out, "let a{k} = cx.arr({k});").unwrap();
    }
    out.push_str("let ents = Col { base: c.entities as *mut u8, len: c.len, stride: 8 };\n");
    for (t, &(l, _)) in i.terms.iter().enumerate() {
        writeln!(
            out,
            "let t{t} = Col {{ base: c.cols[{t}], len: c.len, stride: {} }};",
            i.layouts[l].size
        )
        .unwrap();
    }
    for (k, t) in tr.locals.iter().enumerate() {
        if let Some(t) = t {
            let t = match t {
                T::Ev(..) => Some('e'),
                t => kind(*t),
            };
            if let Some(kc) = t {
                writeln!(out, "let mut l{k}: {} = Default::default();", rust_ty(kc)).unwrap();
            }
        }
    }
    for (d, k) in &tr.slots {
        writeln!(
            out,
            "let mut s{d}{k}: {} = Default::default();",
            rust_ty(*k)
        )
        .unwrap();
    }
    for (name, k) in &tr.temps {
        writeln!(out, "let mut {name}: {} = Default::default();", rust_ty(*k)).unwrap();
    }
    out.push_str("fuel!(cx);\n");
    out.push_str(&body);
    out.push_str("}\n\n");
    Ok(out)
}
