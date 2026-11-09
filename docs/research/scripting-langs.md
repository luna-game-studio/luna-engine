# Compiled scripting languages for luna

Question: is there a lean, very fast, natively compiled (or JIT-compiled) language that luna should adopt beside or instead of TypeScript for scripts? Natively it would be a shared library the engine loads; on the web it would compile to JS or wasm and talk to the engine's wasm through a bridge; ideally it would translate into Rust and be embedded. Follows the [scripting research](scripting.md) (RES), the [scripting design](../design/scripting.md) (DES), ADR 0023 and ADR 0024.

Notes: researched 2026-11-09. Every number in §4 and §5 was measured with the harness in `research/scripting-langs/` (§3) on the build machine. Facts about toolchains come from primary sources, linked inline; "unconfirmed" marks a claim without one, "derived" a conclusion drawn from cited facts or measurements. Translating QuickJS bytecode or a typed TypeScript subset into Rust is explored separately in `research/scripting-aot/` and is not repeated here.

---

## TL;DR

- **Recommendation: adopt no second script language.** TypeScript stays the one script language; compiled speed stays Rust's job (shared libraries natively, linked source modules on the web); scripts that outgrow TypeScript graduate by translating their typed subset to Rust (`research/scripting-aot/`), which the statically analysable script API already allows. If runtime-loaded compiled code in the browser ever becomes a requirement, AssemblyScript sharing the engine's memory is the candidate (§8).
- **Every compiled candidate runs at Rust's speed and none beyond.** Natively, Nim, V, Haxe through HashLink's C output and MoonBit (linked with LTO) run the large-scale ECS scenarios on real luna-ecs within 0.9–1.2× of Rust, 1.4–4.3× faster than TypeScript on V8 (1M entities, 8-system frame: 25–30 ms against 45 ms; `get` per row: 11 against 36.5 ms). In Chrome, AssemblyScript, MoonBit and Rust modules that share the engine's memory run within 0.9–1.3× of Rust compiled into the engine and 1.3–2.5× faster than JavaScript on views (frame 28–36 against 47 ms).
- **What decides is how a language reaches memory and how it reaches the web, not speed.** MoonBit without LTO is 2–16× slower (a C call per column access). On the web, copying chunks into a module's own memory (6 ms per frame at 1M) wipes out the gain, so only a module that shares the engine's memory is worth having, and that module is trusted code. Nim, V and HL/C have no web path without a C toolchain with a wasm libc; AssemblyScript has no native path without a wasm engine, which ADR 0024 removed.
- **The C ABI is cheap for all** (2.3 ns host to script, 1.1–1.5 ns back); reload is clean for Rust, Nim, V and MoonBit and leaks about 580 KB per load for HashLink. None of the candidates has a published LLM evaluation.

---

## 1. What luna asks of a compiled script language

From DES §0–§2, §5.4, §5.10, ADR 0023 and ADR 0024:

- **Per-frame work is chunk callbacks over POD columns.** The host hands a callback a row count and one pointer per term column; the callback reads and writes `f32`/`u32` fields in place, calls host functions (`get(entity, C)`, `send(event)`) and returns. A language must reach those columns without marshalling.
- **Native.** A native module is a shared library speaking the C ABI (ADR 0024), loaded, unloaded and reloaded at run time.
- **Web.** No library loading and no wasm hot modules (ADR 0024): code is either compiled into the engine's wasm build from source (Rust crates today) or loaded as a script. A compiled language on the web therefore runs as a separate wasm or JS unit beside the engine module, connected through JS.
- **Trust.** Native and linked modules and trusted scripts are trusted code; sandboxed scripts and `script.eval` run on QuickJS-NG with fuel, memory and stack limits (DES §4.4). A compiled language either is trusted code or needs its own sandbox, which ADR 0023 declined ("a second compiled sandbox beside the scripting one would double the surface to keep secure").
- **Agents.** LLMs write the scripts too (R12.4); familiarity counts.

## 2. Candidates

The seven named candidates, plus the extras that came closest. "Measured" columns refer to §4 and §5; everything else is from the sources in the per-language notes below.

| | Nim | Haxe (HashLink HL/C; JS) | MoonBit | Lobster | V | AssemblyScript | Zig / Odin |
|---|---|---|---|---|---|---|---|
| Version used | 2.4.0 | 4.3.7 + HashLink `9033670` | moonc 0.10.20 | 2026.8 (not built) | 0.5.2 | 0.28.20 | not installed |
| Lean: toolchain on disk / script artifact | 188 MB / `.so` 49 KB | 43 MB + 2.2 MB / `.so` 397 KB + `libhl.so`; JS 6.2 KB | 384 MB / `.so` 209 KB; wasm 5.3 KB | 20 MB | 115 MB / `.so` 489 KB | 102 MB (npm, Binaryen) / wasm 1.8–2.0 KB | – |
| Memory model | ORC (RC + cycle collector, default) or ARC; no tracing GC | HashLink GC (hxcpp: conservative stop-the-world); JS GC | RC (C, wasm), host GC (wasm-gc, JS) | compile-time RC, cycles leak | Boehm GC by default, `-gc none` manual, autofree "WIP" | `stub` (never frees), `minimal`, `incremental` GC | manual |
| POD columns in place | `ptr UncheckedArray[float32]` | `hl.Bytes.getF32`; JS: typed arrays over engine memory | no pointer type: a C stub per access natively, inline `f32.load` on wasm | no pointers; 64-bit numbers only | `unsafe { &f32 }` indexing | `load<f32>` / `store<f32>` | raw pointers |
| C ABI export | `{.exportc, dynlib, cdecl.}`, `--app:lib`; host calls `NimMain` | none: C glue calls the generated functions and starts the runtime | `#export_name`, but native output is a static archive; `.so` linked by hand | none (Lobster is the host) | `@[export]`, `-shared` | none (wasm only) | `export fn` / `@export` |
| Call cost across the C ABI (measured) | plain C call | plain C call | plain C call (+1 per column access without LTO) | – | plain C call | – (wasm) | plain C call |
| Hot reload of the `.so` (measured, 50 reloads) | clean | leaks ~580 KB and costs 0.39 ms per load | clean | – | clean with `-gc none`; `@[live]` broken | re-instantiate | not measured |
| Web path | JS backend (no `ptr`); wasm only through a C wasm toolchain (emscripten, wasi-sdk) | **JS backend, in place** (measured) | **wasm, imports the engine memory** (measured); JS; wasm-gc | emscripten build of the whole runtime | `-b js`, `-b wasm` (incomplete), emscripten | **wasm, imports the engine memory** (measured) | wasm32 |
| Sandbox | none (`ptr`, `cast`, `emit` always available) | none | no pointers in the language; no fuel | memory-safe language, no fuel | none | wasm isolation if it does not share the engine's memory; fuel only by instrumentation | none |
| Tooling | official LSP, gdb | official LSP | official LSP (VS Code) | LSP under node | v-analyzer | TypeScript language service | zls / ols (community) |
| LLM evidence | none published | none published | none published | none | none published | indirect (TypeScript) | Zig 2.1% in SO 2025 |
| Licence | MIT | compiler GPL-2.0, std MIT, HashLink MIT | compiler: MoonBit Public Source License (not OSI); core, runtime Apache-2.0 | Apache-2.0 | MIT | Apache-2.0 | MIT / zlib |
| Maintenance | active, patch releases every 2–4 months | last stable May 2025; 5.0 in preview since Jul 2025 | weekly, pre-1.0, breaking changes in nearly every release | one author | minor releases every ~4 months | monthly patches, community-run | active |

Extras (sources only): **reflaxe.rust** compiles Haxe to Rust source, the only real compile-to-Rust language found, but it is GPL-3.0, one maintainer, pre-1.0, and maps class references to `Arc` plus a lock. **D `-betterC`** (no GC, `extern(C)`, a compiler-checked `@safe` subset, the only extra in MultiPL-E) is the pragmatic outsider. **Koka** (Perceus RC; C, wasm, JS) has no plain C-ABI export. **Lean 4** is a proof assistant first. **Roc** is pre-0.1 and being rewritten; **Mun**, **Nelua**, **Vale** and **Cyber** are stale; **Windjammer**, **RustScript** and the other compile-to-Rust projects are a few stars each.

### Per-language notes

- **Nim.** The cleanest native fit: the generated C is ordinary C, ARC needs no runtime thread, the `.so` is 49 KB, and `--app:lib` plus `NimMain` is the documented embedding. Two dlclose caveats are on record: [#18271](https://github.com/nim-lang/Nim/issues/18271) (open: `echo`'s lock is not released on unload) and libraries do not run global destructors unless the host calls `NimDestroyGlobals` ([backends.md](https://github.com/nim-lang/Nim/blob/devel/doc/backends.md)). Threads default on since 2.0; ARC/ORC references must not cross threads ([mm.md](https://github.com/nim-lang/Nim/blob/devel/doc/mm.md)), which matches one runtime per worker (DES §7.3). The web is the gap: the JS backend has no `ptr`, so a column would go through `{.importjs.}` typed arrays (a second source), and wasm needs emscripten or a wasm libc ([config/nim.cfg](https://github.com/nim-lang/Nim/blob/devel/config/nim.cfg)).
- **Haxe.** One source compiles to HashLink C natively and to JavaScript in the browser (done here with two small `#if` blocks for column access), which is the closest any candidate comes to "native compiled plus JS on the web". The cost is the runtime: HL/C output carries Haxe's standard library and HashLink's GC; Haxe has no export attribute, so a C file starts the runtime the way HL/C's `main` does and forwards the exports (`langs/haxe/glue.c`); and each reload re-initialises a runtime that is never freed. hxcpp is heavier still (conservative stop-the-world GC, every foreign thread must attach, [ThreadsAndStacks.md](https://github.com/HaxeFoundation/hxcpp/blob/master/docs/ThreadsAndStacks.md)). Haxe 4.3.7's `-hl` build also runs `haxelib`, which needs Neko; the C was generated before it failed, so Neko was not installed.
- **MoonBit.** The best web story of the named languages (`import-memory`, `heap-start-address`, `export-memory-name`, inline wasm, [package.md](https://github.com/moonbitlang/moonbit-docs/blob/main/next/toolchain/moon/package.md)) and RC natively. But the language has no pointer type, so natively every column access is an `extern "C"` stub; `moon` compiles stubs as their own object, so each access is a call through the PLT unless the `.so` is built with LTO and `-fno-semantic-interposition` (both measured). The native backend only produces a static archive ([ffi.md](https://github.com/moonbitlang/moonbit-docs/blob/main/next/language/ffi.md)); the `.so` here links moon's C output with `runtime.c`, `env.c`, `utf.c`, `libmoonbitrun.o` (mimalloc) and a one-line `moonbit_panic` (the runtime's own needs libbacktrace). Idiomatic `FixedArray` indexing is bounds-checked in the inner loop. The compiler licence is source-available, not open source ([LICENSE.TXT](https://github.com/moonbitlang/moonbit-compiler/blob/main/LICENSE.TXT)), and 1.0, announced for Q3 2026, has not shipped ([updates](https://www.moonbitlang.com/updates)).
- **Lobster.** "Designed as a stand-alone language first, rather than a plug-in scripting system"; embedding means rebuilding it with your own `main.cpp`, it has no pointer type, and `int`/`float` are 64-bit ([implementation.md](https://github.com/aardappel/lobster/blob/master/docs/source/implementation.md), [language_reference.md](https://github.com/aardappel/lobster/blob/master/docs/source/language_reference.md)). The release archive has the compiler binary and docs only, no headers or runtime library.
- **V.** Builds and runs here with `-gc none -enable-globals`, at C speed. The default memory model is Boehm GC, autofree is "still WIP… please avoid using it", and `@[live]` reloading "currently has no effect" ([docs.md](https://github.com/vlang/v/blob/master/doc/docs.md), [#30198](https://github.com/vlang/v/issues/30198)). The `.so` is 489 KB even with `-gc none`.
- **AssemblyScript.** TypeScript syntax compiled straight to wasm with `load<T>`/`store<T>` on linear memory, a 2 KB module and no runtime with `--runtime stub`; `--importMemory --memoryBase` place it inside the engine's memory ([cli/options.json](https://github.com/AssemblyScript/assemblyscript/blob/main/cli/options.json)). It has no native output at all: natively it needs a wasm engine, which ADR 0024 removed, or WABT's `wasm2c` ([README](https://github.com/WebAssembly/wabt/blob/main/wasm2c/README.md)).
- **Zig and Odin.** Both export a C ABI and target wasm32 ([Zig langref](https://ziglang.org/documentation/0.17.1/), [Odin build settings](https://github.com/odin-lang/Odin/blob/master/src/build_settings.cpp)), and both would run at C speed. They are systems languages: allocators and lifetimes are the script author's job, pointer casts are ordinary language, there is no safe subset to check. They add nothing a Rust module does not already give, so they were not installed.

## 3. Method

### 3.1 Harness

`research/scripting-langs/` is a standalone cargo workspace outside the engine workspace:

- `host/` holds the worlds, the scenarios, the Rust systems, the host functions, the timing and the check. It is the large-scale ECS harness of the scripting research (`research/scripting-bench/ecs-scale/host`, on its own branch) copied with the same scenario definitions, on real `crates/luna-ecs`: entities in archetype tables, one dynamic query per script system run with `for_each_chunk_raw`, one call per chunk with a pointer per term column.
- `native/` is the host binary. It `dlopen`s a script library, hands it a host table through `luna_init`, and calls `luna_chunk(sys, n, c0, c1, c2)` once per chunk. Host functions are function pointers in that table: `get(lo, hi) -> const float*` (an entity's `Pos`, or null), `send(lo, hi, amount)`, and `add(a, b)` for the call-cost probe. This is the shape of a native luna module (a host table at load, C entry points).
- `rust-script/` is the same systems written in Rust behind the same C ABI: Rust as its own shared library, the like-for-like floor for the other languages.
- `langs/<lang>/` holds each language's port of the eleven systems, written as an ordinary user of the language would: plain loops over the columns, the host table or imports for host calls, no intrinsics.
- `web/` is the engine side in the browser: a wasm-bindgen module holding luna-ecs and the World (as luna's web build does), whose script systems call the plain numeric import `js_chunk` once per chunk; `web/www/worker.js` routes that call to the path under test (§3.4).
- `scripts/` installs the toolchains (`install.sh`), builds (`build.sh`, `build_web.sh`), runs (`run_native.py`, `run_web.py`, or `run_all.sh` for everything) and reports (`report.py`).

Every run is checked against the Rust systems: the harness runs the Rust systems for the same number of frames on a fresh World and compares sums over every component and the systems' results (relative error below 1e-4). Every native and browser run in §4 and §5 passed.

### 3.2 Scenarios

From the large-scale ECS run, at 100k and 1M entities:

| Scenario | What a frame does |
|---|---|
| `integrate` | `pos += vel * dt` over two POD columns (`Pos`, `Vel`: 3 × `f32`) |
| `frame` | eight systems over six components: steering toward a target entity (10% of entities, through `get`), flocking toward the nearest of 8 anchors (8 `get`s per chunk), integrate, bounds, a culling flag, health regeneration, cooldowns, and a count (a result returned to the host) |
| `random10`, `random100` | 10% or 100% of entities follow an entity reference and add that entity's `Pos` to their own `Acc` through a host `get` per row |
| `events1`, `events10` | 1% or 10% of entities send a `Hit` event through a host call; a second system reads all of them as one chunk of 16-byte records |

Natively each configuration ran 3 times as separate processes pinned with `taskset -c 0-11`, each with 3 warm-up frames and then frames until 2 s have passed (at least 5, at most 200). A cell is the median of the three runs' median frame times, with the range of the three in parentheses. In the browser the same, one page load per run.

### 3.3 Paths

| Path | What runs |
|---|---|
| `rust` | the Rust systems compiled into the host, over luna-ecs's typed queries (`for_each_chunk`): the large-scale run's floor |
| `rust-so` | the Rust systems behind the script C ABI, as their own `cdylib` (fat LTO, `codegen-units = 1`) |
| `nim` | Nim 2.4.0, `--app:lib --mm:arc -d:danger --opt:speed --threads:off`, gcc 16.2 `-O3` |
| `v` | V 0.5.2, `-prod -shared -gc none -enable-globals -cc gcc` |
| `haxe-hlc` | Haxe 4.3.7 to C through HashLink HL/C, gcc `-O3`, linked against `libhl.so` |
| `moonbit` | MoonBit (moonc 0.10.20), `moon build --target native --release`, linked into a `.so` from the generated C, the C stubs and the runtime, gcc `-O3` |
| `moonbit-lto` | the same with `-flto -fno-semantic-interposition`, so the column-access stubs can be inlined |
| `v8` (reference) | TypeScript on V8 from the large-scale ECS run: the same harness, scenarios and machine |

All C compilers ran at the default x86-64 baseline, as Rust does. In the browser:

| Path | What runs |
|---|---|
| `web-rust` | the Rust systems inside the engine module (the web floor, and the path of linked source modules) |
| `web-js` | the large-scale run's JavaScript systems on typed-array views over the engine module's memory (the TypeScript path of DES §6.4) |
| `web-haxe-js` | the Haxe systems compiled to JavaScript (`-D analyzer-optimize`), on the same views |
| `web-<lang>-shared` | the language's wasm module importing the engine module's memory and working on the columns in place |
| `web-<lang>-copy` | the same module with its own memory; the bridge copies each chunk's columns in and the written ones back |

with `<lang>` one of `rust` (the `rust-script` crate for `wasm32-unknown-unknown`), `as` (AssemblyScript `-O3 --runtime stub --noAssert`) and `moonbit` (`--target wasm`, linear memory). Nim, V and HL/C reach wasm only through a C toolchain with a wasm libc, which the build machine does not have and which was outside the approved installs (§7); the browser shortlist is therefore AssemblyScript, MoonBit and Haxe's JS backend, with Rust as a separate module as the control.

### 3.4 The web bridge

- **Engine to script.** The engine module calls `js_chunk(sys, n, p0, p1, p2)`, a numeric `#[wasm_bindgen]` import (DES §6.4); its JavaScript forwards to the script's export. One JS hop per chunk.
- **Script to engine.** The script imports the engine module's raw wasm exports (`host_get_addr`, `host_send`, `host_add`) directly, so these calls go wasm to wasm with no JS in between.
- **Shared memory.** The script module imports the engine's `WebAssembly.Memory`. Its static data and stack must not collide with the engine's heap, so the worker grows the engine's memory to 48 MiB right after instantiation, before the engine allocates, and the script is linked with its data at 32 MiB (`--memoryBase` for AssemblyScript, `heap-start-address` for MoonBit, `--global-base` with `--no-stack-first` for Rust). Rust's allocator only uses pages it grows itself, so the engine never hands out that region. The script then reads the columns where luna-ecs keeps them; `get` returns the entity's address in the same memory.
- **Copied memory.** The script keeps its own memory. Per chunk the bridge copies every term column into pages it grew at the end of the script's memory (which the script never allocates from), calls the script, and copies the written columns back; `get` copies the 12 bytes of the entity's `Pos` into a slot there. Copy time is measured around the copies in each chunk and reported per frame.
- **Calls.** `calls` measures 1,000,000 engine-to-script calls (`bench_echo`, through `js_echo`) and 1,000,000 script-to-engine calls (`luna_calls`, through the imported `host_add`), median of 7, in ns per call.

### 3.5 Machine and toolchains

The build machine (AMD Ryzen 9 9950X, Linux 6.18, rustc 1.99.1, gcc 16.2.1, clang 23.1.4, Node 26.12.1), reached only through the session's `slot.sh`. The browser is Chrome for Testing as installed there by `agent-browser` (its user agent reports Chrome 157), headed, on a cross-origin isolated page (5 µs timer resolution).

The toolchains were installed by `scripts/install.sh`, each under `$HOME/tools/<name>-<version>/` of the build machine's isolated home (`/var/tmp/luna-remote/home`), from official release archives or the language's own channel, with downloads cached in `$HOME/.cache/langs-dl`:

| Tool | Version | From | Installed at |
|---|---|---|---|
| Nim | 2.4.0 | <https://nim-lang.org/download/nim-2.4.0-linux_x64.tar.xz> (sha256 `23c1c83d9031c498a2b3ad0bce153b8905710d04eb5922cf8ebd8f9d12125743`, checked) | `$HOME/tools/nim-2.4.0` |
| V | 0.5.2 | <https://github.com/vlang/v/releases/download/0.5.2/v_linux.zip> | `$HOME/tools/v-0.5.2` (`VMODULES` inside it, `VCACHE` in `$HOME/.cache/vcache`) |
| Haxe | 4.3.7 | <https://github.com/HaxeFoundation/haxe/releases/download/4.3.7/haxe-4.3.7-linux64.tar.gz> | `$HOME/tools/haxe-4.3.7` |
| HashLink | `9033670` (the rolling `latest` release; 1.16 ships Windows binaries only) | <https://github.com/HaxeFoundation/hashlink/releases/download/latest/hashlink-9033670-linux-amd64.tar.gz> | `$HOME/tools/hashlink-9033670` |
| MoonBit | moonc v0.10.20+65efd5b93, moon 0.1.20261104 | <https://cli.moonbitlang.com/binaries/0.10.20%2B65efd5b93/moonbit-linux-x86_64.tar.gz> and <https://cli.moonbitlang.com/cores/core-0.10.20%2B65efd5b93.tar.gz>, unpacked and bundled as the official installer does, without its shell-profile edits | `$HOME/tools/moonbit-0.10.20+65efd5b93` |
| Lobster | 2026.8 | <https://github.com/aardappel/lobster/releases/download/v2026.8/lobster_linux_release.zip> | `$HOME/tools/lobster-2026.8` (inspected, not used: §7) |
| AssemblyScript | 0.28.20 | npm `assemblyscript@0.28.20`, `npm install --prefix`, cache in `$HOME/.cache/npm` | `$HOME/tools/assemblyscript-0.28.20` |

## 4. Native results

Milliseconds per frame, median of three runs (range of the three run medians). Under each time: the ratio to `rust` (×R, the Rust systems in the host over typed queries) and to TypeScript on V8 (×V8) from the large-scale ECS run. Every run matched the Rust systems.

### 4.1 1M entities

| Path | integrate 1M | frame 1M | random10 1M | random100 1M | events1 1M | events10 1M |
|---|---|---|---|---|---|---|
| rust | 0.735 (0.725–0.748)<br>0.50× V8 | 25.3 (25.3–25.4)<br>0.57× V8 | 0.759 (0.747–0.856)<br>0.23× V8 | 11.2 (11.1–45.1)<br>0.31× V8 | 1.2 (1.2–1.35)<br>0.70× V8 | 1.91 (1.9–1.91)<br>0.44× V8 |
| rust-so | 0.348 (0.337–0.356)<br>0.47× R<br>0.24× V8 | 29.2 (28.1–29.6)<br>1.15× R<br>0.65× V8 | 0.673 (0.672–0.762)<br>0.89× R<br>0.21× V8 | 15 (10.1–33.1)<br>1.34× R<br>0.41× V8 | 1.21 (1.2–1.26)<br>1.01× R<br>0.70× V8 | 1.99 (1.98–2)<br>1.04× R<br>0.46× V8 |
| nim | 0.356 (0.351–0.357)<br>0.48× R<br>0.24× V8 | 29.2 (28.1–29.7)<br>1.15× R<br>0.65× V8 | 0.754 (0.696–0.758)<br>0.99× R<br>0.23× V8 | 10.6 (9.77–23.1)<br>0.94× R<br>0.29× V8 | 1.22 (1.21–1.37)<br>1.02× R<br>0.71× V8 | 1.98 (1.98–1.99)<br>1.04× R<br>0.46× V8 |
| v | 0.343 (0.343–0.353)<br>0.47× R<br>0.23× V8 | 30.2 (28.8–30.9)<br>1.19× R<br>0.67× V8 | 0.766 (0.765–0.839)<br>1.01× R<br>0.24× V8 | 11.2 (10.8–24.7)<br>0.99× R<br>0.31× V8 | 1.31 (1.3–1.4)<br>1.09× R<br>0.76× V8 | 1.99 (1.99–2)<br>1.04× R<br>0.46× V8 |
| haxe-hlc | 0.75 (0.747–0.783)<br>1.02× R<br>0.51× V8 | 24.9 (24.1–25)<br>0.98× R<br>0.56× V8 | 0.775 (0.741–0.858)<br>1.02× R<br>0.24× V8 | 11.5 (9.68–12)<br>1.02× R<br>0.31× V8 | 1.32 (1.3–1.68)<br>1.10× R<br>0.77× V8 | 2 (1.99–2.17)<br>1.04× R<br>0.46× V8 |
| moonbit | 8.53 (8.5–10.7)<br>11.61× R<br>5.78× V8 | 51.5 (50.3–53)<br>2.03× R<br>1.15× V8 | 2.21 (2.12–2.22)<br>2.91× R<br>0.68× V8 | 25.5 (23–26.8)<br>2.26× R<br>0.70× V8 | 1.4 (1.39–1.42)<br>1.17× R<br>0.81× V8 | 2.53 (2.5–2.55)<br>1.32× R<br>0.59× V8 |
| moonbit-lto | 0.355 (0.334–0.367)<br>0.48× R<br>0.24× V8 | 25.3 (24–25.7)<br>1.00× R<br>0.57× V8 | 0.784 (0.741–0.834)<br>1.03× R<br>0.24× V8 | 11 (9.2–11.9)<br>0.98× R<br>0.30× V8 | 1.21 (1.2–1.22)<br>1.01× R<br>0.70× V8 | 1.99 (1.99–2.02)<br>1.04× R<br>0.46× V8 |

### 4.2 100k entities

| Path | integrate 100k | frame 100k | random10 100k | random100 100k | events1 100k | events10 100k |
|---|---|---|---|---|---|---|
| rust | 0.0726 (0.0721–0.0729)<br>0.50× V8 | 2.31 (2.31–2.34)<br>0.58× V8 | 0.0654 (0.0651–0.0686)<br>0.25× V8 | 0.814 (0.804–0.866)<br>0.28× V8 | 0.119 (0.119–0.137)<br>0.69× V8 | 0.188 (0.188–0.191)<br>0.44× V8 |
| rust-so | 0.0328 (0.0327–0.0329)<br>0.45× R<br>0.23× V8 | 2.68 (2.68–2.69)<br>1.16× R<br>0.67× V8 | 0.0616 (0.0596–0.0758)<br>0.94× R<br>0.24× V8 | 0.75 (0.732–1.55)<br>0.92× R<br>0.26× V8 | 0.12 (0.119–0.122)<br>1.00× R<br>0.69× V8 | 0.198 (0.198–0.199)<br>1.05× R<br>0.46× V8 |
| nim | 0.0337 (0.0326–0.0339)<br>0.46× R<br>0.23× V8 | 2.65 (2.63–2.66)<br>1.14× R<br>0.66× V8 | 0.0602 (0.0595–0.0622)<br>0.92× R<br>0.23× V8 | 0.744 (0.735–0.967)<br>0.91× R<br>0.26× V8 | 0.131 (0.12–0.132)<br>1.10× R<br>0.75× V8 | 0.199 (0.196–0.199)<br>1.06× R<br>0.46× V8 |
| v | 0.0336 (0.0326–0.0342)<br>0.46× R<br>0.23× V8 | 2.73 (2.7–2.74)<br>1.18× R<br>0.68× V8 | 0.06 (0.0588–0.0612)<br>0.92× R<br>0.23× V8 | 0.738 (0.736–0.814)<br>0.91× R<br>0.26× V8 | 0.13 (0.128–0.139)<br>1.09× R<br>0.75× V8 | 0.196 (0.196–0.197)<br>1.04× R<br>0.46× V8 |
| haxe-hlc | 0.0743 (0.0738–0.0745)<br>1.02× R<br>0.51× V8 | 2.35 (2.32–2.36)<br>1.02× R<br>0.59× V8 | 0.0637 (0.0634–0.0648)<br>0.97× R<br>0.25× V8 | 0.844 (0.838–0.849)<br>1.04× R<br>0.29× V8 | 0.134 (0.13–0.145)<br>1.12× R<br>0.77× V8 | 0.197 (0.196–0.198)<br>1.05× R<br>0.46× V8 |
| moonbit | 1.18 (0.854–1.18)<br>16.20× R<br>8.10× V8 | 4.75 (4.68–4.86)<br>2.05× R<br>1.18× V8 | 0.182 (0.175–0.202)<br>2.79× R<br>0.71× V8 | 1.94 (1.93–2.1)<br>2.39× R<br>0.68× V8 | 0.18 (0.176–0.196)<br>1.51× R<br>1.03× V8 | 0.252 (0.25–0.261)<br>1.34× R<br>0.59× V8 |
| moonbit-lto | 0.0346 (0.0333–0.0346)<br>0.48× R<br>0.24× V8 | 2.25 (2.22–2.27)<br>0.97× R<br>0.56× V8 | 0.0643 (0.0616–0.112)<br>0.98× R<br>0.25× V8 | 0.747 (0.743–0.753)<br>0.92× R<br>0.26× V8 | 0.12 (0.12–0.12)<br>1.01× R<br>0.69× V8 | 0.199 (0.198–0.203)<br>1.06× R<br>0.46× V8 |

The reference rows, from the large-scale ECS run's records (same harness, scenarios and machine; `research/scripting-bench/ecs-scale/` on its branch):

| Path | integrate 1M | frame 1M | random10 1M | random100 1M | events1 1M | events10 1M |
|---|---|---|---|---|---|---|
| rust (that run) | 0.716 | 24.2 | 0.762 | 9.62 | 1.16 | 1.85 |
| TypeScript on V8 | 1.47 | 44.7 | 3.25 | 36.5 | 1.72 | 4.31 |
| Luau, native code | 3.64 | 107 | 6.01 | 71.9 | 3.84 | 7.46 |
| QuickJS-NG | 160 | 2286 | 25.7 | 261 | 69.6 | 83.9 |

### 4.3 Calls and reload

Call cost: 10,000,000 host-to-script calls of `luna_echo` and 10,000,000 script-to-host calls of the table's `add` from inside `luna_calls`, median of 7, ns per call. Reload: 50 times, copy the library to a new file, `dlopen` it, call `luna_init`, run one 10k-entity `integrate` frame, `dlclose` it; median load and unload times, how many copies were still mapped after `dlclose`, and resident memory growth over the 50 reloads. Three runs each.

| Path | calls.echo_ns | calls.host_call_ns | reload.load_ms | reload.unload_ms | reload.still_mapped | reload.rss_growth_kib |
|---|---|---|---|---|---|---|
| rust-so | 2.29 (2.28–2.29) | 1.29 (0.933–1.29) | 0.0113 (0.0101–0.0152) | 0.0031 (0.0028–0.0043) | 0 (0–0) | 64 (64–192) |
| nim | 2.29 (2.29–2.29) | 1.11 (1.11–1.27) | 0.0203 (0.0201–0.0204) | 0.0063 (0.006–0.0067) | 0 (0–0) | 64 (64–64) |
| v | 2.28 (2.28–2.3) | 1.29 (1.29–1.3) | 0.0257 (0.0257–0.026) | 0.0076 (0.0073–0.0077) | 0 (0–0) | 160 (160–224) |
| haxe-hlc | 2.35 (2.35–2.38) | 1.11 (1.11–1.18) | 0.387 (0.318–0.394) | 0.0225 (0.018–0.0246) | 0 (0–0) | 28876 (28796–28944) |
| moonbit | 2.33 (2.28–2.34) | 1.43 (1.29–1.68) | 0.0316 (0.0262–0.0375) | 0.0102 (0.008–0.012) | 0 (0–0) | 64 (64–64) |
| moonbit-lto | 2.31 (2.28–2.34) | 1.52 (1.48–1.52) | 0.0275 (0.0257–0.0276) | 0.0085 (0.0082–0.0087) | 0 (0–0) | 64 (64–64) |

### 4.4 What the native numbers say (derived)

- **Every compiled language lands on Rust.** Nim, V, HL/C and MoonBit with LTO run every scenario within 0.9–1.2× of the Rust systems and of Rust behind the same C ABI (`rust-so`). The time goes where Rust's goes: memory traffic and the host's `get`; the language adds nothing measurable once its column access compiles to a load.
- **Against TypeScript on V8 they are 1.4–4.3× faster:** 1.5× on the 8-system frame (29 against 45 ms at 1M), 2× on `integrate` with typed Rust and 4× with flat loops (0.35 against 1.47 ms), 3–4× on `random` (host calls per row: 11 against 36.5 ms at 1M), 1.4–2.2× on events. `random100` at 1M is bound by cache misses and varies up to 4× between runs of the same path (see the ranges); its medians are the least reliable cells.
- **The ×R below 1 on `integrate` is vectorization, not language.** The script ports loop over the column as one flat `f32` array, which gcc and LLVM vectorize; the large-scale run's Rust system iterates `&mut Pos` structs and does not get vectorized. `rust-so` (the same flat loop in Rust) is as fast as Nim and V. HL/C does not vectorize its `hl.Bytes` accesses and sits at the typed Rust speed.
- **How a language reaches memory decides everything.** MoonBit as `moon` builds it is 2–16× slower than the others, because every column access is a call to a C stub through the PLT: the stubs live in their own object and a `-fPIC` library may not inline an interposable function. Linking with `-flto -fno-semantic-interposition` removes that and MoonBit joins the others. A language with a pointer type (Nim, V, Rust) never has this problem; one without (MoonBit, Lobster) depends on the embedder's build flags.
- **The C ABI costs the same for all:** 2.3 ns host-to-script and 1.1–1.5 ns script-to-host, against 29 ns and 11 ns for V8 in the scripting research's microbenchmarks (RES §3.1).
- **Reload.** Rust, Nim, MoonBit and V (`-gc none`) unload cleanly: no copy stays mapped, 64–224 KiB of growth over 50 reloads, 10–30 µs per load. HL/C does not: each load starts a new HashLink runtime (GC, type tables) that `dlclose` leaves behind, 0.39 ms and about 580 KB per reload. Nim's open unload issue (#18271) did not show, since the systems never `echo`.

## 5. Web results

Chrome 157 (§3.5), headed, the systems run in a module worker. Milliseconds per frame, median of three page loads (range); under each time the ratio to `web-rust` (×R, Rust inside the engine module) and to `web-js` (×JS, the TypeScript path: JavaScript on views of the engine's memory). Every run matched the Rust systems.

### 5.1 1M entities

| Path | integrate 1M | frame 1M | random10 1M | random100 1M | events1 1M | events10 1M |
|---|---|---|---|---|---|---|
| web-rust | 0.865 (0.855–0.92)<br>0.44× JS | 27.7 (25.7–29.2)<br>0.60× JS | 1.21 (1.17–1.33)<br>0.65× JS | 34.3 (19.4–35.5)<br>1.30× JS | 1.29 (1.27–1.34)<br>0.69× JS | 2.11 (2.08–2.12)<br>0.63× JS |
| web-js | 1.98 (1.96–2.05)<br>2.29× R | 46.6 (42.7–48.9)<br>1.68× R | 1.85 (1.78–2.31)<br>1.53× R | 26.4 (21.8–49.3)<br>0.77× R | 1.86 (1.83–1.87)<br>1.44× R | 3.33 (3.33–3.38)<br>1.58× R |
| web-haxe-js | 1.43 (1.42–1.46)<br>1.65× R<br>0.72× JS | 39.8 (36.1–40.7)<br>1.43× R<br>0.85× JS | 1.4 (1.39–2.15)<br>1.16× R<br>0.76× JS | 21.8 (17.2–32.9)<br>0.63× R<br>0.82× JS | 1.45 (1.43–1.46)<br>1.12× R<br>0.78× JS | 2.86 (2.85–2.87)<br>1.36× R<br>0.86× JS |
| web-rust-shared | 0.795 (0.765–0.815)<br>0.92× R<br>0.40× JS | 28 (28–29)<br>1.01× R<br>0.60× JS | 1.3 (1.26–1.55)<br>1.07× R<br>0.70× JS | 20.1 (17.2–36.9)<br>0.59× R<br>0.76× JS | 1.36 (1.36–1.38)<br>1.06× R<br>0.73× JS | 2.34 (2.33–2.35)<br>1.11× R<br>0.70× JS |
| web-rust-copy | 1.57 (1.47–1.94)<br>1.82× R<br>0.79× JS | 41 (40.5–41.4)<br>1.48× R<br>0.88× JS | 6.18 (6.05–10.2)<br>5.11× R<br>3.34× JS | 88.8 (62.8–95.2)<br>2.59× R<br>3.37× JS | 1.73 (1.73–1.73)<br>1.34× R<br>0.93× JS | 2.84 (2.83–2.89)<br>1.35× R<br>0.85× JS |
| web-as-shared | 1 (0.965–1.03)<br>1.16× R<br>0.51× JS | 31.9 (31.2–35.5)<br>1.15× R<br>0.68× JS | 1.24 (1.21–1.29)<br>1.02× R<br>0.67× JS | 14 (13.8–23.8)<br>0.41× R<br>0.53× JS | 1.21 (1.21–1.22)<br>0.94× R<br>0.65× JS | 2.33 (2.33–2.35)<br>1.11× R<br>0.70× JS |
| web-as-copy | 1.78 (1.66–1.97)<br>2.06× R<br>0.90× JS | 45.5 (44.7–45.9)<br>1.64× R<br>0.98× JS | 5.83 (5.7–11.5)<br>4.82× R<br>3.15× JS | 62.9 (62.4–101)<br>1.84× R<br>2.38× JS | 1.58 (1.56–1.78)<br>1.22× R<br>0.85× JS | 2.81 (2.81–2.97)<br>1.33× R<br>0.85× JS |
| web-moonbit-shared | 1.09 (1.08–1.09)<br>1.26× R<br>0.55× JS | 36.2 (35.5–36.8)<br>1.30× R<br>0.78× JS | 1.23 (1.21–1.26)<br>1.02× R<br>0.66× JS | 14 (13.9–34)<br>0.41× R<br>0.53× JS | 1.22 (1.21–1.22)<br>0.94× R<br>0.65× JS | 2.33 (2.32–2.35)<br>1.10× R<br>0.70× JS |
| web-moonbit-copy | 1.85 (1.76–1.97)<br>2.14× R<br>0.94× JS | 49.7 (47.8–50.6)<br>1.79× R<br>1.07× JS | 6.36 (5.33–10.4)<br>5.26× R<br>3.44× JS | 63.3 (62.3–153)<br>1.85× R<br>2.40× JS | 1.56 (1.56–1.8)<br>1.21× R<br>0.84× JS | 2.85 (2.83–2.98)<br>1.35× R<br>0.85× JS |

### 5.2 100k entities

| Path | integrate 100k | frame 100k | random10 100k | random100 100k | events1 100k | events10 100k |
|---|---|---|---|---|---|---|
| web-rust | 0.09 (0.085–0.145)<br>0.45× JS | 2.45 (2.38–2.46)<br>0.58× JS | 0.11 (0.11–0.12)<br>0.69× JS | 1.28 (1.27–1.28)<br>0.71× JS | 0.13 (0.13–0.14)<br>0.68× JS | 0.21 (0.21–0.21)<br>0.63× JS |
| web-js | 0.2 (0.2–0.21)<br>2.22× R | 4.2 (4.16–4.58)<br>1.71× R | 0.16 (0.155–0.163)<br>1.45× R | 1.8 (1.78–1.8)<br>1.40× R | 0.19 (0.185–0.2)<br>1.46× R | 0.335 (0.33–0.335)<br>1.60× R |
| web-haxe-js | 0.145 (0.145–0.15)<br>1.61× R<br>0.72× JS | 3.65 (3.48–3.8)<br>1.49× R<br>0.87× JS | 0.125 (0.125–0.13)<br>1.14× R<br>0.78× JS | 1.39 (1.39–1.39)<br>1.08× R<br>0.77× JS | 0.145 (0.145–0.15)<br>1.12× R<br>0.76× JS | 0.29 (0.285–0.3)<br>1.38× R<br>0.87× JS |
| web-rust-shared | 0.08 (0.08–0.08)<br>0.89× R<br>0.40× JS | 2.54 (2.54–2.63)<br>1.04× R<br>0.61× JS | 0.115 (0.115–0.12)<br>1.05× R<br>0.72× JS | 1.36 (1.34–1.37)<br>1.06× R<br>0.76× JS | 0.135 (0.135–0.14)<br>1.04× R<br>0.71× JS | 0.235 (0.235–0.24)<br>1.12× R<br>0.70× JS |
| web-rust-copy | 0.135 (0.13–0.135)<br>1.50× R<br>0.68× JS | 3.33 (3.3–3.37)<br>1.36× R<br>0.79× JS | 0.54 (0.535–0.55)<br>4.91× R<br>3.38× JS | 5.57 (5.53–5.63)<br>4.33× R<br>3.08× JS | 0.165 (0.165–0.175)<br>1.27× R<br>0.87× JS | 0.265 (0.265–0.265)<br>1.26× R<br>0.79× JS |
| web-as-shared | 0.105 (0.1–0.105)<br>1.17× R<br>0.52× JS | 2.91 (2.87–2.96)<br>1.19× R<br>0.69× JS | 0.115 (0.115–0.115)<br>1.05× R<br>0.72× JS | 1.29 (1.29–1.29)<br>1.00× R<br>0.71× JS | 0.125 (0.125–0.125)<br>0.96× R<br>0.66× JS | 0.235 (0.235–0.235)<br>1.12× R<br>0.70× JS |
| web-as-copy | 0.155 (0.15–0.16)<br>1.72× R<br>0.77× JS | 3.71 (3.6–3.72)<br>1.51× R<br>0.88× JS | 0.525 (0.525–0.555)<br>4.77× R<br>3.28× JS | 5.37 (5.34–5.5)<br>4.18× R<br>2.98× JS | 0.155 (0.155–0.155)<br>1.19× R<br>0.82× JS | 0.265 (0.26–0.265)<br>1.26× R<br>0.79× JS |
| web-moonbit-shared | 0.11 (0.11–0.115)<br>1.22× R<br>0.55× JS | 3.31 (3.31–3.4)<br>1.35× R<br>0.79× JS | 0.115 (0.11–0.115)<br>1.05× R<br>0.72× JS | 1.3 (1.28–1.3)<br>1.01× R<br>0.72× JS | 0.125 (0.125–0.135)<br>0.96× R<br>0.66× JS | 0.235 (0.235–0.235)<br>1.12× R<br>0.70× JS |
| web-moonbit-copy | 0.165 (0.16–0.165)<br>1.83× R<br>0.82× JS | 4.16 (4.04–4.17)<br>1.69× R<br>0.99× JS | 0.525 (0.52–0.535)<br>4.77× R<br>3.28× JS | 5.43 (5.38–5.89)<br>4.23× R<br>3.01× JS | 0.155 (0.155–0.155)<br>1.19× R<br>0.82× JS | 0.26 (0.26–0.265)<br>1.24× R<br>0.78× JS |

### 5.3 The bridge

Time the copying bridge spends copying columns, per frame (milliseconds, and MiB moved in both directions):

| Path | integrate 100k | integrate 1000k | frame 100k | frame 1000k | random10 100k | random10 1000k | random100 100k | random100 1000k | events1 100k | events1 1000k | events10 100k | events10 1000k |
|---|---|---|---|---|---|---|---|---|---|---|---|---|
| web-rust-copy | 0.0539 ms, 3.4 MiB | 0.782 ms, 34.3 MiB | 0.307 ms, 20.3 MiB | 5.86 ms, 202.6 MiB | 0.00542 ms, 0.3 MiB | 0.0566 ms, 3.1 MiB | 0.0516 ms, 3.1 MiB | 1.34 ms, 30.5 MiB | 0.0317 ms, 1.9 MiB | 0.366 ms, 19.2 MiB | 0.0304 ms, 2.1 MiB | 0.49 ms, 20.6 MiB |
| web-as-copy | 0.0535 ms, 3.4 MiB | 0.798 ms, 34.3 MiB | 0.306 ms, 20.3 MiB | 6.11 ms, 202.6 MiB | 0.00542 ms, 0.3 MiB | 0.051 ms, 3.1 MiB | 0.0477 ms, 3.1 MiB | 1.26 ms, 30.5 MiB | 0.0308 ms, 1.9 MiB | 0.385 ms, 19.2 MiB | 0.0301 ms, 2.1 MiB | 0.474 ms, 20.6 MiB |
| web-moonbit-copy | 0.053 ms, 3.4 MiB | 0.77 ms, 34.3 MiB | 0.312 ms, 20.3 MiB | 5.99 ms, 202.6 MiB | 0.00488 ms, 0.3 MiB | 0.0532 ms, 3.1 MiB | 0.049 ms, 3.1 MiB | 1.27 ms, 30.5 MiB | 0.031 ms, 1.9 MiB | 0.358 ms, 19.2 MiB | 0.0298 ms, 2.1 MiB | 0.495 ms, 20.6 MiB |

Calls across the bridge, ns per call (1,000,000 calls, median of 7, three page loads):

| Path | calls.echo_ns | calls.host_call_ns |
|---|---|---|
| web-js | 8.11 (8.06–8.16) | 3.59 (3.59–3.6) |
| web-haxe-js | 8.09 (8.08–8.46) | 3.59 (3.58–3.6) |
| web-rust-shared | 8.14 (8.09–8.23) | 1.53 (1.52–1.53) |
| web-rust-copy | 8.12 (8.12–8.16) | 1.53 (1.52–1.53) |
| web-as-shared | 8.15 (8.14–8.16) | 1.58 (1.58–1.58) |
| web-as-copy | 8.12 (8.12–8.25) | 1.58 (1.57–1.59) |
| web-moonbit-shared | 8.19 (8.19–8.21) | 1.59 (1.59–1.59) |
| web-moonbit-copy | 8.21 (8.1–8.27) | 1.6 (1.58–1.6) |

Module sizes: AssemblyScript 1.8 KB (816 B gzipped), MoonBit 5.3 KB (2.9 KB), Rust 24 KB (9.5 KB), Haxe's JavaScript 6.2 KB (1.7 KB), the hand-written JavaScript 4.6 KB (1.5 KB); the engine module is 373 KB.

### 5.4 What the web numbers say (derived)

- **A wasm script sharing the engine's memory runs at the engine's own speed.** Rust, AssemblyScript and MoonBit modules importing the engine's memory are within 0.9–1.3× of the same systems compiled into the engine module on every scenario, and 1.3–2.5× faster than the TypeScript path (1M: frame 28–36 against 47 ms, integrate 0.8–1.1 against 2.0 ms). The exception is `random100` at 1M, a cache-miss-bound scenario whose times vary up to 2× between page loads for every path (see the ranges); read it as a tie. Calls from such a module into the engine go wasm to wasm at 1.5–1.6 ns, against 3.6 ns from JavaScript.
- **Copying the chunks eats the advantage.** The 8-system frame moves 203 MiB per frame at 1M entities, 5.9–6.1 ms of copying (about 35 GB/s), which brings the wasm modules back to the TypeScript path's time (41–50 against 47 ms). And a host call that returns data has to copy too: `get` through the JS bridge costs 40–50 ns per row here (the import is JavaScript that copies 12 bytes), so `random` runs 2.4–3.4× slower than the JavaScript path. Only a module that shares the engine's memory is worth having on the web; that module can write anywhere in the engine's memory, so it is trusted code like the JavaScript path (DES §6.4).
- **Engine to script costs 8 ns per call** for every path (the numeric `js_chunk`/`js_echo` import plus the script's export), once per chunk: noise at chunk granularity.
- **Haxe's JavaScript beats the hand-written JavaScript by 12–28%** on the same views. The generated code reads monomorphic `Float32Array`/`Uint32Array` fields; the hand-written systems receive both kinds of view through the same `run(s, n, a, ao, …)` parameters, so their accesses are polymorphic. This is a lesson for luna's generated view accessors rather than for Haxe: keep each access site on one typed-array type.
- **MoonBit's frame is 1.3× the others'**, from bounds-checked `FixedArray` reads in the flocking inner loop; its column access compiles to plain `f32.load` through inline wasm.

## 6. Reading

All derived from §2, §4 and §5.

1. **Speed does not separate the candidates; reaching memory does.** Every compiled language, once its column access is a plain load, runs at Rust's speed natively and at the engine module's speed in the browser. There is no faster tier to buy: a compiled script language would give exactly what a Rust module gives, and the measured gap it closes against TypeScript is 1.4–4.3× natively (V8) and 1.3–2.5× in the browser.
2. **That gap is real but narrow, and it is widest where the host is called per row.** `random` (a `get` per row) is where V8 is 3–4× off and the browser's JavaScript 1.4–1.6×; plain column loops are 2× (V8) and 2.0–2.3× (browser); the 8-system frame is 1.7–1.8×. At 1M entities neither fits a 60 Hz frame (compiled 25–36 ms, TypeScript 45–47 ms); at 100k both do (2.3–4.2 ms). Which systems need compiled speed is a question of entity count and per-row host calls, not of language.
3. **On the web, a compiled script only pays off if it shares the engine's memory, and then it is trusted code.** With copies it is no faster than the JavaScript path, and with per-row `get` it is slower. A module that imports the engine's memory can write all of it, so it carries the same trust as JavaScript in the page realm (DES §6.4) and adds no sandbox; a sandboxed compiled module would be the copying one, and a wasm-in-browser sandbox needs load-time instrumentation for fuel (RES §4).
4. **No candidate covers both targets without a second toolchain or a second source.**
   - Nim, V and HL/C are native-first; their web path needs a C toolchain with a wasm libc in luna's web build, the cost that already counted against Luau (ADR 0023), or a second JavaScript source.
   - AssemblyScript is web-only; natively it needs a wasm engine (removed by ADR 0024) or `wasm2c`.
   - MoonBit covers both, but natively only with a hand-linked `.so` and LTO flags, under a source-available compiler licence, before 1.0.
   - Haxe covers both with one source (HL/C and JS), at the cost of a GC runtime that does not survive reload, a stalled stable release, and JS no faster than TypeScript's on the web.
5. **None brings what TypeScript brings to agents.** No candidate has a published LLM evaluation; TypeScript is the most-written language on GitHub and its type errors are machine-checkable (RES §5). A second language would also need its own generated declarations, its own view accessors, its own docs and its own `script.describe` output.
6. **The one thing that would compile scripts without a second language is translating TypeScript.** The design already keeps script modules statically analysable so that a typed subset can become a Rust source module (DES §5.10, ADR 0023 "Future options"); this research shows what such a translation can reach (Rust's speed, nothing beyond) and that no existing compile-to-Rust language makes it unnecessary: reflaxe.rust is GPL-3.0, pre-1.0 and single-maintainer, the rest are a few stars each. The translation itself is the subject of `research/scripting-aot/`.

## 7. Not measured, and why

| What | Why |
|---|---|
| Nim, V and Haxe HL/C in the browser | All three reach wasm through their C output, which needs a C compiler with a wasm libc (emscripten or wasi-sdk). The build machine's clang has the wasm32 target but no libc headers (`string.h` not found), and installing emscripten or wasi-sdk was outside the approved list. Nim's JS backend has no `ptr`, so it would need a second source with `{.importjs.}` typed arrays; not written. |
| Lobster | The release archive holds the compiler binary and docs only. Embedding needs Lobster's C++ runtime built from source with CMake (and its engine dependencies unless `LOBSTER_ENGINE=OFF`), its numbers are 64-bit only, and it has no way to read a host `float*` other than a builtin per access. Building from source was outside the install rules. |
| Haxe on hxcpp | Needs haxelib (and so Neko) to fetch hxcpp, and every Rust worker thread would have to attach to hxcpp's GC. HL/C covers Haxe's compiled-to-C path. |
| Haxe to Rust (reflaxe.rust) | Not a named candidate, GPL-3.0, pre-1.0; installing it was outside the approved list. Assessed from its repository only. |
| Zig, Odin | Assessed only, as the brief asked; their code would run at C speed like `nim` and `v` (derived). |
| AssemblyScript and MoonBit natively through `wasm2c` or wasmtime | Would need WABT or a wasm engine, neither approved; ADR 0024 removed wasm engines from the native host. |
| MoonBit's wasm-gc and JS backends | The linear-memory wasm backend is the one that can share the engine's memory; wasm-gc and JS would need a typed-array bridge like Haxe's JS. |
| Parallel chunks on worker threads | Every measured language calls plain C and allocates nothing in the systems, so one runtime per worker should behave as `rust-so` does (derived); Nim and MoonBit reference counts are not atomic and HashLink needs every thread registered (sources in §2). |
| Fuel or time limits for wasm modules in the browser | Would need instrumenting the module at load; the browser gives none (RES §5). |

## 8. Recommendation

### 8.1 Adopt none of them now

- **TypeScript stays luna's one script language**, on every target and for every kind of script: gameplay, tools, mods, `script.eval`.
- **Compiled speed stays Rust's job.** A system that needs it (1M-entity loops, per-row host calls) is a Rust source module: a shared library natively, linked into the engine's wasm on the web (ADR 0023). Every compiled language measured reaches that speed and none exceeds it.
- **Scripts that outgrow TypeScript's speed graduate by translation, not by rewriting in another language.** Keep DES §5.10 (literal declarations, data only through typed views) so a typed TypeScript subset can become a Rust source module; `research/scripting-aot/` explores that tool. The numbers here are its ceiling: Rust's time, 1.4–4.3× under V8 and 1.3–2.5× under the browser's JavaScript.

### 8.2 If a compiled script language is wanted later, in this order

| Rank | Language | For which scripts | What it would take | What would trigger it |
|---|---|---|---|---|
| 1 | AssemblyScript | trusted, runtime-loaded systems on the web that must run at engine speed (heavy mods without an engine rebuild) | a wasm loading path in the web build with the shared-memory bridge of §3.4 (reserve the script region before the engine allocates, host functions as direct wasm imports); natively `wasm2c` into a shared library or a wasm engine, which reopens ADR 0024 | a requirement for code loaded at run time in the browser at compiled speed |
| 2 | Nim | native-only modules written by people who will not write Rust | nothing in the script host: a Nim module is a native module over the C ABI (`abi.json`), like a C module; the web needs a C toolchain with a wasm libc in the web build | demand for a lighter native module language; check `NimDestroyGlobals` and #18271 on reload first |
| 3 | MoonBit | the same as AssemblyScript, from one source on both targets | 1.0, an open-source compiler licence, a shared-library output, and inlinable memory access (a pointer type, or the LTO flags of §4.4 in luna's build) | those four upstream changes |

Not recommended: **V** (Boehm GC by default, autofree and live reload unfinished), **Lobster** (not embeddable, no pointers, 64-bit numbers only), **Haxe** (one source for HL/C and JS, but its runtime leaks on every reload, its last stable release is from May 2025, and its JavaScript is no faster than TypeScript's), **reflaxe.rust** (GPL-3.0, pre-1.0, `Arc` plus lock per reference), **Zig and Odin** (systems languages: no gain over Rust, manual memory, no safe subset), and the extras of §2.

### 8.3 What this changes in the design

Nothing in the plan: no new path, module, slice or ADR. Four notes for the slices already planned:

- **Browser JS backend (S5).** Generate view accessors that keep each access site on one typed-array type. Haxe's generated JavaScript, which does that, ran 12–28% faster than hand-written JavaScript that passes `Float32Array` and `Uint32Array` through the same parameters (§5.4). Worth a check in S5's measurements.
- **ADR 0023, "Future options".** Its premise still holds as of 2026-11-09: the only compile-to-Rust language found (reflaxe.rust) is not usable for luna, so translating TypeScript remains the way to compiled scripts.
- **If a wasm module path ever returns to the web build**, it should share the engine's memory as in §3.4: copying chunks costs as much as the module saves (6 ms per frame for the 1M-entity frame), and a host call that copies costs 40–50 ns per row.
- **Native modules in languages without a pointer type** (MoonBit, and any language whose memory access is an `extern` call) must be linked with LTO and without semantic interposition, or every column access becomes a call through the PLT (2–16× slower, §4.4).

## 9. Sources

Measurements: `research/scripting-langs/` (`scripts/run_all.sh` through the build machine; `scripts/report.py` makes the tables of §4 and §5 from `target/langs/native.jsonl` and `web.jsonl`). The V8, Luau and QuickJS-NG reference rows are the large-scale ECS run's records (`research/scripting-bench/ecs-scale/`, its `native.jsonl`).

Primary sources, as read on 2026-11-09:

- Nim: [blog](https://nim-lang.org/blog.html), [install_unix](https://nim-lang.org/install_unix.html), [copying.txt](https://github.com/nim-lang/Nim/blob/devel/copying.txt), [doc/mm.md](https://github.com/nim-lang/Nim/blob/devel/doc/mm.md), [doc/backends.md](https://github.com/nim-lang/Nim/blob/devel/doc/backends.md), [manual](https://github.com/nim-lang/Nim/blob/devel/doc/manual.md), [doc/hcr.md](https://github.com/nim-lang/Nim/blob/devel/doc/hcr.md), [config/nim.cfg](https://github.com/nim-lang/Nim/blob/devel/config/nim.cfg), [#18271](https://github.com/nim-lang/Nim/issues/18271), [#15552](https://github.com/nim-lang/Nim/issues/15552), [langserver](https://github.com/nim-lang/langserver).
- Haxe and HashLink: [Haxe releases](https://github.com/HaxeFoundation/haxe/releases), [extra/LICENSE.txt @4.3.7](https://github.com/HaxeFoundation/haxe/blob/4.3.7/extra/LICENSE.txt), [std/hl/Bytes.hx](https://github.com/HaxeFoundation/haxe/blob/4.3.7/std/hl/Bytes.hx), [HashLink releases](https://github.com/HaxeFoundation/hashlink/releases), [hlc_main.c @9033670](https://github.com/HaxeFoundation/hashlink/blob/9033670/src/hlc_main.c), [HashLink LICENSE](https://github.com/HaxeFoundation/hashlink/blob/master/LICENSE), [hxcpp ThreadsAndStacks.md](https://github.com/HaxeFoundation/hxcpp/blob/master/docs/ThreadsAndStacks.md), [haxe-language-server](https://github.com/vshaxe/haxe-language-server); reflaxe.rust [README](https://github.com/fullofcaffeine/reflaxe.rust/blob/main/README.md), [LICENSE](https://github.com/fullofcaffeine/reflaxe.rust/blob/main/LICENSE), [hxref-lifecycle.md](https://github.com/fullofcaffeine/reflaxe.rust/blob/main/docs/hxref-lifecycle.md).
- MoonBit: [ffi.md](https://github.com/moonbitlang/moonbit-docs/blob/main/next/language/ffi.md), [package.md](https://github.com/moonbitlang/moonbit-docs/blob/main/next/toolchain/moon/package.md), [installer](https://cli.moonbitlang.com/install/unix.sh), [compiler LICENSE.TXT](https://github.com/moonbitlang/moonbit-compiler/blob/main/LICENSE.TXT) and [README](https://github.com/moonbitlang/moonbit-compiler/blob/main/README.md), [core LICENSE](https://github.com/moonbitlang/core/blob/main/LICENSE), [core CHANGELOG](https://github.com/moonbitlang/core/blob/main/CHANGELOG.md), [updates](https://www.moonbitlang.com/updates).
- Lobster: [implementation.md](https://github.com/aardappel/lobster/blob/master/docs/source/implementation.md), [language_reference.md](https://github.com/aardappel/lobster/blob/master/docs/source/language_reference.md), [memory_management.md](https://github.com/aardappel/lobster/blob/master/docs/source/memory_management.md), [releases](https://github.com/aardappel/lobster/releases).
- V: [docs.md](https://github.com/vlang/v/blob/master/doc/docs.md), [CHANGELOG](https://github.com/vlang/v/blob/master/CHANGELOG.md), [LICENSE](https://github.com/vlang/v/blob/master/LICENSE), [#30198](https://github.com/vlang/v/issues/30198), [v-analyzer](https://github.com/vlang/v-analyzer).
- AssemblyScript: [cli/options.json](https://github.com/AssemblyScript/assemblyscript/blob/main/cli/options.json), [std/assembly/index.d.ts](https://github.com/AssemblyScript/assemblyscript/blob/main/std/assembly/index.d.ts), [LICENSE](https://github.com/AssemblyScript/assemblyscript/blob/main/LICENSE), [npm registry](https://registry.npmjs.org/assemblyscript); WABT [wasm2c README](https://github.com/WebAssembly/wabt/blob/main/wasm2c/README.md).
- Zig [langref 0.17.1](https://ziglang.org/documentation/0.17.1/) and [download index](https://ziglang.org/download/index.json); Odin [releases](https://github.com/odin-lang/Odin/releases), [build_settings.cpp](https://github.com/odin-lang/Odin/blob/master/src/build_settings.cpp), [LICENSE](https://github.com/odin-lang/Odin/blob/master/LICENSE).
- Extras: Koka [readme](https://github.com/koka-lang/koka/blob/master/readme.md) and [kklib.h](https://github.com/koka-lang/koka/blob/master/kklib/include/kklib.h); D [betterC](https://dlang.org/spec/betterc.html); Lean [FFI](https://lean-lang.org/doc/reference/latest/Run-Time-Code/Foreign-Function-Interface/); Roc [README](https://github.com/roc-lang/roc/blob/main/README.md) and [FAQ](https://www.roc-lang.org/faq); Mun [README](https://github.com/mun-lang/mun/blob/main/README.md); Nelua [README](https://github.com/edubart/nelua-lang/blob/master/README.md); Windjammer, RustScript and elm-syntax-to-rust through their GitHub repositories.
- LLM evidence: [MultiPL-E dataset builders](https://github.com/nuprl/MultiPL-E/tree/main/dataset_builder), [McEval](https://github.com/MCEVAL/McEval), [Stack Overflow survey 2025](https://survey.stackoverflow.co/2025/technology).
