+++
id = "read_blob"
summary = "Returns the length of the entity's blob and copies it to `dst` if it fits in `cap`; `NOT_FOUND` if the entity holds no such blob."
+++

Returns the length of the entity's blob and copies it to `dst` if it fits in `cap`; `NOT_FOUND` if the entity holds no such blob. Inside `run_chunk` only a blob the system declares (`blob_reads` or `blob_writes`), else `DENIED`.

## Params

- `run`: The handle of the call in progress (`run_chunk`, `invoke` or an API call).
- `entity`: The entity id.
- `blob`: The blob id.
- `dst`: Where the bytes are copied.
- `cap`: Capacity of `dst` in bytes.
