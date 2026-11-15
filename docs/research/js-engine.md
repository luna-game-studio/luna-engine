# A JavaScript engine of luna's own, modeled on QuickJS, for ECMAScript 2026

Research ticket #459 of map #396. The human's direction (2026-11-14, night): luna implements its own JavaScript execution engine modeled on QuickJS, then gives it a JIT, and keeps its own JavaScript-to-Rust compiler ("我现在有一个新的想法，直接参考quick实现执行引擎，再为其添加jit能力，同时我的编译器也还要有"), anchored to the latest official edition ("你需要锚定一个最新的ES正式版本来完成这些"), ECMAScript 2026. Two corrections the same night: the base and reference is the **official QuickJS** by Fabrice Bellard, not QuickJS-NG ("不要ng，从官方"), and **V8 has no role in the plan** ("不需要v8过渡期"): until luna's engine replaces it, scripts keep running on what is built today (QuickJS-NG through rquickjs; V8 behind the off-by-default feature `v8`).

Questions: what does ES2026 require, and how do the candidates conform to it (§1, §2.3, §3.4)? What is official QuickJS, by its own numbers (§2)? What would each option cost: (a) fork official QuickJS (C) and extend it, (b) reimplement official QuickJS's design in Rust, (c) build on an existing Rust engine (§3)? How does each meet luna's embedding needs (§4) and how fast can each run as an interpreter (§5)? Can the engine's parser, bytecode or IR be the compiler's front end, and what becomes the differential tests' reference (§6)? Recommendation (§7), a rough slice plan (§8) and the decisions the user must make (§9).

Builds on [`scripting.md`](scripting.md) (RES: runtimes measured on luna's chunk loops), [`script-language-prior-art.md`](script-language-prior-art.md) (#398: QuickJS-NG against Boa, §2.6), [`script-language-backends.md`](script-language-backends.md) (#399: interpreters against compiled Rust on one kernel, a typed interpreter, platform rules), [`script-language-engine-contract.md`](script-language-engine-contract.md) (#397: the `Engine` seam), [`docs/design/scripting.md`](../design/scripting.md), [`docs/design/compiled-scripts.md`](../design/compiled-scripts.md) and ADRs 0022, 0023, 0042, 0044. Their numbers are cited, not repeated. Sibling: #460 (a JIT for this engine).

Notes: researched 2026-11-14. Nothing was built or run: builds on this machine are offline and shared. Sources are the engines' repositories at the commits in §11, their release notes, the ECMA-262 17th edition, TC39's proposal list, test262.fyi's published data and two published benchmark data sets. Lines were counted on shallow clones with a small script: "lines" are physical lines, "code" excludes blank lines and comment-only lines; files and directories whose name contains `test` or `bench` are left out, so inline unit tests remain (counts are ±5%). "Derived" marks a conclusion drawn from cited facts; "unconfirmed" marks a claim without a primary source. Benchmark scores are the publishers' own, on their machines.

---

## TL;DR

- **ES2026 is ES2025 plus seven additions**: `Array.fromAsync`, `Error.isError`, `Math.sumPrecise`, `Uint8Array` base64/hex, `Iterator.concat`, `JSON.parse` source text access (`JSON.rawJSON`), and `Map`/`WeakMap` `getOrInsert`/`getOrInsertComputed`. Temporal, `using`/`DisposableStack`, `Atomics.pause` and four iterator proposals are finished too, but for **ES2027**. test262 has no edition tags; an ES2026 suite is a pinned commit filtered by feature tags (§1).
- **Official QuickJS is the most conformant engine on test262.fyi today**: 98.9% of all 53,795 tests (master `e585640`, 2026-11-10), above JavaScriptCore (98.8%), SpiderMonkey (98.4%) and V8 (97.7%); 99.2% of the ES2026 core scope (built-ins, language, Annex B without post-2026 proposals), against QuickJS-NG 98.9%, Boa 98.0%, Kiesel 96.0%, Nova 91.2%. Its latest release (**2026-06-04**) has six of the seven ES2026 additions; master has all seven, Temporal, Intl and `using` (§2.3).
- **Its size**: 77,038 lines of C for the engine at the 2026-06-04 release (`quickjs.c` alone 61,197; 5,212 lines are generated Unicode tables), 81,773 on master, plus 78,081 lines of Temporal and Intl (37,484 of them generated data) that Bellard added in one commit on 2026-10-10 as "experimental AI coded". First release 2019-07-09; 93% of the 601 commits are Bellard's and Charlie Gordon's. The 2026-06-04 release is "42% faster than the previous release" on bench-v8, and scores 1,696 on V8-v7 against QuickJS-NG 0.18.0's 792 in one public run (§2).
- **The Rust engines, by their own trees and test262.fyi**: Boa, 8.3 years, 284 contributors, 191k lines, 95.5% overall, V8-v7 about one sixth of QuickJS's; Nova, 4.2 years, 33 contributors, 158k lines on the oxc parser, 76.8%; Brimstone, 4 years, one author, 122k lines, claims all of ES2026 but `SharedArrayBuffer`/`Atomics` (not independently run); **quickjs-oxide**, a safe-Rust rewrite of QuickJS 2026-06-04 started 2026-07-10, 4 months, 4 contributors, 113k lines, 97.5% of QuickJS's own test262 scope and 0.96× QuickJS's V8-v7 score, with five deliberate deviations (no `with`, direct `eval` as indirect, one realm, no `Symbol.species`, no `Symbol.unscopables`) (§3).
- **Size of option (b)**: 90–130k lines of Rust code (derived from the four Rust engines). Time: quickjs-oxide reached QuickJS's scope and speed in four months with agent guides in its repository; Brimstone took one person four years; Boa took eight years and a community and is still at one sixth of QuickJS's speed. Speed parity is a property of the design (NaN-boxing, shapes, small allocations), not of the language (§3.5, §5).
- **Sharing with the compiler is (b)'s decisive advantage.** QuickJS compiles tokens straight to bytecode with no syntax tree, so (a) leaves two parsers; a Rust engine on oxc (which passes 100% of test262's parser tests) parses with the compiler's parser, and its number conversions, `Number::toString`, UTF-16 comparison and `libm` can be the very functions `luna-script-rt` gives compiled code, so the two forms share one implementation of those semantics (§6).
- **Recommendation: (b)**, luna's own engine in Rust, following official QuickJS's object model, strings, atoms, reference counting with cycle removal, regular-expression and Unicode libraries and embedding hooks, with three departures the JIT and the compiler need: oxc as the front end, register bytecode with inline caches and feedback slots, and luna's deterministic limits. ECMA-262 decides correctness; test262 at a pinned commit and official QuickJS as a differential oracle check it. **V8 leaves in the first slice; QuickJS-NG leaves at the switch** (§7, §8). The user decides the option, the conformance scope, Intl and Temporal, memory management, bytecode, code reuse, `unsafe`, the web and the test262 pin (§9).

---

## 1. ECMAScript 2026

### 1.1 The edition

ECMA-262 17th edition, "ECMAScript® 2026 Language Specification", June 2026 ([Ecma](https://ecma-international.org/publications-and-standards/standards/ecma-262/); HTML at [262.ecma-international.org/17.0](https://262.ecma-international.org/17.0/index.html)); the human dates its approval by the Ecma General Assembly 2026-06-30. Its Introduction says "This Ecma Standard defines the ECMAScript 2026 Language. It is the seventeenth edition"; its per-edition summary stops at ES2025 (read 2026-11-14), so what ES2026 added is read from the text and from TC39's list of finished proposals ([finished-proposals.md](https://github.com/tc39/proposals/blob/main/finished-proposals.md), "Expected Publication Year"):

| ES2026 addition | test262 feature | stage 4 | in the 17th edition's text |
|---|---|---|---|
| `Array.fromAsync` | `Array.fromAsync` | 2025-05 | yes |
| `Error.isError` | `Error.isError` | 2025-05 | yes |
| `Math.sumPrecise` | `Math.sumPrecise` | 2025-07 | yes |
| `Uint8Array` to/from base64 and hex | `uint8array-base64` | 2025-07 | yes (`Uint8Array.fromBase64`) |
| Iterator sequencing (`Iterator.concat`) | `iterator-sequencing` | 2025-11 | yes |
| `JSON.parse` source text access (`JSON.rawJSON`, `JSON.isRawJSON`, the reviver's context) | `json-parse-with-source` | 2025-11 | yes |
| Upsert (`Map`/`WeakMap` `getOrInsert`, `getOrInsertComputed`) | `upsert` | 2026-01 | yes |

**Not ES2026** (finished, but expected in 2027 in the same list): Temporal, Explicit Resource Management (`using`, `await using`, `DisposableStack`), `Atomics.pause`, Joint Iteration (`Iterator.zip`), Iterator chunking, `Iterator.prototype.includes`, `Iterator.prototype.join`. The 17th edition's text has no `DisposableStack`, and its only "Temporal" strings are grammar names of the `Date` string format (checked).

ES2025 (16th edition) added the `Iterator` global and helpers, `Set` methods, JSON modules and import attributes, `RegExp.escape`, regular-expression modifiers, `Promise.try`, `Float16Array` and `Math.f16round` (its Introduction), and duplicate named capture groups (finished-proposals). ES2024 added resizable and transferable `ArrayBuffer`s, `Object.groupBy`/`Map.groupBy`, `Promise.withResolvers`, the RegExp `v` flag, `Atomics.waitAsync` and well-formed strings (test262.fyi's feature-to-edition map, `controller/generate.js`).

### 1.2 A test262 for ES2026

test262 tags tests by feature, not by edition. Three ways to pin it:

| commit | date | what it is |
|---|---|---|
| `6eec1ac9ee` | 2026-06-29 | the last commit before the edition's approval |
| `91c7075936` | 2026-10-29 | official QuickJS master's pin (`Makefile` `TEST262_COMMIT`) |
| `2e58f87d83` | 2026-11-11 | test262.fyi's run of 2026-11-14 (used in this document) |

Official QuickJS runs a recent commit and selects features in `test262.conf`: 200 feature lines, eight skipped (`canonical-tz`, `decorators`, `import-defer`, `legacy-regexp`, `ShadowRealm`, both `source-phase-imports`, `tail-call-optimization`), and a known-failure list (`test262_errors.txt`, 19 lines on master, 58 at the 2026-06-04 release). Tests are corrected after an edition ships, so a recent commit filtered by features is the better pin than the snapshot of June (derived; decision 9.9).

**The ES2026 core scope used below**: test262.fyi's `built-ins`, `language` and `annexB` directories at `2e58f87d83` (48,797 tests), minus the directories that test post-2026 proposals (5,619 tests: `built-ins/Temporal`, the `DisposableStack`s, `SuppressedError`, `ShadowRealm`, `AbstractModuleSource`, `Iterator.zip`/`zipKeyed`, `chunks`, `windows`, `includes`, `join`, `Atomics.pause`, `Promise.allKeyed`/`allSettledKeyed`, `Symbol.dispose`/`asyncDispose`, the immutable `ArrayBuffer` methods, `Error.prototype.stack`, `language/statements/using` and `await-using`, `import-defer`, `import-bytes`, decorators), leaving **43,178 tests**. `intl402` (ECMA-402, a separate standard), `staging` and `harness` are left out. It is directory-level: a post-2026 test filed elsewhere stays in (derived, approximate).

## 2. Official QuickJS, the baseline

### 2.1 Design

From its manual (`doc/quickjs.texi`, "Internals") and source (bellard/quickjs `e585640`):

- **Compiler**: "generates bytecode directly with no intermediate representation such as a parse tree"; several passes then rewrite the bytecode (variable and label resolution, peephole). **Stack-based** bytecode, "simple and generates compact code"; 250 opcodes plus 19 used only between passes (`quickjs-opcode.h`); each function's maximum stack size computed at compile time.
- **Values**: 32-bit integers or doubles, "fast paths for the 32-bit integer case". NaN-boxing was 32-bit only; on master it is on for "common 64 bit targets (faster and reduced memory usage)" (`e621135`, 2026-10-31), on arm64 only on macOS (`809cf73`).
- **Strings** are 8-bit or 16-bit arrays ("random access to characters is always fast"); **atoms** are 32-bit unique strings, half the range immediate integers, 251 predefined (`quickjs-atom.h`); **shapes** are shared between objects; arrays without holes and typed arrays have fast paths.
- **Memory**: "Reference counting is used to free objects automatically and deterministically. A separate cycle removal pass is done when the allocated memory becomes too large", using "only the reference counts and the object content, so no explicit garbage collection roots" (`gc_decref`, `gc_scan`, `gc_free_cycles`).
- **Calls**: "The system stack holds the Javascript parameters and local variables": a JavaScript call recurses on the C stack.
- **Libraries of its own**: `libregexp` (backtracking with an explicit stack, compiled to bytecode, "about 15 KiB" of x86 code, polls the interrupt handler while matching), `libunicode` (compressed tables generated by `unicode_gen.c`), `dtoa.c` (number printing and parsing, 2025), a BigInt "optimized for small numbers" (2025-04-26).
- **No inline caches and no JIT.** Its `TODO` lists "property access optimization on the global object, functions, prototypes" among optimization ideas.

### 2.2 Size and history

| | 2020-01-05 | 2021-03-27 | 2026-06-04 (latest release) | master `e585640` (2026-11-10) |
|---|---:|---:|---:|---:|
| engine (`quickjs.c`, `libregexp`, `libunicode`, `dtoa`, `cutils`, headers) | 62,897 | 65,559 | **77,038** | 81,773 |
| of which `quickjs.c` | – | – | 61,197 | 65,793 |
| Temporal (`temporal/`, 4,091 lines of time-zone data) | – | – | – | 26,566 |
| Intl (`intl/`, 33,393 lines of locale data) | – | – | – | 51,515 |

- **Releases** (`Changelog`): first public release 2019-07-09; eight more in 2019, seven in 2020, 2021-03-27; then a gap to 2023-12-09; 2024-01-13; 2025-04-26 (bignum extensions removed, new BigInt, `WeakRef`, column numbers); 2025-09-13 (JSON modules, import attributes, RegExp `v` flag and modifiers, `RegExp.escape`, `Float16Array`, `Promise.try`, `Error.isError`); **2026-06-04** (resizable `ArrayBuffer`s, `ArrayBuffer.prototype.transfer`, iterator helpers, `Set` methods, upsert, `Math.sumPrecise`, duplicate named groups, base64/hex; a custom small-block allocator, "11% faster on bench-v8", and micro-optimizations, "30% faster"). How long QuickJS was developed before 2019-07-09 is not public (unconfirmed).
- **Since 2026-06-04 on master** (125 commits): Temporal and Intl, "experimental AI coded … no external dependency" (`97f64ef`, 2026-10-10, +69,094 lines in 39 files), `Array.fromAsync` (`ec87e1a`), explicit resource management (`0709d6b`, `c4f63e1`), `Atomics.waitAsync`, `Iterator.zip`, chunking, `includes`, `join`, `Promise.allKeyed`, immutable `ArrayBuffer`s, import text and bytes, NaN-boxing on 64-bit. No release yet: `VERSION` says 2026-06-04.
- **People**: 601 commits since the GitHub import of 2020-09-06; Fabrice Bellard 517 (two spellings) and Charlie Gordon 44, so 93%; 19 contributors in all. Commits per year: 49 (2023), 112 (2024), 253 (2025), 172 (2026 to date). MIT licence.
- **What it claims** ([bellard.org/quickjs](https://bellard.org/quickjs/), read 2026-11-14): "supports the ES2025 specification", "Passes nearly 100% of the ECMAScript Test Suite tests when selecting the ES2025 features", "The complete life cycle of a runtime instance completes in less than 300 microseconds", "367 KiB of x86 code for a simple hello world program" (the manual says 210 KiB).

### 2.3 Conformance

test262.fyi, run of 2026-11-14 at test262 `2e58f87d83` on an M4 Mac (test262-fyi/data `50857b3`): all 53,795 tests, and the ES2026 core scope of §1.2:

| engine (version run) | all tests | ES2026 core scope (43,178) | intl402 (3,394) |
|---|---:|---:|---:|
| **official QuickJS** (`e585640`) | **53,201 (98.9%)** | **42,844 (99.23%)** | 3,385 |
| JavaScriptCore (326707) | 53,152 (98.8%) | 42,877 (99.30%) | 3,341 |
| SpiderMonkey (162.0a1) | 52,961 (98.4%) | 42,622 (98.71%) | 3,389 |
| V8 (16.0.28) | 52,538 (97.7%) | 42,414 (98.23%) | 3,357 |
| QuickJS-NG (`947ffe4`, 0.18.0) | 44,924 (83.5%) | 42,682 (98.85%) | 23 |
| Boa (`bea404d`) | 51,372 (95.5%) | 42,314 (98.00%) | 2,684 |
| Porffor (alpha 23) | 51,104 (95.0%) | 41,256 (95.55%) | 3,351 |
| Kiesel (0.5.0-dev.40) | 51,001 (94.8%) | 41,439 (95.97%) | 2,726 |
| Nova (`591bf7b`) | 41,337 (76.8%) | 39,392 (91.23%) | 26 |

Per feature, tests passed (test262.fyi `meta.json`; a test is counted under each feature it carries):

| feature | tests | QuickJS | QuickJS-NG | Boa | Nova | Kiesel |
|---|---:|---:|---:|---:|---:|---:|
| **ES2026**: `Array.fromAsync` | 95 | 95 | 95 | 95 | 0 | 90 |
| `Error.isError` | 12 | 12 | 12 | 12 | 0 | 12 |
| `iterator-sequencing` | 40 | 40 | 40 | 40 | 3 | 39 |
| `json-parse-with-source` | 22 | 21 | 21 | 22 | 0 | 22 |
| `Math.sumPrecise` | 10 | 10 | 10 | 10 | 10 | 10 |
| `uint8array-base64` | 71 | 71 | 71 | 65 | 8 | 60 |
| `upsert` | 72 | 72 | 72 | 64 | 23 | 72 |
| **ES2025**: `iterator-helpers` | 412 | 412 | 412 | 412 | 211 | 407 |
| `set-methods` | 193 | 193 | 193 | 193 | 35 | 193 |
| `regexp-modifiers` | 230 | 230 | 230 | 230 | 114 | 230 |
| `regexp-duplicate-named-groups` | 19 | 19 | 19 | 14 | 1 | 19 |
| `Float16Array` | 51 | 51 | 51 | 44 | 11 | 51 |
| `import-attributes` / `json-modules` | 101 / 14 | 100 / 13 | 100 / 13 | 89 / 13 | 76 / 2 | 95 / 13 |
| **ES2024**: `resizable-arraybuffer` | 471 | 471 | 450 | 456 | 438 | 468 |
| `regexp-v-flag` | 187 | 187 | 187 | 187 | 57 | 187 |
| `Atomics.waitAsync` | 101 | 101 | 0 | 46 | 48 | 44 |
| **ES2027**: Temporal | 6,737 | 6,728 | 0 | 6,567 | 620 | 6,578 |
| explicit resource management | 483 | 480 | 480 | 93 | 92 | 474 |

- **Release against master**: of ES2026's seven additions, the 2026-06-04 release lacks only `Array.fromAsync` (master `ec87e1a`, 2026-10-13); `JSON.parse` source text access (`d7ae12a`, 2026-03-23) and `Iterator.concat` (`4bd485d`, 2025-11-15) predate it. test262.fyi runs master, so the table is master's.
- **The jump**: test262.fyi's history has official QuickJS at 82.2% on 2026-10-09 and 96.9% on 2026-10-11, the day after the Temporal and Intl commit (Temporal alone is 6,737 tests), then 98.9% on 2026-11-14 (`history.json`).
- **What QuickJS-NG's 83.5% is**: the core language and built-ins are within 0.4 points of official QuickJS (98.85% against 99.23%); the gap is Intl, Temporal and `Atomics.waitAsync`, which NG does not implement.

### 2.4 Speed

- **V8-v7** (higher is better), ahaoboy/js-engine-benchmark `ubuntu.json` (updated 2026-11-14; the machine is the project's CI runner, unconfirmed): official QuickJS 2026.06.04 **1,696**; quickjs-oxide 1,629; Hermes 0.12.0 1,986; QuickJS-NG 0.18.0 **792**; Kiesel 467; Boa 0.22.0 265; V8 16.0 with its JIT 55,411. Boa's own nightly runs (boa-dev/data `bench/results/score.json`, 30-day medians to 2026-11-14): Porffor 3,409, V8 `--jitless` 2,625, QuickJS 1,226, SpiderMonkey without JIT 789, Kiesel 412, Duktape 374, Boa 226.
- **Bellard**: the 2026-06-04 release is "42% faster than the previous release based on the bench-v8 score" (bellard.org); master adds NaN-boxing on 64-bit and inlined equality and relational cases (`445624b`, `088cf5e`).
- **On luna's own kernel** official QuickJS was not measured. QuickJS-NG takes 16.3 ms per 100k rows (#399 §4.1, i5-14490F); official QuickJS scores 2.1× NG on V8-v7 above, so it is probably faster on luna's loops too, by an unmeasured factor (derived).

### 2.5 Embedding hooks, and their limits for luna

The C API has what luna's sandbox uses on QuickJS-NG today (`quickjs.h`): `JS_SetMemoryLimit`, `JS_SetMaxStackSize`, `JS_SetInterruptHandler` (polled every 10,000 checkpoints, `JS_INTERRUPT_COUNTER_INIT`), `JS_NewArrayBuffer` with a free callback and `JS_DetachArrayBuffer` (columns in place), `JS_NewContextRaw` and `JS_AddIntrinsicEval` (a context without a compiler). Master adds immutable `ArrayBuffer`s, which could carry read-only columns (`1d3ae04`, derived). Where it falls short of luna's rules:

- **Stack depth is native bytes.** JavaScript calls recurse on the C stack (§2.1), so `JS_SetMaxStackSize`'s limit is reached at a depth that depends on the compiler, the platform and the build (native against wasm32): a sandboxed module could fault with `LIMIT` on one target and not another (derived).
- **Fuel is where the engine polls.** "BigInt interrupt-bypass CPU DoS" (bellard/quickjs#546, 2026-08-06) is one case of long built-in work that the counter does not see; a deterministic fuel unit needs every long-running built-in (sort, regular expressions, BigInt, `repeat`, `join`) to charge it (derived).
- **C's memory safety**, in fresh code especially: a "Security audit of QuickJS" (#610, 2026-11-09) listed buffer overflows in the new Intl code, fixed the next day (`681f105`, `3cbe3f2`, `e585640`); heap overflows in `add_fast_array_element` (#601) and in Proxy `ownKeys` and `TypedArray.sort` on 32-bit hosts (#535, #536).
- **Toolchains.** Windows builds are "preliminary … thru cross compilation on a Linux host with the MingGW tools" (manual); no MSVC support was found (one `_MSC_VER` guard). Temporal and Intl need `__int128` and are disabled on 32-bit hosts (`bcb9ad1`), including wasm32 (derived). luna's web module is `wasm32-unknown-unknown`, which has no libc: rquickjs builds QuickJS-NG for it with a vendored wasi-libc and by "pretend[ing] we're emscripten" (rquickjs-sys 0.14.0 `build.rs:197-206`).
- **One maintainer.** 93% of commits are its two authors' (§2.2).

### 2.6 QuickJS-NG, for comparison

QuickJS-NG forked in November 2023 (quickjs-ng/quickjs, created 2023-11-01; 145 contributors; v0.18.0 2026-11-01; `quickjs.c` 65,038 lines). Its own account of the difference ([quickjs-ng.github.io/quickjs/diff](https://quickjs-ng.github.io/quickjs/diff)): developed in the open, "a new release every 2 months", each PR "tested in over 50 configurations", test262 on every change, CMake, Windows "a first class citizen" with MSVC, and V8's `Error.captureStackTrace`/`prepareStackTrace`. luna embeds it today through rquickjs 0.14 (NG 0.16.2).

Why luna would not take it, beyond the human's direction: since the fork, the two have diverged, and NG did not receive Bellard's 2025–2026 work: half official QuickJS's V8-v7 score (792 against 1,696) and no Intl, Temporal or `Atomics.waitAsync` (§2.3, §2.4). For option (a) that is the lesson: a fork that changes the engine deeply (a JIT, register bytecode, luna's fuel) stops receiving upstream's work, as NG did (derived).

## 3. The options

### 3.1 (a) Fork official QuickJS (C) and extend it

- **What exists**: everything ES2026 needs, at 99.2% of the core scope; on V8-v7 faster than every interpreter in §2.4 but Hermes and V8's Ignition; MIT.
- **luna's work**: a `-sys` crate and a safe layer of its own (rquickjs binds QuickJS-NG; its API differs, §2.6); the `wasm32-unknown-unknown` build (a libc shim as rquickjs-sys has); a Windows build (MSVC unsupported upstream); luna's deterministic limits inside the C (§2.5); keeping in step with about 170–250 upstream commits a year.
- **The JIT later** would be written in C inside a 65,793-line `quickjs.c` built around a stack bytecode, the C stack for calls and no inline caches (§2.1): a deep change that ends the ability to take upstream's commits (derived from §2.6).
- **Risks**: C memory safety (§2.5), one maintainer upstream, two parsers in luna (§6), a C toolchain on every target.

### 3.2 (b) Reimplement official QuickJS's design in Rust

- **What it is**: a new crate following QuickJS's object model, atoms, shapes, 8/16-bit strings, integer and double fast paths, reference counting with cycle removal, `libregexp` and `libunicode` (ported, MIT), `dtoa`'s algorithms, and the same embedding hooks; ECMA-262 decides correctness and official QuickJS is the oracle for what the specification leaves to the implementation. Departures are decisions (§9): the front end, the bytecode form, inline caches, the limits.
- **What exists to reuse**: oxc's parser and semantic analysis (already in luna at 0.158); `libm` (already in luna); `ryu-js` (Boa's ECMAScript number-to-string); `xsum` (Boa and Nova use it for `Math.sumPrecise`); `temporal_rs` for ES2027's Temporal ("powering Temporal in Boa, Kiesel, and V8", [Boa blog, 2025-09-24](https://boajs.dev/blog/2025/09/24/temporal-release)); `regress` (Apache-2.0, "targets the EcmaScript 2018 standard regexp syntax" plus the `v` flag; its README names no step limit, unconfirmed in its source).
- **Size**: §3.5.
- **Risks**: the long tail of conformance; speed parity is not automatic (Boa, §5); `unsafe` in the collector and value representation; each new edition is luna's work (ES2027 adds Temporal's 6,737 tests).

### 3.3 (c) An existing Rust engine

| | **Boa** | **Nova** | **Brimstone** | **quickjs-oxide** |
|---|---|---|---|---|
| repository, commit | boa-dev/boa `bea404d` (v0.22, 2026-08-28) | trynova/nova `591bf7b` (0.3.0, 2025-08-19) | Hans-Halverson/brimstone `cfbea08` (no release) | pocket-nexus/quickjs-oxide `4429168` (v0.4.1, 2026-10-22) |
| started; commits; contributors | 2018-08-08; 3,961; 284 | 2022-08-24; 856; 33 | 2022-11-19; 1,321; 1 | 2026-07-10; 944; 4 |
| engine lines (code) | 191,434 (126,860): engine, parser, AST, GC, interner, strings, macros | 158,144 (116,751) | 121,695 (92,407) | 113,190 (96,906): core, regexp, front end |
| licence | MIT or Unlicense | **MPL-2.0** | MIT | MIT |
| parser | its own (`boa_parser`) | **oxc** 0.124 | its own | its own |
| bytecode, values | register VM (since 0.21); NaN-boxed (#398 §2.6) | spec-shaped; Rust enums with 32-bit heap handles, "instead of using NaN-boxing" | "heavily inspired by the design of V8's Ignition" | register bytecode lowered from stack code, inline caches, NaN-boxed |
| memory | thread-local mark-sweep (`boa_gc`) | typed arenas "compacted during garbage collection" | "Compacting garbage collector, written in *very* unsafe Rust" | mark-sweep on heap growth; `unsafe_code = "forbid"` in every crate |
| regular expressions; Temporal; Intl | `regress`; `temporal_rs`; ICU4X | oxc's regex parser and the `regex` crate (feature `regexp`); `temporal_rs` (optional); none | its own; `temporal_rs`; ICU4X | its own; none; none |
| test262 | 95.5% all, 98.0% ES2026 core (fyi) | 76.8% all, 91.2% core (fyi) | ">97% of the ECMAScript language in test262" (README; not on fyi) | 97.462% of QuickJS 2026-06-04's scope, 79.8% of all variants (its runner; not on fyi) |
| ES2026 | complete but for gaps in base64 and upsert | largely missing (§2.3) | "All features up to ES2026 … except" `SharedArrayBuffer` and `Atomics` | QuickJS 2026-06-04's feature set |
| V8-v7 | 226–265 | not in either run | not in either run | 1,629 (QuickJS 1,696) |
| sandbox | stack, recursion and loop limits; no heap limit; `!Send` (#398 §2.6) | unconfirmed | unconfirmed | interrupt from any thread, heap cap, register-file limit |
| stated status | "experimental" | "Interpreter performance is also a goal, but not yet a high priority" | "Not ready for use in production" | five deviations by decision (below) |

- **quickjs-oxide** is option (b) attempted by others: "A JavaScript engine written entirely in safe Rust, with zero `unsafe`, that targets the behavior of QuickJS 2026-06-04", with a differential suite against QuickJS and an `AGENTS.md`/`CLAUDE.md` in the repository. Its deviations, decided 2026-10-16 (`docs/deviations.md`): `with` is a `SyntaxError`, nothing reads `Symbol.unscopables` or `Symbol.species`, direct `eval` runs as indirect eval, a runtime has one realm; 1,870 test262 variants fail by decision. luna already rejects `with` and string `eval` in script modules (ADR 0042), but an engine without them does not conform to ES2026.
- **Others**: Kiesel is Zig, not Rust, and links QuickJS's `libregexp`, the Boehm collector, ICU4X and `temporal_rs` (its README; 115,629 lines of Zig; 94.8% on fyi). Yavashark (Sharktheone/yavashark, one author since 2024-03, 254,433 lines across two interpreters, swc's parser) states "~81% of the entire test262 suite". Porffor compiles ahead of time and has no interpreter (#398 §2.3). LibJS (Ladybird, C++) had no result in this fyi run.
- **Building on one** means forking it (luna's needs change its core) or upstreaming (its maintainers decide). Boa is the mature one but five to six times slower than QuickJS on V8-v7 with no heap limit and `!Send`; Nova shares luna's parser but is at 91% and not yet fast; Brimstone is one author's, unreleased and unmeasured by others; quickjs-oxide is four months old, departs from ES2026 by decision and has its own parser (derived).

### 3.4 What each option starts from

| | (a) official QuickJS fork | (b) Rust, QuickJS's design | (c) Boa | (c) quickjs-oxide fork |
|---|---|---|---|---|
| ES2026 core scope at the start | 99.23% | 0 | 98.00% | 97.5% of QuickJS's scope, minus the deviations |
| interpreter speed at the start (V8-v7) | 1,696 | – | 265 | 1,629 |
| parser shared with `luna-tsc` | no | yes (oxc) | no | no (replaceable) |
| memory safety | C | Rust, `unsafe` by decision | Rust | safe Rust |
| JIT later | in a forked C core | in Rust, designed for it | in a large foreign core | in Rust, register bytecode and ICs exist |

### 3.5 Size of the work

Person-time behind each engine (§2.2, §3.3):

| engine | to reach | time | people | lines (code) |
|---|---|---|---|---|
| official QuickJS | 99.2% core; V8-v7 behind only Hermes and Ignition among interpreters | first release 2019-07-09; private work before unknown; 7 years since | 2 (93% of commits) | 77,038 C, plus 78,081 for Temporal and Intl "AI coded" in 2026 |
| Boa | 98.0% core, 1/6 of QuickJS's speed | 8.3 years | 284 | 191,434 (126,860) |
| Nova | 91.2% core | 4.2 years | 33 | 158,144 (116,751) |
| Brimstone | ES2026 but SAB/Atomics, by its README | 4.0 years | 1 | 121,695 (92,407) |
| Kiesel (Zig) | 96.0% core | 2023–2026 (copyright years) | 1 main | 115,629 (77,188) |
| quickjs-oxide | 97.5% of QuickJS's scope, 0.96× its speed | 4.1 months | 4 | 113,190 (96,906) |

Derived estimates for (b):

- **Lines**: 90–130k lines of Rust code (the Rust engines' 92–127k for comparable scope; QuickJS's dense C is 63k code lines without its tables), plus the test262 and oracle harnesses. Without Intl and Temporal.
- **Time**: at quickjs-oxide's pace, about four to six months to ES2026's core at QuickJS's conformance, and one to two more for luna's embedding and the switch (§8); at Brimstone's pace without agents, three to four person-years for one experienced engine author. quickjs-oxide is one data point by a team whose methods beyond its agent guides are not documented, so the shorter figure is low-confidence.
- **The last points are the slowest**: Boa went from 87.6% (2024-11) to 95.5% (2026-11) of all tests in two years of a large community's work (test262.fyi `history.json`).
- **(a) is weeks to a few months** to replace QuickJS-NG with official QuickJS behind luna's `Engine` seam (bindings, wasm32 and Windows builds, luna's limits), and then open-ended for a JIT in C (derived).

## 4. luna's embedding needs

What luna asks of an engine (`docs/design/scripting.md` §4.4, §6.1–§6.10, §7.3, §8.1; `docs/design/compiled-scripts.md` §4; ADRs 0022, 0023, 0042; `crates/luna-script/src/backend.rs`, `quickjs.rs`), option by option:

| need | today (QuickJS-NG) | (a) official QuickJS | (b) Rust, QuickJS's design | (c) |
|---|---|---|---|---|
| **The `Engine` seam**: evaluate, `load`, `run_chunks`, `invoke`, `serve`, `script_eval`, `call_script`, `refuel`, `replica`; one table of raw functions | `quickjs.rs`, 549 lines | the same, over a new binding | the same, as Rust calls without FFI | the same over each engine's API |
| **Deterministic fuel**: checkpoints at loop back-edges and calls, a granularity of 10,000, uncatchable stop → `LIMIT` | the interrupt handler | the same; built-ins that do not poll escape it (§2.5) | an instruction or back-edge count, charged by long built-ins, regular expressions and BigInt too; the same count natively and in wasm32 (derived) | Boa: loop-iteration limit, an instruction budget only in fuzz builds; quickjs-oxide: an uncatchable interrupt polled "about every thousand loop back-edges and calls" |
| **Memory cap** (`memory_mb`, 64 MiB default) | `JS_SetMemoryLimit` | the same | the engine's own accounting | Boa none; quickjs-oxide a heap cap |
| **Stack limit** | 512 KiB of native stack | native bytes: depth differs per target (§2.5) | a frame or register-file limit: the same depth everywhere (derived) | quickjs-oxide a register-file limit; Boa a recursion limit |
| **Columns in place**: external `ArrayBuffer`s over chunk columns, detached after the call; read terms read-only | `JS_NewArrayBuffer`, detach | the same; immutable buffers on master | slices behind `ArrayBuffer`s, detach, read-only flag | per engine |
| **Contexts**: one per script module, one per replica on each pool thread, a fresh one per `script.eval` (0.7–0.8 ms today, gate 0.79 ms) | rquickjs `parallel` | "less than 300 microseconds" per runtime; threads by locking as rquickjs does | a `Send` runtime per thread | Boa `!Send` |
| **Pruned globals**, `Date`/`Math.random` from the host, no compiler from strings where pruned | `PRUNE`, `JS_NewContextRaw` | the same | built in | per engine |
| **Promises** settled within the call | job queue drained | the same | the same | the same |
| **Positions**: `file:line:column` through source maps | NG's | columns since 2025-04-26 | oxc spans | per engine |
| **Math determinism**: transcendentals equal to compiled code's `libm` | `luna.math`, a JavaScript port of `libm`, in `platform` modules | the C library: `luna.math` stays | `libm` itself: the engine's `Math.sin` is compiled code's `libm::sin`, natively and in wasm32 (derived from #399 §3.3) | Rust std or own |
| **Targets**: Linux, Windows, macOS, Android, iOS (no JIT), `wasm32-unknown-unknown` in the engine's one web module | C via `cc`; wasm32 through a libc shim | the same, plus Windows without MSVC upstream | plain Rust on every target | Rust; Boa's wasm32 needs its `js` feature |
| **Size** | +1.19 MB native, +1.11 MB web (406 KB gzipped) | similar without Temporal and Intl (unmeasured) | unknown: a gate (§8) | Boa +7.96 MB native, +6.46 MB web |
| **Bytecode** never loaded from outside | source only | source only | source only | source only |

## 5. Speed

luna's measurements on its kernel (100k rows, four `Float32Array` columns; #399 §4.1, i5-14490F): QuickJS-NG 16.3 ms, CPython 13.9, JavaScriptCore without JIT 9.43, V8 `--jitless` 7.07, Luau's interpreter about 5 (derived from RES), a typed register interpreter 1.17, compiled Rust 0.209, V8 with its JIT 0.261.

What each option can reach as an interpreter (derived):

- **(a)** official QuickJS's own speed: above NG by about 2× on V8-v7 (§2.4); on luna's kernel unmeasured.
- **(b)** QuickJS's speed is reachable in Rust with QuickJS's kind of design: quickjs-oxide scores 0.96× QuickJS on V8-v7, and states 0.94× QuickJS's time on V8 v7's eight programs, 1.15× on Octane's fifteen and 0.99× on AWFY's fourteen (its README, release builds on one Linux machine). Boa, also Rust but with a different design, scores 0.16×. So the design decides, not the language.
- **The ceiling of a JavaScript interpreter** with inline caches is V8's Ignition: 2.1× QuickJS on Boa's V8-v7 runs (2,625 against 1,226), 2.3× faster than QuickJS-NG on luna's kernel (7.07 against 16.3 ms). A dynamic-language interpreter cannot approach the typed interpreter's 1.17 ms without types; that is the compiled form's job (ADR 0042).
- **Beyond the interpreter**: a JIT on desktop and Android (#460), none on iOS or consoles, on the web only by generating WebAssembly (#399 §7); compiled Rust everywhere.

What the engine must leave room for so #460 can add a JIT without rewriting it (derived; #460 decides): a bytecode a baseline compiler can translate one instruction at a time with the interpreter's frame layout (V8's Sparkplug "compiles from bytecode", and "creates and maintains a frame layout which matches the interpreter's frame", which "makes on-stack replacement (OSR) trivial", [v8.dev, 2021-05-27](https://v8.dev/blog/sparkplug)); per-site feedback slots and shapes with stable slot offsets; a value representation the generated code can test inline (NaN-boxing); and a memory model whose roots the generated code can keep (reference counts need no stack maps; a tracing collector needs them). QuickJS has none of the first two (§2.1).

## 6. Sharing with the compiler

`luna-tsc` parses with oxc 0.158 (`oxc_parser`, `oxc_semantic`), names and fingerprints functions over oxc's tree (`front.rs`), types them into its typed IR (`ir.rs`, `check.rs`) and emits Rust that calls `luna-script-rt` (`to_int32`, `js_round`, `num_to_string`, `min`/`max`, `libm`). The interpreted rest of a module runs on QuickJS-NG today, and QuickJS-NG with `luna.math` is the reference every compiled function is compared with (ADR 0042; `compiled-scripts.md` §11).

- **One parser.** oxc passes all 47,628 positive and 4,669 negative test262 parser tests, and its semantic pass 99.75% of the positive ones (oxc `tasks/coverage/snapshots/parser_test262.snap`, `semantic_test262.snap`, test262 `e4fbf577`). An engine whose front end is oxc parses a module exactly as `luna-tsc` does, gives its errors at the same positions, and takes the fingerprinted functions from the same tree; Nova shows the design works (oxc 0.124 in front of its bytecode). With (a), QuickJS parses tokens straight to bytecode (§2.1): two parsers that test262 says agree, but two (derived).
- **One meaning, by construction where it matters.** The rows of #399 §3.2 where JavaScript and Rust differ (ToInt32, `Math.round`, `min`/`max`, Number-to-string, UTF-16 order, evaluation order) are implemented once in a Rust crate that both the engine's built-ins and compiled code call; `Math`'s transcendentals are `libm` in both, so `luna.math` is needed only where the browser's engine runs. With (a) the engine's C keeps its own implementations, which the differential fuzzer must keep checking against `luna-script-rt` (derived).
- **The boundary.** Today values cross by bytes laid out by luna's signature (`compiled-scripts.md` §4.3), because compiled code must not point into QuickJS-NG's heap. In a Rust engine luna owns, a checked entry can be an engine native function, and compiled code could read engine values directly; whether it should is T4's question (#396: T4 waits for the engine design).
- **Below the tree.** The engine's bytecode is for any JavaScript; `luna-tsc`'s typed IR is for what luna can type. They share the front (scopes, bindings, captures, TDZ from `oxc_semantic`), not the IR. #460 decides whether a JIT starts from the bytecode with feedback (Sparkplug's way) or from the typed IR (#399 §5's Cranelift prototype).
- **The differential reference.** It becomes luna's engine on every target (natively and in the web module), as QuickJS-NG is today; the engine itself is held to test262 at the pinned commit and to official QuickJS at a pinned commit as an oracle, compared case by case as quickjs-oxide does against QuickJS. T3's fuzzer (#413) gains official QuickJS as a third column while both exist (derived).

## 7. Recommendation

**(b): luna's own JavaScript engine in Rust, modeled on official QuickJS.**

- **Follow QuickJS** in the object model (shapes, fast arrays, typed arrays), atoms, 8/16-bit strings, integer and double fast paths, NaN-boxed values, reference counting with QuickJS's cycle removal, `libregexp` and `libunicode` ported with their interrupt polling, number printing and parsing, the embedding hooks (memory, stack, interrupt, external buffers, contexts without a compiler), and, where the specification leaves a choice, QuickJS's observable behaviour.
- **Depart** where luna's other goals need it: oxc as the front end (§6); register bytecode with per-site inline caches and feedback slots (§5; QuickJS's bytecode is stack-based and it has no caches); fuel, memory and stack limits defined by luna and equal on every target (§4).
- **Conform to all of ES2026** (Annex B, `with`, direct `eval`, realms, `SharedArrayBuffer` and `Atomics` included): luna's pruning stays above the engine, as today. Intl and Temporal are left out (decision 9.4).
- **Check it two ways**: test262 at a pinned commit filtered to ES2026, and official QuickJS at a pinned commit as a differential oracle in the test suite (built natively, for tests only).
- **Keep the switch boring**: the engine is a fourth `Engine` behind luna's seam, runs every luna-script test and gate, then becomes the default; V8 goes first, QuickJS-NG at the switch (§8).

Why not (a): no shared parser, C in every target's build, and the JIT would fork it away from upstream, as NG's divergence shows. Choose (a) only if ES2026 conformance now matters more than owning the engine and its JIT. Why not (c): Boa is five to six times slower than QuickJS with no heap limit; Nova is at 91% and not yet fast; Brimstone and quickjs-oxide are young, single-team projects, the latter departing from ES2026 by decision; any of them would be forked into luna's own anyway. Read Brimstone and quickjs-oxide (both MIT) as references (decision 9.6).

The honest cost: 90–130k lines of Rust, five to eight months to the switch at the fastest pace observed (three to four person-years at a solo author's), and every later edition (ES2027's Temporal first) is luna's to implement.

## 8. Slice plan (rough)

| slice | what | gate to leave it |
|---|---|---|
| **E0** | **V8 removed**: feature `v8`, `src/v8.rs`, `Backend::V8`, its tests, gates and docs; an ADR superseding ADR 0023's and 0044's V8 status and #458's V8 role. Independent of the engine. | the default build unchanged; luna-script's suite passes on QuickJS-NG natively and on the browser backend in the smoke |
| E1 | Crate `luna-js` (name: decision 9.10): values, atoms, strings, objects and shapes, reference counting and cycle removal, the oxc front end to register bytecode for expressions, functions and control flow, the interpreter loop. The test262 runner (pinned commit, ES2026 feature filter, a skip list that may only shrink) and the QuickJS oracle harness. | test262 `language/expressions` and `statements` cores |
| E2 | The whole language: closures and TDZ, classes and private names, destructuring, spread, generators, `async`, modules and top-level `await`, exceptions, labels, Annex B, `with`, direct `eval`, realms. | test262 `language` ≥ 98% |
| E3 | Core built-ins: Object, Function, Array, String, Number (shared conversions, §6), Boolean, Symbol, Math (`libm`, `sumPrecise`), JSON with source text access, Error with `isError`, iterators, helpers and `concat`, Map/Set/WeakMap/WeakSet with set methods and upsert, Promise and jobs, Reflect, Proxy. | those directories ≥ 99% |
| E4 | Binary data and the rest: ArrayBuffer (resizable, transfer, external, detach, read-only), typed arrays with Float16, DataView, base64/hex, BigInt, RegExp (`libregexp` ported: `v` flag, modifiers, `escape`, duplicate groups), Date (host clock), WeakRef and FinalizationRegistry, `Array.fromAsync`, SharedArrayBuffer and Atomics. | ES2026 core scope ≥ 99% (official QuickJS 99.23%) |
| E5 | luna's backend: `Backend::Luna` behind `backend::Engine`; pruning, the raw table, columns in place, deterministic fuel, memory and stack, replicas, `script.eval`, positions, promises; the `wasm32-unknown-unknown` build in the engine's web module. | every luna-script test on it natively and in the browser smoke; no worse than QuickJS-NG measured on the same machine in the same run (today 17.1 ms per 100k-row frame against a 20 ms gate, `script.eval` 0.79 ms, +1.19 MB native, +1.11 MB web) |
| **E6** | **The switch**: luna's engine runs every interpreted script natively and in the web module (sandboxed and `script.eval`; trusted modules per decision 9.8); `luna-tsc`'s differential reference and T3's tests move to it; `luna-script-rt` and the engine share the semantic functions; **QuickJS-NG and rquickjs removed**; an ADR. | full workspace run; equal snapshot hashes interpreted and compiled |
| E7 | Interpreter speed: inline caches and feedback in use, superinstructions, fast paths, to official QuickJS's speed and toward Ignition's; then #460's JIT. | luna's kernel and V8-v7 against official QuickJS |
| later | ES2027 when it ships: explicit resource management, Temporal through `temporal_rs` (decision 9.4), the iterator proposals. | test262 features |

V8 leaves at E0, QuickJS-NG at E6. Until E6, scripts run on what is built today. T4 of the compiled form waits for E5's boundary.

## 9. Decisions for the user

1. **The option.** (a) fork official QuickJS (C); (b) luna's engine in Rust modeled on official QuickJS; (c) fork an existing Rust engine (Boa, Nova, Brimstone or quickjs-oxide). **Recommended: (b)** (§7). (a) is the choice if ES2026 conformance now outweighs owning the engine and its JIT.
2. **Conformance scope.** All of ES2026, including Annex B, `with`, direct `eval`, several realms, `SharedArrayBuffer` and `Atomics`; or ES2026 without what luna prunes or rejects (quickjs-oxide's choice: about 1,900 test262 variants fail by decision). **Recommended: all of ES2026**; the measure the user asked for is conformance, and the pruning stays luna's runtime's.
3. **The behavioural reference where ES2026 leaves a choice** (error messages, `stack`, property order of intrinsics): official QuickJS at a pinned commit (the 2026-06-04 release, or master for `Array.fromAsync`); or nothing beyond the specification. **Recommended: official QuickJS master at a pinned commit, re-pinned per slice**, so the oracle covers all seven ES2026 additions.
4. **Intl (ECMA-402) and Temporal (ES2027).** Leave both out; add Temporal through `temporal_rs` when ES2027 is targeted; or implement both as official QuickJS did (78,081 lines, 37,484 of them data). **Recommended: both out now, Temporal through `temporal_rs` later, Intl not planned**: player text is `luna.i18n`'s (ADR 0047), and Intl's data would add to the web module.
5. **Memory management.** QuickJS's reference counting with cycle removal; a non-moving mark-sweep over typed arenas (quickjs-oxide, all safe Rust); a moving collector (Brimstone, Nova). **Recommended: QuickJS's**: memory freed as soon as it dies keeps a sandboxed module's `memory_mb` peak close to its live data, and a JIT needs no stack maps for it (§5); its cost is a count update per value copy and careful `unsafe`.
6. **Code reuse.** Write everything; port QuickJS's `libregexp`, `libunicode` tables and `dtoa` algorithms (MIT) and read quickjs-oxide and Brimstone (MIT) as references; or fork one of them as a start. **Recommended: port QuickJS's libraries, read the two Rust engines, no fork**, with attribution in the crate's licence notes.
7. **Bytecode and caches.** QuickJS's stack bytecode without caches (faithful); register bytecode with per-site inline caches and feedback slots (V8 Ignition, Brimstone, quickjs-oxide, Boa). **Recommended: register bytecode with caches and feedback**: fewer dispatches (luna's typed interpreter, #399 §6; wasmi's register form "roughly 80-100% faster"), and what a baseline JIT starts from (§5).
8. **The web.** Trusted script modules keep running on the browser's engine (0.2 ms against 9.0 ms for an interpreter inside the web module on luna's loop, RES §3.2), with luna's engine for sandboxed modules and `script.eval`; or luna's engine for everything, for one engine everywhere. **Recommended: keep the browser's engine for trusted modules**; it is the page's engine, not V8 linked into luna.
9. **The test262 pin.** The last commit before ES2026's approval (`6eec1ac9ee`, 2026-06-29); or a recent commit filtered by ES2026's features (QuickJS's `91c7075936`, test262.fyi's `2e58f87d83`), moved forward deliberately. **Recommended: a recent commit with a feature filter**, so corrected tests count and results compare with test262.fyi.
10. **`unsafe` and the crate's name.** Forbid `unsafe` (quickjs-oxide), or allow it in one audited module (values, collector, dispatch) under fuzzing and Miri. **Recommended: allowed in one module**, because QuickJS-style reference counting over NaN-boxed pointers needs raw pointers; quickjs-oxide reaches QuickJS's speed without `unsafe`, but with arena indices and mark-sweep, so choosing that collector in 9.5 would make forbidding it possible. Name: `luna-js` unless the user prefers another.

V8's removal (E0) is the user's decision of 2026-11-14 and needs no choice beyond its timing; first is recommended, since nothing depends on it.

## 10. Not measured, and unconfirmed

- Nothing was built or run here. Official QuickJS, quickjs-oxide, Brimstone and Nova were not measured on luna's kernel, for size in the web module or for context start-up.
- Brimstone's and quickjs-oxide's conformance are their own runners' numbers; neither is on test262.fyi. The V8-v7 runs are the publishers' (ahaoboy's CI, Boa's nightly machine); their hardware is not stated.
- The ES2026 core scope is directory-level (§1.2).
- How long QuickJS was developed before its first release; how quickjs-oxide was developed beyond its agent guides; whether `regress` can stop a long match; whether official QuickJS builds with MSVC or clang-cl; Nova's and Brimstone's sandbox limits.
- The person-time estimates of §3.5 are derived from six projects of different scope and staffing.

## 11. Sources

- **ECMAScript**: ECMA-262 17th edition, https://262.ecma-international.org/17.0/index.html (read 2026-11-14) and https://ecma-international.org/publications-and-standards/standards/ecma-262/; TC39 proposals, https://github.com/tc39/proposals/blob/main/finished-proposals.md (read 2026-11-14); test262 commits `6eec1ac9ee` (2026-06-29), `91c7075936` (2026-10-29), `2e58f87d83` (2026-11-11), https://github.com/tc39/test262.
- **Official QuickJS**: https://github.com/bellard/quickjs at `e585640` (2026-11-10): `Changelog`, `VERSION`, `TODO`, `doc/quickjs.texi`, `quickjs.h`, `quickjs.c`, `quickjs-opcode.h`, `quickjs-atom.h`, `libregexp.c`, `Makefile`, `test262.conf`, `test262_errors.txt`; release commit `3d5e064` (2026-06-04); commits `97f64ef`, `ec87e1a`, `0709d6b`, `c4f63e1`, `d7ae12a`, `4bd485d`, `e621135`, `809cf73`, `bcb9ad1`, `1d3ae04`, `445624b`, `088cf5e`, `681f105`, `3cbe3f2`; issues #535, #536, #546, #601, #610; https://bellard.org/quickjs/ (read 2026-11-14).
- **QuickJS-NG**: https://github.com/quickjs-ng/quickjs (`947ffe4`, v0.18.0 2026-11-01); https://quickjs-ng.github.io/quickjs/diff; rquickjs-sys 0.14.0 `build.rs` as locked by luna.
- **Rust engines**: boa-dev/boa `bea404d` (`core/*/Cargo.toml`, workspace `Cargo.toml`); trynova/nova `591bf7b` (`README.md`, `nova_vm/Cargo.toml`, workspace `Cargo.toml`); Hans-Halverson/brimstone `cfbea08` (`README.md`, `Cargo.toml`, `tests/README.md`); pocket-nexus/quickjs-oxide `4429168` (`README.md`, `docs/status.md`, `docs/deviations.md`, `src/engine/api/README.md`, `AGENTS.md`); Sharktheone/yavashark `a1c921e` (`README.md`, `Cargo.toml`); codeberg.org/kiesel-js/kiesel `2741063` (`README.md`, `LICENSE`); repository creation dates, commit and contributor counts from the GitHub and Codeberg APIs (2026-11-14); https://boajs.dev/blog/2025/09/24/temporal-release; https://github.com/ridiculousfish/regress (README).
- **Conformance data**: test262-fyi/data, branch `gh-pages` at `50857b3` (2026-11-14): `index.json`, `meta.json`, `history.json`, per-directory files; `controller/generate.js` on `main` (feature-to-edition map).
- **Speed data**: https://github.com/ahaoboy/js-engine-benchmark `ubuntu.json` (2026-11-14); https://github.com/boa-dev/data `bench/results/score.json` (to 2026-11-14; medians derived over 30 days).
- **oxc**: https://github.com/oxc-project/oxc `tasks/coverage/snapshots/parser_test262.snap`, `semantic_test262.snap` (test262 `e4fbf577`), release `crates_v0.158.0` (2026-11-09).
- **JIT**: https://v8.dev/blog/sparkplug (2021-05-27).
- **luna**: `docs/design/scripting.md`, `docs/design/compiled-scripts.md`, ADRs 0022, 0023, 0042, 0044, 0047; `docs/research/scripting.md`, `script-language-prior-art.md`, `script-language-backends.md`, `script-language-engine-contract.md`; `crates/luna-script/src/backend.rs`, `quickjs.rs`, `Cargo.toml`; `crates/luna-tsc/src/lib.rs`, `front.rs`, `ir.rs`, `check.rs`; `crates/luna-script-rt/src/lib.rs`; map #396's comments of 2026-11-14.
