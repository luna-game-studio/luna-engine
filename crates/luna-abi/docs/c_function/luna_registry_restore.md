+++
id = "luna_registry_restore"
summary = "Restores a snapshot made by `luna_registry_snapshot`."
+++

Restores a snapshot made by `luna_registry_snapshot`. Without `remap` the Registry's entities, blobs, symbols and singletons are replaced and entity ids are kept; with `remap` the snapshot's entities are added as new entities and their entity fields rewritten. `LUNA_ERR_INVALID` for bytes that are not a snapshot; nothing changes then.

## Params

- `app`: The App.
- `data`: The bytes.
- `len`: Length in bytes of the preceding pointer's data.
- `remap`: Add the snapshot's entities as new ones instead of replacing the Registry.
