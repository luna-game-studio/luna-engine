//! The native script backend.
//!
//! One platform per process and one isolate per script module, shared between threads through
//! V8's locker so that a caller on another thread (a parallel Rust system calling the module's
//! `chunk` entry) waits its turn. Every raw function of `raw::RAW` is a function over one
//! callback that dispatches through the table, and `read_component` (a chunk's `get`) and
//! `events_send` (a send) are also fast API calls. A chunk call copies its read-only inputs and
//! gives the script writable columns as external backing stores, detached on return.
//! Sandboxed scripts and evals have a wall-clock deadline. V8 terminates execution at its
//! heap limit or the deadline, and the host reports `LIMIT`.

use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::c_void;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::ptr::NonNull;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use luna_abi::status;
use luna_app::Limits;
use luna_js_rt::Writer;
use v8::{Local, MapFnTo};

use crate::backend::{CONTRACT, ChunkCall, Engine, Feed, PRUNE, RUNTIME, SAVE_FUNCTION, thrown};
use crate::library::Type;
use crate::raw::{Arg, Buf, Fail, Kind, RAW, Raw, RawFn, Ret, Scope, Shared};
use crate::source::{CONTRACT_RUNTIME, Program};

/// The heap of a trusted script module's isolate.
const HEAP_MB: u32 = 512;
/// V8 measures its stack budget from the top of each thread's stack. This leaves room
/// for Rust frames and V8's fault handling on 512 KiB threads.
const STACK_KIB: usize = 448;
const HOST_STACK: usize = 64 << 10;
const THREAD_STACK: usize = (STACK_KIB << 10) + HOST_STACK;
const PENDING: &str = "a promise was still pending when the call returned";
const EVAL_CONTEXTS_BEFORE_GC: u32 = 8;
const SNAPSHOT_MODULES: [&str; 2] = ["luna", CONTRACT_RUNTIME];
const EVAL_SNAPSHOT: usize = 0;

// The prelude has already saved Function for the runtime's layout and math code.
const NO_STRINGS: &str = r#"
(() => {
  const denied = function () { throw new EvalError("code generation from strings is disabled"); };
  for (const f of [function () {}, function* () {}, async function () {}, async function* () {}]) {
    Object.defineProperty(Object.getPrototypeOf(f), "constructor", {
      value: denied, writable: false, configurable: false,
    });
  }
})();
"#;

fn check_stack() -> Result<(), Fail> {
    if luna_js_rt::stack_size().is_some_and(|size| size < THREAD_STACK) {
        return Err((
            status::LIMIT,
            format!("V8 requires a thread stack of {} KiB", THREAD_STACK >> 10),
        ));
    }
    if luna_js_rt::stack_left().is_some_and(|left| left < HOST_STACK) {
        return Err((
            status::LIMIT,
            format!(
                "V8 requires {} KiB left on the thread's stack",
                HOST_STACK >> 10
            ),
        ));
    }
    Ok(())
}

/// What the raw functions and module resolution reach through the isolate.
struct Slot {
    /// Keeps what the raw functions' `Bound`s point at.
    shared: Arc<Shared>,
    program: Arc<Program>,
    /// Compiled modules by name.
    modules: HashMap<String, v8::Global<v8::Module>>,
    /// Their names grouped by V8's identity hash.
    names: HashMap<i32, Vec<String>>,
}

impl Slot {
    fn new(program: Arc<Program>, shared: Arc<Shared>) -> Self {
        Self {
            shared,
            program,
            modules: HashMap::new(),
            names: HashMap::new(),
        }
    }
}

/// The heap limit's state: set when the isolate reached it.
struct Heap {
    memory_mb: u32,
    out: AtomicBool,
    timeout_ms: AtomicU64,
    timed_out: AtomicBool,
    handle: v8::IsolateHandle,
}

impl Heap {
    fn new(isolate: &v8::Isolate, memory_mb: u32, timeout_ms: u64) -> Self {
        Self {
            memory_mb,
            out: AtomicBool::new(false),
            timeout_ms: AtomicU64::new(timeout_ms),
            timed_out: AtomicBool::new(false),
            handle: isolate.thread_safe_handle(),
        }
    }

    fn failure(&self) -> Option<Fail> {
        if self.out.load(Ordering::Acquire) {
            Some((
                status::LIMIT,
                format!(
                    "out of memory: the V8 heap is limited to {} MiB",
                    self.memory_mb
                ),
            ))
        } else if self.timed_out.load(Ordering::Acquire) {
            let ms = self.timeout_ms.load(Ordering::Relaxed);
            Some((status::LIMIT, format!("exceeded its time limit of {ms} ms")))
        } else {
            None
        }
    }

    /// A bounded call owns one timer. It stops before the isolate lock is released.
    fn run<T>(&self, f: impl FnOnce() -> Result<T, Fail>) -> Result<T, Fail> {
        if let Some(failure) = self.failure() {
            return Err(failure);
        }
        let result = match self.timeout_ms.load(Ordering::Relaxed) {
            0 => f(),
            ms => thread::scope(|scope| {
                let timeout = Duration::from_millis(ms);
                let start = Instant::now();
                let (cancel, wait) = mpsc::channel::<()>();
                thread::Builder::new()
                    .name("luna-script-deadline".into())
                    .spawn_scoped(scope, move || {
                        let remaining = timeout.saturating_sub(start.elapsed());
                        if matches!(wait.recv_timeout(remaining), Err(RecvTimeoutError::Timeout)) {
                            self.timed_out.store(true, Ordering::Release);
                            self.handle.terminate_execution();
                        }
                    })
                    .map_err(|e| {
                        (
                            status::FAILED,
                            format!("cannot start the script deadline: {e}"),
                        )
                    })?;
                let result = f();
                drop(cancel);
                if start.elapsed() >= timeout {
                    self.timed_out.store(true, Ordering::Release);
                }
                result
            }),
        };
        if let Some(failure) = self.failure() {
            // The timer has stopped and all JavaScript frames have unwound.
            self.handle.cancel_terminate_execution();
            return Err(failure);
        }
        result
    }
}

struct Isolate {
    // Drop the isolate before it loses the state of its heap limit callback.
    handle: v8::SharedIsolate,
    heap: Box<Heap>,
}

fn open_isolate(
    params: v8::CreateParams,
    memory_mb: u32,
    timeout_ms: u64,
) -> Result<Isolate, String> {
    let params = params
        .heap_limits(0, crate::source::room(memory_mb))
        .allow_atomics_wait(false);
    let mut isolate = v8::Isolate::new(params);
    isolate.set_microtasks_policy(v8::MicrotasksPolicy::Explicit);
    let heap = Box::new(Heap::new(&isolate, memory_mb, timeout_ms));
    let data = &*heap as *const Heap as *mut c_void;
    isolate.add_near_heap_limit_callback(near_heap_limit, data);
    // SAFETY: the isolate is empty and its heap callback's state can be shared.
    let isolate = unsafe { isolate.try_into_shared() }.map_err(|e| e.to_string())?;
    Ok(Isolate {
        handle: isolate,
        heap,
    })
}

unsafe extern "C" fn near_heap_limit(data: *mut c_void, current: usize, _: usize) -> usize {
    // SAFETY: `data` is the engine's `Heap`, which outlives its isolate.
    let heap = unsafe { &*(data as *const Heap) };
    heap.out.store(true, Ordering::Release);
    heap.handle.terminate_execution();
    // Room for the terminated call to unwind.
    current.saturating_mul(2)
}

/// The JS values the engine keeps between calls.
struct Kept {
    context: v8::Global<v8::Context>,
    /// The runtime's raw object, with its entry points.
    raw: v8::Global<v8::Object>,
    /// The entry module's namespace, once evaluated.
    exports: Option<v8::Global<v8::Object>>,
}

/// What a raw function's callback gets as its data: the function and the module's shared
/// state, without a lookup.
struct Bound {
    shared: *const Shared,
    f: &'static RawFn,
}

// SAFETY: `shared` is the isolate slot's `Arc<Shared>`, alive as long as the isolate.
unsafe impl Send for Bound {}
unsafe impl Sync for Bound {}

/// A raw callback whose isolate is still locked by this thread, but temporarily exited.
struct Suspended {
    shared: usize,
    scope: *mut (),
}

thread_local! {
    static SUSPENDED: RefCell<Vec<Suspended>> = const { RefCell::new(Vec::new()) };
}

fn suspended_scope(shared: usize) -> Option<*mut ()> {
    SUSPENDED.with_borrow(|stack| {
        stack
            .iter()
            .rev()
            .find(|s| s.shared == shared)
            .map(|s| s.scope)
    })
}

struct Resume<'s, 'i>(*mut v8::PinScope<'s, 'i>);

impl Drop for Resume<'_, '_> {
    fn drop(&mut self) {
        SUSPENDED.with_borrow_mut(|stack| {
            stack.pop();
        });
        // SAFETY: the callback's scope is live and its isolate was exited by this call.
        unsafe { (*self.0).enter() };
    }
}

/// Gives a host call room to enter another isolate or re-enter this one through a trampoline.
fn suspend<R>(scope: &mut v8::PinScope, shared: &Shared, f: impl FnOnce() -> R) -> R {
    // SAFETY: this callback's isolate is current. Resume enters it again on return.
    unsafe { scope.exit() };
    let suspended = std::ptr::from_mut(&mut *scope);
    SUSPENDED.with_borrow_mut(|stack| {
        stack.push(Suspended {
            shared: std::ptr::from_ref(shared).addr(),
            scope: suspended.cast(),
        });
    });
    let _resume = Resume(suspended);
    f()
}

struct Leave<'a, 's, 'i>(&'a mut v8::PinScope<'s, 'i>);

impl Drop for Leave<'_, '_, '_> {
    fn drop(&mut self) {
        // SAFETY: the caller entered this suspended isolate while it still held the lock.
        unsafe { self.0.exit() };
    }
}

/// Deserializes a new context for every call. A default-sized isolate can be kept on this thread.
struct EvalIsolate {
    vm: Isolate,
    contexts: u32,
}

thread_local! {
    static EVAL_ISOLATE: RefCell<Option<EvalIsolate>> = const { RefCell::new(None) };
}

pub(crate) fn eval(
    program: &Arc<Program>,
    invocation: &mut Scope,
    limits: &Limits,
    name: &str,
    args: &str,
) -> Result<Option<String>, Fail> {
    check_stack()?;
    let shared = Arc::new(Shared::new(crate::eval::ID, None, true, true));
    let reusable = limits.memory_mb == crate::eval::MEMORY_MB;
    let cached = if reusable {
        EVAL_ISOLATE.with(RefCell::take)
    } else {
        None
    };
    let mut eval = match cached {
        Some(eval) => eval,
        None => {
            let failed = |why| (status::FAILED, why);
            let params = V8::isolate_params().map_err(failed)?;
            let vm = open_isolate(params, limits.memory_mb, limits.timeout_ms).map_err(failed)?;
            EvalIsolate { vm, contexts: 0 }
        }
    };
    eval.contexts += 1;
    eval.vm
        .heap
        .timeout_ms
        .store(limits.timeout_ms, Ordering::Relaxed);
    let result = {
        let mut locker = eval.vm.handle.lock();
        locker.set_slot(Slot::new(program.clone(), shared.clone()));
        let result = {
            v8::scope!(let hs, &mut *locker);
            let context = v8::Context::from_snapshot(hs, EVAL_SNAPSHOT, Default::default())
                .ok_or_else(|| {
                    (
                        status::FAILED,
                        "cannot restore the eval context".to_string(),
                    )
                })?;
            let scope = &mut v8::ContextScope::new(hs, context);
            V8::restore(scope, &eval.vm.heap).and_then(|raw| {
                eval.vm.heap.run(|| {
                    shared.enter(invocation, || {
                        run_eval(scope, &eval.vm.heap, raw, name, None, args)
                    })
                })
            })
        };
        locker.remove_slot::<Slot>();
        if reusable && result.is_ok() && eval.contexts == EVAL_CONTEXTS_BEFORE_GC {
            // Start incremental marking before enough retired contexts build up to force a pause.
            locker.memory_pressure_notification(v8::MemoryPressureLevel::Moderate);
            eval.contexts = 0;
        }
        result
    };
    // A failed call can leave microtasks queued or V8's heap limit raised while it unwinds.
    if reusable && result.is_ok() && eval.vm.heap.failure().is_none() {
        EVAL_ISOLATE.set(Some(eval));
    }
    result.map_err(|(code, why)| (code, program.remap(why)))
}

/// A script module's V8 isolate and context.
pub(crate) struct V8 {
    // Dropped first: its handles are released before the isolate goes.
    kept: Mutex<Kept>,
    vm: Isolate,
    /// The raw functions' data, which their callbacks point at.
    _bound: Box<[Bound]>,
    program: Arc<Program>,
    shared: usize,
    sandbox: Option<Limits>,
}

/// How a call into the script ended.
enum Outcome<'s> {
    Value(Local<'s, v8::Value>),
    Threw(Option<Local<'s, v8::Value>>, Option<Local<'s, v8::Message>>),
    Pending,
}

/// `v`, or what its promise settled to after the microtasks ran.
fn settle<'s>(scope: &mut v8::PinScope<'s, '_>, v: Local<'s, v8::Value>) -> Outcome<'s> {
    let slot = scope.get_slot::<Slot>().expect("the script module's slot");
    // A Rust trampoline can re-enter this isolate before the outer JS call has returned.
    // The outer call drains its queue once it has finished running JS.
    if suspended_scope(Arc::as_ptr(&slot.shared).addr()).is_none() {
        scope.perform_microtask_checkpoint();
    }
    let Ok(p) = Local::<v8::Promise>::try_from(v) else {
        return Outcome::Value(v);
    };
    match p.state() {
        v8::PromiseState::Fulfilled => Outcome::Value(p.result(scope)),
        v8::PromiseState::Rejected => Outcome::Threw(Some(p.result(scope)), None),
        v8::PromiseState::Pending => Outcome::Pending,
    }
}

/// The value of the call result `$r` made in try-catch scope `$tc`, settled if it is a
/// promise, or why it failed: what it threw, a promise still pending, or the heap limit.
macro_rules! settled {
    ($heap:expr, $tc:ident, $r:expr) => {{
        let outcome = match $r {
            Some(v) => settle($tc, v),
            None => Outcome::Threw($tc.exception(), $tc.message()),
        };
        if let Some(failure) = $heap.failure() {
            Err(failure)
        } else if $tc.has_terminated() {
            Err((status::LIMIT, "script execution terminated".into()))
        } else {
            match outcome {
                Outcome::Value(v) => Ok(v),
                Outcome::Pending => Err((status::PANIC, PENDING.to_string())),
                Outcome::Threw(e, m) => Err(describe($tc, e, m)),
            }
        }
    }};
}

/// The failure an exception `e` makes; `m`, V8's message about it, gives the position of an
/// error without a stack (a syntax error).
fn describe(
    scope: &mut v8::PinScope,
    e: Option<Local<v8::Value>>,
    m: Option<Local<v8::Message>>,
) -> Fail {
    let Some(e) = e else {
        return (status::PANIC, "the call failed".into());
    };
    let Ok(o) = Local::<v8::Object>::try_from(e) else {
        let text = v8::json::stringify(scope, e).map(|s| s.to_rust_string_lossy(scope));
        let text = text.unwrap_or_else(|| "a value".into());
        return (status::PANIC, format!("threw {text}"));
    };
    let prop = |k: &str| {
        let key = v8::String::new(scope, k)?;
        o.get(scope, key.into())
    };
    let text = |k: &str| {
        let v = prop(k).filter(|v| v.is_string());
        v.map(|v| v.to_rust_string_lossy(scope)).unwrap_or_default()
    };
    let code = prop("status").filter(|v| v.is_number());
    let code = code.and_then(|v| v.int32_value(scope));
    let stack = text("stack");
    let mut fail = thrown(&text("name"), &text("message"), &stack, code);
    if fail.0 == status::PANIC
        && !stack.contains("\n    at ")
        && let Some(m) = m
        && let Some(line) = m.get_line_number(scope)
        && let Some(col) = m.get_start_column().checked_add(1)
    {
        let file = m.get_script_resource_name(scope);
        let file = file
            .map(|f| f.to_rust_string_lossy(scope))
            .unwrap_or_default();
        fail.1 = format!("{}\n    at {file}:{line}:{col}", fail.1);
    }
    fail
}

fn set(scope: &v8::PinScope, o: Local<v8::Object>, key: &str, v: Local<v8::Value>) {
    let key = v8::String::new(scope, key).expect("a short key");
    o.set(scope, key.into(), v);
}

/// The runtime's entry point `name`.
fn entry<'s>(
    scope: &v8::PinScope<'s, '_>,
    raw: Local<'s, v8::Object>,
    name: &str,
) -> Result<Local<'s, v8::Function>, Fail> {
    let key = v8::String::new(scope, name).expect("a short key");
    let f = raw.get(scope, key.into());
    let f = f.and_then(|f| Local::<v8::Function>::try_from(f).ok());
    f.ok_or_else(|| (status::FAILED, format!("the runtime has no `{name}`")))
}

/// Calls the runtime's entry point `name` with `args`; returns its result as JSON if `json`.
fn call_entry<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    heap: &Heap,
    raw: Local<'s, v8::Object>,
    name: &str,
    args: &[Local<'s, v8::Value>],
    json: bool,
) -> Result<Option<String>, Fail> {
    if let Some(failure) = heap.failure() {
        return Err(failure);
    }
    let f = entry(scope, raw, name)?;
    let recv = v8::undefined(scope).into();
    v8::tc_scope!(let tc, &mut *scope);
    let r = f.call(tc, recv, args);
    let v = settled!(heap, tc, r)?;
    if !json || v.is_undefined() {
        return Ok(None);
    }
    let encoded = v8::json::stringify(tc, v);
    settled!(heap, tc, encoded.map(Into::into))?;
    // V8's embedding API converts an undefined JSON result to the text "undefined".
    let text = encoded.map(|s| s.to_rust_string_lossy(tc));
    Ok(text.filter(|s| s != "undefined"))
}

/// The code of module `name`: the runtime, the contract runtime, or the program's.
fn code<'p>(program: &'p Program, name: &str) -> Option<&'p str> {
    match name {
        "luna" => Some(RUNTIME),
        CONTRACT_RUNTIME => Some(CONTRACT),
        name => program.code(name),
    }
}

fn script<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    source: &str,
) -> Result<Local<'s, v8::Value>, Fail> {
    v8::tc_scope!(let tc, scope);
    let code = v8::String::new(tc, source).expect("the prelude");
    v8::Script::compile(tc, code, None)
        .and_then(|s| s.run(tc))
        .ok_or_else(|| {
            let (e, m) = (tc.exception(), tc.message());
            describe(tc, e, m)
        })
}

fn remember(scope: &mut v8::PinScope, name: &str, module: Local<v8::Module>) {
    let global = v8::Global::new(scope, module);
    let slot = scope
        .get_slot_mut::<Slot>()
        .expect("the script module's slot");
    slot.names
        .entry(module.get_identity_hash().get())
        .or_default()
        .push(name.to_string());
    slot.modules.insert(name.to_string(), global);
}

/// Compiles module `name` and every module it imports, once each.
fn compile<'s>(scope: &mut v8::PinScope<'s, '_>, name: &str) -> Option<Local<'s, v8::Module>> {
    let slot = scope.get_slot::<Slot>()?;
    if let Some(m) = slot.modules.get(name) {
        return Some(Local::new(scope, m));
    }
    let program = slot.program.clone();
    let text = v8::String::new(scope, code(&program, name)?)?;
    let file = v8::String::new(scope, name)?;
    let origin = v8::ScriptOrigin::new(
        scope,
        file.into(),
        0,
        0,
        false,
        0,
        None,
        false,
        false,
        true,
        None,
    );
    let mut source = v8::script_compiler::Source::new(text, Some(&origin));
    let m = v8::script_compiler::compile_module(scope, &mut source)?;
    remember(scope, name, m);
    let requests = m.get_module_requests();
    for i in 0..requests.length() {
        let r = requests.get(scope, i)?;
        let r = Local::<v8::ModuleRequest>::try_from(r).ok()?;
        let spec = r.get_specifier().to_rust_string_lossy(scope);
        compile(scope, program.link(name, &spec)?)?;
    }
    Some(m)
}

/// Resolves an import from the modules `compile` made.
fn resolve<'s>(
    context: Local<'s, v8::Context>,
    specifier: Local<'s, v8::String>,
    _: Local<'s, v8::FixedArray>,
    referrer: Local<'s, v8::Module>,
) -> Option<Local<'s, v8::Module>> {
    v8::callback_scope!(unsafe scope, context);
    let spec = specifier.to_rust_string_lossy(scope);
    let slot = scope.get_slot::<Slot>()?;
    let candidates = slot.names.get(&referrer.get_identity_hash().get())?;
    let base = candidates.iter().find(|name| {
        slot.modules
            .get(name.as_str())
            .is_some_and(|module| referrer.eq(module))
    })?;
    let target = slot.program.link(base, &spec)?;
    Some(Local::new(scope, slot.modules.get(target)?))
}

/// Compiles, instantiates and evaluates module `name`; returns its namespace.
fn run_module(
    scope: &mut v8::PinScope,
    heap: &Heap,
    name: &str,
) -> Result<v8::Global<v8::Object>, Fail> {
    v8::tc_scope!(let tc, &mut *scope);
    let failed = |what: &str| (status::PANIC, format!("cannot {what} module `{name}`"));
    let Some(m) = compile(tc, name) else {
        let (e, msg) = (tc.exception(), tc.message());
        return Err(match e {
            Some(_) => describe(tc, e, msg),
            None => failed("compile"),
        });
    };
    if m.instantiate_module(tc, resolve).is_none() {
        let (e, msg) = (tc.exception(), tc.message());
        return Err(match e {
            Some(_) => describe(tc, e, msg),
            None => failed("link"),
        });
    }
    let r = m.evaluate(tc);
    settled!(heap, tc, r)?;
    let ns = Local::<v8::Object>::try_from(m.get_module_namespace());
    let ns = ns.map_err(|_| failed("evaluate"))?;
    Ok(v8::Global::new(tc, ns))
}

fn run_eval(
    scope: &mut v8::PinScope,
    heap: &Heap,
    raw: Local<v8::Object>,
    name: &str,
    test: Option<&str>,
    args: &str,
) -> Result<Option<String>, Fail> {
    let namespace = run_module(scope, heap, name)?;
    let namespace = Local::new(scope, &namespace);
    v8::tc_scope!(let tc, &mut *scope);
    let (f, args) = match test {
        Some(test) => {
            let test = v8::String::new(tc, test)
                .ok_or_else(|| (status::INVALID, "the test name is too long".into()))?;
            (
                entry(tc, raw, "script_test")?,
                [namespace.into(), test.into()],
            )
        }
        None => {
            let key = v8::String::new(tc, "default").expect("a short key");
            let eval = namespace.get(tc, key.into()).ok_or_else(|| {
                let (e, m) = (tc.exception(), tc.message());
                describe(tc, e, m)
            })?;
            let args = v8::String::new(tc, args)
                .ok_or_else(|| (status::LIMIT, "the eval arguments are too long".into()))?;
            (entry(tc, raw, "script_eval")?, [eval, args.into()])
        }
    };
    let recv = v8::undefined(tc).into();
    let result = f.call(tc, recv, &args);
    let result = settled!(heap, tc, result)?;
    let text = Local::<v8::String>::try_from(result).ok();
    Ok(text.map(|s| s.to_rust_string_lossy(tc)))
}

/// The bytes of an `ArrayBuffer` argument.
fn bytes<'a>(v: Local<v8::Value>) -> Buf<'a> {
    let Ok(b) = Local::<v8::ArrayBuffer>::try_from(v) else {
        return Buf::from(&mut [][..]);
    };
    let len = b.byte_length();
    match b.data() {
        // SAFETY: a buffer of this isolate that the call's arguments keep alive. The raw
        // function holds a slice of it only while no JavaScript runs (a compiled call copies
        // its buffers in and out around the trampolines), and the runtime passes distinct
        // buffers to one call.
        Some(p) if len > 0 => unsafe { Buf::new(p.as_ptr() as *mut u8, len) },
        _ => Buf::from(&mut [][..]),
    }
}

/// A new `ArrayBuffer` holding `bytes`.
fn buffer<'s>(scope: &v8::PinScope<'s, '_>, bytes: Vec<u8>) -> Local<'s, v8::ArrayBuffer> {
    let store = v8::ArrayBuffer::new_backing_store_from_vec(bytes).make_shared();
    v8::ArrayBuffer::with_backing_store(scope, &store)
}

/// An Intl operation reads the active language of the call, including a replica's load.
fn default_locale(
    scope: &mut v8::PinScope,
    _: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
) {
    let slot = scope.get_slot::<Slot>().expect("the script module's slot");
    let locale = slot.shared.language();
    let locale = v8::String::new(scope, &locale).expect("a short language tag");
    rv.set(locale.into());
}

/// The callback of every raw function: its data is the function's [`Bound`].
fn raw_call(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments, rv: v8::ReturnValue) {
    let Ok(data) = Local::<v8::External>::try_from(args.data()) else {
        return;
    };
    // SAFETY: the engine keeps its `Bound`s as long as its isolate.
    let (shared, f) = unsafe {
        let bound = &*(data.value() as *const Bound);
        (&*bound.shared, bound.f)
    };
    raw_dispatch(scope, args, rv, shared, f);
}

fn eval_raw_call(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    rv: v8::ReturnValue,
) {
    let index = Local::<v8::Uint32>::try_from(args.data()).expect("the raw function index");
    let shared = scope
        .get_slot::<Slot>()
        .expect("the eval's slot")
        .shared
        .clone();
    raw_dispatch(scope, args, rv, &shared, &RAW[index.value() as usize]);
}

fn raw_dispatch(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
    shared: &Shared,
    f: &RawFn,
) {
    let mut a = [Arg::Num(0.0), Arg::Num(0.0), Arg::Num(0.0), Arg::Num(0.0)];
    for (k, kind) in f.args.iter().enumerate() {
        let v = args.get(k as i32);
        a[k] = match kind {
            Kind::Num => {
                let n = Local::<v8::Number>::try_from(v).map(|n| n.value());
                Arg::Num(n.unwrap_or(f64::NAN))
            }
            Kind::Text => Arg::Text(v.to_rust_string_lossy(scope)),
            Kind::Bytes => Arg::Bytes(bytes(v)),
            Kind::Ids => {
                let ids = Local::<v8::Array>::try_from(v).ok().map(|ids| {
                    let ids = (0..ids.length()).filter_map(|i| ids.get_index(scope, i));
                    let ids = ids.filter_map(|id| Local::<v8::Number>::try_from(id).ok());
                    ids.map(|id| id.value() as u32).collect()
                });
                Arg::Ids(ids.unwrap_or_default())
            }
        };
    }
    let a = &mut a[..f.args.len()];
    let r = if f.calls_out {
        suspend(scope, shared, || shared.raw(f.raw, a))
    } else {
        shared.raw(f.raw, a)
    };
    match r {
        Ret::Undefined => rv.set_undefined(),
        Ret::Num(n) => rv.set_double(n),
        Ret::Text(s) => match v8::String::new(scope, &s) {
            Some(s) => rv.set(s.into()),
            None => rv.set_undefined(),
        },
        Ret::Bytes(b) => rv.set(buffer(scope, b).into()),
        Ret::Events(ev) => {
            let items: [Local<v8::Value>; 6] = [
                v8::Number::new(scope, ev.next).into(),
                v8::Number::new(scope, f64::from(ev.size)).into(),
                buffer(scope, ev.headers).into(),
                buffer(scope, ev.records).into(),
                buffer(scope, ev.payloads).into(),
                buffer(scope, ev.offsets).into(),
            ];
            rv.set(v8::Array::new_with_elements(scope, &items).into());
        }
    }
}

/// Packs the primitive parameters following the function id, without coercion.
fn scalar_args(
    args: &v8::FunctionCallbackArguments,
    params: &[Type],
    buf: &mut [u8],
) -> Option<()> {
    let mut out = Writer::new(buf);
    for (k, ty) in params.iter().enumerate() {
        let v = args.get(k as i32 + 1);
        match ty {
            Type::Num | Type::Entity => out.number(Local::<v8::Number>::try_from(v).ok()?.value()),
            Type::Bool if v.is_boolean() => out.boolean(v.is_true()),
            _ => return None,
        }
        .ok()?;
    }
    Some(())
}

/// A checked entry's scalar result, `null` for a miss, or `[status, message]` for a fault.
fn call_scalar(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
) {
    let Ok(id) = Local::<v8::Uint32>::try_from(args.get(0)) else {
        return rv.set_null();
    };
    let id = id.value();
    let shared = scope
        .get_slot::<Slot>()
        .expect("the script module's slot")
        .shared
        .clone();
    let Some((_, lib)) = shared.library() else {
        return rv.set_null();
    };
    let Some((params, result)) = lib.functions.get(&id).and_then(|f| f.scalar_entry()) else {
        return rv.set_null();
    };
    let len = params.iter().map(Type::size).sum();
    let mut small = [0; 64];
    let mut large;
    let input = match small.get_mut(..len) {
        Some(bytes) => bytes,
        None => {
            large = vec![0; len];
            &mut large
        }
    };
    if scalar_args(&args, params, input).is_none() {
        return rv.set_null();
    }

    // Buffers belong to this call so a trampoline can enter another helper with its own.
    let mut out = [0; 8];
    let r = suspend(scope, &shared, || shared.call_compiled(id, input, &mut out));
    let (code, why) = match r {
        Ok(None) => return rv.set_null(),
        Ok(Some(n)) if n == result.size() => match result {
            Type::Num | Type::Entity => return rv.set_double(f64::from_le_bytes(out)),
            Type::Bool => return rv.set_bool(out[0] != 0),
            Type::Void => return rv.set_undefined(),
            _ => unreachable!("a scalar entry only returns a primitive"),
        },
        Ok(Some(_)) => (
            status::INVALID,
            "the compiled result does not match its signature".into(),
        ),
        Err(failure) => failure,
    };
    let code = v8::Integer::new(scope, code).into();
    let why = v8::String::new(scope, &why).unwrap_or_else(|| v8::String::empty(scope));
    rv.set(v8::Array::new_with_elements(scope, &[code, why.into()]).into());
}

/// `read_component` (a chunk's `get`, once per row) as a V8 fast API call: optimized code
/// calls it directly with unboxed arguments instead of through `raw_call`.
unsafe extern "C" fn fast_read_component(
    _: Local<v8::Value>,
    e: f64,
    id: u32,
    out: Local<v8::Value>,
    options: *mut v8::fast_api::FastApiCallbackOptions,
) -> f64 {
    // SAFETY: V8 passes this call's options, whose data is the function's `Bound`.
    let data = unsafe { (*options).data };
    let Ok(data) = Local::<v8::External>::try_from(data) else {
        return f64::from(status::FAILED);
    };
    // SAFETY: as in `raw_call`.
    let shared = unsafe { &*(*(data.value() as *const Bound)).shared };
    let mut a = [Arg::Num(e), Arg::Num(f64::from(id)), Arg::Bytes(bytes(out))];
    match shared.raw(Raw::ReadComponent, &mut a) {
        Ret::Num(n) => n,
        _ => f64::from(status::FAILED),
    }
}

/// `events_send` (a chunk's `send`, once per event) as a V8 fast API call.
unsafe extern "C" fn fast_events_send(
    _: Local<v8::Value>,
    channel: u32,
    record: Local<v8::Value>,
    payload: Local<v8::Value>,
    options: *mut v8::fast_api::FastApiCallbackOptions,
) -> f64 {
    // SAFETY: as in `fast_read_component`.
    let data = unsafe { (*options).data };
    let Ok(data) = Local::<v8::External>::try_from(data) else {
        return f64::from(status::FAILED);
    };
    // SAFETY: as in `raw_call`.
    let shared = unsafe { &*(*(data.value() as *const Bound)).shared };
    let channel = Arg::Num(f64::from(channel));
    let mut a = [
        channel,
        Arg::Bytes(bytes(record)),
        Arg::Bytes(bytes(payload)),
    ];
    match shared.raw(Raw::EventsSend, &mut a) {
        Ret::Num(n) => n,
        _ => f64::from(status::FAILED),
    }
}

const FAST_EVENTS_SEND: v8::fast_api::CFunction = {
    use v8::fast_api::{CFunction, CFunctionInfo, Int64Representation, Type};
    CFunction::new(
        fast_events_send as *const c_void,
        &CFunctionInfo::new(
            Type::Float64.as_info(),
            &[
                Type::V8Value.as_info(),
                Type::Uint32.as_info(),
                Type::V8Value.as_info(),
                Type::V8Value.as_info(),
                Type::CallbackOptions.as_info(),
            ],
            Int64Representation::Number,
        ),
    )
};

const FAST_READ_COMPONENT: v8::fast_api::CFunction = {
    use v8::fast_api::{CFunction, CFunctionInfo, Int64Representation, Type};
    CFunction::new(
        fast_read_component as *const c_void,
        &CFunctionInfo::new(
            Type::Float64.as_info(),
            &[
                Type::V8Value.as_info(),
                Type::Float64.as_info(),
                Type::Uint32.as_info(),
                Type::V8Value.as_info(),
                Type::CallbackOptions.as_info(),
            ],
            Int64Representation::Number,
        ),
    )
};

unsafe extern "C" fn keep(_: *mut c_void, _: usize, _: *mut c_void) {}

/// Copies an input the script can read into an owned buffer.
///
/// # Safety
/// A nonempty input must be valid to read for `len` bytes.
unsafe fn copy_buffer<'s>(
    scope: &v8::PinScope<'s, '_>,
    p: *const u8,
    len: usize,
) -> Local<'s, v8::ArrayBuffer> {
    let data = if len == 0 {
        Vec::new()
    } else {
        // SAFETY: as the caller promises.
        unsafe { std::slice::from_raw_parts(p, len) }.to_vec()
    };
    buffer(scope, data)
}

/// A writable buffer whose storage belongs to the host call.
struct BorrowedBuffer<'s> {
    value: Local<'s, v8::ArrayBuffer>,
    key: Local<'s, v8::Value>,
}

impl Drop for BorrowedBuffer<'_> {
    fn drop(&mut self) {
        if self.value.detach(Some(self.key)) != Some(true) || !self.value.was_detached() {
            // Returning or unwinding would give this storage back to the caller.
            eprintln!("V8 failed to detach a borrowed script buffer");
            std::process::abort();
        }
    }
}

/// An `ArrayBuffer` over `len` writable bytes at `p`, detached using the call's private key.
///
/// # Safety
/// The bytes must stay valid and exclusively writable until the guard is dropped.
unsafe fn borrow_buffer<'s>(
    scope: &v8::PinScope<'s, '_>,
    p: *mut u8,
    len: usize,
    key: Local<'s, v8::Value>,
) -> BorrowedBuffer<'s> {
    let p = if len == 0 {
        NonNull::<u8>::dangling().as_ptr()
    } else {
        p
    };
    let null = std::ptr::null_mut();
    // SAFETY: as the caller promises.
    let store = unsafe { v8::ArrayBuffer::new_backing_store_from_ptr(p.cast(), len, keep, null) };
    let value = v8::ArrayBuffer::with_backing_store(scope, &store.make_shared());
    value.set_detach_key(key);
    BorrowedBuffer { value, key }
}

/// What every call of one system's `run` passes: the entry point, the system and the clock.
struct Call<'s> {
    run: Local<'s, v8::Function>,
    recv: Local<'s, v8::Value>,
    system: Local<'s, v8::Value>,
    dt: Local<'s, v8::Value>,
    step: Local<'s, v8::Value>,
}

impl<'s> Call<'s> {
    fn run(
        &self,
        scope: &mut v8::PinScope,
        heap: &Heap,
        c: &ChunkCall,
        entities: Local<v8::Value>,
        columns: Local<v8::Value>,
        marks: Local<v8::Value>,
    ) -> Result<(), Fail> {
        let rows = v8::Integer::new_from_unsigned(scope, c.rows as u32).into();
        let args = [
            self.system,
            rows,
            entities,
            columns,
            marks,
            self.dt,
            self.step,
            v8::Boolean::new(scope, c.nans).into(),
        ];
        v8::tc_scope!(let tc, &mut *scope);
        let r = self.run.call(tc, self.recv, &args);
        settled!(heap, tc, r).map(|_| ())
    }
}

/// One call of a system's `run` over a large chunk, with writable buffers detached on return.
fn run_chunk(
    scope: &mut v8::PinScope,
    heap: &Heap,
    call: &Call,
    c: &ChunkCall,
) -> Result<(), Fail> {
    v8::scope!(let hs, &mut *scope);
    // SAFETY: the chunk's rows stay valid and its writable ranges stay exclusive until
    // the guards detach their buffers on return.
    let ents = unsafe { copy_buffer(hs, c.entities, c.rows * 8) };
    let key = v8::Object::new(hs).into();
    let mut borrowed = Vec::with_capacity(c.columns.len());
    let list: Vec<Local<v8::Value>> = c
        .columns
        .iter()
        .map(|&(p, len, read_only)| {
            if read_only {
                unsafe { copy_buffer(hs, p, len) }.into()
            } else {
                let buffer = unsafe { borrow_buffer(hs, p, len, key) };
                let value = buffer.value.into();
                borrowed.push(buffer);
                value
            }
        })
        .collect();
    let columns = v8::Array::new_with_elements(hs, &list).into();
    let marks = c
        .marks
        .map(|p| unsafe { borrow_buffer(hs, p, c.rows, key) });
    let m = match &marks {
        Some(m) => m.value.into(),
        None => v8::undefined(hs).into(),
    };
    call.run(hs, heap, c, ents.into(), columns, m)
}

impl V8 {
    /// A fresh isolate and context with the globals pruned, the raw functions bound and the
    /// `luna` runtime evaluated.
    pub(crate) fn new(
        program: Arc<Program>,
        shared: Arc<Shared>,
        sandbox: Option<&Limits>,
    ) -> Result<V8, String> {
        check_stack().map_err(|(_, why)| why)?;
        let memory_mb = sandbox.map_or(HEAP_MB, |limits| limits.memory_mb.max(1));
        let timeout_ms = sandbox.map_or(0, |limits| limits.timeout_ms.max(1));
        let bound: Box<[Bound]> = RAW
            .iter()
            .map(|f| Bound {
                shared: Arc::as_ptr(&shared),
                f,
            })
            .collect();
        let vm = open_isolate(Self::isolate_params()?, memory_mb, timeout_ms)?;
        let shared_key = Arc::as_ptr(&shared).addr();
        let mut prelude = crate::backend::prelude(program.platform);
        if !shared.strings {
            prelude.push_str(NO_STRINGS);
        }
        let kept = {
            let mut locker = vm.handle.lock();
            let heap = &vm.heap;
            locker.set_slot(Slot::new(program.clone(), shared));
            v8::scope!(let hs, &mut *locker);
            let context = v8::Context::new(hs, Default::default());
            let scope = &mut v8::ContextScope::new(hs, context);
            let raw = Self::setup(scope, heap, Some(&bound), context, &prelude);
            let raw = heap.failure().map_or(raw, Err).map_err(|(_, why)| why)?;
            Kept {
                context: v8::Global::new(scope, context),
                raw: v8::Global::new(scope, raw),
                exports: None,
            }
        };
        Ok(V8 {
            kept: Mutex::new(kept),
            vm,
            _bound: bound,
            program,
            shared: shared_key,
            sandbox: sandbox.cloned(),
        })
    }

    fn snapshot_params() -> v8::CreateParams {
        v8::CreateParams::default().external_references(
            vec![
                v8::ExternalReference {
                    function: default_locale.map_fn_to(),
                },
                v8::ExternalReference {
                    function: eval_raw_call.map_fn_to(),
                },
                v8::ExternalReference {
                    function: call_scalar.map_fn_to(),
                },
            ]
            .into(),
        )
    }

    pub(crate) fn isolate_params() -> Result<v8::CreateParams, String> {
        let bytes = Self::startup_snapshot()?;
        Ok(Self::snapshot_params().snapshot_blob(bytes.into()))
    }

    /// Initializes V8 and creates its shared snapshot before handing out any isolate parameters.
    fn startup_snapshot() -> Result<&'static [u8], String> {
        static SNAPSHOT: OnceLock<Result<Box<[u8]>, String>> = OnceLock::new();
        SNAPSHOT
            .get_or_init(|| {
                // A caller may have already spent the thread's V8 stack budget.
                thread::Builder::new()
                    .name("luna-v8-startup".into())
                    .stack_size(2 * THREAD_STACK)
                    .spawn(Self::initialize)
                    .map_err(|e| format!("cannot start the V8 initialization thread: {e}"))?
                    .join()
                    .map_err(|_| "the V8 initialization thread panicked".to_string())?
            })
            .as_deref()
            .map_err(Clone::clone)
    }

    fn initialize() -> Result<Box<[u8]>, String> {
        v8::V8::set_flags_from_string(&format!("--stack-size={STACK_KIB}"));
        // Other engine threads may already exist when V8 starts.
        let platform = v8::new_unprotected_default_platform(0, false).make_shared();
        v8::V8::initialize_platform(platform);
        v8::V8::initialize();

        let mut isolate = v8::Isolate::snapshot_creator(None, Some(Self::snapshot_params()));
        isolate.set_microtasks_policy(v8::MicrotasksPolicy::Explicit);
        let heap = Heap::new(&isolate, HEAP_MB, 0);
        isolate.set_slot(Slot::new(Arc::default(), Arc::default()));
        let setup = {
            v8::scope!(let hs, &mut isolate);
            let plain = v8::Context::new(hs, Default::default());
            hs.set_default_context(plain);
            let setup = catch_unwind(AssertUnwindSafe(|| -> Result<(), String> {
                let context = v8::Context::new(hs, Default::default());
                let scope = &mut v8::ContextScope::new(hs, context);
                let raw = Self::setup(scope, &heap, None, context, SAVE_FUNCTION)
                    .map_err(|(_, why)| why)?;
                scope.add_context_data(context, raw);
                let prune = script(scope, PRUNE).map_err(|(_, why)| why)?;
                scope.add_context_data(context, prune);
                for name in SNAPSHOT_MODULES {
                    let slot = scope.get_slot::<Slot>().expect("the eval runtime's slot");
                    let module = Local::new(scope, &slot.modules[name]);
                    scope.add_context_data(context, module);
                }
                assert_eq!(scope.add_context(context), EVAL_SNAPSHOT);
                Ok(())
            }));
            hs.remove_slot::<Slot>();
            setup.unwrap_or_else(|_| Err("V8 panicked while initializing the eval context".into()))
        };
        // V8 requires consuming the snapshot creator even when the eval context failed.
        let data = isolate.create_blob(v8::FunctionCodeHandling::Keep);
        setup?;
        let data = data.ok_or("cannot snapshot the eval runtime")?;
        Ok(data.to_vec().into_boxed_slice())
    }

    fn restore<'s>(
        scope: &mut v8::PinScope<'s, '_>,
        heap: &Heap,
    ) -> Result<Local<'s, v8::Object>, Fail> {
        let failed = |e| {
            (
                status::FAILED,
                format!("cannot restore the eval runtime: {e}"),
            )
        };
        let raw = scope
            .get_context_data_from_snapshot_once::<v8::Object>(0)
            .map_err(failed)?;
        // V8 still needs its builtins during deserialization, so prune them after it finishes.
        let prune = scope
            .get_context_data_from_snapshot_once::<v8::Function>(1)
            .map_err(failed)?;
        {
            v8::tc_scope!(let tc, &mut *scope);
            let recv = v8::undefined(tc).into();
            let r = prune.call(tc, recv, &[]);
            settled!(heap, tc, r)?;
        }
        for (i, name) in SNAPSHOT_MODULES.into_iter().enumerate() {
            let module = scope
                .get_context_data_from_snapshot_once::<v8::Module>(i + 2)
                .map_err(failed)?;
            remember(scope, name, module);
        }
        Ok(raw)
    }

    /// Installs Intl, runs the prelude and evaluates the runtime with the raw functions bound.
    fn setup<'s>(
        scope: &mut v8::PinScope<'s, '_>,
        heap: &Heap,
        bound: Option<&[Bound]>,
        context: Local<v8::Context>,
        prelude: &str,
    ) -> Result<Local<'s, v8::Object>, Fail> {
        {
            v8::tc_scope!(let tc, &mut *scope);
            let source = include_str!("runtime/v8-intl.js");
            let code = v8::String::new(tc, source).expect("the Intl initializer");
            let r = v8::Script::compile(tc, code, None).and_then(|s| s.run(tc));
            let init = Local::<v8::Function>::try_from(settled!(heap, tc, r)?)
                .map_err(|_| (status::FAILED, "cannot initialize Intl".to_string()))?;
            let locale = v8::Function::new(tc, default_locale).expect("the locale callback");
            let recv = v8::undefined(tc).into();
            let r = init.call(tc, recv, &[locale.into()]);
            settled!(heap, tc, r)?;
        }
        script(scope, prelude)?;
        let raw = v8::Object::new(scope);
        let statuses = v8::Object::new(scope);
        for (code, name) in status::ALL {
            let code = v8::Integer::new(scope, code).into();
            set(scope, statuses, name, code);
        }
        set(scope, raw, "statuses", statuses.into());
        Self::bind(scope, raw, bound)?;
        let global = context.global(scope);
        set(scope, global, "__luna_raw", raw.into());
        run_module(scope, heap, "luna")?;
        let key = v8::String::new(scope, "handle").expect("a short key");
        let handle = raw.get(scope, key.into());
        let handle = handle.unwrap_or_else(|| v8::undefined(scope).into());
        set(scope, global, "__luna_handle", handle);
        run_module(scope, heap, CONTRACT_RUNTIME)?;
        Ok(raw)
    }

    fn bind(
        scope: &mut v8::PinScope,
        raw: Local<v8::Object>,
        bound: Option<&[Bound]>,
    ) -> Result<(), Fail> {
        for (index, f) in RAW.iter().enumerate() {
            let func = if let Some(bound) = bound {
                let data = v8::External::new(scope, &bound[index] as *const Bound as *mut c_void);
                let fast: Option<&'static [v8::fast_api::CFunction]> = match f.raw {
                    Raw::ReadComponent => Some(&[FAST_READ_COMPONENT]),
                    Raw::EventsSend => Some(&[FAST_EVENTS_SEND]),
                    _ => None,
                };
                match fast {
                    Some(fast) => {
                        let t = v8::FunctionTemplate::builder(raw_call).data(data.into());
                        t.build_fast(scope, fast).get_function(scope)
                    }
                    None => v8::Function::builder(raw_call)
                        .data(data.into())
                        .build(scope),
                }
            } else {
                let data = v8::Integer::new_from_unsigned(scope, index as u32);
                v8::Function::builder(eval_raw_call)
                    .data(data.into())
                    .build(scope)
            };
            let func = func.ok_or_else(|| (status::FAILED, format!("cannot bind `{}`", f.name)))?;
            set(scope, raw, f.name, func.into());
        }
        let scalar = v8::Function::new(scope, call_scalar).ok_or_else(|| {
            (
                status::FAILED,
                "cannot bind the scalar checked entry".into(),
            )
        })?;
        set(scope, raw, "call_scalar", scalar.into());
        Ok(())
    }

    /// Runs `f` in the module's context, including during a raw callback on this thread.
    fn with<R>(&self, f: impl FnOnce(&mut v8::PinScope) -> Result<R, Fail>) -> Result<R, Fail> {
        check_stack()?;
        if let Some(suspended) = suspended_scope(self.shared) {
            if let Some(failure) = self.vm.heap.failure() {
                return Err(failure);
            }
            // SAFETY: the matching callback waits on this thread and lends its live scope
            // until the host call returns. The isolate remains locked by the outer call.
            let scope = unsafe { &mut *suspended.cast::<v8::PinScope>() };
            unsafe { scope.enter() };
            let entered = Leave(scope);
            v8::scope!(let scope, &mut *entered.0);
            return f(scope);
        }
        let mut locker = self.vm.handle.lock();
        v8::scope!(let hs, &mut *locker);
        let context = Local::new(
            hs,
            &self.kept.lock().unwrap_or_else(|e| e.into_inner()).context,
        );
        let scope = &mut v8::ContextScope::new(hs, context);
        self.vm.heap.run(|| f(scope))
    }

    fn raw<'s>(&self, scope: &v8::PinScope<'s, '_>) -> Local<'s, v8::Object> {
        Local::new(
            scope,
            &self.kept.lock().unwrap_or_else(|e| e.into_inner()).raw,
        )
    }

    /// Calls the runtime's entry point `name` with the entry module's namespace.
    fn with_exports(&self, name: &str) -> Result<(), Fail> {
        let heap = &*self.vm.heap;
        self.with(|scope| {
            let exports = self
                .kept
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .exports
                .as_ref()
                .map(|ns| Local::new(scope, ns));
            let Some(ns) = exports else {
                return Ok(());
            };
            let raw = self.raw(scope);
            call_entry(scope, heap, raw, name, &[ns.into()], false).map(|_| ())
        })
    }
}

impl Engine for V8 {
    fn evaluate(&self, entry: &str) -> Result<(), Fail> {
        let heap = &*self.vm.heap;
        self.with(|scope| {
            let raw = self.raw(scope);
            call_entry(scope, heap, raw, "begin_eval", &[], false)?;
            let ns = run_module(scope, heap, entry);
            call_entry(scope, heap, raw, "end_eval", &[], false)?;
            let ns = ns?;
            self.kept.lock().unwrap_or_else(|e| e.into_inner()).exports = Some(ns);
            Ok(())
        })
    }

    fn load(&self) -> Result<(), Fail> {
        self.with_exports("load")
    }

    fn unload(&self) -> Result<(), Fail> {
        self.with_exports("unload")
    }

    fn run_chunks(&self, system: u32, dt: f64, step: f64, feed: &mut Feed) -> Result<(), Fail> {
        let heap = &*self.vm.heap;
        self.with(|scope| {
            let raw = self.raw(scope);
            let call = Call {
                run: entry(scope, raw, "run_chunk")?,
                recv: v8::undefined(scope).into(),
                system: v8::Integer::new_from_unsigned(scope, system).into(),
                dt: v8::Number::new(scope, dt).into(),
                step: v8::Number::new(scope, step).into(),
            };
            feed(&mut |c: &ChunkCall| run_chunk(scope, heap, &call, c))
        })
    }

    fn run_reader(&self, system: u32, dt: f64, step: f64) -> Result<(), Fail> {
        self.with(|scope| {
            let raw = self.raw(scope);
            let args = [
                v8::Integer::new_from_unsigned(scope, system).into(),
                v8::Number::new(scope, dt).into(),
                v8::Number::new(scope, step).into(),
            ];
            call_entry(scope, &self.vm.heap, raw, "run_reader", &args, false).map(|_| ())
        })
    }

    fn invoke(&self, index: u32, args: &str) -> Result<String, Fail> {
        let heap = &*self.vm.heap;
        let text = self.with(|scope| {
            let raw = self.raw(scope);
            let args = [
                v8::Integer::new_from_unsigned(scope, index).into(),
                v8::String::new(scope, args)
                    .ok_or_else(|| (status::INVALID, "the arguments are too long".to_string()))?
                    .into(),
            ];
            call_entry(scope, heap, raw, "invoke", &args, true)
        })?;
        Ok(text.unwrap_or_else(|| "null".into()))
    }

    fn script_eval(
        &self,
        name: &str,
        test: Option<&str>,
        args: &str,
    ) -> Result<Option<String>, Fail> {
        self.with(|scope| run_eval(scope, &self.vm.heap, self.raw(scope), name, test, args))
    }

    fn call_script(&self, function: u32, args: &[u8]) -> Result<Vec<u8>, Fail> {
        // V8 measures its budget from the thread's stack start. Leave space to enter
        // JavaScript and report a fault even when the native stack itself has room.
        let used = luna_js_rt::stack_size()
            .zip(luna_js_rt::stack_left())
            .map(|(size, left)| size.saturating_sub(left));
        if used.is_some_and(|used| used > (STACK_KIB << 10) - HOST_STACK) {
            return Err((
                status::LIMIT,
                format!(
                    "calls between the module's Rust and script parts leave less than {} KiB \
                     of V8's stack budget",
                    HOST_STACK >> 10
                ),
            ));
        }
        self.with(|scope| {
            let raw = self.raw(scope);
            let call = entry(scope, raw, "call_script")?;
            let function = v8::Integer::new_from_unsigned(scope, function).into();
            let args = buffer(scope, args.to_vec()).into();
            let recv = v8::undefined(scope).into();
            v8::tc_scope!(let tc, &mut *scope);
            let result = call.call(tc, recv, &[function, args]);
            let result = settled!(&self.vm.heap, tc, result)?;
            Ok(bytes(result).get().to_vec())
        })
    }

    fn serve(
        &self,
        index: u32,
        entry: u32,
        input: &[u8],
        output: &mut [u8],
        exclusive: bool,
    ) -> Result<(), Fail> {
        let heap = &*self.vm.heap;
        self.with(|scope| {
            let raw = self.raw(scope);
            let i = buffer(scope, input.to_vec());
            let key = v8::Object::new(scope).into();
            // SAFETY: the exclusive output borrow lasts until its guard detaches.
            let o = unsafe { borrow_buffer(scope, output.as_mut_ptr(), output.len(), key) };
            let args = [
                v8::Integer::new_from_unsigned(scope, index).into(),
                v8::Integer::new_from_unsigned(scope, entry).into(),
                i.into(),
                o.value.into(),
                v8::Boolean::new(scope, exclusive).into(),
            ];
            call_entry(scope, heap, raw, "serve", &args, false).map(|_| ())
        })
    }

    fn replica(&self, shared: Arc<Shared>) -> Option<Result<Box<dyn Engine>, String>> {
        let r = V8::new(self.program.clone(), shared, self.sandbox.as_ref());
        Some(r.map(|e| Box::new(e) as Box<dyn Engine>))
    }
}
