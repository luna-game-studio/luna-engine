# Extract luna-js and restore native V8

The script host owns module registration, grants, host calls and diagnostics.
Its `Engine` interface delegates JavaScript execution to V8 natively and to
the browser's JavaScript engine on the web. Native V8 also runs restricted
modules and `script.eval`. The browser supports trusted modules and synchronous
debug eval in their script realms. Native restricted modules have a deadline
per call (30 seconds by default), a V8 garbage-collected heap limit (64 MiB
by default) and a Registry name budget. Native debug eval defaults to 60
seconds and 64 MiB. The deadline interrupts JavaScript running in that
isolate. A synchronous host call may take longer to return.

The standalone Rust interpreter, its conformance tests and official QuickJS
oracle live in [luna-game-studio/luna-js](https://github.com/luna-game-studio/luna-js).
The engine keeps standalone parser and numeric utilities for its transforms
and JavaScript-to-Rust compilation. The engine's separate typed JIT and the
interpreter's instruction-budget configuration are retired.

Projects choose `form = "compiled"` to compile eligible functions to Rust.
Native builds can ship shared libraries or generate a crate to link into
the game with `luna-module build --linked`. Web builds use `--web` to generate
the linked crate. In each case the module's JavaScript engine handles
registration, fallback code and calls into JavaScript from compiled functions.

Accepted 2026-11-20 by the owner in map #396. Implementation is tracked in
#526. Interpreter development moved from #525 to
[luna-js #1](https://github.com/luna-game-studio/luna-js/issues/1). This
supersedes the backend and tier choices of ADR 0044 and ADRs 0050 through
0052. ADR 0055's JavaScript input continues to apply.
