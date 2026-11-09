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

## 10. Sources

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
