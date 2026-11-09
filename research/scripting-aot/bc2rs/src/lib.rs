//! Prototype A: QuickJS-NG bytecode to Rust.
//!
//! [`generate`] loads a script module on QuickJS-NG, reads each system's `run` closure's
//! bytecode out of the engine's private structures ([`qjs`]), and translates it to a Rust
//! function ([`translate`]). The generated module lists, per system, a fingerprint of the
//! bytecode and what each captured variable must hold; [`Link`] checks both against the live
//! closure when the module is loaded, so a changed script or a changed binding keeps the
//! system interpreted.

pub mod decode;
pub mod ops;
pub mod qjs;
pub mod translate;

use std::collections::HashMap;
use std::fmt::Write;

use rquickjs::{Ctx, Function, Object, Value, qjs as sys};
use translate::{Cv, Layout};

/// FNV-1a over the instructions, with atoms by name, so it does not depend on atom numbering.
pub fn fingerprint(insns: &[decode::Insn], atom: impl Fn(u32) -> String) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mut eat = |b: &[u8]| {
        for &x in b {
            h = (h ^ x as u64).wrapping_mul(0x100_0000_01b3);
        }
    };
    for n in insns {
        eat(n.op.as_bytes());
        eat(&n.a.to_le_bytes());
        eat(&(n.target as u64).to_le_bytes());
        if n.atom != 0 {
            eat(atom(n.atom).as_bytes());
        }
    }
    h
}

/// What a captured variable's value is, for the translator and the link checks.
pub fn classify<'js>(v: &Value<'js>, is_const: bool, layouts: &mut Vec<Layout>) -> Cv {
    if let Some(n) = v.as_number() {
        return if is_const { Cv::Const(n) } else { Cv::MutNum };
    }
    if !is_const {
        return Cv::Other("a `let` that is not a number".into());
    }
    let Some(o) = v.as_object() else {
        return Cv::Other(format!("a {}", v.type_name()));
    };
    if let Ok(desc) = o.get::<_, Object>("desc")
        && o.get::<_, f64>("id").is_ok()
    {
        let name: String = desc.get("name").unwrap_or_default();
        if let Some(k) = layouts.iter().position(|l| l.name == name) {
            return Cv::Handle(k);
        }
        let size: usize = desc.get("size").unwrap_or(0);
        let fields: Vec<Object> = desc.get("fields").unwrap_or_default();
        let fields = fields
            .iter()
            .map(|f| {
                (
                    f.get("name").unwrap_or_default(),
                    f.get("offset").unwrap_or(0),
                    f.get("kind").unwrap_or_default(),
                )
            })
            .collect();
        layouts.push(Layout { name, size, fields });
        return Cv::Handle(layouts.len() - 1);
    }
    // SAFETY: a live value of this context.
    let class = unsafe { sys::JS_GetClassID(v.as_raw()) };
    if class == FLOAT64_ARRAY_CLASS {
        let len: usize = o.get("length").unwrap_or(0);
        return Cv::F64Arr(len);
    }
    Cv::Other("an object".into())
}

/// `JS_CLASS_FLOAT64_ARRAY` in this QuickJS-NG.
pub const FLOAT64_ARRAY_CLASS: u32 = 33;

/// One `run` closure read and decoded, with its captured variables classified.
pub struct Closure {
    pub fun: qjs::Function,
    pub insns: Vec<decode::Insn>,
    pub atoms: HashMap<u32, String>,
    pub cvs: Vec<Cv>,
    pub fingerprint: u64,
}

impl Closure {
    /// Reads closure `f` of `ctx`.
    pub fn read<'js>(
        ctx: &Ctx<'js>,
        f: &Function<'js>,
        layouts: &mut Vec<Layout>,
    ) -> Result<Closure, String> {
        let raw = ctx.as_raw().as_ptr();
        // SAFETY: a live function of this context, under its lock.
        let fun = unsafe { qjs::Function::read(raw, f.as_raw()) }?;
        let insns = decode::decode(&fun.code, &ops::table())?;
        let atoms: HashMap<u32, String> = insns
            .iter()
            .filter(|n| n.atom != 0)
            .map(|n| (n.atom, qjs::atom_name(raw, n.atom)))
            .collect();
        let fingerprint = fingerprint(&insns, |a| atoms[&a].clone());
        let cvs = (0..fun.closure_vars.len())
            .map(|k| {
                // SAFETY: the closure's own captured variable.
                let v =
                    unsafe { Value::from_raw(ctx.clone(), sys::JS_DupValue(raw, *fun.slot(k))) };
                if v.type_of() == rquickjs::Type::Uninitialized {
                    return Cv::Other("an uninitialized binding".into());
                }
                classify(&v, fun.closure_vars[k].is_const, layouts)
            })
            .collect();
        Ok(Closure {
            fun,
            insns,
            atoms,
            cvs,
            fingerprint,
        })
    }
}

/// The Rust source module for the script `q` has loaded: every system it can translate, the
/// others as comments saying why not.
pub fn generate(q: &rt_quickjs::Qjs) -> String {
    let systems = q.systems();
    let mut layouts = Vec::new();
    let mut fns = String::new();
    let mut table = String::new();
    let mut compiled = 0;
    q.ctx.with(|ctx| {
        // Layouts of every handle the systems' terms name, found through their closures.
        let closures: Vec<Result<Closure, String>> = q
            .runs
            .iter()
            .map(|r| Closure::read(&ctx, &r.clone().restore(&ctx).unwrap(), &mut layouts))
            .collect();
        for (k, (sys, cl)) in systems.iter().zip(&closures).enumerate() {
            let result = cl.as_ref().map_err(|e| e.clone()).and_then(|cl| {
                let terms = sys
                    .terms
                    .iter()
                    .map(
                        |(name, w)| match layouts.iter().position(|l| &l.name == name) {
                            Some(l) => Ok((l, *w)),
                            None => Err(format!(
                                "the term {name} has no handle among the captured variables"
                            )),
                        },
                    )
                    .collect::<Result<Vec<_>, String>>()?;
                let cpool: Vec<Option<f64>> = cl
                    .fun
                    .cpool
                    .iter()
                    .map(|v| (v.tag == sys::JS_TAG_FLOAT64 as i64).then(|| unsafe { v.u.float64 }))
                    .collect();
                let input = translate::Input {
                    name: &sys.name,
                    insns: &cl.insns,
                    atoms: &cl.atoms,
                    cvs: &cl.cvs,
                    cpool: &cpool,
                    layouts: &layouts,
                    terms: &terms,
                    var_count: cl.fun.var_count,
                };
                translate::translate(&input, k)
            });
            match result {
                Ok(code) => {
                    compiled += 1;
                    fns.push_str(&code);
                    let cl = cl.as_ref().unwrap();
                    let needs: Vec<String> = cl
                        .cvs
                        .iter()
                        .map(|c| match c {
                            Cv::Handle(l) => format!("Need::Handle({:?})", layouts[*l].name),
                            Cv::Const(v) => format!("Need::Const({:#x})", v.to_bits()),
                            Cv::MutNum => "Need::Num".into(),
                            Cv::F64Arr(n) => format!("Need::F64Array({n})"),
                            Cv::Other(_) => "Need::Any".into(),
                        })
                        .collect();
                    writeln!(
                        table,
                        "    Some(System {{ name: {:?}, fingerprint: {:#x}, needs: &[{}] }}),",
                        sys.name,
                        cl.fingerprint,
                        needs.join(", ")
                    )
                    .unwrap();
                }
                Err(why) => {
                    writeln!(
                        table,
                        "    // {}: not translated: {why}\n    None,",
                        sys.name
                    )
                    .unwrap();
                }
            }
        }
    });
    let mut out = String::new();
    writeln!(
        out,
        "// @generated by bc2rs from the QuickJS-NG bytecode of scripts/bench.ts's systems.\n\
         // {compiled} of {} systems translated. Do not edit.\n\n\
         use bench::aot::{{self, Col}};\nuse bench::Chunk;\nuse crate::rt::{{Cx, Exit, Need, System}};\n\n\
         macro_rules! fuel {{\n    ($cx:expr) => {{\n        if FUEL && $cx.burn() {{\n            return Err(Exit::Limit);\n        }}\n    }};\n}}\n",
        systems.len()
    )
    .unwrap();
    writeln!(out, "/// Per system (by registration index): what linking checks.\npub const SYSTEMS: &[Option<System>] = &[\n{table}];\n").unwrap();
    out.push_str("pub fn run<const FUEL: bool>(sys: usize, cx: &mut Cx<FUEL>, c: &Chunk) -> Result<f64, Exit> {\n    match sys {\n");
    for (k, _) in systems.iter().enumerate() {
        if fns.contains(&format!("fn sys_{k}<")) {
            writeln!(out, "        {k} => sys_{k}(cx, c),").unwrap();
        }
    }
    out.push_str("        _ => Err(Exit::Fallback),\n    }\n}\n\n");
    out.push_str(&fns);
    out
}
