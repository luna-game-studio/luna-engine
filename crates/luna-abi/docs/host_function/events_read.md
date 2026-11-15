+++
id = "events_read"
summary = "Packs the events from sequence number `since` on (from the oldest kept event if older ones were dropped) and returns the packed size."
+++

Packs the events from sequence number `since` on (from the oldest kept event if older ones were dropped) and returns the packed size. Copies them to `dst` and writes the next unread sequence number to `out_next` only if the packed size fits in `cap`.

## Params

- `run`: The handle of the call in progress (`run_chunk`, `invoke` or an API call).
- `channel`: The channel id.
- `since`: The first sequence number to read.
- `dst`: Where the bytes are copied.
- `cap`: Capacity of `dst` in bytes.
- `out_next`: Receives the next unread sequence number.
