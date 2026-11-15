+++
id = "find_singleton"
summary = "The singleton entity named `name`; `NOT_FOUND` if there is none (never creates one)."
+++

## Params

- `run`: The handle of the call in progress (`run_chunk`, `invoke` or an API call).
- `name`: UTF-8 name.
- `len`: Length in bytes of the preceding pointer's data.
- `out_entity`: Receives the entity id.
