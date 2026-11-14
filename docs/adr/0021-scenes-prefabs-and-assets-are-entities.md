# Scenes, prefabs and assets are entities

A scene is entities with components, blobs and hierarchy, authored as JSON (names, field values, scene-local ids, asset GUIDs) and loaded through the binary snapshot form. A prefab is a scene whose root carries the core `Prefab` tag; prefab entities stay in the Registry, skipped by queries that do not name the tag, and instantiation copies rows and blobs and remaps entity fields inside the subtree. An asset is an entity holding its imported form in blobs plus an `Asset` component with its GUID and importer version; importers are API entries registered by file extension and version, run through one capability by builds, tools and agents alike. We chose this because luna had no scenes, prefabs or asset handles (meshes were `include_bytes!` and `u32` indices), the descriptors already know which fields are entities, so copy-and-remap needs no per-type code, and entities give assets an owner, reflection and change logs for free.

## Considered options

- **Prefabs with runtime-inherited components** (Flecs `IsA` with `Inherit`): rejected. Reads through an indirection break POD row access and complicate reload.
- **Asset handles outside the Registry in an asset registry** (Bevy `Handle<T>`): rejected with ADR 0012.
- **Scenes as lists of capability calls** (today's demo script): rejected. Not loadable without running code, not diffable as data.

## Consequences

- Edits to a prefab do not propagate to existing instances; variants are flattened at load.
- Entity ids are not stable across sessions; GUIDs are.

## Status

Amended by ADR 0041 (2026-11-14): an imported asset holds its imported form in blobs while it is resident. One that nothing uses becomes a stub after an idle time or under a RAM budget: its entities stay, its payload blobs go, and a reload writes them back into the same entities.
