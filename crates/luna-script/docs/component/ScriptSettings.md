+++
id = "luna-script::ScriptSettings"
summary = "How `luna.script` runs script modules: `trust` (0 trusted, 1 sandboxed), `eval` (0 off, 1 on), `jit` (0 by build, 1 on, 2 off), `watch_ms` (0 off)."
+++

On the `luna.script` singleton. `trust` is read when a script module is added: 0 runs it without limits, as a game's own scripts; 1 sandboxes it, so its manifest's `limits` apply (`fuel_per_frame` interpreter checkpoints per frame and per capability call, `memory_mb` of heap, a 512 KiB stack) and it gets neither the `modules` nor the `io_write` grant. Running out of any limit faults the module with `LIMIT`.

`jit` is read when a script module loads and says whether trusted script modules use the typed tier, which compiles the functions `luna-tsc` types completely in memory at load: 0 lets the build decide (builds with debug assertions use it), 1 turns it on, 2 off. Only a build with `luna-script`'s feature `jit` has the typed tier (the `luna` crate turns the feature on); a sandboxed module and `script.eval` never use it. A module that uses it computes `Math` functions with `luna.math` and `**` with `Math.pow` when it runs interpreted, as a module that ships compiled does, so its functions give the same bits before and after their code lands.

`watch_ms` is how often, in milliseconds, the system `luna.script.watch` looks at the size and modification time of the files of each trusted script module loaded from a directory; 0, the default, turns it off, and it runs natively only. A module with a changed file reloads at the frame's invoke boundary, as `module.reload` reloads it. With the typed tier, the functions the save did not edit keep their code. A save whose source does not read (a syntax error, an import the manifest does not allow) leaves the module running, and `script.list` shows the error until the next save.
