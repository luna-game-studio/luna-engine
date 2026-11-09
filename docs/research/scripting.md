# Scripting language and runtime for luna

Research for issue #167 (map #166). Serves R11.1a (modules are the extension unit), R7 (scripting over the C ABI), R1.2 (native and wasm32 in the browser), R6 and R12.4 (agents through `script.eval`), paradigm §14 and ADR 0022.

Question: which scripting language and runtime should luna embed, as a module, so that scripts run fast natively and in the browser, fit the paradigm, can author full modules, and give agents a sandboxed `script.eval`? Should luna's own hot wasm modules keep running on wasmi on every target?

Notes: researched 2026-11-09. Every number in §3 was measured with the harness in `research/scripting-bench/` (§2). Facts about toolchains that were not built come from primary sources, linked inline; "unconfirmed" marks a claim without one. "Derived" marks a conclusion drawn from cited facts or measurements rather than stated by a source.

---

## TL;DR

- **Two authoring paths, one module contract.**
  1. **Compiled modules**: Rust (and anything else that emits a plain wasm32 module: C, C++, Zig, AssemblyScript, TinyGo) as today's hot wasm modules. Only the *runtime* changes per target: the **browser's own WebAssembly engine** on the web, **wasmtime with Cranelift** natively, **wasmi** where no JIT is allowed and as the fallback.
  2. **Script modules in TypeScript** (run as JavaScript), on the **browser's JS engine** on the web, **V8** natively on desktop, and **QuickJS-NG** for everything that must be sandboxed (`script.eval`, untrusted modules; natively and compiled into the web build) and on targets without a JIT.
- **Why.** In Chrome 157, a script on the browser's own engines runs a 100k-row chunk pass in 0.13 ms (wasm) or 0.20 ms (JS, reading the engine's columns in place), close to Rust compiled into the engine (0.085 ms). Every interpreter compiled into the engine's wasm is 45–130× slower there: wasmi 16.1 ms (luna today), Luau 9.1 ms, QuickJS-NG 9.0 ms. Natively, V8 (0.17 ms) and wasmtime (0.15–0.53 ms) are in the same class as Luau's native code (0.32 ms); interpreters are 5–90× slower. On the two required targets (R1.2: native and browser), JavaScript is the only dynamic language that is fast on both, and TypeScript is what LLMs and editors know best.
- **wasmi should not stay luna's only wasm runtime.** It is the right portable interpreter (fastest no-JIT option measured: 6× faster than wasmtime's Pulley), but on the web it runs 129× slower than the browser running the same module, and natively 2.5–9× slower than wasmtime.
- **Runner-up: Luau**, one sandboxed VM everywhere (deterministic across targets, interrupts and memory caps everywhere, 4.9 ms interpreted natively, 0.32 ms with native code), at the price of 9 ms per 100k rows in the browser. It would win if iOS or consoles became targets or if bit-identical scripts across native and web were required.

- **At ECS scale (§10, luna-ecs, 10k–10M entities)**, TypeScript on V8 or the browser's JS engine stays at 1.5–2.5× of Rust on column work at every scale; QuickJS-NG is 95–225× on column passes, Luau 5× with native code and 70× interpreted. An 8-system frame stops fitting 16.6 ms on one thread between 100k and 1M entities even in Rust; with 12 threads Rust and V8 fit 1M. Systems over hundreds of thousands of rows per frame belong in Rust source modules; sandboxed scripts suit systems over at most ~10k rows.

Expected numbers for the recommendation are in §8.3.

---

## 1. What a luna script must be

From the issue and its two comments, paradigm §2.3, §9.4, §10, §13.3, §14, §15.1 and ADR 0022:

1. **A script is a module.** It has a manifest that the host reads before running any of its code; a data contract (components with POD layouts, channels, blobs, symbols, a singleton); systems registered with a `SystemDesc` (terms, `reads`/`writes`, `sends`/`reads_events`, `uses`, the `parallel` switch); API tables it provides and uses (versioned, with append-only descriptions); capabilities; grants and limits; faults; and hot reload with its state in the World. Rust, C, native and wasm modules must be able to depend on a script module's API and data contract.
2. **Per-frame work is chunk callbacks over declared queries**, not per-object calls. A callback reads and writes POD columns, reads declared extra data, reads and sends events, calls `chunk`-class API entries and defers structural writes to commands. With `parallel` on, chunks of one system run on worker threads; on wasm32 everything runs serially and nothing may need a second thread.
3. **The host speaks integers, byte ranges and JSON** (`crates/luna-abi/abi.json`, ABI 2.5): `luna_module_run_chunk(system, run, len, entities, columns, column_count)`, `luna_module_invoke`, `luna_module_api_call`, and host functions such as `read_component`, `read_events`, `api_call` and `mark_changed`.
4. **Determinism.** Module classes `none`, `threads` and `platform`; simulation in `Fixed`; no wall clock or unseeded hashing; state only in the World. VM globals are a cache; coroutines are allowed only when serialized into the World.
5. **Sandbox.** Grants for every module; for sandboxed builds a fuel budget per frame, a memory cap and a stack limit, where running out is `LIMIT` and faults the module. Today that is wasmi fuel and `StoreLimits` (`crates/luna-app/src/hot/wasm.rs`).
6. **Agents.** `script.eval` is a destructive capability, off by default, that runs at the invoke boundary in the sandbox and returns JSON; it replaces most per-feature MCP capabilities (R12.4). The language is judged also on how well LLMs write it.

## 2. Method

### 2.1 Harness

`research/scripting-bench/` is a standalone cargo workspace, not part of the engine workspace. `core` owns the data, the timing and the result checks; each runtime crate implements one trait (`Runtime`) by calling into its script or guest; `scripts/` holds the same suite in each language (`bench.lua`, `bench.luau`, `bench.js`, `bench.rhai`, `bench.rn`, `bench.koto`, and the Rust guest); `web/` is the browser side. `scripts/run_all.sh` builds everything and runs the native suite, the browser suite and the size measurements one after another; `scripts/report.py` turns the results into the tables below.

| Benchmark | One sample | Shape in luna |
|---|---|---|
| `integrate` | one frame over 100,000 rows of `Position` and `Velocity` (3 × `f32` each), in chunks of 4,096 rows, one call into the runtime per chunk; `pos += vel * dt` | a system's chunk callbacks over two POD columns. A runtime that cannot see host memory gets the chunk copied into its own memory and the positions copied back, as luna's wasm host does today |
| `integrate_nocopy` | the same calls without copying the columns in or out (the script works on its stale staging copy) | call and script cost alone; the difference to `integrate` is the copy |
| `mandel` | Mandelbrot iteration counts over 128 × 128 points, at most 100 iterations, all in the script, in f64 | math-heavy script code without host calls |
| `host_call` | the script calls the host's `host_add(a, b)` 1,000,000 times; reported per call | a script calling a host or API function |
| `callback` | the host calls the script's `cb(x)` 100,000 times; reported per call | the host entering a script (per chunk, per invoke, per API entry) |
| `gc` | each frame the script allocates 20,000 three-field records into a ring of 50,000 live slots; 30 warm-up frames, then 300 timed frames, reported as p50, p99 and max | allocation churn and collector pauses |
| `startup` | create the VM or instance and load the bench code | hot reload, `script.eval` latency |

Every result is checked against a Rust reference (positions within 1e-4 relative error, exact iteration counts, sums and checksums). All runs in the tables passed.

- **Natively**, each runtime is its own binary, built in release with `codegen-units = 1` and fat LTO (wasmi's README asks for both; one wasmi build uses cargo's default release profile, which the engine uses). Every configuration ran 3 times as separate processes pinned with `taskset -c 0-11`. A cell is the median of the three per-run medians, with the range of the three in parentheses. Machine: AMD Ryzen 9 9950X (16 cores, 5.76 GHz max), Linux, rustc 1.99.1.
- **In the browser**, `web/` is an engine-side wasm32 module built with wasm-bindgen 0.2.130, as luna's web build is. It owns the columns and runs the same suite against each path, one page load per path and repetition, three repetitions, in headed **Chromium 157.0.8103.38** on the same machine, driven by `agent-browser` 0.41.2 as the engine's browser smoke test drives it. The page is served cross-origin isolated (COOP/COEP), so `performance.now()` has 5 µs resolution.
- **The wasm guest** (`guest/`, 24 KB) is the suite written in Rust and compiled to `wasm32-unknown-unknown` with luna's hot-module shape: the host asks it for a scratch buffer, copies columns in, calls it and copies written columns back. **It stands in for every language that compiles to plain wasm modules** (Rust, C, C++, Zig, AssemblyScript, TinyGo); it says nothing about those languages' own code quality.

### 2.2 How each runtime was bound

| Runtime | Version | How the chunk reaches the script |
|---|---|---|
| native Rust | rustc 1.99.1 | in place; host calls through function pointers |
| wasmtime | 50.0.1: Cranelift, Winch, Pulley | copied into guest memory and back; `fuel`, `epoch` or no interruption |
| Wasmer | 7.5.0: Cranelift, Singlepass | copied; no metering |
| wasmi | 2.0.0 with luna-app's features (`std, validate, stable, auto-dispatch`) | copied; with and without fuel |
| PUC Lua 5.4, 5.5, LuaJIT | mlua 0.12.2, vendored | copied into two Lua tables (one `raw_seti` per float) and back: PUC Lua has no typed view of host bytes |
| LuaJIT FFI | mlua 0.12.2 | in place through `ffi.cast("float*", p)` (no copy, no memory safety) |
| Luau | mlua 0.12.2 (Luau 0.740), sandbox mode, `-O2`; interpreter and native code generation | copied into two `buffer`s and back; `buffer.readf32` / `writef32` |
| QuickJS-NG | rquickjs 0.14.0 with `disable-assertions` | copied into two ArrayBuffers viewed as `Float32Array`, and back |
| Boa | 0.22.0 | as QuickJS-NG |
| V8 | `v8` crate 152.2.0 (V8 15.2), JIT and `--jitless` | as QuickJS-NG |
| Rhai | 1.27.0, AST interpreter and the Grain bytecode VM | arrays of floats (positions bound as `this`) |
| Rune | 0.14.2 | Rune vectors of floats |
| Koto | 0.16.1 | Koto lists of numbers |
| web: engine Rust | Rust compiled into the engine module | in place (the floor) |
| web: JS | Chrome's JS engine | **in place**: `Float32Array` views on the engine module's memory |
| web: wasm guest | Chrome's WebAssembly engine, the guest as its own instance | copied by JS glue between the two memories; the guest imports the engine's `host_add` export directly |
| web: wasmi | wasmi compiled into the engine module (luna today) | copied, as natively |
| web: Luau | the official `Luau.Web.js` 0.746 (Luau compiled to wasm by Emscripten) | columns resident in buffers; the build has no host bindings, so only `integrate_nocopy` and `mandel` were measurable, and its fixed heap could not hold the `gc` live set |
| web: QuickJS-NG, Rhai, Boa | compiled into the engine module | as natively |

Two binding details were found while measuring and matter for any embedding:

- **Luau needs sandbox mode for speed.** Without `Lua::sandbox(true)` (read-only globals, Luau's "safe environment"), library calls such as `buffer.readf32` are not compiled to fast calls: `integrate` took 23.7 ms interpreted and 25.4 ms with native code, against 4.9 ms and 0.32 ms with the sandbox on.
- **Rhai's Grain VM is opt-in per call.** The `grain` feature alone changes nothing; the host must lower the AST with `grain::Compiler` and call through `grain::Vm` (done here; the whole script lowered with no AST fragments left).

## 3. Results

### 3.1 Native (Ryzen 9 9950X)

Per 100k-row frame for `integrate`, per run for `mandel`, per call for `host_call` and `callback`. Median of three process runs (range across runs).

| Runtime | startup ms | integrate ms | integrate, no copy | mandel ms | host call ns | callback ns |
|---|---|---|---|---|---|---|
| native Rust (floor) | 0.002 | 0.019 (0.018–0.019) | – | 0.460 (0.459–0.462) | 1.09 | 1.09 |
| **wasm: wasmtime Cranelift, no interruption** | 4.04 (3.73–4.31) | 0.148 (0.145–0.153) | 0.111 | 0.477 (0.476–0.478) | 1.68 | 6.85 |
| wasm: wasmtime Cranelift, fuel | 5.66 (5.16–6.33) | 0.531 (0.530–0.532) | 0.492 | 0.980 (0.978–0.981) | 1.86 | 7.13 |
| wasm: wasmtime Cranelift, epoch | 4.44 (4.36–6.65) | 0.532 (0.530–0.534) | 0.493 | 0.961 (0.955–0.962) | 1.70 | 7.09 |
| wasm: wasmtime Winch, fuel | 1.70 (1.64–1.85) | 0.427 (0.424–0.427) | 0.391 | 1.47 (1.41–1.50) | 2.37 | 7.73 |
| wasm: wasmtime Pulley (interpreter), fuel | 5.54 (5.26–5.63) | 7.77 (7.76–7.78) | 7.73 | 15.0 (14.8–15.2) | 30.2 | 61.7 |
| wasm: Wasmer Cranelift | 10.2 (10.1–10.3) | 0.222 (0.222–0.223) | 0.111 | 0.474 (0.473–0.476) | 5.81 | 22.2 |
| wasm: Wasmer Singlepass | 1.37 (1.12–1.41) | 0.445 (0.444–0.445) | 0.331 | 3.34 | 6.05 | 22.2 |
| **wasm: wasmi, fuel (luna today)** | 0.294 (0.254–0.357) | 1.33 (1.32–1.33) | 1.29 | 2.08 (2.08–2.16) | 16.1 (16.1–19.6) | 46.0 (45.6–46.0) |
| wasm: wasmi, no fuel | 0.294 (0.289–0.353) | 1.22 (1.22–1.22) | 1.18 | 1.97 (1.74–2.14) | 15.7 (15.0–19.4) | 44.1 (43.7–50.1) |
| wasm: wasmi, fuel, engine's release profile | 0.328 (0.305–0.401) | 1.32 (1.32–1.38) | 1.27 | 2.00 (1.93–2.07) | 20.8 | 50.5 |
| **V8 (JIT)** | 1.67 (1.57–1.75) | 0.173 (0.170–0.181) | 0.131 | 0.471 (0.470–0.493) | 11.3 | 29.3 |
| V8 `--jitless` | 1.52 (1.51–1.76) | 5.95 (5.90–6.18) | 5.90 | 8.82 (8.79–8.87) | 20.1 | 32.2 |
| **QuickJS-NG** | 0.720 (0.700–0.740) | 15.8 (15.8–15.9) | 15.8 | 19.1 (19.1–19.2) | 57.6 (57.1–58.3) | 33.8 (33.6–33.9) |
| Boa | 6.35 (6.33–6.38) | 42.6 (42.4–42.6) | 42.5 | 19.3 | 49.3 | 54.7 |
| **Luau, native code** | 1.03 (1.02–1.05) | 0.319 (0.318–0.322) | 0.283 | 1.11 (1.11–1.12) | 20.5 | 30.1 |
| **Luau, interpreter** | 0.718 (0.706–0.848) | 4.89 (4.82–4.90) | 4.75 | 7.51 | 23.6 | 29.8 (29.4–31.3) |
| PUC Lua 5.4 | 0.185 (0.185–0.229) | 13.4 | 3.11 | 5.20 (5.16–5.22) | 18.5 (18.4–19.3) | 25.1 (24.9–26.6) |
| PUC Lua 5.5 | 0.140 (0.139–0.176) | 13.4 | 3.15 | 4.41 (4.41–4.45) | 18.8 | 24.9 |
| LuaJIT, tables | 0.138 (0.137–0.147) | 11.7 (11.6–11.7) | 0.161 | 0.501 | 18.2 | 23.3 |
| LuaJIT, FFI in place | 0.204 (0.164–0.212) | 0.117 (0.116–0.117) | – | 0.500 | 18.3 | 23.1 |
| Rhai (AST) | 0.559 (0.554–0.621) | 59.9 (59.6–60.4) | – | 172 (171–173) | 119 | 125 |
| Rhai Grain | 0.646 (0.643–0.736) | 51.9 (51.8–52.0) | – | 96.4 (95.4–99.5) | 122 | 102 |
| Rune | 6.92 (6.91–6.94) | 31.5 (31.1–31.7) | – | 28.2 (28.1–28.3) | 44.6 | 65.1 |
| Koto | 9.00 (8.98–9.18) | 35.5 (35.4–35.6) | – | 49.2 (49.1–49.4) | 95.2 | 85.3 |

Allocation churn (20k records per frame, 50k live), ms per frame over 300 frames:

| Runtime | p50 | p99 | max |
|---|---|---|---|
| native Rust (`Box` per record) | 0.076 | 0.080 (0.079–0.097) | 0.105 (0.080–0.128) |
| wasm: wasmtime Cranelift, fuel | 0.252 | 0.265 (0.264–0.286) | 0.333 (0.269–0.357) |
| wasm: wasmtime Cranelift, none | 0.185 | 0.316 (0.248–0.337) | 0.462 (0.283–1.05) |
| wasm: Wasmer Cranelift | 0.156 | 0.208 | 0.245 |
| wasm: wasmi, fuel | 1.66 | 1.67 | 1.68 |
| wasm: Pulley, fuel | 6.81 | 7.03 | 7.36 |
| V8 | 0.079 | 1.16 (1.02–1.21) | 1.32 (1.18–1.41) |
| V8 `--jitless` | 0.560 | 1.78 (1.53–2.46) | 2.33 (1.67–2.64) |
| QuickJS-NG | 2.36 | 2.72 (2.55–2.74) | 3.75 (3.43–3.80) |
| Boa | 6.74 | 7.70 (6.98–8.94) | 8.78 (7.37–9.73) |
| Luau, native code | 0.653 | 2.28 (2.27–2.36) | 2.48 (2.33–2.57) |
| Luau, interpreter | 1.07 | 2.89 (2.77–2.93) | 3.12 (3.01–3.14) |
| PUC Lua 5.4 | 0.952 | 2.47 | 2.69 |
| PUC Lua 5.5 | 0.818 | 3.08 (3.04–3.14) | 3.14 |
| LuaJIT | 0.407 | 2.61 (2.54–2.66) | 2.71 (2.70–3.02) |
| Rhai / Rhai Grain | 10.9 / 13.0 | 11.6 / 13.8 | 12.2 / 14.4 |
| Rune | 3.72 | 4.13 | 4.36 |
| Koto | 4.69 | 5.12 | 5.40 |

Observations (derived):

- **The JIT class.** wasmtime/Cranelift, Wasmer/Cranelift, V8, LuaJIT and Luau's native code all land within 0.12–0.53 ms per 100k rows and 0.47–1.1 ms on `mandel`, 6–28× off compiled Rust on the chunk pass (dominated by per-chunk overhead and copies) and on par with it on `mandel`.
- **The interpreter class.** wasmi (1.33 ms) is the fastest interpreter on the chunk pass by 3.7×, then Luau (4.9), V8 jitless (6.0), Pulley (7.8), PUC Lua's script loop (3.1 without the table marshalling, 13.4 with it), QuickJS-NG (15.8), and the Rust-embedded languages (31–60 ms).
- **Copies are cheap; marshalling is not.** Copying two columns in and one out costs 0.04 ms per 100k rows in V8 and Luau and 0.04–0.11 ms in the wasm runtimes. Turning floats into table entries one by one (PUC Lua, LuaJIT without FFI) costs 10–11.5 ms.
- **Interruption is not free in tight loops.** wasmtime's fuel and epoch checks each cost 3.6× on the chunk loop and 2× on `mandel`, far above the "around a 10% slowdown" wasmtime documents for epochs ([examples-interrupting-wasm.md](https://github.com/bytecodealliance/wasmtime/blob/v50.0.1/docs/examples-interrupting-wasm.md)); host calls and allocation barely change. wasmi's fuel costs 4–9%.
- **The release profile does not matter for wasmi.** Cargo's default profile (the engine's) gives the same speed as fat LTO with one codegen unit.
- **Collectors.** Pauses stay under 3.8 ms at p99 for every collected language except Boa, Rhai and Koto; V8's generational collector is best (p50 0.08 ms), QuickJS-NG's reference counting is steady but slow per allocation (2.4 ms p50), and Lua/Luau's incremental collectors show a 2–3 ms p99.

### 3.2 Browser (Chromium 157.0.8103.38, same machine)

| Path | startup ms | integrate ms | integrate, no copy | mandel ms | host call ns | callback ns |
|---|---|---|---|---|---|---|
| Rust in the engine module (floor) | – | 0.085 (0.085–0.090) | – | 0.475 (0.475–0.480) | (inlined) | (inlined) |
| **wasm guest on the browser's WebAssembly engine** | 0.220 (0.195–0.270) | **0.125** (0.120–0.130) | – | **0.480** | 3.95 (3.94–3.98) | 5.90 through a numeric import; 55.5 through `js_sys::Function` |
| **JS on the browser's JS engine, columns in place** | – | **0.195** (0.195–0.200) | – | **0.470** (0.465–0.470) | 3.42 (3.21–3.46) | 5.95 through a numeric import; 56.6 through `js_sys::Function` |
| wasmi in the engine module, fuel (luna today) | 0.595 (0.520–5.49) | 16.1 (16.1–16.2) | 16.0 | 25.7 (25.5–25.9) | 50.4 | 51.1 |
| wasmi in the engine module, no fuel | 0.295 | 14.7 (14.6–14.8) | 14.6 | 23.9 | 45.5 | 44.7 |
| wasmi built with wasm tail calls (`+tail-call`) | – | fails: `RangeError: Maximum call stack size exceeded` in its dispatch handlers | | | | |
| Luau, official web build (Emscripten) | 25.3 (23.6–34.3), 4.3 MB script | – | 9.12 (8.84–9.15) | 11.0 (11.0–11.1) | not exposed | not exposed |
| QuickJS-NG in the engine module | 0.795 (0.785–7.16) | 9.04 (9.02–9.04) | 8.99 | 14.7 | 49.3 | 30.2 |
| Rhai in the engine module | 1.04 (0.98–8.71) | 76.8 (76.5–76.9) | – | 224 (223–227) | 162 | 148 |
| Boa in the engine module | 12.0 (9.69–25.5) | 79.2 (79.2–79.8) | 79.0 | 73.0 | 146 | 131 |

Allocation churn in the browser, ms per frame:

| Path | p50 | p99 | max |
|---|---|---|---|
| Rust in the engine module | 0.115 | 0.160 (0.125–0.222) | 0.215 (0.130–1.16) |
| wasm guest on the browser's engine | 0.125 | 0.155 (0.150–0.160) | 0.175 (0.165–0.195) |
| JS on the browser's engine | 0.095 | 0.865 (0.835–1.22) | 0.950 (0.910–1.47) |
| wasmi in the engine module, fuel | 19.3 | 20.4 (19.6–20.6) | 20.8 (19.8–22.5) |
| QuickJS-NG in the engine module | 2.67 | 2.98 (2.95–3.01) | 3.35 (3.19–3.38) |
| Rhai in the engine module | 17.0 | 17.8 | 19.0 |
| Boa in the engine module | 11.2 | 11.8 | 12.6 |

Observations (derived):

- **The browser's own engines are 45–150× faster than any interpreter compiled into the engine module**: the guest module runs the chunk pass in 0.125 ms against wasmi's 16.1 ms (129×), `mandel` in 0.48 ms against 25.7 (54×), allocation at 0.125 ms against 19.3 (150×). JS on the browser's engine is within 1.6× of the wasm guest and needs no copies, because it can view the engine's memory directly.
- **Interpreters lose more in the browser than natively.** wasmi is 12× slower in the browser than natively (it falls back to loop dispatch; its tail-call dispatch overflows Chrome's stack, above), Luau 1.9× (9.1 against 4.75 ms), Boa 1.9×, Rhai 1.3×. QuickJS-NG ran faster in the browser than natively (9.0 against 15.8 ms) on every benchmark; built with and without its C assertions the native numbers did not move (15.8–16.0 ms), and the cause (the wasm build's Emscripten-flavoured configuration, or gcc against clang code generation) was not investigated.
- **Calls into the engine module and out of it are cheap only through plain imports.** A wasm guest or a JS function calling an engine export costs 3.4–4.0 ns; the engine calling a JS or guest function costs 5.9 ns through a numeric `#[wasm_bindgen]` import, but 55–57 ns through `js_sys::Function::call1` (boxed `JsValue` arguments). Per-chunk calls are cheap either way; per-entity callbacks are not.

### 3.3 Size

Stripped native binaries (the bench harness alone is 346 KB), and the engine-side web module after wasm-bindgen, no wasm-opt (the module with no runtime is 100 KB, 32 KB gzipped):

| Runtime | native, added | web module, added (gzipped) |
|---|---|---|
| wasmi 2.0 | +1.29 MB | +1.65 MB (+331 KB) |
| wasmtime 50 (default features + Winch + Pulley) | +14.8 MB | cannot run wasm when compiled to wasm32 ([tiers footnote](https://github.com/bytecodealliance/wasmtime/blob/v50.0.1/docs/stability-tiers.md)) |
| Wasmer 7.5 | +17.9 MB | – |
| V8 15.2 | +47.7 MB | – (the browser's engine) |
| QuickJS-NG | +1.30 MB | +1.14 MB (+423 KB) |
| Boa | +7.96 MB | +6.46 MB (+1.66 MB) |
| Luau (VM, compiler, native code generator) | +2.57 MB | official web build: 4.3 MB of JS with the wasm inlined (not split up) |
| PUC Lua 5.4 / 5.5 | +447 / +454 KB | needs wasi-libc and wasm exception handling ([mlua docs/wasm32.md](https://github.com/mlua-rs/mlua/blob/main/docs/wasm32.md)) |
| LuaJIT | +715 KB | no wasm target |
| Rhai / Rhai Grain | +2.59 / +3.02 MB | +2.73 MB (+559 KB) |
| Rune | +5.30 MB | – |
| Koto | +1.65 MB | – |
| the Rust wasm guest | – | 24 KB (9.5 KB gzipped) |

wasmtime's minimal-build guide gets the runtime without a compiler to 2.1 MB ([examples-minimal.md](https://github.com/bytecodealliance/wasmtime/blob/v50.0.1/docs/examples-minimal.md)); the +14.8 MB above includes Cranelift, Winch, Pulley, GC, the component model and the default extras, so a trimmed build is smaller.

## 4. wasmi as luna's wasm module runtime, re-evaluated

Today `luna-app` runs every `.wasm` hot module in wasmi, natively and in the browser (`docs/design/modules.md`, `crates/luna-app/src/hot/wasm.rs`).

**What wasmi does well.** It is pure Rust, `no_std`, builds for wasm32, and gives luna exactly the sandbox §10.4 asks for: deterministic fuel tied to the input bytecode, `ResourceLimiter` memory caps, stack limits, and resumable calls on `OutOfFuel` ([wasmi 2.0.0 CHANGELOG](https://github.com/wasmi-labs/wasmi/blob/v2.0.0/CHANGELOG.md), [README](https://github.com/wasmi-labs/wasmi/blob/v2.0.0/README.md)). Version 2.0 (2026-09-01) is about 2.2× faster than 1.0 by its own geomean. Measured: it is the fastest interpreter here (1.33 ms per 100k rows; Pulley 7.77, V8 jitless 5.95, Luau 4.89), its fuel costs only 4–9%, it instantiates in 0.29 ms against wasmtime's 4–6 ms (Cranelift compiles eagerly), and it adds 1.3 MB natively.

**What it costs.**

| Target | wasmi | Best alternative | Factor |
|---|---|---|---|
| Native, chunk pass | 1.33 ms | wasmtime Cranelift 0.53 ms with fuel, 0.15 ms without | 2.5–9× |
| Native, `mandel` | 2.08 ms | wasmtime 0.98 ms with fuel, 0.48 without | 2.1–4.4× |
| Native, host call / callback | 16 / 46 ns | wasmtime 1.9 / 7.1 ns | 8.5× / 6.5× |
| Browser, chunk pass | 16.1 ms | the browser's WebAssembly engine 0.125 ms | 129× |
| Browser, `mandel` | 25.7 ms | 0.48 ms | 54× |
| Browser, allocation p50 | 19.3 ms | 0.125 ms | 150× |

In the browser wasmi is an interpreter running inside another wasm module; it cannot use its tail-call dispatch there (the build with wasm tail calls overflows the stack), and every guest instruction pays for that. A 100k-row system that costs 0.13 ms on the browser's engine costs 16 ms in wasmi, a full frame at 60 Hz.

**Decision (derived).** Keep the module format, the ABI and the host-side checks; make the executor a per-target choice behind one internal trait in `luna-app`'s hot host:

| Target | Executor | Limits |
|---|---|---|
| browser | the browser's WebAssembly engine: the module is instantiated by JS next to the engine module, imports the engine's host exports directly, and the host copies chunk columns between the two memories | memory cap from the module's declared maximum; fuel by instrumenting the module at load (a counter decremented at loop headers and calls, as wasmtime does natively; not measured here, wasmtime's own instrumented cost is the 2–3.6× above) |
| native desktop and Android | wasmtime with Cranelift | fuel (deterministic) or epochs; `ResourceLimiter` |
| no JIT allowed (iOS, consoles; not luna targets today) and as a fallback | wasmi | as today |

wasmi stays the reference implementation of the sandbox and the portable executor. Wasmer is out: 7.3.0 removed Windows support from its native compiler backends and 7.2 dropped its interpreter backends ([CHANGELOG](https://github.com/wasmerio/wasmer/blob/v7.5.0/CHANGELOG.md)). Pulley, wasmtime's portable interpreter, is 6× slower than wasmi here.

## 5. Fit with the paradigm

| Requirement | wasm modules (Rust and friends) | TypeScript / JavaScript | Luau | PUC Lua 5.5 / LuaJIT | Rhai, Rune, Koto |
|---|---|---|---|---|---|
| POD components without copies | copy per chunk into guest memory (0.04–0.11 ms per 100k rows); a guest reads raw pointers | **web: in place** (`Float32Array`/`DataView` on engine memory). V8: external backing store over the chunk, detached after the call. QuickJS: `JS_NewArrayBuffer` with no free function, then `JS_DetachArrayBuffer` ([quickjs.h](https://github.com/quickjs-ng/quickjs/blob/master/quickjs.h)) | copy into `buffer` (no external buffers); 0.04 ms per 100k rows | PUC: no typed view, per-value marshalling (10 ms per 100k rows). LuaJIT FFI: in place, unsafe, FFI off on consoles ([install](https://luajit.org/install.html)) | values boxed in `Dynamic`/`Value`; per-value marshalling |
| POD layouts in the language | `#[repr(C)]` structs | typed views generated from descriptors (`.d.ts` + accessor classes) | generated `buffer` offset accessors and type definitions | generated accessors | none natural |
| Chunk callbacks, `parallel` switch | one instance per worker thread; serial on wasm32 | natively one V8 isolate / QuickJS runtime per worker, the module loaded in each (globals are a cache); serial on the web | one VM per worker | one state per worker | Rhai `sync` feature; others single-threaded |
| Declared access, channels, blobs, API tables | through the existing host ABI | the same ABI wrapped by generated bindings | same | same | same |
| C ABI and `abi.json` | native | bindings generated from `abi.json` and API descriptions | generated | generated | generated |
| Determinism | wasm scalar floats are deterministic except NaN bits ([wasmtime determinism](https://github.com/bytecodealliance/wasmtime/blob/v50.0.1/docs/examples-deterministic-wasm-execution.md)); same binary on every target, so `platform` is reachable | arithmetic is IEEE double everywhere; `Math.sin` & co. are "implementation-approximated" and `Math.random` unseedable ([ECMA-262 §21.3.2](https://tc39.es/ecma262/multipage/numbers-and-dates.html#sec-math.sin)); `WeakRef`/`FinalizationRegistry` expose GC. `threads` by default; `platform` only with luna's math API and those globals removed | one VM everywhere; unseeded string hash, own number printer ([lstring.cpp](https://github.com/luau-lang/luau/blob/12a6ba75883272c79b66b59815efef4c574196f6/VM/src/lstring.cpp)); `platform` reachable if libm calls go through luna | PUC seeds string hashes from time and addresses ([lstate.c](https://github.com/lua/lua/blob/312b9efaa1061c2c4cad08554dbc1351c3270eef/lstate.c#L58-L80)), fixable at compile time | Rhai maps sorted, Koto insertion-ordered |
| Hot reload, state in the World | yes (today) | yes: re-evaluate the module source in fresh contexts | yes | yes | yes |
| Grants | checked at the host boundary | same | same | same | same |
| Fuel | wasmi / wasmtime fuel; instrumentation on the web | QuickJS: interrupt handler every 10,000 checkpoints (loop back-edges, calls), counter-based and deterministic ([quickjs.c `js_poll_interrupts`](https://github.com/quickjs-ng/quickjs/blob/master/quickjs.c)); V8: `terminate_execution` from a watchdog, time-based; **the browser's JS engine: none** | interrupt at safepoints ([lua.h](https://github.com/luau-lang/luau/blob/12a6ba75883272c79b66b59815efef4c574196f6/VM/include/lua.h)) | count hook (interpreter only on LuaJIT) | operation counters |
| Memory cap | `ResourceLimiter`, module maximum | QuickJS `JS_SetMemoryLimit`; V8 heap limits; **browser JS: none** | allocator cap / memory cage | allocator cap | Rhai sizes only |
| wasm32 without threads | yes | yes | yes | PUC yes (wasi-libc); LuaJIT no | yes |
| Isolation from engine memory | yes (separate linear memory) | QuickJS, V8: yes. **Browser JS: no**: a script that can view engine memory can write all of it | yes | PUC yes; LuaJIT FFI no | yes |
| MCP and agents | cannot be `script.eval` (no compiler in the engine) | eval-able; TypeScript is #1 on GitHub ([Octoverse 2025](https://github.blog/news-insights/octoverse/octoverse-a-new-developer-joins-github-every-second-as-ai-leads-typescript-to-1/)); LLMs make mostly type errors in TS, which a checker catches ([arXiv 2504.09246](https://arxiv.org/abs/2504.09246)) | eval-able; Lua ≈ JS on McEval at frontier scale (GPT-4o: Lua 60, JS 62, TS 56; [arXiv 2406.07436](https://arxiv.org/html/2406.07436v1), as extracted, to be checked), Luau corpus published by Roblox | eval-able | no published LLM evaluation; low-resource |

Derived conclusions:

- **Only a sandboxed engine may run untrusted code or `script.eval`**: wasm on any executor, QuickJS, V8 isolates, Luau. A script on the browser's own JS engine is trusted code in the paradigm's sense (like a native module, §10.4): no fuel, no memory cap, full access to engine memory.
- **Every candidate maps onto the module contract through the same host ABI**; what differs is how columns reach the script and whether limits exist. None needs threads.

## 6. Engineering

| | TypeScript / JS (browser engine, V8, QuickJS-NG) | Luau | wasm modules |
|---|---|---|---|
| Typing, editor | TypeScript language service with a generated `.d.ts` per API table and component; types stripped before running (none of QuickJS, Boa, V8 runs TS); in Rust, e.g. `oxc_transformer` 0.158 or `swc_ecma_transforms_typescript` 57 | gradual types; luau-lsp reads host definition files ([README](https://github.com/JohnnyMorganz/luau-lsp/blob/2fea18663aa6a07ebc0d0368434b10075450bc15/README.md)); `Luau.Analysis` embeddable | per language (rust-analyzer for Rust) |
| Debugging | web: Chrome DevTools; V8: inspector protocol bound in rusty_v8 ([inspector.rs](https://github.com/denoland/rusty_v8/blob/v152.2.0/src/inspector.rs)); QuickJS-NG: no debugger released (PR #1421 open, [link](https://github.com/quickjs-ng/quickjs/pull/1421)) | VM break/interrupt callbacks; third-party DAP only | web: DevTools with DWARF; native: wasmtime guest debugging over gdbstub/LLDB, DWARF support tier 3 ([examples-debugging-guest.md](https://github.com/bytecodealliance/wasmtime/blob/v50.0.1/docs/examples-debugging-guest.md)) |
| Size | web: 0 (V8 in the browser) + QuickJS +1.14 MB (+423 KB gz) for the sandbox; native: V8 +47.7 MB, QuickJS +1.30 MB | +2.57 MB native; the web build is a C++ build (below) | executor: wasmi +1.3 MB, wasmtime +2–15 MB; the browser's engine 0 |
| Building into the web module | QuickJS-NG via rquickjs builds for `wasm32-unknown-unknown` with clang and a vendored wasi-libc subset; imports one host function ([README](https://github.com/DelSkayn/rquickjs/blob/master/README.md)) — measured here | needs a C++ wasm toolchain (wasi-sdk or Emscripten) and wasm exception handling ([mlua docs/wasm32.md](https://github.com/mlua-rs/mlua/blob/main/docs/wasm32.md)) | none (guests are built separately) |
| Licence | V8 BSD-3, rusty_v8 MIT, QuickJS-NG MIT, rquickjs MIT | MIT | wasmtime Apache-2.0 WITH LLVM-exception; wasmi MIT OR Apache-2.0 |
| Health | V8: Google/Deno, rusty_v8 152.2.0 (2026-08-20); QuickJS-NG: release every ~2 months, v0.18.0 (2026-11-01), but "We no longer accept private security reports nor issue CVEs" ([SECURITY.md](https://github.com/quickjs-ng/quickjs/blob/master/SECURITY.md)) | Roblox, weekly releases (0.746, 2026-11-07) | wasmtime: monthly majors, LTS every 12th; wasmi: one main author, sponsored, audited twice |
| Security | V8 and the browser are hardened; QuickJS must only run luna-produced source, never foreign bytecode (same SECURITY.md) | designed for untrusted code, not formally proven ([sandbox](https://luau.org/sandbox)) | linear-memory isolation |
| Mobile and consoles | no JIT on iOS for apps (App Review 2.5.2; `allow-jit` is macOS-only); rusty_v8 builds iOS jitless; consoles: no JIT (public signals; rules under NDA, unconfirmed) | interpreter on iOS and consoles | wasmi (or Pulley) |

## 7. Not measured

These toolchains cannot be provided by cargo and were not installed. Evaluated from primary sources:

| Toolchain | How it reaches luna | Verdict | Could change the answer if measured? |
|---|---|---|---|
| AssemblyScript 0.28 | plain core wasm, imports `env.abort` only, `load<T>`/`store<T>` on linear memory, `@unmanaged` structs ([concepts](https://www.assemblyscript.org/concepts.html), [std index.d.ts](https://github.com/AssemblyScript/assemblyscript/blob/b6bda05c29c9eb7d07d7f6cb2703508483b30493/std/assembly/index.d.ts)) | fits the hot-module ABI as is; TypeScript syntax for the compiled path | **maybe**: it would give the compiled path a TS-like language; no first-party speed figures exist |
| MoonBit 0.10 | `wasm` backend (linear memory, RC) or `wasm-gc` ([ffi docs](https://docs.moonbitlang.com/en/latest/language/ffi.html)) | vendor numbers near Rust; pre-1.0; compiler under a source-available licence ([LICENSE](https://github.com/moonbitlang/moonbit-compiler/blob/main/LICENSE.TXT)) | **maybe**, for module size and speed; the licence and pre-1.0 status block it more than speed |
| TinyGo 0.44 | `-target wasm-unknown`, `unsafe.Slice` over linear memory | a second compiled guest language | no (it would join the compiled path, not replace Rust) |
| Kotlin/Wasm 2.4 | WasmGC + exception handling required ([wasm-overview](https://kotlinlang.org/docs/wasm-overview.html)) | cannot run on wasmi; integer-only pointer API | no |
| Dart (dart2wasm) | WasmGC + JS string builtins | cannot run on wasmi | no |
| C# / .NET (Mono browser-wasm, NativeAOT-LLVM) | needs `dotnet.js` in the browser; NativeAOT-LLVM is an experimental fork | not a plain loadable module | no, unless C# is a hard requirement |
| Grain 0.7 | imports WASI | small project, LGPL-3.0 | no |
| CPython (WASI), Pyodide, MicroPython, RustPython | WASI or JS glue; multi-MB; RustPython "not totally production-ready" | | no |
| Mun 0.5 | no wasm target; last release 2023-12-28 | | no |
| Gluon, Wren, Squirrel, AngelScript | interpreters with stalled releases (Wren 2021, Squirrel 2022) or single authors; no LLM data | | no |

Measuring **AssemblyScript** and **MoonBit** could change which language is recommended *beside* Rust for the compiled path; neither changes the runtime decision, the dynamic-language decision, or the expected numbers, which the Rust guest already bounds.

## 8. Recommendation

### 8.1 Compiled modules: Rust to wasm on the target's best executor

Keep `.wasm` hot modules and the ABI. Change the executor per target (§4): **the browser's WebAssembly engine** on the web, **wasmtime/Cranelift** natively, **wasmi** without a JIT and as the fallback. Rust is the first language (the SDK exists); any language that emits a plain wasm32 module with the `luna_module_*` exports can author modules too. This is the path for systems that touch many rows per frame.

### 8.2 Script modules: TypeScript, on the target's JS engine

TypeScript is the script language; luna strips types (a Rust TS transformer, so no Node toolchain is needed) and runs JavaScript on:

| Where | Engine | Trust |
|---|---|---|
| web, game script modules | the browser's JS engine, in the page realm, reading columns in place | trusted (like a native module): no fuel, no memory cap |
| native desktop, game script modules | V8 (`v8` crate) | trusted; heap limits and a watchdog available |
| everywhere, `script.eval` and untrusted modules | QuickJS-NG (rquickjs), natively and compiled into the web engine module | sandboxed: grants, deterministic interrupt-based fuel, memory cap |
| targets without a JIT (iOS, consoles), small builds | QuickJS-NG | sandboxed |

The same module source runs on all three engines; module tests run on QuickJS-NG and V8 natively. Deterministic simulation in scripts uses luna's math API (the host's or the wasm module's), and `Math.random`, `WeakRef` and `FinalizationRegistry` are removed from script globals.

Why not Luau, the runner-up: on the two targets luna has (R1.2), JavaScript is faster where it matters most — 0.20 ms against 9.1 ms per 100k rows in the browser, 0.17 against 0.32 ms natively — and it has the best tooling and LLM familiarity. Luau keeps winning on uniformity: one sandboxed VM, the same numbers' semantics everywhere, interrupts and memory caps in every build, and 3–4× faster than QuickJS-NG without a JIT. If iOS or consoles become targets, or if script modules must be `platform`-deterministic across native and web, Luau is the choice instead.

Rhai, Rune, Koto and Boa are out (5–40× slower than the leading interpreters and no LLM data). PUC Lua is out (no typed view of host memory: 13 ms per 100k rows). LuaJIT is out (no wasm, its JIT and FFI banned on iOS and consoles).

### 8.3 Expected numbers

Ryzen 9 9950X and Chromium 157; a 100k-row, two-column chunk pass in 4,096-row chunks:

| Path | Chunk pass | `mandel` | host call | host → script call | allocation p99 |
|---|---|---|---|---|---|
| wasm module, browser | 0.125 ms | 0.48 ms | 4 ns | 6 ns (numeric import) | 0.16 ms |
| wasm module, wasmtime with fuel (without) | 0.53 (0.15) ms | 0.98 (0.48) ms | 1.9 ns | 7 ns | 0.27 ms |
| wasm module, wasmi fallback | 1.33 ms | 2.1 ms | 16 ns | 46 ns | 1.7 ms |
| TypeScript, browser | 0.20 ms | 0.47 ms | 3.4 ns | 6 ns (numeric import) | 0.87 ms |
| TypeScript, V8 desktop | 0.17 ms | 0.47 ms | 11 ns | 29 ns | 1.2 ms |
| TypeScript sandboxed, QuickJS-NG native | 15.8 ms | 19.1 ms | 58 ns | 34 ns | 2.7 ms |
| TypeScript sandboxed, QuickJS-NG in the web module | 9.0 ms | 14.7 ms | 49 ns | 30 ns | 3.0 ms |
| compiled Rust floor (native / in the web module) | 0.019 / 0.085 ms | 0.46 / 0.48 ms | | | |

`script.eval` starts a QuickJS-NG context in about 0.7–0.8 ms (VM plus bench script). Trusted script modules and compiled modules both reach within 1.5–2.5× of Rust compiled into the engine module in the browser and within 1.0–1.1× of native Rust on `mandel`.

## 9. Module design sketch

The design ticket starts here. Names are proposals.

### 9.1 Modules involved

- **`luna.script`** is a static module (the script host, ADR 0022). It owns the engine backends (browser JS, V8, QuickJS-NG), loads script sources, strips TypeScript, and registers **each script as a child module** through the host's `module_begin` / `module_end` with the script's manifest. Its capabilities: `script.eval`, `script.describe` (a typed description of an API table or component), `script.list`.
- **Compiled modules** stay ordinary hot modules; `luna-app`'s hot host gets an executor trait with three implementations (browser WebAssembly, wasmtime, wasmi). Nothing in the module ABI changes.

### 9.2 A script module

Files: `turret.ts` and its sidecar `turret.toml` (the same manifest as a hot module, read before any code runs; `build = "script"` is set by the host). The script exports `load`:

```ts
import { component, channel, system, api, capability, f32, u32, entity } from "luna";
import { Transform } from "luna.scene";                          // generated from luna.scene's contract
const physics = api.use("luna.physics.query.v1", 0);            // listed in [uses]

export const Turret = component("game.turret::Turret", {         // POD layout -> descriptor JSON
  range: f32, cooldown: f32, target: entity,
}, { default: { range: 20 } });
export const Fired = channel("game.turret::Fired", { turret: entity, target: entity }, { capacity: 256 });

export function load() {
  system({
    name: "game.turret.aim", stage: "fixed", after: ["luna.physics.events"],
    query: { read: [Transform], write: [Turret] }, sends: [Fired], uses: [physics],
    parallel: true,
    run(chunk) {                         // one call per chunk, never per entity
      const t = chunk.read(Transform);   // typed views over the chunk's columns
      const tu = chunk.write(Turret);
      for (let i = 0; i < chunk.len; i++) {
        if (tu.cooldown(i) > 0) { tu.setCooldown(i, tu.cooldown(i) - chunk.dt); continue; }
        const hit = physics.raycast(chunk, { origin: t.position(i), dir: t.forward(i), len: tu.range(i) });
        if (hit.entity) { chunk.send(Fired, { turret: chunk.entity(i), target: hit.entity }); tu.setCooldown(i, 1); }
      }
    },
  });
  api.provide("game.turret.v1", { fire: { thread: "exclusive", input: { turret: entity }, output: {} } },
    { fire(cx, input) { /* writes through cx.commands */ } });
  capability({ id: "turret.fire", effects: "mutating", args: { turret: "entity" } },
    (cx, args) => api.call("game.turret.v1", "fire", { turret: args.turret }));
}
```

- **Components** are registered from the layout (`component()` builds the descriptor JSON of `register_component`, including defaults and flags). The host generates the view class per component (`f32` field → `Float32Array`/`DataView` read at `row * size + offset`). Layout changes on reload migrate by field name (§10.7), as for any module.
- **Systems** carry the whole `SystemDesc`. `run(chunk)` is the chunk callback; `chunk.read`/`write` return views over the columns; `chunk.get(entity, C)`, `chunk.events(ch)`, `chunk.blob(...)`, `chunk.send`, `chunk.commands` map to `read_component`, `read_events`, `read_blob`, `events_send` and the deferred commands, with the same declaration checks.
- **API tables** a script provides are described in `api/<name>.json` beside the script and checked append-only like every other table, so Rust modules depend on them through generated facades; a script uses other tables through generated typed wrappers over `api_call`.
- **Capabilities** register a descriptor and a handler that runs in the exclusive class.
- **State**: everything persistent is in components, blobs and the singleton; module-level variables are a cache rebuilt by `load`.

### 9.3 How the host runs it

| | Web | Native desktop | Sandboxed (eval, untrusted), no-JIT targets |
|---|---|---|---|
| engine | the page's JS engine | one V8 isolate per worker thread that runs chunks | one QuickJS-NG runtime per worker thread (native), one in the web module |
| columns | views on the engine module's memory at the chunk's offsets, rebuilt when memory grows | external `ArrayBuffer` over the chunk, detached after the call | external `ArrayBuffer` (`JS_NewArrayBuffer`, no free function), detached after the call |
| host calls | the engine module exports the host ABI to JS; the script calls them directly (3–4 ns) | V8 function templates over the host table | QuickJS C functions over the host table |
| host → script | a numeric `#[wasm_bindgen]` import (6 ns), never `js_sys::Function` per call | `Function::call` | `JS_Call` |
| `parallel` | serial | chunks spread over isolates, buffers merged in chunk order (§9.5) | as V8 natively |
| fuel / memory | none (trusted) | heap limit; watchdog `terminate_execution` | interrupt handler counting checkpoints against `fuel_per_frame`; `JS_SetMemoryLimit`; `JS_SetMaxStackSize`; running out is `LIMIT` and faults the module |
| grants | the host checks every call against the module's grants (§10.4), on every engine; an untrusted script module's grants are intersected with `luna.script`'s | | |
| hot reload | the source changed: unload the child module (systems, APIs, capabilities removed, contexts dropped), strip, evaluate in fresh contexts, run `load`; layouts migrate | | |
| faults | an exception or a negative status from `run`, `load`, an API entry or a capability faults the child module, as for a hot module | | |

On wasm32 nothing needs a thread: the web path runs chunks serially and QuickJS-NG in the web module is single-threaded.

### 9.4 `script.eval` for agents (R12.4)

- **Capability** `script.eval { code, lang: "ts" | "js", fuel?, memory_mb?, grants? } -> { value, logs }`, `destructive`, off unless the App's policy grants it. It runs at the invoke boundary in a fresh QuickJS-NG context (on every target, including the web, so the sandbox is the same everywhere), with exclusive World access through the same generated bindings scripts use, the requested grants intersected with the policy's, and fuel and memory limits; the result is `JSON.stringify` of the returned value.
- **Discovery by progressive disclosure over API tables**: `docs.search` already indexes API entries, components, channels and operations; `script.describe { api | component }` returns the generated TypeScript declarations for one table or component, and every doc entry gains an eval example. An agent searches, describes, then writes a short script.
- **Catalog migration**: (1) eval lands with bindings for `ecs.*` data and every API table; (2) each per-feature capability gets an API entry plus an eval example in its doc entry; (3) those capabilities are marked `deprecated` with the eval snippet as replacement; (4) after one minor version they are removed. What stays: `script.eval`, `docs.search` / `docs.get` (and the bridge's `luna_search` / `luna_describe` / `luna_read_doc`), `module.list` / `module.load` / `module.reload` (they act at the boundary on the module set itself), and the few entries an eval cannot do from inside a frame boundary: screenshots, simulated platform input, and the agent link's own state.

### 9.5 Open questions for the design ticket

- The TypeScript transformer crate (oxc or swc) and its size in the web module.
- Fuel for wasm modules on the browser's engine (instrumentation at load) and its cost.
- Whether V8 is linked by default natively or behind a feature, given +47.7 MB.
- Whether module tests run every script module on both QuickJS-NG and V8, and how `platform` determinism is checked for scripts.

## 10. Large-scale ECS

Added after §1–§9: how the paths that remain compare when systems run over luna's real ECS at 10k to 10M entities. Decisions taken since §8: native extension modules are shared libraries; on the web, source modules are linked statically into the engine's wasm; wasm hot modules (wasmi) are being removed; scripts are TypeScript on the browser's JS engine (web), V8 (native, trusted) and QuickJS-NG (sandboxed, both targets). wasmi, wasmtime and the other runtimes are not measured here.

### 10.1 Method

`research/scripting-bench/ecs-scale/` is a sub-project of the bench workspace. `host/` builds a `luna-ecs` World (a path dependency on `crates/luna-ecs`, unchanged), defines the components and the systems, runs frames, times them and checks the results; `rt-*/` bind each runtime; `scripts/systems.js` and `scripts/systems.luau` hold the same systems in each language; `web/` is the browser side; `scripts/run_native.py`, `scripts/run_web.py` and `scripts/report.py` run everything and print the tables below.

What each path includes:

| Path | Per frame, per system | Per chunk | Host calls (`get`, `send`, `spawn`, `despawn`) |
|---|---|---|---|
| **rust** (native floor; a source module) | a kept typed `QueryState`, `for_each_chunk` over typed slices (one slice set per archetype table) | – | `World::get` through the World pointer the engine's module host also uses; `Commands` |
| **rust-par** | the same queries with `par_for_each` on rayon's pool of 12 threads (luna-ecs cuts tables into ranges of 256–16,384 rows); the counting system stays serial (the typed API has no parallel reduction) | – | as above |
| **v8** (V8 15.2, JIT) | a kept dynamic `QueryState` (`query_dynamic`), `for_each_chunk_raw`: one call per chunk, which in luna-ecs is the whole run of rows of one table | one external `ArrayBuffer` per term over the column's bytes (no copy), a `Float32Array`/`Uint32Array` on it, `run(sys, n, …)`, then the buffers detached | V8 function templates; `get` copies the 12-byte `Pos` into a scratch `Float32Array` |
| **v8-par** | as v8, chunks cut into parts of at most 4,096 rows (as luna's module host does) on 12 threads, one isolate per thread | as v8 | as v8 |
| **quickjs** (QuickJS-NG via rquickjs 0.14) | as v8 | `JS_NewArrayBuffer` over the column (no copy, no free function), a typed array on it, detached after the call | rquickjs functions; `get` as v8 |
| **quickjs-par** | as v8-par, one QuickJS runtime per thread | as quickjs | as quickjs |
| **luau-codegen**, **luau-interp** (mlua 0.12.2, Luau 0.740, sandbox mode, `-O2`, native code on or off) | as v8 | every term column **copied** into a `buffer` and the written ones copied back (Luau has no view of host memory) | mlua functions; `get` returns three numbers |
| **web-rust** (web floor; the static source-module path) | the rust path compiled into the engine's wasm32 module (wasm-bindgen 0.2.130) | – | as rust |
| **web-js** (Chromium's JS engine) | as v8, from the engine module | one call of a plain numeric import with the columns' addresses; the script indexes `Float32Array`/`Uint32Array` views over the engine's whole memory (no copy, no per-chunk objects) | the engine module's exports; `get` returns the `Pos`'s index in the memory view (in place) |
| **web-quickjs** | QuickJS-NG compiled into the engine module | as quickjs | as quickjs |

The JavaScript is the same file on V8, QuickJS-NG and the browser: each system takes a typed array and a start index per term. No path goes through the C ABI or checks grants; those costs are the same per host call on every path. The JS does its arithmetic in doubles and stores `f32`; the result check allows for that.

Components (all POD): `Pos`, `Vel` (3 × `f32`), `Health` (`hp`, `max`, `regen`), `Cooldown` (`t`, `period`), `Target` (an entity), `Flags` (`visible`, a spare `u32`); scenario 4 adds `Acc` (3 × `f32`), scenario 5 an event record `Hit` (entity, amount; 16 bytes). Initial values come from a hash of the entity index, so every path starts from the same World.

| # | Scenario | World | Systems per frame |
|---|---|---|---|
| 1 | `integrate` | `Pos`, `Vel` | `pos += vel * dt` |
| 2 | `frame` | 90% `Pos, Vel, Health, Cooldown, Flags`, 10% also `Target` (two archetypes) | 8 systems: **steer** (`Target` entities read their target's `Pos` with `get` and turn `Vel` toward it), **flock** (reads 8 anchor entities' `Pos` with `get` once per chunk, finds the nearest of the 8 for every entity and pulls `Vel` toward it), **move** (integrate), **bounds** (clamps `Pos`, reflects `Vel`), **cull** (writes `Flags.visible` from the distance to the origin), **regen** (`Health`), **cooldown** (`Cooldown`), **count** (reads `Health` and `Flags`, returns a count) |
| 3 | `frag1`, `frag16`, `frag256`, `frag4096` | `Pos`, `Vel` plus a subset of 12 zero-sized tags, spreading the entities evenly over 1–4,096 archetypes | integrate |
| 4 | `random10`, `random100` | 10% or 100% of entities have `Target` (a random other entity) and `Acc` | `acc += get(target, Pos)` |
| 5 | `events1`, `events10` | `Pos`, `Health` | a sender sends `Hit` for 1% or 10% of entities through the system's command buffer (deferred; applied after the system); a reader reads every new event (scripts get them copied into one buffer, as the `read_events` host function does) and sums the amounts |
| 6 | `spawn` | `Pos`, `Vel` | 1% of entities are despawned and as many spawned through deferred commands, applied after the system |
| 7 | parallel | scenarios 1 and 2 | rust-par, v8-par, quickjs-par |
| 8 | `gc` | scenario 2 at 1M | 30 warm-up frames, then 300 timed frames; p50, p99, max; resident memory (natively `VmRSS` after the frames; in the browser the engine module's memory and `performance.memory.usedJSHeapSize` with precise memory info) |

Timing: per run, 3 warm-up frames, then frames until 2 s have passed (at least 5, at most 200); a run's value is its median frame. Every path ran 3 times as separate processes (natively, pinned with `taskset -c 0-11`) or page loads (browser), at 10k, 100k, 1M and 10M entities; a cell is the median of the three run medians with their range. **Checks:** after each run, the World is rebuilt and the Rust systems run for the same number of frames; sums over every component and over the systems' results must agree within 1e-4 relative error (largest seen: 6.5e-7). Same machine and browser as §3 (Ryzen 9 9950X, Chromium 157 headed, cross-origin isolated). Other worktrees could use the build machine during the runs; the ranges show the spread. The browser runs the engine module in a module worker, so the page stays responsive while one run takes minutes; the same runs on the page's main thread gave the same times within 10%.

Not measured: **Luau in the browser** (building Luau into the engine module needs a C++ wasm toolchain, which was not installed; the official web build has no host bindings, §3.2); Luau with one VM per thread (the parallel scenario covers V8 and QuickJS-NG); the JS heap of the browser's worker (`measureUserAgentSpecificMemory` from the page did not report it).

### 10.2 Results

**At 1M entities**, ratio of each path to the Rust floor on the same target (natively `rust`; in the browser `web-rust`), medians of 3 runs:

| scenario (1M entities) | rust ms | v8 | quickjs | luau-codegen | luau-interp | web-rust ms | web-js | web-quickjs |
|---|---|---|---|---|---|---|---|---|
| 1 integrate | 0.716 | 2.1× | 223.7× | 5.1× | 71.9× | 0.855 | 2.3× | 111.3× |
| 2 frame | 24.2 | 1.8× | 94.3× | 4.4× | 26.7× | 26.2 | 1.7× | 55.2× |
| 3 frag, 1 archetype | 0.716 | 2.0× | 218.6× | 5.0× | 70.5× | 0.845 | 2.3× | 109.7× |
| 3 frag, 4,096 archetypes | 1.75 | 2.4× | 91.8× | 2.5× | 29.3× | 2.19 | 1.5× | 44.2× |
| 4 get, 10% | 0.762 | 4.3× | 33.8× | 7.9× | 13.2× | 1.15 | 1.7× | 15.7× |
| 4 get, 100% | 9.62 | 3.8× | 27.1× | 7.5× | 12.4× | 13.7 | 1.5× | 13.0× |
| 5 events, 1% | 1.16 | 1.5× | 60.0× | 3.3× | 23.1× | 1.28 | 1.5× | 20.3× |
| 5 events, 10% | 1.85 | 2.3× | 45.3× | 4.0× | 17.6× | 2.14 | 1.8× | 17.4× |
| 6 spawn/despawn 1% | 1.68 | 1.5× | 42.3× | 3.5× | 17.6× | 1.98 | 1.4× | 14.9× |
| 7 integrate, 12 threads | 0.159 (rust-par) | 2.7× (v8-par) | 125.1× (quickjs-par) | | | | | |
| 7 frame, 12 threads | 3.58 (rust-par) | 2.6× (v8-par) | 69.6× (quickjs-par) | | | | | |

Per scenario and scale, ms per frame, median of the 3 run medians (range), and the ratio to the Rust floor on the same target (`rust` for native serial paths, `rust-par` for the 12-thread paths, `web-rust` in the browser). Every run passed its check.

#### Scenario 1: integrate

| path | 10,000 | 100,000 | 1,000,000 | 10,000,000 |
|---|---|---|---|---|
| rust | 0.007 (0.007–0.007) | 0.071 (0.071–0.072) | 0.716 (0.716–0.747) | 7.63 (7.36–9.62) |
| v8 | 0.015 (0.015–0.019), **2.1×** | 0.145 (0.145–0.147), **2.0×** | 1.47 (1.45–1.48), **2.1×** | 14.8 (14.6–19.8), **1.9×** |
| quickjs | 1.59 (1.58–1.61), **224.1×** | 16.1 (15.9–16.4), **224.8×** | 160 (158–161), **223.7×** | 1591 (1587–1630), **208.4×** |
| luau-codegen | 0.031 (0.031–0.032), **4.4×** | 0.330 (0.328–0.335), **4.6×** | 3.64 (3.57–3.77), **5.1×** | 46.7 (46.7–47.1), **6.1×** |
| luau-interp | 0.501 (0.495–0.505), **70.6×** | 5.02 (4.99–5.07), **70.3×** | 51.5 (50.8–52.1), **71.9×** | 519 (513–519), **68.0×** |
| rust-par | 0.010 (0.007–0.011) | 0.018 (0.017–0.020) | 0.159 (0.141–0.176) | 5.46 (5.35–5.76) |
| v8-par | 0.017 (0.013–0.018), **1.7×** | 0.053 (0.052–0.058), **2.9×** | 0.426 (0.406–0.431), **2.7×** | 6.33 (6.26–6.34), **1.2×** |
| quickjs-par | 0.675 (0.670–0.695), **68.9×** | 2.72 (2.67–2.74), **150.4×** | 19.9 (18.3–21.5), **125.1×** | 151 (146–169), **27.7×** |
| web-rust | 0.010 (0.010–0.010) | 0.090 (0.085–0.090) | 0.855 (0.837–0.865) | 9.61 (9.50–9.70) |
| web-js | 0.020 (0.020–0.025), **2.0×** | 0.200 (0.200–0.200), **2.2×** | 1.99 (1.96–1.99), **2.3×** | 19.9 (19.7–20.0), **2.1×** |
| web-quickjs | 0.955 (0.910–0.965), **95.5×** | 9.02 (8.61–9.63), **100.2×** | 95.2 (92.2–95.6), **111.3×** | 949 (938–956), **98.8×** |

Time per entity and the memory bandwidth it implies (44 bytes per entity: `Pos` read and written, `Vel` read, `Pos`'s change tick read and written):

| path | 10,000 | 100,000 | 1,000,000 | 10,000,000 |
|---|---|---|---|---|
| rust | 0.71 ns, 62.0 GB/s | 0.71 ns, 61.5 GB/s | 0.72 ns, 61.4 GB/s | 0.76 ns, 57.6 GB/s |
| v8 | 1.51 ns, 29.1 GB/s | 1.45 ns, 30.3 GB/s | 1.47 ns, 29.8 GB/s | 1.48 ns, 29.8 GB/s |
| quickjs | 159.09 ns, 0.3 GB/s | 160.70 ns, 0.3 GB/s | 160.22 ns, 0.3 GB/s | 159.13 ns, 0.3 GB/s |
| luau-codegen | 3.14 ns, 14.0 GB/s | 3.30 ns, 13.3 GB/s | 3.64 ns, 12.1 GB/s | 4.67 ns, 9.4 GB/s |
| luau-interp | 50.14 ns, 0.9 GB/s | 50.25 ns, 0.9 GB/s | 51.48 ns, 0.9 GB/s | 51.88 ns, 0.8 GB/s |
| rust-par | 0.98 ns, 44.9 GB/s | 0.18 ns, 243.1 GB/s | 0.16 ns, 276.6 GB/s | 0.55 ns, 80.6 GB/s |
| v8-par | 1.65 ns, 26.7 GB/s | 0.53 ns, 83.0 GB/s | 0.43 ns, 103.2 GB/s | 0.63 ns, 69.5 GB/s |
| quickjs-par | 67.48 ns, 0.7 GB/s | 27.22 ns, 1.6 GB/s | 19.89 ns, 2.2 GB/s | 15.12 ns, 2.9 GB/s |
| web-rust | 1.00 ns, 44.0 GB/s | 0.90 ns, 48.9 GB/s | 0.85 ns, 51.5 GB/s | 0.96 ns, 45.8 GB/s |
| web-js | 2.00 ns, 22.0 GB/s | 2.00 ns, 22.0 GB/s | 1.99 ns, 22.2 GB/s | 1.99 ns, 22.1 GB/s |
| web-quickjs | 95.50 ns, 0.5 GB/s | 90.15 ns, 0.5 GB/s | 95.17 ns, 0.5 GB/s | 94.91 ns, 0.5 GB/s |

#### Scenario 2: realistic frame (8 systems)

| path | 10,000 | 100,000 | 1,000,000 | 10,000,000 |
|---|---|---|---|---|
| rust | 0.122 (0.122–0.123) | 2.23 (2.21–2.23) | 24.2 (23.7–24.6) | 261 (258–270) |
| v8 | 0.335 (0.333–0.384), **2.7×** | 4.01 (3.97–4.07), **1.8×** | 44.7 (43.0–44.8), **1.8×** | 534 (521–539), **2.0×** |
| quickjs | 22.8 (22.6–23.0), **186.8×** | 228 (226–230), **102.2×** | 2286 (2268–2288), **94.3×** | 22700 (22657–23033), **87.1×** |
| luau-codegen | 0.863 (0.860–0.930), **7.1×** | 9.42 (9.41–10.1), **4.2×** | 107 (105–112), **4.4×** | 1152 (1126–1191), **4.4×** |
| luau-interp | 6.42 (6.35–6.60), **52.6×** | 63.3 (63.2–65.0), **28.4×** | 648 (643–717), **26.7×** | 6523 (6445–6529), **25.0×** |
| rust-par | 0.082 (0.053–0.092) | 0.317 (0.284–0.367) | 3.58 (3.42–3.66) | 41.1 (41.0–42.2) |
| v8-par | 0.315 (0.281–0.337), **3.9×** | 1.15 (1.11–1.33), **3.6×** | 9.34 (9.29–9.85), **2.6×** | 79.5 (78.2–79.8), **1.9×** |
| quickjs-par | 10.1 (10.1–10.1), **123.6×** | 37.2 (35.8–37.9), **117.2×** | 249 (236–252), **69.6×** | 2118 (2112–2138), **51.6×** |
| web-rust | 0.175 (0.165–0.180) | 2.43 (2.38–2.46) | 26.2 (25.8–26.5) | 303 (300–305) |
| web-js | 0.350 (0.345–0.360), **2.0×** | 4.14 (4.14–4.18), **1.7×** | 43.7 (43.5–45.6), **1.7×** | 473 (469–474), **1.6×** |
| web-quickjs | 13.9 (13.9–14.5), **79.4×** | 146 (143–150), **60.1×** | 1445 (1433–1446), **55.2×** | 14441 (14389–14786), **47.7×** |

The largest scale that fits a 16.6 ms frame:

| path | largest scale under 16.6 ms | frame there | next scale |
|---|---|---|---|
| rust | 100,000 | 2.23 ms | 1,000,000: 24.2 ms |
| v8 | 100,000 | 4.01 ms | 1,000,000: 44.7 ms |
| quickjs | none (10,000 is over) | – | 10,000: 22.8 ms |
| luau-codegen | 100,000 | 9.42 ms | 1,000,000: 107 ms |
| luau-interp | 10,000 | 6.42 ms | 100,000: 63.3 ms |
| rust-par | 1,000,000 | 3.58 ms | 10,000,000: 41.1 ms |
| v8-par | 1,000,000 | 9.34 ms | 10,000,000: 79.5 ms |
| quickjs-par | 10,000 | 10.1 ms | 100,000: 37.2 ms |
| web-rust | 100,000 | 2.43 ms | 1,000,000: 26.2 ms |
| web-js | 100,000 | 4.14 ms | 1,000,000: 43.7 ms |
| web-quickjs | 10,000 | 13.9 ms | 100,000: 146 ms |

#### Scenario 3: fragmentation (1, 16, 256, 4,096 archetypes)

1 archetype:

| path | 10,000 | 100,000 | 1,000,000 | 10,000,000 |
|---|---|---|---|---|
| rust | 0.007 (0.007–0.007) | 0.071 (0.070–0.072) | 0.716 (0.707–0.716) | 7.27 (7.27–7.30) |
| v8 | 0.015 (0.015–0.018), **2.1×** | 0.146 (0.144–0.146), **2.1×** | 1.46 (1.44–1.47), **2.0×** | 14.7 (14.6–16.7), **2.0×** |
| quickjs | 1.57 (1.55–1.59), **221.1×** | 15.8 (15.7–15.9), **223.1×** | 157 (155–158), **218.6×** | 1585 (1565–1679), **217.9×** |
| luau-codegen | 0.031 (0.031–0.031), **4.4×** | 0.332 (0.329–0.335), **4.7×** | 3.57 (3.54–3.85), **5.0×** | 48.9 (43.2–49.2), **6.7×** |
| luau-interp | 0.500 (0.499–0.500), **70.4×** | 5.08 (5.02–5.09), **71.8×** | 50.5 (50.3–51.3), **70.5×** | 514 (514–519), **70.6×** |
| web-rust | 0.010 (0.010–0.010) | 0.085 (0.085–0.085) | 0.845 (0.840–0.865) | 9.56 (9.50–9.57) |
| web-js | 0.020 (0.020–0.020), **2.0×** | 0.200 (0.200–0.200), **2.4×** | 1.98 (1.96–1.99), **2.3×** | 19.7 (19.7–19.9), **2.1×** |
| web-quickjs | 0.935 (0.915–0.960), **93.5×** | 9.37 (8.52–9.53), **110.2×** | 92.7 (92.6–96.6), **109.7×** | 922 (911–923), **96.4×** |

16 archetypes:

| path | 10,000 | 100,000 | 1,000,000 | 10,000,000 |
|---|---|---|---|---|
| rust | 0.007 (0.007–0.007) | 0.073 (0.073–0.075) | 0.728 (0.727–0.736) | 7.29 (7.23–7.32) |
| v8 | 0.023 (0.023–0.024), **3.2×** | 0.153 (0.152–0.153), **2.1×** | 1.49 (1.47–1.50), **2.0×** | 14.6 (14.4–14.9), **2.0×** |
| quickjs | 1.61 (1.58–1.93), **217.9×** | 16.0 (15.8–17.6), **217.4×** | 159 (157–164), **218.9×** | 1591 (1574–1592), **218.1×** |
| luau-codegen | 0.034 (0.033–0.040), **4.6×** | 0.344 (0.324–0.398), **4.7×** | 3.56 (3.37–4.21), **4.9×** | 37.8 (35.9–44.0), **5.2×** |
| luau-interp | 0.500 (0.497–0.516), **67.6×** | 5.02 (4.98–5.03), **68.3×** | 50.3 (50.1–51.0), **69.1×** | 506 (500–537), **69.3×** |
| web-rust | 0.010 (0.010–0.010) | 0.085 (0.085–0.085) | 0.865 (0.860–0.865) | 8.78 (8.77–8.78) |
| web-js | 0.025 (0.025–0.025), **2.5×** | 0.200 (0.200–0.200), **2.4×** | 2.00 (2.00–2.01), **2.3×** | 19.7 (19.6–19.9), **2.2×** |
| web-quickjs | 0.955 (0.940–0.955), **95.5×** | 9.05 (8.52–9.46), **106.5×** | 94.9 (94.2–95.5), **109.7×** | 948 (940–964), **108.1×** |

256 archetypes:

| path | 10,000 | 100,000 | 1,000,000 | 10,000,000 |
|---|---|---|---|---|
| rust | 0.010 (0.010–0.011) | 0.085 (0.084–0.088) | 0.839 (0.831–1.15) | 7.61 (7.59–8.68) |
| v8 | 0.136 (0.135–0.202), **13.6×** | 0.276 (0.275–0.288), **3.2×** | 1.67 (1.65–1.98), **2.0×** | 15.0 (14.9–63.8), **2.0×** |
| quickjs | 1.66 (1.66–2.26), **166.2×** | 15.9 (15.6–22.4), **186.4×** | 159 (158–161), **189.8×** | 1576 (1567–1745), **207.0×** |
| luau-codegen | 0.058 (0.058–0.058), **5.8×** | 0.351 (0.349–0.357), **4.1×** | 3.42 (3.39–3.50), **4.1×** | 36.6 (36.0–36.7), **4.8×** |
| luau-interp | 0.532 (0.527–0.548), **53.2×** | 5.05 (4.99–5.21), **59.2×** | 50.4 (50.0–51.0), **60.1×** | 506 (503–519), **66.4×** |
| web-rust | 0.015 (0.015–0.015) | 0.095 (0.095–0.100) | 0.955 (0.950–1.00) | 8.98 (8.94–9.13) |
| web-js | 0.040 (0.035–0.040), **2.7×** | 0.220 (0.220–0.225), **2.3×** | 2.06 (2.06–2.11), **2.2×** | 20.0 (20.0–20.2), **2.2×** |
| web-quickjs | 1.00 (0.995–1.04), **67.0×** | 9.16 (8.61–9.44), **96.4×** | 93.8 (91.8–94.1), **98.2×** | 921 (918–959), **102.6×** |

4,096 archetypes:

| path | 10,000 | 100,000 | 1,000,000 | 10,000,000 |
|---|---|---|---|---|
| rust | 0.057 (0.057–0.058) | 0.134 (0.134–0.139) | 1.75 (1.75–2.03) | 11.8 (11.8–12.5) |
| v8 | 1.92 (1.88–2.60), **33.9×** | 2.22 (2.19–2.29), **16.5×** | 4.21 (4.10–4.54), **2.4×** | 19.9 (19.8–25.4), **1.7×** |
| quickjs | 2.96 (2.90–2.98), **52.3×** | 17.1 (17.1–18.2), **127.7×** | 161 (159–163), **91.8×** | 1592 (1574–1596), **134.5×** |
| luau-codegen | 0.458 (0.451–0.462), **8.1×** | 0.781 (0.773–0.788), **5.8×** | 4.42 (4.39–4.65), **2.5×** | 39.4 (39.1–39.9), **3.3×** |
| luau-interp | 0.986 (0.985–0.988), **17.4×** | 5.53 (5.50–5.59), **41.2×** | 51.2 (50.9–52.3), **29.3×** | 508 (506–517), **42.9×** |
| web-rust | 0.075 (0.075–0.080) | 0.175 (0.175–0.175) | 2.19 (1.93–2.49) | 12.7 (12.5–12.8) |
| web-js | 0.235 (0.230–0.235), **3.1×** | 0.420 (0.420–0.425), **2.4×** | 3.18 (2.82–3.27), **1.5×** | 22.9 (22.8–23.4), **1.8×** |
| web-quickjs | 2.48 (2.46–2.54), **33.0×** | 10.9 (10.9–11.1), **62.5×** | 96.9 (95.9–97.1), **44.2×** | 898 (874–942), **70.6×** |

#### Scenario 4: random access through `get(entity, Pos)`

10% of entities:

| path | 10,000 | 100,000 | 1,000,000 | 10,000,000 |
|---|---|---|---|---|
| rust | 0.005 (0.005–0.005) | 0.065 (0.064–0.067) | 0.762 (0.746–0.774) | 35.7 (35.7–35.8) |
| v8 | 0.020 (0.019–0.033), **4.1×** | 0.258 (0.242–0.270), **4.0×** | 3.25 (3.03–3.26), **4.3×** | 151 (146–157), **4.2×** |
| quickjs | 0.243 (0.242–0.244), **50.7×** | 2.52 (2.51–2.54), **38.7×** | 25.7 (25.7–28.2), **33.8×** | 377 (372–386), **10.6×** |
| luau-codegen | 0.044 (0.044–0.044), **9.2×** | 0.549 (0.533–0.554), **8.4×** | 6.01 (5.82–6.33), **7.9×** | 178 (177–188), **5.0×** |
| luau-interp | 0.085 (0.084–0.086), **17.6×** | 0.948 (0.948–0.959), **14.6×** | 10.1 (9.88–10.7), **13.2×** | 222 (220–235), **6.2×** |
| web-rust | 0.010 (0.010–0.010) | 0.110 (0.110–0.110) | 1.15 (1.15–1.18) | 55.8 (55.6–58.4) |
| web-js | 0.018 (0.018–0.020), **1.8×** | 0.170 (0.170–0.175), **1.5×** | 1.99 (1.86–1.99), **1.7×** | 81.9 (81.3–82.5), **1.5×** |
| web-quickjs | 0.165 (0.165–0.165), **16.5×** | 1.72 (1.70–1.75), **15.6×** | 18.1 (17.3–21.1), **15.7×** | 289 (284–294), **5.2×** |

100% of entities:

| path | 10,000 | 100,000 | 1,000,000 | 10,000,000 |
|---|---|---|---|---|
| rust | 0.047 (0.047–0.047) | 0.801 (0.793–0.811) | 9.62 (9.47–11.7) | 443 (440–446) |
| v8 | 0.196 (0.193–0.202), **4.1×** | 2.87 (2.85–2.91), **3.6×** | 36.5 (33.8–47.3), **3.8×** | 1522 (1489–1686), **3.4×** |
| quickjs | 2.46 (2.45–2.46), **52.1×** | 25.5 (25.4–25.8), **31.9×** | 261 (260–294), **27.1×** | 3788 (3780–3893), **8.6×** |
| luau-codegen | 0.465 (0.462–0.467), **9.9×** | 5.75 (5.69–5.75), **7.2×** | 71.9 (71.5–84.4), **7.5×** | 1824 (1821–1874), **4.1×** |
| luau-interp | 0.902 (0.880–0.976), **19.1×** | 9.99 (9.77–10.6), **12.5×** | 120 (113–129), **12.4×** | 2295 (2204–2305), **5.2×** |
| web-rust | 0.085 (0.085–0.085) | 1.27 (1.27–1.28) | 13.7 (13.7–43.9) | 582 (577–623) |
| web-js | 0.135 (0.135–0.140), **1.6×** | 1.94 (1.92–2.00), **1.5×** | 20.9 (20.8–76.6), **1.5×** | 873 (849–902), **1.5×** |
| web-quickjs | 1.65 (1.64–1.74), **19.4×** | 17.5 (17.1–18.8), **13.7×** | 178 (178–257), **13.0×** | 3065 (2917–3123), **5.3×** |

#### Scenario 5: events

1% of entities send:

| path | 10,000 | 100,000 | 1,000,000 | 10,000,000 |
|---|---|---|---|---|
| rust | 0.012 (0.012–0.012) | 0.116 (0.116–0.116) | 1.16 (1.15–1.17) | 11.6 (11.6–11.7) |
| v8 | 0.019 (0.019–0.019), **1.6×** | 0.174 (0.173–0.176), **1.5×** | 1.72 (1.70–1.74), **1.5×** | 17.5 (17.4–17.6), **1.5×** |
| quickjs | 0.686 (0.676–0.688), **59.1×** | 6.85 (6.76–6.86), **59.1×** | 69.6 (67.6–71.4), **60.0×** | 692 (677–701), **59.5×** |
| luau-codegen | 0.037 (0.036–0.037), **3.2×** | 0.377 (0.373–0.386), **3.3×** | 3.84 (3.82–3.88), **3.3×** | 43.6 (43.1–44.6), **3.7×** |
| luau-interp | 0.265 (0.263–0.267), **22.8×** | 2.66 (2.64–2.68), **23.0×** | 26.8 (26.5–26.9), **23.1×** | 272 (270–273), **23.4×** |
| web-rust | 0.015 (0.015–0.015) | 0.130 (0.130–0.130) | 1.28 (1.27–1.29) | 12.9 (12.8–13.0) |
| web-js | 0.025 (0.025–0.025), **1.7×** | 0.205 (0.200–0.210), **1.6×** | 1.93 (1.89–2.03), **1.5×** | 19.4 (18.7–20.5), **1.5×** |
| web-quickjs | 0.275 (0.265–0.315), **18.3×** | 2.56 (2.53–2.60), **19.7×** | 26.1 (25.9–26.4), **20.3×** | 270 (257–274), **21.0×** |

10% of entities send:

| path | 10,000 | 100,000 | 1,000,000 | 10,000,000 |
|---|---|---|---|---|
| rust | 0.018 (0.018–0.018) | 0.184 (0.184–0.186) | 1.85 (1.84–1.86) | 20.3 (20.1–20.4) |
| v8 | 0.045 (0.045–0.045), **2.5×** | 0.429 (0.428–0.431), **2.3×** | 4.31 (4.28–4.32), **2.3×** | 44.1 (44.0–44.1), **2.2×** |
| quickjs | 0.847 (0.840–0.854), **46.8×** | 8.47 (8.38–8.54), **46.0×** | 83.9 (82.1–85.0), **45.3×** | 916 (836–1012), **45.1×** |
| luau-codegen | 0.069 (0.068–0.069), **3.8×** | 0.701 (0.701–0.705), **3.8×** | 7.46 (7.23–7.86), **4.0×** | 77.3 (77.0–77.6), **3.8×** |
| luau-interp | 0.317 (0.315–0.323), **17.5×** | 3.20 (3.20–3.26), **17.4×** | 32.7 (32.5–33.0), **17.6×** | 333 (330–334), **16.4×** |
| web-rust | 0.025 (0.025–0.030) | 0.220 (0.215–0.220) | 2.14 (2.11–2.15) | 23.2 (23.0–23.2) |
| web-js | 0.050 (0.045–0.050), **2.0×** | 0.375 (0.375–0.380), **1.7×** | 3.76 (3.72–3.77), **1.8×** | 38.5 (38.0–38.7), **1.7×** |
| web-quickjs | 0.375 (0.370–0.385), **15.0×** | 3.73 (3.68–3.74), **17.0×** | 37.1 (36.7–37.3), **17.4×** | 370 (369–381), **16.0×** |

#### Scenario 6: structural changes (1% despawned and spawned per frame, deferred)

| path | 10,000 | 100,000 | 1,000,000 | 10,000,000 |
|---|---|---|---|---|
| rust | 0.016 (0.016–0.016) | 0.164 (0.162–0.168) | 1.68 (1.66–1.72) | 24.8 (24.4–25.3) |
| v8 | 0.028 (0.027–0.039), **1.7×** | 0.250 (0.243–0.368), **1.5×** | 2.56 (2.52–5.91), **1.5×** | 35.1 (33.1–41.5), **1.4×** |
| quickjs | 0.705 (0.692–0.849), **44.4×** | 7.06 (6.92–8.89), **43.2×** | 71.0 (69.4–77.7), **42.3×** | 725 (708–956), **29.3×** |
| luau-codegen | 0.046 (0.045–0.051), **2.9×** | 0.499 (0.496–0.881), **3.0×** | 5.93 (5.87–23.7), **3.5×** | 67.4 (65.6–76.8), **2.7×** |
| luau-interp | 0.285 (0.274–0.291), **17.9×** | 2.81 (2.77–3.17), **17.2×** | 29.5 (29.2–31.5), **17.6×** | 312 (306–336), **12.6×** |
| web-rust | 0.025 (0.020–0.025) | 0.195 (0.195–0.200) | 1.98 (1.96–2.07) | 27.0 (26.9–28.2) |
| web-js | 0.035 (0.035–0.035), **1.4×** | 0.285 (0.275–0.290), **1.5×** | 2.79 (2.73–3.03), **1.4×** | 35.4 (34.5–36.2), **1.3×** |
| web-quickjs | 0.290 (0.290–0.295), **11.6×** | 2.83 (2.77–2.87), **14.5×** | 29.5 (28.4–31.3), **14.9×** | 307 (306–371), **11.4×** |

#### Scenario 7: parallelism

The `-par` rows of scenarios 1 and 2 above (12 threads, `taskset -c 0-11`; the browser is single-threaded). Speed-up over the same path on one thread at 1M / 10M entities: Rust 4.5× / 1.4× on integrate and 6.8× / 6.3× on the frame; V8 3.5× / 2.3× and 4.8× / 6.7×; QuickJS-NG 8.0× / 10.5× and 9.2× / 10.7×.

#### Scenario 8: frame-time distribution and memory

Scenario 2 at 1M entities, 30 warm-up frames, then 300 timed frames; percentiles per run, median of 3 runs (range). Memory: natively the process's peak resident set (`VmHWM`, the World included); in the browser the engine module's linear memory (the JS heap of the worker that runs the page could not be measured from the page).

| path | p50 ms | p99 ms | max ms | memory |
|---|---|---|---|---|
| rust | 24.8 (24.7–30.5) | 26.4 (26.3–39.1) | 26.6 (26.4–40.6) | peak RSS 116 MiB |
| v8 | 44.8 (44.1–51.8) | 46.6 (46.0–60.8) | 48.2 (47.4–63.7) | peak RSS 144 MiB |
| quickjs | 2289 (2271–2305) | 2938 (2778–3051) | 3014 (2980–3120) | peak RSS 116 MiB |
| luau-codegen | 105 (104–106) | 110 (109–115) | 113 (109–123) | peak RSS 160 MiB |
| luau-interp | 652 (642–657) | 1036 (656–1056) | 1076 (661–1117) | peak RSS 160 MiB |
| rust-par | 3.45 (3.44–5.63) | 4.37 (4.28–11.4) | 5.06 (4.57–14.7) | peak RSS 116 MiB |
| v8-par | 9.38 (9.38–9.96) | 12.3 (12.2–13.2) | 12.9 (12.7–14.4) | peak RSS 212 MiB |
| quickjs-par | 267 (256–272) | 373 (285–435) | 479 (296–485) | peak RSS 120 MiB |
| web-rust | 28.2 (27.9–28.7) | 33.5 (30.3–35.1) | 38.3 (31.1–39.4) | engine memory 130 MiB |
| web-js | 45.2 (45.1–46.5) | 47.1 (47.0–53.7) | 51.7 (47.2–56.7) | engine memory 386 MiB |
| web-quickjs | 1450 (1444–1474) | 2409 (1903–2671) | 2738 (2503–2768) | engine memory 139 MiB |

Memory of the frame scenario per scale (resident set after the timed frames natively; the engine module's memory in the browser, where `web-js` includes a 256 MiB reserve the harness allocates and frees so that command buffers never grow the memory while a script holds views on it):

| path | 10,000 | 100,000 | 1,000,000 | 10,000,000 |
|---|---|---|---|---|
| rust | 5 MiB RSS | 16 MiB RSS | 121 MiB RSS | 1203 MiB RSS |
| v8 | 34 MiB RSS | 46 MiB RSS | 150 MiB RSS | 1231 MiB RSS |
| quickjs | 6 MiB RSS | 18 MiB RSS | 122 MiB RSS | 1211 MiB RSS |
| luau-codegen | 11 MiB RSS | 27 MiB RSS | 161 MiB RSS | 1466 MiB RSS |
| luau-interp | 11 MiB RSS | 27 MiB RSS | 162 MiB RSS | 1456 MiB RSS |
| rust-par | 5 MiB RSS | 17 MiB RSS | 121 MiB RSS | 1212 MiB RSS |
| v8-par | 101 MiB RSS | 115 MiB RSS | 221 MiB RSS | 1301 MiB RSS |
| quickjs-par | 9 MiB RSS | 21 MiB RSS | 127 MiB RSS | 1213 MiB RSS |
| web-rust | 3 MiB wasm | 20 MiB wasm | 130 MiB wasm | 1668 MiB wasm |
| web-js | 259 MiB wasm | 276 MiB wasm | 386 MiB wasm | 1924 MiB wasm |
| web-quickjs | 3 MiB wasm | 19 MiB wasm | 139 MiB wasm | 1669 MiB wasm |

### 10.3 Reading (derived)

- **Trusted scripts on a JIT stay at a constant 1.5–2.5× of Rust on column work, at every scale.** Integrate costs 0.72 ns per entity in Rust, 1.47 ns in V8 and 2.0 ns in the browser's JS engine from 10k to 10M entities; the 8-system frame is 1.6–2.0× from 100k on, natively and in the browser. The gap neither grows with scale nor closes: a JIT-compiled loop over typed arrays does the same memory traffic as Rust, with about twice the instructions (no SIMD, bounds checks, doubles).
- **The gap is larger where scripts pay per call, and it shrinks with scale.** Native V8 makes one external `ArrayBuffer` and typed array per term per chunk (about 0.23 µs each): with 4,096 archetypes at 10k entities (2–3 rows per chunk) that is 34× Rust, at 1M entities 2.4×. The browser path makes no per-chunk objects (one plain import call, views over the whole engine memory) and stays at 1.5–3.1×. Per-entity host calls cost more than column reads: `get` is 3.4–4.3× in V8 (a V8 function callback plus a 12-byte copy) but 1.5–1.8× in the browser (a direct wasm export returning an index into the memory view). At 10M entities random access is dominated by cache misses on every path, so every ratio shrinks (QuickJS-NG from 34× to 11×).
- **Where the engine does the work, scripts cost little.** Events and structural changes run mostly in Rust (`Commands`, `send_event`, applying spawns and despawns); V8 and the browser stay at 1.3–2.5×, Luau with native code at 2.7–4×.
- **Interpreters are a different class, at every scale.** QuickJS-NG costs 160 ns per entity natively and 95 ns in the engine's wasm (it is again faster in the browser than natively, as in §3), about 210–225× Rust on a plain column pass natively (95–110× in the browser) and 9–60× where host calls or the engine dominate; Luau's interpreter 50 ns per entity (70×), its native code 3.6 ns (5×; columns copied in and out of `buffer`s). Neither changes with scale: they are compute-bound.
- **The frame budget.** On one thread, even Rust stops fitting 16.6 ms between 100k (2.2 ms) and 1M entities (24 ms) for the 8-system frame, and so do V8 (4.0 / 45 ms), the browser's JS (4.1 / 44 ms) and Luau with native code (9.4 / 107 ms); Luau's interpreter fits 10k (6.4 ms), QuickJS-NG fits 10k only in the browser (14 ms; 23 ms natively). With 12 threads Rust (3.6 ms) and V8 with one isolate per thread (9.3 ms) fit 1M; neither fits 10M (41 / 80 ms). QuickJS-NG with 12 runtimes fits 10k (10 ms).
- **Parallel scripts scale.** One V8 isolate or QuickJS-NG runtime per worker thread gives 4.8× (V8) and 9.2× (QuickJS-NG) on the frame at 1M; at 10M the integrate pass is memory-bound and v8-par reaches 1.2× of rust-par.
- **No collector pauses in chunk systems.** The systems allocate nothing per row, so V8's p99 is 4% above its p50 (46.6 against 44.8 ms) and the browser's 4% (47.1 against 45.2); the larger p99 of QuickJS-NG (28% above p50) and Luau's interpreter (in one run of three) appeared during long runs on a shared machine and are not attributed to their collectors. Memory: one V8 isolate adds about 30 MiB to the World, twelve about 100 MiB; QuickJS-NG adds a few MiB; Luau about 40 MiB at 1M entities (the `buffer` copies of the largest chunk).
- **The Rust floor itself.** luna-ecs's integrate costs 0.72 ns per entity (§3's plain arrays: 0.19 ns); the difference is the per-row change-tick stamp of written columns, which every path pays alike.

What it means for which systems are scripts:

| System | Where it belongs |
|---|---|
| Touches up to ~100k rows per frame (gameplay rules, AI over a subset, cooldowns, triggers) | a TypeScript script module on the browser's engine or V8: at 1.5–2.5× of Rust it costs well under a millisecond |
| Touches 1M+ rows per frame, or must leave headroom at 100k+ (movement, physics integration, culling, flocking over everything) | a Rust source module (natively a shared library, on the web linked into the engine module), with `parallel` on; V8 with one isolate per thread is the fallback when the system must stay a script |
| Mostly host calls per entity (`get` on other entities, sends) | prefer Rust, or restructure the script to read columns instead of calling `get` per entity (natively 4× vs 2×) |
| Many small archetypes (under ~100 rows per chunk) | Rust, or a native V8 binding that caches column views per table instead of creating them per chunk |
| Sandboxed (`script.eval`, untrusted modules on QuickJS-NG) | only systems over at most ~10k rows per frame (about 1.6 ms natively, 1 ms in the browser at 10k for integrate) and event-driven logic; never per-frame passes over large populations |
| Luau (if chosen instead) | with native code, 3–5× of Rust: in reach of the same uses as V8 natively; its interpreter is 10–70× and in the browser it would be an interpreter in wasm (§3) |

## 11. Sources

Large-scale ECS measurements (§10): `research/scripting-bench/ecs-scale/` (build with `scripts/build.sh` and `scripts/build_web.sh`, run `scripts/run_native.py` and `scripts/run_web.py` through the build machine, print the tables with `scripts/report.py`).

Measurements: `research/scripting-bench/` (rerun with `scripts/run_all.sh` through the build machine; QuickJS-NG was rerun with `scripts/rerun.sh` after enabling `disable-assertions`, and `scripts/merge.py` replaced its rows). Primary sources are linked where they are used; the main ones:

- wasmtime 50.0.1 docs: [stability tiers](https://github.com/bytecodealliance/wasmtime/blob/v50.0.1/docs/stability-tiers.md), [interrupting wasm](https://github.com/bytecodealliance/wasmtime/blob/v50.0.1/docs/examples-interrupting-wasm.md), [Pulley](https://github.com/bytecodealliance/wasmtime/blob/v50.0.1/docs/examples-pulley.md), [minimal builds](https://github.com/bytecodealliance/wasmtime/blob/v50.0.1/docs/examples-minimal.md), [determinism](https://github.com/bytecodealliance/wasmtime/blob/v50.0.1/docs/examples-deterministic-wasm-execution.md).
- wasmi 2.0.0: [README](https://github.com/wasmi-labs/wasmi/blob/v2.0.0/README.md), [CHANGELOG](https://github.com/wasmi-labs/wasmi/blob/v2.0.0/CHANGELOG.md), [v2.0 post](https://wasmi-labs.github.io/blog/posts/wasmi-v2.0/), `build.rs` (tail-call dispatch on wasm32 only with the `tail-call` target feature).
- Wasmer 7.5.0 [CHANGELOG](https://github.com/wasmerio/wasmer/blob/v7.5.0/CHANGELOG.md).
- Luau: [performance](https://luau.org/performance), [sandbox](https://luau.org/sandbox), [library (`buffer`)](https://luau.org/library), [releases](https://github.com/luau-lang/luau/releases).
- Lua: [versions](https://www.lua.org/versions.html), [about](https://www.lua.org/about.html); LuaJIT [install](https://luajit.org/install.html), [extensions](https://luajit.org/extensions.html); mlua [wasm32](https://github.com/mlua-rs/mlua/blob/main/docs/wasm32.md).
- QuickJS-NG [SECURITY.md](https://github.com/quickjs-ng/quickjs/blob/master/SECURITY.md), [quickjs.h](https://github.com/quickjs-ng/quickjs/blob/master/quickjs.h); rquickjs [README](https://github.com/DelSkayn/rquickjs/blob/master/README.md); Boa [v0.22](https://github.com/boa-dev/boa/releases/tag/v0.22); rusty_v8 [README @v152.2.0](https://github.com/denoland/rusty_v8/blob/v152.2.0/README.md); V8 [jitless](https://v8.dev/blog/jitless).
- Rhai [README](https://github.com/rhaiscript/rhai) (Grain), Rune [repository](https://github.com/rune-rs/rune), Koto [repository](https://github.com/koto-lang/koto).
- Platform policy: [App Review Guidelines](https://developer.apple.com/app-store/review/guidelines/), [`allow-jit`](https://developer.apple.com/documentation/bundleresources/entitlements/com.apple.security.cs.allow-jit), [alternative browser engines (EU)](https://developer.apple.com/support/alternative-browser-engines/), [Google Play device and network abuse](https://support.google.com/googleplay/android-developer/answer/9888379).
- LLM evidence: [MultiPL-E](https://arxiv.org/abs/2208.08227), [StarCoder2 Table 10](https://arxiv.org/html/2402.19173), [MultiPL-T](https://arxiv.org/abs/2308.09895), [McEval](https://arxiv.org/html/2406.07436v1), [type-constrained generation](https://arxiv.org/abs/2504.09246), [Octoverse 2025](https://github.blog/news-insights/octoverse/octoverse-a-new-developer-joins-github-every-second-as-ai-leads-typescript-to-1/), [Stack Overflow survey 2025](https://survey.stackoverflow.co/2025/technology).
- Not-measured toolchains: [AssemblyScript](https://www.assemblyscript.org/concepts.html), [MoonBit FFI](https://docs.moonbitlang.com/en/latest/language/ffi.html), [Kotlin/Wasm](https://kotlinlang.org/docs/wasm-overview.html), [Mun releases](https://github.com/mun-lang/mun/releases), [Wren releases](https://github.com/wren-lang/wren/releases).
