# Replay is a future game module on one World

luna keeps one World per App. Replay is not built. When a game needs it, replay will be one module, and other modules will not know about it. That covers watching a recording, rewinding, and a kill cam from another player's view while the live game goes on. The replay module will build on generic engine guarantees, and any engine work it needs will be generic capabilities that other features use too, never replay-specific hooks in other modules.

The guarantees that must keep holding:

1. **Complete state in the World.**
   - Every observable piece of state is reflected World data. Module caches can be rebuilt from it (ADR 0011), and exact caches travel as state blobs (paradigm §13.2).
   - So a snapshot, plus the recorded changes after it, can rebuild any step.
2. **Readable changes.**
   - A module can follow per-component and per-blob change logs with its own cursor (`World::track_changes`, `read_changes`), and read channel records with their step header.
   - That is enough to record the state changes of each fixed step.
3. **Restore and pause.**
   - `World::restore` (exact, same ids) and `load_remapped` exist, and so do the `ecs.snapshot.*` capabilities and `FixedTime.paused`.
   - Rewind is a restore. Watching a recording is a paused simulation fed recorded state.
4. **The simulation rules of paradigm §13.3 and §13.4:**
   - fixed step;
   - `StepInput` as data;
   - seeded `Rng`;
   - spawns through commands;
   - presentation side effects as intents that carry their step.

   These keep input-driven re-simulation possible.
5. **Every player's view is data.**
   - A camera, an aim and a held item are components, not renderer or input-side state.
   - So a recording can be shown from any entity's point of view, as a kill cam from the killer's eyes needs.
6. **Recordings are bytes.**
   - Snapshots and recorded changes are plain bytes in a stable format.
   - So a server can later send a recording to a client.

The engine capabilities a replay module will need and that do not exist yet, all of them generic:

- **Renderer: draw lists and offscreen views.** These draw meshes and materials that no `MeshInstance` entity backs, from a given camera into a `GpuTexture`. `DebugBatch` draws already work this way. Thumbnails, previews and character screens need them too.
- **Renderer: visibility layers per camera.** First-person view models and bodies need these anyway.
- **A readable journal of each step's applied commands**, only if change logs and snapshots prove too coarse.
- **Separate id allocation for presentation and simulation spawns.** The #208 prototype showed that a presentation spawn shifts later simulation ids, so a re-simulation of the simulation alone diverges. State playback is not affected.

We chose this because:

- Replay is game work. It decides what to record, how a player's first-person view looks, and when a kill cam starts. The human asked for room for it, not for it ("我现在不希望你做回放模块了，我只希望你能为未来能实现这些东西留出余地").
- Every multi-World model studied cost more than the replay needs:
  - **peer Worlds** (#207) need 2,119 call sites, ABI 3 and ten slices;
  - **child Apps** (#208) need per-World renderer scene caches and copied assets;
  - **realms** need about 400 module changes and break deterministic re-simulation by sharing the allocator.

  The one case that needs two states at once is a kill cam during live play. Playing recorded state into draw lists covers it, without a second simulation.

## Considered options

- **Several Worlds per App** (peer Worlds, sub-Worlds in one App, child Apps, realms): rejected for now; see `docs/research/multi-world.md` and `docs/research/multi-world-models.md`. Nothing here rules out child Apps later.
- **A `Replay` tag known to physics, the renderer and other modules:** rejected. Replay must be one module.
- **Video capture of the screen:** rejected as the base of replay. It shows one fixed view, so it cannot show the killer's view, and it cannot rewind the game.

## Consequences

- No new API assumes it is the only consumer of change logs or channels. Each consumer keeps its own cursor.
- New gameplay state goes into the World, never into module globals or the renderer, or replay cannot see it.
- The renderer capabilities above become tickets when a feature needs them, not before.
