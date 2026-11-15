+++
id = "luna_physics_character_move"
summary = "Sets the character's desired horizontal `velocity` (3 floats, m/s) and a `jump` speed (m/s, 0 for none, applied once when on the ground)."
+++

Sets the character's desired horizontal `velocity` (3 floats, m/s) and a `jump` speed (m/s, 0 for none, applied once when on the ground), used from the next update on.

## Params

- `app`: The App.
- `entity`: The entity id.
- `velocity`: The desired horizontal velocity: 3 floats (m/s).
- `jump`: The jump speed (m/s); 0 for none.
