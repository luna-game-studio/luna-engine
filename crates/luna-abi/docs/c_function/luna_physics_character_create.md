+++
id = "luna_physics_character_create"
summary = "Spawns a character from JSON settings (empty for a virtual capsule character at the origin) and writes its entity."
+++

Spawns a character from JSON settings (empty for a virtual capsule character at the origin): `kind` (`virtual` or `rigid`), `shape`, `position`, `rotation`, `layer`, `max_slope_angle`, `mass`, `max_strength`, `friction`, `inner_body`, `stick_to_floor`, `step_up`; writes its entity.

## Params

- `app`: The App.
- `settings`: Settings JSON.
- `settings_len`: Length of `settings` in bytes.
- `out_entity`: Receives the entity id.
