+++
id = "luna_physics_soft_create"
summary = "Spawns a soft body with the settings of `physics.soft.create` (JSON with a `preset`: cloth, rope, sphere, cube or mesh) and writes its entity."
+++

## Params

- `app`: The App.
- `settings`: Settings JSON, the object of the matching capability.
- `settings_len`: Length of `settings` in bytes.
- `out_entity`: Receives the entity id.
