# ECS core (`luna-ecs`)

Resolves the map ticket "ECS core design". Evidence: `docs/research/ecs-archetype.md`. Requirements R2.1–R2.4.

> **Paradigm (R11).** This document describes the ECS as built. `docs/design/paradigm.md` sets its target: symbols and singleton entities replacing typed resources (§5), the core hierarchy (§6), declared access, labels and the fixed-step group (§9), deterministic spawn ids and commands as data (§9.6), snapshots and migration by field name (§13.1, §10.7). Write marking, run ticks and tick clamping (§7) are built (R11-01); so are symbols, singletons, defaults and descriptor flags (§5, §10.7; R11-06), the hierarchy with linked despawn (§6; R11-09), queries without per-run allocations, the edge cache, typed chunk slices, `for_each_auto` and flat event channels (R11-07), and capped generations, commands as data and provisional ids (§4, §9.6; R11-13). Tickets 10, 19, 44.

## Entities

- `Entity` is a `u64`: low 32 bits index, bits 32..53 generation. Generations start at 1, so the bit pattern `0` is never a live entity (`LUNA_NULL_ENTITY` in C, `Option<Entity>` niche through `NonZeroU64`).
- Generations are capped at 2^21 − 1, so `to_bits()` is always below 2^53 and JSON readers (JavaScript included) hold every id exactly. `from_bits` returns `None` for generation 0 and for generations past the cap, except the provisional pattern below.
- Despawn bumps the slot's generation and pushes the index on a free list (LIFO, so serial spawns get ids in a deterministic order). A slot despawned at the last generation is retired: it never returns to the free list. Cost: one slot per two million reuses.
- An entity location table maps `index -> {generation, table, row}`.

## Components

- A component is POD: `Copy + Send + Sync + 'static`, no drop, no pointers into other memory. Every component has a `ComponentDesc { name, size, align, fields }`. `fields` lists `{name, offset, kind, count}` with `kind` from a closed set of scalar kinds (`u8..u64`, `i8..i64`, `f32`, `f64`, `bool`, `entity`). The descriptor is what C, hot modules and scripts see; it also drives reflection and layout migration.
- Components are identified by their stable **name**, never by `TypeId`. Registering a name a second time with the same layout (name, size, align, fields) returns the existing `ComponentId` and keeps the first default and flags; a different layout is `EcsError::LayoutMismatch`.
- **Defaults.** `ComponentDesc::default` is the value missing fields take: `size` bytes, or empty for all zeros (`default_bytes()`); another length is `InvalidDescriptor`. `component!` fills it from the type's `Default` impl when there is one (field bytes only; padding stays zero) and leaves it empty otherwise.
- **Flags.** `ComponentDesc::flags` is a `ComponentFlags` bit set: `OUTPUT` (written by its owner only), `MANAGED` (changed only through a core API), `TRANSIENT` (left out of snapshots), `ROLLBACK` (kept in rollback history). `component! { pub struct Pose { .. } flags: OUTPUT | TRANSIENT }`. The World stores them; the generic write paths (`ecs.set`) enforce `OUTPUT` and `MANAGED`.
- Rust components are declared with the `component!` macro, which emits `#[repr(C)]`, `Clone + Copy`, and a `Component` impl whose descriptor is computed with `offset_of!`. The default name is `<crate>::<Type>`.
- `align` is at most 16. Larger alignment is rejected at registration (columns are stored in 16-byte aligned blocks). Zero-sized components (tags) are allowed.

## Storage

- One **table** per sorted set of component ids. A table holds the entity list and one column per component.
- A column is a 16-byte aligned byte buffer plus a `u32` changed tick per row.
- Removing a row is swap-remove (memcpy of the last row). Moving an entity between tables copies the shared columns.
- Tables are found by a `HashMap<sorted ids, TableId>`. Each table also keeps an **edge cache**: a list sorted by component id of the table reached by toggling that component (adding it if the table lacks it, removing it if it has it). Inserting one new component and removing one component follow the edge, so a move between tables already visited neither builds an id list nor hashes; a bundle adding several new components at once looks its table up in the map through a reused buffer. A move copies the shared columns in one merged pass over both sorted id lists.
- Typed lookups (`register::<T>`, `get`, `remove::<T>`) hash the `TypeId` by keeping its bits, not with SipHash.

## Change ticks

- The World counts ticks in a `u64`; rows store the low 32 bits (`World::change_tick`). Writes are stamped per **run**: `World::begin_run` advances the tick once and every write until `end_run` takes that tick. `Schedule::run` begins a run per system, `App::invoke` one per capability invocation (unless called inside a run), and `Commands::apply`, `spawn` and `spawn_raw` one each when called outside a run. Outside a run every other write (`insert`, `get_mut`, a query run, …) takes a tick of its own, so a C call takes one tick. A system writing 100k components by id takes one tick.
- A typed write term `&mut T` hands out `Mut<'_, T>`: reading through it marks nothing; the first `DerefMut` stamps the row with the run's tick and, if the component's changes are tracked, records the row for its log. A closure binds it with `|(mut p, v)| p.x += v.x`.
- Raw chunk runs (C, hot modules, scripts) choose per term: `Access::Write` stamps every row handed out (raw writes cannot be seen), `Access::WriteMarked` stamps only the rows the callback marks with `RawChunk::mark_changed(row)` or a nonzero byte in `RawChunk::marks` (one byte per row, null without such a term), read when the callback returns. A typed `for_each` over a dynamic query (`QueryState<()>`) hands out nothing and marks nothing.
- `get_mut`, `get_raw_mut`, `insert`, `remove`, blob sets and despawns mark what they touch. A row already stamped with the current tick is not logged again, so writing a row twice in one run logs it once.
- `Changed<T>` matches rows whose tick is newer than the query's last run, compared wrap-safely (`tick.wrapping_sub(last) as i32 > 0`). A query that never ran matches every row. Writes made later in the run in which a query last ran share that run's tick, so its next run does not see them (a system does not see its own writes after its query); writes of other systems, runs and code are seen. It still looks at every row of the matched tables.
- **Tick clamping.** Every 2^20 ticks the World moves row ticks older than 2^30 to `now − 2^30`; a query whose last run is older than 2^30 compares against `now − 2^30`. A clamped row reads as unchanged for every reader, and `changed` stays right however far the tick wraps. `World::advance_ticks(n)` advances as `n` calls of `next_tick` would (tests force wraps with it).
- **Change logs**, for readers whose work must follow the changes rather than the entity count: `World::track_changes(id) -> ChangeCursor` starts logging the entities whose component `id` is inserted, written (`get_mut`, raw writes, rows a query marked) or removed (`remove`, `despawn`); `World::read_changes(&mut cursor)` returns the entities logged since the cursor (in order, possibly repeated) and moves it to the end; `read_change_kinds` returns the same entries with their `ChangeKind` (`Inserted`, `Written`, `Removed`, `Despawned`). The log of a component is shared by all its readers and keeps at least `max(4096, 4 x live entities)` entries: when it outgrows that it drops its older half, and a reader whose cursor fell behind gets `None` and must look at every entity once. Untracked components cost nothing. A query run collects the rows it marked per row range and logs them after the run in range order, so parallel runs need no synchronization; a writing pass that writes nothing logs nothing.

## Blobs and event channels

- **Blobs** hold variable-size bytes on an entity under a registered name (UI text, item lists, draw lists), stored beside the tables, not in columns, so setting one never moves the entity: `register_blob(name) -> BlobId` (same name, same id), `blob_id(name)`, `blob_name(id)`, `blob(e, id) -> Option<&[u8]>`, `blobs_of(e)`, `set_blob(e, id, bytes) -> bool` (false for a dead entity or unregistered id), `Commands::set_blob`, `blob_bytes()` (total held). Despawning frees an entity's blobs. `track_blob_changes(id)` gives a `ChangeCursor` for `read_changes` that logs sets and despawns, with the same bound and `None` rule as component logs. There is no removal: set empty bytes or despawn.
- **Event channels** are bounded logs of POD records: `register_channel(ChannelDesc { record: ComponentDesc, capacity, payload_bytes }) -> ChannelId`, named by the record's name (the same record returns the existing id and keeps the first bounds; another layout under that name is `LayoutMismatch`). `send_event(ch, record, payload) -> seq` checks the record size and the payload against `payload_bytes`, then drops the oldest events while more than `capacity` events or more than `payload_bytes` of payload are kept. `seq` starts at 0 and counts every event sent to the channel. `channel_cursor(ch)` is an `EventCursor { channel, next }` at the end; `read_events(&mut cursor)` returns the events from `next` on (`Event { seq, record, payload }`) and moves the cursor past them, or `Err(Missed { lost })` with the cursor moved to the oldest event kept. `Commands::send_event(ch, &record, &payload)` copies both into one buffer and sends when applied, so events from parallel row ranges land in row order for every thread count. A channel stores records back to back in one byte array and payloads in another, with one offset per event; dropping the oldest events only moves a start index, and the dropped prefix is cut off once it outgrows the kept events, so a send copies its bytes and allocates nothing in steady state. `channel_id(name)` is a map lookup.

## Symbols and singletons

- **Symbols** are `u32` ids for names (`Symbol`). `intern(name)` returns the existing id or appends a new one; a dotted name interns its parent first (`a`, then `a.b`), so ids follow first-interned order deterministically. `symbol(name)` looks up without interning; `symbol_name(s)`, `symbol_parent(s)` (`a` for `a.b`) and `symbols()` (id order) read the table. Symbols are never removed.
- **Singletons** are entities registered under a name: `singleton(name)` returns the entity, spawning an empty one the first time (or after it was despawned); `find_singleton(name)` never creates; `singletons()` lists the live ones in creation order. The name is interned as a symbol. A singleton is an ordinary entity: components, blobs, change logs and queries apply.

## Hierarchy

- `Hierarchy { parent, first_child, last_child, next_sibling, prev_sibling }` (all `Option<Entity>`, named `luna-ecs::Hierarchy`, flag `MANAGED`) holds an entity's links. `World::new` registers it first, so it is component id 0 in every World. Its fields are private: Rust reads the links through the World, C and agents through the descriptor.
- `attach(child, parent, before)` makes `child` a child of `parent`, in front of `before` or last; a child that has a parent moves with its subtree. `detach(e)` takes `e` and its subtree out of its parent (nothing for a root). `move_before(e, before)` attaches `e` under `before`'s parent in front of it. Errors: `DeadEntity` for a dead entity, `InvalidLink` when `parent` is `child` or below it, when `before` is not another child of `parent`, or when `before` has no parent. A refused edit changes nothing. An edit takes one tick and writes only the links it changes (logged `Written`); an entity gets `Hierarchy` (logged `Inserted`) the first time it is attached and keeps it.
- `parent(e)`, `children(e)` (sibling order), `ancestors(e)` (up to the root) and `descendants(e)` (pre-order, without `e`) follow the links without allocating.
- **Linked despawn.** `despawn(e)` on an entity holding `Hierarchy` unlinks it from its parent and despawns it and its subtree in pre-order, with blobs; change logs record `Despawned` in that order. A table holds `Hierarchy` iff its sorted id list starts with id 0, so `despawn` of other entities costs one comparison more. `detach` the children first to keep them.
- `Commands::attach` / `detach` apply the same calls; an entity despawned by then is skipped, and an attach that would break the tree panics when applied.
- A query term that writes a `MANAGED` component fails the build with `EcsError::ManagedWrite` (`World::query` panics), so systems, C and hot modules cannot write the links. `insert`, `remove` and `get_mut` do not check flags.

## Queries

- `QueryDesc { terms, with, without, changed }` over `ComponentId` is the single query engine; a term is `Entity`, `Read`, `Write` or `WriteMarked`. A term may not be both read and written (`EcsError::AccessConflict` at build time).
- Typed queries build a `QueryDesc` from a tuple of `&T`, `&mut T` (handed out as `Mut<T>`) and `Entity`, plus filters `.with::<T>()`, `.without::<T>()`, `.changed::<T>()`.
- `QueryState` is kept from run to run (a system owns its queries). It caches matched tables with each term's column index, scans only tables created since its last run, and keeps its run buffers (row pointers per table, mark lists, raw chunk column arrays), so a serial run (`for_each`, `for_each_chunk`, `for_each_chunk_raw`, `count`) allocates nothing once warm. Parallel runs allocate their range list and, when a written component is tracked, per-range mark lists. Empty tables are skipped.
- Iteration: `for_each`, `for_each_auto`, `par_for_each`, `par_for_each_with_commands`; typed `for_each_chunk`, which hands each run of consecutive matching rows to the closure as a tuple of slices (`&[Entity]`, `&[T]`, `&mut [T]`; every row of a `&mut [T]` slice counts as written); and raw chunk variants (`for_each_chunk_raw`, `par_for_each_chunk_raw`, `par_for_each_chunk_with_commands`) that hand out `RawChunk { entities, columns: [*mut u8], len, marks }` for the C ABI. Without a `changed` filter a chunk is a whole table; with one, chunks split at unchanged rows. The C API and hot modules expose `read` and `write` terms; `write_marked` is reachable from Rust only until the ABI adds it.
- `for_each_auto` counts the matched rows and runs `par_for_each` from 32,768 rows on (with more than one thread), `for_each` below. Measured with a one-add closure, parallel overtakes serial between 32k and 64k rows; heavier rows cross earlier. Serial and parallel runs write and log the same rows in the same order. It is the call behind the schedule's per-system `parallel` switch (R11-10).

## Multithreading (R2.3)

- Systems run one after another; a system has `&mut World`.
- Inside a system, `par_for_each*` splits the matched rows into **row ranges** and processes them on rayon's pool. Chunk size: `clamp(ceil(largest_table / (threads * 4)), 256, 16384)`. Large tables are cut into chunk-sized ranges; whole small tables become one range each.
- Ranges are disjoint, so each task gets disjoint `&mut [T]` slices. Closures are `Fn + Send + Sync`.
- On wasm32 (no threads) and with one thread the same code runs serially; `for_each_auto` is then always serial.
- Structural changes during iteration go to a per-chunk `Commands` buffer. After the parallel loop the buffers are applied in chunk order as one tick, so the order of rows and of applied changes does not depend on the thread count.
- **Commands are data.** A buffer records ops (`Insert`, `InsertRaw`, `Remove`, `RemoveRaw`, `Despawn`, `SetBlob`, `Before` + `Attach`, `Detach`, `Event`; 24 bytes each) in a `Vec`, with component, blob and event bytes appended to one byte buffer: a typed `insert` copies the bundle's bytes and keeps a monomorphized function that reads it back and inserts it, `insert_raw` / `remove_raw` take component ids (the C API uses them), `remove::<T>` resolves the id when applied. No command allocates on its own. `apply` keeps the drained buffer in its World, and the next `World::commands()` reuses it, so a steady stream of serial buffers stops growing vectors. There is no closure command.
- **Serial ids are real.** `World::commands()` hands out real ids at once from the allocator shared (behind a mutex) with the World; they become live, empty entities when any buffer is applied (`World::flush_reserved`).
- **Parallel ids are provisional.** A buffer made by `par_for_each_with_commands` or `par_for_each_chunk_with_commands` hands out provisional ids: bit 63 set and a buffer-local index in the low 32 bits (`Debug` prints `3p`). They may be used in other commands of the same buffer, in `Entity` fields of the components it inserts (typed or raw) and in the records of the events it sends. When the buffers are applied, every buffer's provisional ids first get real ids, in buffer order and then in the order they were handed out, before any op runs; then each op runs with its ids and the entity fields of its component and event bytes remapped through the descriptors. The resulting ids follow row order and the free list, so they are the same at 1 and 8 threads and with the system's `parallel` switch off. A provisional id used outside its buffer panics when applied if its index is beyond the buffer's spawns; one stored straight into a column is not detected. Blobs and event payloads are untyped, so provisional ids in them are not remapped.
- Soundness of the unsafe column access and of the parallel row ranges is checked with Miri: `MIRIFLAGS="-Zmiri-tree-borrows -Zmiri-ignore-leaks" cargo +nightly miri test -p luna-ecs` (tests shrink entity counts under `cfg(miri)`). Tree Borrows is used because rayon's crossbeam-epoch trips a known Stacked Borrows false positive.

## Resources and schedule

- Resources are typed singletons (`insert_resource`, `resource`, `resource_mut`) for Rust code. State visible through the ABI belongs in components on a singleton entity (see Symbols and singletons).
- `Schedule` holds systems in fixed stages: `Startup` (runs once), `First`, `PreUpdate`, `Update`, `PostUpdate`, `Render`, `Last`. Within a stage systems run in insertion order. A system is `Box<dyn FnMut(&mut World) + Send>` with a name. `add_system` returns a `SystemId`; `remove_system(id)` removes it (used when a module is disabled or unloaded).

## Agent capabilities

`luna-ecs` knows nothing about capabilities; `luna-app`'s `luna.core` module exposes the World through reflection (component names and field values as JSON):

| Id | Effects | Args | Returns |
|---|---|---|---|
| `ecs.components` | read-only | — | `components`: every registered type with size, alignment and fields (`kind` u8 … f64, bool, entity; `count` > 1 for arrays), `default` (field values) when it has one and `flags` when it has any |
| `ecs.spawn` | mutating | `components`: component name → field values (missing fields take the component's default); `blobs`: registered blob name → string or byte array | `entity` |
| `ecs.set` | mutating | `entity`, `components`: component name → field values (fields not given keep their value; a component the entity lacks is added from its default) | `entity`; `DENIED` for an output or managed component (nothing is written), `NOT_FOUND` for a missing entity |
| `ecs.despawn` | destructive | `entity` | `despawned` (false if it did not exist); its children and their subtrees are despawned too |
| `ecs.get` | read-only | `entity` | `entity`, `components`: name → field values, `blobs`: name → string if UTF-8, else byte array; fails if it does not exist |
| `ecs.query` | read-only | `components` (names, all required; empty matches every entity), `limit` (default 100) | `entities` (up to `limit`), `total` |
| `ecs.events` | read-only | `channel` (record name), `since` (default 0), `limit` (default 100) | `events`: `{seq, record: field values, payload: string or byte array}`, `next` (pass as `since`), `missed` (events dropped before `since` was read) |

| `ecs.attach` | mutating | `entity`, `parent`, `before` (optional, a child of `parent`) | `entity`, `parent`; `INVALID` for a cycle or a bad `before`, `NOT_FOUND` for a missing entity |
| `ecs.detach` | mutating | `entity` | `entity`; `NOT_FOUND` for a missing entity |
| `ecs.child.list` | read-only | `entity` | `entity`, `parent` (null for a root), `children` in sibling order; `NOT_FOUND` for a missing entity |
| `ecs.singleton.get` | read-only | `name` | `name`, `entity`, `components`, `blobs` as `ecs.get`; `NOT_FOUND` if no singleton has that name |
| `ecs.symbol.list` | read-only | — | `symbols`: names in id order (the index is the id) |

Entity ids are `Entity::to_bits()` (see Entities).

## Out of v1

Sparse-set storage, relationships, observers, per-row added ticks, freeing empty tables.
