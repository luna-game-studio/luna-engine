+++
id = "luna_capability_invoke"
summary = "Runs a capability with JSON arguments (empty means `{}`) and writes its JSON result to `out`."
+++

## Params

- `app`: The App.
- `id`: The id.
- `id_len`: Length of `id` in bytes.
- `args`: Arguments JSON; empty means `{}`.
- `args_len`: Length of `args` in bytes.
- `out`: Receives the result.
