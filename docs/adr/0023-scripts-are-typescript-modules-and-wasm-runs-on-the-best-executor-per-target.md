# Scripts are TypeScript modules on the target's JS engine, and wasm modules run on the target's best executor

luna's scripting language is TypeScript, stripped of its types (erasable syntax only) and run as JavaScript: on the browser's own JS engine on the web and on V8 natively for trusted script modules, and on QuickJS-NG, compiled into the engine on every target, for sandboxed ones and `script.eval`. Compiled modules stay `.wasm` hot modules, now run by the browser's WebAssembly engine on the web, wasmtime natively and wasmi where no JIT is allowed. Both kinds of code run behind one executor seam in the hot host, so the host's checks are written once. We chose this because the browser is a required target (R1.2, R12.1) and there every interpreter compiled into the engine's wasm is 45–130× slower than code the browser itself compiles (16.1 ms for wasmi and 9.1 ms for Luau against 0.13–0.20 ms per 100k rows), JavaScript is the only dynamic language that is fast on both targets, and TypeScript is what editors and LLMs write best.

## Considered options

- **Luau as the one scripting VM everywhere**: rejected for now. It is one deterministic sandbox with interrupts and memory caps in every build and 3–4× faster than QuickJS-NG without a JIT, but in the browser it is an interpreter inside wasm (9.1 ms against 0.20 ms per 100k rows) and its web build needs a C++ wasm toolchain. Luau becomes the choice if iOS or consoles become targets (no JIT anywhere, so the browser and V8 advantages vanish), or if script modules must be bit-identical between native and web without a math library of their own.
- **wasmi as the only wasm runtime** (today): rejected. It stays the reference sandbox and the no-JIT fallback, but it is 129× slower than the browser's engine on the web and 2.5–9× slower than wasmtime natively.
- **A script host compiled to wasm and loaded as a hot module**, registering scripts through `module_begin` / `module_end` host functions (ADR 0022's consequence): rejected. It would put an interpreter inside wasm on the web, the slow path this decision avoids; QuickJS-NG is compiled into the engine module instead and `luna.script` is a static module.
- **Compiling TypeScript with full transforms (oxc, swc's transform mode)**: rejected in favour of strip-only. Stripping keeps every line and column, so errors and debuggers point into the source without source maps; the cost is that enums, namespaces with values and parameter properties are not allowed.
- **Lua 5.4/5.5, LuaJIT, Rhai, Rune, Koto, Boa**: rejected with the research (no typed view of host memory, no wasm target, or 5–40× slower than the leading interpreters).

## Consequences

- One `Executor` trait replaces the native/wasm switch in the hot host; native libraries, three wasm engines and three JS engines implement it, and declared access, grants, ownership and faults stay in the host.
- `luna.script` registers a module loader for `.ts` and `.js`; script modules are hot modules with `build = "script"` that require `luna.script`.
- Fuel units differ between executors; fuel stops runaway modules and is not a gameplay budget.
- Trusted script modules on the browser's engine and on V8 have no fuel or memory limits, like native modules; only QuickJS-NG and the wasm executors sandbox.
- `platform`-deterministic script modules use `luna.math` instead of the engine's `Math` transcendentals, which differ between JS engines.
- `script.eval` replaces most per-feature MCP capabilities.
