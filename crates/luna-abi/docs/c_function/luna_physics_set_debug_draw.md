+++
id = "luna_physics_set_debug_draw"
summary = "Changes what physics debug drawing shows from a JSON object of the fields of `PhysicsDebugSettings`; fields left out keep their value."
+++

Changes what physics debug drawing shows from a JSON object of the fields of the `luna-physics-module::PhysicsDebugSettings` component on the `luna.physics` singleton (`{"enabled": true, "contacts": true}`; flags as booleans, `shape_color` and `soft_body_constraint_color` by name; fields left out keep their value). It draws into the renderer's debug overlay. `LUNA_ERR_INVALID` for unknown fields or wrong values, which change nothing.

## Params

- `app`: The App.
- `json`: JSON text.
- `len`: Length in bytes of the preceding pointer's data.
