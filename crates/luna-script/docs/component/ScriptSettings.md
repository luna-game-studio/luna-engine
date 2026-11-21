+++
id = "luna-script::ScriptSettings"
summary = "How `luna.script` runs script modules: `trust` (0 trusted, 1 sandboxed), `eval` (0 off, 1 on), `jit` (legacy field), `watch_ms` (0 off)."
+++

On the `luna.script` singleton. The host reads `trust` when a script module is added.
Use 0 (the default) for the game's own scripts. Use 1 for a restricted native V8 module.
Its manifest sets `limits.timeout_ms` (30,000 by default) per V8 call and
`limits.memory_mb` (64 MiB by default) for its heap. The host also budgets 1 MiB of
Registry names and removes the `modules` and `io_write` grants. Grants apply only
to sandboxed modules. Reaching a limit
faults the module with `LIMIT`. The web backend accepts trusted modules.

Setting `eval` to 1 enables `script.eval` with full host access and lets restricted
native modules use function constructors to compile strings. The default is 0. On
the web, debug eval runs synchronously in a browser script realm.

On the `luna.script` singleton, the blob `luna-script::scripts` is a JSON object by script module name with each module's entry file, backend, trust and last error, which `script.list` shows. The blob `luna-script::libraries`, written by `luna_script::add_library` before a module loads, gives its compiled library as `{"file": path}` or `{"linked": n}` by module name.

Existing projects may still set `jit`. The field is retained in the component layout and its value does not change how scripts run.

`watch_ms` is how often, in milliseconds, the system `luna.script.watch` looks at the size and modification time of the files of each trusted script module loaded from a directory; 0, the default, turns it off, and it runs natively only. A module whose files changed, and are the same at the next look (so a file still being written is not loaded), reloads at that frame's invoke boundary, as `module.reload` reloads it. A linked Rust library whose fingerprint no longer matches falls back to the script backend. A save whose source does not read (a syntax error, an import the manifest does not allow) leaves the module running, and `script.list` shows the error until the next save.
