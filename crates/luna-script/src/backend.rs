//! The seam between the shared script runtime and a JavaScript engine.
//!
//! Shared by every backend: the `luna` runtime (`runtime/luna.js`), the raw functions it calls
//! (`raw::RAW`, implemented once over the call's `Scope`), the host's checks, scopes, faults and
//! source maps (`host::Host`). An engine ([`Engine`]) owns one context of one script module: it
//! prunes the globals, binds every raw function of `RAW` to the runtime, evaluates the runtime
//! and the module's program, hands columns and buffers to the runtime's entry points and turns
//! exceptions into statuses.

use std::cell::Cell;
use std::sync::Arc;

use luna_abi::status;
use luna_app::{Limits, ModuleError};

use crate::raw::{Fail, Shared};
use crate::source::Program;

/// The `luna` module every script imports.
pub(crate) const RUNTIME: &str = include_str!("runtime/luna.js");

/// Removes what would make a script depend on the clock, randomness or the collector, and
/// what compiles code from strings. Each name throws a `ReferenceError` naming the way to go.
/// `Function` is kept for the runtime, which takes it and removes the global before any
/// script runs.
const PRUNE: &str = r#"(() => {
  Object.defineProperty(globalThis, "__luna_function", { value: Function, configurable: true });
  const gone = (name, use) => ({
    get() { throw new ReferenceError(`${name} is not available in script modules${use ? "; use " + use : ""}`); },
    configurable: false,
  });
  const time = "the luna-ecs::Time or luna-ecs::FixedTime clock (chunk.dt, chunk.step)";
  for (const [name, use] of [
    ["Date", time], ["performance", time], ["setTimeout", "a system"], ["setInterval", "a system"],
    ["WeakRef", "Registry data"], ["FinalizationRegistry", "Registry data"],
    ["SharedArrayBuffer", "ArrayBuffer"], ["Atomics", null], ["eval", null], ["Function", null],
  ]) {
    delete globalThis[name];
    Object.defineProperty(globalThis, name, gone(name, use));
  }
  delete Math.random;
  Object.defineProperty(Math, "random", gone("Math.random", "the luna-logic::Rng generator"));
})();"#;

/// `luna.math` (`runtime/math.js`): the body of a function that returns its functions. The
/// runtime takes it from the raw function `math_source` and compiles it when a script first
/// uses it, or as it starts in a `platform` module, whose `Math` gets it.
pub(crate) const MATH: &str = include_str!("runtime/math.js");

/// The global code every context runs before the runtime: the pruning, and in a module whose
/// manifest says `determinism = "platform"` a global telling the runtime so.
pub(crate) fn prelude(platform: bool) -> String {
    let platform = if platform {
        "Object.defineProperty(globalThis, \"__luna_platform\", { value: true, configurable: true });"
    } else {
        ""
    };
    format!("{PRUNE}\n{platform}")
}

/// The module contract modules import their handle maker from: the runtime's, handed over once
/// through a global it deletes before any script runs.
/// It also hands over the glue the files a module library links import (`luna:contract`).
pub(crate) const CONTRACT: &str = "const handle = globalThis.__luna_handle;
delete globalThis.__luna_handle;
const { compiled, methods, enter, script, enumOf, cx, f64, view, out, outView, cells, returns, rust,
  registered } = handle.glue;
export { handle, compiled, methods, enter, script, enumOf, cx, f64, view, out, outView, cells, returns,
  rust, registered };";

/// A JavaScript engine a script module runs on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Backend {
    /// The `luna-js` interpreter: sandboxed modules and evals in every build, and trusted
    /// modules when selected or when a native build does not include V8.
    Luna,
    /// V8 in native builds with the `v8` feature: trusted modules only.
    V8,
    /// The browser's JS engine, in a script realm of the page: the web build; trusted script
    /// modules only.
    Browser,
}

impl Backend {
    /// Its name in `script.list` and `LUNA_SCRIPT_BACKEND`.
    pub fn name(self) -> &'static str {
        match self {
            Backend::Luna => "luna",
            Backend::V8 => "v8",
            Backend::Browser => "browser",
        }
    }

    /// Whether this build has it.
    pub fn built(self) -> bool {
        self.built_on(cfg!(target_arch = "wasm32"))
    }

    /// Whether the web build has it, when `web`, else a native build.
    pub fn built_on(self, web: bool) -> bool {
        match self {
            Backend::Luna => true,
            Backend::V8 => !web && cfg!(feature = "v8"),
            Backend::Browser => web,
        }
    }
}

thread_local! {
    /// The backend `testing::with_backend` asks for on this thread.
    pub(crate) static CHOSEN: Cell<Option<Backend>> = const { Cell::new(None) };
}

/// The backend a script module added now runs on, and `script.eval` with `sandboxed`: the
/// backend `testing::with_backend` chose on this thread, else `LUNA_SCRIPT_BACKEND`
/// (`luna`, `v8` or `browser`), as [`pick`] takes it.
pub(crate) fn choose(sandboxed: bool) -> Result<Backend, ModuleError> {
    let chosen = match CHOSEN.get() {
        Some(b) => Some(b),
        None => match std::env::var("LUNA_SCRIPT_BACKEND").ok().as_deref() {
            None | Some("") => None,
            Some("luna") => Some(Backend::Luna),
            Some("v8") => Some(Backend::V8),
            Some("browser") => Some(Backend::Browser),
            Some(other) => {
                return Err(ModuleError::Failed(format!(
                    "LUNA_SCRIPT_BACKEND is `{other}`; it is `luna`, `v8` or `browser`"
                )));
            }
        },
    };
    pick(cfg!(target_arch = "wasm32"), chosen, sandboxed).map_err(ModuleError::Failed)
}

/// The backend a script module runs on in the web build when `web`, else natively, with
/// `chosen` asked for. Sandboxed modules and evals use `luna-js`. A trusted module
/// defaults to the browser's engine on the web, V8 where present, and `luna-js` otherwise.
pub(crate) fn pick(web: bool, chosen: Option<Backend>, sandboxed: bool) -> Result<Backend, String> {
    if sandboxed {
        return Ok(Backend::Luna);
    }
    let backend = chosen.unwrap_or(if web {
        Backend::Browser
    } else if Backend::V8.built_on(false) {
        Backend::V8
    } else {
        Backend::Luna
    });
    if !backend.built_on(web) {
        let why = match backend {
            Backend::Browser => "it runs only in the web build (wasm32 in a browser)",
            Backend::V8 if web => "it runs only in native builds",
            Backend::V8 => "build luna-script with the `v8` feature",
            Backend::Luna => unreachable!("luna-js is always built"),
        };
        return Err(format!(
            "the script backend `{}` is not built: {why}",
            backend.name()
        ));
    }
    Ok(backend)
}

/// A query term's rows in a chunk call: where they start, their size in bytes, and whether the
/// call only reads them.
pub(crate) type Column = (*mut u8, usize, bool);

/// One call of a system's `run` over rows of a chunk: pointers into the chunk's columns, valid
/// until the call returns.
pub(crate) struct ChunkCall<'a> {
    pub(crate) rows: usize,
    /// `rows` entities, 8 bytes each.
    pub(crate) entities: *const u8,
    /// Per query term.
    pub(crate) columns: &'a [Column],
    /// One byte per row for `writeMarked` terms.
    pub(crate) marks: Option<*mut u8>,
    /// The script stores a NaN in a column as the NaN literal itself: a column the call writes
    /// holds another NaN before it.
    pub(crate) nans: bool,
}

impl ChunkCall<'_> {
    /// Runs `f` over the call as a chunk of its own rows, as compiled code takes one.
    pub(crate) fn as_raw<R>(&self, f: impl FnOnce(&luna_ecs::RawChunk) -> R) -> R {
        let columns: Vec<*mut u8> = self.columns.iter().map(|c| c.0).collect();
        // SAFETY: `entities` holds `rows` entities, 8-aligned: a chunk's, or a batch's `u64`s.
        let entities = unsafe { std::slice::from_raw_parts(self.entities.cast(), self.rows) };
        f(&luna_ecs::RawChunk {
            entities,
            columns: &columns,
            len: self.rows,
            marks: self.marks.unwrap_or(std::ptr::null_mut()),
        })
    }
}

/// Runs the chunk calls of one system run: the engine hands the host a function that runs one
/// chunk call, and the host feeds it the query's chunks.
pub(crate) type Feed<'f> =
    dyn FnMut(&mut dyn FnMut(&ChunkCall) -> Result<(), Fail>) -> Result<(), Fail> + 'f;

/// One script module's context on a JavaScript engine. The host serialises calls (one at a time
/// per module, with the call's scope set on the module's [`Shared`]); every method runs one call
/// of the runtime's entry points and turns an exception into a [`Fail`].
pub(crate) trait Engine: Send + Sync {
    /// Evaluates the entry module (registration allowed) and keeps its namespace.
    fn evaluate(&self, entry: &str) -> Result<(), Fail>;
    /// Calls the entry module's `load()`.
    fn load(&self) -> Result<(), Fail>;
    /// Calls the entry module's `unload()`, if it has one.
    fn unload(&self) -> Result<(), Fail>;
    /// Runs system `system`'s `run` over the chunk calls `feed` makes, with the clock `dt`,
    /// `step`.
    fn run_chunks(&self, system: u32, dt: f64, step: f64, feed: &mut Feed) -> Result<(), Fail>;
    /// Runs capability `index` with `args` (JSON); returns its result as JSON.
    fn invoke(&self, index: u32, args: &str) -> Result<String, Fail>;
    /// Runs entry `entry` of provided table `index` over the call's buffers.
    fn serve(
        &self,
        index: u32,
        entry: u32,
        input: &[u8],
        output: &mut [u8],
        exclusive: bool,
    ) -> Result<(), Fail>;
    /// Runs `script.eval`'s code: evaluates module `entry` and hands its default export to the
    /// runtime's `script_eval`; returns the JSON of `{ value, logs }`. With `test`, `entry` is a
    /// script module's test file and the runtime's `script_test` runs its export `test` (or,
    /// for "", lists its tests). Only `luna-js` runs them.
    fn script_eval(&self, entry: &str, test: Option<&str>) -> Result<Option<String>, Fail> {
        let _ = (entry, test);
        Err((status::PANIC, "script.eval runs on luna-js only".into()))
    }
    /// Calls interpreted function `function`, which the module's library calls by id, with
    /// `args` encoded by its parameters, nested in the call in progress; returns its encoded
    /// result.
    fn call_script(&self, function: u32, args: &[u8]) -> Result<Vec<u8>, Fail> {
        let _ = (function, args);
        let why = "this script backend does not call interpreted functions from a module library";
        Err((status::WRONG_PHASE, why.into()))
    }
    /// Refills a sandboxed module's fuel; engines without fuel ignore it.
    fn refuel(&self) {}
    /// A fresh context of the same module on the same engine, with the same limits and the
    /// same fuel, for a replica whose raw functions act on `shared`; `None` for an engine that
    /// runs parallel systems serially.
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    fn replica(&self, shared: Arc<Shared>) -> Option<Result<Box<dyn Engine>, String>> {
        let _ = shared;
        None
    }
}

/// Makes the engine `backend` for a script module; `strings` says whether its realm compiles
/// code from strings, on an engine that can refuse it (`luna-js`).
pub(crate) fn engine(
    backend: Backend,
    program: Arc<Program>,
    shared: Arc<Shared>,
    sandbox: Option<&Limits>,
    strings: bool,
) -> Result<Box<dyn Engine>, String> {
    match backend {
        Backend::Luna => Ok(Box::new(crate::luna::Luna::new(
            program, shared, sandbox, strings,
        )?)),
        #[cfg(all(feature = "v8", not(target_arch = "wasm32")))]
        Backend::V8 => Ok(Box::new(crate::v8::V8::new(program, shared)?)),
        #[cfg(not(all(feature = "v8", not(target_arch = "wasm32"))))]
        Backend::V8 => Err("V8 is not built".into()),
        #[cfg(target_arch = "wasm32")]
        Backend::Browser => Ok(Box::new(crate::web::Browser::new(program, shared)?)),
        #[cfg(not(target_arch = "wasm32"))]
        Backend::Browser => Err("the browser backend runs only in the web build".into()),
    }
}

/// The text and status of an exception from its `name`, `message`, `stack` and `status`
/// properties: a thrown `luna.Status` is its status with its message (a call's error); anything
/// else is `PANIC` with the name, message and stack.
pub(crate) fn thrown(name: &str, message: &str, stack: &str, code: Option<i32>) -> Fail {
    if let Some(s) = code
        && name == "Status"
        && s < 0
    {
        return (s, message.to_string());
    }
    let mut why = format!("{name}: {message}");
    // A browser's stack repeats the name and message on its first line.
    let stack = stack.strip_prefix(why.as_str()).unwrap_or(stack);
    let stack = stack.trim_start_matches('\n').trim_end();
    if !stack.is_empty() {
        why = format!("{why}\n{stack}");
    }
    (status::PANIC, why)
}
