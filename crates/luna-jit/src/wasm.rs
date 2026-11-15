//! The WebAssembly lowering: a module's functions in the flat form (lowered with 32-bit
//! pointers) written as one WebAssembly module. It imports the engine module's memory
//! (`env.memory`), its function table (`env.table`), where in that table its functions go
//! (`env.base`), and each runtime function it calls by its name in [`crate::rt::RT`]
//! (`rt.<name>`). Instantiating it puts function `k` at `base + k` of the table, where the
//! engine calls it as it calls any function pointer.

use crate::flat::{Bin, Callee, Func, Lowered, Mem, St, T, Un, X};
use crate::rt::RT;

fn uleb(out: &mut Vec<u8>, mut v: u64) {
    loop {
        let byte = (v & 0x7f) as u8;
        v >>= 7;
        if v == 0 {
            return out.push(byte);
        }
        out.push(byte | 0x80);
    }
}

fn sleb(out: &mut Vec<u8>, mut v: i64) {
    loop {
        let byte = (v & 0x7f) as u8;
        v >>= 7;
        if (v == 0 && byte & 0x40 == 0) || (v == -1 && byte & 0x40 != 0) {
            return out.push(byte);
        }
        out.push(byte | 0x80);
    }
}

fn name(out: &mut Vec<u8>, text: &str) {
    uleb(out, text.len() as u64);
    out.extend(text.as_bytes());
}

/// Appends section `id` with `body`.
fn section(out: &mut Vec<u8>, id: u8, body: &[u8]) {
    out.push(id);
    uleb(out, body.len() as u64);
    out.extend(body);
}

fn ty(t: T) -> u8 {
    match t {
        T::I32 => 0x7f,
        T::I64 => 0x7e,
        T::F32 => 0x7d,
        T::F64 => 0x7c,
    }
}

/// The parameters and result a runtime function's letters name, pointers as `i32`.
fn signature(sig: &str) -> (Vec<T>, Option<T>) {
    let one = |c: char| match c {
        'l' => T::I64,
        'f' => T::F32,
        'd' => T::F64,
        _ => T::I32,
    };
    let (params, result) = sig.split_once(':').unwrap_or((sig, ""));
    (
        params.chars().map(one).collect(),
        result.chars().next().map(one),
    )
}

/// Gives `each` the callee of every call in `body`.
fn callees(body: &[St], each: &mut impl FnMut(Callee)) {
    for s in body {
        match s {
            St::Call { f, .. } => each(*f),
            St::If(_, a, b) => {
                callees(a, each);
                callees(b, each);
            }
            St::Block(_, b) | St::Loop(_, b) => callees(b, each),
            _ => {}
        }
    }
}

/// The runtime functions the module imports, in the order of its imports: their places in
/// [`RT`].
pub fn imports(l: &Lowered) -> Vec<usize> {
    let mut out = Vec::new();
    for f in &l.funcs {
        callees(&f.body, &mut |c| match c {
            Callee::Rt(k) if !out.contains(&k) => out.push(k),
            _ => {}
        });
    }
    out.sort();
    out
}

/// The most locals, parameters included, a browser's engine takes in one function (V8's).
pub const MAX_LOCALS: usize = 50_000;

/// Takes out of `l` the functions a browser would refuse, so it takes the rest: each with more
/// than [`MAX_LOCALS`] locals, and each that calls one. A refused function's body becomes a
/// bare return. Gives the refused typed functions, by place in `l.entries`, with why.
pub fn refuse(l: &mut Lowered) -> Vec<(usize, String)> {
    let mut why: Vec<Option<String>> = (l.funcs.iter())
        .map(|f| f.locals.len())
        .map(|n| (n > MAX_LOCALS).then(|| format!("{n} locals, more than a browser takes")))
        .collect();
    // What the lowering refused already, on every target.
    let mut lowered = vec![false; l.funcs.len()];
    for (k, w) in &l.refused {
        why[*k] = Some(w.clone());
        lowered[*k] = true;
    }
    let mut more = why.iter().any(Option::is_some);
    while more {
        more = false;
        for k in 0..l.funcs.len() {
            if why[k].is_some() {
                continue;
            }
            let (mut large, mut unlowered) = (false, false);
            callees(&l.funcs[k].body, &mut |c| {
                if let Callee::Fn(f) = c
                    && why[f].is_some()
                {
                    unlowered |= lowered[f];
                    large |= !lowered[f];
                }
            });
            if large || unlowered {
                why[k] = Some(if large {
                    "calls a function too large for a browser".into()
                } else {
                    "calls a function it does not lower".into()
                });
                lowered[k] = !large;
                more = true;
            }
        }
    }
    for (f, why) in l.funcs.iter_mut().zip(&why) {
        if why.is_some() {
            f.locals.truncate(f.params);
            f.body = vec![St::Return(None)];
        }
    }
    let typed = why.into_iter().take(l.entries.len()).enumerate();
    typed.filter_map(|(k, why)| Some((k, why?))).collect()
}

/// The WebAssembly module of `l`'s functions, importing the engine's memory as shared when
/// `shared` (an engine built with atomics), as an import must declare it.
pub fn module(l: &Lowered, shared: bool) -> Vec<u8> {
    let imported = imports(l);
    // The function types: the runtime functions', then the module's own.
    let mut types: Vec<(Vec<T>, Option<T>)> = Vec::new();
    let mut type_of = |t: (Vec<T>, Option<T>)| {
        let at = types.iter().position(|x| *x == t).unwrap_or_else(|| {
            types.push(t);
            types.len() - 1
        });
        at as u64
    };
    let import_types: Vec<u64> = (imported.iter())
        .map(|k| type_of(signature(RT[*k].sig)))
        .collect();
    let own_types: Vec<u64> = (l.funcs.iter())
        .map(|f| type_of((f.locals[..f.params].to_vec(), f.result)))
        .collect();

    let mut out = b"\0asm\x01\0\0\0".to_vec();
    let mut body = Vec::new();
    uleb(&mut body, types.len() as u64);
    for (params, result) in &types {
        body.push(0x60);
        uleb(&mut body, params.len() as u64);
        body.extend(params.iter().map(|t| ty(*t)));
        uleb(&mut body, result.iter().len() as u64);
        body.extend(result.iter().map(|t| ty(*t)));
    }
    section(&mut out, 1, &body);

    body.clear();
    uleb(&mut body, 3 + imported.len() as u64);
    for (k, t) in imported.iter().zip(&import_types) {
        name(&mut body, "rt");
        name(&mut body, RT[*k].name);
        body.push(0x00);
        uleb(&mut body, *t);
    }
    // The engine's memory and table, of any size, and the table index of function 0. A
    // shared memory's import names a maximum: wasm32's 65,536 pages.
    name(&mut body, "env");
    name(&mut body, "memory");
    match shared {
        true => body.extend([0x02, 0x03, 0x00, 0x80, 0x80, 0x04]),
        false => body.extend([0x02, 0x00, 0x00]),
    }
    name(&mut body, "env");
    name(&mut body, "table");
    body.extend([0x01, 0x70, 0x00, 0x00]);
    name(&mut body, "env");
    name(&mut body, "base");
    body.extend([0x03, 0x7f, 0x00]);
    section(&mut out, 2, &body);

    body.clear();
    uleb(&mut body, own_types.len() as u64);
    own_types.iter().for_each(|t| uleb(&mut body, *t));
    section(&mut out, 3, &body);

    // Every function into the table, from `base` up.
    body.clear();
    body.extend([0x01, 0x00, 0x23, 0x00, 0x0b]);
    uleb(&mut body, l.funcs.len() as u64);
    for k in 0..l.funcs.len() {
        uleb(&mut body, (imported.len() + k) as u64);
    }
    section(&mut out, 9, &body);

    body.clear();
    uleb(&mut body, l.funcs.len() as u64);
    for f in &l.funcs {
        let code = Code::function(l, &imported, f);
        uleb(&mut body, code.len() as u64);
        body.extend(code);
    }
    section(&mut out, 10, &body);
    out
}

/// One function's code being written.
struct Code<'a> {
    l: &'a Lowered,
    imported: &'a [usize],
    f: &'a Func,
    out: Vec<u8>,
    /// The labels of the blocks and loops around, innermost last; none for an `if`.
    around: Vec<Option<u32>>,
}

impl<'a> Code<'a> {
    fn function(l: &'a Lowered, imported: &'a [usize], f: &'a Func) -> Vec<u8> {
        let mut c = Code {
            l,
            imported,
            f,
            out: Vec::new(),
            around: Vec::new(),
        };
        let locals = &f.locals[f.params..];
        uleb(&mut c.out, locals.len() as u64);
        for t in locals {
            c.out.extend([0x01, ty(*t)]);
        }
        c.stmts(&f.body);
        // Running off the end returns zero, as a return without a value does.
        c.zero();
        c.out.push(0x0b);
        c.out
    }

    /// Zero of the function's result type, if it has one.
    fn zero(&mut self) {
        match self.f.result {
            Some(T::I32) => self.out.extend([0x41, 0x00]),
            Some(T::I64) => self.out.extend([0x42, 0x00]),
            Some(T::F32) => self.out.extend([0x43, 0, 0, 0, 0]),
            Some(T::F64) => self.out.extend([0x44, 0, 0, 0, 0, 0, 0, 0, 0]),
            None => {}
        }
    }

    fn stmts(&mut self, body: &[St]) {
        body.iter().for_each(|s| self.stmt(s));
    }

    fn memarg(&mut self, op: u8, offset: u32) {
        // Alignment 1: a record's fields are where its layout puts them.
        self.out.extend([op, 0x00]);
        uleb(&mut self.out, offset.into());
    }

    fn stmt(&mut self, s: &St) {
        match s {
            St::Set(l, x) => {
                self.x(x);
                self.out.push(0x21);
                uleb(&mut self.out, (*l).into());
            }
            St::Store(mem, at, offset, x) => {
                self.x(at);
                self.x(x);
                let op = match mem {
                    Mem::U8 | Mem::I8 => 0x3a,
                    Mem::U16 | Mem::I16 => 0x3b,
                    Mem::I32 => 0x36,
                    Mem::I64 => 0x37,
                    Mem::F32 => 0x38,
                    Mem::F64 => 0x39,
                };
                self.memarg(op, *offset);
            }
            St::Call { dst, f, args } => {
                args.iter().for_each(|a| self.x(a));
                let (index, result) = match f {
                    Callee::Rt(k) => {
                        let at = self.imported.iter().position(|i| i == k);
                        (at.expect("an imported function"), signature(RT[*k].sig).1)
                    }
                    Callee::Fn(k) => (self.imported.len() + k, self.l.funcs[*k].result),
                };
                self.out.push(0x10);
                uleb(&mut self.out, index as u64);
                match (dst, result) {
                    (Some(l), _) => {
                        self.out.push(0x21);
                        uleb(&mut self.out, (*l).into());
                    }
                    (None, Some(_)) => self.out.push(0x1a),
                    (None, None) => {}
                }
            }
            St::Check => {
                // The call record's first field is not 0 once the call faulted.
                self.out.extend([0x20, 0x00]);
                self.memarg(0x28, 0);
                self.out.extend([0x04, 0x40]);
                self.zero();
                self.out.extend([0x0f, 0x0b]);
            }
            St::If(c, then, els) => {
                self.x(c);
                self.out.extend([0x04, 0x40]);
                self.around.push(None);
                self.stmts(then);
                if !els.is_empty() {
                    self.out.push(0x05);
                    self.stmts(els);
                }
                self.around.pop();
                self.out.push(0x0b);
            }
            St::Block(label, body) | St::Loop(label, body) => {
                let op = if matches!(s, St::Block(..)) {
                    0x02
                } else {
                    0x03
                };
                self.out.extend([op, 0x40]);
                self.around.push(Some(*label));
                self.stmts(body);
                self.around.pop();
                self.out.push(0x0b);
            }
            St::Br(label) => {
                let around = self.around.iter().rev();
                let depth = around.clone().position(|l| *l == Some(*label));
                self.out.push(0x0c);
                uleb(&mut self.out, depth.expect("a label around") as u64);
            }
            St::Return(x) => {
                match x {
                    Some(x) => self.x(x),
                    None => self.zero(),
                }
                self.out.push(0x0f);
            }
        }
    }

    fn x(&mut self, x: &X) {
        match x {
            X::I32(v) => {
                self.out.push(0x41);
                sleb(&mut self.out, (*v).into());
            }
            X::I64(v) => {
                self.out.push(0x42);
                sleb(&mut self.out, *v);
            }
            X::F32(bits) => {
                self.out.push(0x43);
                self.out.extend(bits.to_le_bytes());
            }
            X::F64(bits) => {
                self.out.push(0x44);
                self.out.extend(bits.to_le_bytes());
            }
            X::Local(l) => {
                self.out.push(0x20);
                uleb(&mut self.out, (*l).into());
            }
            X::Un(op, a) => {
                self.x(a);
                self.out.push(match op {
                    Un::Eqz => 0x45,
                    Un::Clz => 0x67,
                    Un::Extend => 0xad,
                    Un::F64FromI32 => 0xb7,
                    Un::F64FromU32 => 0xb8,
                    Un::F64FromU64 => 0xba,
                    Un::F64FromF32 => 0xbb,
                    Un::F32FromF64 => 0xb6,
                    Un::Neg => 0x9a,
                    Un::Abs => 0x99,
                    Un::Sqrt => 0x9f,
                    Un::Floor => 0x9c,
                    Un::Ceil => 0x9b,
                    Un::Trunc => 0x9d,
                });
            }
            X::Bin(op, t, a, b) => {
                self.x(a);
                self.x(b);
                self.out.push(binary(*op, *t));
            }
            X::Load(mem, at, offset) => {
                self.x(at);
                let op = match mem {
                    Mem::U8 => 0x2d,
                    Mem::I8 => 0x2c,
                    Mem::U16 => 0x2f,
                    Mem::I16 => 0x2e,
                    Mem::I32 => 0x28,
                    Mem::I64 => 0x29,
                    Mem::F32 => 0x2a,
                    Mem::F64 => 0x2b,
                };
                self.memarg(op, *offset);
            }
            X::Select(c, a, b) => {
                self.x(a);
                self.x(b);
                self.x(c);
                self.out.push(0x1b);
            }
        }
    }
}

/// The instruction of `op` on two operands of type `t`.
fn binary(op: Bin, t: T) -> u8 {
    // In the order of `Bin`; 0 where the type has no such operation.
    const I32: [u8; 20] = [
        0x6a, 0x6b, 0x6c, 0, 0x71, 0x72, 0x73, 0x74, 0x75, 0x76, 0x46, 0x47, 0x48, 0x4c, 0x4a,
        0x4e, 0x49, 0x4d, 0x4b, 0x4f,
    ];
    const I64: [u8; 20] = [
        0x7c, 0x7d, 0x7e, 0, 0x83, 0x84, 0x85, 0x86, 0x87, 0x88, 0x51, 0x52, 0x53, 0x57, 0x55,
        0x59, 0x54, 0x58, 0x56, 0x5a,
    ];
    const F32: [u8; 20] = [
        0x92, 0x93, 0x94, 0x95, 0, 0, 0, 0, 0, 0, 0x5b, 0x5c, 0x5d, 0x5f, 0x5e, 0x60, 0x5d, 0x5f,
        0x5e, 0x60,
    ];
    const F64: [u8; 20] = [
        0xa0, 0xa1, 0xa2, 0xa3, 0, 0, 0, 0, 0, 0, 0x61, 0x62, 0x63, 0x65, 0x64, 0x66, 0x63, 0x65,
        0x64, 0x66,
    ];
    let table = match t {
        T::I32 => I32,
        T::I64 => I64,
        T::F32 => F32,
        T::F64 => F64,
    };
    let code = table[op as usize];
    assert!(code != 0, "{op:?} of {t:?}");
    code
}
