+++
id = "blob_id"
summary = "Registers a blob name, or finds it; also during load."
+++

## Params

- `run`: The handle of the call in progress (`run_chunk`, `invoke` or an API call).
- `name`: UTF-8 name.
- `len`: Length in bytes of the preceding pointer's data.
- `out_id`: Receives the id.
