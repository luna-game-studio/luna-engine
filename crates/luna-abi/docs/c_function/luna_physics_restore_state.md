+++
id = "luna_physics_restore_state"
summary = "Rolls the simulation back to a state from `luna_physics_save_state` and moves the entities with it."
+++

Rolls the simulation back to a state from `luna_physics_save_state` and moves the entities with it; each saved hair continues from its state (hair saved for an entity that has no such hair now does once it has again; other hair keeps running). `LUNA_ERR_INVALID` when the data is cut off or a saved body was removed since.

## Params

- `app`: The App.
- `data`: The bytes.
- `len`: Length in bytes of the preceding pointer's data.
