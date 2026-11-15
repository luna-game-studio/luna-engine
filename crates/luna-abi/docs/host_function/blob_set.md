+++
id = "blob_set"
summary = "Sets blob `blob` of `entity` to the `len` bytes at `ptr`, replacing what it held; deferred like `insert`."
+++

## Params

- `run`: The handle of the call in progress (`run_chunk`, `invoke` or an API call).
- `entity`: The entity id.
- `blob`: The blob id.
- `ptr`: The bytes.
- `len`: Length in bytes of the preceding pointer's data.
