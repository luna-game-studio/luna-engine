+++
id = "register_capability"
summary = "Registers a capability from its descriptor JSON during load; calls come back through `luna_module_invoke`."
+++

## Params

- `ctx`: The load context handle passed to `luna_module_load`.
- `json`: JSON text.
- `len`: Length in bytes of the preceding pointer's data.
- `capability`: The module's own capability number, passed back to `luna_module_invoke`.
