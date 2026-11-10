# Simulation runs in a fixed step, and the Registry snapshot is the one save primitive

Gameplay simulation and physics run in the `Fixed` stage, read time only from `FixedTime`, randomness only from generators stored in the Registry, and input only from a per-step snapshot with press counters. Side effects that must not repeat are intents sent to presentation channels. Entity ids from parallel commands are provisional and resolved in chunk order, so spawns are deterministic for any thread count. One binary Registry snapshot, generated from descriptors, serves save games, rollback, replay, scenes and reload safety, restoring exactly (same ids) or remapped (new ids). Each module declares its determinism class (`none`, `threads`, `platform`). We chose this because every rollback system studied re-runs a fixed step from saved state and demands these rules, retrofitting them later produces special-case frameworks, and a POD Registry can be snapshotted generically where other engines need per-type save code.

## Considered options

- **Per-module save hooks**: rejected. Each module would invent a format (physics already had a Rust-only one), and C, scripts and agents could not read them.
- **Simulation in the variable frame step**: rejected. Neither rollback nor determinism across machines survives a variable `dt`.
- **Entity ids handed out by thread timing** (today): rejected. Replays and rollback that store ids would diverge.

## Consequences

- Networking is not built, but simulation code written now already follows its rules.
- Components carry `transient` and `rollback` flags; snapshots and rollback histories read them.
