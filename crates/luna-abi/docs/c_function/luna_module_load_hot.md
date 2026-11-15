+++
id = "luna_module_load_hot"
summary = "Loads a hot module from a native shared library, enables it and writes its name to `out_name`."
+++

Loads a hot module from a native shared library, enables it and writes its name to `out_name`. Registry data registered by an earlier load of the same module is reused.

## Params

- `app`: The App.
- `path`: UTF-8 path.
- `path_len`: Length of `path` in bytes.
- `out_name`: Receives the name.
