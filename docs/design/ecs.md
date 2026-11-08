# ECS core (`luna-ecs`)

Resolves the map ticket "ECS core design". Evidence: `docs/research/ecs-archetype.md`. Requirements R2.1–R2.4.

> **Paradigm (R11).** This document describes the ECS as built. `docs/design/paradigm.md` sets its target: write marking and one tick per system (§7), symbols and singleton entities replacing typed resources (§5), the core hierarchy (§6), declared access, labels and the fixed-step group (§9), deterministic spawn ids and commands as data (§9.6), snapshots and migration by field name (§13.1, §10.7). Tickets R11-01, 06, 07, 09, 10, 13, 19, 44.

## Entities

- `Entity` is a `u64`: low 32 bits index, high 32 bits generation. Generations start at 1, so the bit pattern `0` is never a live entity (`LUNA_NULL_ENTITY` in C, `Option<Entity>` niche through `NonZeroU64`).
- Despawn bumps the slot's generation and pushes the index on a free list. Spawn pops the free list first.
- An entity location table maps `index -> {generation, table, row}`.

## Components

- A component is POD: `Copy + Send + Sync + 'static`, no drop, no pointers into other memory. Every component has a `ComponentDesc { name, size, align, fields }`. `fields` lists `{name, offset, kind, count}` with `kind` from a closed set of scalar kinds (`u8..u64`, `i8..i64`, `f32`, `f64`, `bool`, `entity`). The descriptor is what C, hot modules and scripts see; it also drives reflection and layout migration.
- Components are identified by their stable **name**, never by `TypeId`. Registering a name a second time with an identical descriptor returns the existing `ComponentId`; a different layout is `EcsError::LayoutMismatch`.
- Rust components are declared with the `component!` macro, which emits `#[repr(C)]`, `Clone + Copy`, and a `Component` impl whose descriptor is computed with `offset_of!`. The default name is `<crate>::<Type>`.
- `align` is at most 16. Larger alignment is rejected at registration (columns are stored in 16-byte aligned blocks). Zero-sized components (tags) are allowed.

## Storage

- One **table** per sorted set of component ids. A table holds the entity list and one column per component.
- A column is a 16-byte aligned byte buffer plus a `u32` changed tick per row.
- Removing a row is swap-remove (memcpy of the last row). Moving an entity between tables copies the shared columns.
- Tables are found by a `HashMap<sorted ids, TableId>`. Per-table add/remove edge caches are a later optimization once profiling asks for them.

## Change ticks

- The world has a `u32` change tick. Every query run and every direct write (`insert`, `get_mut`, raw writes) takes a fresh tick.
- A query term with write access stamps the changed tick of every row it hands out (the closure might write through the reference, and C/script writes cannot be intercepted).
- `Changed<T>` matches rows whose tick is newer than the query's last run, compared wrap-safely (`tick.wrapping_sub(last) as i32 > 0`). It still looks at every row of the matched tables.
- **Change logs**, for readers whose work must follow the changes rather than the entity count: `World::track_changes(id) -> ChangeCursor` starts logging the entities whose component `id` is inserted, written (`get_mut`, raw writes, rows a query with write access handed out) or removed (`remove`, `despawn`); `World::read_changes(&mut cursor)` returns the entities logged since the cursor (in order, possibly repeated) and moves it to the end. The log of a component is shared by all its readers and keeps at least `max(4096, 4 x live entities)` entries: when it outgrows that it drops its older half, and a reader whose cursor fell behind gets `None` and must look at every entity once. Untracked components cost nothing. Query writes are logged after the run, from the rows whose tick is the run's own, so parallel runs need no synchronization.

## Blobs and event channels

- **Blobs** hold variable-size bytes on an entity under a registered name (UI text, item lists, draw lists), stored beside the tables, not in columns, so setting one never moves the entity: `register_blob(name) -> BlobId` (same name, same id), `blob_id(name)`, `blob_name(id)`, `blob(e, id) -> Option<&[u8]>`, `blobs_of(e)`, `set_blob(e, id, bytes) -> bool` (false for a dead entity or unregistered id), `Commands::set_blob`, `blob_bytes()` (total held). Despawning frees an entity's blobs. `track_blob_changes(id)` gives a `ChangeCursor` for `read_changes` that logs sets and despawns, with the same bound and `None` rule as component logs. There is no removal: set empty bytes or despawn.
- **Event channels** are bounded logs of POD records: `register_channel(ChannelDesc { record: ComponentDesc, capacity, payload_bytes }) -> ChannelId`, named by the record's name (the same record returns the existing id and keeps the first bounds; another layout under that name is `LayoutMismatch`). `send_event(ch, record, payload) -> seq` checks the record size and the payload against `payload_bytes`, then drops the oldest events while more than `capacity` events or more than `payload_bytes` of payload are kept. `seq` starts at 0 and counts every event sent to the channel. `channel_cursor(ch)` is an `EventCursor { channel, next }` at the end; `read_events(&mut cursor)` returns the events from `next` on (`Event { seq, record, payload }`) and moves the cursor past them, or `Err(Missed { lost })` with the cursor moved to the oldest event kept. `Commands::send_event` sends when applied, so events from parallel row ranges land in row order for every thread count.

## Queries

- `QueryDesc { reads, writes, with, without, changed }` over `ComponentId` is the single query engine. A term may not be both read and written (`EcsError::AccessConflict` at build time).
- Typed queries build a `QueryDesc` from a tuple of `&T`, `&mut T` and `Entity`, plus filters `.with::<T>()`, `.without::<T>()`, `.changed::<T>()`.
- `QueryState` caches matched tables and scans only tables created since its last run.
- Iteration: `for_each`, `for_each_chunk` (whole column slices), `par_for_each`, `par_for_each_chunk`, and raw chunk variants that hand out `RawChunk { entities, columns: [*mut u8], len }` for the C ABI.

## Multithreading (R2.3)

- Systems run one after another; a system has `&mut World`.
- Inside a system, `par_for_each*` splits the matched rows into **row ranges** and processes them on rayon's pool. Chunk size: `clamp(ceil(largest_table / (threads * 4)), 256, 16384)`. Large tables are cut into chunk-sized ranges; whole small tables become one range each.
- Ranges are disjoint, so each task gets disjoint `&mut [T]` slices. Closures are `Fn + Send + Sync`.
- On wasm32 (no threads) and with one thread the same code runs serially.
- Structural changes during iteration go to a per-chunk `Commands` buffer (boxed `FnOnce(&mut World) + Send`). After the parallel loop the buffers are applied in chunk order, so the order of rows and of applied changes does not depend on the thread count.
- Entity ids are handed out by an allocator shared (behind a mutex) between the World and every command buffer. `Commands::spawn` reserves the id immediately, so a task can link the new entity (e.g. store it in another component) before the buffer is applied; the reserved id becomes a live empty entity when the buffer is applied (`World::flush_reserved`). Which index a parallel task receives depends on thread timing; nothing else does.
- Soundness of the unsafe column access and of the parallel row ranges is checked with Miri: `MIRIFLAGS="-Zmiri-tree-borrows -Zmiri-ignore-leaks" cargo +nightly miri test -p luna-ecs` (tests shrink entity counts under `cfg(miri)`). Tree Borrows is used because rayon's crossbeam-epoch trips a known Stacked Borrows false positive.

## Resources and schedule

- Resources are typed singletons (`insert_resource`, `resource`, `resource_mut`) for Rust code. Resources visible through the ABI are components on a named singleton entity (handled in `luna-app`).
- `Schedule` holds systems in fixed stages: `Startup` (runs once), `First`, `PreUpdate`, `Update`, `PostUpdate`, `Render`, `Last`. Within a stage systems run in insertion order. A system is `Box<dyn FnMut(&mut World) + Send>` with a name. `add_system` returns a `SystemId`; `remove_system(id)` removes it (used when a module is disabled or unloaded).

## Agent capabilities

`luna-ecs` knows nothing about capabilities; `luna-app`'s `luna.core` module exposes the World through reflection (component names and field values as JSON):

| Id | Effects | Args | Returns |
|---|---|---|---|
| `ecs.components` | read-only | — | `components`: every registered type with size, alignment and fields (`kind` u8 … f64, bool, entity; `count` > 1 for arrays) |
| `ecs.spawn` | mutating | `components`: component name → field values (missing fields are zero); `blobs`: registered blob name → string or byte array | `entity` |
| `ecs.despawn` | destructive | `entity` | `despawned` (false if it did not exist) |
| `ecs.get` | read-only | `entity` | `entity`, `components`: name → field values, `blobs`: name → string if UTF-8, else byte array; fails if it does not exist |
| `ecs.query` | read-only | `components` (names, all required; empty matches every entity), `limit` (default 100) | `entities` (up to `limit`), `total` |
| `ecs.events` | read-only | `channel` (record name), `since` (default 0), `limit` (default 100) | `events`: `{seq, record: field values, payload: string or byte array}`, `next` (pass as `since`), `missed` (events dropped before `since` was read) |

Entity ids are `Entity::to_bits()` (see Entities).

## Out of v1

Sparse-set storage, relationships, observers, per-row added ticks, freeing empty tables.
