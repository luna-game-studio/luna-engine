+++
id = "luna_physics_raycast"
summary = "Casts a ray from `origin` along `direction` (3 floats each; the length of `direction` does not matter) up to `max_distance` and writes the first hit to `out`."
+++

## Params

- `app`: The App.
- `origin`: Where the ray starts: 3 floats, world space (m).
- `direction`: The ray's direction: 3 floats, not all zero.
- `max_distance`: How far the ray reaches (m), at least 0.
- `out`: Receives the result.
