+++
id = "register_channel"
summary = "Registers the event channel `json` describes and writes its id to `out_id`."
+++

Registers the event channel `json` describes, `{record: <layout descriptor>, capacity, payload_bytes}` (`capacity` events kept, payloads of at most `payload_bytes` bytes), and writes its id to `out_id`. The channel is named by its record; registering the same record layout again returns the existing channel.

## Params

- `ctx`: The load context handle passed to `luna_module_load`.
- `json`: JSON text.
- `len`: Length in bytes of the preceding pointer's data.
- `out_id`: Receives the id.
