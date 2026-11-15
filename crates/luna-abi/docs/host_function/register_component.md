+++
id = "register_component"
summary = "Registers a component from its layout descriptor `{name, size, align, fields: [{name, offset, kind, count, hint}]}` during load."
+++

## Params

- `ctx`: The load context handle passed to `luna_module_load`.
- `json`: JSON text.
- `len`: Length in bytes of the preceding pointer's data.
- `out_id`: Receives the id.
