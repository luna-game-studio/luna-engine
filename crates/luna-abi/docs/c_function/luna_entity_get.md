+++
id = "luna_entity_get"
summary = "Points `out_ptr` at the component's bytes (`out_len` is its size)."
+++

Points `out_ptr` at the component's bytes (`out_len` is its size). The pointer stays valid until the next structural change (spawn, despawn, insert, remove, update).

## Params

- `app`: The App.
- `entity`: The entity id.
- `component`: The component id.
- `out_ptr`: Receives a pointer valid until the data changes.
- `out_len`: Receives the length in bytes.
