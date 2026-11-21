+++
id = "luna_module_begin_manifest"
summary = "Opens the C module the manifest JSON describes, creating and enabling it if it does not exist."
+++

Opens the C module the manifest JSON describes, creating and enabling it if it does not exist: the manifest is a hot module's `luna.module` in its JSON form, `{"module": {"name", "version", "provides": {"apis": {<table>: <minor>}}, "uses", "grants", ...}, "requires": {<module>: <version range>}}` (unknown keys are invalid), and is resolved like any other module's, so a missing required module fails. A module created earlier is reopened and keeps its first manifest. Otherwise as `luna_module_begin`.

## Params

- `app`: The App.
- `manifest`: The manifest as JSON.
- `manifest_len`: Length of `manifest` in bytes.
