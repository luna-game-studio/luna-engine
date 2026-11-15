# Native modules are shared libraries, web modules are linked from source, and scripts are the cross-platform extension path

luna adds modules three ways. Natively, a module is a shared library loaded through the C ABI. On the web, every module whose source is available is compiled into the engine's wasm32 build with the engine, statically linked and registered at startup with the same manifest and checks. Everywhere, scripts are the flexible extension path: TypeScript script modules, full modules under the module contract, run on the browser's own JS engine on the web and on V8 natively when trusted, and on QuickJS-NG, compiled into the engine on every target, when sandboxed and for `script.eval`. wasm hot modules are removed, and scripts replace them as the sandboxed, cross-platform path: grants, fuel, memory and stack limits now apply to sandboxed script modules. We chose this because the browser is a required target (R1.2, R12.1) and there every interpreter compiled into the engine's wasm is 45–130× slower than code the browser itself compiles (16.1 ms for wasmi and 9.1 ms for Luau against 0.20 ms for JavaScript per 100k rows), JavaScript is the only dynamic language that is fast on both targets, TypeScript is what editors and LLMs write best, and a second compiled sandbox beside the scripting one would double the surface to keep secure for little gain.

## Considered options

- **Keep wasm hot modules as the sandboxed compiled path, on the target's best wasm engine** (the research's §8.1: the browser's WebAssembly engine, wasmtime natively, wasmi without a JIT): rejected. It would keep a third module build, a second sandbox and two more engines to maintain; native code is already served by shared libraries and web code by linking source modules, and the sandbox is the script host's.
- **Luau as the one scripting VM everywhere**: rejected for now. It is one deterministic sandbox with interrupts and memory caps in every build and 3–4× faster than QuickJS-NG without a JIT, but in the browser it is an interpreter inside wasm (9.1 ms against 0.20 ms per 100k rows) and its web build needs a C++ wasm toolchain. Luau becomes the choice if iOS or consoles become targets (no JIT anywhere, so the browser and V8 advantages vanish), or if script modules must be bit-identical between native and web without a math library of their own.
- **A script host compiled to wasm and loaded as a hot module**, registering scripts through `module_begin` / `module_end` host functions (ADR 0022's consequence): rejected. It would put an interpreter inside wasm on the web; QuickJS-NG is compiled into the engine instead and `luna.script` is a static module.
- **swc's strip-only TypeScript stripper**: rejected for oxc. Strip-only keeps every position without a source map but forbids enums and parameter properties and adds 1.38 MB gzipped to the web module against oxc's 746 KB.
- **V8 linked by default natively**: rejected. It adds 47.7 MB to a 46.0 MB stripped demo binary; it is the feature `v8`.
- **Lua 5.4/5.5, LuaJIT, Rhai, Rune, Koto, Boa**: rejected with the research (no typed view of host memory, no wasm target, or 5–40× slower than the leading interpreters).

## Consequences

- The manifest's `build` is `static`, `native`, `linked` (a native module's code linked into the binary, the web path) or `script`; `wasm` goes.
- Sandboxed script modules are luna's only sandbox; trusted script modules on the browser's engine and on V8 have no fuel or memory limits, like native modules.
- `luna.script` adds script modules as child modules that require it; it applies the hot host's declared-access, grant and ownership checks, which become public in `luna-app`.
- `platform`-deterministic script modules use `luna.math` instead of the engine's `Math` transcendentals, which differ between JS engines and even between QuickJS-NG builds.
- `script.eval` replaces most per-feature MCP capabilities.
- The script API is statically analysable: contracts, system descriptors, API tables and capabilities are literal declarations, and callbacks reach data only through typed views and wrappers.

## Future options

- **Compile script modules to Rust source modules.** A tool could translate a typed TypeScript subset of a script module into a Rust module crate, built as a shared library natively and linked on the web, for script code that must run at compiled speed. No mature compile-to-Rust language or TypeScript-to-Rust translator exists today, so it is not built; the statically analysable script API (`docs/design/scripting.md` §5.10) keeps it possible.

## Status

Accepted with the scripting design (#175). The V8 backend (trusted script modules on V8 natively, the feature `v8`) is superseded by ADR 0044 (2026-11-14): V8 is removed, QuickJS-NG runs interpreted code natively, and development compiles on save. The future option above is realized by ADR 0042 and ADR 0043, not as a translator of a typed subset into a separate Rust module but as the same module's functions compiled to Rust per function, in one crate with any Rust the module holds, with the rest of the module interpreted. The three paths stand; a compiled module's library is linked into the engine's wasm build on the web like a source module. Design: `docs/design/compiled-scripts.md`.

Amended by ADR 0050 and ADR 0052 (2026-11-14): QuickJS-NG's place, natively and in the web module, goes to `luna-js`, luna's own engine; V8 is removed by that design's first slice, not by the compiled form. The three paths stand.
