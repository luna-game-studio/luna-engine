# Modules, plugins and hot-plug (`luna-app`, `luna-abi`)

Resolves the map ticket "Module and plugin contract with hot-plug". Evidence: `docs/research/hot-plug-modules.md`. Requirements R3.1–R3.4, R6.4, R7.

## Concepts

- **Module**: a unit of functionality with a manifest (`name`, `version`, `dependencies`) and two lifecycle hooks, `load` and `unload`. In `load` it registers components, systems and capabilities through a `ModuleContext`. The context records everything as owned by the module.
- **Plugin**: a named list of modules, added and enabled/disabled as a unit.
- **Static Module**: a Rust type implementing `luna_app::Module`, compiled into the binary.
- **Hot Module**: a file loaded at runtime. It is a native `cdylib` (loaded with libloading) or a `.wasm` file (run in wasmi, on native and in the browser). Both speak the same C ABI from `luna-abi`.

## App

`App` owns the `World`, the `Schedule`, the module manager and the capability catalog.

- `app.add_plugin(plugin)` / `app.add_module(module)` registers and enables modules in dependency order.
- `app.disable_module(name)` / `app.enable_module(name)` run `unload` / `load` on a static module.
- `app.load_hot_module(path)`, `app.unload_module(name)`, `app.reload_module(name)` handle hot modules.
- `app.update()` runs the schedule once; `app.invoke(capability_id, json)` runs a capability.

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
| `luna_module_alloc` | `(size: u32, align: u32) -> *mut u8` | wasm only: buffer the host copies chunk data into |

Host functions (`LunaHostV1` table natively; imports module `luna_host_v1` on wasm). Status `0` is ok, negative is an error.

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

In a parallel system natively, each chunk gets its own `run` handle with its own command buffer. Buffers are applied in chunk order after the system finishes. On wasm the host copies the chunk's columns into module memory (`luna_module_alloc`), calls `run_chunk`, and copies written columns back. wasm modules run chunks one at a time.

Manifest: native and wasm hot modules carry the manifest as the capability-free descriptor returned at load (`register_*` calls), plus the module name and dependencies passed to `load_hot_module` by the caller or a sidecar `module.toml`. v1 reads only `name` and `dependencies` from the sidecar.

## Rust SDK for hot modules

`luna-abi` contains the `#[repr(C)] LunaHostV1` table, status codes, and the `luna_module!` macro, which generates the exports from a Rust type implementing `luna_abi::HotModule`. A `Host` handle wraps the native table or the wasm imports, so the same module source builds as `cdylib` for native and for `wasm32-unknown-unknown`.
