+++
id = "query"
summary = "Runs the query `{terms, with, without}` now and calls `luna_module_run_chunk(system, ..)` for each matching chunk, one after another."
+++

## Params

- `run`: The handle of the call in progress (`run_chunk`, `invoke` or an API call).
- `json`: JSON text.
- `len`: Length in bytes of the preceding pointer's data.
- `system`: The module's own system number, passed back to `luna_module_run_chunk`.
