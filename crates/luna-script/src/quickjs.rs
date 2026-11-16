//! The QuickJS-NG backend: one runtime and context per script module, the `luna` runtime
//! evaluated first, columns as external `ArrayBuffer`s detached after each call, and fuel,
//! memory and stack limits for sandboxed modules.

use std::cell::Cell;
use std::mem::ManuallyDrop;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use luna_abi::status;
use luna_app::Limits;
use rquickjs::function::{Flat, Rest};
use rquickjs::loader::{Loader, Resolver};
use rquickjs::{
    Array, ArrayBuffer, Context, Ctx, Error, FromJs, Function, Module, Object, Persistent, Runtime,
    Value, qjs,
};

use crate::backend::{CONTRACT, ChunkCall, Engine, Feed, RUNTIME, prelude, thrown};
use crate::raw::{Arg, Buf, Fail, Kind, RAW, RawFn, Ret, Shared};
use crate::source::{CONTRACT_RUNTIME, Program};

/// How often QuickJS-NG calls the interrupt handler: every this many checkpoints.
const CHECKPOINTS_PER_INTERRUPT: u64 = 10_000;
/// QuickJS-NG's stack limit; wasm32 needs one, since QuickJS cannot find the stack's end there.
/// Calls from a module's Rust part into its TypeScript leave room for it.
const STACK: usize = luna_script_rt::SCRIPT_STACK;

/// What a sandboxed module may still spend in this frame, in interrupts; shared by its
/// replicas, so a frame's fuel is the module's whatever the thread count.
struct Fuel {
    left: AtomicU64,
    per_frame: u64,
    /// Set when it ran out; the call in progress ends with `LIMIT`.
    out: AtomicBool,
}

impl Fuel {
    fn refill(&self) {
        self.left.store(self.per_frame, Ordering::Release);
        self.out.store(false, Ordering::Release);
    }

    /// The interrupt handler: true stops the script.
    fn burn(&self) -> bool {
        let spent = self
            .left
            .try_update(Ordering::AcqRel, Ordering::Acquire, |n| n.checked_sub(1));
        if spent.is_err() {
            self.out.store(true, Ordering::Release);
        }
        spent.is_err()
    }
}

/// Resolves imports and loads modules from the script module's program, whose imports were
/// checked when it was built.
struct Load(Arc<Program>);

impl Resolver for Load {
    fn resolve<'js>(
        &mut self,
        _: &Ctx<'js>,
        base: &str,
        name: &str,
        _: Option<rquickjs::loader::ImportAttributes<'js>>,
    ) -> rquickjs::Result<String> {
        if name == "luna" {
            return Ok(name.into());
        }
        let found = self.0.link(base, name).map(str::to_string);
        found.ok_or_else(|| {
            let why = "a script module imports only `luna`, its own files by relative paths \
                       and the contract modules of the modules it requires, by literal names";
            Error::new_resolving_message(base, name, why)
        })
    }
}

impl Loader for Load {
    fn load<'js>(
        &mut self,
        ctx: &Ctx<'js>,
        name: &str,
        _: Option<rquickjs::loader::ImportAttributes<'js>>,
    ) -> rquickjs::Result<Module<'js, rquickjs::module::Declared>> {
        let code = self.0.code(name).ok_or_else(|| {
            Error::new_loading_message(name, "not a file of the module or a contract module")
        })?;
        Module::declare(ctx.clone(), name, code)
    }
}

/// The JS values the engine keeps between calls.
struct Kept {
    /// The runtime's raw object, with its entry points.
    raw: Persistent<Object<'static>>,
    /// The entry module's exports, once evaluated.
    exports: Option<Persistent<Object<'static>>>,
}

/// A script module's QuickJS-NG runtime and context. Its JS values are used only inside
/// `Context::with`, which holds the runtime's lock.
pub(crate) struct QuickJs {
    kept: ManuallyDrop<Mutex<Kept>>,
    ctx: Context,
    _rt: Runtime,
    sandbox: Option<Limits>,
    fuel: Arc<Fuel>,
    program: Arc<Program>,
}

// SAFETY: the kept values are touched only under the runtime's lock (`Context::with`),
// including when they are dropped.
unsafe impl Send for QuickJs {}
unsafe impl Sync for QuickJs {}

impl Drop for QuickJs {
    fn drop(&mut self) {
        // SAFETY: dropped once, under the runtime's lock.
        self.ctx
            .with(|_| unsafe { ManuallyDrop::drop(&mut self.kept) });
    }
}

/// The text of a caught exception (name, message and stack) and its status.
fn caught(ctx: &Ctx, e: Error) -> Fail {
    if matches!(e, Error::WouldBlock) {
        let why = "a promise was still pending when the call returned";
        return (status::PANIC, why.into());
    }
    if !matches!(e, Error::Exception) {
        return (status::PANIC, e.to_string());
    }
    let v = ctx.catch();
    let Some(o) = v.as_object() else {
        let text = ctx
            .json_stringify(v)
            .ok()
            .flatten()
            .and_then(|s| s.to_string().ok());
        return (
            status::PANIC,
            format!("threw {}", text.unwrap_or_else(|| "a value".into())),
        );
    };
    let text = |k: &str| {
        o.get::<_, Option<String>>(k)
            .ok()
            .flatten()
            .unwrap_or_default()
    };
    let code = o.get::<_, Option<i32>>("status").ok().flatten();
    thrown(&text("name"), &text("message"), &text("stack"), code)
}

/// `v`, or the value its promise settled to within the call.
fn settle(v: Value) -> rquickjs::Result<Value> {
    match v.as_promise() {
        Some(p) => p.finish::<Value>(),
        None => Ok(v),
    }
}

/// An external `ArrayBuffer` over `len` bytes at `ptr`, which JS cannot write if `read_only`.
///
/// # Safety
/// The bytes must stay valid until the buffer is detached.
unsafe fn external<'js>(
    ctx: &Ctx<'js>,
    ptr: *const u8,
    len: usize,
    read_only: bool,
) -> rquickjs::Result<ArrayBuffer<'js>> {
    unsafe {
        let ptr = if len == 0 {
            std::ptr::NonNull::dangling().as_ptr()
        } else {
            ptr as *mut u8
        };
        let raw = ctx.as_raw().as_ptr();
        let v = qjs::JS_NewArrayBuffer(raw, ptr, len as _, 0, None, std::ptr::null_mut(), false);
        if qjs::JS_IsException(v) {
            return Err(Error::Exception);
        }
        if read_only {
            qjs::JS_SetImmutableArrayBuffer(v, true);
        }
        let v = Value::from_raw(ctx.clone(), v);
        Ok(ArrayBuffer::from_value(v).expect("an ArrayBuffer"))
    }
}

thread_local! {
    /// The context whose raw function runs on this thread: a trampoline from compiled code
    /// that function called runs in it, since its runtime's lock is held already.
    static NESTED: Cell<*mut qjs::JSContext> = const { Cell::new(std::ptr::null_mut()) };
}

/// Calls raw function `f` with the runtime's arguments.
fn call_raw<'js>(
    ctx: &Ctx<'js>,
    shared: &Shared,
    f: &RawFn,
    values: &[Value<'js>],
) -> rquickjs::Result<Value<'js>> {
    let mut args = Vec::with_capacity(f.args.len());
    for (k, kind) in f.args.iter().enumerate() {
        let v = values.get(k);
        args.push(match kind {
            Kind::Num => Arg::Num(v.and_then(Value::as_number).unwrap_or(f64::NAN)),
            Kind::Text => {
                let s = v.and_then(Value::as_string).map(|s| s.to_string());
                Arg::Text(s.transpose()?.unwrap_or_default())
            }
            Kind::Bytes => {
                let b = v.and_then(|v| ArrayBuffer::from_value(v.clone()));
                let raw = b.as_ref().and_then(ArrayBuffer::as_raw);
                let (at, len) =
                    raw.map_or((std::ptr::null_mut(), 0), |p| (p.as_ptr().cast(), p.len()));
                // SAFETY: a buffer of this context, which `values` keep alive through the call.
                // The raw function holds a slice of it only while no JavaScript runs (a
                // compiled call copies its buffers in and out around the trampolines), and the
                // runtime passes distinct buffers to one call.
                Arg::Bytes(unsafe { Buf::new(at, len) })
            }
            Kind::Ids => {
                let ids = v.map(|v| Vec::<u32>::from_js(ctx, v.clone()));
                Arg::Ids(ids.transpose()?.unwrap_or_default())
            }
        });
    }
    let outer = NESTED.replace(ctx.as_raw().as_ptr());
    let r = shared.raw(f.raw, &mut args);
    NESTED.set(outer);
    drop(args);
    let buffer = |b: Vec<u8>| ArrayBuffer::new(ctx.clone(), b).map(|b| b.into_value());
    Ok(match r {
        Ret::Undefined => Value::new_undefined(ctx.clone()),
        Ret::Num(n) => Value::new_number(ctx.clone(), n),
        Ret::Text(s) => rquickjs::String::from_str(ctx.clone(), &s)?.into_value(),
        Ret::Bytes(b) => buffer(b)?,
        Ret::Events(ev) => {
            let a = Array::new(ctx.clone())?;
            a.set(0, ev.next)?;
            a.set(1, ev.size)?;
            a.set(2, ArrayBuffer::new(ctx.clone(), ev.headers)?)?;
            a.set(3, buffer(ev.records)?)?;
            a.set(4, buffer(ev.payloads)?)?;
            a.set(5, ArrayBuffer::new(ctx.clone(), ev.offsets)?)?;
            a.into_value()
        }
    })
}

/// Puts the raw functions and the status table on `raw`.
fn install<'js>(ctx: &Ctx<'js>, raw: &Object<'js>, shared: &Arc<Shared>) -> rquickjs::Result<()> {
    let statuses = Object::new(ctx.clone())?;
    for (code, name) in status::ALL {
        statuses.set(name, code)?;
    }
    raw.set("statuses", statuses)?;
    for f in RAW {
        let s = shared.clone();
        let call = move |ctx: Ctx<'js>, args: Rest<Value<'js>>| call_raw(&ctx, &s, f, &args.0);
        raw.set(f.name, Function::new(ctx.clone(), call)?)?;
    }
    Ok(())
}

/// One call of a system's `run` over the chunk call's columns, detached when it returns.
fn run_chunk<'js>(
    ctx: &Ctx<'js>,
    run: &Function<'js>,
    system: u32,
    c: &ChunkCall,
    dt: f64,
    step: f64,
) -> rquickjs::Result<()> {
    let mut buffers = Vec::with_capacity(c.columns.len() + 2);
    // SAFETY (for every buffer): the chunk's rows stay valid while the script runs, and the
    // buffers are detached before it returns.
    let ents = unsafe { external(ctx, c.entities, c.rows * 8, true)? };
    buffers.push(ents.clone());
    let columns = Array::new(ctx.clone())?;
    for (k, &(p, len, read_only)) in c.columns.iter().enumerate() {
        let b = unsafe { external(ctx, p, len, read_only)? };
        columns.set(k, b.clone())?;
        buffers.push(b);
    }
    let marks = match c.marks {
        None => Value::new_undefined(ctx.clone()),
        Some(p) => {
            let b = unsafe { external(ctx, p, c.rows, false)? };
            buffers.push(b.clone());
            b.into_value()
        }
    };
    // Eight arguments: a tuple of arguments holds seven.
    let last = Flat((step, c.nans));
    let r = run.call::<_, Value>((system, c.rows as u32, ents, columns, marks, dt, last));
    let r = r.and_then(settle);
    for b in &mut buffers {
        b.detach();
    }
    r.map(|_| ())
}

impl QuickJs {
    /// A fresh runtime and context with the globals pruned, the raw functions bound and the
    /// `luna` runtime evaluated; with fuel, memory and stack limits when `sandbox` is given.
    pub(crate) fn new(
        program: Arc<Program>,
        shared: Arc<Shared>,
        sandbox: Option<&Limits>,
    ) -> Result<QuickJs, String> {
        let per_frame =
            sandbox.map_or(1, |l| (l.fuel_per_frame / CHECKPOINTS_PER_INTERRUPT).max(1));
        let fuel = Arc::new(Fuel {
            left: AtomicU64::new(per_frame),
            per_frame,
            out: AtomicBool::new(false),
        });
        Self::with_fuel(program, shared, sandbox.cloned(), fuel)
    }

    fn with_fuel(
        program: Arc<Program>,
        shared: Arc<Shared>,
        sandbox: Option<Limits>,
        fuel: Arc<Fuel>,
    ) -> Result<QuickJs, String> {
        let fail = |e: Error| e.to_string();
        let rt = Runtime::new().map_err(fail)?;
        rt.set_max_stack_size(STACK);
        if let Some(limits) = &sandbox {
            rt.set_memory_limit(limits.memory_mb as usize * 1024 * 1024);
            let f = fuel.clone();
            rt.set_interrupt_handler(Some(Box::new(move || f.burn())));
        }
        rt.set_loader(Load(program.clone()), Load(program.clone()));
        let ctx = Context::full(&rt).map_err(fail)?;
        let raw = ctx.with(|ctx| {
            let r = (|| {
                ctx.eval::<(), _>(prelude(program.platform))?;
                let raw = Object::new(ctx.clone())?;
                install(&ctx, &raw, &shared)?;
                ctx.globals().set("__luna_raw", raw.clone())?;
                let (_, done) = Module::declare(ctx.clone(), "luna", RUNTIME)?.eval()?;
                done.finish::<()>()?;
                let handle = raw.get::<_, Value>("handle")?;
                ctx.globals().set("__luna_handle", handle)?;
                let contract = Module::declare(ctx.clone(), CONTRACT_RUNTIME, CONTRACT)?;
                contract.eval()?.1.finish::<()>()?;
                Ok(Persistent::save(&ctx, raw))
            })();
            r.map_err(|e| caught(&ctx, e).1)
        })?;
        Ok(QuickJs {
            kept: ManuallyDrop::new(Mutex::new(Kept { raw, exports: None })),
            ctx,
            _rt: rt,
            sandbox,
            fuel,
            program,
        })
    }

    /// `LIMIT` for a sandboxed module out of fuel, memory or stack.
    fn limit(&self, (code, why): Fail) -> Fail {
        if self.fuel.out.load(Ordering::Acquire) {
            let n = self.fuel.per_frame * CHECKPOINTS_PER_INTERRUPT;
            return (
                status::LIMIT,
                format!("ran out of fuel ({n} checkpoints per frame): {why}"),
            );
        }
        let exhausted = why.contains("out of memory") || why.contains("call stack size exceeded");
        if self.sandbox.is_some() && exhausted {
            return (status::LIMIT, why);
        }
        (code, why)
    }

    /// Runs `f` with the runtime's raw object; settles a returned promise and turns exceptions
    /// into statuses.
    fn call<R>(
        &self,
        f: impl for<'js> FnOnce(&Ctx<'js>, &Object<'js>) -> rquickjs::Result<Value<'js>>,
        done: impl for<'js> FnOnce(&Ctx<'js>, Value<'js>) -> R,
    ) -> Result<R, Fail> {
        let r = self.ctx.with(|ctx| {
            let raw = self.kept.lock().unwrap().raw.clone();
            let r = raw.restore(&ctx).and_then(|raw| f(&ctx, &raw));
            match r.and_then(settle) {
                Ok(v) => Ok(done(&ctx, v)),
                Err(e) => Err(caught(&ctx, e)),
            }
        });
        r.map_err(|f| self.limit(f))
    }

    fn exports<'js>(&self, ctx: &Ctx<'js>) -> rquickjs::Result<Object<'js>> {
        let ns = self.kept.lock().unwrap().exports.clone();
        ns.expect("the entry module was evaluated").restore(ctx)
    }
}

impl Engine for QuickJs {
    fn evaluate(&self, entry: &str) -> Result<(), Fail> {
        let code = self.program.code(entry).unwrap_or_default();
        let exports = self.call(
            |ctx, raw| {
                raw.get::<_, Function>("begin_eval")?.call::<_, ()>(())?;
                let evaluated = (|| {
                    let (m, done) = Module::declare(ctx.clone(), entry, code)?.eval()?;
                    done.finish::<()>()?;
                    m.namespace()
                })();
                raw.get::<_, Function>("end_eval")?.call::<_, ()>(())?;
                Ok(evaluated?.into_value())
            },
            |ctx, v| Persistent::save(ctx, v.into_object().expect("a namespace")),
        )?;
        self.kept.lock().unwrap().exports = Some(exports);
        Ok(())
    }

    fn load(&self) -> Result<(), Fail> {
        self.call(
            |ctx, raw| raw.get::<_, Function>("load")?.call((self.exports(ctx)?,)),
            |_, _| (),
        )
    }

    fn unload(&self) -> Result<(), Fail> {
        if self.kept.lock().unwrap().exports.is_none() {
            return Ok(());
        }
        self.call(
            |ctx, raw| {
                raw.get::<_, Function>("unload")?
                    .call((self.exports(ctx)?,))
            },
            |_, _| (),
        )
    }

    fn run_chunks(&self, system: u32, dt: f64, step: f64, feed: &mut Feed) -> Result<(), Fail> {
        self.ctx.with(|ctx| {
            let raw = self.kept.lock().unwrap().raw.clone();
            let run = raw
                .restore(&ctx)
                .and_then(|raw| raw.get::<_, Function>("run_chunk"));
            let run = run.map_err(|e| caught(&ctx, e))?;
            feed(&mut |c: &ChunkCall| {
                let r = run_chunk(&ctx, &run, system, c, dt, step);
                r.map_err(|e| self.limit(caught(&ctx, e)))
            })
        })
    }

    fn invoke(&self, index: u32, args: &str) -> Result<String, Fail> {
        let text = self.call(
            |_, raw| raw.get::<_, Function>("invoke")?.call((index, args)),
            |ctx, v| {
                let text = ctx.json_stringify(v).ok().flatten();
                text.and_then(|s| s.to_string().ok())
            },
        )?;
        Ok(text.unwrap_or_else(|| "null".into()))
    }

    fn serve(
        &self,
        index: u32,
        entry: u32,
        input: &[u8],
        output: &mut [u8],
        exclusive: bool,
    ) -> Result<(), Fail> {
        self.call(
            |ctx, raw| {
                // SAFETY: the call's buffers outlive it, and are detached before it returns.
                let i = unsafe { external(ctx, input.as_ptr(), input.len(), true)? };
                let o = unsafe { external(ctx, output.as_mut_ptr(), output.len(), false)? };
                let serve = raw.get::<_, Function>("serve")?;
                let r = serve.call::<_, Value>((index, entry, i.clone(), o.clone(), exclusive));
                // A promise settles before the buffers are detached; it writes the output then.
                let r = r.and_then(settle);
                for mut b in [i, o] {
                    b.detach();
                }
                r
            },
            |_, _| (),
        )
    }

    fn script_eval(&self, entry: &str, test: Option<&str>) -> Result<Option<String>, Fail> {
        let code = self.program.code(entry).unwrap_or_default();
        self.call(
            |ctx, raw| {
                let (m, done) = Module::declare(ctx.clone(), entry, code)?.eval()?;
                done.finish::<()>()?;
                let ns = m.namespace()?;
                match test {
                    None => {
                        let f = ns.get::<_, Function>("default")?;
                        raw.get::<_, Function>("script_eval")?.call((f,))
                    }
                    Some(name) => raw.get::<_, Function>("script_test")?.call((ns, name)),
                }
            },
            |_, v| v.as_string().and_then(|s| s.to_string().ok()),
        )
    }

    fn call_script(&self, function: u32, args: &[u8]) -> Result<Vec<u8>, Fail> {
        let run = |ctx: &Ctx| -> Result<Vec<u8>, Fail> {
            let r = (|| {
                let raw = self.kept.lock().unwrap().raw.clone().restore(ctx)?;
                let args = ArrayBuffer::new_copy(ctx.clone(), args)?;
                let id = f64::from(function);
                let v: Value = raw.get::<_, Function>("call_script")?.call((id, args))?;
                let out = ArrayBuffer::from_value(v);
                // SAFETY: copied before any more JavaScript runs.
                let out = out.and_then(|b| unsafe { b.as_bytes() }.map(<[u8]>::to_vec));
                Ok(out.unwrap_or_default())
            })();
            r.map_err(|e| self.limit(caught(ctx, e)))
        };
        let me = self.ctx.as_raw().as_ptr();
        if NESTED.get() == me {
            // SAFETY: a raw function of this context is running on this thread, so its
            // runtime's lock is held for as long as this call.
            let ctx = unsafe { Ctx::from_raw(self.ctx.as_raw()) };
            return run(&ctx);
        }
        self.ctx.with(|ctx| run(&ctx))
    }

    fn refuel(&self) {
        self.fuel.refill();
    }

    fn replica(&self, shared: Arc<Shared>) -> Option<Result<Box<dyn Engine>, String>> {
        let (program, fuel) = (self.program.clone(), self.fuel.clone());
        let r = QuickJs::with_fuel(program, shared, self.sandbox.clone(), fuel);
        Some(r.map(|e| Box::new(e) as Box<dyn Engine>))
    }
}
