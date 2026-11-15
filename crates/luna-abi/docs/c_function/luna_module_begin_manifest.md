+++
id = "luna_module_begin_manifest"
summary = "Opens the C module the manifest JSON describes, creating and enabling it if it does not exist."
+++

Opens the C module the manifest JSON describes, creating and enabling it if it does not exist: the manifest is a hot module's `<stem>.luna` manifest in JSON (`name`, `version`, `requires` as `[{name, version}]`, `provides`, `uses`, `contract`, `grants`, ...; unknown keys are invalid) and is resolved like any other module's, so a missing required module fails. A module created earlier is reopened and keeps its first manifest. Otherwise as `luna_module_begin`.

## Params

- `app`: The App.
- `manifest`: The `manifest` argument.
- `manifest_len`: The `manifest_len` argument.
