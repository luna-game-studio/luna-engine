+++
id = "symbol_name"
summary = "Returns the length of the symbol's name and copies it to `dst` if it fits in `cap`; `NOT_FOUND` for an unknown id."
+++

## Params

- `run`: The handle of the call in progress (`run_chunk`, `invoke` or an API call).
- `symbol`: The symbol id.
- `dst`: Where the bytes are copied.
- `cap`: Capacity of `dst` in bytes.
