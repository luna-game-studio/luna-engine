//! A loaded script module as the host sees it, whatever engine runs it: the call's scope,
//! re-entry, faults, source positions, and the systems, capabilities and API entries that call
//! into it.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::ThreadId;

use luna_abi::status;
use luna_app::{Api, ApiCall, ApiRegistry, App, Boundary, CapError, Limits, SystemAccess};
use luna_ecs::{
    Access, CORE, ComponentId, Entity, FixedTime, QueryState, RawChunk, Registry, ScalarKind,
    Stage, SystemDesc, Time,
};
use serde_json::Value as Json;

use crate::backend::{Backend, ChunkCall, Column, Engine, Feed};
use crate::library::Linked;
use crate::raw::{Fail, Scope, Shared};
use crate::replica::Live;
use crate::source::Program;

/// A loaded script module: its engine and what its systems and capabilities share.
pub(crate) struct Host {
    pub(crate) name: String,
    pub(crate) engine: Box<dyn Engine>,
    program: Arc<Program>,
    pub(crate) shared: Arc<Shared>,
    /// The module's library, when one linked.
    pub(crate) library: OnceLock<Arc<Linked>>,
    faulted: AtomicBool,
    /// Why it faulted.
    pub(crate) fault: Mutex<Option<String>>,
    /// Set when its load succeeded.
    pub(crate) boundary: OnceLock<Boundary>,
    /// Held for each call into the module: calls from other threads wait their turn.
    call: Mutex<()>,
    /// The thread inside a call into the module, if any. A call back into the module from that
    /// thread (a capability it invokes that calls it again) would wait on itself, so it is
    /// refused.
    running: Mutex<Option<ThreadId>>,
    /// The entry file, once loaded; replicas evaluate it.
    entry: OnceLock<String>,
    /// Its replicas, by pool thread index: made when a parallel system first runs on the pool,
    /// dropped when the module unloads.
    replicas: Mutex<Vec<Arc<Host>>>,
    /// Set on a replica: counts it while it lives.
    _live: Option<Live>,
    /// The interpreted time of the calls into the module and its replicas.
    pub(crate) timing: Arc<crate::timing::Timing>,
}

impl Host {
    /// A fresh context on `backend` with the globals pruned and the `luna` runtime evaluated;
    /// limited when `sandbox` is given.
    pub(crate) fn new(
        name: &str,
        program: Arc<Program>,
        backend: Backend,
        sandbox: Option<&Limits>,
        invoke: Option<Vec<String>>,
        strings: bool,
    ) -> Result<Host, String> {
        let shared = Arc::new(Shared::new(name, invoke, sandbox.is_some(), strings));
        let engine = crate::backend::engine(backend, program.clone(), shared.clone(), sandbox)?;
        let timing = Arc::default();
        Ok(Host::with(name, engine, program, shared, None, timing))
    }

    fn with(
        name: &str,
        engine: Box<dyn Engine>,
        program: Arc<Program>,
        shared: Arc<Shared>,
        live: Option<Live>,
        timing: Arc<crate::timing::Timing>,
    ) -> Host {
        Host {
            name: name.to_string(),
            engine,
            program,
            shared,
            library: OnceLock::new(),
            faulted: AtomicBool::new(false),
            fault: Mutex::new(None),
            boundary: OnceLock::new(),
            call: Mutex::new(()),
            running: Mutex::new(None),
            entry: OnceLock::new(),
            replicas: Mutex::new(Vec::new()),
            _live: live,
            timing,
        }
    }

    /// The module's first `n` replicas, made now if missing: each a fresh context on the
    /// module's engine that evaluates its entry and runs its `load` in replay, reading `registry`.
    /// Empty when the engine makes none. A replica whose registrations differ from the
    /// module's is an error.
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    fn replicas(&self, registry: &Registry, n: usize) -> Result<Vec<Arc<Host>>, Fail> {
        let mut replicas = self.replicas.lock().unwrap();
        let entry = self.entry.get().expect("systems run after load");
        let log = self.shared.log.lock().unwrap();
        while replicas.len() < n {
            let shared = Arc::new(self.shared.sibling());
            let Some(engine) = self.engine.replica(shared.clone()) else {
                return Ok(Vec::new());
            };
            let engine = engine.map_err(|why| (status::FAILED, why))?;
            let live = Some(Live::new(&self.name));
            let (program, timing) = (self.program.clone(), self.timing.clone());
            let replica = Host::with(&self.name, engine, program, shared, live, timing);
            let replica = Arc::new(replica);
            Host::adopt(&replica, self.library.get().cloned());
            let mut scope = Scope::Replay {
                registry,
                log: &log,
                at: 0,
                differs: None,
            };
            let r = replica.enter(Some(&mut scope), |e| e.evaluate(entry));
            let r = r.and_then(|()| replica.enter(Some(&mut scope), |e| e.load()));
            let Scope::Replay { at, differs, .. } = scope else {
                unreachable!()
            };
            let fewer = (r.is_ok() && at < log.len())
                .then(|| format!("its load ended before making {}", log[at]));
            if let Some(why) = differs.or(fewer) {
                let why = format!(
                    "a replica of script module `{}` registered differently from the module's \
                     load: {why}; a load registers the same things whenever it runs",
                    self.name
                );
                return Err((status::INVALID, why));
            }
            r?;
            replicas.push(replica);
        }
        Ok(replicas[..n].to_vec())
    }

    /// Makes `host` its library's and its raw functions' host, with `library` when one linked.
    pub(crate) fn adopt(host: &Arc<Host>, library: Option<Arc<Linked>>) {
        let _ = host.shared.host.set(Arc::downgrade(host));
        if let Some(l) = library {
            let _ = host.library.set(l);
        }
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

    /// Runs `f` on the engine with `scope` as the call's scope, one call at a time; positions
    /// in the failure's text are mapped back to the TypeScript.
    pub(crate) fn enter<R>(
        &self,
        scope: Option<&mut Scope>,
        f: impl FnOnce(&dyn Engine) -> Result<R, Fail>,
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
        let _call = self.call.lock().unwrap_or_else(|e| e.into_inner());
        *self.running.lock().unwrap() = Some(me);
        let engine = &*self.engine;
        let r = self.timing.call(|| match scope {
            Some(scope) => self.shared.enter(scope, || f(engine)),
            None => f(engine),
        });
        *self.running.lock().unwrap() = None;
        r.map_err(|(code, why)| (code, self.program.remap(why)))
    }

    /// Runs `script.eval`'s code, module `entry`, with `scope`; returns the JSON of
    /// `{ value, logs }`. With `test`, runs that test of the test file `entry` instead.
    pub(crate) fn eval(
        &self,
        scope: &mut Scope,
        entry: &str,
        test: Option<&str>,
        args: &str,
    ) -> Result<Option<String>, Fail> {
        self.enter(Some(scope), |e| e.script_eval(entry, test, args))
    }

    /// Evaluates the entry module and calls its `load()`.
    pub(crate) fn load(&self, scope: &mut Scope, entry: &str) -> Result<(), Fail> {
        let _ = self.entry.set(entry.to_string());
        self.enter(Some(scope), |e| e.evaluate(entry))?;
        scope.migrate_declared()?;
        self.enter(Some(scope), |e| e.load())
    }

    /// Collects the module's cleanup invocations before dropping its isolate.
    pub(crate) fn unload(&self, registry: &Registry) -> Vec<(String, Json)> {
        self.replicas.lock().unwrap().clear();
        if self.faulted() {
            return Vec::new();
        }
        let mut requests = Vec::new();
        let mut scope = Scope::Unload {
            registry,
            requests: &mut requests,
        };
        if let Err((_, why)) = self.enter(Some(&mut scope), |e| e.unload()) {
            eprintln!("script module `{}`: unload failed: {why}", self.name);
        }
        requests
    }

    /// Runs capability `index` with `args` on `app`'s Registry, from the library when it
    /// registered `compiled` (its id and capture record) and the arguments are of its types;
    /// its commands apply when it succeeds. A thrown `luna.Status` is the capability's error;
    /// anything else faults.
    pub(crate) fn invoke(
        &self,
        index: u32,
        compiled: Option<&(u32, Vec<u8>)>,
        app: &mut App,
        args: Json,
    ) -> Result<Json, CapError> {
        if self.faulted() {
            return Err(CapError::Failed(format!(
                "script module `{}` faulted and is being unloaded",
                self.name
            )));
        }
        let boundary = self.boundary.get().expect("capabilities run after load");
        let mut cmds = app.registry.commands();
        let app: *mut App = app;
        let mut scope = Scope::Invoke {
            // SAFETY: `app` is the handler's exclusive App; the scope's pointers are its only
            // users until the call returns.
            registry: unsafe { &mut (*app).registry },
            app,
            boundary: Some(boundary),
            cmds: &mut cmds,
            eval: None,
        };
        // SAFETY: as above; the scope is done with the App once the call returned.
        let app = unsafe { &mut *app };
        let mut entered = false;
        let r = self.enter(Some(&mut scope), |e| {
            entered = true;
            let library = self.library.get().zip(compiled);
            let p = self.shared.current();
            // SAFETY: the scope set for this call, which waits for the library.
            let registry = unsafe { (*p).reader() };
            let linked = library.and_then(|(l, (id, c))| Some((l, l.function(*id, registry)?, c)));
            if let Some((l, f, captures)) = linked
                && let Some(r) = l.handle(self, p, f, captures, &args)
            {
                return r;
            }
            e.invoke(index, &args.to_string())
        });
        self.answer(r, cmds, app, entered)
    }

    /// Runs capability `capability` of the module's Rust part with `args` on `app`'s Registry,
    /// as [`Host::invoke`] runs one of the script's.
    pub(crate) fn invoke_rust(
        &self,
        capability: u32,
        app: &mut App,
        args: Json,
    ) -> Result<Json, CapError> {
        if self.faulted() {
            return Err(CapError::Failed(format!(
                "script module `{}` faulted and is being unloaded",
                self.name
            )));
        }
        let boundary = self.boundary.get().expect("capabilities run after load");
        let mut cmds = app.registry.commands();
        let app: *mut App = app;
        let mut scope = Scope::Invoke {
            // SAFETY: as in `invoke`.
            registry: unsafe { &mut (*app).registry },
            app,
            boundary: Some(boundary),
            cmds: &mut cmds,
            eval: None,
        };
        // SAFETY: as in `invoke`.
        let app = unsafe { &mut *app };
        let mut entered = false;
        let r = self.enter(Some(&mut scope), |_| {
            entered = true;
            let library = self
                .library
                .get()
                .expect("a module with a Rust part has its library");
            library.invoke(self, self.shared.current(), capability, &args.to_string())
        });
        self.answer(r, cmds, app, entered)
    }

    /// What an invoke's result `r` answers: its JSON, with its commands applied, or its error,
    /// which faults the module for `PANIC` and `LIMIT`.
    fn answer(
        &self,
        r: Result<String, Fail>,
        cmds: luna_ecs::Commands,
        app: &mut App,
        entered: bool,
    ) -> Result<Json, CapError> {
        match r {
            Ok(text) => {
                cmds.apply(&mut app.registry);
                serde_json::from_str(&text).map_err(|e| {
                    CapError::Failed(format!("the capability returned invalid JSON: {e}"))
                })
            }
            Err((code, why)) if !entered => Err(CapError::InvocationRefused(Box::new(
                CapError::from_status(code, why),
            ))),
            Err((code, why)) if code != status::PANIC && code != status::LIMIT => {
                Err(CapError::from_status(code, why))
            }
            Err((code, why)) => {
                self.fault((code, why.clone()));
                Err(CapError::from_status(code, why))
            }
        }
    }

    /// Serves a call of entry of table `api` the module's Rust part provided, as
    /// [`Host::serve`] serves one of the script's.
    pub(crate) fn serve_rust(&self, api: u32, call: &mut ApiCall) -> i32 {
        let Some(boundary) = self.boundary.get().filter(|_| !self.faulted()) else {
            return status::FAILED;
        };
        let Some(library) = self.library.get() else {
            return status::FAILED;
        };
        let mut cmds = call.registry.read().commands();
        let mut scope = match &mut call.registry {
            ApiRegistry::Chunk(w) => Scope::Read {
                registry: *w,
                owned: boundary.owned(),
            },
            ApiRegistry::Exclusive(w) => Scope::Invoke {
                registry: &mut **w,
                app: std::ptr::null_mut(),
                boundary: Some(boundary),
                cmds: &mut cmds,
                eval: None,
            },
        };
        let (entry, input, output) = (call.entry, call.input, &mut *call.output);
        // A call back into the module from one of its own calls is refused before the Rust
        // part runs, as one into its TypeScript is.
        let r = self.enter(Some(&mut scope), |_| {
            library.serve(self, self.shared.current(), api, entry, input, output)
        });
        drop(scope);
        self.served(r, cmds, call)
    }

    /// What a served call's result `r` returns: `OK` with an exclusive call's commands
    /// applied, or its status, which faults the module for `PANIC` and `LIMIT`.
    fn served(&self, r: Result<(), Fail>, cmds: luna_ecs::Commands, call: &mut ApiCall) -> i32 {
        match r {
            Ok(()) => {
                if let ApiRegistry::Exclusive(w) = &mut call.registry {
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

    /// Serves a call of an entry of the table the module provided as the runtime's table
    /// `index`. A `chunk` call reads the shared Registry, only components the module created; an
    /// exclusive call's commands apply when the entry returns. A thrown `luna.Status` is the
    /// call's status; any other exception faults the module, and its entries then return
    /// `FAILED` until the App unloads it. An entry `linked` names (its id and capture record)
    /// runs from the module's library.
    pub(crate) fn serve(
        &self,
        index: u32,
        linked: &[Option<(u32, Vec<u8>)>],
        call: &mut ApiCall,
    ) -> i32 {
        let Some(boundary) = self.boundary.get().filter(|_| !self.faulted()) else {
            return status::FAILED;
        };
        let exclusive = matches!(call.registry, ApiRegistry::Exclusive(_));
        let mut cmds = call.registry.read().commands();
        let mut scope = match &mut call.registry {
            ApiRegistry::Chunk(w) => Scope::Read {
                registry: *w,
                owned: boundary.owned(),
            },
            ApiRegistry::Exclusive(w) => Scope::Invoke {
                registry: &mut **w,
                app: std::ptr::null_mut(),
                boundary: Some(boundary),
                cmds: &mut cmds,
                eval: None,
            },
        };
        let (entry, input, output) = (call.entry, call.input, &mut *call.output);
        let compiled = linked.get(entry as usize).and_then(Option::as_ref);
        // Either form enters the module, so a call back into it from one of its own calls is
        // refused before the entry runs.
        let r = self.enter(Some(&mut scope), |e| match (compiled, self.library.get()) {
            (Some((id, captures)), Some(library)) => {
                // The context's slot, then the input record.
                let args = [&0u32.to_le_bytes()[..], input].concat();
                let scope = self.shared.current();
                library
                    .call(self, scope, *id, captures, &args, output)
                    .map(drop)
            }
            _ => e.serve(index, entry, input, output, exclusive),
        });
        drop(scope);
        self.served(r, cmds, call)
    }
}

/// A system a script module registered: its query's chunks go to the script's `run`.
pub(crate) struct ScriptSystem {
    host: Arc<Host>,
    index: u32,
    /// Per query term: bytes per row, and whether the chunk only reads it.
    terms: Vec<(usize, bool)>,
    /// Per query term the script writes: where in a row its `f32`s are, and its `f64`s. None in
    /// a module that is neither `platform` nor shipped compiled, whose NaNs stay as stored.
    floats: Vec<[Vec<usize>; 2]>,
    access: SystemAccess,
    fixed: bool,
    /// The rows of small chunk calls batched together: entities, then each term's, aligned
    /// for compiled code's columns.
    batched: Vec<Vec<u64>>,
    /// Run from the module's library: the compiled system's id and its capture record.
    pub(crate) compiled: Option<(u32, Vec<u8>)>,
}

/// Rows per call into the script, as the parallel host cuts chunks.
const ROWS: usize = 4096;
/// Chunk calls of at most this many rows (without marks) are copied together into calls of
/// at most [`ROWS`] rows, so a Registry of many small archetypes costs one call into the script
/// per [`ROWS`] rows. The host batches, so every backend sees the same calls of `run`.
const SMALL: usize = 256;
/// Ends a system run at the chunk call that made an undeclared access.
const STOPPED: &str = "stopped at an undeclared access";

/// Hands `chunk`'s rows to `each` in calls of at most [`ROWS`] rows; stops at the first failure.
fn cut(
    chunk: &RawChunk,
    terms: &[(usize, bool)],
    columns: &mut Vec<Column>,
    mut each: impl FnMut(&ChunkCall) -> Result<(), Fail>,
) -> Result<(), Fail> {
    let mut start = 0;
    while start < chunk.len {
        let end = (start + ROWS).min(chunk.len);
        columns.clear();
        for (k, &(size, read_only)) in terms.iter().enumerate() {
            let p = chunk.columns[k].wrapping_add(start * size);
            columns.push((p, (end - start) * size, read_only));
        }
        each(&ChunkCall {
            rows: end - start,
            entities: chunk.entities[start..end].as_ptr() as *const u8,
            columns,
            marks: (!chunk.marks.is_null()).then(|| chunk.marks.wrapping_add(start)),
            nans: false,
        })?;
        start = end;
    }
    Ok(())
}

/// What faults the module after a run: its failure, or an undeclared access even if the
/// script caught its status.
fn failed(r: Result<(), Fail>, violation: Option<String>) -> Option<Fail> {
    let r = r.err().filter(|(_, why)| why != STOPPED);
    r.or(violation.map(|v| (status::DENIED, v)))
}

/// Ends a run at the chunk call that made an undeclared access.
fn checked(shared: &Shared, r: Result<(), Fail>) -> Result<(), Fail> {
    match r {
        Ok(()) if shared.violated() => Err((status::DENIED, STOPPED.into())),
        r => r,
    }
}

/// Whether an `N`-byte float at `offsets` of a `size`-byte row of `column` has every exponent
/// bit set, as a NaN and an infinity have; `run`: the rows are nothing but these floats.
fn exponents_set<const N: usize>(column: &[u8], size: usize, offsets: &[usize], run: bool) -> bool {
    // A word holds one f64 or two f32s. Adding the exponent's lowest bit to an exponent of all
    // ones carries into the sign's place: three operations per word, and no compare.
    let both = |half: u64| {
        if N == 4 {
            half << 32 | half
        } else {
            half << 32
        }
    };
    let exponent = both(if N == 4 { 0x7f80_0000 } else { 0x7ff0_0000 });
    let lowest = both(if N == 4 { 0x0080_0000 } else { 0x0010_0000 });
    let carry = |word: u64| (word & exponent).wrapping_add(lowest);
    let word = |float: &[u8]| {
        let mut word = [0; 8];
        word[..N].copy_from_slice(float);
        u64::from_ne_bytes(word)
    };
    let mut seen = 0;
    if run {
        let (words, last) = column.as_chunks::<8>();
        words
            .iter()
            .for_each(|w| seen |= carry(u64::from_ne_bytes(*w)));
        let last = last.as_chunks::<N>().0.iter();
        last.for_each(|f| seen |= carry(word(f)));
    } else {
        for &at in offsets {
            for float in (at..column.len()).step_by(size) {
                seen |= carry(word(&column[float..float + N]));
            }
        }
    }
    seen & both(0x8000_0000) != 0
}

/// Whether the `N`-byte floats at `offsets` of each `size`-byte row of `column` hold a NaN other
/// than `nan`, the literal; with `FIX`, each becomes the literal.
fn other_nans<const N: usize, const FIX: bool>(
    column: &mut [u8],
    size: usize,
    offsets: &[usize],
    nan: [u8; N],
    is_nan: impl Fn([u8; N]) -> bool,
) -> bool {
    let run = offsets.len() * N == size && offsets.iter().enumerate().all(|(k, &at)| at == k * N);
    // Most columns hold no NaN and no infinity, which takes less to see than a compare of each
    // float: a fifth of the time in a browser's WebAssembly, where nothing checks several at once.
    if !exponents_set::<N>(column, size, offsets, run) {
        return false;
    }
    let mut found = false;
    let mut check = |float: &mut [u8; N]| {
        let other = is_nan(*float) & (*float != nan);
        found |= other;
        if FIX && other {
            *float = nan;
        }
    };
    if run {
        column.as_chunks_mut().0.iter_mut().for_each(check);
    } else {
        for row in column.chunks_exact_mut(size) {
            for &at in offsets {
                check((&mut row[at..at + N]).try_into().expect("a float's bytes"));
            }
        }
    }
    found
}

/// Whether a column `call` writes holds a NaN other than the literal; with `FIX`, each becomes
/// the literal.
fn holds_other_nans<const FIX: bool>(
    floats: &[[Vec<usize>; 2]],
    terms: &[(usize, bool)],
    call: &ChunkCall,
) -> bool {
    let mut found = false;
    for (([f32s, f64s], &(size, _)), &(p, len, _)) in floats.iter().zip(terms).zip(call.columns) {
        if f32s.is_empty() && f64s.is_empty() {
            continue;
        }
        // SAFETY: the call's rows of a term it writes, `len` bytes that nothing else reads or
        // writes while no script runs.
        let column = unsafe { std::slice::from_raw_parts_mut(p, len) };
        let is_f32 = |b| f32::from_ne_bytes(b).is_nan();
        let is_f64 = |b| f64::from_ne_bytes(b).is_nan();
        found |= other_nans::<4, FIX>(column, size, f32s, f32::NAN.to_ne_bytes(), is_f32);
        found |= other_nans::<8, FIX>(column, size, f64s, f64::NAN.to_ne_bytes(), is_f64);
    }
    found
}

/// Runs the interpreted `run` over `call` and leaves every NaN it stored in a column of
/// `floats` as the NaN literal, which is what compiled code stores: a NaN's sign and payload
/// are whatever the last operation left, and differ between engines and compilers. Nothing
/// reads the columns before the call returns, so the script stores floats as they are and the
/// host makes the NaNs the literal after; when a column holds another NaN before the call, the
/// script stores the literal itself (`nans`), so that a NaN it does not store keeps its bits.
fn storing_nan_literals(
    floats: &[[Vec<usize>; 2]],
    terms: &[(usize, bool)],
    call: &ChunkCall,
    run: &mut dyn FnMut(&ChunkCall) -> Result<(), Fail>,
) -> Result<(), Fail> {
    let nans = holds_other_nans::<false>(floats, terms, call);
    let r = run(&ChunkCall { nans, ..*call });
    // Most calls store no such NaN: looking for one costs less than writing every float back.
    if !nans && holds_other_nans::<false>(floats, terms, call) {
        holds_other_nans::<true>(floats, terms, call);
    }
    r
}

/// Hands the query's chunks to `run` in calls of at most [`ROWS`] rows, small chunk calls
/// copied together into `batched` (see [`SMALL`]): the calls of `run` a system gets, in both
/// forms. Stops at the first failure or undeclared access.
fn calls(
    batched: &mut [Vec<u64>],
    terms: &[(usize, bool)],
    shared: &Shared,
    registry: &mut Registry,
    query: &mut QueryState,
    run: &mut dyn FnMut(&ChunkCall) -> Result<(), Fail>,
) -> Result<(), Fail> {
    let mut columns = Vec::with_capacity(terms.len());
    let mut batch = Batch {
        data: batched,
        rows: 0,
        spans: Vec::new(),
        columns: Vec::new(),
    };
    let mut failure = Ok(());
    query.for_each_chunk_raw(registry, |chunk| {
        if failure.is_err() {
            return;
        }
        failure = cut(&chunk, terms, &mut columns, |call| {
            if call.rows <= SMALL && call.marks.is_none() {
                if batch.rows + call.rows > ROWS {
                    checked(shared, batch.flush(terms, run))?;
                }
                batch.push(terms, call);
                Ok(())
            } else {
                // The marks are read as soon as the chunk's callback returns.
                checked(shared, batch.flush(terms, run))?;
                checked(shared, run(call))
            }
        });
    });
    failure.and_then(|()| checked(shared, batch.flush(terms, run)))
}

impl ScriptSystem {
    pub(crate) fn new(
        host: Arc<Host>,
        index: u32,
        registry: &Registry,
        desc: &SystemDesc,
        access: SystemAccess,
    ) -> Self {
        let size = |id: ComponentId| registry.component_desc(id).map_or(0, |d| d.size as usize);
        let terms = desc.query.terms.iter().map(|t| match *t {
            Access::Entity => (size_of::<Entity>(), true),
            Access::Read(id) => (size(id), true),
            Access::Write(id) | Access::WriteMarked(id) => (size(id), false),
        });
        let terms: Vec<_> = terms.collect();
        // Only a module whose bits are the same on every engine and in both forms stores the
        // NaN literal; any other's NaNs have its engine's bits, as its `Math.sin` has.
        let literal = host.program.platform;
        let floats = desc.query.terms.iter().map(|t| {
            let mut at = [Vec::new(), Vec::new()];
            let (true, Access::Write(id) | Access::WriteMarked(id)) = (literal, *t) else {
                return at;
            };
            for f in registry.component_desc(id).map_or(&[][..], |d| &d.fields) {
                let (k, size) = match f.kind {
                    ScalarKind::F32 => (0, 4),
                    ScalarKind::F64 => (1, 8),
                    _ => continue,
                };
                at[k].extend((0..f.count as usize).map(|j| f.offset as usize + j * size));
            }
            at
        });
        let floats = floats.collect();
        let sizes = std::iter::once(size_of::<Entity>()).chain(terms.iter().map(|t| t.0));
        ScriptSystem {
            host,
            index,
            batched: sizes.map(|size| vec![0; ROWS * size / 8]).collect(),
            terms,
            floats,
            access,
            fixed: desc.stage == Stage::Fixed,
            compiled: None,
        }
    }

    /// `(dt, step)`: the fixed clock in the `fixed` stage, else the frame clock.
    fn clock(&self, registry: &Registry) -> (f64, f64) {
        let Some(core) = registry.find_singleton(CORE) else {
            return (0.0, 0.0);
        };
        if self.fixed {
            let ft = registry.get::<FixedTime>(core);
            ft.map_or((0.0, 0.0), |t| (t.dt, t.step as f64))
        } else {
            let t = registry.get::<Time>(core);
            t.map_or((0.0, 0.0), |t| (t.delta, t.frame as f64))
        }
    }

    /// Hands the query's chunks to the script in calls of at most [`ROWS`] rows (small chunk
    /// calls batched), all within one call into the module; stops at the first failure or
    /// undeclared access. A parallel system with enough rows runs on the pool instead.
    pub(crate) fn run(&mut self, registry: &mut Registry, query: &mut QueryState) {
        let host = Arc::clone(&self.host);
        if host.faulted() {
            return;
        }
        if self.access.reads_all() {
            let (dt, step) = self.clock(registry);
            let mut cmds = registry.commands();
            let mut scope = Scope::Chunk {
                access: &self.access,
                registry,
                cmds: &mut cmds,
                violation: None,
            };
            let r = host.enter(Some(&mut scope), |e| e.run_reader(self.index, dt, step));
            let Scope::Chunk { violation, .. } = scope else {
                unreachable!();
            };
            match failed(r, violation) {
                Some(f) => host.fault(f),
                None => cmds.apply(registry),
            }
            return;
        }
        if let Some(library) = host.library.get()
            && let Some((id, captures)) = self.compiled.take()
        {
            self.run_compiled(library, id, &captures, registry, query);
            self.compiled = Some((id, captures));
            return;
        }
        #[cfg(not(target_arch = "wasm32"))]
        if self.access.parallel()
            && query.wants_threads(registry)
            && self.run_parallel(registry, query)
        {
            return;
        }
        let (dt, step) = self.clock(registry);
        let reader: *const Registry = registry;
        let mut cmds = registry.commands();
        let mut scope = Scope::Chunk {
            access: &self.access,
            registry: reader,
            cmds: &mut cmds,
            violation: None,
        };
        let (index, terms, shared) = (self.index, &self.terms, &*host.shared);
        let (batched, floats) = (&mut self.batched, &self.floats);
        let feed: &mut Feed = &mut |run: &mut dyn FnMut(&ChunkCall) -> Result<(), Fail>| {
            calls(batched, terms, shared, registry, query, &mut |call| {
                storing_nan_literals(floats, terms, call, run)
            })
        };
        let r = host.enter(Some(&mut scope), |e| e.run_chunks(index, dt, step, feed));
        let Scope::Chunk { violation, .. } = scope else {
            unreachable!()
        };
        match failed(r, violation) {
            Some(f) => host.fault(f),
            None => cmds.apply(registry),
        }
    }

    /// Runs compiled system `id` over the calls of `run` the script gets (see [`calls`]) within
    /// one call into the module; a parallel system with enough rows runs its parts on the
    /// pool, each in a scope and command buffer of its own, without replicas. Stops at the
    /// first failure.
    fn run_compiled(
        &mut self,
        library: &Linked,
        id: u32,
        captures: &[u8],
        registry: &mut Registry,
        query: &mut QueryState,
    ) {
        let host = &*self.host;
        let (dt, step) = self.clock(registry);
        let clock = (dt, step as u64);
        let reader: *const Registry = registry;
        let terms = &self.terms[..];
        #[cfg(not(target_arch = "wasm32"))]
        if self.access.parallel() && query.wants_threads(registry) {
            let reader = Reader(reader);
            let failure = Mutex::new(None);
            let stop = AtomicBool::new(false);
            let buffers = query.par_chunk_commands(registry, |cmds, chunk| {
                if stop.load(Ordering::Acquire) {
                    return;
                }
                let mut scope = Scope::Chunk {
                    access: &self.access,
                    registry: reader.get(),
                    cmds,
                    violation: None,
                };
                let part = Some(&mut scope as *mut Scope);
                let mut columns = Vec::with_capacity(terms.len());
                let r = cut(&chunk, terms, &mut columns, |call| {
                    call.as_raw(|c| library.run_chunk(host, id, captures, clock, c, part))
                });
                let Scope::Chunk { violation, .. } = scope else {
                    unreachable!()
                };
                if let Some(f) = failed(r, violation) {
                    failure.lock().unwrap().get_or_insert(f);
                    stop.store(true, Ordering::Release);
                }
            });
            match failure.into_inner().unwrap() {
                Some((code, why)) => host.fault((code, why.replace(crate::library::KEEP, ""))),
                None => luna_ecs::Commands::apply_all(buffers, registry),
            }
            return;
        }
        let mut cmds = registry.commands();
        let mut scope = Scope::Chunk {
            access: &self.access,
            registry: reader,
            cmds: &mut cmds,
            violation: None,
        };
        let shared = &*host.shared;
        let batched = &mut self.batched;
        let r = host.enter(Some(&mut scope), |_| {
            calls(batched, terms, shared, registry, query, &mut |call| {
                call.as_raw(|c| library.run_chunk(host, id, captures, clock, c, None))
            })
        });
        let Scope::Chunk { violation, .. } = scope else {
            unreachable!()
        };
        match failed(r, violation) {
            Some(f) => host.fault(f),
            None => cmds.apply(registry),
        }
    }

    /// Runs the query's row ranges on the pool, each chunk on the replica of the thread that
    /// runs it, with a command buffer per range applied in row order; the first failure faults
    /// the module and drops every buffer. False when the module's engine makes no replicas.
    #[cfg(not(target_arch = "wasm32"))]
    fn run_parallel(&self, registry: &mut Registry, query: &mut QueryState) -> bool {
        let host = &self.host;
        let replicas = match host.replicas(registry, rayon::current_num_threads()) {
            Ok(r) if r.is_empty() => return false,
            Ok(r) => r,
            Err(f) => {
                host.fault(f);
                return true;
            }
        };
        let (dt, step) = self.clock(registry);
        let reader = Reader(registry);
        let (index, terms, access) = (self.index, &self.terms[..], &self.access);
        let floats = &self.floats[..];
        let failure = Mutex::new(None);
        let stop = AtomicBool::new(false);
        let buffers = query.par_chunk_commands(registry, |cmds, chunk| {
            if stop.load(Ordering::Acquire) {
                return;
            }
            let replica = rayon::current_thread_index().and_then(|k| replicas.get(k));
            let Some(replica) = replica else {
                let why = "a parallel chunk ran off the job pool".into();
                failure.lock().unwrap().get_or_insert((status::FAILED, why));
                return stop.store(true, Ordering::Release);
            };
            let mut scope = Scope::Chunk {
                access,
                registry: reader.get(),
                cmds,
                violation: None,
            };
            let mut columns = Vec::with_capacity(terms.len());
            let shared = &*replica.shared;
            let feed: &mut Feed = &mut |run: &mut dyn FnMut(&ChunkCall) -> Result<(), Fail>| {
                cut(&chunk, terms, &mut columns, |call| {
                    checked(shared, storing_nan_literals(floats, terms, call, run))
                })
            };
            let r = replica.enter(Some(&mut scope), |e| e.run_chunks(index, dt, step, feed));
            let Scope::Chunk { violation, .. } = scope else {
                unreachable!()
            };
            if let Some(f) = failed(r, violation) {
                failure.lock().unwrap().get_or_insert(f);
                stop.store(true, Ordering::Release);
            }
        });
        match failure.into_inner().unwrap() {
            Some(f) => host.fault(f),
            None => luna_ecs::Commands::apply_all(buffers, registry),
        }
        true
    }
}

/// The Registry a parallel run's chunks read, shared by the pool's threads.
#[cfg(not(target_arch = "wasm32"))]
struct Reader(*const Registry);

#[cfg(not(target_arch = "wasm32"))]
impl Reader {
    // A method, so closures capture the whole `Reader` rather than its pointer field.
    fn get(&self) -> *const Registry {
        self.0
    }
}

// SAFETY: the Registry stays borrowed until every chunk is done, and chunk reads never touch a
// column the query writes.
#[cfg(not(target_arch = "wasm32"))]
unsafe impl Sync for Reader {}

/// Rows of small chunk calls copied together into one call of `run`.
struct Batch<'b> {
    /// Entities, then each query term's rows; [`ROWS`] rows each.
    data: &'b mut [Vec<u64>],
    rows: usize,
    /// Per chunk call batched: its first row in the batch and its rows.
    spans: Vec<(usize, usize)>,
    /// Per chunk call batched, its columns, one per query term.
    columns: Vec<Column>,
}

impl Batch<'_> {
    /// Copies chunk call `c`'s rows in after the batch's.
    fn push(&mut self, terms: &[(usize, bool)], c: &ChunkCall) {
        let ents = std::iter::once((c.entities as *mut u8, size_of::<Entity>()));
        let parts = ents.chain(c.columns.iter().zip(terms).map(|(c, t)| (c.0, t.0)));
        for (buf, (p, size)) in self.data.iter_mut().zip(parts) {
            // SAFETY: the chunk call's rows hold `c.rows * size` bytes; the buffer holds
            // `ROWS` rows and the batch has room for these.
            unsafe {
                let to = buf.as_mut_ptr().cast::<u8>().add(self.rows * size);
                std::ptr::copy_nonoverlapping(p, to, c.rows * size);
            }
        }
        self.spans.push((self.rows, c.rows));
        self.columns.extend_from_slice(c.columns);
        self.rows += c.rows;
    }

    /// Runs `run` over the batched rows and copies the written ones back to their chunks, as
    /// a call over the chunk itself would have left them, whatever it returned.
    fn flush(
        &mut self,
        terms: &[(usize, bool)],
        run: &mut dyn FnMut(&ChunkCall) -> Result<(), Fail>,
    ) -> Result<(), Fail> {
        if self.rows == 0 {
            return Ok(());
        }
        let (ents, data) = self.data.split_first_mut().expect("the entities' buffer");
        let columns: Vec<Column> = data
            .iter_mut()
            .zip(terms)
            .map(|(b, &(size, read_only))| {
                (b.as_mut_ptr().cast::<u8>(), self.rows * size, read_only)
            })
            .collect();
        let r = run(&ChunkCall {
            rows: self.rows,
            entities: ents.as_ptr().cast::<u8>(),
            columns: &columns,
            marks: None,
            nans: false,
        });
        let to = self.columns.chunks(terms.len().max(1));
        for (&(at, rows), to) in self.spans.iter().zip(to) {
            for ((buf, &(size, read_only)), &(p, ..)) in data.iter().zip(terms).zip(to) {
                if !read_only {
                    // SAFETY: as in `push`; the chunk's rows are still where they were.
                    unsafe {
                        let from = buf.as_ptr().cast::<u8>().add(at * size);
                        std::ptr::copy_nonoverlapping(from, p, rows * size);
                    }
                }
            }
        }
        self.spans.clear();
        self.columns.clear();
        self.rows = 0;
        r
    }
}
