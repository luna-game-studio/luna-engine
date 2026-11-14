# Script language backends: compiling a typed subset to Rust, the language's own runtimes, and what each platform allows

Research ticket #399 of map #396. Re-scoped on 2026-11-14: luna does not invent a language. It takes an existing, well-known language that agents already write well (TypeScript, Python, Lua/Luau or C#, compared by #398), compiles a statically typed subset of it to Rust, and takes interpretation (hot updates on iOS) and a development JIT from that language's existing runtimes where they fit; a custom interpreter or JIT is only the fallback.

Question: how is the Rust path built, how short is its edit loop, and how does it link and reload on each platform (§2)? What does "behaves exactly as the interpreter" require of the generated code, and how is it tested (§3)? How fast are the candidates' existing interpreters on gameplay code, and where do they run (§4)? What does a development JIT without V8 cost (§5)? What would a fallback interpreter look like (§6)? What does each platform allow (§7)? What do the backends cost in size and startup (§8)?

Builds on [`scripting.md`](scripting.md) (RES: runtimes, sizes and wasmi measured), [`scripting-aot.md`](scripting-aot.md) (AOT: typed TypeScript translated to Rust through oxc, 1.15–1.26× hand-written Rust on view loops and bit-identical to QuickJS-NG) and [`docs/design/scripting.md`](../design/scripting.md) (design; §6 the three JavaScript backends and `luna.math`, §11 their measurements). Their numbers are cited, not repeated. Siblings: #397 (the engine contract), #398 ([`script-language-prior-art.md`](script-language-prior-art.md)).

Notes: researched 2026-11-14. The measurements of this document (method in §9) were taken on an **Intel Core i5-14490F** (6 P-cores and 4 E-cores, 16 threads), Linux 7.0, glibc 2.43, rustc 1.99.1; every timed process ran pinned to one P-core (`taskset -c 2`) after a 300 ms spin that brings the core to full clock. A cell is the median of three process runs, each the median of 50 frames after 10 warm-up frames; ranges across runs were within 3% unless given. RES, AOT and design numbers were taken on the build machine's Ryzen 9 9950X and say so. Sources are primary (policy text, official documentation, repositories and their source at the commits listed in §12); web pages were read on 2026-11-14. "Derived" marks a conclusion drawn from cited facts or measurements; "unconfirmed" marks a claim without a primary source.

---

## TL;DR

- **Compiling a typed subset to Rust is a sound core, and its edit loop is short.** A generated module of 40 systems (1,195 lines) rebuilds after a one-line edit in 0.11 s at `opt-level = 0`, 0.27 s with luna's dev profile and 0.26 s in release; 400 systems (11,755 lines) take 0.32, 1.89 and 2.01 s. Reloading the rebuilt shared library (shadow copy, `dlopen`, symbol lookup) takes 0.1–1 ms. The same crate builds for wasm32 (40 systems: 25.8 KB, 5.2 KB gzipped) and links into the web module as a linked source module.
- **Behaving exactly as the interpreter is achievable and checkable.** One gameplay kernel (100k rows of four `f32` columns, a branch per axis) leaves the same bits on QuickJS-NG, V8, JavaScriptCore, CPython 3.14, Rust emitted with JavaScript semantics (natively and in wasm32), Cranelift and the fallback Rust interpreters. Hand-written `f32` Rust leaves other bits, and the same `f32` arithmetic spelled with `Math.fround` leaves those bits on QuickJS-NG, V8 and JavaScriptCore. The emitter must follow the language, not Rust: `x | 0` wraps where Rust's `as` saturates, `Math.round(-0.5)` is −0 where Rust's `round` gives −1, `Math.min`/`max` propagate NaN, strings order by UTF-16 code unit, Rust evaluates `a[i] += f()` right side first, `String(1e21)` is `"1e+21"`.
- **No two engines' `Math` agree.** Over 100,000 inputs, `sin` gives three different sets of bits on glibc (QuickJS-NG, CPython, JavaScriptCore on Linux, Rust's std natively), V8, and the `libm` crate (Rust's std on wasm32); `exp`, `pow` and `atan2` each match some and not others. Generated Rust calls `libm`, which gives the same bits natively and in wasm32 and which `luna.math` already ports for the interpreters.
- **The existing interpreters are 34–78× slower than compiled code on the kernel:** QuickJS-NG 16.3 ms per 100k rows, CPython 13.9, JavaScriptCore without its JIT 9.4, V8 `--jitless` 7.1, against 0.21 ms for the emitted Rust (0.14 ms in `f32`). With their JITs V8 and JavaScriptCore take 0.26 and 0.22 ms. Code hot-updated onto iOS runs at interpreter speed, so heavy systems ship compiled.
- **A development JIT without V8: rebuild and reload, not Cranelift.** Cranelift compiles the kernel from the same typed operations in 50–110 µs per function and runs it at 1.23× the rustc-compiled code, but adds 4.9 MB, a third code generator to keep identical, and runs on neither iOS nor the web. rustc plus reload rebuilds a module-sized crate in 0.1–0.3 s per edit, at or near release speed from `opt-level = 1`; V8 (feature `v8`) and the browser's engine remain the instant-reload paths.
- **Platforms.** iOS allows interpreters and code compiled into the app, no JIT outside entitled browser engines, and downloaded interpreted code only if it keeps the app's purpose and security (DPLA 3.3.1(B)) and adds or changes no features (Guideline 2.5.2). Android allows a JIT (Google Play's policy is silent on it), and Play allows downloaded interpreted code but no downloaded native code. Xbox forbids JIT in public text; PlayStation and Switch rules are not public. The web runs no native JIT but compiles WebAssembly generated at run time.
- **The fallback interpreter, if ever needed:** a typed register interpreter in Rust runs the kernel in 1.17 ms with a match loop and superinstructions (5.6× compiled, 14× faster than QuickJS-NG) and in 0.82 ms with tail-call threading, which only works natively: in wasm32 it overflows the stack even with the `tail-call` feature, because LLVM leaves plain calls in handlers that branch.

---

## 1. What the backends must do

From map #396 and the design:

- **Release:** a script module compiled to Rust and built with the engine: natively a shared library through the C ABI, one per module and reloadable; on the web a linked source module in the engine's one wasm32 module (design §2.2); where only code inside the signed app may run (iOS, consoles, §7), linked into the binary the same way.
- **Hot update (iOS):** a newer source of a module runs on the language's interpreter in place of its compiled version, with the same results.
- **Development:** edit, reload, see the change well within a second; `script.eval` for agents stays on QuickJS-NG (design §8).
- **Determinism:** snapshots, rollback and replay; a `platform` module leaves the same bits on every backend and target (design §6.6, §6.10).

## 2. Compiling to Rust

### 2.1 From the syntax tree to a typed IR

- **Front end.** The language's own parser and semantic analysis: for TypeScript, oxc 0.158, already in luna (design §11.1). The compiler runs at build time and adds nothing to any build of the engine. AOT's translator took 0.23 ms for its bench module (AOT §4.2).
- **Types.** TypeScript's annotations are unsound and oxc has no type checker (AOT §7), so AOT typed values from luna's declarations and literals with a numeric lattice (integer below 2^53, or double) and kept every result bit (AOT §5.1). The subset checker rejects every construct outside the table of §3.2 with a diagnostic at its source position; the typed IR is then both the gate and the emitter's input (derived).
- **What the IR must carry** (derived from AOT §6.3 and the kernel): numbers as f64 with proven refinements (integer below 2^53, int32 from bit operators, `f32` from `Math.fround`, §3.2); loops over a chunk's rows whose index is in range by construction, so no bounds check is emitted; typed views over POD columns; calls of host functions and API entries; operands in source evaluation order; and every fault site's file, line and column.

### 2.2 What the emitter writes

The bench's generator (§9) emits what such a compiler would; one system of it, for the kernel of §9:

```rust
/// systems0.ts:10 `system0`
fn system0(px: &mut [f32], py: &mut [f32], vx: &mut [f32], vy: &mut [f32], dt: f64) -> Result<(), Fault> {
    let n = px.len();
    if py.len() != n || vx.len() != n || vy.len() != n {
        return Err(Fault { site: 0, code: 1 });
    }
    for i in 0..n {
        // const x = px[i] + vx[i] * dt;
        let x = px[i] as f64 + vx[i] as f64 * dt;
        // if (x < 0 || x > 100) vx[i] = -vx[i]; else px[i] = x;
        if x < 0.0 || x > 100.0 { vx[i] = -vx[i]; } else { px[i] = x as f32; }
        // … the same for y …
        // vx[i] = Math.round(vx[i] * 2) / 2;
        vx[i] = (js_round(vx[i] as f64 * 2.0) / 2.0) as f32;
    }
    Ok(())
}
```

- One Rust function per script function; every `number` is `f64`; an `f32` element widens on read and rounds on write (`as f32` is roundTiesToEven by the Rust reference, as a `Float32Array` store is by ECMA-262 `NumericToRawBytes`).
- Operators whose Rust spelling means something else go through a small runtime crate (`to_int32`, `js_round`, `libm`'s functions, §3.2); fallible sites return `Err(Fault { site })`; the length check at the top lets LLVM drop the loop's bounds checks (the release build of the 40-system module has no panic call in `system0`).
- **JavaScript semantics cost 1.5× on `f32` data.** The emitted kernel takes 0.209 ms per 100k rows against 0.137 ms for the same loop hand-written in `f32` (§4.1): f64 arithmetic plus conversions. Arithmetic spelled `Math.fround(px[i] + Math.fround(vx[i] * dt))` gives the bits of `f32` arithmetic on QuickJS-NG, V8 and JavaScriptCore (measured, §3.1), because rounding binary32 operands' sum, difference, product, quotient or square root first to binary64 and then to binary32 equals rounding once ([Roux 2014](https://jfr.unibo.it/article/view/4359)). So a subset that marks `f32` arithmetic that way (or through a typed alias the checker expands to it) can be emitted as `f32` Rust at hand-written speed with no change in results (derived).

### 2.3 Build time and the edit loop

A generated module crate (`cdylib`, one system per script function in the shape of §2.2, a third of them calling `js_round` and a third `to_int32` and `libm::sin`) depending on a small runtime crate; cargo wall time for a clean build, a no-op build, and the median of three one-line edits (a constant in one system):

| profile | 40 systems (1,195 lines): clean | edit | 400 systems (11,755 lines): clean | edit |
|---|---:|---:|---:|---:|
| dev, `opt-level = 0` (cargo's default) | 0.71 s | **0.11 s** (0.09–0.15) | 1.31 s | **0.32 s** |
| dev, luna's profile (`opt-level = 1`, line tables) | 1.14 s | 0.27 s | 3.14 s | 1.89 s |
| release (cargo's default: no LTO, 16 codegen units) | 0.90 s | 0.26 s | 2.72 s | 2.01 s |
| release with `incremental = true` | 0.98 s | 0.24 s | 2.75 s | 1.73 s |
| release, `wasm32-unknown-unknown` (one run) | 0.93 s | 0.24 s | – | – |

- A no-op build costs 0.02–0.03 s. An edit costs 0.1–0.3 s at module scale and grows with the crate, so one crate per script module (not one per project) keeps the loop at the size of the module being edited (derived).
- Optimised rebuilds of the 400-system crate cost 1.7–2.0 s whatever the incremental setting; unoptimised ones 0.32 s. Fat LTO is for shipping builds only: AOT measured 2.7–12.3 s per rebuild with it against 0.12–0.28 s without (AOT §4.2).
- The loop needs rustc on the developer's machine. Players, modders without a toolchain and agents use the interpreter path (derived).

### 2.4 Linking per platform

- **Native: a `cdylib` per module** through `luna_module!` and the C ABI (design §2.1). It links against the SDK crate, not the engine, since the host table arrives at load. Each library carries the std code it uses: the 40-system module is 452 KB stripped, of which the systems are 19.3 KB (about 480 bytes each, measured with `nm`); the 400-system module 695 KB with 190 KB of systems.
- **Web: the same crate as an rlib** listed among the app's linked modules (`luna::run_web(app, &[…linked()])`, design §2.2) and compiled into the one wasm32 module. A change needs the engine's web build (link, wasm-bindgen); that was not measured (luna was not built). During development on the web, TypeScript runs on the browser's engine as it does today (design §6.4).
- **iOS and consoles: the rlib path, linked into the binary** (an app "may not download or install executable code", §7 [L1]; native code must ship inside the signed app). **Android:** a `cdylib` inside the package, never one downloaded later (§7).

### 2.5 Hot reload of a shared library

luna's host already reloads native modules: each load copies the library to `<temp>/luna-hot-<pid>/<stem>-<n>.<ext>` and opens the copy, so the original can be rebuilt while loaded and the loader cannot hand back a cached image (`crates/luna-app/src/hot/native.rs`); unloading removes the module's systems, capabilities and API tables before the library closes, and state stays in the Registry (design §7.1). Measured on the generated modules: the copy takes 0.07 ms (452 KB) to 1.0 ms (6.5 MB unoptimised with line tables), `dlopen` and the symbol lookup 0.02–0.07 ms. So the edit loop is rustc's time (§2.3). Statics of the library start fresh on every load, which matches the script rule that module-level state is a cache (design §7.1). Whether a library that registered thread-local destructors is really unmapped at `dlclose` is unconfirmed; with a fresh copy per load the cost of one that stays mapped is memory, not correctness (derived).

### 2.6 Panics, overflow, bounds

- **Overflow.** Rust's integer operators panic on overflow in debug builds, controlled by `-C overflow-checks` ([Reference, Overflow](https://doc.rust-lang.org/reference/expressions/operator-expr.html#overflow)), and luna's dev profile keeps the checks on (root `Cargo.toml`). Emitted code must not depend on the profile: JavaScript numbers are f64 and never overflow; int32 operators are emitted as `wrapping_*`; integer `/` and `%` are never emitted for JavaScript's `/` and `%`, which are f64 operations (derived).
- **Division by zero** gives ±Infinity or NaN in f64 on both sides; Rust's integer division by zero panics (Reference, arithmetic operators), another reason never to emit it.
- **Bounds.** A typed-array read out of range is `undefined` (NaN in arithmetic) and a write is ignored, where Rust's slice index panics. Rows of a chunk loop are in range by construction (§2.1); any other index is emitted as `get`/`get_mut` with the JavaScript result, as AOT's translators did (AOT §5.1–§5.2).
- **The panics that remain** (bugs in the runtime crate) are caught at the boundary natively: `luna_module!`'s entry points run under `catch_unwind` and return `PANIC`, which faults the module (`crates/luna-abi/src/lib.rs`, `rt::guard`); a panic that reaches an `extern "C"` function otherwise aborts the process ([Reference, functions: unwinding](https://doc.rust-lang.org/reference/items/functions.html#unwinding)). `wasm32-unknown-unknown` builds with `-Cpanic=abort`, and unwinding needs a nightly `-Zbuild-std` ([rustc book](https://doc.rust-lang.org/rustc/platform-support/wasm32-unknown-unknown.html)), so on the web a panic ends the instance (design §2.2 as built). The emitter must therefore be panic-free by construction and fuzzed (§3.4).

### 2.7 Errors and debugging back to source lines

- **Faults.** Each fallible site indexes a static table of `(file, line, column)` emitted with the module (`SITES` in the bench); `Err(Fault { site })` crosses the boundary as a status and the host names `turret.ts:22:5`, as it does for interpreted code through the source map (design §6.7) (derived).
- **Debuggers.** rustc has no `#line` directive: the request for one ([rust-lang/rfcs#1862](https://github.com/rust-lang/rfcs/issues/1862)) is closed and the source-map RFC ([rust-lang/rfcs#1573](https://github.com/rust-lang/rfcs/pull/1573)) closed unmerged, so DWARF points at the generated `.rs`. The emitter writes readable Rust with each source line as a comment above its statement (as in §2.2), so a native debugger shows both; stepping through the script's own source stays with the interpreter paths (V8's inspector, the browser's DevTools; QuickJS-NG has none, design §12).

## 3. Behaving exactly as the interpreter

"The same" means: for every input, the compiled module leaves the Registry, its events and its faults as the language's reference interpreter does. For TypeScript the reference is QuickJS-NG with luna's runtime (pruned globals, `luna.math` in `platform` modules; design §6.6), the one interpreter every luna build has, natively, in the web module and on iOS.

### 3.1 Measured

The kernel of §9 for 60 frames over 100,000 rows, then an FNV-1a hash of every column's bits:

| implementation | result bits |
|---|---|
| QuickJS-NG (rquickjs 0.14), V8 13.6 (node 24.20, JIT and `--jitless`), JavaScriptCore (bun 1.4.2, JIT and without), CPython 3.14.4 (`array('f')`) | `ccd4eb85` |
| Rust emitted with JavaScript semantics, natively and in wasm32 on V8 and JavaScriptCore | `ccd4eb85` |
| Cranelift 0.137.1 from the same typed operations (`opt_level` `none` and `speed`) | `ccd4eb85` |
| the fallback interpreters of §6: the match loop natively and in wasm32, tail-call threading natively | `ccd4eb85` |
| Rust hand-written in `f32` arithmetic, natively and in wasm32 | `b993c538` |
| the kernel written with `Math.fround`, on QuickJS-NG, V8 and JavaScriptCore | `b993c538` |

CPython agrees because its floats are C doubles ([Python docs](https://docs.python.org/3/library/stdtypes.html#numeric-types-int-float-complex)) and an `array('f')` element is a C `float`: the same model as a `Float32Array`.

### 3.2 Rules: where JavaScript and Rust differ

Each row was checked in node 24.20 and rustc 1.99.1 on this machine unless it cites a source.

| construct | JavaScript (the reference) | Rust's own meaning | emitted |
|---|---|---|---|
| `x \| 0`, `>>`, `Int32Array` store | ToInt32: modulo 2^32, NaN and ±∞ to 0 (ECMA-262 §7.1.8); `3e9 \| 0` is −1294967296 | `3e9 as i32` saturates to 2147483647 ([Reference, numeric cast](https://doc.rust-lang.org/reference/expressions/operator-expr.html#numeric-cast)) | `to_int32(x)` (truncate, `rem_euclid(2^32)`), then `wrapping_*`; shift counts masked to 5 bits |
| `Math.round` | ties toward +∞, −0 kept: `Math.round(-0.5)` is −0, `Math.round(-2.5)` is −2 (ECMA-262 §21.3.2.29) | `f64::round` ties away from zero: −1.0, −3.0 | `js_round` |
| `Math.min` / `Math.max` | NaN if any argument is NaN; +0 > −0 (§21.3.2.25–26) | `f64::min(NaN, 1.0)` is 1.0; the sign of a zero result depends on argument order | explicit comparisons (Cranelift's `fmin`/`fmax` already have the JavaScript meaning for two arguments, measured) |
| `Math.sin`, `exp`, `pow`, … | "implementation-approximated"; fdlibm recommended, not required (§21.3.2) | std calls the platform's libm natively and the `libm` port on wasm32 | `libm` everywhere (§3.3) |
| `+ - * /`, `%`, `sqrt`, comparisons | IEEE 754 binary64, never fused | the same: IEEE 754-2008 results, no contraction into FMA ([RFC 3514](https://rust-lang.github.io/rfcs/3514-float-semantics.html)) | plain operators; never `mul_add` |
| `f32` element store | roundTiesToEven; a NaN may be stored with any implementation-chosen encoding (ECMA-262 `NumericToRawBytes`) | `as f32` roundTiesToEven; NaN sign and payload non-deterministic (RFC 3514) | `as f32`; in `platform` modules NaN canonicalised on store, on both sides (luna requires no NaN payloads in the Registry, design §6.6) |
| string length, index, comparison | UTF-16 code units: `"\u{1F600}".length` is 2; `"\uFF61" < "\u{1F600}"` is false (§7.2.12 note 2) | UTF-8 bytes and code-point order: `len()` is 4, the comparison is true | a UTF-16 string type, or strings only as symbols in compiled code (§10) |
| `String(n)`, template literals | Number::toString: `String(1e21)` is `"1e+21"` | `Display`: `1000000000000000000000` | a Number::toString implementation |
| `a[i] += f()` | the reference `a[i]` first, then `f()` | for primitive operands the right side first ([Reference, compound assignment](https://doc.rust-lang.org/reference/expressions/operator-expr.html#compound-assignment-expressions)) | temporaries in source order |
| `[10, 9, 1].sort()` | compares as strings: `[1, 10, 9]` | numeric `sort` | reject without a comparator |
| typed-array index out of range | read `undefined`, write ignored | panic | proven range, else `get` (§2.6) |
| fuel | QuickJS-NG counts its own bytecode's branches and calls (AOT §1.9) | none | none: compiled modules are trusted; fuel stays a hang guard for sandboxed interpreted code (AOT §5.3) |

The other candidates bring their own rows: Python's integers have unlimited precision ([Python docs](https://docs.python.org/3/library/stdtypes.html#numeric-types-int-float-complex)), so an `int` emitted as `i64` must trap or widen where CPython never overflows; Lua 5.4 integers wrap and `//` floors ([Lua 5.4 manual §3.4.1](https://www.lua.org/manual/5.4/manual.html#3.4.1)), which Rust's `wrapping_*` and `div_euclid`-style helpers reproduce; Luau has a single double number type ([Luau syntax](https://luau.org/syntax/), unconfirmed beyond the page's summary); C# "may" compute floating point "with higher precision than the result type" ([C# specification §8.3.7](https://learn.microsoft.com/en-us/dotnet/csharp/language-reference/language-specification/types)), so the reference results are those of one runtime, not of the language.

### 3.3 Transcendental functions: one implementation

An FNV hash of the bits of 100,000 results per function (x from −65 to +65 in steps of 0.0013; `pow(|x| + 0.5, 1.37)`, `atan2(x, 1.7)`):

| implementation | `sin` | `exp` | `pow` | `atan2` |
|---|---|---|---|---|
| glibc 2.43: QuickJS-NG, CPython 3.14, JavaScriptCore (bun on Linux), Rust std natively | `8021d3a4` | `7276dee5` | `6a910d0` | `bc56cdda` |
| V8 13.6 | `51a627c8` | `5d8710fb` | `6a910d0` | `cc1cdc3a` |
| Rust `libm` 0.2.16 natively and in wasm32; Rust std in wasm32 | `900c978` | `5d8710fb` | `7b04dd58` | `cc1cdc3a` |

- Every engine follows a different library: QuickJS-NG, CPython and (on Linux) JavaScriptCore the C library, V8 its own; Rust's std calls the C library natively and the `libm` port in wasm32, so even Rust disagrees with itself across targets. ECMA-262 allows all of it (§3.2).
- The `libm` crate gives identical bits natively and in wasm32 (measured), and `luna.math` is a line-by-line port of it that already gives its bits on QuickJS-NG, V8 and Chrome (design §6.10). So generated Rust calls `libm`, and an interpreted run of any module that also ships compiled uses `luna.math`, not only `platform` modules as today: only then do its interpreted and compiled runs agree (derived). On V8 `luna.math.sin` costs what `Math.sin` does (design §6.10).

### 3.4 Testing equivalence

- **Every module test, both ways.** luna already runs each script module's tests on every built backend and compares snapshot hashes for `platform` modules (design §6.10, §9); compiled Rust becomes one more backend in `check_script_module`, compared against QuickJS-NG (derived). AOT checked its translators this way, bit for bit (AOT §3.3).
- **Differential fuzzing of the subset.** Generate random typed functions within the subset, run them on QuickJS-NG and compiled, compare bits, with edge values (NaN, ±0, ±∞, 2^31 and 2^53 boundaries, lone surrogates). This is how wasmtime keeps its executors equal: its `differential` fuzz target runs generated modules on Wasmtime against `wasmi`, V8, Winch and Pulley (`fuzz/fuzz_targets/differential.rs`, wasmtime `c52bc6d`), and `cranelift-fuzzgen` runs generated Cranelift functions in the Cranelift interpreter and compiled for the host (`fuzz/fuzz_targets/cranelift-fuzzgen.rs`). The same fuzzer checks that the emitted code never panics (§2.6).
- **The language's conformance suite** for the built-ins the subset admits: for TypeScript, [test262](https://github.com/tc39/test262) ("Official ECMAScript Conformance Test Suite") for `Math`, Number conversions, typed arrays and the string operations kept (derived).

## 4. The candidates' existing runtimes

### 4.1 Speed on the kernel

Natively (QuickJS-NG through rquickjs 0.14, luna's copy; V8 13.6 in node 24.20; JavaScriptCore in bun 1.4.2, WebKit `2e2aa22`; CPython 3.14.4 as Ubuntu builds it, gcc with computed gotos):

| path | ms per 100k rows | × the emitted Rust |
|---|---:|---:|
| Rust in `f32` (a hand-written Rust module) | 0.137 | 0.66 |
| **Rust emitted with JavaScript semantics** | **0.209** (0.203–0.211) | **1** |
| Cranelift from the same typed operations | 0.257 | 1.23 |
| V8, JIT | 0.261 | 1.25 |
| JavaScriptCore, JIT | 0.216 | 1.03 |
| V8 `--jitless` (Ignition) | 7.07 | 34 |
| JavaScriptCore without JIT (`BUN_JSC_useJIT=0`) | 9.43 | 45 |
| CPython 3.14.4 | 13.9 | 67 |
| **QuickJS-NG** | **16.3** | **78** |
| QuickJS-NG, the kernel in `f32` through `Math.fround` | 22.5 | 108 |

- QuickJS-NG's 16.3 ms is close to the design's gate measurement on the Ryzen (17.1 ms for its 100k-row two-column system with inlined accessors, design §6.9). RES measured on the Ryzen, on its own chunk kernel: Luau's interpreter 4.89 ms against QuickJS-NG's 15.8 ms, PUC Lua 5.4 13.4 ms (3.1 ms without table marshalling), Luau's native code 0.32 ms (RES §3.1); scaled by QuickJS-NG, Luau's interpreter would take about 5 ms on this kernel (derived, rough). C# was not measured (no .NET runtime on this machine).
- On iOS no third-party JIT runs (§7), so a hot-updated system costs its interpreter's column: 34–78× the compiled code for the JavaScript and Python interpreters measured. A 16.6 ms frame holds about 100k rows of this kernel on QuickJS-NG and about 8 million compiled (derived).
- In wasm32 (the bench module on V8 and on JavaScriptCore) the emitted Rust takes 0.222 and 0.302 ms and the `f32` Rust 0.157 and 0.133 ms; RES measured QuickJS-NG inside the web module at 9.0 ms on its kernel in Chrome (RES §3.2).

### 4.2 Where they run

From each runtime's own documentation and source (URLs in §12), read 2026-11-14:

| runtime (language) | embedding in luna | iOS (no JIT) | wasm32 | desktop JIT | size |
|---|---|---|---|---|---|
| **QuickJS-NG** (TS/JS) | C API; rquickjs, which luna uses | interpreter; "Limited testing" in its platform list; rquickjs has no prebuilt iOS bindings (feature `bindgen`) | inside luna's web module today (rquickjs supports `wasm32-unknown-unknown`); WASI and Emscripten builds upstream | none | +1.19 MB native (§8), +1.11 MB wasm (design §11.1) |
| **JavaScriptCore** (TS/JS) | C API, Apple platforms only | the system framework; its JIT turns on only with entitlements ordinary apps lack (WebKit `ExecutableAllocator.cpp`) | unconfirmed | Baseline, DFG, FTL | part of the OS |
| **V8** (TS/JS) | C++; the `v8` crate (luna's feature `v8`) | `--jitless` only: rusty_v8 builds `aarch64-apple-ios` "jitless, since iOS denies the JIT entitlement to non-WebKit apps"; the 2019 announcement said jitless V8 ran no WebAssembly and was "around 40% slower" on Speedometer 2.0 (v8.dev) | the browser's own engine | Sparkplug, Maglev, TurboFan | +47.7 MB (RES §3.3) |
| **Hermes** (JS) | C++ (JSI); its C ABI is experimental | React Native's default engine; its baseline JIT is disabled on Apple platforms "except on macOS and Mac Catalyst" | Emscripten | optional baseline JIT | unconfirmed |
| **CPython** (Python) | C API; PyO3 | Tier 3 since 3.13 (PEP 730): "embedded mode" only, every binary module a framework, the standard library patched for App Store review | WASI Tier 2 (3.13), Emscripten Tier 3 (3.14); Pyodide's full distribution "200+ megabytes" | experimental JIT in the macOS and Windows release binaries, off by default ("from 10% slower to 20% faster") | unconfirmed |
| **MicroPython** (Python subset) | an embed port that emits C sources | unconfirmed | Emscripten | none (per-function native emitters) | "256k of code space and 16k of RAM" |
| **PUC Lua 5.4/5.5** | C; mlua | ISO C, with an `ios` make target | WASI through mlua (RES: needs wasi-libc and wasm exception handling) | none | interpreter 293 KB, library 484 KB (5.5.1, 64-bit Linux) |
| **LuaJIT** (Lua 5.1) | C; mlua | "the JIT compiler is disabled for iOS" | not supported | tracing JIT | unconfirmed |
| **Luau** | C API over C++; mlua | interpreter: its "optional JIT component for x64 and arm64" maps writable then executable memory (`CodeGen/src/CodeAllocator.cpp`); Roblox runs native code only on servers and Android clients | Emscripten; WASI through mlua | opt-in, per function, x64 and arm64 | +2.57 MB with code generator (RES §3.3) |
| **.NET** (C#) | `hostfxr`/`nethost`: framework-dependent only, "Only one runtime can be loaded inside a single process"; or a Native AOT library with C exports | AOT plus an interpreter; from .NET 11 CoreCLR, whose "interpreter is always enabled and executes code that isn't precompiled"; Mono's embedding API is unsupported on mobile from .NET 11 | Mono's IL interpreter with the "Jiterpreter" (Emscripten); AOT apps "about twice the size" | RyuJIT | unconfirmed |
| **Unity IL2CPP** (C#) | Unity only | AOT: IL converted to C++ "for platforms that don't support Mono and just-in-time (JIT) compilation, such as iOS" | – | – | – |

On backend grounds alone (derived; #398 chooses the language):

- **TypeScript** is the only candidate whose interpreter luna already ships on every target (QuickJS-NG: natively, in the web module, buildable for iOS), whose development JIT exists without new work (V8 behind its feature, the browser's engine), whose Rust emitter has a working prototype (AOT B), and the only language App Review names for software outside the binary (4.7: "HTML5 and JavaScript mini apps and mini games"; that rule is about mini apps and games offered inside an app, not the app's own updates). On iOS the system JavaScriptCore is a second interpreter, faster on the kernel (9.4 against 16.3 ms, measured on Linux through bun) but with Apple's libm under `Math` (so `luna.math` there too).
- **Python** runs on iOS and in wasm32 only as a large CPython (Pyodide's full distribution is over 200 MB); its unbounded integers widen the emitter's semantic gap (§3.2).
- **Lua and Luau** have the smallest portable interpreters, and Luau's was the fastest interpreter RES measured; their wasm32 builds need Emscripten or a WASI C runtime, where luna's web module is `wasm32-unknown-unknown`.
- **C#** has no small runtime a Rust engine can embed on every target: hosting needs `hostfxr` on desktop, mobile embedding of Mono ends with .NET 11, and the web runtime is Emscripten-built Mono. IL2CPP is the prior art for the compiled path, not an interpreter luna could embed.

## 5. A development JIT without V8

### 5.1 The options

| option | edit → running | speed on the kernel | size | runs on | keeps equal by |
|---|---|---|---|---|---|
| **rustc rebuild + shared-library reload** | 0.11–0.27 s per edit at module scale (§2.3) | 1 at release; a generated system runs 1.0–1.3× slower at luna's dev profile and 2.7–2.9× at `opt-level = 0` (measured) | the module only | desktop natively; not iOS (§7), not the web (one module) | construction: it is the shipped code |
| **interpreter: QuickJS-NG** | reload the source: a context in 0.7 ms (design §11.3) | 78 | +1.19 MB (measured), in every build already | everywhere | §3.4's tests |
| **V8 behind the `v8` feature** | as QuickJS-NG; an isolate in 1.7 ms (RES §3.1) | 1.25 | +47.7 MB, prebuilt library downloaded at build time (design §11.2) | desktop | §3.4's tests |
| **the browser's engine** (web) | reload the source | 1.03–1.25 (JavaScriptCore and V8, measured through bun and node) | none | web | §3.4's tests |
| **Cranelift from the typed IR** | 50–70 µs per function (§5.2) | 1.23 | +4.92 MB (measured) | desktop, Android; not iOS, not the web | a third code generator to fuzz against the other two |

rustc already gives the release code within the time the developer needs to switch to the game, and the language's runtimes give instant reloads at interpreter or JIT speed; Cranelift would buy a faster edit of very large modules at the cost of a third backend (derived; §10).

### 5.2 Cranelift

- **Targets.** "Cranelift has four backends: x86-64, aarch64 (aka ARM64), s390x (aka IBM Z) and riscv64" ([cranelift/README.md](https://github.com/bytecodealliance/wasmtime/blob/main/cranelift/README.md)); it also emits Pulley, wasmtime's portable interpreter bytecode (crate feature `pulley`, `cranelift-codegen` 0.137.1). It has no WebAssembly backend, so it cannot JIT in a browser. wasmtime uses it as its optimising compiler beside Winch (a baseline compiler) and Pulley; RES measured a module's instantiation at 4.0–5.7 ms with Cranelift, which compiles eagerly, and 1.7 ms with Winch (RES §3.1).
- **Compile speed (measured).** The kernel (288 bytes of x86-64) built through `cranelift-frontend` and compiled with `cranelift-jit`: median 49.6 µs per function at `opt_level = none`, 69.6 µs at `speed`, 109 µs with the IR verifier on (its default); the first function 140–280 µs; finalising 200 functions (memory protection) 13–23 µs. `none` and `speed` gave the same code and speed here: the IR came from typed operations already in SSA form.
- **Code quality.** 1.23× the rustc-compiled loop on the kernel; both are scalar (LLVM did not vectorise this loop either, checked in the disassembly). Its README cites a third-party paper: generated code "~2% slower than that of V8 (TurboFan), and ~14% slower than WAVM (LLVM)", compiling "approximately an order of magnitude faster" than LLVM (the paper is Xu and Kjolstad's copy-and-patch paper, [arXiv:2011.13127](https://arxiv.org/abs/2011.13127)). `rustc_codegen_cranelift` uses it as a rustc backend for faster debug builds ("This has the potential to improve compilation times in debug mode", [README](https://github.com/rust-lang/rustc_codegen_cranelift)), distributed as the nightly component `rustc-codegen-cranelift-preview` on Linux, macOS and x86_64 Windows; it was not installed here, so its effect on §2.3 was not measured.
- **Code memory.** `cranelift-jit`'s default provider maps anonymous read-write memory, writes the code, then makes it read-execute (`region::protect`) when definitions are finalised (`src/memory/system.rs`, `mod.rs`), and leaks it by default "to have function pointers remain valid for the remainder of the program's life"; it has no `MAP_JIT` path. Hardened macOS needs the matching entitlement or a custom `JITMemoryProvider` (§7).
- **No deoptimisation.** A statically typed subset needs no speculation, so compiled code never bails out to the interpreter; a changed function is compiled again and its pointer swapped between frames, and systems return each frame, so no on-stack replacement is needed (derived). Tiering, if wanted, is per function at entry: interpreted until compiled (derived).

### 5.3 Other code generators, in brief

- **Copy-and-patch** stitches machine-code templates compiled ahead of time: "two orders of magnitude faster than LLVM -O0", with code "14% faster than LLVM -O0" ([arXiv:2011.13127](https://arxiv.org/abs/2011.13127)). CPython's JIT uses it, with "a build-time dependency on LLVM", and is "about as fast as the existing specializing interpreter" ([PEP 744](https://peps.python.org/pep-0744/)). Cranelift's 50–70 µs per function is already negligible for development, so its speed buys nothing here, and it needs clang-built templates per target (derived).
- **dynasm-rs** is a run-time assembler for x86/x64, aarch64 and riscv ([README](https://github.com/CensoredUsername/dynasm-rs)) with no IR or register allocation; Wasmer's Singlepass is built on it (`lib/compiler-singlepass/Cargo.toml`) and RES measured Singlepass at 3× Cranelift's chunk-pass time (RES §3.1). A template JIT per target for luna's IR is more work than Cranelift for slower code (derived).
- **Pulley**: Cranelift → Pulley bytecode would give one compiler for a JIT and a portable interpreter, but RES measured Pulley 6× slower than wasmi (RES §4).

## 6. Fallback: a Rust interpreter for the typed IR

Only needed if the language's interpreter is too slow for hot-updated code (§4.1). The bench's interpreters run the kernel's IR over f64 registers with the row loop as one instruction (`for row in chunk`), validated at load so registers and columns are read without bounds checks:

| dispatch | instructions per row | native | wasm32 on V8 | wasm32 on JavaScriptCore |
|---|---:|---:|---:|---:|
| `match` loop, plain instructions | 21 | 2.20 ms | 2.78 ms | 2.86 ms |
| `match` loop, two superinstructions (`a * b + c` rounded twice; a range test with branch) | 15 | 1.17 ms | 1.55 ms | 1.74 ms |
| tail-call threading (handler pointers in the code, each handler calls the next) | 15 | **0.82 ms** | stack overflow | stack overflow |

- **Superinstructions** cut dispatches by 29% and time by 47%; the register form needs no operand stack (wasmi's move to register bytecode made it "roughly 80-100% faster", wasmi 0.32.0 CHANGELOG).
- **Tail-call threading needs guaranteed tail calls.** Natively LLVM turns each handler's final call into a jump (sibling-call optimisation), 1.4× faster than the match loop; stable Rust cannot require it (`become` is unstable, [tracking issue #112788](https://github.com/rust-lang/rust/issues/112788)), and nightly's `become` gave the same 0.82 ms. In wasm32 the build without the `tail-call` feature overflows as expected; built with `+tail-call`, LLVM emitted `return_call_indirect` in the straight-line handlers but a plain `call_indirect` in the two that branch (the range test and the loop), which still overflow V8's and JavaScriptCore's stacks. RES saw wasmi's tail-call build overflow in Chrome the same way (RES §3.2). wasmi 2.0 uses tail-call dispatch only where "the target is known to support LLVM tail calls" and the build optimises without debug assertions, and falls back to a loop otherwise (`crates/wasmi/build.rs`); its `unstable` feature enforces tail calls with `become` (CHANGELOG 2.0.0). Stitch, which its README measures several times faster than the wasmi of that time, achieves it "by relying on sibling call optimisation", and its trampoline fallback "has not been implemented yet".
- **No inline caches**: with static types every field offset and call target is known at load; a reload re-resolves them (derived).
- **Fitted to luna:** a match-loop interpreter, superinstructions for the IR's frequent pairs, tail-call dispatch natively where verified; 5.6× the compiled code and 14× faster than QuickJS-NG on the kernel. It would be a second implementation of the subset's semantics, tested as §3.4 tests the compiled code.

## 7. What each platform allows

Official text, read 2026-11-14 (quotes below the table, keyed by the letters in it):

| platform | interpreter | JIT | compiled into the app | downloaded interpreted code (hot update) |
|---|---|---|---|---|
| **iOS, iPadOS** (App Store; the guidelines quoted also bind notarized iOS apps distributed outside it) | yes [L1] | **no**: the capability goes to entitled third-party browser engines in the EU and Japan [J1–J4]; LuaJIT disables its JIT on iOS [C1] | yes | **only within limits:** the DPLA allows interpreted code that keeps the app's purpose, bypasses no security feature and is no storefront [L1]; Guideline 2.5.2 forbids downloaded code "which introduces or changes features or functionality" [A1]; new features must be described for review [A3]; 4.7 names HTML5 and JavaScript mini apps and games as software outside the binary [A2] |
| **macOS**, App Store | yes | `MAP_JIT` with `allow-jit` under the Hardened Runtime [M1, M3]; no App Store rule on it found (unconfirmed) | yes | no "additional code … to add functionality" [A4], with [A1] and [L1] |
| **macOS**, notarized | yes | yes: the Hardened Runtime is required [M4], then `allow-jit` with `MAP_JIT` or `allow-unsigned-executable-memory` [M1–M3] | yes | no store rule (unconfirmed) |
| **Android**, Google Play | yes [G1] | yes: AOSP's SELinux policy lets apps map executable memory [D3]; the Play policy says nothing | yes, inside the package [D1] | yes, for code run by "a virtual machine or an interpreter" with indirect API access, never dex, JAR or `.so` [G1, G2] |
| **Windows, Linux** | yes | yes (a packaged Windows app declares `codeGeneration` [X2]) | yes | no OS rule; the Microsoft Store forbids changing "described functionality … through any form of dynamic inclusion of code" [X1] |
| **Web** | yes | no native code; WebAssembly generated at run time compiles [W1], as .NET's jiterpreter and v86 do [W3]; a page with a CSP needs `'wasm-unsafe-eval'` [W2]; Safari's engine JIT-compiles WebAssembly except where JIT is off, as in Lockdown Mode [W4] | yes (the one wasm module) | yes; only the page's CSP applies |
| **Xbox** | yes [C4] | **no** [C3] | yes [C2, C3] | mods may not become executables through "JIT, script compilation etc" [C4]; developer-pushed script updates unconfirmed |
| **PlayStation, Switch** | yes, by third-party evidence: LuaJIT builds only its interpreter for them [C1] | **no** by the same evidence [C1, C5]; the platform holders' text is not public (unconfirmed) | yes [C1, C2] | unconfirmed (certification requirements are not public) |

- [A1] App Review Guidelines 2.5.2 (page "Last Updated: October 16, 2026"): "Apps should be self-contained in their bundles, and may not read or write data outside the designated container area, nor may they download, install, or execute code which introduces or changes features or functionality of the app, including other apps."
- [A2] 4.7: "Apps may offer certain software that is not embedded in the binary, specifically HTML5 and JavaScript mini apps and mini games, streaming games, chatbots, and plug-ins." 4.7.2: "Your app may not extend or expose native platform APIs or technologies to the software without prior permission from Apple."
- [A3] 2.3.1(a): "All new features, functionality, and product changes must be described with specificity in the Notes for Review section of App Store Connect …"; 2.5.19: "Don’t include any hidden, dormant, or undocumented features in your app".
- [A4] 2.4.5(iv), Mac App Store: "They may not download or install standalone apps, kexts, additional code, or resources to add functionality or significantly change the app from what we see during the review process."
- [L1] Apple Developer Program License Agreement 3.3.1(B) (updated October 29, 2026): "Except as set forth in the next paragraph, an Application may not download or install executable code. Interpreted code may be downloaded to an Application but only so long as such code: (a) does not change the primary purpose of the Application by providing features or functionality that are inconsistent with the intended and advertised purpose of the Application (b) does not bypass signing, sandbox, or other security features of the OS; and (c) for Applications distributed on the App Store, does not create a store or storefront for other Applications."
- [J1–J4] Alternative browser engines (EU; Japan from iOS 26.2): Apple provides "just-in-time compilation, multiprocess support, and more" to authorised browser engines; BrowserEngineKit's web content extension sets the "Allow execution of JIT-compiled code entitlement". An Apple DTS engineer: "the ability to JIT is governed by a managed capability that’s aimed at third-party browser developers" (developer forums thread 785697, a forum post, not documentation).
- [M1–M4] `com.apple.security.cs.allow-jit`: "whether the app may create writable and executable memory using the MAP_JIT flag. … The Hardened Runtime disallows this by default"; `allow-unsigned-executable-memory`: "writable and executable memory without the restrictions imposed by using the MAP_JIT flag"; "Porting just-in-time compilers to Apple silicon": without the entitlement "calls using that flag return an error", and "The pthread_jit_write_protect_np() function isn’t available on iOS"; Hardened Runtime: "To upload a macOS app to be notarized, you must enable the Hardened Runtime capability."
- [G1, G2] Google Play, Device and Network Abuse: "an app may not download executable code (such as dex, JAR, .so files) from a source other than Google Play. This restriction does not apply to code that runs in a virtual machine or an interpreter where either provides indirect access to Android APIs (such as JavaScript in a webview or browser)." "Apps or third-party code, like SDKs, with interpreted languages (JavaScript, Python, Lua, etc.) loaded at run time (for example, not packaged with the app) must not allow potential violations of Google Play policies."
- [D1–D3] Android 10: "Apps should load only the binary code that's embedded within an app's APK file"; Android 14: "all dynamically-loaded files must be marked as read-only"; AOSP `private/app.te`: "# WebView and other application-specific JIT compilers" / "allow appdomain self:process execmem;" (no statement on JIT in the developer documentation was found).
- [C1] LuaJIT install page: "Due to restrictions on consoles, the JIT compiler is disabled and only the fast interpreter is built" (PS4, PS5, PS Vita, Xbox 360, Xbox One, Switch), and "the JIT compiler is disabled for iOS, because regular iOS Apps are not allowed to generate code at runtime."
- [C2] Unity 6000.6, scripting backends: IL2CPP has the "Widest support and required for iOS and most consoles."
- [C3] Microsoft GDK, .NET on Xbox (2026-09-28): "XBOX consoles don't permit JIT compilation, so a .NET title that ships to console must be NativeAOT-compiled."
- [C4] Xbox requirement XR-018 1.7 (2026-07-22): "Console games only: UGC may not contain standalone executables or be constructed in such a way that an intermediary step (JIT, script compilation etc) would output an executable file."
- [C5] MonoGame, preparing for consoles: "Generating code at runtime … is also forbidden by console manufacturers."
- [W1–W3] MDN: "The WebAssembly.compile() static method compiles WebAssembly binary code into a WebAssembly.Module object"; "If a page has a CSP header and 'wasm-unsafe-eval' isn't specified in the script-src directive, WebAssembly is blocked from loading and executing on the page." ASP.NET Core Blazor: "The JIT interpreter optimizes execution of interpreter bytecodes by replacing them with tiny blobs of WebAssembly code." v86: "Machine code is translated to WebAssembly modules at runtime". [W4] WebKit (JetStream 3 post, 2026-03-31): "JavaScriptCore has three execution tiers for WebAssembly: BBQ and OMG are the JIT tiers, as described above, but there is also an interpreter tier, IPInt"; JIT-less configurations are "a requirement in some contexts for security reasons (e.g. when Lockdown Mode is enabled)".
- [X1, X2] Microsoft Store Policies 7.20 §10.2.2; Windows app capability `codeGeneration`, which "allows apps to access the following functions which provide JIT capabilities to apps."

What it means for luna (derived):

- **Compiled-in Rust is allowed everywhere**; on iOS and consoles it is linked into the binary (the rlib path of §2.4). A JIT is a development tool on desktop (and possible on Android), never part of a shipped iOS or console build; on the web, code generation means WebAssembly, and TypeScript there already runs on the browser's own JIT.
- **iOS hot updates** fit the DPLA as interpreted code, but 2.5.2 and 2.3.1 put anything that adds or changes features through review: hot updates suit fixes and tuning of reviewed features, shipped as source for QuickJS-NG, never as native code. How App Review applies 2.5.2 to game hot updates in practice is unconfirmed.
- **Android** allows the same interpreted updates and a development JIT; downloaded native code is out.
- **Consoles:** ship compiled; script hot updates there depend on certification rules that are not public.

## 8. Size and startup

| backend | native, stripped | wasm32 | startup |
|---|---|---|---|
| compiled Rust (generated module) | 19.3 KB of code for 40 systems; a `cdylib` adds about 0.43 MB of std | 25.8 KB for 40 systems (5.2 KB gzipped) | `dlopen` 0.02–0.07 ms after a 0.07–1 ms copy (§2.5) |
| QuickJS-NG | +1.19 MB (measured; RES +1.30 MB) | +1.11 MB, 406 KB gzipped (design §11.1) | 0.7 ms per context (design §11.3) |
| V8 | +47.7 MB (RES §3.3) | – (the browser's engine) | 1.7 ms per isolate (RES §3.1) |
| Cranelift JIT, x86-64 only | +4.92 MB (measured: `cranelift-codegen`, `-frontend`, `-jit`, `-module`, `-native`) | cannot run | 50–110 µs per function (§5.2) |
| fallback interpreter (§6) | small: the bench's whole wasm module, both interpreters, kernels and `libm` included, is 79 KB (a full Wasm interpreter, wasmi: +1.29 MB native, +1.65 MB wasm, RES §3.3) | as natively | validation only |

## 9. Method

- **Kernel** (in the JavaScript the transformer produces; the Python, Rust and IR versions are the same loop):

  ```js
  for (let i = 0; i < n; i++) {
    const x = px[i] + vx[i] * dt;
    const y = py[i] + vy[i] * dt;
    if (x < 0 || x > 100) vx[i] = -vx[i]; else px[i] = x;
    if (y < 0 || y > 100) vy[i] = -vy[i]; else py[i] = y;
  }
  ```

  over four `Float32Array` columns of 100,000 rows (`px[i] = (7i mod 100) + 0.5`, `py[i] = (13i mod 100) + 0.25`, `vx[i] = ((i mod 17) − 8) · 0.75`, `vy[i] = ((i mod 23) − 11) · 0.5`), `dt = 1/60`; one frame is one pass. A checksum is the FNV-1a hash of every column's 32-bit words after 60 frames.
- **Paths.** Rust: the loop over slices with JavaScript semantics (f64, `as f32` on store) and in `f32`, `#[inline(never)]`, cargo's release profile. Cranelift: `cranelift-frontend` builds `fpromote`, `fmul`, `fadd`, `fcmp`, `fdemote` per axis; `cranelift-jit` with `cranelift-native`'s host ISA. Interpreters: §6. QuickJS-NG: rquickjs 0.14 with `disable-assertions`, the kernel evaluated as a script, one `frame()` call timed from Rust. node, bun and python3 time each frame with their own clocks. wasm32: the same Rust crate as a `cdylib` for `wasm32-unknown-unknown` (Rust's default features; again with `-C target-feature=+tail-call`), instantiated directly, without wasm-bindgen.
- **Edit loop** (§2.3): a Python generator writes N systems; cargo builds with `CARGO_NET_OFFLINE=true` and its own target directory per profile; an edit changes one system's bound; the shadow copy, `dlopen` and lookup are timed from Rust with `libloading`.
- **Not used:** luna's own crates (nothing of luna was built). The harness was a throwaway outside the repository; its build directories were deleted after the runs.

## 10. Recommendations for the design ticket

1. **One typed IR, one emitter, the language's interpreter as the reference.** Front end (oxc for TypeScript) → subset checker and typed IR → Rust emitter. The interpreter runs the source itself; the IR exists for the Rust side (and a later Cranelift or fallback interpreter, which would consume the same IR). The subset's semantics are the language's, and QuickJS-NG with luna's runtime is the reference implementation every compiled module is tested against.
2. **Emit the language's semantics through a small runtime crate** with one function per row of §3.2 that differs from Rust; reject what is not in the table. Strings in compiled code only as symbols and messages (gameplay data is POD components and symbols, design §5.3); a full UTF-16 string type only if the subset grows into string-heavy code. An `f32` spelling (`Math.fround`, or a typed alias the checker expands to it) emits native `f32` arithmetic with unchanged results (§2.2).
3. **`libm` for every transcendental** in generated Rust, never std's methods; `luna.math` for every interpreted run of a module that also ships compiled, not only `platform` modules; both pinned to one `libm` version (§3.3).
4. **Equivalence tests are part of the backend:** every module test interpreted and compiled with equal snapshot hashes; a differential fuzzer over the subset with edge values that also checks the emitted code never panics; the test262 subset for admitted built-ins (§3.4).
5. **Builds:** one generated crate per script module, a `cdylib` natively (shadow-copy reload, unchanged host) and an rlib linked into the web module and into iOS and console builds. Generated crates build at `opt-level = 0` or 1 during development (0.1–0.3 s per edit at module scale) and with the release profile for shipping; no LTO in development.
6. **Development loop:** instant reload on the language's runtime (QuickJS-NG everywhere, V8 behind `v8`, the browser's engine on the web), and rustc plus reload for the compiled code. **No Cranelift JIT now;** reconsider if rebuilds of real modules pass about a second, starting from the same IR (§5).
7. **iOS hot update:** ship modules compiled; a downloaded newer source of a module runs on QuickJS-NG in its place (state is in the Registry, so the switch happens at the module's reload), under the conditions of §7. Equivalence (rec. 4) is what makes the switch safe; speed is the interpreter's (§4.1), so hot updates suit gameplay logic, not 100k-row systems.
8. **No custom interpreter or JIT unless measurements of a real game ask for it.** If one is built, §6's design: register IR, superinstructions, match-loop dispatch everywhere and tail-call dispatch only natively where verified, until `become` is stable.

## 11. Not measured, and unconfirmed

- The web build's link time with generated modules (luna was not built); Luau, Lua and C# runtimes on this kernel (not in the crate cache, not installed); `rustc_codegen_cranelift` on the edit loop (component not installed); nightly `become` in wasm32 (the nightly toolchain has no wasm32 standard library here).
- JavaScriptCore without JIT was measured through bun on Linux; iOS's system JavaScriptCore runs its own build on Apple's libm (its `Math` bits there are unconfirmed).
- Whether `dlclose` unmaps a library with thread-local destructors (§2.5).
- Platform text: the PlayStation and Switch rules on JIT and on downloaded scripts (not public; only third-party evidence, §7); developer-pushed script updates on any console; how App Review applies 2.5.2 to game hot updates in practice; a Mac App Store rule on JIT; the iOS `dynamic-codesigning` entitlement, which Apple's public documentation does not name (WebKit's build script grants it to its web content process for SDKs before 17.4, `Source/WebKit/Scripts/process-entitlements.sh`); a statement on JIT in Android's developer documentation (only the AOSP SELinux policy, §7).

## 12. Sources

- Measurements: the throwaway harness described in §9 (Cranelift 0.137.1, `cranelift-jit` 0.137.1, rquickjs 0.14.0, `libm` 0.2.16, `libloading` 0.8.9 from the local crate cache; rustc 1.99.1 and nightly 1.101.0 `2d20b42b8`; node 24.20.0 with V8 13.6.233.17; bun 1.4.2 with WebKit `2e2aa22`; CPython 3.14.4).
- luna: `docs/design/scripting.md`; `docs/research/scripting.md`, `scripting-aot.md`; `crates/luna-app/src/hot/native.rs`; `crates/luna-abi/src/lib.rs`; root `Cargo.toml`.
- Cranelift: `cranelift-codegen`, `cranelift-jit` 0.137.1 sources (`src/memory/system.rs`, `src/memory/mod.rs`, `Cargo.toml` features), and `region` 3.0.2; https://github.com/bytecodealliance/wasmtime/blob/main/cranelift/README.md; wasmtime `c52bc6d` (2026-11-14): `fuzz/fuzz_targets/differential.rs`, `fuzz/fuzz_targets/cranelift-fuzzgen.rs`; https://github.com/rust-lang/rustc_codegen_cranelift (Readme.md).
- Interpreters: https://github.com/wasmi-labs/wasmi `000f81b` (2026-11-14): `CHANGELOG.md` (0.32.0, 2.0.0, 2.0.1), `crates/wasmi/build.rs`, `crates/wasmi/Cargo.toml`; https://github.com/makepad/stitch `a875fdb` (README.md); https://github.com/wasmerio/wasmer `lib/compiler-singlepass/Cargo.toml`; https://github.com/CensoredUsername/dynasm-rs (README.md).
- Copy-and-patch: H. Xu, F. Kjolstad, "Copy-and-Patch Compilation", https://arxiv.org/abs/2011.13127; https://peps.python.org/pep-0744/.
- Rust: https://doc.rust-lang.org/reference/expressions/operator-expr.html (overflow, numeric cast, compound assignment); https://doc.rust-lang.org/reference/items/functions.html#unwinding; https://doc.rust-lang.org/rustc/platform-support/wasm32-unknown-unknown.html; https://rust-lang.github.io/rfcs/3514-float-semantics.html; https://github.com/rust-lang/rust/issues/112788; https://github.com/rust-lang/rfcs/issues/1862; https://github.com/rust-lang/rfcs/pull/1573.
- ECMAScript: ECMA-262 2027 draft, https://tc39.es/ecma262/ (§7.1.8 ToInt32, §7.2.12 IsLessThan note 2, §21.3.2 Math, §21.3.2.25–29, §25.1.3.17 NumericToRawBytes); https://github.com/tc39/test262.
- Floating point: P. Roux, "Innocuous Double Rounding of Basic Arithmetic Operations", Journal of Formalized Reasoning 7(1), 2014, https://jfr.unibo.it/article/view/4359.
- Other languages: https://docs.python.org/3/library/stdtypes.html; https://www.lua.org/manual/5.4/manual.html; https://luau.org/syntax/; https://learn.microsoft.com/en-us/dotnet/csharp/language-reference/language-specification/types.
- Apple: App Review Guidelines, https://developer.apple.com/app-store/review/guidelines/ (Last Updated October 16, 2026: 2.3.1, 2.4.5, 2.5.2, 2.5.19, 4.7); Apple Developer Program License Agreement, https://developer.apple.com/support/terms/apple-developer-program-license-agreement/ (3.3.1(B), updated October 29, 2026); https://developer.apple.com/support/alternative-browser-engines/ and https://developer.apple.com/support/alternative-browser-engines-jp/; https://developer.apple.com/documentation/browserenginekit/protecting-code-compiled-just-in-time; https://developer.apple.com/forums/thread/785697; https://developer.apple.com/documentation/bundleresources/entitlements/com.apple.security.cs.allow-jit; https://developer.apple.com/documentation/bundleresources/entitlements/com.apple.security.cs.allow-unsigned-executable-memory; https://developer.apple.com/documentation/apple-silicon/porting-just-in-time-compilers-to-apple-silicon; https://developer.apple.com/documentation/security/hardened-runtime.
- Google and Android: https://support.google.com/googleplay/android-developer/answer/9888379 (redirects to answer/16559646, Device and Network Abuse); https://developer.android.com/about/versions/10/behavior-changes-10#execute-permission; https://developer.android.com/about/versions/14/behavior-changes-14#safer-dynamic-code-loading; https://android.googlesource.com/platform/system/sepolicy/+/refs/heads/main/private/app.te.
- Consoles: https://luajit.org/install.html; https://docs.unity.com/en-us/engine/6000.6/manual/programming-environment/scripting-backends/intro; https://learn.microsoft.com/en-us/gaming/gdk/docs/gdk-dev/pc-dev/tutorials/get-started-with-custom-engine/gc-get-started-dotnet; https://learn.microsoft.com/en-us/gaming/gdk/docs/store/policies/xr/xr018; https://docs.monogame.net/articles/getting_started/preparing_for_consoles.html.
- Web and Windows: https://developer.mozilla.org/en-US/docs/WebAssembly/Reference/JavaScript_interface/compile_static; https://developer.mozilla.org/en-US/docs/Web/HTTP/Reference/Headers/Content-Security-Policy/script-src; https://learn.microsoft.com/en-us/aspnet/core/blazor/hosting-models; https://github.com/copy/v86; https://webkit.org/blog/17899/introducing-the-jetstream-3-benchmark-suite/; https://learn.microsoft.com/en-us/windows/apps/publish/store-policies (7.20, §10.2.2); https://learn.microsoft.com/en-us/windows/apps/package-and-deploy/app-capability-declarations.
- Runtimes: https://quickjs-ng.github.io/quickjs/supported_platforms, https://quickjs-ng.github.io/quickjs/diff; https://github.com/DelSkayn/rquickjs (README); https://developer.apple.com/documentation/javascriptcore and WebKit `Source/JavaScriptCore/jit/ExecutableAllocator.cpp`; https://v8.dev/blog/jitless; https://github.com/denoland/rusty_v8 (README); https://github.com/facebook/hermes (`static_h`: README.md, doc/JIT.md, API/hermes_abi/README.md); https://peps.python.org/pep-0730/; https://docs.python.org/3.14/using/ios.html; https://peps.python.org/pep-0011/; https://peps.python.org/pep-0776/; https://pyodide.org/en/stable/usage/downloading-and-deploying.html; https://docs.python.org/3.14/whatsnew/3.14.html; https://micropython.org; https://www.lua.org/manual/5.5/readme.html; https://www.lua.org/about.html; https://github.com/mlua-rs/mlua (README); https://luau.org/performance; https://github.com/luau-lang/luau (`CodeGen/src/CodeAllocator.cpp`); https://create.roblox.com/docs/luau/native-code-gen; https://learn.microsoft.com/en-us/dotnet/maui/macios/interpreter; https://learn.microsoft.com/en-us/aspnet/core/blazor/webassembly-build-tools-and-aot; https://learn.microsoft.com/en-us/dotnet/core/tutorials/netcore-hosting; https://learn.microsoft.com/en-us/dotnet/core/compatibility/maui/11/mono-embedding-apis; https://learn.microsoft.com/en-us/dotnet/core/deploying/native-aot/libraries; https://docs.unity3d.com/Manual/il2cpp-introduction.html.
