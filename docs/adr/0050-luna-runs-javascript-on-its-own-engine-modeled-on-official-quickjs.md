# luna runs JavaScript on its own engine, modeled on official QuickJS

Every script luna interprets runs on `luna-js`, a JavaScript engine of luna's own written in Rust, modeled on the official QuickJS by Fabrice Bellard: its object model (shapes, fast arrays), atoms, 8- and 16-bit strings, NaN-boxed values with an int32 fast path, reference counting with QuickJS's cycle removal, and its regular-expression, Unicode and number-conversion libraries ported (MIT, attributed). It departs from QuickJS where luna needs it: it parses with oxc, the parser the compiler (`luna-tsc`) uses; it runs a register bytecode with feedback slots and inline caches; its fuel, memory and stack limits are luna's, counted the same on every target; and `Math`'s transcendentals are the `libm` functions compiled code calls. It conforms to all of ECMAScript 2026 (ECMA-262 17th edition, approved 2026-06-30), Annex B, `with`, direct `eval`, realms, `SharedArrayBuffer`, `Atomics` and proper tail calls included, and to ECMA-402 13th edition (the same General Assembly) through the ICU4X crates `luna-i18n` already uses. Correctness is ECMA-262's and ECMA-402's, measured by test262 at a pinned commit filtered to those editions; where they leave a choice, official QuickJS master at a pinned commit is the oracle. luna's pruning of script globals stays above the engine, as today. `unsafe` is confined to one audited module (values, the heap, the collector).

V8 leaves first, by the first slice. QuickJS-NG and rquickjs leave when `luna-js` runs every script module, `script.eval` and the compiler's reference runs, natively and in the web module. Until then scripts run on what is built today.

We chose this because the user asked for an engine of luna's own modeled on official QuickJS, conforming to ES2026 with Intl, and for no V8 period (#396, 2026-11-14); because a Rust engine on oxc shares the compiler's parser and can share one implementation of the number semantics compiled code needs (#459 §6); because a design with register bytecode, feedback slots and NaN-boxed values is what a JIT starts from (#460 §4.3); and because limits counted by luna, rather than bytes of a C stack and polled interrupts, give a sandboxed module the same fuel and depth natively and in the web module (#459 §2.5).

## Considered options

- **Fork official QuickJS (C)**: rejected. 99.2% of ES2026 at the start, but two parsers in luna, a C toolchain on every target (Windows builds are MinGW cross-compiles upstream, wasm32 needs a libc shim), luna's limits and any JIT inside a 65,793-line `quickjs.c`, which ends taking upstream's work, as QuickJS-NG's divergence shows (#459 §2.6, §3.1).
- **Fork an existing Rust engine** (Boa, Nova, Brimstone, quickjs-oxide): rejected. Boa is a sixth of QuickJS's speed with no heap limit; Nova is at 91% of the core scope; Brimstone and quickjs-oxide are young single-team projects, the latter leaving `with`, direct `eval`, realms and species out by decision; each would be forked into luna's own anyway. Brimstone and quickjs-oxide (MIT) are read as references (#459 §3.3).
- **Keep QuickJS-NG**: rejected. Half official QuickJS's speed, no Intl, `Atomics.waitAsync` or Temporal, and the C-stack and interrupt limits above.
- **Stack bytecode, as QuickJS has**: rejected for register bytecode: fewer dispatches, and the form a baseline JIT translates one instruction at a time (#459 §9.7).
- **A tracing collector** (mark-sweep over arenas, or moving): rejected for QuickJS's reference counting with cycle removal: memory freed when it dies keeps a sandboxed module's peak near its live data, and generated code needs no stack maps (#459 §9.5).
- **Forbid `unsafe`**: rejected; reference counting over NaN-boxed pointers needs raw pointers. It is one module, run under Miri and fuzzed.
- **Intl left out**: rejected by the user; ICU4X is already in luna, so Intl adds glue and data, not a second Unicode stack.
- **Temporal now**: deferred to ES2027.

## Consequences

- A crate `luna-js`, a leaf crate `luna-js-num` holding the number semantics both it and compiled code use, a test-only crate building official QuickJS as the oracle, and a test262 runner with a list of known failures that may only shrink.
- `luna.script`'s engines become `luna-js` and, on the web, the browser's (ADR 0052). `rquickjs` and `v8` leave the dependency tree.
- `luna.math` is no longer needed where `luna-js` runs (its `Math` is `libm`); it stays for the browser's engine.
- Each later ECMAScript edition is luna's to implement; Temporal is the first.

## Status

Accepted 2026-11-14 (map #396, decisions of 2026-11-14 after #459 and #460). Supersedes ADR 0044's choice of QuickJS-NG as the interpreter on every target, and its removal of V8 through the compiled form; amends ADR 0022 (the VM the script host embeds), ADR 0023 (QuickJS-NG and V8 as backends) and ADR 0042 (the reference is the module interpreted on `luna-js`). Design: `docs/design/js-engine.md`.

Its edition is superseded by ADR 0054 (2026-11-15): `luna-js` conforms to ECMAScript 2025 (ECMA-262 16th edition) and ECMA-402 12th edition, where this decision says ECMAScript 2026 (17th edition) and ECMA-402 13th edition, because test262 does not fully cover ES2026 yet. So ES2026's seven additions are out until the baseline moves, and of the consequence "Each later ECMAScript edition is luna's to implement; Temporal is the first", ES2026 is now the first. The rest of this decision stands.

Its front end is superseded by ADR 0055 (2026-11-16): `luna-js` parses with its own parser for JavaScript only (`luna_js::syntax`), which the compiler shares, where this decision says "it parses with oxc, the parser the compiler (`luna-tsc`) uses"; of the reasons, "a Rust engine on oxc shares the compiler's parser" becomes a Rust engine whose parser the compiler shares. oxc leaves the dependency tree. `luna-js-num` is to be merged with `luna-script-rt` into `luna-js-rt`, and the oracle crate moved to `tools/js-oracle/`, last. The rest of this decision stands.

Its confinement of `unsafe` is amended by ADR 0056 (2026-11-17): `unsafe` lives in three audited modules, `heap` and the interpreter core's register stack and dispatch loop (`interp::core::stack`, `interp::core::run`), where this decision says "one audited module (values, the heap, the collector)" and, of the option "Forbid `unsafe`", "It is one module, run under Miri and fuzzed". The guards are ADR 0056's: Miri with Tree Borrows, the program fuzzer against the oracle, debug-build assertions, a safety comment per block and mutation tests on charge points. The rest of this decision stands.
