+++
id = "cells"
summary = "The cell block of the script module whose compiled code this call runs."
+++

The cell block of the script module whose compiled code this call runs, valid until the call returns; a reload makes a new one. `NOT_FOUND` for a call that runs no compiled script code, such as a native hot module's.

## Params

- `run`: The handle of the call in progress (`run_chunk`, `invoke` or an API call).
- `out_ptr`: Receives the block's address.
