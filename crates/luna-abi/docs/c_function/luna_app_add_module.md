+++
id = "luna_app_add_module"
summary = "Adds and enables a module linked into the library by its name, or enables it again if it was disabled: `luna.scene`, `luna.logic`, `luna.platform`."
+++

Adds and enables a module linked into the library by its name, or enables it again if it was disabled: `luna.scene`, `luna.logic`, `luna.platform`, `luna.physics` (adding `luna.scene` first), `luna.physics_hair`, `luna.ui`, `luna.script` (the script host, with `script.eval` off until `luna-script::ScriptSettings.eval` is 1) or `luna.agent_link` (default port), as their `luna_*_add_module` functions do. `LUNA_ERR_NOT_FOUND` for another name.

## Params

- `app`: The App.
- `name`: UTF-8 name.
- `name_len`: Length of `name` in bytes.
