+++
id = "spawn_entity"
summary = "Deferred spawn like `spawn` that gives the entity the spawn will have now."
+++

Deferred spawn like `spawn`: `data` holds `data_len` bytes, the components' bytes back to back in `ids` order; a length other than the sum of their sizes is `INVALID` and spawns nothing. The entity is reserved at once and written to `out_entity`, as a script's `commands.spawn` returns it; the components arrive when the call's commands apply.

## Params

- `run`: The handle of the call in progress (`run_chunk`, `invoke` or an API call).
- `ids`: Component ids.
- `count`: How many ids `ids` holds.
- `data`: The components' bytes.
- `data_len`: How many bytes `data` holds.
- `out_entity`: Receives the reserved entity.
