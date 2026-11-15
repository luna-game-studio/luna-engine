+++
id = "luna_commands_send_event"
summary = "Inside a declared C system's chunk callback: records sending an event on a channel listed in its `sends`."
+++

Records sending an event (as `luna_events_send`), from the chunk callback of a system registered with `luna_system_register` that declares the channel in `sends`; events sent by a chunk land in row order when the commands apply. `LUNA_ERR_DENIED` for other channels.

## Params

- `commands`: The deferred commands of the chunk.
- `channel`: The channel id.
- `record`: The event record's bytes.
- `record_len`: Length of `record` in bytes.
- `payload`: The event payload's bytes.
- `payload_len`: Length of `payload` in bytes.
