+++
id = "luna_physics_set_layers"
summary = "Replaces the object layers and which layer pairs collide from JSON: `layers`, `collide`, `enable` and `disable`; absent fields keep their value."
+++

Replaces the object layers and which layer pairs collide from JSON: `layers` (`[{broad_phase, static_only}]`, layer i is entry i), `collide` (every colliding `[layer, layer]` pair), `enable` and `disable` (one pair each); absent fields keep their value. The world is rebuilt with every body kept.

## Params

- `app`: The App.
- `layers`: The JSON object of layers and pairs.
- `layers_len`: Length of `layers` in bytes.
