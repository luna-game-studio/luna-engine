+++
id = "luna_physics_soft_pin"
summary = "Pins (`pinned` 1) or unpins (0) `count` vertices of a soft body and writes how many are pinned now to `out_pinned` (may be null)."
+++

## Params

- `app`: The App.
- `entity`: The entity id.
- `vertices`: Indices of the vertices to pin or unpin.
- `count`: How many items the arrays hold.
- `pinned`: 1 pins the vertices, 0 unpins them; any value but 0 pins.
- `out_pinned`: Receives how many of the body's vertices are pinned now; may be null.
