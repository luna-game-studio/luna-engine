# The Registry holds only reflected data, and modules keep rebuildable caches

Everything in the Registry has a descriptor: components, singleton entities, blobs, event channels, symbols and the hierarchy. Global state is components on named singleton entities, one per module, so C, hot modules, scripts, agents and snapshots see it. The typed Rust resource map leaves the Registry. Private state a module needs for speed (the physics side world, GPU objects, layout caches) is a cache inside the module instance that the Registry can rebuild; a module that must resume exactly writes a state blob to its singleton on unload. This supersedes ADR 0001's "hot modules keep no state of their own": every module, of every build, may keep a cache and nothing else. We chose this because Rust-only resources (`Physics`, `Renderer`, `Input`, `Actions`, `UiNames`) cut C, hot modules and agents off from input, time, settings and physics, and made modules take resources out of the Registry and put them back every frame.

## Considered options

- **Descriptor-backed resources as a second storage beside entities**: rejected. Singleton entities get reflection, change logs, snapshots and the C and host access paths for free.
- **All module state in components, no caches**: rejected. Jolt's dense body array, GPU buffers and broadphase trees must stay out of archetype columns (`docs/research/physics-on-luna.md` §5.1).
- **Typed resources for Rust, mirrored for everyone else**: rejected. Two sources of truth, and the mirror is a per-frame copy.

## Consequences

- API calls and systems reach a module's cache through the host, without a Registry lookup or reboxing.
- A module's configuration is components on its singleton, followed through change logs.
- A save game includes module state blobs like any other Registry data.
