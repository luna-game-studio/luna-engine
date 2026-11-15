+++
id = "luna_commands_spawn"
summary = "Records spawning an entity with `count` components (bytes back to back in `ids` order, as in `luna_entity_spawn`)."
+++

Records spawning an entity with `count` components (bytes back to back in `ids` order, as in `luna_entity_spawn`). The id written to `out_entity` can be used by other commands right away. In a parallel system it is provisional: valid in this chunk's commands, including entity fields of the components they insert, and replaced by the real id when they are applied.

## Params

- `commands`: The deferred commands of the chunk.
- `ids`: Component ids.
- `count`: How many items the arrays hold.
- `data`: The bytes.
- `data_len`: Length of `data` in bytes.
- `out_entity`: Receives the entity id.
