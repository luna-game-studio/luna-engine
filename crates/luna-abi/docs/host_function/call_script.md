+++
id = "call_script"
summary = "Calls an interpreted function of the script module from its compiled code, nested in this call."
+++

Calls the interpreted function `function` of the library's description with `args` encoded by its signature, nested in this call: it runs with this call's scope. Returns the length of its encoded result, copied to `out` if it fits in `out_cap`, or the status it failed with. `NOT_FOUND` for a call that runs no compiled script code, such as a native hot module's.

## Params

- `run`: The handle of the call in progress (`run_chunk`, `invoke` or an API call).
- `function`: The function's id in the library's description.
- `args`: The arguments, encoded by the function's signature.
- `args_len`: Length in bytes of the preceding pointer's data.
- `out`: Where the encoded result is copied.
- `out_cap`: Capacity of `out`.
