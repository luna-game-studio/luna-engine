# Hot modules are native shared libraries, and scripts are the flexible extension

luna has no wasm hot modules. A hot module is a native shared library (`.so`, `.dll`, `.dylib`) loaded with the module host's native loader. Scripts are the flexible, cross-platform way to extend the engine, on native and in the browser. `module.load`, `App::load_hot_module` and `luna_module_load_hot` refuse a `.wasm` file. In the web build they refuse every file: the web build links source modules statically into the engine's wasm binary and extends further through scripts. We chose this because native code already has shared libraries, and the user wants scripts for flexible extension. A second sandboxed binary-module path through an interpreter (wasmi) runs code about 10 to 50 times slower than the browser's JIT in the web build, and it would compete with the scripting runtime for the same role.

This supersedes the wasm parts of ADR 0001 (wasm hot modules on wasmi, the per-chunk copy, browser-native instantiation deferred), ADR 0010 (`wasm` as a module build), ADR 0015 (wasm imports as a second surface of the ABI) and ADR 0022 (a wasm script host as the sandbox).

## Considered options

- **Keep wasm hot modules on wasmi**: rejected. It is an interpreter inside wasm in the browser, and scripts cover sandboxed and cross-platform extension.
- **Run wasm hot modules on the best executor per target** (the browser's engine, wasmtime natively): rejected. It is a second runtime stack beside the script runtime, for a role scripts already fill.

## Consequences

- The module builds are `static` and `native`; `Build::Wasm` is gone. A sidecar manifest with `build = "wasm"` or a `[limits]` table no longer parses.
- The ABI keeps its shape (integers, byte ranges, JSON): native tables and C use it. `abi.json` is unchanged, since it never had wasm-only entries. The SDK always calls the host through the table it receives at load, and drops the wasm imports and `luna_module_alloc`.
- The module entry points (`luna_module_*`) stay plain C functions, and the host logic that registers a module from its manifest and entry points stays separate from opening the library. A later step can link source modules statically into the web build through the same host.
- Fuel, memory caps and the sandbox applied only to wasm modules. They move to the scripting design, which sets grants and limits for script modules. Native and static modules stay trusted code, checked at every host and API boundary.
