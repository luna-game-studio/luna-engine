+++
id = "luna_commands_read_events"
summary = "Inside a declared C system's chunk callback: reads a channel listed in its `reads_events`, as `luna_events_read2`."
+++

As `luna_events_read2`, from the chunk callback of a system registered with `luna_system_register` that declares the channel in `reads_events`; `LUNA_ERR_DENIED` for other channels.

## Params

- `commands`: The deferred commands of the chunk.
- `channel`: The channel id.
- `cursor`: The read position; moved past the events read.
- `out`: Receives the result.
- `out_count`: Receives the count.
