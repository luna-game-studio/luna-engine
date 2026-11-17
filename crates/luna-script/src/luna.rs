//! The `luna-js` backend: luna's own JavaScript engine. One runtime and context per script
//! module load, per replica and per eval, each a copy of a template that holds the pruned
//! globals, the raw functions and the evaluated `luna` runtime; columns as external
//! `ArrayBuffer`s detached after each call; fuel, memory and stack limits for sandboxed
//! modules, whose replicas draw from one pool of fuel.

use std::cell::Cell;
use std::sync::{Arc, Mutex, OnceLock};

use luna_abi::status;
use luna_app::Limits;
use luna_js::embed::{self, Context, Error, ModuleSource, Template};
use luna_js::heap::{External, Ref, Value};
use luna_js::limits::{Fuel, FuelPool, Limits as JsLimits, Terminated};
use luna_js::object::{Call, JsObject};
use luna_js::realm::{Intrinsic, Realm};
use luna_js::{Completion, Exception, PromiseState, Runtime};

use crate::backend::{CONTRACT, ChunkCall, Engine, Feed, RUNTIME, prelude, thrown};
use crate::raw::{Arg, Buf, Fail, Kind, RAW, Ret, Shared};
use crate::source::{CONTRACT_RUNTIME, Program};

/// What the native functions of a module's context read: the module's state, and whether
/// its realm compiles code from strings.
struct Data {
    shared: Arc<Shared>,
    strings: bool,
}

/// The templates, one per determinism class: `math` as the engine's own `Math`, or the
/// `platform` class whose `Math` the runtime replaces.
static TEMPLATES: [OnceLock<Arc<Template>>; 2] = [OnceLock::new(), OnceLock::new()];

/// The template of modules of the class `platform` says, built once per process.
fn template(platform: bool) -> Result<Arc<Template>, String> {
    let slot = &TEMPLATES[usize::from(platform)];
    if let Some(template) = slot.get() {
        return Ok(template.clone());
    }
    let built = Template::build(JsLimits::default(), |cx| runtime(cx, platform))?;
    Ok(slot.get_or_init(|| Arc::new(built)).clone())
}

/// The template's prelude: the pruning, the raw functions and the constructor of functions
/// the runtime takes, then the runtime and the contract module. Keeps the raw object.
fn runtime(cx: &mut Context<'_>, platform: bool) -> Result<(), Error> {
    cx.eval("prelude.js", &prelude(platform))?;
    let compile = cx.function("compile", 2, compile);
    cx.set_global("__luna_function", compile);
    cx.set_global("__luna_engine_math", Value::boolean(true));
    let raw: Value = cx.new_object().into();
    let statuses: Value = cx.new_object().into();
    for (code, name) in status::ALL {
        set(cx, &statuses, name, Value::number(f64::from(code)));
    }
    set(cx, &raw, "statuses", statuses);
    for (index, f) in RAW.iter().enumerate() {
        let data = Value::number(index as f64);
        let function = cx.native_function(f.name, 0, call_raw, data);
        set(cx, &raw, f.name, function.into());
    }
    cx.set_global("__luna_raw", raw.clone());
    cx.run_module("luna", RUNTIME)?;
    let handle = cx.property(&raw, "handle")?;
    cx.set_global("__luna_handle", handle);
    cx.run_module(CONTRACT_RUNTIME, CONTRACT)?;
    cx.hold(raw);
    Ok(())
}

/// Sets `object[key]` to `value`: writable, enumerable and configurable.
fn set(cx: &mut Context<'_>, object: &Value, key: &str, value: Value) {
    let object = object.to_ref::<JsObject>().expect("an object");
    let key = cx.name(key);
    let property = luna_js::object::Descriptor::data(value, luna_js::object::Flags::ALL);
    cx.define_own_property(&object, &key, &property)
        .expect("an ordinary object takes a property");
}

/// `__luna_function(...params, body)`: the constructor of functions for the runtime's
/// generated readers, which compiles whatever the realm allows scripts.
fn compile(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    let strings = call.host::<Data>().is_none_or(|data| data.strings);
    let realm = call.realm.clone();
    let function = call.rt.intrinsic(Intrinsic::Function);
    call.rt.set_compile_strings(&realm, true);
    let made = call.rt.construct(&function, args, &function);
    call.rt.set_compile_strings(&realm, strings);
    made
}

thread_local! {
    /// The runtime whose raw function runs on this thread: a trampoline from compiled code
    /// that function called runs in it, since its engine's lock is held already.
    static NESTED: Cell<*mut Runtime> = const { Cell::new(std::ptr::null_mut()) };
}

/// A raw function: the entry of `RAW` its data names, with the runtime's arguments, over
/// the module's state.
fn call_raw(call: &mut Call<'_>, _: Value, values: &[Value]) -> Completion {
    let index = call.data.as_number().expect("a raw function's index") as usize;
    let f = &RAW[index];
    let data = call
        .host::<Data>()
        .expect("a module's context has its data");
    let rt = &mut *call.rt;
    let mut args = raw_args(rt, f.args, values)?;
    /// Puts back the runtime a raw function nested in, also when the function panics.
    struct Restore(*mut Runtime);
    impl Drop for Restore {
        fn drop(&mut self) {
            NESTED.set(self.0);
        }
    }
    let restore = Restore(NESTED.replace(rt as *mut Runtime));
    let r = data.shared.raw(f.raw, &mut args);
    drop(restore);
    drop(args);
    // The names it added to the Registry, which keeps them for good.
    let names = data.shared.take_unpaid() as u64;
    rt.charge(names.div_ceil(luna_js::limits::BYTES_PER_UNIT))?;
    raw_result(rt, r)
}

/// The arguments of a raw function taking `kinds`, from the runtime's `values`. Out of line,
/// as [`raw_result`]: calls that nest through the raw function do not keep their frames.
#[inline(never)]
fn raw_args<'a>(
    rt: &mut Runtime,
    kinds: &[Kind],
    values: &'a [Value],
) -> Result<Vec<Arg<'a>>, Exception> {
    let mut args = Vec::with_capacity(kinds.len());
    for (k, kind) in kinds.iter().enumerate() {
        let v = values.get(k).cloned().unwrap_or(Value::UNDEFINED);
        args.push(match kind {
            Kind::Num => Arg::Num(v.as_number().unwrap_or(f64::NAN)),
            Kind::Text => {
                // Copied out of the engine (and hashed, for a symbol): charged by its length,
                // as the engine charges its own string work.
                let len = luna_js::string::JsString::from_value(&v).map_or(0, |s| s.len());
                rt.charge(1 + len as u64 / 64)?;
                Arg::Text(text(&v))
            }
            Kind::Bytes => {
                let (at, len) = rt
                    .array_buffer_bytes(&v)
                    .unwrap_or((std::ptr::null_mut(), 0));
                // SAFETY: a buffer of this runtime, which `values` keep alive through the call.
                // The raw function holds a slice of it only while no JavaScript runs (a
                // compiled call copies its buffers in and out around the trampolines), and the
                // runtime passes distinct buffers to one call.
                Arg::Bytes(unsafe { Buf::new(at, len) })
            }
            Kind::Ids => Arg::Ids(ids(rt, &v)?),
        });
    }
    Ok(args)
}

/// The runtime's value of what a raw function returned.
#[inline(never)]
fn raw_result(rt: &mut Runtime, r: Ret) -> Completion {
    Ok(match r {
        Ret::Undefined => Value::UNDEFINED,
        Ret::Num(n) => Value::number(n),
        Ret::Text(s) => rt.string(&s).into(),
        Ret::Bytes(b) => rt.new_array_buffer(b)?.into(),
        Ret::Events(ev) => {
            let mut all = vec![Value::number(ev.next), Value::number(f64::from(ev.size))];
            for bytes in [ev.headers, ev.records, ev.payloads, ev.offsets] {
                all.push(rt.new_array_buffer(bytes)?.into());
            }
            rt.new_array(all).into()
        }
    })
}

/// The text of a string value; empty for anything else.
fn text(v: &Value) -> String {
    luna_js::string::JsString::from_value(v)
        .map_or_else(String::new, |s| luna_js::testing::text(&s))
}

/// The elements of an array of numbers, as `u32`s.
fn ids(rt: &mut Runtime, v: &Value) -> Result<Vec<u32>, Exception> {
    if v.to_ref::<JsObject>().is_none() {
        return Ok(Vec::new());
    }
    let length = rt.get_v(v, luna_js::atom::Atom::LENGTH)?;
    let length = length.as_number().unwrap_or(0.0) as u32;
    let mut ids = Vec::with_capacity(length.min(1 << 16) as usize);
    for index in 0..length {
        let atom = luna_js::atom::Atom::from_index(index).expect("an index");
        let id = rt.get_v(v, atom)?;
        ids.push(id.as_number().unwrap_or(0.0) as u32);
    }
    Ok(ids)
}

/// Resolves imports and loads modules from the script module's program, whose imports were
/// checked when it was built; no clock, UTC, and the active language of `luna.i18n` as the
/// default locale, read through the module's shared state.
struct Load(Arc<Program>, Arc<Shared>);

impl embed::Host for Load {
    fn stack_left(&mut self) -> Option<usize> {
        luna_script_rt::stack_left()
    }

    fn load_module(
        &mut self,
        referrer: &str,
        specifier: &str,
        _: &[(String, String)],
    ) -> Result<ModuleSource, String> {
        let name = match specifier {
            "luna" => "luna",
            _ => self.0.link(referrer, specifier).ok_or_else(|| {
                format!(
                    "could not resolve '{specifier}' from '{referrer}': a script module imports \
                     only `luna`, its own files by relative paths and the contract modules of \
                     the modules it requires, by literal names"
                )
            })?,
        };
        let text = match name {
            "luna" => RUNTIME,
            CONTRACT_RUNTIME => CONTRACT,
            name => self.0.code(name).ok_or_else(|| {
                format!("could not load '{name}': not a file of the module or a contract module")
            })?,
        };
        Ok(ModuleSource {
            name: name.to_string(),
            text: text.to_string(),
        })
    }

    fn default_locale(&mut self) -> String {
        self.1.language()
    }
}

/// A context's runtime and the values the engine keeps of it.
struct State {
    rt: Runtime,
    realm: Ref<Realm>,
    /// The runtime's raw object, with its entry points.
    raw: Value,
    /// The entry module's namespace, once evaluated.
    exports: Option<Value>,
}

/// A script module's `luna-js` runtime and context. Its values are used only under its lock,
/// or by a trampoline of a raw function that runs under it.
pub(crate) struct Luna {
    state: Mutex<Box<State>>,
    /// Where the runtime in `state` is, which does not move: what [`NESTED`] is compared
    /// with, never read through.
    rt: *const Runtime,
    sandbox: Option<Limits>,
    /// What a sandboxed module and its replicas draw their fuel from.
    fuel: Option<Arc<FuelPool>>,
    program: Arc<Program>,
    strings: bool,
}

// SAFETY: the runtime and every value of it are in `state`, used only under its lock, or on
// the thread that holds it by a trampoline (`NESTED`); nothing of the runtime is kept
// outside, so the engine moves between threads as a whole.
unsafe impl Send for Luna {}
// SAFETY: as above; `&Luna` reaches the runtime only through the lock.
unsafe impl Sync for Luna {}

/// What ended a call, as a status and its text, with the stack's positions as they are; a
/// thrown value that runs away when it is read ends the call on that limit. `sandboxed`: the
/// engine's own stack overflow is `LIMIT`.
fn caught(rt: &mut Runtime, e: Exception, sandboxed: bool) -> Fail {
    let t = match rt.uncaught(e) {
        Error::Terminated(why) => return (status::LIMIT, terminated(why)),
        Error::Thrown(t) => t,
    };
    // A read of what was thrown runs its getters and `toJSON`: a limit they reach ends the
    // call, anything they throw leaves the read empty.
    let read = |rt: &mut Runtime, r: Completion| match r {
        Ok(v) => Ok(Some(v)),
        Err(e) => match rt.uncaught(e) {
            Error::Terminated(why) => Err((status::LIMIT, terminated(why))),
            Error::Thrown(_) => Ok(None),
        },
    };
    if t.value.to_ref::<JsObject>().is_none() {
        let shown = rt.json_stringify(&t.value);
        let shown = match read(rt, shown) {
            Ok(shown) => shown.map(|v| text(&v)).filter(|s| !s.is_empty()),
            Err(fail) => return fail,
        };
        return (
            status::PANIC,
            format!("threw {}", shown.unwrap_or_else(|| "a value".into())),
        );
    }
    let key = rt.name("status").atom();
    let code = rt.get_v(&t.value, key);
    let code = match read(rt, code) {
        Ok(code) => code.and_then(|v| v.as_number()).map(|n| n as i32),
        Err(fail) => return fail,
    };
    let (code, why) = thrown(&t.name, &t.message, &t.stack, code);
    match sandboxed && rt.is_stack_overflow(&t.value) {
        true => (status::LIMIT, why),
        false => (code, why),
    }
}

/// Why a call terminated.
fn terminated(why: Terminated) -> String {
    match why {
        Terminated::Fuel => "ran out of fuel".into(),
        Terminated::Memory => "out of memory".into(),
        Terminated::Stopped => "stopped".into(),
    }
}

/// `v`, or what its promise settled to once the jobs ran; the jobs are drained either way.
fn settle(rt: &mut Runtime, v: Value) -> Completion {
    rt.run_jobs()?;
    match rt.promise_state(&v) {
        None | Some((PromiseState::Fulfilled, _)) => match rt.promise_state(&v) {
            Some((_, value)) => Ok(value),
            None => Ok(v),
        },
        Some((PromiseState::Rejected, reason)) => Err(Exception::new(reason)),
        Some((PromiseState::Pending, _)) => {
            Err(rt.type_error("a promise was still pending when the call returned"))
        }
    }
}

/// An external `ArrayBuffer` over `len` bytes at `ptr`, which JavaScript cannot write if
/// `read_only`.
///
/// # Safety
/// The bytes stay valid, and nothing else touches them while scripts run, until the buffer
/// is detached.
unsafe fn external(rt: &mut Runtime, ptr: *const u8, len: usize, read_only: bool) -> Value {
    // SAFETY: as the caller says.
    let external = unsafe { External::new(ptr.cast_mut(), len, read_only) };
    rt.external_buffer(external).into()
}

/// One call of a system's `run` over the chunk call's columns, detached when it returns.
fn run_chunk(
    rt: &mut Runtime,
    raw: &Value,
    run: &Value,
    system: u32,
    c: &ChunkCall,
    dt: f64,
    step: f64,
) -> Completion {
    let mut buffers = Vec::with_capacity(c.columns.len() + 2);
    // SAFETY (for every buffer): the chunk's rows stay valid while the script runs, and the
    // buffers are detached before it returns.
    let ents = unsafe { external(rt, c.entities, c.rows * 8, true) };
    buffers.push(ents.clone());
    let mut columns = Vec::with_capacity(c.columns.len());
    for &(p, len, read_only) in c.columns {
        let b = unsafe { external(rt, p, len, read_only) };
        columns.push(b.clone());
        buffers.push(b);
    }
    let columns: Value = rt.new_array(columns).into();
    let marks = match c.marks {
        None => Value::UNDEFINED,
        Some(p) => {
            let b = unsafe { external(rt, p, c.rows, false) };
            buffers.push(b.clone());
            b
        }
    };
    let args = [
        Value::number(f64::from(system)),
        Value::number(c.rows as f64),
        ents,
        columns,
        marks,
        Value::number(dt),
        Value::number(step),
        Value::boolean(c.nans),
    ];
    let r = rt.call(run, raw, &args).and_then(|v| settle(rt, v));
    for b in &buffers {
        rt.detach(b);
    }
    r
}

impl Luna {
    /// A fresh runtime and context, a copy of the template, with fuel, memory and stack
    /// limits when `sandbox` is given; `strings` says whether its realm compiles code from
    /// strings.
    pub(crate) fn new(
        program: Arc<Program>,
        shared: Arc<Shared>,
        sandbox: Option<&Limits>,
        strings: bool,
    ) -> Result<Luna, String> {
        let fuel = sandbox.map(|l| FuelPool::new(l.fuel_per_frame));
        Luna::with_fuel(program, shared, sandbox.cloned(), fuel, strings)
    }

    fn with_fuel(
        program: Arc<Program>,
        shared: Arc<Shared>,
        sandbox: Option<Limits>,
        fuel: Option<Arc<FuelPool>>,
        strings: bool,
    ) -> Result<Luna, String> {
        let limits = match (&sandbox, &fuel) {
            (Some(limits), Some(pool)) => JsLimits {
                fuel: Fuel::Pool(pool.clone()),
                memory: Some(u64::from(limits.memory_mb) << 20),
                ..JsLimits::default()
            },
            _ => JsLimits::default(),
        };
        let mut rt = Runtime::with_limits(limits);
        rt.set_host(Box::new(Load(program.clone(), shared.clone())));
        if let Some(data) = &shared.intl {
            rt.set_intl_data(data.clone());
        }
        rt.set_template(template(program.platform)?);
        let (realm, raw) = {
            let mut cx = rt.context();
            cx.set_host_data(Arc::new(Data { shared, strings }));
            let realm = cx.realm();
            cx.set_compile_strings(&realm, strings);
            (realm, cx.held()[0].clone())
        };
        let state = Box::new(State {
            rt,
            realm,
            raw,
            exports: None,
        });
        let rt: *const Runtime = &state.rt;
        Ok(Luna {
            state: Mutex::new(state),
            rt,
            sandbox,
            fuel,
            program,
            strings,
        })
    }

    /// `LIMIT` for a sandboxed module out of fuel, memory or stack.
    fn limit(&self, (code, why): Fail) -> Fail {
        if code == status::LIMIT {
            let why = match (&self.sandbox, why.as_str()) {
                (Some(l), "ran out of fuel") => {
                    format!("ran out of fuel ({} units per frame)", l.fuel_per_frame)
                }
                _ => why,
            };
            return (status::LIMIT, why);
        }
        (code, why)
    }

    /// Runs `f` with the runtime, its raw object and the entry module's namespace, under the
    /// lock or, from a raw function of this runtime on this thread, in the runtime that
    /// function runs in (without the namespace); settles a returned promise and turns what
    /// ended the call into a status.
    fn call<R>(
        &self,
        f: impl FnOnce(&mut Runtime, &Value, &mut Option<Value>) -> Completion,
        done: impl FnOnce(&mut Runtime, Value) -> R,
    ) -> Result<R, Fail> {
        let run = |rt: &mut Runtime, raw: &Value, exports: &mut Option<Value>| {
            let r = f(rt, raw, exports).and_then(|v| settle(rt, v));
            match r {
                Ok(v) => Ok(done(rt, v)),
                Err(e) => Err(caught(rt, e, self.sandbox.is_some())),
            }
        };
        let nested = NESTED.get();
        let r = if !nested.is_null() && nested.cast_const() == self.rt {
            // SAFETY: a raw function of this runtime is running on this thread, under the
            // lock; the pointer is its runtime, which it does not use until this returns.
            let rt = unsafe { &mut *nested };
            let raw = rt.held()[0].clone();
            run(rt, &raw, &mut None)
        } else {
            let mut state = self.state.lock().unwrap();
            let State {
                rt,
                realm,
                raw,
                exports,
            } = &mut **state;
            let outer = rt.enter(realm);
            let r = run(rt, raw, exports);
            rt.leave(outer);
            r
        };
        r.map_err(|f| self.limit(f))
    }
}

/// Calls `raw[name](...args)`.
fn entry(rt: &mut Runtime, raw: &Value, name: &str, args: &[Value]) -> Completion {
    let key = rt.name(name).atom();
    let f = rt.get_v(raw, key)?;
    rt.call(&f, raw, args)
}

impl Engine for Luna {
    fn evaluate(&self, entry_name: &str) -> Result<(), Fail> {
        let code = self
            .program
            .code(entry_name)
            .unwrap_or_default()
            .to_string();
        self.call(
            |rt, raw, exports| {
                entry(rt, raw, "begin_eval", &[])?;
                let evaluated = rt.run_module(entry_name, &code).and_then(|p| settle(rt, p));
                entry(rt, raw, "end_eval", &[])?;
                evaluated?;
                *exports = rt.namespace_of(entry_name);
                Ok(Value::UNDEFINED)
            },
            |_, _| (),
        )
    }

    fn load(&self) -> Result<(), Fail> {
        self.call(
            |rt, raw, exports| {
                let ns = exports.clone().expect("the entry module was evaluated");
                entry(rt, raw, "load", &[ns])
            },
            |_, _| (),
        )
    }

    fn unload(&self) -> Result<(), Fail> {
        self.call(
            |rt, raw, exports| match exports.clone() {
                None => Ok(Value::UNDEFINED),
                Some(ns) => entry(rt, raw, "unload", &[ns]),
            },
            |_, _| (),
        )
    }

    fn run_chunks(&self, system: u32, dt: f64, step: f64, feed: &mut Feed) -> Result<(), Fail> {
        let mut state = self.state.lock().unwrap();
        let State { rt, realm, raw, .. } = &mut **state;
        let outer = rt.enter(realm);
        let key = rt.name("run_chunk").atom();
        let r = match rt.get_v(raw, key) {
            Err(e) => Err(caught(rt, e, self.sandbox.is_some())),
            Ok(run) => feed(&mut |c: &ChunkCall| {
                let r = run_chunk(rt, raw, &run, system, c, dt, step);
                r.map(|_| ())
                    .map_err(|e| self.limit(caught(rt, e, self.sandbox.is_some())))
            }),
        };
        rt.leave(outer);
        r
    }

    fn invoke(&self, index: u32, args: &str) -> Result<String, Fail> {
        let text = self.call(
            |rt, raw, _| {
                let args = rt.string(args).into();
                let v = entry(rt, raw, "invoke", &[Value::number(f64::from(index)), args])?;
                // Within the call: `toJSON` and getters run under the module's limits.
                let v = settle(rt, v)?;
                rt.json_stringify(&v)
            },
            |_, v| Some(text(&v)),
        )?;
        Ok(text
            .filter(|t| !t.is_empty())
            .unwrap_or_else(|| "null".into()))
    }

    fn serve(
        &self,
        index: u32,
        entry_index: u32,
        input: &[u8],
        output: &mut [u8],
        exclusive: bool,
    ) -> Result<(), Fail> {
        self.call(
            |rt, raw, _| {
                // SAFETY: the call's buffers outlive it, and are detached before it returns.
                let i = unsafe { external(rt, input.as_ptr(), input.len(), true) };
                let o = unsafe { external(rt, output.as_mut_ptr(), output.len(), false) };
                let args = [
                    Value::number(f64::from(index)),
                    Value::number(f64::from(entry_index)),
                    i.clone(),
                    o.clone(),
                    Value::boolean(exclusive),
                ];
                // A promise settles before the buffers are detached; it writes the output then.
                let r = entry(rt, raw, "serve", &args).and_then(|v| settle(rt, v));
                rt.detach(&i);
                rt.detach(&o);
                r
            },
            |_, _| (),
        )
    }

    fn script_eval(&self, entry_name: &str, test: Option<&str>) -> Result<Option<String>, Fail> {
        let code = self
            .program
            .code(entry_name)
            .unwrap_or_default()
            .to_string();
        self.call(
            |rt, raw, _| {
                let promise = rt.run_module(entry_name, &code)?;
                settle(rt, promise)?;
                let ns = rt.namespace_of(entry_name).expect("a module that ran");
                match test {
                    None => {
                        let f = rt.get_v(&ns, luna_js::atom::Atom::DEFAULT)?;
                        entry(rt, raw, "script_eval", &[f])
                    }
                    Some(name) => {
                        let name = rt.string(name).into();
                        entry(rt, raw, "script_test", &[ns, name])
                    }
                }
            },
            |_, v| luna_js::string::JsString::from_value(&v).map(|s| luna_js::testing::text(&s)),
        )
    }

    fn call_script(&self, function: u32, args: &[u8]) -> Result<Vec<u8>, Fail> {
        self.call(
            |rt, raw, _| {
                let args = rt.new_array_buffer(args.to_vec())?.into();
                entry(
                    rt,
                    raw,
                    "call_script",
                    &[Value::number(f64::from(function)), args],
                )
            },
            |rt, v| {
                // Copied before any more JavaScript runs.
                let bytes = rt.array_buffer_bytes(&v);
                // SAFETY: the buffer's bytes, read before anything changes them.
                bytes.map_or_else(Vec::new, |(at, len)| unsafe {
                    std::slice::from_raw_parts(at, len).to_vec()
                })
            },
        )
    }

    fn refuel(&self) {
        if let (Some(pool), Some(limits)) = (&self.fuel, &self.sandbox) {
            pool.refill(limits.fuel_per_frame);
        }
    }

    fn replica(&self, shared: Arc<Shared>) -> Option<Result<Box<dyn Engine>, String>> {
        let (program, fuel) = (self.program.clone(), self.fuel.clone());
        let r = Luna::with_fuel(program, shared, self.sandbox.clone(), fuel, self.strings);
        Some(r.map(|e| Box::new(e) as Box<dyn Engine>))
    }
}

/// What luna.script's load says when the threads scripts run on may be smaller than the
/// stack `luna-js` needs: `min_stack` is `RUST_MIN_STACK`, the size of the threads Rust and
/// the job pool spawn, when it is set.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn stack_warning(min_stack: Option<&str>) -> Option<String> {
    let size: usize = min_stack?.trim().parse().ok()?;
    let needed = luna_js::limits::NATIVE_STACK;
    (size < needed).then(|| {
        format!(
            "RUST_MIN_STACK is {size} bytes: the threads it makes run luna-js, which needs \
             {needed} bytes of stack, and may overflow"
        )
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_minimum_stack_below_what_luna_js_needs_is_reported() {
        let needed = luna_js::limits::NATIVE_STACK;
        assert_eq!(super::stack_warning(None), None);
        assert_eq!(super::stack_warning(Some(&needed.to_string())), None);
        let small = super::stack_warning(Some("1048576")).unwrap();
        assert!(
            small.contains("1048576") && small.contains(&needed.to_string()),
            "{small}"
        );
    }
}
