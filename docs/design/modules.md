# Modules, plugins and hot-plug (`luna-app`, `luna-abi`)

Resolves the map ticket "Module and plugin contract with hot-plug". Evidence: `docs/research/hot-plug-modules.md`. Requirements R3.1–R3.4, R6.4, R7.

> **Paradigm (R11).** This document describes the module host as built. `docs/design/paradigm.md` makes every engine feature, gameplay feature and extension a module under one contract (ADR 0010): one manifest for every build (§10.1), caches and state blobs instead of "no state" (§3.3, ADR 0011), API tables (§10.3), grants and wasm limits (§10.4), the invoke boundary (§10.5), faults that suspend dependents (§10.6), ABI 2 with an append-only description and one status table (§10.2, §15.3). Tickets R11-02, 14, 15, 20, 21, 26.

## Concepts

- **Module**: a unit of functionality with a manifest (`name`, `version`, `dependencies`) and two lifecycle hooks, `load` and `unload`. In `load` it registers components, systems and capabilities through a `ModuleContext`. The context records everything as owned by the module.
- **Plugin**: a named list of modules, added and enabled/disabled as a unit.
- **Static Module**: a Rust type implementing `luna_app::Module`, compiled into the binary.
- **Hot Module**: a file loaded at runtime. It is a native `cdylib` (loaded with libloading) or a `.wasm` file (run in wasmi, on native and in the browser). Both speak the same C ABI from `luna-abi`.

## App

`App` owns the `World`, the `Schedule`, the module manager and the capability catalog.

- `app.add_plugin(plugin)` / `app.add_module(module)` registers and enables modules in dependency order.
- `app.disable_module(name)` / `app.enable_module(name)` run `unload` / `load` on a static module.
- `app.load_hot_module(path)` loads a native library, or a `.wasm` file, and returns the module name (the file stem without a `lib` prefix). `app.load_hot_module_wasm(name, bytes)` loads wasm from memory. A module that fails to load is not registered.
- `app.unload_module(name)` unloads a module but keeps it registered; `app.reload_module(name)` unloads it and loads its file again (a fresh shadow copy natively), so new code is picked up.
- A module whose code fails while running is unloaded after the current `update` or `invoke` and reported as `ModuleState::Faulted`. Its dependents stay enabled. `enable_module` / `reload_module` try again.
- `app.update()` runs the schedule once; `app.invoke(capability_id, json)` runs a capability.

## Module capabilities

Every App has the static module `luna.core`, which cannot be disabled. It registers the `ecs.*` capabilities (see `ecs.md`) and these:

| Id | Effects | Args | Returns |
|---|---|---|---|
| `module.list` | read-only | — | `modules`, in dependency order: version, dependencies, plugin, state, and the systems and capabilities each owns (none while disabled) |
| `module.disable` | mutating | `name` | `name`, `state`; fails while an enabled module depends on it; disabling a disabled module does nothing |
| `module.enable` | mutating | `name` | `name`, `state`; fails if a dependency is not enabled |
| `module.load_hot` | mutating | `path` (`.so`/`.dll`/`.dylib` or `.wasm`) | `name` (file stem without `lib`), `state` |
| `module.reload` | mutating | `name` | `name`, `state`; disables and re-enables, a hot module picks up the new code from its file and keeps its World data |

## What unload does

Unloading removes **code-bound registrations** owned by the module: its systems and its capabilities. Then `unload` runs, and for hot modules the library is closed or the wasm instance dropped.

**Data stays.** Entities, components and component registrations remain in the World. This is what makes reload keep state, and why other modules that read those components keep working. Component names are stable, so the reloaded module re-binds to the same `ComponentId`s. A reload that registers a name with a different layout fails, and the module stays unloaded with an error. Other modules are not affected.

Dependencies: a module cannot be disabled or unloaded while an enabled module depends on it (`ModuleError::HasDependents`). Disabling a plugin disables its modules in reverse dependency order.

## Rules for module authors

1. Components are POD (`component!` in Rust; a JSON layout descriptor through the C ABI). No pointers, `String`, `Vec`, `Box` or references inside components.
2. All persistent state lives in the World (components, resources). Module statics may only hold caches rebuilt in `load`.
3. Modules talk to each other only through World data and capabilities, never through function pointers or shared memory.
4. Never keep a host pointer (chunk column, string) after the call that provided it returns.
5. No threads, no thread-locals with destructors, no global loggers. Parallelism comes from the engine calling `run_chunk` on worker threads.
6. A hot module never unwinds across the ABI. The SDK catches panics and returns an error status. The host then marks the module **faulted** and unloads it.
7. Every module registers at least one capability describing what it does (R6.4). The `luna_app::testing::check_capabilities` helper validates them in each module's tests.

## The C ABI (`luna-abi`, ABI version 1)

Everything that crosses is integers, `(ptr, len)` byte/UTF-8 ranges, and JSON text. No structs by value or by pointer. The same signatures therefore work as native function pointers and as wasm imports/exports, where pointers are offsets into the module's memory and the host copies.

Module exports (native symbol name = wasm export name):

| Export | Signature | Purpose |
|---|---|---|
| `luna_module_abi` | `() -> u32` | must return 1 |
| `luna_module_load` | `(host: *const LunaHostV1, ctx: u64) -> i32` | register everything through host calls with `ctx` (`host` is null on wasm; use imports) |
| `luna_module_unload` | `() -> i32` | last call before the code goes away |
| `luna_module_run_chunk` | `(system: u32, run: u64, len: u32, entities: *const u64, columns: *const *mut u8, column_count: u32) -> i32` | process one chunk of the system's query |
| `luna_module_invoke` | `(capability: u32, run: u64, args: *const u8, args_len: u32) -> i32` | run a capability; the result goes through `set_result` |
| `luna_module_alloc` | `(size: u32, align: u32) -> *mut u8` | wasm only: buffer the host copies chunk data and invoke arguments into. The SDK returns one reused scratch buffer, valid until the next `alloc`, so the host allocates one region per call |

Host functions (`LunaHostV1` table natively; imports module `luna_host_v1` on wasm). The table starts with `size: u32`, the host's `size_of::<LunaHostV1>()`, so functions can be appended later. Status `0` is ok, negative is an error: `-1` failed, `-2` invalid arguments, `-3` not found, `-4` wrong phase (the function is not valid in this call), `-5` the module panicked.

| Function | Valid during | Purpose |
|---|---|---|
| `log(level, ptr, len)` | always | log a UTF-8 message |
| `register_component(ctx, json_ptr, json_len, out_id: *mut u32)` | load | layout descriptor `{name,size,align,fields:[{name,offset,kind,count}]}` |
| `register_system(ctx, json_ptr, json_len, system: u32)` | load | `{name, stage, terms:[{access:"entity"|"read"|"write", component}], with, without, parallel}`; `component` is a name |
| `register_capability(ctx, json_ptr, json_len, capability: u32)` | load | the capability descriptor JSON |
| `spawn(run, ids: *const u32, data: *const u8, count) ` | run_chunk / invoke | deferred spawn; `data` is the components' bytes back to back in `ids` order |
| `despawn(run, entity)` | run_chunk / invoke | deferred |
| `insert(run, entity, component, ptr, len)` | run_chunk / invoke | deferred |
| `remove(run, entity, component)` | run_chunk / invoke | deferred |
| `get(run, entity, component, dst, len)` | invoke | copy a component out (exclusive World access) |
| `component_id(run, name_ptr, name_len, out_id)` | invoke / load | look a component up by name |
| `set_result(run, json_ptr, json_len)` | invoke | the capability's JSON result |
| `query(run, json_ptr, json_len, system: u32)` | invoke | run the query `{terms, with, without}` now and call `luna_module_run_chunk(system, ..)` per chunk, one after another. Each chunk gets its own `run` handle; its commands join the invoke's |
| `register_channel(ctx, json_ptr, json_len, out_id)` | load | event channel `{record: <layout descriptor>, capacity, payload_bytes}`; the same record returns the existing id |
| `channel_id(run, name_ptr, name_len, out_id)` | invoke / load | look a channel up by its record's name |
| `events_send(run, channel, record_ptr, record_len, payload_ptr, payload_len)` | run_chunk / invoke | deferred; a parallel system's events land in chunk order |
| `events_read(run, channel, since: u64, dst, cap, out_next: *mut u64) -> i32` | invoke | returns the packed size of the events from `since` on (from the oldest kept if older ones were dropped); copies them and writes the next sequence number only if they fit in `cap`. Each event: `seq: u64`, `record_len: u32`, `payload_len: u32`, record, payload, zeros to a multiple of 8 (`luna_abi::unpack_events`) |
| `blob_id(run, name_ptr, name_len, out_id)` | invoke / load | register or find a blob name |
| `blob_get(run, entity, blob, dst, cap) -> i32` | invoke | returns the blob's length and copies it if it fits in `cap`; `-3` if the entity holds none |
| `blob_set(run, entity, blob, ptr, len)` | run_chunk / invoke | deferred |

`ctx` and `run` handles are host addresses of the call's state. On wasm the host only accepts the handle of the call in progress, so a module cannot forge one.

Statuses: a negative `run_chunk` status, a caught panic or a wasm trap faults the module. A capability returning `-2` is an invalid-arguments error and any other negative status a failed capability (the text passed to `set_result` becomes the message); neither faults the module, only `-5` or a trap does. A failing `load` is a load error. Commands of a failed call are dropped.

In a parallel system natively, the host collects the query's chunks, cuts them into parts of at most 4096 rows and runs them on rayon's pool. Each part gets its own `run` handle with its own command buffer. Buffers are applied in chunk order after the system finishes. On wasm the host copies the chunk's columns into module memory (`luna_module_alloc`), calls `run_chunk`, and copies written columns back. wasm modules run chunks one at a time.

Native libraries load from a shadow copy `<temp>/luna-hot-<pid>/<stem>-<n>.<ext>`, deleted when the library closes, so the original can be rebuilt while loaded and the OS loader never hands back a cached image. wasm modules run in wasmi (features `stable` and `auto-dispatch`; tail-call dispatch overflows the stack in debug builds).

Manifest: the module name comes from the file name (or the caller for wasm bytes); hot modules have no dependencies yet. A sidecar `module.toml` with `name` and `dependencies` is not implemented.

## Rust SDK for hot modules

`luna-abi` contains the `#[repr(C)] LunaHostV1` table, status codes, and the `luna_module!` macro, which generates the exports from a Rust type implementing `luna_abi::HotModule`. A `Host` handle wraps the native table or the wasm imports, so the same module source builds as `cdylib` for native and for `wasm32-unknown-unknown`.

`HotModule` has no `self`: `load(host)`, `unload()`, `run_chunk(system, chunk)` and `invoke(capability, host, args)`. `Chunk` hands out the entity ids and typed column slices. `component_json`, `System`, `Query` and `Capability` build the descriptor JSON without serde. `crates/luna-example-hot-counter` is a complete example (feature `v2` changes its behavior, `wide` its component layout; the `luna-app` hot-module tests build and load both variants).
