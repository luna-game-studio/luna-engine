+++
id = "luna-script::ScriptSettings"
summary = "How `luna.script` runs script modules: `trust` 0 (trusted) or 1 (every script module sandboxed), `eval` 0 (off) or 1."
+++

On the `luna.script` singleton. `trust` is read when a script module is added: 0 runs it without limits, as a game's own scripts; 1 sandboxes it, so its manifest's `limits` apply (`fuel_per_frame` interpreter checkpoints per frame and per capability call, `memory_mb` of heap, a 512 KiB stack) and it gets neither the `modules` nor the `io_write` grant. Running out of any limit faults the module with `LIMIT`.
