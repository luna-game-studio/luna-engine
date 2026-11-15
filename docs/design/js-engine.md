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

### 5.6 As built (A3)

`crates/luna-js` gains `front`, `bytecode`, `compile`, `interp` and `testing`; none has `unsafe`, and `heap` did not change. `Runtime::compile(name, text, goal)` gives a `Ref<Code>` or a thrown `SyntaxError`; `Runtime::eval(name, text)` compiles a script, declares its globals and runs it. An `Exception` now carries `at`, the source name, line and column where it was thrown (1-based, columns in UTF-16 code units).

- **Front end**: `front::parse` (oxc 0.158, `preserve_parens` off, regular expressions parsed) and `front::analyze` (`oxc_semantic` with its syntax checks); the first diagnostic of either is the `SyntaxError`, at its first label. `front::captured` marks each symbol a function other than its own refers to. The module goal parses and is checked, then fails with "modules are not supported yet" (M1).
- **The nesting bound is a scan before the parse** (**departure**: the design bounds the compiler's recursion; oxc's parser recurses first and has no bound of its own). `front::MAX_NESTING` = 256 brackets (`(`, `[`, `{`, a template's `${`) open at once, or prefix operators (`!`, `~`, `+`, `-`) in a row; past it the source fails with "the source is nested too deeply" at the bracket or operator. The scan reads strings, comments, templates and regular expressions as a lexer would, telling a regular expression from a division by the token before it. The compiler has its own bound, 1,024 levels of its recursion, with the same error. The scan does not keep a source under it: what nests without a bracket and gets through the parser reaches it, such as a thousand `typeof`s in a row, a member chain `a.b.c…` or a call chain `f()()…` a thousand long, or a thousand arrows `a => a => …` (`a_source_nested_past_the_bound_fails_with_a_syntax_error_instead_of_overflowing`). At the bound a source parses, compiles and runs on a 2 MiB thread in an optimised build.
  - **Not bounded, for H1**: what nests without a bracket. A chain of `a = a = …`, `a ? b : a ? b : …`, `a ** a ** …`, `x => x => …`, `if (a) if (a) …` or `else if` recurses in oxc's parser once per link, and a chain of some tens of thousands overflows the Rust stack. 5,000 `else if`s and a sum of 20,000 terms pass (the compiler walks both in a loop). A sound bound needs a guard inside the parser or a parse on a stack of known size.
- **Bytecode** (`bytecode.rs`): an instruction is an opcode byte and up to six operands, each one byte, or two after `Wide`, four after `ExtraWide`; jump and integer operands are signed. Operand kinds: register, constant index, feedback slot, jump (relative to the instruction's start), integer, count. The assembler picks each instruction's width and repeats until the jumps fit. 92 opcodes, ten of which the compiler does not emit before A4.
  - **`Code`** is a cell that holds nothing the cycle pass follows (240 bytes accounted, its vectors not counted): bytes, constants (`Value`, `Name` or nested `Code`), register and parameter counts, `length`, captures, handlers (`start`, `end`, `target`, `register`; inner ranges first), positions (LEB128 pairs of instruction-offset delta and signed source-offset delta), the feedback slots' kinds, strictness, kind, name, the `Source` and the span, and for a script the names it declares. `Source` (104 bytes) keeps the name, the text and the line starts.
  - **Feedback slots**: the last operand of every instruction that reads, writes or tests a property (`GetField`, `SetField`, `GetElem`, `SetElem`, `In`), loads or stores a global, calls or constructs, applies an arithmetic, bitwise, comparison or update operator, or is `InstanceOf`. `Code::feedback[slot]` is its `SlotKind` (`Property`, `Global`, `Call`, `Operator`, `InstanceOf`); nothing is stored in a slot before P1. `DefineField`, `DeleteField` and `TypeOf` have none.
  - `bytecode::disassemble` prints one instruction per line (`  10 Add r1, r0, r2, #0`).
- **Bindings**: a global `var` or function is a property of the global object, a top-level `let`, `const` or class a cell in the realm's list of lexical bindings (`Realm::lexicals`, found by atom); both are reached by name (`GetGlobal`, `SetGlobal`, `InitGlobal`). Any other binding is a register, or, when captured, a register holding a `VarRef` cell (40 bytes) made at scope entry. **Departure in mechanism** from QuickJS's open and closed `var_refs`: a captured binding lives in its cell from the start, so nothing is closed when a frame ends; a `for` loop with captured `let` bindings copies the cell each iteration (`CopyRef`).
- **TDZ**: an access is unchecked when the binding is the same function's, its declaration is already compiled and its scope is not a `switch`'s; otherwise it is `CheckInit`, `LoadRefChecked` or `StoreRefChecked`. A register binding's `LoadUninit` at scope entry is dropped when no access checks it.
- **Interpreter**: one `match` loop; a frame's registers are a window of the runtime's value stack (`interp::STACK_SLOTS` = 256 Ki slots). The abstract operations are `Runtime` methods in `interp/convert.rs` (`to_primitive`, `to_number`, `to_string`, `to_property_key`, `to_object`, `loosely_equal`, `strictly_equal`, `less_than`, `add`, `instance_of`, `type_of`), with int32 fast paths in `Add`, `Sub`, `Mul`, the comparisons and the bitwise operators. In A3 a call reaches native functions only.
  - **Interim, until C1**: `Number::toString` lays out the shortest digits Rust's `{:e}` gives, and string-to-number parses with Rust's `f64` parser after ECMA-262's grammar is checked; both are correct for decimal doubles, radix and BigInt aside.
  - **Interim, until A5**: wrappers made by `ToObject` have `%Object.prototype%` as their prototype, and the global object has only `undefined`, `NaN` and `Infinity`.
  - **A script's completion value is not kept**: `eval` returns `undefined` (M2's `eval` needs it).
  - **`Runtime::set_step_limit`** counts backward jumps (and calls from A4) and ends the script with an error no `catch` takes. It is the test runner's guard against a test that loops for ever; H1's fuel replaces it.
- **Atoms 27–42 are predefined** after the well-known symbols: `default`, `number`, `string`, `undefined`, `object`, `function`, `boolean`, `symbol`, `bigint`, `null`, `true`, `false`, `NaN`, `Infinity`, `arguments`, `callee`. The first id a table gives out is 43.
- **`testing`**: `Host` (a runtime with `print`, whose output a test takes) and `testing::test262`: the front matter reader, `Run` (the checkout, the two TOML files' text, an optional list) and `Report`. Every test runs on a new runtime, in sloppy and in strict mode unless a flag says otherwise, on threads with 256 MiB stacks; a panic of the engine is a failure of that test. A test that expects an error does not pass on the `SyntaxError` for syntax the compiler does not take yet, which is marked (`SyntaxError::unsupported`): it fails, so that it cannot turn into a failure unseen when the syntax arrives. `Run::at_the_pin` reads the commit the checkout is at and fails, naming the commit `sources.toml` pins, when it is another. `$262` has `global` and `gc`; the rest of §14.1's host comes with what it needs (realms, `ArrayBuffer`, agents).
  - `features.toml` classifies the 199 tags of `features.txt` at the pin: 168 in, 31 out (ES2026's 7, ES2027's 10, 11 unfinished, `IsHTMLDDA`, `Intl.Locale-info`, `Intl.Era-monthcode`); `[paths]` is empty so far. Both files, and `sources.toml`, are `[table]` headers and `key = "value"` lines, the key quoted or a bare word, read by the runner's own few lines.
  - **The sample is computed, not listed** (**chosen here**): the 500 tests evenly spaced through the sorted in-scope list, so it is fixed per pin and per `features.toml` without a file to keep in step. Listing the scope reads every test's front matter, a third of a second.
  - `known_failures.toml` groups paths under a table named for what is missing; the value is the slice that brings it.
- **test262 at the end of A3** (pin `2e58f87d83`; Intel Core i5-14490F, 16 threads):
  - **The ES2025 scope is 42,344 tests** (`language` 23,110, `built-ins` 18,209, `annexB` 1,025); 6,453 more are out by feature.
  - Full run, 0.6 s: 4,404 pass (10.40%): `language` 4,205, `built-ins` 192, `annexB` 7. They are the tests that are to fail before they run, and those with the `raw` flag: every other test runs `assert.js` first, which defines functions.
  - Sample: 62 of 500 pass; the 438 others are listed under `[functions]` for A4.
  - These counts are from before the runner told the error for unsupported syntax from a `SyntaxError` a test expects; A4's below are from after.

### 5.7 As built (A4)

`luna-js` runs functions. `compile` gains `func.rs` (functions, parameters, `arguments`, captures, `try`); `interp` gains frames for calls, `Call`, `Construct` and `TailCall`; `object/function.rs` gains closures. `heap` did not change.

- **Function objects**: `FunctionKind::Closure` holds the code, the variable references it captured, and for an arrow the `this` and `new.target` of the code that created it. `length` and `name` as for native functions; a function that can construct (`CodeKind::Function`: not an arrow, not a method) gets `prototype` with its `constructor`. **Shortcut**: the prototype object is made with the function; QuickJS makes it on the first read.
- **Captures** (**departure in mechanism**, from QuickJS's `var_refs` and from A3's `Code::captures`, which is gone): `Closure dst, code` makes the function object, and one `Capture dst, cell` per captured binding adds the variable reference a register of the creating frame holds. The function's first instructions are one `GetCapture register, index` per capture, into registers kept to the function's end, so a captured outer binding is read and written like an own one (`LoadRef`, `StoreRef` and their checked forms). A function that only passes a binding on to a function inside it captures it too. The cost is one instruction per captured binding per call; P2 may read the captures in place.
- **Arrows** keep `this` and `new.target` by value when they are created. `arguments` in an arrow is the enclosing function's: that function keeps its `arguments` in a variable reference, which arrows capture like a binding.
- **Frames**: `Frame` has the code, the function, `this`, `new.target`, the base of its registers on the value stack, the saved `pc`, where the caller wants the result, the argument count, whether `new` made the call, and the caller's realm. The parameters are the first registers; when the code has `arguments` or a rest parameter (`Code::all_args`), every argument is also kept after the registers.
- **Calls**: a closure called from bytecode pushes a frame and the loop goes on in it; a native function runs in place. A closure called from native code (`Runtime::call`, `construct`: a getter or setter run by `[[Get]]` or `[[Set]]`, `ToPrimitive`, a host call) runs the loop again on the Rust stack: a **re-entry**, of which `interp::MAX_REENTRIES` = 256 may be open; one more throws the same `RangeError` as the stack limit. **Not yet** (§12.3): a re-entry charges no slots, and the Rust stack one needs is not measured; 256 getters deep run on a 2 MiB thread in an optimised build (`a_function_called_from_rust_gets_its_this_and_arguments`). H1 measures and sets both.
- **The stack limit** is `interp::STACK_SLOTS` (256 Ki slots): a frame that does not fit throws `RangeError: Maximum call stack size exceeded`, which `catch` takes.
- **`this`**: strict code gets what was passed; sloppy code gets the global object of the function's realm for `undefined` and `null`, and `ToObject` of another primitive. `Construct` makes the object with `Runtime::create_from_constructor` (OrdinaryCreateFromConstructor, the fallback prototype from the constructor's realm), and a result that is not an object is replaced by it when the frame returns.
- **Tail calls**: in strict code a call in `return` position (through `?:`, `&&`, `||`, `??`, the comma and an arrow's expression body) is `TailCall`: the callee's frame takes the caller's place. Not a tail call: one inside a `try` block that has a `catch`, or inside anything a `finally` follows (decided when compiling); one in a frame `new` made, or of a native function (decided when it runs: an ordinary call, then a return). **Shortcut**: the arguments go through a `Vec` while the frames change places.
- **Parameters**: a plain list arrives in registers 0…n−1, each a binding where it is, or copied into a variable reference when a closure captures it or `arguments` shares it. A list with a default value or a rest parameter gets separate bindings that are not initialised until their turn, left to right, so a default that reads a later parameter throws. Destructuring parameters are B1's.
  - **Gap**: when a parameter has a default value, ECMA-262 gives the body's `var`s an environment of their own (a `var a` beside a parameter `a` is a second binding, which a closure in a default does not see). Here they are one binding, as oxc's analysis has one symbol. Left to M2, whose `eval` needs the environments apart anyway.
- **`arguments`**: `Class::Arguments`, an ordinary object with the arguments as index properties and `length`. In sloppy code with a plain parameter list it is **mapped** the way QuickJS does it: the property of each parameter an argument was passed for has the flag `Flags::VARREF` (16) and its slot holds that parameter's variable reference; `[[Get]]` and `[[Set]]` go through it; `[[DefineOwnProperty]]` writes a value it is given to the parameter, and then ends the sharing when the property became an accessor or read-only (`{value: 6, writable: false}` leaves both at 6, each on its own from there); `[[Delete]]` ends it. Otherwise it is a copy, with `callee` an accessor that throws (`Intrinsic::ThrowTypeError`). A `var arguments` in the function starts as the object. **Not yet**: `Symbol.iterator` (C4 has `%Array.prototype.values%`). **Deviation**: with two parameters of one name, both positions are shared with a binding; ECMA-262 shares only the last.
- **Function declarations** are bound when their list of statements is entered (a function body, a block, a `switch`, a script); a script's are `DefineGlobalFunction` (CreateGlobalFunctionBinding) at its start. In sloppy code oxc gives a function declared in a block one binding, in the function's scope, which here is assigned when the block is entered: Annex B.3.3 nearly, exactly in B5. A function declaration as the body of an `if` or of a label is refused as not supported (B5).
- **Names**: a function expression's own name is a binding of its scope that holds the function; assigning to it does nothing in sloppy code and throws in strict code. A function without a name takes one from a variable declaration, an assignment to a name (also `&&=`, `||=`, `??=`), a property with a literal key (`get x` and `set x` for accessors) or a parameter's default. A literal key, and the name taken from it, stay UTF-16 code units from the source to the constant pool, so a string key with half a surrogate pair is that key. **Not yet**: a name from a computed key, which is set when the code runs (B1).
- **`try`**: the handler table has, for a `catch`, the `try` block's range, and for a `finally`, the range of the `try` and `catch` blocks, inner statements before outer ones. A `finally` block is a subroutine: `Gosub` stores where to come back to and `Ret` goes there. It is entered at the end of the `try` and `catch` blocks, before each `break`, `continue` and `return` that leaves them (a `return` keeps its value in a register meanwhile: one for each depth of `finally` blocks the `return` is written in, so that a `return` inside a `finally` block, which that block's own `finally` may abandon with a `break` or a `throw`, leaves the value of the `return` it interrupted), and by the handler, which then throws the exception on with `Rethrow`: that keeps the position the exception was first thrown at (`Runtime::caught`).
  - **`catch (e) { var e }`** (Annex B.3.4) is two bindings, as ECMA-262 has it: oxc's analysis has one symbol for them, in the function's scope, so inside the block the name is the parameter, a binding the block makes (and what `var e = 1` there assigns), and outside it is the `var`, which stays `undefined`. The `for (var e in …)` and `for (var e of …)` forms of that clause come with `for…in` in B1.
- **Also here**: `Function.prototype.toString` (the function's source text; a method's and an accessor's from its name on; `function name() { [native code] }` for a native one); `new.target`; getters, setters and methods in object literals (`DefineGetter`, `DefineSetter`); `CheckGlobal`, which makes a strict assignment to a name nothing declares throw before its right side runs; `(a?.b)()`, which keeps `a` as `this`. The step limit counts calls.
- **Long inputs**: a function's constants are found through a map (`Builder::constant`), so compiling takes time in proportion to them: 100,000 distinct string literals in one function took half a minute when each was compared with all before it. A shorter `length` takes the elements above it out of an array that keeps them as ordinary properties in one pass (`Runtime::delete_while_configurable`), where 50,000 took six seconds one by one. A single `delete` from an object's own shape still moves every later property (§6.8's shortcut).
- **Opcodes**: 95, with `Capture`, `Rethrow` and `CheckGlobal` new.
- **Accounted sizes**: code 224 bytes; a closure 72 bytes more than its object plus 8 per capture; a variable reference 40.
- **Miri** (Tree Borrows): `calls.rs` without its two tests of 10,000 frames and a million tail calls, and the fixtures `closures`, `arguments`, `this` and `functions` (`LUNA_JS_SCRIPTS` names the fixtures `scripts.rs` runs) run with no error and no leak. The fixtures that recurse to the stack limit do not end under Miri in ten minutes.
- **test262 at the end of A4** (pin `2e58f87d83`; Intel Core i5-14490F, 16 threads; the full run takes 2 to 3 s, and 10 s beside other builds), counted after the review's fixes:
  - **6,267 of the 42,344 tests in scope pass (14.80%)**: `language` 5,962 of 23,110 (25.80%), `built-ins` 226 of 18,209 (1.24%), `annexB` 79 of 1,025 (7.71%). In `language`: `expressions` 2,603 of 10,757, `statements` 1,807 of 9,193, `block-scope` 141 of 145, `asi` 96 of 102, `literals` 439 of 536, `identifiers` 208 of 268, `function-code` 100 of 217, `module-code` 166 of 595.
  - 45 tests that expect a `SyntaxError` get the error for unsupported syntax instead (41 for modules, 2 for generators, 1 for an async function, 1 for a class) and count as failed. Before the runner told the two apart, 6,298 passed.
  - **Against phase A's target** (§19.2, checked at A5): of `language`, 5,962 pass, 1,362 fail for what A5 brings (a global such as `Object` or `ReferenceError`, a method of `Object.prototype` or `Function.prototype`) and 15,786 for what B to M bring, so 81.4% of the tests whose features are A's pass, against 90%. The whole scope is at 14.8%, against 25%.
  - **What the others wait for**, by the first thing each fails on: `for…in` and `for…of` 5,979 (B1), classes 5,821 (B2), generators 3,644 (B3), `Array` 2,737 (C4), `Object` 2,275 (A5), typed arrays 1,886 (C6), destructuring 1,407 (B1), async functions 1,003 (B4), `String` 984 (C3), regular expressions 972 (R3), `eval` 727 (M2), modules 706 (M1).
  - **For A5**: the harness file `propertyHelper.js` has a `for…in` (in `isEnumerable`), so no test that includes it runs before `for…in` exists, which the plan gives to B1. About 980 of the 4,285 test files of clauses 19–20's directories include it, more than phase A's 90% leaves room for.
  - A test that expects a `ReferenceError` or a `TypeError` can still pass for the wrong reason while a global or a method is missing (`Object is not defined`, a call of what is not a function); nothing tells those errors from the expected one, and A5 ends most of them.
  - No test makes the engine panic, and none runs into the step limit.
  - Sample: 85 of 500 pass; `known_failures.toml` lists the other 415 under 53 tables, by what each waits for. None waits for A1 to A4.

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
- **Was open in A1, closed in A2 (§6.8): atoms were never freed.** QuickJS counts an atom's users and frees it with the last. A1 had no user of atoms to count; A2's shapes are the first, and the choice was between a count per entry and a sweep of the entries whose string only the table holds. The sweep was chosen.
- **Not here yet:** `Runtime` and `Context`; `Send` for a heap (a `Value` held outside a heap that moves to another thread is the case its design has to exclude); a borrow of a payload straight from a `&Value`, without a `Ref`; `luna-js-num` as a dependency of `luna-js`, which A3's operators bring.
- **Miri.** `MIRIFLAGS="-Zmiri-tree-borrows" cargo +nightly miri test -p luna-js` runs `heap.rs`, `values.rs` and `strings.rs` with no error and no leak, also with `-Zmiri-strict-provenance` and under Stacked Borrows. The same tests run on a 32-bit layout with `--target i686-unknown-linux-gnu` (wasm32's pointer width and byte order): 18 tests pass there, which is how the 32-bit form of a value and the accounted sizes are tested, since a wasm32 build is only compiled. Miri's sysroot for that target builds offline from the vendored crates of `rust-src` (`cargo +nightly miri setup --target i686-unknown-linux-gnu`, run in a directory whose `.cargo/config.toml` replaces `crates-io` with `library/vendor`).

### 6.8 As built (A2)

`crates/luna-js` gains `shape`, `object` (`mod.rs`, `array.rs`, `function.rs`), `realm` and `runtime`; all four forbid `unsafe`. A `Runtime` holds the heap, the atoms, the shapes and the current realm, and the internal methods of ECMA-262 §10.1 are its methods (`get`, `set`, `define_own_property`, …), each returning a `Result` so that a getter, a setter or, later, a proxy trap can throw.

- **Atoms are released** (the lead's decision on A1's open point, the second way): whatever keeps an atom past a call holds a `Name`, an atom together with a reference to its entry's string or symbol cell. `AtomTable::intern` returns a `Name`, a shape's property list and later a function's constants store `Name`s, and `Name::atom` gives the `Copy` id for a lookup while the name lives. `AtomTable::sweep` drops, in the order of the ids, every entry whose string or symbol only the table still refers to (a string twice, an entry and the map's key; a symbol once) and keeps the ids for the entries made next; ids 0–26 never go. `Runtime::intern`, `name` and `new_symbol` sweep first when a cycle pass has run since the last sweep, and `Runtime::collect` after its passes, so the table is bounded by the passes the names' own strings trigger: 2,000 objects of ten new names each leave fewer than 2,000 entries, and 200 rounds of 50 names with a `collect` after each leave none (`a_name_lives_as_long_as_something_holds_it_and_its_id_is_given_again_after`). An id read out of a `Name` that is then dropped is the one thing the types do not stop; `AtomTable::key` panics on an id whose entry is gone and not yet given again.
- **Symbols are cells** (`atom::Symbol`, `Kind::Symbol`): a cell that holds its atom and its description, so that a symbol value and a symbol key are the same reference. `AtomTable::symbol` takes the heap and returns the `Symbol`; `Symbol::name` is its key.
- **Changes in `heap`**, each run under Miri with the tests below:
  - `Kind::Object` and `Kind::Symbol`; `Value::is::<T>`; `Ref::ptr_eq`, `Ref::is(&Value)`, `Ref::count`, `Ref::has_payload`.
  - `Heap::payload(&Value)` and `payload_mut`: a borrow of a payload straight from a value, which A1 listed as not there yet.
  - **A cell that holds nothing may refer to cells that hold nothing** (a symbol to its description). A1's `release` closed the heap's state after freeing such a cell; a free nested in it (the description's) closed it first, and the outer one a second time when they were the last cells of a dropped heap. Now only the outermost free runs the loop over the dead cells and closes the state (`a_cell_that_holds_nothing_frees_the_one_it_refers_to_also_after_its_heap`).
  - **Weak reports**: `Tracer::weak` reports a reference that is counted but does not keep its cell. The pass subtracts it like any other and does not follow it, so a cell that only weak references and cycles reach is freed; its holder then finds it without its payload (`Ref::has_payload`) and gives the reference back (`a_reference_reported_as_weak_does_not_keep_a_cell_through_a_pass`). This is what C7's weak collections will report their keys with.
- **Shapes** are cells: a prototype, the properties in slot order (`Name` and `Flags`: writable, enumerable, configurable, accessor) and, above 8 properties, a map from atom to slot. A shared shape never changes. A runtime's shared shapes are found by a hash of the prototype (its address, used for nothing but the lookup) and the list: adding a property looks for the shape with one more key and makes it when there is none; deleting one or changing attributes or the prototype looks up the shape of the new list the same way.
  - **Departure from QuickJS**: QuickJS changes an unshared shape in place and re-hashes it, and takes a shape out of its hash table when the last object lets go. Here a shared shape is immutable, and the runtime's list of them (`ShapeList`, a cell) reports its references as weak: a shape lives while an object has it, the next cycle pass frees the others, and `Shapes` takes the freed ones out before its next lookup. With counted references in a plain table, a cycle through a shape (an object reachable from its own prototype) would never have been freed.
  - **A shape of an object's own** (dictionary mode) after 8 deletions or attribute changes, or at 128 properties (**chosen here**: finding the shared shape for one more key compares the whole list, which is quadratic for an object used as a map), or when a fast array's elements become properties. It changes in place and is never shared again. **Shortcut**: deleting from it moves every later key and slot down; QuickJS marks the key deleted and compacts later.
- **Objects** (`JsObject`, `Kind::Object`): a shape, a `Vec<Value>` of slots, a `Class`, the extensible flag. An accessor property's slot holds an `Accessor` cell (getter and setter). `Class` lists the classes of §6.3; `Array` and `Function` carry data so far.
- **Fast arrays**: `Class::Array(Some(elements))` while the array has no hole, every element is a writable, enumerable, configurable data property, `length` is writable and equal to the element count, and the array is extensible; `length` is always the first slot. Anything else (an index past the end, a deleted element, a longer `length`, an accessor or other attributes on an element, a read-only `length`, `[[PreventExtensions]]`) makes the elements ordinary properties in a shape of the array's own. **Departure from QuickJS**, which lets a fast array's `length` exceed its element count and keeps a fast array through `delete` of its last element: one invariant fewer to carry, and the design's wording (§6.3). An array index is an integer below 2^32 − 1: below 2^31 its atom is immediate, from 2^31 it is a string's entry that `Runtime::array_index` reads back.
- **Functions**: `Class::Function(Box<Function>)` with the function's realm and its kind; `NativeFn = fn(&mut Call, this: Value, args: &[Value]) -> Result<Value, Exception>`, where `Call` gives the runtime, the function's realm, its host data (a `Value`) and `new.target`. A native function has a `[[Call]]` slot and an optional `[[Construct]]` slot (`native_function`, `native_constructor`), `length` then `name` as read-only, hidden, configurable properties, and runs with its own realm as the current one.
- **Realms**: `Realm` is a cell with a table of intrinsics indexed by `Intrinsic`; an entry is `undefined` until a slice creates it. `Runtime::new_realm` creates `%Object.prototype%`, `%Function.prototype%`, and also what the engine itself needs from here on: `%Array.prototype%` (an empty array) and the prototypes of `Error` and the six native errors with their `name` and `message`, so that `Runtime::type_error` and `range_error` throw objects of the right prototype before A5 gives them constructors. The current realm is the running function's, or the first one made.
- **`Exception`** is the thrown value alone; H1 adds what ends a call without a value.
- **Accounted sizes**: an object 96 bytes plus 8 per slot and per fast element, and 48 more for a function; a shape 104 plus 24 per property (40 once it has its map); an accessor 48; a symbol 48; a realm 96 plus 8 per intrinsic, and 40 per top-level `let`, `const` or class binding of its scripts; the list of shapes 56 (its vector is not counted, as the atom table's is not).
- **Not here yet**: `Context` and the embedding API of §13.1 (tests drive `Runtime` directly); `ToNumber` on a new array `length` that is not a number (A3's conversions); bound functions and the other classes' data.
- **Miri** (Tree Borrows): `heap.rs`, `values.rs`, `strings.rs`, `objects.rs`, `arrays.rs` and `functions.rs` run with no error and no leak.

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

### 9.1 As built (A5, and `for…in`)

`luna-js` gains `builtins`: `mod.rs` (how a built-in defines its methods, and ECMA-262's small operations they share) and one module per constructor, all safe code. `Runtime::new_realm` calls `builtins::install` once the realm has its global object and the prototypes the engine itself needs.

- **`for…in` came with this package** (decided on #467; B1 keeps destructuring heads, Annex B's initializer in the head, exotic objects and the directory's gate). `ForInStart` makes the walk, an internal cell (`interp/for_in.rs`), and `ForInNext` gives the next key or jumps out. The walk is ECMA-262's EnumerateObjectProperties as official QuickJS does it: the string keys of an object are read when the walk reaches it, the object's own first and then each prototype's; a key is visited when the object still has it, once, and a name an earlier object had hides it, enumerable or not. A key added to an object the walk has reached is not visited. A `let` or `const` head is a new binding each iteration and is not initialised while the object is evaluated.
- **Built**: `globalThis`, `isFinite`, `isNaN`, `parseFloat`, `parseInt`; `Object` with every function and prototype method of clause 20 but `groupBy` (C7) and Annex B's `__proto__` and four legacy methods (B5); `Function.prototype`'s `call`, `apply`, `bind`, `toString`, `[Symbol.hasInstance]` and its throwing `caller` and `arguments`; `Boolean`; `Symbol` with `for`, `keyFor`, the 13 well-known symbols and its prototype; `Error`, the six native errors and `AggregateError` with `cause`, `Error.prototype.toString` and an own `stack`. `%Object.prototype%`'s prototype cannot be changed.
- **The `Function` constructor exists and throws** a `TypeError` ("a function made from text is not supported yet") called or constructed, until M2.
- **Brought forward, because test262's `propertyHelper.js` does not load without them** (it reads `Array.isArray`, `Array.prototype.join` and `push`, `Math.pow` and calls `String`, and about 1,000 of the tests of clauses 19–20 include it): `builtins/array.rs` (the `Array` constructor, `isArray`, `join`, `push`), `builtins/math.rs` (`pow`) and `builtins/string.rs` (`String` called and constructed, `toString` and `valueOf` of its prototype), each as ECMA-262 has it. C4, C1 and C3 own the rest of those objects, their order of properties included. A string's prototype is `%String.prototype%`, a boolean's and a symbol's their own; a number's stays `%Object.prototype%` until C1. A `String` wrapper has no `length` and no index properties of its own yet (C3).
- **Until `for…of`** (B1): `Object.fromEntries` and `AggregateError` read their argument as an array-like's elements, not through the iteration protocol.
- **Bound functions**: `Class::BoundFunction(Box<Bound>)` (the target, the receiver, the first arguments). A call or `new` follows a chain of bound functions in a loop, not on the Rust stack. `instanceof` on one asks its target.
- **`stack`**: every error object, constructed or thrown by the engine, gets an own writable, hidden, configurable `stack` when it is made: a line `    at name (file:line:column)` for each frame, the innermost first, where `name` is `<script>` for a script's code and `<anonymous>` for a function without a name. `Runtime::pc` is where the running frame goes on, stored at each instruction, so that a frame in the middle of an instruction has its place. A native function is not a frame and has no line. **No bound on the lines**: an error made at the stack limit has one for each of its frames.
- **`Function.prototype.toString`** of a function without source (a built-in, a bound function) is official QuickJS's text, `function name() {\n    [native code]\n}`, around the function's current `name`.
- **A call of what is not a function names what the source calls**: `'push' is not a function`, `'Thing' is not a constructor`. `Code::callees` holds, for the calls whose callee is a name or a member with a name, the call's feedback slot and the name (code is now 240 bytes accounted).
- **`CheckCoercible`**: the object of `object[key] op= value` and of `object[key]++` is checked for `null` and `undefined` before the key is converted, as ECMA-262 orders it since 2023. 98 opcodes.
- **Corrected from A2 and A4**: each native error's prototype has its own `message`; a value given to `Object.defineProperty` for an element of a mapped `arguments` reaches the parameter also when the same call ends the sharing; the function that throws for `callee` says what it throws for.
- **`luna-js-num`** gains `string_to_number`, `parse_float`, `parse_int` and `is_white_space`, on UTF-16 code units (the interim conversion of §7, moved out of `interp`). An integer in a radix that is a power of two is rounded once, to nearest even; in radix 10 Rust's parse rounds it; in any other radix the digits are summed in doubles, which ECMA-262 allows and official QuickJS does not do. `tests/conversions.rs` compares all three with QuickJS-NG on a table of strings.
- **Atoms 43–45 are predefined**: `stack`, `cause`, `errors`. The first id a table gives out is 46.
- **The test262 runner** (`testing::test262`):
  - `Later::waits_for` tells a failure that waits for a later slice from one that is the engine's: the failure names syntax the compiler refuses as not supported yet, a global of ECMA-262 the realm lacks (`ReferenceError: X is not defined`), or a built-in function the realm lacks (`'x' is not a function`, where `x` is a directory of `test/built-ins` and no object of a new realm has a property of that name). Everything else counts as the engine's, also where the cause is a later slice's that the message does not show (a missing `Math.PI`, an `eval` inside `assert.throws`).
  - `phase_a_reaches_its_target` (`#[ignore]`) checks §19.2's target with it and writes the failures that count to `target/test262/phase_a_failures.txt`.
  - `LUNA_JS_PRUNE_KNOWN=1 cargo test -p luna-js --test test262 the_sample_runs` rewrites `known_failures.toml` without the tests that pass now, each of the others under what it waits for; it never adds a test.
- **test262 at the end of A5** (pin `2e58f87d83`; Intel Core i5-14490F, 16 threads; the full run takes 5.0 s):
  - **11,412 of the 42,344 tests in scope pass (26.95%)**: `language` 7,189 of 23,110 (31.11%), `built-ins` 4,137 of 18,209 (22.72%), `annexB` 86 of 1,025 (8.39%).
  - **Phase A's target is met**: in `language` and the twelve directories of clauses 19–20, 10,598 pass, 418 fail and 16,490 wait for a later slice, so 96.21% of the tests whose features are A's pass (target 90%), and 26.95% of the scope (target 25%).

    | Directory | Pass | Fail | Wait |
    |---|---:|---:|---:|
    | `language` | 7,189 | 190 | 15,731 |
    | `built-ins/Object` | 2,776 | 164 | 471 |
    | `built-ins/Function` | 242 | 44 | 223 |
    | `built-ins/Boolean` | 41 | 4 | 6 |
    | `built-ins/Symbol` | 72 | 3 | 17 |
    | `built-ins/Error` | 41 | 1 | 4 |
    | `built-ins/NativeErrors` | 80 | 6 | 8 |
    | `built-ins/AggregateError` | 18 | 4 | 3 |
    | `built-ins/global` | 15 | 0 | 14 |
    | `built-ins/isFinite` | 14 | 1 | 0 |
    | `built-ins/isNaN` | 13 | 1 | 1 |
    | `built-ins/parseFloat` | 49 | 0 | 5 |
    | `built-ins/parseInt` | 48 | 0 | 7 |

  - **Of the 418 that count as failing, nearly all wait for a later slice without saying so**: an `eval` or a `Function(...)` inside `assert.throws` (about 130), `Array.prototype` and `String.prototype` methods and `Math`'s values read as properties (about 80), `Reflect.construct` in `isConstructor.js` (12), `String` wrappers' indices (C3), `Number` wrappers (C1), a function's name from a computed key (B1), `__proto__` (B5).
  - **18 tests of the tag `caller` cannot pass**: they read `caller` of a sloppy function, which ECMA-262 lets an implementation add and `%Function.prototype%` otherwise answers by throwing. Official QuickJS skips the tag; here it is in scope, and whether it should be is the lead's to decide.
  - Sample: 146 of 500 pass; `known_failures.toml` lists the other 354, none waiting for A1 to A5.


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

### 12.4 As built (H1)

`luna-js` gains `limits` (all safe code): `Limits`, `Fuel`, `FuelPool`, `Terminator`, `Terminated`, the table of charges `CHARGES` and the bounds `STACK_SLOTS`, `MAX_REENTRIES`, `REENTRY_SLOTS`, `NATIVE_STACK`, `MAX_STRING_LENGTH`, `MAX_ARGUMENTS`, `STACK_FRAMES`, `STACK_NAME_LENGTH` and `CELLS_PER_UNIT`. `heap` gains the cap; `front` gains a counted walk of the tree (`depth.rs`) and a new scan before the parse (`nesting.rs`).

- **The API**: `Runtime::with_limits(Limits { fuel, memory, stack_slots })`; `Runtime::new()` takes `Limits::default()`, no bound on fuel or memory and 256 Ki slots. **Departures from §13.1**: `fuel` is `Fuel::Unlimited`, `Units(n)` or `Pool(Arc<FuelPool>)`, since `Option<u64>` has no room for the pool; `refuel(units)` sets what the runtime holds instead of adding to it, as a frame's budget is set; what ends a call is an `Exception` whose `terminated` is `Some(Fuel | Memory | Stopped)` and whose value is `undefined`, until H2's API gives it a type of its own. `fuel_used()` and `terminator()` complete it. `set_step_limit` is gone: the test262 runner refuels 50 M units per test, the oracle's runs 200 M.
- **Termination** unwinds every frame without looking at a handler, so neither `catch` nor `finally` runs, also through re-entries; nothing in the engine catches an exception on its way. The outermost call clears what it ended on: a stop is over once it ended a call (a stop asked for while nothing runs ends the next call), and after running out of memory a collect runs, so what the call allocated is freed (`out_of_memory_returns_terminated_memory_and_frees_what_the_call_allocated`). A call that ends past the cap ends `Terminated::Memory`; however it ends, the mark that the cap was passed is cleared, and a cap passed and left again between calls leaves the next call to run (`a_cap_passed_and_left_again_between_calls_leaves_the_next_call_to_run`). Out of fuel stays until `refuel`. No iterator is closed: none exists before B1, which closes them without calling `return`.
- **Fuel** is checked at every charge. A charge that does not fit uses up what was left, so a runtime that ran out has used its whole budget, and runtimes on one pool use the pool whole (`runtimes_sharing_a_fuel_pool_stop_within_one_batch_each_of_its_budget`: four threads, 1,000,000 units, used exactly). A runtime on a pool draws `BATCH` = 10,000 units at a time. `Terminator` is an atomic flag read at each charge.
- **The table of charges** (`CHARGES`; `every_long_built_in_stops_on_a_small_budget` runs a case for each, in the table's order, and fails when they differ): a unit per loop back-edge; per call, from bytecode or from native code; per byte of source compiled (so `eval` and `Function` inherit it); per 64 bytes of a string a concatenation makes (`+`, templates, every built-in that joins strings); per element and per 64 bytes made by `Array.prototype.join`; per element of `CreateListFromArrayLike` (`apply`, and until iteration `Object.fromEntries` and `AggregateError`); per argument a bound function adds at each call, the merged arguments built once a call and at most `MAX_ARGUMENTS` = 65,535 (a `RangeError` past them, `a_bound_function_passes_at_most_65535_arguments_in_all`); per key of every list of own keys (`Object.keys` and its kin, `assign`, `defineProperties`, `create`, `freeze`, `seal`, `for…in`); per code unit of `ToNumber` of a string and of `parseInt` and `parseFloat`; per 64 bytes of source `Function.prototype.toString` copies; per probe of a key's lookup past the fourth; per object stepped to along a prototype chain (a lookup, `in`, an assignment, `for…in`, `instanceof`, `isPrototypeOf`, `setPrototypeOf`'s check for a cycle); per bound function along a chain of them (a call, `new`, `instanceof`). A step along a chain is charged when it is taken. Work done where nothing can fail (the probes, cycle passes and the sweeps after them, an error's `stack`) is owed, and the interpreter pays what an instruction owes after it and before the next one runs, so no run of instructions without a charge does unbounded work: over 200,000 prototypes, 2,000 lookups, `in`s or assignments in one function, `typeof` of a global through the global object's prototypes, one `defineProperties`, `assign` or `push.apply` each stop within a budget of 30,000 units in about 3 ms (`a_run_with_little_fuel_left_ends_in_about_the_time_that_fuel_buys`; the re-review measured 4 to 66 s before). `push` charges each argument and `assign` each source. Making a realm's intrinsics charges nothing and cannot run out. Outside the table, a cycle pass costs a unit for each `CELLS_PER_UNIT` = 16 cells and references it walks, the sweeps of names and shapes after it a unit for each 16 entries they visit, and every call of a native function a unit, also from bytecode. `a_walk_along_a_chain_of_prototypes_or_of_bound_functions_takes_a_unit_a_step` checks that ten walks cost at least a unit a step: 1,000 objects or bound functions more cost 1,000 units more (package 2's review measured 848 units for 100 `for…in` walks of 100,000 prototypes in 380 ms before). **Not here**, because the built-ins do not exist yet: sorts, `repeat`, array copying and `splice`, JSON, BigInt; the packages that bring them add their charges and cases (package 4: `Number`'s and `String`'s methods, BigInt's limb operations, JSON; package 5: `Array`'s copies, `splice` and `sort`'s comparisons).
- **Not charged, and repeatable**: a comparison of two long strings, and deleting from an object with a shape of its own (later keys move down). Each costs what building its input was charged, but a loop can repeat it at one unit a time round; C3's strings and P1's caches are where to charge them.
- **The atom table** (package 1's review, item 4) is open addressing on QuickJS's hash, its bits mixed (Fibonacci hashing) before they pick a slot, probed linearly, at most half full, rebuilt after a sweep that dropped a string. Without the mixing, names that differ in their last character fill neighbouring slots: test262's 8,000 identifiers of Unicode 10 took 37.9 million probes, and once probes were paid as they happened two of its tests ran out of fuel (`names_that_differ_in_their_last_character_are_found_in_a_few_probes`). The hash stays QuickJS's, which a script can make collide; the probes past the fourth of each lookup are charged as fuel, and so are the shapes a lookup of a shared shape compares past the fourth. 32,768 colliding names of 30 code units take 1.25 × 10⁹ units; under 200 M units they stop in 5.3 s against 23.2 s without a bound, and 32,768 plain names of the same length take 0.6 s and 563,297 units (Intel Core i5-14490F, release, under a load of 27 from other builds; medians of three).
- **Memory**: `Heap::set_cap`; an allocation, or a payload that grows, that would take the accounted size past the cap runs a cycle pass first, and when that is not enough marks the heap over its cap. The next charge decides from the size then: it frees what only cycles keep, the shapes no object has and the names and symbols nothing uses, and ends the call with `Terminated::Memory` only when the size is still past the cap (`names_and_symbols_that_nothing_keeps_never_run_out_of_memory`: 200,000 names or symbols made and dropped under baseline + 1 MiB, which ran out before). Every check before an allocation (`Runtime::fits`) frees the same way first. Near the cap, where every allocation may run a pass over the whole heap, the passes are paid by the cells and references they walk and the names and shapes swept after them: with 100,000 objects, 100,000 strings in one array or 100,000 names kept and room for about 20 objects, a loop that makes cyclic garbage takes 1.2, 0.5 and 0.6 times as long a unit as without a cap, where it took 40 times (objects) and 190 times (strings) as long before (`near_the_cap_a_unit_of_fuel_takes_about_as_long_as_far_from_it` gates it at 4 times; Intel Core i5-14490F, under a load of 8 to 20). The over-cap mark is a debt like owed fuel: the instruction after the allocation that passed the cap decides, so one literal of nested arrays under 2 KiB of room ends `Terminated::Memory` where it held 9 MB before (`a_call_ends_out_of_memory_at_the_instruction_that_passes_the_cap`). **A list a built-in builds outside the heap** from what a script gave it, and holds while it calls back into the script, takes a `Room` first: a leaf cell counted in the accounted size until it is dropped, 8 bytes a value, 16 a key, 64 a key and descriptor; no room ends the call out of memory. `apply`'s, `fromEntries`' and `AggregateError`'s array-likes, a bound function's merged arguments, the keys of `defineProperties`, `assign` and `keys`/`values`/`entries`, and `join`'s string (in steps of 64 KiB) take one; 256 nested `defineProperties`, `assign`, `apply` or bound calls under 64 MiB end out of memory where they held 140 to 870 MB outside the heap before (`the_lists_a_built_in_holds_while_it_calls_back_count_against_the_cap`). Lists built and used without calling back (`freeze`, `getOwnPropertyDescriptors`, `Object.keys`' own) take none. A string is checked before any of it is made (`Runtime::string_room`): longer than `MAX_STRING_LENGTH` = 2^30 − 1 code units is a `RangeError`, past the cap ends the call. `var s='a'; for (var i=0;i<33;i++) s+=s` under 64 MiB stops at `i` = 25 without making the 64 MiB string, and without a cap throws the `RangeError` at 2^30 (package 1's review, item 3). The value stack's slots are not in the accounted size; `stack_slots` bounds them. **External buffers do not exist yet** (C5, H2), so `external_buffers_do_not_count_against_the_cap` is not written; H2 writes it with `Context::external_buffer`.
- **Stack**: the value stack holds `stack_slots` slots; each open re-entry reserves `REENTRY_SLOTS` = 256 of them (2 KiB, about the Rust stack it takes) and at most `MAX_REENTRIES` = 256 are open; past either, `RangeError: Maximum call stack size exceeded`. A re-entry is a call from native code into a closure, and also into a native function: native code calling native code (`toLocaleString` calling `toString`, `join` reaching an element's `toString`, `Function.prototype.call` bound to itself, an error whose `name` is itself) nests on the Rust stack without running bytecode, and the seven programs of package 2's review that aborted the process now end in that `RangeError`, on `NATIVE_STACK` and on a 2 MiB thread (`native_code_calling_native_code_ends_in_a_range_error_on_a_small_rust_stack`). `instanceof` walks a chain of bound functions in a loop, as §9.1 has it, while each of them uses `Function.prototype[Symbol.hasInstance]`. A recursion of `down(a, b)` reaches 37,448 frames with the default stack, 1,428 with 10,000 slots, and a getter that reads itself 256 re-entries.
- **The Rust stack** (`the_rust_stack_of_a_re_entry`, `#[ignore]`, natively; `the_rust_stack_of_a_re_entry_in_wasm32`): a re-entry takes, on x86-64 in the dev profile, 1,136 bytes through a bound function, 1,312 through a getter, 1,328 through `valueOf`, 1,424 through `call`, 1,488 through `apply`, 1,568 through a setter and 1,936 through `join`; in release 976 to 1,584. In wasm32 a getter's re-entry takes 656 bytes of the stack in linear memory (locals the engine keeps in its own frames are not in it). The deepest compile takes 1.0 MiB in the dev profile and 0.9 MiB in release (a call nested in a call 1,022 deep). **`NATIVE_STACK` = 1.75 MiB**: a deepest compile and 256 re-entries with room to spare, inside the 2 MiB of Rust's and rayon's threads. `two_hundred_fifty_six_re_entries_fit_the_published_native_stack` and every case of the nesting test run on a thread of exactly that.
- **An error's `stack`** names the innermost `STACK_FRAMES` = 64 frames and cuts a function's name at `STACK_NAME_LENGTH` = 256 characters, ending it in `...`; its text is checked against the cap before it is made, and an error out of room has no `stack` and the next charge ends the call (`an_error_keeps_the_innermost_frames_of_its_stack_with_their_names_cut_short`, `an_error_whose_stack_finds_no_room_ends_the_call_out_of_memory`; package 2's review saw 649 MB for names of 16 KiB 20,000 frames deep). Official QuickJS keeps every frame and the whole name, its text counted against its memory limit.
- **Nesting** (package 1's review, items 1 and 2). oxc's parser and its checks recurse with no bound and no hook, and a stack the engine sizes is not to be had in wasm32 (no threads; the stack is the module's), so a bound by stack size would differ between the targets. The bound is two counts, the same on both:
  - **The tree**: after the parse, a walk of the tree (`front::depth`, oxc's `Visit` with its own recursion stopped at the bound) counts a unit per expression, statement, binding pattern and assignment target on the path from the root, and `FUNCTION_UNITS` = 3 more per function, arrow and class; past `MAX_DEPTH` = 1,024 the source is refused. It bounds oxc's checks and the compiler by construction: both recurse along the tree. The compiler's own count (4,096) can no longer be reached.
  - **The parser**, before the parse (`front::nesting`): every token that can make oxc's parser recurse adds a unit, a bracket for as long as it is open and a prefix operator, assignment, `?`, `:`, `=>`, `**`, `...`, `new`, `function`, `class`, `extends`, `if`, `else`, a loop's keyword or a label until the parser is certainly back: an expression's units go at `,` and `;`, a statement's at its end unless `else` or a do-while's `while` follows. A statement ends at `;`, at the `}` of a block, and where a line break comes between what ends an expression and what can only start a statement (where automatic semicolon insertion ends one). A regular expression is told from a division by the token before it, exactly for a valid program: `)` by what its `(` followed, `}` by whether its `{` opened a block (from the token before it, and for a function's or class's body from where its keyword stood), `++` and `--` by what comes before them. Its groups, and with the `v` flag its classes in classes, are units while open. The one case a token cannot decide, `/` after `yield`, `await` or `of`, is read as a regular expression when the two readings see the same brackets, strings and comments, and is otherwise refused ("put the expression in parentheses"). HTML-like comments are read as such in scripts. Past `MAX_NESTING` = 1,024 units the source is refused where it went too deep.
  - `a_source_nested_past_the_bound_fails_with_a_syntax_error_instead_of_overflowing` runs 34 chains (every one of the review's, the three divisions after `}`, `++` and a function expression, regular-expression groups, patterns, spreads): each compiles 50 deep, is refused 100,000 deep, and compiles at the deepest it is taken on a thread of `NATIVE_STACK`. The deepest taken: 1,022 to 1,024 for brackets, prefixes, labels, sums, members, call chains, assignments, `**`, `if`, `while` and regular-expression groups; 511 for object literals, templates, `?:`, else-ifs and do-whiles; 341 for spreads; 256 for nested functions, 255 for arrows and class heritages, 204 for arrow bodies. **Departure from package 1**: a sum of 20,000 terms and 5,000 else-ifs no longer compile (the tree's walk takes 1,022 terms and 511 else-ifs); a long list, and 20,000 statements one after another, with or without semicolons, `if`s with blocks or `if`s with `else`s, do (`what_is_long_without_being_deep_compiles`).
  - `random_nests_of_every_construct_compile_or_are_refused_on_the_published_stack` builds 2,000 programs that mix a few of 41 ways around an expression and 21 around a statement, 100 to 1,200 levels deep, and compiles each as a script and as a module on a thread of `NATIVE_STACK`: none overflows. Run by hand with other seeds and up to 4,200 levels (8,000 programs, dev and release profiles), it found no overflow, and two places where the scan stepped past the end of a source after a backslash, fixed.
- **Equal natively and in wasm32** (`tests/cross_target.rs`, over `examples/limits_probe.rs`, a `cdylib` built for `wasm32-unknown-unknown` and run under Node 24; skipped without either, run here): the fuel of seven programs (loops, calls, closures, string building, objects and their keys, errors and their stacks, number conversions: 110,083, 8,433, 15,128, 309,569, 32,159, 8,953 and 39,901 units), the depths above, the accounted size and cycle passes of a program that leaves cycles (198,034 bytes after 30 passes, 97,126 after a collect), and where a 1 MiB cap runs out (round 5,246, at 1,047,534 bytes). Sorts, JSON and BigInt join the programs with their packages. `the_tests_of_a_value_s_layout_pass_in_wasm32` builds `tests/values.rs` as a wasm32 test binary and calls its `main` under Node (a failing test traps, wasm32 aborting on a panic): a value's tag and payload, and a pointer value keeping its cell, hold where a pointer is 32 bits (package 1's review, item 6).
- **test262 at the end of package 2** (pin `2e58f87d83`; Intel Core i5-14490F, 16 threads; the full run takes 4.5 s, median of three from 4.5 to 4.6 s, under a load of 7 to 9 that includes a run of the generator on 4 threads), after package 1's review fixes were merged in (among them: a negative test that fails on syntax not supported yet counts as a failure, and the runner refuses a checkout off the pin):
  - **11,396 of the 42,344 tests in scope pass (26.91%)**: `language` 7,157 of 23,110 (30.97%), `built-ins` 4,151 of 18,209 (22.80%), `annexB` 88 of 1,025 (8.59%). Against A5's 11,412, `language` has 32 fewer and `built-ins` 14 more, with package 1's review fixes merged in between; which of them moved each test was not traced. No failure is a limit's: none is refused as nested too deeply, none runs out of fuel or memory, none overflows the stack.
  - **Phase A's target holds**: 10,571 pass, 412 fail and 16,523 wait for a later slice, 96.25% (target 90%), and 26.91% of the scope (target 25%):

    | Directory | Pass | Fail | Wait |
    |---|---:|---:|---:|
    | `language` | 7,157 | 189 | 15,764 |
    | `built-ins/Object` | 2,779 | 161 | 471 |
    | `built-ins/Function` | 242 | 44 | 223 |
    | `built-ins/Boolean` | 41 | 4 | 6 |
    | `built-ins/Symbol` | 72 | 3 | 17 |
    | `built-ins/Error` | 41 | 1 | 4 |
    | `built-ins/NativeErrors` | 80 | 6 | 8 |
    | `built-ins/AggregateError` | 18 | 4 | 3 |
    | `built-ins/global` | 15 | 0 | 14 |
    | `built-ins/isFinite` | 15 | 0 | 0 |
    | `built-ins/isNaN` | 14 | 0 | 1 |
    | `built-ins/parseFloat` | 49 | 0 | 5 |
    | `built-ins/parseInt` | 48 | 0 | 7 |

  - Sample: 146 of 500 pass; `known_failures.toml` lists the other 354, each under what it waits for, none waiting for package 1 or 2.
- **Package 2's review** found ways out of the limits, all fixed above: native code calling native code (the stack), walks along prototype chains and bound chains bought with one unit (fuel), names and symbols counted as out of memory, a passed cap sticking to the next call, passes near the cap, and an error's `stack` (memory). Besides: `apply` reads an array-like's `length` once; `%ThrowTypeError%` takes no property and keeps its `length` and `name` (ECMA-262 10.2.4.1); a construction passes on as `new.target` the target of whichever bound function of the chain it names (ECMA-262 gives the target for `Reflect.construct(B2, [], B1)` with `B2 = B1.bind()`; observable once `Reflect` exists); and a bound function's text is `function () { [native code] }`, since `bound f` is no property name: a **departure** from official QuickJS, whose text names it, so the corpus no longer compares bound functions. Three tests the known failures listed under `for…in` wait for the property they check: `String.prototype.includes` (C3), `DataView` (C5), `trimRight` (R1). The `String` wrapper's index keys (`Object.keys('ab')`, `Object.assign({}, 'ab')`, `for (k in 'ab')`, `Object.create({}, 'hello')`) stay with C3.
- **Package 2's re-review** found four more ways out and one wrong result, fixed above: owed fuel paid late, so a run of instructions or one built-in did unbounded work before the next charge; passes charged per cell but costing per reference, and the name sweep uncharged; a call ending far above the cap; host-side lists held across re-entries; and an error out of room for its `stack` that went on. Besides: `unbind` charges as it walks and no longer copies the chain, making a realm forgets every debt, and the oracle learns from QuickJS itself when it meets a limit (§14.4).
- **test262 after the reviews** (Intel Core i5-14490F; the full run takes 6.9 to 7.8 s, median 7.0 s of three, under a load of 16 to 21 from other builds): **11,400 of 42,344 pass (26.92%)**, `language` 7,157 of 23,110, `built-ins` 4,155 of 18,209 (`%ThrowTypeError%` and `apply`), `annexB` 88 of 1,025; phase A unchanged at 10,571 pass, 412 fail.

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

### 14.4 As built (A6)

- **`luna-js-oracle`** (dev-only): `build.rs` compiles official QuickJS from the source cache (`quickjs.c`, `libregexp.c`, `libunicode.c`, `dtoa.c`, `cutils.c` and the `intl` and `temporal` directories, one switch of QuickJS's build) with `cc` at `-O2`, natively only; on wasm32 or without the cache it compiles nothing and `run` says what is missing, naming `tools/fetch-js-sources.sh`. `src/shim.c` runs one program in a new context with Intl and returns what it printed and how it ended (`Outcome { printed, ended: Normal | Threw { constructor } | SyntaxError }`). `COMMIT` is the commit the build read from the checkout, which `the_oracle_is_the_pinned_commit` checks against `sources.toml`. QuickJS's MIT notice is `LICENSE-QUICKJS`.
- **The comparison** (`testing::oracle`): a program prints through a printer of luna's own, prepended to it on both engines (`show` and `out`: an error shows as its `name`, never its message), so the printing is not what is compared; `difference` names the first printed line that differs, else how the two ended.
- **The corpus** (`tests/oracle/`, `every_corpus_program_gives_the_oracles_values_and_exception_kinds`): `intrinsic_property_order.js` (the global object and every intrinsic of clauses 19–20, and what a program makes: functions, bound functions, errors, `arguments`), `function_to_string_of_built_ins.js`, `number_to_string_small_cases.js`, `error_kinds.js` and `parse_int_in_any_radix.js`, each with the behaviours it covers and the names it never compares in its header.
- **The generator** (`luna_js::fuzz`): SplitMix64 from a seed; every operator of `OPERATORS` over the edge values of `EDGES` (`generated_programs_reach_every_operator_with_every_edge_value`), and statements over objects and arrays whose shapes change, closures, exceptions and control flow. A program never reads a message or `stack`, never recurses or grows without bound, never lists an intrinsic's keys, and uses `**` only where the result is exact. A difference is reduced by dropping statements while it stays (`a_difference_is_reported_with_its_seed_and_a_reduced_program`). The bounded run is 2,000 seeds (`a_bounded_run_of_generated_programs_matches_the_oracle`); the long run takes its start, its time and its threads from `LUNA_JS_FUZZ_*`.
- **Found and fixed**: the intrinsics' keys and the global object's take QuickJS's order; a script's functions become keys of the global object before its `var`s; an array converts to a string through its `join`; a Number halfway between two shortest strings is written with the one that ends even; `parseInt` rounds an integer in any radix to the nearest double.
- **The long run** (an hour, seeds 0 to 1,365,769, 1,365,770 programs on 4 threads, Intel Core i5-14490F, built at the end of A6): three programs differ, all in one way, which stays a **departure**: a Number that is a power of two such as `2 ** -24`, where the Number below is half as far as the one above, has shortest digits that read back (`5.960464477539063e-8`) shorter than official QuickJS writes (`5.9604644775390625e-8`). luna-js keeps the fewest, as ECMA-262's Number::toString asks and V8 does (`a_power_of_two_takes_the_fewest_digits_that_read_back_as_it`); the corpus header of `number_to_string_small_cases.js` names it. C1's port of `dtoa` must keep it, or the generator will find it again at about one program in 450,000. Ten more minutes on the code at the end of H1 (seeds 1,365,770 to 2,094,548, 728,779 programs on 8 threads) found the same departure twice (`2 ** -24` and `-(2 ** -97)`) and one program that grew a string past 548 million code units, which ran official QuickJS out of its 1 GiB and threw its `InternalError`: a limit, never compared. The oracle's build compiles `quickjs.c` with a call of the shim before each throw of a limit (`out of memory`, `out of memory in regexp execution`, `stack overflow`, `string too long`, `interrupted`), so the shim records when QuickJS itself first met one, caught or not, and how many lines were printed then (`Outcome::limit`; `a_limit_quickjs_meets_is_recorded_with_the_lines_printed_before_it`); an `InternalError` a program makes is none. `check` compares the lines before that and neither what follows nor how the program ended (`the_lines_before_the_oracle_meets_a_limit_are_compared_and_none_after`, `a_program_a_limit_ended_is_compared_up_to_the_limit`). The long run is clean but for the departure, which it keeps reporting until it is taken out of the comparison or C1 decides it.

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
