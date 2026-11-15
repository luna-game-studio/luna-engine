+++
id = "spawn"
summary = "Deferred spawn; `data` holds the components' bytes back to back in `ids` order."
+++

## Params

- `run`: The handle of the call in progress (`run_chunk`, `invoke` or an API call).
- `ids`: Component ids.
- `data`: The bytes.
- `count`: How many items the arrays hold.
