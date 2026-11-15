+++
id = "mark_changed"
summary = "Inside `run_chunk`: marks `row` of the chunk written in every `write_marked` term of the system's query."
+++

Inside `run_chunk`: marks `row` of the chunk written in every `write_marked` term of the system's query; only marked rows get a new changed tick and a change-log entry. `INVALID` for a row outside the chunk; does nothing for a query without `write_marked` terms.

## Params

- `run`: The handle of the call in progress (`run_chunk`, `invoke` or an API call).
- `row`: The row of the chunk.
