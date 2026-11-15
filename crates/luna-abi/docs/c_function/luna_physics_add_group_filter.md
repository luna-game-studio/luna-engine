+++
id = "luna_physics_add_group_filter"
summary = "Registers a collision group filter of `sub_groups` sub groups that all collide except the `pair_count` pairs at `disabled_pairs`."
+++

Registers a collision group filter of `sub_groups` sub groups that all collide except the `pair_count` pairs at `disabled_pairs` (2 indices each) and writes its handle; pass the handle plus one as `LunaPhysicsBodyDesc::group_filter`.

## Params

- `app`: The App.
- `sub_groups`: How many sub groups the filter has.
- `disabled_pairs`: The pairs of sub group indices that do not collide, 2 indices per pair.
- `pair_count`: How many pairs `disabled_pairs` holds.
- `out_handle`: Receives the handle.
