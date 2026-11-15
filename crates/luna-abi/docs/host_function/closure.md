+++
id = "closure"
summary = "The capture record of the compiled script callback this call runs."
+++

The capture record of the compiled script callback this call runs: the values it captured, encoded by type once when the callback was registered, valid until the call returns. `NOT_FOUND` for a call that runs no compiled script callback, such as a native hot module's.

## Params

- `run`: The handle of the call in progress (`run_chunk`, `invoke` or an API call).
- `out_ptr`: Receives the record's address.
- `out_len`: Receives the record's length in bytes.
