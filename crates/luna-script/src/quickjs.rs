//! The QuickJS-NG backend: one runtime and context per script module, the `luna` runtime
//! evaluated first, columns as external `ArrayBuffer`s detached after each call, and fuel,
//! memory and stack limits for sandboxed modules.

use std::mem::ManuallyDrop;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::ThreadId;

use luna_abi::status;
use luna_app::{Api, ApiCall, ApiWorld, App, Boundary, CapError, Limits, SystemAccess};
use luna_ecs::{
    Access, CORE, ComponentId, Entity, FixedTime, QueryState, RawChunk, Stage, SystemDesc, Time,
    World,
};
use rquickjs::loader::{Loader, Resolver};
use rquickjs::{
    ArrayBuffer, Context, Ctx, Error, Function, Module, Object, Persistent, Runtime, Value, qjs,
};
use serde_json::Value as Json;

use crate::raw::{Fail, Scope, Shared};
use crate::source::{CONTRACT_RUNTIME, Program};

/// The `luna` module every script imports.
const RUNTIME: &str = include_str!("runtime/luna.js");

/// Removes what would make a script depend on the clock, randomness or the collector, and
/// what compiles code from strings. Each name throws a `ReferenceError` naming the way to go.
const PRUNE: &str = r#"(() => {
  const gone = (name, use) => ({
    get() { throw new ReferenceError(`${name} is not available in script modules${use ? "; use " + use : ""}`); },
    configurable: false,
  });
  const time = "the luna-ecs::Time or luna-ecs::FixedTime clock (chunk.dt, chunk.step)";
  for (const [name, use] of [
    ["Date", time], ["performance", time], ["setTimeout", "a system"], ["setInterval", "a system"],
    ["WeakRef", "World data"], ["FinalizationRegistry", "World data"],
    ["SharedArrayBuffer", "ArrayBuffer"], ["Atomics", null], ["eval", null], ["Function", null],
  ]) {
    delete globalThis[name];
    Object.defineProperty(globalThis, name, gone(name, use));
  }
  delete Math.random;
  Object.defineProperty(Math, "random", gone("Math.random", "the luna-logic::Rng generator"));
})();"#;

/// The module contract modules import their handle maker from: the runtime's, handed over once
/// through a global it deletes before any script runs.
const CONTRACT: &str = "const handle = globalThis.__luna_handle;
delete globalThis.__luna_handle;
export { handle };";

/// How often QuickJS-NG calls the interrupt handler: every this many checkpoints.
const CHECKPOINTS_PER_INTERRUPT: u64 = 10_000;
/// QuickJS-NG's stack limit; wasm32 needs one, since QuickJS cannot find the stack's end there.
const STACK: usize = 512 * 1024;

/// What a sandboxed module may still spend in this frame, in interrupts.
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
        let left = self.left.load(Ordering::Acquire);
        if left == 0 {
            self.out.store(true, Ordering::Release);
            return true;
        }
        self.left.store(left - 1, Ordering::Release);
        false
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

/// The JS values the host keeps between calls.
struct Kept {
    /// The runtime's raw object, with its entry points.
    raw: Persistent<Object<'static>>,
    /// The entry module's exports, once evaluated.
    exports: Option<Persistent<Object<'static>>>,
}

/// One QuickJS-NG runtime and context. Its JS values are used only inside `Context::with`,
/// which holds the runtime's lock.
struct Js {
    kept: ManuallyDrop<Mutex<Kept>>,
    ctx: Context,
    _rt: Runtime,
}

// SAFETY: the kept values are touched only under the runtime's lock (`Context::with`),
// including when they are dropped.
unsafe impl Send for Js {}
unsafe impl Sync for Js {}

impl Drop for Js {
    fn drop(&mut self) {
        // SAFETY: dropped once, under the runtime's lock.
        self.ctx
            .with(|_| unsafe { ManuallyDrop::drop(&mut self.kept) });
    }
}

/// A loaded script module: its JS context and what its systems and capabilities share.
pub(crate) struct Host {
    pub(crate) name: String,
    js: Js,
    program: Arc<Program>,
    shared: Arc<Shared>,
    sandboxed: bool,
    fuel: Arc<Fuel>,
    faulted: AtomicBool,
    /// Why it faulted.
    pub(crate) fault: Mutex<Option<String>>,
    /// Set when its load succeeded.
    pub(crate) boundary: OnceLock<Boundary>,
    /// The thread inside a call into the module, if any. A call back into the module from that
    /// thread (a capability it invokes that calls it again) would wait on itself, so it is
    /// refused; another thread waits its turn.
    running: Mutex<Option<ThreadId>>,
}

/// The text of a caught exception (name, message and stack) and its status.
fn caught(ctx: &Ctx, e: Error) -> Fail {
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
    let (name, message, stack) = (text("name"), text("message"), text("stack"));
    // A thrown status is a call's error: its message is what the caller sees.
    if let Ok(Some(s)) = o.get::<_, Option<i32>>("status")
        && name == "Status"
        && s < 0
    {
        return (s, message);
    }
    let code = status::PANIC;
    let mut why = format!("{name}: {message}");
    if !stack.trim().is_empty() {
        why = format!("{why}\n{}", stack.trim_end());
    }
    (code, why)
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

impl Host {
    /// A fresh context with the globals pruned and the `luna` runtime evaluated.
    pub(crate) fn new(
        name: &str,
        program: Arc<Program>,
        sandboxed: bool,
        limits: &Limits,
        invoke: Vec<String>,
    ) -> Result<Host, String> {
        let fail = |e: Error| e.to_string();
        let rt = Runtime::new().map_err(fail)?;
        rt.set_max_stack_size(STACK);
        let per_frame = (limits.fuel_per_frame / CHECKPOINTS_PER_INTERRUPT).max(1);
        let fuel = Arc::new(Fuel {
            left: AtomicU64::new(per_frame),
            per_frame,
            out: AtomicBool::new(false),
        });
        if sandboxed {
            rt.set_memory_limit(limits.memory_mb as usize * 1024 * 1024);
            let f = fuel.clone();
            rt.set_interrupt_handler(Some(Box::new(move || f.burn())));
        }
        rt.set_loader(Load(program.clone()), Load(program.clone()));
        let ctx = Context::full(&rt).map_err(fail)?;
        let shared = Arc::new(Shared::new(name, invoke));
        let raw = ctx.with(|ctx| {
            let r = (|| {
                ctx.eval::<(), _>(PRUNE)?;
                let raw = Object::new(ctx.clone())?;
                crate::raw::install(&ctx, &raw, &shared)?;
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
        Ok(Host {
            name: name.to_string(),
            js: Js {
                kept: ManuallyDrop::new(Mutex::new(Kept { raw, exports: None })),
                ctx,
                _rt: rt,
            },
            program,
            shared,
            sandboxed,
            fuel,
            faulted: AtomicBool::new(false),
            fault: Mutex::new(None),
            boundary: OnceLock::new(),
            running: Mutex::new(None),
        })
    }

    /// Keeps the tables its load took with `api.use` for its later calls.
    pub(crate) fn set_apis(&self, apis: Vec<Api>) {
        let _ = self.shared.apis.set(apis);
    }

    pub(crate) fn faulted(&self) -> bool {
        self.faulted.load(Ordering::Acquire)
    }

    /// Stops all calls into the module; the App unloads it after the current update or invoke.
    pub(crate) fn fault(&self, (code, why): Fail) {
        if self.faulted.swap(true, Ordering::AcqRel) {
            return;
        }
        let name = status::ALL
            .iter()
            .find(|(c, _)| *c == code)
            .map_or("FAILED", |(_, n)| n);
        let why = format!("{name}: {why}");
        eprintln!(
            "script module `{}` faulted and will be unloaded: {why}",
            self.name
        );
        *self.fault.lock().unwrap() = Some(why);
    }

    pub(crate) fn refuel(&self) {
        self.fuel.refill();
    }

    /// Runs `f` in the context with `scope` as the call's scope; settles a returned promise and
    /// turns exceptions into statuses (`LIMIT` when a sandboxed module ran out of something).
    pub(crate) fn enter<R>(
        &self,
        scope: Option<&mut Scope>,
        f: impl for<'js> FnOnce(&Ctx<'js>, &Object<'js>) -> rquickjs::Result<Value<'js>>,
        done: impl for<'js> FnOnce(&Ctx<'js>, Value<'js>) -> R,
    ) -> Result<R, Fail> {
        let me = std::thread::current().id();
        if *self.running.lock().unwrap() == Some(me) {
            return Err((
                status::WRONG_PHASE,
                format!(
                    "script module `{}` is in a call already; a call back into it from that \
                     call is refused",
                    self.name
                ),
            ));
        }
        let r = self.js.ctx.with(|ctx| {
            *self.running.lock().unwrap() = Some(me);
            let call = || {
                let raw = self.js.kept.lock().unwrap().raw.clone();
                let r = raw
                    .restore(&ctx)
                    .and_then(|raw| f(&ctx, &raw))
                    .and_then(|v| match v.as_promise() {
                        Some(p) => p.finish::<Value>(),
                        None => Ok(v),
                    });
                match r {
                    Ok(v) => Ok(done(&ctx, v)),
                    Err(Error::WouldBlock) => Err((
                        status::PANIC,
                        "a promise was still pending when the call returned".into(),
                    )),
                    Err(e) => Err(caught(&ctx, e)),
                }
            };
            // The scope is set under the runtime's lock: calls from other threads wait.
            let r = match scope {
                Some(scope) => self.shared.enter(scope, call),
                None => call(),
            };
            *self.running.lock().unwrap() = None;
            r
        });
        r.map_err(|(code, why)| self.limit(code, self.program.remap(why)))
    }

    /// `LIMIT` for a sandboxed module out of fuel, memory or stack.
    fn limit(&self, code: i32, why: String) -> Fail {
        if self.fuel.out.load(Ordering::Acquire) {
            let n = self.fuel.per_frame * CHECKPOINTS_PER_INTERRUPT;
            return (
                status::LIMIT,
                format!("ran out of fuel ({n} checkpoints per frame): {why}"),
            );
        }
        let exhausted = why.contains("out of memory") || why.contains("call stack size exceeded");
        if self.sandboxed && exhausted {
            return (status::LIMIT, why);
        }
        (code, why)
    }

    /// Evaluates the entry module and calls its `load()`.
    pub(crate) fn load(&self, scope: &mut Scope, entry: &str, text: String) -> Result<(), Fail> {
        self.refuel();
        let exports = self.enter(
            Some(scope),
            |ctx, raw| {
                raw.get::<_, Function>("begin_eval")?.call::<_, ()>(())?;
                let evaluated = (|| {
                    let (m, done) = Module::declare(ctx.clone(), entry, text)?.eval()?;
                    done.finish::<()>()?;
                    m.namespace()
                })();
                raw.get::<_, Function>("end_eval")?.call::<_, ()>(())?;
                let ns = evaluated?;
                Ok(ns.into_value())
            },
            |ctx, v| Persistent::save(ctx, v.into_object().expect("a namespace")),
        )?;
        self.js.kept.lock().unwrap().exports = Some(exports);
        self.enter(
            Some(scope),
            |ctx, raw| {
                let ns = self.exports(ctx)?;
                raw.get::<_, Function>("load")?.call((ns,))
            },
            |_, _| (),
        )
    }

    fn exports<'js>(&self, ctx: &Ctx<'js>) -> rquickjs::Result<Object<'js>> {
        let ns = self.js.kept.lock().unwrap().exports.clone();
        ns.expect("the entry module was evaluated").restore(ctx)
    }

    /// Calls the module's `unload()`, if it has one; it may not reach the host.
    pub(crate) fn unload(&self) {
        if self.faulted() || self.js.kept.lock().unwrap().exports.is_none() {
            return;
        }
        let r = self.enter(
            None,
            |ctx, raw| {
                let ns = self.exports(ctx)?;
                raw.get::<_, Function>("unload")?.call((ns,))
            },
            |_, _| (),
        );
        if let Err((_, why)) = r {
            eprintln!("script module `{}`: unload failed: {why}", self.name);
        }
    }

    /// Runs one chunk of rows `start..end` of system `index`.
    #[allow(clippy::too_many_arguments)]
    fn run_chunk(
        &self,
        scope: &mut Scope,
        index: u32,
        chunk: &RawChunk,
        rows: std::ops::Range<usize>,
        terms: &[(usize, bool)],
        dt: f64,
        step: f64,
    ) -> Result<(), Fail> {
        let len = rows.len();
        self.enter(
            Some(scope),
            |ctx, raw| {
                let mut buffers = Vec::with_capacity(terms.len() + 2);
                // SAFETY (for every buffer): the chunk's rows stay valid while the script runs,
                // and the buffers are detached before it returns.
                let ents = chunk.entities[rows.clone()].as_ptr() as *const u8;
                buffers.push(unsafe { external(ctx, ents, len * size_of::<Entity>(), true)? });
                let columns = rquickjs::Array::new(ctx.clone())?;
                for (k, &(size, read_only)) in terms.iter().enumerate() {
                    let p = chunk.columns[k].wrapping_add(rows.start * size);
                    let b = unsafe { external(ctx, p, len * size, read_only)? };
                    columns.set(k, b.clone())?;
                    buffers.push(b);
                }
                let marks = if chunk.marks.is_null() {
                    Value::new_undefined(ctx.clone())
                } else {
                    let p = chunk.marks.wrapping_add(rows.start);
                    let b = unsafe { external(ctx, p, len, false)? };
                    buffers.push(b.clone());
                    b.into_value()
                };
                let run = raw.get::<_, Function>("run_chunk")?;
                let ents = buffers[0].clone();
                let r = run.call((index, len as u32, ents, columns, marks, dt, step));
                for b in &mut buffers {
                    b.detach();
                }
                r
            },
            |_, _| (),
        )
    }

    /// Runs capability `index` with `args` on `app`'s World; its commands apply when it
    /// succeeds. A thrown `luna.Status` is the capability's error; anything else faults.
    pub(crate) fn invoke(&self, index: u32, app: &mut App, args: Json) -> Result<Json, CapError> {
        if self.faulted() {
            return Err(CapError::Failed(format!(
                "script module `{}` faulted and is being unloaded",
                self.name
            )));
        }
        self.refuel();
        let boundary = self.boundary.get().expect("capabilities run after load");
        let mut cmds = app.world.commands();
        let app: *mut App = app;
        let mut scope = Scope::Invoke {
            // SAFETY: `app` is the handler's exclusive App; the scope's pointers are its only
            // users until the call returns.
            world: unsafe { &mut (*app).world },
            app,
            boundary,
            cmds: &mut cmds,
            eval: None,
        };
        // SAFETY: as above; the scope is done with the App once the call returned.
        let app = unsafe { &mut *app };
        let args = args.to_string();
        let r = self.enter(
            Some(&mut scope),
            |_, raw| raw.get::<_, Function>("invoke")?.call((index, args)),
            |ctx, v| {
                let text = ctx.json_stringify(v).ok().flatten();
                text.and_then(|s| s.to_string().ok())
            },
        );
        match r {
            Ok(text) => {
                cmds.apply(&mut app.world);
                let text = text.unwrap_or_else(|| "null".into());
                serde_json::from_str(&text).map_err(|e| {
                    CapError::Failed(format!("the capability returned invalid JSON: {e}"))
                })
            }
            Err((code, why)) if code != status::PANIC && code != status::LIMIT => {
                Err(CapError::from_status(code, why))
            }
            Err((code, why)) => {
                self.fault((code, why.clone()));
                Err(CapError::from_status(code, why))
            }
        }
    }

    /// Serves a call of an entry of the table the module provided as the runtime's table
    /// `index`. A `chunk` call reads the shared World, only components the module created; an
    /// exclusive call's commands apply when the entry returns. A thrown `luna.Status` is the
    /// call's status; any other exception faults the module, and its entries then return
    /// `FAILED` until the App unloads it.
    pub(crate) fn serve(&self, index: u32, call: &mut ApiCall) -> i32 {
        let Some(boundary) = self.boundary.get().filter(|_| !self.faulted()) else {
            return status::FAILED;
        };
        let exclusive = matches!(call.world, ApiWorld::Exclusive(_));
        let mut cmds = call.world.read().commands();
        let mut scope = match &mut call.world {
            ApiWorld::Chunk(w) => Scope::Read {
                world: *w,
                owned: boundary.owned(),
            },
            ApiWorld::Exclusive(w) => Scope::Invoke {
                world: &mut **w,
                app: std::ptr::null_mut(),
                boundary,
                cmds: &mut cmds,
                eval: None,
            },
        };
        let (entry, input, output) = (call.entry, call.input, &mut *call.output);
        let r = self.enter(
            Some(&mut scope),
            |ctx, raw| {
                // SAFETY: the call's buffers outlive it, and are detached before it returns.
                let i = unsafe { external(ctx, input.as_ptr(), input.len(), true)? };
                let o = unsafe { external(ctx, output.as_mut_ptr(), output.len(), false)? };
                let serve = raw.get::<_, Function>("serve")?;
                let r = serve.call::<_, Value>((index, entry, i.clone(), o.clone(), exclusive));
                // A promise settles after this returns; it writes the output then.
                let r = r.and_then(|v| match v.as_promise() {
                    Some(p) => p.finish::<Value>(),
                    None => Ok(v),
                });
                for mut b in [i, o] {
                    b.detach();
                }
                r
            },
            |_, _| (),
        );
        drop(scope);
        match r {
            Ok(()) => {
                if let ApiWorld::Exclusive(w) = &mut call.world {
                    cmds.apply(w);
                }
                status::OK
            }
            Err((code, why)) if code == status::PANIC || code == status::LIMIT => {
                self.fault((code, why));
                code
            }
            Err((code, _)) => code,
        }
    }
}

/// A system a script module registered: its query's chunks go to the script's `run`.
pub(crate) struct ScriptSystem {
    host: Arc<Host>,
    index: u32,
    /// Per query term: bytes per row, and whether the chunk only reads it.
    terms: Vec<(usize, bool)>,
    access: SystemAccess,
    fixed: bool,
}

/// Rows per call into the script, as the parallel host cuts chunks.
const ROWS: usize = 4096;

impl ScriptSystem {
    pub(crate) fn new(host: Arc<Host>, index: u32, world: &World, desc: &SystemDesc) -> Self {
        let size = |id: ComponentId| world.component_desc(id).map_or(0, |d| d.size as usize);
        let terms = desc.query.terms.iter().map(|t| match *t {
            Access::Entity => (size_of::<Entity>(), true),
            Access::Read(id) => (size(id), true),
            Access::Write(id) | Access::WriteMarked(id) => (size(id), false),
        });
        ScriptSystem {
            host,
            index,
            terms: terms.collect(),
            access: SystemAccess::new(world, desc),
            fixed: desc.stage == Stage::Fixed,
        }
    }

    /// `(dt, step)`: the fixed clock in the `fixed` stage, else the frame clock.
    fn clock(&self, world: &World) -> (f64, f64) {
        let Some(core) = world.find_singleton(CORE) else {
            return (0.0, 0.0);
        };
        if self.fixed {
            let ft = world.get::<FixedTime>(core);
            ft.map_or((0.0, 0.0), |t| (t.dt, t.step as f64))
        } else {
            let t = world.get::<Time>(core);
            t.map_or((0.0, 0.0), |t| (t.delta, t.frame as f64))
        }
    }

    pub(crate) fn run(&mut self, world: &mut World, query: &mut QueryState) {
        let host = &self.host;
        if host.faulted() {
            return;
        }
        let (dt, step) = self.clock(world);
        let reader: *const World = world;
        let mut cmds = world.commands();
        let mut failure = None;
        let (index, terms, access) = (self.index, &self.terms, &self.access);
        query.for_each_chunk_raw(world, |chunk| {
            let mut start = 0;
            while failure.is_none() && start < chunk.len {
                let end = (start + ROWS).min(chunk.len);
                let mut scope = Scope::Chunk {
                    access,
                    world: reader,
                    cmds: &mut cmds,
                    violation: None,
                };
                let r = host.run_chunk(&mut scope, index, &chunk, start..end, terms, dt, step);
                let Scope::Chunk { violation, .. } = scope else {
                    unreachable!()
                };
                failure = r.err().or(violation.map(|v| (status::DENIED, v)));
                start = end;
            }
        });
        match failure {
            Some(f) => host.fault(f),
            None => cmds.apply(world),
        }
    }
}
