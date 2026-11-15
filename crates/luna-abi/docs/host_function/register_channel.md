+++
id = "register_channel"
summary = "`{record: <layout descriptor>, capacity, payload_bytes}`; registering the same record layout again returns the existing channel."
+++

## Params

- `ctx`: The load context handle passed to `luna_module_load`.
- `json`: JSON text.
- `len`: Length in bytes of the preceding pointer's data.
- `out_id`: Receives the id.
