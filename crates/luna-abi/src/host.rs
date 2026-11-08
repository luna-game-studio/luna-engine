// Generated from abi.json by tests/generated.rs; do not edit. After changing abi.json run
// `LUNA_UPDATE_ABI=1 cargo test -p luna-abi --test generated`.

/// The host ABI's minor version: the `since` of the newest host or C function.
pub const ABI_MINOR: u32 = 5;

/// The host functions, passed to `luna_module_load` on native targets. On wasm the same
/// functions are imports from [`crate::HOST_IMPORT_MODULE`], named like the fields.
#[repr(C)]
pub struct LunaHostV2 {
    /// `size_of::<LunaHostV2>()` of the host; functions appended later lie beyond it.
    pub size: u32,
    /// Thread class `any`. Logs a UTF-8 message at `level` (0 error, 1 warn, 2 info, 3 debug).
    pub log: unsafe extern "C" fn(level: u32, ptr: *const u8, len: u32),
    /// Thread class `load`. Layout descriptor `{name, size, align, fields: [{name, offset, kind, count}]}`.
    pub register_component: unsafe extern "C" fn(ctx: u64, json: *const u8, len: u32, out_id: *mut u32) -> i32,
    /// Thread class `load`. `{name, stage, terms: [{access, component}], with, without, parallel}`.
    pub register_system: unsafe extern "C" fn(ctx: u64, json: *const u8, len: u32, system: u32) -> i32,
    /// Thread class `load`. The capability descriptor.
    pub register_capability: unsafe extern "C" fn(ctx: u64, json: *const u8, len: u32, capability: u32) -> i32,
    /// Thread class `chunk`. Deferred spawn; `data` holds the components' bytes back to back in `ids` order.
    pub spawn: unsafe extern "C" fn(run: u64, ids: *const u32, data: *const u8, count: u32) -> i32,
    /// Thread class `chunk`. Deferred despawn.
    pub despawn: unsafe extern "C" fn(run: u64, entity: u64) -> i32,
    /// Thread class `chunk`. Deferred insert of one component.
    pub insert: unsafe extern "C" fn(run: u64, entity: u64, component: u32, ptr: *const u8, len: u32) -> i32,
    /// Thread class `chunk`. Deferred removal of one component.
    pub remove: unsafe extern "C" fn(run: u64, entity: u64, component: u32) -> i32,
    /// Thread class `exclusive`. Copies a component out of the World.
    pub get: unsafe extern "C" fn(run: u64, entity: u64, component: u32, dst: *mut u8, len: u32) -> i32,
    /// Thread class `exclusive`. A component by name; also during load.
    pub component_id: unsafe extern "C" fn(run: u64, name: *const u8, len: u32, out_id: *mut u32) -> i32,
    /// Thread class `exclusive`. The capability's JSON result, or its error message on failure.
    pub set_result: unsafe extern "C" fn(run: u64, json: *const u8, len: u32) -> i32,
    /// Thread class `exclusive`. Runs the query `{terms, with, without}` now and calls `luna_module_run_chunk(system, ..)` for each matching chunk, one after another.
    pub query: unsafe extern "C" fn(run: u64, json: *const u8, len: u32, system: u32) -> i32,
    /// Thread class `load`. `{record: <layout descriptor>, capacity, payload_bytes}`; registering the same record layout again returns the existing channel.
    pub register_channel: unsafe extern "C" fn(ctx: u64, json: *const u8, len: u32, out_id: *mut u32) -> i32,
    /// Thread class `exclusive`. A channel by its record's name; also during load.
    pub channel_id: unsafe extern "C" fn(run: u64, name: *const u8, len: u32, out_id: *mut u32) -> i32,
    /// Thread class `chunk`. Deferred like `insert`; events sent from the chunks of one system are appended in chunk order.
    pub events_send: unsafe extern "C" fn(run: u64, channel: u32, record: *const u8, record_len: u32, payload: *const u8, payload_len: u32) -> i32,
    /// Thread class `exclusive`. Packs the events from sequence number `since` on (from the oldest kept event if older ones were dropped) and returns the packed size. Copies them to `dst` and writes the next unread sequence number to `out_next` only if the packed size fits in `cap`.
    pub events_read: unsafe extern "C" fn(run: u64, channel: u32, since: u64, dst: *mut u8, cap: u32, out_next: *mut u64) -> i32,
    /// Thread class `exclusive`. Registers a blob name, or finds it; also during load.
    pub blob_id: unsafe extern "C" fn(run: u64, name: *const u8, len: u32, out_id: *mut u32) -> i32,
    /// Thread class `exclusive`. Returns the length of the entity's blob and copies it to `dst` if it fits in `cap`; `NOT_FOUND` if the entity holds no such blob.
    pub blob_get: unsafe extern "C" fn(run: u64, entity: u64, blob: u32, dst: *mut u8, cap: u32) -> i32,
    /// Thread class `chunk`. Deferred like `insert`.
    pub blob_set: unsafe extern "C" fn(run: u64, entity: u64, blob: u32, ptr: *const u8, len: u32) -> i32,
    /// Thread class `exclusive`. Finds the singleton entity named `name`, creating it if there is none.
    pub singleton: unsafe extern "C" fn(run: u64, name: *const u8, len: u32, out_entity: *mut u64) -> i32,
    /// Thread class `exclusive`. The symbol id of `name`, interned if it is new.
    pub symbol_intern: unsafe extern "C" fn(run: u64, name: *const u8, len: u32, out_id: *mut u32) -> i32,
    /// Thread class `exclusive`. Returns the length of the symbol's name and copies it to `dst` if it fits in `cap`; `NOT_FOUND` for an unknown id.
    pub symbol_name: unsafe extern "C" fn(run: u64, symbol: u32, dst: *mut u8, cap: u32) -> i32,
    /// Thread class `chunk`. Deferred like `insert`: makes `child` (with its subtree) a child of `parent`, in front of `before` (another child of `parent`), or last when `before` is 0. An edit that would put an entity under itself or names a `before` that is not a child of `parent` fails when applied; an entity despawned by then is skipped.
    pub attach: unsafe extern "C" fn(run: u64, child: u64, parent: u64, before: u64) -> i32,
    /// Thread class `chunk`. Deferred like `insert`: takes `entity`, with its subtree, out of its parent.
    pub detach: unsafe extern "C" fn(run: u64, entity: u64) -> i32,
    /// Thread class `chunk`. Copies a component of any entity to `dst` (`len` must be the component's size); `NOT_FOUND` if the entity lacks it. Inside `run_chunk` only a component the system reads (a read term, `reads` or `writes`, singleton components included) and its query does not write, else `DENIED`; in `invoke` any component.
    pub read_component: unsafe extern "C" fn(run: u64, entity: u64, component: u32, dst: *mut u8, len: u32) -> i32,
    /// Thread class `chunk`. Returns the length of the entity's blob and copies it to `dst` if it fits in `cap`; `NOT_FOUND` if the entity holds no such blob. Inside `run_chunk` only a blob the system declares (`blob_reads` or `blob_writes`), else `DENIED`.
    pub read_blob: unsafe extern "C" fn(run: u64, entity: u64, blob: u32, dst: *mut u8, cap: u32) -> i32,
    /// Thread class `chunk`. Like `events_read`, with a 32-byte header per event: `seq: u64`, `step: u64` (the fixed step it was sent in), `record_len: u32`, `payload_len: u32`, `flags: u32` (bit 0: sent while resimulating), 4 zero bytes. Inside `run_chunk` only a channel the system declares in `reads_events`, else `DENIED`.
    pub read_events: unsafe extern "C" fn(run: u64, channel: u32, since: u64, dst: *mut u8, cap: u32, out_next: *mut u64) -> i32,
    /// Thread class `chunk`. The singleton entity named `name`; `NOT_FOUND` if there is none (never creates one).
    pub find_singleton: unsafe extern "C" fn(run: u64, name: *const u8, len: u32, out_entity: *mut u64) -> i32,
    /// Thread class `chunk`. Inside `run_chunk`: marks `row` of the chunk written in every `write_marked` term of the system's query; only marked rows get a new changed tick and a change-log entry. `INVALID` for a row outside the chunk; does nothing for a query without `write_marked` terms.
    pub mark_changed: unsafe extern "C" fn(run: u64, row: u32) -> i32,
    /// Thread class `load`. Provides the API table described by `json` (`{api: {name, minor}, functions: [{name, since, thread, input, output}]}`, `input` and `output` layout descriptors; an entry's index is its id); the host calls `luna_module_api_call(api, entry, ..)` for its entries. `INVALID` for a bad description, `CONFLICT` if an enabled module already provides the name.
    pub provide_api: unsafe extern "C" fn(ctx: u64, json: *const u8, len: u32, api: u32) -> i32,
    /// Thread class `load`. A handle to the enabled provider of API table `name` at `minor` or later, for `api_call`; the provider becomes a dependency, so the module is suspended while it is disabled. `NOT_FOUND` if no enabled module provides it.
    pub use_api: unsafe extern "C" fn(ctx: u64, name: *const u8, len: u32, minor: u32, out_api: *mut u32) -> i32,
    /// Thread class `chunk`. Calls entry `entry` of the API table behind handle `api`: `input_len` must be the entry's input size and `output_cap` at least its output size, else `INVALID`; the output is written to the first bytes of `output`. Inside `run_chunk` only `chunk` and `any` entries (an `exclusive` entry is `WRONG_PHASE`); in `invoke` any entry. Returns the provider's status; `NOT_FOUND` for an unknown handle or entry.
    pub api_call: unsafe extern "C" fn(run: u64, api: u32, entry: u32, input: *const u8, input_len: u32, output: *mut u8, output_cap: u32) -> i32,
}

#[cfg(target_arch = "wasm32")]
pub(crate) mod imports {
    #[link(wasm_import_module = "luna_host_v2")]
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
        pub fn events_send(run: u64, channel: u32, record: *const u8, record_len: u32, payload: *const u8, payload_len: u32) -> i32;
        pub fn events_read(run: u64, channel: u32, since: u64, dst: *mut u8, cap: u32, out_next: *mut u64) -> i32;
        pub fn blob_id(run: u64, name: *const u8, len: u32, out_id: *mut u32) -> i32;
        pub fn blob_get(run: u64, entity: u64, blob: u32, dst: *mut u8, cap: u32) -> i32;
        pub fn blob_set(run: u64, entity: u64, blob: u32, ptr: *const u8, len: u32) -> i32;
        pub fn singleton(run: u64, name: *const u8, len: u32, out_entity: *mut u64) -> i32;
        pub fn symbol_intern(run: u64, name: *const u8, len: u32, out_id: *mut u32) -> i32;
        pub fn symbol_name(run: u64, symbol: u32, dst: *mut u8, cap: u32) -> i32;
        pub fn attach(run: u64, child: u64, parent: u64, before: u64) -> i32;
        pub fn detach(run: u64, entity: u64) -> i32;
        pub fn read_component(run: u64, entity: u64, component: u32, dst: *mut u8, len: u32) -> i32;
        pub fn read_blob(run: u64, entity: u64, blob: u32, dst: *mut u8, cap: u32) -> i32;
        pub fn read_events(run: u64, channel: u32, since: u64, dst: *mut u8, cap: u32, out_next: *mut u64) -> i32;
        pub fn find_singleton(run: u64, name: *const u8, len: u32, out_entity: *mut u64) -> i32;
        pub fn mark_changed(run: u64, row: u32) -> i32;
        pub fn provide_api(ctx: u64, json: *const u8, len: u32, api: u32) -> i32;
        pub fn use_api(ctx: u64, name: *const u8, len: u32, minor: u32, out_api: *mut u32) -> i32;
        pub fn api_call(run: u64, api: u32, entry: u32, input: *const u8, input_len: u32, output: *mut u8, output_cap: u32) -> i32;
    }
}
