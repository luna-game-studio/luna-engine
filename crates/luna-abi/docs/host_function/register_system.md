+++
id = "register_system"
summary = "Registers a system from its `SystemDesc` JSON during load; its chunks come back through `luna_module_run_chunk`."
+++

## Params

- `ctx`: The load context handle passed to `luna_module_load`.
- `json`: JSON text.
- `len`: Length in bytes of the preceding pointer's data.
- `system`: The module's own system number, passed back to `luna_module_run_chunk`.
