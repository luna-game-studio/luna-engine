//! The emitter: the module library's Rust from the typed IR. One Rust function per compiled
//! function with its JavaScript lines as comments above their statements, the layout structs,
//! the capture records, the dispatch the description's ids name, and the description.
//!
//! Every conversion is JavaScript's, through `luna-js-rt`: no `as` to an integer type, no
//! integer division, no unchecked index or unwrap. Operands are emitted in the IR's order, and
//! Rust evaluates them left to right, as JavaScript does.

use std::collections::{BTreeMap, HashMap};
use std::fmt::Write as _;

use serde_json::{Value, json};

use crate::check::PTy;
use crate::decl::{Kind as FieldKind, Layout};
use crate::ir::{
    Arith, Base, Bits, Capture, Cmd, Cmp, E, Expr, Function, Kind, N, Param, Part, S, Shape,
    Thrown, Ty, always_exits,
};
use crate::rust::{Export, RustFn, RustTy};

mod heap;

/// The target features of `x86-64-v3` (AVX2, FMA, BMI1/2, LZCNT, MOVBE) as a `cfg` predicate.
const V3: &str = "all(target_arch = \"x86_64\", target_feature = \"avx2\", target_feature = \"fma\", \
                  target_feature = \"bmi1\", target_feature = \"bmi2\", target_feature = \"lzcnt\", \
                  target_feature = \"movbe\")";

/// The first id of a compiled function, as `luna_abi::COMPILED_IDS`.
const IDS: u32 = 0x8000_0000;

/// What the emitter needs of the module beside the typed functions.
pub(crate) struct Module<'a> {
    pub(crate) name: &'a str,
    pub(crate) shapes: &'a [Shape],
    /// The typed functions with their index among the module's functions.
    pub(crate) functions: &'a [(usize, Function)],
    /// The interpreted functions compiled code calls, with the parameters it passes: their
    /// key.
    pub(crate) scripts: Vec<(String, Vec<PTy>)>,
    pub(crate) sites: &'a [(String, u32)],
    /// The module's fingerprint.
    pub(crate) fingerprint: u64,
    /// The contract modules it was typed against, by module name, in the order the
    /// fingerprint holds them.
    pub(crate) contracts: Vec<&'a str>,
    /// The module's cells: each one's name where it is declared, the key of the function that
    /// declares it (none for the top level of its file), and that file.
    pub(crate) cells: Vec<(String, Option<String>, String)>,
    /// The functions that run interpreted: key, reason and detail.
    pub(crate) interpreted: Vec<(String, &'static str, String)>,
    /// The module's own Rust part, in a module crate of Rust and JavaScript.
    pub(crate) rust: Option<&'a crate::Contract>,
    /// The public functions of its Rust part, as `E::Rust` numbers them.
    pub(crate) rust_fns: Vec<RustFn>,
    /// The components the module's files declare.
    pub(crate) ts: Vec<Layout>,
    /// The functions its entry file exports that the Rust part may call, with their keys.
    pub(crate) exports: Vec<(String, Export)>,
    /// The descriptions of the API tables the module's files declare, which its entries were
    /// typed against.
    pub(crate) apis: Vec<Value>,
}

/// The library's Rust, and per compiled function its Rust.
pub(crate) struct Emitted {
    pub(crate) rust: String,
    pub(crate) build: String,
    pub(crate) functions: BTreeMap<String, String>,
}

pub(crate) fn emit(m: &Module) -> Emitted {
    let by_index: HashMap<usize, usize> = m
        .functions
        .iter()
        .enumerate()
        .map(|(k, (f, _))| (*f, k))
        .collect();
    let names: Vec<String> = m
        .functions
        .iter()
        .enumerate()
        .map(|(k, (_, f))| {
            let last = f
                .key
                .rsplit(['#', '/', '.', ']'])
                .find(|s| !s.is_empty())
                .unwrap_or("f");
            let clean: String = last
                .chars()
                .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
                .collect();
            format!("f{k}_{clean}")
        })
        .collect();
    let mut em = Em {
        m,
        by_index,
        names,
        temps: 0,
        result: Ty::Void,
        columns: HashMap::new(),
        tries: 0,
        cells: m.cells.len(),
        cell_site: 0,
    };
    let mut out = String::new();
    let mut functions = BTreeMap::new();
    for (k, (_, f)) in m.functions.iter().enumerate() {
        em.result = f.result.clone();
        em.columns = f.columns.iter().map(|(t, s, _)| (*t, *s)).collect();
        let text = em.function(k, f);
        functions.insert(f.key.clone(), text.clone());
        out.push_str(&text);
        out.push('\n');
    }
    let mut lib = String::new();
    lib.push_str(&em.shapes());
    lib.push_str(&em.captures());
    lib.push_str(&out);
    lib.push_str(&em.dispatch());
    let parts = em.parts();
    lib.push_str(&parts.0);
    let description = description(m, IDS);
    let build = fnv(&format!("{description}{lib}"));
    let description = description.replace("\"build\":\"\"", &format!("\"build\":\"{build:016x}\""));
    // The CPU level the library is built for, which only the build knows: the crate's own
    // target features.
    let description = description
        .strip_prefix('{')
        .expect("a description is an object");
    let hashes = "#".repeat(longest_hash_run(description) + 1);
    let rust = format!(
        "{header}\n\
         // The module library of script module `{name}`.\n\
         #[allow(\n    non_snake_case,\n    non_camel_case_types,\n    non_upper_case_globals,\n    \
         dead_code,\n    unused_variables,\n    unused_assignments,\n    unused_labels,\n    \
         unused_parens,\n    unreachable_code,\n    clippy::all\n)]\n\
         mod luna_compiled {{\n\
         use luna_abi::{{Compiled, Host, status}};\n\
         use luna_js_rt as rt;\n\n\
         pub const COMPILED: Compiled = Compiled {{ description: DESCRIPTION, run_chunk, call }};\n\n\
         #[cfg({V3})]\nmacro_rules! cpu {{\n    () => {{\n        \"x86-64-v3\"\n    }};\n}}\n\
         #[cfg(not({V3}))]\nmacro_rules! cpu {{\n    () => {{\n        \"baseline\"\n    }};\n}}\n\n\
         const DESCRIPTION: &str = concat!(\"{{\\\"cpu\\\":\\\"\", cpu!(), \"\\\",\", r{hashes}\"{description}\"{hashes});\n\n\
         {lib}}}\n\n\
         /// The functions `luna.script` links from this library.\n\
         pub const COMPILED: luna_abi::Compiled = luna_compiled::COMPILED;\n{ts}",
        name = m.name,
        header = crate::GENERATED_SOURCE_HEADER,
        ts = parts.1,
    );
    Emitted {
        rust,
        build: format!("{build:016x}"),
        functions,
    }
}

pub(crate) fn fnv(s: &str) -> u64 {
    s.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3)
    })
}

fn longest_hash_run(s: &str) -> usize {
    s.split('"')
        .skip(1)
        .map(|p| p.chars().take_while(|c| *c == '#').count())
        .max()
        .unwrap_or(0)
}

struct Em<'m, 'a> {
    m: &'m Module<'a>,
    /// Typed function by module function index.
    by_index: HashMap<usize, usize>,
    names: Vec<String>,
    temps: usize,
    result: Ty,
    /// The current function's columns: query term to shape.
    columns: HashMap<usize, usize>,
    /// How many `try` blocks the statement being written is in: each is a closure, which a
    /// `return` leaves with the value the function returns.
    tries: usize,
    /// How many cells the module has.
    cells: usize,
    /// The site of taking the cells in the function being written.
    cell_site: u32,
}

/// A number literal.
fn lit(v: f64) -> String {
    if v.is_nan() {
        "f64::NAN".into()
    } else if v == f64::INFINITY {
        "f64::INFINITY".into()
    } else if v == f64::NEG_INFINITY {
        "f64::NEG_INFINITY".into()
    } else if v.is_sign_negative() {
        format!("(-{:?}_f64)", -v)
    } else {
        format!("{v:?}_f64")
    }
}

/// `s`, a value of type `from`, as a value of type `to`, as JavaScript converts it.
fn cv(s: String, from: &Ty, to: &Ty) -> String {
    let (from, to) = (&from.real(), &to.real());
    match (from, to) {
        (Ty::Num(a), Ty::Num(b)) => {
            let f64v = || match a {
                N::Index => format!("({s} as f64)"),
                N::I32 | N::U32 | N::F32 => format!("f64::from({s})"),
                N::Num | N::Int53(_) => s.clone(),
            };
            match (a, b) {
                (_, N::Num | N::Int53(_)) => f64v(),
                (N::I32, N::I32) | (N::U32, N::U32) | (N::F32, N::F32) | (_, N::Index) => s,
                (N::U32, N::I32) => format!("({s}).cast_signed()"),
                (N::I32, N::U32) => format!("({s}).cast_unsigned()"),
                (_, N::I32) => format!("rt::to_int32({})", f64v()),
                (_, N::U32) => format!("rt::to_uint32({})", f64v()),
                (_, N::F32) => format!("({} as f32)", f64v()),
            }
        }
        (Ty::Opt(a), Ty::Opt(b)) if a != b => {
            format!("({s}).map(|__v| {})", cv("__v".into(), a, b))
        }
        (Ty::Opt(_) | Ty::Void, _) => s,
        (a, Ty::Opt(b)) => format!("Some({})", cv(s, a, b)),
        _ => s,
    }
}

/// Field `f` of a record as a script reads it.
fn read(s: String, kind: FieldKind) -> String {
    match kind {
        FieldKind::U8
        | FieldKind::I8
        | FieldKind::U16
        | FieldKind::I16
        | FieldKind::U32
        | FieldKind::I32 => format!("f64::from({s})"),
        FieldKind::Entity => format!("{s}.number()"),
        FieldKind::Bool => format!("({s} != 0)"),
        FieldKind::F32 | FieldKind::F64 | FieldKind::U64 | FieldKind::I64 => s,
    }
}

fn rust_type(shapes: &[Shape], ty: &Ty) -> String {
    match ty {
        Ty::Num(N::Num | N::Int53(_)) => "f64".into(),
        Ty::Num(N::Index) => "usize".into(),
        Ty::Num(N::I32) => "i32".into(),
        Ty::Num(N::U32) => "u32".into(),
        Ty::Num(N::F32) => "f32".into(),
        Ty::Bool => "bool".into(),
        Ty::Rec(s) if heap::borrows(shapes, ty) => format!("{}<'h>", shapes[*s].rust()),
        Ty::Rec(s) => shapes[*s].rust().to_string(),
        Ty::Opt(t) => format!("Option<{}>", rust_type(shapes, t)),
        Ty::Void => "()".into(),
        Ty::Obj(s) => format!("&'h {}<'h>", shapes[*s].rust()),
        Ty::Arr(t) => format!("&'h rt::JsArray<{}>", rust_type(shapes, t)),
        Ty::Map(k, v) => format!(
            "&'h rt::JsMap<{}, {}>",
            rust_type(shapes, k),
            rust_type(shapes, v)
        ),
        Ty::Var(v) => match v.get() {
            Some(t) => rust_type(shapes, &t),
            None => unreachable!("every type is known when a function is typed"),
        },
    }
}

/// `call` after the bindings `lets`, as one expression.
fn block(lets: String, call: String) -> String {
    if lets.is_empty() {
        call
    } else {
        format!("({{ {lets}{call} }})")
    }
}

/// Whether evaluating `e` takes `cx`: it calls a function, gets a component, calls an API or
/// spawns.
fn uses_cx(e: &Expr) -> bool {
    match &e.e {
        E::Call { .. }
        | E::Script { .. }
        | E::Rust { .. }
        | E::Get { .. }
        | E::HasTag { .. }
        | E::Api { .. }
        | E::Spawn { .. } => true,
        E::Num(_)
        | E::Bool(_)
        | E::Undefined
        | E::Local(_)
        | E::Cap(_)
        | E::Len
        | E::Dt
        | E::Step => false,
        E::Neg(a)
        | E::Not(a)
        | E::Truthy(a)
        | E::BitNot(a)
        | E::Field(a, _)
        | E::OptField(a, _)
        | E::IsNone(a)
        | E::EntityAt(a)
        | E::Fround(a)
        | E::Conv(a)
        | E::Column { row: a, .. } => uses_cx(a),
        E::Arith(_, a, b)
        | E::Bits(_, a, b)
        | E::Cmp(_, a, b)
        | E::Logic(_, a, b)
        | E::Pick(_, a, b)
        | E::Coalesce(a, b) => uses_cx(a) || uses_cx(b),
        E::Cond(c, a, b) => uses_cx(c) || uses_cx(a) || uses_cx(b),
        E::Math(_, args) => args.iter().any(uses_cx),
        E::Record { fields, .. } => fields.iter().flat_map(|(_, vs)| vs).any(uses_cx),
        E::NewMap | E::EvLen(_) | E::EvNext(_) => false,
        E::Cell(_) => true,
        E::ToObj(a) | E::FieldArray(a, _) | E::EvHead(_, _, a) | E::EvField { row: a, .. } => {
            uses_cx(a)
        }
        E::With { value, body, .. } => uses_cx(value) || uses_cx(body),
        E::Filled { len, value, .. } => uses_cx(len) || uses_cx(value),
        E::Object { fields, .. } => fields.iter().any(|(_, v)| uses_cx(v)),
        E::Array(items) => items.iter().any(uses_cx),
        E::Method { recv, args, .. } => uses_cx(recv) || args.iter().any(uses_cx),
    }
}

/// A type as the description names it.
fn desc_type(shapes: &[Shape], ty: &Ty) -> Value {
    match &ty.real() {
        Ty::Num(_) => json!("num"),
        Ty::Bool => json!("bool"),
        Ty::Void | Ty::Opt(_) | Ty::Var(_) => json!("void"),
        Ty::Arr(t) => json!({ "array": desc_type(shapes, t) }),
        Ty::Map(k, v) => json!({ "map": [desc_type(shapes, k), desc_type(shapes, v)] }),
        Ty::Rec(s) | Ty::Obj(s) => match &shapes[*s] {
            Shape::Value { fields, .. } | Shape::Object { fields, .. } => {
                let fs: Vec<Value> = fields
                    .iter()
                    .map(|(n, t)| json!([n, desc_type(shapes, t)]))
                    .collect();
                json!({ "record": fs })
            }
            Shape::Layout { layout, .. } => {
                let fs: Vec<Value> = layout
                    .fields
                    .iter()
                    .map(|f| {
                        let t = match f.kind {
                            FieldKind::Entity => "entity",
                            FieldKind::Bool => "bool",
                            _ => "num",
                        };
                        json!([f.name, t])
                    })
                    .collect();
                json!({ "record": fs })
            }
        },
    }
}

fn capture_type(c: Capture) -> &'static str {
    match c {
        Capture::Num => "num",
        Capture::Entity => "entity",
        Capture::Bool => "bool",
        Capture::Handle => "handle",
    }
}

fn indent(depth: usize) -> String {
    "    ".repeat(depth)
}

impl Em<'_, '_> {
    fn shape(&self, n: usize) -> &Shape {
        &self.m.shapes[n]
    }

    fn ty(&self, ty: &Ty) -> String {
        rust_type(self.m.shapes, ty)
    }

    fn temp(&mut self) -> String {
        self.temps += 1;
        format!("__t{}", self.temps)
    }

    /// The operands `ops` of a call that takes `cx`, each written and whether it takes `cx`
    /// too. When one does, each is bound to a temporary first, in source order, so no two
    /// borrows of `cx` overlap: `ops` become the temporaries; returns the bindings.
    fn hoist(&mut self, ops: &mut [(bool, String)]) -> String {
        let mut lets = String::new();
        if ops.iter().any(|(cx, _)| *cx) {
            for (_, v) in ops {
                let t = self.temp();
                let _ = write!(lets, "let {t} = {v}; ");
                *v = t;
            }
        }
        lets
    }

    fn id(&self, k: usize) -> u32 {
        IDS + k as u32
    }

    fn script_id(&self, k: u32) -> u32 {
        IDS + (self.m.functions.len() as u32) + k
    }

    // ---- items ----

    fn shapes(&self) -> String {
        let mut out = String::new();
        for s in self.m.shapes {
            match s {
                Shape::Layout { rust, layout } => out.push_str(&self.layout(rust, layout)),
                Shape::Value { rust, fields } => {
                    let fs: Vec<String> = fields
                        .iter()
                        .map(|(n, t)| format!("    {}: {},", crate::check::ident(n), self.ty(t)))
                        .collect();
                    let life = if fields.iter().any(|(_, t)| heap::borrows(self.m.shapes, t)) {
                        "<'h>"
                    } else {
                        ""
                    };
                    let _ = write!(
                        out,
                        "#[derive(Clone, Copy)]\nstruct {rust}{life} {{\n{}\n}}\n\n",
                        fs.join("\n")
                    );
                }
                Shape::Object { rust, fields } => out.push_str(&self.object_struct(rust, fields)),
            }
        }
        out
    }

    fn layout(&self, rust: &str, l: &Layout) -> String {
        let mut fields = l.fields.clone();
        fields.sort_by_key(|f| f.offset);
        let mut body = Vec::new();
        let (mut at, mut pad) = (0, 0);
        let mut gap = |body: &mut Vec<String>, from: u32, to: u32| {
            if to > from {
                body.push(format!("    _pad{pad}: [u8; {}],", to - from));
                pad += 1;
            }
        };
        for f in &fields {
            gap(&mut body, at, f.offset);
            let t = f.kind.rust();
            let t = if f.count == 1 {
                t.to_string()
            } else {
                format!("[{t}; {}]", f.count)
            };
            body.push(format!("    {}: {t},", crate::check::ident(&f.name)));
            at = f.offset + f.kind.size() * f.count;
        }
        gap(&mut body, at, l.size);
        let mut out = format!(
            "/// `{}`\n#[derive(Clone, Copy)]\n#[repr(C)]\nstruct {rust} {{\n{}\n}}\n\n\
             // SAFETY: a `repr(C)` struct of numbers and byte arrays with no implicit padding.\n\
             unsafe impl rt::Plain for {rust} {{}}\n\n\
             const _: () = assert!(size_of::<{rust}>() == {});\n\n",
            l.name,
            body.join("\n"),
            l.size
        );
        if let Some(Value::Object(d)) = &l.default {
            let mut sets = Vec::new();
            for (k, f) in l.fields.iter().enumerate() {
                let Some(v) = d.get(&f.name) else { continue };
                let name = crate::check::ident(&f.name);
                let one = |v: &Value| match (v, f.kind) {
                    (Value::Bool(b), FieldKind::Bool) => Some(format!("u8::from({b})")),
                    (Value::Bool(b), _) => Some(store_const(f.kind, f64::from(u8::from(*b)))),
                    (Value::Number(n), _) => n.as_f64().map(|x| store_const(f.kind, x)),
                    _ => None,
                };
                match v {
                    Value::Array(a) if f.count > 1 => {
                        for (j, x) in a.iter().enumerate().take(f.count as usize) {
                            if let Some(s) = one(x) {
                                sets.push(format!("        r.{name}[{j}] = {s};"));
                            }
                        }
                    }
                    v => {
                        if let Some(s) = one(v).filter(|_| f.count == 1) {
                            sets.push(format!("        r.{name} = {s};"));
                        }
                    }
                }
                let _ = k;
            }
            let _ = write!(
                out,
                "impl {rust} {{\n    /// The layout's defaults.\n    fn defaults() -> {rust} {{\n        \
                 let mut r: {rust} = rt::zeroed();\n{}\n        r\n    }}\n}}\n\n",
                sets.join("\n")
            );
        }
        out
    }

    /// The capture record of each compiled function.
    fn captures(&self) -> String {
        let mut out = String::new();
        for (k, (_, f)) in self.m.functions.iter().enumerate() {
            let fields: Vec<String> = f
                .captures
                .iter()
                .map(|(n, c)| {
                    let t = match c {
                        Capture::Num | Capture::Entity => "f64",
                        Capture::Bool => "bool",
                        Capture::Handle => "u32",
                    };
                    format!("    {}: {t},", crate::check::ident(n))
                })
                .collect();
            let reads: Vec<String> = f
                .captures
                .iter()
                .map(|(n, c)| {
                    let r = match c {
                        Capture::Num | Capture::Entity => "number",
                        Capture::Bool => "boolean",
                        Capture::Handle => "id",
                    };
                    format!(
                        "            {}: r.{r}().map_err(fail)?,",
                        crate::check::ident(n)
                    )
                })
                .collect();
            let read = if f.captures.is_empty() {
                format!(
                    "    fn read(_: &rt::Call, _: u32) -> Result<Cap{k}, rt::Fault> {{\n        Ok(Cap{k} {{}})\n    }}"
                )
            } else {
                format!(
                    "    fn read(cx: &rt::Call, site: u32) -> Result<Cap{k}, rt::Fault> {{\n        \
                     let mut r = cx.closure(site)?;\n        \
                     let fail = move |s| rt::Fault::host(site, s);\n        \
                     Ok(Cap{k} {{\n{}\n        }})\n    }}",
                    reads.join("\n")
                )
            };
            let _ = write!(
                out,
                "/// The captures of `{}`.\nstruct Cap{k} {{\n{}\n}}\n\nimpl Cap{k} {{\n{read}\n}}\n\n",
                f.key,
                fields.join("\n"),
            );
        }
        out
    }

    fn function(&mut self, k: usize, f: &Function) -> String {
        self.temps = 0;
        let mut params = vec![
            "cx: &mut rt::Call".to_string(),
            "hp: &'h rt::Heap".to_string(),
        ];
        if f.kind == Kind::System {
            params.push("chunk: &rt::Chunk".into());
        }
        params.push(format!("cap: &Cap{k}"));
        if f.recursive {
            params.push("call_site: u32".into());
        }
        for p in &f.params {
            if let Param::Value(n, t) = p {
                params.push(format!("{n}: {}", self.ty(t)));
            }
        }
        let (file, path) = f.key.split_once('#').unwrap_or(("", &f.key));
        let mut out = format!(
            "/// {file} `{path}`\nfn {}<'h>({}) -> Result<{}, rt::Fault> {{\n",
            self.names[k],
            params.join(", "),
            self.ty(&f.result)
        );
        if f.recursive {
            out.push_str("    let _frame = rt::Frame::enter(call_site)?;\n");
        }
        if let Some(site) = f.time {
            let _ = writeln!(out, "    let (__dt, __step) = chunk.time({site})?;");
        }
        self.cell_site = f.cells.as_ref().map_or(0, |(site, _)| *site);
        for (term, shape, written) in &f.columns {
            let rust = self.shape(*shape).rust().to_string();
            let how = if *written { "column_mut" } else { "column" };
            let _ = writeln!(
                out,
                "    // SAFETY: query term {term} is `{rust}`'s component.\n    \
                 let t{term} = unsafe {{ chunk.{how}::<{rust}>({term}) }};"
            );
        }
        out.push_str(&self.block(&f.body, 1));
        if !always_exits(&f.body) {
            match f.kind {
                Kind::ApiEntry => out.push_str("    Ok(rt::zeroed())\n"),
                _ => out.push_str("    Ok(())\n"),
            }
        }
        out.push_str("}\n");
        out
    }

    // ---- statements ----

    fn block(&mut self, stmts: &[S], depth: usize) -> String {
        let mut out = String::new();
        for s in stmts {
            out.push_str(&self.stmt(s, depth));
        }
        out
    }

    fn stmt(&mut self, s: &S, d: usize) -> String {
        let i = indent(d);
        match s {
            S::Line(text) => format!("{i}// {text}\n"),
            S::Let {
                name,
                ty,
                init,
                mutable,
            } => {
                let m = if *mutable { "mut " } else { "" };
                let v = self.conv(init, ty);
                format!("{i}let {m}{name}: {} = {v};\n", self.ty(ty))
            }
            S::Set { name, value } => format!("{i}{name} = {};\n", self.expr(value)),
            S::Store {
                term,
                field,
                elem,
                row,
                value,
                mark,
            } => {
                let Shape::Layout { layout, .. } = self.term_shape(*term) else {
                    unreachable!("a term is a layout")
                };
                let f = layout.fields[*field].clone();
                let row = self.expr(row);
                let v = self.store(f.kind, value);
                let at = if f.count == 1 {
                    String::new()
                } else {
                    format!("[{elem}]")
                };
                let mut out = format!(
                    "{i}t{term}[{row}].{}{at} = {v};\n",
                    crate::check::ident(&f.name)
                );
                if let Some(site) = mark {
                    let _ = writeln!(out, "{i}chunk.mark({site}, {row})?;");
                }
                out
            }
            S::Eval(e) => format!("{i}let _ = {};\n", self.expr(e)),
            S::If { cond, then, els } => {
                let c = self.expr(cond);
                let mut out = format!("{i}if {c} {{\n{}", self.block(then, d + 1));
                if els.is_empty() {
                    let _ = writeln!(out, "{i}}}");
                } else {
                    let _ = writeln!(out, "{i}}} else {{\n{}{i}}}", self.block(els, d + 1));
                }
                out
            }
            S::Rows { var, label, body } => format!(
                "{i}{label}: for {var} in 0..chunk.len() {{\n{}{i}}}\n",
                self.block(body, d + 1)
            ),
            S::Loop {
                label,
                cont,
                cond,
                post,
                body,
                update,
            } => {
                let inner = match cont {
                    Some(c) => format!(
                        "{}{c}: {{\n{}{}}}\n",
                        indent(d + 1),
                        self.block(body, d + 2),
                        indent(d + 1)
                    ),
                    None => self.block(body, d + 1),
                };
                let update = self.block(update, d + 1);
                let c = self.expr(cond);
                if *post {
                    format!(
                        "{i}{label}: loop {{\n{inner}{update}{}if !{c} {{\n{}break {label};\n{}}}\n{i}}}\n",
                        indent(d + 1),
                        indent(d + 2),
                        indent(d + 1)
                    )
                } else {
                    format!("{i}{label}: while {c} {{\n{inner}{update}{i}}}\n")
                }
            }
            S::Break(l) => format!("{i}break {l};\n"),
            S::Continue(l) => format!("{i}continue {l};\n"),
            S::Return(None) if self.tries > 0 => format!("{i}return Ok(Some(()));\n"),
            S::Return(None) => format!("{i}return Ok(());\n"),
            S::Return(Some(e)) => {
                let result = self.result.clone();
                let v = self.conv(e, &result);
                if self.tries > 0 {
                    format!("{i}return Ok(Some({v}));\n")
                } else {
                    format!("{i}return Ok({v});\n")
                }
            }
            S::Throw {
                site,
                thrown,
                message,
            } => {
                let parts: Vec<String> = message
                    .iter()
                    .map(|p| match p {
                        Part::Text(t) => format!("String::from({t:?})"),
                        Part::Value(v) if v.ty == Ty::Bool => {
                            format!(
                                "String::from(if {} {{ \"true\" }} else {{ \"false\" }})",
                                self.expr(v)
                            )
                        }
                        Part::Value(v) => format!("rt::num_to_string({})", self.num(v)),
                    })
                    .collect();
                let fault = match thrown {
                    Thrown::Error(kind) => {
                        format!("rt::Fault::throw({site}, rt::Throw::{kind}, &__m)")
                    }
                    Thrown::Status(name) => {
                        format!("rt::Fault::status({site}, status::{name}, __m)")
                    }
                };
                format!(
                    "{i}{{\n{i}    let __m: String = [{}].concat();\n{i}    return Err({fault});\n{i}}}\n",
                    parts.join(", ")
                )
            }
            S::Narrow { name, truthy, els } => {
                let filter = match truthy {
                    Some(t) => format!(".filter(|&{name}| {})", self.expr(t)),
                    None => String::new(),
                };
                format!(
                    "{i}let Some({name}) = {name}{filter} else {{\n{}{i}}};\n",
                    self.block(els, d + 1)
                )
            }
            S::Command { site, cmd } => {
                let call = match cmd {
                    Cmd::Insert {
                        entity,
                        handle,
                        record,
                        fields,
                    } => {
                        let mut ops = [
                            (uses_cx(entity), self.num(entity)),
                            (uses_cx(record), self.expr(record)),
                        ];
                        let lets = self.hoist(&mut ops);
                        let [(_, e), (_, r)] = ops;
                        if let Some(fields) = fields {
                            format!(
                                "{lets}cx.set({site}, {e}, cap.{handle}, &{fields:?}, rt::bytes(&{r}))"
                            )
                        } else {
                            format!("{lets}cx.insert({site}, {e}, cap.{handle}, rt::bytes(&{r}))")
                        }
                    }
                    Cmd::Remove { entity, handle } => {
                        let mut ops = [(uses_cx(entity), self.num(entity))];
                        let lets = self.hoist(&mut ops);
                        let [(_, e)] = ops;
                        format!("{lets}cx.remove({site}, {e}, cap.{handle})")
                    }
                    Cmd::Despawn(e) => {
                        let mut ops = [(uses_cx(e), self.num(e))];
                        let lets = self.hoist(&mut ops);
                        let [(_, e)] = ops;
                        format!("{lets}cx.despawn({site}, {e})")
                    }
                    Cmd::Attach { child, parent } => {
                        let mut ops = [
                            (uses_cx(child), self.num(child)),
                            (uses_cx(parent), self.num(parent)),
                        ];
                        let lets = self.hoist(&mut ops);
                        let [(_, c), (_, p)] = ops;
                        format!("{lets}cx.attach({site}, {c}, {p})")
                    }
                    Cmd::Detach(e) => {
                        let mut ops = [(uses_cx(e), self.num(e))];
                        let lets = self.hoist(&mut ops);
                        let [(_, e)] = ops;
                        format!("{lets}cx.detach({site}, {e})")
                    }
                };
                format!("{i}{call}?;\n")
            }
            S::Send {
                site,
                channel,
                record,
            } => {
                let mut ops = [(uses_cx(record), self.expr(record))];
                let lets = self.hoist(&mut ops);
                let [(_, r)] = ops;
                format!("{i}{lets}cx.send({site}, cap.{channel}, rt::bytes(&{r}))?;\n")
            }
            S::Block(b) => format!("{i}{{\n{}{i}}}\n", self.block(b, d + 1)),
            s => self.heap_stmt(s, d),
        }
    }

    fn term_shape(&self, term: usize) -> Shape {
        self.shape(self.columns[&term]).clone()
    }

    // ---- expressions ----

    fn num(&mut self, e: &Expr) -> String {
        self.conv(e, &Ty::NUM)
    }

    fn conv(&mut self, e: &Expr, to: &Ty) -> String {
        // A literal is written in the type it converts to when it is exactly that number.
        if let E::Num(v) = e.e
            && v.fract() == 0.0
            && !(v == 0.0 && v.is_sign_negative())
        {
            match to {
                Ty::Num(N::I32) if (-2147483648.0..2147483648.0).contains(&v) => {
                    return format!("({v}_i32)");
                }
                Ty::Num(N::U32) if (0.0..4294967296.0).contains(&v) => return format!("{v}_u32"),
                Ty::Num(N::F32) if v.abs() < 16777216.0 => return format!("{v:?}_f32"),
                _ => {}
            }
        }
        let s = self.expr(e);
        cv(s, &e.ty, to)
    }

    /// `v` stored in a field of `kind`, as a typed array stores it.
    fn store(&mut self, kind: FieldKind, v: &Expr) -> String {
        match kind {
            FieldKind::U8 => format!("rt::to_uint8({})", self.num(v)),
            FieldKind::I8 => format!("rt::to_int8({})", self.num(v)),
            FieldKind::U16 => format!("rt::to_uint16({})", self.num(v)),
            FieldKind::I16 => format!("rt::to_int16({})", self.num(v)),
            FieldKind::U32 => self.conv(v, &Ty::Num(N::U32)),
            FieldKind::I32 => self.conv(v, &Ty::Num(N::I32)),
            FieldKind::F32 => format!("rt::store_f32({})", self.conv(v, &Ty::Num(N::F32))),
            FieldKind::F64 => format!("rt::store_f64({})", self.num(v)),
            FieldKind::U64 | FieldKind::I64 => self.num(v),
            FieldKind::Entity => format!("rt::Entity::from_number({})", self.num(v)),
            FieldKind::Bool if v.ty.real() == Ty::Bool => format!("u8::from({})", self.expr(v)),
            FieldKind::Bool => format!("u8::from(rt::truthy({}))", self.num(v)),
        }
    }

    fn expr(&mut self, x: &Expr) -> String {
        match &x.e {
            E::Num(v) => lit(*v),
            E::Bool(b) => b.to_string(),
            E::Undefined => match x.ty.real() {
                Ty::Opt(_) => "None".into(),
                _ => "()".into(),
            },
            E::Local(n) => n.clone(),
            E::Cap(n) => format!("cap.{n}"),
            E::Neg(a) => format!("(-{})", self.num(a)),
            E::Not(a) => format!("(!{})", self.expr(a)),
            E::Truthy(a) => match a.ty.real() {
                Ty::Num(N::I32 | N::U32 | N::Index) => format!("({} != 0)", self.expr(a)),
                _ => format!("rt::truthy({})", self.num(a)),
            },
            E::Arith(op, a, b) => {
                let op = match op {
                    Arith::Add => "+",
                    Arith::Sub => "-",
                    Arith::Mul => "*",
                    Arith::Div => "/",
                    Arith::Rem => "%",
                };
                if x.ty == Ty::Num(N::F32) {
                    format!("({} {op} {})", self.expr(a), self.expr(b))
                } else {
                    format!("({} {op} {})", self.num(a), self.num(b))
                }
            }
            E::Bits(op, a, b) => {
                let (i32t, u32t) = (Ty::Num(N::I32), Ty::Num(N::U32));
                match op {
                    Bits::Or | Bits::And | Bits::Xor => {
                        let o = match op {
                            Bits::Or => "|",
                            Bits::And => "&",
                            _ => "^",
                        };
                        format!("({} {o} {})", self.conv(a, &i32t), self.conv(b, &i32t))
                    }
                    Bits::Shl => format!(
                        "({}).wrapping_shl({})",
                        self.conv(a, &i32t),
                        self.conv(b, &u32t)
                    ),
                    Bits::Shr => format!(
                        "({}).wrapping_shr({})",
                        self.conv(a, &i32t),
                        self.conv(b, &u32t)
                    ),
                    Bits::UShr => format!(
                        "({}).wrapping_shr({})",
                        self.conv(a, &u32t),
                        self.conv(b, &u32t)
                    ),
                }
            }
            E::BitNot(a) => format!("(!{})", self.conv(a, &Ty::Num(N::I32))),
            E::Cmp(c, a, b) => {
                let op = match c {
                    Cmp::Eq => "==",
                    Cmp::Ne => "!=",
                    Cmp::Lt => "<",
                    Cmp::Le => "<=",
                    Cmp::Gt => ">",
                    Cmp::Ge => ">=",
                };
                let same = a.ty == b.ty
                    && matches!(
                        a.ty,
                        Ty::Bool | Ty::Num(N::Index | N::I32 | N::U32 | N::F32)
                    );
                if same {
                    format!("({} {op} {})", self.expr(a), self.expr(b))
                } else {
                    format!("({} {op} {})", self.num(a), self.num(b))
                }
            }
            E::Logic(and, a, b) => {
                let op = if *and { "&&" } else { "||" };
                format!("({} {op} {})", self.expr(a), self.expr(b))
            }
            E::Pick(or, a, b) => {
                let t = self.temp();
                let av = self.num(a);
                let bv = self.num(b);
                let test = if *or {
                    format!("rt::truthy({t})")
                } else {
                    format!("!rt::truthy({t})")
                };
                format!("({{ let {t} = {av}; if {test} {{ {t} }} else {{ {bv} }} }})")
            }
            E::Coalesce(a, b) => {
                let t = self.temp();
                let Ty::Opt(inner) = &a.ty.real() else {
                    unreachable!("an optional value")
                };
                let av = self.expr(a);
                let some = cv(t.clone(), inner, &x.ty);
                let bv = self.conv(b, &x.ty);
                format!("(match {av} {{ Some({t}) => {some}, None => {bv} }})")
            }
            E::Cond(c, a, b) => {
                let c = self.expr(c);
                let av = self.conv(a, &x.ty);
                let bv = self.conv(b, &x.ty);
                format!("(if {c} {{ {av} }} else {{ {bv} }})")
            }
            E::Field(r, k) => {
                let (Ty::Rec(s) | Ty::Obj(s)) = r.ty.real() else {
                    unreachable!("a record")
                };
                let rv = self.expr(r);
                self.field(format!("({rv})"), s, *k)
            }
            E::OptField(r, k) => {
                let Ty::Opt(inner) = &r.ty.real() else {
                    unreachable!("an optional record")
                };
                let (Ty::Rec(s) | Ty::Obj(s)) = **inner else {
                    unreachable!("an optional record")
                };
                let rv = self.expr(r);
                let t = self.temp();
                let f = self.field(t.clone(), s, *k);
                format!("({rv}).map(|{t}| {f})")
            }
            E::IsNone(a) => format!("({}).is_none()", self.expr(a)),
            E::Column {
                term,
                field,
                elem,
                row,
            } => {
                let Shape::Layout { layout, .. } = self.term_shape(*term) else {
                    unreachable!("a term is a layout")
                };
                let f = &layout.fields[*field];
                let at = if f.count == 1 {
                    String::new()
                } else {
                    format!("[{elem}]")
                };
                let r = self.expr(row);
                read(
                    format!("t{term}[{r}].{}{at}", crate::check::ident(&f.name)),
                    f.kind,
                )
            }
            E::Len => "(chunk.len() as f64)".into(),
            E::Dt => "__dt".into(),
            E::Step => "__step".into(),
            E::EntityAt(row) => format!("chunk.entity({})", self.expr(row)),
            E::Math(name, xs) => self.math(name, xs),
            E::Fround(a) => format!("({} as f32)", self.num(a)),
            E::Call {
                f,
                args,
                caps,
                site,
            } => {
                let k = self.by_index[f];
                let callee = &self.m.functions[k].1;
                let params: Vec<Ty> = callee
                    .params
                    .iter()
                    .filter_map(|p| match p {
                        Param::Value(_, t) => Some(t.clone()),
                        Param::Cx => None,
                    })
                    .collect();
                let fields: Vec<String> = caps.iter().map(|c| format!("{c}: cap.{c}")).collect();
                let mut call = format!(
                    "{}(cx, hp, &Cap{k} {{ {} }}",
                    self.names[k],
                    fields.join(", ")
                );
                if let Some(site) = site {
                    let _ = write!(call, ", {site}");
                }
                let mut values: Vec<(bool, String)> = (args.iter().zip(&params))
                    .map(|(a, t)| (uses_cx(a), self.conv(a, t)))
                    .collect();
                let lets = self.hoist(&mut values);
                for (_, v) in values {
                    let _ = write!(call, ", {v}");
                }
                call.push_str(")?");
                block(lets, call)
            }
            E::Rust { f, args } => {
                let rf = self.m.rust_fns[*f].clone();
                let mut values: Vec<(bool, String)> =
                    args.iter().map(|a| (uses_cx(a), self.expr(a))).collect();
                let lets = self.hoist(&mut values);
                let mut call = Vec::new();
                if rf.host {
                    call.push("cx.host()".to_string());
                }
                for ((_, v), (_, t)) in values.into_iter().zip(&rf.params) {
                    call.push(match t {
                        RustTy::Layout { rust, .. } => self.layout_value(rust, &v),
                        _ => v,
                    });
                }
                let mut call = format!("crate::script::{}({})", raw(&rf.name), call.join(", "));
                if rf.fallible {
                    let _ = write!(call, ".map_err(|s| rt::Fault::rust({:?}, s))?", rf.name);
                }
                block(lets, call)
            }
            E::Script { id, args, site } => {
                let params = self.m.scripts[*id as usize].1.clone();
                let mut values = args.iter();
                let mut puts = Vec::new();
                for p in &params {
                    match p {
                        PTy::Cx(_) => {
                            puts.push("__a.extend_from_slice(&0u32.to_le_bytes());".to_string())
                        }
                        PTy::Val(Ty::Bool) => {
                            let v = values.next().expect("an argument");
                            puts.push(format!("__a.push(u8::from({}));", self.expr(v)));
                        }
                        PTy::Val(_) => {
                            let v = values.next().expect("an argument");
                            puts.push(format!(
                                "__a.extend_from_slice(&({}).to_le_bytes());",
                                self.num(v)
                            ));
                        }
                    }
                }
                let fid = self.script_id(*id);
                format!(
                    "({{ let mut __a: Vec<u8> = Vec::new(); {} cx.call_script({site}, {fid}, &__a)? }})",
                    puts.join(" ")
                )
            }
            E::Get {
                site,
                entity,
                handle,
                shape,
            } => {
                let rust = self.shape(*shape).rust().to_string();
                let mut ops = [(uses_cx(entity), self.num(entity))];
                let lets = self.hoist(&mut ops);
                let [(_, e)] = ops;
                block(
                    lets,
                    format!("cx.read::<{rust}>({site}, {e}, cap.{handle})?"),
                )
            }
            E::HasTag { site, entity, tag } => {
                let mut ops = [(uses_cx(entity), self.num(entity))];
                let lets = self.hoist(&mut ops);
                let [(_, e)] = ops;
                block(lets, format!("cx.has_tag({site}, {e}, {tag:?})?"))
            }
            E::Api {
                site,
                api,
                entry,
                input,
            } => {
                let Ty::Rec(out) = x.ty else {
                    unreachable!("an output record")
                };
                let rust = self.shape(out).rust().to_string();
                let mut ops = [(uses_cx(input), self.expr(input))];
                let lets = self.hoist(&mut ops);
                let [(_, i)] = ops;
                let call = format!("cx.api_call::<_, {rust}>({site}, cap.{api}, {entry}, &{i})?");
                block(lets, call)
            }
            E::Spawn { site, parts } => {
                let mut records: Vec<(bool, String)> = (parts.iter())
                    .map(|(_, r)| (uses_cx(r), self.expr(r)))
                    .collect();
                let lets = self.hoist(&mut records);
                let ps: Vec<String> = (parts.iter().zip(records))
                    .map(|((h, _), (_, r))| format!("(cap.{h}, rt::bytes(&{r}))"))
                    .collect();
                block(lets, format!("cx.spawn({site}, &[{}])?", ps.join(", ")))
            }
            E::Conv(a) => self.conv(a, &x.ty),
            E::Record {
                shape,
                fields,
                base,
            } => self.record(*shape, fields, *base),
            _ => self.heap_expr(x),
        }
    }

    /// Field `k` of record `r` of shape `s`, as a script reads it.
    fn field(&self, r: String, s: usize, k: usize) -> String {
        match self.shape(s) {
            Shape::Value { fields, .. } => format!("{r}.{}", crate::check::ident(&fields[k].0)),
            Shape::Object { fields, .. } => {
                format!("{r}.{}.get()", crate::check::ident(&fields[k].0))
            }
            Shape::Layout { layout, .. } => {
                let f = &layout.fields[k];
                read(format!("{r}.{}", crate::check::ident(&f.name)), f.kind)
            }
        }
    }

    fn record(&mut self, shape: usize, fields: &[(usize, Vec<Expr>)], base: Base) -> String {
        match self.shape(shape).clone() {
            Shape::Object { .. } => unreachable!("an object is made by `E::Object`"),
            Shape::Value {
                rust,
                fields: names,
            } => {
                let fs: Vec<String> = fields
                    .iter()
                    .map(|(k, vs)| {
                        let (n, t) = &names[*k];
                        format!("{}: {}", crate::check::ident(n), self.conv(&vs[0], t))
                    })
                    .collect();
                format!("{rust} {{ {} }}", fs.join(", "))
            }
            Shape::Layout { rust, layout } => {
                let t = self.temp();
                let start = match base {
                    Base::Default if layout.default.is_some() => format!("{rust}::defaults()"),
                    _ => "rt::zeroed()".into(),
                };
                let mut out = format!("({{ let mut {t}: {rust} = {start};");
                for (k, vs) in fields {
                    let f = &layout.fields[*k];
                    let name = crate::check::ident(&f.name);
                    for (j, v) in vs.iter().enumerate() {
                        let at = if f.count == 1 {
                            String::new()
                        } else {
                            format!("[{j}]")
                        };
                        if let Ty::Opt(inner) = v.ty.real() {
                            let _ = write!(out, " {}", self.store_element(&t, f, j, v, &inner));
                            continue;
                        }
                        let s = self.store(f.kind, v);
                        let _ = write!(out, " {t}.{name}{at} = {s};");
                    }
                }
                let _ = write!(out, " {t} }})");
                out
            }
        }
    }

    fn math(&mut self, name: &str, xs: &[Expr]) -> String {
        let mut a: Vec<String> = xs.iter().map(|x| self.num(x)).collect();
        match name {
            "abs" | "sqrt" | "floor" | "ceil" | "trunc" => format!("({}).{name}()", a[0]),
            "round" => format!("rt::js_round({})", a[0]),
            "sign" => format!("rt::sign({})", a[0]),
            "isInteger" => format!("rt::is_integer({})", a[0]),
            "min" | "max" => {
                if a.is_empty() {
                    return if name == "min" {
                        "f64::INFINITY".into()
                    } else {
                        "f64::NEG_INFINITY".into()
                    };
                }
                let first = a.remove(0);
                // `Math.min(x)` is `x` as a number; with more, folded pairwise.
                a.into_iter()
                    .fold(first, |acc, b| format!("rt::{name}({acc}, {b})"))
            }
            "imul" => {
                let (x, y) = (
                    self.conv(&xs[0], &Ty::Num(N::I32)),
                    self.conv(&xs[1], &Ty::Num(N::I32)),
                );
                format!("({x}).wrapping_mul({y})")
            }
            "clz32" => format!(
                "f64::from(({}).leading_zeros())",
                self.conv(&xs[0], &Ty::Num(N::U32))
            ),
            "pow" => format!("rt::pow({}, {})", a[0], a[1]),
            "hypot" => format!("rt::hypot({}, {})", a[0], a[1]),
            "atan2" => format!("rt::libm::atan2({}, {})", a[0], a[1]),
            _ => format!("rt::libm::{name}({})", a[0]),
        }
    }

    // ---- dispatch and description ----

    fn dispatch(&mut self) -> String {
        let mut chunks = String::new();
        let mut calls = String::new();
        for (k, (_, f)) in self.m.functions.iter().enumerate() {
            let id = self.id(k);
            let name = &self.names[k];
            let site = f.entry_site;
            if f.kind == Kind::System {
                let _ = writeln!(
                    chunks,
                    "        {id} => Cap{k}::read(&cx, {site}).and_then(|cap| {name}(&mut cx, &hp, &chunk, &cap)),"
                );
                continue;
            }
            // Records reach a helper only from compiled code: no checked entry passes them.
            let record = |t: &Ty| !matches!(t.real(), Ty::Num(_) | Ty::Bool | Ty::Void);
            let takes_record = f
                .params
                .iter()
                .any(|p| matches!(p, Param::Value(_, t) if record(t)));
            if f.kind == Kind::Helper && (takes_record || record(&f.result)) {
                continue;
            }
            let mut decode = Vec::new();
            let mut args = Vec::new();
            for (j, p) in f.params.iter().enumerate() {
                match p {
                    Param::Cx => decode.push("let _ = args.id()?;".to_string()),
                    Param::Value(_, t) => {
                        let v = format!("__p{j}");
                        let d = self.decode(t);
                        decode.push(format!("let {v} = {d};"));
                        args.push(v);
                    }
                }
            }
            let mut call_args = String::new();
            if f.recursive {
                let _ = write!(call_args, ", {site}");
            }
            call_args.extend(args.iter().map(|a| format!(", {a}")));
            let encode = self.encode(&f.result, f.kind);
            let _ = write!(
                calls,
                "        {id} => {{\n            {}\n            \
                 let r = Cap{k}::read(&cx, {site}).and_then(|cap| {name}(&mut cx, &hp, &cap{call_args}));\n            \
                 let v = rt::finish(&cx, r)?;\n            {encode}\n        }}\n",
                decode.join("\n            ")
            );
        }
        calls.push_str(&self.rust_calls());
        let run_chunk = if chunks.is_empty() {
            "fn run_chunk(_: u32, _: luna_abi::Chunk<'_>) -> Result<(), i32> {\n    Err(status::NOT_FOUND)\n}\n".to_string()
        } else {
            format!(
                "fn run_chunk(system: u32, chunk: luna_abi::Chunk<'_>) -> Result<(), i32> {{\n    \
                 let mut cx = rt::Call::new(chunk.host);\n    \
                 let hp = rt::Heap::new();\n    \
                 let chunk = rt::Chunk::new(chunk);\n    \
                 let r = match system {{\n{chunks}        _ => return Err(status::NOT_FOUND),\n    }};\n    \
                 rt::finish(&cx, r)\n}}\n"
            )
        };
        let call = if calls.is_empty() {
            "fn call(_: u32, _: Host, _: &[u8], _: &mut [u8]) -> Result<usize, i32> {\n    Err(status::NOT_FOUND)\n}\n".to_string()
        } else {
            format!(
                "fn call(function: u32, host: Host, args: &[u8], out: &mut [u8]) -> Result<usize, i32> {{\n    \
                 if function == rt::Writer::PENDING {{\n        return rt::Writer::pending(out);\n    }}\n    \
                 let mut cx = rt::Call::new(host);\n    \
                 let hp = rt::Heap::new();\n    \
                 let mut args = rt::Reader::new(args);\n    \
                 let mut out = rt::Writer::new(out);\n    \
                 match function {{\n{calls}        _ => return Err(status::NOT_FOUND),\n    }}\n    \
                 Ok(out.finish())\n}}\n"
            )
        };
        format!("{run_chunk}\n{call}")
    }

    /// The id of the trampoline of exported function `e`.
    fn export_id(&self, e: usize) -> u32 {
        self.script_id((self.m.scripts.len() + e) as u32)
    }

    /// The id of public function `r` of the Rust part.
    fn rust_id(&self, r: usize) -> u32 {
        self.export_id(self.m.exports.len() + r)
    }

    /// `layout!` struct `rust` built field by field from `v`, a record of its layout.
    fn layout_value(&self, rust: &str, v: &str) -> String {
        let all = self.m.rust.iter().flat_map(|c| &c.components);
        let desc = all.map(|(_, d)| d).find(|d| d["rust"] == rust);
        let layout = desc.and_then(Layout::from_json);
        let fields = layout
            .iter()
            .flat_map(|l| &l.fields)
            .map(|f| format!("{}: __l.{}", f.name, crate::check::ident(&f.name)));
        format!(
            "{{ let __l = {v}; {rust} {{ {} }} }}",
            fields.collect::<Vec<_>>().join(", ")
        )
    }

    /// The dispatch's arms of the Rust part's public functions, which interpreted code calls
    /// through their bindings.
    fn rust_calls(&self) -> String {
        let mut out = String::new();
        for (r, f) in self.m.rust_fns.iter().enumerate() {
            let id = self.rust_id(r);
            let mut decode = Vec::new();
            let mut args = Vec::new();
            if f.host {
                args.push("host".to_string());
            }
            for (j, (_, t)) in f.params.iter().enumerate() {
                let read = match t {
                    RustTy::Num("f64") => "args.number()?".to_string(),
                    RustTy::Num("f32") => "(args.number()? as f32)".to_string(),
                    RustTy::Num("i32") => "rt::to_int32(args.number()?)".to_string(),
                    RustTy::Num(_) => "rt::to_uint32(args.number()?)".to_string(),
                    RustTy::Bool => "args.boolean()?".to_string(),
                    RustTy::Layout { rust, .. } => format!("args.record::<{rust}>()?"),
                    RustTy::Unit => "()".to_string(),
                };
                decode.push(format!("let __p{j} = {read};"));
                args.push(format!("__p{j}"));
            }
            let mut call = format!("crate::script::{}({})", raw(&f.name), args.join(", "));
            if f.fallible {
                let _ = write!(
                    call,
                    ".map_err(|s| rt::rust_failed(host, {:?}, s))?",
                    f.name
                );
            }
            let encode = match f.result {
                RustTy::Num("f64") => "out.number(v)?;",
                RustTy::Num(_) => "out.number(f64::from(v))?;",
                RustTy::Bool => "out.boolean(v)?;",
                _ => "let _ = v;",
            };
            let _ = write!(
                out,
                "        {id} => {{\n            {}\n            let v = {call};\n            {encode}\n        }}\n",
                decode.join("\n            ")
            );
        }
        out
    }

    /// For a module crate of Rust and JavaScript: what the library adds inside its module
    /// (the records of the Rust part's layouts, the compiled bodies the Rust part calls) and
    /// the module `ts` beside it (the script part's components and exported functions).
    fn parts(&self) -> (String, String) {
        let Some(rust) = self.m.rust else {
            return Default::default();
        };
        let mut inner = String::new();
        for (_, d) in &rust.components {
            let path = d["rust"].as_str().unwrap_or_default();
            let _ = writeln!(
                inner,
                "const _: () = luna_abi::is_layout::<{path}>();\n\
                 // SAFETY: a `layout!` struct, which the line above checks, is scalars laid out\n\
                 // without padding.\n\
                 unsafe impl rt::Plain for {path} {{}}"
            );
        }
        let mut ts = String::from(
            "\n/// The script part as the Rust part uses it: its components as structs and its\n\
             /// exported functions as functions.\n\
             #[allow(clippy::all, unused_mut, unused_imports)]\npub mod ts {\n    use luna_js_rt as rt;\n",
        );
        for l in &self.m.ts {
            if rust
                .components
                .iter()
                .any(|(_, d)| d["name"] == l.name.as_str())
            {
                continue;
            }
            let name = l.name.rsplit("::").next().unwrap_or(&l.name);
            let fields: Vec<String> = (l.fields.iter())
                .map(|f| {
                    let t = f.kind.rust();
                    let t = if f.count == 1 {
                        t.to_string()
                    } else {
                        format!("[{t}; {}]", f.count)
                    };
                    format!("        pub {}: {t},", crate::check::ident(&f.name))
                })
                .collect();
            let mut desc = l.json();
            desc["flags"] = serde_json::json!([]);
            let _ = write!(
                ts,
                "\n    /// Component `{full}` of the script part.\n    #[repr(C)]\n    \
                 #[derive(Clone, Copy, Debug, PartialEq)]\n    pub struct {name} {{\n{}\n    }}\n\n    \
                 impl {name} {{\n        pub const NAME: &'static str = {full:?};\n\n        \
                 /// The descriptor the script part registers it by, for the Rust part to\n        \
                 /// register it first.\n        \
                 pub fn descriptor() -> String {{\n            {desc:?}.to_string()\n        }}\n    }}\n",
                fields.join("\n"),
                full = l.name,
                desc = desc.to_string(),
            );
        }
        let rust_ty = |c: char| match c {
            'b' => "bool",
            'e' => "u64",
            'v' => "()",
            _ => "f64",
        };
        for (e, (key, x)) in self.m.exports.iter().enumerate() {
            let params: Vec<String> = (x.params.iter())
                .map(|(n, c)| format!("{}: {}", crate::check::ident(n), rust_ty(*c)))
                .collect();
            let names: Vec<String> = x
                .params
                .iter()
                .map(|(n, _)| crate::check::ident(n))
                .collect();
            let result = rust_ty(x.result);
            // The compiled body gives an entity's bits as a number, which the wrapper checks.
            let body_result = if x.result == 'e' { "f64" } else { result };
            let sig = format!(
                "__host: luna_abi::Host{}",
                params.iter().map(|p| format!(", {p}")).collect::<String>()
            );
            // The compiled body, called directly when the App runs this source compiled and
            // the body needs nothing a call into the library sets up.
            let direct = self.m.functions.iter().enumerate().find(|(_, (_, f))| {
                let crossing = |t: &Ty, c: char| match c {
                    'b' => *t == Ty::Bool,
                    'v' => *t == Ty::Void,
                    _ => matches!(t.real(), Ty::Num(_)),
                };
                f.key == *key
                    && f.captures.is_empty()
                    && f.enums.is_empty()
                    && f.cells.is_none()
                    && f.params.len() == x.params.len()
                    && (f.params.iter().zip(&x.params))
                        .all(|(p, (_, c))| matches!(p, Param::Value(_, t) if crossing(t, *c)))
                    && crossing(&f.result, x.result)
            });
            if let Some((k, (_, f))) = direct {
                let mut args = String::new();
                if f.recursive {
                    let _ = write!(args, ", {}", f.entry_site);
                }
                args.extend(
                    f.params
                        .iter()
                        .zip(&x.params)
                        .map(|(p, (n, c))| {
                            let v = crate::check::ident(n);
                            match (p, c) {
                                (Param::Value(_, t), 'e') => {
                                    cv(format!("({v} as f64)"), &Ty::NUM, t)
                                }
                                (Param::Value(_, t), 'n') => cv(v, &Ty::NUM, t),
                                _ => v,
                            }
                        })
                        .map(|a| format!(", {a}")),
                );
                let back = match x.result {
                    'e' | 'n' => cv("v".into(), &f.result, &Ty::NUM),
                    _ => "v".into(),
                };
                let _ = write!(
                    inner,
                    "\n/// `{key}` compiled, as the Rust part calls it.\n\
                     pub(crate) fn ts_{e}({sig}) -> Result<{body_result}, i32> {{\n    \
                     let mut cx = rt::Call::new(__host);\n    let hp = rt::Heap::new();\n    \
                     let r = Cap{k}::read(&cx, {site}).and_then(|cap| {name}(&mut cx, &hp, &cap{args}));\n    \
                     rt::finish(&cx, r).map(|v| {back})\n}}\n",
                    site = f.entry_site,
                    name = self.names[k],
                );
            }
            let puts: String = (x.params.iter())
                .map(|(n, c)| {
                    let v = crate::check::ident(n);
                    match c {
                        'b' => format!("__a.push(u8::from({v})); "),
                        'e' => format!("__a.extend_from_slice(&({v} as f64).to_le_bytes()); "),
                        _ => format!("__a.extend_from_slice(&{v}.to_le_bytes()); "),
                    }
                })
                .collect();
            let shown = serde_json::to_string(&x.name).expect("a string");
            let take = match x.result {
                'b' => "Ok(__o[0] != 0)".to_string(),
                'e' => format!("rt::entity_result(__host, {shown}, f64::from_le_bytes(__o))"),
                'v' => "Ok(())".to_string(),
                _ => "Ok(f64::from_le_bytes(__o))".to_string(),
            };
            let checked = if x.result == 'e' {
                format!(".and_then(|v| rt::entity_result(__host, {shown}, v))")
            } else {
                String::new()
            };
            let first = match direct {
                Some(_) => format!(
                    "        if __host.script_compiled() {{\n            \
                     return super::luna_compiled::ts_{e}(__host{}){checked};\n        }}\n",
                    names.iter().map(|n| format!(", {n}")).collect::<String>()
                ),
                None => String::new(),
            };
            let _ = write!(
                ts,
                "\n    /// The script part's exported function `{name}`: its compiled body when the \
                 App runs\n    /// the module compiled, else the interpreted one through the trampoline.\n    \
                 pub fn {name}({sig}) -> Result<{result}, i32> {{\n        \
                 let _nested = rt::Nested::enter(__host, {shown})?;\n{first}        \
                 let mut __a: Vec<u8> = Vec::new();\n        {puts}\n        \
                 let mut __o = [0u8; 8];\n        \
                 __host.call_script({id}, &__a, &mut __o)?;\n        {take}\n    }}\n",
                name = crate::check::ident(&x.name),
                id = self.export_id(e),
            );
            let _ = rust_ty;
        }
        ts.push_str("}\n");
        (inner, ts)
    }

    /// A parameter of type `t` read from the arguments: a number, a boolean, a handler's
    /// argument record or an entry's input record.
    fn decode(&self, t: &Ty) -> String {
        match t {
            Ty::Bool => "args.boolean()?".into(),
            Ty::Rec(s) => match self.shape(*s) {
                Shape::Layout { rust, .. } => format!("args.record::<{rust}>()?"),
                Shape::Value { rust, fields } => {
                    let fs: Vec<String> = fields
                        .iter()
                        .map(|(n, t)| format!("{}: {}", crate::check::ident(n), self.decode(t)))
                        .collect();
                    format!("{rust} {{ {} }}", fs.join(", "))
                }
                Shape::Object { .. } => unreachable!("an object does not cross"),
            },
            _ => "args.number()?".into(),
        }
    }

    /// The value `v` of type `t` written to the output: a number, a boolean, or an array of
    /// them as its length and its elements.
    fn encode_value(&self, v: String, t: &Ty) -> String {
        match &t.real() {
            Ty::Bool => format!("out.boolean({v})?;"),
            Ty::Arr(el) => {
                let x = self.encode_value("__x".into(), el);
                format!(
                    "{{ let __a = {v}; out.id(__a.len() as u32)?; let mut __i = 0usize; \
                     while let Some(__x) = __a.at(__i) {{ __i += 1; {x} }} }}"
                )
            }
            t => format!("out.number({})?;", cv(v, t, &Ty::NUM)),
        }
    }

    /// The result `v` of type `t` written to the output.
    fn encode(&self, t: &Ty, kind: Kind) -> String {
        match &t.real() {
            Ty::Void => "let _ = v;".into(),
            Ty::Bool | Ty::Num(_) | Ty::Arr(_) => self.encode_value("v".into(), t),
            Ty::Obj(s) => {
                let Shape::Object { fields, .. } = self.shape(*s) else {
                    unreachable!("an object's shape")
                };
                let fs: Vec<String> = fields
                    .iter()
                    .map(|(n, t)| {
                        self.encode_value(format!("v.{}.get()", crate::check::ident(n)), t)
                    })
                    .collect();
                fs.join(" ")
            }
            Ty::Rec(s) => match self.shape(*s) {
                Shape::Layout { .. } if kind == Kind::ApiEntry => "out.record(&v)?;".into(),
                // As `desc_type` describes it: each field read as the interpreter reads it.
                Shape::Layout { layout, .. } => (layout.fields.iter())
                    .map(|f| {
                        let v = read(format!("v.{}", crate::check::ident(&f.name)), f.kind);
                        match f.kind {
                            FieldKind::Bool => format!("out.boolean({v})?;"),
                            FieldKind::F32 => format!("out.number(f64::from({v}))?;"),
                            _ => format!("out.number({v})?;"),
                        }
                    })
                    .collect::<Vec<_>>()
                    .join(" "),
                Shape::Value { fields, .. } => fields
                    .iter()
                    .map(|(n, t)| self.encode_value(format!("v.{}", crate::check::ident(n)), t))
                    .collect::<Vec<_>>()
                    .join(" "),
                Shape::Object { .. } => unreachable!("an object is held by reference"),
            },
            _ => "let _ = v;".into(),
        }
    }
}

/// The library's description, its functions numbered from `ids` up and the interpreted
/// functions it calls after them.
pub(crate) fn description(m: &Module, ids: u32) -> String {
    let shapes = m.shapes;
    let mut functions = Vec::new();
    // The enums the functions were compiled against, each once, in the order met.
    let mut enums: Vec<&crate::ir::Enum> = Vec::new();
    for (k, (_, f)) in m.functions.iter().enumerate() {
        let read = f.enums.iter().map(|e| {
            let known = enums.iter().position(|x| *x == e);
            known.unwrap_or_else(|| {
                enums.push(e);
                enums.len() - 1
            })
        });
        let read: Vec<usize> = read.collect();
        let caps: Vec<Value> = f
            .captures
            .iter()
            .map(|(n, c)| json!([n, capture_type(*c)]))
            .collect();
        let mut d = json!({
            "key": f.key, "kind": f.kind.name(),
            "id": ids + k as u32, "captures": caps, "enums": read,
        });
        if let Some((_, used)) = &f.cells {
            d["cells"] = json!(used);
        }
        match f.kind {
            Kind::System => {}
            Kind::ApiEntry => {
                d["params"] = json!(["cx"]);
                d["result"] = json!("void");
            }
            _ => {
                let params: Vec<Value> = f
                    .params
                    .iter()
                    .map(|p| match p {
                        Param::Cx => json!("cx"),
                        Param::Value(_, t) => desc_type(shapes, t),
                    })
                    .collect();
                d["params"] = json!(params);
                d["result"] = desc_type(shapes, &f.result);
            }
        }
        functions.push(d);
    }
    for (j, (key, params)) in m.scripts.iter().enumerate() {
        let params: Vec<Value> = params
            .iter()
            .map(|p| match p {
                PTy::Cx(_) => json!("cx"),
                PTy::Val(t) => desc_type(shapes, t),
            })
            .collect();
        functions.push(json!({
            "key": key, "kind": "script", "id": ids + (m.functions.len() + j) as u32,
            "params": params, "result": "void",
        }));
    }
    let sites: Vec<Value> = m.sites.iter().map(|(k, o)| json!([k, o])).collect();
    let (mut components, mut channels): (Vec<Value>, Vec<Value>) = (Vec::new(), Vec::new());
    for (_, f) in m.functions {
        for (l, channel) in &f.handles {
            let list = if *channel {
                &mut channels
            } else {
                &mut components
            };
            let j = l.json();
            if !list.contains(&j) {
                list.push(j);
            }
        }
    }
    let cells: Vec<Value> = (m.cells.iter())
        .map(|(name, function, file)| json!({ "name": name, "function": function, "file": file }))
        .collect();
    let interpreted: Vec<Value> = (m.interpreted.iter())
        .map(|(key, reason, detail)| json!([key, reason, detail]))
        .collect();
    let enums: Vec<Value> = (enums.iter())
        .map(|e| json!({ "file": e.file, "name": e.name, "members": e.members }))
        .collect();
    let mut d = json!({
        (crate::DESCRIPTION_VERSION_FIELD): crate::DESCRIPTION_VERSION,
        "build": "", "module": m.name,
        "fingerprint": format!("{:016x}", m.fingerprint), "contracts": m.contracts,
        "functions": functions, "interpreted": interpreted,
        "sites": sites, "cells": cells, "layouts": { "components": components, "channels": channels, "apis": m.apis },
        "enums": enums,
    });
    if let Some(rust) = m.rust {
        let first = ids + (m.functions.len() + m.scripts.len()) as u32;
        let exports = m.exports.iter().enumerate().map(|(e, (key, x))| {
            let params: String = x.params.iter().map(|(_, c)| *c).collect();
            json!({
                "key": key, "name": x.name, "id": first + e as u32,
                "sig": format!("{params}:{}", x.result),
            })
        });
        let first = first + m.exports.len() as u32;
        let functions = m.rust_fns.iter().enumerate().map(|(r, f)| {
            let doc = rust.functions.iter().find(|(n, _)| *n == f.name);
            let params: Vec<Value> = f.params.iter().map(|(n, t)| json!([n, t.json()])).collect();
            json!({
                "name": f.name, "id": first + r as u32, "host": f.host, "params": params,
                "result": f.result.json(), "fallible": f.fallible,
                "doc": doc.map_or(&Value::Null, |(_, v)| &v["doc"]),
            })
        });
        d["exports"] = Value::Array(exports.collect());
        d["rust"] = json!({
            "components": rust.components.iter().map(|(_, d)| d).collect::<Vec<_>>(),
            "functions": functions.collect::<Vec<_>>(),
            "exports": m.exports.iter().map(|(_, x)| x.json()).collect::<Vec<_>>(),
        });
    }
    serde_json::to_string(&d).expect("JSON serializes")
}

/// The Rust part's function `name` as a path segment: raw when Rust reserves the word.
fn raw(name: &str) -> String {
    match crate::check::ident(name) == name {
        true => name.to_string(),
        false => format!("r#{name}"),
    }
}

/// Constant `x` stored in a field of `kind`.
fn store_const(kind: FieldKind, x: f64) -> String {
    let e = lit(x);
    match kind {
        FieldKind::U8 => format!("rt::to_uint8({e})"),
        FieldKind::I8 => format!("rt::to_int8({e})"),
        FieldKind::U16 => format!("rt::to_uint16({e})"),
        FieldKind::I16 => format!("rt::to_int16({e})"),
        FieldKind::U32 => format!("rt::to_uint32({e})"),
        FieldKind::I32 => format!("rt::to_int32({e})"),
        FieldKind::F32 => format!("({e} as f32)"),
        FieldKind::F64 => e,
        // `BigInt(x)`: an integer (the runtime refuses any other default when it registers).
        FieldKind::U64 if x.fract() == 0.0 && (0.0..18446744073709551616.0).contains(&x) => {
            format!("{x:.0}_u64")
        }
        FieldKind::I64
            if x.fract() == 0.0 && (-9223372036854775808.0..9223372036854775808.0).contains(&x) =>
        {
            format!("({x:.0}_i64)")
        }
        FieldKind::U64 => "0_u64".into(),
        FieldKind::I64 => "0_i64".into(),
        FieldKind::Entity => format!("rt::Entity::from_number({e})"),
        FieldKind::Bool => format!("u8::from(rt::truthy({e}))"),
    }
}
