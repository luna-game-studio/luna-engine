+++
id = "luna_physics_shape_cast"
summary = "Sweeps the shape of `cast` along its direction and writes the first body it touches to `out`."
+++

Sweeps the shape of `cast` along its direction and writes the first body it touches to `out`. `LUNA_ERR_INVALID` for a bad shape or a zero or non-finite sweep.

## Params

- `app`: The App.
- `cast`: The `cast` argument.
- `out`: Receives the result.
