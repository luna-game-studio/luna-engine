+++
id = "provide_api"
summary = "Provides the API table described by `json` (`{api: {name, minor}, functions: [...]}`)."
+++

Provides the API table described by `json` (`{api: {name, minor}, functions: [{name, since, thread, status, deprecated, input, output}]}`, `status` and `deprecated` optional, `input` and `output` layout descriptors; an entry's index is its id, which the description does not carry); the host calls `luna_module_api_call(api, entry, ..)` for its entries. `luna_abi::api!` writes the description from the module's declaration. `INVALID` for a bad description, one with a key it does not know (`doc`, `id`) included; `CONFLICT` if an enabled module already provides the name.

## Params

- `ctx`: The load context handle passed to `luna_module_load`.
- `json`: JSON text.
- `len`: Length in bytes of the preceding pointer's data.
- `api`: A number of the module's choosing, passed back as `api` to `luna_module_api_call` for this table's entries.
