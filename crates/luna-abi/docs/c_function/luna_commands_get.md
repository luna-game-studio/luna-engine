+++
id = "luna_commands_get"
summary = "Inside a declared C system's chunk callback: points `out_ptr` at a component the system declared reading, of any entity."
+++

Points `out_ptr` at a component of any entity (`out_len` is its size), from the chunk callback of a system registered with `luna_system_register` that declares reading it (a read term, `reads` or `writes`) and whose query does not write it. The pointer stays valid during the callback. `LUNA_ERR_DENIED` for other components, `LUNA_ERR_NOT_FOUND` if the entity lacks it.

## Params

- `commands`: The deferred commands of the chunk.
- `entity`: The entity id.
- `component`: The component id.
- `out_ptr`: Receives a pointer valid until the data changes.
- `out_len`: Receives the length in bytes.
