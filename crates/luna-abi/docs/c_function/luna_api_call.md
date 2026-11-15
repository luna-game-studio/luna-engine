+++
id = "luna_api_call"
summary = "Calls entry `entry` of the API table named `api` (`api_len` bytes of UTF-8), served by its enabled provider with the whole Registry."
+++

Calls entry `entry` of the API table named `api` (`api_len` bytes of UTF-8), served by its enabled provider with the whole Registry. `input_len` must be the entry's input size and `output_cap` at least its output size (`LUNA_ERR_INVALID`); the output goes to the first bytes of `output`. `LUNA_ERR_NOT_FOUND` if no module provides the table or it has no such entry; otherwise the provider's status.

## Params

- `app`: The App.
- `api`: The API table's name, UTF-8 (`luna.physics.query.v1`).
- `api_len`: Length of `api` in bytes.
- `entry`: The entry's index in the table.
- `input`: The entry's input bytes.
- `input_len`: Length of `input`: exactly the entry's input size.
- `output`: Where the entry's output is written.
- `output_cap`: Capacity of `output`: at least the entry's output size.
