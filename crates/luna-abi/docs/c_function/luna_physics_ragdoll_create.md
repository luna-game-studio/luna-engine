+++
id = "luna_physics_ragdoll_create"
summary = "Spawns a ragdoll with the settings of `physics.ragdoll.create` (JSON, empty for Jolt's human at the origin) and writes its root entity."
+++

## Params

- `app`: The App.
- `settings`: Settings JSON, the object of the matching capability.
- `settings_len`: Length of `settings` in bytes.
- `out_entity`: Receives the entity id.
