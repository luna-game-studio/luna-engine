+++
id = "luna_physics_hair_create"
summary = "Grows hair from JSON settings and writes the entity, which holds `PhysicsHair`."
+++

Grows hair from JSON settings (`entity` to grow on, or `position` of a new head; `strands`, `segments`, `length`, `radius`) and writes the entity, which holds `PhysicsHair`.

## Params

- `app`: The App.
- `settings`: Settings JSON.
- `settings_len`: Length of `settings` in bytes.
- `out_entity`: Receives the entity id.
