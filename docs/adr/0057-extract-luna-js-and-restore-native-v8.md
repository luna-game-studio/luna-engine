# Extract luna-js and restore native V8

The engine keeps its JavaScript-to-Rust compiler, the runtime for generated
Rust, and the script host that links a module's compiled library. Native
trusted modules run on V8. Trusted browser modules run on the browser's
JavaScript engine. Registration, interpreted fallbacks and calls from compiled
functions use the module's selected backend.

The Rust interpreter, its parser, shared numbers and official QuickJS oracle
live in [luna-game-studio/luna-js](https://github.com/luna-game-studio/luna-js).
The engine pins that repository for parsing, shared number semantics and the
bounded runtime. Sandboxed modules and `script.eval` still use `luna-js` on
both targets, preserving their fuel, memory and stack limits. The engine's
separate typed JIT execution tier is retired. Modules with a compiled library
continue to run eligible functions as Rust and interpret the rest.

Accepted 2026-11-20 by the owner in map #396. Implementation is tracked in
#526. Interpreter development moved from #525 to
[luna-js #1](https://github.com/luna-game-studio/luna-js/issues/1). This
supersedes the native backend and tier choices of ADR 0044, ADR 0050 and
ADR 0051. ADR 0052's browser and sandbox routing and ADR 0055's JavaScript
input continue to apply.
