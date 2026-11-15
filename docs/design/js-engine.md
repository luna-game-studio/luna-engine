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

## 7. Numbers: `luna-js-num`, shared with compiled code

- **The conversions** `luna-script-rt` has today (`to_int32`, `to_uint32`, the 8- and 16-bit ones, `js_round`, `min`, `max`, `sign`, `pow`, `is_integer`, `truthy`) move into `luna-js-num`; `luna-js`'s operators and built-ins call them, and `luna-script-rt` re-exports them (K2).
- **Number-to-string and string-to-number** port QuickJS's `dtoa.c` (2025): shortest round-trip digits in ECMA-262's layout for radix 10, `toString(radix)` for 2–36, `toFixed`, `toExponential`, `toPrecision`, and parsing for `Number()`, `parseFloat` and numeric literals. Until C1 ports it, A3 and A5 use an interim conversion over Rust's correctly rounded `f64` parsing and formatting, which C1 replaces. ECMA-262 asks for the fewest digits; T3 made `rt::num_to_string` give QuickJS-NG's extra digit for 54 powers of two (compiled-scripts §11.4, item 8). From K2 both forms print ECMA-262's digits, which the browser's engine prints too.
- **`Math`** calls `libm` 0.2.16 for every transcendental, with ECMA-262's results where C's differ (`pow` of NaN and of ±1 to ±∞, `hypot` of any count), the corrections `luna.math` already makes (scripting §6.10). `rt::hypot`'s fix of T3 (compiled-scripts §11.4, item 5) moves with it. `Math.f16round` is QuickJS's algorithm.
- Because `luna-js`'s `Math.sin` is the function compiled code calls, `luna.math` is not needed where `luna-js` runs; it stays for the browser's engine (§15).

## 8. Regular expressions and Unicode

- **`libregexp` ported** (`regexp`): the parser for the full ES2025 syntax (the `u` and `v` flags, `v`'s set operations and `\q{…}`, named groups with duplicates in alternatives, modifiers `(?ims-ims:…)`, lookbehind, Annex B's legacy syntax outside Unicode mode), a compiler to regular-expression bytecode, and the backtracking matcher with its explicit stack. Where QuickJS polls an interrupt while matching, `luna-js` charges fuel per step (§12.1), so a catastrophic pattern ends with `LIMIT` in a sandbox.
- **`libunicode` ported** (`unicode`): case conversion (full and simple, special casing), canonical and compatibility normalization, the character classes the lexer of regular expressions and `trim` need, the property tables of `\p{…}` (general categories, scripts, script extensions, binary properties, and the properties of strings `v` adds), with QuickJS's table generator ported as a `luna-js` tool that reads the Unicode Character Database. The tables are generated once per Unicode version and checked in; the version is the one test262's property-escape tests at the pin were generated for.
- **One Unicode version** in `luna-js`: the generator's input is recorded beside the tables, and a test compares a sample of properties with `icu_properties` (which `luna-text` and `luna-i18n` link), so a mismatch between the engine's tables and ICU4X's data is a failing test, not a surprise in `Intl.Segmenter` against `\p{L}`.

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
- **The output is a module library in memory**: the description (keys, signatures, captures, sites, cells, layouts, compiled-scripts §5.3) and an entry table of `luna_module_call`, `run_chunk` and `api_call` over the generated functions, linked by key. It is built from the source the load runs, so it needs no fingerprint: every typed function the shipped library does not link is linked from it (as built: §16.7, §16.8). Checked entries, trampolines, captures, module cells, fault sites and `script.describe`'s forms are unchanged; `script.describe` reports such a function's form as `jit`.
- **Typing at load**: the checker and typer of `luna-tsc` run in the engine (feature `jit` of `luna-script`), typing from the running App's declarations (components, channels, API descriptions), as `luna_script::testing::build_library` already gathers them; J1 gives `luna-tsc` a public entry to the typed IR (`luna_tsc::typed`), which is crate-private today.
- **Code memory**: one `JITModule` per load of a script module, with a `JITMemoryProvider` of luna's (read-write, then read-execute when finalised), freed at a frame boundary once its load is replaced or unloaded (a reload keeps no code: §16.8); on macOS one reserved `MAP_JIT` region written through `pthread_jit_write_with_callback_np` (jit §5).
- **No speculation**: types are proven before compiling; a checked entry tests the arguments and runs the interpreted body on a mismatch.

### 16.3 Web: WebAssembly

- `luna-jit`'s second lowering writes one WebAssembly module per load of a script module, holding all its typed functions: imports the engine module's memory, its indirect function table and the host functions the generated code calls; exports the functions, which `luna.script` installs in the table and lists in the same `Library::Jit` entry table.
- Compiled with `WebAssembly.compile` (asynchronous, so no main-thread size limit and no frame stall), instantiated, linked at the next frame boundary after it resolves (jit §4.2).
- The engine module's build exports its memory and an indirect function table; a page whose CSP lacks `'wasm-unsafe-eval'` gets no typed tier and runs those functions as before (interpreted or from the linked library), reported once by `script.list`.
- Natively, tests run the generated modules on a WebAssembly interpreter (`wasmi`, a dev-dependency to fetch), so lowering errors fail `cargo test` without a browser; the browser smoke runs them in Chrome.

### 16.4 The edit loop

With the typed tier in the build, `luna.script` watches script modules' files natively (`ScriptSettings.watch_ms`, off by default, set by the example projects under `[when debug]`); a changed file reloads its module at the next frame boundary, every typed function is typed and compiled again from the saved source on a background thread and linked when it lands; until then the module runs interpreted, never the previous load's code (§16.8). On the web the page's engine serves development as today. Gate: save to the new code running within 50 ms for `game.combat` (§18).

### 16.5 Equality and determinism

- **Three lowerings of one IR, four forms**: every module test runs interpreted, compiled and through the typed tier (natively Cranelift; in the browser smoke WebAssembly), with equal snapshot hashes, events and faults; T3's differential fuzzer and test262 subset gain the typed tier's runs (compiled-scripts §11).
- Generated code calls the same `libm` and `luna-js-num` functions as the emitted Rust; Cranelift fuses no multiply-add on its own (0.137.1); stores canonicalise NaN as T3's do; `f32` arithmetic only where one rounding gives the same bits (jit §6.3).
- Tier-up changes timing, never results.

### 16.6 Untyped code

- **Inline caches in `luna-js`'s interpreter** (P1) are the speed untyped code gets, on every platform.
- **A baseline JIT** over `luna-js`'s bytecode is not planned. P3 makes `script.list` report, per trusted module, the median time per frame spent in interpreted functions; when a real game's untyped script time passes about 2 ms a frame on the test machine (after T4 types what it can), a design ticket for a baseline JIT with inline fast paths follows (jit §9, D7).

### 16.7 As built (J1)

- **What exists.** `luna-jit` (new) lowers `luna-tsc`'s typed IR and compiles it through Cranelift 0.137.1; `luna-script`'s feature `jit` (on in the `luna` facade) uses it at each load of a trusted script module. `luna_tsc::typed` gives the IR, the record shapes, the calls between typed functions, the interpreted functions they call and the library description, numbered from any id.
- **One flat form, two code generators** (departure: the design named one lowering per backend). `luna-jit::lower` turns the typed IR into a flat form (`flat.rs`): functions of typed scalar locals, expression trees without effects, statements with structured control flow as WebAssembly has them, records as bytes behind a pointer, and every JavaScript rule a call of a runtime function. `native.rs` translates that form to Cranelift, and J4's WebAssembly lowering translates the same form, so conversions, NaN stores, evaluation order and faults are decided once. A float store's NaN rule is in one function (`Fx::store_float`).
- **The runtime functions** (`rt.rs`, a table of name, signature and address) are the Rust functions the emitted Rust calls: `luna-script-rt`'s conversions and `libm`, and host operations through `luna_script_rt::Call`, the call record a module library uses over the ABI 2.6 host table. Generated code calls them by address.
- **Faults.** A runtime function that fails keeps its `Fault` in the call record and sets a flag there; generated code tests the flag after each call that can fail and returns. The entry finishes the call as the emitted Rust's `rt::finish` does (status, site, message through `host.fail`), so sites and messages are the library's. A function that cannot fault, and calls only such functions, has no tests.
- **Memory of a call.** Records live in a frame the entry allocates once per call: a function's frame begins where its caller's ends. Typed functions never recurse (a function that calls itself runs interpreted), so the size is known when the module is lowered. A value record is laid out as the boundary encodes it, so a handler's arguments are read in place.
- **Linking** (departure: no `Library::Jit` variant of the public `luna_script::Library`, which names what an App gives a module; the typed tier's code is made by `luna.script` itself). `Linked` holds parts, the library's and the typed tier's, behind one crate-private trait (`library::Code`: `run_chunk`, `call`, `ready`, `land`, `unload`), with their own fault sites and layouts. The typed tier's functions take ids from `0xC000_0000`, so one module links both. The library links first, and since K1 it links every function or none (one fingerprint per module): when it links none (there is no library, or it is stale), every function `luna-tsc` types goes to the typed tier, and `script.list`'s `form` is `jit` (a stale library's `stale` count and `library_error` stay). The tier's code is checked as a library's is: a function that reads an enum runs its code only once the enum's object was found to be its constants, and a helper whose captures a call cannot take runs its interpreted body and is counted in `capture_mismatches`.
- **At load**: the module's declarations are gathered (`ContractModule::typed` for each import, the provided tables' description files), the module is typed and lowered to the flat form before the load returns (the rewrites of the source need to know which functions typed; a module that does not type or lower leaves `jit_error` in `script.list`), and Cranelift runs on a thread of its own. `ScriptModule::begin_frame` links the code when it is there. A registration (a system, a handler, an API entry) names its compiled body at once and uses it from the frame its code is linked; a checked entry returns to the interpreted body until then.
- **`luna.math`.** A module that uses the typed tier is built as one that ships compiled: its interpreted runs use `luna.math` and `**` is `Math.pow`, so a function gives the same bits before and after its code lands. `Math` in a debug build (typed tier on) and a release build (off) can therefore differ in the last bits for a module that is not `platform`.
- **`ScriptSettings.jit`** (0 the build decides, 1 on, 2 off) came with J1 instead of J2: `luna-script`'s own tests need to turn the tier off, so what they run does not depend on which features the workspace unifies. `luna_script::testing::with_jit` overrides it per thread (`Off`; `Wait`, which links a load's code before the load returns; `Hold`, which links nothing), and `jit_modules`, `jit_failures` and `jit_compile_times` report what happened.
- **Not built: `memory.rs`.** Cranelift's own memory provider maps the code writable and makes it executable when the module is finalised; `luna-jit` frees it when the library drops (one `JITModule` per load, dropped with the module's host at unload). A reserved `MAP_JIT` region for macOS is not written: there is no macOS machine to test it on, and nothing ships there yet.
- **A fault in the tier's code** names the frame that faulted only (`at scaled (counter.ts:164:29)`), where the interpreter gives the chain of calls below it: the same text as the compiled library's fault, which `checked_entries_trampolines_captures_and_faults_behave_as_with_a_compiled_library` compares whole.
- **A compile that fails after the load** (Cranelift refusing a function, which is a bug of the lowering) leaves the functions interpreted and is reported by `testing::jit_failures`. J1 wrote it to stderr only and left the functions listed as `jit`; since J4 it is `script.list`'s `jit_error` (§16.9).
- **Tests.**
  - `luna-jit/tests/lower.rs`: every operator of `fuzz::OPERATORS` (and five `f32` ones) over every pair of `fuzz::EDGES` and four NaNs with payloads, a module of every construct, and fault sites, each against the emitted Rust built as a library.
  - `the_verifier_accepts_every_function_of_the_example_modules` is in `luna-script/tests/compiled.rs`: the example modules type against their Apps' declarations, which `luna-jit` cannot gather.
  - `luna-script/tests/jit.rs` runs `tests/library/counter` through the tier. That fixture's library is written by hand and links functions `luna-tsc` does not type (`spawnCounter`, the nested `times`, `relayed`, `edges`), so `checked_entries_trampolines_captures_and_faults_behave_as_with_a_compiled_library` compares every step's result in three forms and counts compiled calls, trampolines and capture records for the functions the tier types.
  - `check_script_module` runs each module's checks and tests in the third form, and fails when the tier compiled nothing for the module (it does not type or lower: `jit_error`) or a compile failed; the fuzzer (20 seeds, 2,000 systems and capabilities) and the 116 admitted test262 tests give the same rows, snapshots, results and faults through the typed tier as compiled and interpreted, and the fuzzer's tier run must make as many calls of compiled code as the library's, so it is the tier's code that is compared.
  - The tier's tests are built with the feature `jit`: `cargo test -p luna-script --features jit` runs them (the workspace's runs turn it on through `luna-tsc`); `cargo test -p luna-script` tests the build without it. `the_verifier_accepts_every_function_of_the_example_modules` is built only with debug assertions, since a release build compiles without Cranelift's verifier.
- **Measured** on the Intel Core i5-14490F, release, pinned to threads 0–11, while other worktrees built (load average 4.5 to 9):
  - the 100k-row two-column system: typed tier 0.326 ms per frame, compiled 0.280 ms (1.17×; 1.21× and 1.22× in two other runs), QuickJS-NG 22.2 ms;
  - the counter's `scale` over 100k counters: typed tier 0.123 ms, compiled 0.111 ms (1.11×, three runs alike). Before a rows loop tested once a turn and a throw's path left the hot one it was 1.51×;
  - compile: a median 230 µs per typed function over the example modules' nine (208 to 256 µs in five runs; each function's fastest of five compiles), 2.2 ms for all nine. The design's 150 µs came from one 288-byte kernel; these functions are larger, and one with an entry wrapper is two Cranelift functions. The gate is twice the median: `the_median_typed_tier_compile_takes_at_most_460_us_per_function`. The test counter's eight typed functions are twelve Cranelift functions and 3,154 bytes of x86-64;
  - typing and lowering, which a load waits for: 63 to 77 µs for a module of one system;
  - a stripped release binary that loads a script module grows from 8.72 MB to 14.58 MB with the feature (+5.86 MB: Cranelift, `luna-jit`, and `luna-tsc`'s checker and typer).

### 16.8 As built (J2)

- **Settings.** `ScriptSettings.watch_ms` (0, off, by default) joins `jit`, which J1 already brought. `examples/demo`'s project sets `watch_ms` to 250 under `[when debug]`; `examples/gameplay` has no project file, so the App its tests build sets it in debug builds.
- **The watch** is `luna.script.watch`, an exclusive system of `luna.script` in the `Last` stage, native only (`src/watch.rs`). Each loaded trusted script module that came from a directory registers its files (`Program::build`'s list) with their size and modification time; every `watch_ms` the system compares them. A changed module is checked first, then reloaded by `module.reload`, queued with `luna_app::invoke_async` for the frame's invoke boundary: the frame that sees the save runs the old module, the next one the new.
- **A failed reload** (departure). `App::reload_module` unloads before it loads, so a load that fails leaves the module unloaded, which is not "keeps the old module running". The watch therefore builds the new program before it queues anything: every file transformed, every import checked against the module's dependencies (`ModuleContext::dependencies`, new). A source that does not read leaves the module running, and `script.list`'s `error` names the file, line and column until the next save. An error that only shows when the code runs (a throw in `load()`) still ends as a failed `module.reload` does, with the module unloaded and the error listed; the watch keeps looking at its files, and the next good save loads it again.
- **A reload keeps no code** (revised after the review; J2 first kept the code of every function whose key and fingerprint were unchanged). A helper's parameter types come from its callers' arguments, so a save that edits only a caller changes what the helper compiles to: kept code was called with the new signature, which gave wrong results, `NOT_FOUND` and heap corruption. Every load therefore compiles every typed function from its own source; until the new code lands at a frame boundary the module runs interpreted, and no code of the previous load runs again. The previous load's code is freed with it. `luna_jit::Library::keeping`, the kept state and the numbering kept across loads are deleted. Two saves within one compile link only the second's code: the first's is dropped with its load.
- **A save is whole before it loads.** The watch reloads a module once two looks in a row see its files the same, so an editor that truncates a file and writes it a moment later never loads an empty module; a reload the watch queued is forgotten at its next look, whatever it ended with.
- **Tests.** `tests/watch.rs` (five, and seven under the feature: three programs whose save changes a helper's parameter type, its result record or whether it is typed, each equal to a fresh load's results and the interpreter's), three more in `tests/jit.rs` for the setting, and the gate `a_save_reaches_the_new_code_within_24_ms` on `tests/library/counter` (T4 has not landed; the gate moves to `game.combat` with it).
- **Not done.** The operation `op.script.develop` has no Chinese text in `docs/zh-CN.docs.toml`. The C program of the gameplay example (`luna-capi/tests/c/gameplay.c`) does not set `watch_ms`.
- **Measured** on the Intel Core i5-14490F, release, pinned to threads 0–11, load average 14 from other worktrees' builds: from the write of `counter.ts` with `scaled` edited to the code of `scaled`, the `scale` system and the `scaled_sum` handler linked, a median 12.0 ms over 21 saves (11.5, 12.0 and 12.2 ms in three runs), with `watch_ms` 1 and frames run back to back. The time is the reload itself (the module's context, its files transformed and typed, `load()` run); the three functions compile in under a millisecond.
- **Measured again with every function compiled at a save** (the gate waits for all of the counter's typed functions; the watch now also waits one look for the file to settle, which `watch_ms` 1 makes about a millisecond), same machine and pinning, load average 8 to 11.5: medians of 21 saves 8.35, 8.70 and 12.45 ms in three runs (median 8.70 ms). With load average 13 to 14.5 they were 14.25, 17.73 and 23.78 ms. The compile gate in the same runs: a median 238, 269 and 282 µs per function (269 µs); at load 13 to 14.5, 431 to 491 µs, which failed its 460 µs gate twice.

### 16.9 As built (J4)

- **What exists.** `luna-jit::wasm` writes one WebAssembly module per load from the flat form J1 built, lowered with 32-bit pointers; `luna-jit` builds for wasm32 without Cranelift. On the web `luna.script` hands the module to the page (`src/runtime/tier.js`), which compiles it with `WebAssembly.compile`, grows the engine module's function table, instantiates it and so has its functions in the table; `luna.script` asks at each frame's start whether that is done and then links the functions through the same entry table as natively (`luna_jit::Library::installed`: a function pointer is a table index there). Until then, and for functions the tier does not type, the script realm runs them.
- **The module's shape** (departure: no exports). It imports `env.memory`, `env.table`, `env.base` (a constant global: its first function's place in the table) and one function `rt.<name>` per runtime function its code calls, and an element segment at `base` puts every function into the table when the module is instantiated. Nothing is exported, so the page sets no slots, and calls between the module's functions are direct.
- **The runtime functions are not exported by name** (departure). The engine module tells the page each imported function's index in its own table (on wasm32 a Rust function's address is that index), and the page takes the function from the table. The engine module therefore gets no new exports and no list of stable names to keep; its build needs only a table that can grow (`-C link-arg=--growable-table`, which `examples/demo/build.rs` passes for wasm32) and `wasm-bindgen`'s export of it (`wasm_bindgen::function_table()`).
- **The encoder is `luna-jit`'s own** (departure: no `wasm-encoder`), 409 lines: the build is offline, and the flat form's statements are WebAssembly's structured control flow already, so a function is written in one pass.
- **`luna.script`'s tier is one module on both targets** (`tier.rs`); what differs is the compile it starts: a thread running Cranelift natively, `web::TierCompile` on the web. No load keeps code there (nothing watches files in a browser). When the load's tier is dropped the page empties its table slots; the table itself never shrinks (a `shortcut:` in `tier.js`).
- **A compile that fails is in `script.list`**, on both targets: `jit_error`, with the functions that were counted `jit` counted and listed as interpreted. A frame's start has no Registry, so the module queues its new status in its App's queue (one per App, so Apps on one thread never take each other's) and a system at the frame's end records it (`luna.script.watch` natively, `luna.script.tier` on the web). Code that arrives changes nothing in the Registry: the frame it lands in is the machine's, and `examples/demo`'s `six_hundred_fixed_steps_give_the_same_registry_on_1_and_8_threads` failed while the compile's time was kept there. How long compiles took is `luna_script::testing::jit_compile_times` (per function natively; on the web one time per load, from the load until its functions were linked).
- **A page that refuses the module.** Any rejection (the compile, growing the table, the instantiation) ends as `jit_error` on that load. The page then compiles an empty module: when that is refused too, the page refuses WebAssembly itself and the tier is off for the page (later loads are not typed); otherwise only that load runs interpreted (`a_page_that_refuses_one_module_takes_the_next_and_one_that_refuses_webassembly_takes_none`, `tier.js` under node).
- **Functions too large for a browser.** V8 takes at most 50,000 locals in a function (`luna_jit::wasm::MAX_LOCALS`), and the flat form gives every temporary a local of its own. Before a load's functions are sent, a function over the limit and every typed function that calls it run interpreted (`script.describe` gives the reason) and the rest goes to the tier; natively too, so both targets run the same functions compiled.
- **Shared memory.** The generated module imports `env.memory` shared (with wasm32's largest maximum) when the engine module is built with atomics, whose memory is then shared; the demo's build is not. A content security policy cannot stage this (departure in the test): without `'wasm-unsafe-eval'` the engine module itself does not start, and the `'unsafe-eval'` the script realm needs also allows WebAssembly. The smoke's page rejects `WebAssembly.compile` instead, which the engine module's own start does not use.
- **Typing in the web module.** `luna-tsc`'s checker and typer and `luna-jit`'s lowering run there at load, as natively. A release build has the tier off unless `ScriptSettings.jit` is 1, so the demo page's own modules run as before; the smoke's checks turn it on in Apps of their own.
- **NaN bits in a result.** A store into a column writes the NaN literal in every form. A number in a call's result record is encoded as it was computed, and the sign of the NaN an operation gives is the processor's: `Math.acosh(5e-324)` is `0xfff8…` on x86-64 and `0x7ff8…` in WebAssembly. Every form on one target calls the same runtime function and agrees; the native comparison of WebAssembly with machine code compares such a result as a NaN.
- **Tests natively run under node, not `wasmi`** (departure: `wasmi` is not in the offline registry). `luna-jit/tests/standin` is a wasm32 library of `luna-app`, `luna-jit` and the tests' recording host: the engine module's stand-in, with the real runtime functions and `Library`. `tests/common` builds it once per test binary (into `target/jit-standin`) and starts one node process per module (`run.mjs`, which does what `tier.js` does); each run is a line of JSON in and out. The tests need `node` (`LUNA_NODE`, else on the path) and the wasm32 target.
  - `luna-jit/tests/wasm.rs` has the five tests the slice names, each against the emitted Rust built as a library (J1's cases, shared in `tests/common/cases.rs`), and `every_construct_lowers_to_webassembly_that_does_what_the_emitted_rust_does`.
  - The fuzzer (renamed and moved: `the_fuzzer_s_functions_give_in_webassembly_what_the_typed_tier_s_machine_code_gives`, in `luna-jit/tests/wasm.rs`, where `luna-tsc/tests/differential.rs` was to gain a form). The fuzzer's own harness runs a native App, whose columns a WebAssembly module cannot address. Here each system and capability of the same 20 seeds runs alone on its rows and calls against the recording host, as WebAssembly and as machine code: 2,005 functions, 2,403 runs, 226 of them faults, the same status, fault, host calls, columns and results. `differential.rs` holds the machine code equal to the compiled and interpreted forms.
- **In the page.** `examples/demo` links the compiled form of the gate's and the orbit's script modules into the web build (its build script runs `luna-tsc` on them; the demo linked no script library before), and exports `script_jit_start`, `script_jit_poll` and `script_jit_finish`: the browser compiles only between calls, so the checks start loads (the gate, then the orbit, then the twelve Apps the counter's and the orbit's tests run in), wait after each, and then run. `browser_smoke.py`'s `check_script_jit` and `check_script_jit_refused` drive them; `--script-only` runs the script checks without waiting for a rendered frame, so they run headless.
- **Measured** in headless Chrome (through `agent-browser`) on the Intel Core i5-14490F, release, load average 5 to 15 from other worktrees' builds:
  - the 100k-row two-column system: typed tier 0.38 to 0.39 ms per frame, the library linked into the module 0.32 to 0.33 ms (1.13× to 1.19× in six runs); the gate is 1.5× (`JIT_GATE`). Interpreted in the script realm the same system takes 0.40 ms: for this loop the browser's own compiler is as fast as the tier's WebAssembly;
  - compile, from the load until the functions were in the table: 20.9 to 23.5 ms for the page's first module (the gate, one function), 4.3 to 10.7 ms for a later one (the orbit, one function);
  - the counter's and the orbit's eight tests pass with the code linked (526 compiled calls), and the orbit's snapshot hash after 200 steps of 300 bodies is `a3a1ebf4e222f6d8` through the typed tier, from the linked library and interpreted;
  - the web module grows from 32.31 MB to 32.96 MB with the feature (+650 KB; +196 KB gzipped, 10.88 to 11.07 MB): the checker and typer, the lowering and the encoder.
- **NaNs stored before the code lands.** A module that uses the typed tier is built as one shipped compiled, so the host makes the NaNs its interpreted runs store the literal, which is what its code stores: `a_nan_a_tiered_module_stores_is_the_nan_literal_before_and_after_its_code_lands`.
- **Not verified.** The smoke ran headless only, and only its script checks (`--script-only`): not in a window, and not the whole smoke.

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
| the typed tier: `gate.rs`'s 100k-row system and the counter's `scale` | the kernel through Cranelift 0.257 ms against emitted Rust 0.209 ms (jit §4.1); as built 1.17× and 1.11× the compiled form (§16.7) | within 1.5× the compiled form — J1 |
| the typed tier: compile per function | 50–110 µs for the kernel (jit §4.1); as built a median 230 µs per function of the example modules (§16.7); 269 µs (238–282) after the review's fixes, load average 8 to 11.5 (§16.8) | median ≤ 460 µs — J1 |
| the typed tier: save to running | as built 12.0 ms on the test counter (§16.8); with every function compiled at a save 8.70 ms (8.35–12.45, load average 8 to 11.5); `game.combat` not measured until T4 | ≤ 24 ms on the test counter — J2; moves to `game.combat` with T4 |
| the typed tier on the web: `gate.rs`'s system in Chrome | the kernel 0.264–0.275 ms in V8 (jit §4.2); as built 0.38 ms against 0.33 ms, 1.13× to 1.19× the compiled form (§16.9, headless) | within 1.5× the compiled form linked into the module — J4 |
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
