+++
id = "luna_physics_shape_cast"
summary = "Sweeps the shape of `cast` along its direction and writes the first body it touches to `out`."
+++

Sweeps the shape of `cast` along its direction and writes the first body it touches to `out`. `LUNA_ERR_INVALID` for a bad shape or a zero or non-finite sweep.

## Params

- `app`: The App.
- `cast`: The shape (`shape`, `size`), where it starts (`position`, `rotation`) and the sweep (`direction`, in meters).
- `out`: Receives the result.
