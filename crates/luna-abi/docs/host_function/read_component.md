+++
id = "read_component"
summary = "Copies a component of any entity to `dst` (`len` must be the component's size); `NOT_FOUND` if the entity lacks it."
+++

Copies a component of any entity to `dst` (`len` must be the component's size); `NOT_FOUND` if the entity lacks it. Inside `run_chunk` only a component the system reads (a read term, `reads` or `writes`, singleton components included) and its query does not write, else `DENIED`; in `invoke` any component.

## Params

- `run`: The handle of the call in progress (`run_chunk`, `invoke` or an API call).
- `entity`: The entity id.
- `component`: The component id.
- `dst`: Where the bytes are copied.
- `len`: Length in bytes of the preceding pointer's data.
