# luna's JavaScript engine: `luna-js`, its typed tier, and the web

Resolves the design ticket #461 of map #396. The decisions it turns into a design are the user's and the lead's of 2026-11-14 on #396 ("Decisions (user and lead)"), and the user's of 2026-11-15 that anchors the engine to ECMAScript 2025 where it was ECMAScript 2026 (ADR 0054); the evidence is the research of #459 ([a JavaScript engine of luna's own](../research/js-engine.md), "engine §n") and #460 ([a JIT for luna's JavaScript engine](../research/js-jit.md), "jit §n"), and the earlier [backends](../research/script-language-backends.md) ("backends §n") and [scripting](../research/scripting.md) ("RES §n") research. Written against [`scripting.md`](scripting.md) as built (S1–S13), [`compiled-scripts.md`](compiled-scripts.md) as built (T1–T3) and [`localization.md`](localization.md) (the ICU4X crates `luna-i18n` uses). Decision records: [ADR 0050](../adr/0050-luna-runs-javascript-on-its-own-engine-modeled-on-official-quickjs.md) (the engine), [ADR 0054](../adr/0054-luna-js-is-anchored-to-ecmascript-2025.md) (its edition), [ADR 0051](../adr/0051-luna-s-jit-is-a-typed-tier-that-compiles-what-the-compiler-types.md) (the typed tier), [ADR 0052](../adr/0052-on-the-web-trusted-scripts-run-on-the-browser-s-engine-and-sandboxed-ones-on-luna-js.md) (the web), [ADR 0053](../adr/0053-the-compiler-reads-javascript-as-tools-emit-it.md) (the compiler's input). Slices: [`js-engine-slices/`](js-engine-slices/) (§19).

Today luna interprets scripts on QuickJS-NG through rquickjs, natively and in the engine's wasm module, on V8 natively behind the off-by-default feature `v8`, and on the browser's engine for trusted modules on the web; `luna-tsc` compiles what it can type to Rust (T1–T3). This document replaces QuickJS-NG and V8 with `luna-js`, an engine of luna's own in Rust modeled on the official QuickJS, conforming to ECMAScript 2025 and ECMA-402 12th edition; gives luna a JIT that compiles what the compiler types; and says what changes for the compiler.

"luna's engine" alone would name the game engine; this document says `luna-js`.

## 0. The design in twelve points

1. **`luna-js` follows official QuickJS** (Bellard, master at a pinned commit): its object model, atoms, 8- and 16-bit strings, NaN-boxed values with an int32 fast path, reference counting with cycle removal, and its regular-expression, Unicode and number libraries ported (MIT). ECMA-262 and ECMA-402 decide correctness; QuickJS decides what they leave open (§1).
2. **Departures, each for a reason**: oxc as the front end, shared with `luna-tsc` (§4); register bytecode with feedback slots and inline caches (§5); luna's limits, counted the same on every target (§12); `Math`'s transcendentals are `libm`, the functions compiled code calls (§7).
3. **Scope: all of ECMAScript 2025** (Annex B, `with`, direct `eval`, realms, `SharedArrayBuffer`, `Atomics`, proper tail calls) **plus ECMA-402 12th edition** over the ICU4X crates `luna-i18n` uses (§9–§11). ES2026's seven additions wait until the baseline moves (§1.1, ADR 0054), and Temporal for ES2027. luna's pruning of script globals stays above the engine.
4. **Memory is QuickJS's**: reference counts free a value when it dies; a cycle pass, triggered by an accounted size equal on every target, removes cycles; weak collections are ephemerons. `unsafe` lives in one audited module (§6).
5. **One implementation of JavaScript's numbers**: the leaf crate `luna-js-num` holds ToInt32 and its kin, Number-to-string and string-to-number (QuickJS's `dtoa` ported) and the `libm` calls; `luna-js` and compiled code both call it (§7).
6. **Checked twice**: test262 at `2e58f87d83` (2026-11-11) filtered to ES2025's features and ECMA-402 12th edition's, with known failures that may only shrink; official QuickJS built for tests as a differential oracle (§14).
7. **Limits**: fuel charged at back-edges, calls and by every long built-in; memory as accounted size; stack as slots of the value stack and native re-entries. Out of fuel or memory ends the call uncatchably with `LIMIT`; the counts are the same natively and in wasm32 (§12).
8. **`luna.script` embeds it behind its `Engine` seam**: raw functions as native functions, columns as external buffers, a runtime per module, replica and eval, a context template copied for each new context (§13).
9. **The web** (ADR 0052): trusted modules on the browser's engine, sandboxed modules and `script.eval` on `luna-js` in the wasm module (§15).
10. **The typed tier** (ADR 0051): Cranelift natively and WebAssembly on the web lower the compiler's typed IR at load into an in-memory module library linked by fingerprint; on in development and editor builds, a project setting for shipping; none on iOS and consoles; sandboxed code interpreted only; untyped code gets inline caches, and a baseline JIT only past 2 ms a frame of untyped script time (§16).
11. **The compiler reads JavaScript** (ADR 0053), its reference becomes `luna-js`, and T4–T6 go on, unblocked: the boundary still copies by type (§17).
12. **Order**: V8 leaves in the first slice (E0); `luna-js` grows phase by phase to the switch, where QuickJS-NG leaves (Q2); Intl, speed, the typed tier and the compiler follow or run beside it. 55 new slices, about 143k lines (§19).

## 1. Anchors

### 1.1 The editions

- **ECMAScript 2025**: ECMA-262 16th edition, "ECMAScript® 2025 Language Specification", June 2025, approved by Ecma's 129th General Assembly in Geneva on 2025-06-25 ([Ecma](https://ecma-international.org/publications-and-standards/standards/ecma-262/), [262.ecma-international.org/16.0](https://262.ecma-international.org/16.0/), the Assembly's [press release](https://ecma-international.org/news/ecma-international-approves-new-standards-11/) of 2025-06-26). The user anchored `luna-js` to it on 2026-11-15, where this design first named ECMAScript 2026, because test262 does not fully cover ES2026 yet (ADR 0054). Its additions over ES2024, the newest things in scope, are the `Iterator` global with its helpers, the `Set` methods, import attributes and JSON modules, `RegExp.escape`, regular-expression modifiers and duplicate named groups, `Promise.try`, `Float16Array` with `DataView`'s `getFloat16` and `setFloat16` and `Math.f16round`, and global `var`s introduced by `eval` that can be redeclared (the edition's Introduction; TC39's [finished proposals](https://github.com/tc39/proposals/blob/main/finished-proposals.md), expected publication year 2025). Built-ins are clauses 19–29: the global object, fundamental objects, numbers and dates, text processing, indexed collections, keyed collections, structured data, managing memory, control abstraction, reflection, the memory model; Annex B adds what web browsers need.
- **ECMA-402 12th edition**, "ECMAScript® 2025 Internationalization API Specification", June 2025, approved by the same General Assembly ([Ecma](https://ecma-international.org/publications-and-standards/standards/ecma-402/), [402.ecma-international.org/12.0](https://402.ecma-international.org/12.0/)). Its clauses: locale and parameter negotiation (9), `Intl.Collator` (10), `DateTimeFormat` (11), `DisplayNames` (12), `DurationFormat` (13), `ListFormat` (14), `Locale` (15), `NumberFormat` (16), `PluralRules` (17), `RelativeTimeFormat` (18), `Segmenter` (19), and the locale-sensitive functions of `String`, `Number`, `BigInt`, `Date` and `Array` (20). The 13th edition has the same clauses and constructors.
- **Not now**: ES2026, when the baseline moves: the seven additions of ECMA-262 17th edition (`Array.fromAsync`, `Error.isError`, `Math.sumPrecise`, `Uint8Array` base64 and hex, `Iterator.concat`, `JSON.parse` source text access and `Map`/`WeakMap` upsert; engine §1.1) and what ECMA-402 13th edition adds (`Intl.Locale`'s locale info, `getCalendars` to `getWeekInfo` and `firstDayOfWeek`, its `variants`, and `Intl.PluralRules`'s `notation` and `compactDisplay`; read from the two editions' texts). Then everything finished for ES2027 (Temporal, explicit resource management, `Atomics.pause`, joint iteration, iterator chunking, `Iterator.prototype.includes` and `join`), and proposals not finished (decorators, `ShadowRealm`, import defer, source phase imports, legacy RegExp features, immutable `ArrayBuffer`s).
- **The baseline moves by a slice that says so**: it names the new edition here, moves that edition's tags in the test262 filter from out to in (§1.3), and adds the edition's features with their tests (ADR 0054).

### 1.2 Official QuickJS

The model and the oracle is github.com/bellard/quickjs at **`e585640`** (2026-11-10), master after the 2026-06-04 release, with Intl (engine §2.2). It implements more than `luna-js`'s scope: all seven ES2026 additions and, on master, much of ES2027. `luna-js` does not take those from it, and the oracle's comparisons leave them out (§14.2). The pin is recorded in `crates/luna-js/sources.toml` and moved deliberately, by a slice that says so and updates what the oracle compares.

| From QuickJS | What luna takes |
|---|---|
| Object model | shapes shared between objects, fast arrays without holes, typed arrays, exotic objects per class |
| Atoms | 32-bit interned property keys, array indices below 2^31 immediate |
| Strings | 8-bit (Latin-1) or 16-bit arrays, random access |
| Values | NaN-boxing (master enables it on 64-bit targets, `e621135`), int32 as its own tag |
| Memory | reference counting with `gc_decref` / `gc_scan` / `gc_free_cycles` |
| `libregexp` | the regular-expression compiler and backtracking matcher with an explicit stack |
| `libunicode` | case conversion, normalization, character classes, property tables and their generator |
| `dtoa.c` | Number-to-string in every radix and form, string-to-number |
| BigInt | the 2025 design, "optimized for small numbers" |
| Behaviour where ECMA-262 or ECMA-402 lets an implementation choose | property order of intrinsics, `Array.prototype.sort` with an inconsistent comparator, `Date.parse` of non-standard strings, implementation-defined limits a program can see |

| Departure | Why | Where |
|---|---|---|
| oxc parses; no single-pass compile from tokens | one parser with `luna-tsc`, its 100% of test262's parser tests | §4 |
| register bytecode, feedback slots, inline caches | fewer dispatches; what a baseline JIT translates | §5 |
| JavaScript calls do not recurse on the Rust stack; the stack limit counts slots | the same depth on every target | §5.2, §12 |
| fuel charged by every long built-in, not an interrupt counter | deterministic, and no built-in escapes it (engine §2.5) | §12 |
| memory counted as accounted size | the same cap and the same cycle passes natively and in wasm32 | §6.5 |
| `Math` transcendentals are `libm` | the bits compiled code computes, on every target | §7 |
| Intl over ICU4X | the crates luna ships; QuickJS's Intl carries its own data | §10 |
| proper tail calls | ECMA-262 requires them; QuickJS skips their tests | §5.2 |
| error messages, `stack` | luna's own text and format | §13.4 |

Brimstone (`cfbea08`) and quickjs-oxide (`4429168`), both MIT, are read as references for a Rust engine of this shape; no code is taken from them without attribution (engine §9.6).

### 1.3 test262

test262 at **`2e58f87d83`** (2026-11-11): the commit test262.fyi's run of 2026-11-14 used and the one T3 vendored its subset from. It is pinned in `sources.toml` with QuickJS.

- **In scope** for ES2025: `test/built-ins`, `test/language` and `test/annexB` whose every `features:` tag is in ES2025. The excluded tags are listed in `crates/luna-js/test262/features.toml`, one line each with the edition or status that keeps it out; the runner refuses a tag the file does not classify, so a new pin cannot slip a feature in or out unseen. Expected out: ES2026's seven (`Array.fromAsync`, `Error.isError`, `Math.sumPrecise`, `uint8array-base64`, `iterator-sequencing`, `json-parse-with-source`, `upsert`), kept out the same way as the ES2027 tags (Temporal, explicit resource management, `Atomics.pause`, joint iteration, chunking, `includes`, `join`, `Promise.allKeyed`, immutable `ArrayBuffer`, `Error.prototype.stack`) and the unfinished ones (decorators, `ShadowRealm`, import defer, source phase imports, import bytes, legacy RegExp, canonical time zones), plus `IsHTMLDDA`, which only browsers host. The tag names are test262's `features.txt` at the pin.
- **In scope for ECMA-402**: `test/intl402` whose tags are in the 12th edition (out: `Intl.Locale-info`, which the 13th edition added, `Intl.Era-monthcode`, which the 13th edition's text does not hold either, and the Temporal-dependent tests), and the locale-sensitive tests of `built-ins`.
- **What no tag separates**: test262 at the pin follows the current text of both standards, and part of what changed after the anchored editions carries no tag of its own. A correction to a feature ES2025 has is followed: where the 16th edition and a test at the pin differ, the test decides. ES2026 made thirteen such changes (the commits marked normative between tc39/ecma262's `es2025` and `es2026` tags, besides the seven proposals), among them Annex B's run-time errors for function-call assignment targets. A later edition's addition is kept out by its tests' paths, listed in `features.toml` like a tag: `intl402`'s tests of `Intl.Locale`'s `variants` and of `Intl.PluralRules`'s `notation` and `compactDisplay` (I1 lists them), and whatever the sweeps (M4, I7) find.
- `test/staging` and `harness` tests are out.
- **A test passes** when every mode it runs in passes (strict and sloppy, module, async).
- **Known failures** live in `crates/luna-js/test262/known_failures.toml`, each with a reason (`data` for a locale-data difference, `oracle` for a choice QuickJS makes otherwise, or the missing piece and the slice that brings it). A test that passes while listed fails the run, so the list only shrinks.

The research measured the directory-level core scope of ES2026, not ES2025, at 43,178 tests and official QuickJS at 99.23% of it (engine §1.2, §2.3). The seven additions' tags carry 322 of those tests, of which QuickJS passes 321 (engine §2.3, a test counted under each tag it carries), so at directory level the ES2025 scope is about 42,860 tests and QuickJS passes about 99.22% of it (derived, not measured). The feature-level filter above is narrower and is what luna counts: A3, which lands the runner, records the size of the ES2025 scope at the pin, and every later slice its counts in it.

## 2. Concepts

| Concept | Meaning | Where |
|---|---|---|
| `luna-js` | luna's JavaScript engine | crate `luna-js` |
| Runtime | one heap with its limits, job queue and atoms; `Send`, used by one thread at a time | `luna_js::Runtime` |
| Context | one realm (its intrinsics and global object) in a runtime | `luna_js::Context` |
| Context template | the intrinsics and a prelude (pruning, luna's runtime) evaluated once per process and copied for each new context; never written to disk | §13.3 |
| Native function | a Rust function a context exposes as a JavaScript function, with host data | §13.1 |
| Host hooks | what a runtime asks its embedder: module loading, the clock, the time zone, the default locale, unhandled rejections | §13.1 |
| Fuel | the work budget; one unit per back-edge and call, and charges by long built-ins | §12.1 |
| Accounted size | the bytes a runtime counts for memory caps and collection triggers, from fixed per-kind sizes equal on every target | §6.5 |
| Oracle | official QuickJS at the pin, built for tests only | §14.2 |
| Known failure | a test262 test in scope that fails, with its reason | §1.3 |
| Typed tier | the JIT: the compiler's typed IR lowered at load to machine code or WebAssembly | §16 |

## 3. The crates

| Crate | What | Ships |
|---|---|---|
| `luna-js` (new) | the engine | everywhere |
| `luna-js-num` (new, leaf) | ToInt32 and the other conversions, Number-to-string and string-to-number (`dtoa`), `Math`'s `libm` calls and the ECMA-262 corrections to them | everywhere, in `luna-js` and in every module library through `luna-script-rt` |
| `luna-js-oracle` (new, dev-only) | official QuickJS at the pin, built with `cc` natively, and a call to run a program on it | tests only |
| `luna-jit` (new) | the typed tier's two lowerings of `luna-tsc`'s IR | builds that carry the JIT (§16) |
| `luna-tsc` | front, checker, typer, IR, emitter; the front is shared with `luna-js` through oxc; the checker and typer also run at load for the typed tier | its front and, with the JIT, its checker |
| `luna-script` | `Backend::Luna` replaces `Backend::QuickJs` and `Backend::V8` | everywhere |
| `luna-script-rt` | re-exports `luna-js-num` for compiled code (K2) | in module libraries |

`luna-js`'s modules, with the code each holds (estimates for slicing, §19):

| Module | Holds | Lines |
|---|---|---:|
| `heap` | `Value`, cells, reference counts, the cycle pass, accounted size; all of the crate's `unsafe` | 4k |
| `atom`, `string` | atoms, 8/16-bit strings, builders | 2.5k |
| `object`, `shape` | objects, shapes, properties, descriptors, ordinary and exotic internal methods | 5k |
| `front` | oxc parse and semantic analysis, scopes, early errors oxc leaves | 3k |
| `bytecode`, `compile` | the instruction set, the compiler from oxc's AST | 10k |
| `interp` | dispatch, frames, calls, exceptions, generators, the operators | 7k |
| `realm`, `module`, `job`, `eval` | realms, module records, the job queue, eval and dynamic functions | 5k |
| `builtins::*` | one module per clause of ECMA-262 (§9) | 38k |
| `regexp`, `unicode` | ported `libregexp` and `libunicode`, with generated tables | 10k |
| `intl` | ECMA-402 over ICU4X (§10) | 16k |
| `limits`, `embed` | fuel, the API of §13.1, the context template | 3.5k |
| `testing` | the test262 host (`$262`), the runner, the program generator | 4k |

Run-time dependencies: oxc 0.158 (`oxc_allocator`, `oxc_ast`, `oxc_parser`, `oxc_semantic`, `oxc_span`, `oxc_syntax`), as `luna-tsc` locks them; `libm` 0.2.16 through `luna-js-num`; with the default feature `intl`, the ICU4X 2.4 crates of §10. Nothing else.

## 4. The front end: oxc

- **Parse and analyse with oxc**, as `luna-tsc` does: `oxc_parser` for scripts and modules (oxc passes all of test262's positive and negative parser tests, engine §6), `oxc_semantic` with its syntax checks on for scopes, symbols, references and the early errors it reports. `front` adds what the compiler needs beyond them: which bindings are captured, which need a TDZ check, which functions contain a direct `eval` or sit inside a `with` (their names resolve dynamically, §5.3), and the early errors a test262 negative test shows oxc missing, each with that test named.
- **Source text stays** with each function: `Function.prototype.toString` returns the slice ECMA-262 asks for, and positions are oxc spans, turned into `line:column` by a line table per source.
- **Eager compilation**: a source is parsed and every function compiled to bytecode at once, as QuickJS does; the arena is dropped after. A lazy compile of function bodies is a P-phase change, made only if a gate asks for it (§18).
- **Nesting**: the compiler bounds the depth of nested expressions and statements it recurses through, and a deeper source fails with a `SyntaxError` at its position instead of overflowing the Rust stack.
- **Sharing with `luna-tsc`**: the same oxc version and the same `Program` order; a later P-phase change may hand one parse of a file to both `luna_tsc::front` and the compiler.

## 5. Bytecode and the interpreter

### 5.1 Register bytecode

- **Three-address register instructions** (`Add r2, r0, r1`), operands one byte with `Wide` and `ExtraWide` prefixes, constants in a per-function pool. Locals and temporaries are registers of the function's frame.
- **Every site that can use feedback has a slot**: property reads, writes and `in` (by atom or by key), calls and constructs, arithmetic and comparison operators, `instanceof`, global loads. Slots exist from the first slice (A3); the caches in them are filled from P1.
- **Per function**: register count, parameter count, the captured variables, an exception table (instruction ranges to handlers), a position table (instruction offset to span offset, delta-encoded), the feedback slots' kinds.
- **No bytecode from outside**: `luna-js` compiles source it is given; there is no bytecode loader, as today's rule for QuickJS-NG is (scripting §6.2).

### 5.2 Frames and calls

- **A value stack per runtime**: a JavaScript call from bytecode pushes a frame there and continues in the same loop; returning pops it. The Rust stack grows only when native code calls back into JavaScript (a built-in calling a callback, a getter run by a native operation, a host call), each such **re-entry** counted (§12.3).
- **Proper tail calls**: a call in tail position in strict code reuses the caller's frame (ECMA-262's PrepareForTailCall). Official QuickJS skips their tests; luna runs them.
- **Generators and async functions** keep their frame on the value stack while running and copy it into a heap object when they suspend (`yield`, `await`); resuming copies it back.

### 5.3 Scopes and closures

- Bindings are registers while no closure captures them; a captured binding moves to a **variable reference** cell shared by the frame and the closures, closed when the frame ends (QuickJS's `var_refs`).
- `let`, `const` and class bindings carry a TDZ check where `front` cannot prove the binding initialised.
- A function containing a direct `eval`, or code inside `with`, resolves names through environment records at run time (`GetName` and `SetName` with the name's atom); everything else is resolved at compile time.
- Global code resolves globals through the global object and the global declarative record, with a feedback slot per load.

### 5.4 Exceptions

A `throw` searches the frame's exception table, then the callers'. `finally` is compiled as a subroutine entered with a completion kind, as QuickJS does. Out of fuel and out of memory are not exceptions: they unwind every frame to the embedder (§12).

### 5.5 Inline caches and feedback

Property sites record the shapes they see (up to four, then megamorphic) with the slot offset or the holder on the prototype chain; a holder's shape change invalidates the caches through a validity cell per prototype. Call sites record the callee; operator sites record the operand kinds (int32, double, string, other). The interpreter uses them from P1; the bytecode's layout leaves a baseline JIT able to read them later (jit §4.3), which is not planned (§16.6).

## 6. Values, objects and memory

### 6.1 Values

A `Value` is 64 bits on every target, wasm32 included: a double as itself (NaNs canonical), or in the NaN space a tag and a 48-bit payload: int32, boolean, `undefined`, `null`, the uninitialised marker of the TDZ, or a pointer to a heap cell (object, string, symbol, BigInt, and internal cells: variable references, bytecode, shapes, module records). The int32 tag is QuickJS's fast path: arithmetic on two int32s that does not overflow stays int32.

### 6.2 Atoms and strings

- **Atoms**: a runtime's table of interned strings and symbols, 32-bit ids, integers below 2^31 as immediate atoms (array indices without a table entry), the well-known names predefined.
- **Strings**: immutable, Latin-1 when every code unit fits in a byte, else UTF-16; a hash computed on first use. A builder for concatenation in loops; ropes only if a P-phase gate needs them.

### 6.3 Objects and shapes

- An object has a shape (its prototype and its property keys with their attributes and slot indices, shared by every object built the same way, with transitions from adding a property), its slots, a class (ordinary, array, function, bound function, arguments, error, boolean/number/string/symbol/BigInt wrapper, date, regexp, map, set, weak map, weak set, weak ref, finalization registry, array buffer, shared array buffer, typed array, data view, promise, proxy, generator, async generator, iterator helpers, module namespace, Intl kinds) and the class's data.
- **Fast arrays**: dense element storage while an array has no holes, no accessors and default attributes on its elements; anything else converts it to ordinary properties.
- An object with many deleted or redefined properties gets a shape of its own (dictionary mode).
- Internal methods are the ordinary ones of ECMA-262 §10.1, overridden per exotic class (arrays' `length`, strings' indices, arguments' mapping, typed arrays' integer-indexed elements, proxies' traps, module namespaces).

### 6.4 Reference counting with cycle removal

- Every heap cell has a reference count; a count that reaches zero frees the cell and drops its children at once.
- **The cycle pass** (QuickJS's): over every cell that can hold references, subtract the references each holds to the others (`gc_decref`); cells still above zero are referenced from outside (the stack, the host); restore everything they reach (`gc_scan`); free the rest (`gc_free_cycles`). No root set is kept.
- **Triggered** when the accounted size allocated since the last pass passes a threshold that grows with the live size (QuickJS's 1.5×), and by the host (`$262.gc`, `Runtime::collect`).
- **Weak collections are ephemerons**: the pass does not follow a `WeakMap` or `WeakSet` key; once the strong graph is restored, an entry whose key is alive keeps its value alive, repeated to a fixed point; entries whose key dies are removed. A `WeakRef` target lives until the end of the current job (KeepDuringJob); a `FinalizationRegistry` callback is queued as a host job when its target is freed.
- Frees are deterministic: the same program on the same input frees the same cells at the same points, on every target.

### 6.5 Accounted size

Memory caps and collection triggers count an **accounted size**, not the allocator's bytes: a fixed size per kind of cell (an object header, a slot, a string's header plus one or two bytes per code unit, an array buffer's bytes, a frame's slots), taken from the 64-bit layout and used unchanged on wasm32. So a sandboxed module meets its `memory_mb` at the same point natively and on the web, and the cycle pass runs at the same points. External buffers (columns the host lends, §13.1) are not counted.

### 6.6 `unsafe`

`heap` holds all of the crate's `unsafe`: the value representation, cells and their counts, the cycle pass, raw buffers and atomics. Every other module is safe Rust (`#![forbid(unsafe_code)]` outside `heap`). `heap`'s tests run under Miri (Tree Borrows, as luna-ecs's do); the program generator (§14.3) runs with debug assertions that check counts at every free.

### 6.7 As built (A1)

`crates/luna-js` has three modules: `heap` (`mod.rs`, `value.rs`), `atom` and `string`. `lib.rs` denies `unsafe` for the crate and allows it for `heap` alone; `atom` and `string` forbid it.

- **The value layout** (`heap::layout`), the same on every target:

  | Top 16 bits | Value | Payload (low 48 bits) |
  |---|---|---|
  | below `0xFFF8` | a double, as its own bits | every NaN is stored as `0x7FF8_0000_0000_0000` |
  | `0xFFF8` | int32 | the integer in the low 32 bits |
  | `0xFFF9` | boolean | 0 or 1 |
  | `0xFFFA` | `null` | 0 |
  | `0xFFFB` | `undefined` | 0 |
  | `0xFFFC` | the uninitialised marker | 0 |
  | `0xFFFD` | a reference to a cell | the cell's address |

  `0xFFFE` and `0xFFFF` are free. One comparison (`bits < 0xFFF8 << 48`) tells a double. `Value::number` keeps a double a double even when it is integral; `as_number` reads an int32 or a double. `Value` is 8 bytes aligned to 8 on every target, neither `Copy`, `Send` nor `Sync`: a clone takes a count and a drop gives it back.
- **One tag for every cell, the kind in the cell.** QuickJS gives objects, strings, symbols and BigInts a tag each. Here a cell's header says what it is (`Value::kind`: `Kind::String` and `Kind::Internal` so far; A2 adds objects), so a kind costs no tag. A later slice that needs `typeof` without reading the cell has two free tags.
- **A cell's pointer keeps its provenance.** On a 64-bit target the 64 bits are held as one pointer, with the tag added to and taken off its address; on a 32-bit target as the pointer in the low half and the tag in the high half. No pointer is rebuilt from an integer, so Miri checks every access through a value, under strict provenance too. A cell's address must fit 48 bits, which `Heap::alloc` asserts.
- **Cells.** A cell is one allocation, a 32-byte header in the 64-bit layout (count `u32`, position in the heap's list `u32`, a pointer to the type's table, a pointer to the heap's state, the accounted size `u64`) and a payload of a type that implements `Trace`. `Trace` gives the kind, `trace` (which reports each reference the payload owns to a `Tracer`) and `type Holds`: `References` for a cell that can refer to cells, `Nothing` for one that cannot. `Ref<T>` is a typed owning reference, `Value::from(ref)` moves its count into a value, and `Value::to_ref::<T>()` gives a `Ref<T>` back when the cell's payload is a `T` (checked by `TypeId`).
- **Reaching a payload.** A cell that holds references is read and written through its heap: `Heap::get(&self, &Ref<T>) -> &T` and `Heap::get_mut(&mut self, &Ref<T>) -> &mut T`. The borrow of the heap is what makes the `&mut` exclusive, so no cell needs a `RefCell`, and a borrow held across a call that needs the heap is a compile error, not a panic. A cell that holds nothing (a string) is immutable and read through its `Ref` alone (`Deref`). The design did not say how payloads are reached; this is the choice A2's objects build on.
- **Freeing.** A count that reaches zero frees the cell. Its children wait in a list that the outermost free empties, last in first out as QuickJS's `free_zero_refcount` does, so a chain of any length frees without recursion (tested with 200,000 cells).
- **The cycle pass** (`Heap::collect`) is QuickJS's three steps over the heap's list of cells that hold references: take away the references they hold to each other, keep what is still referenced and all it reaches, drop the payloads of the rest in the list's order. **Departure:** QuickJS subtracts and restores in the cells' own counts; here the subtraction is done in a copy made for the pass, and the pass holds a count on every cell while it runs. The crate outside `heap` is safe code that `heap` may not trust: with a copy, a `trace` that reports too few references only leaks, and one that reports too many costs a cell its payload, never memory safety.
- **A cell without its payload.** When a wrong `trace` or a `Drop` keeps a reference to a cell the pass frees, the cell's memory stays until that reference is given back, and `Heap::get` on it panics. QuickJS keeps such objects the same way while it frees cycles (`JS_IsLiveObject`).
- **The trigger.** An allocation of a cell that holds references runs the pass first when it would take the accounted size past the threshold; an allocation of a cell that holds nothing never does (in QuickJS only an object's allocation does). The threshold starts at 256 KiB, QuickJS's, and after a triggered pass is 1.5 times the size still accounted. **Chosen here:** never under 256 KiB. QuickJS has no floor, but its size includes the runtime's own memory, which the accounted size does not, so without one a small heap would run a pass at almost every allocation. `Heap::collect` leaves the threshold as it is; `Heap::passes` counts the passes.
- **Order.** The heap's list is in allocation order until a cell is freed; a freed cell's place is taken by the last one. The pass frees in that order. Nothing depends on an address, a hash map's order or the width of a pointer: a fixed sequence of 400 operations frees 154 cells in one order natively and on a 32-bit layout (`frees_happen_in_the_same_order_for_the_same_sequence_of_operations`).
- **Dropping a heap** drops the payload of every cell that holds references, cycles included; what still refers to such a cell keeps only its memory. Cells that hold nothing live until their last reference, and the heap's counters with them.
- **Accounted sizes.** `Accounted::SIZE` is the cell's size in the 64-bit layout, header included, and `Accounted::extra` what the cell holds beyond it. A 64-bit build refuses to compile an allocation whose `SIZE` is not `size_of` of the cell, so the numbers cannot drift from the layout; a 32-bit build counts the same numbers. A payload that grows or shrinks is counted again by `Heap::reaccount`. The numbers so far: **a header is 32 bytes; a string is 64 bytes plus 1 byte per code unit when Latin-1, 2 otherwise.** The atom table's own vector and map are not accounted.
- **Strings.** `JsString` is a reference to an immutable cell: Latin-1 when every unit is 255 or less, else UTF-16, and never the wider storage for units that fit the narrower, so equal strings have equal storage. Lone surrogates are kept. `Ord` compares code units; `hash` is QuickJS's (`h * 263 + unit`), computed on first use, in 32 bits where QuickJS keeps 30. `StringBuilder` appends units, text or strings and widens once. **Shortcut:** the units are a second allocation (a boxed slice), so `string` stays safe code; QuickJS stores them in the cell. Moving them in is a `heap` change that shrinks the 64.
- **Atoms.** `Atom` is a `Copy` 32-bit id: bit 31 set and the integer in the low 31 bits for an integer below 2^31, else a position in the runtime's `AtomTable`. `intern` gives the canonical decimal text of such an integer the integer's atom without a table entry, and any other string one entry however often it is interned; `symbol` makes an entry equal to no other; `key` says what an atom stands for (`Key::Index`, `Key::String`, `Key::Symbol`). Ids 0–13 are the names `""`, `length`, `name`, `prototype`, `constructor`, `value`, `writable`, `enumerable`, `configurable`, `get`, `set`, `toString`, `valueOf`, `message`; 14–26 the 13 well-known symbols of ES2025 in alphabetical order; the first atom a table is given is 27. A slice that needs another predefined name adds it after the last. QuickJS's 251 predefined atoms are mostly its parser's keywords, which oxc makes unnecessary.
- **Open: atoms are never freed.** QuickJS counts an atom's users and frees it with the last. Here an entry lives as long as its table, so a program that keeps making new property names grows the table and the accounted size until its cap. A1 has no user of atoms to count; A2's shapes are the first, and A2 decides between a count per entry (a shape gives its atoms back when it is freed, which needs the table where a payload is dropped) and a sweep of the entries whose string only the table holds (holders keep the string). Ids and `intern` stay as they are either way.
- **Not here yet:** `Runtime` and `Context`; `Send` for a heap (a `Value` held outside a heap that moves to another thread is the case its design has to exclude); a borrow of a payload straight from a `&Value`, without a `Ref`; `luna-js-num` as a dependency of `luna-js`, which A3's operators bring.
- **Miri.** `MIRIFLAGS="-Zmiri-tree-borrows" cargo +nightly miri test -p luna-js` runs `heap.rs`, `values.rs` and `strings.rs` with no error and no leak, also with `-Zmiri-strict-provenance` and under Stacked Borrows. The same tests run on a 32-bit layout with `--target i686-unknown-linux-gnu` (wasm32's pointer width and byte order): 18 tests pass there, which is how the 32-bit form of a value and the accounted sizes are tested, since a wasm32 build is only compiled. Miri's sysroot for that target builds offline from the vendored crates of `rust-src` (`cargo +nightly miri setup --target i686-unknown-linux-gnu`, run in a directory whose `.cargo/config.toml` replaces `crates-io` with `library/vendor`).

## 7. Numbers: `luna-js-num`, shared with compiled code

- **The conversions** `luna-script-rt` has today (`to_int32`, `to_uint32`, the 8- and 16-bit ones, `js_round`, `min`, `max`, `sign`, `pow`, `is_integer`, `truthy`) move into `luna-js-num`; `luna-js`'s operators and built-ins call them, and `luna-script-rt` re-exports them (K2).
- **Number-to-string and string-to-number** port QuickJS's `dtoa.c` (2025): shortest round-trip digits in ECMA-262's layout for radix 10, `toString(radix)` for 2–36, `toFixed`, `toExponential`, `toPrecision`, and parsing for `Number()`, `parseFloat` and numeric literals. Until C1 ports it, A3 and A5 use an interim conversion over Rust's correctly rounded `f64` parsing and formatting, which C1 replaces. ECMA-262 asks for the fewest digits; T3 made `rt::num_to_string` give QuickJS-NG's extra digit for 54 powers of two (compiled-scripts §11.4, item 8). From K2 both forms print ECMA-262's digits, which the browser's engine prints too.
- **`Math`** calls `libm` 0.2.16 for every transcendental, with ECMA-262's results where C's differ (`pow` of NaN and of ±1 to ±∞, `hypot` of any count), the corrections `luna.math` already makes (scripting §6.10). `rt::hypot`'s fix of T3 (compiled-scripts §11.4, item 5) moves with it. `Math.f16round` is QuickJS's algorithm.
- Because `luna-js`'s `Math.sin` is the function compiled code calls, `luna.math` is not needed where `luna-js` runs; it stays for the browser's engine (§15).
- *As built (A1)*: `crates/luna-js-num` holds `to_int32`, `to_uint32`, `to_int8`, `to_uint8`, `to_int16`, `to_uint16`, `truthy`, `sign`, `is_integer`, `js_round`, `min`, `max` and `pow`, with `libm` 0.2.16 behind `pow`, and their tests against QuickJS-NG (`tests/conversions.rs`). `luna-script-rt` re-exports them under the same names from A1 on, not from K2: `luna_script_rt_reexports_the_same_functions` fails to compile if one of them becomes a function of its own again. `store_f32`, `store_f64`, `hypot` and `num_to_string` stay in `luna-script-rt`; `num_to_string` moves with K2 and `hypot` with C1.

## 8. Regular expressions and Unicode

- **`libregexp` ported** (`regexp`): the parser for the full ES2025 syntax (the `u` and `v` flags, `v`'s set operations and `\q{…}`, named groups with duplicates in alternatives, modifiers `(?ims-ims:…)`, lookbehind, Annex B's legacy syntax outside Unicode mode), a compiler to regular-expression bytecode, and the backtracking matcher with its explicit stack. Where QuickJS polls an interrupt while matching, `luna-js` charges fuel per step (§12.1), so a catastrophic pattern ends with `LIMIT` in a sandbox.
- **`libunicode` ported** (`unicode`): case conversion (full and simple, special casing), canonical and compatibility normalization, the character classes the lexer of regular expressions and `trim` need, the property tables of `\p{…}` (general categories, scripts, script extensions, binary properties, and the properties of strings `v` adds), with QuickJS's table generator ported as a `luna-js` tool that reads the Unicode Character Database. The tables are generated once per Unicode version and checked in; the version is the one test262's property-escape tests at the pin were generated for.
- **Two sources of Unicode data, each at its own version.** The engine's own tables decide everything ECMA-262 defines (property escapes, case conversion, normalization, identifiers, white space) and stay at the Unicode version the pinned test262 names, 17.0.0; they move when the pin moves. Everything ECMA-402 defines reads ICU4X's data at the version the locked `icu_*` crates carry, which may be newer. `unicode_tables_agree_with_icu_properties_on_every_code_point_they_assign` compares every code point Unicode 17 assigns and names each known difference, so an update of ICU4X that changes a property of an assigned code point fails until the list is read again. Why not one version: ICU4X publishes no data for an older Unicode, and moving the tables past the pin would fail test262's generated property-escape tests.

### 8.1 As built (the ports of R1–R3)

`crates/luna-js` has two more modules, `unicode` (`mod.rs`, `case.rs`, `normalize.rs`, the generated `tables.rs` with `tables.toml`) and `regexp` (`mod.rs`, `parse.rs`, `compile.rs`, `program.rs`, `exec.rs`). Both forbid `unsafe`, work on UTF-16 code units and need nothing of the engine but its strings, so they are tested in Rust alone (`tests/unicode.rs`, `tests/regexp_syntax.rs`, `tests/regexp.rs`). No JavaScript object reads them yet: what each slice still owes is listed at the end.

**Unicode (R1)**

- **The version is Unicode 17.0.0**, the one test262's property-escape tests at the pin name. The generator (`examples/unicode_gen.rs`, run as `cargo run -p luna-js --example unicode_gen [-- <directory>]`) reads eleven files of the Unicode Character Database from `~/.cache/luna/unicode/17.0.0/`: `UnicodeData.txt`, `SpecialCasing.txt`, `CaseFolding.txt`, `CompositionExclusions.txt`, `DerivedCoreProperties.txt`, `DerivedNormalizationProps.txt`, `PropList.txt`, `Scripts.txt`, `ScriptExtensions.txt`, `PropertyValueAliases.txt` and `emoji/emoji-data.txt`. `tables.toml` records the version and the SHA-256 of each, and of `NormalizationTest.txt`, which only a test reads. The generator refuses a directory whose `DerivedCoreProperties.txt` names another version, and `regenerating_the_tables_from_the_recorded_inputs_changes_no_byte` (`#[ignore]`) writes the tables again and compares every byte.
- **What `unicode` gives**: `to_upper_case` and `to_lower_case` (full mappings, `SpecialCasing.txt`'s unconditional entries, the final-sigma condition, lone surrogates kept); `normalize(units, Form)` with `Form::from_name` for the four names; `is_white_space` and `trim(units, start, end)`; `is_id_start` and `is_id_continue`; `is_well_formed` and `to_well_formed`; `canonicalize(code, unicode)` (simple uppercase outside Unicode mode, simple case folding inside); `CharSet`, a sorted list of ranges with `union`, `intersect`, `subtract`, `invert` and `canonicalize`, which reads only the runs of the case table the set's ranges meet and gives how many code points it replaced; `WHITE_SPACE`, the ranges `is_white_space` and `\s` share; and `general_category`, `script`, `script_extensions`, `binary_property` and `property(name, value)`, which give the set a `\p{…}` stands for or nothing for a name ECMA-262 does not list. `property` gives with the set how many bytes of the tables of general categories and of scripts it read, which a compile charges for (below).
- **Departure: the tables are luna's own format, not QuickJS's.** QuickJS packs each table with run types chosen per table and an index of blocks. Here a binary property is a stream of variable-length integers (seven bits a byte, low bits first) that alternate the lengths of runs outside and inside the property; general category and script are streams of (length, value) runs; script extensions are runs with a list of scripts; case mappings are runs of `[u32; 2]` (first code point, count, a bit for every second code point, and the distance); the multi-character mappings of `SpecialCasing.txt` are `[u16; 4]`; decompositions are a sorted list of code points with offsets into one pool of code units, and compositions are indices into that list sorted by pair. Hangul is arithmetic. The format is simple to generate and to check against the database, and it costs size: QuickJS's documentation gives about 45 KiB for its whole Unicode library, and these tables alone are 2.6 times that (below), the decompositions most of all. **The format stays**: 116.5 KiB is inside the growth gates of the linked engine (2.0 MB native, 1.6 MB web). Packing the decompositions as QuickJS does is the first step if either gate fails; it is a change of the generator and of the readers in `unicode`, behind the same functions. The algorithms over the tables are QuickJS's.
- **Shortcut:** a lookup of one code point (`is_id_start`, the case-ignorable and cased tests of final sigma) reads its property's stream from the start. A regular expression builds a `CharSet` once per pattern and searches it by halves, a group's name outside ASCII included, so only the identifier checks of other callers and final sigma pay this. An index of blocks is the upgrade when a profile shows it.
- **Script_Extensions** is computed by its definition: a code point is in `\p{scx=X}` when `ScriptExtensions.txt` lists X for it, or when it is not listed there and its script is X.
- **Departure: the trailing consonants of Hangul start at U+11A8.** QuickJS's range includes U+11A7, which is no trailing consonant; `NormalizationTest.txt` does not tell the two apart, the standard's algorithm does.
- **Final sigma** tests case-ignorable before cased for a character that is both, as ICU does and test262's `special_casing_conditional` expects.
- **The binary properties** are the 50 ECMA-262 lists in its table of binary Unicode properties, hard-coded in the generator with their aliases; `ASCII`, `Any` and `Assigned` need no table. The general categories are the 30 values and the groups `LC`, `L`, `M`, `N`, `P`, `S`, `Z`, `C`. Script names and aliases come from `PropertyValueAliases.txt`.
- **Table sizes.** `tables.rs` is 323,185 bytes of source (2,600 lines). In a release build for x86-64 the tables are **119,341 bytes** of read-only data (116.5 KiB):

  | Tables | Bytes |
  |---|---|
  | general category: runs 8,378, names 2,499 | 10,877 |
  | script: runs 3,525, script extensions 1,278, names 10,489 | 15,292 |
  | the 50 binary properties: runs 25,021, names and the list of tables 4,007 | 29,028 |
  | case: lower 1,488, upper 1,632, folding 1,672, special 824 | 5,616 |
  | normalization: combining classes 3,224, decompositions 53,382, compositions 1,922 | 58,528 |

  A name's entry is a string reference and a number, 24 bytes on a 64-bit target and 12 on wasm32. The code of `unicode` is about 40 KiB and of `regexp` about 64 KiB in the same build's objects, before linking. §18's row for the stripped binary waits for a binary that links the engine.
- **Against ICU4X.** `unicode_tables_agree_with_icu_properties_on_every_code_point_they_assign` compares general category, script, script extensions and every binary property `icu_properties` 2.4.0 has, for every code point Unicode 17 assigns: the slice asked for a sample, and the whole range takes well under a second. **Found:** the data of `icu_properties` 2.4.0 is of a later Unicode than 17 (it assigns U+0558 and has the script `Pcun`), so the engine's tables and ICU4X's are not one version. The test therefore leaves out what Unicode 17 does not assign, requires every script ICU4X has and the tables lack to have no code point assigned in 17, and lists the eight differences on assigned code points by name: script extensions of U+1CF5–U+1CF6 and of U+0B83; `Changes_When_Casemapped`, `Changes_When_Titlecased` and `Changes_When_Uppercased` of U+0277, U+027C and U+AB4B–U+AB4C; `Diacritic` of U+0656, U+06E2 and U+08D3. A change of ICU4X's data fails the test until the list is looked at again. Which side decides what, and when the tables move, is §8's third point.
- **Against test262.** `property_escapes_stand_for_the_code_points_test262_lists_for_them` (`#[ignore]`) reads the 441 generated files of `built-ins/RegExp/property-escapes/generated` that are not properties of strings, and each name gives exactly the code points its file lists.
- **Licences.** `LICENSE-QUICKJS` holds QuickJS's MIT notice and `LICENSE-UNICODE` the Unicode licence for the generated tables.

**Regular expressions: the parser and the compiler (R2)**

- **`Flags::parse`** reads `d g i m s u v y` and refuses a code unit that is no flag, a flag given twice, and `u` with `v`. **`Program::compile(pattern, flags, &mut Budget) -> Result<Result<Program, Error>, Stop>`** parses and compiles within the budget the matcher takes too: the program, or an `Error { message, position }` with the code unit of the pattern where it is wrong (what a script will see as a `SyntaxError`), or the `Stop::Fuel` or `Stop::Memory` a match ends with. `Program` gives its `flags()`, `capture_count()`, `group_names()` (one entry a group, the whole match first) and `accounted_size()`, and prints as a listing of its instructions.
- **The parser** is recursive descent over code units to a tree (QuickJS writes bytecode while it parses; a tree lets the compiler decide per node, and its depth is bounded). It counts groups before it parses, as QuickJS does, so `\1` forward references resolve; a reference by name is filled when every group is read, from a map of the names. All references to one name share one list of its groups. A name given again is checked against the last group that took it: the two may both match unless the innermost disjunction still being read that holds that group has it in an earlier alternative, and the groups of the name before it are then apart from the new one too. It covers ES2025's whole syntax: Annex B's forms outside Unicode mode (octal and identity escapes, `\c` in classes, `]`, `{` and `}` as characters, an incomplete `\u` or `\x` as a letter, `\k` as a letter when no group is named, quantified lookahead), named groups with a name twice only in different alternatives, modifiers, lookbehind, property escapes, and with `v` nested classes, `&&`, `--` and `\q{…}`.
- **Bounds on a pattern**: 255 groups or classes inside one another parse and 256 are "regular expression nested too deeply" (the limit is 256 levels, and the pattern's own disjunction is one of them), tested on a thread with a 512 KiB stack; more than 65,535 groups is an error (QuickJS allows 255); a count in `{n,m}` above 2^31 − 1 means that many, and the two counts are compared as they are written, so `a{99999999999999999999999,99999999999999999999998}` is out of order.
- **The program** is a vector of instructions (`Inst`, an enum of 21: `Char`, `Set`, `Any`, `Dot`, `Prev`, `LineStart`, `LineEnd`, `WordBoundary`, `Goto`, `Split`, `Save`, `SaveReset`, `BackReference`, `Look`, `LookMatch`, `SetCount`, `SetPosition`, `CheckAdvance`, `Loop`, `LoopSplit`, `Match`) with its sets, the group lists of back references and the group names beside it. The instructions are QuickJS's opcodes with their operands as fields, and the quantifier layouts are QuickJS's; an enum is 16 bytes an instruction where QuickJS's bytes are 1 to 9, and needs no decoding or bounds checks in safe code. `accounted_size` counts 16 bytes an instruction, 16 + 8 per range a set, 16 + 4 per group a list, 16 + its length a name. Equal sets of a pattern are one set of its program, so `\p{L}` four thousand times holds its 684 ranges once.
- **What a compile charges.** Fuel: a unit for each code unit of the pattern, taken before the pattern is read, and for the work that grows faster than the pattern a unit for each range a set gains. That is: a character or a range written in a class, and under `i` each character of it that its canonical form replaces; each range `\d`, `\s`, `\w` or their complements stand for (1, 10 and 4; 2, 11 and 5); for a property, each byte of the table of general categories (8,378) or of scripts (3,525, and 1,278 more for script extensions) read for it, each range of its set, and under `i` each character its folded case replaces; with `v`, a string of one character in `\q{…}`, each range and string of a class used as an operand, and each range and string of the result of a `&&` or `--`; and once in a pattern the ranges of `ID_Start`, and of `ID_Continue`, when a group's name has such a character outside ASCII. So `a*b` costs 3 units, `[a-z]` with `i` 5 + 1 + 26, and `\p{Lu}` with `u` 6 + 8,378 + 655. Memory: each part of the program is counted against `Budget::memory` when it is made (a name when its group is read, a set when the class or escape that stands for it is read, a list when its reference is read or filled, an instruction when it is emitted), so a compile ends with `Stop::Memory` at the part that does not fit, not after the program is built. The bound is not spent: the program is the caller's to count, by `accounted_size`, and a compile within exactly that size succeeds while one byte less stops it. The counts are fixed numbers, the same natively and in wasm32, and `Budget::fuel` is 0 after `Stop::Fuel`. A syntax error is reported as before when the budget lasts to it. The tree and the sets a class is built from are released before the compile returns and are not counted against `memory`: they grow with the fuel taken, about a node a code unit and eight bytes a range gained.
- **A class is built once**: its ranges are collected as they are read and sorted when it closes; `\d`, `\s` and `\w` are written-out ranges; a class under `i` canonicalizes each character or range by the runs of the case table it meets. `no_pattern_takes_ten_times_the_time_of_a_plain_one_for_a_unit_of_fuel` holds the forms that once took far longer than their length to a bound of time per unit of fuel, measured against a plain pattern in the same run.
- **Case** is decided while parsing: a character under `i` is stored canonicalized and compared so, and a class under `i` is stored as the set of the canonical forms of its members. `\d`, `\s`, `\w` and their complements are stored as they are. With `v` and `i`, a property's set is canonicalized and then complemented for `\P`; without `v` it is complemented and then canonicalized, as ECMA-262's two orders ask.
- **Strings in classes** (`\q{…}`, and the operations over them) are computed while parsing and compiled to an alternation, longest first, then the class's code points; a class under `i` folds its strings. A negated class that may contain strings and a property of strings without `v` or negated are errors. This is R4's compiler work; it fell out of parsing `v` to the letter of ECMA-262's grammar.
- **Properties of strings** (`Basic_Emoji` to `RGI_Emoji`, seven) are refused with "properties of strings are not supported yet".
- **Where the grammar is ECMA-262's and not QuickJS's**: `[\&]` and the other escaped punctuators of a `v` class are accepted and a doubled punctuator is refused, by the standard's list (QuickJS refuses the first); `[\k]` in a pattern with named groups is an error (QuickJS accepts it); `{2,1` without its closing brace is three characters outside Unicode mode (QuickJS reports the bounds out of order); outside Unicode mode a class escape, a hyphen and the atom after it are those three and what follows starts anew, so `[\d-a-z]` holds the digits, `-`, `a`, `-` and `z`, `[\d-z-a]` is a class and `[\d-a-c-b]` is out of order (QuickJS reads the atom after the hyphen again, as the start of a range).
- **Lookbehind** compiles its body in reverse order with every character read backwards (`Prev` before and after it), and its captures' ends swapped, as QuickJS does.
- **The advance check of a loop** is left out when the body cannot match the empty string, decided on the tree as it is parsed, each repeat keeping the answer for the repeats around it; QuickJS decides on the bytecode and gives up on more forms.
- **Tests**: `regexp_syntax.rs` has a table of patterns per feature; `compiling_costs_a_unit_of_fuel_for_each_range_a_set_gains` and `a_program_that_would_pass_the_memory_bound_ends_the_compile` hold a compile's exact counts; `tests/regexp_programs/` holds the listings of 30 patterns, rewritten with `LUNA_BLESS=1`; `the_patterns_test262_expects_a_syntax_error_for_are_syntax_errors` (`#[ignore]`) reads the negative tests of `language/literals/regexp` and `annexB/language/literals/regexp` and all 170 whose error is the pattern's are refused (four more are the lexer's: an empty literal, an escaped flag).

**Regular expressions: the matcher (R3)**

- **`Program::exec(input, last_index, &mut Budget) -> Result<Option<Match>, Stop>`** is all of the matcher's surface. `Input` is `Latin1(&[u8])` or `Utf16(&[u16])`, and `Input::from(&JsString)` takes a string as it is stored. `Match::captures` is a range of code units per group, the whole match first, `None` for a group that took no part. A sticky program matches at `last_index` only; any other searches from there on, a code point at a time in Unicode mode; a `last_index` past the end matches nothing. Reading and writing `lastIndex`, `g`, and the result's object are the built-in's.
- **The search loop is Rust**, not a prefix of the program as in QuickJS: a failed attempt has put back every capture, so the next start needs no reset and the program stays the pattern's.
- **The stack** is two vectors: the alternatives to go back to (the instruction, the position, and how long the second vector was) and the old values of the captures and counters changed since, which going back restores. A slot is saved once per alternative, found by an index per slot; QuickJS searches its stack for the slot on every save, which costs time fuel would not see. Lookaround pushes a mark and cuts the stack back to it. Nothing recurses on the Rust stack: a million alternatives match on a thread with a 256 KiB stack.
- **Fuel**: an `exec` takes one unit for each group of the program when it starts, the whole match among them, before it allocates their slots, so the budget covers the setup whoever calls and however often (`split` and `replace` call at every position). Then one unit an instruction executed; a `SaveReset` of n groups is n units in all; a back reference is one unit for each group of its list it looks at (a name several groups have is a list of them, read up to the first that took part) and one more for each character it compares. A failed start costs what its instructions cost. `Budget::fuel` is what is left, and 0 after `Stop::Fuel`. The counts are exact and the same on every target: `a*b` against `aaab` is 16 units (1 for the whole match and 15 instructions) and stops with 15. `(a+)+$` against 40 `a`s and a `b` ends with `Stop::Fuel` under 10,000 units.
- **Memory**: `Budget::memory` bounds the accounted bytes of one match: 8 for each end of a capture and each counter, 16 for an alternative on the stack, 8 for a saved value. They are fixed numbers, not `size_of`, so a match stops at the same point natively and in wasm32. `(?:a|b)*c` against 100,000 `a`s runs in `8·2 + 16·200,002 + 8` bytes and ends with `Stop::Memory` in one byte less. The bound is of the stack's entries, not of what its two vectors have reserved for them, which is up to twice as much while they grow. `Match::captures`, the result, is the caller's and outside the memory budget; making it is part of what the unit of fuel a group pays for. An input of 2^32 − 1 code units or more is `Stop::Memory`: positions are 32 bits.
- **A `last_index` inside a surrogate pair** starts at the pair in Unicode mode, as QuickJS and V8 do. ECMA-262's `RegExpBuiltinExec` reads the index as it is; the built-in decides which it follows when test262 is run against it.
- **Case** is compared by `canonicalize` of the input's character against the stored canonical form. `\b` under `i` in Unicode mode counts U+017F and U+212A as word characters; `\w` and `\W` get the same from the input's canonical form.
- **Tests**: `regexp.rs` has a corpus per feature (pattern, flags, input, expected captures) in both storages. `the_matches_test262_states_are_found` (`#[ignore]`) reads the matches `built-ins/RegExp` and `built-ins/String/prototype/match` state as literals: 415, all found. `the_classes_of_test262_match_their_strings_and_no_others` (`#[ignore]`) runs `built-ins/RegExp/unicodeSets/generated` but its properties of strings. A scan made once, not kept as a test, compiled every regular-expression literal of test262's positive tests (about 5,600) and every pattern its `RegExp` tests pass to the constructor as a string: all compile but those with properties of strings and those whose test expects a `SyntaxError`.

**Tests of the slices under another name**

| Slice's name | Here | Why |
|---|---|---|
| `normalize_with_an_unknown_form_throws_a_range_error` | `a_normalization_form_is_named_exactly` | the `RangeError` is the built-in's; `Form::from_name` gives nothing |
| `unicode_tables_agree_with_icu_properties_on_a_sample` | `unicode_tables_agree_with_icu_properties_on_every_code_point_they_assign` | the whole range is compared |
| `a_literal_with_an_invalid_pattern_is_an_early_syntax_error_at_its_position` | `an_invalid_pattern_is_a_syntax_error_at_its_position` | no literal is compiled yet |
| `a_literal_with_an_unknown_or_repeated_flag_is_an_early_syntax_error` | `an_unknown_or_repeated_flag_is_a_syntax_error` | the same |
| `a_catastrophic_pattern_ends_with_termination_under_a_small_budget` | `a_catastrophic_pattern_ends_out_of_fuel_under_a_small_budget` | `Terminated { fuel }` is the runtime's; the matcher gives `Stop::Fuel` |
| `last_index_advances_by_code_point_in_unicode_mode_and_by_code_unit_otherwise` | `a_search_advances_by_code_point_in_unicode_mode_and_by_code_unit_otherwise` | `lastIndex` is the object's |

R4's `class_string_disjunctions_match_the_longest_string_first`, `intersection_and_subtraction_apply_to_strings_and_code_points_alike` and `case_insensitive_v_mode_folds_the_strings_of_a_class` pass already; its two early errors are cases of `class_string_disjunctions_parse_only_with_the_v_flag` and `a_property_of_strings_is_refused_until_its_tables_exist`.

**Still to do**

- **R1**: `String.prototype.toUpperCase`, `toLowerCase`, `normalize` (with the `RangeError` for an unknown form), `isWellFormed`, `toWellFormed`, `trim`, `trimStart`, `trimEnd` and Annex B's aliases over `unicode`, and the removal of C3's white-space table; the fuel they charge per character; the oracle's `unicode_case.js` and `unicode_normalize.js`; test262's counts for those methods; the Unicode files in `tools/fetch-js-sources.sh` and `sources.toml` (neither exists on this branch; the files were fetched by hand from `https://www.unicode.org/Public/17.0.0/ucd/`); §18's row.
- **R2**: the JavaScript compiler compiles each literal with `Program::compile`, reports its error as a `SyntaxError` at the literal's position and keeps the program; the fuel and memory `Program::compile` takes drawn from the runtime's; test262's counts for the literal directories; the program generator's literals.
- **R3**: the `RegExp` object and constructor, `RegExpBuiltinExec` with `lastIndex`, the result array (`index`, `input`, `groups`, `indices` with `d`), `test`, `toString`, `source`, `flags` and the flag getters, `RegExp.escape`, `Symbol.match`, `matchAll`, `replace`, `search` and `split`, `String`'s methods over them and `GetSubstitution`; the matcher's fuel and memory drawn from the runtime's (`limits.rs`, `Terminated { fuel }`, the cap of §12.2) and `tests/limits.rs`; the oracle's `regexp_match.js`; test262's counts. The slice's tests `a_global_match_with_an_empty_match_advances_last_index`, `exec_result_has_index_input_groups_and_with_d_indices`, `replace_substitutes_dollar_forms_and_named_groups_and_calls_a_function_replacer_with_groups`, `split_constructs_its_splitter_through_the_species_constructor`, `match_all_throws_for_a_non_global_regexp`, `regexp_escape_escapes_a_leading_digit_or_letter_and_every_syntax_character`, `the_flags_getter_reads_each_flag_property_in_order` and `regexp_literals_create_a_new_object_each_evaluation` wait for it.
- **R4**: the seven properties of strings (the generator reads `emoji-sequences.txt` and `emoji-zwj-sequences.txt`, not fetched yet; `parse.rs` then gives their strings to the class code that exists), `the_sequence_property_tables_match_the_emoji_sequence_files`, `a_property_of_strings_matches_a_whole_emoji_sequence_before_a_single_code_point`, `RegExp.prototype.compile` and its two tests, and the phase's sweep.

## 9. Built-ins, clause by clause

| ECMA-262 clause | Contents | Slice |
|---|---|---|
| 19 The global object | `globalThis`, value properties, `eval` (M2), `isFinite`, `isNaN`, `parseFloat` and `parseInt` (A5 with the interim conversion of §7; their test262 directories are counted at C1), URI functions (C3) | A5, C1, C3, M2 |
| 20 Fundamental objects | `Object`, `Function` (the dynamic constructor in M2), `Boolean`, `Symbol`, `Error` and the native errors with `cause` | A5 |
| 21 Numbers and dates | `Number`, `BigInt`, `Math`, `Date` | C1, C2, C11 |
| 22 Text processing | `String`, `RegExp` | C3, R1–R4 |
| 23 Indexed collections | `Array`, `%TypedArray%` and its 12 kinds with `Float16Array` | C4, C6 |
| 24 Keyed collections | `Map`, `Set` with its set methods, `WeakMap`, `WeakSet`; `Map.groupBy` and clause 20's `Object.groupBy` with them | C7 |
| 25 Structured data | `ArrayBuffer` (resizable, transfer, detach), `SharedArrayBuffer` (growable), `DataView`, `Atomics`, `JSON` | C5, C8, M3 |
| 26 Managing memory | `WeakRef`, `FinalizationRegistry` | C12 |
| 27 Control abstraction | the iterator prototypes and `Iterator` with its helpers, `Promise`, generator and async function objects | B3, B4, C9 |
| 28 Reflection | `Reflect`, `Proxy`, module namespace objects | C10, M1 |
| 29 Memory model | shared memory between agents | M3 |
| Annex B | `escape` and `unescape` (C3), `String.prototype.substr` and the HTML methods, `Date.prototype.getYear` and kin, `RegExp.prototype.compile`, the legacy syntax and sloppy-mode block functions | B5, C3, C11, R4 |

Every built-in function is a native function with its `length` and `name` as ECMA-262 gives them, its property attributes, and its realm (for `GetFunctionRealm`). Long built-ins charge fuel (§12.1). What ES2026 added to these clauses (`Error.isError` to 20, `Math.sumPrecise` to 21, `Array.fromAsync` and `Uint8Array`'s base64 and hex to 23, upsert to 24, `JSON.parse` source text access to 25, `Iterator.concat` to 27) is out (§1.1).

**Hosts' choices** `luna-js` makes as its embedder asks: `Date.now` and the local time zone come from host hooks (§13.1). `luna.script` sets UTC and no clock (its scripts have no `Date`, scripting §6.6); the test262 host sets UTC and the system clock.

## 10. Intl over ICU4X

`luna-js` implements ECMA-402 12th edition in `intl` (feature `intl`, on by default) over ICU4X 2.4, the versions `luna-i18n` locks (localization §15), so a script's `Intl.NumberFormat("zh-CN")` and `i18n.text`'s numbers come from one `icu_decimal`.

| ECMA-402 | ICU4X | Slice |
|---|---|---|
| locale identifiers, canonicalization, `getCanonicalLocales`, `supportedValuesOf`, negotiation (lookup and best fit) | `icu_locale_core`, `icu_locale` (canonicalizer, likely subtags), `icu_locale_fallback` | I1 |
| `Intl.Locale` | `icu_locale_core`, `icu_locale` | I1 |
| `NumberFormat` (every option of the 12th edition, `formatRange`, `formatToParts`), `Number` and `BigInt` `toLocaleString` | `icu_decimal`, and for compact notation, currencies and units ICU4X's experimental components | I2 |
| `PluralRules` (`select`, `selectRange`) | `icu_plurals` | I2 |
| `Collator`, `String.prototype.localeCompare` | `icu_collator` | I3 |
| `toLocaleUpperCase`, `toLocaleLowerCase` | `icu_casemap` | I3 |
| `Segmenter` | `icu_segmenter` | I3 |
| `DateTimeFormat`, `Date`'s `toLocale*String` | `icu_datetime`, `icu_calendar`, `icu_time`, a time-zone database (I4 chooses: ICU4X's own if it covers what test262 asserts, else a tzdb crate) | I4 |
| `ListFormat` | `icu_list` | I5 |
| `DisplayNames`, `RelativeTimeFormat`, `DurationFormat` | ICU4X's experimental components | I5 |

- **The default locale** comes from a host hook: `luna.script` gives the active language of `luna.i18n` (`I18nState.language`) when the App has the module, else `en`, so a script's `toLocaleString()` follows the game's language switch; the test262 host gives `en-US`.
- **Experimental components** (`icu_experimental`) change major version with each ICU4X release: I2 and I5 pin them with the 2.4 line and say which constructors depend on them.
- **Data**: natively the crates' compiled data. On the web, Intl's data for the build's languages (§15).
- **The oracle** compares option processing, `resolvedOptions`, negotiation and errors with official QuickJS's Intl, never formatted text: QuickJS's Intl carries its own locale data, so formatted strings are compared with ICU4X's CLDR data through test262 alone.
- **Temporal** (ES2027) will add its `Intl.DateTimeFormat` paths with `temporal_rs` (engine §3.2), not in this design.

## 11. Realms, modules, eval, Atomics and jobs

- **Realms**: a runtime holds any number of contexts, each a realm; functions carry their realm, so cross-realm calls, `GetFunctionRealm` and the per-realm template registry behave as ECMA-262 says. test262's `$262.createRealm` makes one.
- **Modules**: source text module records, cyclic linking and evaluation with top-level `await` (the async evaluation order of ECMA-262 §16.2.1.5), every import and export form (string names, `export * as ns`), namespace objects, `import.meta`, dynamic `import()`, import attributes and JSON modules. A host hook loads a module by specifier; `luna.script` answers with its import rules (scripting §4.3), the test262 host with files beside the test.
- **`eval` and dynamic functions**: direct and indirect `eval` with ECMA-262's declaration instantiation, `with` and `Symbol.unscopables`, and the `Function`, `GeneratorFunction`, `AsyncFunction` and `AsyncGeneratorFunction` constructors. luna's script modules keep refusing `eval` and `Function` at load (compiled-scripts §2.3) and pruning them (scripting §6.6); that is luna's rule above the engine.
- **Agents, `SharedArrayBuffer` and `Atomics`**: a shared buffer's bytes are shared between runtimes on different threads; `Atomics` operations are sequentially consistent Rust atomics on them (the memory model of clause 29 allows that); `Atomics.wait` blocks only in a runtime its embedder marks as able to block (the test262 host's agents), and throws otherwise; `Atomics.waitAsync` settles through the job queue and a host timer. In the web build there is one agent. `luna.script` prunes both globals (scripting §6.6).
- **Jobs**: promise jobs and finalization cleanup jobs queue in the runtime; the embedder drains them. `luna.script` drains after every entry call, as today (scripting §4.6).

## 12. Limits

luna's limits are the runtime's, set by its embedder, and counted the same natively and in wasm32: a sandboxed module meets them at the same point on every target.

### 12.1 Fuel

- **A unit** is charged per loop back-edge and per call, and by every built-in whose work grows with its input: one unit per element, character, byte copied in a block of 64, regular-expression step, BigInt limb operation or comparison of a sort. The table of charges is in `limits.rs`, and a test runs each listed built-in on a large input under a small budget and checks that it stops.
- **Out of fuel** unwinds every frame without running `catch` or `finally` and returns an uncatchable termination to the embedder, which `luna.script` turns into `LIMIT`.
- **Exact per context**: the counter is checked at each charge, not polled. A module's replicas share one budget per frame as today (scripting §7.4): each context draws from the module's pool in batches of 10,000 units, so the module's frame budget holds whatever the thread count, to within 10,000 units per replica.
- **Another thread can stop a runtime** (`Terminator`, `Send + Sync`): the embedder's way out of a trusted module that loops, which a debugger or an editor may offer.
- `ScriptSettings` and `limits.fuel_per_frame` keep their names and defaults (200,000,000 units per frame for a sandboxed module, 50,000,000 per eval); a unit is now what this section says, about one checkpoint of QuickJS-NG's plus the built-ins' work.

### 12.2 Memory

The accounted size (§6.5) of a runtime's cells may not pass its cap (`memory_mb`, 64 MiB by default). An allocation that would pass it runs a cycle pass first; if that is not enough, the runtime terminates as for fuel, and `luna.script` gives `LIMIT`.

### 12.3 Stack

- **Slots**: frames live on the runtime's value stack; its size is the stack limit, 256 Ki slots by default (2 MiB accounted). Until H1, A4 sets a fixed slot count.
- **Re-entries**: each native call back into JavaScript counts one re-entry and charges a fixed number of slots; at most 256 are open at once. H1 measures the Rust stack a re-entry needs on each target, publishes it (`luna_js::limits::NATIVE_STACK`) and picks defaults that fit the 2 MiB threads of Rust and rayon, with a test that reaches the limit natively and in wasm32; H3 checks the threads `luna.script` runs scripts on, and H4 sets the wasm32 module's stack size from it.
- **Over the limit** throws a `RangeError` ("Maximum call stack size exceeded"), catchable as in every engine; uncaught at the boundary of a sandboxed module it is `LIMIT`, as today (`quickjs.rs`'s mapping).
- Because depth is counted in slots, a recursion fails at the same depth on every target, which QuickJS-NG's byte limit on the C stack did not give (engine §2.5).

## 13. Embedding in `luna.script`

### 13.1 The API

```rust
pub struct Runtime { … }   // a heap, its limits, atoms, jobs; Send, one thread at a time
pub struct Context { … }   // a realm in a runtime
pub struct Limits { pub fuel: Option<u64>, pub memory: Option<u64>, pub stack_slots: u32 }

impl Runtime {
    pub fn new(limits: Limits, host: Box<dyn Host>) -> Runtime;
    pub fn context(&mut self) -> Context;                 // copied from the template when one is set
    pub fn set_template(&mut self, template: &Template);  // §13.3
    pub fn run_jobs(&mut self) -> Result<(), Exception>;
    pub fn refuel(&mut self, units: u64);
    pub fn collect(&mut self);
    pub fn terminator(&self) -> Terminator;               // Send + Sync
}

pub trait Host: Send {
    fn load_module(&mut self, cx: &mut Context, referrer: &str, specifier: &str,
                   attributes: &[(Atom, Value)]) -> Result<Source, Exception>;
    fn now_ms(&mut self) -> Option<f64>;                  // None: Date.now throws a TypeError, no clock
    fn time_zone(&mut self) -> TimeZone;
    fn default_locale(&mut self) -> String;
    fn unhandled_rejection(&mut self, cx: &mut Context, promise: Value, reason: Value);
    fn init_import_meta(&mut self, cx: &mut Context, module: &str, meta: Value);   // M1
    fn timer(&mut self, after_ms: f64, job: Job);         // Atomics.waitAsync's timeouts, M3
}
```

- **Native functions**: `Context::function(name, length, f)` where `f: fn(&mut Call, this: Value, args: &[Value]) -> Result<Value, Exception>` with host data; `luna.script`'s raw functions (`raw::RAW`) bind this way, without a JavaScript wrapper or argument conversion layer (§13.2).
- **External buffers** (built with `ArrayBuffer` in C5 and typed arrays in C6; H2 makes them part of this API): `Context::external_buffer(ptr, len, read_only)` makes an `ArrayBuffer` over memory the host owns; `detach` ends it. A store into a read-only one (through a typed array or `DataView`) throws a `TypeError`, as ES2027's immutable buffers will; only the host can make one, so test262 never sees it.
- **Errors** come back as `Exception { value, name, message, stack, position }`, or `Terminated { fuel | memory | stopped }`.

### 13.2 `Backend::Luna`

`luna-js` implements `luna.script`'s seam (`backend::Engine`: `evaluate`, `load`, `unload`, `run_chunks`, `invoke`, `serve`, `refuel`, `script_eval`, `replica`; scripting §6.7) as `Backend::Luna`, beside `Backend::QuickJs` and `Backend::Browser` until the switch:

- **Program**: the transformed files of `Program::build`, loaded through the module hook with the import rules; the runtime (`luna.js`) and the contract modules as today; `PRUNE` before them (or in the template, §13.3).
- **Columns in place**: each chunk call's columns, entities and marks as external buffers (read terms and entities read-only), detached after the call; the runtime's views make typed arrays over them as today.
- **Raw functions** as native functions over the call's `Scope`: the arguments are `Value`s read directly (numbers, strings, typed-array bytes), with no rquickjs conversion.
- **Faults**: an exception becomes a `Fail` through `backend::thrown`; termination becomes `LIMIT`; positions through the source map as today.
- **Promises**: jobs drained after every entry call; one still pending is a fault, as today.
- **The host's answers**: no clock (`now_ms` is `None`, so `Date.now()` and a `DateTimeFormat.format()` without a date throw a `TypeError` saying the host gives no clock; the `Date` global itself stays pruned), UTC as the time zone, the default locale of §10, no timers, and an empty `import.meta`.
- **`luna.math`**: on `luna-js`, `math`'s functions are `Math`'s own (the same bits), so the runtime skips compiling `math.js` there; `platform` modules keep refusing `**`, since the same module runs on the browser's engine on the web.
- **The compiled form**: `__luna_enter`, captures, cells and trampolines work as on QuickJS-NG from H3; from K2 a checked entry is a native function that encodes `Value`s by the compiled signature itself (§17).

### 13.3 Contexts, replicas, eval and the context template

- A **runtime per script module load**, per replica (one per pool thread, scripting §7.4) and per `script.eval` call, as QuickJS-NG has today; a runtime moves between threads but runs on one at a time, under the host's call lock.
- **The context template**: building a realm's intrinsics and evaluating the pruning and `luna.js` cost most of a fresh context. `luna.script` builds them once per process into a template (a heap image held in memory) and each new context starts as a copy of it. It is never written to disk and never loaded from anywhere but the process that made it, so the rule that no bytecode comes from outside holds. Not to be called a snapshot: in luna that is the Registry's save primitive.
- **Gates** (§18): a context from the template, and `script.eval` of `return 1` end to end.

### 13.4 Positions, errors and `stack`

Errors carry `file:line:column` from the position table, mapped by `luna.script` through the source map to the author's file. An `Error` gets an own `stack` property when constructed, one line per frame (`at name (file:line:column)`), as QuickJS gives; ES2027's `Error.prototype.stack` is not implemented. Messages are luna's own English text, not QuickJS's.

### 13.5 Determinism

Everything in `luna-js` is deterministic for a given program and input: frees, cycle passes, fuel, hashing of property keys, the order of everything ECMA-262 orders. Natively and in wasm32 it is the same code with the same `libm` and the same accounted sizes, so a sandboxed module or an eval gives the same bits on both, which QuickJS-NG over two C libraries did not (scripting §11.3). What `luna.script` prunes (time, randomness, the collector's observability) stays pruned.

### 13.6 Debugging

None in this design, as QuickJS-NG has none: trusted modules on the web use the browser's DevTools. A debugger over the Debug Adapter Protocol is a later ticket when a consumer asks.

## 14. Conformance

### 14.1 The test262 runner

- `crates/luna-js/tests/test262.rs` (`#[ignore]` for the full run; a sample of 500 tests from the in-scope list, fixed per pin, runs in `cargo test`): reads the test's front matter, its `features`, `flags` (`onlyStrict`, `noStrict`, `module`, `raw`, `async`, `CanBlockIsFalse`, `CanBlockIsTrue`) and `negative` (phase and type), prepends the harness files it `includes`, and runs it in each mode on a fresh runtime from the template.
- **The `$262` host**: `createRealm`, `evalScript`, `detachArrayBuffer`, `gc`, `global`, `agent` (`start`, `broadcast`, `getReport`, `sleep`, `monotonicNow`, on threads), `print` for async tests.
- **A report** per directory (passed, failed, known, skipped by feature) written to `target/test262/report.json`; each slice's "Done when" names the directories it moves and the counts are recorded on its ticket.
- **Sources**: test262 and official QuickJS are not vendored; `tools/fetch-js-sources.sh` fetches both at the pins of `sources.toml` once into a shared cache (`~/.cache/luna/`), outside every checkout, and `LUNA_JS_SOURCES` names another place. A test that needs them and finds none fails, naming the script. T3's 473 vendored files stay where they are, for the compiled form's subset.

### 14.2 The oracle

- `luna-js-oracle` builds official QuickJS from the cache with `cc` (natively on x86-64 Linux, `-O2`, with its Intl; its Temporal is left out where its build allows, else built and unused; both need `__int128`, which the test machine's compiler has) and runs a program, returning what it printed and how it ended.
- **What is compared**: the printed values and the kind of each exception (constructor, never message) of a corpus (`crates/luna-js/tests/oracle/`, one file per implementation-defined behaviour luna follows: intrinsics' property order, `sort` with an inconsistent comparator, `Date.parse` of non-standard strings, `Number.prototype.toString` in radixes other than 10, `Function.prototype.toString` of built-ins, Intl's option processing) and of generated programs (§14.3).
- **What is not**: transcendentals (luna's are `libm`'s; checked against `libm`), messages and `stack` (luna's own), limits, proper tail calls, Intl's formatted text (§10), and what QuickJS implements outside `luna-js`'s scope (ES2026's seven additions, what master has of ES2027, any Intl later than the 12th edition): corpus and generated programs do not use it, and a corpus file that lists an intrinsic's own keys skips the names of §1.3's excluded features.

### 14.3 The program generator

`luna_js::fuzz` generates programs from a seed (like `luna_tsc::fuzz`): expressions over every operator and coercion with edge values, objects and arrays with shape changes, closures, exceptions, generators, string operations, built-in calls with edge arguments; it runs each on `luna-js` and the oracle and reports a difference with its seed and a reduced program. A bounded run (fixed seeds) is a test; a long run is `#[ignore]`, run by slices that grow the engine.

## 15. The web (ADR 0052)

| Code | Native | Web |
|---|---|---|
| trusted script modules, interpreted | `luna-js` | the browser's engine, in the script realm (scripting §6.4) |
| their compiled functions | the module library | the module library linked into the wasm module |
| their typed functions, typed tier | Cranelift | WebAssembly emitted at load |
| sandboxed modules, `script.eval`, script tests' driver | `luna-js` | `luna-js` in the wasm module |

- **`luna-js` in the engine's wasm module** replaces QuickJS-NG there (+1.11 MB, 406 KB gzipped today, scripting §11.1): plain Rust on `wasm32-unknown-unknown`, no libc shim. Its growth is gated (§18).
- **Intl's data on the web**: the plural and decimal data `luna-i18n` already compiles in stays; the rest of Intl's data (date, collation, list, display names, units) comes for the build's languages, the package's `languages` (localization §12; the project's list, §3.1, when the package names none) plus `en`, as an ICU4X data blob the cooker writes into the pack (`icu_provider_blob`); a locale outside them falls back as ECMA-402's negotiation does. Natively, compiled data for every locale. I6 builds it and records the sizes; this is open question 2 (§20).
- **Trusted modules use the browser's `Intl`**, whose data is the browser's.
- **What differs between the two engines on the web**: transcendentals (hence `luna.math` for `platform` modules and modules that ship compiled, scripting §6.6, compiled-scripts §3.3), and choices ECMA-262 leaves open. Module tests and the browser smoke run each script module on both (scripting §6.10's runs, with `luna-js` in place of QuickJS-NG).

## 16. The typed tier (ADR 0051)

### 16.1 What it compiles, and where

- **What**: the functions `luna-tsc` types completely, the same set the compiled form compiles to Rust (compiled-scripts §2.1), from the same typed IR (`crates/luna-tsc/src/ir.rs`).
- **When**: at each load of a trusted script module in a build that carries the JIT, on a background thread; until a function's code lands it runs interpreted, and the switch happens at a frame boundary, as a reload does (jit §4.1).
- **With the compiled form**: a module loaded with a module library runs its linked functions from the library; functions the library does not link (stale after an edit, or never compiled) go to the typed tier when the build carries it. A module without a library has its typed functions compiled by the typed tier alone.
- **Builds**: `luna-script`'s feature `jit` is on natively by default (through the `luna` facade), and a setting decides per build: until T6, `ScriptSettings.jit` (on in builds with debug assertions and in the editor, off otherwise); from T6, the project's module sections (`jit`, with `[when]` overrides). A shipping build that never wants it leaves the feature out. Natively on Linux, Windows, macOS and Android (x86-64 and aarch64); on the web as WebAssembly; never on iOS or consoles (jit §5).
- **Never** for sandboxed modules or `script.eval`: they run interpreted only, as compiled code never runs for them (ADR 0042).

### 16.2 Native: Cranelift

- `luna-jit` lowers each IR function through `cranelift-frontend` (0.137.1, in the local cache): numbers to `f64`, `f32`, `i32` and `i64` per refinement; host operations as calls to the host-table functions a module library calls through ABI 2.6; the runtime's helpers (`luna-js-num`'s conversions and `libm`, `luna-script-rt`'s arena, `JsMap`, faults) as calls to the same Rust functions the emitted Rust calls; a fault as a returned status and site. Only arithmetic, comparisons, control flow and column addressing are generated per lowering (jit §4.1).
- **The output is a module library in memory**: the description (keys, fingerprints, signatures, captures, sites, cells, layouts, compiled-scripts §5.3) and an entry table of `luna_module_call`, `run_chunk` and `api_call` over the generated functions, given to `luna.script` as `Library::Jit`, which links by fingerprint exactly as `Library::File` and `Library::Linked` do (compiled-scripts §5.4). Checked entries, trampolines, captures, module cells, fault sites and `script.describe`'s forms are unchanged; `script.describe` reports such a function's form as `jit`.
- **Typing at load**: the checker and typer of `luna-tsc` run in the engine (feature `jit` of `luna-script`), typing from the running App's declarations (components, channels, API descriptions), as `luna_script::testing::build_library` already gathers them; J1 gives `luna-tsc` a public entry to the typed IR (`luna_tsc::typed`), which is crate-private today.
- **Code memory**: one `JITModule` per load of a script module, with a `JITMemoryProvider` of luna's (read-write, then read-execute when finalised), freed at a frame boundary once no load links functions from it (a reload keeps the previous load's code while the new load still links its unchanged functions); on macOS one reserved `MAP_JIT` region written through `pthread_jit_write_with_callback_np` (jit §5).
- **No speculation**: types are proven before compiling; a checked entry tests the arguments and runs the interpreted body on a mismatch.

### 16.3 Web: WebAssembly

- `luna-jit`'s second lowering writes one WebAssembly module per load of a script module, holding all its typed functions: imports the engine module's memory, its indirect function table and the host functions the generated code calls; exports the functions, which `luna.script` installs in the table and lists in the same `Library::Jit` entry table.
- Compiled with `WebAssembly.compile` (asynchronous, so no main-thread size limit and no frame stall), instantiated, linked at the next frame boundary after it resolves (jit §4.2).
- The engine module's build exports its memory and an indirect function table; a page whose CSP lacks `'wasm-unsafe-eval'` gets no typed tier and runs those functions as before (interpreted or from the linked library), reported once by `script.list`.
- Natively, tests run the generated modules on a WebAssembly interpreter (`wasmi`, a dev-dependency to fetch), so lowering errors fail `cargo test` without a browser; the browser smoke runs them in Chrome.

### 16.4 The edit loop

With the typed tier in the build, `luna.script` watches script modules' files natively (`ScriptSettings.watch_ms`, off by default, set by the example projects under `[when debug]`); a changed file reloads its module at the next frame boundary, the edited functions and their callers are typed and compiled again on a background thread and linked when they land, and the rest keeps its code. On the web the page's engine serves development as today. Gate: save to the new code running within 50 ms for `game.combat` (§18).

### 16.5 Equality and determinism

- **Three lowerings of one IR, four forms**: every module test runs interpreted, compiled and through the typed tier (natively Cranelift; in the browser smoke WebAssembly), with equal snapshot hashes, events and faults; T3's differential fuzzer and test262 subset gain the typed tier's runs (compiled-scripts §11).
- Generated code calls the same `libm` and `luna-js-num` functions as the emitted Rust; Cranelift fuses no multiply-add on its own (0.137.1); stores canonicalise NaN as T3's do; `f32` arithmetic only where one rounding gives the same bits (jit §6.3).
- Tier-up changes timing, never results.

### 16.6 Untyped code

- **Inline caches in `luna-js`'s interpreter** (P1) are the speed untyped code gets, on every platform.
- **A baseline JIT** over `luna-js`'s bytecode is not planned. P3 makes `script.list` report, per trusted module, the median time per frame spent in interpreted functions; when a real game's untyped script time passes about 2 ms a frame on the test machine (after T4 types what it can), a design ticket for a baseline JIT with inline fast paths follows (jit §9, D7).

## 17. The compiler

[`compiled-scripts.md`](compiled-scripts.md) §18 holds the revision; in short:

- **Input**: JavaScript ES modules as tools emit them (ADR 0053); K1 admits the patterns tools emit for the constructs the subset has, and each later slice admits its constructs in their emitted forms too.
- **The reference** becomes `luna-js` at Q1: `check_script_module`'s interpreted runs, the differential fuzzer's interpreted runs and the test262 subset's interpreted runs use it natively; the browser smoke keeps the browser's engine for trusted modules.
- **The boundary still copies by type** (compiled-scripts §4.3): compiled code holds no reference into any interpreter's heap, because on the web a trusted module's interpreted part runs on the browser's engine, where nothing else is possible. T4 therefore proceeds now, on today's boundary, without waiting for `luna-js`. From K2, on `luna-js`, a checked entry is a native function encoding `Value`s itself (no JavaScript-side encoding), and the shared numbers of §7 replace `luna-script-rt`'s.
- **Recursion** compiles from K2: compiled code counts its frames against `luna-js`'s stack limit (§12.3), so both forms fail at the same depth, which T2 could not give against QuickJS-NG's byte limit (compiled-scripts §3.6).
- **T4, T5, T6** go on (their slices are revised: T6 gains the `jit` setting); **T7** (compile on save) is replaced by J2; **T8** (V8 removed) by E0; **T9** stays dropped.

## 18. Gates

Gates are calibrated on the test machine, an Intel Core i5-14490F with an Intel Arc B580 (release, pinned, no other test running; Chrome on the same machine for web rows); each slice that owns a gate records its medians in this table and lowers an absolute gate to twice its median, as earlier designs did. Official QuickJS runs through the oracle crate in the same process run, so relative gates hold on any machine.

| What | Known now | Gate, owned by |
|---|---|---|
| the 100k-row two-column script system (`tests/gate.rs`) | QuickJS-NG 22.2 ms per frame on the i5-14490F, its gate ≤ 25 ms (17.1 ms on the Ryzen 9 9950X, scripting §6.9) | ≤ 25 ms on `luna-js` — H3; ≤ 10 ms — P2 |
| `script.eval` of `return 1`, end to end | QuickJS-NG 0.73–0.86 ms (scripting §8.4, §6.10) | ≤ 0.79 ms — H3; recorded with the template — H2 |
| an API call from a chunk | QuickJS-NG 0.74 µs (scripting §6.9) | ≤ 0.74 µs — H3 |
| a context from the template | QuickJS-NG's context about 0.7 ms (Ryzen 9 9950X, RES §8.3) | ≤ 0.3 ms — H2 |
| jit §3's kernel, combat and agents shapes, interpreted (checked in by Q1 under `crates/luna-js/tests/shapes/`) | official QuickJS 8.04, 9.82, 3.32 ms per frame (jit §3.2) | each ≤ 1.25× official QuickJS in the same run — Q1; kernel ≤ 1.0×, combat ≤ 0.75×, agents ≤ 1.0× — P1 |
| V8-v7 score | official QuickJS 1,696 in a public run (engine §2.4) | ≥ official QuickJS's in the same run — P3 |
| `luna-js` without Intl, stripped native binary growth | QuickJS-NG +1.19 MB | ≤ 2.0 MB — H3 |
| `luna-js` without Intl, web module growth | QuickJS-NG +1.11 MB, 406 KB gzipped | ≤ 1.6 MB, ≤ 600 KB gzipped — H4 |
| Intl's code and data, web module, per build language | not measured | recorded per language; the build's growth with `en` and `zh-CN` ≤ 1.5 MB gzipped — I6 |
| the full test262 run in scope, 16 threads | not measured | recorded — A3 onwards |
| the typed tier: `gate.rs`'s 100k-row system and the counter's `scale` | the kernel through Cranelift 0.257 ms against emitted Rust 0.209 ms (jit §4.1) | within 1.5× the compiled form — J1 |
| the typed tier: compile per function | 50–110 µs (jit §4.1) | median ≤ 150 µs — J1 |
| the typed tier: save to running, `game.combat` | not measured | ≤ 50 ms — J2 |
| the typed tier on the web: `gate.rs`'s system in Chrome | the kernel 0.264–0.275 ms in V8 (jit §4.2) | within 1.5× the compiled form linked into the module — J4 |
| a checked entry, scalar arguments, on `luna-js` | QuickJS-NG 0.59 µs (compiled-scripts §14) | ≤ 0.2 µs — K2 |

Equality is a count and holds on every machine: snapshot hashes, events and faults equal in every form, fuel and stack counts equal natively and in wasm32.

## 19. Order, phases and slices

### 19.1 How V8 and QuickJS-NG leave

1. **V8 first** (E0): it is off by default, so removing it changes no default build; T8's contents without its dependencies on T4 and T7.
2. **QuickJS-NG stays** natively and in the web module while `luna-js` grows; scripts keep running on it.
3. **`luna-js` joins as a third backend** (H3 natively, H4 on the web), selected by `LUNA_SCRIPT_BACKEND=luna` and in tests, running every `luna-script` test.
4. **The switch** (Q1): `luna-js` becomes the default for everything QuickJS-NG ran, and the compiler's reference moves to it; QuickJS-NG stays selectable for one slice.
5. **QuickJS-NG and rquickjs leave** (Q2).

### 19.2 Phases

| Phase | Slices | Lines (code and tests) | test262 target at its end (of the ES2025 scope, §1.3) |
|---|---|---:|---|
| 0. V8 leaves | E0 | −1.6k | — |
| A. Core interpreter and objects | A1–A6 | 21k | ≥ 90% of `language/` and of clauses 19–20's `built-ins/` directories among tests whose features are A's (everything B–M add left out); scope ≥ 25% |
| B. The language | B1–B5 | 15k | `language/` without modules, eval and `with` ≥ 95%; `built-ins/Promise` ≥ 98%; scope ≥ 50% |
| C. Built-ins by clause | C1–C12 | 29.5k | `built-ins/` without `RegExp`, `Atomics` and agents ≥ 98%; scope ≥ 85% |
| R. Regular expressions and Unicode | R1–R4 | 11k (+ generated tables) | `built-ins/RegExp`, `language/literals/regexp`, `String`'s regular-expression and case methods, `annexB/built-ins/RegExp` ≥ 99%; scope ≥ 92% |
| M. Modules, realms, eval, Atomics | M1–M4 | 11.5k | modules, eval code, `with`, `Atomics`, `SharedArrayBuffer`, `annexB` each ≥ 98%; scope ≥ 99.0% |
| H. Limits and embedding | H1–H4 | 9k | no regression; every `luna-script` test on `luna-js` natively and in the browser smoke |
| Q. The switch | Q1–Q2 | 1k (−2k removed) | scope ≥ 99.2% (official QuickJS 99.23% of the ES2026 scope at the same pin, directory-level, §1.3); every known failure with a reason |
| I. Intl | I1–I7 | 19.5k | `intl402/` in scope ≥ 95%; the locale-sensitive tests of `built-ins/` ≥ 99% |
| P. Interpreter speed | P1–P3 | 7k | no regression |
| J. The typed tier | J1–J5 | 13k | T3's test262 subset in every form |
| K. The compiler | K1–K2 (and T4–T6 revised) | 5.5k | T3's subset in every form; grows with T4 |
| **Total** | **55 new slices** | **about 143k** | |

A phase's target is checked by the slice that ends what the phase moves in test262: A5, B5, whichever of C's slices lands last, R4, M4, Q1, I7; A6 and the H slices move no test262 directory.

### 19.3 Order and tracks

Two tracks can run side by side:

- **The engine** (serial at its core): E0 → A1 → A2 → A3 → A4 → (A5, A6, H1) → B1 → (B2, B3, C1, C3, C7, C10) → B4 → (B5, H2) → C2, C4–C6, C8, C9, C11, C12 → R1–R4 → M1–M4 → H3 → H4 → Q1 → Q2 → I1–I7 → P1–P3. The critical path to Q2 is about 17 slices and to the last slice about 22; C's, R's and I's slices run three at a time once their dependencies land. H1 lands early, so every later slice charges fuel for the long built-ins it adds (§12.1).
- **The compiler and the typed tier** (from now, on today's boundary): T4 → T5 → T6 and K1 beside them; J1 → J2, J4; J3 after T4; J5 after J3 and J4; K2 after Q2 and T4.

Recommended: E0 first; J1 and T4 early on the second track, since without V8 typed code otherwise develops at QuickJS-NG's speed; Intl after the switch, so QuickJS-NG leaves as early as the conformance allows and Intl's data question (§20) can be answered meanwhile.

### 19.4 Slices

A slice is a section of this design's work: its file under `js-engine-slices/` says what it contains, its tests and when it is done. Slices are built in thirteen **packages**. A package is one issue, one branch, one review and one merge into the map's integration branch; it is done when every slice in it is, and its slices are built in the order of the table below. (Decided 2026-11-15: an issue, a review and a merge for each of 53 slices cost more in hand-offs than they bought.)

| Package | Slices | Issue | Lines | Starts after |
|---|---|---|---:|---|
| 1. The core | A1–A4 | #463 | 15k | E0 |
| 2. The global object, the oracle and the limits | A5, A6, H1 | #467 | 8k | package 1 |
| 3. The language | B1–B5 | #469 | 15k | package 2 |
| 4. Numbers and text | C1, C2, C3, C8, C11 | #474 | 12.5k | package 2 |
| 5. Collections, iteration and reflection | C4, C7, C9, C10, C12 | #477 | 11.5k | package 3 |
| 6. Binary data and shared memory | C5, C6, M3 | #478 | 8k | packages 4 and 5 |
| 7. Unicode and regular expressions | R1–R4 | #486 | 11k | package 1 for the ports; package 4 for `String`'s methods |
| 8. Modules, realms and the conformance sweep | M1, M2, M4 | #490 | 9k | packages 3 to 7 |
| 9. The embedding and the switch | H2, H3, H4, Q1, Q2 | #495 | 8k | package 8 |
| 10. Intl | I1–I7 | #500 | 19.5k | packages 4 and 7; I6 after package 9 |
| 11. Speed | P1–P3 | #507 | 7k | package 9 |
| 12. The typed tier | J1–J5 | #510 | 13k | T3; J3 and J5 after T4 |
| 13. The compiler reads JavaScript | K1, K2 | #515 | 5.5k | T3; K2 after package 9 and T4 |

Packages 2 to 7 widen once the core runs: 3 and 4 beside each other after 2, then 5 and 6; package 7's ports of `libunicode` and `libregexp` need only the core's strings and start beside package 2. Packages 12 and 13 start at once, beside the core. A slice's "Depends on" in the table below still says what it needs inside and across packages.

| Slice | Title | Depends on | Lines |
|---|---|---|---:|
| [E0](js-engine-slices/E0.md) | V8 removed | — | −1.6k |
| [A1](js-engine-slices/A1.md) | `luna-js` values, heap, atoms and strings; `luna-js-num` | E0 | 4k |
| [A2](js-engine-slices/A2.md) | Objects, shapes, properties and native functions | A1 | 3.5k |
| [A3](js-engine-slices/A3.md) | First light: oxc front end, register bytecode, global code; the test262 runner | A2 | 4k |
| [A4](js-engine-slices/A4.md) | Functions, closures, calls, exceptions and tail calls | A3 | 3.5k |
| [A5](js-engine-slices/A5.md) | The global object and the fundamental objects (clauses 19–20) | A4 | 3.5k |
| [A6](js-engine-slices/A6.md) | The oracle: official QuickJS for tests, the corpus and the program generator | A4 | 2.5k |
| [B1](js-engine-slices/B1.md) | Destructuring, spread, iteration, templates and computed keys | A5 | 3.5k |
| [B2](js-engine-slices/B2.md) | Classes and private names | B1 | 3.5k |
| [B3](js-engine-slices/B3.md) | Generators | B1 | 2.5k |
| [B4](js-engine-slices/B4.md) | Promises, the job queue, async functions and async iteration | B3 | 3.5k |
| [B5](js-engine-slices/B5.md) | Annex B's language and sloppy mode | B2 | 2k |
| [C1](js-engine-slices/C1.md) | `Number` and `Math`; `dtoa` ported into `luna-js-num` | A5 | 2.5k |
| [C2](js-engine-slices/C2.md) | `BigInt` | C1 | 3k |
| [C3](js-engine-slices/C3.md) | `String` (without regular expressions) and the URI functions | A5 | 2.5k |
| [C4](js-engine-slices/C4.md) | `Array` | B1 | 3k |
| [C5](js-engine-slices/C5.md) | `ArrayBuffer`, `SharedArrayBuffer` and `DataView` | C1 | 2.5k |
| [C6](js-engine-slices/C6.md) | Typed arrays and `Float16Array` | C4, C5 | 3k |
| [C7](js-engine-slices/C7.md) | `Map`, `Set`, `WeakMap`, `WeakSet` and `groupBy` | B1 | 2.5k |
| [C8](js-engine-slices/C8.md) | `JSON` | C3 | 1.5k |
| [C9](js-engine-slices/C9.md) | `Iterator` and its helpers | B4 | 2k |
| [C10](js-engine-slices/C10.md) | `Reflect` and `Proxy` | A5 | 2.5k |
| [C11](js-engine-slices/C11.md) | `Date` | C1 | 3k |
| [C12](js-engine-slices/C12.md) | `WeakRef` and `FinalizationRegistry` | C7 | 1.5k |
| [R1](js-engine-slices/R1.md) | `libunicode` ported: case mapping, normalization, tables | C3 | 2.5k |
| [R2](js-engine-slices/R2.md) | `libregexp` ported I: parser and compiler | R1 | 3k |
| [R3](js-engine-slices/R3.md) | `libregexp` ported II: matcher, `RegExp` and `String`'s regular-expression methods | R2 | 3.5k |
| [R4](js-engine-slices/R4.md) | Properties of strings, `v`-flag sets and Annex B's regular expressions | R3 | 2k |
| [M1](js-engine-slices/M1.md) | Modules: records, linking, top-level `await`, attributes, JSON modules, `import()` | B4 | 3.5k |
| [M2](js-engine-slices/M2.md) | Realms, `eval`, `with` and dynamic functions | B5, M1 | 3.5k |
| [M3](js-engine-slices/M3.md) | Agents, `SharedArrayBuffer` and `Atomics` | C6 | 2.5k |
| [M4](js-engine-slices/M4.md) | Conformance sweep to 99.0% of ES2025 | C1–C12, R4, M1–M3 | 2k |
| [H1](js-engine-slices/H1.md) | Limits: fuel, accounted memory, stack, equal natively and in wasm32 | A4 | 2k |
| [H2](js-engine-slices/H2.md) | The embedding API and the context template | H1, B4 | 2.5k |
| [H3](js-engine-slices/H3.md) | `Backend::Luna` in `luna.script`, natively | H2, M4 | 3k |
| [H4](js-engine-slices/H4.md) | `luna-js` in the web module | H3 | 1.5k |
| [Q1](js-engine-slices/Q1.md) | The switch: `luna-js` by default, the compiler's reference moves | H4 | 1k |
| [Q2](js-engine-slices/Q2.md) | QuickJS-NG removed | Q1 | −2k |
| [I1](js-engine-slices/I1.md) | `Intl`, locales, negotiation and `Intl.Locale` | A5, C3 | 3k |
| [I2](js-engine-slices/I2.md) | `NumberFormat` and `PluralRules` | I1, C2 | 3.5k |
| [I3](js-engine-slices/I3.md) | `Collator`, `Segmenter` and locale case mapping | I1, R1 | 2.5k |
| [I4](js-engine-slices/I4.md) | `DateTimeFormat` | I2, C11 | 3.5k |
| [I5](js-engine-slices/I5.md) | `ListFormat`, `DisplayNames`, `RelativeTimeFormat`, `DurationFormat` | I2 | 3k |
| [I6](js-engine-slices/I6.md) | Intl's data in builds, and Intl in `luna.script` | I3, I4, I5, H4, L5 | 2k |
| [I7](js-engine-slices/I7.md) | Intl conformance sweep | I6 | 2k |
| [P1](js-engine-slices/P1.md) | Inline caches and feedback | Q1 | 3k |
| [P2](js-engine-slices/P2.md) | Fast paths and dispatch | P1 | 2.5k |
| [P3](js-engine-slices/P3.md) | Untyped script time, and the V8-v7 gate | P2 | 1.5k |
| [J1](js-engine-slices/J1.md) | The typed tier natively: Cranelift, `Library::Jit` | T3 | 3.5k |
| [J2](js-engine-slices/J2.md) | The edit loop on the typed tier, and the builds that carry it | J1 | 2k |
| [J3](js-engine-slices/J3.md) | T4's constructs in the Cranelift lowering | J1, T4 | 2.5k |
| [J4](js-engine-slices/J4.md) | The typed tier on the web: WebAssembly | J1 | 3k |
| [J5](js-engine-slices/J5.md) | T4's constructs in the WebAssembly lowering | J3, J4 | 2k |
| [K1](js-engine-slices/K1.md) | JavaScript input: what tools emit, and composed source maps | T3 | 3k |
| [K2](js-engine-slices/K2.md) | The compiled form on `luna-js`: shared numbers, native checked entries, recursion | Q2, T4 | 2.5k |

### 19.5 The size, honestly

- **About 143k lines** of Rust written (code and tests) in 55 slices, against 90–130k for the engine core in the research (engine §3.5), which left Intl out; generated Unicode tables come on top. The engine without Intl, the JIT or the compiler work is about 104k. Leaving ES2026's seven additions out took about 2k from the first estimate (C4, C6, C8 and C9, 0.5k each; `Error.isError`, `Math.sumPrecise` and upsert are below what A5's, C1's and C7's estimates resolve).
- **Time**: 55 slices, three in flight, a critical path of about 22; at one to two days per slice with its review that is two to four months of continuous work, and quickjs-oxide's four months with four people for the engine core (engine §3.5) points to the upper end. The sweeps (M4, I7) are the least predictable: the last points of conformance are the slowest (engine §3.5), and either may split into more than one slice.
- **Every later edition is luna's work**: ES2026's seven additions are 322 tests, counted per tag, and ES2027's Temporal alone is 6,737 (engine §2.3).

## 20. Decided with this design

The questions this design raised, decided by the lead on 2026-11-14 (the user delegated them; the engine route and its scope are the user's own, on #396). The edition is the user's of 2026-11-15: ECMAScript 2025, where the scope first named ECMAScript 2026 (ADR 0054).

1. **Unicode data**: `luna-js` ports `libunicode`'s tables, as the user chose with the engine's route, generated from the Unicode version the pinned test262 expects; ICU4X's data serves Intl only. A test cross-checks the two where they overlap (§8). Wrapping ICU4X instead is reconsidered only if the web module's size shows the second set of tables matters.
2. **Intl data on the web**: the build's languages as a blob in the pack (§15).
3. **test262 and QuickJS sources**: fetched once into the shared cache (§14.1), never vendored; a test that needs them fails naming the script to run.
4. **The oracle's reach**: kinds of exceptions and values; error messages are luna's own.
5. **Intl's place**: after the switch (§19.3), so QuickJS-NG leaves earlier.
6. **The second track**: J1, T4 and K1 start beside the engine on today's boundary (§19.3).
7. **Proper tail calls**: implemented in strict mode, as ES2025 and every edition since ES2015 require, though official QuickJS, V8 and SpiderMonkey skip them.

## 21. What this design does not do

- No baseline or speculative JIT for untyped code (§16.6).
- None of ES2026's seven additions until the baseline moves (§1.1), and no Temporal, explicit resource management or any other ES2027 feature.
- No debugger (§13.6).
- No bytecode or heap images loaded from outside the process.
- No change to luna's pruning of script globals or to the rejection of `eval` and `Function` in script modules.
- No typed tier for sandboxed code, and none on iOS or consoles.
- No shared heap between compiled code and any interpreter.
