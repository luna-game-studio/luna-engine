# Modules, plugins and hot-plug (`luna-app`, `luna-abi`)

Resolves the map ticket "Module and plugin contract with hot-plug". Evidence: `docs/research/hot-plug-modules.md`. Requirements R3.1–R3.4, R6.4, R7.

> **Paradigm (R11).** This document describes the module host as built. `docs/design/paradigm.md` makes every engine feature, gameplay feature and extension a module under one contract (ADR 0010): one manifest for every build (§10.1), caches and state blobs instead of "no state" (§3.3, ADR 0011), API tables (§10.3), grants and wasm limits (§10.4), the invoke boundary (§10.5), faults that suspend dependents (§10.6), Tickets R11-14, 15, 20, 21, 26. Built by R11-02: ABI 2 with an append-only description and one status table (§10.2, §15.3), described below. Built by R11-14: manifest v2 for static modules, resolution before load, faults from panics, suspension of dependents and state blobs (paradigm §10.1 and §10.6 "As built"), described below. Built by R11-20: API tables with a broker, typed facades and the 2.4 host functions (paradigm §10.3 "As built"), described below. Built by R11-26: sidecar manifests for hot modules, grants checked at the hot host boundary, wasm import groups, fuel and memory limits, faults of panicking static API providers (paradigm §10.4 "As built"), described below.

## Concepts

- **Module**: a unit of functionality with a manifest (`ModuleManifest`: `name`, semver `version`, `abi`, `build`, `determinism`, `requires` with semver ranges, `provides`, `uses`, `contract`, `grants`, `limits`, `docs`) and two lifecycle hooks, `load` and `unload`. In `load` it registers components, systems and capabilities through a `ModuleContext`. The context records everything as owned by the module. Every system belongs to a module: the App's schedule is reached only through `ModuleContext`.
- **Plugin**: a named list of modules, added and enabled/disabled as a unit.
- **Static Module**: a Rust type implementing `luna_app::Module`, compiled into the binary.
- **Hot Module**: a file loaded at runtime. It is a native `cdylib` (loaded with libloading) or a `.wasm` file (run in wasmi, on native and in the browser). Both speak the same C ABI from `luna-abi`.

## App

`App` owns the `World`, the `Schedule` (private: systems come from modules), the module manager and the capability catalog.

- `app.add_plugin(plugin)` / `app.add_module(module)` resolves the manifests (names, host ABI, required versions, used APIs, cycles) before any `load`, then registers and enables the modules in dependency order. A module may provide only the API tables its manifest's `provides` lists and get handles only to those its `uses` lists (`ModuleError::Denied`, status `DENIED`). A module whose manifest lists a `contract` fails to load (`ModuleError::Undeclared`) if `load` registers a component, channel or blob the contract does not list.
- `app.disable_module(name)` / `app.enable_module(name)` run `unload` / `load` on a static module. Disabling suspends the enabled modules that depend on it (state `Suspended`, unloaded in reverse dependency order); enabling it loads them again.
- `app.load_hot_module(path)` loads a native library, or a `.wasm` file, with the sidecar manifest `<stem>.toml` beside it (the stem without a `lib` prefix: `libfoo.so` and `foo.wasm` read `foo.toml`), and returns the manifest's name. The sidecar is resolved like a static manifest before any of the module's code loads. Without one the module is named after the stem, at version `0.0.0`, with no requirements, APIs or grants. `app.load_hot_module_wasm(manifest, bytes)` loads wasm from memory with a `ModuleManifest` (`ModuleManifest::from_toml` parses the sidecar form). A module that fails to load is not registered.
- `app.unload_module(name)` unloads a module but keeps it registered; `app.reload_module(name)` unloads it and loads its file again (a fresh shadow copy natively), so new code is picked up.
- A module whose code fails while running (a static system or capability handler that panics, a failing hot module, an access violation in debug builds) is unloaded after the current `update` or `invoke` and reported as `ModuleState::Faulted`; its remaining systems in that frame are skipped and the frame finishes. Its dependents are suspended. `enable_module` / `reload_module` try again and resume them.
- `ModuleContext::singleton()` is the module's singleton entity. `luna_app::set_state_blob(world, module, blob, bytes)` in `unload` and `luna_app::state_blob(world, module, blob)` in `load` let a module continue exactly; caches live in the module instance and its systems.
- `app.update()` calls `Module::begin_frame` on every enabled module (a wasm module gets its fuel again), runs the schedule once, then the invoke boundary: the capability invocations systems queued with `luna_app::invoke_async` during the frame, in order, with results posted to the `luna-app::InvokeResult` channel for the next frame (`paradigm.md` §10.5). `app.invoke(capability_id, json)` runs a capability now; call it between frames.

## Module capabilities

Every App has `luna.core`, the core (listed with state `core`), which cannot be disabled. It registers the `ecs.*` capabilities (see `ecs.md`) and these:

| Id | Effects | Args | Returns |
|---|---|---|---|
| `module.list` | read-only | — | `modules`, in dependency order: the manifest as JSON, plugin, state (`enabled`, `disabled`, `faulted`, `suspended`; `core` for `luna.core`, listed without a manifest), and the systems and capabilities each owns (none while unloaded) |
| `module.disable` | mutating | `name` | `name`, `state`; suspends enabled modules that depend on it; disabling a disabled module does nothing |
| `module.enable` | mutating | `name` | `name`, `state`; fails if a dependency is not enabled; resumes the modules suspended for want of it |
| `module.load_hot` | mutating | `path` (`.so`/`.dll`/`.dylib` or `.wasm`) | `name` (file stem without `lib`), `state` |
| `module.reload` | mutating | `name` | `name`, `state`; disables and re-enables, a hot module picks up the new code from its file and keeps its World data |

## What unload does

Unloading removes **code-bound registrations** owned by the module: its systems and its capabilities. Then `unload` runs, and for hot modules the library is closed or the wasm instance dropped.

**Data stays.** Entities, components and component registrations remain in the World. This is what makes reload keep state, and why other modules that read those components keep working. Component names are stable, so the reloaded module re-binds to the same `ComponentId`s. A hot module that registers a component it owns (named `<module>::*`) with a different layout migrates every row by field name (`World::migrate_component`; `docs/design/ecs.md` "Snapshots and layout migration"); any other module registering a different layout fails with `CONFLICT` and stays unloaded with an error. Other modules are not affected.

Dependencies: disabling or unloading a module first suspends the enabled modules that depend on it; they load again when it is enabled. Disabling a plugin disables its modules in reverse dependency order.

## Rules for module authors

1. Components are POD (`component!` in Rust; a JSON layout descriptor through the C ABI). No pointers, `String`, `Vec`, `Box` or references inside components.
2. All persistent state lives in the World (components, singleton entities, blobs). A module keeps only caches it can rebuild in `load`, plus optional state blobs on its singleton.
3. Modules talk to each other only through World data and capabilities, never through function pointers or shared memory.
4. Never keep a host pointer (chunk column, string) after the call that provided it returns.
5. No threads, no thread-locals with destructors, no global loggers. Parallelism comes from the engine calling `run_chunk` on worker threads.
6. A hot module never unwinds across the ABI. The SDK catches panics and returns an error status. The host then marks the module **faulted** and unloads it.
7. Every module registers at least one capability describing what it does (R6.4). The `luna_app::testing::check_capabilities` helper validates them in each module's tests.

## The C ABI (`luna-abi`, ABI version 2)

Everything that crosses is integers, `(ptr, len)` byte/UTF-8 ranges, and JSON text. No structs by value or by pointer. The same signatures therefore work as native function pointers and as wasm imports/exports, where pointers are offsets into the module's memory and the host copies.

Module exports (native symbol name = wasm export name):

| Export | Signature | Purpose |
|---|---|---|
| `luna_module_abi` | `() -> u32` | must return 2 |
| `luna_module_load` | `(host: *const LunaHostV2, ctx: u64) -> i32` | register everything through host calls with `ctx` (`host` is null on wasm; use imports) |
| `luna_module_unload` | `() -> i32` | last call before the code goes away |
| `luna_module_run_chunk` | `(system: u32, run: u64, len: u32, entities: *const u64, columns: *const *mut u8, column_count: u32) -> i32` | process one chunk of the system's query |
| `luna_module_invoke` | `(capability: u32, run: u64, args: *const u8, args_len: u32) -> i32` | run a capability; the result goes through `set_result` |
| `luna_module_api_call` | `(api: u32, entry: u32, run: u64, input: *const u8, input_len: u32, output: *mut u8, output_cap: u32) -> i32` | optional: serve entry `entry` of the API table provided with id `api`; `output_cap` is the entry's output size. The SDK copies the input first and writes the output last, so host calls during the entry may reuse the alloc buffer |
| `luna_module_alloc` | `(size: u32, align: u32) -> *mut u8` | wasm only: buffer the host copies chunk data and invoke arguments into. The SDK returns one reused scratch buffer, valid until the next `alloc`, so the host allocates one region per call |

Host functions (`LunaHostV2` table natively; imports module `luna_host_v2` on wasm). The table starts with `size: u32`, the host's `size_of::<LunaHostV2>()`, so functions can be appended later.

- **Description.** `crates/luna-abi/abi.json` describes every host function (surface `host`) and every C function (surface `capi`, see `c-api.md`): name, parameters as C types (`uint64_t run`, `const uint8_t* json`, out pointers), result, thread class (`load`, `exclusive`, `chunk`, `any`), `since` (ABI minor) and optionally `deprecated`; plus the status table with each code's JSON-RPC mapping. ABI 2.0 is the baseline: its entries have `since: 0`. ABI 2.1 adds `singleton`, `symbol_intern` and `symbol_name` and the C functions `luna_singleton_get`, `luna_symbol_intern` and `luna_symbol_name` (`since: 1`). ABI 2.3 adds the chunk-class reads `read_component`, `read_blob`, `read_events` and `find_singleton` and `mark_changed` (`since: 3`), and deprecates `get`, `blob_get` and `events_read`, which stay valid in `invoke` only; the SDK calls the 2.3 functions. ABI 2.4 adds the API table functions `provide_api`, `use_api` and `api_call` and the C function `luna_api_call` (`since: 4`). ABI 2.5 adds only C functions (`since: 5`; `c-api.md`).
- **Append-only.** `abi.lock.json` is the last released description. `tests/abi_append_only.rs` fails when an entry is removed or changed (only `deprecated` may be added), when a new entry's `since` is not a new minor, when host functions are not appended at the end of the table, or when a status changes. It checks every API table description (`crates/*/api/<name>.json` against `<name>.lock.json`) the same way, every entry counting as appended to the table.
- **Generated and checked.** `src/host.rs` (the `LunaHostV2` table and the wasm import list) is generated from `abi.json`; `tests/generated.rs` fails when it is stale and `LUNA_UPDATE_ABI=1 cargo test -p luna-abi --test generated` rewrites it. The native host's `static HOST: LunaHostV2` must name every field to compile; a `luna-app` unit test instantiates a wasm module importing every described host function with its signature against the host's linker; the `luna-capi` `header` tests compare `luna.h` with the `capi` entries.
- **Status table** (`luna_abi::status`, the same for C, `CapError` and agents; `tests/status.rs` checks they agree): `0` ok, `-1` `INVALID` (bad argument), `-2` `NOT_FOUND`, `-3` `WRONG_PHASE` (the function is not valid in this call), `-4` `DENIED`, `-5` `CONFLICT` (e.g. a layout mismatch), `-6` `LIMIT`, `-7` `FAILED`, `-8` `PANIC` (the module panicked). Functions that return a size return it as a non-negative value.
- **ABI 1** modules are rejected with `built for hot module ABI 1, the engine speaks 2`: natively from `luna_module_abi`, on wasm already from the `luna_host_v1` imports, before linking.

| Function | Valid during | Purpose |
|---|---|---|
| `log(level, ptr, len)` | always | log a UTF-8 message |
| `register_component(ctx, json_ptr, json_len, out_id: *mut u32)` | load | layout descriptor `{name,size,align,fields:[{name,offset,kind,count}],default,flags}`; `default` (field values) and `flags` (`output`, `managed`, `transient`, `rollback`) are optional; registering a name again with the same layout keeps the first default and flags |
| `register_system(ctx, json_ptr, json_len, system: u32)` | load | the system's `SystemDesc`: `{name, stage, labels, before, after, terms:[{access:"entity"|"read"|"write"|"write_marked", component}], with, without, changed, reads, writes, blob_reads, blob_writes, sends, reads_events, parallel}`; every key but `name` is optional (`stage` defaults to `update`); components and blobs are names, channels their record's name; unknown names are `INVALID` (blob names are registered); writing an output component the module did not create, or a managed one, is `DENIED` (see "Declared access") |
| `register_capability(ctx, json_ptr, json_len, capability: u32)` | load | the capability descriptor JSON |
| `spawn(run, ids: *const u32, data: *const u8, count) ` | run_chunk / invoke | deferred spawn; `data` is the components' bytes back to back in `ids` order |
| `despawn(run, entity)` | run_chunk / invoke | deferred |
| `insert(run, entity, component, ptr, len)` | run_chunk / invoke | deferred |
| `remove(run, entity, component)` | run_chunk / invoke | deferred |
| `get(run, entity, component, dst, len)` | invoke | copy a component out (exclusive World access); deprecated in 2.3 for `read_component` |
| `component_id(run, name_ptr, name_len, out_id)` | invoke / load | look a component up by name |
| `set_result(run, json_ptr, json_len)` | invoke | the capability's JSON result |
| `query(run, json_ptr, json_len, system: u32)` | invoke | run the query `{terms, with, without}` now and call `luna_module_run_chunk(system, ..)` per chunk, one after another. Each chunk gets its own `run` handle; its commands join the invoke's |
| `register_channel(ctx, json_ptr, json_len, out_id)` | load | event channel `{record: <layout descriptor>, capacity, payload_bytes}`; the same record returns the existing id |
| `channel_id(run, name_ptr, name_len, out_id)` | invoke / load | look a channel up by its record's name |
| `events_send(run, channel, record_ptr, record_len, payload_ptr, payload_len)` | run_chunk / invoke | deferred; a parallel system's events land in chunk order |
| `events_read(run, channel, since: u64, dst, cap, out_next: *mut u64) -> i32` | invoke | returns the packed size of the events from `since` on (from the oldest kept if older ones were dropped); copies them and writes the next sequence number only if they fit in `cap`. Each event: `seq: u64`, `record_len: u32`, `payload_len: u32`, record, payload, zeros to a multiple of 8 (`luna_abi::pack_events`); deprecated in 2.3 for `read_events` |
| `blob_id(run, name_ptr, name_len, out_id)` | invoke / load | register or find a blob name |
| `blob_get(run, entity, blob, dst, cap) -> i32` | invoke | returns the blob's length and copies it if it fits in `cap`; `NOT_FOUND` if the entity holds none; deprecated in 2.3 for `read_blob` |
| `blob_set(run, entity, blob, ptr, len)` | run_chunk / invoke | deferred |
| `singleton(run, name_ptr, name_len, out_entity: *mut u64)` | invoke / load | the singleton entity named `name`, created now if there is none (2.1) |
| `symbol_intern(run, name_ptr, name_len, out_id)` | invoke / load | the symbol id of `name`, interned now if new (2.1) |
| `symbol_name(run, symbol, dst, cap) -> i32` | invoke / load | returns the name's length and copies it if it fits in `cap`; `NOT_FOUND` for an unknown id (2.1) |
| `attach(run, child, parent, before)`, `detach(run, entity)` | run_chunk / invoke | deferred hierarchy edits (2.2) |
| `read_component(run, entity, component, dst, len)` | run_chunk / invoke | copy a component of any entity out; in a chunk only a declared read (2.3) |
| `read_blob(run, entity, blob, dst, cap) -> i32` | run_chunk / invoke | as `blob_get`; in a chunk only a declared blob (2.3) |
| `read_events(run, channel, since, dst, cap, out_next) -> i32` | run_chunk / invoke | as `events_read` with a 32-byte header per event: `seq: u64`, `step: u64` (the fixed step it was sent in), `record_len: u32`, `payload_len: u32`, `flags: u32` (bit 0 resimulating), 4 zero bytes (`luna_abi::pack_read_events`); in a chunk only a channel in `reads_events` (2.3) |
| `find_singleton(run, name_ptr, name_len, out_entity)` | run_chunk / invoke / load | the singleton entity named `name`; `NOT_FOUND` if there is none, never creates one (2.3) |
| `mark_changed(run, row)` | run_chunk | marks `row` of the chunk written in the query's `write_marked` terms; `INVALID` outside the chunk (2.3) |
| `provide_api(ctx, json_ptr, json_len, api: u32)` | load | provides the API table described by the JSON; the host calls `luna_module_api_call(api, ..)` for its entries; `INVALID` for a bad description, `DENIED` for a table the manifest's `provides` does not list, `CONFLICT` if an enabled module provides the name (2.4) |
| `use_api(ctx, name_ptr, name_len, minor, out_api: *mut u32)` | load | a handle to the enabled provider of `name` at `minor` (or the minor the manifest lists, if later) or later; `DENIED` for an API the manifest's `uses` does not list, `NOT_FOUND` without a provider. A manifest that uses an API it provides is a dependency cycle (2.4) |
| `api_call(run, api, entry, input, input_len, output, output_cap)` | run_chunk / invoke | calls an entry: `input_len` exactly and `output_cap` at least the entry's sizes (`INVALID`); in a chunk only `chunk` and `any` entries (`WRONG_PHASE`); returns the provider's status (2.4) |

`ctx` and `run` handles are host addresses of the call's state. On wasm the host only accepts the handle of the call in progress, so a module cannot forge one.

Statuses: a negative `run_chunk` status, a caught panic or a wasm trap faults the module. A capability's negative status becomes the `CapError` of the same kind (`INVALID` is `CapError::InvalidArgs`, reaching agents as −32602; the text passed to `set_result` becomes the message) and does not fault the module; only `PANIC` or a trap does, as `CapError::Panic`. A failing `load` is a load error. Commands of a failed call are dropped.

**Declared access.** A hot system is an ordinary declared system: the debug access guard checks it like a Rust one, and `schedule.list` shows its declaration. At registration the host builds the system's layout table once: every registered component's size, every channel's record size and payload bound, and what the declaration lets the chunks do with each. A chunk may write (`insert`, `remove`, `spawn`) the components of write terms and `writes`; read (`read_component`) the components of read terms, `reads` and `writes`, singleton components included, but never one its query writes, since other rows of it may be written on another thread meanwhile; set and read the blobs of `blob_writes` (and read those of `blob_reads`); send to `sends` and read `reads_events`. Anything else is `DENIED` in every build, which the SDK passes back as an error and so faults the module; ids registered after the system are `NOT_FOUND`. Chunks of an invoke-time `query` may touch everything except reading the query's written components. A system declaring a write (a write term or `writes`) to a managed component, or to an output component the module's own registration did not create, fails registration with `DENIED`, and so does the load. The components a hot module created are remembered across reloads.

In a parallel system natively, the host collects the query's chunks and cuts them into parts of at most 4096 rows. With 32,768 rows or more (the threshold of `for_each_auto`) and more than one thread the parts run on rayon's pool, otherwise one after another on the calling thread. Each part gets its own `run` handle with its own command buffer and mark bytes. Rows marked for `write_marked` terms are stamped after all parts ran, in chunk order, and buffers are applied in chunk order after that, so the results do not depend on the switch or the thread count. On wasm the host copies the chunk's columns into module memory (`luna_module_alloc`), calls `run_chunk`, and copies written columns back (`write_marked` columns whole; only marked rows are stamped). wasm modules run chunks one at a time.

Native libraries load from a shadow copy `<temp>/luna-hot-<pid>/<stem>-<n>.<ext>`, deleted when the library closes, so the original can be rebuilt while loaded and the OS loader never hands back a cached image. wasm modules run in wasmi (features `stable` and `auto-dispatch`; tail-call dispatch overflows the stack in debug builds).

**Manifest.** A hot module's manifest is its sidecar `<stem>.toml`, the TOML form of `ModuleManifest` (`name`, `version`, `abi`, `determinism`, `[[requires]]`, `[provides]`, `[uses]`, `[contract]`, `[grants]`, `[limits]`, `docs`; unknown keys are an error; `build` is set by the host from the file). `abi = "2.4"` needs the host's major and at most its minor (`luna_abi::ABI_MINOR`, generated from `abi.json`), else `ModuleError::Abi`. The sidecar is read when the module is registered; a reload loads new code under the same manifest. `crates/luna-example-hot-counter/counter.toml` is an example.

**Grants.** A component belongs to the module whose load registered it first (`module.list` shows that as the module's data); a channel likewise. A hot module may write a component another module owns only if its `grants.world_write` names that owner, and send to another module's channel only if `grants.send` names the channel. It never writes a managed component, or an output component its own registration did not create. The host checks this at three points, in every build: `register_system` refuses a declaration whose write terms, `writes` or `sends` break it (`DENIED`, and the load fails); `insert`, `remove`, `spawn` and `events_send` in an invoke or an exclusive API call are `DENIED` (the capability fails with `CapError::Denied` and a message naming the component, without faulting); an invoke-time `query` with a write term on such a component is `DENIED`, and its chunks may not write or send there either. Chunks are already limited to their declaration. What other modules own is taken when the module loads. A `chunk`-class API entry served by a hot module may read only components its module created (`DENIED` otherwise), because the calling chunk may be writing any other column on another thread. Components an owner lists in its manifest's `contract.gpu` (the renderer's `GpuBuffer`, `GpuTexture`, `GpuReadback` and `RenderPass`) are open to a module granted `gpu = true` as if `world_write` named the owner. Blob writes are not checked against owners, and the `invoke`, `modules` and `io_*` grants guard host functions that do not exist yet. Static modules are not checked: their Rust systems write the World directly.

**wasm limits.** A wasm module runs with wasmi fuel metering: it gets `limits.fuel_per_frame` (default 200,000,000, about one unit per instruction) when it is instantiated, before its `load`, at every frame start and before each capability call; API calls and systems spend the frame's fuel. Its linear memory is capped at `limits.memory_mb` (default 64) through `StoreLimits`, which traps a `memory.grow` past it; a module whose initial memory exceeds it fails to load. Calls are limited by wasmi's default stack limits (1000 nested calls, 1 MB of values). Running out of fuel, memory or stack is status `LIMIT`: a system faults its module and the frame goes on, a capability returns `CapError::Limit` and faults the module, an API call returns `LIMIT` to its caller and faults the provider. Only the host functions of the module's grants are linked: `use_api` and `api_call` need an API in the manifest's `uses`, and a wasm module importing them without one fails to load. Native modules are trusted code and have no limits.

## Rust SDK for hot modules

`luna-abi` contains the `#[repr(C)] LunaHostV2` table, the status table, and the `luna_module!` macro, which generates the exports from a Rust type implementing `luna_abi::HotModule`. A `Host` handle wraps the native table or the wasm imports, so the same module source builds as `cdylib` for native and for `wasm32-unknown-unknown`.

`HotModule` has no `self`: `load(host)`, `unload()`, `run_chunk(system, chunk)` and `invoke(capability, host, args)`. `Chunk` hands out the entity ids and typed column slices. `component_json`, `System`, `Query` and `Capability` build the descriptor JSON without serde. `Host::singleton`, `Host::intern` and `Host::symbol_name` wrap the 2.1 functions. `System` holds every field of the declaration (`..Default::default()` for the rest), `Term::WriteMarked` and `Query::changed` are the 2.3 query terms, `component_json_flags` adds flags. `Host::get`, `Host::blob` and `Host::read_events` call the 2.3 reads, so they work in chunks too (`Event` carries `step` and `resimulating`); `Host::find_singleton` and `Chunk::mark_changed` wrap the rest. `crates/luna-example-hot-counter` is a complete example (its `counter.singleton.get` and `counter.symbol.get` read a singleton by name and intern symbols; its fixed-stage `counter.mirror` reads the `counter.input` singleton's `counter::Gain`, another entity's counter, `counter::Stepped` events and a blob inside its chunks and marks only the rows whose value changed, and `counter.changes` counts them through a `changed` filter; feature `v2` changes its behavior, `wide` its component layout, `undeclared` leaves the gain out of the mirror's reads, `step_api` takes each increment from the `counter.step.v1` API, `runaway` loops forever in every chunk; `counter.gain.set` writes the gain from an invoke; `counter.toml` is its manifest; the `luna-app` hot-module tests build and load these variants).
