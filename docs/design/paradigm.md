# Development paradigm

Resolves the map ticket "Design: luna development paradigm and refactor plan" (#121, map #115). Requirements R11.1–R11.3, and through them R2, R3, R6, R7, R9, R10. Evidence: [engine paradigms](../research/engine-paradigms.md) (ENG §n), [gameplay paradigms](../research/gameplay-paradigms.md) (GAME), [extension paradigms](../research/extension-paradigms.md) (EXT), [audit of luna](../research/luna-architecture-audit.md) (AUDIT §n) and [physics on luna](../research/physics-on-luna.md) (PHYS §n). Decision records: ADR 0010–0022.

This document is the rulebook for every line of engine, gameplay and extension code. Other engines were read as evidence of what works and what it costs; the rules below are chosen for luna's own goals: an archetype ECS with POD components and parallelism by id and row range, hot-plug modules over a C ABI, a GPU-driven render graph on Vulkan and WebGPU, scripting over C, agents through MCP with progressive disclosure, wasm32 in the browser, determinism, and Jolt-level physics.

Where this document says "today", it describes the code at the commit of the audit; section 20 lists the tickets that move the code to the paradigm. Until a ticket lands, the code and its design document describe what is built, and this document describes the target.

## 0. The paradigm in twelve rules

1. **A minimal core, and everything else is a module.** The core is the ECS, the schedule, the module host and the ABI. Renderer, physics, UI, platform, gameplay features and third-party extensions are all modules under one contract: one manifest, one ABI, one lifecycle, one set of rules. How a module is built (static Rust, hot native, wasm), what it is granted and when it needs a restart are properties of the module, not kinds of module (§2, ADR 0010).
2. **The World holds all observable state, and all of it is reflected.** Components, singleton entities, blobs, event channels, symbols and the hierarchy. Rust-only resources leave the World. A module may keep a private cache that it can rebuild from the World (§3, ADR 0011).
3. **One handle: `Entity`.** Every reference that crosses a module boundary is an `Entity`, including shared resources (meshes, materials, textures, shapes, fonts, themes). Subsystem ids stay inside their module (§4, ADR 0012).
4. **Private stores follow changes.** A module cache syncs in from change logs and out through its own active lists. No per-frame scan of every entity, no hidden copies (§3.3, §7, ADR 0013).
5. **Writes are marked, ticks are per system.** A write term stamps only rows that were written; one tick per system run; old ticks are clamped (§7, ADR 0013).
6. **Events are records in channels.** No observers or hooks across modules; readers pull at a known point in a known order (§8, ADR 0005).
7. **Every system declares what it touches and where it runs.** Stage, labels with `before`/`after`, reads and writes. Order is a stable function of the declarations, so reload never reorders. Systems run one after another; parallelism is row ranges inside a system (§9, ADR 0014).
8. **Simulation runs in the fixed step and is deterministic.** Fixed-step stages, seeded randomness in the World, intents for side effects, deterministic spawn ids, a World snapshot as the one save, rollback and replay primitive (§9.2, §13, ADR 0019).
9. **Modules talk through data, versioned APIs and capabilities.** Never through each other's Rust functions or memory. Per-frame calls go through versioned API tables brokered by the host; agents and tools go through JSON capabilities (§10, ADR 0015).
10. **GPU work from outside the renderer is data.** Buffers, textures and passes are entities placed in named render slots; RHI handles never leave the renderer (§16.1, ADR 0017).
11. **Every feature is reachable from Rust, C, hot modules, scripts and agents**, through the same World data and the same API tables, with one status table and one naming scheme (§14, §15, ADR 0020).
12. **Every rule has a check.** A test, lint or perf gate keeps it true (§18).

## 1. Goals and what they force

| Goal | What it forces on the paradigm |
|---|---|
| Archetype ECS, POD components, parallelism by id and row range (R2) | data and behaviour separate; components are plain bytes with descriptors; no per-entity virtual calls; structural changes deferred and applied in chunk order |
| Hot-plug modules (R3) | all persistent state outside module code; no pointers into module memory; order and data that survive unload; one contract for every module |
| GPU-driven render graph on Vulkan and WebGPU (R5) | CPU work proportional to changes; extensions describe GPU work as data; no callbacks into the frame |
| C ABI and scripting (R7) | everything expressible as integers, byte ranges and JSON; reflection is the data schema; behaviour is systems registered over queries |
| Agent-first MCP (R6) | every piece of state reachable through generic reflection; verbs as capabilities; progressive disclosure through four static tools (ADR 0003) |
| wasm32 in the browser (R1.2) | no thread affinity; parallelism that degrades to serial; no blocking waits |
| Determinism | fixed step; ordered merges; no wall clock or unseeded hashing in simulation; deterministic ids |
| Jolt-level physics (R9, R11.3) | the simulation keeps its dense side world; the World describes it; sync cost follows changes (PHYS §6) |

Rejected outright, with the evidence: garbage-collected object graphs, class hierarchies with virtual dispatch as the extension model, immediate callbacks and observers across modules, a render or server thread as the core model, a second ECS world for rendering, a multi-threaded system scheduler as the default, Rust-ABI plugins, fibers, shared globals between modules, script-per-object update models and coroutines as simulation state (ENG §12 "What does not fit", GAME "Reject").

## 2. The core and the modules

### 2.1 The core

The core is four things, and only these:

| Core part | Crate | What it is |
|---|---|---|
| ECS | `luna-ecs` | World, entities, components, tables, queries, commands, change ticks and logs, blobs, event channels, symbols, singleton entities, the hierarchy, snapshots |
| Schedule | `luna-ecs` (schedule), `luna-app` (wiring) | stages, the fixed-step group, labels and ordering, declared access, the debug access guard |
| Module host | `luna-app` | manifests, dependency resolution, load / unload / reload, ownership of registrations, faults, the capability catalog, the API broker, the invoke boundary, grants and limits, native and wasm loaders |
| ABI | `luna-abi` | the machine-readable description of every host function, the status table, the hot-module SDK; the C API in `luna-capi` is generated from the same description for in-process embedders |

The core is not a module. It has no manifest, cannot be disabled and changes only with a restart. It registers its own capabilities (`ecs.*`, `module.*`, `schedule.*`) under the owner name `luna.core`, which `module.list` shows as the core.

### 2.2 Libraries

Some crates do not touch the World: `luna-rhi`, `luna-render-graph`, `luna-platform`, `luna-physics`, `luna-physics-hair`, `luna-text`, `luna-vgeo`. They are plain Rust libraries that a module wraps. They are neither core nor modules, and nothing outside the module that wraps them sees their types (a `BodyId`, an RHI `BufferHandle`, a `FontId`). A library may keep its own Jolt-style or Godot-style internals; the paradigm applies at the module boundary.

### 2.3 Modules: one contract

A **Module** is the unit of everything else: the renderer, physics, UI, platform, the agent link, scenes and assets, gameplay building blocks, a game's features, a script host and each script it loads, and third-party extensions. "Extension" is not a separate concept: an extension is a module that someone other than the engine wrote.

Every module, whatever its build:

- has a **manifest** (§10.1) that the host reads before running any of its code;
- owns a **data contract**: the components, channels, blob names, symbols and singleton entity it registers;
- registers **systems** with declared access, labels and a stage (§9);
- may provide and use **API tables** (§10.3) and must register **capabilities** for what it does (§15);
- may keep a **cache** it can rebuild from the World, and may leave a **state blob** in the World on unload (§3.3);
- follows the same **lifecycle**: resolve, load, run, unload, reload; and the same **fault** rules (§10.6);
- is checked by the same **tests** (`luna_app::testing::check_module`, §18).

What differs between modules are three properties in the manifest:

| Property | Values | Effect |
|---|---|---|
| `build` | `static` (Rust, linked into the binary), `native` (a `cdylib` loaded from a file), `wasm` (a `.wasm` file run by wasmi on every target) | how code is loaded; static modules call the host through the same API tables via generated Rust facades, hot modules through the host table or wasm imports |
| `grants` | permissions (§10.4) | what the module may touch; enforced by the sandbox for `wasm`, checked at the host boundary for all |
| `restart` | derived from `build`: `static` modules can be disabled and enabled while running but need a process restart for new code; `native` and `wasm` modules reload code while running | when new code can take effect |

A **Plugin** stays what R3.4 says: a named bundle of modules enabled and disabled together (the engine's default plugin, a game's plugin, an "experience" that lists the modules of one game mode, GAME item 16).

### 2.4 Where today's engine treats modules differently

Every difference between "engine modules" and "hot modules" found in the code, and the rule and ticket that removes it. Ticket ids are those of §20.

| # | Today | Rule | Removed by |
|---|---|---|---|
| D1 | Hot modules cannot read input, time, actions or settings: they live in Rust resources (`luna/src/lib.rs:39-40`, `luna-abi/src/lib.rs:68-141`) | singletons are entities (§5); input is singleton components and a channel (§16.5) | R11-06, R11-15, R11-27 |
| D2 | Static systems declare no access; hot systems declare terms in JSON (`schedule.rs:5-14`, `hot/mod.rs:255-305`) | every system declares access through one `SystemDesc` (§9.4) | R11-10, R11-15 |
| D3 | Hot systems can read other entities, events and blobs only in `invoke`, not inside a system (`hot/mod.rs:546-551`) | declared reads are available in chunk callbacks to every module (§9.4) | R11-15 |
| D4 | Hot systems cannot use `changed` filters (`hot/mod.rs:290`); C can | one query description everywhere | R11-15 |
| D5 | Hot modules have no manifest, version or dependencies; the name is the file stem (`docs/design/modules.md` "Manifest") | one manifest, a `module.toml` sidecar for hot modules (§10.1) | R11-14, R11-26 |
| D6 | Static modules keep state freely in resources and `self`; hot modules are told to keep none (ADR 0001) | one rule for all: World data plus a rebuildable cache and an optional state blob (§3.3) | R11-14, R11-24, R11-29 |
| D7 | Static modules call each other's Rust functions and types (`luna_ui::set_screen_size` from the facade, physics uses `luna_renderer::Transform` and the `Renderer` resource) | modules meet through data contracts and API tables only; module crates depend on each other only through their `contract` feature (§10.3, §18) | R11-16, R11-20, R11-23, R11-24 |
| D8 | Static modules can add work to the render frame only by being wired into the renderer (`gpu.rs:1840,1884,1913`); hot modules cannot at all | GPU work from any module is data in render slots (§16.1) | R11-28, R11-34, R11-40 |
| D9 | Static modules' capability handlers get `&mut App` and can do anything; hot modules get a restricted `invoke` | every capability handler runs in the exclusive class with one context type and the module's grants (§10.4) | R11-14, R11-26 |
| D10 | Hot modules cannot call capabilities or engine services (raycast, create bodies) | API tables and `invoke_async` for every module (§10.3, §10.5) | R11-20, R11-21, R11-39 |
| D11 | A hot module's negative status faults it; a C system's status is dropped (`luna-capi/src/ecs.rs:282-291`); a static module's panic aborts the frame | one fault rule: panic, trap, error status or limit faults the module, whatever its build (§10.6) | R11-14, R11-22 |
| D12 | Faults do not cascade; dependents keep running (`app.rs:59-60`) | dependents are suspended while a dependency is faulted or disabled (§10.6) | R11-14 |
| D13 | wasm modules get every host function and no limits; static modules too | grants for every module; sandbox, fuel and memory limits for `wasm` (§10.4) | R11-26 |
| D14 | Systems outside modules: the demo adds systems straight to `app.schedule` (`luna-demo/src/lib.rs:60-65`); the facade runs input, actions, UI sizing and agent pumping outside the schedule (`luna/src/lib.rs:27-49`) | no code runs in the frame outside a module system; the runner only hands platform data to the host (§9.7) | R11-14, R11-21, R11-23 |
| D15 | Reload moves a module's systems to the end of their stage (AUDIT §3); static modules are not reloaded, so they keep their place | order is a stable function of declarations (§9.3) | R11-10 |
| D16 | C modules from `luna_module_begin` get version `0.0.0` and no dependencies | the same manifest as JSON (§10.1) | R11-22 |
| D17 | Three status tables (C, hot ABI, JSON-RPC) | one status table (§15.3) | R11-02 |
| D18 | Static modules own `Option<Entity>` UI trees, request components exist only for C and hot modules (`luna-ui/src/tree.rs:39-113` vs `components.rs:231-246`) | the hierarchy is core data edited through one API from every side (§6) | R11-09, R11-17 |
| D19 | UI kinds can be added only in Rust (`const KINDS`, `kinds.rs:8`; `UiNames` resource) | kinds and names are World data (§16.3) | R11-29 |
| D20 | Disabling a static module leaves its resources in the World and each module decides their fate (AUDIT §3) | unload drops the cache and may write a state blob; nothing else (§10.6) | R11-14 and each module ticket |

## 3. Object model and data ownership

### 3.1 What the World holds

The World is the single place for observable state. Everything in it has a descriptor, so Rust, C, hot modules, scripts, agents, snapshots and reload migration see the same thing:

| Kind | What | Reflected by |
|---|---|---|
| Component | POD value on an entity, `ComponentDesc` (`luna-ecs`) | `ecs.get`, `ecs.query`, C `luna_entity_*`, host `get`/chunks |
| Singleton entity | an entity registered under a name, holding a module's settings and global state (§5) | same as any entity; `ecs.singleton.get` |
| Blob | variable-size bytes on an entity under a registered name (ADR 0006) | `ecs.get`, `luna_blob_*`, host `blob_*` |
| Event channel | bounded ordered log of POD records with payloads (ADR 0005) | `ecs.events`, `luna_events_*`, host `events_*` |
| Symbol | an interned name, `u32`, in the World's symbol table (§5.2) | `ecs.symbols`, `luna_symbol_*`, host `symbol_*` |
| Hierarchy | ordered parent and child links maintained by the World (§6) | `ecs.children`, `ecs.attach`, C, host |

The typed Rust resource map (`World::insert_resource`) leaves the World (R11-44). A Rust value that is not POD is either a cache inside a module (§3.3) or does not belong in the engine.

### 3.2 Who owns which names

- Each component, channel, blob name and symbol namespace is **owned** by the module that registers it first; that module's crate name prefixes it (`luna-physics-module::RigidBody`). Ownership is the module's **data contract**. It never unregisters: data stays when the code goes (`docs/design/modules.md` "What unload does").
- Any module may **read** reflected data. A module **writes** data it owns, and data of another module only where that module documents the component as an input (a game writes `luna-scene::Transform`, `luna-physics-module::Velocity`). Writes to another module's data need the grant `world.write:<owner>` (§10.4).
- Components are **inputs** or **outputs**. Inputs are written by users and read by the owner's systems; outputs are written by the owner and overwritten if anyone else writes them (`UiRect`, `PhysicsBody`, `GlobalTransform`). Each design document lists which is which; the descriptor carries a flag (`output`) so `ecs.set` and `ui.set` reject writes to outputs with `DENIED`.
- A component may be **managed** (its fields change only through a core API, like the hierarchy links) or **transient** (not saved in snapshots: caches, per-frame outputs). Both are descriptor flags.

Swappable implementations follow from this: a contract module may be replaced by another module that registers the same names and the same API table (ENG §12 "What fits" 9).

### 3.3 Module caches and private stores

A module may keep a **cache**: anything derived from the World that makes its work fast. The physics side world, GPU buffers and pipelines, broadphase trees, glyph atlases on the GPU, layout pre-order arrays, the shaped-paragraph cache. Rules:

1. **The cache lives in the module instance, never in the World.** For a static module it is the module struct and the state its systems own; for a hot module it is its own memory. The host owns the instance, so API calls into it (§10.3) and the module's systems reach it without a World lookup and without `remove_resource`/`insert_resource` reboxing (AUDIT §11).
2. **The World must be able to rebuild the cache** ("cold" rebuild). Loading a module with an empty cache and the World as it is must produce the same observable behaviour, up to the simulation state that the module documents as exact-only (physics contact cache and warm starting).
3. **A module may leave one or more state blobs** on its singleton entity when it unloads (`luna-physics-module::state`), and read them back when it loads, to continue exactly ("warm" rebuild). A state blob is World data: it survives reload, appears in snapshots, and C, scripts and agents can read it. This replaces Rust-only snapshot resources such as `PhysicsSnapshot` and supersedes ADR 0001's "no state of their own" for hot modules, which now follow the same rule.
4. **Sync in from change logs.** A cache follows the World through `track_changes` / `read_changes` on the components and blobs it mirrors. It looks only at logged entities. A reader that fell behind (`None`) rebuilds from a full pass once.
5. **Sync out through the cache's own active list.** When a module writes results back (physics poses, UI outputs), it walks the entities its cache knows changed (Jolt's active bodies, the UI's dirty nodes), resolves component ids once and writes with marked writes. Its own writes are not mistaken for user edits: it reads the logs up to the point where it writes, writes, then moves its cursors past its own entries (PHYS §5.7).
6. **No full scans per frame.** A system that visits every entity of a kind every frame when nothing changed is a bug, unless the work is the point (a simulation step over awake bodies, culling on the GPU). Perf gates catch it (§18).
7. **Keys back to the World are entities.** A cache keys by `Entity` and stores the entity in its own records (Jolt's `user_data`), so no side map from cache ids to entities is needed.

### 3.4 Data, not callbacks, for configuration

A module's configuration is components on its singleton entity (`PhysicsSettings`, `RenderSettings`, `UiSettings`), read through the change log. Not constructor structs, not constants changeable only through a capability, not resources read once at load (AUDIT §10 "Configuration"). A capability that changes settings writes the component.

## 4. Ids and handles

- **`Entity` is the only handle that crosses a module boundary**: in component fields, blobs, event records, API arguments, capability JSON and the C API. Shared resources are entities (ADR 0006, extended by ADR 0012): meshes, materials, textures, render targets, GPU buffers and passes, physics shapes and group filters, fonts, themes, style boxes, assets, prefabs, state-machine definitions.
- **Subsystem ids stay private**: `BodyId`, RHI handles, render-graph resource ids, glyph-atlas slots, `FontId`. A module maps entity to private id in its cache.
- **Caller-chosen keys and `u32` indices go away**: strand keys, dynamic-mesh keys, `u32` mesh, material, texture and shape indices (AUDIT §10 "Handles").
- **"None" is entity 0** (`LUNA_NULL_ENTITY`, `Option<Entity>` niche). No "+1" encodings (`luna-capi/src/physics.rs:41-47`); enumerations use explicit named values.
- **Generations are capped at 21 bits.** A slot whose generation would pass 2^21 − 1 is retired and never reused, so `Entity::to_bits()` is always below 2^53 and every JSON client, JavaScript included, reads it exactly (AUDIT §4 "Gaps"). Cost: one retired slot per two million reuses.
- **Typed views of an entity** in Rust are zero-cost newtypes (`MeshRef(Entity)`) where a module wants type checking; on the wire they are entities.
- **Stable identity across files** is a GUID component (`luna-scene::Guid`), mapped to entities when a scene or asset is loaded (§11). Entity ids are not stable across sessions.

## 5. Singletons and symbols

### 5.1 Singleton entities

- A **singleton** is an entity registered under a name: `World::singleton(name) -> Entity` creates or finds it. Names follow module names (`luna.physics`, `luna.platform`, `luna.logic`). Every module has one singleton named after it, which holds its settings, its global state and its state blobs.
- Global state is components on singletons: time (`luna-ecs::Time`, `luna-ecs::FixedTime` on `luna.core`), window and input state (`luna-platform-module::Window`, `KeyboardState`, `PointerState` on `luna.platform`), physics settings and layer table, render settings, UI settings, the random generator of `luna.logic`.
- Because they are entities, singletons need no second mechanism: reflection, change logs, snapshots, `ecs.get`, C and host functions all apply (GAME item 7; `docs/design/ecs.md` already promised this).
- A system reads a singleton through its declared access; Rust gets `Single<T>` / `SingleMut<T>` parameters that resolve the entity and column once per run.
- A singleton belongs to its module: another module writes it only through documented inputs or the owner's capabilities and APIs (Godot's warning about autoloads that "invade" other objects' data, GAME item 7).

### 5.2 Symbols

- A **symbol** is a `u32` naming an interned string, held in the World's symbol table (a blob on the `luna.core` singleton). Symbols replace private intern tables: UI names and kinds (`UiNames` resource today), action names, tags, state names, event kinds.
- Interning is deterministic: ids are assigned in first-interned order, so a snapshot carries the table and restores it before any data that refers to it.
- Dotted names form a hierarchy (`status.burning` under `status`); the table precomputes each symbol's parent so tag queries can match a subtree (§12.3).
- Reflection shows a field declared as kind `symbol` as its string to agents and in JSON; C and hot modules see the `u32` and resolve it with `symbol_name` / `symbol_intern`.

## 6. Hierarchy and relationships

- **The hierarchy is core data**: the managed component `luna-ecs::Hierarchy { parent, first_child, last_child, next_sibling, prev_sibling: entity }`, ordered siblings, maintained by the World (ADR 0016).
- **One editing API on every side**: `World::attach(child, parent, before)`, `detach`, `move_before`, and through `Commands`, the host functions `attach` / `detach` (deferred), C `luna_entity_attach` / `_detach`, and capabilities `ecs.attach`, `ecs.detach`, `ecs.children`. Queries cannot take write access to `Hierarchy` (`AccessConflict` at build), so the links cannot be corrupted.
- **Linked despawn** is done by the World: despawning an entity despawns its subtree, in pre-order, with blobs. `detach` first to keep children. No hooks are involved.
- **Traversal**: `children(e)`, `ancestors(e)`, and a pre-order iterator; modules that need fast traversal keep a pre-order cache rebuilt from the `Hierarchy` change log (the UI already does, `docs/design/ui.md` §3.4).
- **Transforms and visibility are not core.** `luna.scene` owns `Transform` (local), `GlobalTransform` (output) and `Visibility` / `InheritedVisibility`, and propagates them down the hierarchy in its own labelled systems from change logs (§9.2, §16.6). The UI keeps its own geometry (`UiPlace`, `UiRect`, `UiGlobal`) on the same links.
- **Other relationships are entity fields**, not a relationship feature: a joint names its two bodies, an effect names its target, a state machine names its definition. A module that needs the reverse lookup keeps it in its cache (PHYS §5.5). Flecs-style pairs and wildcard queries are deferred until a profile asks (GAME "Fit").

## 7. Change detection, unified

One mechanism with two views, fed by the same marking:

- **Write marking.** A query term with write access hands out `Mut<'_, T>` in Rust, which marks its row on the first `DerefMut`. Raw chunk callbacks (C, hot modules, scripts) choose per term: `write` stamps every handed-out row (they cannot be intercepted), `write_marked` stamps only the rows the callback marks (`mark_changed(run, row)` or a byte per row in a provided mask). `get_mut`, `insert`, `remove`, blob sets and commands mark what they touch. Today every `&mut` row is stamped, which costs 2.7× a read pass and floods change logs (AUDIT §2).
- **View 1, ticks: "changed since my last run".** Each row keeps a changed tick per component; `changed::<T>()` filters compare with the system's last run. Used by systems that run over a set and want to skip unchanged rows.
- **View 2, change logs: "which entities changed".** Per component and per blob name, opt-in, bounded, read with cursors, recording the kind (inserted, written, removed or despawned). Used by every cache sync and by reactions to additions and removals ("on add" is reading `inserted` entries of a log; no hooks).
- **One tick per system run.** The World's tick advances once per system run, capability invocation and C or host call batch; every write inside takes that tick. Today every `get_mut` takes a fresh tick (100,000 per 100k-entity loop, AUDIT §2).
- **Tick clamping.** Every 2^20 ticks the World clamps row ticks and systems' last-run ticks older than 2^30 to `current − 2^30`, so `is_newer` stays correct forever. A clamped row reads as "not changed since any live reader's last run".
- **Which view each subsystem uses** is fixed: caches and GPU uploads use logs (physics, renderer, UI, text measurement, scene propagation, a11y); gameplay filters use ticks or logs as the author likes. A subsystem never diffs every entity against its cache (AUDIT §10 "Change detection").

## 8. Events

- **Channels are the event mechanism** (ADR 0005): bounded, ordered logs of POD records with optional payloads, named by the record's descriptor, read with cursors, `Missed` when a reader falls behind. Engine modules use them for everything that is an edge, not a state: input events, contacts and triggers, UI events, timers, state changes, asset readiness, invoke results.
- **No observers, no hooks, no signals across modules.** A function pointer into module code dies with a reload, cannot run inside a parallel query and leaves nothing for C or an agent to observe (ADR 0005, GAME "Reject"). A module may still call closures of its own crate while draining a log (`luna_ui::on`), since closure and owner unload together.
- **Reactions to data changes** are change-log readers (§7). They run in the reader's own system at its stage.
- **Order.** Records are appended in send order. Sends from a parallel query go through `Commands` and land in chunk order, so a channel's content is identical for any thread count. Modules that produce events on worker threads (physics contacts) buffer them and sort by a stated key before sending (PHYS §5.3).
- **Latency.** A reader after the sender in schedule order sees an event in the same frame (or fixed step); a reader before it sees it in the next one. The design document of each producer says at which label it sends.
- **Re-entrancy.** None: a send never runs code. A reader that reacts by sending more events sends them to the log; a later reader picks them up. There is no dispatch loop to bound.
- **Intents for side effects.** Simulation code that wants something to happen once (a sound, a decal, a UI toast, a log line) sends an intent record to a presentation channel; one presentation system consumes it (GAME "What makes gameplay code fast" 3). This is the single call site where budgeting, deduplication and the prediction guard (§13.4) live.
- **Commands are not events.** Structural changes go through `Commands`; requests to a module (spawn this UI kind, connect these joints) are components or API calls, not event records, because they must be applied exactly once by their owner.
