+++
id = "luna_events_register"
summary = "Registers an event channel from a JSON descriptor `{record: <component descriptor as in luna_component_register>, capacity, payload_bytes}`."
+++

Registers an event channel from a JSON descriptor `{record: <component descriptor as in luna_component_register>, capacity, payload_bytes}`: it keeps the newest `capacity` events whose payloads total at most `payload_bytes`. The same record layout returns the existing id.

## Params

- `app`: The App.
- `json`: JSON text.
- `len`: Length in bytes of the preceding pointer's data.
- `out_id`: Receives the id.
