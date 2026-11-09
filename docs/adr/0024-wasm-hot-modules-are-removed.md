# wasm hot modules are removed; hot modules are native shared libraries

luna has no wasm hot modules. A hot module is a native shared library (`.so`, `.dll`, `.dylib`) opened by the module host's native loader. `module.load`, `App::load_hot_module` and `luna_module_load_hot` have no wasm path and no special check for `.wasm` files (the engine is in development, so there is no compatibility to keep). In the web build they refuse every file, because the web build links source modules statically and extends further through scripts. The wasmi host, the `wasmi` dependency, the wasm builds of the hot examples and the SDK's wasm-only code are gone. ADR 0023 chooses the extension paths that replace wasm hot modules (shared libraries natively, linked modules on the web, script modules everywhere) and gives the reasons. This ADR records the removal and what it leaves in place.

This supersedes the wasm parts of ADR 0001 (wasm hot modules on wasmi, the per-chunk copy, browser-native instantiation deferred), ADR 0010 (`wasm` as a module build), ADR 0015 (wasm imports as a second surface of the ABI) and ADR 0022 (a wasm script host as the sandbox).

## Considered options

- **Keep the wasmi host until the script host lands**: rejected. Nothing ships wasm hot modules, and keeping the host would keep a second sandbox, a dependency and a set of wasm-only tests.

## Consequences

- The module builds are `static` and `native`; `Build::Wasm` is gone. A sidecar manifest with `build = "wasm"` or a `[limits]` table no longer parses. `Module::begin_frame`, which only refuelled wasm modules, is gone.
- The ABI keeps its shape (integers, byte ranges, JSON): native tables and C use it. `abi.json` is unchanged, since it never had wasm-only entries. The SDK always calls the host through the table it receives at load, and drops the wasm imports and `luna_module_alloc`.
- The module entry points (`luna_module_*`) stay plain C functions, the hot examples also build as `rlib`, and the host logic that registers a module from its manifest and entry points stays separate from opening the library, so linked modules can use the same host on the web (ADR 0023).
- Fuel, memory caps and the sandbox applied only to wasm modules. They move to sandboxed script modules (ADR 0023). Native and static modules stay trusted code, checked at every host and API boundary.
