+++
id = "luna_events_read2"
summary = "As `luna_events_read`, with a `LunaEventHeader2` before each event, which also carries the fixed step it was sent in and whether it was sent while resimulating."
+++

## Params

- `app`: The App.
- `channel`: The channel id.
- `cursor`: The read position; moved past the events read.
- `out`: Receives the result.
- `out_count`: Receives the count.
