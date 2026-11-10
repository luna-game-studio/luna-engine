# Writes are marked, and caches sync from change logs and active lists

A write term stamps only rows that were written: Rust gets `Mut<T>`, which marks on first write; C, hot modules and scripts choose `write` (stamp every row handed out) or `write_marked` (stamp the rows they mark). The Registry takes one tick per system run, not one per write, and clamps old ticks. Change ticks answer "changed since my last run"; change logs answer "which entities changed" and are the only way a module cache follows the Registry. Writing results back goes through the cache's own active list with component ids resolved once. No module compares every entity with its cache each frame. We chose this because the audit measured a `&mut` pass at 2.7× a read pass with every row logged, physics sync-in at 120–150 ns per idle body (14.6 ms for 100k sleeping bodies on one thread), one tick per `get_mut`, and three change-detection styles in use.

## Considered options

- **Stamp on handout** (today): rejected for Rust; kept as the `write` term for raw callers whose writes cannot be intercepted.
- **Per-chunk versions** (Unity): rejected. Cheap, but every consumer then works on whole chunks, which neither the GPU upload nor the physics sync can afford.
- **Observers or hooks to propagate changes**: rejected with ADR 0005: callbacks into module code break parallel queries and hot unload.

## Consequences

- A module writing results back moves its log cursors past its own entries, so its writes do not come back as work.
- A reader that falls behind a log's bound does one full pass, as today.
