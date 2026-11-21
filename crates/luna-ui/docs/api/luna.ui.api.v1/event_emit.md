+++
id = "luna.ui.api.v1.event_emit"
summary = "Appends an event to the UI event channel and returns its sequence number."
+++

Supply the event's kind symbol, cause and source. The item, other entity, numeric arguments and payload are optional. To copy payload bytes, pass the blob id in `payload_blob` and its entity in `payload_node`. The UI fills `seq` and `frame` when the event is appended. The payload can hold up to 1 MiB. A missing source or payload blob returns `NOT_FOUND`. An unknown kind symbol or oversized payload returns `INVALID`.
