+++
id = "luna_platform_actions_set"
summary = "Adds, replaces or removes input actions from `json`, `{actions, set, reset}`: `actions` maps names to `{bindings, deadzone}` or null."
+++

Adds, replaces or removes input actions. `json` is `{actions, set, reset}`: `actions` maps names to `{bindings, deadzone}` (`deadzone` defaults to 0.2) or to null to remove the action; new actions join the action set `set` (default `gameplay`); `reset: true` first restores the built-in `ui` and `gameplay` sets.

## Params

- `app`: The App.
- `json`: JSON text.
- `len`: Length in bytes of the preceding pointer's data.
