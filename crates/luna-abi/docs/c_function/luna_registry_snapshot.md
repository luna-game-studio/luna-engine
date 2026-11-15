+++
id = "luna_registry_snapshot"
summary = "Saves the Registry into `out` (release it with `luna_buf_free`)."
+++

Saves the Registry into `out` (release it with `luna_buf_free`): descriptors, symbols, singletons, entity ids, components not flagged transient, blobs and, with `channels`, the events channels keep.

## Params

- `app`: The App.
- `channels`: Also save the events channels keep.
- `out`: Receives the result.
