# The Registry describes physics; the module simulates in a side world

`luna-physics` keeps Jolt's data structures, algorithms and optimizations unchanged and stays free of the ECS. The Registry holds the complete description of the physics scene: bodies as POD components, shapes as entities holding the binary shape blob, joints as one POD component per kind, characters, vehicles, soft bodies, ragdolls and grooms as components and blobs, the layer table on the `luna.physics` singleton. The module's `PhysicsWorld` is its cache of that description plus the simulation state, rebuilt cold from the Registry or restored exactly from a state blob. Sync-in reads change logs, sync-out walks the active bodies, and contacts and triggers are records in two channels, opt-in per body and sorted after each fixed step. We chose this because every engine surveyed keeps hot body state in a dense side array, including avian which set out not to; because the measured cost was the way the sync visits every body (14.6 ms per frame at 100k sleeping bodies), not the side world; and because only a Registry that describes everything lets C, hot modules, scripts, agents and snapshots create and rebuild physics.

## Considered options

- **Body state in ECS columns** (avian's starting point): rejected. Jolt's slot indices, island-disjoint writes, hot/cold split and determinism would all depend on archetype moves, and a gather per step would cost what a good sync costs.
- **Rebuild the physics world from the ECS every step** (Unity Physics): rejected. It loses the contact cache, warm starting and sleeping that R9.1 requires.
- **Constraints as ECS relationships**: rejected. Entity fields suffice; the reverse lookup belongs to the side world.

## Consequences

- About a dozen joint components and the object settings get descriptors; large settings are large components or blobs.
- Creation settings exist twice (components and bodies), a few hundred bytes per body.
- More changes per frame than a change log keeps fall back to one full pass.
