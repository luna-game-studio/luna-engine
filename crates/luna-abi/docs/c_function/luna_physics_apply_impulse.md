+++
id = "luna_physics_apply_impulse"
summary = "Applies an impulse (N·s) at the center of mass of a dynamic body and wakes it."
+++

Applies an impulse (N·s) at the center of mass of a dynamic body and wakes it. `LUNA_ERR_INVALID` for entities without a dynamic body.

## Params

- `app`: The App.
- `entity`: The entity id.
- `x`: The impulse along x (N·s).
- `y`: The impulse along y (N·s).
- `z`: The impulse along z (N·s).
