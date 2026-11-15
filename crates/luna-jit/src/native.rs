//! The native lowering: the flat form through Cranelift to machine code in memory of its own,
//! writable while it is compiled and executable after, freed when the code drops.

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use cranelift_codegen::Context;
use cranelift_codegen::ir::condcodes::{FloatCC, IntCC};
use cranelift_codegen::ir::immediates::{Ieee32, Ieee64};
use cranelift_codegen::ir::{
    AbiParam, Block, FuncRef, InstBuilder, MemFlagsData, SigRef, Signature, Type, Value, types,
};
use cranelift_codegen::settings::{self, Configurable};
use cranelift_frontend::{FunctionBuilder, FunctionBuilderContext, Variable};
use cranelift_jit::{JITBuilder, JITModule};
use cranelift_module::{FuncId, Linkage, Module, default_libcall_names};

use crate::flat::{Bin, Callee, Func, Lowered, Mem, St, T, Un, X};
use crate::rt::RT;

/// How many modules' code is in memory.
pub(crate) static LIVE: AtomicUsize = AtomicUsize::new(0);

/// A module's generated code.
pub(crate) struct Code {
    /// Dropped by `Drop`, which frees the code's memory.
    module: Option<JITModule>,
    /// Each function's address, in the order of the lowered functions.
    pub(crate) functions: Vec<*const u8>,
    pub(crate) times: Vec<Duration>,
    pub(crate) bytes: usize,
}

// SAFETY: once compiled, the module is only dropped, and `functions` points at code that is
// read-only and executable from then on.
unsafe impl Send for Code {}
unsafe impl Sync for Code {}

impl Drop for Code {
    fn drop(&mut self) {
        if let Some(module) = self.module.take() {
            // SAFETY: the library that owns the code is dropped once nothing runs or links
            // its functions, so no address in `functions` is used again.
            unsafe { module.free_memory() };
            LIVE.fetch_sub(1, Ordering::Relaxed);
        }
    }
}

fn ty(t: T) -> Type {
    match t {
        T::I32 => types::I32,
        T::I64 => types::I64,
        T::F32 => types::F32,
        T::F64 => types::F64,
    }
}

/// The signature a runtime function's letters name.
fn signature(module: &JITModule, sig: &str) -> Signature {
    let pointer = module.target_config().pointer_type();
    let one = |c: char| {
        AbiParam::new(match c {
            'i' => types::I32,
            'l' => types::I64,
            'f' => types::F32,
            'd' => types::F64,
            _ => pointer,
        })
    };
    let (params, result) = sig.split_once(':').unwrap_or((sig, ""));
    let mut s = module.make_signature();
    s.params.extend(params.chars().map(one));
    s.returns.extend(result.chars().map(one));
    s
}

/// Compiles the functions of `l`, but for each typed function `kept` gives an address: that
/// function is code kept from an earlier load, which calls of it go to, and neither it nor
/// its entry wrapper is compiled.
pub(crate) fn compile(l: &Lowered, kept: &[usize]) -> Result<Code, String> {
    let fail = |e: &dyn std::fmt::Display| e.to_string();
    let mut flags = settings::builder();
    let set = [
        ("opt_level", "speed"),
        ("is_pic", "false"),
        ("use_colocated_libcalls", "false"),
        // Debug builds check every function the lowering writes.
        (
            "enable_verifier",
            if cfg!(debug_assertions) {
                "true"
            } else {
                "false"
            },
        ),
    ];
    for (k, v) in set {
        flags.set(k, v).map_err(|e| fail(&e))?;
    }
    let isa = cranelift_native::builder().map_err(|e| fail(&e))?;
    let isa = isa
        .finish(settings::Flags::new(flags))
        .map_err(|e| fail(&e))?;
    // shortcut: Cranelift's own memory (writable, then executable when finalised), which a
    // hardened macOS process may not map; reserve one MAP_JIT region there when luna ships
    // on macOS with the typed tier on.
    let mut module = JITModule::new(JITBuilder::with_isa(isa, default_libcall_names()));
    let mut ids = Vec::new();
    for (k, f) in l.funcs.iter().enumerate() {
        let mut sig = module.make_signature();
        let params = f.locals[..f.params].iter();
        sig.params.extend(params.map(|t| AbiParam::new(ty(*t))));
        sig.returns
            .extend(f.result.iter().map(|t| AbiParam::new(ty(*t))));
        let id = module.declare_function(&format!("f{k}"), Linkage::Local, &sig);
        ids.push((id.map_err(|e| fail(&e))?, sig));
    }
    // The functions that are not compiled: the kept ones and their wrappers.
    let mut skip = vec![false; l.funcs.len()];
    for (k, e) in l.entries.iter().enumerate() {
        if kept.get(k).is_some_and(|at| *at != 0) {
            skip[k] = true;
            skip[e.func.unwrap_or(k)] = true;
        }
    }
    let mut ctx = module.make_context();
    let mut builder = FunctionBuilderContext::new();
    let (mut times, mut bytes) = (Vec::new(), 0);
    for (k, (f, (id, sig))) in l.funcs.iter().zip(&ids).enumerate() {
        if skip[k] {
            times.push(Duration::ZERO);
            continue;
        }
        let start = Instant::now();
        ctx.func.signature = sig.clone();
        Tx::function(&mut module, &mut ctx, &mut builder, &ids, kept, f);
        module
            .define_function(*id, &mut ctx)
            .map_err(|e| format!("{e:?}"))?;
        bytes += ctx.compiled_code().map_or(0, |c| c.code_buffer().len());
        module.clear_context(&mut ctx);
        times.push(start.elapsed());
    }
    module.finalize_definitions().map_err(|e| fail(&e))?;
    let functions = (ids.iter().zip(&skip))
        .map(|((id, _), skip)| match skip {
            true => std::ptr::null(),
            false => module.get_finalized_function(*id),
        })
        .collect();
    LIVE.fetch_add(1, Ordering::Relaxed);
    Ok(Code {
        module: Some(module),
        functions,
        times,
        bytes,
    })
}

/// One function being translated.
struct Tx<'b> {
    b: FunctionBuilder<'b>,
    module: &'b mut JITModule,
    ids: &'b [(FuncId, Signature)],
    /// Per typed function, the address of its code kept from an earlier load, or 0.
    kept: &'b [usize],
    /// The signatures of the kept functions called so far.
    kept_signatures: HashMap<usize, SigRef>,
    vars: Vec<Variable>,
    /// Where a `Br` to each label around goes, and whether one was written.
    labels: HashMap<u32, (Block, bool)>,
    functions: HashMap<usize, FuncRef>,
    signatures: HashMap<usize, SigRef>,
    result: Option<T>,
    /// The block that returns after a fault, once a check needs it.
    bail: Option<Block>,
    pointer: Type,
}

impl<'b> Tx<'b> {
    fn function(
        module: &'b mut JITModule,
        ctx: &'b mut Context,
        builder: &'b mut FunctionBuilderContext,
        ids: &'b [(FuncId, Signature)],
        kept: &'b [usize],
        f: &Func,
    ) {
        let pointer = module.target_config().pointer_type();
        let mut b = FunctionBuilder::new(&mut ctx.func, builder);
        let entry = b.create_block();
        b.append_block_params_for_function_params(entry);
        b.switch_to_block(entry);
        let vars: Vec<Variable> = f.locals.iter().map(|t| b.declare_var(ty(*t))).collect();
        for (k, t) in f.locals.iter().enumerate() {
            // Every local starts at zero, a parameter at its argument.
            let v = match k < f.params {
                true => b.block_params(entry)[k],
                false => zero(&mut b, *t),
            };
            b.def_var(vars[k], v);
        }
        let mut tx = Tx {
            b,
            module,
            ids,
            kept,
            kept_signatures: HashMap::new(),
            vars,
            labels: HashMap::new(),
            functions: HashMap::new(),
            signatures: HashMap::new(),
            result: f.result,
            bail: None,
            pointer,
        };
        if tx.stmts(&f.body) {
            tx.ret(None);
        }
        if let Some(bail) = tx.bail {
            tx.b.switch_to_block(bail);
            tx.b.set_cold_block(bail);
            tx.ret(None);
        }
        tx.b.seal_all_blocks();
        let config = tx.module.target_config();
        tx.b.finalize(config);
    }

    /// Returns `x`, or zero when the function returns a value and none is given.
    fn ret(&mut self, x: Option<&X>) {
        let v = match (x, self.result) {
            (Some(x), _) => Some(self.x(x)),
            (None, Some(t)) => Some(zero(&mut self.b, t)),
            (None, None) => None,
        };
        self.b.ins().return_(v.as_slice());
    }

    /// Translates `body`; false when control never runs off its end.
    fn stmts(&mut self, body: &[St]) -> bool {
        body.iter().all(|s| self.stmt(s))
    }

    /// Translates `s`; false when control never passes it.
    fn stmt(&mut self, s: &St) -> bool {
        match s {
            St::Set(l, x) => {
                let v = self.x(x);
                self.b.def_var(self.vars[*l as usize], v);
            }
            St::Store(mem, at, offset, x) => {
                let (at, v) = (self.x(at), self.x(x));
                let (flags, offset) = (flags(), *offset as i32);
                match mem {
                    Mem::U8 | Mem::I8 => self.b.ins().istore8(flags, v, at, offset),
                    Mem::U16 | Mem::I16 => self.b.ins().istore16(flags, v, at, offset),
                    _ => self.b.ins().store(flags, v, at, offset),
                };
            }
            St::Call { dst, f, args } => {
                let args: Vec<Value> = args.iter().map(|a| self.x(a)).collect();
                let call = match f {
                    Callee::Fn(k) if self.kept.get(*k).is_some_and(|at| *at != 0) => {
                        let sig = match self.kept_signatures.get(k) {
                            Some(s) => *s,
                            None => {
                                let s = self.b.import_signature(self.ids[*k].1.clone());
                                *self.kept_signatures.entry(*k).or_insert(s)
                            }
                        };
                        let at = self.b.ins().iconst(self.pointer, self.kept[*k] as i64);
                        self.b.ins().call_indirect(sig, at, &args)
                    }
                    Callee::Fn(k) => {
                        let f = match self.functions.get(k) {
                            Some(f) => *f,
                            None => {
                                let f =
                                    (self.module).declare_func_in_func(self.ids[*k].0, self.b.func);
                                *self.functions.entry(*k).or_insert(f)
                            }
                        };
                        self.b.ins().call(f, &args)
                    }
                    Callee::Rt(k) => {
                        let sig = match self.signatures.get(k) {
                            Some(s) => *s,
                            None => {
                                let s = signature(self.module, RT[*k].sig);
                                let s = self.b.import_signature(s);
                                *self.signatures.entry(*k).or_insert(s)
                            }
                        };
                        let at = (RT[*k].addr)() as i64;
                        let at = self.b.ins().iconst(self.pointer, at);
                        self.b.ins().call_indirect(sig, at, &args)
                    }
                };
                if let Some(l) = dst {
                    let v = self.b.inst_results(call)[0];
                    self.b.def_var(self.vars[*l as usize], v);
                }
            }
            St::Check => {
                let cx = self.b.use_var(self.vars[0]);
                let fault = self.b.ins().load(types::I32, flags(), cx, 0);
                let bail = match self.bail {
                    Some(b) => b,
                    None => *self.bail.insert(self.b.create_block()),
                };
                let on = self.b.create_block();
                self.b.ins().brif(fault, bail, &[], on, &[]);
                self.b.switch_to_block(on);
            }
            St::If(c, then, els) => {
                let c = self.x(c);
                let (yes, no, after) = (
                    self.b.create_block(),
                    self.b.create_block(),
                    self.b.create_block(),
                );
                self.b.ins().brif(c, yes, &[], no, &[]);
                let mut falls = false;
                for (block, body) in [(yes, then), (no, els)] {
                    self.b.switch_to_block(block);
                    // A throw, or a return out of the code around: off the hot path.
                    if matches!(body.last(), Some(St::Return(None))) {
                        self.b.set_cold_block(block);
                    }
                    if self.stmts(body) {
                        self.b.ins().jump(after, &[]);
                        falls = true;
                    }
                }
                if !falls {
                    return false;
                }
                self.b.switch_to_block(after);
            }
            St::Block(label, body) => {
                let after = self.b.create_block();
                self.labels.insert(*label, (after, false));
                let falls = self.stmts(body);
                if falls {
                    self.b.ins().jump(after, &[]);
                }
                // Nothing follows a block that neither ends nor is left by its label.
                let left = self.labels.remove(label).is_some_and(|(_, left)| left);
                if !(falls || left) {
                    return false;
                }
                self.b.switch_to_block(after);
            }
            St::Loop(label, body) => {
                let top = self.b.create_block();
                self.b.ins().jump(top, &[]);
                self.b.switch_to_block(top);
                self.labels.insert(*label, (top, false));
                let falls = self.stmts(body);
                self.labels.remove(label);
                return falls;
            }
            St::Br(label) => {
                let to = self.labels.get_mut(label).expect("a label around");
                to.1 = true;
                let to = to.0;
                self.b.ins().jump(to, &[]);
                return false;
            }
            St::Return(x) => {
                self.ret(x.as_ref());
                return false;
            }
        }
        true
    }

    fn x(&mut self, x: &X) -> Value {
        match x {
            X::I32(v) => self.b.ins().iconst(types::I32, i64::from(*v)),
            X::I64(v) => self.b.ins().iconst(types::I64, *v),
            X::F32(bits) => self.b.ins().f32const(Ieee32::with_bits(*bits)),
            X::F64(bits) => self.b.ins().f64const(Ieee64::with_bits(*bits)),
            X::Local(l) => self.b.use_var(self.vars[*l as usize]),
            X::Un(op, a) => {
                let a = self.x(a);
                let i = self.b.ins();
                match op {
                    Un::Eqz => {
                        let c = i.icmp_imm_s(IntCC::Equal, a, 0);
                        self.b.ins().uextend(types::I32, c)
                    }
                    Un::Clz => i.clz(a),
                    Un::Extend => i.uextend(types::I64, a),
                    Un::F64FromI32 => i.fcvt_from_sint(types::F64, a),
                    Un::F64FromU32 | Un::F64FromU64 => i.fcvt_from_uint(types::F64, a),
                    Un::F64FromF32 => i.fpromote(types::F64, a),
                    Un::F32FromF64 => i.fdemote(types::F32, a),
                    Un::Neg => i.fneg(a),
                    Un::Abs => i.fabs(a),
                    Un::Sqrt => i.sqrt(a),
                    Un::Floor => i.floor(a),
                    Un::Ceil => i.ceil(a),
                    Un::Trunc => i.trunc(a),
                }
            }
            X::Bin(op, t, a, b) => {
                let (a, b) = (self.x(a), self.x(b));
                let float = matches!(t, T::F32 | T::F64);
                let i = self.b.ins();
                let compare = |int: IntCC, float_cc: FloatCC| (int, float_cc);
                let (int, float_cc) = match op {
                    Bin::Add if float => return i.fadd(a, b),
                    Bin::Sub if float => return i.fsub(a, b),
                    Bin::Mul if float => return i.fmul(a, b),
                    Bin::Div => return i.fdiv(a, b),
                    Bin::Add => return i.iadd(a, b),
                    Bin::Sub => return i.isub(a, b),
                    Bin::Mul => return i.imul(a, b),
                    Bin::And => return i.band(a, b),
                    Bin::Or => return i.bor(a, b),
                    Bin::Xor => return i.bxor(a, b),
                    Bin::Shl => return i.ishl(a, b),
                    Bin::ShrS => return i.sshr(a, b),
                    Bin::ShrU => return i.ushr(a, b),
                    Bin::Eq => compare(IntCC::Equal, FloatCC::Equal),
                    Bin::Ne => compare(IntCC::NotEqual, FloatCC::NotEqual),
                    Bin::Lt => compare(IntCC::SignedLessThan, FloatCC::LessThan),
                    Bin::Le => compare(IntCC::SignedLessThanOrEqual, FloatCC::LessThanOrEqual),
                    Bin::Gt => compare(IntCC::SignedGreaterThan, FloatCC::GreaterThan),
                    Bin::Ge => {
                        compare(IntCC::SignedGreaterThanOrEqual, FloatCC::GreaterThanOrEqual)
                    }
                    Bin::LtU => compare(IntCC::UnsignedLessThan, FloatCC::LessThan),
                    Bin::LeU => compare(IntCC::UnsignedLessThanOrEqual, FloatCC::LessThanOrEqual),
                    Bin::GtU => compare(IntCC::UnsignedGreaterThan, FloatCC::GreaterThan),
                    Bin::GeU => compare(
                        IntCC::UnsignedGreaterThanOrEqual,
                        FloatCC::GreaterThanOrEqual,
                    ),
                };
                let c = if float {
                    i.fcmp(float_cc, a, b)
                } else {
                    i.icmp(int, a, b)
                };
                self.b.ins().uextend(types::I32, c)
            }
            X::Load(mem, at, offset) => {
                let at = self.x(at);
                let (flags, offset) = (flags(), *offset as i32);
                let i = self.b.ins();
                match mem {
                    Mem::U8 => i.uload8(types::I32, flags, at, offset),
                    Mem::I8 => i.sload8(types::I32, flags, at, offset),
                    Mem::U16 => i.uload16(types::I32, flags, at, offset),
                    Mem::I16 => i.sload16(types::I32, flags, at, offset),
                    Mem::I32 => i.load(types::I32, flags, at, offset),
                    Mem::I64 => i.load(types::I64, flags, at, offset),
                    Mem::F32 => i.load(types::F32, flags, at, offset),
                    Mem::F64 => i.load(types::F64, flags, at, offset),
                }
            }
            X::Select(c, a, b) => {
                let (c, a, b) = (self.x(c), self.x(a), self.x(b));
                self.b.ins().select(c, a, b)
            }
        }
    }
}

/// Loads and stores of any alignment that never trap: the lowering addresses only rows of the
/// chunk, the frame, the arguments and the call record.
fn flags() -> MemFlagsData {
    MemFlagsData::new().with_notrap()
}

fn zero(b: &mut FunctionBuilder, t: T) -> Value {
    match t {
        T::I32 | T::I64 => b.ins().iconst(ty(t), 0),
        T::F32 => b.ins().f32const(Ieee32::with_bits(0)),
        T::F64 => b.ins().f64const(Ieee64::with_bits(0)),
    }
}
