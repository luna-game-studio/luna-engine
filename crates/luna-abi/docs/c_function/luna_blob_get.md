+++
id = "luna_blob_get"
summary = "Points `out_ptr` at the bytes of the entity's blob (`out_len` is their length)."
+++

Points `out_ptr` at the bytes of the entity's blob (`out_len` is their length). Fails with `LUNA_ERR_NOT_FOUND` if the entity holds no such blob. The pointer stays valid until the blob is set again or the entity is despawned.

## Params

- `app`: The App.
- `entity`: The entity id.
- `blob`: The blob id.
- `out_ptr`: Receives a pointer valid until the data changes.
- `out_len`: Receives the length in bytes.
