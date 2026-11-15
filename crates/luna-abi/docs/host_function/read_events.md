+++
id = "read_events"
summary = "Like `events_read`, with a 32-byte header per event: sequence number, fixed step, record and payload lengths, flags."
+++

Like `events_read`, with a 32-byte header per event: `seq: u64`, `step: u64` (the fixed step it was sent in), `record_len: u32`, `payload_len: u32`, `flags: u32` (bit 0: sent while resimulating), 4 zero bytes. Inside `run_chunk` only a channel the system declares in `reads_events`, else `DENIED`.

## Params

- `run`: The handle of the call in progress (`run_chunk`, `invoke` or an API call).
- `channel`: The channel id.
- `since`: The first sequence number to read.
- `dst`: Where the bytes are copied.
- `cap`: Capacity of `dst` in bytes.
- `out_next`: Receives the next unread sequence number.
