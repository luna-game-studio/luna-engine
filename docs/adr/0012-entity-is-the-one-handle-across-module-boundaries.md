# `Entity` is the one handle across module boundaries

Anything referenced across a module boundary (in a component, blob, event record, API argument, capability JSON or C call) is an `Entity`. Shared resources are entities, extending ADR 0006 from UI to meshes, materials, textures, render targets, GPU buffers and passes, physics shapes and group filters, fonts, assets and definitions. Subsystem ids (`BodyId`, RHI handles, render-graph ids, glyph slots, `FontId`) stay inside their module's cache. Entity generations are capped at 21 bits and a slot is retired after that, so `Entity::to_bits()` stays below 2^53 and every JSON reader gets it exactly. We chose this because the audit found five handle shapes plus "+1" encodings in C, and bare `u32` indices that nothing ever frees.

## Considered options

- **Typed generational handles per subsystem in components** (`MeshHandle(u64)`): rejected. A handle in a POD component has no owner to free it and needs its own reflection, C and JSON story, the reason ADR 0006 chose entities.
- **Entity ids as strings in JSON**: rejected. It breaks every existing capability; capping the generation costs one retired slot per two million reuses.

## Consequences

- Despawning a shared resource's entity frees it; references fall back as each owner documents.
- Identity that must survive across files and sessions is a GUID component, resolved to entities at load.
