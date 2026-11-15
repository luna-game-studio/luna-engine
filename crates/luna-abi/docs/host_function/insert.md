+++
id = "insert"
summary = "Deferred insert of one component."
+++

## Params

- `run`: The handle of the call in progress (`run_chunk`, `invoke` or an API call).
- `entity`: The entity id.
- `component`: The component id.
- `ptr`: The bytes.
- `len`: Length in bytes of the preceding pointer's data.
