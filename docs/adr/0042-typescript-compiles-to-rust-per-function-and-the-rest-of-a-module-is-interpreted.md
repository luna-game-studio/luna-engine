# TypeScript compiles to Rust per function, and the rest of a module is interpreted

Script modules are complete TypeScript, with no dialect and no type aliases that change meaning. A module runs interpreted (its source on QuickJS-NG, or on the browser's engine on the web) or compiled: at build time `luna-tsc` compiles every function it can type completely to Rust, and every other function of the same module keeps running in the module's own interpreter context. Top-level code and `load`, which register the module, always run interpreted. The reference is the whole module interpreted with luna's runtime; nothing observable may differ between the forms.

Types come from luna, never from annotations alone: component layouts, channel records, API descriptions, capability argument schemas and `luna.d.ts`, plus proofs (literals; integers below 2^53; int32 from bit operators; `f32` from `Math.fround`). `any`, `as`, `!` and unchecked indexing keep a function interpreted unless luna's declarations prove them. `eval` of a string, `new Function` and `with` are rejected with a position in every form. Each function that falls back is reported with its reason, in the build report, as a warning and by `script.describe`.

The emitted Rust has JavaScript's meaning through a small runtime crate (`luna-script-rt`: ToInt32, `Math.round`, `min`/`max`, Number-to-string, an insertion-ordered map), `libm` for every transcendental, operands in source order, `Result<_, Fault>` at every fallible site with a table back to `file:line:column`, and no panics. Interpreted code enters a compiled function through a checked entry that runs the interpreted body when an argument is not of the compiled type; compiled code calls compiled code directly and interpreted code through a trampoline. Values cross by copy, by type; compiled code never points into the interpreter's heap. A captured `let` that compiled code writes becomes a luna-owned module cell. At load, a compiled body is linked only where the function's fingerprint matches the loaded source.

We chose this because the user asked for complete TypeScript, which agents write best (#398 §6); because an all-or-nothing typed subset rejected both of luna's example modules while every shipped mixed system (HybridCLR, Shorebird, Luau, Dart, Static Hermes) switches per function inside one runtime (#398 §2.5–§2.7); and because typed TypeScript compiled to Rust measured bit-identical to the interpreter at 0.209 ms per 100k rows against 16.3 ms on QuickJS-NG (#399 §4.1).

## Considered options

- **Compile untyped code against a JavaScript runtime of luna's own** (Static Hermes, hopc, Porffor): rejected. Months of runtime work, a fourth JavaScript semantics to keep equal, and little gain without types (Static Hermes's untyped native code ran 0.9–1.9× its bytecode at 2.1–2.7× the size).
- **Reject what does not type** (a typed subset as the language): rejected. It is a dialect, not complete TypeScript, and the all-or-nothing prototype rejected both example modules.
- **Compile per module, interpreting a module that does not type**: rejected. One string or `Map` would put a whole module's systems at interpreter speed.
- **Trust TypeScript's annotations**: rejected. They are unsound by design; a wrong one would make compiled and interpreted runs differ.
- **Compile `load` and top-level code too**: rejected. They run once per load, replicas and updates replay them, and their declarations are literals; compiling them gains nothing.

## Consequences

- Every module test runs interpreted and compiled with equal snapshot hashes, events and faults; a differential fuzzer and a test262 subset cover the admitted constructs; every interpreted run of a module that ships compiled uses `luna.math`.
- The subset grows by slice (systems and helpers, then records, arrays, `Map`, closures and cells, `try`, then strings), and what it does not cover yet runs interpreted, reported.
- A compiled module still has an interpreter context (a script realm on the web), which runs its registration and its fallbacks.
- The fingerprint link makes development reload and hot updates differential: an edited function and its callers run interpreted until a library built from the new source is linked.
- Compiled modules are trusted native code: a sandboxed module (`TRUST_NONE`) and `script.eval` run interpreted only.

## Status

Accepted 2026-11-14. Realizes ADR 0023's future option of compiling script modules to Rust, as compiled functions of the same module rather than a separate Rust module. Design: `docs/design/compiled-scripts.md`.

Amended by ADR 0050 and ADR 0053 (2026-11-14): the reference is the module interpreted on `luna-js` (natively and for sandboxed code on the web), and the compiler's input is the JavaScript the runtime loads, of which TypeScript stripped by luna's transform is one source.

Amended by ADR 0055 (2026-11-16): script modules are JavaScript, the language luna supports first; TypeScript is the author's, compiled to JavaScript by the author's tool before luna reads it, and type-checked by that tool against the declarations luna generates. "Complete TypeScript" is now complete JavaScript as ECMAScript 2025 has it (ADR 0054); `as` and `!` have no meaning to the compiler, since it never sees them.
