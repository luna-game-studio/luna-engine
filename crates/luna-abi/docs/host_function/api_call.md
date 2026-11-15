+++
id = "api_call"
summary = "Calls entry `entry` of the API table behind handle `api`."
+++

Calls entry `entry` of the API table behind handle `api`: `input_len` must be the entry's input size and `output_cap` at least its output size, else `INVALID`; the output is written to the first bytes of `output`. Inside `run_chunk` only `chunk` and `any` entries (an `exclusive` entry is `WRONG_PHASE`); in `invoke` any entry. Returns the provider's status; `NOT_FOUND` for an unknown handle or entry.

## Params

- `run`: The handle of the call in progress (`run_chunk`, `invoke` or an API call).
- `api`: The API handle `use_api` returned.
- `entry`: The entry's index in the table.
- `input`: The entry's input bytes.
- `input_len`: Length of `input`: exactly the entry's input size.
- `output`: Where the entry's output is written.
- `output_cap`: Capacity of `output`: at least the entry's output size.
