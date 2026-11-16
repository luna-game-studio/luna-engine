//! A generator of script modules inside the compiled subset, from a seed: systems over
//! generated layouts that read, compute, store, send, get, queue commands and throw; the
//! helpers they call; capability handlers that return records; and interpreted functions
//! called through the trampoline. Every admitted operator takes the edge values of [`EDGES`]
//! as operands, and the rows the systems run over hold them too. Tests run each module
//! interpreted and compiled and compare the runs bit for bit.

use std::collections::BTreeSet;
use std::fmt::Write as _;

use serde_json::{Value, json};

use crate::decl::{Kind, Layout};

/// The edge values operands take, as TypeScript writes them.
pub const EDGES: &[&str] = &[
    "NaN",
    "0",
    "-0",
    "Infinity",
    "-Infinity",
    "2147483647",
    "2147483648",
    "2147483649",
    "-2147483648",
    "-2147483649",
    "4294967295",
    "4294967296",
    "4294967297",
    "9007199254740991",
    "9007199254740992",
    "9007199254740993",
    "-9007199254740992",
    "-9007199254740993",
    "3.4028234663852886e38",
    "3.4028235677973366e38",
    "1.1754943508222875e-38",
    "1.401298464324817e-45",
    "7.006492321624085e-46",
    "16777217",
    "0.5",
    "-0.5",
    "2.5",
    "-1.5",
    "5e-324",
    "1.7976931348623157e308",
    "1e21",
    "1e-7",
    "0.1",
    "-1",
];

/// The operators the compiled subset admits that take numbers, by the name the generator
/// records them under: every one takes every edge value as an operand.
pub const OPERATORS: &[&str] = &[
    "+",
    "-",
    "*",
    "/",
    "%",
    "**",
    "|",
    "&",
    "^",
    "<<",
    ">>",
    ">>>",
    "<",
    "<=",
    ">",
    ">=",
    "==",
    "!=",
    "===",
    "!==",
    "&&",
    "||",
    "?:",
    "??",
    "unary -",
    "unary +",
    "!",
    "~",
    "+=",
    "-=",
    "*=",
    "/=",
    "%=",
    "**=",
    "|=",
    "&=",
    "^=",
    "<<=",
    ">>=",
    ">>>=",
    "Math.abs",
    "Math.sqrt",
    "Math.floor",
    "Math.ceil",
    "Math.trunc",
    "Math.round",
    "Math.sign",
    "Math.fround",
    "Math.min",
    "Math.max",
    "Math.imul",
    "Math.clz32",
    "Math.atan2",
    "Math.pow",
    "Math.hypot",
    "Math.sin",
    "Math.cos",
    "Math.tan",
    "Math.asin",
    "Math.acos",
    "Math.atan",
    "Math.exp",
    "Math.expm1",
    "Math.log",
    "Math.log1p",
    "Math.log2",
    "Math.log10",
    "Math.cbrt",
    "Math.sinh",
    "Math.cosh",
    "Math.tanh",
    "Math.asinh",
    "Math.acosh",
    "Math.atanh",
    "Number.isInteger",
    "store u8",
    "store i8",
    "store u16",
    "store i16",
    "store u32",
    "store i32",
    "store f32",
    "store f64",
    "store bool",
    "store entity",
    "message",
    "argument",
];

/// The `Math` functions of one argument and of two.
const ONE: &[&str] = &[
    "Math.abs",
    "Math.sqrt",
    "Math.floor",
    "Math.ceil",
    "Math.trunc",
    "Math.round",
    "Math.sign",
    "Math.fround",
    "Math.clz32",
    "Math.sin",
    "Math.cos",
    "Math.tan",
    "Math.asin",
    "Math.acos",
    "Math.atan",
    "Math.exp",
    "Math.expm1",
    "Math.log",
    "Math.log1p",
    "Math.log2",
    "Math.log10",
    "Math.cbrt",
    "Math.sinh",
    "Math.cosh",
    "Math.tanh",
    "Math.asinh",
    "Math.acosh",
    "Math.atanh",
];
const TWO: &[&str] = &["Math.imul", "Math.atan2", "Math.pow", "Math.hypot"];

/// The compound assignments.
const COMPOUND: &[&str] = &[
    "+=", "-=", "*=", "/=", "%=", "**=", "|=", "&=", "^=", "<<=", ">>=", ">>>=",
];

/// The value of edge literal `text`.
pub fn edge_value(text: &str) -> f64 {
    match text {
        "NaN" => f64::NAN,
        "Infinity" => f64::INFINITY,
        "-Infinity" => f64::NEG_INFINITY,
        t => t.parse().expect("an edge value is a number"),
    }
}

/// A small, fast, seeded generator of numbers (SplitMix64).
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Rng {
        Rng(seed)
    }

    /// The next 64 random bits.
    pub fn bits(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    /// A number below `n`, which is above 0.
    pub fn below(&mut self, n: usize) -> usize {
        (self.bits() % n as u64) as usize
    }

    /// True `percent` times in a hundred.
    pub fn chance(&mut self, percent: u64) -> bool {
        self.bits() % 100 < percent
    }

    pub fn pick<'a, T>(&mut self, xs: &'a [T]) -> &'a T {
        &xs[self.below(xs.len())]
    }
}

/// A generated module.
pub struct Batch {
    pub seed: u64,
    /// The module's name; its systems, capabilities and layouts are named under it.
    pub module: String,
    /// `main.ts`.
    pub source: String,
    pub functions: Vec<Generated>,
    /// Each operator of [`OPERATORS`] with each index into [`EDGES`] it took as an operand.
    pub reached: BTreeSet<(&'static str, usize)>,
}

/// A generated function, with what the harness runs it on.
pub struct Generated {
    /// Its key: a system's `run`, a capability's handler or a helper.
    pub key: String,
    /// Its first and last line in `main.ts`.
    pub lines: (usize, usize),
    /// Whether it must compile; a function that calls itself runs interpreted by rule.
    pub compiles: bool,
    /// A system's rows: per entity, each component's name and bytes.
    pub rows: Vec<Vec<(String, Vec<u8>)>>,
    /// A capability's invocations: its arguments, and the row of `rows` whose entity is `e`
    /// (else `e` is the number the arguments give).
    pub calls: Vec<(Value, Option<usize>)>,
    /// The components it reads, writes, gets or inserts, by name.
    pub components: Vec<String>,
}

impl Generated {
    fn new(key: String, compiles: bool) -> Generated {
        Generated {
            key,
            lines: (0, 0),
            compiles,
            rows: Vec::new(),
            calls: Vec::new(),
            components: Vec::new(),
        }
    }
}

impl Batch {
    /// The source of the function on `line`, with its seed, as a difference names it.
    pub fn describe(&self, k: usize) -> String {
        let f = &self.functions[k];
        let lines: Vec<&str> = self.source.lines().collect();
        let text = lines[f.lines.0 - 1..f.lines.1].join("\n");
        format!(
            "seed {} ({}), `{}`, main.ts lines {}–{}:\n{text}",
            self.seed, self.module, f.key, f.lines.0, f.lines.1
        )
    }

    /// The function whose text holds `line` of `main.ts`.
    pub fn at_line(&self, line: usize) -> Option<usize> {
        let mut found = None;
        for (k, f) in self.functions.iter().enumerate() {
            // Helpers sit inside no other function; a system holds no other function.
            if f.lines.0 <= line && line <= f.lines.1 {
                found = Some(k);
            }
        }
        found
    }
}

/// The field kinds of generated layouts, with a 64-bit integer left out: it reads as a BigInt.
const KINDS: &[Kind] = &[
    Kind::F64,
    Kind::F64,
    Kind::F32,
    Kind::F32,
    Kind::U32,
    Kind::I32,
    Kind::U16,
    Kind::I16,
    Kind::U8,
    Kind::I8,
    Kind::Bool,
    Kind::Entity,
];

/// Field names, some Rust keywords or names the emitter's own resemble.
const FIELDS: &[&str] = &[
    "x", "y", "v", "w", "as", "fn", "type", "match", "self", "x$", "_x", "t0", "_pad0", "len",
    "mut", "ref", "loop", "value", "crate",
];

/// Local names, some Rust keywords or names the emitter makes up.
const LOCALS: &[&str] = &[
    "t0", "__t1", "Some", "None", "Ok", "Err", "cap", "rt", "f64", "v$", "vS", "_v", "__v", "$",
    "self", "match", "fn", "loop", "mut", "type", "as", "l_x", "x", "i32", "usize",
];

/// The bytes of `x` stored in a field of `kind` as JavaScript's typed arrays store it.
fn field_bytes(kind: Kind, x: f64) -> Vec<u8> {
    fn wrap(x: f64) -> u32 {
        if x.is_finite() {
            x.trunc().rem_euclid(4294967296.0) as u32
        } else {
            0
        }
    }
    match kind {
        Kind::F64 => x.to_ne_bytes().to_vec(),
        Kind::F32 => (x as f32).to_ne_bytes().to_vec(),
        Kind::U32 | Kind::I32 => wrap(x).to_ne_bytes().to_vec(),
        Kind::U16 | Kind::I16 => (wrap(x) as u16).to_ne_bytes().to_vec(),
        Kind::U8 | Kind::I8 => vec![wrap(x) as u8],
        Kind::Bool => vec![u8::from(x != 0.0 && !x.is_nan())],
        Kind::Entity => {
            let high = wrap((x / 4294967296.0).floor());
            (u64::from(high) << 32 | u64::from(wrap(x)))
                .to_ne_bytes()
                .to_vec()
        }
        Kind::U64 | Kind::I64 => unreachable!("no 64-bit fields"),
    }
}

/// A raw value for a row's field of `kind`: an edge value, or bits no arithmetic makes (NaNs
/// with payloads, bytes a bool never holds, entities of every generation).
fn raw(rng: &mut Rng, kind: Kind) -> Vec<u8> {
    if rng.chance(15) {
        let bits = match kind {
            Kind::F64 => *rng.pick(&[
                0xfff8_0000_0000_0000_u64,
                0x7ff0_0000_0000_0001,
                0x7ff8_0000_dead_beef,
                0x8000_0000_0000_0000,
                0x0000_0000_0000_0001,
            ]),
            Kind::F32 => u64::from(*rng.pick(&[0xffc0_0000_u32, 0x7f80_0001, 0x7fc0_1234, 1])),
            Kind::Bool => *rng.pick(&[2, 255, 1]),
            Kind::Entity => *rng.pick(&[
                1 << 32 | 1,
                2 << 32 | 1,
                1 << 32,
                0,
                u64::MAX,
                5,
                0xffff_ffff_0000_0001,
            ]),
            _ => rng.bits(),
        };
        let size = kind.size() as usize;
        return bits.to_ne_bytes()[..size].to_vec();
    }
    let x = match rng.below(3) {
        0 => edge_value(rng.pick(EDGES)),
        1 => rng.below(7) as f64 - 2.0,
        _ => (rng.below(2001) as f64 - 1000.0) / 8.0,
    };
    field_bytes(kind, x)
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Ty {
    Num,
    /// A number luna knows is an `f32`.
    F32,
    Bool,
}

#[derive(Clone)]
struct Local {
    name: String,
    ty: Ty,
    mutable: bool,
}

/// A query term's view.
struct View {
    var: String,
    layout: usize,
    write: bool,
}

/// A helper the module has: its name, how many numbers it takes, whether it gives a boolean.
#[derive(Clone)]
struct Helper {
    name: String,
    params: usize,
    boolean: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum Role {
    System,
    Capability,
    Helper,
}

/// One function's body being generated.
struct Body<'g> {
    rng: &'g mut Rng,
    reached: &'g mut BTreeSet<(&'static str, usize)>,
    /// The index into [`EDGES`] the module's operators take first.
    first_edge: usize,
    layouts: &'g [Layout],
    kind: Role,
    tag: String,
    out: String,
    depth: usize,
    scopes: Vec<Vec<Local>>,
    /// Loop nesting, with the label of each labelled loop.
    loops: Vec<Option<String>>,
    /// Inside the rows loop: its index variable.
    row: Option<String>,
    views: Vec<View>,
    /// The layout `get` reads, if any.
    get: Option<usize>,
    channel: Option<usize>,
    helpers: Vec<Helper>,
    /// The interpreted function it calls as a statement, if any.
    script: Option<String>,
    /// Statements left to write.
    budget: usize,
    names: usize,
    /// Names of records narrowed so far, which no later local takes.
    records: Vec<String>,
    used_helpers: BTreeSet<String>,
    /// The variable that gathers what the statements of `heap` leave, which the function
    /// stores or returns.
    acc: Option<String>,
    /// A `return` that ends the function from anywhere in it, if it has one.
    early: Option<String>,
    /// How many constructs were written in one of several forms: the next takes the next form.
    forms: usize,
    /// It uses the temporaries `_a` and `_b`, which its first line declares.
    temps: bool,
}

impl Body<'_> {
    fn line(&mut self, text: &str) {
        let _ = writeln!(self.out, "{}{text}", "  ".repeat(self.depth));
    }

    /// The body's text, after the declaration of the temporaries it uses.
    fn text(&self) -> String {
        match self.temps {
            true => format!("      var _a, _b;\n{}", self.out),
            false => self.out.clone(),
        }
    }

    /// `undefined` as the author writes it or as esbuild does, in turn.
    fn undefined(&mut self) -> &'static str {
        self.forms += 1;
        ["undefined", "void 0"][self.forms % 2]
    }

    /// `value?.field`, defaulted with `?? or` when there is one: as the author writes it, as
    /// `tsc` writes it out for a target without the operators, or as esbuild does, in turn.
    fn chain(&mut self, value: &str, field: &str, or: Option<&str>) -> String {
        self.forms += 1;
        let form = self.forms % 3;
        self.temps |= form > 0;
        let (read, defaulted) = match form {
            0 => (format!("{value}?.{field}"), ""),
            1 => (
                format!("(_a = {value}) === null || _a === void 0 ? void 0 : _a.{field}"),
                "!== null && _b !== void 0 ? _b :",
            ),
            _ => (
                format!("(_a = {value}) == null ? void 0 : _a.{field}"),
                "!= null ? _b :",
            ),
        };
        match (or, form) {
            (None, _) => read,
            (Some(or), 0) => format!("({read} ?? {or})"),
            (Some(or), _) => format!("((_b = {read}) {defaulted} {or})"),
        }
    }

    /// `value ?? or` as the author writes it, as `tsc` writes it out or as esbuild does, in
    /// turn.
    fn coalesce(&mut self, value: &str, or: &str) -> String {
        self.forms += 1;
        let form = self.forms % 3;
        self.temps |= form > 0;
        match form {
            0 => format!("({value} ?? {or})"),
            1 => format!("((_b = {value}) !== null && _b !== void 0 ? _b : {or})"),
            _ => format!("((_b = {value}) != null ? _b : {or})"),
        }
    }

    /// The keyword of a declaration that is never assigned: `const` as the author writes it,
    /// or `var` as a tool may, in turn.
    fn constant(&mut self) -> &'static str {
        self.forms += 1;
        ["const", "var"][self.forms % 2]
    }

    fn fresh(&mut self) -> String {
        self.names += 1;
        let taken = |n: &str, scopes: &[Vec<Local>]| scopes.iter().flatten().any(|l| l.name == n);
        if self.rng.chance(30) {
            let n = self.rng.pick(LOCALS).to_string();
            let reserved = ["i", "chunk", "cx", "a", "b", "e"];
            if !taken(&n, &self.scopes)
                && !reserved.contains(&n.as_str())
                && !self.records.contains(&n)
            {
                return n;
            }
        }
        format!("n{}", self.names)
    }

    fn locals(&self, ty: Ty) -> Vec<Local> {
        let mut out: Vec<Local> = Vec::new();
        for l in self.scopes.iter().flatten() {
            let ok = match ty {
                Ty::Num => l.ty != Ty::Bool,
                t => l.ty == t,
            };
            // An inner declaration shadows an outer one of the same name.
            out.retain(|o| o.name != l.name);
            if ok {
                out.push(l.clone());
            }
        }
        out
    }

    fn declare(&mut self, name: String, ty: Ty, mutable: bool) {
        self.scopes
            .last_mut()
            .expect("a scope")
            .push(Local { name, ty, mutable });
    }

    /// An edge literal as an operand of `op`: the first `op` has not taken yet from the
    /// module's first edge on (consecutive seeds start apart, so a few modules take every
    /// edge), or any once it has taken all.
    fn edge(&mut self, op: &'static str) -> String {
        let k = (0..EDGES.len())
            .map(|j| (self.first_edge + j) % EDGES.len())
            .find(|&k| !self.reached.contains(&(op, k)))
            .unwrap_or_else(|| self.rng.below(EDGES.len()));
        self.reached.insert((op, k));
        let t = EDGES[k];
        if t.starts_with('-') {
            format!("({t})")
        } else {
            t.to_string()
        }
    }

    /// How many edge values `op` took in this module.
    fn taken(&self, op: &'static str) -> usize {
        self.reached.range((op, 0)..(op, EDGES.len())).count()
    }

    /// One of `ops`: of three picked at random, the one that took the fewest edge values, so
    /// rare operators take them too.
    fn least(&mut self, ops: &[&'static str]) -> &'static str {
        let picks = [
            *self.rng.pick(ops),
            *self.rng.pick(ops),
            *self.rng.pick(ops),
        ];
        picks
            .into_iter()
            .min_by_key(|op| self.taken(op))
            .expect("three picks")
    }

    /// A number operand of `op`: often an edge literal, mostly while `op` took few.
    fn operand(&mut self, op: &'static str, d: u32) -> String {
        let percent = if self.taken(op) < 6 { 80 } else { 30 };
        if self.rng.chance(percent) {
            self.edge(op)
        } else {
            self.num(d)
        }
    }

    /// The fields of `layout` of type `ty` (a number field for `Num`), as (index, element
    /// count).
    fn fields(&self, layout: usize, ty: Ty) -> Vec<(usize, u32)> {
        (self.layouts[layout].fields.iter().enumerate())
            .filter(|(_, f)| match ty {
                Ty::Bool => f.kind == Kind::Bool,
                Ty::F32 => f.kind == Kind::F32,
                Ty::Num => f.kind != Kind::Bool,
            })
            .map(|(k, f)| (k, f.count))
            .collect()
    }

    /// A column read of type `ty` in the rows loop.
    fn column(&mut self, ty: Ty) -> Option<String> {
        let row = self.row.clone()?;
        let mut options = Vec::new();
        for (v, view) in self.views.iter().enumerate() {
            for (k, count) in self.fields(view.layout, ty) {
                options.push((v, k, count));
            }
        }
        if options.is_empty() {
            return None;
        }
        let (v, k, count) = *self.rng.pick(&options);
        let view = &self.views[v];
        let f = &self.layouts[view.layout].fields[k];
        Some(if count == 1 {
            format!("{}.{}({row})", view.var, f.name)
        } else {
            let e = self.rng.below(count as usize);
            format!("{}.{}({row}, {e})", view.var, f.name)
        })
    }

    /// An entity: the row's, the argument, a small number, or (rarely, as they fault) a number
    /// near one or any number.
    fn entity(&mut self) -> String {
        let base = match (&self.row, self.kind) {
            (Some(r), _) => format!("chunk.entity({r})"),
            (None, Role::Capability) => "e".into(),
            (None, _) if self.rng.chance(3) => return self.num(1),
            // Generation 1, a small index.
            (None, _) => return format!("{}", (1u64 << 32) + self.rng.below(8) as u64),
        };
        if self.rng.chance(1) {
            let near = self.edge("+");
            format!("({base} + {near})")
        } else {
            base
        }
    }

    /// `chunk.get(e, G)` or `cx.registry.get(e, G)`.
    fn get_call(&mut self) -> Option<String> {
        let g = self.get?;
        let e = self.entity();
        let name = layout_const(&self.layouts[g]);
        Some(match self.kind {
            Role::Capability => format!("cx.registry.get({e}, {name})"),
            _ => format!("chunk.get({e}, {name})"),
        })
    }

    fn num(&mut self, d: u32) -> String {
        if d == 0 || self.rng.chance(25) {
            return self.num_leaf();
        }
        let d = d - 1;
        match self.rng.below(13) {
            0 | 1 => {
                let op = self.least(&[
                    "+", "-", "*", "/", "%", "**", "|", "&", "^", "<<", ">>", ">>>",
                ]);
                let a = self.operand(op, d);
                let b = self.operand(op, d);
                format!("({a} {op} {b})")
            }
            2 => {
                let op = self.least(&["unary -", "unary +", "~"]);
                let text = op.trim_start_matches("unary ");
                let a = self.operand(op, d);
                format!("({text}({a}))")
            }
            3 | 4 | 12 => self.math(d),
            5 => {
                let c = self.boolean(d);
                let a = self.operand("?:", d);
                let b = self.operand("?:", d);
                format!("({c} ? {a} : {b})")
            }
            6 => {
                let op = *self.rng.pick(&["&&", "||"]);
                let a = self.operand(op, d);
                let b = self.operand(op, d);
                format!("({a} {op} {b})")
            }
            7 => match self.get_call() {
                Some(get) => {
                    let g = self.get.expect("a layout to get");
                    let fs = self.fields(g, Ty::Num);
                    let Some(&(k, 1)) = fs.first() else {
                        return self.num_leaf();
                    };
                    let name = self.layouts[g].fields[k].name.clone();
                    let or = self.operand("??", d);
                    self.chain(&get, &name, Some(&or))
                }
                None => self.num_leaf(),
            },
            8 => self
                .helper_call(false, d)
                .unwrap_or_else(|| self.num_leaf()),
            9 => {
                // f32 arithmetic: `Math.fround(a op b)` of f32 operands.
                let a = self.f32_operand();
                let b = self.f32_operand();
                let op = *self.rng.pick(&["+", "-", "*", "/"]);
                format!("Math.fround({a} {op} {b})")
            }
            _ => self.num_leaf(),
        }
    }

    /// An `f32` value: an f32 column or local, or a rounded number.
    fn f32_operand(&mut self) -> String {
        let locals = self.locals(Ty::F32);
        if !locals.is_empty() && self.rng.chance(50) {
            return self.rng.pick(&locals).name.clone();
        }
        if let Some(c) = self.column(Ty::F32).filter(|_| self.rng.chance(70)) {
            return c;
        }
        let x = self.operand("Math.fround", 1);
        format!("Math.fround({x})")
    }

    fn math(&mut self, d: u32) -> String {
        match self.rng.below(10) {
            0..=5 => {
                let op = self.least(ONE);
                let a = self.operand(op, d);
                format!("{op}({a})")
            }
            6 | 7 => {
                let op = self.least(TWO);
                let a = self.operand(op, d);
                let b = self.operand(op, d);
                format!("{op}({a}, {b})")
            }
            _ => {
                let op = self.least(&["Math.min", "Math.max"]);
                let n = self.rng.below(4);
                let args: Vec<String> = (0..n).map(|_| self.operand(op, d)).collect();
                format!("{op}({})", args.join(", "))
            }
        }
    }

    fn num_leaf(&mut self) -> String {
        for _ in 0..4 {
            let pick = self.rng.below(10);
            let s = match pick {
                0 | 1 => Some(self.edge_or_small()),
                2..=4 => {
                    let ls = self.locals(Ty::Num);
                    (!ls.is_empty()).then(|| self.rng.pick(&ls).name.clone())
                }
                5 | 6 => self.column(Ty::Num),
                7 => match (&self.row, self.kind) {
                    (Some(r), _) if self.rng.chance(50) => Some(format!("chunk.entity({r})")),
                    (_, Role::System) => Some(
                        self.rng
                            .pick(&["chunk.dt", "chunk.step", "chunk.len"])
                            .to_string(),
                    ),
                    (_, Role::Capability) => Some(self.rng.pick(&["a", "b", "e"]).to_string()),
                    _ => None,
                },
                8 => Some(
                    self.rng
                        .pick(&[
                            "Math.PI",
                            "Math.E",
                            "Math.LN2",
                            "Math.SQRT1_2",
                            "Number.MAX_SAFE_INTEGER",
                            "Number.MIN_SAFE_INTEGER",
                            "Number.EPSILON",
                            "Number.MAX_VALUE",
                            "Number.MIN_VALUE",
                            "Number.POSITIVE_INFINITY",
                            "Number.NEGATIVE_INFINITY",
                            "Number.NaN",
                        ])
                        .to_string(),
                ),
                _ => match self.kind {
                    Role::Capability => Some(self.rng.pick(&["a", "b"]).to_string()),
                    _ => None,
                },
            };
            if let Some(s) = s {
                return s;
            }
        }
        self.edge_or_small()
    }

    fn edge_or_small(&mut self) -> String {
        if self.rng.chance(40) {
            let k = self.rng.below(EDGES.len());
            let t = EDGES[k];
            return if t.starts_with('-') {
                format!("({t})")
            } else {
                t.to_string()
            };
        }
        match self.rng.below(3) {
            0 => (self.rng.below(9)).to_string(),
            1 => format!("{}.{}", self.rng.below(100), self.rng.below(1000)),
            _ => format!("(-{})", self.rng.below(300)),
        }
    }

    fn boolean(&mut self, d: u32) -> String {
        if d == 0 || self.rng.chance(20) {
            return self.bool_leaf();
        }
        let d = d - 1;
        match self.rng.below(9) {
            0..=2 => {
                let op = self.least(&["<", "<=", ">", ">=", "==", "!=", "===", "!=="]);
                let a = self.operand(op, d);
                let b = self.operand(op, d);
                format!("({a} {op} {b})")
            }
            3 => {
                let a = self.operand("!", d);
                format!("(!{a})")
            }
            4 => {
                let a = self.boolean(d);
                format!("(!{a})")
            }
            5 => {
                let op = *self.rng.pick(&["&&", "||", "===", "!=="]);
                let a = self.boolean(d);
                let b = self.boolean(d);
                format!("({a} {op} {b})")
            }
            6 => {
                let a = self.operand("Number.isInteger", d);
                format!("Number.isInteger({a})")
            }
            7 => {
                let c = self.boolean(d);
                let a = self.boolean(d);
                let b = self.boolean(d);
                format!("({c} ? {a} : {b})")
            }
            _ => match self.get_call() {
                Some(g) if self.rng.chance(50) => format!("({g} === {})", self.undefined()),
                Some(g) => format!("({g} !== {})", self.undefined()),
                None => self
                    .helper_call(true, d)
                    .unwrap_or_else(|| self.bool_leaf()),
            },
        }
    }

    fn bool_leaf(&mut self) -> String {
        if self.rng.chance(50) {
            let ls = self.locals(Ty::Bool);
            if !ls.is_empty() {
                return self.rng.pick(&ls).name.clone();
            }
        }
        if self.rng.chance(50)
            && let Some(c) = self.column(Ty::Bool)
        {
            return c;
        }
        self.rng.pick(&["true", "false"]).to_string()
    }

    /// A call of a helper that gives a boolean (`boolean`) or a number.
    fn helper_call(&mut self, boolean: bool, d: u32) -> Option<String> {
        let hs: Vec<Helper> = (self.helpers.iter())
            .filter(|h| h.boolean == boolean)
            .cloned()
            .collect();
        if hs.is_empty() {
            return None;
        }
        let h = self.rng.pick(&hs).clone();
        let args: Vec<String> = (0..h.params).map(|_| self.operand("argument", d)).collect();
        self.used_helpers.insert(h.name.clone());
        Some(format!("{}({})", h.name, args.join(", ")))
    }

    // ---- statements ----

    /// `n` statements in a block of their own.
    fn block(&mut self, n: usize) {
        self.scopes.push(Vec::new());
        self.stmts(n);
        self.scopes.pop();
    }

    /// `n` statements in the current block.
    fn stmts(&mut self, n: usize) {
        for _ in 0..n {
            if self.budget == 0 {
                break;
            }
            self.budget -= 1;
            self.stmt();
        }
    }

    fn exit(&mut self) -> String {
        // A statement that leaves: out of a loop, the function, or (less often, as every throw
        // costs a run) with a throw.
        let mut options = vec!["throw"];
        if self.rng.chance(70) {
            options.clear();
        }
        if !self.loops.is_empty() {
            options.extend(["continue", "break"]);
        }
        if self.kind == Role::System {
            options.push("return");
        }
        if options.is_empty() {
            options.push("throw");
        }
        match *self.rng.pick(&options) {
            "throw" => self.throw_text(),
            s => format!("{s};"),
        }
    }

    fn throw_text(&mut self) -> String {
        let x = self.operand("message", 1);
        let b = self.bool_leaf();
        let tag = self.tag.clone();
        match self.kind {
            Role::Capability if self.rng.chance(50) => {
                let code = self
                    .rng
                    .pick(&["INVALID", "NOT_FOUND", "FAILED", "CONFLICT"]);
                format!("throw new Status(\"{code}\", `{tag} ${{{x}}} ${{{b}}}`);")
            }
            _ => {
                let class = self.rng.pick(&["Error", "RangeError", "TypeError"]);
                format!("throw new {class}(`{tag} says ${{{x}}}, ${{{b}}}`);")
            }
        }
    }

    fn stmt(&mut self) {
        let in_loop = !self.loops.is_empty();
        match self.rng.below(27) {
            24..=26 => self.heap(),
            0..=3 => {
                let ty = if self.rng.chance(25) {
                    Ty::Bool
                } else if self.rng.chance(15) {
                    Ty::F32
                } else {
                    Ty::Num
                };
                let mutable = ty != Ty::F32 && self.rng.chance(50);
                let name = self.fresh();
                let v = match ty {
                    Ty::Bool => self.boolean(3),
                    Ty::F32 => self.f32_operand(),
                    Ty::Num => self.num(3),
                };
                // A name no other declaration of the function takes is a `var` in turn.
                let var = name == format!("n{}", self.names) && self.names.is_multiple_of(3);
                let kw = match (var, mutable) {
                    (true, _) => "var",
                    (false, true) => "let",
                    (false, false) => "const",
                };
                self.line(&format!("{kw} {name} = {v};"));
                self.declare(name, ty, mutable);
            }
            4..=6 | 22 => {
                let ls: Vec<Local> = (self.scopes.iter().flatten())
                    .filter(|l| l.mutable)
                    .cloned()
                    .collect();
                // Only the innermost of a name is visible.
                let ls: Vec<Local> = ls
                    .into_iter()
                    .filter(|l| {
                        let last = (self.scopes.iter().flatten()).rfind(|o| o.name == l.name);
                        last.is_some_and(|o| o.mutable)
                    })
                    .collect();
                if ls.is_empty() {
                    let name = self.fresh();
                    let v = self.num(2);
                    self.line(&format!("let {name} = {v};"));
                    self.declare(name, Ty::Num, true);
                    return;
                }
                let l = self.rng.pick(&ls).clone();
                if l.ty == Ty::Bool {
                    let v = self.boolean(2);
                    self.line(&format!("{} = {v};", l.name));
                    return;
                }
                let op = match self.rng.below(10) {
                    0 => "=",
                    1 => *self.rng.pick(&["++", "--"]),
                    _ => self.least(COMPOUND),
                };
                match op {
                    "++" | "--" => self.line(&format!("{}{op};", l.name)),
                    "=" => {
                        let v = self.num(2);
                        self.line(&format!("{} = {v};", l.name));
                    }
                    // A compound assignment is rarer than other operators: one to three in a
                    // row, each often of an edge value.
                    _ => {
                        for _ in 0..1 + self.rng.below(3) {
                            let v = if self.rng.chance(40) {
                                self.num(2)
                            } else {
                                self.edge(op)
                            };
                            self.line(&format!("{} {op} {v};", l.name));
                        }
                    }
                }
            }
            7..=9 => {
                let c = self.boolean(3);
                self.line(&format!("if ({c}) {{"));
                self.nest(2);
                if self.rng.chance(40) {
                    self.line("} else {");
                    self.nest(2);
                }
                self.line("}");
            }
            10 => self.counted_loop(),
            11 if in_loop => {
                let c = self.boolean(2);
                let what = if self.rng.chance(50) {
                    "continue"
                } else {
                    "break"
                };
                // A labelled loop is left by its label sometimes.
                let label = self.loops.iter().rev().find_map(|l| l.clone());
                match label.filter(|_| self.rng.chance(40)) {
                    Some(l) => self.line(&format!("if ({c}) {what} {l};")),
                    None => self.line(&format!("if ({c}) {what};")),
                }
            }
            // A helper's throw faults its callers, which are only found by running them alone.
            12 if self
                .rng
                .chance(if self.kind == Role::Helper { 5 } else { 50 }) =>
            {
                let c = self.boolean(2);
                let t = self.throw_text();
                self.line(&format!("if ({c}) {t}"));
            }
            13..=15 if self.row.is_some() => self.store(),
            16 if self.channel.is_some() => self.send(),
            17 if self.get.is_some() => self.narrow(),
            18 if self.get.is_some() && self.kind != Role::Helper => self.command(),
            19 if self.script.is_some() => {
                let s = self.script.clone().expect("an interpreted function");
                // A large number makes it throw.
                let x = if self.rng.chance(70) {
                    self.rng.below(6).to_string()
                } else {
                    self.operand("argument", 2)
                };
                self.line(&format!("{s}({x});"));
            }
            20 => {
                let boolean = self.rng.chance(30);
                if let Some(c) = self.helper_call(boolean, 2) {
                    self.line(&format!("{c};"));
                }
            }
            21 if self.kind == Role::System && self.rng.chance(30) => {
                let c = self.boolean(2);
                self.line(&format!("if ({c}) return;"));
            }
            _ => {
                let name = self.fresh();
                let v = self.num(2);
                self.line(&format!("const {name} = {v};"));
                self.declare(name, Ty::Num, false);
            }
        }
    }

    /// Statements over an array, a map, records that share an object or a `try`, which leave
    /// a number in a new variable the statements after them read and assign.
    fn heap(&mut self) {
        let n = self.fresh();
        let init = self.num(1);
        self.line(&format!("let {n} = {init};"));
        match self.rng.below(5) {
            0 => self.array(&n),
            1 => self.map(&n),
            2 => self.objects(&n),
            3 if self.kind == Role::System && self.channel.is_some() => self.events(&n),
            _ => self.attempt(&n),
        }
        // Gathered into a number below 2^20, whatever was left: a NaN or an infinity too.
        if let Some(acc) = self.acc.clone() {
            self.line(&format!(
                "{acc} = ({acc} * 31 + ({n} > -1e9 && {n} < 1e9 ? {n} : {n} === {n} ? 3 : 7)) % 1048573;"
            ));
        }
        self.declare(n, Ty::Num, true);
    }

    /// Stores what `heap`'s statements gathered in the row's widest written number.
    fn observe(&mut self) {
        let (Some(row), Some(acc)) = (self.row.clone(), self.acc.clone()) else {
            return;
        };
        let mut options = Vec::new();
        for view in self.views.iter().filter(|v| v.write) {
            for f in &self.layouts[view.layout].fields {
                if f.kind != Kind::Bool {
                    options.push((f.kind.size(), view.var.clone(), f.name.clone(), f.count));
                }
            }
        }
        if let Some((_, var, name, count)) = options.into_iter().max() {
            let at = if count == 1 { "" } else { ", 0" };
            self.line(&format!("{var}.{}({row}{at}, {acc});", setter(&name)));
        }
    }

    /// An index or a bound: small, often negative or past the end, sometimes an edge value.
    fn index(&mut self) -> String {
        if self.rng.chance(15) {
            return self.edge_or_small();
        }
        match self.rng.below(9) {
            k @ 0..=2 => format!("(-{})", k + 1),
            k => (k - 3).to_string(),
        }
    }

    /// The events the system's own channel holds from a cursor on: those its earlier steps
    /// sent.
    fn events(&mut self, n: &str) {
        let ch = self.channel.expect("a channel");
        let name = layout_const(&self.layouts[ch]);
        // A cursor that is no whole number from 0 up fails the read, now and then.
        let cursor = match self.rng.below(40) {
            0 => "1.5".to_string(),
            1 => "(-1)".to_string(),
            k => (k % 4).to_string(),
        };
        self.line(&format!("const {n}_ev = chunk.events({name}, {cursor});"));
        let fields = self.layouts[ch].fields.clone();
        let mut reads = String::new();
        // The events' own `len` hides a field of that name.
        for f in fields.iter().filter(|f| f.name != "len") {
            let at = if f.count == 1 { "" } else { ", 1" };
            let read = format!("{n}_ev.{}({n}_i{at})", f.name);
            let _ = match f.kind {
                Kind::Bool => write!(reads, " + ({read} ? 1 : 0)"),
                _ => write!(reads, " + {read}"),
            };
        }
        self.line(&format!(
            "for (let {n}_i = 0; {n}_i < {n}_ev.len; {n}_i++) {{"
        ));
        self.line(&format!(
            "  {n} = {n} * 0.5 + {n}_ev.seq({n}_i) + {n}_ev.step({n}_i) + ({n}_ev.resimulating({n}_i) ? 1 : 0){reads};"
        ));
        self.line("}");
        self.line(&format!("{n} += {n}_ev.len + {n}_ev.next;"));
    }

    fn array(&mut self, n: &str) {
        // Half the elements are literals, which the searches below look for.
        let mut literals = Vec::new();
        let mut items = Vec::new();
        for _ in 0..1 + self.rng.below(4) {
            if self.rng.chance(50) {
                literals.push(self.edge_or_small());
                items.extend(literals.last().cloned());
            } else {
                items.push(self.num(1));
            }
        }
        // An array filled with what a push gives: no length, no push.
        if self.rng.chance(15) {
            let len = *self.rng.pick(&["(-1)", "2.5", "0", "3"]);
            self.line(&format!("const {n}_w = [0];"));
            self.line("try {");
            self.line(&format!(
                "  {n} += new Array({len}).fill({n}_w.push(1)).length;"
            ));
            self.line(&format!("}} catch {{ {n} -= 1; }}"));
            self.line(&format!("{n} += {n}_w.length * 7;"));
        }
        // An array of one value some elements long; a length that is no array length throws.
        if self.rng.chance(25) {
            let len = match self.rng.below(30) {
                0 => "(-1)".to_string(),
                1 => "2.5".to_string(),
                k => (k % 6).to_string(),
            };
            literals.truncate(1);
            literals.extend(literals.is_empty().then(|| self.edge_or_small()));
            let fill = &literals[0];
            let kw = self.constant();
            self.line(&format!("{kw} {n}_a = new Array({len}).fill({fill});"));
        } else {
            let kw = self.constant();
            self.line(&format!("{kw} {n}_a = [{}];", items.join(", ")));
        }
        for j in 0..1 + self.rng.below(5) {
            let value = |b: &mut Self| match literals.is_empty() || b.rng.chance(40) {
                true => b.edge_or_small(),
                false => b.rng.pick(&literals).clone(),
            };
            let (x, y) = (value(self), value(self));
            let (from, to) = (self.index(), self.index());
            let text = match self.rng.below(10) {
                0 => {
                    let v = self.num(1);
                    format!("{n} += {n}_a.push({v});")
                }
                1 => {
                    let v = self.coalesce(&format!("{n}_a.pop()"), &x);
                    format!("{n} += {v};")
                }
                2 => format!("if ({n} < {n}_a.length) {n}_a[{n}] = {x};"),
                3 => {
                    let to = if self.rng.chance(70) {
                        format!(", {to}")
                    } else {
                        String::new()
                    };
                    self.line(&format!("const {n}_s{j} = {n}_a.slice({from}{to});"));
                    let v = self.coalesce(&format!("{n}_s{j}[0]"), &x);
                    format!("{n} += {n}_s{j}.length + {v};")
                }
                4 => {
                    let more = match self.rng.below(3) {
                        0 => String::new(),
                        1 => format!(", {to}"),
                        _ => format!(", {to}, {x}, {y}"),
                    };
                    self.line(&format!("const {n}_r{j} = {n}_a.splice({from}{more});"));
                    let v = self.coalesce(&format!("{n}_r{j}[0]"), "0.25");
                    format!("{n} += {n}_r{j}.length * 3 + {v};")
                }
                5 => format!("{n}_a.fill({x}, {from}, {to});"),
                6 => format!(
                    "{n} += {n}_a.indexOf({x}, {from}) + ({n}_a.includes({y}) ? 1 : 0) + {n}_a.indexOf({y});"
                ),
                7 => {
                    let v = self.coalesce(&format!("{n}_a[{from}]"), &x);
                    format!("{n} += {v};")
                }
                8 => format!("{n} += {n}_a.includes({x}, {from}) ? 2 : 0;"),
                _ => format!("for (const {n}_v of {n}_a) {n} = {n} * 0.5 + {n}_v;"),
            };
            self.line(&text);
        }
        self.line(&format!(
            "for (const {n}_v of {n}_a) {n} = {n} * 0.5 + {n}_v;"
        ));
        self.line(&format!("{n} += {n}_a.length;"));
    }

    fn map(&mut self, n: &str) {
        let keys: Vec<String> = (0..2 + self.rng.below(3))
            .map(|_| self.edge_or_small())
            .collect();
        let kw = self.constant();
        self.line(&format!("{kw} {n}_m = new Map<number, number>();"));
        let v = self.num(1);
        self.line(&format!("{n}_m.set({}, {v});", keys[0]));
        for _ in 0..2 + self.rng.below(5) {
            let k = self.rng.pick(&keys).clone();
            let text = match self.rng.below(7) {
                0..=2 => {
                    let v = self.num(1);
                    format!("{n}_m.set({k}, {v});")
                }
                3 => format!("if ({n}_m.delete({k})) {n} += 1;"),
                4 => {
                    let x = self.edge_or_small();
                    let v = self.coalesce(&format!("{n}_m.get({k})"), &x);
                    format!("{n} += {v};")
                }
                5 => format!("{n} += {n}_m.size;"),
                _ => format!("if ({n}_m.has({k})) {n} += {n}_m.size;"),
            };
            self.line(&text);
        }
        // Walked in the order the keys were first set; a key deleted on the way is skipped.
        self.line(&format!("for (const [{n}_k, {n}_v] of {n}_m) {{"));
        self.line(&format!(
            "  {n} = {n} * 0.5 + ({n}_k === {n}_k ? {n}_k : 7) + {n}_v;"
        ));
        if self.rng.chance(35) {
            self.walk_attempt(n);
        }
        if self.rng.chance(60) {
            let gone = self.rng.pick(&keys).clone();
            self.line(&format!("  {n}_m.delete({gone});"));
        }
        self.line("}");
        self.line(&format!("{n} += {n}_m.size;"));
    }

    /// In a map's walk: a `try` left by a `return` or a caught throw, whose `finally` at times
    /// goes on with the walk or leaves it instead.
    fn walk_attempt(&mut self, n: &str) {
        let c = self.boolean(1);
        let early = self.early.clone().filter(|_| self.rng.chance(70));
        let exit = early.clone().unwrap_or_else(|| self.throw_text());
        self.line("  try {");
        self.line(&format!("    if ({c}) {exit}"));
        self.line(&format!("    {n} += 1;"));
        // A helper's fault faults its callers, so what a helper's `try` throws it catches.
        if early.is_none() || self.rng.chance(50) {
            self.line("  } catch {");
            self.line(&format!("    {n} -= 3;"));
            if let Some(r) = self.early.clone().filter(|_| self.rng.chance(40)) {
                let c = self.boolean(1);
                self.line(&format!("    if ({c}) {r}"));
            }
        }
        self.line("  } finally {");
        let then = *self.rng.pick(&["continue;", "break;", "", ""]);
        self.line(&format!("    {n} += 0.25; {then}"));
        self.line("  }");
    }

    fn objects(&mut self, n: &str) {
        let v: Vec<String> = (0..6).map(|_| self.num(1)).collect();
        let op = *self.rng.pick(&["+=", "-=", "*=", "="]);
        let kw = self.constant();
        self.line(&format!("{kw} {n}_o = {{ a: {}, b: {} }};", v[0], v[1]));
        // Another name for the one object, and a copy of it.
        self.line(&format!("const {n}_p = {n}_o;"));
        self.line(&format!("{n}_p.a {op} {};", v[2]));
        self.line(&format!("const {n}_q = {{ ...{n}_o, b: {} }};", v[3]));
        self.line(&format!("{n}_o.b++;"));
        self.line(&format!("{n}_q.a -= {};", v[4]));
        self.line(&format!(
            "const {n}_m = new Map<number, {{ a: number; b: number }}>();"
        ));
        self.line(&format!("{n}_m.set(1, {n}_o);"));
        self.line(&format!("{n}_m.set(2, {n}_q);"));
        let key = self.rng.below(4);
        let g = self.coalesce(&format!("{n}_m.get({key})"), &format!("{n}_p"));
        self.line(&format!("const {n}_g = {g};"));
        self.line(&format!("{n}_g.a += {};", v[5]));
        self.line(&format!("const {n}_l = [{n}_q, {n}_o, {n}_q];"));
        self.line(&format!("for (const {n}_e of {n}_l) {n}_e.b *= 2;"));
        self.line(&format!(
            "{n} += {n}_o.a + {n}_o.b * 3 + {n}_q.a * 5 + {n}_q.b * 7 + {n}_p.a;"
        ));
    }

    fn attempt(&mut self, n: &str) {
        let x = self.num(1);
        let c = self.boolean(1);
        let throws = self.throw_text();
        self.line("try {");
        self.line(&format!("  {n} += {x};"));
        self.line(&format!("  if ({c}) {throws}"));
        self.line(&format!("  {n} *= 2;"));
        if self.kind == Role::System && self.rng.chance(15) {
            let c = self.boolean(1);
            self.line(&format!("  if ({c}) return;"));
        }
        // A helper's fault faults its callers, so what a helper's `try` throws it catches.
        let caught = self.kind == Role::Helper || self.rng.chance(85);
        if caught {
            if self.kind != Role::Helper && self.rng.chance(40) {
                self.line(&format!("}} catch ({n}_e) {{"));
                self.line(&format!("  {n} -= 3;"));
                if self.rng.chance(40) {
                    let c = self.boolean(1);
                    self.line(&format!("  if ({c}) throw {n}_e;"));
                }
            } else {
                self.line("} catch {");
                self.line(&format!("  {n} -= 3;"));
            }
        }
        if !caught || self.rng.chance(60) {
            self.line("} finally {");
            // In a loop, at times a `finally` that leaves for whatever was on its way out.
            if !self.loops.is_empty() && self.rng.chance(20) {
                self.line(&format!("  {n} += 0.5; continue;"));
            } else {
                self.line(&format!("  {n} += 0.5;"));
            }
        }
        self.line("}");
    }

    /// A function's last statement, `ret`: at times in a `try` that always leaves, by `ret`
    /// or by `other` from its `catch`.
    fn leave(&mut self, ret: &str, other: &str) {
        if !self.rng.chance(30) {
            self.line(ret);
            return;
        }
        let c = self.boolean(1);
        let throws = self.throw_text();
        self.line("try {");
        self.line(&format!("  if ({c}) {throws}"));
        self.line(&format!("  {ret}"));
        // A helper's fault faults its callers, so what a helper's `try` throws it catches.
        let caught = self.kind == Role::Helper || self.rng.chance(70);
        let caught = if caught {
            format!("}} catch {{ {other} }}")
        } else {
            "}".into()
        };
        if caught == "}" || self.rng.chance(30) {
            let acc = self.acc.clone().expect("a function that returns gathers");
            self.line(&format!("{caught} finally {{ {acc} += 0.5; }}"));
        } else {
            self.line(&caught);
        }
    }

    fn nest(&mut self, n: usize) {
        self.depth += 1;
        let n = 1 + self.rng.below(n);
        self.block(n);
        self.depth -= 1;
    }

    /// A `for`, `while` or `do` loop of a few rounds, its counter never assigned in its body.
    fn counted_loop(&mut self) {
        if self.loops.len() >= 2 {
            return;
        }
        let k = self.rng.below(4);
        let j = self.fresh();
        let label = self.rng.chance(25).then(|| format!("L{}", self.names));
        let prefix = label.as_ref().map_or(String::new(), |l| format!("{l}: "));
        self.scopes.push(vec![Local {
            name: j.clone(),
            ty: Ty::Num,
            mutable: false,
        }]);
        self.loops.push(label);
        match self.rng.below(3) {
            0 => {
                self.line(&format!("{prefix}for (let {j} = 0; {j} < {k}; {j}++) {{"));
                self.nest(3);
                self.line("}");
            }
            // The counter in a block of its own, so a later declaration may take its name.
            1 => {
                self.line(&format!("{{ let {j} = 0;"));
                self.line(&format!("{prefix}while ({j} < {k}) {{"));
                self.depth += 1;
                self.line(&format!("{j}++;"));
                self.depth -= 1;
                self.nest(3);
                self.line("} }");
            }
            _ => {
                let c = self.boolean(1);
                self.line(&format!("{{ let {j} = 0;"));
                self.line(&format!("{prefix}do {{"));
                self.depth += 1;
                self.line(&format!("{j}++;"));
                self.depth -= 1;
                self.nest(3);
                self.line(&format!("}} while ({j} < {k} && {c}); }}"));
            }
        }
        self.loops.pop();
        self.scopes.pop();
    }

    fn store(&mut self) {
        let Some(row) = self.row.clone() else { return };
        let mut options = Vec::new();
        for (v, view) in self.views.iter().enumerate() {
            if view.write {
                for (k, f) in self.layouts[view.layout].fields.iter().enumerate() {
                    options.push((v, k, f.count, f.kind));
                }
            }
        }
        if options.is_empty() {
            return;
        }
        let (v, k, count, kind) = *self.rng.pick(&options);
        let op: &'static str = match kind {
            Kind::U8 => "store u8",
            Kind::I8 => "store i8",
            Kind::U16 => "store u16",
            Kind::I16 => "store i16",
            Kind::U32 => "store u32",
            Kind::I32 => "store i32",
            Kind::F32 => "store f32",
            Kind::F64 => "store f64",
            Kind::Bool => "store bool",
            _ => "store entity",
        };
        let value = if kind == Kind::Bool && self.taken(op) >= 6 && self.rng.chance(60) {
            self.boolean(2)
        } else {
            self.operand(op, 3)
        };
        let view = &self.views[v];
        let name = &self.layouts[view.layout].fields[k].name;
        let set = setter(name);
        let at = if count == 1 {
            String::new()
        } else {
            format!(", {}", self.rng.below(count as usize))
        };
        let text = format!("{}.{set}({row}{at}, {value});", view.var);
        self.line(&text);
    }

    /// The fields of a record literal of `layout`.
    fn record(&mut self, layout: usize) -> String {
        let fields = self.layouts[layout].fields.clone();
        let mut parts = Vec::new();
        for f in fields {
            if self.rng.chance(25) {
                continue;
            }
            let one = |b: &mut Self| match f.kind {
                Kind::Bool if b.rng.chance(50) => b.boolean(2),
                _ => b.num(2),
            };
            let v = if f.count == 1 {
                one(self)
            } else {
                let vs: Vec<String> = (0..f.count).map(|_| one(self)).collect();
                format!("[{}]", vs.join(", "))
            };
            parts.push(format!("{}: {v}", f.name));
        }
        format!("{{ {} }}", parts.join(", "))
    }

    fn send(&mut self) {
        let ch = self.channel.expect("a channel");
        let r = self.record(ch);
        let to = match self.kind {
            Role::Capability => "cx",
            _ => "chunk",
        };
        let name = layout_const(&self.layouts[ch]);
        self.line(&format!("{to}.send({name}, {r});"));
    }

    /// `const g = get(…); if (!g) <leave>` and its kin: `g` narrowed to its record or field.
    fn narrow(&mut self) {
        let Some(get) = self.get_call() else { return };
        let g = self.get.expect("a layout to get");
        let name = self.fresh();
        let exit = self.exit();
        let field = if self.rng.chance(60) {
            let fs = self.layouts[g].fields.clone();
            fs.iter()
                .filter(|f| f.count == 1)
                .map(|f| (f.name.clone(), f.kind))
                .nth(self.rng.below(fs.len().max(1)))
        } else {
            None
        };
        let test = match self.rng.below(3) {
            0 => format!("!{name}"),
            1 => format!("{name} === {}", self.undefined()),
            _ => format!("{name} == null"),
        };
        match field {
            Some((f, kind)) => {
                let read = self.chain(&get, &f, None);
                self.line(&format!("const {name} = {read};"));
                self.line(&format!("if ({test}) {exit}"));
                let ty = if kind == Kind::Bool {
                    Ty::Bool
                } else {
                    Ty::Num
                };
                self.declare(name, ty, false);
            }
            None => {
                self.line(&format!("const {name} = {get};"));
                self.line(&format!("if ({test}) {exit}"));
                self.records.push(name.clone());
                // Its fields, read once each into locals.
                let fs = self.layouts[g].fields.clone();
                for f in fs.iter().filter(|f| f.count == 1) {
                    if self.rng.chance(50) {
                        let local = self.fresh();
                        self.line(&format!("const {local} = {name}.{};", f.name));
                        let ty = if f.kind == Kind::Bool {
                            Ty::Bool
                        } else {
                            Ty::Num
                        };
                        self.declare(local, ty, false);
                    }
                }
            }
        }
    }

    fn command(&mut self) {
        let g = self.get.expect("a layout to get");
        let name = layout_const(&self.layouts[g]);
        let cmds = match self.kind {
            Role::Capability => "cx.commands",
            _ => "chunk.commands",
        };
        let e = self.entity();
        // A system despawns or detaches only what its declaration lets it touch.
        let most = if self.kind == Role::Capability { 6 } else { 4 };
        match self.rng.below(most) {
            0..=2 => {
                let r = self.record(g);
                self.line(&format!("{cmds}.insert({e}, {name}, {r});"));
            }
            3 => self.line(&format!("{cmds}.remove({e}, {name});")),
            4 => self.line(&format!("{cmds}.despawn({e});")),
            _ => self.line(&format!("{cmds}.detach({e});")),
        }
    }
}

impl Body<'_> {
    /// Statements in a rows loop over view `v0` of a layout with a field of each kind, named
    /// after it, that give `op` edge values it has not taken until it took two; false for an
    /// operator they cannot give one (`??` and `argument`, which take many anyway).
    fn sweep(&mut self, op: &'static str) -> bool {
        let unary = ["unary -", "unary +", "~"];
        if matches!(op, "??" | "argument") {
            return false;
        }
        while self.taken(op) < 2 {
            if let Some(kind) = op.strip_prefix("store ") {
                let x = self.edge(op);
                self.line(&format!("v0.{}(i, {x});", setter(kind)));
                continue;
            }
            if op == "message" {
                let x = self.edge(op);
                let tag = self.tag.clone();
                self.line(&format!(
                    "if (chunk.len < 0) throw new Error(`{tag} says ${{{x}}}`);"
                ));
                continue;
            }
            let name = self.fresh();
            if COMPOUND.contains(&op) {
                let x = self.edge(op);
                self.line(&format!("let {name} = chunk.dt;"));
                self.line(&format!("{name} {op} {x};"));
                continue;
            }
            let (x, y) = (self.edge(op), self.edge(op));
            let text = match op {
                "?:" => format!("(chunk.dt < 1 ? {x} : {y})"),
                "!" => format!("(!{x})"),
                u if unary.contains(&u) => format!("({}({x}))", u.trim_start_matches("unary ")),
                "Number.isInteger" => format!("{op}({x})"),
                m if ONE.contains(&m) => format!("{m}({x})"),
                m if m.starts_with("Math.") => format!("{m}({x}, {y})"),
                _ => format!("({x} {op} {y})"),
            };
            self.line(&format!("const {name} = {text};"));
            let compare = ["<", "<=", ">", ">=", "==", "!=", "===", "!=="];
            let ty = if matches!(op, "!" | "Number.isInteger") || compare.contains(&op) {
                Ty::Bool
            } else {
                Ty::Num
            };
            self.declare(name, ty, false);
        }
        true
    }
}

/// The registration of capability `<module>.<tag>` of `body`, which takes the numbers `a` and
/// `b` and the entity `e`.
fn registration(module: &str, tag: &str, body: &str) -> String {
    let desc = format!(
        "{{ id: \"{module}.{tag}\", effects: \"mutating\", summary: \"Generated.\", args: {{ a: \"number\", b: \"number\", e: \"entity\" }} }}"
    );
    format!(
        "  capability({desc},\n    (cx: CapabilityContext, {{ a, b, e }}: {{ a: number; b: number; e: Entity }}) => {{\n{body}    }});\n"
    )
}

fn setter(name: &str) -> String {
    let mut cs = name.chars();
    let first = cs
        .next()
        .map(|c| c.to_ascii_uppercase())
        .unwrap_or_default();
    format!("set{first}{}", cs.as_str())
}

/// The constant a layout is bound to: its name after `::`.
fn layout_const(l: &Layout) -> String {
    l.name.rsplit("::").next().unwrap_or(&l.name).to_string()
}

/// A module of `functions` generated functions (systems and capabilities, with the helpers
/// they call) from `seed`, named `module`, and a last system that gives the operators that
/// took few edge values more.
pub fn batch(module: &str, seed: u64, functions: usize) -> Batch {
    let mut rng = Rng::new(seed);
    let mut reached = BTreeSet::new();
    // Twenty consecutive seeds start evenly apart.
    let first_edge = (u128::from(seed) * EDGES.len() as u128 / 20 % EDGES.len() as u128) as usize;
    let mut layouts: Vec<Layout> = Vec::new();
    let mut channels: BTreeSet<usize> = BTreeSet::new();
    let mut helpers: Vec<Helper> = Vec::new();
    // The module functions and the functions `load` registers, with their text.
    let mut module_functions: Vec<(String, Generated)> = Vec::new();
    let mut registered: Vec<(String, Generated)> = Vec::new();
    // The declarations of the module's cells.
    let mut cells: Vec<String> = Vec::new();
    for k in 0..functions {
        let tag = format!("f{k}");
        // Layouts: query terms, the one `get` reads and the channel.
        let mut layout = |rng: &mut Rng, name: String, most: usize| {
            let fields = 1 + rng.below(most);
            let mut fs: Vec<(String, Kind, u32)> = Vec::new();
            for _ in 0..fields {
                let f = rng.pick(FIELDS).to_string();
                if fs.iter().any(|(n, ..)| *n == f) {
                    continue;
                }
                let count = if rng.chance(10) { 2 } else { 1 };
                fs.push((f, *rng.pick(KINDS), count));
            }
            layouts.push(Layout::literal(&format!("{module}::{name}"), &fs, None));
            layouts.len() - 1
        };
        let capability = rng.chance(20);
        let terms: Vec<usize> = (0..1 + rng.below(3))
            .map(|j| layout(&mut rng, format!("C{k}_{j}"), 4))
            .collect();
        let get = rng.chance(60).then(|| layout(&mut rng, format!("G{k}"), 3));
        let channel = rng.chance(40).then(|| layout(&mut rng, format!("E{k}"), 3));
        if let Some(c) = channel {
            channels.insert(c);
        }
        // Helpers this function may call, and an interpreted one that calls itself.
        let mut mine: Vec<Helper> = Vec::new();
        for j in 0..rng.below(3) {
            let h = Helper {
                name: format!("h{k}_{j}"),
                params: rng.below(3),
                boolean: rng.chance(25),
            };
            let mut body = Body {
                rng: &mut rng,
                reached: &mut reached,
                first_edge,
                layouts: &layouts,
                kind: Role::Helper,
                tag: h.name.clone(),
                out: String::new(),
                depth: 1,
                scopes: vec![
                    (0..h.params)
                        .map(|p| Local {
                            name: format!("p{p}"),
                            ty: Ty::Num,
                            mutable: false,
                        })
                        .collect(),
                ],
                loops: Vec::new(),
                row: None,
                views: Vec::new(),
                get: None,
                channel: None,
                helpers: helpers.clone(),
                script: None,
                budget: 6,
                names: 0,
                forms: 0,
                temps: false,
                records: Vec::new(),
                used_helpers: BTreeSet::new(),
                acc: Some("acc".into()),
                early: Some(
                    if h.boolean {
                        "return acc % 4 > 3;"
                    } else {
                        "return acc;"
                    }
                    .into(),
                ),
            };
            body.line("let acc = 0;");
            let n = 1 + body.rng.below(4);
            body.stmts(n);
            let result = if h.boolean {
                body.line("if (acc % 2 > 1) return acc % 4 > 3;");
                (body.boolean(3), "acc % 4 > 1")
            } else {
                body.line("if (acc % 2 > 1) return acc;");
                (body.num(3), "acc")
            };
            body.leave(
                &format!("return {};", result.0),
                &format!("return {};", result.1),
            );
            let params: Vec<String> = (0..h.params).map(|p| format!("p{p}: number")).collect();
            let ret = if h.boolean { "boolean" } else { "number" };
            let text = format!(
                "function {}({}): {ret} {{\n{}}}\n",
                h.name,
                params.join(", "),
                body.text()
            );
            module_functions.push((text, Generated::new(format!("main.ts#{}", h.name), true)));
            mine.push(h.clone());
            helpers.push(h);
        }
        let script = rng.chance(15).then(|| {
            let name = format!("r{k}");
            let text = format!(
                "function {name}(n: number): void {{\n  if (n > 64) throw new RangeError(`{name} ${{n}}`);\n  if (n > 0) {name}(n - 1);\n}}\n"
            );
            module_functions.push((text, Generated::new(format!("main.ts#{name}"), false)));
            name
        });
        // The function's body.
        let kind = if capability {
            Role::Capability
        } else {
            Role::System
        };
        let mut views = Vec::new();
        let mut write_terms = Vec::new();
        let mut read_terms = Vec::new();
        let mut marked = Vec::new();
        for (j, &t) in terms.iter().enumerate() {
            let write = rng.chance(70);
            let c = layout_const(&layouts[t]);
            if write && rng.chance(20) {
                marked.push(c);
            } else if write {
                write_terms.push(c);
            } else {
                read_terms.push(c);
            }
            views.push(View {
                var: format!("v{j}"),
                layout: t,
                write,
            });
        }
        // A variable of the module that only this function reads and writes: a module cell.
        let cell = rng.chance(30).then(|| format!("c{k}"));
        if let Some(c) = &cell {
            let value = *rng.pick(&["0", "-1", "2.5", "1e21", "-0"]);
            cells.push(format!("let {c} = {value};"));
        }
        let cell = cell.map(|name| Local {
            name,
            ty: Ty::Num,
            mutable: true,
        });
        let mut body = Body {
            rng: &mut rng,
            reached: &mut reached,
            first_edge,
            layouts: &layouts,
            kind,
            tag: tag.clone(),
            out: String::new(),
            depth: 3,
            scopes: vec![match kind {
                Role::Capability => ["a", "b", "e"]
                    .iter()
                    .map(|n| Local {
                        name: n.to_string(),
                        ty: Ty::Num,
                        mutable: false,
                    })
                    .chain(cell)
                    .collect(),
                _ => cell.into_iter().collect(),
            }],
            loops: Vec::new(),
            row: None,
            views: Vec::new(),
            get,
            channel,
            helpers: helpers.clone(),
            script: script.clone(),
            budget: 14,
            names: 0,
            forms: 0,
            temps: false,
            records: Vec::new(),
            used_helpers: BTreeSet::new(),
            acc: Some(format!("acc{k}")),
            early: (kind == Role::System).then(|| "return;".into()),
        };
        body.line(&format!("let acc{k} = 0;"));
        let mut generated = Generated::new(String::new(), true);
        generated.components = (terms.iter().chain(&get))
            .map(|&t| layouts[t].name.clone())
            .collect();
        let text = match kind {
            Role::System => {
                let decls: Vec<String> = (views.iter())
                    .map(|v| {
                        let how = if v.write { "write" } else { "read" };
                        format!(
                            "{} = chunk.{how}({})",
                            v.var,
                            layout_const(&body.layouts[v.layout])
                        )
                    })
                    .collect();
                body.line(&format!("const {};", decls.join(", ")));
                let n = body.rng.below(3);
                body.stmts(n);
                body.views = views;
                body.row = Some("i".into());
                body.line("for (let i = 0; i < chunk.len; i++) {");
                body.depth += 1;
                body.loops.push(None);
                body.budget += 4;
                let n = 2 + body.rng.below(6);
                body.block(n);
                // Every written field is stored at least now and then.
                if body.rng.chance(70) {
                    body.store();
                }
                body.observe();
                body.loops.pop();
                body.depth -= 1;
                body.line("}");
                body.row = None;
                body.views = Vec::new();
                let n = body.rng.below(2);
                body.stmts(n);
                for h in &mine {
                    if !body.used_helpers.contains(&h.name) {
                        let c = format!(
                            "{}({});",
                            h.name,
                            (0..h.params).map(|_| "1").collect::<Vec<_>>().join(", ")
                        );
                        body.line(&c);
                    }
                }
                let mut query = Vec::new();
                for (what, list) in [
                    ("read", &read_terms),
                    ("write", &write_terms),
                    ("writeMarked", &marked),
                ] {
                    if !list.is_empty() {
                        query.push(format!("{what}: [{}]", list.join(", ")));
                    }
                }
                let mut desc = format!(
                    "name: \"{module}.{tag}\", stage: \"fixed\", query: {{ {} }}",
                    query.join(", ")
                );
                if let Some(g) = get {
                    let g = layout_const(&layouts[g]);
                    let _ = write!(desc, ", reads: [{g}], writes: [{g}]");
                }
                if let Some(c) = channel {
                    let c = layout_const(&layouts[c]);
                    let _ = write!(desc, ", sends: [{c}], readsEvents: [{c}]");
                }
                let text = format!(
                    "  system({{ {desc},\n    run(chunk: Chunk) {{\n{}    }},\n  }});\n",
                    body.text()
                );
                // Rows: every entity has every term, and some have the layout `get` reads.
                let n = rng.below(4);
                for _ in 0..n {
                    let mut parts = Vec::new();
                    let with_get = get.filter(|_| rng.chance(60));
                    for &t in terms.iter().chain(with_get.iter()) {
                        let l = &layouts[t];
                        let mut bytes = vec![0u8; l.size as usize];
                        for f in &l.fields {
                            for e in 0..f.count {
                                let at = (f.offset + e * f.kind.size()) as usize;
                                let v = raw(&mut rng, f.kind);
                                bytes[at..at + v.len()].copy_from_slice(&v);
                            }
                        }
                        parts.push((l.name.clone(), bytes));
                    }
                    generated.rows.push(parts);
                }
                generated.key = format!("main.ts#load/system[{module}.{tag}].run");
                text
            }
            _ => {
                let n = 2 + body.rng.below(6);
                body.stmts(n);
                for h in &mine {
                    if !body.used_helpers.contains(&h.name) {
                        let c = format!(
                            "{}({});",
                            h.name,
                            (0..h.params).map(|_| "1").collect::<Vec<_>>().join(", ")
                        );
                        body.line(&c);
                    }
                }
                // A record of values, or the component `get` reads.
                match get.filter(|_| body.rng.chance(40)) {
                    Some(g) => {
                        let gl = &layouts[g];
                        let whole = gl.fields.iter().all(|f| f.count == 1);
                        let get = format!("cx.registry.get(e, {})", layout_const(gl));
                        if whole {
                            body.line(&format!("const found = {get};"));
                            body.line(
                                "if (!found) throw new Status(\"NOT_FOUND\", `no record at ${e}`);",
                            );
                            body.line("return found;");
                        } else {
                            let r = body.num(2);
                            body.leave(
                                &format!("return {{ r: {r}, t: acc{k} }};"),
                                &format!("return {{ r: 3, t: acc{k} }};"),
                            );
                        }
                    }
                    None => {
                        let r = body.num(3);
                        let s = body.boolean(2);
                        body.leave(
                            &format!("return {{ r: {r}, s: {s}, t: acc{k} }};"),
                            &format!("return {{ r: 3, s: {s}, t: acc{k} }};"),
                        );
                    }
                }
                let text = registration(module, &tag, &body.text());
                // Rows to point `e` at, and calls.
                for _ in 0..1 + rng.below(2) {
                    let mut parts = Vec::new();
                    if let Some(g) = get {
                        let l = &layouts[g];
                        let mut bytes = vec![0u8; l.size as usize];
                        for f in &l.fields {
                            for e in 0..f.count {
                                let at = (f.offset + e * f.kind.size()) as usize;
                                let v = raw(&mut rng, f.kind);
                                bytes[at..at + v.len()].copy_from_slice(&v);
                            }
                        }
                        parts.push((l.name.clone(), bytes));
                    }
                    generated.rows.push(parts);
                }
                for _ in 0..1 + rng.below(3) {
                    let arg = |rng: &mut Rng| {
                        let x = match rng.below(3) {
                            0 => edge_value(rng.pick(EDGES)),
                            1 => rng.below(9) as f64 - 4.0,
                            _ => (rng.below(2001) as f64 - 1000.0) / 8.0,
                        };
                        // JSON has no NaN and no infinities.
                        if x.is_finite() { json!(x) } else { json!(0) }
                    };
                    let mut args = json!({ "a": arg(&mut rng), "b": arg(&mut rng) });
                    let row = if rng.chance(80) {
                        Some(rng.below(generated.rows.len()))
                    } else {
                        args["e"] = arg(&mut rng);
                        None
                    };
                    generated.calls.push((args, row));
                }
                generated.key = format!("main.ts#load/capability[{module}.{tag}]");
                text
            }
        };
        registered.push((text, generated));
    }
    // A system that gives every operator that took fewer than two edge values in this module
    // two more (twenty consecutive seeds start evenly apart, so they take every edge value
    // between them), over a layout with a field of each kind, named after it.
    let tag = format!("f{functions}");
    let fields: Vec<(String, Kind, u32)> = [
        Kind::F64,
        Kind::F32,
        Kind::U32,
        Kind::I32,
        Kind::U16,
        Kind::I16,
        Kind::U8,
        Kind::I8,
        Kind::Bool,
        Kind::Entity,
    ]
    .iter()
    .map(|k| (k.name().to_string(), *k, 1))
    .collect();
    layouts.push(Layout::literal(&format!("{module}::S"), &fields, None));
    let mut body = Body {
        rng: &mut rng,
        reached: &mut reached,
        first_edge,
        layouts: &layouts,
        kind: Role::System,
        tag: tag.clone(),
        out: String::new(),
        depth: 4,
        scopes: vec![Vec::new()],
        loops: vec![None],
        row: Some("i".into()),
        views: vec![View {
            var: "v0".into(),
            layout: layouts.len() - 1,
            write: true,
        }],
        get: None,
        channel: None,
        helpers: Vec::new(),
        script: None,
        budget: 0,
        names: 0,
        forms: 0,
        temps: false,
        records: Vec::new(),
        used_helpers: BTreeSet::new(),
        acc: None,
        early: None,
    };
    for op in OPERATORS {
        body.sweep(op);
    }
    if !body.out.is_empty() {
        let text = format!(
            "  system({{ name: \"{module}.{tag}\", stage: \"fixed\", query: {{ write: [S] }},\n    run(chunk: Chunk) {{\n      const v0 = chunk.write(S);\n      for (let i = 0; i < chunk.len; i++) {{\n{}      }}\n    }},\n  }});\n",
            body.out
        );
        let mut g = Generated::new(format!("main.ts#load/system[{module}.{tag}].run"), true);
        let size = layouts.last().expect("the layout").size as usize;
        g.rows.push(vec![(format!("{module}::S"), vec![0; size])]);
        g.components.push(format!("{module}::S"));
        registered.push((text, g));
    }
    // Declarations, then helpers, then `load` with the systems and capabilities.
    let mut source = String::from(
        "import { array, bool, capability, channel, component, entity, f32, f64, i16, i32, i8, \
         system, u16, u32, u8, Status } from \"luna\";\n\
         import type { CapabilityContext, Chunk, Entity } from \"luna\";\n\n",
    );
    for (n, l) in layouts.iter().enumerate() {
        let fields: Vec<String> = (l.fields.iter())
            .map(|f| {
                let t = f.kind.name();
                let t = if f.count == 1 {
                    t.to_string()
                } else {
                    format!("array({t}, {})", f.count)
                };
                format!("{}: {t}", f.name)
            })
            .collect();
        let what = if channels.contains(&n) {
            "channel"
        } else {
            "component"
        };
        let _ = writeln!(
            source,
            "export const {} = {what}(\"{}\", {{ {} }});",
            layout_const(l),
            l.name,
            fields.join(", ")
        );
    }
    for c in &cells {
        let _ = writeln!(source, "{c}");
    }
    source.push('\n');
    let mut functions = Vec::new();
    let mut add = |source: &mut String, text: &str, mut g: Generated| {
        let start = source.matches('\n').count() + 1;
        g.lines = (start, start + text.matches('\n').count() - 1);
        source.push_str(text);
        functions.push(g);
    };
    for (text, g) in module_functions {
        add(&mut source, &format!("{text}\n"), g);
    }
    source.push_str("export function load(): void {\n");
    for (text, g) in registered {
        add(&mut source, &text, g);
    }
    source.push_str("}\n");
    Batch {
        seed,
        module: module.to_string(),
        source,
        functions,
        reached,
    }
}
