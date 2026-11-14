//! Native hot modules: the module's `luna_module_*` entry points and the host table. Only
//! [`NativeLibrary::open`] touches the file system: it opens a shadow copy of a `cdylib` with
//! libloading; [`NativeLibrary::linked`] takes the entry points of a module linked into the
//! binary; everything else calls the entry points.
//!
//! One host table serves every host: its functions decode the C arguments and call the
//! [`HostScope`] the call's handle names, which the hot host's scope and `luna.script`'s
//! implement. The SDK keeps the table it gets at load in one static per binary, so a binary
//! that links several modules has one table for all of them.

use std::path::Path;
#[cfg(not(target_arch = "wasm32"))]
use std::path::PathBuf;
#[cfg(not(target_arch = "wasm32"))]
use std::sync::atomic::{AtomicU64, Ordering};

#[cfg(not(target_arch = "wasm32"))]
use luna_abi::{AbiFn, export};
use luna_abi::{
    ApiCallFn, CallFn, CompiledFn, InvokeFn, LoadFn, LunaHostV2, ModuleEntries, RunChunkFn,
    UnloadFn, status,
};
use luna_ecs::{Entity, QueryState, RawChunk, Registry};
#[cfg(not(target_arch = "wasm32"))]
use rayon::prelude::*;

use super::{Op, Scope, Terms};
use crate::Api;
use crate::SystemAccess;

/// The entry points of a module's code: a shadow copy of a shared library, or a module linked
/// into the binary.
pub struct NativeLibrary {
    /// The opened shadow copy, removed on drop; `None` for a linked module.
    #[cfg(not(target_arch = "wasm32"))]
    file: Option<(libloading::Library, PathBuf)>,
    load: LoadFn,
    unload: UnloadFn,
    run_chunk: RunChunkFn,
    invoke: InvokeFn,
    /// Absent in modules that provide no API table.
    api_call: Option<ApiCallFn>,
    /// Absent unless the module's TypeScript was compiled into it.
    compiled: Option<CompiledFn>,
    call: Option<CallFn>,
}

/// Copies `path` to `<temp>/luna-hot-<pid>/<stem>-<n>.<ext>` so every load maps a fresh file:
/// the original can be rebuilt while loaded, and the loader cannot hand back a cached image.
#[cfg(not(target_arch = "wasm32"))]
fn shadow_copy(path: &Path) -> Result<PathBuf, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let dir = std::env::temp_dir().join(format!("luna-hot-{}", std::process::id()));
    std::fs::create_dir_all(&dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let ext = path.extension().unwrap_or_default().to_string_lossy();
    let shadow = dir.join(format!(
        "{stem}-{}.{ext}",
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::copy(path, &shadow).map_err(|e| format!("cannot copy {}: {e}", path.display()))?;
    Ok(shadow)
}

impl NativeLibrary {
    /// The entry points of a module linked into the binary.
    pub fn linked(e: &ModuleEntries) -> NativeLibrary {
        NativeLibrary {
            #[cfg(not(target_arch = "wasm32"))]
            file: None,
            load: e.load,
            unload: e.unload,
            run_chunk: e.run_chunk,
            invoke: e.invoke,
            api_call: e.api_call,
            compiled: e.compiled,
            call: e.call,
        }
    }

    /// Opens a fresh shadow copy of the shared library at `path`; the copy is removed when the
    /// library drops, so `path` can be rebuilt while it is open.
    #[cfg(target_arch = "wasm32")]
    pub fn open(path: &Path) -> Result<NativeLibrary, String> {
        Err(format!(
            "{}: the web build opens no libraries",
            path.display()
        ))
    }

    /// Opens a fresh shadow copy of the shared library at `path`; the copy is removed when the
    /// library drops, so `path` can be rebuilt while it is open.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn open(path: &Path) -> Result<NativeLibrary, String> {
        let shadow = shadow_copy(path)?;
        let opened = Self::open_shadow(&shadow);
        if opened.is_err() {
            let _ = std::fs::remove_file(&shadow);
        }
        let (lib, load, unload, run_chunk, invoke) =
            opened.map_err(|e| format!("cannot load {}: {e}", path.display()))?;
        // SAFETY: as in `open_shadow`.
        let (api_call, compiled, call) = unsafe {
            (
                lib.get::<ApiCallFn>(export::API_CALL).ok().map(|f| *f),
                lib.get::<CompiledFn>(export::COMPILED).ok().map(|f| *f),
                lib.get::<CallFn>(export::CALL).ok().map(|f| *f),
            )
        };
        Ok(NativeLibrary {
            file: Some((lib, shadow)),
            load,
            unload,
            run_chunk,
            invoke,
            api_call,
            compiled,
            call,
        })
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[allow(clippy::type_complexity)]
    fn open_shadow(
        shadow: &Path,
    ) -> Result<(libloading::Library, LoadFn, UnloadFn, RunChunkFn, InvokeFn), String> {
        let e = |e: libloading::Error| e.to_string();
        // SAFETY: loading runs the library's initializers (hot modules are trusted native code);
        // the symbols have the luna-abi signatures and are only called while `lib` is loaded.
        unsafe {
            let lib = libloading::Library::new(shadow).map_err(e)?;
            let abi = (*lib.get::<AbiFn>(export::ABI).map_err(e)?)();
            if abi != luna_abi::ABI_VERSION {
                return Err(format!(
                    "built for hot module ABI {abi}, the engine speaks {}",
                    luna_abi::ABI_VERSION
                ));
            }
            Ok((
                *lib.get::<LoadFn>(export::LOAD).map_err(e)?,
                *lib.get::<UnloadFn>(export::UNLOAD).map_err(e)?,
                *lib.get::<RunChunkFn>(export::RUN_CHUNK).map_err(e)?,
                *lib.get::<InvokeFn>(export::INVOKE).map_err(e)?,
            ))
            .map(|(l, u, r, i)| (lib, l, u, r, i))
        }
    }

    /// The path of the opened shadow copy; `None` for a linked module.
    pub fn shadow(&self) -> Option<&Path> {
        #[cfg(not(target_arch = "wasm32"))]
        return self.file.as_ref().map(|f| f.1.as_path());
        #[cfg(target_arch = "wasm32")]
        None
    }

    /// Calls `luna_module_load` with the host table and `ctx`, a handle from [`with_handle`].
    pub fn load(&self, ctx: u64) -> i32 {
        // SAFETY: `HOST` is static and `ctx` is a live scope's handle.
        unsafe { (self.load)(&HOST, ctx) }
    }

    pub fn unload(&self) -> i32 {
        unsafe { (self.unload)() }
    }

    /// Calls `luna_module_run_chunk` for system `system` over chunk `c`; `run` is a handle from
    /// [`with_handle`].
    pub fn run_chunk(&self, system: u32, run: u64, c: &RawChunk) -> i32 {
        // SAFETY: the chunk's pointers cover `len` rows of every column for this call; entity
        // ids are `u64` (`Entity` is a transparent `NonZeroU64`).
        unsafe {
            (self.run_chunk)(
                system,
                run,
                c.len as u32,
                c.entities.as_ptr() as *const u64,
                c.columns.as_ptr(),
                c.columns.len() as u32,
            )
        }
    }

    pub fn invoke(&self, capability: u32, run: u64, args: &[u8]) -> i32 {
        unsafe { (self.invoke)(capability, run, args.as_ptr(), args.len() as u32) }
    }

    /// The description of the functions compiled from the module's TypeScript, if it has any.
    pub fn compiled(&self) -> Option<&[u8]> {
        let f = self.compiled?;
        let mut len = 0;
        // SAFETY: the description is static in the library, which stays open while `self` lives.
        unsafe {
            let p = f(&mut len);
            Some(if p.is_null() || len == 0 {
                &[]
            } else {
                std::slice::from_raw_parts(p, len as usize)
            })
        }
    }

    /// Calls compiled function `function` through `luna_module_call`: its encoded result's
    /// length, written to `out`, or a negative status. `NOT_FOUND` without compiled functions.
    pub fn call(&self, function: u32, run: u64, args: &[u8], out: &mut [u8]) -> i32 {
        let Some(f) = self.call else {
            return status::NOT_FOUND;
        };
        // SAFETY: the buffers are valid for their lengths during the call.
        unsafe {
            f(
                function,
                run,
                args.as_ptr(),
                args.len() as u32,
                out.as_mut_ptr(),
                out.len() as u32,
            )
        }
    }

    pub fn api_call(&self, api: u32, entry: u32, run: u64, input: &[u8], output: &mut [u8]) -> i32 {
        let Some(f) = self.api_call else {
            return status::NOT_FOUND;
        };
        // SAFETY: the buffers are valid for their lengths during the call.
        unsafe {
            f(
                api,
                entry,
                run,
                input.as_ptr(),
                input.len() as u32,
                output.as_mut_ptr(),
                output.len() as u32,
            )
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl Drop for NativeLibrary {
    fn drop(&mut self) {
        if let Some((lib, shadow)) = self.file.take() {
            drop(lib);
            let _ = std::fs::remove_file(shadow);
        }
    }
}

/// Rows per chunk handed to one worker thread.
const PAR_CHUNK: usize = 4096;

/// Below this many matched rows a parallel system runs on the calling thread, where the pool
/// costs more than it saves; the same threshold as `QueryState::for_each_auto`.
#[cfg(not(target_arch = "wasm32"))]
const PAR_MIN_ROWS: usize = 32_768;

/// A chunk's pointers, sent to a worker thread.
struct Part {
    entities: *const Entity,
    columns: Vec<*mut u8>,
    len: usize,
}

/// The Registry, shared read-only by the chunks of one system run.
#[derive(Clone, Copy)]
struct Reader(*const Registry);

impl Reader {
    // A method, so closures capture the whole `Reader` rather than its pointer field.
    fn get(self) -> *const Registry {
        self.0
    }
}

// SAFETY: parts cover disjoint rows, and the Registry stays borrowed until all of them are done;
// chunk reads never touch a column the query writes.
unsafe impl Send for Part {}
unsafe impl Sync for Part {}
unsafe impl Send for Reader {}
unsafe impl Sync for Reader {}

/// Runs the query's chunks, each with its own command buffer, on rayon's pool when they hold
/// at least `PAR_MIN_ROWS` rows. Returns the buffers concatenated in chunk order and the first
/// negative status in chunk order. Rows marked for `write_marked` terms are stamped afterwards
/// in chunk order, as a serial run would.
#[allow(clippy::too_many_arguments)]
pub(crate) fn parallel_chunks(
    query: &mut QueryState,
    registry: &mut Registry,
    layouts: &SystemAccess,
    fixed: bool,
    terms: &Terms,
    apis: &[Api],
    call: impl Fn(u64, &RawChunk) -> i32 + Sync,
) -> (Vec<Op>, i32) {
    let mut parts = Vec::new();
    query.for_each_chunk_raw(registry, |c| {
        for start in (0..c.len).step_by(PAR_CHUNK) {
            parts.push(Part {
                entities: c.entities[start..].as_ptr(),
                columns: c
                    .columns
                    .iter()
                    .zip(&terms.sizes)
                    .map(|(p, s)| p.wrapping_add(start * s))
                    .collect(),
                len: (c.len - start).min(PAR_CHUNK),
            });
        }
    });
    let reader = Reader(registry);
    let run = |p: &Part| {
        let mut marks = vec![0u8; if terms.marked.is_empty() { 0 } else { p.len }];
        let mut scope = Scope::Chunk {
            layouts,
            registry: reader.get(),
            fixed,
            marks: if marks.is_empty() {
                std::ptr::null_mut()
            } else {
                marks.as_mut_ptr()
            },
            rows: p.len,
            ops: Vec::new(),
            apis,
        };
        // SAFETY: `entities` points at `len` ids of a table that no one changes meanwhile.
        let entities = unsafe { std::slice::from_raw_parts(p.entities, p.len) };
        let chunk = RawChunk {
            entities,
            columns: &p.columns,
            len: p.len,
            marks: std::ptr::null_mut(),
        };
        let s = with_handle(&mut scope, |h| call(h, &chunk));
        let Scope::Chunk { ops, .. } = scope else {
            unreachable!()
        };
        (ops, marks, s)
    };
    let rows: usize = parts.iter().map(|p| p.len).sum();
    let results: Vec<(Vec<Op>, Vec<u8>, i32)> = match rows {
        #[cfg(not(target_arch = "wasm32"))]
        r if r >= PAR_MIN_ROWS && rayon::current_num_threads() > 1 => {
            parts.par_iter().map(run).collect()
        }
        _ => parts.iter().map(run).collect(),
    };
    for (p, (_, marks, _)) in parts.iter().zip(&results) {
        for (row, _) in marks.iter().enumerate().filter(|m| *m.1 != 0) {
            // SAFETY: as above; the parts' tables are unchanged until the ops apply.
            let e = unsafe { *p.entities.add(row) };
            for &id in &terms.marked {
                registry.get_raw_mut(e, id);
            }
        }
    }
    let status = results
        .iter()
        .map(|r| r.2)
        .find(|s| *s < 0)
        .unwrap_or(status::OK);
    (results.into_iter().flat_map(|r| r.0).collect(), status)
}

/// What a host call reaches: the scope of one call into a module (its load, a chunk, an
/// invoke, an API entry). The host table's functions decode the C arguments and call the
/// scope the call's handle names. Errors are statuses; a scope keeps the reason of a refusal
/// where its call can report it. A method a scope does not serve refuses with `WRONG_PHASE`;
/// the compiled-script functions (`closure`, `cells`, `call_script`, `fail`) with
/// `NOT_FOUND`.
#[allow(unused_variables)]
pub trait HostScope {
    fn register_component(&mut self, json: &[u8]) -> Result<u32, i32> {
        Err(status::WRONG_PHASE)
    }
    fn register_system(&mut self, json: &[u8], system: u32) -> i32 {
        status::WRONG_PHASE
    }
    fn register_capability(&mut self, json: &[u8], capability: u32) -> i32 {
        status::WRONG_PHASE
    }
    /// The size of component `id` if the call may write it: how many bytes of a spawn's data
    /// are its.
    fn component_size(&mut self, id: u32) -> Result<usize, i32> {
        Err(status::WRONG_PHASE)
    }
    /// `data` holds the components' bytes back to back in `ids` order.
    fn spawn(&mut self, ids: &[u32], data: &[u8]) -> i32 {
        self.spawn_entity(ids, data)
            .map_or_else(|s| s, |_| status::OK)
    }
    /// A deferred spawn; returns the entity it will have.
    fn spawn_entity(&mut self, ids: &[u32], data: &[u8]) -> Result<u64, i32> {
        Err(status::WRONG_PHASE)
    }
    fn despawn(&mut self, entity: u64) -> i32 {
        status::WRONG_PHASE
    }
    fn insert(&mut self, entity: u64, component: u32, bytes: &[u8]) -> i32 {
        status::WRONG_PHASE
    }
    fn remove(&mut self, entity: u64, component: u32) -> i32 {
        status::WRONG_PHASE
    }
    /// The component's bytes, in an invoke only.
    fn get(&mut self, entity: u64, component: u32) -> Result<&[u8], i32> {
        Err(status::WRONG_PHASE)
    }
    fn component_id(&mut self, name: &[u8]) -> Result<u32, i32> {
        Err(status::WRONG_PHASE)
    }
    fn set_result(&mut self, json: &[u8]) -> i32 {
        status::WRONG_PHASE
    }
    /// Runs the query in `json` now and calls the module's `run_chunk(system, ..)` per chunk.
    fn query(&mut self, json: &[u8], system: u32) -> i32 {
        status::WRONG_PHASE
    }
    fn register_channel(&mut self, json: &[u8]) -> Result<u32, i32> {
        Err(status::WRONG_PHASE)
    }
    fn channel_id(&mut self, name: &[u8]) -> Result<u32, i32> {
        Err(status::WRONG_PHASE)
    }
    fn events_send(&mut self, channel: u32, record: &[u8], payload: &[u8]) -> i32 {
        status::WRONG_PHASE
    }
    /// Packed with the 16-byte header, and the next unread sequence number.
    fn events_read(&mut self, channel: u32, since: u64) -> Result<(Vec<u8>, u64), i32> {
        Err(status::WRONG_PHASE)
    }
    fn blob_id(&mut self, name: &[u8]) -> Result<u32, i32> {
        Err(status::WRONG_PHASE)
    }
    fn blob_get(&mut self, entity: u64, blob: u32) -> Result<&[u8], i32> {
        Err(status::WRONG_PHASE)
    }
    fn blob_set(&mut self, entity: u64, blob: u32, bytes: &[u8]) -> i32 {
        status::WRONG_PHASE
    }
    fn singleton(&mut self, name: &[u8]) -> Result<u64, i32> {
        Err(status::WRONG_PHASE)
    }
    fn symbol_intern(&mut self, name: &[u8]) -> Result<u32, i32> {
        Err(status::WRONG_PHASE)
    }
    fn symbol_name(&mut self, id: u32) -> Result<&[u8], i32> {
        Err(status::WRONG_PHASE)
    }
    fn attach(&mut self, child: u64, parent: u64, before: u64) -> i32 {
        status::WRONG_PHASE
    }
    fn detach(&mut self, entity: u64) -> i32 {
        status::WRONG_PHASE
    }
    fn read_component(&mut self, entity: u64, component: u32) -> Result<&[u8], i32> {
        Err(status::WRONG_PHASE)
    }
    fn read_blob(&mut self, entity: u64, blob: u32) -> Result<&[u8], i32> {
        Err(status::WRONG_PHASE)
    }
    /// Packed with the step header, and the next unread sequence number.
    fn read_events(&mut self, channel: u32, since: u64) -> Result<(Vec<u8>, u64), i32> {
        Err(status::WRONG_PHASE)
    }
    fn find_singleton(&mut self, name: &[u8]) -> Result<u64, i32> {
        Err(status::WRONG_PHASE)
    }
    fn mark_changed(&mut self, row: u32) -> i32 {
        status::WRONG_PHASE
    }
    fn provide_api(&mut self, json: &[u8], api: u32) -> i32 {
        status::WRONG_PHASE
    }
    fn use_api(&mut self, name: &[u8], minor: u32) -> Result<u32, i32> {
        Err(status::WRONG_PHASE)
    }
    fn api_call(&mut self, api: u32, entry: u32, input: &[u8], output: &mut [u8]) -> i32 {
        status::WRONG_PHASE
    }
    /// `(dt, step)` of the chunk's system.
    fn chunk_time(&mut self) -> Result<(f64, u64), i32> {
        Err(status::WRONG_PHASE)
    }
    fn closure(&mut self) -> Result<&[u8], i32> {
        Err(status::NOT_FOUND)
    }
    fn cells(&mut self) -> Result<*mut u8, i32> {
        Err(status::NOT_FOUND)
    }
    /// The encoded result's length, copied to `out` if it fits, or a negative status.
    fn call_script(&mut self, function: u32, args: &[u8], out: &mut [u8]) -> i32 {
        status::NOT_FOUND
    }
    fn fail(&mut self, status: i32, site: u32, msg: &[u8]) -> i32 {
        status::NOT_FOUND
    }
}

/// Runs `f` with the handle of `scope`, the address of a `&mut dyn HostScope` on this stack,
/// which the host table's functions resolve while `f` runs.
pub fn with_handle<R>(scope: &mut dyn HostScope, f: impl FnOnce(u64) -> R) -> R {
    let mut scope = scope;
    f(&mut scope as *mut &mut dyn HostScope as u64)
}

/// The table every module library gets at load.
pub fn host_table() -> &'static LunaHostV2 {
    &HOST
}

static HOST: LunaHostV2 = LunaHostV2 {
    size: size_of::<LunaHostV2>() as u32,
    log: host_log,
    register_component: host_register_component,
    register_system: host_register_system,
    register_capability: host_register_capability,
    spawn: host_spawn,
    despawn: host_despawn,
    insert: host_insert,
    remove: host_remove,
    get: host_get,
    component_id: host_component_id,
    set_result: host_set_result,
    query: host_query,
    register_channel: host_register_channel,
    channel_id: host_channel_id,
    events_send: host_events_send,
    events_read: host_events_read,
    blob_id: host_blob_id,
    blob_get: host_blob_get,
    blob_set: host_blob_set,
    singleton: host_singleton,
    symbol_intern: host_symbol_intern,
    symbol_name: host_symbol_name,
    attach: host_attach,
    detach: host_detach,
    read_component: host_read_component,
    read_blob: host_read_blob,
    read_events: host_read_events,
    find_singleton: host_find_singleton,
    mark_changed: host_mark_changed,
    provide_api: host_provide_api,
    use_api: host_use_api,
    api_call: host_api_call,
    spawn_entity: host_spawn_entity,
    chunk_time: host_chunk_time,
    closure: host_closure,
    cells: host_cells,
    call_script: host_call_script,
    fail: host_fail,
};

/// # Safety
/// `p` must point to `len` readable bytes (or `len` is 0).
unsafe fn bytes<'a>(p: *const u8, len: u32) -> &'a [u8] {
    if len == 0 {
        &[]
    } else {
        unsafe { std::slice::from_raw_parts(p, len as usize) }
    }
}

/// # Safety
/// `p` must point to `len` writable bytes (or `len` is 0).
unsafe fn bytes_mut<'a>(p: *mut u8, len: u32) -> &'a mut [u8] {
    if len == 0 {
        &mut []
    } else {
        unsafe { std::slice::from_raw_parts_mut(p, len as usize) }
    }
}

/// Runs `f` on the scope behind handle `h`; a null handle is a wrong-phase call.
fn with(h: u64, f: impl FnOnce(&mut dyn HostScope) -> i32) -> i32 {
    // SAFETY: modules pass back the handles the host gave them for the current call, each the
    // address of a live `&mut dyn HostScope` that nothing else uses while the module runs.
    match unsafe { (h as *mut &mut dyn HostScope).as_mut() } {
        Some(scope) => f(&mut **scope),
        None => status::WRONG_PHASE,
    }
}

/// Writes `v` to `out` on success.
fn out<T>(r: Result<T, i32>, out: *mut T) -> i32 {
    match r {
        Ok(v) => {
            // SAFETY: `out` points to a `T` the module owns for this call.
            unsafe { out.write(v) };
            status::OK
        }
        Err(s) => s,
    }
}

/// The components' ids and the data they take from `data`: their sizes back to back, which
/// must be `data_len` bytes when the module says how many it passes (`INVALID` otherwise).
fn spawn_data<'d>(
    s: &mut dyn HostScope,
    ids: *const u32,
    data: *const u8,
    count: u32,
    data_len: Option<u32>,
) -> Result<(&'d [u32], &'d [u8]), i32> {
    // SAFETY: `ids` points to `count` ids the module owns.
    let ids: &[u32] = if count == 0 {
        &[]
    } else {
        unsafe { std::slice::from_raw_parts(ids, count as usize) }
    };
    let mut total = 0;
    for &id in ids {
        total += s.component_size(id)?;
    }
    if data_len.is_some_and(|n| n as usize != total) {
        return Err(status::INVALID);
    }
    // SAFETY: `data` holds the components' bytes back to back.
    Ok((ids, unsafe { bytes(data, total as u32) }))
}

unsafe extern "C" fn host_log(level: u32, p: *const u8, len: u32) {
    super::log(level, unsafe { bytes(p, len) })
}

unsafe extern "C" fn host_register_component(ctx: u64, p: *const u8, len: u32, o: *mut u32) -> i32 {
    with(ctx, |s| {
        out(s.register_component(unsafe { bytes(p, len) }), o)
    })
}

unsafe extern "C" fn host_register_system(ctx: u64, p: *const u8, len: u32, system: u32) -> i32 {
    with(ctx, |s| s.register_system(unsafe { bytes(p, len) }, system))
}

unsafe extern "C" fn host_register_capability(ctx: u64, p: *const u8, len: u32, cap: u32) -> i32 {
    with(ctx, |s| {
        s.register_capability(unsafe { bytes(p, len) }, cap)
    })
}

unsafe extern "C" fn host_spawn(run: u64, ids: *const u32, data: *const u8, count: u32) -> i32 {
    with(run, |s| match spawn_data(s, ids, data, count, None) {
        Ok((ids, data)) => s.spawn(ids, data),
        Err(e) => e,
    })
}

unsafe extern "C" fn host_spawn_entity(
    run: u64,
    ids: *const u32,
    count: u32,
    data: *const u8,
    data_len: u32,
    o: *mut u64,
) -> i32 {
    with(run, |s| {
        match spawn_data(s, ids, data, count, Some(data_len)) {
            Ok((ids, data)) => out(s.spawn_entity(ids, data), o),
            Err(e) => e,
        }
    })
}

unsafe extern "C" fn host_despawn(run: u64, entity: u64) -> i32 {
    with(run, |s| s.despawn(entity))
}

unsafe extern "C" fn host_insert(
    run: u64,
    entity: u64,
    component: u32,
    p: *const u8,
    len: u32,
) -> i32 {
    with(run, |s| {
        s.insert(entity, component, unsafe { bytes(p, len) })
    })
}

unsafe extern "C" fn host_remove(run: u64, entity: u64, component: u32) -> i32 {
    with(run, |s| s.remove(entity, component))
}

/// Copies a component's bytes to `dst`, which must hold exactly `len` of them.
fn copy_exact(r: Result<&[u8], i32>, dst: *mut u8, len: u32) -> i32 {
    match r {
        Ok(b) if b.len() == len as usize => {
            // SAFETY: `dst` points to `len` writable bytes the module owns.
            unsafe { std::ptr::copy_nonoverlapping(b.as_ptr(), dst, b.len()) };
            status::OK
        }
        Ok(_) => status::INVALID,
        Err(e) => e,
    }
}

unsafe extern "C" fn host_get(
    run: u64,
    entity: u64,
    component: u32,
    dst: *mut u8,
    len: u32,
) -> i32 {
    with(run, |s| copy_exact(s.get(entity, component), dst, len))
}

unsafe extern "C" fn host_read_component(
    run: u64,
    entity: u64,
    component: u32,
    dst: *mut u8,
    len: u32,
) -> i32 {
    with(run, |s| {
        copy_exact(s.read_component(entity, component), dst, len)
    })
}

unsafe extern "C" fn host_component_id(run: u64, p: *const u8, len: u32, o: *mut u32) -> i32 {
    with(run, |s| out(s.component_id(unsafe { bytes(p, len) }), o))
}

unsafe extern "C" fn host_set_result(run: u64, p: *const u8, len: u32) -> i32 {
    with(run, |s| s.set_result(unsafe { bytes(p, len) }))
}

unsafe extern "C" fn host_query(run: u64, p: *const u8, len: u32, system: u32) -> i32 {
    with(run, |s| s.query(unsafe { bytes(p, len) }, system))
}

unsafe extern "C" fn host_register_channel(ctx: u64, p: *const u8, len: u32, o: *mut u32) -> i32 {
    with(ctx, |s| {
        out(s.register_channel(unsafe { bytes(p, len) }), o)
    })
}

unsafe extern "C" fn host_channel_id(run: u64, p: *const u8, len: u32, o: *mut u32) -> i32 {
    with(run, |s| out(s.channel_id(unsafe { bytes(p, len) }), o))
}

unsafe extern "C" fn host_events_send(
    run: u64,
    channel: u32,
    record: *const u8,
    record_len: u32,
    payload: *const u8,
    payload_len: u32,
) -> i32 {
    with(run, |s| {
        let (record, payload) = unsafe { (bytes(record, record_len), bytes(payload, payload_len)) };
        s.events_send(channel, record, payload)
    })
}

/// Copies `src` to `dst` if it fits in `cap`; returns its length either way.
fn copy_out(src: &[u8], dst: *mut u8, cap: u32) -> Result<i32, i32> {
    let len = i32::try_from(src.len()).map_err(|_| status::LIMIT)?;
    if src.len() <= cap as usize {
        // SAFETY: `dst` points to `cap` writable bytes the module owns.
        unsafe { std::ptr::copy_nonoverlapping(src.as_ptr(), dst, src.len()) };
    }
    Ok(len)
}

/// Copies packed events to `dst` and the next sequence number to `out_next` if they fit in
/// `cap`; returns their packed size either way.
fn events_out(r: Result<(Vec<u8>, u64), i32>, dst: *mut u8, cap: u32, out_next: *mut u64) -> i32 {
    let (packed, next) = match r {
        Ok(r) => r,
        Err(e) => return e,
    };
    let len = copy_out(&packed, dst, cap).unwrap_or_else(|e| e);
    if len >= 0 && packed.len() <= cap as usize {
        // SAFETY: `out_next` points to a u64 the module owns for this call.
        unsafe { *out_next = next };
    }
    len
}

unsafe extern "C" fn host_events_read(
    run: u64,
    channel: u32,
    since: u64,
    dst: *mut u8,
    cap: u32,
    out_next: *mut u64,
) -> i32 {
    with(run, |s| {
        events_out(s.events_read(channel, since), dst, cap, out_next)
    })
}

unsafe extern "C" fn host_read_events(
    run: u64,
    channel: u32,
    since: u64,
    dst: *mut u8,
    cap: u32,
    out_next: *mut u64,
) -> i32 {
    with(run, |s| {
        events_out(s.read_events(channel, since), dst, cap, out_next)
    })
}

unsafe extern "C" fn host_blob_id(run: u64, p: *const u8, len: u32, o: *mut u32) -> i32 {
    with(run, |s| out(s.blob_id(unsafe { bytes(p, len) }), o))
}

/// The bytes copied out if they fit, and their length either way.
fn sized(r: Result<&[u8], i32>, dst: *mut u8, cap: u32) -> i32 {
    match r {
        Ok(b) => copy_out(b, dst, cap).unwrap_or_else(|e| e),
        Err(e) => e,
    }
}

unsafe extern "C" fn host_blob_get(
    run: u64,
    entity: u64,
    blob: u32,
    dst: *mut u8,
    cap: u32,
) -> i32 {
    with(run, |s| sized(s.blob_get(entity, blob), dst, cap))
}

unsafe extern "C" fn host_read_blob(
    run: u64,
    entity: u64,
    blob: u32,
    dst: *mut u8,
    cap: u32,
) -> i32 {
    with(run, |s| sized(s.read_blob(entity, blob), dst, cap))
}

unsafe extern "C" fn host_find_singleton(run: u64, p: *const u8, len: u32, o: *mut u64) -> i32 {
    with(run, |s| out(s.find_singleton(unsafe { bytes(p, len) }), o))
}

unsafe extern "C" fn host_mark_changed(run: u64, row: u32) -> i32 {
    with(run, |s| s.mark_changed(row))
}

unsafe extern "C" fn host_blob_set(
    run: u64,
    entity: u64,
    blob: u32,
    p: *const u8,
    len: u32,
) -> i32 {
    with(run, |s| s.blob_set(entity, blob, unsafe { bytes(p, len) }))
}

unsafe extern "C" fn host_singleton(run: u64, p: *const u8, len: u32, o: *mut u64) -> i32 {
    with(run, |s| out(s.singleton(unsafe { bytes(p, len) }), o))
}

unsafe extern "C" fn host_symbol_intern(run: u64, p: *const u8, len: u32, o: *mut u32) -> i32 {
    with(run, |s| out(s.symbol_intern(unsafe { bytes(p, len) }), o))
}

unsafe extern "C" fn host_symbol_name(run: u64, symbol: u32, dst: *mut u8, cap: u32) -> i32 {
    with(run, |s| sized(s.symbol_name(symbol), dst, cap))
}

unsafe extern "C" fn host_attach(run: u64, child: u64, parent: u64, before: u64) -> i32 {
    with(run, |s| s.attach(child, parent, before))
}

unsafe extern "C" fn host_detach(run: u64, entity: u64) -> i32 {
    with(run, |s| s.detach(entity))
}

unsafe extern "C" fn host_provide_api(ctx: u64, p: *const u8, len: u32, api: u32) -> i32 {
    with(ctx, |s| s.provide_api(unsafe { bytes(p, len) }, api))
}

unsafe extern "C" fn host_use_api(
    ctx: u64,
    p: *const u8,
    len: u32,
    minor: u32,
    o: *mut u32,
) -> i32 {
    with(ctx, |s| out(s.use_api(unsafe { bytes(p, len) }, minor), o))
}

unsafe extern "C" fn host_api_call(
    run: u64,
    api: u32,
    entry: u32,
    input: *const u8,
    input_len: u32,
    output: *mut u8,
    output_cap: u32,
) -> i32 {
    with(run, |s| {
        let (input, output) = unsafe { (bytes(input, input_len), bytes_mut(output, output_cap)) };
        s.api_call(api, entry, input, output)
    })
}

unsafe extern "C" fn host_chunk_time(run: u64, out_dt: *mut f64, out_step: *mut u64) -> i32 {
    with(run, |s| match s.chunk_time() {
        Ok((dt, step)) => {
            // SAFETY: both point to values the module owns for this call.
            unsafe { (out_dt.write(dt), out_step.write(step)) };
            status::OK
        }
        Err(e) => e,
    })
}

unsafe extern "C" fn host_closure(run: u64, out_ptr: *mut *const u8, out_len: *mut u32) -> i32 {
    with(run, |s| match s.closure() {
        Ok(b) => {
            // SAFETY: both point to values the module owns for this call; the record lives
            // as long as the call.
            unsafe { (out_ptr.write(b.as_ptr()), out_len.write(b.len() as u32)) };
            status::OK
        }
        Err(e) => e,
    })
}

unsafe extern "C" fn host_cells(run: u64, o: *mut *mut u8) -> i32 {
    with(run, |s| out(s.cells(), o))
}

unsafe extern "C" fn host_call_script(
    run: u64,
    function: u32,
    args: *const u8,
    args_len: u32,
    o: *mut u8,
    out_cap: u32,
) -> i32 {
    with(run, |s| {
        let (args, o) = unsafe { (bytes(args, args_len), bytes_mut(o, out_cap)) };
        s.call_script(function, args, o)
    })
}

unsafe extern "C" fn host_fail(run: u64, code: i32, site: u32, msg: *const u8, len: u32) -> i32 {
    with(run, |s| s.fail(code, site, unsafe { bytes(msg, len) }))
}
