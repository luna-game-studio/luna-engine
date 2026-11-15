+++
id = "events_send"
summary = "Records sending an event on a channel; the events of one system land in chunk order."
+++

## Params

- `run`: The handle of the call in progress (`run_chunk`, `invoke` or an API call).
- `channel`: The channel id.
- `record`: The event record's bytes.
- `record_len`: Length of `record` in bytes.
- `payload`: The event payload's bytes.
- `payload_len`: Length of `payload` in bytes.
