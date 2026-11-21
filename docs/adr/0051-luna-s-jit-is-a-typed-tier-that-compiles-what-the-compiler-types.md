# luna's JIT is a typed tier that compiles what the compiler types

luna's first JIT compiles, at run time, the functions `luna-tsc` types completely, from the same typed IR the module library's Rust is emitted from: through Cranelift to machine code natively (desktop and Android), and to WebAssembly bytes the browser compiles on the web. Its output is an in-memory module library, linked by fingerprint exactly as a compiled one is, so checked entries, trampolines, captures, module cells and fault sites work unchanged. Types are proven before compiling, so it has no speculation, no deoptimization, no on-stack replacement and no inline caches; a function switches tier at a frame boundary. It is on by default in development and editor builds and a project setting for shipping builds; iOS and consoles get none. Sandboxed modules and `script.eval` run interpreted only. Untyped code gets inline caches in `luna-js`'s interpreter; a baseline JIT for it is considered only when a real game's untyped script time passes about 2 ms a frame on the test machine.

We chose this because systems over columns, the code that matters most in a game engine, are what luna types, and there the typed tier runs at 0.257 ms per 100k rows on the i5-14490F, 1.23× the emitted Rust and 31× official QuickJS's interpreter, without the machinery an optimizing JIT for untyped code needs (#460 §3, §4.1); because it gives development and modders compiled speed without rustc, the role compile on save had; and because a baseline JIT gains 1.15–1.20× unless it inlines cached fast paths, which inline caches in the interpreter give first, on every platform (#460 §3.3, §9).

## Considered options

- **A baseline JIT over `luna-js`'s bytecode first**: rejected for now. It serves all code but gains 1.15–4.3× on luna's shapes, runs on neither iOS nor consoles, and needs the interpreter's inline caches first (#460 §4.3).
- **No JIT; development rebuilds the module library with rustc on save** (ADR 0044): rejected. It needs a toolchain on the developer's machine, and a module of hundreds of systems already rebuilds in 1.89 s.
- **Copy-and-patch stencils or a template backend per architecture**: rejected. LLVM at build time or a code generator per architecture, for slower code than Cranelift's (#460 §4.1).
- **A speculative optimizing tier**: rejected. Typing is luna's optimizing tier.
- **The typed tier for sandboxed code, with fuel in generated code**: rejected. It keeps the JIT's attack surface out of agents' code.

## Consequences

- A crate `luna-jit` with two lowerings of the typed IR; the compiler's checker and typer ship in builds that carry the JIT (Cranelift adds 4.92 MB natively).
- Every construct the compiled subset admits is lowered three times (Rust, Cranelift, WebAssembly) and checked in four forms by the module tests, the differential fuzzer and the test262 subset.
- Code memory belongs to one load of a module and is freed when it unloads; on macOS it is one `MAP_JIT` region written through Apple's callback.
- On the web the engine module exports its memory and an indirect function table; a page's CSP must allow `'wasm-unsafe-eval'`.
- Compile on save and the signed differential hot update of ADR 0044 are not built.

## Status

Retired by #526. The engine still builds Rust libraries from JavaScript ahead of time.

Accepted 2026-11-14 (map #396, decision 3 of 2026-11-14, delegated to the lead). Supersedes ADR 0044's compile on save and its rejection of a Cranelift JIT. Design: `docs/design/js-engine.md` §16.
