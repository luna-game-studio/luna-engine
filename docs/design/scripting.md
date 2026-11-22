# Scripting: `luna.script` and TypeScript script modules

> **Current backend and compiler policy (ADR 0057).** V8 runs native JavaScript, including restricted modules and debug eval. The browser runs trusted web modules and synchronous debug eval. Games can link module libraries with eligible functions compiled to Rust into the binary or load them as native shared libraries. [ADR 0057](../adr/0057-extract-luna-js-and-restore-native-v8.md)

Resolves the design ticket of map #166 (#175). Requirements R12.0–R12.4 and, through them, R1.2, R3, R6, R7 and R11.1a. Evidence: [scripting research](../research/scripting.md) (RES §n; §8 is the recommendation, §9 the sketch this document starts from) and the measurements of §11 (harness `research/scripting-bench/`, `scripts/design_run.sh`, summarised by `scripts/design_report.py`). Written against the as-built [paradigm](paradigm.md), [modules](modules.md), ADR 0022 and ABI 2.5 (`crates/luna-abi/abi.json`). Decision record: [ADR 0023](../adr/0023-native-modules-are-shared-libraries-and-scripts-are-the-cross-platform-extension-path.md). Implementation slices: [scripting-slices/](scripting-slices/) (S1–S12, §13).

> **Compiled scripts (ADR 0042–0044).** [`compiled-scripts.md`](compiled-scripts.md) adds a second form of every script module: its TypeScript compiled to Rust per function at build time, linked into one crate with any Rust the module holds, and run beside the interpreter, which keeps running registration code and whatever did not compile. V8 is removed: natively trusted modules run on QuickJS-NG and their compiled functions from the module's library. In development, `luna.script` watches files and rebuilds the library on save. The sections this changes say so where they stand; slices T1–T9 build it.
>
> **`luna-js` (ADR 0050–0052, 0054).** [`js-engine.md`](js-engine.md) replaces QuickJS-NG and V8 with `luna-js`, luna's own JavaScript engine in Rust modeled on official QuickJS, conforming to ECMAScript 2025 and ECMA-402. Natively it runs every interpreted script; on the web it runs sandboxed modules and `script.eval` in the engine's wasm module, while trusted modules keep the browser's engine. V8 left in that design's first slice (E0); QuickJS-NG leaves at the switch (Q2). Its limits replace QuickJS-NG's (fuel charged by long built-ins too, memory counted as an accounted size, a stack counted in slots, each equal natively and in wasm32), and a typed tier compiles what the compiler types at load in place of compile on save. Where this document says QuickJS-NG, read `luna-js` from the switch on; the sections it changes most say so.
>
> **JavaScript only (ADR 0055).** [`js-syntax.md`](js-syntax.md): JavaScript is the language luna supports first. Script modules are `.js` files, parsed by `luna-js`'s own parser (`luna_js::syntax`); luna transforms no TypeScript and loads no `.ts` file. An author who writes TypeScript compiles it with a tool of their own, and luna composes that tool's source maps for positions; luna's TypeScript support is the declarations it generates (§5.7). `script.eval` takes JavaScript and its `lang` goes. Where this document says TypeScript for a script module's source, read JavaScript; the sections this changes say so where they stand.

**Scope.** luna has three ways to add a module (ADR 0023):

| Path | Where | What |
|---|---|---|
| shared library | native | a module crate built as a `cdylib` and loaded at runtime through the C ABI (`modules.md`), as today |
| linked source module | web | the same module crate compiled into the engine's wasm32 build as an rlib and registered at startup, without loading anything (§2.2, S12) |
| script module | everywhere | TypeScript loaded at runtime, trusted or sandboxed; on the web the only way to add code the build did not include |

wasm hot modules are removed (#176): the research's compiled-module recommendation (RES §4, §8.1: running `.wasm` hot modules on wasmtime or the browser's WebAssembly engine) is not part of this design, and nothing here relies on wasm hot modules. The script host runs third-party modules with grants and execution limits under the App's trust policy (§4.4). Debug eval has full host access when the App enables it (§8).

Where this document says "today", it describes the code at the commit of this design; "as built" sections are added by the slices.

## 0. The design in twelve points

1. **A script module is a full module.** TypeScript source with a sidecar manifest; it has a data contract, systems over declared queries, API tables it provides and uses, capabilities, grants, limits, faults and reload, under paradigm §2.3, and Rust, C, hot and script modules can depend on it (§1, §5).
2. **Three extension paths.** Native modules are shared libraries; on the web, source modules are linked into the engine's wasm build; scripts are the flexible path everywhere and, on the web, the only way to add code at runtime. wasm hot modules are removed; sandboxing is the script host's job (Scope, §2).
3. **`luna.script` is a static module, the script host.** It loads each script module as a child module (`App::add_module` of a `ScriptModule`, as `luna_module_begin` adds a C module) whose manifest requires `luna.script` and whose `build` is the new value `script` (§4).
4. **The host's checks are shared, not copied.** The hot and script hosts share declared-access and ownership checks. The script host additionally enforces grants for sandboxed modules (§4.5).
5. **Per-frame work is chunk callbacks over typed views.** `run(chunk)` once per chunk; `chunk.read(Transform)` returns a view whose accessors read the POD columns in place (§5.4).
6. **Three JS backends, chosen by target and trust.** Trusted script modules run on the browser's JS engine on the web and on V8 natively when the `v8` feature is on; sandboxed ones, `script.eval`, and every module on a build without V8 run on QuickJS-NG, natively and compiled into the web module, with deterministic fuel, a memory cap and a stack limit (§6). *Amended by ADR 0044, and built by slice E0 of `js-engine.md`:* V8 is gone; natively every interpreted module runs on QuickJS-NG, and a compiled module's typed functions run from its library (`compiled-scripts.md`). *Amended by ADR 0050 and ADR 0052:* `luna-js` takes QuickJS-NG's place natively and in the web module; trusted modules on the web keep the browser's engine (`js-engine.md` §15).
7. **TypeScript is transformed by oxc.** It is the smaller and faster of the two Rust transformers in the web module (§11.1); source maps carry error positions back to the TypeScript. *Superseded by ADR 0055:* luna reads JavaScript only; TypeScript is compiled by the author's tool, and its source maps carry positions back.
8. **Determinism.** Script globals that read time, randomness or the collector are removed. Arithmetic, `Math.sqrt`, `Math.fround` and typed-array rounding agree bit for bit across engines and targets; the transcendental `Math` functions do not, even between QuickJS-NG natively and QuickJS-NG in the web module (§11.3), so a `platform` script module gets `luna.math`, which computes them from basic arithmetic (§6.6).
9. **Reload keeps state in the Registry.** Module-level variables are a cache rebuilt by `load`; reload drops the contexts, transforms and evaluates the new source, runs `load`, and migrates changed layouts by field name (§7).
10. **Agents script the engine.** `script.eval` runs JavaScript with full host access. `script.describe` returns TypeScript declarations for a module, API table or component (§8).
11. **The module's shape is statically analysable.** Contracts, system descriptors, API tables and capabilities are literal declarations, and callbacks touch data only through typed views and wrappers, so a later tool could translate a typed subset of a script module into a Rust source module (§5.10). *Realized by ADR 0042* as compiled functions of the same module, not a separate Rust module (`compiled-scripts.md`).
12. **Every rule has a check.** Module tests run every script module on QuickJS-NG, on V8 when built, and in the browser smoke; `platform` modules compare snapshot hashes across backends; parallel systems compare 1 and 8 threads (§9). *Amended by ADR 0042 and 0044:* module tests run each module interpreted and compiled with equal snapshot hashes, events and faults (`compiled-scripts.md` §11).

## 1. Script concepts are paradigm concepts

Every script-facing concept is an existing paradigm concept seen from TypeScript. The table is the complete list; anything not in it is not part of the script API.

| In a script | Paradigm concept | Host ABI function with the same semantics |
|---|---|---|
| the script module (`turret.ts` + `luna.module`) | Module (§2.3) with a manifest (§10.1) | — (a `Module` the script host adds) |
| `component(name, fields, opts)` | Component with a descriptor, defaults and flags (§3.1, §10.7) | `register_component` |
| `channel(name, fields, opts)` | Event channel (§8) | `register_channel` |
| `blob(name)` | Blob name (ADR 0006) | `blob_id` |
| `singleton(name)`, `symbol(name)` | Singleton entity, Symbol (§5) | `singleton`, `find_singleton`, `symbol_intern`, `symbol_name` |
| `system({...})` and `run(chunk)` | System with a `SystemDesc`; chunk callback (§9.4) | `register_system`, `luna_module_run_chunk` |
| `chunk.read/write` and Registry methods | declared access, deferred commands (§9.4, §9.6) | the chunk-class host functions |
| `api.provide(name, impl)`, `api.use(table)` | API table (§10.3) | `provide_api`, `use_api`, `api_call` |
| `capability(desc, handler)` | Capability (§15) | `register_capability`, `luna_module_invoke` |
| `grants.*`, `limits.*` in the manifest | Grant, limits (§10.4) | checked by the host |
| an exception out of a callback | Fault (§10.6) | a `PANIC` status |
| `throw new luna.Status(...)` | a status code (§15.3) | the call's status |
| module-level variables | Module Cache (§3.3) | — |
| `script.eval` | a capability of `luna.script`, at the invoke boundary (§10.5) | an invoke scope |

The script API's functions mirror the host ABI's names, arguments and statuses (`abi.json`), so one documentation and one status table cover hot modules, C and scripts (ADR 0020).

New concepts, each with its reason:

- **Script host** (`luna.script`): the module that runs script modules. It is the paradigm §14 "script host" made concrete; nothing new beyond the name.
- **Contract module** (§5.6): the generated JavaScript module through which a script imports another module's components, channels and API tables. It exists because a script needs typed handles for data it does not register, and the descriptors live in the Registry, not in source.
- **Script realm** (§6.4): the separate global object script modules run in on the web, so the host can remove non-deterministic globals without touching the page's. It exists because the browser backend runs scripts on the page's own engine.
- **Replica** (§7.3): a second JS context of a script module on another worker thread, for its parallel systems. It exists because a JS context is single-threaded.
- `build = "script"`: a new value of the manifest's `build` property (paradigm §2.3), not a new kind of module; `restart` for it is "code reloads live", as for hot modules.
- `build = "linked"` (§2.2): a module written for the shared-library path whose code is linked into the binary; `restart` as for `static`. It exists because the web has no other way to run such a module.

## 2. The other two paths

### 2.1 Native: shared libraries

Native extension modules are `cdylib` hot modules speaking the C ABI (`modules.md`), unchanged. They run with the authority of trusted code. The host ABI gains no function for scripting: script modules do not speak the C ABI; `luna.script` calls `luna-app` and `luna-ecs` directly, as `luna-capi` does for C.

### 2.2 Web: source modules linked into the engine's wasm build

A browser cannot load a native library, and wasm hot modules are gone, so on the web every module whose source is available is compiled into the engine's wasm32 build and registered at startup (S12):

- **The same crate, an rlib.** A module crate written for the shared-library path (a `HotModule` with `luna_module!`, its manifest `luna.module`) builds as an rlib too. On wasm32 (and wherever its `linked` feature is on) `luna_module!` does not emit `#[no_mangle]` exports, which would collide between modules, but a `pub fn linked() -> luna_abi::LinkedModule`: the manifest text (`include_str!` of the sidecar), the module's docs, and a table of the same `luna_module_*` entry points as plain function pointers.
- **Registered in-process.** `App::add_linked_module(linked)` parses the manifest and registers the module through the hot host's code path for native libraries, with the host table passed as a pointer as it is natively: the same resolution, declared-access and ownership checks, faults and docs, and no `dlopen`. The manifest's `build` is `linked`: the code is in the binary, so, as for `static`, new code needs a rebuild; disabling and enabling work live.
- **Declared by the app.** An app lists the source modules of its web build in one place, its wasm entry: `luna::run_web(app, &[luna_example_hot_counter::linked(), …])`; the demo's list is in `examples/fps-and-replay/src/web.rs`. Natively the same list may be linked too (tests do, to run a module both ways).
- **Who owns what.** #176 removes wasm hot modules, keeps the in-process path of the native host intact and gives the hot examples the rlib form; S12 adds `add_linked_module`.

**As built (S12).** `luna_module!(M, manifest = "<stem>.luna", docs = ["docs/<file>.luna", …])` takes the sidecar and doc paths relative to the crate (a macro cannot list a directory) and always generates `linked()`; its `luna_module_*` functions are exported unmangled except on wasm32 and with the crate's feature `linked`, which every hot example crate declares. `luna_abi::LinkedModule { manifest, docs, entries }` holds the manifest text, the doc files keyed `crates/<crate>/<path>` like a static module's, and `ModuleEntries`, the `#[repr(C)]` table of entry points. The hot host's `HotModule` has a `Source`, a file or a `LinkedModule`; for a linked one `Library::linked` takes the table's pointers, so every host call, check and fault after that is the native path's. `App::add_linked_module` and `add_linked_modules` (in order, stopping at the first failure; a failed module is not registered), `Build::Linked`, `luna::run_web(app, &[LinkedModule])` (panics if a linked module fails to add: it is part of the build), and the demo's list in `examples/fps-and-replay/src/web.rs` (the counter and jump examples, which `browser_smoke.py` checks are listed and run). Where it differs from the plan: `module.list` shows a linked module's `docs` as its manifest writes it (`docs`), not the resolved directory a loaded one shows; `abi` is checked at resolution against the manifest only, since a linked module is built with the host; a linked module's statics are shared by every App in the process; on wasm32 a panic aborts the instance instead of faulting the module (no unwinding). Tests: `a_linked_module_registers_like_its_shared_library`, `the_hot_counter_behaves_the_same_linked_and_loaded` (events, blobs, singletons, symbols, hierarchy, chunk reads, layout migration, capabilities and docs checks), `a_linked_module_disables_enables_and_reloads_live_keeping_registry_data`, `a_panicking_linked_module_faults_and_suspends_its_dependents` (`luna-app/tests/hot.rs`), `a_static_module_calls_the_api_a_linked_module_provides`, `a_linked_module_with_an_ungranted_write_is_denied`, and `two_linked_modules_coexist_in_one_binary` (`luna-platform-module/tests/hot.rs`); the wasm32 check is the browser smoke.

## 3. Modules involved

| Module | Build | Role |
|---|---|---|
| `luna.script` (crate `luna-script`) | static | the script host: loads script modules, owns the JS backends, the TypeScript transformer, the `luna` runtime, contract modules, declarations, `script.*` capabilities |
| each script module | script | a child module added by `luna.script`; requires `luna.script` |
| `luna-app` | core | the hot host's checks made public (§4.5), `Build::Script`; `add_linked_module` and `Build::Linked` for the web path (§2.2) |

## 4. `luna.script`

### 4.1 The module

Crate `luna-script`, module `luna.script`, static, with QuickJS-NG always built and the feature `v8` (native, off by default, §11.2); the browser backend is compiled in on wasm32. Manifest: no requirements; data contract: the component `luna-script::ScriptSettings`. It registers:

| Registration | What |
|---|---|
| `luna-script::ScriptSettings { trust: u32, eval: u32 }` on the `luna.script` singleton | `trust`: `TRUST_OWN` (0, default: script modules are trusted, as a game's own scripts are) or `TRUST_NONE` (1: every script module is sandboxed, for Apps that load third-party script modules); `eval`: 0 off (default), 1 on (§8) |
| capability `script.load { path } -> { name }` | adds the script module whose manifest is `path` (a `luna.module` beside the entry file) at the invoke boundary |
| capability `script.eval` | §8.1 (`destructive`) |
| capability `script.describe` | §8.2 (`read-only`) |
| capability `script.list` | script modules with their backend, trust, entry file and the last error with its TypeScript position; with a module library, its form, build and how many functions run compiled, interpreted or stale (`compiled-scripts.md` §5.4) |

Rust: `luna_script::load(app, path) -> Result<String, ModuleError>` does what `script.load` does; a game adds its script modules at startup with it.

### 4.2 Adding a script module

`script.load` reads the manifest, sets `build = "script"` and adds a requirement on `luna.script` at its running version, and calls `App::add_module(ScriptModule { manifest, dir })`. The App resolves it like any module (names, versions, APIs, cycles) before any of its code runs, then `ScriptModule::load` reads and transforms the files, creates the module's JS context on its backend, evaluates the entry module and calls its `load()`, which registers everything through the `ModuleContext` the App handed in. So:

- disabling or faulting `luna.script` suspends every script module (paradigm §10.6), and they load again when it is back;
- `module.reload`, `module.disable`, `module.enable` and `module.list` work on script modules unchanged: reload is `unload` + `load`, and `ScriptModule::load` reads the files again;
- the registration path is the one C uses with `luna_module_begin_manifest` / `luna_module_end` (`App::add_module` of a module object that registers in its `load`); ADR 0022's consequence that `module_begin` / `module_end` join the host ABI is dropped, because no script host runs as a wasm module (ADR 0023).

### 4.3 A script module's files and manifest

```
mods/turret/
  luna.module        # the manifest, read before any code runs
  turret.ts          # the entry module: exports load (and optionally unload)
  aim.ts             # other files of the module, imported relatively
  api/game.turret.v1.lock.json   # the lock of the API table it declares, checked append-only
  docs/              # its docs, as for any hot module
  turret.test.ts     # its tests (§9)
```

The manifest is `ModuleManifest` in TOML, a `[module]` table ([`luna-files.md`](luna-files.md) §7), with `script` naming the entry file (`turret.ts`, or a `.js` file); `limits` applies when the module runs sandboxed. A module is one directory: imports are `luna`, contract modules (§5.6) and relative paths inside the directory; anything else is a load error, so modules meet only through data and API tables (paradigm rule 9).

### 4.4 Trust, grants and limits

The App chooses trust through `ScriptSettings.trust` when it adds a script module. Use
`TRUST_OWN` (0, the default) for the game's own scripts and `TRUST_NONE` (1) for
sandboxed modules. The setting applies to every script the App adds while it has that
value.

| | Trusted | Sandboxed |
|---|---|---|
| Grants | omitted | grants listed in the manifest |
| Checks | declared access and ownership | declared access, ownership and grants |
| Limits | game-managed frame budget | V8 per-call deadline, heap cap, stack limit and Registry name budget |
| Engine | native V8 or the browser's JavaScript engine | native V8 |

A sandboxed module's `limits.timeout_ms` defaults to 30,000 ms, and `limits.memory_mb`
defaults to 64 MiB. It may add up to 1 MiB of Registry names. A reached execution limit
faults the module with `LIMIT` while the frame finishes. The host clears `modules` and
`io_write` in its manifest. Debug eval uses its own execution limits (§8).

Sandboxed modules need `registry_write` for another module's inputs, `send` for another
module's channels and `invoke` for Capability areas. The host refuses sends to
`luna-app::InvokeRequest` during capability and exclusive API calls and in system
declarations. It also refuses `script.eval`. Every nested capability must be in the
granted areas of all sandboxed callers on the stack. A Capability alias uses the
canonical ID's area.

### 4.5 Shared host checks

Hot and script hosts use `ModuleContext::check_declaration` at registration and
`Boundary` for writes and sends in capabilities and exclusive API entries. The
checks reserve outputs for their owners and managed components for the Registry.
They also enforce the sandbox's grants when it applies. A sandbox refreshes its
view of other modules' registrations on each load. `SystemAccess::new` builds the
component, blob and channel access table from the declaration once per system.

Static systems register their declared access directly with the scheduler. The
Registry checks runtime access against system declarations in debug builds.

### 4.6 As built (S1)

`luna.script` runs JavaScript script modules on QuickJS-NG (rquickjs 0.14 with `disable-assertions`, `loader` and `parallel`), natively and in the wasm32 build.

- **`luna-app`.** `src/boundary.rs` holds the three checks, moved from the hot host unchanged: `ModuleContext::check_declaration(&desc, owned)` (`ModuleError::Denied`), `ModuleContext::boundary(owned) -> Boundary` with `write_denied` and `send_denied`, and `SystemAccess::new(registry, &desc)` with `component`, `channel`, `blob` and the bits `READ` and `WRITE` (the hot host's `Layouts`). The hot host calls them. `Build::Script`; `ModuleManifest::limits` (`Limits { fuel_per_frame, memory_mb }`, defaults 200,000,000 checkpoints and 64 MiB, `limits.*` in the manifest); `Module::begin_frame`, which `App::update` calls on every enabled module before the schedule; a script module's `docs` directory is read like a native one's. The core now registers `luna-ecs::Time` and `luna-ecs::FixedTime` (their entries moved to the core's docs), so a declared system can list them in `reads`.
- **The module.** Crate `luna-script` (features `contract` and default `module`), module `luna.script`: `ScriptSettings { trust, eval }` on its singleton (`TRUST_OWN` 0, `TRUST_NONE` 1), the blob `luna-script::scripts` on the same singleton (each script module's entry, backend, trust and last error, by module name), and the capabilities `script.load { path } -> { name, enabled }` and `script.list -> { scripts }`. `luna_script::load(app, path)` reads the sidecar; `luna_script::load_files(app, manifest, entry, files)` takes the manifest and every file as text, for the web build (its docs are not loaded). Both set `build = "script"`, add a requirement on `luna.script` at `^<its version>`, read `trust` when the module is added (a reload keeps it), and withhold `modules` and `io_write` from a sandboxed module. The `luna` facade re-exports the crate; the demo adds `luna.script` and loads `examples/counter` from its text in `run`, so the browser smoke runs it on QuickJS-NG in the engine's wasm (`check_script`). Since assets slice A9 the counter is `examples/fps-and-replay/assets/modules/counter/`, which the demo's project loads from its module directory (in the browser from the files the build carries).
- **`ScriptModule::load`.** A fresh `Runtime` and `Context` per load: stack limit 512 KiB always; when sandboxed, `memory_mb` and an interrupt handler that allows `fuel_per_frame / 10,000` interrupts per frame (refilled by `begin_frame` and before each capability call). The globals of §6.6 are replaced by getters that throw a `ReferenceError` naming the replacement (`Math.random` too). The `luna` runtime (`src/runtime/luna.js`) is evaluated first and takes the raw functions from a global it deletes; then the entry file is evaluated (registration allowed at top level and in `load()`, else `WRONG_PHASE`) and `load()` is called; promises are run to completion within the call, and one still pending is a fault. Imports are `luna` and relative paths that stay inside the module's directory.
- **Raw functions** (`src/raw.rs`) act on the call's scope (load, chunk or invoke) and return a value or a negative status, which the runtime throws as `luna.Status` with the host's reason: `register_component` (a component the module created migrates by field name on reload; another module's with a different layout is `CONFLICT`), `register_channel`, `blob_id`, `singleton` (created during load and in capabilities, found in a chunk), `symbol_intern`, `symbol_name`, `register_system`, `register_capability`, `read_component`, `spawn`, `insert`, `remove`, `despawn`, `attach`, `detach`, `set_blob`, `events_send`, `violation`, `log`, `error`. Commands go into `Registry::commands()` buffers (spawns get real ids at once), applied after the system's last chunk or when the capability returns.
- **Systems.** `system({...})` builds the JSON of `parse_system` (terms in the order read, write, writeMarked); the host adds `Time` and `FixedTime` to `reads` for `chunk.dt` and `chunk.step`, checks the declaration and builds its `SystemAccess`. A system runs its query's chunks serially through `for_each_chunk_raw`, cut into calls of at most 4,096 rows; each column, the entities and the marks are external `ArrayBuffer`s over the chunk (read terms and entities immutable), detached after the call. An access outside the declaration is `DENIED` and faults the module even if the script catches the thrown status.
- **Views.** Each view's accessors are closures over the bound typed arrays, not methods reading them from `this`: the gate system runs 1.7 times faster that way. `entity` fields read and write two `u32`s, `bool` one `u8`; `u64`/`i64` are `BigInt`. A view of a read term throws `DENIED` from its setters; a kept view throws once its call returned. `chunk.get(e, C)` and `cx.get(e, C)` return a plain object of the fields (or `undefined` when the entity has none), not a reused one-row view.
- **Capabilities.** `capability(desc, handler)` accepts the descriptor fields of `CapabilityDesc` and `args` in the short form (every key required). The handler gets `cx = { registry: { get }, commands, send }`; writes and sends are checked by the `Boundary`; the returned value is the JSON result.
- **Faults.** An exception out of `run` or a capability (other than a `luna.Status` from a capability) faults the module with `PANIC: <name>: <message>` and the stack (`main.js:6:34`); a sandboxed module out of fuel, memory or stack faults with `LIMIT`; a load error leaves the module registered and disabled. `script.list` shows the last error.
- **Tests** (`crates/luna-script/tests/`): the issue's list, plus `the_script_host_keeps_the_module_contract`, `the_example_counter_counts_scales_and_sends`, `a_load_error_names_the_file_and_line`, `an_undeclared_command_is_denied_and_faults`, `a_script_module_needs_the_script_host` and `imports_reach_only_luna_and_the_modules_own_files`.
- **Where it differs.** The example module is `example.counter_js` with capability area `counter_js`, since the web build links the hot counter, whose area is `counter`. The gate is 50 ms, not 25 ms (§9). `chunk.get` (an S3 item) is built because the example's fixed system reads its singleton. `Boundary` takes the module's created components as an argument (`boundary(owned)`), since the context does not know them. Systems declared `parallel` run serially until S7 (§7.4).

## 5. The TypeScript authoring API

### 5.1 Language and transformation

- *Superseded by ADR 0055:* script modules are JavaScript, parsed by `luna-js`'s own parser; a `.ts` file is a load error, and an author's tool compiles TypeScript to the `.js` luna loads, whose source map luna composes (`js-syntax.md` §15, §17).
- Script modules are TypeScript (any syntax oxc's transformer accepts, enums and parameter properties included) or JavaScript. luna transforms each file with oxc (parse, semantic, transform, codegen) to ES2022 JavaScript plus a source map, natively and in the web module (§11.1). Exceptions, `script.list` errors, fault messages and the browser's DevTools map positions back to the TypeScript through the source map.
- The parser's module record gives each file's import specifiers, which the script host checks against the import rules (§4.3) and, on the browser backend, links between the files' function forms (§6.4, §6.8).
- The engine never type-checks: type checking is the editor's (the TypeScript language service with the generated declarations, §5.7), so a script with type errors that transforms cleanly runs.

### 5.2 The `luna` module

The entry module exports `load()` and optionally `unload()`. Registration functions are valid only during `load`: calling them later throws `luna.Status("WRONG_PHASE")`.

```ts
import { component, channel, system, api, capability, f32, entity } from "luna";
import { Transform } from "luna.scene";                 // contract module (§5.6)
import { query as physicsQuery } from "luna.physics";  // an API table it provides

export const Turret = component("game.turret::Turret", {
  range: f32, cooldown: f32, target: entity,
}, { default: { range: 20 } });

export const Fired = channel("game.turret::Fired", { turret: entity, target: entity },
  { capacity: 256 });

export function load() {
  const physics = api.use(physicsQuery);               // listed in uses.apis
  system({
    name: "game.turret.aim", stage: "fixed", after: ["luna.physics.events"],
    query: { read: [Transform], write: [Turret] }, sends: [Fired],
    parallel: true,
    run(chunk) {
      const t = chunk.read(Transform), tu = chunk.write(Turret);
      for (let i = 0; i < chunk.len; i++) {
        const cd = tu.cooldown(i);
        if (cd > 0) { tu.setCooldown(i, Math.max(0, cd - chunk.dt)); continue; }
        const hit = physics.raycast({
          origin: [t.translation(i, 0), t.translation(i, 1), t.translation(i, 2)],
          direction: [0, 0, 1], max_distance: tu.range(i), layers: 0xffffffff,
        });
        if (hit.entity) {
          chunk.send(Fired, { turret: chunk.entity(i), target: hit.entity });
          tu.setCooldown(i, 1);
        }
      }
    },
  });
  capability({ id: "turret.fire", effects: "mutating", summary: "Fires a turret now.",
    args: { turret: "entity" } }, (cx, args) => { /* exclusive class: cx.get, cx.set, cx.api */ });
}
```

### 5.3 Data: components, channels, blobs, singletons, symbols

- **Field types** are the descriptor kinds: `u8 u16 u32 i8 i16 i32 f32 f64 bool entity u64 i64`, each optionally an array (`array(f32, 3)`). Numbers are JS numbers; `u64` and `i64` are `BigInt`; `entity` is a number, exact because entity bits stay below 2^53 (paradigm §4). Symbol fields use names in component records and events, with an empty string for an unset or unresolved Symbol. Chunk columns use their numeric ids.
- **Layout.** `component()` lays fields out in declaration order with C alignment rules and builds the descriptor (name, size, align, fields, `default`, `flags`: `output`, `transient`, `rollback`) registered through the same JSON path as `register_component`. Names follow paradigm §17 (`<module>::<Type>`), and the module's manifest `contract` lists them.
- `component()` returns a **handle**: the descriptor, the id once registered and the generated view class. Registering a name another module owns with a different layout is `CONFLICT`; the owner's own changed layout migrates by field name on reload (paradigm §10.7).
- `channel(name, fields, { capacity, payloadBytes })` registers a channel; `blob(name)` a blob name; `singleton(name)` resolves a singleton entity at load (creating it) or in a chunk (finding it); `symbol(name)` interns, `symbolName(id)` resolves.

### 5.4 Systems and chunks

`system(desc)` takes every field of `SystemDesc` (paradigm §9.4): `name`, `stage` (`startup`, `first`, `pre_update`, `fixed`, `update`, `post_update`, `render`, `last`), `labels`, `before`, `after`, `query: { read, write, writeMarked, with, without, changed }` (component handles), `reads`, `writes` (handles; singleton components as handles), `blobReads`, `blobWrites`, `sends`, `readsEvents`, `parallel`, and `run`. A system does not list the API tables its chunks call: the module's `uses.apis` declares them, as for hot modules, and what a `chunk` entry reads of the Registry is listed in the calling system's `reads` (paradigm §10.3). It is parsed by `luna_app::parse_system`, checked by `check_declaration` (§4.5) and registered with `ModuleContext::system`, so a script system is an ordinary declared system: the debug guard checks it and `schedule.list` shows it. Chunks come from `QueryState::for_each_chunk_raw` (serial) or `par_for_each_chunk_with_commands` (parallel, §7.3), as for C systems.

`run(chunk)` is called once per chunk, never per entity. The chunk:

| Member | Meaning |
|---|---|
| `len`, `entity(i)` | rows, the entity of row `i` |
| `dt`, `step` | `FixedTime.dt` / `step` in `fixed`, else `Time.delta` / the frame count |
| `read(C)`, `write(C)` | a view of a query term's column; `write` of a `writeMarked` term marks each row it sets |
| `get(e, C)` | a declared extra read (`reads`; singleton components too), as a plain object of the fields, or `undefined` |
| `events(ch, since)` | records of a channel in `readsEvents` since a cursor, as one view of the events with `seq(i)`, `step(i)`, `resimulating(i)`, `payload(i)`, the record's accessors and `next`, the cursor to keep |
| `blob(e, b)` | a blob in `blobReads` as a `Uint8Array` copy, or `undefined` |
| `send(ch, record, payload?)` | deferred send to a channel in `sends`, merged in chunk order |
| `chunk.spawn/set/insert/remove/despawn/attach/detach/setBlob` | deferred writes, within the declaration |
| calls of used API tables | `chunk`-class entries only (§5.5) |

Every member is checked against the system's `SystemAccess`: anything undeclared is `DENIED` and faults the module, in every build, as for hot modules. A chunk may not `get` a component its query writes (other rows of it may be written on another thread).

**Views.** A view class is generated per component from its descriptor when the handle is made: one accessor per field, `range(i)` / `setRange(i, v)`, and for array fields `translation(i, k)` / `setTranslation(i, k, v)`, each one indexed load or store of a typed array over the column at `row * size + offset` (fields are aligned). The column is where the backend put it: the engine module's memory in place on the web, an external `ArrayBuffer` over the chunk's column natively (§6). A view is valid until `run` returns; using a kept one throws (its buffer is detached).

**Writes and marking.** As for hot modules (paradigm §7): `write` stamps every handed-out row, `writeMarked` only rows whose setter ran.

### 5.5 API tables

- **Provide.** A table is declared in the script with `api()` and locked in `api/<name>.lock.json`, the same description as Rust and hot modules' tables ([`luna-files.md`](luna-files.md) §9), so `check_api_locks` covers it and Rust modules depend on it exactly as on any provider. `api.provide(table, impl)` registers it with `ModuleContext::provide_api`: `impl[entry](cx, input)` gets the input as a view of the entry's input layout and returns an object written into the output layout (or fills `cx.out`). `chunk` entries read only the module's own components (the hot rule: a parallel caller may be writing any other column); `exclusive` entries can write through `cx`, with writes applied when the entry succeeds. The table must be listed in `provides.apis`.
- **Use.** `api.use(table)` in `load` takes an `Api` handle from `ModuleContext::api` (the table must be in `uses.apis`; its provider is a dependency) and returns a wrapper generated from the description: an entry call writes the input object into a per-entry scratch buffer, calls `Api::call_raw` with the Registry of the call in progress (shared in a chunk or a `chunk` entry, exclusive in a capability or an exclusive entry), and returns the output as a record object reused by the next call of the same entry; a negative status throws `luna.Status`; an `exclusive` entry from a chunk throws `WRONG_PHASE`. The wrapper takes no chunk argument: the host knows which call is in progress.
- The contract module of a provider (§5.6) exports one constant per table it provides (`query` for `luna.physics.query.v1`), carrying the description; `api.use` accepts it or the table's name.

### 5.6 Contract modules

Every module registered in the App has a generated JavaScript module named after it (`luna.scene`, `luna.physics`, `game.combat`, another script module). Its exports are the component and channel handles of its data contract (from the Registry's descriptors) and its API tables (from their descriptions). A script may import the contract module of a module it requires (a `[requires]` section, or through `uses.apis`); importing another is a load error naming the missing requirement, so dependencies stay declared. Contract modules are generated when the importing module loads, so they always match the running providers.

### 5.7 Generated declarations

`luna-script` generates TypeScript declarations from the same data: `luna.d.ts` (the `luna` runtime, versioned with `luna-script`) and one `<module>.d.ts` per contract module (component interfaces and view classes, channel record types, API entry signatures from the layouts, doc summaries as comments). `script.describe` returns them (§8.2); the example program `luna-script-types <dir>` writes them and a `tsconfig.json` (`paths` mapping each module name) for an App's modules, so editors type-check scripts. Contract modules' declarations are generated, never written by hand; `luna.d.ts` describes the runtime's own JavaScript, so it is written beside `luna.js` and a test checks that both export the same values.

### 5.8 Capabilities

`capability(desc, handler)` registers the descriptor (`id`, `summary`, `effects`, `args` as a JSON schema or the short form `{name: type}`, `examples`) with `ModuleContext::capability`; the handler runs in the exclusive class with `cx` (the Registry methods, with writes checked by the `Boundary`, `cx.api(table)`, the wrapper `api.use` made in `load`, whose exclusive entries work here, `cx.invoke(id, args)` to call a capability). The returned value is `JSON.stringify`'d as the result; a thrown `luna.Status` is the capability's error (no fault, as for hot modules); any other exception is `PANIC` and faults the module. Ids follow the verb rule (paradigm §15.2), checked by `check_capabilities` in the module's tests.

### 5.9 State

Everything persistent is in the Registry: components, blobs, singletons. Module-level variables are a cache: `load` builds them, reload and replicas discard them (§7). Generators and `async` functions may be used inside one call; a callback that returns a promise is awaited within the same call (the backend drains its job queue before returning), and anything still pending when the call returns is a fault. The browser backend cannot run the job queue within a call, so there a callback that returns a promise faults, and `async` code does not finish within the call (§6.8). Nothing suspended survives a call, so there are no coroutines in simulation state (paradigm §12.2): a long-running behaviour stores its step in a component.

### 5.10 Rule: the module's shape is statically analysable

A script module's contract and wiring must be readable from its source without running it, so that a later tool can translate a typed TypeScript subset of a script module into a Rust source module (a shared library natively, linked on the web; ADR 0023 "Future options"). That tool is `luna-js2rs` (ADR 0042, `compiled-scripts.md`), which compiles the callbacks and helpers this rule keeps typed; registration code stays interpreted. The rule:

1. **Declarations are literals.** Component layouts (`component(name, { field: type, … }, opts)`), channels, blob names, system descriptors (name, stage, labels, `before` / `after`, the query and every access list, `parallel`), the API tables provided (`api.provide` with a table name whose description is the file beside the script) and used (`api.use` of a contract-module constant or a literal name), and capability descriptors are written as literal values, at module top level or directly in `load`. Names are string literals; field types, stages and access lists are the runtime's constants and literal arrays of imported or top-level handles. No computed shapes: no layouts built in loops, no spread or conditional fields, no descriptors returned from functions, no registration that depends on Registry data or on another call's result.
2. **Chunk callbacks touch data only through typed views and wrappers.** A `run`, API entry or capability handler reads and writes components through the views of `chunk.read` and `chunk.write` and the Registry methods on `chunk` or `cx`, and other modules through `api.use` wrappers. It does not reach the column buffers, views' internals or the raw functions, and does not pass views out of the call.
3. **What follows.** Everything §1 lists is a set of literal declarations a tool can collect from the syntax tree (oxc already parses it, §5.1), and every data access in a callback is a typed accessor call with a Rust counterpart (a typed column slice, a `component!` field, an `api_facade!` call). Code outside the subset (dynamic objects, closures over module state, string handling) stays valid JavaScript; it only limits what a translator could take.

The runtime enforces what is cheap to enforce: registration outside `load` is `WRONG_PHASE` (§5.2), views are detached after their call (§5.4), and raw functions are unreachable from script code (§6.1). The rest of the rule is in the scripting guide (S11) and kept by review.

### 5.11 As built (S2)

TypeScript script modules, contract modules and declarations, on QuickJS-NG natively and in the web module.

- **Transformation** (`src/transform.rs`, `luna_script::transform(path, text) -> Transformed { code, imports }`): oxc 0.158 (`oxc_parser`, `oxc_semantic` with syntax checks and enum evaluation, `oxc_transformer` targeting `es2022`, `oxc_codegen` with a source map, `oxc_sourcemap` 9). A `.js` file is only parsed, for its imports, and runs as written, so its positions need no map. A syntax or transform error reads like the engine's own: `SyntaxError: <why>\n    at main.ts:4:21`. Any text a call into the module produces (exceptions, the stack, fault messages, `script.list` errors) has every `<file>.ts:<line>:<col>` mapped back through that file's source map. Transforming `turret.ts` takes 0.0275 ms natively in release (gate 0.2 ms).
- **Imports** (`Program` in `src/source.rs`). Before any code runs, the host transforms the entry and every file it reaches and checks each import from oxc's module record (`import type` is left out, since it does not survive the transform): `luna`; a relative path inside the module's directory, resolved as editors resolve it (the path, then with `.ts` or `.js` added, then a `.js` path's `.ts` file), so `.ts` and `.js` files import each other; or a module name, which must be a dependency (a `[requires]` section, or the provider of a table in `uses.apis`), else the load fails with `main.ts imports \`luna.scene\`: … add a `[requires luna.scene]` section …`. QuickJS-NG's resolver and loader then only read that table; a dynamic `import()` of anything else fails.
- **Contract modules** (`src/contract.rs`). Generated per load for each imported dependency from `ModuleContext::dependency(name) -> ModuleExports` (new in `luna-app`: the dependency's manifest, the components, channels and blobs its loads registered, and the descriptions of the API tables it provides; `App::exports(name)` gives the same outside a load; `Api::description()` keeps a table's JSON). Exports: a handle per component and channel, named after the part after `::` (`Transform`), built by the runtime's own handle maker, which contract modules import from the internal module `luna:contract` that scripts cannot import; and per API table a frozen `{ name, minor, description }`, named after the table without the provider's name and the `.v<n>` suffix (`query` for `luna.physics.query.v1`), or its last part (`scene` for `luna.scene.v1`). Blobs are not exported (`blob(name)` resolves them). A second export with the same name is left out.
- **Declarations** (`src/dts.rs`). `luna_script::LUNA_D_TS` (`src/runtime/luna.d.ts`): the runtime with typed handles and views (`component()` returns `ComponentHandle<Values<F>, View<F>>`, so `chunk.write(Counter).setValue` type-checks). `contract_declarations(app, module)`: per component an interface of its fields, an interface `<Name>View` of its accessors and setters and the handle constant; per channel the record interface and the handle; per API table an interface `<Name>Entries` (`entry(input: {…}): {…}` with each entry's doc and thread class), the constant `ApiTable<<Name>Entries>` and `ApiTables` (`luna.d.ts`) extended by the table's name, which types `api.use(name)` and `cx.api(name)`; doc summaries from the docs as comments. `declarations(app)` gives `luna.d.ts` and `<module>.d.ts` for every enabled module. The example program `cargo run -p luna-script --example luna-script-types -- <dir>` loads the script modules in `<dir>` into an App with the script host and `luna.scene` and writes `types/*.d.ts` and a `tsconfig.json` (`paths` from each module name to its file, `moduleResolution: bundler`, `strict`, `noEmit`).
- **The example** is `examples/counter/counter.ts`; the demo loads it from its text, so the browser smoke transforms it with oxc in the engine's wasm. `luna_script::load` takes `<stem>.ts`, else `<stem>.js`.
- **Size.** The demo's web module after wasm-bindgen (no wasm-opt, `gzip -9`) grows by 2.58 MB (+873 KB gzipped) built as the bench measured it (fat LTO, one codegen unit; 28.66 to 31.24 MB), inside the 3 MB (900 KB) budget; with the workspace's default release profile (no LTO, 16 codegen units) it grows by 2.82 MB (+933 KB gzipped; 31.67 to 34.50 MB). oxc's crates at `opt-level = "s"` saved only 24 KB gzipped, so the profile is unchanged. The budget is therefore 3 MB and 950 KB gzipped in the default release profile, the one `build_web.sh` and the browser smoke use. A fat-LTO build stays under 900 KB. LTO was not turned on for `build_web.sh`, because it would slow every smoke build to save 60 KB.
- **Tests** (`tests/typescript.rs`, `tests/declarations.rs`, `tests/gate.rs`): the issue's list, plus `ts_and_js_files_import_each_other`.
- **Where it differs.** `luna.d.ts` is written by hand beside the runtime and kept equal to it by `luna_d_ts_matches_the_runtime`, not generated (§5.7). `script.describe` is S4's.

### 5.12 As built (S3)

Chunk data beyond the query, and API tables provided and used, on QuickJS-NG.

- **Chunk reads.** `chunk.events(ch, since)` returns one frozen object over the events from cursor `since`: the record's accessors by event index (`value(i)`), `seq(i)`, `step(i)`, `resimulating(i)`, `payload(i)` (a `Uint8Array`), `len`, and `next`, the cursor to keep (in a component, since module variables do not survive a reload). A reader that fell behind moves to the oldest kept event and sees the gap in `seq`. `chunk.blob(e, b)` returns a copy of the blob as a `Uint8Array`, or `undefined`. Both are checked against the system's `SystemAccess` like `get`: an undeclared channel or blob is `DENIED` and faults the module even when the script catches it. `get` reads singleton components (a `reads` entry) as before. Events and blobs are copied out of the Registry into fresh buffers (raw `read_events`, `read_blob`).
- **Using a table.** `api.use(table)` (a contract module's `{ name, minor, description }` or the table's name; `ApiTable<E>` gives `E`) asks the host (raw `use_api`) for an `Api` from `ModuleContext::api`, which needs the table in `uses.apis` (`DENIED`) and an enabled provider (`NOT_FOUND`), and builds a wrapper per entry: the input record is written into the entry's scratch buffer (zeroed first, so omitted fields are 0), raw `api_call(handle, entry, input, output)` calls `Api::call_raw` with the Registry of the call in progress (`ApiRegistry::Chunk` in a chunk or a `chunk` entry, `Exclusive` in a capability or an exclusive entry, `WRONG_PHASE` during load), and the output fields are read into one object per entry, overwritten by the next call. A negative status throws `luna.Status` naming `<table>.<entry>`; an exclusive entry from a chunk is `WRONG_PHASE: \`t.math.v1.add\` is an exclusive entry: …`. `api.use` of the same table twice returns the same wrapper. `cx.api(table)` in a capability or an exclusive entry returns it too (`NOT_FOUND` if `load` did not use the table).
- **Providing a table.** `api.provide(name, impl)` reads `api/<name>.luna` from the module's directory (or the files `load_files` was given), checks that it describes `name`, and registers it with `ModuleContext::provide_api` (raw `provide_api`, which returns the description in JSON; `provides.apis` must list it). The host serves a call by running the runtime's `serve` in the provider's context: the input arrives as an external read-only buffer and is read into a fresh object, `impl[entry](cx, input)` returns the output record or fills `cx.out`, which is written into the caller's output buffer (zeroed first). A `chunk` call exposes `cx.get` for components the module created and `cx.events`. An exclusive call also allows writes through the shared Registry methods and provides `cx.api`. The module's `Boundary` checks writes, which apply when the entry succeeds. A thrown `luna.Status` is the caller's status, with no fault; any other exception faults the provider (`PANIC`), its entries then return `FAILED`, and the App unloads it and suspends its users. A returned promise is settled within the call.
- **Capabilities.** `cx.invoke(id, args)` runs the capability now through `App::invoke` and returns its result; each sandboxed caller on the stack needs the canonical ID's area in `grants.invoke`. A thrown status from the invoked capability reaches the script as `luna.Status`.
- **Calls back into a module.** QuickJS-NG's runtime lock is not re-entrant, so the host remembers which thread is inside a call of the module: a call back into it from that thread (a capability that invokes one of its own module's capabilities, directly or through another module) fails with `WRONG_PHASE` instead of waiting on itself; a call from another thread (a parallel Rust system calling a script's `chunk` entry) waits its turn. The call's scope is now set under the runtime's lock, so such calls never see each other's scope.
- **The `chunk` entry's Registry reads are the caller's.** The Registry's debug access guard counts what a `chunk` entry reads of the Registry (the hot counter's `counter.v1.value` reads `counter::Counter`) as the calling system's access, so the calling system lists it in `reads`, as paradigm §10.3 says ("chunk-class entries only read the cache and declared Registry data"); the turret's docs say `state` reads `game.turret::Turret`.
- **Runtime fixes.** `u64` and `i64` setters accept numbers and convert them to `BigInt`, so a contract module's handle for a Rust component whose JSON default has a 64-bit field (`luna.physics`' components) no longer fails to load. Contract declarations give channels a `<Name>View` too, and `chunk.events<W>` returns `Events<W>`.
- **The example** `examples/turret/` (TypeScript): `game.turret::Turret { range, cooldown, target, shots }` and the channel `game.turret::Fired`; the fixed-stage system `game.turret.aim` (after `luna.physics.events`) raycasts along +Z from each turret's `Transform` through `luna.physics.query.v1`, sends `Fired` at the body it hits and cools down for a second; it provides `game.turret.v1` (`state` in `chunk`, `reload` in `exclusive`; `api/game.turret.v1.luna` and its lock). `luna-script-types` now adds `luna.physics` to its App, so the turret type-checks.
- **Append-only.** `crates/luna-abi/tests/abi_append_only.rs` also walks every `api/` directory under `crates/*/examples/` and `crates/*/scripts/`; `a_script_api_description_is_checked_append_only` finds the turret's table.
- **Gate.** A chunk whose every row calls a Rust module's `chunk` entry through the wrapper: 0.78 µs per call on QuickJS-NG (release, pinned; gate 2 µs). The other gates are unchanged (36.4 ms for the 100k-row system, 0.027 ms to transform `turret.ts`).
- **Tests** (`tests/data.rs`, `tests/apis.rs`, `tests/turret.rs`, `tests/gate.rs`, `luna-abi`): the issue's list, plus `an_undeclared_blob_or_channel_read_faults`, `a_script_calls_a_chunk_entry_from_a_chunk_and_an_exclusive_one_from_a_capability`, `a_table_the_manifest_does_not_use_is_denied_at_load`, `a_provided_table_needs_its_description_beside_the_manifest`, `a_capability_invokes_capabilities_its_grants_open` and `the_turret_keeps_the_module_contract`. `a_script_calls_a_native_modules_api` builds the hot counter as a shared library into `target/hot-modules/default`, as `luna-app`'s tests do.
- **Where it differs.** API wrappers take no chunk argument (`physics.raycast({ … })`, not `physics.raycast(chunk, { … })`) and a system declares no `uses`: the host knows the call in progress, and `uses.apis` already declares the tables (§5.2 and §5.4 are corrected). An entry's output is a plain record object reused per entry, not a view with accessors, so `hit.entity` reads like any record. `chunk.get` stays a plain object (S1); `chunk.blob` and `chunk.events` copy instead of handing out buffers over Registry memory that would have to be detached. A script provider's `chunk` entries run one call at a time, even from a parallel caller; replicas run systems only (§7.4).

### 5.13 As built (S11)

The gameplay feature of `docs/guides/gameplay.md` as a TypeScript script module, the scripting guide, and the guides and paradigm describing script modules as built.

- **`game.combat` in TypeScript** (`examples/gameplay/scripts/combat/`): `combat.luna`, `combat.ts`, `combat.test.ts`. It registers the Rust module's contract under the Rust names (`luna-example-gameplay::Health`, `DamageZone`, `Inside` with `entities: array(entity, 8)`, the channel `HitEvent`, the same flags and capacity) and the same two fixed-stage systems, `game.combat.track` (after `luna.physics.events`) and `game.combat.apply_damage`, declared as the hot module declares them: each runs once per fixed step on the one row of the `luna-ecs::FixedTime` query, reads the step's records with `chunk.events` (the header's `step(i)` against `chunk.step`), looks entities up with `chunk.get`, keeps a copy of each component it changes during the run and writes it with `chunk.insert` at the end, and sends `HitEvent` with `chunk.send`. Its channel cursors are variables `load` closes over (caches, as the hot module's statics), and the damage is computed in f32 with `Math.fround`, so the hits carry the Rust module's bits. The Rust module has no API table and no capability (agents use `script.eval`, paradigm §15.1), so neither has the script module.
- **Tests.** `examples/gameplay/tests/behaviour.rs` runs `damage_zone_behaviour` as its fifth variant, once per built backend (`the_script_module_passes_the_damage_zone_behaviour_on_every_backend`; QuickJS-NG, and V8 with `--features luna-script/v8`), and `the_script_module_keeps_the_module_contract_and_passes_its_tests` runs `check_script_module` on it: `check_module`, `check_docs` (the docs' `invoke` example included) and `combat.test.ts` (`test_a_zone_hurts_only_the_damageable_body_inside_it`, `test_health_stops_at_zero`, which load the zone and bodies with `scene.load` and step with `t.fixed`). In the browser smoke the demo's `script_tests` export runs the combat module's tests too, in an App with `luna.scene`, `luna.logic` and `luna.physics`, on the browser backend and on QuickJS-NG in the engine module; `check_script` now expects 12 runs.
- **The scripting guide** (`docs/guides/scripting.md`): where scripts fit, files and manifest, imports and contract modules, the module, data, systems and views, parallel systems, state and reload, API tables, capabilities, faults, trust and sandboxing with performance per backend, determinism (the pruned globals, `platform` and `luna.math`, `**` refused, no async callbacks on the browser backend), the static-declaration rule of §5.10, tests and editor setup. Its example module is `crates/luna-script/examples/guide/` (`game.spin`, the module-authoring guide's spin as a script: a `parallel` fixed system writing `luna-scene::Transform` through a `writeMarked` view, docs with an eval example, two tests). `crates/luna-script/tests/guide.rs`: `the_guide_module_keeps_the_module_contract_and_passes_its_tests`, and `every_code_block_of_the_scripting_guide_is_an_excerpt_of_the_examples`, which requires every code block of the guide (except `text` ones) and every TypeScript block of the module-authoring guide to be text of a file under `crates/luna-script/examples/`, of `game.combat`'s directory or of the test itself. The gameplay guide's excerpt test also covers `combat.ts` and `combat.luna`.
- **Guides and paradigm.** `docs/guides/gameplay.md` gains §6 "As a TypeScript script module" (the feature written five ways); `docs/guides/module-authoring.md` gains `build = "script"`, the script path in §5 (trust, the static-declaration rule, determinism, no async callbacks on the web) and script tests in §10; `docs/design/paradigm.md` §14 is rewritten as built ("Script modules": the host and its child modules, the shared checks instead of the host ABI, systems, replicas, backends, determinism, eval), and §0, §2.3, §10.1 and §12.2 name `script` builds; `GLOSSARY.md` no longer says the script host reaches the core through the host API, and gains Script Test; `docs/README.md` links the scripting guide.
- **Where it differs.** The script module requires `luna.core`, since its systems import `FixedTime` from the core's contract module where the Rust and hot modules name it by string. Its manifest's `docs = "../../docs"` points at the Rust module's docs instead of a copy beside it (the hot module copies them): the docs describe the contract the three share; docs are not imports, so the one-directory rule of §4.3 still holds for code. The guide's snippets come from `examples/guide/` and from the other example modules (`counter`, `turret`, `orbit`) and `game.combat`, which already show capabilities, API tables and `platform`, rather than from `examples/guide/` alone.

## 6. JavaScript backends

### 6.1 One runtime layer

All three backends run the same `luna` runtime (JavaScript embedded in `luna-script`): descriptor builders, view generation, the system and API tables, the chunk object, status mapping. Under it each backend binds the same set of raw functions, one per operation of §1's table, implemented once in Rust over `luna-ecs`, `luna-app` and the shared checks; and calls the same entry points of the runtime (`load`, `unload`, `run_chunk(system, chunk)`, `invoke(capability, args)`, `api_call(api, entry, input, output)`). The runtime is the only code that calls the raw functions; script code sees `luna`. The Rust side holds the call's scope (its Registry access, command buffer, access table) and the raw functions accept calls only while a call of the module is in progress.

### 6.2 QuickJS-NG

*Replaced by `luna-js` at the switch* (ADR 0050; `js-engine.md` §12, §13) and *removed by slice Q2*: rquickjs, `Backend::QuickJs` and the `quickjs` value of `LUNA_SCRIPT_BACKEND` are gone. What follows describes QuickJS-NG as it was built.

- rquickjs (with `disable-assertions`), natively and compiled into the web engine module (+1.11 MB, +406 KB gzipped, §11.1).
- One `Runtime` and `Context` per script module (and per replica). Globals are pruned before the module is evaluated (§6.6).
- **Columns**: an external `ArrayBuffer` over each chunk column (`JS_NewArrayBuffer` with no free function), detached after `run` returns.
- **Fuel**: the interrupt handler is called every 10,000 checkpoints (loop back-edges and calls, counter-based); the host counts the calls, so `fuel_per_frame` is in checkpoints with a granularity of 10,000, refilled when each frame starts (`Module::begin_frame`) and before each capability call. Out of fuel returns 1 from the handler, which throws an uncatchable `InternalError`; the module faults with `LIMIT`. Fuel is a safety net that stops a runaway module, not a budget gameplay may rely on.
- **Memory**: `JS_SetMemoryLimit(memory_mb)`; **stack**: `JS_SetMaxStackSize` (512 KiB; required on wasm32 anyway).
- **Security**: QuickJS-NG only runs source luna transformed itself, never bytecode from outside (its security policy, RES §6).

### 6.3 V8 (feature `v8`)

*Removed by slice E0 of [`js-engine.md`](js-engine.md)* (ADR 0050; ADR 0044 planned it as T8). What follows describes what was built before it.

- The `v8` crate, one platform per process, one isolate per script module and per replica, columns as external backing stores detached after the call, raw functions as function templates.
- Trusted only: no fuel or memory cap (a module that loops hangs the frame, as a native module would); heap limits are set so runaway allocation fails loudly.
- A developer debugs a trusted native script module through V8's inspector protocol; that integration is not part of this design.
- As built: §6.7.

### 6.4 The browser's JS engine

- Trusted only. Script modules run in a **script realm**: a hidden same-origin iframe created by the engine module, one per script module load (as a context per load on the other backends), whose global object is pruned (§6.6) without touching the page's. It costs nothing measurable on chunk work and 2–3 ns per call across the realm boundary (§11.4).
- Columns are typed-array views over the engine module's `WebAssembly.Memory` at the chunk's offsets; views are rebuilt when the memory grows (its buffer changes identity). No copies.
- Raw functions are engine module exports (wasm-bindgen) passed into the realm, called directly by the runtime (6 ns per call from the realm, §11.4). The engine calls the runtime's entry points through numeric imports, never `js_sys::Function` (8 ns against 59 ns, §11.4).
- Script files run as functions in the realm, rewritten from oxc's parse of their JavaScript, with imports linked by module name (§6.8): a browser loads ES modules only asynchronously, and a script module's load runs within `App::add_module`.
- As built: §6.8.

### 6.5 Which backend runs a module

| Build | Trusted | Sandboxed and `script.eval` |
|---|---|---|
| web (wasm32 in a browser) | browser JS in the script realm | QuickJS-NG in the engine module |
| native with `v8` | V8 | QuickJS-NG |
| native without `v8` (default) | QuickJS-NG without limits | QuickJS-NG |
| targets without a JIT (iOS, consoles; not luna targets) | QuickJS-NG | QuickJS-NG |

`LUNA_SCRIPT_BACKEND=quickjs|v8` overrides the choice for tests. The same source runs on all three, so a module's tests run on whichever are built (§9).

*Amended by ADR 0042–0044* (`compiled-scripts.md` §4, §7, §9):

| Build | Trusted | Sandboxed and `script.eval` |
|---|---|---|
| web | browser JS in the script realm; a compiled module's linked functions in the engine's wasm module | QuickJS-NG in the engine module |
| native | QuickJS-NG without limits; a compiled module's linked functions from its library | QuickJS-NG; no library is ever opened |

`LUNA_SCRIPT_BACKEND` keeps `quickjs`. Module tests run each module interpreted and compiled. This is what is built since slice E0 of `js-engine.md` removed V8: the feature `v8`, the `v8` dependency and `Backend::V8` are gone, `LUNA_SCRIPT_BACKEND` is `quickjs` or `browser`, and any other value, `v8` included, fails the load naming those two.

*Amended by ADR 0050–0052* (`js-engine.md` §15, §16), from the switch:

| Build | Trusted | Sandboxed and `script.eval` |
|---|---|---|
| web | browser JS in the script realm; a compiled module's linked functions; typed functions as WebAssembly the typed tier emits | `luna-js` in the engine module |
| native | `luna-js` without limits; a compiled module's linked functions; typed functions through the typed tier in builds that carry it | `luna-js` with limits; no library, no typed tier |

`LUNA_SCRIPT_BACKEND` is `luna` or `browser` (and `quickjs` until Q2). Module tests run each module interpreted, compiled and through the typed tier.

*As built (`js-engine.md` Q1)*: this table is what runs. `testing::backends()` is `luna-js` and, in the web build, the browser's engine; QuickJS-NG runs only when `LUNA_SCRIPT_BACKEND=quickjs` or `testing::with_backend` asks for it, sandboxed modules and evals included. The compiled form's reference is `luna-js`: `check_script_module`'s interpreted runs, `luna-js2rs`'s differential tests and its test262 subset (`the_differential_reference_is_luna_js`), and `luna-js-rt`'s tests of arrays and maps. The compiled form's `new Array(n)` with no such length now throws `luna-js`'s `RangeError: Invalid array length`, with no frame of `Array` in its stack, since `luna-js` lists no frames of native functions. A module that is neither `platform` nor shipped compiled stores the NaN literal's bits on `luna-js` for a NaN it read with a payload (`a_nan_a_tiered_module_stores_is_the_nan_literal_before_and_after_its_code_lands`).

*As built (`js-engine.md` Q2)*: QuickJS-NG is removed. `LUNA_SCRIPT_BACKEND` is `luna` or `browser`, and any other value, `quickjs` included, fails the load naming those two (`the_backends_are_luna_js_and_the_browsers`). `luna-js` holds every NaN as the literal, so a NaN stored in a column is the literal's bits in every module, compiled or not (`a_nan_stored_in_a_column_is_the_nan_literal_on_luna_js_in_a_module_neither_platform_nor_compiled`); a module's own `Math` is `luna.math` on `luna-js` (§6.11), so whether a module ships compiled no longer changes its `Math`.

### 6.6 Determinism rules for script globals

Every backend's context, before any module code runs:

- **Removed**: `Math.random`, `Date`, `performance`, `WeakRef`, `FinalizationRegistry`, `setTimeout` / `setInterval`, `SharedArrayBuffer`, `Atomics`, `eval` and `Function` (the runtime keeps a private reference for view generation). Using one throws a `ReferenceError` naming the replacement: `luna-ecs::Time` / `FixedTime` for time, `luna-logic::Rng` for randomness.
- **Kept**: what ECMA-262 and IEEE 754 binary64 fix exactly: arithmetic, comparisons, `Math.sqrt`, `Math.fround`, `Math.abs` / `floor` / `ceil` / `round` / `trunc` / `sign` / `min` / `max` / `imul` / `clz32`, typed-array conversions, `JSON`, strings, `Array.prototype.sort` (stable since ES2019), object key order. §11.3 shows arithmetic, `sqrt` and `fround` agreeing bit for bit on every engine and target.
- **`Math` transcendentals** (`sin`, `cos`, `tan`, `asin`, `atan`, `atan2`, `exp`, `expm1`, `log`, `log2`, `pow`, `cbrt`, `hypot`, `sinh`, `tanh`, …) are "implementation-approximated": QuickJS-NG natively, QuickJS-NG in the web module and V8 each disagree with the others on most of them (§11.3). In a module whose manifest says `determinism = "platform"`, the runtime replaces them with `luna.math`: the same functions written in JavaScript from basic arithmetic (a port of the libm the Rust side uses), which therefore agree across engines. Other modules keep the engine's faster functions and are at most `threads`-deterministic; `luna.math` is importable by any module.
- **Determinism class** of a script module: `none` or `threads` on any backend; `platform` only with `luna.math` (enforced) and no NaN payloads in the Registry.
- **NaN bits.** A NaN's sign and payload are whatever the engine's last operation left. A `platform` module, and a module that ships compiled, stores every NaN in a column as the NaN literal, on every backend and in both forms; any other module's NaN keeps its engine's bits there, as its `Math.sin` has its engine's. A record holds the literal in every module (`compiled-scripts.md` §11.4 item 4 and §11.5).
- As built: §6.10 (`asinh`, `acosh` and `atanh` are replaced too, and `**` is refused in a `platform` module, since it is the engine's `pow` and no `Math` function to replace).
- *Amended by ADR 0050:* on `luna-js`, `Math`'s transcendentals are the `libm` functions `luna.math` ports, so there `luna.math` changes no bits and is not compiled; it stays for the browser's engine, and a `platform` module still refuses `**` because it also runs there (`js-engine.md` §7, §13.2).

### 6.7 As built (S6)

Trusted script modules run on V8 natively when `luna-script` is built with its feature `v8`; sandboxed modules and `script.eval` stay on QuickJS-NG.

- **Turning it on.** `cargo build -p luna-script --features v8` (or `luna-script/v8` from the game's crate). The `v8` crate (152.2) downloads V8's prebuilt static library during its first build; the binary grows by 47.7 MB stripped (§11.2). On wasm32 the feature does nothing. Without it, `Backend::V8` is not built and asking for it (`LUNA_SCRIPT_BACKEND=v8`, `testing::with_backend`) fails the load naming the feature.
- **The seam** (`src/backend.rs`, `src/host.rs`, `src/raw.rs`). Shared by every backend: the runtime (`luna.js`), `PRUNE` and the contract handle-over; one table of raw functions, `raw::RAW`, each a name, a `Raw` operation and its argument kinds (`Num`, `Text`, `Bytes`, `Ids`), dispatched once by `Shared::raw` over the call's `Scope` and returning a `Ret` (undefined, number, text, bytes or an events batch); and `host::Host`, which owns the module's checks, scopes, faults, the one-call-at-a-time rule (a call back into the module from the thread inside it is `WRONG_PHASE`), source-map remapping, and `ScriptSystem` (one `Scope::Chunk` per system run, the query's chunks fed to the engine in calls of at most 4,096 rows, stopped at the first undeclared access). An engine implements `backend::Engine`: `evaluate(entry)` (registration allowed), `load`, `unload`, `run_chunks(system, dt, step, feed)` (the host's `feed` hands it each `ChunkCall`: pointers to the entities, the columns with their read-only flags, and the marks), `invoke(index, args)` (JSON in and out), `serve(index, entry, input, output, exclusive)`, `refuel`, and `script_eval(entry)`, which only QuickJS-NG implements. It binds every entry of `RAW` to the runtime's raw object by name, turns an exception into a `Fail` with `backend::thrown` (a thrown `luna.Status` keeps its status, anything else is `PANIC` with the stack), and settles a returned promise within the call. `backend::choose(sandboxed)` picks the backend when a script module is added: sandboxed → QuickJS-NG; else `testing::with_backend`'s choice on this thread, else `LUNA_SCRIPT_BACKEND` (`quickjs` or `v8`), else V8 when built, else QuickJS-NG. `script.list` shows each module's `backend`. The browser backend (S5) is a third `Engine` over the same table.
- **V8** (`src/v8.rs`). One platform per process, the unprotected one: the test harness's and the job pool's threads exist before V8 starts, and the protected platform's memory keys would fault them. One isolate per script module, shared through a `Locker` (`SharedIsolate`), so any thread may run the module's calls one at a time; the isolate leaves its thread around a raw function that calls out to other code (`api_call`, `invoke_capability`), which may enter another module's isolate. Microtasks run explicitly after each call; a promise still pending then is `PANIC`. Modules are compiled from the program the transformer made (`luna`, contract modules, files) and resolved through the isolate's slot. Raw functions are function templates whose data is the `RawFn` and the module's `Shared`; `read_component` also has a V8 fast-call path. The heap is limited to 512 MiB: the near-limit callback terminates the script and the call fails with `LIMIT: out of memory…`, which faults the module.
- **Calls of `run`, the same on every backend.** The host, not the engine, cuts the query's chunks into chunk calls: a chunk's rows in calls of at most 4,096; consecutive chunk calls of at most 256 rows without marks are copied into the host's buffers (entities, then each term's rows) and run as one call of `run` of up to 4,096 rows (`chunk.len` is the batch's rows), and the written columns are copied back to their chunks when it returns, whether or not it failed. A chunk call with marks (a `writeMarked` term) runs alone, since the query reads its marks as soon as the chunk's callback returns. So every backend sees the same calls with the same rows. The copy is not observable: `chunk.get` of a component the query writes is `DENIED` (a chunk may not `get` a component its query writes, §5.4), and the components a system writes beyond its query (`writes`) change through commands, applied after the run. Each engine hands a chunk call's columns to the script as external `ArrayBuffer`s detached after the call (no copy).
- **`chunk.get`.** Raw `read_component(e, id, out)` now copies the component into a buffer the caller passes (the handle's scratch record), and the runtime builds the returned object with a reader generated per component layout (an object literal of the field getters, compiled once with the runtime's private `Function`). On every backend.
- **The `Function` constructor.** `Function` is pruned from the globals, but `(() => {}).constructor` (and the async and generator function constructors) still compiles code from a string, on every backend. That gives no extra host access: the code runs in the same context as the module, with the same pruned globals (`Date`, `Math.random` and the rest throw), without the module's scope (the raw functions and the runtime's private `Function` are gone from the globals before any script runs), under the same fuel, memory and stack limits, and every host call it makes goes through `luna` and declared access and any grants for the sandboxed module. It only lets a module compute code, which ordinary JavaScript already lets it compute data from; the static-declaration rule (§5.10) is kept by review, not enforced. `code_from_the_function_constructor_runs_out_of_fuel_like_the_module` and `code_from_the_function_constructor_sees_the_pruned_globals_and_no_raw_functions` (`tests/faults.rs`) check it.
- **Debugging.** A developer debugs a trusted native script module through V8's inspector protocol (Chrome DevTools); luna does not open an inspector session yet. QuickJS-NG has no debugger.
- **Tests.** `luna_script::testing` has `backends()` (the built ones), `with_backend(backend, f)` and `check_script_module(make_app, name)`, which runs `check_module`, `check_docs` and `check_capabilities` on every built backend; `tests/modules.rs` and `tests/turret.rs` use it. With `--features v8` every test of `luna-script` that adds a trusted module runs it on V8, and those that add sandboxed modules or evals run QuickJS-NG; without it, QuickJS-NG. `tests/backends.rs`: `the_default_build_has_no_v8`, `a_trusted_module_runs_on_v8_and_a_sandboxed_one_on_quickjs`, `every_built_backend_runs_the_same_module`, `rows_of_small_and_large_chunks_are_written_on_every_backend`, `scripts_call_each_others_apis_on_every_pair_of_backends`, `a_runaway_allocation_on_v8_faults_the_module_with_limit`, `a_system_sees_the_same_calls_of_run_on_every_backend` (a `run` counting its calls and writing `chunk.len` gives the same rows on every backend) and `a_get_of_a_component_the_query_writes_faults_on_every_backend`.
- **Gates** (release, pinned, `--features v8`; Rust is the same system as a Rust module over the same Registry): the 100k-row two-column system in chunks of 4,096 rows takes 0.159 ms per frame (gate 0.5 ms; Rust 0.072 ms, 2.2×); the same rows over 4,096 archetypes (chunks of about 24 rows) 0.451 ms (gate 4× Rust; Rust 0.167 ms, 2.7×); `chunk.get` 26.3 ns per call (gate 40 ns; a Rust system reading the Registry directly is 12× faster); an API call from a chunk 0.084 µs (gate 1 µs; QuickJS-NG 0.79 µs). QuickJS-NG's gates are unchanged (36.2 ms per 100k-row frame, eval 0.74 ms).
- **Where it differs.** There is no feature `quickjs`: QuickJS-NG is always built (§4.1 is corrected). Columns a V8 chunk call only reads are protected by the runtime's views, not by read-only buffers (V8 has no read-only `ArrayBuffer`). A dynamic `import()` is not supported on V8 (static imports only, as the module rule already requires). `chunk.get` is 12 times a direct read of the Registry in Rust, not within the 4 times aimed for: it is one host call per row, against a pointer read the compiler hoists.

### 6.8 As built (S5)

Trusted script modules run on the browser's JS engine in the web build; sandboxed modules and `script.eval` stay on QuickJS-NG in the engine module.

- **The realm** (`src/web.rs`; the page side `src/runtime/realm.js`, a wasm-bindgen snippet of `luna-script`). The engine `Backend::Browser` makes one hidden same-origin iframe per script module load (`data-luna-script="<module>"`) and removes it when the module unloads, the lifetime of a QuickJS-NG context or a V8 isolate: a reload starts from a fresh global and modules never share one. `PRUNE` runs first; the realm's own `eval`, kept before the pruning removes it, evaluates the rest as the realm's global code. The page's globals are untouched. The realm keeps the DOM's globals (`document`, `fetch`, `crypto`, `parent`): the pruning removes determinism hazards, it does not sandbox trusted code.
- **Modules as functions** (`src/esm.rs`). Browsers load ES modules only asynchronously, but a script module's top level and its `load()` must register within `App::add_module`. So the engine rewrites each module of the program (the runtime, the contract runtime, contract modules, the files) as `(function (__luna_import, __luna_exports) { … })`, from oxc's parse and semantic analysis of the transformed JavaScript: exports become getters on the namespace defined before anything runs (live, and a module in an import cycle sees the other's function declarations, as with ES modules); imports become calls of `__luna_import("<module>")` in source order, by the module name the program resolved; every reference to an imported binding reads the imported namespace. Each is evaluated once, on first import, with `//# sourceURL=<file>`, so stacks and DevTools name the file. Positions in an exception are mapped back through the rewrite to the module's JavaScript, then by the host through the source map to the TypeScript. Top-level `await`, `import.meta` and dynamic `import()` are not supported (static imports only, as on V8).
- **Calls into the realm.** `luna_realm_run(realm, system, rows, entities, columns, count, marks, dt, step)` (a chunk call) and `luna_realm_serve(…)` (an API entry) take numbers only: pointers into the engine's memory and their lengths. Evaluation, `load`, `unload` and capabilities pass text. An exception comes back as the JSON of its name, message, stack (without the host's frames) and status, made a `Fail` by `backend::thrown`.
- **Raw functions.** Each entry of `raw::RAW` is a page-side function over the engine export `luna_script_raw(shared, f, a0…a3, n0…n3)`: numbers pass as they are; text, bytes and ids are copied into 8-aligned engine memory from `luna_script_alloc` (an API call's records are read in place) and freed after the call, bytes copied back (a `read_component` record, an API call's output). A text, bytes or events result waits in the engine for `luna_script_ret_kind`, `_num`, `_ptr` and `_len`.
- **Columns in place.** A chunk call's entities, columns and marks are `Uint8Array`s over the engine's `WebAssembly.Memory` at the chunk's offsets; the runtime's views make their typed arrays over a view's bytes (`over` in `luna.js`). A raw function that grows the memory (a large command or blob) replaces its buffer and empties every view over the old one, so the page side checks the buffer after each raw call, makes the views again at the same offsets and hands them to the runtime's `raw.rebind`.
- **Promises.** A browser runs microtasks only once the page's call stack is empty, after the whole frame; so on this backend a callback that returns a promise (an `async` `load`, `run`, capability or API entry) faults with `PANIC: a promise was still pending…` (§5.9 is corrected).
- **Choice.** `Backend::Browser` (`browser` in `script.list` and `LUNA_SCRIPT_BACKEND`) is built only for wasm32, where a trusted module runs on it unless `testing::with_backend` asks for QuickJS-NG; natively, asking for it fails the load naming the web build.
- **The demo** loads `examples/counter` on it. The counter's scale system now throws a `RangeError` when a scaled value passes u32, which faults the module; the smoke uses it.
- **Tests.** Natively: `esm.rs`'s tests evaluate function forms on QuickJS-NG (`imported_bindings_stay_live`, `every_export_form_reaches_the_importer`, `a_cycle_sees_the_other_modules_function_declarations`, `an_import_the_program_does_not_resolve_is_an_error`, `positions_in_the_function_map_back_to_the_module`); `the_browser_backend_runs_only_in_the_web_build`; `the_example_counter_faults_at_its_typescript_line_when_a_scaled_value_overflows`. In Chrome, `browser_smoke.py`'s `check_script`: the counter runs with `backend: browser` and changes the Registry each frame; the realm's `Math.random` and `Date` throw while the page's exist; `module.reload` keeps the counter, which counts on; a gain of 2^31 faults the module with `counter.ts:<line of the throw>`; it enables again. Exports of the demo's engine module that the smoke calls from the page: `script_paths` (a chunk calls another script module's API entry, sends and reads events, reads a blob a capability set and a symbol's name) and `script_memory_growth` (a 64 MiB blob command halfway through a chunk grows the memory; all 1,000 rows are written).
- **Gate** (`script_gate`, in Chrome through the smoke): the 100k-row two-column system takes 0.2 ms per frame on the Ryzen 9 9950X (median of 20 batches of 10 frames, in an App with only the script host; Chrome's timer steps by 0.1 ms; gate 0.4 ms). On the test machine, an Intel Core i5-14490F, it takes 0.40 ms in headless Chrome 155, and the gate is 0.8 ms; a `platform` module's system, whose stored NaNs the host makes the literal, takes 0.49 ms (`compiled-scripts.md` §11.5).
- **Where it differs.** Script files run as functions, not as ES modules from Blob URLs; one realm per script module load, not one created at `luna.script`'s load (§6.4 is corrected). A callback cannot return a promise on this backend (§5.9 is corrected). Raw functions copy text, bytes and ids through the engine's memory, so `chunk.get` and API calls cost more than on V8 (not gated here; S13 owns the fast paths). There are no wasm32 unit tests: the platform-independent part (`esm.rs`) is tested natively and the rest needs a browser, so it is in the smoke. DevTools show the function form under its file name; no source map to the TypeScript is attached yet.

### 6.9 As built (S13)

Runtime fast paths where the large-scale studies found avoidable costs (RES §10, `docs/research/scripting-aot.md` §4.1). Everything is in the shared runtime, the raw table or the transform, so every backend runs it; only the fast API binding is V8's.

- **Sends and records allocate nothing.** Each handle keeps one record buffer that every send, insert and spawn of it reuses: `encode(values, row)`, generated per layout as `get`'s reader is, copies the defaults back word by word and writes the fields the values object has (`in`, as before); the host copies the bytes before the call returns. A send without payload passes one shared empty buffer.
- **A chunk's sends are batched.** A chunk's `send` without payload is checked against the system's `sends` in the runtime (an undeclared channel is `DENIED` naming it, a violation that faults the module, as an undeclared term is) and written into a batch of 256 rows of the channel's layout; the raw `send_events(channel, records, count)` hands a batch to the host in one call, which checks the declaration once and queues every record. Batches go when `run` returns (when its promise settles, for an async `run`), when one is full, and before any other command or a send with payload, so commands keep their order and every channel its send order; a failed call drops them with its commands. Sends from capabilities, API entries and eval stay one call each (eval applies them at once). V8 also binds `events_send` as a fast API call, like `read_component`.
- **Events copy in bulk.** `read_events` builds its buffers as bytes (V8 collected the headers byte by byte) and copies payloads only when there are some.
- **Many small archetypes.** Column views are not cached per table: the host's batching (§6.7) already copies chunks of up to 256 rows into one call per 4,096 rows, so a frame over 4,096 archetypes makes a handful of calls into the script, not one per chunk. What remained was a vector allocated per batched chunk, now gone. Caching external buffers across calls would mean not detaching them, and a buffer a script kept could then reach a column after its table moved; detaching is what makes a kept reference harmless.
- **Inlined accessors** (`src/inline.rs`, a step of `transform` after oxc's transformer, for `.ts` and `.js` files alike). In a system's `run`, a view declared `const p = chunk.read(H)` or `chunk.write(H)`, with `chunk` the first parameter of a `run` given to `luna`'s `system()` and `H` a top-level `const` of `luna`'s `component()` with a literal layout (§5.10), takes its column arrays right after its declaration from the runtime (`view.__luna_column(slot, write, rebind)`: null while the view is unbound, and for writing unless the view is a plain write term), and its accessor calls in that function become indexing: `p.x(i)` becomes `c[i * 3]`, `p.setX(i, v)` becomes `c[i * 3] = v`. Setters are rewritten only as statements and only for handles the system's literal query lists in `write` (a read term's setter denies, a marked term's marks); a `for` loop whose `let` counter starts at an integer literal and changes only by `i++` computes each index its body uses once per iteration. Only numeric kinds (`u8` to `f64`); `bool`, `entity`, `u64` and `i64` fields, handles from contract modules or other files, calls in nested, async or generator functions (which may run when the view is unbound) and calls with another arity or spread arguments keep their calls. Each rewrite is the element the accessor indexes, so results do not change: the same conversions, a `TypeError` from an unbound view, the setters' own denial and marks. A JavaScript file the rewrite changes runs with a source map, as TypeScript does, so error positions stay the file's; a file whose text contains `__luna_` (the prefix of the names the rewrite adds) is left as written. On V8 the rewritten code runs as fast as the calls (0.150 against 0.151 ms per 100k-row frame, 0.35 ms either way over 4,096 archetypes), so every backend gets it; on QuickJS-NG it removes the calls (37.0 to 17.1 ms). **Columns that move.** On the browser backend a host call that grows the engine's memory moves every column within the call (§6.8). In a function that may reach the host (a call other than a view's accessors and `chunk.read`/`chunk.write`, `new`, a tagged template or an optional call, there or in a function nested in it) the columns are `let`s handed to the runtime with a `rebind` callback, which `raw.rebind` calls with the new arrays and the end of the call with null (a column kept past its call then throws, as the view's accessors do). Elsewhere they are `const`s: V8 keeps those in registers, while a variable a closure may set is reloaded on each use (0.20 against 0.16 ms per 100k-row frame, 0.63 against 0.35 ms over 4,096 archetypes). Should the memory move under `const` columns anyway (a getter or a `valueOf` calling the host), binding the view elsewhere throws, so the call fails instead of reading the old memory. The rewrite's names (`__luna_col…`, `__luna_at…`) differ from those of the browser backend's function forms (`__luna_i…`).
- **Gates** (release, pinned; Rust is the same system as a Rust module over the same Registry): 10% of 1M entities sending an event that a second system reads, on V8, 3.78 ms per frame against Rust's 1.57 ms (2.4×, gate 3×; 106 ms, 65×, before); 10k rows over 4,096 archetypes on V8, 0.168 against 0.076 ms (2.2×, gate 3×; 3.2× before), and 100k rows 2.1×; the 100k-row system on QuickJS-NG 17.1 ms (gate 20 ms). The other gates are unchanged: `chunk.get` 26.9 ns, an API call 0.080 µs on V8 and 0.74 µs on QuickJS-NG, `script.eval` 0.79 ms, transforming `turret.ts` 0.032 ms (the inlining step adds 5 µs).
- **Tests** (`tests/views.rs`, `tests/chunks.rs`, `tests/faults.rs`, `tests/gate.rs`): `every_numeric_kind_converts_as_its_typed_array_does`, `a_read_terms_setter_is_denied`, `a_view_kept_past_its_call_throws`, `views_in_nested_functions_and_objects_that_look_like_chunks_keep_their_meaning`, `an_error_after_inlined_accessors_names_its_line` and `typescript_views_are_inlined_too` on every built backend, `accessor_calls_of_a_view_whose_layout_is_in_the_file_become_indexing`, `every_send_and_insert_starts_from_the_defaults`, `a_send_to_an_undeclared_channel_is_denied_and_faults`, and the gates `events_from_a_tenth_of_a_million_entities_on_v8_stay_within_3x_rust`, `tiny_chunks_on_v8_stay_within_3x_rust` and `a_100k_row_two_column_system_takes_at_most_25_ms_per_frame_on_quickjs`.
- **Where it differs.** Column views are not cached per table (above). Handles from contract modules and other files are not inlined, since their layouts are not in the file; the contract module's descriptors could be handed to the transform if a gameplay system needs it. The events gate picks the senders by a component value, not by entity id: entity ids lie above 2^32, and the script's float modulo on them cost more than the sends. The `entity` setter stores the low word as it is (a `u32` store reduces it as `v % 2^32` did) instead of computing the float modulo. The browser backend (S5) gets the inlined code with the transform: in Chrome the 100k-row gate takes 0.19 ms per frame (0.2 ms with the calls; the timer steps by 0.1 ms), `script_memory_growth` writes all 1,000 rows through rebound inlined columns, and `script_paths` sends its events in batches through `send_events`.

### 6.10 As built (S8)

Script modules can be `platform`-deterministic, and a script module's own tests run on every built backend.

- **`luna.math`** (`src/runtime/math.js`). `sin`, `cos`, `tan`, `asin`, `acos`, `atan`, `atan2`, `exp`, `expm1`, `log`, `log1p`, `log2`, `log10`, `pow`, `cbrt`, `hypot`, `sinh`, `cosh`, `tanh`, `asinh`, `acosh` and `atanh`, ported line by line from the Rust `libm` 0.2 crate that `luna-physics`'s `cross-platform-deterministic` feature uses (FreeBSD msun; `cbrt` is CORE-MATH's correctly rounded one, its `fma`s computed exactly with Dekker's product). They read and write a double's words through a `Float64Array` and `Uint32Array` over one buffer (every luna target is little-endian) and use only arithmetic, `Math.sqrt`, `Math.abs` and `Math.floor`, which round the same on every engine. Two deviations from `libm`, both where ECMA-262 fixes a result C does not: `pow` of a NaN exponent and of ±1 to ±Infinity is NaN (C gives 1); `hypot` takes any number of arguments as `Math.hypot` does, folding more than two pairwise (with two, it is `libm`'s). Each script imports it as `math` from `luna` (`luna.math.sin`). The source is compiled when a script first reads `math`, through the runtime's private `Function`; QuickJS-NG would spend about 1.3 ms compiling it in every context, which put `script.eval` of `return 1` at 2.1 ms, so a context that never uses it never compiles it (the raw function `math_source` hands the text over). Until then `math`'s properties are getters that compile it and replace themselves with the functions.
- **`platform` modules.** `Program::build` takes the module's `determinism`; each backend's context runs the pruning (`backend::prelude`) and, for a `platform` module, sets a global the runtime takes as it starts: the runtime compiles `luna.math` at once and defines each of those names on `Math` as `luna.math`'s function, not writable and not configurable, before any script of the module runs. Replicas get the same. `**` and `**=` in any file of a `platform` module fail its load with the position (`a \`platform\` module computes powers with \`Math.pow\`…`), from a visit of oxc's AST in `transform` (`Transformed::power`): it is the engine's `pow`, which QuickJS-NG takes from the C library, and there is no global to replace it with.
- **Script module tests** (`src/testing.rs`, `raw.script_test` in `luna.js`, `eval::test`). `testing::check_script_module(make_app, dir)` reads the module's name from the one `<stem>.luna` in `dir` beside a `<stem>.ts` or `<stem>.js`, runs `check_module`, `check_docs` and `check_capabilities` on every built backend in Apps from `make_app` (which adds the module), then its tests; `testing::run_script_tests(make_app, module, files)` runs the tests among files given as text, as the web build has them. A test file is a `*.test.ts` or `*.test.js` in the module's directory; each `test_*` export runs in a fresh App with `t` (`Test` in `luna.d.ts`): `t.registry` (eval's `luna.registry`: reads, and writes applied at once), `t.api`, `t.invoke`, `t.update(n)` (`n` frames), `t.fixed(n)` (`n` fixed steps), `t.assert(ok, message?)` and `t.equal(actual, expected, message?)` (the same value or the same JSON). A test imports the module through its contract module, by the module's name, and may import its other files. Test files run as eval code with full host access (`Eval::test`, which alone may call the raw `step` that runs the App's frames or fixed steps from inside the call), on QuickJS-NG without limits, with `luna.math` for `Math` when the module is `platform`; the module under test runs on each backend in turn. A failure names the backend, file and test, and the message and stack with the test file's TypeScript positions (`on v8: counter.test.ts: test_…: Error: 3, expected 4\n    at equal (luna:…)\n    at test_… (counter.test.ts:12:26)`).
- **Examples.** `examples/counter/counter.test.ts` (counting, events, the gain, the fixed-step scale). `examples/orbit` (`example.orbit`, `determinism = "platform"`): bodies orbiting its singleton, a fixed-step system using `pow`, `sin`, `cos`, `atan2`, `hypot`, `exp`, `log1p`, `tanh` and `cbrt` over f64 fields, `orbit.spawn { count }`; `orbit.test.ts` checks the FNV-1a hash of every body's bits after 240 fixed steps of 64 bodies against the known `f6f07fed`, so the same test pins the result on QuickJS-NG and V8 natively and on the browser backend and QuickJS-NG in the web build.
- **The browser smoke.** The demo's engine module exports `script_tests`: the counter's and orbit's tests on the browser backend and on QuickJS-NG in the engine module (8 runs), and the FNV-1a hash of the orbit singleton's `snapshot_tree` after 200 fixed steps of 300 bodies on each; `check_script` requires no failure, 8 runs and the same hash on both.
- **Tests** (`tests/determinism.rs`, `tests/modules.rs`, `tests/gate.rs`). `luna_math_matches_the_rust_libm` and `luna_math_gives_the_same_bits_on_quickjs_and_v8` over the fixture `tests/fixtures/mathbits` (a script module whose capability runs one operation over 100,000 inputs and 54 special values into a blob of `[x, y, result]`): `research/scripting-bench/scripts/mathbits.js`'s inputs for every operation it had, the same spreads for `acos`, `log1p`, `log10`, `cosh` and the inverse hyperbolics, and wider ones for the large-argument reduction of `sin`/`cos`/`tan` (2^21 to 2^1023), `exp`/`expm1` over/underflow, `atan2` and `pow` with varying second arguments and `pow` of negative bases to integers; every result has the bits of `libm`'s (NaNs compare as NaN: engines do not keep payloads). `a_platform_module_sees_luna_math_for_math_sin` (and a module without `platform` keeps the engine's), `a_platform_module_gives_the_same_snapshot_on_every_backend` (the orbit's `snapshot_tree` hash; without `platform`, QuickJS-NG and V8 differ, so the test has teeth), `a_platform_module_may_not_use_the_power_operator`, `the_example_orbit_keeps_the_module_contract_and_passes_its_tests`, `a_script_test_failure_reports_its_typescript_position`; `check_script_module` of the counter and the turret now runs their directories.
- **Gate** (release, pinned, `--features v8`): `luna.math.sin` over the fixture's 100,000 inputs, 20 passes, 27.3 ms against the engine's `Math.sin` 27.5 ms (13.6 ns per call each; gate 3×). `script.eval` of `return 1` stays at 0.86 ms with `luna.math` compiled on first use.
- **Where it differs.** `check_script_module` takes `make_app` and the module's directory, not the directory alone: a module's requirements (the turret needs `luna.scene` and `luna.physics`) come from the App. Test files run on QuickJS-NG, the sandbox engine every build has, not on the backend under test: the module runs on each backend and the test drives it from outside, through the Registry and its contract, as an agent's eval does. `luna.math` also has `asinh`, `acosh` and `atanh`, which §6.6's list left out but which are as implementation-approximated as the others. `**` is refused in `platform` modules (§6.6 did not cover the operator).

### 6.11 As built (`js-engine.md` H3)

Script modules, their replicas, `script.eval` and the compiled form's glue run on `luna-js` natively when it is chosen: `LUNA_SCRIPT_BACKEND=luna`, or `testing::with_backend(Backend::Luna, …)`, puts trusted modules, sandboxed modules and evals on it. QuickJS-NG stays the default until the switch.

- **`src/luna.rs`**: `Backend::Luna` (`luna` in `script.list` and `LUNA_SCRIPT_BACKEND`), built natively only until H4. A runtime per script module load, per replica and per eval, each with one context, the copy of a template (`js-engine.md` §13.7). There are two templates per process, built on first use, one per determinism class (the engine's `Math`, or a `platform` module's): each holds the pruning, the raw object, the runtime (`luna.js`) evaluated with its handle-over, and the contract module. A raw function is a native function of the template whose data is its index in `raw::RAW`; it reads the module's state from its context's host data (`Shared`, and whether the realm compiles code from strings), so a copy needs nothing rebound. Its arguments are read from the values directly (numbers, strings, the bytes of an `ArrayBuffer`, an array of ids), and what it returns is made as values (bytes and an events batch as `ArrayBuffer`s).
- **Columns, API buffers**: a chunk call's entities, columns and marks, and an API entry's input and output, are external buffers over the host's memory (read terms, entities and the input read-only) detached when the call returns; a promise the call returns settles before they are detached.
- **Faults**: an uncaught exception becomes a `Fail` through `backend::thrown`, with its `status` when it has one; a value that is not an object is `PANIC: threw <its JSON>`. A termination is `LIMIT`: `ran out of fuel (N units per frame)`, `out of memory`, or `stopped`; a sandboxed module's stack overflow (`RangeError: Maximum call stack size exceeded`) is `LIMIT` too, and a trusted module's is the `RangeError` itself, as on QuickJS-NG. Jobs are drained after every entry call; a promise still pending then is `PANIC`.
- **Limits**: a sandboxed module's fuel is a `luna_js` fuel pool its replicas draw from, refilled to `fuel_per_frame` when a frame starts and before a capability call, in `luna-js` units (§12 of `js-engine.md`; a loop's turn is one) rather than QuickJS-NG's checkpoints; its memory is `memory_mb` MiB of `luna-js`'s accounted size; its stack is `luna-js`'s bound on slots and re-entries, not 512 KiB.
- **Code from strings**: a sandboxed module's realm compiles no code from strings (the `Function` constructor, indirect `eval`: an `EvalError`) unless `ScriptSettings.eval` is 1 (`a_sandboxed_module_on_luna_js_compiles_no_code_from_strings_unless_evals_are_on`); a trusted module's and an eval's always do. The runtime's generated readers compile through `__luna_function`, a native function that allows it for the one call. **Where it differs**: §6.7 said the `Function` constructor compiles code in a sandboxed module on every backend; on `luna-js` only with evals on, so `faults.rs`'s two tests of that constructor turn evals on.
- **`luna.math`**: the runtime takes `Math`'s functions as `math`'s on `luna-js` (the same bits) and does not compile `math.js` (`luna_math_on_luna_js_is_the_engines_own_math`); a `platform` module still refuses `**`. The orbit's hash is `f6f07fed` on both engines.
- **Calls back in**: a raw function that calls into compiled code whose trampoline calls the same module runs in the runtime already in use on that thread, under the lock its call holds.
- **Threads**: `luna.script`'s load says so on standard error when `RUST_MIN_STACK` is below `luna_js::limits::NATIVE_STACK` (1.75 MiB), the stack the job pool's threads need.
- **Tests**: `backends.rs`, `agents.rs`, `parallel.rs` (`fuel_is_shared_across_replicas` on both engines), `determinism.rs`, `faults.rs` and the luna-js gates in `gate.rs`; `testing::backends()` lists `luna-js`, so `check_script_module` checks every example on it. `LUNA_SCRIPT_BACKEND=luna cargo test -p luna-script` passes every test but two of `compiled.rs` (`array_methods_match_the_interpreter_at_edge_indices`, `new_array_checks_its_length_before_the_value_to_fill_with_is_evaluated`): the compiled form's `new Array(-1)` gives QuickJS-NG's error, `invalid array length` with the frame `at Array (native)`, where `luna-js` says `Invalid array length` and lists no frames of native functions; it moves to `luna-js`'s with the compiler's reference at the switch.
- **Gates** (release, pinned to the performance cores, Intel Core i5-14490F, three runs at load 3 to 9, QuickJS-NG in the same runs): the 100k-row two-column system **107.9 ms per frame** on `luna-js` (107.9 to 108.1) against QuickJS-NG's 22.0 ms: the gate of 25 ms **does not hold**; an API call from a chunk **6.21 µs** (6.16 to 6.25) against 1.06 µs: the gate of 0.74 µs **does not hold**; `script.eval` of `return 1` 0.45 ms (0.436 to 0.452) against QuickJS-NG's 2.04 ms, within its 0.79 ms. The interpreter, not the embedding, is what costs: a loop of 100,000 turns adding to a number takes about 20 ms on `luna-js` and 2.5 ms on official QuickJS in the same process, and a sampled profile spreads the time over decoding, dispatch and reference counts, with no one place to fix. Decoding an instruction's operands without a copy of a slice halved it (the system took 249 ms before). The interpreter's speed is the performance phase's (P1, P2).
- **Size** (`crates/luna-js/examples/hello.rs`, a runtime evaluating one expression, release, `--no-default-features`, stripped, against an empty binary built by `rustc -C opt-level=3`): **+4.14 MB** (4,480,624 against 336,744 bytes): the gate of 2.0 MB **does not hold**. Of the symbols, `luna_js` is 1.73 MB and oxc's parser, semantic analysis and visitors 0.71 MB.

### 6.12 As built (`js-engine.md` H4)

`luna-js` is the web module's second engine until the switch: built into it without Intl (`luna-script`'s wasm32 dependency has `default-features = false`), it runs sandboxed modules, evals and the tests' driver when `testing::with_backend(Backend::Luna, …)` asks for it, and trusted modules too then; by default the web module keeps QuickJS-NG for sandboxed modules and evals and the browser's engine for trusted modules. `testing::backend_on(web, chosen, sandboxed)` gives the choice of either build, read in this one (`luna_js_is_built_for_wasm32_and_runs_sandboxed_modules_there_when_chosen`); `testing::backends()` lists `luna-js` in both, so a module's tests run on it in the web module too.

- **The stack**: `luna_js::limits::NATIVE_STACK` lives in `crates/luna-js/src/stack.rs`, which build scripts include: `luna-js`'s links what it builds for wasm32 (the limits probe that runs under Node, and its wasm32 tests) with a stack of that size, and the demo's links the web module with that size and the 1 MiB a wasm32 module has by default on top (2.75 MiB). `the_web_module_s_stack_holds_the_native_stack_luna_js_needs`: in the probe the stack starts at `NATIVE_STACK` (wasm32's grows down from its size), a recursion through a getter opens `MAX_REENTRIES` re-entries and ends in a `RangeError`, and code nested as deep as the compiler takes it compiles, as natively. **Where it differs**: the size is the demo's build script's, not `build_web.sh`'s, so every build of the web module has it.
- **The demo's exports**: `script_tests` runs the example modules' tests on the browser backend, QuickJS-NG and `luna-js` (30 runs) and hashes the orbit's snapshot on all three; the hash equals native `luna-js`'s (`a_platform_module_gives_the_same_snapshot_on_luna_js_natively_and_on_the_web`, `a3a1ebf4e222f6d8`, the same natively on QuickJS-NG). `script_eval_on_luna_js` runs `return 1`, an eval that spawns a body and reads its `Transform`, and a loop given 100,000 units of fuel with `luna-js` chosen and with QuickJS-NG. `script_paths` and `script_memory_growth` run on the browser backend and sandboxed on `luna-js`; `script_gate` adds the 100k-row system sandboxed on `luna-js` (median of 5 frames, recorded).
- **The smoke** (`check_script`): 30 test runs and the three orbit hashes equal to native `luna-js`'s; the evals equal, the fuel-starved one `LIMIT` on both; the host calls and the memory growth on both backends. `check_script_jit` counts the typed tier's loads on `luna-js` too (18 test runs, 30 compiles linked), which links its functions there as on the other engines. Headless Chrome on the Intel Core i5-14490F: the 100k-row system sandboxed on `luna-js` 146 to 148 ms per frame (native 108 ms), the browser backend's 0.4 to 0.5 ms; under a load of 17 the browser's gate of 0.8 ms once read 1.18 ms, and passed on a quieter machine.
- **Sizes** (the demo's release web module after `wasm-bindgen`, `luna_demo_bg.wasm`, gzip `-9`): at the package's base, with QuickJS-NG and without `luna-js`, 33,703,493 bytes (11,279,129 gzipped); with both, 36,156,259 (12,107,412 gzipped): `luna-js` without Intl adds **2.45 MB, 828 KB gzipped**, against the gate of 1.6 MB and 600 KB, which **does not hold**. No Intl data comes with it (`luna-js`'s feature `intl` is off in the web build). Measured with QuickJS-NG in both builds, not left out by a build feature as the slice planned; Q2's build, without QuickJS-NG, gives the other side.

## 7. Reload, faults and threading

### 7.1 Reload

`module.reload` on a script module (or a dependency's reload) does what it does for any module (paradigm §10.6): dependents are unloaded, the module's systems, capabilities and API tables are removed, its contexts and replicas dropped; then `ScriptModule::load` reads and transforms the files again, evaluates them in a fresh context, runs `load`, components whose layout changed migrate by field name, dependents load again. State is whatever the Registry holds; module-level variables start empty. `luna.script` does not watch files; editors and agents call `module.reload`. *Amended by ADR 0044:* with `ScriptSettings.watch_ms` set, `luna.script` watches script modules' files natively, reloads the new source at the next frame boundary and rebuilds a compiled module's library in the background (`compiled-scripts.md` §8).

### 7.2 Faults

| Event | Result |
|---|---|
| a syntax error, an import outside the rules | load fails with the TypeScript position; the module is not loaded |
| an exception or a negative status from `load` | load fails |
| an uncaught exception from `run`, an API entry or a capability | `PANIC`; the module faults (`Module::faulted`; unloaded after the current system, dependents suspended) |
| `throw new luna.Status("INVALID", "…")` from a capability or API entry | that status to the caller; no fault |
| a declared-access or grant violation | `DENIED`; a system faults, a capability fails |
| fuel, memory or stack exhausted (sandboxed) | `LIMIT`; the module faults |

The fault message carries the TypeScript file, line and column and the JS stack; `script.list` keeps the last one.

### 7.3 Threading

- **wasm32**: everything runs on the one thread; parallel systems run serially, as for every module.
- **Native**: a parallel script system runs its parts on the pool (above the row threshold of `QueryState::wants_threads`, as for C and hot systems) through **replicas**: one more isolate (V8) or runtime (QuickJS-NG) per pool thread, made lazily, kept in a per-thread slot until the module unloads. A replica evaluates the module's transformed source and runs `load` in **replay**: each registration call returns the id the primary got for the same call in the same order and registers nothing; a call that differs faults the module. Systems' `run` functions are then the replica's own closures. Parts merge in chunk order, so results do not depend on replicas.
- Rule (in the guide, checked by the 1-versus-8-threads test of every parallel system): a parallel `run` writes nothing at module level, since each replica has its own.

### 7.4 As built (S7)

Natively, a script system declared `parallel` runs its query's row ranges on the job pool when they hold enough rows (`QueryState::wants_threads`, as for C and hot systems), each pool thread on its own replica of the module; on the web, and below the threshold, it runs serially as before.

- **Replicas** (`src/replica.rs`, `src/host.rs`). The module's `Host` keeps its replicas in a list indexed by the pool thread (`rayon::current_thread_index`). The first time a parallel system of the module goes to the pool, the host makes as many as the pool has threads (a larger pool later adds the rest), on the system's own thread before the pool starts, while the system holds the Registry, so a replica's load reads the Registry without racing the chunks. A replica is a `Host` of its own (its own call lock, running thread, scope and `Shared`, so re-entry is still refused per thread, and the runtime's batched sends and inlined columns' rebind callbacks are per context) around a fresh context from `Engine::replica`: QuickJS-NG makes a new runtime and context with the module's limits, V8 a new isolate; the browser backend makes none, and the system then runs serially. `Host::unload` drops them, so disabling, faulting and reloading the module drop its replicas, and the next parallel run after a reload makes new ones. `luna_script::testing::replicas(module)` counts the live ones.
- **Replay.** The module's own load logs each registration call it makes (`register_component`, `register_channel`, `blob_id`, `singleton`, `symbol_intern`, `register_system`, `register_capability`, `provide_api`, `use_api`: the function, its arguments as text, the result and the error text). A replica evaluates the entry file and calls `load()` in `Scope::Replay`: each registration call is compared with the log's entry at the same position and returns that entry's result (and its error, if it failed) without registering anything; a call with another function or other arguments, or a load that ends before the log does, faults the module with `INVALID: a replica of script module … registered differently from the module's load: \`register_component(…)\` where the module's load made \`register_component(…)\``. The other raw calls of a load (`symbolName`, …) read the Registry as it is when the replica is made. A replica's tables are the module's (`Shared::sibling`).
- **Runs.** `ScriptSystem::run_parallel` runs the query through `QueryState::par_chunk_commands`, new in `luna-ecs`: `par_for_each_chunk_with_commands` that returns the per-range command buffers in row order instead of applying them (`Commands::apply_all` is now public). Each chunk of a range runs on the replica of the thread that runs it, in a `Scope::Chunk` over the range's buffer, cut into calls of at most 4,096 rows; the ECS reads a chunk's `writeMarked` marks when its callback returns and stamps them per range, in row order. When every range is done, the buffers apply in row order, so spawns, commands and sends land as a serial run's do. The first failure (an exception, an undeclared access, `LIMIT`) stops the remaining chunks, faults the module and drops every buffer, as a serial run that fails applies none of its commands.
- **Fuel.** A sandboxed module's replicas share its fuel: one `Fuel` per module whose counter the interrupt handlers decrement atomically, refilled once per frame by `begin_frame`, so a frame's budget is the module's whatever the thread count. Each replica's runtime has the `memory_mb` cap of its own.
- **Guide.** `docs/guides/module-authoring.md` §5 and the `parallel` field in `luna.d.ts`: a parallel `run` writes nothing at module level; a replica runs `load` again, which must register the same things.
- **Tests** (`tests/parallel.rs`): `a_parallel_script_system_gives_the_same_snapshot_at_1_and_8_threads` (on every built backend: a fixed-stage system reading, writing and marking columns, reading a singleton with `chunk.get`, sending and spawning, and a second parallel system over `changed`; 40,000 rows, 30 steps, snapshot hashes equal and eight replicas at 8 threads), `a_replica_that_registers_differently_faults_the_module` (a load that names its component after a symbol interned only after the module loaded), `replicas_are_dropped_on_unload_and_rebuilt_after_reload` (disable, enable and reload), `fuel_is_shared_across_replicas` (a frame that would fit an eighth of the budget on each replica faults with `LIMIT`), and `a_throw_in_a_parallel_chunk_faults_the_module_and_applies_none_of_its_commands`.
- **Gates** (release, pinned to CPUs 0–11 of the Ryzen 9 9950X, one test at a time; other worktrees were using the machine, so the ranges below are across runs). The integrate system of §6.9 with `parallel` on, over 1M rows on QuickJS-NG: 170.6–176.1 ms on 1 thread, 24.1–36.0 ms on 8 (4.9–7.1×; gate 4×), 21.2–28.6 ms on 12 (RES §10's quickjs-par 19.9 ms). On V8: 1.47–1.56 ms on 1 thread, 0.50–1.05 ms on 12, against Rust's 0.141–0.146 ms on 12 threads on the same machine (RES's v8-par 0.426 ms): a range of 16,384 rows takes about 30 µs on V8, so the 62 ranges of a frame are done before half the pool's threads wake (4 to 6 of 12 took part in a profiled run), and replicas spend about 6 µs more per range than a serial call (V8's locker, the column buffers). The study's frame of eight systems over 1M entities (steer, flock, move, bounds, cull, regen, cooldown, count; every system but count parallel) on 12 threads: V8 9.90–12.0 ms per frame (RES's v8-par 9.34 ms, rust-par 3.58 ms), QuickJS-NG 328–395 ms (RES's quickjs-par 249 ms; the script reads `chunk.get` and views where the study's indexed bare typed arrays).
- **Where it differs.** Replicas are made together on the system's thread when a parallel run first needs them, and kept in a list by pool thread index, not made one by one on each pool thread in a thread-local slot: the Registry is the system's then, and a list can be dropped at unload from any thread. Only registrations are replayed (§7.3 says "each registration call"); a load's reads see the Registry at the time. A script's provided `chunk` API entries still run on the module's own context one call at a time (§5.12): replicas run systems only. A parallel run does not batch small chunks (§6.7): each range is rows of one table. A spawn in a parallel run returns a provisional id (as a parallel Rust system's buffer does), which is above 2^53 and which later commands of the same run do not accept; spawn with all the components in one call.

## 8. Agents: `script.eval`, `script.describe` and the catalog (R12.4)

### 8.1 `script.eval`

`script.eval { code, timeout_ms?, memory_mb? } -> { value, logs }` is a destructive
debugging capability. Set `ScriptSettings.eval = 1` to enable it. The default is off.

- `code` is a JavaScript function body. Use `return` for the result. Native V8 runs it
  as an async function and can await work that settles during the call. The browser
  runs it synchronously.
- Import handles from the contract module of any module in the App, including disabled
  and faulted ones. Read and write Registry data through `luna.registry`. Writes apply
  at once, including writes to module outputs. Use the Registry's operations to change
  managed data. An eval may send to any channel and call any enabled API table with
  `luna.api(name)`.
- `luna.invoke(id, args)` can call every capability area, including `module` and `ecs`.
  Calls to `script.eval` from within a running eval return `DENIED`.
- Native V8 defaults to a 60,000 ms deadline per call and a 64 MiB heap limit. Both
  targets use `memory_mb` for parsing. The browser uses its own execution limits.
  A reached limit returns `LIMIT`. Earlier writes stay applied.
- The result contains the JSON value and the first 1,000 console lines. Entities are
  numbers, BigInts are strings and `undefined` is null.

### 8.2 `script.describe`

`script.describe { module? | api? | component? | channel? } -> { declarations, docs }`: the generated TypeScript declarations (§5.7) of one contract module, API table, component or channel, with each item's doc summary and its eval example. With nothing given, it returns `luna.d.ts`. An agent's loop is `luna_search` → `script.describe` → `script.eval`.

### 8.3 Catalog migration

1. **S4**: eval and describe land; every API table and every enabled module's contract is reachable from eval.
2. **S9**: every per-feature capability that is a verb over data or an API entry gets that API entry (where it has none) and an eval example in its doc entry; the capability is marked `deprecated` with the eval snippet as its replacement. `docs.search` ranks eval examples above deprecated capabilities.
3. **S10**, one minor version later: the deprecated capabilities are removed; the smoke tests (`mcp_smoke.py`, `browser_smoke.py`) drive the engine through eval.

What stays in the catalog: `script.eval`, `script.describe`, `script.load`, `script.list`; `docs.search`, `docs.get` (and the bridge's `luna_search`, `luna_describe`, `luna_read_doc`); `module.list`, `module.load`, `module.reload`, `module.enable`, `module.disable` (they act on the module set at the boundary); and what an eval cannot do from inside a frame boundary: `ui.screenshot` and the readbacks behind it, `platform.input.simulate` and the other simulated platform input, `agent_link.get`. S9 adds capabilities that are neither a verb over Registry data nor an API entry: they act on what the Registry does not hold (the schedule, a module's counters, the simulation, files, the window and the operating system), and eval reaches them through `luna.invoke` (§8.5 lists them). R6's "every feature has an MCP capability" becomes "every feature is reachable through eval" (R12.4).

### 8.4 Implementation

`src/eval.rs` wraps the JavaScript as a function in `eval.js`. It moves import
declarations outside the function and maps positions back to the original text.
A fresh host runs the function with pruned script globals. Its invoke scope applies
commands after each raw call. The App checks for recursion at capability dispatch,
which covers calls through another capability.

`src/describe.rs` returns declarations from `luna.d.ts` and the App's contracts.
The `docs` list covers each returned component, channel or API entry and includes
its summary and eval examples. An unknown or disabled module returns `NOT_FOUND`.

`tests/agents.rs` exercises diagnostics, limits, API tables, module enabling and
snapshot restoration. The release gate in `tests/gate.rs` times a trivial eval
through `App::invoke`. The bridge's agent loop uses `script.describe` and
`script.eval`. The demo enables eval and its smoke tests exercise Registry edits
and API calls.

### 8.5 As built (S9)

Every capability of the demo App's modules is either deprecated in favour of eval code or on the keep list; S10 removes the deprecated ones.

- **Deprecating.** `CapabilityDesc::replaced_by_eval(snippet)` sets `deprecated` to ``Use script.eval: `<snippet>`; the doc entry's eval example shows the whole call.`` The capability's doc entry gains a `lang = "eval"` example with the whole code, and `docs.get` fills the entry's `deprecated` from the descriptor. 56 capabilities:
  - **Core:** `ecs.get`, `ecs.set`, `ecs.query`, `ecs.spawn`, `ecs.despawn`, `ecs.attach`, `ecs.detach`, `ecs.event.read` become the `luna.registry` call of the same name (`events` for `event.read`); `ecs.child.list` calls `luna.registry.children(e)`; `ecs.singleton.get` is `luna.registry.get(luna.registry.singleton(name), C)`.
  - **`luna.renderer`:** `render.debug_view.set`, `render.lod_threshold.set`, `render.occlusion.set` and `render.backface_culling.set` set `RenderSettings` on the `luna.renderer` singleton; `render.material.set` spawns or sets `Material`; `render.mesh_sphere.create` and `render.checker_texture.create` are the entries `sphere` and `checker` of the new table `luna.renderer.procedural.v1`.
  - **`luna.scene`:** `scene.instantiate` is `luna.scene.v1.instantiate`.
  - **`luna.physics`, `luna.physics_hair`:** `physics.body.create` spawns `Transform`, `RigidBody` and `Velocity` with a shape entity whose shape blob `luna.physics.codec.v3` `decode` makes from the shape's JSON in the blob `luna-scene::value` (the same codec entity files use; v1 read JSON, v2 the `.luna` value text from A4 to F2), and `physics.character.create` does the same with `Character` and `CharacterInput`; `physics.body.get`, `physics.ray.cast`, `physics.shape.cast`, `physics.overlap.query` and `physics.impulse.apply` are entries of `luna.physics.query.v1`; every `*.remove` is a despawn (`physics_hair.remove` removes `PhysicsHair`); `physics.velocity.set` sets `Velocity`; `physics.layer.get` and `physics.layer.set` read and set `PhysicsLayerTable` on the `luna.physics` singleton; the `physics.constraint.*` capabilities and `physics.constraint_motor.set` spawn, read and set `PhysicsJoint`, the kind component (`PointJoint`, `HingeJoint`, …) and `JointState`; `physics.character.get` and `physics.character.move` read `CharacterState` and insert `CharacterInput`; `physics.vehicle.get` and `physics.vehicle_input.set` read `VehicleState` and each wheel child's `WheelState` and insert `VehicleInput`; `physics.soft.get` and `physics.soft_pin.set` read `SoftBodyState` and the blob `luna-physics-module::vertices` and set the blob `luna-physics-module::soft_pins`; `physics.ragdoll.get` reads `RagdollState` and the parts' `Transform`; `physics_hair.create` spawns `PhysicsHair`.
  - **`luna.ui`:** `ui.get`, `ui.set`, `ui.parent.set` and `ui.event.read` are `luna.registry` reads, sets, `attach`/`detach` and `events(UiEvent, since)`; `ui.tree.get` walks the `Hierarchy` of the screen roots (`query(UiRoot, UiNode)`) reading `UiKind` and `UiRect`; `ui.spawn` spawns an entity with `UiKind` (the kind's symbol) and attaches it under the parent, and the UI makes it a node of that kind at the next frame, keeping the values it already has.
  - **`luna.platform`:** `platform.actions.list` and `platform.actions.set` are the `Action` entities under their `ActionSet`, with the bindings one per line in the blob `luna-platform-module::bindings`.
- **Kept** (`KEEP` in `examples/fps-and-replay/tests/catalog.rs`; eval reaches each through `luna.invoke`): §8.3's list, with `physics_hair.get` (a GPU readback), `ui.input.click` (simulated input) and `docs_http.get` (a link out, as `agent_link.get`); what the Registry does not hold: `schedule.list`, `ecs.component.list`, `ecs.symbol.list`, `render.frame.describe`, `ui.layout.explain` and the counters `render.stats`, `ui.stats`, `physics.stats`; the whole Registry or a module's whole state, and running fixed steps: `ecs.snapshot.save`, `ecs.snapshot.restore`, `physics.state.save`, `physics.state.restore`, `physics.step`; files and formats: `asset.import`, `scene.load` and `scene.save` (JSON scenes go through the codec tables, which a Rust API entry cannot call: it gets the Registry, not the API broker; the binary forms are `luna.scene.v1` `load` and `save`); the window and the operating system: the other `platform.*` capabilities; builders from a preset and verbs on the simulation's copy of an object: `physics.soft.create`, `physics.ragdoll.create`, `physics.vehicle.create` (nested JSON settings no record layout holds), `physics.ragdoll.enable`, `physics.ragdoll_pose.set`; and the settings the physics module keeps outside the Registry: `physics.gravity.set`, `physics.settings.set`, `physics.pause`, `physics.debug_draw.set`, `physics.group_filter.create`, until they become the `PhysicsSettings` data of `physics.md` (a gap in `docs/checklist.md`).
- **Search.** `docs.search` (and so the bridge's `luna_search`) ranks a deprecated entry (its entry's or its capability's `deprecated` is set) after every other hit, so what replaces it (a component, an API entry, an eval example) comes first; an exact id or title still ranks first, and a listing keeps id order.
- **Eval examples are run.** `check_docs` runs an entry's `lang = "eval"` examples through `script.eval` on a fresh App from `make_app` when that App has `script.eval`, and skips them otherwise (the module crates' own tests have no script host). `every_deprecated_capability_has_a_running_eval_example` runs every deprecated capability's eval examples on the demo App with eval on, after one frame and one fixed step: the physics query entries read the simulation as of the last fixed step, and the UI has been laid out.
- **The core's contract module** exports the components and channels every Registry registers before any module loads (`Hierarchy`, `Prefab`, `Disabled`, …), as `check_docs` already counted them the core's, so eval imports `Hierarchy` from `luna.core`.
- **Text in blobs.** QuickJS-NG has no `TextEncoder` or `TextDecoder`; the examples write ASCII text into a blob with `Uint8Array.from(text, (c) => c.charCodeAt(0))` and read it with `String.fromCharCode(...bytes)`.
- **Tests:** `every_deprecated_capability_has_a_running_eval_example` and `every_kept_capability_is_on_the_keep_list` (`examples/fps-and-replay/tests/catalog.rs`), `search_ranks_eval_examples_above_deprecated_capabilities` (`luna-app/tests/docs.rs`), `eval_examples_run_through_script_eval_on_a_fresh_app_that_has_it` (`luna-app/tests/docs_check.rs`), `the_core_exports_what_every_registry_registers` (`luna-app/tests/core.rs`), and for the new table `the_procedural_table_makes_a_sphere_mesh_and_a_checker_texture` and `the_procedural_table_describes_the_entries_rust_calls` (`luna-renderer/tests/module.rs`); `abi_append_only.rs` checks its lock.
- **Where it differs.** The keep list is longer than §8.3 first said (§8.3 is amended): a capability that is neither a verb over Registry data nor an API entry stays, reachable through `luna.invoke`, instead of gaining an API entry; the one new table is the renderer's, whose builders take a few numbers. `ui.spawn` needed no new entry, since a `UiKind` entity becomes a node at the next frame. `docs.search` demotes deprecated entries rather than ranking eval examples as hits of their own.

### 8.6 As built (S10)

The 56 deprecated capabilities are gone, with their handlers, schemas and doc entries; there are no aliases and no "removed" errors, so an old id is an unknown capability (`NOT_FOUND`, with suggestions). The demo App's catalog went from 114 capabilities (58 kept, 56 deprecated) to 53, `KEEP` in `examples/fps-and-replay/tests/catalog.rs`: §8.5's keep list without the five physics settings capabilities.

- **Physics settings are Registry data.** `physics.gravity.set`, `physics.settings.set`, `physics.pause`, `physics.debug_draw.set` and `physics.group_filter.create` went too. The `luna.physics` singleton holds `PhysicsSettings` (gravity, `paused`, collision steps and the solver and sleep settings; the module clamps what it reads and leaves the component as written, and puts a removed one back) and `PhysicsDebugSettings` (one flag per thing debug drawing shows, plus the colors); a collision group filter is an entity under the singleton with `PhysicsGroupFilter { handle, sub_groups }` and its colliding pairs in the blob `luna-physics-module::group_filter_pairs`. `RigidBody` gained a `Default` (a dynamic body on `LAYER_MOVING` with `RigidBody::new`'s material, damping, `gravity_factor` 1 and all degrees of freedom), so `luna.registry.spawn([[RigidBody, { shape, motion_type }]])` makes a working body.
- **Eval examples moved** onto the entries of the components, channels and API entries they use; `every_eval_example_runs_on_the_demo` runs every `lang = "eval"` example of every entry the demo App documents. The core's operation guide `op.ecs.edit_entities` is the eval replacement for the `ecs` data capabilities, and the hierarchy examples sit on `luna-ecs::Hierarchy`.
- **Imports.** An eval imports the contract module of any module of the App, enabled, disabled or faulted: a module that is not running keeps its data, and an agent repairs it before enabling the module again (the browser smoke resets a faulted script module's `Gain` this way). An unknown name is still `INVALID_ARGS`.
- **Text.** The `luna` runtime exports `utf8(text) -> Uint8Array` and `fromUtf8(bytes) -> string` (declared in `luna.d.ts`), since QuickJS-NG has neither `TextEncoder` nor `TextDecoder`; they encode all of Unicode, where §8.5's examples handled ASCII only.
- **C.** C functions that invoked a removed capability call the module's Rust code (`luna_ui::set_props`, `luna_platform_module::set_actions`, the physics functions over the new components); the ABI is unchanged. `luna_app_add_module` takes `luna.script`, so a C program can turn eval on (`luna-script::ScriptSettings`). Components, channels and blobs registered while a C module is open belong to that module's contract, as a Rust module's load does (`App::with_module` records what its closure registers), so `import { Health } from "game.combat"` works for the C build of the gameplay example.
- **Agents and smokes.** The gameplay example's agent path (`an_agent_with_the_hot_module_passes_the_damage_zone_behaviour`) and all four builds read and write through `script.eval`. `mcp_smoke.py` and `browser_smoke.py` spawn bodies as shape entities plus `RigidBody`, raycast through `luna.physics.query.v1`, turn on `PhysicsDebugSettings`, move the camera, read the UI and the script module's counters through eval; the advanced scene is one eval, `scripts/advanced_scene.ts`, granted `{ "registry_write": ["*"], "invoke": ["physics"] }` for the preset builders.
- **Tests:** `the_catalog_holds_only_the_keep_list` and `every_eval_example_runs_on_the_demo` (`examples/fps-and-replay/tests/catalog.rs`), `eval_turns_text_into_utf8_bytes_and_back`, `eval_cannot_restore_a_registry_snapshot_even_with_the_ecs_area_named` and `eval_repairs_the_data_of_a_module_that_is_not_running` (`luna-script/tests/agents.rs`), and the gameplay behaviour in its four builds.
- **Where it differs.** §8.3 planned the move without the physics settings; they needed the `PhysicsSettings` data of `physics.md` first, built here. Eval's import rule is wider than §8.1 said (amended there).

## 9. Tests

- **Module tests run on every built backend.** `luna_script::testing::check_script_module(dir)` loads a script module into a test App on QuickJS-NG and, when built, on V8, and runs `check_module`, `check_docs`, `check_capabilities` and the module's `*.test.ts` on each. A test file exports `test_*` functions that get a `t` with the App's `luna.registry` (as in eval), `t.update(n)`, `t.fixed(n)` and asserts; the Rust test fails with the script's TypeScript position. `cargo test --workspace` runs QuickJS-NG (V8 is off by default, §11.2); the acceptance of every slice that touches a backend also runs `cargo test -p luna-script --features v8`; `browser_smoke.py` loads the example script modules on the browser backend and runs their tests there. QuickJS-NG and V8 differ in their `Math` results (§11.3), so running on both is what catches a module that claims more determinism than it has. As built: §6.10 (`check_script_module(make_app, dir)`; test files run on QuickJS-NG against the module on each backend).
- **Determinism.** Every parallel script system is tested at 1 and 8 threads (snapshot hash after N fixed steps, as `examples/fps-and-replay/tests/determinism.rs` does). A `platform` script module is run on QuickJS-NG and V8 natively and in the browser smoke, and its snapshot hashes after N fixed steps must match. `luna.math` is tested with `scripts/mathbits.js`'s inputs to give the same bits on QuickJS-NG, V8 and Chrome, and against the Rust libm.
- **Gates** (release, pinned, `#[ignore]`): a 100k-row two-column script system in chunks of 4,096 rows on QuickJS-NG ≤ 25 ms per frame on the test machine, an Intel Core i5-14490F (22.2 ms there; on the Ryzen 9 9950X, where the gate was first set at 20 ms, 17.1 ms with the accessors inlined by the transform, §6.9, and 35.6 ms through accessor calls before S13; RES's 15.8 ms, 13.5 ms on the S1 machine, is a loop over bare typed arrays) and on V8 ≤ 0.5 ms (0.15 ms; the V8 gates of §6.7 and §6.9 also time tiny chunks, `chunk.get`, API calls and events against Rust); `script.eval` of `return 1` ≤ 5 ms end to end; browser numbers are checked by `browser_smoke.py` with a 2× margin: against §11 and RES §8.3 at first, since #518 against the median on the test machine (0.40 ms for the 100k-row system, gate 0.8 ms).

## 10. Where the code goes

| Crate | Change | Slices |
|---|---|---|
| `luna-app` | `Build::Script`; the hot host's three checks made public (§4.5); `add_linked_module`, `Build::Linked` (§2.2) | S1, S12 |
| `luna-abi` (SDK) | `luna_module!` emits `linked()` instead of exports on wasm32 or with feature `linked` | S12 |
| `luna-script` (new) | module `luna.script`, `ScriptModule`, the runtime, QuickJS-NG, V8 and browser JS backends, oxc transformation, contract modules, declarations, eval, describe, testing | S1–S8 |
| `luna-abi` | the append-only test also walks script modules' `api/` directories | S3 |
| `luna` | the default plugin gains `luna.script` | S1 |
| `fps-and-replay` | a script module in the demo; the browser smoke runs it; the web build's list of linked source modules | S5, S11, S12 |
| hot example crates | build as rlibs too; their tests run them linked and as shared libraries | S12 |
| every module crate | API entries and eval examples for its capabilities, deprecations, removals | S9, S10 |
| `luna-mcp` | docs and ranking only; the four tools stay | S9 |

## 11. Measurements and answers to the open questions (RES §9.5)

Same machine as the research (Ryzen 9 9950X; Chromium 157.0.8103.38; native runs pinned with `taskset -c 0-11`); each cell is the median of three runs, with the range across runs in parentheses where it matters. Sizes are of the bench's engine-side web module after wasm-bindgen, without wasm-opt (none is installed on the build machine), against the module with no runtime (100,348 bytes, 32,422 gzipped).

### 11.1 The TypeScript transformer and its size in the web module

The sample is `scripts/turret.ts`, a 3.5 KB script module in the shape of §5.2 (component, channel, system, API table, capability, a class, generics). Both outputs were checked to keep the code and drop every type.

| Transformer | web module, added | added, gzipped | strip time, native | strip time, Chrome |
|---|---|---|---|---|
| **oxc** 0.158 (parser, semantic, transformer, codegen) | **+2.50 MB** | **+746 KB** | **0.020 ms** | **0.05 ms** (0.045–0.07) |
| swc `swc_ts_fast_strip` 60, strip-only | +5.64 MB | +1.38 MB | 0.035 ms | 0.06 ms (0.055–0.08) |
| swc `swc_ts_fast_strip` 60, transform mode | (same crate) | | 0.069 ms | 0.13 ms |
| QuickJS-NG, for scale | +1.11 MB | +406 KB | | |
| `luna-js` without Intl, which replaced it (the demo's web module, scripting §6.12) | +2.45 MB | +828 KB | | |

**Answer: oxc.** It adds less than half of swc's size to the web module (746 KB against 1.38 MB gzipped) and is the faster of the two in both places. swc's strip-only mode would have kept every line and column without a source map, at the price of erasable syntax only and 2.3× the size; oxc keeps full TypeScript syntax and maps positions through its source map, and its module record gives the import list the script host needs (§5.1, §6.4). Transformation costs far less than creating a context (0.7 ms), so it is done on every load and eval, without a cache.

### 11.2 V8: linked by default or behind a feature

V8 adds 47.7 MB to a stripped native binary (RES §3.3) against 46.0 MB for the whole native demo today (`fps-and-replay`, release, stripped; 58.5 MB unstripped), so it would double the binary, and the `v8` crate links a prebuilt static library downloaded at build time. QuickJS-NG gives every native build the full script feature set (trusted and sandboxed modules, eval) at 15.8 ms per 100k rows where V8 needs 0.17 ms (RES §3.1).

*Superseded by ADR 0044 and ADR 0050:* V8 is removed, by slice E0 of `js-engine.md`.

**Answer: behind the feature `v8`, off by default.** A game that runs heavy per-frame script systems natively turns it on; the default build, the tests of `cargo test --workspace` and C embedders do not carry it. Every slice that touches a backend also runs its tests with `--features v8` (§9).

### 11.3 Backend coverage in module tests and `platform` determinism

`scripts/mathbits.js` hashes 100,000 results per operation (in 100 blocks of 1,000) on QuickJS-NG natively (glibc's libm under it), V8 15.2 natively with and without its JIT, Chrome 157's JS engine, and QuickJS-NG compiled into the web module (wasi-libc's libm under it). Blocks of 1,000 results that differ from QuickJS-NG natively:

| Operation | V8 (JIT and `--jitless`) | Chrome | QuickJS-NG in the web module |
|---|---|---|---|
| arithmetic `(x·1.0001 + 0.5)/3.3 − x²`, `sqrt`, `fround` | 0 | 0 | 0 |
| `sin`, `cos`, `tan` | 72, 74, 91 | 72, 74, 91 | 100, 100, 100 |
| `asin`, `atan`, `atan2` | 67, 1, 1 | 67, 1, 1 | 99, 61, 61 |
| `exp`, `expm1`, `log`, `log2` | 62, 55, 6, 10 | 62, 55, 6, 10 | 55, 27, 0, 1 |
| `pow`, `cbrt`, `hypot`, `sinh`, `tanh` | 0, 0, 100, 32, 0 | 0, 0, 100, 32, 0 | 50, 100, 8, 100, 1 |

- Arithmetic, `sqrt` and `fround` agree everywhere: f32 component math written with them is `platform`-deterministic on every backend.
- V8 with and without its JIT and Chrome agree on everything (one `ieee754` implementation); QuickJS-NG follows the C library under it, so **the same engine disagrees with itself between native and web**, and with V8 on most transcendentals.

**Answers.** Module tests run every script module on QuickJS-NG (always) and on V8 (when built), and the browser smoke runs the example modules in Chrome; running on two engines is what exposes a module whose results depend on `Math`. `platform` is reachable only with `luna.math` (§6.6), checked by comparing snapshot hashes across QuickJS-NG, V8 and Chrome (§9). Context creation costs about 0.7 ms on QuickJS-NG and 1.7 ms on V8 (RES §3.1), so running each test on both backends adds milliseconds, not minutes.

### 11.4 The script realm on the web

The research's JavaScript path ran in the page's own realm. The same bench script in a same-origin iframe (a realm of its own, reading the engine's memory and calling its exports across the boundary):

| | page realm | separate realm |
|---|---|---|
| 100k-row chunk pass | 0.20 ms (0.195–0.20) | 0.195 ms (0.195–0.195) |
| `mandel` | 0.47 ms | 0.465 ms |
| allocation p50 | 0.095 ms | 0.095 ms |
| script → engine export call | 3.4 ns | 6.2 ns |
| engine → script through a numeric import | 5.9 ns | 7.7 ns |
| engine → script through `js_sys::Function` | 57.9 ns | 59.4 ns |

**Answer:** the script realm costs nothing measurable on work inside the script and 2–3 ns per call across the boundary, which per-chunk calls do not notice; it lets the host prune globals (§6.6) without touching the page, so the browser backend uses it.

### 11.5 Not answered here

The research's question "fuel for wasm modules on the browser's engine" belonged to the compiled-module path, which no longer exists (see "Scope"): wasm hot modules are removed, and the only sandbox, with its fuel, is QuickJS-NG's (§6.2).

## 12. What this design does not do

- No change to native hot modules or the C ABI; no wasm hot modules (removed by #176).
- No debugger integration (V8's inspector and the browser's DevTools work as they are; QuickJS-NG has none, RES §6).
- No per-module trust list (§4.4), no file watching (§7.1; *amended by ADR 0044:* development watches files, `compiled-scripts.md` §8), no caching of transformed source.
- No script host running as a wasm module and no `module_begin` / `module_end` host functions (§4.2).

## 13. Implementation slices

Each slice is a ticket draft in [scripting-slices/](scripting-slices/). Order: `luna.script` on QuickJS-NG first; S1 and S12 start once #176 (removing wasm hot modules) has merged, since both touch the native module host it edits.

| Slice | Title | Depends on |
|---|---|---|
| [S1](scripting-slices/S1.md) | `luna.script` on QuickJS-NG: JavaScript script modules | — |
| [S2](scripting-slices/S2.md) | TypeScript with oxc, contract modules and generated declarations | S1 |
| [S3](scripting-slices/S3.md) | Script data access beyond the query, and API tables provided and used | S2 |
| [S4](scripting-slices/S4.md) | `script.eval` and `script.describe` | S3 |
| [S5](scripting-slices/S5.md) | Browser JS backend in a script realm | S3 |
| [S6](scripting-slices/S6.md) | V8 backend | S3 |
| [S7](scripting-slices/S7.md) | Parallel script systems on replicas | S6 |
| [S8](scripting-slices/S8.md) | Determinism: `luna.math` and script module tests on every backend | S5, S7 |
| [S9](scripting-slices/S9.md) | Catalog migration I: API entries, eval examples, deprecations | S4 |
| [S10](scripting-slices/S10.md) | Catalog migration II: removing the deprecated capabilities | S9 |
| [S11](scripting-slices/S11.md) | Gameplay in TypeScript, guides and paradigm text | S8 |
| [S12](scripting-slices/S12.md) | Web: link source modules statically into the wasm build | #176 |

The compiled form, mixed modules, projects, compile on save, V8's removal and hot updates are slices T1–T9 of [`compiled-scripts.md`](compiled-scripts.md) §17. `luna-js`, which replaces QuickJS-NG and V8, the typed tier and the compiler's JavaScript input are the slices of [`js-engine.md`](js-engine.md) §19; V8's removal is its E0, and compile on save and hot updates are not built.
