# The engine contract for luna's script language, mixed Rust and script modules, and today's numbers

Research for issue #397 (map #396). luna will pick an existing language that agents already write well, compile a statically typed subset of it to Rust, and use the language's own runtimes to interpret and JIT it. This document reads from the engine's code what a script module must do to be a luna module (§1), compares the Rust module paths (§2), shows where one module made of Rust and script parts breaks today's model (§3) and how a game project's several modules are declared, resolved, built and reloaded (§4), lists the build paths per platform (§5) and today's measured baselines (§6), counts how much of today's TypeScript already fits a statically typed subset and what agents get from the declarations (§7), and inventories what moves when the TypeScript path is replaced (§8). Prior art in other languages is #398's; backend technology and platform rules are #399's.

Notes: researched 2026-11-14 at `31a925e9` (branch `t396`), before #395 moved `crates/luna-demo` and `crates/luna-example-*` to `examples/`; paths are as at that commit. `crate/src/file.rs:line` is under `crates/`; `docs/...` and `research/...` are from the repository root. Numbers are the ones already recorded in `docs/design/scripting.md` and `docs/research/scripting*.md`; nothing of luna was built or run for this document. §7's counts come from parsing every script with the TypeScript 5.9.3 compiler API and type-checking it with `strict` against `luna.d.ts` (a scratch script, not committed). "Derived" marks a conclusion drawn from cited code; "unconfirmed" marks what the code does not settle.

---

## TL;DR

- **The contract is luna's module contract, reached through one seam.** A script module is an ordinary `Module` with `build = "script"` (`luna-script/src/lib.rs:336-358`): a manifest, `load`/`unload`, data registered by name with byte layouts, systems with declared access run per chunk, versioned API tables and capabilities, all through 30 raw host functions (`luna-script/src/raw.rs:962-993`) and one `Engine` trait per backend (`luna-script/src/backend.rs:170-209`). Every check sits at that boundary (ADR 0028), so a new language replaces the runtime and the transform, not the ECS or the App.
- **Five items constrain the language most** (§1.1): columns borrowed for one chunk call; `load()` as a replayable script of literal registrations; one call at a time per context, nothing suspended across calls; the same bits interpreted, JIT-compiled and compiled to Rust; and faults, fuel and memory limits, which keep untrusted code on a metered interpreter.
- **Mixed modules do not exist** (§3). One manifest is one `Module`, one `Build` and one unique name (`luna-app/src/app.rs:344-348`). A Rust half and a script half are two modules that call each other only through API tables; ownership, the contract check, reload, faults, determinism, docs and grant checks (none for static Rust, at the boundary for scripts) are all per module.
- **Several modules per project work by directory scan** (§4): every `[module]` manifest below `module_dirs` loads, scripts and hot libraries alike, sorted and retried until dependencies resolve (`luna/src/project.rs:310-342`), and one module reloads alone. Gaps: no project-level list of a game's own modules; on the web the linked Rust modules are added after `module_dirs` (`project.rs:237`, `:247-248`), so a script module that requires one would not resolve (derived, untested); one crate builds one hot module; nothing builds script modules per platform.
- **Baselines** (Ryzen 9 9950X): a 100k-row integrate takes 0.071 ms in Rust and, through luna's runtime and views, 0.144 ms on V8 and 35.9 ms on QuickJS-NG (17.1 ms once the transform inlines view accessors); the browser runs a 100k-row chunk pass in 0.20 ms; the typed TypeScript-to-Rust prototype ran at 1.19–1.44× Rust, 6.9× on event sends. V8 adds 47.7 MB to a native binary; QuickJS-NG adds 406 KB and oxc 746 KB (gzipped) to the web module.
- **Today's module code nearly fits a typed subset** (§7). Over 210 scripts (2,025 lines), the nine example modules declare everything as literals and use no class, `any`, `async`, generator or dynamic property access. A subset must still type closures (18 in the examples, all registration callbacks; 10 capture `load()` locals, 2 mutate them), optional records (`chunk.get` → `V | undefined`, with `?.`, `??`, `!`), growable arrays and an insertion-ordered `Map`, `throw` as a status, and integers that TypeScript spells `number`. The 123 `script.eval` snippets use more dynamic JavaScript and are never compiled: agents need the interpreted tier wherever they work.
- **The agent-facing surface to keep:** `luna.d.ts`, per-module declarations generated from the running App's layouts and API descriptions (`luna-script/src/dts.rs:103-171`), and `script.describe` returning them with doc summaries and `eval` examples (`luna-script/src/describe.rs:12-101`).

---

## 1. The contract

`luna_script::load` takes `<stem>.luna` with `<stem>.ts` (else `<stem>.js`) beside it (`luna-script/src/lib.rs:297-315`; `load_files` from memory, `:320-334`). `add` sets `build = Script`, adds `[requires luna.script ^<version>]`, removes `modules` and `io_write` from a sandboxed module's grants, chooses the backend and adds a `ScriptModule` to the App (`lib.rs:336-358`). From there it is a module like any other. What the language and its runtimes must provide:

**Module**
- [ ] A manifest: name, version, `requires`, `uses.apis` / `provides.apis`, a data contract (the components, channels, blobs and singletons it owns), grants (`registry_write`, `send`, `invoke`, `gpu`, `modules`, `io_read`, `io_write`), limits (`fuel_per_frame`, `memory_mb`), determinism and docs (`luna-app/src/module.rs:76-87`, `:127-163`, `:167-201`). The name is unique in the App (`luna-app/src/app.rs:344-348`).
- [ ] An entry exporting `load()` and optionally `unload()`; registration only at top level and during `load`, `WRONG_PHASE` after (`luna-script/src/runtime/luna.js:63-66`; design §5.2). Reload is disable and enable, a fresh `load` (`app.rs:302-309`); module-level variables are a cache `load` rebuilds, persistent state is Registry data (design §5.9).
- [ ] Imports only `luna`, its own files by relative path and the contract modules of the modules it requires or whose tables it uses (`luna-script/src/module.rs:55-65`); static imports only, no dynamic `import()`, top-level `await` or `import.meta` (design §6.8).

**Data**
- [ ] Registers components and channels by name with a byte layout of `u8`–`u64`, `i8`–`i64`, `f32`, `f64`, `bool`, `entity` and fixed arrays, defaults and the flags `output` / `transient` / `rollback`, plus blobs, singletons and interned symbols (`luna-script/src/raw.rs:301-357`; `luna-ecs/src/component.rs:160-171`). What it registers must be in its declared contract (`Undeclared`, `app.rs:528-543`).
- [ ] Owns what it registers: another module's components are written only through `grants.registry_write` and its channels through `grants.send`, output and managed components by their owner only (`luna-app/src/boundary.rs:25-49`, `app.rs:437-462`). The components a script created keep their rows across reloads and migrate by field name (`luna-script/src/module.rs:26-28`); `migrate_component` refuses a component a Rust type registered (`luna-ecs/src/snapshot.rs:883-895`).
- [ ] Sees entities as integers below 2^53 (`raw.rs:49-55`), `u64`/`i64` as 64-bit integers (BigInt today), `bool` as a byte, `entity` fields as two `u32`s (design §4.6).

**Systems**
- [ ] Declares each system as a literal (design §5.10): name, stage, labels, `before`/`after`, a query (`read`, `write`, `writeMarked`, filters), every other access (`reads`, `writes`, `sends`, `readsEvents`, `blobReads`, `blobWrites`) and `parallel` (`luna-script/src/runtime/luna.d.ts:260-285`; `raw.rs:359-383`; `luna-ecs/src/schedule.rs:116`, `:181`). An undeclared access faults the module (`boundary.rs:129-217`).
- [ ] Runs per chunk: the host hands it the columns of at most 4,096 rows per call, chunks below 256 rows batched into one call (`luna-script/src/host.rs:323-355`), valid only during the call (views detached after, `luna.d.ts:99-100`; design §5.4); on the browser backend the memory under them can move within the call (design §6.9).
- [ ] Changes structure through commands applied after the system in row order, with sends batched 256 records at a time (`luna.js:551`); reads other entities through `chunk.get` and events by cursor.
- [ ] Parallel systems run on replicas, one context per pool thread, made by evaluating the entry again and replaying `load()`'s registrations, which must match call for call (`host.rs:91-128`, `:472-524`; design §7.4); a parallel `run` writes nothing at module level; ranges go to the pool from 32,768 rows (`luna-ecs/src/query.rs:283`).

**Calls**
- [ ] Provides and uses versioned API tables: one provider per name (`luna-app/src/api.rs:360-380`), entries described by `api/<name>.luna` with input and output byte layouts and a thread class (`chunk`, `exclusive`, `any`), a used table listed in `uses.apis` (`raw.rs:396-504`; `luna-app/src/module.rs:515-577`).
- [ ] Is entered one call at a time per context; a call back into the module from inside its own call is `WRONG_PHASE` (`host.rs:162-187`). Its API entries run on its own context, never on a replica (design §7.4).
- [ ] Registers capabilities (an id whose first segment is its area, effects `read_only` / `mutating` / `destructive`, JSON arguments and result, examples) and invokes others' within its grants (`raw.rs:385-394`, `:506-529`; `host.rs:221-260`).

**Faults, limits, determinism**
- [ ] A thrown `Status` is the caller's status; anything else is `PANIC` and faults the module, which the App unloads, suspending its dependents (`backend.rs:236-251`; `host.rs:140-154`; `luna-app/src/module.rs:718-728`).
- [ ] Sandboxed modules (trust `TRUST_NONE`, `lib.rs:67-79`) run on QuickJS-NG under fuel per frame, refilled in `begin_frame` and shared by replicas, and `memory_mb` (`luna-script/src/module.rs:128-132`; `backend.rs:109-144`).
- [ ] Determinism classes `none` / `threads` / `platform` (`luna-app/src/module.rs:29-36`): clocks, timers, `Math.random`, weak references and shared memory are pruned (`backend.rs:26-43`); `platform` gets `luna.math`, the same bits on every backend (`backend.rs:49-60`), and may not use `**` (`luna-script/tests/determinism.rs:222-231`). Promises settle within the call or fault, and the browser backend cannot settle them (design §5.9, §6.8).

**Agents and tests**
- [ ] `script.eval`: an agent's code run as the body of an async function in a fresh sandboxed context, with the grants it asks for within the policy's (`luna-script/src/eval.rs:136-166`; `lib.rs:177-238`); `script.list` and `script.describe` (`lib.rs:164-176`, `:239-282`). Every module's `lang = "eval"` doc examples run through it (`luna-app/src/testing/docs.rs:188`, `:227-232`).
- [ ] Module tests: `<stem>.test.ts` exports `test_*` functions that get a `Test` (`luna.d.ts:383-396`), run on every built backend (`luna-script/src/testing.rs:17-49`, `:118`).

All of it goes through the 30 raw functions of `RAW` (`raw.rs:962-993`), dispatched by `Shared::raw` over the call's `Scope` (`raw.rs:58-134`), and the `Engine` trait: `evaluate`, `load`, `unload`, `run_chunks`, `invoke`, `serve`, `script_eval`, `refuel`, `replica` (`backend.rs:170-209`). `luna.js` (829 lines) turns them into the TypeScript API.

### 1.1 The five that constrain a language most (derived)

1. **Borrowed columns.** A system's body works on column memory lent for one call of at most 4,096 rows. No reference may outlive the call, in any of the three forms; compiled code reads the columns in place, which is where its speed comes from (`scripting-aot.md` §4.1).
2. **`load()` is a replayable script of literal registrations.** Registration happens only during load, every declaration is a literal (design §5.10), replicas replay it call for call, and reload runs it again over migrated data. The language must make load deterministic and its declarations readable without running it.
3. **One call at a time, nothing suspended across calls.** Re-entry is refused, a promise must settle within the call (the browser backend cannot), and parallel work needs one context per thread. Coroutines, async callbacks and a single shared VM across threads do not fit.
4. **The same bits in every form.** `threads` and `platform` determinism must hold whether the interpreter, a JIT or compiled Rust runs the module: pruned clocks and randomness, `luna.math` instead of the host's libm, and arithmetic as the interpreter does it (doubles, rounded at the `f32` store). Prototype B matched the interpreter's snapshot hash bit for bit (`scripting-aot.md` §3.3).
5. **Faults and limits.** A throw is a status or a module fault, never a crash, and sandboxed code is metered by fuel and memory. Prototype B counted no fuel, its own units at best (`scripting-aot.md` §2.4, §5.3), so untrusted modules stay on an interpreter (derived; the AOT research reaches the same conclusion, §9.1).

---

## 2. The Rust module paths compared

| | static | native (hot) | linked | script |
|---|---|---|---|---|
| what | a Rust type implementing `Module` (`luna-app/src/module.rs:389-408`) | a `cdylib` whose entry points `luna_module!` generates (`luna-abi/src/lib.rs:759-845`), manifest `build = "native"`, `abi = "2.5"` | the same crate as an `rlib` with feature `linked`; `linked()` returns a `LinkedModule` (`luna-abi/src/lib.rs:140`) | a manifest and `.ts`/`.js` files |
| added by | game code, or the project's table of engine modules (`luna/src/project.rs:33-84`) | `App::load_hot_module`, from a shadow copy (`app.rs:227-256`; `luna-app/src/hot/native.rs:40-52`) | `App::add_linked_module(s)` (`app.rs:263-282`) | `luna_script::load` (`lib.rs:297-358`) |
| engine interface | Rust, in process | C ABI 2.5 (`luna-abi/src/lib.rs:19`, `luna-abi/src/host.rs:5`): 32 host and 143 C functions (`luna-abi/abi.json`) | the same ABI, called directly | 30 raw functions |
| grant checks | none (ADR 0028) | at the boundary (`luna-app/src/hot/mod.rs:57-124`) | at the boundary | at the boundary |
| reload | no | a new library | no | the source again |
| platforms | all | native | web (and native) | all |
| `game.combat` in this form | `luna-example-gameplay/src/lib.rs:86-155` | `luna-example-hot-gameplay/src/lib.rs:248`, `:331` | the same crate (`Cargo.toml:9-13`) | `luna-example-gameplay/scripts/combat/combat.ts` (101 lines) |

One `luna_module!` per crate defines the library's unmangled entry points, so one library is one module (derived from `luna-abi/src/lib.rs:759-845`). A compiled script module would be a native or linked module whose crate is generated: the AOT research's slice emits a `luna_module!` crate, built as a shared library natively and listed among the linked modules on the web (`docs/research/scripting-aot.md` §9.2; ADR 0023 "Future options").

---

## 3. One module, Rust and script parts: the gap

- **Identity.** One manifest, one `Module`, one `Build` (`luna-app/src/module.rs:14-25`), one name unique in the App (`app.rs:344-348`). The script host makes the whole module: `ScriptModule` keeps its `Host` and `Program` private (`luna-script/src/module.rs:18-30`), so no Rust `Module` can hold a script part or the reverse.
- **Calls between the parts.** Between modules only API tables, capabilities and Registry data cross (`luna-app/src/api.rs:218-309`; `luna-app/src/module.rs:502-577`). A Rust module calls a script's table through `api_facade!` (`luna-script/tests/apis.rs:212-282`) and a script a Rust table (`apis.rs:147`), as two modules. A module cannot use its own table: `resolve` finds the provider among the modules being added, itself included, and the registration loop then waits on itself (`app.rs:353-365`, `:375-422`; derived: `DependencyCycle`). A script entry called back from inside the same script's call is `WRONG_PHASE` (`host.rs:162-187`), so script → Rust → script within one call fails.
- **Data.** The module that registers a component owns it; output components are written by their owner only (`boundary.rs:25-40`); a script's `owned` list holds only the components its registrations created, and a layout a Rust type registered never migrates (`luna-ecs/src/snapshot.rs:883-895`). A component both halves define needs one layout source.
- **Contract, checks, lifecycle.** `Undeclared` compares one manifest with one module's registrations (`app.rs:528-543`). A static Rust half is unchecked and a script half checked (ADR 0028). Reload, faults (one fault unloads the module and suspends its users), the determinism class and the docs directory are per manifest. Replicas run a script's systems only; its API entries run one call at a time on its own context (design §7.4).

A mixed module therefore needs (derived): one name and manifest over two code units; calls between the parts that are neither API tables nor refused re-entry; one owner and one layout for the data both write; one check rule; one fault scope; and a reload rule (both parts together, or the compiled part kept while the script part reloads).

---

## 4. Several modules in one game project

- **Declaration.** `project.luna`'s `modules` names engine modules from a fixed table of constructors (`luna/src/project.rs:33-84`). A game's own modules are not listed; they are found: every `.luna` file below `module_dirs` whose first section is `[module …]` (`project.rs:310-325`). `<stem>.ts` or `<stem>.js` beside the manifest makes a script module, else `<prefix><stem>.<dll>` a hot library (`project.rs:344-380`).
- **Dependencies.** `[requires <name> <semver>]` and `uses.apis` (the provider found by table name and minor) (`luna-app/src/app.rs:375-422`); modules added together that depend on each other in a ring fail with `DependencyCycle` (`app.rs:353-365`).
- **Resolution and order.** `module_dirs` manifests load sorted by path; a failed one is retried after the others until a round adds nothing, then the first error is returned (`project.rs:326-341`). Each `add_module` resolves against the modules already present, and modules enable in dependency order (`app.rs:473-558`).
- **Build per platform.** Natively, scripts are read from source at load and hot modules from prebuilt libraries in the directory (`project.rs:351-354`, `:364-373`). On the web, the cooked pack carries the manifests, `api/` descriptions, docs and `.ts`/`.js` files below `module_dirs` (`luna-scene/src/cook.rs:294-326`); scripts load from the pack (`project.rs:355-362`); a hot module's manifest there fails with "no library" (`project.rs:374-378`); Rust modules arrive as linked crates listed by the web entry (`luna-demo/src/web.rs:9-14`), which `Project::run` adds after `module_dirs` (`project.rs:237`, `:247-248`). A script module that requires or uses one of them therefore fails to resolve on the web (derived; no test covers it).
- **Reload one module.** `App::reload_module` disables and enables it, its dependents suspended meanwhile and loaded again after it (`app.rs:302-309`): a script reloads its source, a hot module a new shadow copy of its library.

Missing for a project with several custom modules, some Rust, some interpreted and some compiled scripts (derived): a list of the project's own modules and the form each takes per platform and per build (development: interpreted with hot reload; release: compiled); an order on the web that adds linked modules before the scripts that need them; and a build step that compiles chosen script modules into the game, natively as libraries and on the web into the engine's one wasm module, so the engine's wasm is rebuilt per game. Compiling also needs, at build time, the layouts and API descriptions of every contract module a script imports, which today only a running App produces (`dts.rs:103-125`).

---

## 5. Build paths per platform

| | native (Vulkan) | web (wasm32, WebGPU) | iOS |
|---|---|---|---|
| target | yes | yes | none: R1.2 names two targets, native and browser (`docs/requirements.md:8`) |
| engine and static Rust modules | one binary | one wasm module | — |
| Rust hot modules | a `cdylib` each, ABI 2.5, reloadable | `rlib`s linked into the wasm, not reloadable | — |
| trusted scripts | V8 with feature `v8` (off by default), else QuickJS-NG without limits | the browser's JS engine, in an iframe realm per module | QuickJS-NG in the design's table, "not luna targets" (`docs/design/scripting.md:360`); unconfirmed |
| sandboxed scripts, `script.eval` | QuickJS-NG | QuickJS-NG compiled into the wasm (`luna-script/src/backend.rs:91-97`) | unconfirmed |
| TypeScript transform | oxc, at every load | oxc in the wasm, at every load | — |
| compiled script module | not built (AOT slice: a `luna_module!` shared library) | not built (AOT slice: a linked module) | — |

---

## 6. Baselines

Milliseconds per frame unless stated. "RES" is `docs/research/scripting.md`, "AOT" `docs/research/scripting-aot.md`, "design" `docs/design/scripting.md`.

| measurement | Rust | V8 | browser | QuickJS-NG | typed TS → Rust (B) | machine, source |
|---|---:|---:|---:|---:|---:|---|
| integrate, 100k rows, luna's runtime and views | 0.0707 | 0.144 | | 35.9 | 0.0889 | Ryzen 9 9950X, AOT §4.1 |
| frame of 8 systems, 100k | 2.21 | 8.67 | | 283 | 2.62 | same |
| 10% of 100k read another entity (`get`) | 0.0658 | 4.73 | | 23.6 | 0.0934 | same, before S13 |
| 10% of 100k send an event, a second system reads | 0.120 | 9.69 | | 39.9 | 0.822 | same, before S13 |
| 10% of 1M send an event (after S13's batching) | 1.57 | 3.78 | | | | design §6.9; release, pinned, machine not named |
| 100k-row two-column system, 4,096-row chunks (the gate) | 0.072 | 0.159 | 0.2 | 17.1 (36.2 before inlining) | | design §6.7, §6.8, §6.9; machine not named (unconfirmed) |
| 100k-row chunk pass over bare typed arrays | 0.019 (0.085 in the web module) | 0.17 | 0.20 | 15.8 (9.0 in the web module) | | Ryzen 9 9950X, Chromium 157, RES §8.3 |
| frame of 8 systems, 1M, 12 threads | 3.58 (RES) | 9.90–12.0 | | 328–395 | | Ryzen 9 9950X, design §7.4 |
| parallel integrate, 1M, 1 / 12 threads | 0.141–0.146 (12) | 1.47–1.56 / 0.50–1.05 | | 170.6–176.1 / 21.2–28.6 | | same |
| `chunk.get`, per call | 12× faster | 26.3–26.9 ns | | 2.4 µs (before S13) | | design §6.7, §6.9; AOT §4.1 |
| API call from a chunk, per call | | 0.080–0.084 µs | | 0.74–0.79 µs | | design §6.7, §6.9 |
| `script.eval` of `return 1`, end to end | | | | 0.73–0.86 ms | | design §8.4, §6.10 |
| context creation | | 1.7 ms | | 0.7 ms | | Ryzen 9 9950X, design §11.3 |
| oxc transform of `turret.ts` (3.5 KB) | 0.020 ms native, 0.05 ms in Chrome | | | | | Ryzen 9 9950X, design §11.1 |

Sizes and build times: V8 adds 47.7 MB to a stripped native binary, against 46.0 MB for the whole native demo (design §11.2); QuickJS-NG adds 1.11 MB (406 KB gzipped) and oxc 2.50 MB (746 KB gzipped) to a 100,348-byte web module (design §11.1). Prototype B generated 14,450 bytes of Rust (432 lines) for 11 systems, added 36 KB to the binary, translated in 0.23 ms, rebuilt in 2.7 s with fat LTO or 0.12 s with cargo's default release profile, and built for wasm32 unchanged (AOT §4.2). Not measured anywhere: a script or hot module's reload time, startup with several script modules, and rebuilding the engine's wasm with a compiled module in it.

---

## 7. How much of today's TypeScript fits a statically typed subset

### 7.1 Corpus and method

| corpus | scripts | non-blank lines | bytes | what |
|---|---:|---:|---:|---|
| example modules | 9 | 355 | 16,382 | `counter.ts`, `combat.ts`, `spin.ts`, `orbit.ts`, `turret.ts` and the four scripts of `luna-demo/src/web.rs` |
| example tests | 4 | 134 | 5,722 | `counter`, `combat`, `spin`, `orbit` `.test.ts` |
| engine test scripts | 74 | 877 | 41,032 | strings in `luna-script/tests/*.rs` and its `mathbits` fixture, plus two empty modules (`luna-scene/tests/assets.rs:947`, `luna/tests/project.rs:123`); 2 more are deliberate syntax errors |
| `script.eval` code | 123 | 659 | 33,929 | 70 `lang = "eval"` doc examples in 13 doc files, 17 in the smoke scripts and `advanced_scene.ts`, 36 in tests (26 in `luna-script`, 10 in five other crates) |

Guide code blocks are excerpts of these files, which `luna-script/tests/guide.rs:50` enforces, so they are not counted twice; prototypes under `research/` (19 files, 1,572 lines) are left out. Eval code is wrapped as `script.eval` wraps it (imports moved out, the rest the body of `async function (luna: EvalLuna)`, `luna-script/src/eval.rs:136-166`). The type check resolves `luna` to `luna.d.ts` and types every contract module (`luna.scene`, `game.combat`, …) as `any`, since their declarations are generated from a running App (`dts.rs:103-125`).

### 7.2 What the code uses

Occurrences, with the number of scripts in parentheses where it helps.

| construct | example modules (9) | example tests (4) | engine tests (74) | eval (123) |
|---|---|---|---|---|
| contract written as literals (design §5.10) | all: 13 components and 4 channels at top level; 10 systems, 5 capabilities, 2 `api.provide`, 2 `api.use` in `load` | — | all but one computed name (`parallel.rs:139`, a replica test) | — |
| classes, `this`, `enum` | 0 | 0 | 1 class, 1 enum (`typescript.rs:20-23`, a transform test) | 0 |
| `new` | `Status` 3, `RangeError` 1, `Map` 2, `Array` 1, `Uint8Array` 2 | `Array`, `Float64Array`, `Uint32Array` | `Error` 5, `Status` 2, typed arrays 3 | typed arrays 4 |
| closures | 18 (9), all registration callbacks (`run`, capability handlers, API entries) | 1 (`map`) | 105 (58): 77 registration, 3 iteration, 25 others (the fixture's function tables, a helper taking a callback) | 28 (23): 22 iteration callbacks (`map`, `filter`, `find`), 6 local helpers |
| … capturing a local of `load()` or another function | 10 (6): singletons, API wrappers, blob handles, symbol ids; 2 mutate it (event cursors, `combat.ts:42`, `:78`) | 1 | 14 (12) | 0 |
| … capturing a module-level `let` | 0 | 0 | 5 (4): call counters, a kept view | 0 |
| generics written | `Map<Entity, {…}>` 2 (`combat.ts:46`, `:82`) | 0 | `Record<string, Op>` 2 | `Record` 1 |
| `luna` calls typed by generic inference | 51 | 27 | 190 | 135 |
| union types written | 0 | 0 | 2 (`A \| null`, a function or `null`) | 0 |
| `any` / `unknown` written, casts | 0 | 0 | 0 | 1 `unknown` |
| parameters typed `any` (by `luna.d.ts`'s `any` slots or by nothing) | 2 (`web.rs`) | 0 | 11 | 7 |
| `obj[string]`, `in`, `delete`, `Object.*` | 0 | 0 | 10 (4): `OPS[op]`, `Math[k]`, `globalThis[n]` | 3: `actions[name]`, `Object.entries` |
| object spread | 1 (`{ ...t, cooldown }`, `turret.ts:63`) | 0 | 0 | 1 |
| `?.` / `??` / `!` | 3 / 6 / 1 | 4 / 0 / 6 | 2 / 1 / 0 | 6 / 1 / 0 |
| `throw` | `new Status` 3, `new RangeError` 1 | 0 | `new Error` 5, `new Status` 2 | 0 |
| `try`/`catch` | 0 | 0 | 8 (7), fault probes | 0 |
| `async`, `await`, generators | 0 | 0 | 0 | 1 `await` (`agents.rs:115`) |
| `for…of` | 3: a `Map` (2), an array slice | 2 | 1 | 11, over query results |
| array methods | 8: `push`, `slice`, `splice`, `indexOf`, `fill` | 3: `map`, `join`, `fill` | 4 | 39 (28): `push`, `map`, `filter`, `find`, `includes`, `slice`, `join` |
| typed arrays | 2 | 2 (two views of one buffer, `orbit.test.ts:10`) | 3 | 4 |
| strings | 2 template strings (error messages) | 5 templates (assert messages), `toString(16)` | 3 templates, `String()`, `+` on error names | 7 templates, `split`, `charCodeAt`, `String.fromCharCode(...)` |
| integer-only operators (`\|`, `&`, `<<`, `>>`, `>>>`, `%`) | 3 (`web.rs:54`, `orbit.ts:48`) | 4 (FNV hash with `Math.imul`) | 11 | 7 (layer bit masks) |
| `Math` | 17: `fround` for `f32` arithmetic, `max`, `sin`, `cos`, `pow`, `atan2`, … | 9 | 8 | 4 |
| imports | `luna` 14 (5 `import type`), contract modules 6, no relative files | `luna` 4 (`import type`), contract modules 5 | `luna` 67, contract modules 4, relative files 4 | `luna` 14, contract modules 123 |
| strict type check against `luna.d.ts` | 6 pass; `spin`, `turret`, `combat` fail only on contract-module values (`any` here) | 0 pass, all on their own module's contract values | 56 pass; 14 fail without contract imports | 72 pass |

The engine tests' failures without contract imports are deliberate fault probes, `chunk.get(...)` used without an `undefined` check (`gate.rs:245`, `:715`, `:718`; `parallel.rs:39`, `:218`) and two gaps in `luna.d.ts`: `cx.api(name)` with a table's name returns `unknown` in a capability (`luna.d.ts:297`) where `api.use(name)` returns `any` (`:321`), and `channel()` takes a `default` the runtime uses (`luna.js:111`, `:323-328`) but the declaration omits (`luna.d.ts:186-190`).

### 7.3 What a typed subset must reject or restrict

**Reject**: no example module uses these; the tests that do probe faults, the transform or `luna.math` (the `mathbits` fixture), and eval code stays interpreted (below).
- Classes, `this`, enums and parameter properties; `any`, `unknown` and casts.
- Dynamic property access by computed string, `in`, `delete`, computed keys, `for…in`, `Object.keys`/`entries`.
- `async`/`await`, generators, promises: already a fault on the browser backend (design §6.8).
- `try`/`catch`, and module-level mutable variables read by callbacks, which replicas and reload already treat as a discarded cache (design §5.9, §7.4).
- Functions as data (the `mathbits` fixture's `Record<string, Op>` of functions or `null`), two typed-array views of one buffer, string processing beyond literals, templates and comparison.

**Restrict to a typed form**: the example modules use these.
- **Closures**: callbacks written in place in `system`, `capability` and `api.provide`, capturing `load()`'s values; captured `let`s are module state until the next reload. Prototype B rejected this (`counter.ts` 18:3, `singleton()` inside `load`; `turret.ts` 22:1, a top-level helper function; `scripting-aot.md:288`).
- **Records**: object literals of a known shape for descriptors, values and results (85 in the example modules), object spread to update one.
- **Optional values**: `chunk.get` and `registry.get` return `V | undefined` (`luna.d.ts:244`, `:352`), handled with `?.`, `??`, `!` and truthiness; prototype B rejected `??` (`scripting-aot.md:122`).
- **Arrays**: growable `T[]` with `push`, `slice`, `splice`, `indexOf`, `includes`, `fill` and `new Array(n)`; vector arguments as tuples; fixed array fields, declared as tuples (`dts.rs:36-42`), are read and changed as arrays (`combat.ts:55-65`).
- **`Map<K, V>`** iterated in insertion order: `combat.ts:68`, `:98` queue one command per entry in that order, so a Rust form needs an insertion-ordered map to keep the same commands and snapshot (derived).
- **Exceptions**: `throw new Status(code, message)` becomes the caller's status; any other throw faults the module (`counter.ts:45` faults on `u32` overflow on purpose).
- **Numbers**: TypeScript has one `number`; `luna.d.ts` gives every numeric field `number`, `u64`/`i64` `bigint` and entities `Entity = number` (`luna.d.ts:6`, `:89`; `dts.rs:26-33`). Integers are implicit: loop counters, row indices, `count` arguments, `i % 7`, shifts, a `u32` overflow tested in doubles (`counter.ts:45`), entity ids; `f32` arithmetic is spelled `Math.fround` (`combat.ts:89`, `:94`). A compiler infers them, as prototype B's `Nat`/`Int`/`Num` lattice did (`scripting-aot.md:99`), or the subset spells them.
- **The `luna` API's types**: views and records are typed by conditional and mapped types with key remapping (`View<F>`, `Values<F>`, `` `set${Capitalize<P>}` ``, `luna.d.ts:89-109`). A compiler can treat the API as built-ins typed from the literal layouts, as prototype B did, instead of implementing TypeScript's type-level language (`scripting-aot.md:122`, `:316`).
- **Imports**: `luna`, `import type` and contract modules, whose layouts and API descriptions the compiler needs at build time.

`script.eval` code is written by an agent at the moment it runs at the invoke boundary, so it is never compiled; it uses the dynamic part of the language (iteration callbacks, dictionaries, spread, `typeof`, `Object.entries`) and needs the language's interpreter wherever agents work, the web included (QuickJS-NG in the wasm today). Module tests drive a module from outside and can stay interpreted (derived).

### 7.4 What the declarations and `script.describe` give agents

- **`luna.d.ts`** (396 lines): the runtime's types. Handles carry their record and view types (`ComponentHandle<V, W>`, `luna.d.ts:130-138`); views have `field(i)` and `setField(i, v)` per field (`:101-109`); `EvalLuna` and `Test` type eval code and tests (`:350-396`). It holds 18 `any`s, the ones that carry data being `api.use(name)`, `invoke` results, capability arguments, API entry inputs and `ApiContext.out` (`:300`, `:311`, `:321`, `:325`, `:346`, `:374-387`).
- **Per module, generated**: for each component and channel of an enabled module, its doc summary, a record interface, a `<Name>View` interface and the handle constant; for each API table an `ApiTable<{ entry(input: {…}): {…} }>` with each entry's doc and thread class (`dts.rs:103-152`), from any module, Rust or script. Numeric kinds collapse to `number` and arrays to tuples (`dts.rs:26-42`): the kinds a compiler needs are in the layouts the generator reads, not in what it writes.
- **`script.describe { module | api | component | channel }`** returns those declarations with the import line `script.eval` uses and each item's doc summary and `eval` examples; with no argument, `luna.d.ts` (`describe.rs:12-101`; `lib.rs:239-282`). The MCP server tells agents to call it first and then `script.eval` with TypeScript (`luna-mcp/src/server.rs:24-25`). `luna-script-types <dir>` writes the same files and a `strict` `tsconfig.json` for editors (`luna-script/examples/luna-script-types.rs:55-80`).
- **Never checked by the engine**: luna does not type-check (`luna.d.ts:1-2`; design §5.1), so type errors show only in an editor. `luna.d.ts` declares no globals and the generated `tsconfig.json` sets no `lib`, so an editor accepts the pruned `Date`, `setTimeout` and `Math.random` (`backend.rs:26-43`) that throw at run time (derived from TypeScript's default libraries; not checked in an editor).

What a new compiler keeps for agents (derived): declarations generated from the same layouts and API descriptions, in the chosen language; `script.describe` returning them with docs and `eval` examples; error positions in the source (oxc source maps today, design §5.1); and a checker that runs in the engine, which today has none.

---

## 8. Migration inventory

| what | where | size |
|---|---|---|
| script host, bound to JavaScript (derived split) | `luna-script/src/`: `transform.rs` 190 (oxc), `inline.rs` 895 (accessor inlining), `esm.rs` 369 (browser module functions), `dts.rs` 171, `describe.rs` 109, `quickjs.rs` 514, `v8.rs` 794, `web.rs` 381; `runtime/`: `luna.js` 829, `math.js` 1,291 (`luna.math`), `realm.js` 232, `luna.d.ts` 396 | 6,171 lines |
| script host, the seam | `host.rs` 610, `raw.rs` 1,150, `module.rs` 133, `replica.rs` 94, `backend.rs` 251, `lib.rs` 393, `eval.rs` 324, `contract.rs` 109, `source.rs` 166, `testing.rs` 180; JavaScript inside them: `PRUNE`, the eval wrapper, contract modules emitted as JavaScript | 3,410 lines |
| host tests | `luna-script/tests/`, 15 files and `common/` | 4,626 lines, embedding 72 module scripts (2 deliberately invalid), 1 test file and 26 evals |
| example modules | `luna-demo/assets/modules/counter/` (`counter.ts` 80 lines, 3,399 B; `counter.test.ts` 26, 1,100 B; manifest 472 B); `luna-example-gameplay/scripts/combat/` (`combat.ts` 101, 4,509 B; `combat.test.ts` 69, 2,407 B; manifest 580 B); `luna-script/examples/` (`spin`, `orbit`, `turret` with tests, manifests, API descriptions and docs: 450 lines, 17,772 B); four scripts in `luna-demo/src/web.rs` | 489 non-blank script lines |
| fixtures | `luna-script/tests/fixtures/mathbits/mathbits.ts` | 108 lines, 4,550 B |
| eval code | 70 doc examples in 13 doc files (physics 33, renderer 11, ui 7, core 5, platform 3, ecs, hair and scene 2 each, assets, logic, resources, script and spin 1 each), run by `check_docs`; `luna-demo/scripts/advanced_scene.ts` (95 lines); `mcp_smoke.py` (630 lines) and `browser_smoke.py` (948 lines) with 16 evals; tests of `luna`, `luna-demo`, `luna-mcp`, `luna-agent-link`, `luna-example-gameplay` | 123 scripts, 659 lines |
| engine code naming the language | `luna/src/project.rs:347-350` (`.ts`/`.js` beside a manifest), `luna-scene/src/cook.rs:314` (ships `.ts`/`.js`), `luna-mcp/src/server.rs:24-25` (agent instructions), `luna/Cargo.toml:18` (`luna-script` in every game) | a few lines each |
| docs | `docs/design/scripting.md` (644 lines), `docs/guides/scripting.md` (318 lines, 9 TypeScript blocks), TypeScript blocks in `module-authoring.md` (1) and `gameplay.md` (2), ADR 0022 and 0023, the checklist's C18 rows (`docs/checklist.md:280-299`) | |

---

## 9. Sources

- Code: `luna-script` (`src/lib.rs`, `module.rs`, `backend.rs`, `host.rs`, `raw.rs`, `eval.rs`, `dts.rs`, `describe.rs`, `runtime/luna.js`, `runtime/luna.d.ts`, `testing.rs`, `tests/`, `examples/`), `luna-app` (`src/module.rs`, `app.rs`, `boundary.rs`, `api.rs`, `hot/`, `testing/docs.rs`), `luna-abi` (`src/lib.rs`, `src/host.rs`, `abi.json`), `luna-ecs` (`src/query.rs`, `component.rs`, `schedule.rs`, `snapshot.rs`), `luna/src/project.rs`, `luna-scene/src/cook.rs`, `luna-demo`, `luna-example-gameplay`, `luna-example-hot-gameplay`, `luna-mcp/src/server.rs`.
- Docs: `docs/design/scripting.md` (§5, §6.5–§6.10, §7.4, §8, §11), `docs/requirements.md`, ADRs 0022, 0023 and 0028, `docs/research/scripting.md` (§8.3), `docs/research/scripting-aot.md` (§2–§4, §6, §9), `docs/research/script-authoring.md` (§7.3).
