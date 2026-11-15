# V8 is removed, and development compiles on save

QuickJS-NG is the interpreter on every target and the reference semantics: it runs a module's source during development, the functions that fall back, hot updates, sandboxed modules and `script.eval`. On the web, interpreted code runs on the browser's engine, as today. V8 goes: the feature `v8`, `crates/luna-script/src/v8.rs`, `Backend::V8`, its tests, gates and docs. Fast trusted scripts natively, V8's role, are the compiled form's.

Native development at compiled speed is compile on save. When `ScriptSettings.watch_ms` is set, `luna.script` polls each script module's files; on a change it reloads the module from the new source at the next frame boundary, where the edited functions and their callers run interpreted and the rest stays compiled, and builds the module's crate in the background at the dev profile; when the build lands, the new library is linked at a frame boundary through a fresh shadow copy. A build error leaves the module running and is shown by `script.list`. On the web the browser's JIT serves development.

A shipped compiled module takes a hot update of its source: changed files signed with Ed25519 under a key the project lists, naming the build they patch, refused if they change a layout, the API set or the manifest. Changed functions run interpreted against the shipped library.

We chose this because #396 asks for V8 to be replaced; because a one-line edit of a module of tens of systems rebuilds in 0.1–0.3 s and a library swaps in under a millisecond (#399 §2.3, §2.5), so a run-time JIT buys little natively; and because V8 adds 47.7 MB to a binary and runs on neither iOS nor in the web module.

## Considered options

- **Keep V8 as an optional native backend**: rejected. A third engine to keep equal, for what compiled code does faster.
- **A Cranelift JIT from the typed IR**: rejected for now. It compiles a function in 50–110 µs at 1.23× rustc's code but adds 4.9 MB, a third code generator to keep identical, and runs on neither iOS nor the web (#399 §5). Reconsidered when real modules' one-line rebuilds pass about 1 s on the test machine.
- **Boa as the interpreter**: rejected. 2.7× slower natively and 8.8× in the web module on luna's loop, six times larger, no heap limit (#398 §2.6).
- **A custom typed interpreter for fallbacks**: not built. It measured 14× faster than QuickJS-NG (#399 §6) and stays the answer if a game needs faster fallbacks.
- **Rebuild only on request (no watching)**: rejected. The loop is the point; polling a few files costs a `stat` each.

## Consequences

- Natively every interpreted script runs on QuickJS-NG; `LUNA_SCRIPT_BACKEND` keeps `quickjs` for tests, and module tests compare the interpreted and compiled forms instead of QuickJS-NG and V8.
- The development loop needs rustc on the developer's machine; players, modders without a toolchain and agents use the interpreted form.
- `luna.script` watches files in development, which scripting §7.1 and §12 excluded.
- Debugging TypeScript by stepping is the browser's DevTools on the web; natively, the emitted Rust carries each TypeScript line as a comment for a native debugger.

## Status

Accepted 2026-11-14. Supersedes ADR 0023's V8 backend (trusted modules on V8 natively, the feature `v8`). Design: `docs/design/compiled-scripts.md`.

Superseded 2026-11-14 by ADR 0050 (V8 is removed by the engine design's first slice; the interpreter on every target is `luna-js`, not QuickJS-NG) and ADR 0051 (development's fast path is the typed tier, not compile on save). The signed differential hot update was dropped the same day (#396): a hot update ships source that runs interpreted.
