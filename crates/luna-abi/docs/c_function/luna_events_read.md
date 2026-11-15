+++
id = "luna_events_read"
summary = "Reads the events from sequence number `*cursor` on into `out`, each a `LunaEventHeader` followed by its record and payload."
+++

Reads the events from sequence number `*cursor` on into `out`, each a `LunaEventHeader` followed by its record and payload, and their number into `out_count`; moves `*cursor` past them. If the channel dropped events the cursor had not read, reading starts at the oldest event kept: the first event's `seq` minus the old cursor is the number lost.

## Params

- `app`: The App.
- `channel`: The channel id.
- `cursor`: The read position; moved past the events read.
- `out`: Receives the result.
- `out_count`: Receives the count.
