+++
id = "luna_entity_spawn"
summary = "Spawns an entity with `count` components; `data` holds their bytes back to back in `ids` order, each exactly the component's size."
+++

## Params

- `app`: The App.
- `ids`: Component ids.
- `count`: How many items the arrays hold.
- `data`: The bytes.
- `data_len`: Length of `data` in bytes.
- `out_entity`: Receives the entity id.
