//! What generated code runs against: the live closure's captured variables, the World ids of
//! its handles, the global `Math` check, and the fuel counter. [`link`] builds a [`Cx`] for a
//! system after checking the closure against what the translator saw.

use bc2rs::translate::{Cv, Layout};
use rquickjs::{Ctx, Function, Object, Value, qjs};

/// How a compiled call ends other than with a result.
#[derive(Debug)]
pub enum Exit {
    /// A check failed before anything ran: run the call interpreted.
    Fallback,
    /// The script threw (`TypeError: ...`), as the interpreter would at the same point.
    Throw(String),
    /// Out of fuel.
    Limit,
}

impl Exit {
    pub fn type_error(why: &str) -> Exit {
        Exit::Throw(format!("TypeError: {why}"))
    }
}

/// What a captured variable must hold for the compiled function to run.
pub enum Need {
    Handle(&'static str),
    /// A `const` number, by its bits.
    Const(u64),
    Num,
    F64Array(usize),
    /// Not used by the compiled code.
    Any,
}

pub struct System {
    pub name: &'static str,
    pub fingerprint: u64,
    pub needs: &'static [Need],
}

/// A linked system's view of its closure.
pub struct Cx<const FUEL: bool> {
    ctx: *mut qjs::JSContext,
    var_refs: *mut *mut u8,
    ids: Vec<u32>,
    arrs: Vec<(*mut f64, usize)>,
    /// The global `Math` and its functions when linked, compared at entry.
    math: Vec<(&'static str, *mut std::ffi::c_void)>,
    math_obj: *mut std::ffi::c_void,
    /// Checkpoints left before the next interrupt, as QuickJS-NG counts them.
    counter: i32,
    pub interrupts: u64,
    pub limit: u64,
}

const MATH_FNS: [&str; 8] = [
    "sqrt", "abs", "floor", "ceil", "trunc", "fround", "min", "max",
];

fn ptr(v: &Value) -> *mut std::ffi::c_void {
    // SAFETY: reading the pointer of an object value.
    unsafe { v.as_raw().u.ptr }
}

fn math<'js>(ctx: &Ctx<'js>) -> Option<(Object<'js>, Vec<Value<'js>>)> {
    let m: Object = ctx.globals().get("Math").ok()?;
    let fs = MATH_FNS
        .iter()
        .map(|f| m.get::<_, Value>(*f).ok())
        .collect::<Option<Vec<_>>>()?;
    Some((m, fs))
}

impl<const FUEL: bool> Cx<FUEL> {
    /// The pvalue of captured variable `k`.
    #[inline(always)]
    fn slot(&self, k: usize) -> *mut qjs::JSValue {
        // SAFETY: the linked closure's var_refs, alive while the module is loaded.
        unsafe {
            (*self.var_refs.add(k))
                .add(24)
                .cast::<*mut qjs::JSValue>()
                .read()
        }
    }

    #[inline(always)]
    pub fn id(&self, k: usize) -> u32 {
        self.ids[k]
    }

    #[inline(always)]
    pub fn arr(&self, k: usize) -> (*mut f64, usize) {
        self.arrs[k]
    }

    pub fn is_num(&self, k: usize) -> bool {
        // SAFETY: see `slot`.
        let tag = unsafe { (*self.slot(k)).tag };
        tag == qjs::JS_TAG_INT as i64 || tag == qjs::JS_TAG_FLOAT64 as i64
    }

    /// A `let` number (checked to be one at entry).
    #[inline(always)]
    pub fn num(&self, k: usize) -> f64 {
        // SAFETY: see `slot`.
        let v = unsafe { *self.slot(k) };
        if v.tag == qjs::JS_TAG_INT as i64 {
            unsafe { v.u.int32 as f64 }
        } else {
            unsafe { v.u.float64 }
        }
    }

    /// Stores a number into a `let`, as QuickJS-NG stores numbers: an int32 when it is one.
    #[inline(always)]
    pub fn set_num(&mut self, k: usize, x: f64) {
        let v = if x.fract() == 0.0
            && x >= i32::MIN as f64
            && x <= i32::MAX as f64
            && !(x == 0.0 && x.is_sign_negative())
        {
            qjs::JSValue {
                u: qjs::JSValueUnion { int32: x as i32 },
                tag: qjs::JS_TAG_INT as i64,
            }
        } else {
            qjs::JSValue {
                u: qjs::JSValueUnion { float64: x },
                tag: qjs::JS_TAG_FLOAT64 as i64,
            }
        };
        // SAFETY: the slot holds a number (checked at entry), which owns nothing to free.
        unsafe { *self.slot(k) = v };
    }

    /// Whether the global `Math` and its functions are still the ones linked.
    pub fn math_is_builtin(&self) -> bool {
        // SAFETY: under the runtime's lock, inside a call of the module.
        let ctx = unsafe { Ctx::from_raw(std::ptr::NonNull::new(self.ctx).unwrap()) };
        match math(&ctx) {
            Some((m, fs)) => {
                ptr(&m.into_value()) == self.math_obj
                    && fs.iter().zip(&self.math).all(|(f, (_, p))| ptr(f) == *p)
            }
            None => false,
        }
    }

    /// Checkpoints counted so far.
    pub fn checkpoints(&self) -> u64 {
        self.interrupts * 10_000 + (10_000 - self.counter) as u64
    }

    /// One checkpoint: QuickJS-NG's interrupt counter, which calls the interrupt handler every
    /// 10,000. True when the fuel is gone.
    #[inline(always)]
    pub fn burn(&mut self) -> bool {
        self.counter -= 1;
        if self.counter > 0 {
            return false;
        }
        self.counter = 10_000;
        self.interrupts += 1;
        self.interrupts > self.limit
    }
}

/// Builds the context of `sys` for closure `run`, or says why the system stays interpreted.
pub fn link<'js, const FUEL: bool>(
    ctx: &Ctx<'js>,
    sys: &System,
    run: &Function<'js>,
) -> Result<Cx<FUEL>, String> {
    let mut layouts: Vec<Layout> = Vec::new();
    let cl = bc2rs::Closure::read(ctx, run, &mut layouts)?;
    if cl.fingerprint != sys.fingerprint {
        return Err("the bytecode changed since it was translated".into());
    }
    if cl.cvs.len() != sys.needs.len() {
        return Err("the captured variables changed".into());
    }
    let mut ids = vec![0; sys.needs.len()];
    let mut arrs = vec![(std::ptr::null_mut(), 0); sys.needs.len()];
    let raw = ctx.as_raw().as_ptr();
    for (k, (need, cv)) in sys.needs.iter().zip(&cl.cvs).enumerate() {
        // SAFETY: the closure's own captured variable.
        let v = unsafe { Value::from_raw(ctx.clone(), qjs::JS_DupValue(raw, *cl.fun.slot(k))) };
        match (need, cv) {
            (Need::Any, _) => {}
            (Need::Handle(name), Cv::Handle(l)) if layouts[*l].name == *name => {
                ids[k] = v
                    .as_object()
                    .unwrap()
                    .get::<_, u32>("id")
                    .map_err(|e| e.to_string())?;
            }
            (Need::Const(bits), Cv::Const(x)) if x.to_bits() == *bits => {}
            (Need::Num, Cv::MutNum) => {}
            (Need::F64Array(n), Cv::F64Arr(m)) if n == m => {
                let mut off = 0;
                let mut len = 0;
                let mut bpe = 0;
                // SAFETY: a Float64Array of this context; the buffer outlives the module, as
                // the binding is a `const`.
                unsafe {
                    let buf =
                        qjs::JS_GetTypedArrayBuffer(raw, v.as_raw(), &mut off, &mut len, &mut bpe);
                    let mut size = 0;
                    let data = qjs::JS_GetArrayBuffer(raw, &mut size, buf);
                    qjs::JS_FreeValue(raw, buf);
                    if data.is_null() {
                        return Err("a detached Float64Array".into());
                    }
                    arrs[k] = (data.add(off as usize).cast::<f64>(), len as usize / 8);
                }
            }
            _ => {
                return Err(format!(
                    "captured variable {k} no longer holds what was translated"
                ));
            }
        }
    }
    let (m, fs) = math(ctx).ok_or("no global Math")?;
    Ok(Cx {
        ctx: raw,
        var_refs: cl.fun.var_refs,
        ids,
        arrs,
        math: MATH_FNS
            .iter()
            .zip(&fs)
            .map(|(n, f)| (*n, ptr(f)))
            .collect(),
        math_obj: ptr(&m.into_value()),
        counter: 10_000,
        interrupts: 0,
        limit: u64::MAX,
    })
}
