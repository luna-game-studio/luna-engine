+++
id = "provide_api"
summary = "Provides the API table described by `json` (`{api: {name, minor}, functions: [...]}`)."
+++

Provides the API table described by `json` (`{api: {name, minor}, functions: [{name, since, thread, input, output}]}`, `input` and `output` layout descriptors; an entry's index is its id); the host calls `luna_module_api_call(api, entry, ..)` for its entries. `INVALID` for a bad description, `CONFLICT` if an enabled module already provides the name.

## Params

- `ctx`: The load context handle passed to `luna_module_load`.
- `json`: JSON text.
- `len`: Length in bytes of the preceding pointer's data.
- `api`: A number of the module's choosing, passed back as `api` to `luna_module_api_call` for this table's entries.
