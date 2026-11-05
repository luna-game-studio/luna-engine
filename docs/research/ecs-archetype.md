# Research: archetype ECS internals (bevy_ecs, flecs, hecs, legion)

Question (issue #2): how mature archetype ECSs lay out storage, allocate entity ids, detect
changes, and split a query into row ranges for parallel iteration; which safety model lets one
system process chunks on many threads while systems run sequentially; what matters when
components are POD described by a runtime layout descriptor (size/align/name) shared across a
C ABI, dynamic modules and scripts; and how bevy/flecs register components with no Rust type.

Requirements in scope: R2.2 (archetype storage), R2.3 (parallel row ranges inside one system,
sequential scheduler), R2.4 / R3.3 / R7.2 (POD components with a layout descriptor visible
across C ABI, dynamic modules, scripts).

## Sources

All source citations are pinned to the versions read for this note:

| Crate / lib | Version | Base URL used below |
|---|---|---|
| bevy_ecs | 0.20.1 | `B` = https://github.com/bevyengine/bevy/blob/v0.20.1/crates/bevy_ecs/src |
| flecs | v4.2.0 | `F` = https://github.com/SanderMertens/flecs/blob/v4.2.0 |
| hecs | 0.11.2 | `H` = https://github.com/Ralith/hecs/blob/v0.11.2/src |
| legion | 0.4.0 (last release 2021-02-25 per crates.io; last push 2021-12-30 per GitHub API) | `L` = https://github.com/amethyst/legion/blob/v0.4.0/src |

A citation like `B/archetype.rs#L1-L20` means `<base>/archetype.rs#L1-L20`.

## Summary of findings

- **Storage.** All four use "one table per unique component set". A table is a struct of
  arrays: one type-erased byte column per component plus an `entities` column, rows kept dense by
  swap-remove. bevy distinguishes *archetype* (all components) from *table* (only table-stored
  components; sparse-set components live elsewhere). flecs calls the archetype a *table*. legion
  stores per-component "packed" slices per archetype instead of per-archetype tables.
- **Entity location.** Every engine keeps a dense array indexed by entity index holding
  `{generation, table/archetype, row}`. A structural change moves the entity's row to another
  table and updates two location records (the moved entity and the one swapped into its hole).
- **Archetype graph.** bevy, flecs and hecs cache add/remove transitions as lazily-filled edges
  (source table + component/bundle id -> destination table), plus a hash map from the sorted
  component set to the table for first-time lookup.
- **Entity ids.** bevy, flecs and hecs use 64-bit ids = 32-bit index + generation (bevy: 32-bit
  generation; hecs: non-zero 32-bit; flecs: 16-bit generation plus high flag bits). Free indices
  are recycled. hecs and bevy can reserve ids from `&self` with atomics, so command buffers can
  create ids on any thread. legion is the outlier: global atomic counter, no generation, no reuse.
- **Change detection.** bevy stores a `u32` added tick and changed tick per row per column and
  compares them to the system's `last_run` with wraparound-safe arithmetic, with an optional
  per-column atomic "summary tick" to skip whole tables. flecs keeps a per-table, per-column
  counter (`dirty_state`) and compares it with a copy cached in the query; table granularity
  only. legion keeps a per-archetype-slice version (coarse). hecs has no ticks; it offers an
  opt-in diff-based `ChangeTracker`.
- **Parallel iteration inside one system.** bevy computes a batch size from thread count and the
  largest matched table, splits big tables into row ranges and merges small tables into one task.
  flecs runs a multi-threaded system on every worker; each worker takes slice `i` of every matched
  table (`count / N` rows, remainder spread). hecs exposes `iter_batched(batch_size)` and leaves
  the thread pool to the user. legion hands whole archetype chunks to rayon.
- **Safety model.** Exclusive or validated access to the world for the duration of the system,
  disjoint row ranges per task, closures that are `Send + Sync`, components that are `Send + Sync`,
  and an access set (read/write component ids) checked for conflicts. Structural changes are
  deferred into command queues (one per thread in flecs and in bevy's `ParallelCommands`).
- **Dynamic components.** bevy: `ComponentDescriptor::new_with_layout(name, storage, Layout, drop,
  ...)` + `World::register_component_with_descriptor` -> `ComponentId`, then `insert_by_ids`,
  `QueryBuilder::ref_id/mut_id`, `get_by_id` returning raw pointers. flecs: components are entities;
  `ecs_component_init` with `{size, alignment, hooks, name}`, plus the meta addon
  (`ecs_struct_init`) for member-level reflection.

## 1. Storage: tables, columns, entity location, archetype graph

### bevy_ecs

- A `Table` is `ImmutableSparseSet<ComponentId, Column>` plus `entities: Vec<Entity>`; doc:
  "column-oriented structure-of-arrays ... each Column is a type-erased Vec" (`B/storage/table/mod.rs#L187-L207`).
- A `Column` holds `data: BlobArray` (bytes laid out by the component's `Layout`) and parallel
  `added_ticks`, `changed_ticks`, optional `changed_by` and optional `summary_tick`; it does not
  store its own length/capacity, the table does (`B/storage/table/column.rs#L15-L33`).
- Archetype vs table: "each archetype uniquely points to one table, but multiple archetypes may
  store their table components in the same table. These archetypes differ only by the SparseSet
  components." Archetypes and tables are never cleaned up (`B/archetype.rs#L1-L20`). Storage kinds:
  `Tables` for iteration, `SparseSets` for frequent insert/remove (`B/storage/mod.rs#L6-L20`).
- `Archetype { id, table_id, edges, entities, components, flags }` (`B/archetype.rs#L388-L395`).
- Graph edges: `Edges { insert_bundle, remove_bundle, take_bundle }` keyed by `BundleId`, caching
  only transitions already traversed (`B/archetype.rs#L195-L215`). First-time lookup goes through
  `Archetypes::by_components: HashMap<ArchetypeComponents, ArchetypeId>`; query matching uses
  `ComponentIndex = HashMap<ComponentId, HashMap<ArchetypeId, ArchetypeRecord>>` (`B/archetype.rs#L763-L785`).
- Entity location: `Entities { meta: Vec<EntityMeta> }`, `EntityMeta { generation, location:
  Option<EntityLocation>, spawned_or_despawned }`, `EntityLocation { archetype_id, archetype_row,
  table_id, table_row }` (`B/entity/mod.rs#L825-L829`, `#L1181-L1189`, `#L1212-L1232`).
- Rows are removed with swap-remove, which returns the entity swapped into the hole so its
  location can be patched (`B/storage/table/mod.rs#L222-L228`).

### flecs

- "A table is the Flecs equivalent of an archetype" (`F/src/storage/table.h#L80-L85`).
  `ecs_table_t` holds `type` (sorted id vector), `data`, graph `node`, `component_map`,
  `column_map`, `dirty_state`, and a 64-bit `bloom_filter` for fast query matching
  (`F/src/storage/table.h#L86-L110`).
- `ecs_data_t { entities*, columns*, count, size }`; `ecs_column_t { void *data; ecs_type_info_t *ti; }`
  i.e. a raw byte array plus a pointer to the runtime type info (`F/src/storage/table.h#L68-L79`).
- Entity record: `ecs_record_t { ecs_table_t *table; uint32_t row; int32_t dense; }`
  (`F/include/flecs/private/api_internals.h#L18-L22`). Only the low 27 bits of `row` are the row;
  the top bits are flags (`ECS_ROW_MASK 0x07FFFFFF`, `F/include/flecs/private/api_defines.h#L325-L328`).
- Entity index: paged sparse array of records + a dense id array with an `alive_count` split
  (`F/src/storage/entity_index.h#L11-L28`).
- Graph: each table has `ecs_graph_node_t { add, remove }` edge maps; an edge is
  `{ id, to, diff, flags }` where `diff` caches added/removed ids for non-trivial moves
  (`F/src/storage/table_graph.h#L8-L41`).

### hecs

- `Archetype { types: Vec<TypeInfo>, type_ids, index, len, entities: Box<[u32]>, data: Box<[Data]> }`,
  "one allocation per type" (`H/archetype.rs#L20-L28`); each column `Data { state: AtomicBorrow,
  storage: NonNull<u8> }` carries a runtime borrow flag (`H/archetype.rs#L481-L484`, `H/borrow.rs#L13-L18`).
- `EntityMeta { generation, location }`, `Location { archetype: u32, index: u32 }` (`H/entities.rs#L578-L600`).
- `World` caches `insert_edges` and `remove_edges` keyed by (source archetype, bundle TypeId)
  plus `bundle_to_archetype` (`H/world.rs#L41-L55`).

### legion

- Per component type, `PackedStorage<T>` stores one slice per archetype, ordered by component
  group so that groups can be packed into one allocation; it also keeps one version per
  archetype slice (`L/internals/storage/packed.rs#L280-L297`).
- `EntityLocation(ArchetypeIndex, ComponentIndex)`; `LocationMap` is a hash map of 16-entity
  blocks rather than a dense array (`L/internals/entity.rs#L84-L111`).

## 2. Entity id allocation (index + generation)

| | Layout | Null / niche | Recycling | Concurrent reserve |
|---|---|---|---|---|
| bevy | `#[repr(C, align(8))] Entity { index: EntityIndex(NonMaxU32), generation: EntityGeneration(u32) }`, equal to a `u64` via `to_bits` (`B/entity/mod.rs#L151`, `#L252`, `#L420-L432`) | index `u32::MAX` is the niche | free list | `EntityAllocator::alloc(&self)` is "fully concurrent" (`B/entity/mod.rs#L699-L783`) |
| flecs | `u64`: bits 0-31 index, bits 32-47 generation, bits 60-63 id flags (pairs etc.) (`F/include/flecs/private/api_defines.h#L331-L336`) | `0` | dense array: live ids before `alive_count`, dead after; delete swaps with last live and bumps the generation (`F/src/storage/entity_index.c#L188-L215`, `#L291-L302`) | per-stage commands (see section 5) |
| hecs | `Entity { id: u32, generation: NonZeroU32 }` (`H/entities.rs#L17-L21`) | generation 0 | freelist in `pending` | `free_cursor: AtomicIsize`: one atomic subtract reserves from freelist then fresh ids; `flush()` materialises them (`H/entities.rs#L150-L191`, `H/world.rs#L314`) |
| legion | `Entity(NonZeroU64)` (`L/internals/entity.rs#L18`) | 0 | none | global `AtomicU64` handing out blocks of 16 (`L/internals/entity.rs#L33-L80`) |

Notes:
- bevy documents generation wraparound ("entity aliasing") explicitly and returns a flag when it
  could alias (`B/entity/mod.rs#L240-L290`).
- flecs uses the generation width it does because it packs pair/flag bits into the same `u64`
  (component ids and relationship pairs share the id space, `F/docs/EntitiesComponents.md#L1239`).

## 3. Change detection (ticks)

**bevy (per row).** Each column stores `added_ticks[row]` and `changed_ticks[row]` (`u32`
`Tick`). Writes go through `Mut<T>`, whose `DerefMut` stamps the current system tick. A filter
compares with `Tick::is_newer_than(last_run, this_run)`, computing ages with `wrapping_sub`
relative to `this_run` and clamping to `MAX_CHANGE_AGE` (`B/change_detection/tick.rs#L50-L68`).
A world-level `check_tick` scan, run at least every `CHECK_TICK_THRESHOLD = 518_400_000` ticks,
clamps old ticks so no age overflows (`B/change_detection/mod.rs#L13-L26`,
`B/change_detection/tick.rs#L77-L91`). Opt-in `#[component(summary_tick)]` adds a per-column
`AtomicTick` (atomic because parallel batches update it) that lets "contiguous" iteration skip
whole tables. It is table-storage only (`B/component/mod.rs#L503-L520`,
`B/change_detection/tick.rs#L93-L100`, `B/storage/table/column.rs#L190-L230`).

**flecs (per table x column).** "Changes are tracked at the table level, for each component in
the table ... counters are only tracked for tables matched with queries that use change
detection." Iterating a table with an `inout`/`out` term bumps the counter unless the system
calls skip, and writes through raw pointers obtained by `ensure` are not detected without
`modified` (`F/docs/Queries.md#L3314-L3340`). Storage: `int32_t *dirty_state` in `ecs_table_t`
(`F/src/storage/table.h#L104`); the query cache copies it into a `monitor` and compares
(`F/src/query/cache/change_detection.c#L185-L260`).

**legion (per archetype slice).** `ComponentChangedFilter` "performs coarse-grained change
detection. This filter will reject most components which have not been changed, but not all"
(`L/internals/query/filter/maybe_changed.rs#L5-L13`); versions live in `PackedStorage::versions`.

**hecs.** No built-in ticks. `ChangeTracker<T>` stores a private `Previous<T>` copy and diffs by
`PartialEq` (`H/change_tracker.rs#L7-L25`).

Takeaway for a C ABI: bevy's per-row precision depends on intercepting `DerefMut`. A C or script
caller writing through a raw column pointer cannot be intercepted. flecs's answer is to mark
whatever a query with write access iterated.

## 4. Splitting a query into row ranges for parallel iteration

**bevy.** `Query::par_iter_mut(&mut self)` (`B/system/query.rs#L1336`) builds a `QueryParIter`.
`BatchingStrategy { batch_size_limits: Range<usize>, batches_per_thread }`, defaults `1..MAX` and
1. `calc_batch_size = ceil(max_items / (threads * batches_per_thread))` clamped to the limits,
where `max_items` is the largest matched table (`B/batching.rs#L5-L110`, `B/query/par_iter.rs#L133-L157`).
`par_fold_init_unchecked_manual` then, inside one `ComputeTaskPool::scope`:
a table with `count >= batch_size` is split into `offset..offset+batch_size` ranges, one task
each; smaller tables are queued (up to 128) and submitted together once their total reaches
`batch_size` (`B/query/state.rs#L1620-L1715`). Each task folds over
`fold_over_storage_range(storage_id, Some(range))`. With one thread or on wasm32 it falls back to
a serial fold (`B/query/par_iter.rs#L87-L115`).

**flecs.** A system created with `multi_threaded = true` runs on all worker threads. "The
scheduler runs each multithreaded system on all threads, and divides the number of matched
entities across the threads ... the same entity is always processed by the same thread, until
the next sync point ... For a table that has 1000 entities, the first thread will process
entities 0..249, ..." (`F/docs/Systems.md#L1305-L1383`). Implementation: `ecs_worker_next` takes
the next table from the chained iterator and computes `per_worker = count / N`,
`first = per_worker * i`, spreading the remainder over the first workers, then offsets
`it->offset` and `it->entities` (`F/src/iter.c#L1008-L1092`). No batch size; one slice per
worker per table.

**hecs.** `QueryBorrow::iter_batched(batch_size)` returns `Batch`es of at most `batch_size`
entities within one archetype; "useful for distributing work over a threadpool"
(`H/query.rs#L688-L692`, `#L1024-L1060`). `Batch` is `Send` when the item is `Send`
(`H/query.rs#L1116-L1117`).

**legion.** `par_iter_chunks_mut` / `par_for_each_chunk_mut` yield one chunk per archetype to
rayon ("each chunk contains slices of components for entities which all have the same component
layout") (`L/internals/query/mod.rs#L427-L470`, `#L625`).

Design choice visible across them: fixed slice per worker (flecs) gives thread-to-entity
affinity but no load balancing and tiny tasks on small tables. Batch-size splitting with
merging of small tables (bevy) balances load and bounds per-task overhead.

## 5. Safety model: one system, many threads

The mechanics, all from source:

1. **Exclusive world borrow for the system.** bevy's mutable parallel iterator needs
   `&mut Query`; its safety comment: "Mutable instances of QueryParIter can only be created via an
   exclusive borrow of a Query or a World, which ensures that multiple aliasing QueryParIters
   cannot exist at the same time" (`B/query/par_iter.rs#L90-L95`). legion requires
   `&mut World` for `*_mut` variants and `unsafe` otherwise (`L/internals/query/mod.rs#L427-L438`, `#L690-L705`).
2. **Interior mutability under a validated access set.** bevy stores component data and ticks
   in `UnsafeCell`s and hands systems an `UnsafeWorldCell` (`Send + Sync`), validating "disjoint
   access patterns" at initialization (`B/world/unsafe_world_cell.rs#L29-L46`, `#L93-L95`). The
   access set is `Access { reads, writes, archetypal }` over component ids, `FilteredAccess` adds
   `With/Without` filters, and `is_compatible` / `get_conflicts` check pairs
   (`B/query/access.rs#L222-L237`, `#L595-L614`). legion's equivalent is
   `Permissions { items, shared, write }` (`L/internals/permissions.rs#L8-L14`). hecs uses a
   runtime `AtomicBorrow` per column (`H/borrow.rs#L13-L18`).
3. **Disjoint row ranges.** Each task receives a distinct `(table, row range)`, so `&mut` to a
   row is never handed to two tasks. Per-row tick writes are therefore race-free; only shared
   per-column summaries need atomics (bevy `AtomicTick`).
4. **Send/Sync bounds.** bevy `Component: Send + Sync + 'static` (`B/component/mod.rs#L530`), hecs
   the same (`H/world.rs#L1116-L1117`). The per-item closure must be `Fn + Send + Sync + Clone`
   (`B/query/par_iter.rs#L78-L82`); legion `Fn + Send + Sync` (`L/internals/query/mod.rs#L697-L700`).
   For runtime-described components, bevy pushes this into the `unsafe` contract of
   `new_with_layout`: "the component type must be safe to access from any thread"
   (`B/component/info.rs#L289-L296`).
5. **Structural changes are deferred.** flecs: during `progress()` "all ECS operations like add,
   remove, set etc. are enqueued as commands (called staging)", which prevents column
   reallocation mid-iteration, "and enqueueing operations makes it safe for multiple threads to
   iterate the same world without taking locks as thread gets its own command queue"; sync
   points merge them (`F/docs/Systems.md#L1084-L1110`). Each worker owns an `ecs_stage_t`
   (`F/src/addons/pipeline/worker.c#L33-L60`). bevy: `CommandQueue` is a dense byte buffer of
   `{fn ptr meta, payload}` records (`B/world/command_queue.rs#L25-L55`). `ParallelCommands` keeps
   a `Parallel<CommandQueue>` (thread-local queues) for use inside `par_iter`, with the warning
   that "command application order will depend on how many threads are ran, non-commutative
   commands may result in non-deterministic results" (`B/system/commands/parallel_scope.rs#L12-L57`).
   hecs `CommandBuffer` + `reserve_entity(&self)` (`H/command_buffer.rs#L17-L27`, `H/world.rs#L314`);
   legion `CommandBuffer::flush(&mut world, ...)` (`L/internals/systems/command.rs#L240-L258`).

With a sequential scheduler (R2.3), the inter-system part of this machinery (bevy's
`FilteredAccessSet` across systems, flecs's automatic sync-point insertion) is unnecessary.
Points 1, 3, 4 and 5 are still required, and point 2 shrinks to checking conflicts *within* one
system (two queries or terms in the same system touching the same component mutably).

## 6. Runtime-registered (dynamic) components

**bevy.** `ComponentDescriptor` fields: `name, storage_type, is_send_and_sync, type_id:
Option<TypeId>, layout: Layout, drop: Option<unsafe fn(OwningPtr)>, mutable, summary_tick,
clone_behavior, relationship_accessor` (`B/component/info.rs#L213-L232`). `new_with_layout` builds
one with `type_id: None` and asserts `layout.size()` is a multiple of `align()`
(`B/component/info.rs#L286-L330`). `World::register_component_with_descriptor` returns a
`ComponentId` (`B/world/mod.rs#L606-L621`). Use it with `EntityWorldMut::insert_by_id(s)` taking
`OwningPtr`s (`B/world/entity_access/world_mut.rs#L1121`, `#L1204`), `get_by_id` /
`get_mut_by_id` returning `Ptr` / `MutUntyped` (`B/world/mod.rs#L3855-L3870`), and
`QueryBuilder::<FilteredEntityMut>::new(&mut world).ref_id(id).mut_id(id)`
(`B/query/builder.rs#L171-L182`). End-to-end example:
https://github.com/bevyengine/bevy/blob/v0.20.1/examples/ecs/dynamic.rs (lines 113-177).

**flecs.** Components are entities; the component entity carries `EcsComponent {size, alignment}`
(`F/docs/EntitiesComponents.md#L1239-L1260`). Runtime registration: `ecs_component_init(world,
&(ecs_component_desc_t){ .entity = named_entity, .type = { .size, .alignment } })`, then the normal
`ecs_add_id` / `ecs_get_id` APIs work. The docs give scripting as the use case
(`F/docs/EntitiesComponents.md#L1605-L1690`). `ecs_type_info_t { size, alignment, hooks, component,
name, refcount }`, where hooks are optional `ctor/dtor/copy/move/...` function pointers
(`F/include/flecs.h#L975-L1060`, `#L1145-L1153`). Reflection is a separate layer:
`ecs_struct_init` with `ecs_member_t { name, type, count, offset, unit, ... }`
(`F/include/flecs/addons/meta.h#L227-L250`, `#L1579-L1592`). Example:
https://github.com/SanderMertens/flecs/blob/v4.2.0/examples/c/reflection/runtime_component/src/main.c

**hecs.** `TypeInfo::from_parts(id: TypeId, layout, drop)` plus the `DynamicBundle` trait allow
inserting type-erased bytes, but identity is still a Rust `TypeId` (`H/archetype.rs#L566-L595`,
`H/bundle.rs#L31`). That is not usable for components defined in C or a script.

## 7. What matters for POD + runtime layout descriptor (luna R2.4, R3.3, R7.2)

- **Identity must not be `TypeId`.** bevy and flecs both key storage by a world-local integer
  (`ComponentId`, component entity) and treat the Rust type as optional metadata
  (`type_id: Option<TypeId>`). This is what allows C, scripts and reloaded modules to share
  components. hecs's `TypeId` keying is the counter-example.
- **POD removes most type-erasure machinery.** bevy carries `drop` and `clone_behavior`, flecs
  carries `ctor/dtor/copy/move` hooks, because their components may own resources. With POD
  (R3.3), table moves, swap-remove and column growth are `memcpy`, and descriptors need only
  `{name, size, align}` plus optional field reflection.
- **Columns as raw aligned bytes + descriptor pointer** (flecs `ecs_column_t { void*, ti* }`) map
  directly to a C view: `count`, `Entity*`, and one `void*` per term with a stride equal to `size`.
- **Change detection must not depend on `DerefMut`.** Foreign code writes through raw pointers, so
  mark changes on the granularity the API hands out (range or table), as flecs does.
- **Unregistration / hot reload.** bevy archetypes and tables are never freed
  (`B/archetype.rs#L14-L15`); flecs supports component unregistration
  (`F/docs/EntitiesComponents.md#L1732`). R3.2 (unloading a module) needs at least a way to
  drop all columns of a component; this is not covered further here.

## Recommendations for luna-engine

These recommendations are this note's synthesis. Each one points back to the evidence above.

1. **Entity id = `u64`, `#[repr(transparent)]`, low 32 bits index, high 32 bits generation.**
   Generation starts at 1 so `0` is the C-side `LUNA_NULL_ENTITY` and `Option<Entity>` gets a niche
   via `NonZeroU64` (hecs/legion pattern). Use a full 32-bit generation (bevy) rather than flecs's
   16 bits: luna does not pack relationship pairs into ids. Despawn bumps the generation and pushes
   the index on a free list. `reserve(&self)` uses hecs's single-`AtomicIsize` cursor over the
   free list, so worker threads can mint ids for queued spawns. `flush()` materialises them before
   the commands are applied.
2. **Storage = one `Table` per sorted component-id set, no sparse sets in v1.** A `Table` holds
   `entities: Vec<Entity>`, `columns: [Column]` sorted by `ComponentId`, `len`, `capacity`. A
   `Column` is one aligned byte allocation (`capacity * size`, align from the descriptor) plus a
   `changed_ticks: [u32]` array. Removal is swap-remove with `memcpy` (POD). Entity location
   array: `Vec<{generation: u32, table: u32, row: u32}>` indexed by entity index (bevy/hecs). Skip
   bevy's archetype/table split until a sparse-set storage is actually needed.
3. **Archetype graph.** Keep `HashMap<Box<[ComponentId]>, TableId>` for first lookup and per-table
   `add_edges` / `remove_edges: HashMap<ComponentId, TableId>` filled lazily (bevy `Edges`, flecs
   `ecs_graph_node_t`, hecs `insert_edges`). Keep a component index `ComponentId -> [(TableId,
   column)]` so a query matches by intersecting lists. Cache each query's matched tables and
   update the cache incrementally when a new table appears (flecs matches new tables
   automatically; bevy uses `ArchetypeGeneration`).
4. **Dynamic registration via descriptor, one path for everyone.** Use a
   `#[repr(C)] ComponentDescriptor { name: *const c_char / &str, size: u32, align: u32, fields:
   optional [FieldDesc{name, offset, type}] }` and
   `register_component(desc) -> ComponentId(u32)`, with a world-local name -> id map so modules
   and scripts find components by stable name. The Rust `#[derive(Component)]` generates the same
   descriptor and requires `Copy + Send + Sync + 'static`. Re-registering the same name with an
   identical layout returns the existing id, and a mismatch is an error (needed for module reload).
   Descriptor-registered components are `Send + Sync` by contract, as in bevy's unsafe
   `new_with_layout`. POD means no drop/ctor hooks.
5. **Change ticks: per-row `u32` changed tick + per-column summary tick, marked by access range.**
   The world tick increments per system run, and each system stores `last_run`. Use bevy's
   `wrapping_sub` comparison and a periodic clamp scan. Because C and script writes cannot be
   intercepted, a query term with write access stamps `changed_ticks[range] = this_run` for each
   row range it hands out (bulk fill, flecs-style marking at range granularity). It also bumps the
   column's `AtomicU32` summary tick so `Changed<T>` queries can skip untouched tables in O(1). Add
   an `added` tick only once a feature needs it.
6. **Parallel-for over row ranges.** `query.par_for_each_chunk(|chunk: ChunkView| ...)` where
   `ChunkView { entities: &[Entity], columns, range }`, and a typed `par_for_each(|(a, b)| ...)`
   built on it. Split with bevy's algorithm: `chunk = clamp(ceil(max_table_len / (threads *
   batches_per_thread)), min_chunk, max_chunk)`. Tables of at least `chunk` rows are cut into
   `chunk`-sized ranges and smaller tables are merged into one task. Suggested defaults, to be
   tuned by benchmark: `batches_per_thread = 4`, `min_chunk = 256`, `max_chunk = 16_384`, with the
   system able to override. Prefer this over flecs's fixed N slices for load balance. Run serially
   when there is 1 thread or on wasm32 without threads (bevy does the same). Closures are
   `Fn + Send + Sync`. Typed mutable access hands out `&mut [T]` sub-slices of disjoint ranges.
   The C ABI hands out `luna_chunk_view_t { uint32_t count; const uint64_t *entities; void
   **columns; }` to a function pointer.
7. **Safety model.** A system runs with `&mut World`. Its queries declare
   `Access { reads, writes }` over `ComponentId`, validated once at system registration for
   intra-system conflicts (bevy `Access::is_compatible`, simplified because the scheduler is
   sequential). The parallel-for borrows the query mutably for its duration, so no structural
   change and no second iterator can coexist with it. The C API checks a chunk's declared
   access before it returns a writable column pointer.
8. **Command buffers for structural changes.** During iteration, spawn, despawn, add and remove
   go into per-task `CommandBuffer`s: a byte-packed `{op, entity, component_id, bytes}` stream,
   which is simple because components are POD (cf. bevy `CommandQueue`). They are applied after
   the parallel-for or at the end of the system. For determinism, which bevy's
   `ParallelCommands` explicitly gives up, key each buffer by its chunk index and apply buffers
   in chunk order, not thread-completion order. The result is then independent of thread count.
   New entity ids come from `reserve(&self)` (recommendation 1).
9. **Out of scope for v1, revisit later.** Sparse-set storage, relationships/pairs, observers,
   per-row `added` ticks, table compaction, and freeing tables when a module unloads (R3.2).
