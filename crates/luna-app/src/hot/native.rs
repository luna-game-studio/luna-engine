//! Native hot modules: the module's `luna_module_*` entry points and the host table. Only
//! [`Library::open`] touches the file system: it opens a shadow copy of a `cdylib` with
//! libloading; [`Library::linked`] takes the entry points of a module linked into the binary;
//! everything else calls the entry points.

use std::path::Path;
#[cfg(not(target_arch = "wasm32"))]
use std::path::PathBuf;
#[cfg(not(target_arch = "wasm32"))]
use std::sync::atomic::{AtomicU64, Ordering};

#[cfg(not(target_arch = "wasm32"))]
use luna_abi::{AbiFn, export};
use luna_abi::{
    ApiCallFn, InvokeFn, LoadFn, LunaHostV2, ModuleEntries, RunChunkFn, UnloadFn, status,
};
use luna_ecs::{Entity, QueryState, RawChunk, Registry};
#[cfg(not(target_arch = "wasm32"))]
use rayon::prelude::*;

use super::{Op, Scope, Terms, handle, resolve};
use crate::Api;
use crate::SystemAccess;

pub(crate) struct Library {
    /// The opened shadow copy, removed on drop; `None` for a linked module.
    #[cfg(not(target_arch = "wasm32"))]
    file: Option<(libloading::Library, PathBuf)>,
    load: LoadFn,
    unload: UnloadFn,
    run_chunk: RunChunkFn,
    invoke: InvokeFn,
    /// Absent in modules that provide no API table.
    api_call: Option<ApiCallFn>,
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

impl Library {
    pub(crate) fn linked(e: &ModuleEntries) -> Library {
        Library {
            #[cfg(not(target_arch = "wasm32"))]
            file: None,
            load: e.load,
            unload: e.unload,
            run_chunk: e.run_chunk,
            invoke: e.invoke,
            api_call: e.api_call,
        }
    }

    #[cfg(target_arch = "wasm32")]
    pub(crate) fn open(path: &Path) -> Result<Library, String> {
        Err(format!(
            "{}: the web build opens no libraries",
            path.display()
        ))
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn open(path: &Path) -> Result<Library, String> {
        let shadow = shadow_copy(path)?;
        let opened = Self::open_shadow(&shadow);
        if opened.is_err() {
            let _ = std::fs::remove_file(&shadow);
        }
        let (lib, load, unload, run_chunk, invoke) =
            opened.map_err(|e| format!("cannot load {}: {e}", path.display()))?;
        // SAFETY: as in `open_shadow`.
        let api_call = unsafe { lib.get::<ApiCallFn>(export::API_CALL).ok().map(|f| *f) };
        Ok(Library {
            file: Some((lib, shadow)),
            load,
            unload,
            run_chunk,
            invoke,
            api_call,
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

    pub(crate) fn load(&self, ctx: u64) -> i32 {
        // SAFETY: `HOST` is static and `ctx` is a live load scope.
        unsafe { (self.load)(&HOST, ctx) }
    }

    pub(crate) fn unload(&self) -> i32 {
        unsafe { (self.unload)() }
    }

    pub(crate) fn run_chunk(&self, system: u32, run: u64, c: &RawChunk) -> i32 {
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

    pub(crate) fn invoke(&self, capability: u32, run: u64, args: &[u8]) -> i32 {
        unsafe { (self.invoke)(capability, run, args.as_ptr(), args.len() as u32) }
    }

    pub(crate) fn api_call(
        &self,
        api: u32,
        entry: u32,
        run: u64,
        input: &[u8],
        output: &mut [u8],
    ) -> i32 {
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
impl Drop for Library {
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
pub(crate) fn parallel_chunks(
    query: &mut QueryState,
    registry: &mut Registry,
    layouts: &SystemAccess,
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
        let s = call(handle(&mut scope), &chunk);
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

/// Runs `f` on the scope behind handle `h`; a null handle is a wrong-phase call.
fn with<'x>(h: u64, f: impl FnOnce(&'x mut Scope<'x, 'x>) -> i32) -> i32 {
    // SAFETY: native modules pass back the handles the host gave them for the current call.
    match unsafe { resolve(h) } {
        Some(scope) => f(scope),
        None => status::WRONG_PHASE,
    }
}

fn out_u32(r: Result<u32, i32>, out: *mut u32) -> i32 {
    match r {
        Ok(v) => {
            // SAFETY: `out` points to a u32 the module owns for this call.
            unsafe { *out = v };
            status::OK
        }
        Err(s) => s,
    }
}

unsafe extern "C" fn host_log(level: u32, p: *const u8, len: u32) {
    super::log(level, unsafe { bytes(p, len) })
}

unsafe extern "C" fn host_register_component(
    ctx: u64,
    p: *const u8,
    len: u32,
    out: *mut u32,
) -> i32 {
    with(ctx, |s| {
        out_u32(s.register_component(unsafe { bytes(p, len) }), out)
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
    with(run, |s| {
        let ids: &[u32] = if count == 0 {
            &[]
        } else {
            unsafe { std::slice::from_raw_parts(ids, count as usize) }
        };
        let mut total = 0;
        for &id in ids {
            match s.component_size(id) {
                Ok(n) => total += n,
                Err(e) => return e,
            }
        }
        s.spawn(ids, unsafe { bytes(data, total as u32) })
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

unsafe extern "C" fn host_component_id(run: u64, p: *const u8, len: u32, out: *mut u32) -> i32 {
    with(run, |s| {
        out_u32(s.component_id(unsafe { bytes(p, len) }), out)
    })
}

unsafe extern "C" fn host_set_result(run: u64, p: *const u8, len: u32) -> i32 {
    with(run, |s| s.set_result(unsafe { bytes(p, len) }))
}

unsafe extern "C" fn host_query(run: u64, p: *const u8, len: u32, system: u32) -> i32 {
    with(run, |s| {
        let Scope::Invoke { code, .. } = &*s else {
            return status::WRONG_PHASE;
        };
        let code = code.clone();
        s.query(unsafe { bytes(p, len) }, |h, c| {
            code.lib.run_chunk(system, h, c)
        })
    })
}

unsafe extern "C" fn host_register_channel(ctx: u64, p: *const u8, len: u32, out: *mut u32) -> i32 {
    with(ctx, |s| {
        out_u32(s.register_channel(unsafe { bytes(p, len) }), out)
    })
}

unsafe extern "C" fn host_channel_id(run: u64, p: *const u8, len: u32, out: *mut u32) -> i32 {
    with(run, |s| {
        out_u32(s.channel_id(unsafe { bytes(p, len) }), out)
    })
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

unsafe extern "C" fn host_blob_id(run: u64, p: *const u8, len: u32, out: *mut u32) -> i32 {
    with(run, |s| out_u32(s.blob_id(unsafe { bytes(p, len) }), out))
}

unsafe extern "C" fn host_blob_get(
    run: u64,
    entity: u64,
    blob: u32,
    dst: *mut u8,
    cap: u32,
) -> i32 {
    with(run, |s| match s.blob_get(entity, blob) {
        Ok(b) => copy_out(b, dst, cap).unwrap_or_else(|e| e),
        Err(e) => e,
    })
}

unsafe extern "C" fn host_read_blob(
    run: u64,
    entity: u64,
    blob: u32,
    dst: *mut u8,
    cap: u32,
) -> i32 {
    with(run, |s| match s.read_blob(entity, blob) {
        Ok(b) => copy_out(b, dst, cap).unwrap_or_else(|e| e),
        Err(e) => e,
    })
}

unsafe extern "C" fn host_find_singleton(run: u64, p: *const u8, len: u32, out: *mut u64) -> i32 {
    with(run, |s| {
        out_u64(s.find_singleton(unsafe { bytes(p, len) }), out)
    })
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

fn out_u64(r: Result<u64, i32>, out: *mut u64) -> i32 {
    match r {
        Ok(v) => {
            // SAFETY: `out` points to a u64 the module owns for this call.
            unsafe { *out = v };
            status::OK
        }
        Err(s) => s,
    }
}

unsafe extern "C" fn host_singleton(run: u64, p: *const u8, len: u32, out: *mut u64) -> i32 {
    with(run, |s| out_u64(s.singleton(unsafe { bytes(p, len) }), out))
}

unsafe extern "C" fn host_symbol_intern(run: u64, p: *const u8, len: u32, out: *mut u32) -> i32 {
    with(run, |s| {
        out_u32(s.symbol_intern(unsafe { bytes(p, len) }), out)
    })
}

unsafe extern "C" fn host_symbol_name(run: u64, symbol: u32, dst: *mut u8, cap: u32) -> i32 {
    with(run, |s| match s.symbol_name(symbol) {
        Ok(b) => copy_out(b, dst, cap).unwrap_or_else(|e| e),
        Err(e) => e,
    })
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
    out: *mut u32,
) -> i32 {
    with(ctx, |s| {
        out_u32(s.use_api(unsafe { bytes(p, len) }, minor), out)
    })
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
        let output: &mut [u8] = if output_cap == 0 {
            &mut []
        } else {
            // SAFETY: `output` points to `output_cap` writable bytes the module owns.
            unsafe { std::slice::from_raw_parts_mut(output, output_cap as usize) }
        };
        s.api_call(api, entry, unsafe { bytes(input, input_len) }, output)
    })
}
