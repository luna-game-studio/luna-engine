+++
id = "luna_physics_add_group_filter"
summary = "Registers a collision group filter of `sub_groups` sub groups that all collide except the `pair_count` pairs at `disabled_pairs`."
+++

Registers a collision group filter of `sub_groups` sub groups that all collide except the `pair_count` pairs at `disabled_pairs` (2 indices each) and writes its handle; pass the handle plus one as `LunaPhysicsBodyDesc::group_filter`.

## Params

- `app`: The App.
- `sub_groups`: The `sub_groups` argument.
- `disabled_pairs`: The `disabled_pairs` argument.
- `pair_count`: The `pair_count` argument.
- `out_handle`: Receives the handle.
