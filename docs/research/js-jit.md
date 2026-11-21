# A JIT for luna's JavaScript engine

Research ticket #460 of map #396. On 2026-11-14 the user set a new direction for the map: luna implements its own JavaScript execution engine modeled on QuickJS, gives it a JIT, and keeps its JavaScript-to-Rust compiler ("直接参考quick实现执行引擎，再为其添加jit能力，同时我的编译器也还要有"); the model is the official QuickJS by Fabrice Bellard, not QuickJS-NG ("不要ng，从官方"); everything is anchored to **ECMAScript 2026** (ECMA-262 17th edition, approved by Ecma's 131st General Assembly in Geneva on 2026-06-30 [E1]); and V8 has no role, not even for a transition ("不需要v8过渡期"). In this note V8 is a yardstick only.

Question: what JIT should luna's engine get, and where can it run? What a JIT is for in luna (§1); how production engines tier (§2); tiers measured on luna's own shapes (§3); the candidate tiers (§4); what each platform allows (§5); deoptimization, equality with the interpreter and determinism (§6); size, latency, memory and maintenance (§7); how the JIT fits each engine option of the sibling ticket #459 (§8); recommendation (§9), slices (§10) and the user's decisions (§11).

Builds on [`script-language-backends.md`](script-language-backends.md) (#399, "backends §n": Cranelift from typed operations measured, platform rules), [`scripting-aot.md`](scripting-aot.md) ("AOT §n"), [`script-language-prior-art.md`](script-language-prior-art.md) ("prior art §n"), the design [`compiled-scripts.md`](../design/compiled-scripts.md) ("design §n"), ADRs 0042–0044, and `crates/luna-js2rs` as built (T1 and T2 merged; T3, the differential fuzzer and the test262 subset, on branch `t413`). The engine itself (fork official QuickJS in C, reimplement its design in Rust, or build on an existing Rust engine) is #459's question, researched in parallel; nothing here depends on its answer.

Notes: researched 2026-11-14. Measurements (method in §3.1) were taken on this machine, an **Intel Core i5-14490F**, Linux 7.0, with node 24.20.0 (V8 13.6.233.17), bun 1.4.2 (JavaScriptCore, WebKit `2e2aa22`), CPython 3.14.4 (Ubuntu's build, `--enable-experimental-jit=yes-off`) and official QuickJS at `e585640` (2026-11-10, release 2026-06-04 plus fixes) built with gcc 15 `-O2` outside the repository. Other agents' builds and a fuzzer shared the machine (load average 7–10), so each cell is the minimum of seven pinned process runs (§3.1). Cranelift's numbers are #399's, on the same machine. Nothing of luna was built or run. Sources are primary and listed in §13 with versions and dates; web pages were read on 2026-11-14. "Derived" marks a conclusion drawn from cited facts or measurements; "unconfirmed" a claim without a primary source.

---

## TL;DR

- **luna has two kinds of code, and they need two very different JITs.** Functions `luna-js2rs` types completely (systems over columns, helpers on numbers and records: what the compiled form compiles to Rust) have proven types, so compiling them needs no speculation, no inline caches and no deoptimization: the JIT lowers the typed IR `luna-js2rs` already builds. Everything else (classes, strings, polymorphic and `any` code) is untyped JavaScript, where a JIT gains only through inline caches, profiling and speculation with deoptimization, the machinery V8, JavaScriptCore and SpiderMonkey each built over a decade.
- **The first useful JIT is the typed tier: Cranelift from `luna-js2rs`'s typed IR**, natively on desktop and Android, entered through the checked entries, trampolines, captures and fingerprint links the compiled form already has. On luna's kernel it runs at 0.257 ms per 100k rows: 1.23× the Rust the compiled form emits, level with V8's TurboFan (0.218–0.258 ms) and JavaScriptCore's FTL (0.298 ms), and **31× faster than official QuickJS's interpreter (8.04 ms)**. It compiles a function in 50–110 µs and adds 4.9 MB, more than four times the 1.07 MB of machine code official QuickJS compiles to (without Intl and Temporal). What it buys: compiled speed for typed code during development and in native builds without rustc (compile on save, T7, was dropped because V8's JIT would serve development; without V8, typed code otherwise runs at interpreter speed), for modders and agents without a toolchain, and for hot updates on desktop and Android.
- **On the web the same IR becomes WebAssembly at run time.** The kernel emitted as 249 bytes of wasm and compiled against the engine's memory takes 110–230 µs for the first module and 11–29 µs per module after it, then runs at 0.27 ms (V8) and 0.33 ms (JavaScriptCore) per frame, bit-identical to every interpreter and within 1.1–1.25× of Rust compiled into the engine's wasm (0.22 / 0.30 ms). Chrome compiles up to 8 MB synchronously on the main thread since 2023; a page's CSP must allow `'wasm-unsafe-eval'`; with JavaScriptCore's JIT off (as in Safari's Lockdown Mode) the module runs on its wasm interpreter at 5.0 ms.
- **iOS and consoles get no JIT.** On iOS `MAP_JIT` needs an entitlement ordinary apps do not get and `pthread_jit_write_protect_np()` "isn't available on iOS"; Xbox forbids JIT; PlayStation and Switch rules are not public. There the compiled form (Rust in the app binary) and the interpreter run.
- **For untyped code, a faster interpreter comes before any JIT.** Measured tier by tier on the shapes: a baseline JIT that only removes dispatch gains 1.15–1.20× (V8's Sparkplug over Ignition), and CPython's copy-and-patch JIT 0.93–1.05× (3.15 reports 7–8% on its suite); one with inline fast paths and inline caches gains 2.1–7.2× (JavaScriptCore's Baseline over its LLInt) and would put luna 2.6–4.3× above official QuickJS; only speculative optimizing tiers reach 11–37× over official QuickJS, and they need deoptimization. Official QuickJS has no inline caches (every property access hashes into the object's shape) and runs the combat shape 1.9× slower than V8's own interpreter: inline caches in the interpreter are worth more first, and they run on iOS and in wasm too. A Hermes-class baseline JIT is about 33,000 lines (about 14,000 per architecture).
- **Against V8 (yardstick only):** level on typed code; on untyped code V8's optimizing tiers stay 9–11× ahead of official QuickJS (agents 3.32 against 0.30 ms; combat 9.82 against 1.07 ms until T4 types it), 2.4–4.3× ahead of a JavaScriptCore-Baseline-class tier (combat 2.56 against 1.07 ms, agents 1.29 against 0.30 ms).
- **Correctness carries over.** The JIT is a third form of one typed IR: every module test, T3's differential fuzzer and its test262 subset run it beside the interpreter and the compiled form; it calls the same `libm`; Cranelift never fuses a multiply and an add on its own (no such rule in 0.137.1); the IR's NaN canonicalisation on stores applies unchanged. Sandboxed code (`script.eval`, untrusted modules) stays interpreted.
- **It fits all three of #459's options,** because the typed tier meets the engine only at the compiled form's boundary: it can produce an in-memory module library, the shape `Library::Linked` already gives luna.script. A baseline JIT for untyped code is bound to the engine's bytecode and value layout, and fits a Rust reimplementation designed for it best.

---

## 1. What a JIT is for in luna

luna runs four kinds of script code (design §2, §4.1; scripting design §8):

| code | today's forms | what a JIT could do |
|---|---|---|
| registration: a module's top level and `load` | interpreted, by rule, in every form | nothing: it runs once per load (design §15) |
| functions `luna-js2rs` types completely: systems over views, helpers, API entries and handlers on numbers and records (T2; T4 adds records in an arena, arrays, `Map`, closures, `try`) | interpreted, or compiled to Rust when the build ships the module compiled (opt-in per build, map #396 decision of 2026-11-14) | compile the same typed IR at run time: no rustc, no build |
| the rest of a module: classes, strings, `Set`, `JSON`, generators, `async`, polymorphic helpers, anything `luna-js2rs` reports as interpreted (design §2.1, §2.4) | interpreted | a baseline JIT over the engine's bytecode, or speculation |
| `script.eval` and sandboxed modules | interpreted, sandboxed (fuel, memory cap) | nothing, by the trust rule compiled code already follows (ADR 0042) |

With V8 gone (2026-11-14), the interpreter becomes luna's own engine, compiled into the engine's wasm module on the web. Three facts of luna's design make a JIT simpler than a browser's (derived from design §4 and backends §5.2):

- **The unit is the function, linked by fingerprint.** A changed function is retyped and compiled again; nothing is patched in place.
- **Systems return every frame and no stack is suspended across frames or reloads** (design §15). Switching tiers at a function's entry suffices; no on-stack replacement is needed.
- **State lives in the Registry and module cells.** Compiled code holds no reference into the interpreter's heap (design §4.4), so typed JIT code needs no stack maps, no write barriers and no reference counting.

## 2. How engines tier

| engine | tiers, lowest first | what the baseline tier does | how the top tiers get fast | reported gains and compile costs |
|---|---|---|---|---|
| **V8** 13.x | Ignition → Sparkplug → Maglev → TurboFan | Sparkplug compiles "directly to machine code in a single linear pass over the bytecode", with no IR; "most Sparkplug code just calls into 'builtins'"; it keeps the interpreter's frame layout [V1] | feedback vectors; Maglev and TurboFan speculate and deoptimize ("Maglev code needs to be able to deoptimize") [V2] | Sparkplug: Speedometer +5–10% (2021) [V1]; over Ignition, Sparkplug +45% JetStream and +41% Speedometer, TurboFan 4.35× JetStream; Maglev compiles "roughly 10x slower than Sparkplug, and 10x faster than TurboFan" [V2]. Without executable memory (`--jitless`): Speedometer 2.0 "around 40% slower", no WebAssembly [V3] |
| **JavaScriptCore** | LLInt → Baseline → DFG → FTL | Baseline is "a bytecode template JIT" that "does no OSR speculations" but has "a handful of diamond speculations" from profiling and "comprehensive support for polymorphic inline caching" [J1] | DFG and FTL speculate; "a failing type check exits out of the optimized function back to the equivalent point in the unoptimized code" (OSR exit) [J1] | per bytecode on JetStream 2, Baseline about 2× LLInt, DFG about 5× Baseline, FTL about 1.5× DFG; DFG compiles in about 4× Baseline's time, FTL about 6× DFG's; tier-up at 500, 1,000 and 100,000 points (15 a call, 1 a loop iteration) [J1, 2020] |
| **SpiderMonkey** | C++ interpreter → Baseline Interpreter → Baseline JIT → Ion (Warp) | the Baseline Interpreter is generated by the Baseline JIT's code generator, shares its inline caches and frame layout, and starts "at least 10 times faster" than Baseline JIT compilation [S1] | Warp builds Ion's MIR "solely on CacheIR data collected by the baseline tiers" [S2] | Speedometer 31 → 52 (Baseline Interpreter) → 69 (Baseline JIT) [S1, 2019]; Warp: Google Docs load −20%, Speedometer +10–12%, 8% less JS memory [S2, 2020] |
| **Hermes** (`static_h`) | interpreter → JIT | "a simple, single-pass baseline compiler", one bytecode instruction at a time with asmjit; inline property caches; "No deopt and no speculation" [H1] | none beyond the baseline; Static Hermes compiles typed code ahead of time instead (prior art §2.1) | arm64 and x86-64 (System V) only; "disabled *except* on macOS and Mac Catalyst" on Apple platforms; code capped at 32 MB; 33,274 lines at `c319a1a0d` (5,373 shared, 13,639 for arm64 and 14,262 for x86-64 with their headers) [H1] |
| **LuaJIT** | interpreter in assembler → trace compiler | – | traces with "SSA-based optimizations" [L1] | JIT disabled on iOS and consoles (backends §7, [C1] there) |
| **Luau** | interpreter → opt-in native code per script or function | – | native code guesses types, annotations help, mismatches "trigger unnecessary checks" or de-optimization back to the VM [U1] | server scripts and Android clients only; code-size limits per block, function and script [U1] |
| **CPython** | specializing interpreter → micro-op traces → copy-and-patch JIT | stencils compiled by LLVM at build time and patched at run time; no LLVM at run time [P1] | the trace optimizer (3.15: a tracing front end, basic register allocation, reference counts elided) [P3] | "about as fast as the existing specializing interpreter", 10–20% more memory [P1]; 3.14: "from 10% slower to 20% faster" [P2]; 3.15 (2026-10-09): 7–8% geometric mean on x86-64 Linux, 11–12% on AArch64 macOS, "from roughly 15% slowdown to over 100% speedup" per benchmark [P3] |
| **Deegen** (LuaJIT Remake) | generated interpreter → generated baseline JIT | the interpreter and a baseline JIT generated from one semantic description; "negligible startup delay" [D1] | – | interpreter 31% faster than LuaJIT's; baseline JIT 360% faster than PUC Lua and 33% slower than LuaJIT's optimizing JIT [D1, 2024] |

What they agree on (derived):

1. **Inline caches and profiles live in the lowest tier.** LLInt caches a structure and offset per `get_by_id` [J1]; SpiderMonkey moved its inline caches into an interpreter so that profiling starts before any compile [S1]; Warp then made those caches the optimizing tier's only input [S2]. Every higher tier consumes what the interpreter records.
2. **A baseline JIT keeps the interpreter's frame layout and never deoptimizes** (Sparkplug, JavaScriptCore's Baseline, SpiderMonkey's Baseline, Hermes), so execution can switch between them at any bytecode boundary.
3. **The baseline tier's gain depends on what it inlines.** Calling the interpreter's handlers (Sparkplug, CPython's stencils) saves dispatch: tens of percent. Inlining fast paths guarded by inline caches (JavaScriptCore's Baseline, Hermes) saves the type tests and lookups too.
4. **Large multiples on untyped code come only from speculation**, which needs OSR exit or deoptimization, invalidation and a second compiler: Maglev, TurboFan, DFG, FTL, Ion.

## 3. Tiers measured on luna's shapes

### 3.1 Method

- **Shapes** (one JavaScript file run unchanged by every engine; checksums equal on every engine and tier):
  - **kernel**: backends §9's loop over four `Float32Array` columns of 100,000 rows (`x = px[i] + vx[i] * dt`, a bounce per axis); checksum `734657d6` (FNV-1a of the columns' bytes after 60 frames; backends §3.1 hashed 32-bit words, hence its `ccd4eb85`).
  - **combat**: `game.combat`'s `apply_damage` (`examples/gameplay/scripts/combat/combat.ts`) over 1,250 zones of 8 targets, 10,000 hits a step, with `chunk.get` returning a fresh record per call as the interpreted runtime does, the `hurt` `Map`, `slice`, `for … of`, `Math.fround`, a `HitEvent` record per hit pushed to an array, and the records written back to `Float32Array` columns; checksum `eaaa9d0a/10000`. T4 would type it.
  - **agents**: 10,000 instances of four classes (`Grunt`, `Archer`, `Medic`, `Scout`) extending one base class, a polymorphic `think(world, t)` with `super` calls, string states compared by `switch` and `===`, a `Map` memory with string keys, template-literal logs: code `luna-js2rs` leaves interpreted (classes and strings are later slices, design §2.1); checksum `a6ffd14a/47`.
- **Engines and tiers.** Official QuickJS through a small C harness (`JS_Eval` of the file, timing in JavaScript with a C clock); V8 with `--jitless`, Ignition alone (`--no-sparkplug --no-maglev --no-turbofan`), up to Sparkplug (`--no-maglev --no-turbofan`), up to Maglev (`--no-turbofan`) and all tiers; JavaScriptCore with `useJIT=0` (LLInt), `useDFGJIT=0` (up to Baseline), `useFTLJIT=0` (up to DFG) and all tiers; CPython with `PYTHON_JIT=0` and `1` on the same kernel and agents written in Python (`array('f')` columns, a `dict` memory).
- **Timing.** Each process pinned to one P-core thread (`taskset -c 4`), a 300 ms spin, 10 warm-up frames, then the median of 50 frames. A cell is the **minimum of seven process runs**: other agents' builds shared the machine, and a run whose core sibling was busy took up to twice as long; sharing only slows a run. Where the median of the seven differs by more than 10%, it is given after a slash.
- **Not used:** luna's crates. The harness lived outside the repository and was deleted after the runs.

### 3.2 Results

Milliseconds per frame (kernel: 100k rows; combat: 10,000 hits; agents: 10,000 agents):

| engine and tier | kernel | combat | agents |
|---|---:|---:|---:|
| **official QuickJS** (interpreter) | **8.04** | **9.82** | **3.32** |
| V8 `--jitless` | 8.07 | 5.02 | 2.80 |
| V8 Ignition (interpreter, JIT allowed) | 8.21 | 5.07 | 2.71 |
| V8 + Sparkplug (baseline) | 6.84 | 4.42 | 2.26 |
| V8 + Maglev | 0.308 | 1.56 / 2.51 | 0.404 |
| V8 + TurboFan (all tiers) | 0.218 / 0.258 | 1.07 / 1.64 | 0.302 / 0.363 |
| JavaScriptCore LLInt (interpreter) | 13.40 | 5.27 | 3.98 |
| JavaScriptCore + Baseline | 1.85 | 2.56 | 1.29 |
| JavaScriptCore + DFG | 0.309 | 0.678 / 1.75 | 0.356 |
| JavaScriptCore + FTL (all tiers) | 0.298 | 0.970 / 1.19 | 0.340 |
| CPython 3.14.4, interpreter | 14.89 | – | 5.58 |
| CPython 3.14.4, copy-and-patch JIT | 16.09 | – | 5.32 / 5.94 |
| *Cranelift from typed operations (backends §4.1)* | *0.257* | *not built* | *does not type* |
| *Rust emitted by the compiled form (backends §4.1)* | *0.209* | *not built (T4)* | *does not type* |

Ratios (derived):

| | kernel | combat | agents |
|---|---:|---:|---:|
| V8 Sparkplug over Ignition | 1.20× | 1.15× | 1.20× |
| CPython's JIT over its interpreter | 0.93× | – | 1.05× |
| JavaScriptCore's Baseline over its LLInt | 7.2× | 2.1× | 3.1× |
| JavaScriptCore's Baseline over official QuickJS | 4.3× | 3.8× | 2.6× |
| official QuickJS over V8's Ignition | 1.02× (faster) | 0.52× | 0.82× |
| the best optimizing tier over official QuickJS | 37× | 14× | 11× |
| Cranelift's typed code over official QuickJS | 31× | – | – |

### 3.3 What the numbers say (derived)

- **Official QuickJS is as fast as V8's interpreter on numeric code and slower on objects.** Its 2026 work ("micro optimizations (30% faster on bench-v8)", a small-block allocator, NaN-boxing on 64-bit targets since 2026-10-31 [Q1]) puts the kernel at 8.04 ms against Ignition's 8.21; on combat and agents, which read and write properties, it is 1.9× and 1.2× slower. Its interpreter has no inline caches: `OP_get_field` and `OP_put_field` call `find_own_property`, which hashes the atom into the object's shape on every access, a read walking the prototype chain on a miss (`quickjs.c:6258`, `:19722`, `:19792`) [Q1]. Ignition reads the same property through its feedback vector's cache.
- **A baseline JIT that calls the interpreter's handlers buys 15–20%.** Sparkplug gained 1.15–1.20× on all three shapes, in line with V8's own +5–15% on browsing [V1]. CPython's copy-and-patch JIT lost 7% on the kernel and gained 5% on agents (3.14); 3.15's 7–8% suite gain [P3] is of the same order. Neither kind of baseline JIT runs on iOS, and on the web only as generated wasm.
- **A baseline JIT with inline fast paths and caches buys 2–7×.** JavaScriptCore's Baseline JIT gained 7.2× on the kernel (typed-array loads and double arithmetic inlined behind profiled checks), 3.1× on agents and 2.1× on combat. In absolute terms it ran 2.6–4.3× faster than official QuickJS: an indication, not a bound, of what such a tier could give luna's engine, since JavaScriptCore's object model, collector and strings differ (unconfirmed for luna).
- **Only the speculative tiers reach 11–37× over the interpreter on untyped code**, and the typed tier reaches the same speed on typed code without speculating: Cranelift's 0.257 ms on the kernel is level with TurboFan (0.218–0.258) and FTL (0.298).
- **luna's real interpreted form is slower than these shapes show.** In luna, interpreted systems read columns through view accessors (`c.value(i)`), which put QuickJS-NG through luna's runtime at 116–508× Rust (AOT §4.1), against 94–224× for JavaScript that indexes typed arrays directly (`scripting.md` §10), as the shapes do. The typed tier's gain over the interpreter inside luna is therefore larger than 31× on column loops (derived, not measured with official QuickJS).
- **Optimizing tiers vary on allocation-heavy code.** On combat the two optimizing tiers of each engine gave 0.68–2.9 ms across processes (garbage collection and background compilation on the one pinned core), while the interpreters and baselines stayed within 7% of their minimum, apart from runs about twice as long on a shared core.

## 4. The candidate tiers

### 4.1 The typed tier: Cranelift from `luna-js2rs`'s typed IR

- **The input already exists.** `luna-js2rs`'s IR (`crates/luna-js2rs/src/ir.rs`) is per compiled function: typed locals and statements; every number refined (`Num`, `Int53` with a bound, `Index` for a chunk's rows, `I32`, `U32`, `F32`); records by shape (a layout's `repr(C)` bytes or a value record); column accesses by query term and field; host operations (`Get`, `Api`, `Spawn`, sends) and trampolines (`Script`) with their fault sites; typed calls between compiled functions; evaluation order explicit. That is what a code generator needs, with no type feedback.
- **The lowering** (derived): one Cranelift function per IR function through `cranelift-frontend` (variables become SSA values); `f64`, `f32`, `i32` and `i64` per refinement; host operations as calls to the same host-table functions a module library calls through ABI 2.6 (design §5.2); the runtime's helpers (`to_int32`, `js_round`, `min`/`max`, Number-to-string, `libm::sin` …) as calls to the same Rust functions the emitted Rust calls; a fault as a returned status and site, as the emitted Rust's `Result`. Complex constructs (T4's arena, `JsMap`, later strings) stay calls into `luna-js-rt`, so only arithmetic, comparisons, control flow and column addressing are generated per backend.
- **Measured** (backends §5.2, on this machine, Cranelift 0.137.1): the kernel compiles in 49.6 µs at `opt_level = none`, 69.6 µs at `speed`, 109 µs with the IR verifier; the first function in 140–280 µs; finalising 200 functions in 13–23 µs; 288 bytes of x86-64 that run at 1.23× the rustc-compiled loop; +4.92 MB for `cranelift-codegen`, `-frontend`, `-jit`, `-module` and `-native`. Cranelift has x86-64, aarch64, s390x and riscv64 backends, and its README calls its code "within range of competitiveness to browser JIT engines' optimizing tiers" [CL1].
- **Where it plugs in** (derived from design §4.1 and §5.4). luna.script already links a module library given as a file or as a `Library::Linked` set of entry points (the web path, which tests take natively): it reads the library's description (keys, fingerprints, signatures, captures, sites, layouts), links every function whose fingerprint matches, writes checked entries, and calls `luna_module_call`, `run_chunk` and `api_call`. The JIT produces the same thing in memory: a description and an entry table whose functions are JIT code. Checked entries, trampolines, capture records, module cells, fault sites, `script.describe`'s forms and the fingerprint link work unchanged, so the JIT does not wait for #459's engine and moves with the boundary when the engine changes.
- **No deoptimization, no on-stack replacement, no inline caches.** Types are proven before compiling; a checked entry tests the arguments before anything runs and runs the interpreted body on a mismatch (design §4.2); systems return every frame. An edited function is retyped and compiled again, and so are its callers (a fingerprint includes its callees' fingerprints, design §1).
- **When it compiles** (derived): every function a module's typing compiles, at load, on a background thread: a module of 40 functions is 2–4.4 ms of Cranelift at 50–110 µs each. Until a function's code lands it runs interpreted; the switch happens at a frame boundary, as reloads already do.
- **Code memory.** `cranelift-jit` writes into read-write pages and makes them read-execute when definitions are finalised (`region::protect`), and by default never frees them; its `JITMemoryProvider` trait lets luna supply the memory (`src/memory/mod.rs`) [CL2]. One `JITModule` per load of a script module, freed when the module unloads at a frame boundary, keeps reloads from leaking (derived). On macOS the provider must allocate one `MAP_JIT` region and write through Apple's callback (§5).
- **Typing at run time.** Today nothing of `luna-js2rs` ships except `front` (design §3.1). The typed tier needs its checker, typer and IR in the engine (`check.rs`, `decl.rs`, `ir.rs`: about 4,500 lines); oxc's parser and semantic analysis already ship in `luna-script`. Declarations come from the running App, which has the components, channels and API descriptions a build reads from contract files (design §7.3). AOT's translator typed and emitted its bench module in 0.23 ms (AOT §4.2).
- **Other code generators for this tier.** Copy-and-patch needs LLVM at build time (CPython: "between 3 and 60 seconds" more per build [P1]) and stencils per target, for code 14% faster than LLVM `-O0` (backends §5.3); a run-time assembler without register allocation (dynasm-rs, Wasmer's Singlepass) gave 3× Cranelift's time on RES's chunk pass (backends §5.3). Cranelift's compile time is already below a frame per module, and its code is within 1.23× of rustc's.

### 4.2 The same IR to WebAssembly on the web

luna's web build is one `wasm32-unknown-unknown` module, and its interpreter runs inside it (RES measured QuickJS-NG there at 9.0 ms on its kernel, `scripting.md` §3.2). Cranelift has no WebAssembly backend (backends §5.2), so the web's code generator is a second lowering of the same IR into WebAssembly bytes, compiled and instantiated by the browser.

Measured (the kernel as a code generator would emit it from typed operations: f64 arithmetic on f32 loads, 249 bytes; the module imports the memory that holds the columns; `wasmjit.js` of the harness; five runs each, ranges):

| | V8 13.6 (node) | JavaScriptCore (bun 1.4.2) |
|---|---:|---:|
| `new WebAssembly.Module` of the first module | 109–123 µs | 206–226 µs |
| `new WebAssembly.Instance` | 29–32 µs | 38–42 µs |
| each further module: compile, instantiate, one call | 28–29 µs (165–167 µs with TurboFan only, `--no-liftoff`) | 11–12 µs |
| the first frame (lazy compile, tier-up) | 0.72–0.91 ms | 2.1–3.5 ms |
| a frame, after 10 | **0.264–0.275 ms** | **0.330–0.339 ms** |
| a frame, JIT off (`--jitless`; `useJIT=0`) | no WebAssembly | 5.00 ms (the wasm interpreter) |
| checksum | `734657d6` | `734657d6` |

- **Speed.** Within 1.1–1.25× of the same loop written in Rust and compiled to wasm32 (0.222 and 0.302 ms, backends §4.1), and roughly 30× faster than an interpreter inside the engine's module (RES measured QuickJS-NG there at 9.0 ms on its own kernel, on the Ryzen); bit-identical to every interpreter.
- **How it links** (derived; the .NET jiterpreter does the same [N1]): a generated module imports the engine's memory and the host functions it calls (direct import calls), and exports its functions, which luna installs in the engine's function table (`table.grow`, `table.set`) or calls through a small JavaScript shim. The engine's build must export its memory and an indirect function table. A module per load of a script module (all its typed functions in one batch) keeps per-module costs to one per load.
- **Limits.** Chrome refused `new WebAssembly.Module` on the main thread above 4 KB until a 2023 change raised the limit to 8 MB, measured as an 8 MB compile in under 200 ms on a Pixel 1 [W1, W2]; `WebAssembly.compile` is asynchronous and avoids the limit and the frame stall. A page whose CSP lacks `'wasm-unsafe-eval'` blocks it (backends §7, [W2] there). Under Lockdown Mode JavaScriptCore runs wasm on its interpreter (backends §7, [W4] there): 5.0 ms here, still faster than its LLInt runs the kernel as JavaScript (13.4 ms). An instance belongs to one thread: if luna's web build ever runs scripts on workers (it does not: `platform.md` lists web workers and wasm threads as not done), each worker instantiates each module.
- **Size.** A WebAssembly encoder is small (not measured); the browser does the compiling.

### 4.3 A baseline JIT over the engine's bytecode (untyped code)

- **What it is.** Per-bytecode templates in the interpreter's frame layout: Sparkplug's calls into builtins, JavaScriptCore's and Hermes's inline fast paths behind inline caches, CPython's stencils copied and patched, Deegen's baseline JIT generated from the description its interpreter is generated from.
- **What it buys on luna's shapes** (§3.3): 1.15–1.20× if it calls the interpreter's handlers; 2–7× over a slow interpreter, and 2.6–4.3× over official QuickJS, if it inlines fast paths behind inline caches. It runs on neither iOS nor consoles, nor under Lockdown Mode; on the web it would emit wasm per function or trace, as the jiterpreter does for Mono's interpreter [N1].
- **What it needs** (derived): inline caches and shapes in the interpreter first (§2, point 1); code that cooperates with the engine's memory manager (official QuickJS counts references, so every value a template copies or drops is a `JS_DupValue` or `JS_FreeValue`; a tracing collector needs stack maps or conservative scanning of JIT frames); exceptions and generators through JIT frames; a code generator per architecture (x86-64 and aarch64), or Cranelift, whose 50–110 µs per function is slow for a tier that compiles thousands of cold functions (Sparkplug is "designed to compile fast. Very fast." [V1]).
- **What it costs.** Hermes's baseline JIT with inline caches is 33,274 lines (13,639 for arm64, 14,262 for x86-64, 5,373 shared) plus asmjit [H1]; CPython's copy-and-patch back end is 3,679 lines (`Python/jit.c` 746, `Tools/jit/` 2,933) but rests on a trace optimizer and an LLVM build dependency, and took three releases to reach 7–8% [P1–P3]. SpiderMonkey's lesson is to generate the inline-caching interpreter and the baseline JIT from one code generator [S1]; Deegen generates both from one semantic description [D1]. Both are designs for an engine written for them, not additions to an existing one.

### 4.4 A speculative optimizing tier (untyped code)

Maglev, DFG, FTL and Ion reach 11–37× over official QuickJS on the shapes, by speculating on profiled types and exiting to the baseline tier when a guess fails: feedback collection, OSR exit with frame reconstruction at any bytecode boundary, invalidation of code when a shape or a global changes, and a second compiler. In luna the hot numeric code is the code `luna-js2rs` types, where the typed tier reaches the same speed with proofs instead of guesses (derived). Not estimated; out of scope.

## 5. What each platform allows

Platform rules were researched for #399 on 2026-11-14 (backends §7, with the official text quoted there); what changes for a JIT inside luna's engine:

| platform | JIT | how code becomes executable | luna's tiers |
|---|---|---|---|
| **Linux** | yes | `mmap` read-write, `mprotect` read-execute (`cranelift-jit`'s default); a policy that denies `execmem` (SELinux's `deny_execmem`, hardened kernels) refuses it (derived) | interpreter, compiled form, typed tier |
| **Windows** | yes | `VirtualAlloc` and `VirtualProtect`; `ProhibitDynamicCode` (Arbitrary Code Guard) is set "to prevent the process from generating dynamic code or modifying existing executable code" [X1] (luna sets no such policy); a packaged app declares `codeGeneration` (backends [X2]) | as Linux |
| **macOS** | yes, with the Hardened Runtime notarization requires (backends [M4]) | the `com.apple.security.cs.allow-jit` entitlement lets the app call `mmap` with `MAP_JIT`, and then it "can only create one memory region with the MAP_JIT flag set"; Apple silicon makes a page either writable or executable per thread "for all apps"; writes go through `pthread_jit_write_with_callback_np()` with an allowlist (`com.apple.security.cs.jit-write-allowlist`) or, without it, `pthread_jit_write_protect_np()`; then `sys_icache_invalidate` [M1]. `cranelift-jit` 0.137.1 has no `MAP_JIT` path [CL2]: luna supplies a `JITMemoryProvider` over one reserved `MAP_JIT` region (derived) | as Linux |
| **Android** | yes | AOSP's app policy allows `execmem` (backends [D3]); Luau's native code runs on Android clients [U1]; Play forbids downloaded native code, not code generated on the device from downloaded interpreted code, the way a WebView runs JavaScript (backends [G1]; how Play treats a game's JIT is unconfirmed) | as Linux |
| **iOS, iPadOS** | **no** | `MAP_JIT` needs an entitlement ordinary apps lack; "The pthread_jit_write_protect_np() function isn't available on iOS" [M1]; JIT goes only to entitled browser engines in the EU and Japan (backends [J1–J4]); Hermes [H1] and LuaJIT (backends [C1]) disable their JITs there | interpreter and the compiled form linked into the app |
| **Web** | WebAssembly only | §4.2; CSP `'wasm-unsafe-eval'`; Lockdown Mode interprets wasm | interpreter in the engine's module, compiled form linked into it, typed tier emitting wasm |
| **Consoles** | **no** | Xbox: "XBOX consoles don't permit JIT compilation"; PlayStation and Switch by third-party evidence only (backends [C1–C5]) | interpreter and compiled form |

## 6. Correctness

### 6.1 Deoptimization

None in the typed tier: arguments are checked at the entry before any effect, and a mismatch runs the interpreted body, which gives the reference behaviour, coercion or throw, by construction (design §4.2, §16 correction 1). A baseline JIT needs none either: it speculates nothing [H1, J1]. Only a speculative tier needs OSR exit (§4.4).

### 6.2 Keeping JIT code equal to the interpreter

- **One IR, three forms.** The Rust emitter, the Cranelift lowering and the wasm lowering read the same typed IR, and the reference is the module interpreted (ADR 0042). Every module test runs interpreted and compiled with equal snapshot hashes, events and faults (design §11.1); the JIT adds a third run.
- **The tests T3 built take a third executor.** The differential fuzzer (`crates/luna-js2rs/src/fuzz.rs`, commit `064c2c48` on `t413`) generates modules inside the compiled subset (systems over generated layouts that read, compute, store, send, get, queue commands and throw; helpers; capabilities that return records; trampolines), gives every admitted operator every edge value, and compares rows, the snapshot with its events, results and faults bit for bit. The test262 subset (commit `43636f8a`) vendors test262 at `2e58f87d` (2026-11-11): 116 tests of `Math`, Number conversions, `Number.prototype.toString` and typed-array stores pass interpreted and compiled, 357 are listed as skipped with their reasons. Both gain a JIT run. wasmtime keeps Cranelift equal to its interpreters the same way (`cranelift-fuzzgen`, backends §3.4).
- **New risks.** luna's lowering and Cranelift itself (fuzzed upstream). Tests and debug builds keep Cranelift's verifier on (109 against 70 µs per function).
- **The reference moves to luna's engine** with #459: the fuzzer and test262 runs compare against it instead of QuickJS-NG, at a test262 commit filtered to ES2026's features.

### 6.3 Determinism with `luna.math`

- **Transcendentals.** Generated Rust calls the `libm` crate, and every interpreted run of a module that ships compiled uses `luna.math`, a line-by-line port of it (design §3.3). JIT code calls the same `libm` functions as the compiled form. Official QuickJS's `Math.sin` is the C library's `sin` (`JS_CFUNC_SPECIAL_DEF("sin", 1, f_f, sin)`, `quickjs.c:50221`) [Q1], whose bits differ per platform (backends §3.3): whichever engine #459 picks, its built-in `Math` should be that `libm`, which would make `luna.math` unnecessary (derived).
- **No fused operations.** Cranelift forms an `fma` only from an explicit `fma` instruction: neither its mid-end rules (`src/opts/*.isle`) nor its x64 and aarch64 lowering rules rewrite an `fadd` of an `fmul` in 0.137.1 [CL2]; backends §3.1 measured Cranelift's kernel bit-identical to the interpreters.
- **NaN and `f32`.** Stores canonicalise NaN in both forms today (T3, commit `766b0a45`); the lowerings emit the same canonicalisation, which also hides the different NaN payloads x86-64 and aarch64 produce (derived). `Math.fround` arithmetic is emitted as `f32` only where one rounding gives the same bits (design §3.6), in every lowering.
- **Tier-up changes timing, never results**, since every form gives the same bits. Fuel stays the sandbox's: sandboxed code runs interpreted only (§11, D6).

## 7. Cost

| | typed tier, native | typed tier, web | baseline JIT (untyped) | speculative tier |
|---|---|---|---|---|
| size | +4.92 MB (x86-64; aarch64 not measured), against 1.07 MB of machine code for official QuickJS (gcc `-O2`, x86-64, without Intl and Temporal) | an encoder (small, not measured) | Hermes: 33k lines of C++ plus asmjit [H1] | not estimated |
| compile latency | 50–110 µs a function; 2–4.4 ms for a 40-function module on a background thread | 109–226 µs for the first module, 11–29 µs per module after | "very fast" (Sparkplug); 4× less than DFG (JavaScriptCore) [V1, J1] | 4–24× the baseline's (JavaScriptCore), 10–100× (V8) [J1, V2] |
| memory | 288 bytes of code for the kernel; compiled code freed at unload (§4.1) | the browser's | CPython's JIT: 10–20% more [P1]; Hermes caps code at 32 MB | – |
| runs on | desktop, Android | browsers with JIT | desktop, Android | desktop, Android |
| maintenance | a Cranelift lowering of the IR, the size of today's Rust emitter (`emit.rs`: 1,354 lines for T2's subset) plus the code memory, link and reload glue: about 2,000–4,000 lines through T4 (derived, rough); every construct a slice admits is lowered three times and fuzzed in four forms | a wasm lowering of the same size | a second implementation of the bytecode's semantics per architecture, cooperating with the collector | a compiler team |

The recurring cost is the multiplication: each construct the subset gains (T4's records, arrays, `Map`, closures and `try`; later strings) is lowered in Rust, in Cranelift and in wasm, and fuzzed against the interpreter in all three. Lowering complex constructs to calls into `luna-js-rt` keeps the per-backend part to arithmetic and control flow (derived).

## 8. How the JIT fits each engine option of #459

The typed tier meets the engine only at the boundary (checked entries, trampolines, captures, cells: design §4), so it fits all three. What differs is the boundary's cost and whether a baseline JIT for untyped code can follow.

| | (a) a fork of official QuickJS in C | (b) a Rust reimplementation of QuickJS's design | (c) an existing Rust engine |
|---|---|---|---|
| what the JIT finds | 250 stack-machine opcodes (`quickjs-opcode.h`), one interpreter function of about 3,100 lines with computed-goto dispatch (`JS_CallInternal`, `quickjs.c:18239`), values NaN-boxed on x86-64, Apple aarch64 and riscv64 since 2026-10-31 and a 16-byte struct on other 64-bit targets such as Linux and Android aarch64 (`quickjs.h`, commit `e621135`), reference counting with cycle removal, no inline caches [Q1] | whatever luna designs: register bytecode with inline-cache slots and a frame layout a baseline JIT can share, one value layout on every target | Boa: a register VM, a 4-entry polymorphic inline cache, no JIT (prior art §2.6); Nova: Rust enums with 32-bit heap handles in per-type arenas, interpreter performance "not yet a high priority" [B1]; Kiesel is written in Zig, not Rust [B2] |
| typed tier | fits; checked entries read the fork's `JSValue` tags through C, two layouts by target | fits best: checked entries become inline tag tests in the JIT's own entry code; `luna-js2rs`'s oxc front end could serve the engine (#459's question) | fits through the engine's embedding API, at its call cost |
| baseline JIT | templates over stack bytecode, each emitting reference-count updates; the internal layouts it depends on are luna's own in a fork (quickjs-jit warns of exactly that coupling, prior art §2.4); a JIT in C needs a C or C++ code generator, or Cranelift in Rust calling C helpers | can be designed in from the start: SpiderMonkey's shared code generator or Deegen's one description [S1, D1] | a fork of the engine's VM |
| web | the C engine in the engine's wasm module; typed tier emits wasm | the same | the same |

## 9. Recommendation

1. **Build the typed tier first, natively: Cranelift from `luna-js2rs`'s typed IR**, producing an in-memory module library that luna.script links exactly as it links a compiled one. It is the only JIT that reaches compiled speed on the code that matters most in a game engine (systems over columns: 31× official QuickJS, level with V8 and JavaScriptCore at their top tiers), it needs no deoptimization, inline caches or collector cooperation, it reuses the subset, the boundary, the fuzzer and test262, and it does not wait for #459. It replaces the role T7's compile on save was dropped for: typed code at compiled speed while developing, without rustc.
2. **Then the web: the same IR lowered to WebAssembly**, compiled asynchronously per module load against the engine's memory and table (11–29 µs per module after the first, the kernel at 0.26–0.34 ms).
3. **No JIT on iOS and consoles**: the compiled form and the interpreter, as today's design has it.
4. **No baseline JIT for untyped code now.** Ask #459's engine for inline caches and shapes in its interpreter first: on these shapes official QuickJS loses 1.9× to an interpreter with them, and an interpreter runs on every platform, iOS and the web included. Reconsider a baseline JIT with inline fast paths (2.6–4.3× over official QuickJS on the shapes, about 14k lines per architecture in Hermes) when a game's untyped script time is measured binding frames on desktop or Android, and design the engine so that one could be generated from its interpreter (§8, option (b)).
5. **No speculative optimizing tier.** Typing is luna's optimizing tier.

## 10. Slices (rough)

| slice | contents | depends on |
|---|---|---|
| J1 | `luna-jit`: the Cranelift lowering of T2's IR; the in-memory library (description and entry table) linked by fingerprint; a code memory provider per load (read-write then read-execute; one `MAP_JIT` region on macOS); background compile at load, switch at a frame boundary, free at unload; `luna-js2rs`'s typer in the engine, typing from the running App's declarations; module tests, the fuzzer and test262 in three forms; gates: the kernel and `gate.rs`'s system within 1.5× the compiled form, a median compile under 150 µs a function, size recorded | T3 merged |
| J2 | the edit loop on the typed tier: on save, the changed functions and their callers retyped and compiled, linked at the next frame boundary; gate: edit to running within 50 ms for `game.combat` | J1 |
| J3 | T4's constructs (arena records, arrays, `Map`, closures and cells, `try`) in the Cranelift lowering, as T4 adds them to the IR | J1, T4 |
| J4 | the web: the wasm lowering, one module per load compiled with `WebAssembly.compile`, the engine's memory and table exported, host functions imported; the same tests in the browser; gates: the kernel in Chrome within 1.5× the compiled form linked into the module, compile per module recorded | J1 |
| J5 | not planned: a baseline JIT over the engine's bytecode, only if decision D7 says so | #459's engine with inline caches |

## 11. Decisions for the user

- **D1. Should luna's engine get a JIT now, and which first?**
  Options: (a) the typed tier first (Cranelift from the typed IR; untyped code interpreted); (b) a baseline JIT over the engine's bytecode first (all code, 1.15–4.3× on the shapes); (c) no JIT: interpreter plus the compiled form, with development either at interpreter speed or on rustc rebuilds (bring back T7). **Recommended: (a).** It is the only option that reaches compiled speed in development, and it does not wait for the engine.
- **D2. Native code generator for the typed tier.**
  Options: (a) Cranelift (+4.9 MB, 50–110 µs a function, 1.23× rustc, Rust, x86-64, aarch64, riscv64, s390x); (b) copy-and-patch stencils (smaller, LLVM at build time, slower code); (c) a hand-written template backend per architecture. **Recommended: (a).**
- **D3. Which builds carry the JIT.**
  Options: (a) development and editor builds only; (b) also shipping builds on desktop and Android, for mods and hot updates at compiled speed (+4.9 MB each); (c) everywhere it is allowed, always. **Recommended: (a) by default, with (b) as a project setting:** a shipped game's typed code is already the compiled form, faster and smaller.
- **D4. The web.**
  Options: (a) the typed tier emits WebAssembly at run time (J4); (b) on the web, typed code runs only through the compiled form linked into the engine's module, so typed code in development or in hot updates runs interpreted; (c) hand untyped and typed scripts to the browser's own JavaScript engine on the web (fast, but a second engine's semantics beside luna's). **Recommended: (a)**, after J1.
- **D5. Untyped code's speed comes from:**
  (a) inline caches and shapes in #459's interpreter (every platform); (b) a baseline JIT (desktop and Android); (c) both. **Recommended: (a) now; (b) only on D7's evidence**, and an engine designed so that (b) stays possible.
- **D6. Sandboxed code** (`script.eval`, modules without trust).
  Options: (a) interpreted only, as compiled code is excluded today; (b) the typed tier for sandboxed code too, with fuel counted in JIT code exactly as the interpreter counts it. **Recommended: (a)**: it keeps the sandbox's fuel and the JIT's attack surface out of agents' code.
- **D7. When to reconsider a baseline JIT.**
  Options: (a) when a real game's untyped script time passes a threshold on the test machine (for example 2 ms a frame after T4 types what it can); (b) on a fixed date in the engine's plan; (c) never. **Recommended: (a).**

## 12. Not measured, and unconfirmed

- The typed tier on combat (T4 is not built) and on aarch64; Cranelift's size on aarch64; a WebAssembly encoder's size; batching many functions into one wasm module; any of it in Chrome or Safari themselves (node and bun stood in for their engines).
- Official QuickJS through luna's runtime (view accessors), on aarch64, and inside the engine's wasm module.
- Whether JavaScriptCore's Baseline gains (§3.3) carry over to an engine of QuickJS's design; Hermes's JIT gain over its own interpreter (its document reports increments only [H1]).
- How Google Play treats a game that JIT-compiles downloaded script; whether `allow-jit` affects Mac App Store review (backends §11).
- Line counts of a luna lowering (§7) are estimates from the existing emitter.

## 13. Sources

- **[E1]** Ecma International, "Ecma International approves new standards", 2026-07-01: "The 131st General Assembly held in Geneva on 30 June 2026 approved" ECMA-262 17th edition, ECMAScript 2026, https://ecma-international.org/?p=19624; ECMA-262, "17th edition, June 2026", https://ecma-international.org/publications-and-standards/standards/ecma-262/.
- **[Q1]** Official QuickJS: https://bellard.org/quickjs/ (latest release 2026-06-04: "It supports the ES2025 specification"); https://github.com/bellard/quickjs at `e585640` (2026-11-10): `Changelog` (2026-06-04), `VERSION`, `quickjs.h` (NaN-boxing, lines 55–70; commit `e621135`, 2026-10-31, "enabled nan-boxing for JSValue on common 64 bit targets"), `quickjs-opcode.h`, `quickjs.c` (`find_own_property` :6258, `JS_CallInternal` :18239, `GET_FIELD_INLINE` :19722, `OP_put_field` :19792, `js_math_funcs` :50204).
- **[V1]** V8, "Sparkplug — a non-optimizing JavaScript compiler", 2021-05-27, https://v8.dev/blog/sparkplug. **[V2]** V8, "Maglev - V8's Fastest Optimizing JIT", 2023-12-05 (Chrome 117), https://v8.dev/blog/maglev. **[V3]** V8, "JIT-less V8", 2019-03-13, https://v8.dev/blog/jitless. V8, "Liftoff", 2018-08-20, https://v8.dev/blog/liftoff; "WebAssembly Dynamic Tiering", 2021-10-29, https://v8.dev/blog/wasm-dynamic-tiering.
- **[J1]** F. Pizlo, "Speculation in JavaScriptCore", WebKit blog, 2020-07-29, https://webkit.org/blog/10308/speculation-in-javascriptcore/.
- **[S1]** J. de Mooij, "The Baseline Interpreter: a faster JS interpreter in Firefox 70", 2019-08-30, https://hacks.mozilla.org/2019/08/the-baseline-interpreter-a-faster-js-interpreter-in-firefox-70/. **[S2]** J. de Mooij, "Warp: Improved JS performance in Firefox 83", 2020-11-13, https://hacks.mozilla.org/2020/11/warp-improved-js-performance-in-firefox-83/.
- **[H1]** facebook/hermes, branch `static_h` at `c319a1a0d` (2026-11-14): `doc/JIT.md`; `lib/VM/JIT/`, `lib/VM/JIT/arm64/`, `lib/VM/JIT/x86-64/`, `include/hermes/VM/JIT/` (lines counted).
- **[L1]** LuaJIT, https://luajit.org/luajit.html; install page as cited in backends §7 [C1].
- **[U1]** Roblox, "Native code generation", https://create.roblox.com/docs/luau/native-code-gen.
- **[P1]** PEP 744, "JIT Compilation" (created 2024-04-11, modified 2025-02-01), https://peps.python.org/pep-0744/. **[P2]** "What's New In Python 3.14" (3.14.0, 2025-10-07), https://docs.python.org/3.14/whatsnew/3.14.html. **[P3]** "What's New In Python 3.15" (3.15.0, 2026-10-09), "Upgraded experimental JIT compiler", https://docs.python.org/3.15/whatsnew/3.15.html. python/cpython branch `3.15` at `7c72765e4` (2026-11-14): `Python/jit.c`, `Tools/jit/` (lines counted).
- **[D1]** H. Xu, F. Kjolstad, "Deegen: A JIT-Capable VM Generator for Dynamic Languages", arXiv:2411.11469, 2024-11-18, https://arxiv.org/abs/2411.11469.
- **[CL1]** Cranelift README (wasmtime `main`), https://github.com/bytecodealliance/wasmtime/blob/main/cranelift/README.md. **[CL2]** `cranelift-jit` 0.137.1 (crates.io, 2026-11-05): `src/memory/mod.rs`, `system.rs`, `arena.rs`; `cranelift-codegen` 0.137.1: `src/opts/arithmetic.isle`, `src/opts/cprop.isle`, `src/isa/x64/lower.isle`, `src/isa/aarch64/lower.isle`.
- **[M1]** Apple, "Porting just-in-time compilers to Apple silicon", https://developer.apple.com/documentation/apple-silicon/porting-just-in-time-compilers-to-apple-silicon (read through its JSON at https://developer.apple.com/tutorials/data/documentation/apple-silicon/porting-just-in-time-compilers-to-apple-silicon.json; the page names Xcode 27). Entitlements, App Review and the DPLA as cited in backends §7 and §12.
- **[X1]** Microsoft, `PROCESS_MITIGATION_DYNAMIC_CODE_POLICY` (updated 2024-02-22), https://learn.microsoft.com/en-us/windows/win32/api/winnt/ns-winnt-process_mitigation_dynamic_code_policy.
- **[W1]** Chromium commit `d1a1a8fd`, "[v8][wasm] Increase the limit on sync compilation on the main thread", 2023-05-12, https://chromium.googlesource.com/chromium/src/+/d1a1a8fdd9b28feaf5d3accc0578092444a1083e. **[W2]** blink-dev, "Intent to Ship: Deprecate module size limit for WebAssembly.Module()", 2023-04-05, https://groups.google.com/a/chromium.org/g/blink-dev/c/nJw2zwaiJ2s. CSP, Lockdown Mode and v86 as cited in backends §7 [W1–W4].
- **[N1]** dotnet/runtime, `docs/design/mono/jiterpreter.md` (`main`), https://github.com/dotnet/runtime/blob/main/docs/design/mono/jiterpreter.md.
- **[B1]** trynova/nova README, https://github.com/trynova/nova. **[B2]** Kiesel README, https://codeberg.org/kiesel-js/kiesel ("A JavaScript engine written in Zig").
- **luna:** `docs/design/compiled-scripts.md`; ADRs 0042–0044; `docs/research/script-language-backends.md`, `scripting-aot.md`, `script-language-prior-art.md`, `scripting.md`; `crates/luna-js2rs/src/ir.rs`, `emit.rs`, `check.rs`; `crates/luna-script/Cargo.toml`; `examples/gameplay/scripts/combat/combat.ts`; branch `t413`: commits `064c2c48` (the differential fuzzer), `43636f8a` (test262 at `2e58f87d`), `766b0a45` (NaN stores); map #396's comments of 2026-11-14 (the user's direction).
- **Measurements:** the throwaway harness of §3.1 (official QuickJS `e585640` with gcc 15 `-O2`; node 24.20.0 with V8 13.6.233.17; bun 1.4.2 with WebKit `2e2aa22`; CPython 3.14.4), on the Intel Core i5-14490F, 2026-11-14.
