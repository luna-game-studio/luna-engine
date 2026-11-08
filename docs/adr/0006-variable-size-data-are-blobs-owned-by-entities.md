# Variable-size data are blobs owned by entities

Components must be POD, but UI needs strings, item arrays, documents, theme tables and draw lists. Such data is a **blob**: bytes an entity holds under a registered name (`luna_ui::text`), stored in `luna-ecs` beside the entity's components (not in table columns), freed when the entity is despawned, and recorded in the blob's change log like a component write. Shared resources (themes, style boxes, fonts, textures) are entities themselves and are referenced by `entity` fields. We chose this over the research note's handle-based blob store because a handle in a POD component can be copied, leaked or left dangling with no owner to free it, while an entity-owned blob has exactly one owner and reuses the existing change-log and despawn machinery.

## Consequences

- Setting a blob never moves its entity between tables.
- C (`luna_blob_*`), hot modules (`blob_*` host functions) and MCP (`ecs.get`) gain one generic access path that every module can use, not only UI.
- A blob cannot be shared by reference; data that many entities share lives on its own entity.

## Status

Extended by ADR 0012 from UI to every subsystem: meshes, materials, textures, physics shapes, fonts and assets are entities too.
