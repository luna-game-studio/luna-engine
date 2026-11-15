+++
id = "luna_physics_soft_vertices"
summary = "Copies up to `capacity` world space vertex positions (3 floats each) of a soft body into `out_xyz` and writes the vertex count to `out_count`."
+++

Copies up to `capacity` world space vertex positions (3 floats each) of a soft body into `out_xyz` and writes the vertex count to `out_count`; call with `capacity` 0 to size the array.

## Params

- `app`: The App.
- `entity`: The entity id.
- `out_xyz`: Receives x, y, z per vertex.
- `capacity`: Events the channel keeps.
- `out_count`: Receives the count.
