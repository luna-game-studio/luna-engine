# Hot-pluggable modules: loading, unloading and reloading code at runtime

Research for issue #3. Serves requirements R3.1–R3.4 (modules, hot plug, authoring rules, plugins), R2.4 (components cross ABI boundaries), R1.2 (native + wasm32) and R7 (C ABI) in `docs/requirements.md`.

Question: how can a Rust engine load, unload and reload code at runtime on native and in the browser? What rules make unloading safe? How do other engines define a plugin contract? What is a minimal C ABI module interface that works for both native dylibs and wasm?

Notes: researched 2026-11-05. "Derived" marks a conclusion drawn from the cited facts rather than stated by a source.

---

## 1. Native loading options

### 1.1 `cdylib` + C ABI via `libloading`

- `--crate-type=cdylib` produces "a dynamic system library ... used when compiling a dynamic library to be loaded from another language" (https://doc.rust-lang.org/reference/linkage.html). A cdylib links its own copy of std. The same page says Rust code built against a different instance of the Rust runtime is treated as foreign code, so only the C ABI is a safe contract.
- Loading runs code: "When a library is loaded, initialisation routines contained within it are executed", and the caller must also ensure that "execution of the termination routines ... is safe" (https://docs.rs/libloading/latest/libloading/struct.Library.html).
  - Derived: reading module metadata by loading the binary already executes module code. A sidecar manifest avoids that.
- `Library::close` "might be a no-op, depending on the flags", and errors during drop are ignored, so data structures can leak (same page). Unloading is best effort.
- `Symbol<'lib, T>` "is a safeguard against using dynamically loaded symbols after a `Library` is unloaded". `into_raw` "relinquishes all the lifetime guarantees" (https://docs.rs/libloading/latest/libloading/struct.Symbol.html).
  - Derived: every function pointer the host keeps is an un-tracked `into_raw`. The host must keep its own owner table and purge it before closing the library.

### 1.2 `abi_stable`

- Built for Rust-to-Rust plugins. A `RootModule` is a struct of function pointers and statics. Prefix types let modules and vtables gain fields at the end in minor versions. "Types are recursively checked when the dynamic library is loaded, before any function can be called" (https://github.com/rodrimati1992/abi_stable_crates).
- Unloading is an explicit non-goal, "extremely unlikely to be added". Each `0.y.0` of abi_stable defines an incompatible ABI, and the crate "assumes that dynamic libraries come from a benign source" (same README).
- Conclusion: its load-time layout check and prefix-type versioning are good ideas to copy, but it cannot provide R3.2 (unload/reload).

### 1.3 `stabby`

- `#[stabby::stabby]` makes structs `#[repr(C)]` and generates ABI-stable vtables for traits (super-traits are not included). `#[stabby::export(canaries)]` exports canary symbols such as the rustc version and opt level. `StabbyLibrary` adds `libloading` getters that "fail if the canaries are absent" and check type reports before calls. The docs say nothing about unloading (https://docs.rs/stabby/latest/stabby/).
- Conclusion: it is a richer Rust-to-Rust ABI, but it is still Rust-shaped (trait objects with vtables in module memory), and those are exactly what must not outlive an unload. Bevy pointed users to it when deprecating dynamic plugins (§4.2).

### 1.4 `hot-lib-reloader`

- Developer live-coding tool. The reloadable code is a `dylib` crate. A file watcher sees each rebuild and loads it from a shadow copy named `{lib_name}-hot-{load_counter}`. Observers (`wait_for_about_to_reload` / `wait_for_reload`) let the app serialize state before a reload and restore it after. The recommended pattern is to keep state in the executable and pass it in (https://docs.rs/hot-lib-reloader/latest/hot_lib_reloader/).
- Documented caveats (same page):
  - Changing a signature "likely" crashes.
  - Struct/enum layouts shared with the executable "cannot be freely changed".
  - Generics can't be found because `no_mangle` doesn't support them.
  - Global state, including state hidden in dependencies, must be re-initialised after a reload.
  - `TypeId`s change after a reload, which breaks ECS-style crates.
  - `tracing` crashes with "Attempted to register a DefaultCallsite that already exists!".
  - macOS requires codesigning.
- Conclusion: its caveat list is effectively the rule set a module system has to enforce (§3).

### 1.5 Rust `dylib` + `prefer-dynamic` (the Fyrox / old Bevy approach)

- Both the engine and the game are Rust `dylib`s that share one dynamically linked std (`-C prefer-dynamic=yes`). Fyrox does this to avoid a duplicated std (https://fyrox-book.github.io/beginning/hot_reloading.html). The Rust reference notes the compiler's goal "that a library never appears more than once in any artifact" (https://doc.rust-lang.org/reference/linkage.html).
- This passes Rust types (trait objects, `Vec`, etc.) across the boundary. It only works when the exact same compiler and the exact same engine binary are used, which is Bevy's documented safety precondition (§4.2). That rules it out for the C ABI goals in R7.

| Option | Unload | Boundary | Fits luna? |
|---|---|---|---|
| cdylib + C ABI + libloading | best effort (§3) | C types only | **Yes**, the base layer |
| abi_stable | not supported | Rust types, checked | No (no unload) |
| stabby | not addressed | Rust types + vtables | No for the boundary; borrow its canary idea |
| hot-lib-reloader | yes (dev tool) | Rust ABI, same compiler | Reference for dev workflow only |
| Rust dylib + prefer-dynamic | fragile | full Rust ABI | No |

---

## 2. Browser options

### 2.1 Separately compiled wasm modules instantiated from JS (one instance per module)

- Each module is its own `.wasm`, instantiated with an import object. By default it gets its own linear memory. Memories can be shared by passing a `WebAssembly.Memory` as an import, and `shared: true` makes the buffer a `SharedArrayBuffer`. `grow` "Detaches the previous `buffer`", and the API offers no shrink (https://developer.mozilla.org/en-US/docs/WebAssembly/Reference/JavaScript_interface/Memory).
- Unloading means dropping every JS reference to the instance and letting the GC reclaim it.
  - Derived: with separate memories, unloading is fully isolated, with no TLS or allocator hazards.
- A trap surfaces in JS as `WebAssembly.RuntimeError` (https://developer.mozilla.org/en-US/docs/WebAssembly/Reference/JavaScript_interface/RuntimeError). `wasm32-unknown-unknown` compiles with `-Cpanic=abort` by default, and unwinding needs nightly + `-Zbuild-std`. On that target, `std::thread::spawn` panics and the global allocator is `dlmalloc` (https://doc.rust-lang.org/rustc/platform-support/wasm32-unknown-unknown.html).
  - Derived: a module panic becomes a catchable trap in JS. The host can drop that instance and keep running, which matches R3.2's "engine and other modules unaffected".
- Cost:
  - The module can't dereference host memory. All World data must be copied into and out of the module's memory through host calls.
  - Each call into a module runs on whichever thread owns that instance.
  - Derived: R2.3-style parallel chunking of a hot module's system would need one instance per worker. Defer this.

### 2.2 WebAssembly dynamic linking (Emscripten side modules)

- `dylink.0` section, shared `env.memory` and `__indirect_function_table`, `__memory_base`/`__table_base`, GOT via imported globals. "This ABI is still a work in progress. There is no stable ABI yet." Emscripten (`SIDE_MODULE`, `dlopen`) is the main implementer (https://github.com/WebAssembly/tool-conventions/blob/main/DynamicLinking.md).
- Godot's web export loads GDExtensions only with "Extensions Support" enabled, needs extensions "specifically compiled for the web platform", and needs cross-origin isolation headers like threads do (https://docs.godotengine.org/en/stable/tutorials/export/exporting_for_web.html).
- Derived: one shared memory brings back every native unload hazard (memory regions can't be returned, and function-table slots stay live). It also ties luna to the Emscripten target and an unstable ABI. Not recommended.

### 2.3 A wasm runtime inside the engine

- `wasmi` is "an efficient and lightweight WebAssembly interpreter". It supports `no_std`, "Loosely mirrors the Wasmtime API", and does not yet support threads or exception handling (https://github.com/wasmi-labs/wasmi).
  - Derived: it can be compiled into the engine's own wasm, so the same embedding works on native and web, with full control over fuel and limits.
  - Cost: interpreter speed on top of the browser's JIT.
- Option for sandboxed mods/scripts later (R7.2). Not the primary path for engine modules, because §2.1 gets the browser's JIT for free.

---

## 3. What makes unload/reload safe

| Hazard | Evidence | Rule it implies |
|---|---|---|
| Code/data addresses outlive the library: fn pointers, vtables, `&'static str`, statics | `Symbol` lifetime exists to prevent use after unload; `into_raw` drops that guarantee (libloading Symbol docs). Fyrox warns trait-object vtable pointers "can be invalidated on unload" (Fyrox book). The Machinery: callers that cache function pointers "will keep calling the old methods" (api_registry.h, §4.1). | Nothing the host or other modules keep may point into module code or rodata. The host keeps fn pointers only in an owner-keyed registry purged before `close`. Strings are copied or interned by the host. |
| `TypeId` | Layout, hash and ordering are unstable between releases (https://doc.rust-lang.org/std/any/struct.TypeId.html). It changes across reloads (hot-lib-reloader docs). | Component/resource/system identity is a declared stable name. The host assigns runtime ids. |
| Type layout changes | Shared struct layouts "cannot be freely changed" (hot-lib-reloader). abi_stable checks layouts at load. | Components cross as POD with an explicit layout descriptor. The host compares descriptors on reload and migrates or rejects. |
| Thread-local destructors | "When dynamically unloading a Rust `cdylib`, pending TLS destructors may run during the unload or may be leaked" (https://doc.rust-lang.org/std/thread/struct.LocalKey.html). Open rust-lang/rust#88737: a wrong `__dso_handle` gives a use-after-free when a thread exits after `dlclose`, and macOS "implicitly leaks any dlclose'd DSO that contains a thread-local destructor" (https://github.com/rust-lang/rust/issues/88737). | Modules must not use `thread_local!` with `Drop` types on engine threads. The host treats `dlclose` as best effort, never as a correctness step. |
| Threads | Derived from the TLS row and the Symbol lifetime: a thread still running module code after `close` executes unmapped memory. | Modules spawn no threads. They use the engine's job system (R1.3) and finish all work before unload returns. |
| Allocator | Each cdylib carries its own std (§1.1). wasm modules each have their own `dlmalloc` in their own memory (§2.1). | Memory is freed by whoever allocated it. Host-owned data (component bytes, strings, blobs) is allocated through the host API. Nothing heap-owned crosses as ownership. |
| Panics across FFI | Since 1.81 a panic escaping `extern "C"` aborts the process; `"C-unwind"` is the opt-in (https://blog.rust-lang.org/2024/09/05/Rust-1.81.0/). Mixing panic strategies can be UB (Rust reference, "Prohibited linkage and unwinding"). | Every export catches panics (`std::panic::catch_unwind`, which only catches unwinding panics: https://doc.rust-lang.org/std/panic/fn.catch_unwind.html) and returns an error code. Native modules build with `panic=unwind` so this works. On wasm a panic traps and the host drops the instance. |
| Global state, incl. dependencies | Must be re-initialised after reload. `tracing` registers global callsites and crashes (hot-lib-reloader). The Machinery: "Use of static variables in DLLs can be problematic", so `static_variable()` keeps data "in permanent memory" (api_registry.h, §4.1). | Rust statics hold only caches rebuilt in `load`. Real state lives in the World or the saved state blob. No global subscribers or loggers; use the host log API. |
| Loaded file is locked / cached | hot-lib-reloader loads a counter-suffixed shadow copy. macOS needs codesigning. | The host copies `module.dll/.so/.dylib` to `<name>-<n>.<ext>` before loading. |
| Initialisers run on load | libloading `Library::new` safety text. | Read metadata from a sidecar manifest. The binary's first call is a no-side-effect ABI version query. |

---

## 4. How other engines define a plugin contract

### 4.1 The Machinery (C, api registry)

- APIs are C structs of function pointers, registered by unique name in a central `api_registry` ("C has a standard ABI (in practice) and C++ doesn't"). Only the interface layer must be C (Niklas Gray, https://gamedeveloper.com/programming/little-machines-working-together-part-1-).
- The 2017 design: plugins export `load_xxx(reg, bool reload)` / `unload_xxx(reg, bool reload)`. Unique names let a plugin link statically or dynamically. On hot reload the manager calls `load` on the new DLL first, then `unload` on the old one, and the flag lets them hand over state. Hot-reload support is optional per plugin (https://gamedeveloper.com/programming/little-machines-working-together-part-2-).
- Later SDK header `api_registry.h` (copy at https://pastebin.com/NF6RjVaN; field list confirmed by bindings at https://docs.rs/tm-sys/2020.11.4/tm_sys/ffi/struct.tm_api_registry_api.html):
  - Single export: `TM_DLL_EXPORT void tm_load_plugin(struct tm_api_registry_api *reg, bool load)`.
  - Semver per API: `tm_get_api(reg, tm_my_api)` expands to `reg->get("tm_my_api", tm_my_api_version)`.
  - `get(name)` "is guaranteed to always return the same pointer". On hot reload the function pointers in that registry-owned struct "will be overwritten, but this is transparent to users", except that callers who cached them keep calling old code.
  - `tm_get_api` before the provider loads returns an empty struct with NULL functions, because there is no load order.
  - `static_variable(id, size, file, line)` provides reload-surviving state.
- Takeaway: the host owns the memory that function tables live in, so dependents hold stable host pointers and never module pointers.

### 4.2 Bevy dynamic plugins (deprecated 0.14, removed 0.15)

- Contract (v0.13.2 source):
  - `pub type CreatePlugin = unsafe fn() -> *mut dyn Plugin;`, a Rust ABI trait object (https://github.com/bevyengine/bevy/blob/v0.13.2/crates/bevy_app/src/plugin.rs).
  - Safety requires the plugin to be "linked against the exact same libbevy.so as this program".
  - `load_plugin` calls `std::mem::forget(lib)` so the library is never unloaded (https://github.com/bevyengine/bevy/blob/v0.13.2/crates/bevy_dynamic_plugin/src/loader.rs).
- Deprecation PR: "The current implementation for dynamic plugins is unsound", "too much of a footgun", unmaintained, and "a misleading and unsafe rabbit hole for new users". It suggests `stabby` for a stable ABI instead (https://github.com/bevyengine/bevy/pull/13080). Removed in #14534. The migration guide gives no deeper reason (https://bevy.org/learn/migration-guides/0-13-to-0-14/).
- Takeaway: passing Rust trait objects plus the whole engine's Rust types through a dylib has no safety story, and it never supported unloading.

### 4.3 Fyrox code hot reloading

- Engine (`fyrox_dylib`) and game (`game_dylib`) are Rust dylibs with `-C prefer-dynamic=yes`.
- Before unload, plugin-owned entities such as scripts are serialized to a memory blob (via the `Visit` trait) and restored after reload. The engine uses reflection to find and remove objects belonging to the plugin's assembly, "to avoid dangling references". Non-serializable things are restored by a dedicated callback.
- Experimental, using "wildly unsafe functionality which could result in memory corruption" (https://fyrox-book.github.io/beginning/hot_reloading.html).
- Takeaway: serialize what the module owns, have the host purge everything tagged with the module's ownership, and reconstruct after reload. That is the right shape even with a C ABI.

### 4.4 Unreal Engine modules

- A module is a class derived from `IModuleInterface`, registered with `IMPLEMENT_MODULE`.
- Dependencies are declared in `<Module>.Build.cs` (`Public/PrivateDependencyModuleNames`). `.uproject`/`.uplugin` entries carry a `LoadingPhase`, and order within one phase is not deterministic (https://dev.epicgames.com/documentation/en-us/unreal-engine/unreal-engine-modules).
- Lifecycle callbacks (https://dev.epicgames.com/documentation/en-us/unreal-engine/API/Runtime/Core/IModuleInterface):
  - Startup runs on engine start, legacy hot reload and `FModuleManager` loads, but not during Live Coding.
  - PostLoad and PreUnload run around legacy hot reload / reload.
  - Shutdown runs on engine shutdown, unload and reload.
- Live Coding (Live++) patches binaries in the running process. Large changes "behave unpredictably" without Object Reinstancing. Code holding pointers to reinstanced objects must update them via `ReloadReinstancingCompleteDelegate`. Not available on consoles or mobile (https://dev.epicgames.com/documentation/en-us/unreal-engine/using-live-coding-to-recompile-unreal-engine-applications-at-runtime).
- Takeaway: the declarative manifest (deps, phase) is separate from code, and reload has explicit pre/post hooks. Unreal itself has moved developer iteration to binary patching, not module reload.

### 4.5 Godot GDExtension

- C entry point `GDExtensionBool init(GDExtensionInterfaceGetProcAddress p_get_proc_address, GDExtensionClassLibraryPtr p_library, GDExtensionInitialization *r_initialization)`. Its name is the `entry_symbol` in the `.gdextension` file.
- The extension fills `minimum_initialization_level` (CORE/SERVERS/SCENE/EDITOR) plus `initialize`/`deinitialize` callbacks, which are "called multiple times for each initialization level".
- Every host function is fetched by name: `p_get_proc_address("get_godot_version")` (https://github.com/godotengine/godot/blob/master/core/extension/gdextension_interface.json, `GDExtensionInitializationFunction`). Extensions at CORE/SERVERS level "need editor or game restart to take effect" (same file, `GDExtensionInitialization`).
- Reload:
  - Only in editor builds (`#ifdef TOOLS_ENABLED`), when `[configuration] reloadable = true` (https://github.com/godotengine/godot/blob/master/core/extension/gdextension_library_loader.cpp).
  - `prepare_reload` saves every instance's `PROPERTY_USAGE_STORAGE` properties that differ from defaults.
  - Instances temporarily degrade to their native parent class.
  - After reload the state is restored and `NOTIFICATION_EXTENSION_RELOADED` is sent.
  - A class can't change its parent class during reload. Classes without `recreate_instance_func` disable reloading (https://github.com/godotengine/godot/blob/master/core/extension/gdextension.cpp).
- Takeaway: name-based host function lookup is the versioning mechanism. Reload goes through reflected, storage-marked properties, so the host serializes the state, not the extension. Low init levels are not hot-pluggable.

---

## 5. A minimal C ABI module interface for native and wasm

Two platform facts shape the design (derived from §2.1):

1. A wasm module cannot call a host function pointer passed in a struct. Host functions reach it as named imports.
2. A pointer in wasm is an offset into the module's own memory.

So the contract is a set of named functions, which is Godot's `get_proc_address` idea. Native delivers them as a versioned table (The Machinery style). Wasm delivers them as imports in a versioned namespace. All data crosses as `(ptr, len)` in the caller's memory and is copied by the callee.

```c
/* luna_module.h, generated from Rust with cbindgen (R7.1). ABI v1. */
#define LUNA_MODULE_ABI 1
typedef int32_t LunaStatus;               /* 0 = ok, <0 = error; never unwinds */
typedef struct { const uint8_t *ptr; uint32_t len; } LunaBytes;  /* borrowed for the call only */

/* --- Exports every module provides (native symbol == wasm export name) --- */
uint32_t   luna_module_abi(void);                         /* pure; called first */
LunaStatus luna_module_load(const struct LunaHostV1 *host, /* NULL on wasm: use imports */
                            uint64_t module_id, LunaBytes saved_state /* len 0 on cold load */);
LunaStatus luna_module_save_state(void);                  /* writes via host->state_write */
LunaStatus luna_module_unload(void);
LunaStatus luna_module_run_system(uint32_t local_system_index, uint64_t run_ctx);
uint8_t   *luna_module_alloc(uint32_t size, uint32_t align); /* wasm: host copies into module memory */
void       luna_module_free(uint8_t *p, uint32_t size, uint32_t align);

/* --- Host API v1 (native: struct of fn pointers; wasm: imports "luna_host_v1"."<field>") --- */
struct LunaHostV1 {
  uint32_t abi, struct_size;                              /* prefix-extensible (abi_stable idea) */
  void       (*log)(uint32_t level, LunaBytes msg);
  /* registration: everything is owned by module_id and purged by the host on unload */
  LunaStatus (*register_component)(LunaBytes name, LunaBytes layout_desc, uint32_t *out_id);
  LunaStatus (*register_resource)(LunaBytes name, LunaBytes layout_desc, uint32_t *out_id);
  LunaStatus (*register_system)(LunaBytes name, LunaBytes query_desc, uint32_t local_index,
                                uint32_t *out_id);
  LunaStatus (*register_mcp_tool)(LunaBytes name, LunaBytes json_schema, uint32_t local_index);
  /* world access, valid only inside run_system(run_ctx) */
  LunaStatus (*spawn)(uint64_t run_ctx, uint64_t *out_entity);
  LunaStatus (*despawn)(uint64_t run_ctx, uint64_t entity);   /* deferred commands */
  LunaStatus (*insert)(uint64_t run_ctx, uint64_t entity, uint32_t comp, LunaBytes data);
  LunaStatus (*remove)(uint64_t run_ctx, uint64_t entity, uint32_t comp);
  LunaStatus (*resource_read)(uint64_t run_ctx, uint32_t res, uint8_t *dst, uint32_t len);
  LunaStatus (*resource_write)(uint64_t run_ctx, uint32_t res, LunaBytes src);
  /* chunked query: native returns column pointers into archetype storage (zero copy);
     wasm host copies columns into luna_module_alloc'd buffers and writes back
     columns the query declared as write when the chunk is released */
  LunaStatus (*query_next_chunk)(uint64_t run_ctx, struct LunaChunk *out);  /* 0 rows = end */
  LunaStatus (*state_write)(LunaBytes blob);              /* only during save_state */
};
```

- **Manifest**: a sidecar `luna.module`, like Godot's `.gdextension` and Unreal's `.uplugin`. It holds:
  - `name`, `version` (semver), `abi = 1`
  - `dependencies = [{name, version_req}]`
  - `reloadable = true|false`
  - per-target binary paths (`linux-x86_64`, `windows-x86_64`, `macos-aarch64`, `wasm32`)

  The host resolves load order and dependency versions without executing module code.
- **Layout descriptor** (`layout_desc`): size, align, and a field list `{name, offset, scalar kind, count}`. Scalar kinds are u8–u64, i8–i64, f32, f64, bool8, entity, handle. This one descriptor serves R2.4 reflection, R7.2 scripting, and reload migration (copy fields by name when the layout changed).
- **Lifecycle** (host side):
  1. read manifest
  2. resolve deps
  3. shadow-copy and open
  4. check `luna_module_abi() == 1`
  5. `load`
  6. … `run_system` …
  7. `save_state` → `unload`
  8. host purges everything owned by `module_id`
  9. close library (native) or drop the instance (wasm)

  Reload is steps 7–9, then 3–5 with the saved blob, and then the host re-binds systems and components by name. The order is unload-then-load, the reverse of The Machinery, because ECS registrations are keyed by name and must not collide.

---

## 6. Recommendations for luna-engine

**Module contract**
1. A Module is a crate built two ways:
   - as an `rlib` registered statically, the default for shipping builds and for core
   - as a `cdylib` (native) / `wasm32-unknown-unknown` cdylib (web) for hot plugging

   The same `luna_module_*` entry points serve both paths, the way The Machinery's unique load names allow static or dynamic linking. Module authors never write these exports by hand: a `luna-module-sdk` crate generates them, plus the `catch_unwind` wrappers and the native/wasm host-call shim.
2. Identity is the manifest `name` + semver. Components, resources, systems and MCP tools are identified by declared stable strings, never `TypeId` or `type_name`. The host maps names to runtime ids each load.
3. Lifecycle hooks are exactly `abi`, `load(saved_state)`, `save_state`, `unload` and `run_system`. A Plugin (R3.4) is a manifest listing modules, enabled and disabled as a unit.

**Host API table**

4. A single versioned table, `LunaHostV1` (§5), that is prefix-extensible (`struct_size`). New functions are appended in minor versions, and breaking changes create `LunaHostV2` alongside. On wasm the same functions are imports under `luna_host_v1`.
5. v1 deliberately has **no module-to-module function calls**. Modules communicate only through World data (components, resources, events stored as components). This removes the hardest reload hazard: cached function pointers into other modules (The Machinery caveat, Fyrox's dangling vtables). If inter-module APIs are needed later, use The Machinery's model: host-owned, stable slots keyed by `(name, major)` whose contents the host rewrites on reload.
6. The host tracks ownership by `module_id` for every registration and every entity/component created through the API. Unload purges these automatically, so a buggy module cannot leave dangling callbacks (the Fyrox/Godot approach).

**Rules module authors must follow** (enforced by the SDK where possible and listed in the authoring guide)

7. Components and resources that cross the boundary are `#[repr(C)] + Copy` POD built from the descriptor's scalar kinds.
   - No references, `Box`, `Vec`, `String`, `&'static str`, fn pointers or `dyn`.
   - Variable-size data lives in host-owned blobs referenced by handle.
8. All persistent state lives in the World or is written in `save_state`. Rust statics may only hold caches rebuilt in `load`.
9. Never keep a host pointer past the call that provided it. Chunk column pointers are valid only during `run_system`.
10. Spawn no threads and use no `thread_local!` with `Drop` types. Use the engine's job system. Don't install global loggers or tracing subscribers; use `host.log`.
11. Never transfer heap ownership across the boundary. Every export returns `LunaStatus` and never unwinds. Native module builds use `panic=unwind` so the SDK can turn a panic into an error. The host then marks the module Faulted and unloads it.
12. If a component's layout changes between reloads, it is migrated by field name. If that is impossible, the reload is refused and the old module stays loaded.

**Native vs web loading strategy**

13. Native:
    - `cdylib` + C ABI + `libloading`, with shadow copies `<name>-<n>.<ext>`.
    - Optional stabby-style canary: the manifest records the `luna-module-sdk` version, which the host checks.
    - `dlclose` is best effort. Correctness never depends on the code being unmapped (TLS leaks on macOS, rust#88737). A small per-reload leak is acceptable in development.
    - Don't use `abi_stable`/`stabby`/Rust `dylib` at the engine boundary: they either can't unload or need a Rust-shaped ABI that conflicts with R7.
14. Web:
    - The core engine is one wasm module. Each hot module is a separate `.wasm` with its own linear memory, instantiated from JS with `luna_host_v1` imports that forward into the engine.
    - Unloading drops the instance. A trap (`WebAssembly.RuntimeError`) unloads only that module.
    - World data is copied in and out per chunk.
    - Hot modules' systems run single-threaded on web in v1; per-worker instances come later.
    - Do not use Emscripten dynamic linking (unstable ABI, shared memory, no reclamation). Keep `wasmi`-in-engine as a later option for sandboxed mods (R7.2) that need one runtime on both targets.

**Core vs hot-pluggable**

15. Core is statically linked and never unloaded:
    - platform layer (R1.3)
    - ECS storage, World and scheduler (R2)
    - module manager + host API
    - RHI + backends and RenderGraph core (R4/R5)
    - asset IO
    - MCP server core + doc query (R6)

    These own threads, GPU resources and allocators, and their types are the host API's vocabulary. Like Godot's CORE/SERVERS levels, they need a restart to change.
16. Hot-pluggable:
    - gameplay modules
    - editor and debug tools
    - per-module MCP tools (registered through the host API and removed on unload, R6.4)

    Render features join later, once RenderGraph passes can be described as data. On native, `reloadable` defaults to true for these. In shipping builds they are linked statically unless the product needs runtime plug-in.

**Follow-up tickets this implies**: the layout descriptor format (shared with R2.4/R7.2); the `luna-module-sdk` macro design; a native spike that loads, reloads and unloads a cdylib 1000 times under ASan; a web spike measuring per-chunk copy cost for a 10k-entity query.
