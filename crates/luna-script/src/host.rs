//! A loaded script module as the host sees it, whatever engine runs it: the call's scope,
//! re-entry, faults, source positions, and the systems, capabilities and API entries that call
//! into it.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::ThreadId;

use luna_abi::status;
use luna_app::{Api, ApiCall, ApiWorld, App, Boundary, CapError, Limits, SystemAccess};
use luna_ecs::{
    Access, CORE, ComponentId, Entity, FixedTime, QueryState, Stage, SystemDesc, Time, World,
};
use serde_json::Value as Json;

use crate::backend::{Backend, ChunkCall, Column, Engine, Feed};
use crate::raw::{Fail, Scope, Shared};
use crate::source::Program;

/// A loaded script module: its engine and what its systems and capabilities share.
pub(crate) struct Host {
    pub(crate) name: String,
    engine: Box<dyn Engine>,
    program: Arc<Program>,
    shared: Arc<Shared>,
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
}

impl Host {
    /// A fresh context on `backend` with the globals pruned and the `luna` runtime evaluated;
    /// limited when `sandbox` is given.
    pub(crate) fn new(
        name: &str,
        program: Arc<Program>,
        backend: Backend,
        sandbox: Option<&Limits>,
        invoke: Vec<String>,
    ) -> Result<Host, String> {
        let shared = Arc::new(Shared::new(name, invoke));
        let engine = crate::backend::engine(backend, program.clone(), shared.clone(), sandbox)?;
        Ok(Host {
            name: name.to_string(),
            engine,
            program,
            shared,
            faulted: AtomicBool::new(false),
            fault: Mutex::new(None),
            boundary: OnceLock::new(),
            call: Mutex::new(()),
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
        self.engine.refuel();
    }

    /// Runs `f` on the engine with `scope` as the call's scope, one call at a time; positions
    /// in the failure's text are mapped back to the TypeScript.
    fn enter<R>(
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
        let r = match scope {
            Some(scope) => self.shared.enter(scope, || f(engine)),
            None => f(engine),
        };
        *self.running.lock().unwrap() = None;
        r.map_err(|(code, why)| (code, self.program.remap(why)))
    }

    /// Runs `script.eval`'s code, module `entry`, with `scope`; returns the JSON of
    /// `{ value, logs }`.
    pub(crate) fn eval(&self, scope: &mut Scope, entry: &str) -> Result<Option<String>, Fail> {
        self.enter(Some(scope), |e| e.script_eval(entry))
    }

    /// Evaluates the entry module and calls its `load()`.
    pub(crate) fn load(&self, scope: &mut Scope, entry: &str) -> Result<(), Fail> {
        self.refuel();
        self.enter(Some(scope), |e| e.evaluate(entry))?;
        self.enter(Some(scope), |e| e.load())
    }

    /// Calls the module's `unload()`, if it has one; it may not reach the host.
    pub(crate) fn unload(&self) {
        if self.faulted() {
            return;
        }
        if let Err((_, why)) = self.enter(None, |e| e.unload()) {
            eprintln!("script module `{}`: unload failed: {why}", self.name);
        }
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
        let r = self.enter(Some(&mut scope), |e| e.invoke(index, &args));
        match r {
            Ok(text) => {
                cmds.apply(&mut app.world);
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
        let r = self.enter(Some(&mut scope), |e| {
            e.serve(index, entry, input, output, exclusive)
        });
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
    /// The rows of small chunk calls batched together: entities, then each term's.
    batched: Vec<Vec<u8>>,
}

/// Rows per call into the script, as the parallel host cuts chunks.
const ROWS: usize = 4096;
/// Chunk calls of at most this many rows (without marks) are copied together into calls of
/// at most [`ROWS`] rows, so a World of many small archetypes costs one call into the script
/// per [`ROWS`] rows. The host batches, so every backend sees the same calls of `run`.
const SMALL: usize = 256;
/// Ends a system run at the chunk call that made an undeclared access.
const STOPPED: &str = "stopped at an undeclared access";

impl ScriptSystem {
    pub(crate) fn new(host: Arc<Host>, index: u32, world: &World, desc: &SystemDesc) -> Self {
        let size = |id: ComponentId| world.component_desc(id).map_or(0, |d| d.size as usize);
        let terms = desc.query.terms.iter().map(|t| match *t {
            Access::Entity => (size_of::<Entity>(), true),
            Access::Read(id) => (size(id), true),
            Access::Write(id) | Access::WriteMarked(id) => (size(id), false),
        });
        let terms: Vec<_> = terms.collect();
        let sizes = std::iter::once(size_of::<Entity>()).chain(terms.iter().map(|t| t.0));
        ScriptSystem {
            host,
            index,
            batched: sizes.map(|size| vec![0; ROWS * size]).collect(),
            terms,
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

    /// Hands the query's chunks to the script in calls of at most [`ROWS`] rows (small chunk
    /// calls batched), all within one call into the module; stops at the first failure or
    /// undeclared access.
    pub(crate) fn run(&mut self, world: &mut World, query: &mut QueryState) {
        let host = &self.host;
        if host.faulted() {
            return;
        }
        let (dt, step) = self.clock(world);
        let reader: *const World = world;
        let mut cmds = world.commands();
        let mut scope = Scope::Chunk {
            access: &self.access,
            world: reader,
            cmds: &mut cmds,
            violation: None,
        };
        let (index, terms, shared) = (self.index, &self.terms, &host.shared);
        let mut columns = Vec::with_capacity(terms.len());
        let mut batch = Batch {
            data: &mut self.batched,
            rows: 0,
            spans: Vec::new(),
            columns: Vec::new(),
        };
        let feed: &mut Feed = &mut |run: &mut dyn FnMut(&ChunkCall) -> Result<(), Fail>| {
            let mut failure = Ok(());
            let checked = |r: Result<(), Fail>| match r {
                Ok(()) if shared.violated() => Err((status::DENIED, STOPPED.into())),
                r => r,
            };
            query.for_each_chunk_raw(world, |chunk| {
                let mut start = 0;
                while failure.is_ok() && start < chunk.len {
                    let end = (start + ROWS).min(chunk.len);
                    columns.clear();
                    for (k, &(size, read_only)) in terms.iter().enumerate() {
                        let p = chunk.columns[k].wrapping_add(start * size);
                        columns.push((p, (end - start) * size, read_only));
                    }
                    let call = ChunkCall {
                        rows: end - start,
                        entities: chunk.entities[start..end].as_ptr() as *const u8,
                        columns: &columns,
                        marks: (!chunk.marks.is_null()).then(|| chunk.marks.wrapping_add(start)),
                    };
                    failure = if call.rows <= SMALL && call.marks.is_none() {
                        let full = batch.rows + call.rows > ROWS;
                        let r = if full {
                            checked(batch.flush(terms, run))
                        } else {
                            Ok(())
                        };
                        r.map(|()| batch.push(terms, &call))
                    } else {
                        // The marks are read as soon as the chunk's callback returns.
                        checked(batch.flush(terms, run)).and_then(|()| checked(run(&call)))
                    };
                    start = end;
                }
            });
            failure.and_then(|()| checked(batch.flush(terms, run)))
        };
        let r = host.enter(Some(&mut scope), |e| e.run_chunks(index, dt, step, feed));
        let Scope::Chunk { violation, .. } = scope else {
            unreachable!()
        };
        // An undeclared access faults the module even if the script caught its status.
        let r = r.err().filter(|(_, why)| why != STOPPED);
        match r.or(violation.map(|v| (status::DENIED, v))) {
            Some(f) => host.fault(f),
            None => cmds.apply(world),
        }
    }
}

/// Rows of small chunk calls copied together into one call of `run`.
struct Batch<'b> {
    /// Entities, then each query term's rows; [`ROWS`] rows each.
    data: &'b mut [Vec<u8>],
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
                let to = buf.as_mut_ptr().add(self.rows * size);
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
            .map(|(b, &(size, read_only))| (b.as_mut_ptr(), self.rows * size, read_only))
            .collect();
        let r = run(&ChunkCall {
            rows: self.rows,
            entities: ents.as_ptr(),
            columns: &columns,
            marks: None,
        });
        let to = self.columns.chunks(terms.len().max(1));
        for (&(at, rows), to) in self.spans.iter().zip(to) {
            for ((buf, &(size, read_only)), &(p, ..)) in data.iter().zip(terms).zip(to) {
                if !read_only {
                    let from = buf[at * size..].as_ptr();
                    // SAFETY: as in `push`; the chunk's rows are still where they were.
                    unsafe { std::ptr::copy_nonoverlapping(from, p, rows * size) };
                }
            }
        }
        self.spans.clear();
        self.columns.clear();
        self.rows = 0;
        r
    }
}
