+++
id = "luna_physics_create_body"
summary = "Spawns an entity with a rigid body and writes its id to `out_entity`."
+++

Spawns an entity with a rigid body and writes its id to `out_entity`. The next sync-in (the next fixed step, or a `luna_physics_*` call that reads the simulation) makes the body, so creating many bodies one call at a time costs one batch.

## Params

- `app`: The App.
- `desc`: The descriptor.
- `out_entity`: Receives the entity id.
