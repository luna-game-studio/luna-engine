+++
id = "use_api"
summary = "A handle to the enabled provider of API table `name` at `minor` or later, for `api_call`."
+++

A handle to the enabled provider of API table `name` at `minor` or later, for `api_call`; the provider becomes a dependency, so the module is suspended while it is disabled. `NOT_FOUND` if no enabled module provides it.

## Params

- `ctx`: The load context handle passed to `luna_module_load`.
- `name`: UTF-8 name.
- `len`: Length in bytes of the preceding pointer's data.
- `minor`: The minor version needed at least.
- `out_api`: Receives the API handle.
