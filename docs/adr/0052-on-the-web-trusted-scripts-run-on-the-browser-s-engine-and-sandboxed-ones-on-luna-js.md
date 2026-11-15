# On the web, trusted scripts run on the browser's engine and sandboxed ones on luna-js

In the web build, trusted script modules keep running on the page's own JavaScript engine in a script realm, with their compiled functions linked into the engine's wasm module and their typed functions compiled by the typed tier to WebAssembly. Sandboxed script modules and `script.eval` run on `luna-js` compiled into the engine's wasm module, with luna's fuel, memory and stack limits. Natively everything interpreted runs on `luna-js`.

We chose this because an interpreter inside the engine's wasm module runs luna's chunk loop about 45 times slower than the page's engine (9.0 ms against 0.20 ms per 100k rows, `docs/research/scripting.md` §3.2), and the page's engine is not V8 linked into luna but the browser luna runs in; and because a sandbox needs limits the page's engine cannot give (deterministic fuel, a memory cap, a stack depth equal to native's), which `luna-js` gives the same way on every target.

## Considered options

- **`luna-js` for every script on the web**: rejected. One engine everywhere, but trusted gameplay would run at interpreter speed in the one place where the platform already compiles JavaScript.
- **The page's engine for sandboxed code too** (a worker terminated on a timeout): rejected. No deterministic fuel, no memory cap, and agents' code would see the DOM's globals.

## Consequences

- Two interpreted engines on the web: module tests and the browser smoke run each script module on both, and interpreted results that ECMA-262 leaves to the implementation (transcendentals, sort with an inconsistent comparator) can differ between them; `luna.math` stays for the browser's engine.
- Number-to-string agrees on both once compiled code and `luna-js` print ECMA-262's fewest digits.
- The browser's DevTools debug trusted modules; sandboxed code has no debugger.

## Status

Accepted 2026-11-14 (map #396, decision 4 of 2026-11-14, delegated to the lead). Restates for `luna-js` what ADR 0023 gave QuickJS-NG on the web. Design: `docs/design/js-engine.md` §15.
