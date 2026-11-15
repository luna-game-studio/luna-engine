+++
id = "luna_events_send"
summary = "Appends an event: `record_len` must be the record's size; the payload may be empty."
+++

Appends an event: `record_len` must be the record's size; the payload may be empty. Writes its sequence number to `out_seq` unless it is null. The oldest events beyond the channel's bounds are dropped.

## Params

- `app`: The App.
- `channel`: The channel id.
- `record`: The event record's bytes.
- `record_len`: Length of `record` in bytes.
- `payload`: The event payload's bytes.
- `payload_len`: Length of `payload` in bytes.
- `out_seq`: Receives the event's sequence number.
