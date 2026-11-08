//! The C ABI between the engine and hot modules, plus a Rust SDK for writing hot modules.
//!
//! Everything that crosses the boundary is an integer, a `(ptr, len)` byte range or JSON text,
//! so the same signatures work as native function pointers and as wasm imports and exports
//! (where pointers are offsets into the module's own memory).
//!
//! A module implements [`HotModule`] and calls [`luna_module!`] once; the same source then
//! builds as a native `cdylib` and for `wasm32-unknown-unknown`.

mod json;

pub use json::{Capability, Field, Query, System, Term, channel_json, component_json};

/// Returned by `luna_module_abi`; the host refuses modules built against another version.
pub const ABI_VERSION: u32 = 1;

/// The wasm import module that provides the host functions.
pub const HOST_IMPORT_MODULE: &str = "luna_host_v1";

/// Names of the functions every hot module exports (native symbol = wasm export).
pub mod export {
    pub const ABI: &str = "luna_module_abi";
    pub const LOAD: &str = "luna_module_load";
    pub const UNLOAD: &str = "luna_module_unload";
    pub const RUN_CHUNK: &str = "luna_module_run_chunk";
    pub const INVOKE: &str = "luna_module_invoke";
    pub const ALLOC: &str = "luna_module_alloc";
}

/// Status codes: `0` is ok, negative is an error.
pub mod status {
    pub const OK: i32 = 0;
    pub const FAILED: i32 = -1;
    pub const INVALID_ARGS: i32 = -2;
    pub const NOT_FOUND: i32 = -3;
    /// The host function is not available in the current call (e.g. `get` inside `run_chunk`).
    pub const WRONG_PHASE: i32 = -4;
    /// The module panicked; the host unloads it.
    pub const PANIC: i32 = -5;
}

/// Log levels for [`log`].
pub mod level {
    pub const ERROR: u32 = 0;
    pub const WARN: u32 = 1;
    pub const INFO: u32 = 2;
    pub const DEBUG: u32 = 3;
}

pub type AbiFn = unsafe extern "C" fn() -> u32;
pub type LoadFn = unsafe extern "C" fn(host: *const LunaHostV1, ctx: u64) -> i32;
pub type UnloadFn = unsafe extern "C" fn() -> i32;
pub type RunChunkFn = unsafe extern "C" fn(
    system: u32,
    run: u64,
    len: u32,
    entities: *const u64,
    columns: *const *mut u8,
    column_count: u32,
) -> i32;
pub type InvokeFn =
    unsafe extern "C" fn(capability: u32, run: u64, args: *const u8, args_len: u32) -> i32;
pub type AllocFn = unsafe extern "C" fn(size: u32, align: u32) -> *mut u8;

/// The host functions, passed to `luna_module_load` on native targets. On wasm the same
/// functions are imports from [`HOST_IMPORT_MODULE`], named like the fields.
#[repr(C)]
pub struct LunaHostV1 {
    /// `size_of::<LunaHostV1>()` of the host; functions appended later lie beyond it.
    pub size: u32,
    pub log: unsafe extern "C" fn(level: u32, ptr: *const u8, len: u32),
    /// Load only. Layout descriptor `{name, size, align, fields: [{name, offset, kind, count}]}`.
    pub register_component:
        unsafe extern "C" fn(ctx: u64, json: *const u8, len: u32, out_id: *mut u32) -> i32,
    /// Load only. `{name, stage, terms: [{access, component}], with, without, parallel}`.
    pub register_system:
        unsafe extern "C" fn(ctx: u64, json: *const u8, len: u32, system: u32) -> i32,
    /// Load only. The capability descriptor.
    pub register_capability:
        unsafe extern "C" fn(ctx: u64, json: *const u8, len: u32, capability: u32) -> i32,
    /// Deferred spawn; `data` holds the components' bytes back to back in `ids` order.
    pub spawn: unsafe extern "C" fn(run: u64, ids: *const u32, data: *const u8, count: u32) -> i32,
    pub despawn: unsafe extern "C" fn(run: u64, entity: u64) -> i32,
    pub insert: unsafe extern "C" fn(
        run: u64,
        entity: u64,
        component: u32,
        ptr: *const u8,
        len: u32,
    ) -> i32,
    pub remove: unsafe extern "C" fn(run: u64, entity: u64, component: u32) -> i32,
    /// Invoke only. Copies a component out of the World.
    pub get:
        unsafe extern "C" fn(run: u64, entity: u64, component: u32, dst: *mut u8, len: u32) -> i32,
    /// Load and invoke.
    pub component_id:
        unsafe extern "C" fn(run: u64, name: *const u8, len: u32, out_id: *mut u32) -> i32,
    /// Invoke only. The capability's JSON result.
    pub set_result: unsafe extern "C" fn(run: u64, json: *const u8, len: u32) -> i32,
    /// Invoke only. Runs the query `{terms, with, without}` now and calls
    /// `luna_module_run_chunk(system, ..)` for each matching chunk, one after another.
    pub query: unsafe extern "C" fn(run: u64, json: *const u8, len: u32, system: u32) -> i32,
    /// Load only. `{record: <layout descriptor>, capacity, payload_bytes}`; registering the same
    /// record layout again returns the existing channel.
    pub register_channel:
        unsafe extern "C" fn(ctx: u64, json: *const u8, len: u32, out_id: *mut u32) -> i32,
    /// Load and invoke. A channel by its record's name.
    pub channel_id:
        unsafe extern "C" fn(run: u64, name: *const u8, len: u32, out_id: *mut u32) -> i32,
    /// Run chunk and invoke. Deferred like `insert`; events sent from the chunks of one system
    /// are appended in chunk order.
    pub events_send: unsafe extern "C" fn(
        run: u64,
        channel: u32,
        record: *const u8,
        record_len: u32,
        payload: *const u8,
        payload_len: u32,
    ) -> i32,
    /// Invoke only. Packs the events from sequence number `since` on (from the oldest kept event
    /// if older ones were dropped) as described by [`unpack_events`] and returns the packed size.
    /// Copies them to `dst` and writes the next unread sequence number to `out_next` only if the
    /// packed size fits in `cap`.
    pub events_read: unsafe extern "C" fn(
        run: u64,
        channel: u32,
        since: u64,
        dst: *mut u8,
        cap: u32,
        out_next: *mut u64,
    ) -> i32,
    /// Load and invoke. Registers a blob name, or finds it.
    pub blob_id:
        unsafe extern "C" fn(run: u64, name: *const u8, len: u32, out_id: *mut u32) -> i32,
    /// Invoke only. Returns the length of the entity's blob and copies it to `dst` if it fits in
    /// `cap`; `NOT_FOUND` if the entity holds no such blob.
    pub blob_get:
        unsafe extern "C" fn(run: u64, entity: u64, blob: u32, dst: *mut u8, cap: u32) -> i32,
    /// Run chunk and invoke. Deferred like `insert`.
    pub blob_set:
        unsafe extern "C" fn(run: u64, entity: u64, blob: u32, ptr: *const u8, len: u32) -> i32,
}

/// What a hot module implements. A hot module keeps no state of its own: everything lives in
/// the World, so the functions take no `self`.
pub trait HotModule {
    /// Registers components, systems and capabilities through `host`.
    fn load(host: Host) -> Result<(), i32>;
    /// The last call before the code goes away.
    fn unload() {}
    /// Processes one chunk of the rows matched by the system registered with id `system`.
    fn run_chunk(system: u32, chunk: Chunk<'_>) -> Result<(), i32>;
    /// Runs the capability registered with id `capability`; report the result with
    /// [`Host::set_result`]. Return [`status::INVALID_ARGS`] for bad arguments.
    fn invoke(capability: u32, host: Host, args: &str) -> Result<(), i32>;
}

/// A handle to the host for one call (`load`, `run_chunk` or `invoke`). Never keep it after the
/// call returns.
#[derive(Clone, Copy, Debug)]
pub struct Host(u64);

#[cfg(target_arch = "wasm32")]
mod imports {
    #[link(wasm_import_module = "luna_host_v1")]
    unsafe extern "C" {
        pub fn log(level: u32, ptr: *const u8, len: u32);
        pub fn register_component(ctx: u64, json: *const u8, len: u32, out_id: *mut u32) -> i32;
        pub fn register_system(ctx: u64, json: *const u8, len: u32, system: u32) -> i32;
        pub fn register_capability(ctx: u64, json: *const u8, len: u32, capability: u32) -> i32;
        pub fn spawn(run: u64, ids: *const u32, data: *const u8, count: u32) -> i32;
        pub fn despawn(run: u64, entity: u64) -> i32;
        pub fn insert(run: u64, entity: u64, component: u32, ptr: *const u8, len: u32) -> i32;
        pub fn remove(run: u64, entity: u64, component: u32) -> i32;
        pub fn get(run: u64, entity: u64, component: u32, dst: *mut u8, len: u32) -> i32;
        pub fn component_id(run: u64, name: *const u8, len: u32, out_id: *mut u32) -> i32;
        pub fn set_result(run: u64, json: *const u8, len: u32) -> i32;
        pub fn query(run: u64, json: *const u8, len: u32, system: u32) -> i32;
        pub fn register_channel(ctx: u64, json: *const u8, len: u32, out_id: *mut u32) -> i32;
        pub fn channel_id(run: u64, name: *const u8, len: u32, out_id: *mut u32) -> i32;
        pub fn events_send(
            run: u64,
            channel: u32,
            record: *const u8,
            record_len: u32,
            payload: *const u8,
            payload_len: u32,
        ) -> i32;
        pub fn events_read(
            run: u64,
            channel: u32,
            since: u64,
            dst: *mut u8,
            cap: u32,
            out_next: *mut u64,
        ) -> i32;
        pub fn blob_id(run: u64, name: *const u8, len: u32, out_id: *mut u32) -> i32;
        pub fn blob_get(run: u64, entity: u64, blob: u32, dst: *mut u8, cap: u32) -> i32;
        pub fn blob_set(run: u64, entity: u64, blob: u32, ptr: *const u8, len: u32) -> i32;
    }
}

#[cfg(not(target_arch = "wasm32"))]
static HOST_TABLE: std::sync::atomic::AtomicPtr<LunaHostV1> =
    std::sync::atomic::AtomicPtr::new(std::ptr::null_mut());

/// Calls a host function: through the table stored at load natively, through imports on wasm.
macro_rules! host {
    ($f:ident($($a:expr),*)) => {{
        #[cfg(target_arch = "wasm32")]
        let r = unsafe { imports::$f($($a),*) };
        #[cfg(not(target_arch = "wasm32"))]
        let r = unsafe {
            let t = HOST_TABLE.load(std::sync::atomic::Ordering::Acquire);
            assert!(!t.is_null(), "host functions are only available after luna_module_load");
            ((*t).$f)($($a),*)
        };
        r
    }};
}

fn check(s: i32) -> Result<(), i32> {
    if s < 0 { Err(s) } else { Ok(()) }
}

/// Logs a message through the host.
pub fn log(level: u32, msg: &str) {
    host!(log(level, msg.as_ptr(), msg.len() as u32))
}

impl Host {
    /// Registers (or re-binds by name) a component; returns its id.
    pub fn register_component(self, json: &str) -> Result<u32, i32> {
        let mut id = 0;
        check(host!(register_component(
            self.0,
            json.as_ptr(),
            json.len() as u32,
            &mut id
        )))?;
        Ok(id)
    }

    /// The host calls `run_chunk(system, ..)` for this system's chunks.
    pub fn register_system(self, json: &str, system: u32) -> Result<(), i32> {
        check(host!(register_system(
            self.0,
            json.as_ptr(),
            json.len() as u32,
            system
        )))
    }

    /// The host calls `invoke(capability, ..)` when the capability runs.
    pub fn register_capability(self, json: &str, capability: u32) -> Result<(), i32> {
        check(host!(register_capability(
            self.0,
            json.as_ptr(),
            json.len() as u32,
            capability
        )))
    }

    /// Spawns an entity with the given `(component id, bytes)` once the call's commands apply.
    pub fn spawn(self, components: &[(u32, &[u8])]) -> Result<(), i32> {
        let ids: Vec<u32> = components.iter().map(|c| c.0).collect();
        let data: Vec<u8> = components
            .iter()
            .flat_map(|c| c.1.iter().copied())
            .collect();
        check(host!(spawn(
            self.0,
            ids.as_ptr(),
            data.as_ptr(),
            ids.len() as u32
        )))
    }

    pub fn despawn(self, entity: u64) -> Result<(), i32> {
        check(host!(despawn(self.0, entity)))
    }

    pub fn insert(self, entity: u64, component: u32, bytes: &[u8]) -> Result<(), i32> {
        check(host!(insert(
            self.0,
            entity,
            component,
            bytes.as_ptr(),
            bytes.len() as u32
        )))
    }

    pub fn remove(self, entity: u64, component: u32) -> Result<(), i32> {
        check(host!(remove(self.0, entity, component)))
    }

    /// Copies a component of `entity` into `dst` (exactly the component's size).
    pub fn get(self, entity: u64, component: u32, dst: &mut [u8]) -> Result<(), i32> {
        check(host!(get(
            self.0,
            entity,
            component,
            dst.as_mut_ptr(),
            dst.len() as u32
        )))
    }

    pub fn component_id(self, name: &str) -> Result<u32, i32> {
        let mut id = 0;
        check(host!(component_id(
            self.0,
            name.as_ptr(),
            name.len() as u32,
            &mut id
        )))?;
        Ok(id)
    }

    pub fn set_result(self, json: &str) -> Result<(), i32> {
        check(host!(set_result(self.0, json.as_ptr(), json.len() as u32)))
    }

    /// Runs `query` (see [`Query::to_json`]) and calls `run_chunk(system, ..)` for every chunk.
    pub fn query(self, json: &str, system: u32) -> Result<(), i32> {
        check(host!(query(
            self.0,
            json.as_ptr(),
            json.len() as u32,
            system
        )))
    }

    /// Registers (or finds) an event channel from [`channel_json`]; returns its id.
    pub fn register_channel(self, json: &str) -> Result<u32, i32> {
        let mut id = 0;
        check(host!(register_channel(
            self.0,
            json.as_ptr(),
            json.len() as u32,
            &mut id
        )))?;
        Ok(id)
    }

    pub fn channel_id(self, record_name: &str) -> Result<u32, i32> {
        let mut id = 0;
        check(host!(channel_id(
            self.0,
            record_name.as_ptr(),
            record_name.len() as u32,
            &mut id
        )))?;
        Ok(id)
    }

    /// Sends an event once the call's commands apply.
    pub fn send_event(self, channel: u32, record: &[u8], payload: &[u8]) -> Result<(), i32> {
        check(host!(events_send(
            self.0,
            channel,
            record.as_ptr(),
            record.len() as u32,
            payload.as_ptr(),
            payload.len() as u32
        )))
    }

    /// The events from sequence number `*cursor` on; moves the cursor past them. A first event
    /// whose `seq` is above the old cursor means the channel dropped the ones in between.
    pub fn read_events(self, channel: u32, cursor: &mut u64) -> Result<Vec<Event>, i32> {
        let mut buf = Vec::new();
        loop {
            let need = host!(events_read(
                self.0,
                channel,
                *cursor,
                buf.as_mut_ptr(),
                buf.len() as u32,
                cursor
            ));
            check(need)?;
            if need as usize <= buf.len() {
                return Ok(unpack_events(&buf[..need as usize]));
            }
            buf.resize(need as usize, 0);
        }
    }

    /// Registers (or finds) a blob name; returns its id.
    pub fn blob_id(self, name: &str) -> Result<u32, i32> {
        let mut id = 0;
        check(host!(blob_id(
            self.0,
            name.as_ptr(),
            name.len() as u32,
            &mut id
        )))?;
        Ok(id)
    }

    /// The bytes of `entity`'s blob; `Err(NOT_FOUND)` if it holds none.
    pub fn blob(self, entity: u64, blob: u32) -> Result<Vec<u8>, i32> {
        let mut buf = Vec::new();
        loop {
            let len = host!(blob_get(
                self.0,
                entity,
                blob,
                buf.as_mut_ptr(),
                buf.len() as u32
            ));
            check(len)?;
            if len as usize <= buf.len() {
                buf.truncate(len as usize);
                return Ok(buf);
            }
            buf.resize(len as usize, 0);
        }
    }

    /// Sets `entity`'s blob once the call's commands apply.
    pub fn set_blob(self, entity: u64, blob: u32, bytes: &[u8]) -> Result<(), i32> {
        check(host!(blob_set(
            self.0,
            entity,
            blob,
            bytes.as_ptr(),
            bytes.len() as u32
        )))
    }
}

/// One event read with [`Host::read_events`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Event {
    pub seq: u64,
    pub record: Vec<u8>,
    pub payload: Vec<u8>,
}

/// Bytes of the header before each packed event: `seq: u64, record_len: u32, payload_len: u32`.
pub const EVENT_HEADER: usize = 16;

/// Packs events as `events_read` returns them: per event a header (`seq: u64`, `record_len:
/// u32`, `payload_len: u32`, native byte order), the record, the payload, then zeros up to the
/// next multiple of 8 bytes.
pub fn pack_events<'a>(events: impl IntoIterator<Item = (u64, &'a [u8], &'a [u8])>) -> Vec<u8> {
    let mut out = Vec::new();
    for (seq, record, payload) in events {
        out.extend_from_slice(&seq.to_ne_bytes());
        out.extend_from_slice(&(record.len() as u32).to_ne_bytes());
        out.extend_from_slice(&(payload.len() as u32).to_ne_bytes());
        out.extend_from_slice(record);
        out.extend_from_slice(payload);
        out.resize(out.len().next_multiple_of(8), 0);
    }
    out
}

/// Reads events packed by [`pack_events`]; stops at the first truncated event.
pub fn unpack_events(mut bytes: &[u8]) -> Vec<Event> {
    let mut out = Vec::new();
    while bytes.len() >= EVENT_HEADER {
        let u32_at = |i: usize| u32::from_ne_bytes(bytes[i..i + 4].try_into().unwrap()) as usize;
        let seq = u64::from_ne_bytes(bytes[..8].try_into().unwrap());
        let (r, p) = (u32_at(8), u32_at(12));
        let end = EVENT_HEADER + r + p;
        if bytes.len() < end {
            break;
        }
        out.push(Event {
            seq,
            record: bytes[EVENT_HEADER..EVENT_HEADER + r].to_vec(),
            payload: bytes[EVENT_HEADER + r..end].to_vec(),
        });
        bytes = &bytes[end.next_multiple_of(8).min(bytes.len())..];
    }
    out
}

/// The rows of one chunk: `columns[i]` belongs to term `i` of the system's query.
pub struct Chunk<'a> {
    pub host: Host,
    entities: &'a [u64],
    columns: &'a [*mut u8],
}

impl<'a> Chunk<'a> {
    pub fn len(&self) -> usize {
        self.entities.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entities.is_empty()
    }

    pub fn entities(&self) -> &'a [u64] {
        self.entities
    }

    /// The column of query term `term` (any access).
    ///
    /// # Safety
    /// `T` must match the term's component layout (or be `u64` for an entity term).
    pub unsafe fn column<T>(&self, term: usize) -> &'a [T] {
        unsafe { std::slice::from_raw_parts(self.columns[term] as *const T, self.len()) }
    }

    /// The column of a `write` query term.
    ///
    /// # Safety
    /// As for [`Chunk::column`]; the term must have write access and the slice must not be
    /// taken twice at the same time.
    #[allow(clippy::mut_from_ref)]
    pub unsafe fn column_mut<T>(&self, term: usize) -> &'a mut [T] {
        unsafe { std::slice::from_raw_parts_mut(self.columns[term] as *mut T, self.len()) }
    }
}

/// The bytes of a plain value, for [`Host::spawn`] and [`Host::insert`].
///
/// # Safety
/// `T` must have no padding bytes.
pub unsafe fn bytes_of<T: Copy>(v: &T) -> &[u8] {
    unsafe { std::slice::from_raw_parts(v as *const T as *const u8, size_of::<T>()) }
}

/// Runtime support for [`luna_module!`]; not part of the public API.
#[doc(hidden)]
pub mod rt {
    use super::*;
    use std::panic::{AssertUnwindSafe, catch_unwind};
    use std::sync::Mutex;

    fn guard(f: impl FnOnce() -> Result<(), i32>) -> i32 {
        match catch_unwind(AssertUnwindSafe(f)) {
            Ok(Ok(())) => status::OK,
            Ok(Err(s)) if s < 0 => s,
            Ok(Err(_)) => status::FAILED,
            Err(_) => status::PANIC,
        }
    }

    /// # Safety
    /// `host` must point to a host table that outlives the module (null on wasm).
    pub unsafe fn load<M: HotModule>(host: *const LunaHostV1, ctx: u64) -> i32 {
        #[cfg(not(target_arch = "wasm32"))]
        HOST_TABLE.store(host as *mut _, std::sync::atomic::Ordering::Release);
        #[cfg(target_arch = "wasm32")]
        let _ = host;
        guard(|| M::load(Host(ctx)))
    }

    pub fn unload<M: HotModule>() -> i32 {
        guard(|| {
            M::unload();
            Ok(())
        })
    }

    /// # Safety
    /// The pointers must describe a valid chunk of `len` rows and `column_count` columns.
    pub unsafe fn run_chunk<M: HotModule>(
        system: u32,
        run: u64,
        len: u32,
        entities: *const u64,
        columns: *const *mut u8,
        column_count: u32,
    ) -> i32 {
        guard(|| {
            let (entities, columns) = unsafe {
                (
                    slice(entities, len as usize),
                    slice(columns, column_count as usize),
                )
            };
            M::run_chunk(
                system,
                Chunk {
                    host: Host(run),
                    entities,
                    columns,
                },
            )
        })
    }

    /// # Safety
    /// `args` must point to `args_len` readable bytes.
    pub unsafe fn invoke<M: HotModule>(
        capability: u32,
        run: u64,
        args: *const u8,
        args_len: u32,
    ) -> i32 {
        guard(|| {
            // Copied because on wasm the bytes live in the alloc scratch buffer, which host
            // calls made during the invoke (e.g. `query`) reuse.
            let args = unsafe { slice(args, args_len as usize) }.to_vec();
            let args = String::from_utf8(args).map_err(|_| status::INVALID_ARGS)?;
            M::invoke(capability, Host(run), &args)
        })
    }

    unsafe fn slice<'a, T>(ptr: *const T, len: usize) -> &'a [T] {
        if len == 0 {
            &[]
        } else {
            unsafe { std::slice::from_raw_parts(ptr, len) }
        }
    }

    static SCRATCH: Mutex<Vec<u128>> = Mutex::new(Vec::new());

    /// One growable 16-byte aligned buffer; each call invalidates the previous one.
    pub fn alloc(size: u32, align: u32) -> *mut u8 {
        if align > 16 {
            return std::ptr::null_mut();
        }
        let mut s = SCRATCH.lock().unwrap_or_else(|e| e.into_inner());
        let n = (size as usize).div_ceil(16).max(1);
        if s.len() < n {
            s.resize(n, 0);
        }
        s.as_mut_ptr() as *mut u8
    }
}

/// Generates the `luna_module_*` exports for a type implementing [`HotModule`].
#[macro_export]
macro_rules! luna_module {
    ($m:ty) => {
        #[unsafe(no_mangle)]
        pub extern "C" fn luna_module_abi() -> u32 {
            $crate::ABI_VERSION
        }

        /// # Safety
        /// Called by the host only.
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn luna_module_load(
            host: *const $crate::LunaHostV1,
            ctx: u64,
        ) -> i32 {
            unsafe { $crate::rt::load::<$m>(host, ctx) }
        }

        #[unsafe(no_mangle)]
        pub extern "C" fn luna_module_unload() -> i32 {
            $crate::rt::unload::<$m>()
        }

        /// # Safety
        /// Called by the host only.
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn luna_module_run_chunk(
            system: u32,
            run: u64,
            len: u32,
            entities: *const u64,
            columns: *const *mut u8,
            column_count: u32,
        ) -> i32 {
            unsafe {
                $crate::rt::run_chunk::<$m>(system, run, len, entities, columns, column_count)
            }
        }

        /// # Safety
        /// Called by the host only.
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn luna_module_invoke(
            capability: u32,
            run: u64,
            args: *const u8,
            args_len: u32,
        ) -> i32 {
            unsafe { $crate::rt::invoke::<$m>(capability, run, args, args_len) }
        }

        #[unsafe(no_mangle)]
        pub extern "C" fn luna_module_alloc(size: u32, align: u32) -> *mut u8 {
            $crate::rt::alloc(size, align)
        }
    };
}
