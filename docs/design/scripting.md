# Scripting: `luna.script`, TypeScript script modules and wasm executors

Resolves the design ticket of map #166 (#175). Requirements R12.0–R12.4 and, through them, R1.2, R3, R6, R7 and R11.1a. Evidence: [scripting research](../research/scripting.md) (RES §n; §8 is the recommendation, §9 the sketch this document starts from) and the measurements of §11 (harness `research/scripting-bench/`, `scripts/design_run.sh`). Written against the as-built [paradigm](paradigm.md), [modules](modules.md), ADR 0022 and ABI 2.5 (`crates/luna-abi/abi.json`). Decision record: [ADR 0023](../adr/0023-scripts-are-typescript-modules-and-wasm-runs-on-the-best-executor-per-target.md). Implementation slices: [scripting-slices/](scripting-slices/) (S1–S14, §13).

Where this document says "today", it describes the code at the commit of this design; "as built" sections are added by the slices.

## 0. The design in twelve points

1. **Two authoring paths, one module contract.** Compiled modules (Rust and any language that emits a plain wasm32 module) stay `.wasm` hot modules. Script modules are TypeScript. Both are modules under paradigm §2.3: manifest, data contract, systems over declared queries, API tables, capabilities, grants, limits, faults, reload.
2. **One seam: the executor.** The hot host in `luna-app` runs a hot module's code through an `Executor`: native library, wasmi, wasmtime, the browser's WebAssembly engine, and the three JavaScript engines. An executor implements the module ABI's exports (`load`, `run_chunk`, `invoke`, `api_call`, `unload`) and binds the host ABI's functions to the host's one implementation of them. Everything the host checks (declared access, grants, ownership, faults) stays in one place and applies to every executor (§2).
3. **wasm runs on the best executor of the target.** The browser's WebAssembly engine on the web, wasmtime with Cranelift natively, wasmi where no JIT is allowed and as the reference. The module format and ABI do not change (§3).
4. **`luna.script` is a static module.** It registers a **module loader** for `.ts` and `.js`, so `module.load`, `module.reload` and `App::load_hot_module` load script modules like any hot module; each script module is a child module whose manifest requires `luna.script` (§4).
5. **A script module is an ES module with a sidecar manifest.** `turret.ts` and `turret.toml`; it exports `load()` and registers its components, channels, systems, API tables and capabilities through the `luna` module, the TypeScript face of the host ABI (§5).
6. **Per-frame work is chunk callbacks over typed views.** `run(chunk)` once per chunk; `chunk.read(Transform)` returns a view whose accessors read the POD columns in place (§5.4).
7. **Three JS backends, chosen by target and trust.** Trusted script modules run on the browser's JS engine on the web and on V8 natively when the `v8` feature is on; sandboxed ones (and every module on a build without V8) run on QuickJS-NG, natively and compiled into the web module, with deterministic fuel, a memory cap and a stack limit (§6).
8. **Determinism.** Script globals that read time, randomness or the collector are removed. Arithmetic, `Math.fround`, `Math.sqrt` and typed-array rounding agree across engines; the transcendental `Math` functions do not (§11.4), so a `platform` script module gets `luna.math`, which computes them from basic arithmetic (§6.6).
9. **Reload keeps state in the World.** Module-level variables are a cache rebuilt by `load`; reload drops the contexts, strips and evaluates the new source, runs `load`, and migrates changed layouts by field name (§7).
10. **TypeScript is stripped, not compiled.** swc's strip-only mode replaces type syntax with spaces, so every error position in the JavaScript is the source's; script modules use erasable syntax only (§5.1, §11.2).
11. **Agents script the engine.** `script.eval` runs TypeScript in a fresh QuickJS-NG context at the invoke boundary with the eval's grants, and `script.describe` returns the TypeScript declarations of a module, API table or component; per-feature capabilities become API entries with eval examples and leave the catalog (§8).
12. **Every rule has a check.** Module tests run every script module on QuickJS-NG, on V8 when built, and in the browser smoke; `platform` modules compare snapshot hashes across backends; parallel systems compare 1 and 8 threads (§9).

## 1. Script concepts are paradigm concepts

Every script-facing concept is an existing paradigm concept seen from TypeScript. The table is the complete list; anything not in it is not part of the script API.

| In a script | Paradigm concept | Host ABI underneath |
|---|---|---|
| the script module (`turret.ts` + `turret.toml`) | Module (§2.3) with a manifest (§10.1) | the child module the loader registers; `luna_module_load` |
| `component(name, fields, opts)` | Component with a descriptor, defaults and flags (§3.1, §10.7) | `register_component` |
| `channel(name, fields, opts)` | Event channel (§8) | `register_channel` |
| `blob(name)` | Blob name (ADR 0006) | `blob_id` |
| `singleton(name)`, `symbol(name)` | Singleton entity, Symbol (§5) | `singleton`, `find_singleton`, `symbol_intern`, `symbol_name` |
| `system({...})` and `run(chunk)` | System with a `SystemDesc`; chunk callback (§9.4) | `register_system`, `luna_module_run_chunk` |
| `chunk.read/write/get/events/blob/send/commands` | declared access, deferred commands (§9.4, §9.6) | the chunk-class host functions |
| `api.provide(name, impl)`, `api.use(name)` | API table (§10.3) | `provide_api`, `use_api`, `api_call`, `luna_module_api_call` |
| `capability(desc, handler)` | Capability (§15) | `register_capability`, `luna_module_invoke`, `set_result` |
| `[grants]`, `[limits]` in the manifest | Grant, limits (§10.4) | checked by the host for every executor |
| an exception out of a callback | Fault (§10.6) | a `PANIC` status from the executor |
| `luna.Status` thrown | a status code (§15.3) | the call's return status |
| module-level variables | Module Cache (§3.3) | the executor's contexts |
| `script.eval` | a capability of `luna.script`, at the invoke boundary (§10.5) | an invoke scope |

New concepts, each with its reason:

- **Executor** (§2): the part of the hot host that runs one hot module's code. It exists because the same module, built once, must run on three wasm engines and three JS engines without six copies of the host's checks.
- **Module loader** (§4.2): a registration by which a module teaches the host to load hot modules of a new file type. It exists because the core cannot know script languages (ADR 0010), yet `module.load` and `module.reload` must treat a script module like any other hot module.
- **Script realm** (§6.4): the separate global object script modules run in on the web, so the host can remove non-deterministic globals without touching the page's. It exists because the browser backend runs scripts on the page's own engine.
- `build = "script"`: a new value of the manifest's `build` property, not a new kind of module.

## 2. Executors

### 2.1 The seam

Today `luna-app/src/hot/mod.rs` runs a hot module through `enum Kind { Native(Library), Wasm(Mutex<wasm::Instance>) }` and matches on it at every call site (`load`, `unload`, `HotSystem::run`, `serve`, `invoke`, `begin_frame`). Everything around those calls is executor-independent: the `Scope` that each call's handle points to, the per-system `Layouts` that check declared access, the grant and ownership checks (`write_denied`, `send_denied`), the deferred `Op`s and `apply`, the fault flag. S1 replaces the enum with one trait:

```rust
/// Runs one hot module's code. The host calls it with the handle of the call's scope; the
/// executor passes that handle to the host functions the code calls.
pub trait Executor: Send {
    fn load(&mut self, ctx: Handle) -> Result<i32, Trap>;
    fn unload(&mut self) -> Result<i32, Trap>;
    fn run_chunk(&mut self, system: u32, run: Handle, chunk: &ChunkData) -> Result<i32, Trap>;
    fn invoke(&mut self, capability: u32, run: Handle, args: &[u8]) -> Result<i32, Trap>;
    fn api_call(&mut self, api: u32, entry: u32, run: Handle, input: &[u8], output: &mut [u8])
        -> Result<i32, Trap>;
    /// Called when a frame starts: the frame's fuel.
    fn begin_frame(&mut self) {}
    /// An executor of the same loaded code for another worker thread, for the chunks of
    /// parallel systems; `None` runs every chunk on the calling thread.
    fn replica(&self) -> Option<Box<dyn Executor>> { None }
}

/// Why a call did not return: `LIMIT` (fuel, memory or stack) or `PANIC` (any other trap or
/// an uncaught exception), with a message.
pub struct Trap { pub status: i32, pub message: String }
```

`ChunkData` is today's `RawChunk` plus the system's `Terms` (which columns are written, the mark mask), so an executor that copies columns (wasm) knows what to copy back.

- **Host functions, once.** Every host function of `abi.json` is a method of `Scope` today (`register_component`, `read_component`, `events_send`, `api_call`, …). S1 makes them reachable from other crates as `luna_app::exec::Host`, a borrow of the call's scope obtained from its handle, with byte slices instead of pointers. A JS executor binds each method to a JS function; a wasm executor binds each to an import that reads and writes guest memory through one `GuestMemory` trait (`read(ptr, len)`, `write(ptr, bytes)`), so the import glue in `hot/wasm.rs` (≈ 340 lines today, one closure per host function) is written once for every wasm engine and generated from `abi.json` like `LunaHostV2`.
- **Handles stay private.** As today on wasm, the executor holds the handle of the call in progress and host functions accept no other; JS code never sees a handle.
- **Loading code.** An executor is created by a loader from the manifest and the module's bytes (§4.2). The built-in loaders are native libraries (`.so`, `.dll`, `.dylib`) and wasm (`.wasm`, executor chosen by §3.2).
- **Faults are the host's.** An executor returns statuses and traps; `HotModule` turns a negative `run_chunk` status, a `PANIC` or a `LIMIT` into a fault exactly as today (`modules.md` "Statuses").

### 2.2 Parallel systems

Today native libraries run a parallel system's parts on rayon's pool (≥ 32,768 rows, parts of ≤ 4,096 rows, buffers merged in chunk order) and wasm runs serially. With executors: a parallel system asks its module's executor for one `replica()` per pool thread, lazily, and keeps them until the module unloads. A native library's replica is the same library (its code is thread-safe by rule 5 of `modules.md`). A wasm executor has no replica (its instance memory is the module's cache, which is single-threaded), so wasm systems stay serial. JS executors make replicas by evaluating the module again in a new isolate or runtime and running its `load` in **replay** (§7.3). Results do not depend on the replicas: parts are merged in chunk order as today.

## 3. wasm executors

### 3.1 Three engines

| Executor | Where | Built | Speed (RES §8.3, 100k-row chunk pass) |
|---|---|---|---|
| **browser** | wasm32 builds in a browser | `luna-app` on wasm32, with JS glue generated from `abi.json` | 0.125 ms |
| **wasmtime** (Cranelift) | native desktop and Android | `luna-app` feature `wasmtime`, on in the `luna` facade's native defaults | 0.53 ms with fuel |
| **wasmi** | everywhere; the reference sandbox | always (as today) | 1.33 ms native, 16.1 ms in the browser |

- **Browser.** The engine module instantiates the hot module with `WebAssembly.instantiate` beside itself. Imports whose arguments are only numbers (`mark_changed`, `despawn`, `detach`, `symbol_name`'s id…) are bound straight to engine exports (4 ns per call, RES §3.2); imports that pass byte ranges go through generated glue that copies between the two memories through a scratch region of the engine module. Chunks are copied into the module's memory and written columns back, as wasmi does today. The engine calls the module's exports through numeric imports, never `js_sys::Function` (6 ns against 56 ns, RES §3.2).
- **wasmtime.** One `Engine` per App with fuel on; one `Store` per module with `ResourceLimiter` for the memory cap and the configured maximum wasm stack. Instantiation compiles the module with Cranelift (4–6 ms for the bench guest, RES §3.1), so it is done at load and reload only.
- **wasmi.** Unchanged (`hot/wasm.rs` becomes the wasmi executor).

### 3.2 Which executor runs a module

The executor is a property of the target and the App, not of the module (a module's manifest says nothing about it): the App setting `luna_app::WasmExecutor` (`Auto`, `Wasmi`, `Wasmtime`, `Browser`), default `Auto`, picks browser on the web, wasmtime natively when built, wasmi otherwise. `LUNA_WASM_EXECUTOR=wasmi|wasmtime` overrides it for tests and for comparing behaviour. A module's state survives switching the executor because it lives in the World.

### 3.3 Limits and fuel per executor

Every wasm module is sandboxed (paradigm §10.4): `[limits] fuel_per_frame` (default 200,000,000), `memory_mb` (default 64) and a stack limit, with running out reported as `LIMIT` and faulting the module.

| | wasmi | wasmtime | browser |
|---|---|---|---|
| fuel unit | wasmi's cost model, about one per instruction | one per wasm operator (wasmtime's fuel) | one per wasm operator: the module is rewritten at load to charge a counter at each function entry and loop header with the operator count of that body (§11.1) |
| refuel | `Store::set_fuel` at `begin_frame` and before each capability call | the same | the engine sets the exported global `luna_fuel` |
| out of fuel | trap `OutOfFuel` | trap `OutOfFuel` | `unreachable` trap with `luna_fuel < 0` |
| memory cap | `StoreLimits` | `ResourceLimiter` | the memory section's maximum, rewritten at load to `memory_mb`; a failed grow with memory at the cap is `LIMIT` |
| stack | wasmi's limits (1000 calls, 1 MB) | `Config::max_wasm_stack` (512 KiB) | the browser's; `RangeError` is `LIMIT` |
| cost of the meter | 4–9 % | 2–3.6× on tight loops (RES §3.1) | ‹FUEL_WEB› (§11.1) |

Fuel is deterministic on every executor (the count depends only on the module and its input), but the units differ between executors, so the same module may run out at a different point on wasmi than on wasmtime. Fuel is a safety net that stops a runaway module, not a budget gameplay may rely on; the documentation of `fuel_per_frame` says so. Epoch interruption (wasmtime) is not used: it is time-based and costs as much as fuel here (RES §3.1).

### 3.4 Determinism

A wasm module is the same binary on every executor; scalar float operations are deterministic except NaN bit patterns (RES §5). wasmtime's `Config::cranelift_nan_canonicalization(true)` is on for modules whose manifest says `determinism = "platform"`; the browser and wasmi do not canonicalise NaNs, so a `platform` wasm module must not let NaN payloads reach the World (the same rule `luna-physics`' cross-platform feature follows).

## 4. `luna.script`

### 4.1 The module

Crate `luna-script`, module `luna.script`, static, with features `quickjs` (default), `v8` (native, off by default, §11.3) and the browser backend compiled in on wasm32. Manifest: no requirements; its data contract is the component `luna-script::ScriptSettings`. It registers:

| Registration | What |
|---|---|
| module loader | extensions `ts` and `js`, build `script` (§4.2) |
| component `luna-script::ScriptSettings { trust: u32, eval: u32 }` on `luna.script` | `trust`: `TRUST_OWN` (0, default: script modules are trusted, as a game's own scripts are) or `TRUST_NONE` (1: every script module is sandboxed, for Apps that load third-party script modules); `eval`: 0 off (default), 1 on (§8) |
| capability `script.eval` | §8.1 (`destructive`) |
| capability `script.describe` | §8.2 (`read-only`) |
| capability `script.list` | script modules with their backend, trust, source path and the last error with its source position |

### 4.2 Module loaders

`ModuleContext::module_loader(extensions, build, open)` registers a loader owned by the module, removed at its unload like its systems and capabilities. `open(manifest, path, bytes) -> Result<Box<dyn Executor>, String>`. `App::load_hot_module(path)` (and `module.load`, `module.reload`) looks the file's extension up among the registered loaders before the built-in ones; the hot module it registers has `build` set to the loader's build and an implicit requirement on the loader's module at its version, so:

- disabling or faulting `luna.script` suspends every script module (paradigm §10.6), and they load again when it is back;
- resolution fails (`MissingDependency`) for a `.ts` path while no loader for it is enabled, naming the extension;
- a reload reads the file again and asks the same loader for a new executor.

`luna.script` itself never calls `module_begin` / `module_end`: the C pair is how C opens a module from outside a load, and a loader gets the same registration through `App::load_hot_module`. ADR 0022's consequence that `module_begin` / `module_end` join the host ABI is dropped, because no script host runs as a wasm module (ADR 0023): QuickJS-NG is compiled into the engine instead.

### 4.3 A script module's files and manifest

```
mods/turret/
  turret.toml        # the manifest, read before any code runs
  turret.ts          # the entry module: exports load (and optionally unload)
  aim.ts             # other files of the module, imported relatively
  api/game.turret.v1.json        # API tables it provides, checked append-only
  api/game.turret.v1.lock.json
  docs/turret.toml   # structured docs, as for any hot module
  turret.test.ts     # its tests (§9)
```

The manifest is `ModuleManifest` in TOML, the same shape as a hot module's sidecar (`modules.md` "Manifest"); `build` is set to `script` by the host; `abi` is the host ABI the bindings need. `[limits]` applies when the module runs sandboxed. A module is one directory: imports are `luna`, the generated contract modules (§5.6) and relative paths inside the directory; anything else is `INVALID` at load, so modules meet only through data and API tables (paradigm rule 9).

### 4.4 Trust and grants

| | trusted | sandboxed |
|---|---|---|
| who | script modules while `ScriptSettings.trust` is `TRUST_OWN` | every script module under `TRUST_NONE`; `script.eval` always |
| grants | what the manifest asks for (like native modules) | what the manifest asks for except `modules` and `io_write`, unless the policy allows them (like wasm modules) |
| checks | every host and API call against declared access and grants, on every backend (the host's `Scope`, §2.1) | the same |
| limits | none | `fuel_per_frame`, `memory_mb`, a stack limit; out of any is `LIMIT` and faults |
| backends | browser JS (web), V8 (native with `v8`), else QuickJS-NG | QuickJS-NG |

Trust is a property of the App's policy, never something a module declares. A per-module trust list is not part of this design; it is added when an App mixes its own and third-party script modules.

## 5. The TypeScript authoring API

### 5.1 Language and stripping

- Script modules are TypeScript with **erasable syntax only** (TypeScript 5.8's `--erasableSyntaxOnly`, Node's default type stripping): types, interfaces, `type` imports, `as`, `satisfies`, generics, `declare`, modifiers like `private` are allowed; `enum`, `namespace` with values, parameter properties and legacy decorators are not (a load error at the construct's position, naming the replacement: `as const` objects, plain fields). `.js` files are taken as they are.
- luna strips types with swc's strip-only mode (`swc_ts_fast_strip`), which replaces type syntax with spaces: the JavaScript has the source's lines and columns, so exceptions, `script.list` errors and debugger positions need no source map (§11.2 for the numbers and why not oxc).
- The stripped source is evaluated as an ES module by every backend. Type checking is the editor's (the TypeScript language service with the generated declarations, §5.7); the engine never type-checks, so a script with type errors that strips cleanly runs.

### 5.2 The `luna` module

The entry module exports `load()` and optionally `unload()`. Registration functions are valid only during `load` (the `load` thread class): calling them later throws `luna.Status("WRONG_PHASE")`.

```ts
import { component, channel, system, api, capability, singleton, f32, u32, entity } from "luna";
import { Transform } from "luna.scene";                 // generated contract module (§5.6)
import { query as physicsQuery } from "luna.physics";  // the API tables it provides

export const Turret = component("game.turret::Turret", {
  range: f32, cooldown: f32, target: entity,
}, { default: { range: 20 } });

export const Fired = channel("game.turret::Fired", { turret: entity, target: entity },
  { capacity: 256 });

export function load() {
  const physics = api.use(physicsQuery);               // listed in [uses]; minor from the manifest
  system({
    name: "game.turret.aim", stage: "fixed", after: ["luna.physics.events"],
    query: { read: [Transform], write: [Turret] }, sends: [Fired], uses: [physics],
    parallel: true,
    run(chunk) {
      const t = chunk.read(Transform), tu = chunk.write(Turret);
      for (let i = 0; i < chunk.len; i++) {
        const cd = tu.cooldown(i);
        if (cd > 0) { tu.setCooldown(i, Math.max(0, cd - chunk.dt)); continue; }
        const hit = physics.raycast(chunk, {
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
    args: { turret: "entity" } }, (cx, args) => { /* exclusive class: cx.world, cx.api */ });
}
```

### 5.3 Data: components, channels, blobs, singletons, symbols

- **Field types** are the descriptor kinds: `u8 u16 u32 i8 i16 i32 f32 f64 bool entity` and `u64 i64`, each optionally an array (`array(f32, 3)`). Numbers are JS numbers; `u64` and `i64` are `BigInt`; `entity` is a number, exact because entity bits stay below 2^53 (paradigm §4).
- **Layout.** `component()` lays fields out in declaration order with C alignment rules and builds the descriptor JSON of `register_component` (name, size, align, fields, `default`, `flags`: `output`, `transient`, `rollback`). Names follow paradigm §17 (`<module>::<Type>`; the module's data contract lists them).
- `component()` returns a **handle**: the descriptor, the id once registered, and the generated view class. Registering a name another module owns with a different layout is `CONFLICT`; the owner's own changed layout migrates by field name on reload (paradigm §10.7).
- `channel(name, fields, { capacity, payloadBytes })` registers a channel; `blob(name)` a blob name; `singleton(name)` resolves a singleton entity at load (`singleton`, creating it) or in a chunk (`find_singleton`); `symbol(name)` interns, `symbolName(id)` resolves.

### 5.4 Systems and chunks

`system(desc)` takes every field of `SystemDesc` (paradigm §9.4): `name`, `stage` (`startup`, `first`, `pre_update`, `fixed`, `update`, `post_update`, `render`, `last`), `labels`, `before`, `after`, `query: { read, write, writeMarked, with, without, changed, entity }` (component handles), `reads`, `writes` (handles, singletons as `[name, component]`), `blobReads`, `blobWrites`, `sends`, `readsEvents`, `uses` (API handles), `parallel`, and `run`. The host's `register_system` checks it (unknown names `INVALID`, undeclared or ungranted writes `DENIED`), so a script system is an ordinary declared system: the debug guard checks it and `schedule.list` shows it.

`run(chunk)` is called once per chunk, never per entity. The chunk:

| Member | Meaning | Host function |
|---|---|---|
| `len`, `entity(i)` | rows, the entity of row `i` | the chunk's entity column |
| `dt`, `step` | `FixedTime.dt`/`step` in `fixed`, else `Time.delta`/frame | singleton reads, cached per run |
| `read(C)`, `write(C)` | a view of a query term's column; `write` of a `write_marked` term marks each row it sets | the chunk's columns; `mark_changed` mask |
| `get(e, C)` | a copy of a declared extra read, as a reused view of one row | `read_component` |
| `events(ch, since)` | records of a declared channel since a cursor, as views with `seq`, `step`, `resimulating` | `read_events` |
| `blob(e, b)` | a declared blob's bytes as a read-only `Uint8Array` valid until `run` returns | `read_blob` |
| `send(ch, record, payload?)` | deferred send, merged in chunk order | `events_send` |
| `commands.spawn/insert/remove/despawn/attach/detach/setBlob` | deferred structural changes | the deferred host functions |
| `api` calls | `chunk`-class entries of used tables (§5.5) | `api_call` |

**Views.** A view class is generated per component from its descriptor when the handle is made: one accessor per field, `range(i)` / `setRange(i, v)`, and for array fields `translation(i, k)` / `setTranslation(i, k, v)`, each reading a typed array over the column at `row * size + offset` (component fields are aligned, so each accessor is one indexed load). The column a view reads is where the backend put it: the engine module's memory in place on the web, an external `ArrayBuffer` over the chunk's column natively (§6). A view is valid until `run` returns; keeping one is detected (its buffer is detached) and throws.

**Writes and marking.** As for hot modules (paradigm §7): `write` stamps every handed-out row, `writeMarked` only rows whose setter ran. A chunk may not read a component its query writes on another row through `get` (`DENIED`), as for hot modules.

### 5.5 API tables

- **Provide.** A table's description lives beside the script in `api/<name>.json` with its lock file, the same file format as Rust and hot modules' tables (paradigm §10.3 "As built"), so the append-only test covers it and Rust modules depend on it through `api_facade!` exactly as on any other provider. `api.provide(name, impl)` registers the implementation: `impl[entry](cx, input) -> output`, with `input` a view of the entry's input layout and the returned object written into the output layout (or `cx.out`, a view to fill, for allocation-free entries). `chunk` entries get `cx` with read access to the module's own components (the hot rule: a parallel caller may be writing any other column); `exclusive` entries get `cx.world` and deferred commands applied when the entry returns. The table name must be listed in `[provides]`.
- **Use.** `api.use(table)` in `load` returns a typed wrapper generated from the description (the table must be in `[uses]`; using it makes its provider a dependency). An entry call writes the input object into a per-entry scratch buffer, calls `api_call` with the current scope, and returns the output as a view reused by the next call of the same entry; `luna.Status` is thrown for a negative status. Calling an `exclusive` entry from a chunk throws `WRONG_PHASE`.
- **Imports of tables.** The contract module of a provider (`luna.physics`) exports one constant per table it provides (`query` for `luna.physics.query.v1`), carrying the description; `api.use` accepts it or the table's name.

### 5.6 Contract modules

Every module that is registered in the App has a generated JavaScript module named after it (`luna.scene`, `luna.physics`, `game.combat`, another script module). Its exports are the component and channel handles of its data contract (from the World's descriptors) and its API tables (from their descriptions). A script may import the contract module of a module it requires (directly or through `[uses]`); importing another is a load error naming the missing requirement, so dependencies stay declared. Contract modules are generated when the importing module loads, so they always match the running providers.

### 5.7 Generated declarations

`luna-script` generates TypeScript declarations from the same data: `luna.d.ts` (the `luna` module, fixed per ABI minor) and one `<module>.d.ts` per contract module (component interfaces and view classes, channel record types, API table entry signatures from the layouts, doc summaries as comments). `script.describe` returns them (§8.2); the example program `luna-script-types <dir>` writes them for an App's modules so editors type-check scripts (a `tsconfig.json` with `paths` mapping each module name). Declarations are generated, never written by hand, and a test compares `luna.d.ts` with the bindings.

### 5.8 Capabilities

`capability(desc, handler)` registers the descriptor (`id`, `summary`, `effects`, `args` as a JSON schema or the short form `{name: type}`, `examples`) and a handler run in the exclusive class with `cx` (`cx.world` reads, deferred commands, `cx.api` exclusive entries, `cx.invoke(id, args)` with the `invoke` grant). The handler's return value is `JSON.stringify`'d as the result; a thrown `luna.Status` is the capability's error (no fault, as for hot modules); any other exception is `PANIC` and faults the module. Ids follow the verb rule (paradigm §15.2) and `check_capabilities` checks them in the module's tests.

### 5.9 State

Everything persistent is in the World: components, blobs, singletons. Module-level variables are a cache: `load` builds them, reload and replicas discard them (§7). Generators and `async` functions may be used inside one call; a callback that returns a promise is awaited within the same call (the backend drains its job queue before returning), and anything still pending when the call returns is a fault. Nothing suspended survives a call, so there are no coroutines in simulation state (paradigm §12.2): a script that needs a long-running behaviour stores its step in a component.

## 6. JavaScript backends

### 6.1 One runtime layer

All three backends run the same `luna` runtime (JavaScript, embedded in `luna-script`): descriptor builders, view generation, the system and API tables, the chunk object, status mapping. Under it each backend binds the same raw functions, one per host ABI function, named as in `abi.json` (`__luna.register_component(json) -> id`), and calls the same five entry points of the runtime (`load`, `unload`, `run_chunk(system, chunk)`, `invoke(capability, args)`, `api_call(api, entry, input, output)`). The runtime is the only code that calls the raw functions; script code sees `luna`.

### 6.2 QuickJS-NG

- rquickjs (with `disable-assertions`), natively and compiled into the web engine module (+1.14 MB, +423 KB gzipped, RES §3.3).
- One `Runtime` and `Context` per script module (and per replica). Globals are pruned before the module is evaluated (§6.6).
- **Columns**: an external `ArrayBuffer` over each chunk column (`JS_NewArrayBuffer` with no free function), detached after `run` returns.
- **Fuel**: the interrupt handler is called every 10,000 checkpoints (loop back-edges and calls, counter-based); the executor counts the calls, so `fuel_per_frame` is in checkpoints with a granularity of 10,000. Out of fuel returns 1 from the handler, which throws an uncatchable `InternalError`; the executor reports `LIMIT`.
- **Memory**: `JS_SetMemoryLimit(memory_mb)`; **stack**: `JS_SetMaxStackSize` (512 KiB; required on wasm32 anyway).
- **Security**: QuickJS-NG only ever runs source luna stripped, never bytecode from outside (its security policy, RES §6).

### 6.3 V8 (feature `v8`)

- The `v8` crate, one platform per process, one isolate per script module and per replica, columns as external backing stores detached after the call, host functions as function templates over the raw table.
- Trusted only: no fuel or memory cap (a module that loops hangs the frame, as a native module would). Heap limits are set to fail loudly on runaway allocation.
- The inspector protocol (`v8::inspector`) is how a developer debugs a trusted native script module; the debugger slice is not part of this design.

### 6.4 The browser's JS engine

- Trusted only. Script modules run in a **script realm**: a hidden same-origin iframe created by the engine module, whose global object is pruned (§6.6) without touching the page's. Its cost is in §11.5.
- Columns are typed-array views over the engine module's `WebAssembly.Memory` at the chunk's offsets; views are rebuilt when the memory grows (its buffer changes identity). No copies.
- Raw functions are the engine module's exports (wasm-bindgen), called directly by the runtime: 3–4 ns per call (RES §3.2). The engine calls the runtime's entry points through numeric imports.
- Modules are loaded as ES modules from Blob URLs; the runtime rewrites the stripped source's import specifiers (`luna`, contract modules, relative files) to the Blob URLs of those modules before loading, using the import list the stripper reports.

### 6.5 Which backend runs a module

| Build | Trusted | Sandboxed and `script.eval` |
|---|---|---|
| web (wasm32 in a browser) | browser JS in the script realm | QuickJS-NG in the engine module |
| native with `v8` | V8 | QuickJS-NG |
| native without `v8` (default) | QuickJS-NG without limits | QuickJS-NG |
| targets without a JIT (iOS, consoles; not luna targets) | QuickJS-NG | QuickJS-NG |

`LUNA_SCRIPT_BACKEND=quickjs|v8` overrides the choice for tests. The same source runs on all three, so a module's tests run on whichever are built (§9).

### 6.6 Determinism rules for script globals

Every backend's context, before any module code runs:

- **Removed**: `Math.random`, `Date` (the constructor and `Date.now`), `performance`, `WeakRef`, `FinalizationRegistry`, `setTimeout`/`setInterval`, `queueMicrotask` outside a call, `SharedArrayBuffer`, `Atomics`, `eval` and `Function` (the runtime keeps a private reference for view generation). Reading one throws a `ReferenceError` that names the replacement: `luna-ecs::Time`/`FixedTime` for time, `luna-logic::Rng` for randomness.
- **Kept**: everything whose result is fixed by ECMA-262 and IEEE 754 binary64: arithmetic, comparisons, `Math.sqrt`, `Math.fround`, `Math.abs`/`floor`/`ceil`/`round`/`trunc`/`sign`/`min`/`max`/`imul`/`clz32`, typed-array conversions, `JSON`, `String`, `Array.prototype.sort` (stable since ES2019), object key order. The measurement in §11.4 confirms they agree bit for bit across the three engines.
- **`Math` transcendentals** (`sin`, `cos`, `tan`, `exp`, `log`, `pow`, `atan2`, …) are "implementation-approximated" and disagree between engines (§11.4). In a module whose manifest says `determinism = "platform"`, the runtime replaces them with `luna.math`: the same functions written in JavaScript from basic arithmetic (a port of the libm the Rust side uses), so they agree across engines and with luna's Rust code. Other modules keep the engine's faster functions and are at most `threads`-deterministic; `luna.math` is importable by any module.
- **Determinism class** of a script module: `none` or `threads` on any backend; `platform` only with `luna.math` (enforced) and no NaN payloads in the World.

## 7. Reload, faults and threading

### 7.1 Reload

`module.reload` on a script module (or a dependency's reload) does what it does for any hot module (paradigm §10.6): dependents are unloaded, the module's systems, capabilities and API tables are removed, its executor (all contexts and replicas) dropped; then the loader reads and strips the files again, a new executor evaluates them, `load` runs, components whose layout changed migrate by field name, dependents load again. State is whatever the World holds; module-level variables start empty. `luna.script` does not watch files; editors and agents call `module.reload`.

### 7.2 Faults

| Event | Result |
|---|---|
| syntax error, a non-erasable construct, an import outside the rules | load fails with the source position; the module is not loaded |
| an exception or a negative status from `load` | load fails |
| an uncaught exception from `run`, an API entry or a capability | `PANIC`; the module faults (unloaded after the current system, dependents suspended) |
| `throw new luna.Status("INVALID", "…")` from a capability or API entry | that status to the caller; no fault |
| a declared-access or grant violation | `DENIED`; a system faults, a capability fails |
| fuel, memory or stack exhausted (sandboxed) | `LIMIT`; the module faults |

The fault message carries the script file, line and column (exact, §5.1) and the JS stack; `script.list` keeps the last one.

### 7.3 Threading

- **wasm32**: everything runs on the one thread; parallel systems run serially, as for every module.
- **Native**: a parallel script system runs its parts on the pool through replicas (§2.2). A replica is a new isolate (V8) or runtime (QuickJS-NG) that evaluates the module's stripped source and runs `load` in **replay**: each registration call returns the id the primary got for the same call in the same order and registers nothing; a call that differs from the primary's faults the module. Systems' `run` functions are then the replica's own closures. Rule (in the guide and checked by the 1-versus-8-threads test of every parallel system): a parallel `run` writes nothing at module level, since each replica has its own.
- Replicas are made lazily the first time a parallel system crosses the pool threshold, and dropped with the executor.

## 8. Agents: `script.eval`, `script.describe` and the catalog (R12.4)

### 8.1 `script.eval`

`script.eval { code, lang?: "ts" | "js", fuel?, memory_mb?, grants? } -> { value, logs }`, `destructive`, refused (`DENIED`) unless `ScriptSettings.eval` is 1.

- Runs at the invoke boundary in a fresh QuickJS-NG context on every target, so the sandbox is the same natively and on the web (context creation ≈ 0.7–0.8 ms, RES §8.3).
- The code is the body of an async function: `return` gives the value, `await` is allowed within the call. It sees the `luna` runtime in its exclusive form: `luna.world` (read any reflected data: `get`, `query`, `events`, `blob`, `singleton`, `symbol`; write through `spawn`, `insert`, `set`, `remove`, `despawn`, `attach`, `detach`, `setBlob`, `send`, applied at once, since nothing else runs at the boundary), every API table through `luna.api(name)` (exclusive class), the contract modules of every enabled module, and `luna.invoke(id, args)` for capabilities (not `script.eval` itself).
- Grants: the requested `grants` intersected with the policy's eval grants (default: `world_write` on every module's inputs, `invoke` for every area except `module`, no `modules`, no `io_write`). Writes to outputs and managed components are `DENIED` as everywhere.
- Limits: `fuel` (default 50,000,000 checkpoints), `memory_mb` (default 64); `LIMIT` ends the eval, applied writes stay (as when a capability fails midway).
- Result: `JSON.stringify` of the returned value (entities as numbers, `BigInt` as strings); `logs` collects `console.log/warn/error` lines (at most 1,000).

### 8.2 `script.describe`

`script.describe { module? | api? | component? | channel? } -> { declarations, docs }`: the generated TypeScript declarations (§5.7) of one contract module, API table, component or channel, with each item's doc summary and its eval example. With nothing given, it returns `luna.d.ts`. An agent's loop is `luna_search` → `script.describe` → `script.eval`.

### 8.3 Catalog migration

1. **S5**: eval and describe land; every API table and every enabled module's contract is reachable from eval.
2. **S12**: every per-feature capability that is a verb over data or an API entry gets that API entry (where it has none) and an eval example in its doc entry; the capability is marked `deprecated` with the eval snippet as its replacement. `docs.search` ranks eval examples above deprecated capabilities.
3. **S13**, one minor version later: the deprecated capabilities are removed; the smoke tests (`mcp_smoke.py`, `browser_smoke.py`) drive the engine through eval.

What stays in the catalog: `script.eval`, `script.describe`, `script.list`; `docs.search`, `docs.get` (and the bridge's `luna_search`, `luna_describe`, `luna_read_doc`); `module.list`, `module.load`, `module.reload`, `module.enable`, `module.disable` (they act on the module set at the boundary); and the entries an eval cannot reach from inside a frame boundary: `ui.screenshot` and the render readbacks behind it, `platform.input.simulate` and the other simulated platform input, `agent_link.get`. R6's "every feature has an MCP capability" becomes "every feature is reachable through eval" (R12.4).

## 9. Tests

- **Module tests run on every built backend.** `luna_script::testing::check_script_module(dir)` loads a script module into a test App on QuickJS-NG and, when built, on V8, and runs `check_module`, `check_docs`, `check_capabilities` and the module's `*.test.ts` on each. A test file exports `test_*` functions that get a `t` with the App's `luna.world` (as in eval), `t.update(n)`, `t.fixed(n)` and asserts; the Rust test fails with the script's position. `cargo test --workspace` runs QuickJS-NG (V8 is off by default, §11.3); the acceptance of every scripting slice also runs `cargo test -p luna-script --features v8`; `browser_smoke.py` loads the example script module on the browser backend and runs its tests there.
- **Determinism.** Every parallel script system is tested at 1 and 8 threads (snapshot hash after N fixed steps, as `crates/luna-demo/tests/determinism.rs` does). A `platform` script module is run on QuickJS-NG and V8 natively and in the browser smoke, and its snapshot hashes after N fixed steps must match; a test checks that `luna.math` gives the same bits on QuickJS-NG and V8 over the inputs of §11.4.
- **Executors.** The hot-module test suite (`crates/luna-app/tests/hot*.rs`) runs the wasm example modules on wasmi and on wasmtime (`LUNA_WASM_EXECUTOR`), and `browser_smoke.py` runs the hot counter on the browser executor; `hot_limits` covers fuel, memory and stack on each.
- **Gates** (release, pinned, `#[ignore]`): a 100k-row two-column script system in chunks of 4,096 rows on QuickJS-NG ≤ 25 ms (RES: 15.8 ms) and on V8 ≤ 0.5 ms (0.17 ms); the same wasm pass on wasmtime with fuel ≤ 1 ms (0.53 ms); `script.eval` of `return 1` ≤ 5 ms end to end; browser gates are checked in `browser_smoke.py` against the §11 numbers with a 2× margin.

## 10. Where the code goes

| Crate | Change | Slices |
|---|---|---|
| `luna-app` | `Executor` trait, `Host` for executors in other crates, `GuestMemory` and the generated wasm import glue, module loaders, `Build::Script`, wasmtime and browser executors, fuel injection, `WasmExecutor` setting, replicas for parallel systems | S1, S6, S7, S10 |
| `luna-abi` | glue generation from `abi.json` for wasm imports (all wasm executors) and the browser's JS glue | S1, S7 |
| `luna-script` (new) | module `luna.script`, loader, runtime, QuickJS-NG, V8, browser JS backends, TS stripping, contract modules, declarations, eval, describe, testing | S2–S5, S8–S11 |
| `luna` | the default plugin gains `luna.script`; native defaults turn on `luna-app/wasmtime` | S2, S6 |
| `luna-demo` | a script module in the demo; browser smoke runs it | S8, S14 |
| every module crate | API entries and eval examples for its capabilities, deprecations, removals | S12, S13 |
| `luna-mcp` | docs and ranking only; the four tools stay | S12 |

## 11. Measurements and answers to the open questions (RES §9.5)

Same machine as the research (Ryzen 9 9950X, Chromium 157, pinned with `taskset -c 0-11`); harness `research/scripting-bench/`, run by `scripts/design_run.sh` through the build machine. Each cell is the median of three runs.

### 11.1 Fuel for wasm modules on the browser's engine

‹FUEL›

### 11.2 The TypeScript transformer and its size in the web module

‹TS›

### 11.3 V8: linked by default or behind a feature

‹V8›

### 11.4 Backend coverage in module tests and `platform` determinism

‹MATH›

### 11.5 The script realm on the web

‹REALM›

## 12. What this design does not do

- No debugger integration (V8 inspector, DevTools for the browser backend work as they are; QuickJS-NG has none, RES §6).
- No per-module trust list (§4.4), no file watching (§7.1), no bytecode caching of script modules.
- No script host as a wasm module, and no `module_begin` / `module_end` host functions (§4.2).
- No AssemblyScript or MoonBit tooling: they are compiled languages that already fit the wasm path unchanged (RES §7).

## 13. Implementation slices

Each slice is a ticket draft in [scripting-slices/](scripting-slices/). Order: the executor seam and `luna.script` on QuickJS-NG first.

| Slice | Title | Depends on |
|---|---|---|
| [S1](scripting-slices/S1.md) | Executor seam and module loaders in the hot host | — |
| [S2](scripting-slices/S2.md) | `luna.script` on QuickJS-NG: JavaScript script modules | S1 |
| [S3](scripting-slices/S3.md) | TypeScript stripping, contract modules and generated declarations | S2 |
| [S4](scripting-slices/S4.md) | Script data access beyond the query, and API tables provided and used | S3 |
| [S5](scripting-slices/S5.md) | `script.eval` and `script.describe` | S4 |
| [S6](scripting-slices/S6.md) | wasmtime executor and executor selection | S1 |
| [S7](scripting-slices/S7.md) | Browser WebAssembly executor with fuel injection | S1 |
| [S8](scripting-slices/S8.md) | Browser JS backend in a script realm | S4, S7 |
| [S9](scripting-slices/S9.md) | V8 backend | S4 |
| [S10](scripting-slices/S10.md) | Parallel script systems on replicas | S9 |
| [S11](scripting-slices/S11.md) | Determinism: `luna.math`, script module tests on every backend | S8, S10 |
| [S12](scripting-slices/S12.md) | Catalog migration I: API entries, eval examples, deprecations | S5 |
| [S13](scripting-slices/S13.md) | Catalog migration II: removing the deprecated capabilities | S12 |
| [S14](scripting-slices/S14.md) | Gameplay in TypeScript, guides and paradigm text | S11 |
