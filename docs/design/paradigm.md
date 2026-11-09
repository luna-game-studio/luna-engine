# Development paradigm

Resolves the map ticket "Design: luna development paradigm and refactor plan" (#121, map #115). Requirements R11.1–R11.3 and R11.1a (modules are the extension unit), and through them R2, R3, R6, R7, R9, R10. Evidence: [engine paradigms](../research/engine-paradigms.md) (ENG §n), [gameplay paradigms](../research/gameplay-paradigms.md) (GAME), [extension paradigms](../research/extension-paradigms.md) (EXT), [audit of luna](../research/luna-architecture-audit.md) (AUDIT §n) and [physics on luna](../research/physics-on-luna.md) (PHYS §n). Decision records: ADR 0010–0022.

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
| Schedule | `luna-ecs` (schedule), `luna-app` (wiring) | stages, the `Fixed` stage, labels and ordering, declared access, the debug access guard |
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
| D5 | Hot modules have no manifest, version or dependencies; the name is the file stem (`docs/design/modules.md` "Manifest") | one manifest, a `<stem>.toml` sidecar for hot modules (§10.1) | R11-14, R11-26 |
| D6 | Static modules keep state freely in resources and `self`; hot modules are told to keep none (ADR 0001) | one rule for all: World data plus a rebuildable cache and an optional state blob (§3.3) | R11-14, R11-24, R11-29 |
| D7 | Static modules call each other's Rust functions and types (`luna_ui::set_screen_size` from the facade, physics uses the `Renderer` resource; `Transform` moved to `luna-scene` in R11-16) | modules meet through data contracts and API tables only; module crates depend on each other only through their `contract` feature (§10.3, §18) | R11-16, R11-20, R11-23, R11-24 |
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
| Symbol | an interned name, `u32`, in the World's symbol table (§5.2) | `ecs.symbol.list`, `luna_symbol_*`, host `symbol_*` |
| Hierarchy | ordered parent and child links maintained by the World (§6) | `ecs.child.list`, `ecs.attach`, C, host |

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

**As built (R11-06).** `World::intern(name) -> Symbol` (interning `a` before `a.b`), `symbol(name)`, `symbol_name`, `symbol_parent` and `symbols()` (id order); `World::singleton(name) -> Entity` creates or finds an empty entity and `find_singleton` / `singletons()` look without creating; a despawned singleton is created again on the next `singleton` call. The table and the singleton list are World fields, not a blob on `luna.core`; the snapshot (R11-19) writes them. There is no `symbol` field kind yet: fields holding symbols are `u32`. Agents read them with `ecs.symbol.list` (the verb rule of §15.2 rules out `ecs.symbols`) and `ecs.singleton.get`; hot modules with host `singleton`, `symbol_intern`, `symbol_name` (ABI 2.1); C with `luna_singleton_get`, `luna_symbol_intern`, `luna_symbol_name`. Each module moves its state onto its singleton in its own ticket; the first is `luna.physics`'s layer table (R11-12, `docs/design/physics.md` "Layers, pair rules and settings").

**As built (R11-29).** `World::new` interns the empty name first, so symbol 0 is `""` and a zeroed symbol field names nothing, as entity 0 does; `ecs.symbol.list` starts with it. `luna.ui` keeps no intern table of its own: kinds, theme types and items, event kinds and locales are World symbols.

## 6. Hierarchy and relationships

- **The hierarchy is core data**: the managed component `luna-ecs::Hierarchy { parent, first_child, last_child, next_sibling, prev_sibling: entity }`, ordered siblings, maintained by the World (ADR 0016).
- **One editing API on every side**: `World::attach(child, parent, before)`, `detach`, `move_before`, and through `Commands`, the host functions `attach` / `detach` (deferred), C `luna_entity_attach` / `_detach`, and capabilities `ecs.attach`, `ecs.detach`, `ecs.child.list`. Queries cannot take write access to `Hierarchy` (`CONFLICT` at build), so the links cannot be corrupted.
- **Linked despawn** is done by the World: despawning an entity despawns its subtree, in pre-order, with blobs. `detach` first to keep children. No hooks are involved.
- **Traversal**: `children(e)`, `ancestors(e)`, and a pre-order iterator; modules that need fast traversal keep a pre-order cache rebuilt from the `Hierarchy` change log (the UI already does, `docs/design/ui.md` §3.4).
- **Transforms and visibility are not core.** `luna.scene` owns `Transform` (local), `GlobalTransform` (output) and `Visibility` / `InheritedVisibility`, and propagates them down the hierarchy in its own labelled systems from change logs (§9.2, §16.6). The UI keeps its own geometry (`UiPlace`, `UiRect`, `UiGlobal`) on the same links.
- **Other relationships are entity fields**, not a relationship feature: a joint names its two bodies, an effect names its target, a state machine names its definition. A module that needs the reverse lookup keeps it in its cache (PHYS §5.5). Flecs-style pairs and wildcard queries are deferred until a profile asks (GAME "Fit").
- **As built (R11-09).** `luna_ecs::Hierarchy` (named `luna-ecs::Hierarchy`, flag `managed`, fields private in Rust) is registered by `World::new` as component id 0. `World::attach(child, parent, before)`, `detach`, `move_before` return `EcsError::DeadEntity` (`NOT_FOUND`) or `InvalidLink` (`INVALID`, for a cycle or a `before` that is not a child of `parent`); `parent`, `children`, `ancestors` and `descendants` (pre-order, without the root) walk the links without allocating. An entity gets `Hierarchy` when first attached and keeps it. `despawn` of an entity holding `Hierarchy` unlinks it and despawns its subtree in pre-order, logging `Despawned` in that order. Any write term on a `managed` component (not only `Hierarchy`) fails the query build with `EcsError::ManagedWrite` (`CONFLICT`), in Rust, C and hot modules. `Commands::attach` / `detach`, the hot ops and C apply the same calls; deferred edits skip entities despawned by then, as the other deferred edits do, and a deferred attach that would break the tree panics (Rust commands) or fails the call (hot modules). The children capability is `ecs.child.list` (the verb rule of §15.2 rules out `ecs.children`); it also returns the parent. `World::insert` / `remove` and C `luna_entity_insert` / `_remove` / `_set_json` do not check flags, so raw writes can still corrupt the links. The UI uses these links since R11-17 (`docs/design/ui.md` §2.2).

## 7. Change detection, unified

One mechanism with two views, fed by the same marking:

- **Write marking.** A query term with write access hands out `Mut<'_, T>` in Rust, which marks its row on the first `DerefMut`. Raw chunk callbacks (C, hot modules, scripts) choose per term: `write` stamps every handed-out row (they cannot be intercepted), `write_marked` stamps only the rows the callback marks (`mark_changed(run, row)` or a byte per row in a provided mask). `get_mut`, `insert`, `remove`, blob sets and commands mark what they touch. Today every `&mut` row is stamped, which costs 2.7× a read pass and floods change logs (AUDIT §2).
- **View 1, ticks: "changed since my last run".** Each row keeps a changed tick per component; `changed::<T>()` filters compare with the system's last run. Used by systems that run over a set and want to skip unchanged rows.
- **View 2, change logs: "which entities changed".** Per component and per blob name, opt-in, bounded, read with cursors, recording the kind (inserted, written, removed or despawned). Used by every cache sync and by reactions to additions and removals ("on add" is reading `inserted` entries of a log; no hooks).
- **One tick per system run.** The World's tick advances once per system run, capability invocation and C or host call batch; every write inside takes that tick. Today every `get_mut` takes a fresh tick (100,000 per 100k-entity loop, AUDIT §2).
- **Tick clamping.** Every 2^20 ticks the World clamps row ticks and systems' last-run ticks older than 2^30 to `current − 2^30`, so `is_newer` stays correct forever. A clamped row reads as "not changed since any live reader's last run".
- **As built (R11-01).** `Mut<T>`, `Access::Write` / `Access::WriteMarked`, `ChangeKind` in the logs (`World::read_change_kinds`) and clamping are in `luna-ecs`; `docs/design/ecs.md` "Change ticks" has the details. Where it differs from the text above: runs are explicit (`World::begin_run` / `end_run`, called by `Schedule::run` per system and `App::invoke`); outside a run every World call takes its own tick (`spawn` and `Commands::apply` take one), which gives one tick per C call since each C function makes one World call. Raw marking is `RawChunk::mark_changed(row)` or the chunk's byte-per-row `marks` mask and marks the row in every `write_marked` term; the C ABI still offers only `read` and `write` terms; hot modules have `write_marked` and the `mark_changed` host function since R11-15. Systems' last-run ticks are not reachable from the World, so each query clamps its own: it keeps its last run as a 64-bit tick and compares against `now − 2^30` when older. A row already stamped with the current tick is not logged again.
- **Which view each subsystem uses** is fixed: caches and GPU uploads use logs (physics, renderer, UI, text measurement, scene propagation, a11y); gameplay filters use ticks or logs as the author likes. A subsystem never diffs every entity against its cache (AUDIT §10 "Change detection").

## 8. Events

- **Channels are the event mechanism** (ADR 0005): bounded, ordered logs of POD records with optional payloads, named by the record's descriptor, read with cursors, `Missed` when a reader falls behind. Engine modules use them for everything that is an edge, not a state: input events, contacts and triggers, UI events, timers, state changes, asset readiness, invoke results.
- **No observers, no hooks, no signals across modules.** A function pointer into module code dies with a reload, cannot run inside a parallel query and leaves nothing for C or an agent to observe (ADR 0005, GAME "Reject"). A module may still call closures of its own crate while draining a log (`luna_ui::on`), since closure and owner unload together.
- **Reactions to data changes** are change-log readers (§7). They run in the reader's own system at its stage.
- **Order.** Records are appended in send order. Sends from a parallel query go through `Commands` and land in chunk order, so a channel's content is identical for any thread count. Modules that produce events on worker threads (physics contacts) buffer them and sort by a stated key before sending (PHYS §5.3).
- **Header.** Besides `seq`, every event records the fixed step it was sent in and a `resimulating` flag (§13.4), so presentation readers can skip effects of a rollback re-run.
- **Latency.** A reader after the sender in schedule order sees an event in the same frame (or fixed step); a reader before it sees it in the next one. The design document of each producer says at which label it sends.
- **Re-entrancy.** None: a send never runs code. A reader that reacts by sending more events sends them to the log; a later reader picks them up. There is no dispatch loop to bound.
- **Intents for side effects.** Simulation code that wants something to happen once (a sound, a decal, a UI toast, a log line) sends an intent record to a presentation channel; one presentation system consumes it (GAME "What makes gameplay code fast" 3). This is the single call site where budgeting, deduplication and the prediction guard (§13.4) live.
- **Commands are not events.** Structural changes go through `Commands`; requests to a module (spawn this UI kind, connect these joints) are components or API calls, not event records, because they must be applied exactly once by their owner.

## 9. The schedule

### 9.1 Stages

The schedule stays sequential (R2.3). Each stage has a contract: what is valid when it starts and what it must produce.

| Stage | Runs | Valid at start | Produces |
|---|---|---|---|
| `Startup` | once, before the module's first frame | the module's data contract registered | initial entities |
| `First` | every frame | invoke results of the last boundary | `Time`, `Window`, input singletons and the `InputEvent` channel (`luna.platform`); requests from the agent link |
| `PreUpdate` | every frame | this frame's input | UI routing against last frame's layout (`luna.ui.route`), app-state transitions (`luna.logic.app_state`) |
| `Fixed` | 0..n times per frame, one fixed step each | `FixedTime` advanced by one step | ordered around the anchor label `fixed.gameplay` (§9.2): before it the step's input snapshot, timers ticked, state machines evaluated (`luna.logic`); at it gameplay simulation (game modules); after it physics `luna.physics.sync_in` → `luna.physics.step` → `luna.physics.sync_out` → `luna.physics.events`, then transform propagation `luna.scene.propagate` |
| `Update` | every frame | the last fixed step's results; `FixedTime.alpha` | per-frame gameplay and presentation: cameras, animation, consuming intents, reading UI events |
| `PostUpdate` | every frame | the frame's gameplay writes | `luna.scene.propagate`, `luna.scene.interpolate`; UI style, layout, overlays, paint; visibility |
| `Render` | every frame | final transforms and draw data in the World | renderer extraction from change logs, render slots, submit |
| `Last` | every frame | everything of the frame | diagnostics; outgoing agent messages |

After `Last` the host runs the **invoke boundary** (§10.5): queued capability invocations, then module enable, disable, load and reload. Nothing else runs between frames.

### 9.2 The fixed step

- There is one fixed stage, `Fixed` (as Unity has one `FixedUpdate`); order inside it comes from labels, not from more stages.
- `FixedTime` (singleton component on `luna.core`): `dt` (default 1/60 s), `step` (u64 count), `accumulator`, `alpha` (accumulator / dt after the stage ran), `max_steps_per_frame` (default 4), `dropped` (steps dropped so far), `resimulating` (set during a rollback re-run, §13.4), `paused`. Changing `dt` is a write to it.
- Each frame adds `Time.delta` to the accumulator and runs `Fixed` `floor(acc / dt)` times, at most `max_steps_per_frame`; the rest of a long frame is dropped and counted. A headless App that never writes `Time` runs exactly one fixed step per `update`, which keeps today's tests and C hosts stepping deterministically.
- **The anchor.** `Fixed` has one built-in label, `fixed.gameplay`. A `Fixed` system with no `before` / `after` sits at it: after every system that declares `before("fixed.gameplay")` and before every system that declares `after("fixed.gameplay")`. Engine modules place themselves around it: the input step snapshot, timers and state machines before it; physics (`sync_in` → `step` → `sync_out` → `events`) and then transform propagation after it. Gameplay that needs this step's physics results declares `after("luna.physics.events")`. As in Unity, gameplay's fixed update runs before the physics step and collision results come after it.
- Physics' private accumulator and hair's frame `dt` go away (AUDIT §7 "Timesteps differ").
- **As built (R11-25).** `luna.physics` runs `sync_in` → `step` → `sync_out` → `events` in `Fixed` after `fixed.gameplay`, once per fixed step, and `luna.physics_hair.step` after `luna.physics.sync_out`; `Fixed` propagation runs after `luna.physics.sync_out`, before `luna.physics.events`. `App::run_fixed(n)` (over `Schedule::run_fixed`) runs the `Fixed` stage `n` times now, whatever `FixedTime` says about time or pausing; `physics.step` uses it. Details: `docs/design/physics.md` "Schedule".

### 9.3 Names, labels and order

- A system is named `<module>.<system>`, unique in the App.
- A **label** is a public order point a module exports (`luna.physics.step`, `luna.scene.propagate`, `luna.ui.layout`). A module's labels are part of its data contract and listed in its manifest.
- A system declares its stage and any number of `before(x)` / `after(x)` constraints, where `x` is one of the module's own systems or labels, or another module's **label**, never another module's private system (Flecs' warning against cross-module per-system edges, ENG §12 "What fits" 3). A constraint against a label whose module is not enabled is ignored.
- **Order** within a stage is the stable topological order of the constraints, ties broken by (module load order, registration order within the module). Load order is the dependency order resolved from manifests, ties broken by module name. Neither depends on when a module was last loaded, so a reload, a disable and enable, or a different load sequence of independent modules gives the same order (AUDIT §3 "Reload changes system order").
- A cycle is an error at registration (`CONFLICT`), reported with the cycle.
- `schedule.list` returns the resolved order per stage with each system's module, labels and access.

### 9.4 Declared access

Every system, in every build, registers a `SystemDesc`:

```
name, stage, labels, before, after,
terms: [{component, access: entity | read | write | write_marked}], with, without, changed,   // the query
reads, writes: [component | singleton component | blob name],                                 // beyond the query
sends, reads_events: [channel],
uses: [api],
parallel: bool, exclusive: bool
```

- A query-shaped system gets its chunks: in Rust `for_each*` over the declared terms, for C and hot modules `run_chunk` callbacks. A chunk callback may also `get` declared extra reads of any entity, `events_read` its declared channels, `blob_get` its declared blobs, read declared singletons, and call `chunk`-class API functions (§10.3). Writes beyond the query go through `Commands` (deferred, chunk order).
- `exclusive` systems get the whole World (Rust `&mut World`; C and hot modules the `exclusive` host class). They are for module-internal maintenance whose access cannot be listed, such as a cache rebuild after a log overflow. `module.list` and `schedule.list` show them, and the paradigm check caps their number (§18).
- **Debug access guard**: in debug builds the World checks every component, singleton, blob and channel access of a running system against its declaration and faults the module on a violation (`DENIED`). Release builds skip the check.
- Declarations are what MCP shows ("who reads and writes what"), what the guard checks, and what a later parallel scheduler would need. They never reorder systems.

### 9.5 Parallelism

- **Between systems: none.** The schedule is sequential, so the order of side effects is the declared order (R2.3, ENG §12 "What does not fit" 6).
- **Inside a system: row ranges.** `par_for_each*` splits matched rows into chunks on rayon; closures are `Fn + Send + Sync`; each chunk gets disjoint rows and its own `Commands`; buffers are applied in chunk order. `for_each_auto` picks serial below a row threshold (parallel loses below about 10k rows, AUDIT §2) and is the default form in the guides.
- **Each system's parallelism is a switch set at registration.** `SystemDesc::parallel` (default off). The system body iterates with one form (`for_each_sys` in Rust; `run_chunk` for C and hot modules); with the switch on, the schedule runs its row ranges on the pool (still serial below a small internal row threshold, where the pool costs more than it saves), with it off the system runs serially. Closures must be `Send + Sync` and C/hot callbacks thread-safe to turn it on. `schedule.list` shows each system's switch. Because ranges are merged in chunk order, the switch never changes a system's results (tested per system at 1 and 8 threads).
- **Inside a module's private work**: Jolt-style batch jobs over its own data (the physics step, layout levels), with per-worker outputs merged in a fixed order.
- **wasm32**: the same code runs serially. Nothing may need a second thread to make progress.
- **Thread classes** (§10.2) say which host and API functions a chunk callback may call.

**As built (R11-10).** `luna_ecs::SystemDesc` has every field above except `uses` (APIs come with R11-20); `reads`/`writes` hold component ids and blobs are `blob_reads`/`blob_writes`. Rust modules register with `ModuleContext::system(desc, |world, query: &mut QueryState<Q>| ..)`: the schedule keeps one `QueryState` per system (terms from `Q`) and hands it to each run; bodies iterate with `query.for_each_sys`, which the `parallel` switch turns into `for_each_auto`. `ModuleContext::add_system(stage, name, closure)` stays as the exclusive shim for systems not yet declared; the engine's own systems (renderer, physics, UI, demo) are still exclusive but keep their queries from frame to frame (the schedule's for single-query systems, their own state otherwise). C (`luna_system_add`) and hot module systems register a `SystemDesc` with their query and their existing `parallel` switch, as `exclusive` until R11-15 and R11-22 let them declare what their chunks touch beyond the query (since R11-22 C declares through `luna_system_register`, §15.4); hot modules also accept the `fixed` stage by name. The module's rank is its position in the App's module list (dependency order, then registration order), not a sort by name: independent modules registered in a different sequence order differently. Constraints naming a system match systems of the same module only; labels are not yet listed in manifests (R11-14). A cycle is `ModuleError::Ecs(EcsError::OrderCycle)`, `CONFLICT` at the capability boundary. The guard faults the module through `App::update` (unload, state `faulted`); a system outside any module is removed instead. Event headers are in Rust `Event` and `ecs.events`; the C and hot `events_read` headers do not carry them yet (ABI additions in R11-15 and R11-22). The `fixed.gameplay` anchor is a node of the `Fixed` sort that is not a system; unconstrained `Fixed` systems carry its label implicitly (`schedule.list` does not show it in their `labels`); no engine module runs in `Fixed` yet (physics moves there in R11-25, timers in R11-18). `schedule.list` lists every stage, including empty ones. Details: `docs/design/ecs.md` "Resources and schedule".

**As built (R11-15).** Hot `register_system` takes the whole `SystemDesc` as JSON (stage, labels, `before`/`after`, terms including `write_marked`, `with`, `without`, `changed`, `reads`, `writes`, blobs, channels, `parallel`) and hot systems are no longer exclusive, so the debug guard checks them and `schedule.list` shows their access. ABI 2.3 adds the chunk-class host functions `read_component`, `read_blob`, `read_events` (whose header carries `step` and `resimulating`), `find_singleton` and `mark_changed`; `get`, `blob_get` and `events_read` stay invoke-only and are deprecated. Each hot system builds its layout table once at registration (sizes and what its declaration allows per component, channel and blob), and chunk host calls check it in every build: undeclared data is `DENIED`, which faults the module. A chunk may not read a component its query writes (another thread may be writing other rows of it). A system declaring a write to a managed component, or to an output component its module did not create, fails registration with `DENIED`; output and managed writes in invokes and exclusive API calls are checked since R11-26 (§10.4). With the `parallel` switch on, native hot systems use the pool only from 32,768 matched rows (the `for_each_auto` threshold); marked rows of pooled parts are stamped afterwards in chunk order. Hot systems cannot be `exclusive` (no use yet). Details: `docs/design/modules.md` "Declared access".

### 9.6 Deterministic spawn ids

- Serial code gets real ids from the allocator at once, in a deterministic order (the free list is LIFO, filled in despawn order).
- `Commands` in parallel chunks hand out **provisional ids** (a chunk-local index with a reserved bit) that may be stored in other records of the same buffer. When the buffers are applied in chunk order, each provisional id gets a real id, and every `entity` field in that buffer's records (components, events, entity-list blobs) is remapped through the descriptors.
- A provisional id must not escape its buffer (written straight into a column or kept in a cache); debug builds check the entity columns a system wrote for the reserved bit.
- Commands become recorded data (an op, ids and component bytes) instead of boxed closures, which also removes an allocation per command (AUDIT §2).
- **As built (R11-13).** Generations stop at 2^21 − 1 and a slot is retired after its last one (`entity_bits_stay_below_2_pow_53`). `Commands` records ops (insert typed or raw, remove typed or raw, despawn, set blob, attach, detach, event) with their bytes in one buffer; `push` with a closure is gone. A provisional id is bit 63 plus the buffer-local index. `apply_all` gives every buffer's provisional ids real ids in buffer order before running any op, so the ids depend on row order and the free list, not on where the rows were cut into chunks; entity fields of inserted components (typed and raw) and of event records are remapped through their descriptors. Not built: the debug check of written entity columns for the provisional bit, and remapping inside blobs and event payloads (untyped bytes, no entity-list blob kind yet). Gate in `cost.rs`: insert+remove of a tag and spawn+despawn through serial commands cost at most 1.2x the direct calls (measured 1.11–1.15x and 1.08–1.09x pinned to P-cores).

### 9.7 The frame loop

- The runner (`luna::run` natively and in the browser, `luna_app_update` from C) does two things per frame: it hands the platform's queued window and input events to the platform module's queue, and it calls `App::update`, which runs the stages and then the invoke boundary.
- Input publication, action updates, UI screen sizing and agent pumping move into module systems (`luna.platform` in `First`, `luna.ui` reading the `Window` singleton, `luna.agent_link` in `First` and `Last`). The facade calls no module's functions (AUDIT §5, D14).

**As built (R11-23).** `luna.platform` lives in `luna-platform-module`. The runner hands it a `PlatformFrame { input: Option<Input>, time }` resource (`luna::step(app, frame)` inserts it and calls `App::update`; `luna_platform_step` hands `input: None`, which carries the last input over). The exclusive `First` system `luna.platform.ingest` applies simulated input, updates `Actions`, publishes `Input` and `Time` (still resources until R11-27, which replaced `Input` and `Actions` with World data, §16.5), writes `luna-ecs::Time` on `luna.core` and the `luna-platform-module::Window { width, height, scale }` component (logical size) on the `luna.platform` singleton. `luna.ui.screen` (`PreUpdate`, exclusive) sizes the screen roots from it; `luna-ui` depends on `luna-platform-module` for the type until the `contract` features exist (R11-44). With `luna.platform` disabled nothing is published. The facade calls no UI function. Since R11-21 it calls no agent link function either: `luna::step` is `insert_resource(frame)` plus `App::update` (§10.5).

## 10. Modules

### 10.1 Manifest

One manifest shape for every module. Static modules return it from `Module::manifest`; hot modules ship it as `<file stem>.toml` next to the file (`spin.toml` beside `spin.wasm` or `libspin.so`), read before the code is loaded; C and script modules pass it as JSON to `luna_module_begin`.

```toml
name = "game.combat"            # unique; <owner>.<area>
version = "0.3.1"               # semver
abi = "2.4"                     # host ABI major.minor it needs (major must match, minor at least)
build = "wasm"                  # static | native | wasm (filled in by the host for static)
determinism = "threads"         # none | threads | platform (§13.3)

[[requires]]                    # modules that must be enabled first, with semver ranges
name = "luna.physics"
version = "^1.0"

[provides]
labels = ["game.combat.resolve"]
apis = [{ name = "game.combat.v1", minor = 2 }]

[uses]
apis = [{ name = "luna.physics.query.v1", minor = 0 }]

[contract]                      # the data it owns; registration still happens in load
components = ["Health", "Hit"]
channels = ["HitEvent"]
blobs = ["loadout"]

[grants]                        # §10.4
world_write = ["luna.scene", "luna.physics"]
invoke = ["physics"]
gpu = false

[limits]                        # wasm only
fuel_per_frame = 200_000_000
memory_mb = 64
```

- Resolution reads manifests only: names, versions, ABI, API providers, grants and dependency cycles are checked before any module code runs. A module whose requirements fail is not loaded and reports why.
- The `contract` lists are checked against what `load` registers, so `module.list` can show a module's data contract while it is disabled.

**As built (R11-14), static modules.** `luna_app::ModuleManifest` has `name`, `version`, `build` (`Build::Static`; the host sets `Native` or `Wasm` for hot modules), `determinism`, `requires` (`Requirement { name, version }`, the version a semver range), `provides` (`labels`, `apis` as `ApiRef { name, minor }`), `uses` (`apis`), `contract: Option<Contract>` (`components`, `channels`, `blobs`), `grants` (`Grants` with the fields of §10.4) and `docs` (the module's documentation directory, `crates/<crate>/docs`, unset until R11-45). `ModuleManifest::new(name, version)` builds the defaults; `requires`, `provides_label`, `provides_api`, `uses_api` and `contract_components` / `_channels` / `_blobs` add to it, other fields are set with struct update syntax. `App::add_module` / `add_plugin` resolve before any `load` runs: duplicate names, a missing required module (`MissingDependency`), a version outside the range or a range that is not semver (`Version`), a used API that no registered module provides at that minor or later (`MissingApi`; the provider becomes a dependency) and cycles register nothing. A contract name matches a registered name exactly or after its `crate::` prefix (`Spin` matches `game-spin::Spin`). The host records the components, channels and blobs each load registers first as the module's; when the manifest has a `contract`, a load that registered anything it does not list fails with `Undeclared` and is undone (the names stay the module's, so a retry fails too). A manifest without a `contract` is not checked at load; the engine modules declare theirs in their own tickets. Grants are checked for hot modules since R11-26 (§10.4 "As built"); hot modules read their manifest from the `<stem>.toml` sidecar. `module.list` shows each module's manifest as JSON next to `plugin`, `state`, `systems` and `capabilities`; `luna.core` is listed with only `name`, `version`, `state: "core"` and what it registered (`ModuleState::Core` in Rust).

### 10.2 The host ABI, versioned by addition

- **One machine-readable description**, `crates/luna-abi/abi.json`, lists every host function: name, parameters (integers, `(ptr, len)`, out pointers), result, the status codes it returns, `since` (ABI minor), `deprecated`, thread class, and surfaces (`host` for hot modules, `capi` for in-process C embedders, or both). Generated from it: the Rust `LunaHostV2` table and SDK wrappers, the wasm import list (module `luna_host_v2`), and the matching declarations in `luna.h` (EXT "Implications" 5).
- **Append-only.** A test compares `abi.json` with `abi.lock.json`, the last released description: existing entries may gain `deprecated` and nothing else; new entries carry a new `since`. The table's `size` prefix lets a newer host serve an older module and a newer module detect a missing function.
- **ABI 2 is the baseline.** The refactor changes signatures once (status codes, thread classes, new functions); from then on the rule applies. Hot modules built for ABI 1 are rejected with a message naming the version.
- **Thread classes** of host and API functions: `load` (only during `luna_module_load`), `exclusive` (capability handlers, exclusive systems, the boundary), `chunk` (allowed in parallel chunk callbacks; reads only declared data, defers writes), `any`.
- **As built (R11-02, R11-06, R11-09).** `abi.json` holds the status table (code, name, meaning, JSON-RPC code) and the 19 host and 108 C functions of ABI 2.0 with `since: 0`, and ABI 2.1's `singleton`, `symbol_intern`, `symbol_name` and `luna_singleton_get`, `luna_symbol_intern`, `luna_symbol_name` with `since: 1`, and ABI 2.2's `attach`, `detach` and `luna_entity_attach`, `luna_entity_detach` with `since: 2`, and ABI 2.3's `read_component`, `read_blob`, `read_events`, `find_singleton`, `mark_changed` and `luna_world_snapshot`, `luna_world_restore` with `since: 3`, and ABI 2.4's `provide_api`, `use_api`, `api_call` and `luna_api_call` with `since: 4` (§10.3), and ABI 2.5's `luna_agent_link_add_module` and R11-22's C functions (§15.4) with `since: 5` (§10.5; `abi.lock.json` stays at 2.0); parameters are C types. `LunaHostV2` and the wasm import list are generated into `luna-abi/src/host.rs` and checked by `tests/generated.rs`; `luna.h` stays generated by cbindgen from the Rust source, and `luna-capi/tests/header.rs` checks its declarations against the `capi` entries; a `luna-app` test links a wasm module importing every described host function. Per-function status lists and generated SDK wrappers (`Host::*`) are not in it yet: the wrappers stay hand-written over the generated table.

### 10.3 API tables

Capabilities are JSON and run between frames; they serve agents and tools. Gameplay needs per-frame calls (a raycast in a system, a timer query, an asset lookup). Those go through **API tables**:

- A module **provides** a table under a versioned name (`luna.physics.query.v1`), described like the host ABI: functions with POD argument and result layouts (component-descriptor shapes), status codes and thread classes. The description lives in the module's crate (`api/<name>.json`) and is checked append-only in the same way.
- A module **uses** a table by name and minimum minor in its manifest. The host resolves it to the one enabled provider and hands the user a handle at load. Using a table makes the provider a dependency.
- **Calls** go through one host function, `api_call(run, api, fn, in_ptr, in_len, out_ptr, out_cap) -> status`. Static Rust modules get a generated typed facade over the same entries (`luna_physics_module::contract::query::raycast(&ctx, &Ray) -> Result<RayHit, Status>`); natively arguments pass by pointer without copies, wasm modules get them copied in and out.
- A provider implements an entry against its own cache. `chunk`-class entries only read the cache and declared World data; `exclusive` entries get the World.
- **Swapping**: another module may provide the same table name; one provider is enabled at a time.
- API tables replace direct Rust calls between modules (D7) and the C functions that pack JSON for capabilities (AUDIT §4). A capability may wrap an API entry, and every mutating API entry has a capability (R6.1).

**As built (R11-20).** A description is `{api: {name, minor}, functions: [{name, since, thread, input, output, status, doc}]}` with `input` and `output` as component layout descriptors and `thread` one of `chunk`, `exclusive`, `any`; an entry's index in `functions` is its id. `crates/luna-abi/tests/abi_append_only.rs` checks every `crates/*/api/<name>.json` against its `<name>.lock.json` with the host ABI's rules (entries only appended, unchanged except `deprecated`, new entries with a new `since`, the name kept). The broker (`luna-app/src/api.rs`) keeps one enabled provider per name: `ModuleContext::provide_api(description, imp)` registers a table and its implementation `Fn(&mut ApiCall) -> i32` (`ApiCall { entry, input, output, world }`, `world` an `ApiWorld::Chunk(&World)` or `ApiWorld::Exclusive(&mut World)`); another enabled module providing the name is `ModuleError::DuplicateApi` (`CONFLICT`), and disabling the provider frees the name for the next one. `ModuleContext::api(name)` returns an `Api` handle for a table the manifest lists in `uses.apis`, served by the enabled provider at that minor or later; since resolution already makes the provider a dependency, a user is suspended before its provider unloads and a handle never outlives its provider. `Api::call_raw(entry, world, input, output)` checks the entry (`NOT_FOUND`), the sizes (input exactly, output at least; `INVALID`) and the thread class (an `exclusive` entry with a shared World is `WRONG_PHASE`), catches a provider panic as `PANIC`, and passes the bytes by reference natively. `luna_app::api_facade!` generates typed functions per entry (`math::double(&api, &world, &Number) -> Result<Number, i32>`, a `&World` from a chunk, `&mut World` for exclusive entries) over `Api::call`, with `component!` types as input and output. Hot modules use the ABI 2.4 host functions `provide_api` and `use_api` during load and `api_call` from chunks and invokes, and serve calls through the optional export `luna_module_api_call`; a `chunk` call into a hot provider gets a read-only scope, an exclusive one an invoke scope whose deferred writes apply when it returns, and a trap or `PANIC` faults the provider. A load may provide only the tables its manifest's `provides` lists and use only those its `uses` lists (`ModuleError::Denied`, `DENIED`), so resolution knows every provider before any code runs; a manifest using an API it provides is a dependency cycle. C calls by table name with `luna_api_call` (exclusive). The hot-counter example provides `counter.v1` (`value` in `chunk`, `add` in `exclusive`; `crates/luna-example-hot-counter/api/`), used by a static test module through a facade; its `step_api` build takes each increment from a static module's `counter.step.v1` inside its chunks. A panicking static provider returns `PANIC` to the caller and faults its module (since R11-26: its entries return `FAILED` until the App unloads it after the current system or invoke); the first engine tables are `luna.scene.v1` and `luna.scene.codec.v1` (R11-32, §11); physics query follows in R11-39.

### 10.4 Grants and limits

Grants apply to every module; the build decides how strongly they are enforced.

| Grant | Allows |
|---|---|
| (always) | reading reflected World data; writing its own data contract and singleton; sending to its own channels |
| `world_write = [owner, …]` | writing inputs of other modules' data contracts |
| `send = [channel, …]` | sending to other modules' channels (intents; widget modules sending `luna-ui::UiEvent`) |
| `apis` (from `uses`) | calling those API tables |
| `invoke = [area, …]` | invoking capabilities of those areas asynchronously (§10.5) |
| `gpu` | creating GPU data and passes in render slots (§16.1) |
| `modules` | enabling, disabling, loading and reloading other modules |
| `io_read`, `io_write` | file IO through the platform's services |

- The App's **policy** decides which requested grants are given. By default static and native modules get what they ask for (they are trusted code), and the grant is still checked at every host and API boundary, so a request that was not granted fails with `DENIED`. wasm modules get what they ask for except `modules` and `io_write`, unless the App allows them.
- **wasm modules are sandboxed**: only the host-function groups of their grants are linked; each module has a fuel budget per frame (wasmi fuel), a memory cap (`StoreLimits`) and a stack limit. Exhaustion is status `LIMIT` and faults the module, so a looping wasm module no longer hangs the frame (EXT "Implications" 7).
- **Native code is not sandboxed**, and the policy treats it as trusted because it can read any memory.

**As built (R11-26).** Hot modules ship their manifest as the sidecar `<stem>.toml` (`ModuleManifest::from_toml`; unknown keys are errors), read when `App::load_hot_module` registers them and resolved before their code loads; `load_hot_module_wasm(manifest, bytes)` takes it directly. A missing sidecar gives the stem as name, version `0.0.0` and nothing else. `abi` is checked against `luna_abi::ABI_VERSION` and the generated `ABI_MINOR` at resolution (`ModuleError::Abi`). The App's policy is the default one: every module gets what its manifest asks for. Ownership is the first registration: a component or channel belongs to the module whose load registered it. For hot modules, in every build: a system declaring a write to another module's component without `world_write` naming the owner, or a send to another module's channel without `send` naming it, or a write to a managed component or an output component it did not create, fails registration with `DENIED`; `insert`, `remove`, `spawn` and `events_send` from an invoke or exclusive API call, and invoke-time `query` write terms and their chunks' writes, are `DENIED` on the same terms (a capability error, not a fault). What other modules own is taken at load. A `chunk`-class entry of a hot provider reads only components its module created (`DENIED`), since a parallel caller may write any other column; blobs and channels are written only through deferred commands. wasm modules: wasmi fuel metering with `[limits] fuel_per_frame` (default 200,000,000) given at instantiation, before `load`, at each frame start (`Module::begin_frame`, called by `App::update`) and before each capability call; `StoreLimits` cap memory at `memory_mb` (default 64) and trap on a failed grow; wasmi's default stack limits (1000 nested calls, 1 MB of values). Out of fuel, memory or stack is `LIMIT`: a system faults its module and the frame goes on, a capability returns `CapError::Limit` and faults the module, an API call returns `LIMIT` and faults the provider (`hot_limits`). The only host-function group so far is the API group: `use_api` and `api_call` are linked only for a manifest with `uses`, and a wasm module importing them otherwise fails to load. Not built: grant checks on static modules (their Rust systems write the World directly; engine modules list grants in their own tickets), blob owners, the `invoke`, `modules` and `io_*` grants (no host functions use them yet; `gpu` is built in R11-28: an owner lists components in `contract.gpu` and a module granted `gpu` may write them without `world_write`), and a policy that withholds grants; the caller of a hot chunk entry is not checked against the provider's components it writes. The hot counter's statics are caches rebuilt at every load and a per-invoke sum.

### 10.5 Capabilities and the invoke boundary

- Capability handlers run in the `exclusive` class with a `CapCtx` (World, the module's cache, its API handles, `invoke_async`) instead of `&mut App` (D9).
- Any module may queue an invocation with `invoke_async(id, json) -> ticket` (grant `invoke`). The host runs queued invocations at the **invoke boundary** after `Last`, in queue order, and posts each result to the channel `luna-app::InvokeResult { ticket, status }` (payload: the JSON result), read in the next frame.
- The agent link is an ordinary module: its `First` system reads requests from its socket and queues them; its `Last` system sends the results that arrived. `luna_agent_link::pump` and its call in the facade go away, and a C-hosted game is reachable by agents through the same boundary (AUDIT §4 "Gaps").
- Module enable, disable, load and reload requested during a frame (by capability or API) are applied at the boundary, never inside a stage.

**As built (R11-21).** The core module registers two channels (4096 events, 16 MiB of payloads each) and one component. `luna_app::invoke_async(&mut World, id, args) -> Result<ticket, CapError>` sends `luna-app::InvokeRequest { ticket }` with the payload `{"id", "args"}`; `catalog_async(&mut World)` sends `{"catalog": true}`, answered with `App::catalog_json`. The ticket is the request's sequence number in its channel; a payload over the bound is `LIMIT`. `App::update` runs the schedule, unloads faulted modules, then runs the boundary: it reads every request queued since the last boundary (its own cursor) and runs them in queue order through `App::invoke`, posting `luna-app::InvokeResult { ticket, status }` with the JSON output as payload, or `{"message"}` (`{"unknown", "suggestions"}` for an unknown capability) when `status` is an error; `luna_app::invoke_result(&Event)` decodes one into `(ticket, Result<Value, CapError>)`. Before the schedule, `update` writes `luna-app::Catalog { version }` on the `luna.core` singleton when the catalog changed (`luna_app::catalog_version(&World)` reads it), so systems see the catalog version as World data. Capabilities therefore run only between frames: a `module.disable` queued during a frame takes effect after that frame's `Last`, and module operations run when their invocation runs, so a later invocation in the same queue sees their effect (rather than all module operations running after all invocations). The agent link (`luna.agent_link`) has two exclusive systems: `luna.agent_link.receive` in `First` polls the socket, greets a new connection with `hello`, queues `catalog` and `invoke` requests and remembers each ticket with its connection and JSON-RPC id; `luna.agent_link.reply` in `Last` reads `InvokeResult`, answers the remembered tickets (a request is answered one frame after it arrived) and sends `catalog_changed` when the `Catalog` version moved. Its transport, connection state and cursor are a cache shared by its systems and `agent_link.status`; unloading the module drops them and closes the socket. `luna_agent_link::pump` and its call in `luna::step` are gone, so every host that calls `App::update` serves agents; C adds the module with `luna_agent_link_add_module(app, port)` (ABI 2.5) and is answered by `luna_app_update`. Not built: grants (`invoke`) are not checked; hot modules can send an `InvokeRequest` with `events_send` but get no ticket back; capability handlers still take `&mut App` (no `CapCtx`).

### 10.6 Lifecycle, faults and restart

| Step | What the host does | What the module does |
|---|---|---|
| resolve | read the manifest; check ABI, versions, APIs, grants | — |
| load | create the module's singleton entity; link the code (static: construct; native: shadow copy and load; wasm: instantiate with the granted imports and limits) | `load(ctx)`: register its data contract, systems, labels, capabilities and APIs; rebuild its cache from the World; read its state blob if present |
| run | run its systems in schedule order; route API calls and capabilities to it | work |
| unload | suspend dependents; remove its systems, capabilities and API tables | `unload(ctx)`: optionally write state blobs to its singleton; drop the cache |
| reload | unload dependents in reverse order, unload, load the new code, migrate changed layouts (§10.7), load dependents | as load |

- **Data stays** on unload: entities, components, blobs, channels, symbols and registrations.
- **Faults.** A panic (caught around each static system and handler, and in the SDK), a wasm trap, a negative status from a system or from `load`, a fuel or memory limit, or a debug access violation faults the module. The host unloads it after the current system and **suspends** its dependents (systems stop, state `Suspended`) until it is enabled again (D11, D12). A capability that returns an error is not a fault.
- **Restart rules** follow from `build` (§2.3): every module can be disabled and enabled live; `native` and `wasm` modules swap code live; `static` modules need a process restart for new code. A module with an expensive cache (the renderer's device, pipelines and uploads) documents the cost of disabling it; that is a cost, not a different rule.

**As built (R11-14).** The schedule catches a panic around every system run and records it as a fault, like an access violation; the rest of that module's systems are skipped for the rest of the frame, every other system runs, and `App::update` unloads the module as `Faulted` after the frame. `App::invoke` catches a panicking capability handler, returns `CapError::Panic` (`PANIC`) and faults the handler's module; the core is never unloaded. Disabling a module (`disable_module`, `module.disable`, `disable_plugin`, `reload_module`) or a fault first unloads every enabled module that depends on it, directly or not, in reverse dependency order, as `Suspended` (systems and capabilities removed, `unload` run); enabling the module again loads the suspended ones in dependency order. Disabling a suspended module makes it `Disabled`, so it stays unloaded. `HasDependents` is gone: nothing refuses to disable because of dependents. The cache is the module instance and what its systems and handlers capture (an `Arc<Mutex<_>>` shared by them is dropped when unload removes them). `ModuleContext::singleton()` is the module's singleton entity, named after the module and created on first use; `luna_app::set_state_blob(world, module, blob, bytes)` (usually in `unload`) and `luna_app::state_blob(world, module, blob)` (in `load`) write and read state blobs on it. The host does not create the singleton before `load`, and `unload` still receives `&mut World` rather than a context. `App::schedule` is private: systems are added only through a module's `ModuleContext` (or `App::with_module`), so every system belongs to a module; the demo's systems are the `demo.scene` module. `luna_app::testing::check_module(make_app, name)` reports a name that is not `<owner>.<area>`, a version that is not semver, a module that did not load, contract names it does not register and registrations its contract does not list (or any registration without a contract), system labels missing from `provides.labels`, and more than `MAX_EXCLUSIVE_SYSTEMS` (2) exclusive systems. Its tests and `demo.scene` call it; the engine modules call it once their tickets declare their contracts and access (physics and UI have more than two exclusive systems today). Capability handlers still receive `&mut App` (the `CapCtx` of §10.5 is not built).

### 10.7 Defaults and reload migration by field name

- Components have **defaults**: `component!` takes them from `Default`, JSON descriptors from a `default` object. `ecs.spawn`, scene loading and migration fill missing fields with them instead of zero bytes (AUDIT §12 "Component defaults").
- When a reloaded module registers a component it owns with a different layout, the host migrates every row instead of failing with `LayoutMismatch`: fields with the same name and kind are copied, a numeric kind change is converted with clamping, new fields get the default, dropped fields are lost and logged. Channels migrate their kept records the same way; blobs are opaque.
- Only the owner may change a layout; anyone else registering a different layout gets `CONFLICT`.
- The same migration loads snapshots and scene files saved with older layouts (§13.1).

**As built (R11-06).** `ComponentDesc` has `default: Vec<u8>` (`size` bytes, or empty for zeros; `default_bytes()`) and `flags: ComponentFlags` (`OUTPUT`, `MANAGED`, `TRANSIENT`, `ROLLBACK`). `component!` takes the default from the type's `Default` impl when it has one (copying field bytes only, so padding is zero) and flags from a trailing `flags: OUTPUT | TRANSIENT`. JSON descriptors carry `default` as field values and `flags` as names; `ecs.components` shows both. Registering a name again with the same layout keeps the first registration's default and flags. `ecs.spawn` fills missing fields from the default; `ecs.set` writes given fields over the current value (or the default for a component the entity lacks) and refuses output and managed components with `DENIED`, writing nothing. C `luna_entity_set_json` and the hot host do not check flags. Migration on reload is R11-19; no engine component is flagged yet.

**As built (R11-19).** `World::migrate_component(desc)` converts every row of a registered component to a new layout by field name (rules in `docs/design/ecs.md` "Snapshots and layout migration"), stamps and logs the rows as written, logs dropped fields to stderr, and refuses components a Rust type registered. A hot module's `register_component` migrates instead of failing when the component is its own, which until modules record a data contract means its name starts with `<module name>::`; any other different layout is still `CONFLICT`. The hot-counter `wide` build reloads over the `u32` counter and keeps the values as `u64`. Channels re-registered with a different layout on reload still fail (`CONFLICT`); only snapshot restore migrates channel records. Scene files are the snapshot of a subtree since R11-32 (§11 "As built").

## 11. Scenes, prefabs and assets as data

### 11.1 Scenes

- A **scene** is a set of entities with components, blobs and hierarchy, in two forms: **JSON** for authoring (agents and diffs: components and fields by name, symbols as strings, entity references as scene-local ids, assets by GUID) and **binary**, a World snapshot restricted to the scene's entities (§13.1). JSON converts to binary offline or at load. A blob in a scene file is a string, a byte array, or a JSON value that the blob's owner converts with a **blob codec** it registers (an API entry, `luna.scene.codec.v1`), so a physics shape can be written as `{"box": {"half_extents": [2, 1, 2]}}`.
- `scene.load` spawns a scene (scene-local ids remapped to new entities, asset GUIDs resolved to asset entities, attached under an optional parent); `scene.save` writes a subtree. Loading is a batch of commands applied at a stage boundary.
- A scene holds no code: behaviour comes from the modules whose components it contains (ENG §6).

### 11.2 Prefabs

- A **prefab** is a scene whose root carries the core tag `luna-ecs::Prefab`. Prefab entities stay in the World, excluded from every query that does not name `Prefab` (the core tag `luna-ecs::Disabled` works the same way for switched-off entities).
- **Instantiate** copies the prefab subtree row by row with its blobs, remaps every `entity` field that points inside the subtree (descriptors know which fields are entities), drops the `Prefab` tag, attaches the copy and records `PrefabInstance { prefab }` on its root (`scene.instantiate`, and the same entry in the `luna.scene` API table). Overrides are ordinary writes after instantiation; a scene file stores an instance as the prefab GUID plus the changed fields.
- **Variants** are prefabs authored as "another prefab plus overrides" and flattened at load. Runtime sharing of prefab components (Flecs `Inherit`) and pushing prefab edits into existing instances are not part of the paradigm (GAME item 9).

**As built (R11-32).** Module `luna.scene` (crate `luna-scene`, `src/scene.rs` and `src/api.rs`).

- **Core tags.** `luna-ecs::Prefab` and `luna-ecs::Disabled` are empty components registered by `World::new` as ids 1 and 2. A query skips a table holding either unless it names that tag (a term, `with` or `changed`); change logs, `get` and the hierarchy still see tagged entities, so a cache that syncs from change logs (physics sync-in, the renderer) must skip them itself; physics joints do since R11-36, bodies and the renderer not yet. The tags are per entity: a prefab is tagged on every entity of its tree, and `Disabled` on a root does not hide its children.
- **Binary form.** `World::snapshot_tree(root)` (`luna-ecs`, `docs/design/ecs.md`) is the snapshot of `root` and its descendants: entities numbered in pre-order, references outside the tree cleared, only the components and blob names used, sorted by name, so a tree saves the same bytes in any World. `luna_scene::load(world, bytes, parent)` spawns it with `World::load_remapped`, finds the one loaded entity without a parent, tags every loaded entity `Prefab` when that root holds `Prefab`, attaches it under `parent` and returns it.
- **Instantiate.** `luna_scene::instantiate(world, prefab, parent)` is `snapshot_tree` + `load_remapped`: rows and blobs are copied, entity fields inside the tree point at the copies, outside ones are cleared, `Prefab` is removed from every copy, the copy's root gets `luna-scene::PrefabInstance { prefab }` and is attached under `parent`. Any tree can be copied, not only a prefab. Transient components are not copied.
- **JSON form.** `luna_scene::from_json(world, json, codecs) -> bytes` and `to_json(bytes, codecs) -> json`. A scene is `{entities: [{id, parent?, components?, blobs?}]}`: scene-local ids (positive integers), components and fields by name laid out as `world` registered them (unknown names fail), entity fields as scene-local ids or `null`, exactly one entity without `parent`, siblings in array order. `MANAGED` components are refused (the hierarchy is `parent`). A blob is a byte array, a string (its UTF-8 bytes) or another JSON value that the blob's codec decodes. `to_json` writes entities in pre-order with ids from 1, leaves out `Hierarchy`, `OUTPUT` components and `Prefab` below a prefab's root, and writes blobs as byte arrays unless a codec encodes them; so JSON → binary → JSON gives the same JSON. Both convert through a scratch World. Symbols are strings nowhere yet (there is no symbol field kind) and references by GUID came with R11-35 (§11.3); a scene does not store instances as prefab GUID plus overrides.
- **Blob codecs.** `luna.scene` provides `luna.scene.codec.v1` (`crates/luna-scene/api/`) with one entry, `register { blob, codec }` (symbols): the blob's owner provides its own codec table, whose entry 0 decodes the JSON text in blob `luna-scene::json` of the `luna-scene::BlobRef { entity, blob }` entity into blob `blob` and entry 1 encodes the other way (`exclusive`, output `luna-scene::Empty`), and registers it from its `load` through `luna_scene::codec_api::register`. The registry is a map in the module (blob name to table name); the capabilities resolve the tables when they run, so a codec whose provider is disabled is skipped. Since R11-36 `luna.physics` registers its codec table `luna.physics.codec.v1` for the shape and path blobs (`docs/design/physics.md` "Joints, characters, vehicles, soft bodies, ragdolls, grooms").
- **API table and capabilities.** `luna.scene.v1` (facade `luna_scene::scene_api`): `instantiate { prefab, parent } -> Root`, `load { source, parent } -> Root` (the binary scene in blob `luna-scene::scene` of `source`) and `save { root, target }` (writes that blob), all `exclusive`. Capabilities `scene.load { scene: json | bytes, parent? } -> { root }`, `scene.save { root, binary? }` (the JSON form, or the bytes) and `scene.instantiate { prefab, parent? } -> { root }`, since agents author and load scenes. Loading runs where it is called (a capability between frames, an exclusive system or invoke); there is no deferred scene command yet.

### 11.3 Assets and importers

- An **asset** is an entity with `luna-scene::Asset { guid, importer: symbol, version, state }` and the blobs of its imported form (a mesh entity holds cluster data, a texture entity its pixels, a shape entity its binary shape). The module that consumes a kind registers the component that marks it (`luna-renderer::Mesh`, `luna-renderer::Texture`, `luna-physics-module::Shape`).
- An **importer** is an entry of an API table registered under file extensions and a version (`luna.assets.importer.v1`); `luna.assets` keeps the registry. `asset.import { path }` runs the importer on the source bytes from platform IO, caches the output by (source hash, importer version) and fills the asset entity; a newer importer version invalidates the cache (EXT "Implications" 12). Builds, tools and agents import through the same capability.
- References to assets are `entity` fields at runtime and GUIDs in files.

**As built (R11-35).** Module `luna.assets` (`AssetsModule::new(root)`, crate `luna-scene`, `src/assets.rs`; requires `luna.scene`).

- **Assets.** An asset entity holds `luna-scene::Guid` and `luna-scene::Asset { importer, version, hash: [u32; 4], state }`: `importer` the symbol of its importer's table name, `version` the importer version that wrote it, `hash` the FNV-1a 128 hash of the source bytes, `state` `Asset::READY` (1) or `Asset::FAILED` (2). The GUID is a separate component rather than a field of `Asset`, since any entity may carry one; it is the FNV-1a 128 hash of the source path as resolved inside the root (`./a.png` and `a.png` are one asset), so the same file is the same asset in every session (shortcut: moving a file changes its GUID; a sidecar can keep it once files move).
- **Importer registry.** `luna.assets.importer.v1` (`crates/luna-scene/api/`, facade `luna_scene::importer_api`) has one entry, `register { extension, importer, version }` (two symbols and a `u32`), mirroring the codec registry: the importer's module provides its own table whose entry 0 `import` takes `luna-scene::Import { asset, source }` (`exclusive`, output `luna-scene::Empty`), reads the source bytes in blob `luna-scene::source` of the scratch entity `source` and writes the imported form onto `asset`. A later registration for an extension replaces it. The registry is a map in the module (lowercase extension to table name and version); the capability resolves the table when it runs.
- **`asset.import { path, bytes? }`** → `{asset, guid, cached}`. It finds the importer by the path's extension (`NOT_FOUND`, naming the registered extensions), reads the file through `luna_platform::Assets` below the module's root (paths leaving the root are `INVALID`, a missing file `NOT_FOUND`) unless `bytes` are given, and looks up the asset with the path's GUID. When that asset is `READY` with the same importer, version and source hash, nothing runs and `cached` is true (the cache is the asset entity itself, so it survives in snapshots and scene files). Otherwise the importer runs on the same entity (spawned with the GUID on the first import), which keeps every reference to it; an error status marks the asset `FAILED` and returns that status, and the next import retries. The id is `asset.import` as written above: the area `asset` belongs to `luna.assets` (`testing::AREA_OWNERS`). Browser reads are fetches that finish after the call returns, so there `asset.import` needs `bytes` (marked shortcut); there is no import entry in an API table yet.
- **References by GUID.** In a JSON scene an entity field may hold a GUID (32 hex digits, `Guid::to_hex`) instead of a scene-local id; an array field may mix both. `luna_scene::save(world, root)` is `snapshot_tree` plus, on each entity whose entity fields point outside the tree at an entity with a `Guid`, the blob `luna-scene::guid_refs` (`{component: {field: guid}}`, null for array elements that are not GUIDs); `from_json` writes the same blob, `to_json` turns it back into GUID strings, and loading (`load`, `instantiate`, `scene.load`) points the fields at the entities holding those GUIDs (any entity with `Guid` that queries see) and removes the blob (`World::remove_blob`, new in `luna-ecs`). A GUID that matches no entity fails the load and spawns nothing. `scene.save`, the `save` entry of `luna.scene.v1` and `instantiate` go through `save`, so a prefab's copies keep pointing at the meshes and textures they use.
- **Renderer importers.** Module `luna.render_import` (`RenderImportModule`, crate `luna-renderer`, `src/import.rs`; requires `luna.renderer`, which owns the components it writes) registers `obj` with `luna.render_import.mesh.v1` (the OBJ text parsed by `luna_vgeo::obj::parse`, built by the vgeo builder, written as `Mesh` and blob `luna-renderer::mesh`; native only, `FAILED` in the browser, which has no builder) and `png` with `luna.render_import.image.v1` (decoded to straight-alpha RGBA8, written as `Texture { width, height }` and blob `luna-renderer::pixels`), both at version 1 (`MESH_IMPORTER_VERSION`, `IMAGE_IMPORTER_VERSION`). A bad source is `INVALID`. Because the renderer follows the change logs of those components and blobs, a re-import is uploaded like any other change. Tests: importing twice writes nothing the second time; a changed source or a newer importer version imports again into the same entity; a failed import is marked and retried; an OBJ imports as a mesh whose clusters hold its triangles and a PNG as its texels; a JSON scene whose `MeshInstance.mesh` is an imported mesh's GUID loads pointing at the mesh, draws it on the null backend and saves the GUID back. Not built: the `io_read` grant, imports in a system that waits for browser fetches, other source formats (glTF, `.lvgm`), material slots from OBJ `usemtl`, and adding the modules to the demo (R11-41).

## 12. Gameplay building blocks

### 12.1 Where gameplay code lives

Gameplay is modules: a game is a plugin of game modules with components, systems in the fixed and frame stages, labels, channels and capabilities. The basic vocabulary of §12.2–12.4 is the module `luna.logic` (crate `luna-logic`); richer frameworks are optional modules. Every block is POD data plus systems, so it survives save, rollback and reload, works from C and scripts, and agents can author it (GAME "Add" 10–12).

### 12.2 Timers and state machines

- **Timers**: `Timer { remaining: f32, period: f32, flags (repeat, paused, in_steps), fired: u32 }`, ticked in `Fixed` before `fixed.gameplay` by `luna.logic.timers` with `FixedTime.dt` (or one per step with `in_steps`). A firing timer increments `fired` and sends `TimerFired { entity, count }` to `luna-logic::TimerFired`. No closures, so timers live through save, rollback and reload.
- **State machines**: `StateMachine { def: entity, state: symbol, previous: symbol, entered_step: u64 }` on the entity and a definition entity `StateMachineDef` with a blob of transition records (from, to, condition: a timer fired, an event of a channel whose source is this entity, a tag present or absent, a field compare; priority). `luna.logic.states` evaluates every machine in `Fixed` after the timers and before `fixed.gameplay`, in row ranges, and sends `StateChanged { entity, from, to }` in chunk order. Writing `state` directly also produces a `StateChanged`, through the change log. Definitions are data assets that agents and tools write as JSON.
- **App states**: the game's mode (menu, playing, paused) is a state machine on the `luna.logic` singleton, applied at the start of `PreUpdate`. Entities with `StateScoped { state }` are despawned when that state is left; entering and leaving are `StateChanged` records.
- **No coroutines in simulation state.** A coroutine's stack cannot be saved, rolled back, inspected or kept across a reload. A script host may offer coroutines only if it stores their state in components or blobs (§14).

### 12.3 Tags

- **Tags** are symbols with dotted names (`status.burning`), so the symbol table's parent links give the hierarchy.
- `Tags { count: u8, ids: [u32; 7] }` (sorted) holds an entity's tags; more spill into the blob `luna-logic::tags`. Adding a tag writes a component, not a structural change, so frequently changing gameplay state does not churn tables. `TagQuery` (all of, any of, none of, with subtree matching) filters rows inside a query.
- Zero-sized components stay for stable kinds (`Player`, `Enemy`) where table filtering pays for the move.

### 12.4 Randomness and simulation input

- `Rng { state: [u32; 4] }` (xoshiro128**) on the `luna.logic` singleton, plus an optional `Rng` per entity, seeded from (world seed, entity bits). Simulation code never uses an unseeded generator.
- Simulation reads input from the per-step snapshot `StepInput` (actions' state and press counters for the step; as built, a component on each `Action` entity, §16.5), not from frame input (§13.4).

**As built (R11-18).** Crate `luna-logic`, module `luna.logic`, re-exported by the facade as `luna::luna_logic`. Everything is a component or channel record with a descriptor (`luna-logic::<Type>`), so C, hot modules and agents (`ecs.spawn`, `ecs.set`, `ecs.events`) use it without module code; there are no `logic.*` capabilities yet (§15.1 surface policy). State symbols are `u32` fields; `luna_logic::NONE` (`u32::MAX`) means no state, no request, or any state in `Transition::from`.

- **Timers.** `Timer { remaining, period: f32, flags: u32, fired: u32 }` (flag `rollback`) with `TIMER_REPEAT`, `TIMER_PAUSED`, `TIMER_STEPS` and `TIMER_DONE` (set when a one-shot timer fired; such a timer is no longer ticked). `luna.logic.timers` runs in `Fixed` with label `luna.logic.timers` and `before("fixed.gameplay")`, declares its access (reads `FixedTime`, sends `TimerFired`) and has the `parallel` switch on. A timer fires when less than a thousandth of a step remains, so periods that are multiples of `dt` end on the expected step despite f32 rounding; a repeating timer fires once per period that ended in the step (once per step for a period ≤ 0). The record is `TimerFired { entity, count, fired }`: periods ended in this step, and the timer's total. Records are sent through commands in row order, so they are identical at 1 and 8 threads.
- **State machines.** `StateMachine { def: entity, entered_step: u64, state, previous, next: symbol }` (flag `rollback`). A definition is an entity with `StateMachineDef { initial }` whose children carry `Transition { from, to, on, channel, priority }` in sibling order, instead of a blob of records, so agents and C build definitions with `ecs.spawn` and `ecs.attach`; `StateMachineDef::spawn(world, initial, &[Transition])` does it in Rust. Conditions are `ON_TIMER` (a `TimerFired` for the machine's entity since its last evaluation) and `ON_EVENT` (an event on the channel whose record name is the symbol `channel`, whose first entity field is the machine's entity; records without an entity field, or with it empty, reach every machine). Among the transitions that hold from the current state, the highest `priority` wins, then the first child. A machine without a state enters `initial`; a state symbol written to `next` is entered at the next evaluation before any transition (this replaces detecting direct writes of `state` through the change log). `luna.logic.states` runs in `Fixed` `after("luna.logic.timers")` and `before("fixed.gameplay")`, in row ranges, and sends `StateChanged { entity, from, to }` through commands in row order. It is `exclusive`, because definitions name the channels it reads. Tag and field-compare conditions are not built.
- **App states.** A `StateMachine` on the `luna.logic` singleton (created at load), evaluated by `luna.logic.app_state` in `PreUpdate` (label `luna.logic.app_state`, `exclusive`) with the same rules; `set_app_state(world, name)` writes `next`, `app_state(world)` reads the state. Leaving a state despawns, with their subtrees, the entities whose `StateScoped { state }` names it; the `StateChanged` record names the singleton.
- **Cursors.** Each evaluating system keeps its channel cursors in the module (a cache, not World data), starting at a channel's end when a definition first names it; definitions are re-read at every evaluation.
- **Tags.** `Tags { count: u32, ids: [u32; 15] }` (sorted, flag `rollback`); `insert` fails when 15 tags are held (no spill blob). `TagQuery::new().all(&world, "status").any(..).none(..)` resolves each term to its subtree of symbols interned so far, and `matches(&tags)` filters rows inside a query.
- **Randomness.** `Rng { state: [u32; 4] }` (xoshiro128**, flag `rollback`): `Rng::seeded(seed)` (two splitmix64 outputs), `Rng::for_entity(seed, entity)`, `next_u32`, `next_f32`, `below(n)`. The `luna.logic` singleton gets `Rng::seeded(0)` at load unless it has one.
- `luna_ecs::QueryState::for_each_sys_with_commands` is `for_each_sys` with a command buffer per row range, applied in row order.

### 12.5 `luna.gameplay` (later, optional)

A later module, not part of the refactor: **attributes** as POD components with base and current value, **effects** as entities targeting another entity (duration, period, stacking, modifier records in a blob), **cooldowns** as tagged effects, **abilities** as data assets driving state machines, with the tags of §12.3 as the glue. GAS's class hooks, ability subclasses and prediction keys are not copied: they do not cross the C ABI or survive reload (GAME item 15). A game that does not enable it pays nothing.

### 12.6 AI

Behaviour is systems over data: state machines (§12.2) for most entity logic. Behaviour trees, utility AI and navigation, when they come, are modules whose trees and settings are data assets evaluated by one system each, writing components and sending intents.

## 13. Snapshots, save, rollback and replay

### 13.1 The World snapshot

- One binary format generated from descriptors: header and ABI version, the descriptor table, the symbol table, the entity allocator (generations, free-list order, retired slots), each table's rows of non-transient components, blobs, and optionally channel contents. The hierarchy travels in its component.
- **Exact restore** replaces the World's contents and keeps entity ids: rollback, replay, reload safety nets.
- **Remapped load** spawns the snapshot's entities as new ones and rewrites entity fields: scenes, prefabs, save games loaded into a running world.
- Older layouts migrate by field name (§10.7). Components whose module is not loaded are kept as bytes with their descriptor until it is.
- Capabilities `ecs.snapshot.save` and `ecs.snapshot.restore`; C `luna_world_snapshot` and `luna_world_restore`.

**As built (R11-19).** `World::snapshot(channels)`, `World::restore(bytes)` (exact) and `World::load_remapped(bytes) -> Vec<(saved, new)>` in `luna-ecs`; format and rules in `docs/design/ecs.md` "Snapshots and layout migration". The header carries a magic and a snapshot format number (1), not the ABI version. The symbol table and the singleton list are written as they are and restored with their ids and entities; the allocator is restored slot by slot with the free list in order and reserved ids. The whole snapshot is checked before anything changes (`EcsError::InvalidSnapshot`, `INVALID`). A round trip gives the same bytes, also with a transient component, a padded component, the hierarchy, blobs and channels (`crates/luna-ecs/tests/snapshot.rs`, run under Miri). A remapped load rewrites entity fields and hierarchy links, nulls ids from outside the snapshot, merges singletons by name, and does not load channels or rewrite symbol-valued `u32` fields. Components whose module is not loaded are registered from the saved descriptor, so their bytes wait in the World. `ecs.snapshot.save` returns the bytes as a JSON byte array and `ecs.snapshot.restore` takes them back (`remap` for the remapped load); C `luna_world_snapshot(app, channels, out)` and `luna_world_restore(app, data, len, remap)`. Not built: module state blobs on singletons (each module's ticket) and rollback history rings (§13.4).

### 13.2 Save games and module state

A save game is a snapshot of persistent components (`transient` excluded), module state blobs included. Restoring it and loading the modules gives cold caches (rebuilt) or exact ones (from state blobs), per module (PHYS §5.8).

### 13.3 Determinism

- Each module declares its **determinism class**: `none`, `threads` (same results for any thread count in one binary) or `platform` (also bit-identical between native and wasm32, behind a feature, as physics already is).
- What the engine guarantees: sequential schedule with stable order (§9.3), chunk-ordered commands and events (§9.5), deterministic ids (§9.6), the fixed step (§9.2), seeded randomness in the World (§12.4), sorted merges of internal parallel work.
- What simulation code must not do: read the wall clock, iterate hash maps with random seeds, let table layout order decide anything observable, keep state outside the World.

### 13.4 Prediction and rollback rules

Networking is not built. These rules are written now so simulation code is ready for it (GAME item 14):

1. Simulation runs only in the `Fixed` stage.
2. Time is `FixedTime` (step, dt), never the frame clock.
3. Randomness comes from `Rng` in the World.
4. Inputs are data per step (`StepInput`): held state plus one-shot press counters, so a re-simulated step sees the same input.
5. Side effects that must not repeat (sounds, effects, UI, analytics) are intents to presentation channels. Every event carries in its header the fixed step it was sent in and whether `FixedTime.resimulating` was set (R11-10), and presentation consumers skip the resimulated ones.
6. Simulated components are marked `rollback` in their descriptor; rollback history is a ring of those columns and blobs (a memcpy of POD) plus the allocator state; everything else is recomputed.
7. Spawns and despawns in simulation go through commands, so a rollback restores ids exactly and entities spawned in rolled-back steps vanish with the restore.
8. Authoritative effects (damage, inventory) are not predicted.
9. Replays and regression tests feed a recorded `StepInput` log and compare snapshot hashes after N steps (`crates/luna-demo/tests/determinism.rs`).

## 14. Scripting host on the C ABI

- A **script host is a module** (static or wasm) embedding a VM (Lua or Luau compiled to wasm, a JavaScript engine, a wasm-targeting language). It loads script assets and registers **each script as a child module** with its own manifest (from a header in the script or a sidecar) through `module_begin` / `module_end`, so scripts follow the module contract: data contract, systems with declared access, capabilities, grants, faults and reload.
- Script systems are VM functions bound to chunk callbacks over declared queries. Per-entity conveniences (`on_update(entity)`) are a layer the host builds over a system, never per-object virtual calls (ENG §12 "What does not fit" 12).
- Script state lives in components and blobs the script declares; VM globals are a cache rebuilt on load. Coroutines are allowed only if the host serializes them into a blob.
- The host speaks the same ABI as hot modules (§10.2) and calls the same API tables; a wasm script host is sandboxed with each script's grants intersected with its own.
- Code execution for agents (`script.eval`) is a `destructive` capability, off unless the App's policy grants it, and runs in the sandbox (EXT "Implications" 15).

## 15. Agents, C and errors

### 15.1 MCP exposure

- Agents keep the four static tools (ADR 0003).
- **Data is exposed generically.** Components, singletons, blobs, channels, symbols, the hierarchy and snapshots are reachable through `ecs.*` with no module code: `ecs.get`, `ecs.set`, `ecs.query`, `ecs.spawn`, `ecs.despawn`, `ecs.attach`, `ecs.detach`, `ecs.child.list`, `ecs.events`, `ecs.symbol.list`, `ecs.singleton.get`, `ecs.snapshot.save`, `ecs.snapshot.restore`. Outputs and managed components are read-only there.
- **Verbs are capabilities.** A module registers capabilities for what is not a plain data edit (raycast, step, import, instantiate, press a button) and for every mutating API entry. Read-only capabilities never block on the GPU (`render.stats` returns the last frame's numbers).
- Introspection: `module.list` (manifest, state, data contract, grants, labels), `schedule.list` (resolved order and access), `ecs.components` (descriptors with flags and defaults).

- **Surface policy until script eval (R12.4).** The catalog is already about a hundred capabilities and grows with every module; once the script module lands, agents act through one sandboxed `script.eval` over the same API tables and World data scripts use, and the catalog shrinks to a small fixed set. Until then: new features expose their verbs as **API table entries plus data** (which become script bindings for free); a ticket adds an MCP capability only when an agent or a smoke test needs it before eval exists (inspection, input simulation, screenshots, stats). Existing capabilities stay until the trim; renames get no new aliases unless a caller needs them.

- **Docs are data the engine serves (R6.5, R11-45).** API reference and operation guides are structured entries stored inside each module (`crates/<module crate>/docs/*.toml`, or a `docs/` directory next to a hot module's manifest; never under the repo-level `docs/`; schema in `luna-abi`), keyed by code ids and checked for coverage. The host loads a module's docs with the module and drops them on unload; `docs.search` / `docs.get` serve them through the agent link, and `luna-mcp` proxies to the engine instead of reading `docs/`. People browse the same store through the engine's own HTTP server, the native-only module `luna.docs_http` (loopback, read-only, live with module loads; R6.6, R11-46).

### 15.2 Capability naming

- Ids are `<area>.<verb>` or `<area>.<group>.<verb>`. `area` is the module's short name (`physics` for `luna.physics`, `combat` for `game.combat`). `verb` comes from a closed list in `luna-app`: `get`, `list`, `find`, `describe`, `explain`, `set`, `create`, `remove`, `spawn`, `despawn`, `attach`, `detach`, `load`, `save`, `restore`, `import`, `instantiate`, `step`, `pause`, `resume`, `enable`, `disable`, `reload`, `send`, `read`, `press`, `select`, `click`, `move`, `drag`, `scroll`, `key`, `type`, `cast`, `query`, `simulate`, `screenshot`, `stats`. Adding a verb is an edit to the list with a reason; `stats` is the one noun kept for counters.
- Descriptors gain `module`, `since`, `deprecated` and `aliases`. A renamed id keeps its old id as an alias for one minor version (`platform.input` → `platform.input.get`, `physics.create_body` → `physics.body.create`).
- `luna_search`'s `module` filter accepts a module name (`luna.renderer`) or an area (`render`).
- As built (R11-03): `luna_app::testing::check_capability_ids(module, ids)` runs inside `check_capabilities`. The verb list is `testing::VERBS`. An area is the module's short name (the part after the last `.`), except areas a module owns by name: `ecs` and `module` (`luna.core`) and `render` (`luna.renderer`); those areas belong to their owner only. `testing::LEGACY_IDS` lists the ids registered before the rule (48, among them `ecs.components`, `platform.input`, `physics.create_body`, `render.set_debug_view` and `physics.hair.*`, whose area is not `luna.physics_hair`'s); they skip the verb and area rules until their module's ticket renames them. `CapabilityDesc` has `module` (filled in by the registry), `since`, `deprecated: Option<String>` and `aliases`; the registry resolves an alias on `get` and `invoke` and rejects an alias that is another capability's id or alias. `render.stats` returns the cull counters of a recent frame: each frame starts an asynchronous readback of the counters (at most three in flight) and takes those that arrived, so the counts are also available in the browser.

### 15.3 One status table

| Code | Name | Meaning | JSON-RPC (agent link) |
|---|---|---|---|
| 0 | `OK` | success | result |
| −1 | `INVALID` | bad argument: null pointer, bad UTF-8 or JSON, wrong size, unknown constant | −32602 |
| −2 | `NOT_FOUND` | entity, component, channel, blob, module, API or capability does not exist | −32601 for an unknown capability, else −32000 |
| −3 | `WRONG_PHASE` | not allowed in this thread class or stage | −32000 |
| −4 | `DENIED` | not granted, or a write to an output or managed component | −32000 |
| −5 | `CONFLICT` | layout mismatch, access conflict, duplicate id, ordering cycle | −32000 |
| −6 | `LIMIT` | capacity, fuel, memory or a bound reached | −32000 |
| −7 | `FAILED` | the operation failed for another reason | −32000 |
| −8 | `PANIC` | a bug: a panic or trap caught at the boundary | −32603 |

The same table is `LunaStatus` in C, the host ABI's status, `CapError`'s kinds, and the `data.status` field of JSON-RPC errors (D17). Functions that return a size (blob and event reads) return it as a non-negative value. The C error message is per thread and cleared at the start of every call.

As built (R11-02): `luna_abi::status` (`ALL`, `name`), C `LUNA_OK` / `LUNA_ERR_<NAME>` (`LUNA_ERR_NULL` is gone; a null pointer is `INVALID`), `CapError` with one variant per error status (`InvalidArgs` is `INVALID`; `Unknown { id, suggestions }` is `NOT_FOUND` for the capability itself; `status()` and `from_status()`), and `luna_agent_link::protocol::rpc_error`. `crates/luna-abi/tests/status.rs` checks all four against `abi.json`.

### 15.4 C API

- `luna.h` holds the functions generated from `abi.json` (surface `capi`), typed wrappers generated from API table descriptions, and the app lifecycle (`luna_app_create`, `luna_app_add_module` by name from the static modules linked into the library, `luna_app_update`).
- Physics, UI and platform functions that pack JSON for capabilities today become wrappers over API tables or component writes (AUDIT §4).
- C functions are named like capabilities: `luna_<area>_<verb>` (`luna_platform_clipboard_get`, not `luna_clipboard_get`).

**As built (R11-22).** ABI 2.5 adds `luna_system_register` (a C system declared with the same JSON as a hot module's `register_system`: labels, `before`/`after`, every stage including `fixed`, query terms, `reads`, `writes`, blobs, channels and `parallel`, by name), `luna_module_begin_manifest` (the manifest as JSON, resolved like any other), `luna_app_add_module` (by name: `luna.scene`, `luna.logic`, `luna.platform`, `luna.physics`, `luna.physics_hair`, `luna.ui`, `luna.agent_link`), `luna_events_read2` (the 32-byte header of `read_events`, with the step and the resimulating flag) and `luna_platform_*` names for the eighteen platform functions; `luna_system_add`, `luna_events_read` and the old platform names are deprecated and still work. C systems are one module code path: a non-zero callback status marks the module faulted, its later systems skip the frame and `App::update` unloads it (`Module::faulted`), like a hot module. A `luna_system_register` system is declared rather than exclusive, and its chunk commands may insert, remove or spawn only the components it declares as written (`DENIED`); `luna_system_add` stays exclusive. C never writes a managed component or an output it did not create (`luna_component_register` records what it created), through `luna_entity_*`, commands or a declaration (`DENIED`), and the World itself refuses raw writes to managed components (`insert_raw`, `spawn_raw`, `remove_raw`), so `Hierarchy` changes only through attach, detach and despawn; `EcsError::ManagedWrite` is `DENIED`. Parallel C systems use the pool only above the row threshold of `for_each_auto` (`QueryState::wants_threads`). C capabilities keep `INVALID` (`CapError::from_status`). Not built: wrappers generated from API table descriptions, the header generated from `abi.json` rather than checked against it, chunk-time blob reads for C callbacks, per-C-module ownership of outputs (all C code counts as one creator) and `symbol_parent`.

**As built (R11-42).** ABI 2.5 also adds what a declared C system's chunk callback reaches beyond its rows, through its `LunaCommands` handle, as a hot module's chunk does: `luna_commands_get` (a component of any entity it declares reading and its query does not write), `luna_commands_read_events` (`luna_events_read2` on a channel in `reads_events`) and `luna_commands_send_event` (a deferred send on a channel in `sends`); anything else is `DENIED`, and outside a `luna_system_register` system all three are. The gameplay example (`docs/guides/gameplay.md`) uses them: `crates/luna-capi/tests/c/gameplay.c` is `game.combat` in C.

## 16. Extension points per subsystem

Every extension point is data or an API table, open to every module subject to its grants.

### 16.1 Renderer: slots and GPU data

- **Built-in drawables are data**: mesh instances (`MeshInstance { mesh, material: entity }`), lights, cameras (several, each with a target entity), dynamic meshes (`DynamicMesh` entities with vertex and index blobs), line sets (`LineSet` with a vertex blob; physics debug draw writes one), strands (`StrandSet` referencing GPU buffers), UI draw data (§16.3).
- **GPU data are entities**: `GpuBuffer { size, usage }` with an optional `data` blob (uploads follow the blob's changed ranges), `GpuTexture { width, height, format, usage }` with an optional `pixels` blob, `GpuReadback { source, offset, size }` whose result blob appears frames later.
- **Passes from other modules are entities**: `RenderPass { slot: symbol, kind (compute, fullscreen, indirect_draw), shader: entity (WGSL blob), order: i32 }` with a blob of bindings (GPU buffers and textures by entity, the frame's named targets) and dispatch or draw arguments, fixed or read from a GPU buffer, so the command count stays independent of scene size (R5.3).
- **Slots** are named points of the frame: `simulate` (compute before culling: hair, particles), `after_gbuffer` (decals, extra G-buffer writes), `after_lighting` (HDR effects), `post_process` (before tonemap), `overlay` (after tonemap: debug lines), `ui` (UI roots). The renderer compiles each pass into its render graph with the declared accesses and caches pipelines per (shader entity, blob version).
- RHI handles, the device and the render graph never leave the renderer (ADR 0017). Creating GPU data and passes needs the grant `gpu`.
- **As built (R11-24).** The `Renderer` and `RenderAssets` resources are gone. `Renderer` is the module's cache, owned by `RendererModule` behind a `RendererHandle` its system and capabilities capture; disable drops it, enable rebuilds it from the World on the first frame. Meshes are `luna-renderer::Mesh` entities with an LVGM blob `luna-renderer::mesh`, textures `Texture { width, height }` entities with an RGBA8 blob `luna-renderer::pixels`, materials `Material` components whose texture fields and `slots` blob name entities; `MeshInstance { mesh, material: Option<Entity> }` and `DynamicMesh::material` name entities. The renderer follows their change logs: a new mesh takes free ranges of the geometry pools and uploads only its bytes (full pools grow by a GPU copy), a despawned one frees its ranges and mesh slot, texture indices are reused; materials are still written whole on any change (R11-33). `RenderSettings` is a component on the `luna.renderer` singleton. With `Target::Window` the renderer presents to `luna-platform-module::MainWindow`; `RenderWindow` is gone. Where it differs: while enabled the World holds a clone of the `RendererHandle` as a resource, because GPU hair still records on the renderer's device (until R11-40) and tests and `ui.screenshot` read frames back through it; `DebugDraw`, `RenderStrands` and `RenderDynamicMeshes` stay resources until R11-34. Details: `docs/design/renderer.md` "Implementation".
- **As built (R11-28).** Components `GpuBuffer { size, usage }` (blob `luna-renderer::data`), `GpuTexture { width, height, format, usage }` (blob `luna-renderer::pixels`), `GpuReadback { source, offset, size }` (result blob `luna-renderer::readback`) and `RenderPass { shader, args, target, slot, kind, order, groups, args_offset }` (blob `luna-renderer::bindings`, one `u64` per group-0 binding: entity bits, or `FRAME_TARGET | n` for a frame image); the shader entity holds WGSL in `luna-renderer::wgsl`. `slot` is the symbol of `simulate`, `after_gbuffer`, `after_lighting`, `post_process`, `overlay` or `ui` (interned at load); `kind` is compute, fullscreen or indirect_draw. The renderer follows the change logs of the GPU data and their blobs (a blob change uploads the whole blob: the World logs no byte ranges), reads each pass shader's group 0 with naga to build its layout and check the bound entities, caches pipelines per (shader entity, kind, target format) until the WGSL blob changes, and records the passes at their slot sorted by `order` and entity. A pass that does not fit gets its reason in blob `luna-renderer::error` and is skipped; the frame goes on. A pass that samples the frame image it draws into draws into a fresh transient image that replaces it. Readbacks start every frame (three in flight each) after the frame's submit. Grant `gpu`: the renderer's manifest lists the four components in `contract.gpu`, which opens them to any module granted `gpu` without `world_write`. `RendererHandle` stays for GPU hair and blocking test reads until R11-40; new code reads back through `GpuReadback`. The example hot module `luna-example-hot-gpu` counts in a buffer from a `simulate` compute pass and reads it back. Details: `docs/design/renderer.md` "Render slots".
- **As built (R11-34).** The `DebugDraw`, `RenderStrands` and `RenderDynamicMeshes` resources are gone; the renderer reads three more components every frame, each drawn until it changes or is despawned. `LineSet { depth_test, cast_shadow }` holds lines, triangles, text and batch draws in blobs `luna-renderer::lines`, `triangles`, `text` and `batch_draws`; batches are `DebugBatch` entities (blobs `batch_vertices`, `batch_indices`) followed by their change logs into append-only pools. An agent draws with `ecs.spawn` of a `LineSet` and a `lines` blob; Rust builds sets with `DebugDraw` (now a plain builder) and `write(world, &mut sets)`, one set per depth and shadow mode in use. `DynamicMesh { material }` holds world-space vertices and indices in blobs `dynamic_vertices` and `dynamic_indices` (`set_dynamic_mesh`). `StrandSet { positions, segments, world_from_local, color, width }` names `GpuBuffer` entities. Physics debug drawing writes its own line sets and batches each frame and despawns them when turned off (disabled, it returns at once); the demo gives each soft body entity a `DynamicMesh`. Where it differs: GPU hair still simulates in buffers of its own on the renderer's device (R11-40), so `Renderer::share_buffer(entity, buffer)` lets a `StrandSet` name a buffer shared under an entity through `RendererHandle`; each groom's set names its own entity for its positions and a `GpuBuffer` entity with a `data` blob for its segments. Details: `docs/design/renderer.md` "Strands", "Dynamic meshes" and "Debug draw overlay".
- **As built (R11-33).** Cameras and lights follow change logs (`Camera`, `DirectionalLight`, `PointLight`, the poses and `InheritedVisibility`): only logged entities are looked at, lights sit in a persistent buffer written only where an entry changed, each view's uniform is written only when it differs, and each material entity owns a range of the materials buffer rewritten only where its entries (or those of materials it lists as slots) changed. `render.stats` reports `uploaded_bytes`, counted by `luna_rhi::Device`; a steady frame with 10 000 static instances and 100 lights uploads 0 bytes (`crates/luna-renderer/tests/extraction.rs`). Several cameras: `Camera::target` names a `GpuTexture` (`RGBA8`, `RENDER_TARGET`) that the camera renders a view of its own into every frame (own view uniform, counters and HZB; scene passes only), before the main view, so slot passes and UI sample it in the same frame; `render.stats` reports `views`. The render graph names passes and resources with `Name` (a static string and an optional number), keeps recording closures in one reused buffer and compiles in flat arrays; `TransientPool::graph()` reuses the last graph's storage, so building a frame allocates nothing, and the demo frame builds in under the 30 µs gate (`graph_build_us` in `render.stats`). Synchronization validation over the renderer's GPU suite found host-write copies racing each other in one upload; the Vulkan backend now orders them and the upload against earlier submissions. Details: `docs/design/renderer.md` "Extraction by change" and "Several cameras", `docs/design/render-graph.md`.

### 16.2 Physics

- Contact and trigger events in the channels `luna-physics-module::ContactEvent` and `TriggerEvent`, opt-in per body, sorted after each fixed step (PHYS §5.3). Built in R11-11; sent in `Fixed` after sync-out since R11-25, with `step` equal to `FixedTime.step` (`docs/design/physics.md` "Events").
- Pair and material rules as data (combine modes, pair overrides, sensor conversion) on the `luna.physics` singleton, so no contact callback runs inside the step.
- Queries (raycast, shape cast, overlap, contacts of a body) through `luna.physics.query.v1`.
- Characters, vehicles, joints, soft bodies, ragdolls and grooms are components and blobs whose inputs are components (`docs/design/physics.md` "Physics on luna's terms").

### 16.3 UI

- Widget kinds are data: `UiKindDef` entities (theme type chain, default bundle, parts, accessibility role), so widget modules of any build add kinds.
- Custom drawing through the `draw` blob; custom materials as WGSL blobs on `UiMaterial` entities; custom input through `UiInputLog` and the event channel; drag and drop through `UiDragSource` and `UiDropTarget`.
- `luna.ui` publishes its draw data as World data for the renderer's `ui` slot and owns no GPU objects (`docs/design/ui.md` §9).
- **As built (R11-29).** A `UiKindDef { name }` entity's other components are the kind's defaults; giving any entity `UiKind` makes it a node of that kind at the next layout, so C, hot modules and agents spawn kinds with plain entity edits (no API entry). `UiSettings` is on the `luna.ui` singleton. The layout cache, resolved-style cursors, the frame's coalesced events and measure functions (Rust-only, keyed by kind symbol, added on `UiModule`) are the module cache held by its systems; the text cache and stats are still World resources (`docs/design/ui.md` §2.5, §3.2).
- **As built (R11-30).** `RenderUi` and `UiChanges` are gone. Each screen and window root holds the renderer's `UiDrawList { layer, version }` and blobs of primitives, order list, transform entries, clip entries and batches, plus `ui_changes`, the ranges the last publish changed; textures are `UiDrawTexture` entities with a pixels blob and the rectangles last written. Every publish adds one to `version`; the renderer uploads only the listed ranges when it holds the version before, everything otherwise, so an unchanged frame uploads 0 bytes. The draw pools are `luna.ui`'s module cache, one per root. Batch records name material entities by bits; the renderer reads their `luna-ui::wgsl` body and writes compile errors to their `luna-renderer::error` blob. The `ui` pass stays a built-in pass placed before the `ui` slot's passes, not a `RenderPass` entity; roots with a `target` draw into it since U3b. Details: `docs/design/renderer.md` "UI draw lists", `docs/design/ui.md` §9.1.

### 16.4 Assets

Importers by extension and version through `luna.assets.importer.v1` (§11.3).

### 16.5 Platform and input

- Input arrives as singleton components (`KeyboardState`, `PointerState` with position and delta, `GamepadState`) and the channel `luna-platform-module::InputEvent` (records with text payloads).
- Input actions are entities (`Action` with state and press counters, a bindings blob) grouped by `ActionSet` entities. The `ui_*` set and a default gameplay set (`move_*`, `look_*`, `jump`, `fire`, …) ship with `luna.platform`; games add sets by spawning them.
- Platform services (clipboard, cursor, IME, URIs, file IO) through `luna.platform.services.v1`.

**As built (R11-27).** The runner hands `luna.platform` the frame's events (`PlatformFrame { events, time }`, moved out of the platform's `Input`, not cloned); the module replays them into an `Input` in its own cache and publishes, in `First`, `KeyboardState` (held key code symbols and modifier bits), `PointerState` (position, `dx`/`dy` since the last frame, wheel, button bits) and `GamepadState` (pads 0 to 3) on its singleton, one `luna-platform-module::InputEvent` record per event (`kind`, symbol fields for keys, buttons and axes, flags, `id`, four floats, text payload) and the state of every `Action` entity (`name` symbol, `deadzone`, `pressed`, `just_pressed`, `just_released`, `strength`, and the running counters `presses`, `releases`), whose bindings are a text blob and whose parent is its `ActionSet { name, enabled }`; the `ui` and `gameplay` sets are spawned at load. `StepInput` is a `rollback` component on each action rather than one record on the singleton, so hot modules, C and scripts read it with a query; `luna.platform.step_input` (`Fixed`, before `fixed.gameplay`) fills it with the presses and releases since the previous step, so a press reaches exactly one step whether its frame runs zero, one or several. `Input` and `Actions` are no longer World resources; `luna_platform::Time` still is, until physics reads `FixedTime` (R11-25). The example hot module `luna-example-hot-jump` counts `jump` presses from `StepInput`. Details: `docs/design/platform.md` "Input as World data".

### 16.6 Scene

Transform propagation (label `luna.scene.propagate`), interpolation (`Interpolated` marker; `luna.scene.interpolate` blends previous and current `GlobalTransform` by `FixedTime.alpha` into `RenderTransform`), visibility inheritance.

- **As built (R11-16).** Crate `luna-scene`, module `luna.scene` (`SceneModule`, no requirements). `luna.renderer` does not require it (UI-only Apps render without it), but without it meshes, cameras and lights have no pose. Its manifest lists its six components as its contract and provides the labels `luna.scene.propagate` and `luna.scene.interpolate`; `luna.physics` provides `luna.physics.sync_out`. `luna.scene.interpolate` is exclusive: `FixedTime` may be unregistered when the module loads, so its read cannot be declared without the module owning it. Components, named `luna-scene::<Type>`: `Transform { translation, rotation (xyzw), scale }` (local; default identity), `GlobalTransform { x_axis, y_axis, z_axis, translation }` (the columns of an affine matrix, flag `OUTPUT`, default identity), `Visibility { visible }` (default true; an entity without it counts as visible), `InheritedVisibility { visible }` (`OUTPUT`), `Interpolated {}` (tag) and `RenderTransform` (layout of `GlobalTransform`, `OUTPUT`). `ecs.set` on an output is `DENIED`.
- **Propagation.** An entity with `Transform` gets `GlobalTransform` = its parent's `GlobalTransform` × its `Transform` (a root's, or one under a parent without `Transform`, equals its `Transform`), and `InheritedVisibility` = its `Visibility` and its parent's `InheritedVisibility`; an entity that loses `Transform` loses both. Two systems named and labelled `luna.scene.propagate` do it: one in `Fixed` after `fixed.gameplay` and (since R11-25) after the label `luna.physics.sync_out`, one in `PostUpdate` (after `luna.physics.sync_out` until R11-25 moved physics into `Fixed`). They share one set of cursors on the change logs of `Transform`, `Hierarchy` and `Visibility`, so the `PostUpdate` run only sees what changed after the last fixed step. For each logged entity whose ancestors are not logged too, the entity and its subtree are recomputed in pre-order; a value equal to the stored one is not written, so an unchanged frame writes nothing and logs nothing. The first run, and a run after a log dropped entries, looks at every entity with `Transform` or `GlobalTransform`. A link edit logs the parent as well, so attaching rewalks the parent's subtree.
- **Interpolation.** After each fixed step the `Fixed` propagation records every `Interpolated` entity's `GlobalTransform`, keeping the previous one; `luna.scene.interpolate` (`PostUpdate`, after propagation) writes `RenderTransform` = previous and last step blended by `FixedTime.alpha` (scale and translation lerped, rotation slerped). A `GlobalTransform` that changed outside the fixed step (a teleport, a write in `Update`) snaps: both steps take the new value. Removing `Interpolated` removes `RenderTransform`. The previous poses live in the module's systems, not in the World.
- **Readers.** The renderer draws `RenderTransform` when present, else `GlobalTransform` (`luna_scene::render_pose`), and skips instances and point lights whose `InheritedVisibility` is false. Physics, C (`luna_physics_create_body`, hair) and the demo use `luna-scene::Transform`; physics keeps treating the local `Transform` as a body's pose. The demo adds `luna.scene` before the renderer and orders `demo.scene.draw` before `luna.scene.propagate`; C's `luna_physics_hair_add_module` adds `luna.scene` when it adds the offscreen renderer.

## 17. Naming

| Thing | Rule | Example |
|---|---|---|
| Crate | `luna-<area>`; a module crate that wraps a library of the same area takes `-module` | `luna-scene`, `luna-physics-module` |
| Module | `<owner>.<area>`, lowercase, `_` inside words | `luna.physics_hair`, `game.combat` |
| System | `<module>.<name>` | `luna.physics.sync_in` |
| Label | `<module>.<phase>` | `luna.scene.propagate` |
| Component, channel record | `<crate>::<Type>`, `UpperCamelCase`, stable | `luna-scene::Transform` |
| Blob | `<crate>::<snake_name>` | `luna-ui::text` |
| Singleton | the module name | `luna.platform` |
| Symbol | dotted lowercase | `status.burning` |
| API table | `<module>.<group>.v<major>` | `luna.physics.query.v1` |
| Capability | `<area>.<verb>`, `<area>.<group>.<verb>` | `physics.body.create` |
| C function | `luna_<area>_<verb>`, `luna_<area>_<group>_<verb>` | `luna_physics_body_create` |
| Host function | `snake_case` | `events_read`, `api_call` |
| Test | the behaviour, never a document or issue | `reload_keeps_system_order` |

Code comments, logs and test names describe behaviour and never cite documents or issues (`docs/conventions.md`).

## 18. Enforcement

| Rule | Check |
|---|---|
| Components are POD with descriptors | `component!` layout asserts at compile time; descriptor validation on registration from C and hot modules; `crates/luna-ecs/tests/descriptor.rs` |
| The World holds reflected data only | the typed resource map is removed (R11-44); `crates/luna/tests/paradigm.rs` loads the default plugin and every engine module and asserts every World item has a descriptor |
| Modules meet through contracts and APIs | each module crate exposes `pub mod contract` (components, records, blob and symbol names, API facades) behind feature `contract` and the rest behind default feature `module`; `crates/luna/tests/paradigm.rs` reads `cargo metadata` and fails when a module crate depends on another module crate with default features |
| One manifest, declared data contract | `luna_app::testing::check_module`, called in every module's tests: manifest parses, registrations match `contract`, every system has a stage and declared access, at most two exclusive systems per module |
| Access is what was declared | the debug access guard faults on violations; module test suites run in debug |
| Order survives reload | `crates/luna-app/tests/schedule.rs`: `reload_keeps_system_order`, `disable_enable_keeps_system_order`, `ordering_cycle_is_reported` |
| Capabilities named and complete | `check_capabilities` runs `check_capability_ids` (verb list, area matches module); its legacy allowlist is empty after R11-44 |
| ABI append-only | `crates/luna-abi/tests/abi_append_only.rs` against `abi.lock.json`; `crates/luna-capi/tests/header.rs` (generated header up to date) |
| One status table | `crates/luna-abi/tests/status.rs` (C, host and `CapError` agree); the agent-link mapping test |
| Determinism | `crates/luna-demo/tests/determinism.rs` (snapshot hash after 600 fixed steps at 1 and 8 threads); the physics cross-thread and cross-platform tests; `clippy.toml` `disallowed-methods` (`Instant::now`, `SystemTime::now`, `HashMap::new`, `thread_rng`) in simulation crates (`luna-logic`, `luna-scene`, `luna-physics-module`, the gameplay examples) |
| Work follows changes | `crates/luna-physics-module/tests/sync_cost.rs` thresholds (R11-05, R11-08); `crates/luna-ecs/tests/cost.rs` (R11-01, R11-07, R11-13); renderer steady frame uploads 0 bytes with 10k static instances (R11-33); UI budgets (`docs/design/ui.md` §12) |
| wasm limits | `crates/luna-app/tests/hot_limits.rs`: a looping wasm module faults with `LIMIT` and the frame finishes |
| Docs match code | every ticket updates its design document "as built"; R11-44 rereads all of them |

The workspace has no hosted CI. These checks run in each ticket's acceptance (`cargo test --workspace`, clippy with `-D warnings`, fmt, the wasm32 builds) and in the final checks of `docs/checklist.md` E.

## 19. The subsystems on the paradigm

| Crate | Role in the paradigm | What changes | Tickets |
|---|---|---|---|
| `luna-ecs` | core: World and schedule | write marking, one tick per system, tick clamping; cached queries without per-run allocations, edge cache, typed chunk slices, `for_each_auto`; symbols, singletons, defaults and descriptor flags (`output`, `managed`, `transient`, `rollback`); the hierarchy with linked despawn; 21-bit generations, commands as data, provisional ids; snapshots and migration; `SystemDesc`, labels, fixed group, access guard; the typed resource map removed | R11-01, 06, 07, 09, 10, 13, 19, 44 |
| `luna-app` | core: module host | manifest v2 and resolution, module caches and state blobs, faults with suspension, systems only inside modules, API broker, invoke boundary, grants, wasm fuel and memory limits, `CapCtx`, `check_module`, capability id rules; hot hosting with declared access, singletons, events and blobs in chunks, migration on reload | R11-03, 10, 14, 15, 19, 20, 21, 26 |
| `luna-abi` | core: ABI | `abi.json` and `abi.lock.json`, the status table, `LunaHostV2` and wasm imports generated, new host functions (singletons, symbols, hierarchy, `api_call`, `invoke_async`, `mark_changed`), manifest parsing for `module.toml` | R11-02, 09, 15, 20, 21, 26 |
| `luna-capi` | core's C surface | functions generated from `abi.json`; one status table, error cleared per call; descriptor and capability parsers shared with `luna-app`; C systems fault on error status; manifests for `luna_module_begin`; `luna_platform_*` names; physics and UI functions as API wrappers or component writes; `luna_app_add_module` by name | R11-02, 22, 39, and the area tickets |
| `luna-platform` | library | unchanged API for the runner; the `Services` handle stays inside the platform module | R11-23 |
| `luna-platform-module` (new) | module `luna.platform` (moved out of the facade) | `First`-stage ingestion; `Time`, `Window`, input singletons, `InputEvent` channel, `StepInput`; actions and action sets as entities with a gameplay set; services as `luna.platform.services.v1` | R11-23, 27 |
| `luna` | runner and default plugin | `step` reduced to handing platform data to the module and calling `update`; no calls into `luna_ui` or `luna_agent_link`; re-exports and the default plugin | R11-21, 23 |
| `luna-rhi` | library | handles carry a device epoch and keep their field private; Vulkan writes through a staging ring instead of a buffer per write | R11-04 |
| `luna-render-graph` | library | per-frame build without `String` names, boxed closures per pass or maps per pass (interned names, reused storage) | R11-33 |
| `luna-renderer` | module `luna.renderer` | `Renderer` and `RenderAssets` resources become the module cache; meshes, materials and textures are entities with blobs, removable, uploaded incrementally; `RenderSettings` singleton; extraction of lights, materials and cameras from change logs; render slots with GPU data and passes as entities; debug lines, dynamic meshes and strands as World data; reads `GlobalTransform` | R11-16, 24, 28, 33, 34 |
| `luna-vgeo` | library | cluster data become the blob of a mesh asset; the offline builder backs the mesh importer | R11-35 |
| `luna-scene` (new) | modules `luna.scene` and `luna.assets` | `Transform`, `GlobalTransform`, propagation, visibility, interpolation; scenes, prefabs, assets and the importer registry | R11-16, 32, 35 |
| `luna-logic` (new) | module `luna.logic` | timers, state machines, app states, tags, seeded randomness | R11-18 |
| `luna-physics` | library | unchanged; the module installs a contact listener through the existing trait | R11-11 |
| `luna-physics-module` | modules `luna.physics`, `luna.physics_hair` | PHYS §8 steps 1–8: change-log sync-in, active-list sync-out, contact channels, shape entities, declarative joints, characters, vehicles, soft bodies, ragdolls and grooms, layer table singleton, state blob; physics in the `Fixed` stage; query API table; `Transform` from `luna-scene` | R11-05, 08, 11, 12, 25, 31, 36, 37, 38, 39, 40, 43 |
| `luna-physics-hair` | library | its compute work is expressed as render-slot passes over GPU data entities instead of recording RHI commands on the renderer's device | R11-40 |
| `luna-ui` | module `luna.ui` | tree links become the core hierarchy (request components and the repair system go); `UiNames` becomes symbols, kinds become `UiKindDef` entities, screen size comes from the `Window` singleton; layout and paint caches stay as module cache; draw data published as World data for the `ui` slot | R11-17, 29, 30 |
| `luna-text` | library | unchanged; font entities map to `FontId`s inside the UI's cache | — |
| `luna-agent-link` | module `luna.agent_link` | requests queued through `invoke_async`, results read from `InvokeResult`; `pump` removed | R11-21 |
| `luna-mcp` | bridge, outside the engine | uses `luna-app`'s capability descriptor type; `module` filter by module name or area; status in error data | R11-03, 21 |
| `luna-example-hot-counter` | example module (native and wasm) | `<stem>.toml` manifest, ABI 2, cache-only statics, an API table, declared access | R11-02, 15, 20, 26 |
| `luna-demo` | game: a plugin of `demo.*` modules | systems in modules; a scene file; meshes as assets; vehicle wheels as children; meshes for new bodies from the `RigidBody` change log instead of polling; gameplay actions | R11-14, 41 |

## 20. Refactor tickets

Every ticket is test-first, leaves `cargo test --workspace`, clippy (`-D warnings`), fmt and the wasm32 builds green, and updates the design documents of what it changes ("as built"). "Gate" lines are performance thresholds asserted by `#[ignore]` release tests run in acceptance. Ids are R11-xx; GitHub issues are created from this table.

### 20.1 Tickets

| Id | Title | Contents | Depends on | Crates touched | Acceptance |
|---|---|---|---|---|---|
| R11-01 | ECS write marking and system ticks | typed write terms hand out `Mut<T>` that marks on first write; raw terms `write` and `write_marked` (`mark_changed`); change logs record marked rows with their kind; one tick per system run, `invoke` and C call; tick clamping every 2^20 ticks; `crates/luna-ecs/tests/cost.rs` reproducing the audit's §2 table | — | luna-ecs | gate (100k rows): `&mut` pass that writes nothing ≤ 1.3× the read pass; it logs 0 entries; a loop of 100k `get_mut` takes 1 tick; `changed` stays correct after forcing ticks past 2^31 (`old_rows_are_unchanged_after_tick_wrap`); Miri |
| R11-02 | ABI 2 description and one status table | `crates/luna-abi/abi.json` for every existing host and C function (thread class, `since`, surfaces); generation check for `LunaHostV2`, the wasm import list and `luna.h`; `abi.lock.json` and the append-only test; the status table of §15.3 in C, host, `CapError` and agent-link mapping; C error cleared per call; C descriptor and capability parsers replaced by `luna-app`'s; ABI 1 modules rejected with a message | — | luna-abi, luna-app (hot/, capability), luna-capi (+ header), luna-agent-link, luna-example-hot-counter | `abi_append_only`, `status` tests; C smoke; hot-counter (native and wasm) loads; a C capability returning `INVALID` reaches agents as −32602 |
| R11-03 | Capability id rules and catalog fields | verb list and `check_capability_ids` in `check_capabilities`, with a legacy allowlist of today's non-conforming ids; descriptor fields `module`, `since`, `deprecated`, `aliases`; luna-mcp uses `luna-app`'s descriptor type and filters by module name or area; `render.stats` stops blocking on the GPU | — | luna-app, luna-mcp, luna-renderer (caps) | the id check fails a new non-conforming id; `luna_search` with `module: "luna.renderer"` finds render capabilities; `render.stats` returns without a readback |
| R11-04 | RHI handle hygiene and staging ring | device epoch in handles, private handle field, stale-handle rejection across devices; Vulkan staging ring buffer for `write_buffer` | — | luna-rhi | a handle from a dropped device is rejected by a new one; Vulkan validation clean on lavapipe; renderer GPU tests pass |
| R11-05 | Physics: change-driven sync-in (PHYS §8 step 1) | change logs on `RigidBody`, `Transform`, `Velocity`, `PhysicsBody`; sync-out skips its own writes; new bodies created in entity order; body → `RigidBody` as a `Vec` by slot; entity from `user_data`; full pass only after a log overflow; a game write to an awake body's `Transform` is a teleport | — | luna-physics-module | gate: 100k sleeping bodies, sync-in < 0.5 ms; module tests unchanged except the teleport rule (`game_write_to_awake_body_transform_teleports`) |
| R11-06 | Symbols, singletons, defaults, descriptor flags | symbol table (`intern`, `symbol_name`, parent links), `World::singleton(name)`, descriptor `default` bytes (`component!` from `Default`, JSON `default`), flags `output`, `managed`, `transient`, `rollback`; `ecs.spawn` fills defaults, `ecs.set` rejects outputs; `ecs.symbol.list`, `ecs.singleton.get`; host functions and C for symbols and singletons | R11-02 | luna-ecs, luna-app (core caps, hot/), luna-abi, luna-capi | spawn without fields gets defaults; `ecs.set` on an output is `DENIED`; a hot module reads a singleton by name; symbols survive in order |
| R11-07 | ECS query, structure and event costs | `QueryState` kept per system; no allocations per run; add/remove edge cache; typed `for_each_chunk` slices; `for_each_auto`; event send without two boxes per event; channel lookup by id | R11-01 | luna-ecs | gate: 500 tables `for_each` ≤ 40 µs (92 µs today); insert+remove tag ≤ 60 ns; `for_each_auto` at 1k rows ≤ 1.1× serial; event send ≤ 15 ns; Miri |
| R11-08 | Physics: active-list sync-out (PHYS §8 step 2) | walk active bodies plus those that fell asleep; entity from `user_data`; component ids resolved once; marked writes | R11-05 | luna-physics-module | gate: 100k awake bodies within 1.5× the "3 lookups/body" floor; module tests pass |
| R11-09 | Core hierarchy | managed `Hierarchy` component; `attach`, `detach`, `move_before`, linked despawn in pre-order; commands; host functions `attach`/`detach`; C `luna_entity_attach`/`_detach`; `ecs.attach`, `ecs.detach`, `ecs.children` | R11-06 | luna-ecs, luna-app, luna-abi, luna-capi | write access to `Hierarchy` in a query is `CONFLICT`; despawning a parent despawns its subtree with blobs; sibling order kept; Miri |
| R11-10 | Schedule v2: declared access, labels, fixed group | `SystemDesc`; labels, `before`/`after`, stable topological order, cycle errors; the `Fixed` stage driven by the `FixedTime` singleton with drop counting; `Time` singleton; debug access guard; event headers carry the fixed step and the `resimulating` flag; `schedule.list`; `add_system` kept as an exclusive shim for the tickets that follow | R11-01, R11-06 | luna-ecs, luna-app | `reload_keeps_system_order`, `disable_enable_keeps_system_order`, `ordering_cycle_is_reported`, `fixed_group_runs_floor_acc_over_dt_capped`; the guard faults an undeclared write in debug |
| R11-11 | Physics: contact and trigger channels (PHYS §8 step 3) | opt-in flag on `RigidBody`; module contact listener with per-batch buffers; sort by (entity1, entity2, sub-shapes, kind) per fixed step; `ContactEvent`, `TriggerEvent` channels | R11-08 | luna-physics-module, luna-capi (example only) | records identical at 1 and 8 threads; C reads them with `luna_events_read`; no events for bodies without the flag |
| R11-12 | Physics: layer table singleton (PHYS §8 step 7) | `PhysicsLayerTable` POD on the `luna.physics` singleton (32 layers); change log triggers the rebuild; `physics.layer.set` writes it; `PhysicsLayers` resource goes | R11-06, R11-08 | luna-physics-module, luna-capi | `ecs.get` shows the table; a write through `ecs.set` changes collisions; layer tests pass |
| R11-13 | Entity ids and commands as data | 21-bit generation cap with retired slots; commands recorded as data; provisional ids in parallel buffers resolved in chunk order with entity-field remap | R11-09 | luna-ecs | `entity_bits_stay_below_2_pow_53`; parallel spawns linking each other give identical ids at 1 and 8 threads; command cost ≤ direct + 20 %; Miri |
| R11-14 | Module contract v2 | manifest v2 for static modules (version, requires with ranges, provides, uses, contract, grants, build, determinism); resolution before load; module cache and state-blob API on the singleton; faults from panics in static systems and handlers; suspension of dependents; `luna.core` listed as core; `App::schedule` no longer reachable from outside modules; demo systems moved into a `demo.scene` module; `check_module` | R11-10 | luna-app, luna-demo, every module crate (manifests) | `faulted_dependency_suspends_dependents`; `undeclared_registration_is_rejected`; panicking static system faults its module and the frame finishes; demo runs |
| R11-15 | Hot module parity I: data access | hot `register_system` takes the `SystemDesc` (stages including fixed, labels, `changed`, extra reads, channels, blobs); `get`, `events_read`, `blob_get`, singleton reads in `run_chunk` for declared data; `write_marked` and `mark_changed`; per-system layout cache | R11-02, R11-06, R11-10 | luna-app (hot/), luna-abi, luna-example-hot-counter | a wasm and a native system read input-like singletons and another entity's component inside a chunk; changed filter works; layout table built once per system |
| R11-16 | `luna-scene`: transforms and visibility | new crate and module `luna.scene`: `Transform`, `GlobalTransform` (output), propagation from change logs (labels in `Fixed`, after the physics labels, and in `PostUpdate`), `Visibility`, interpolation; renderer reads `GlobalTransform`; physics, C and demo use `luna-scene::Transform` | R11-09, R11-10 | luna-scene (new), luna-renderer, luna-physics-module, luna-capi, luna-demo, luna | a child follows its parent; unchanged frame propagates 0 entities; renderer and physics tests pass with the new name; demo smoke |
| R11-17 | UI on the core hierarchy | `UiNode` links replaced by `Hierarchy` (UI keeps `UiNode` flags only); request components `UiAttach`, `UiDetach`, `UiDespawn`, `UiSpawnKind` and the repair system removed; C and hot modules use the core attach functions | R11-09 | luna-ui, luna-capi | U1 tests pass on the new links; a raw despawn of a node despawns its subtree; `ui.reparent` keeps order |
| R11-18 | `luna.logic`: timers, state machines, tags, randomness | new crate: `Timer`, `TimerFired`, `StateMachine`, `StateMachineDef`, `StateChanged`, app states with `StateScoped`, `Tags` and `TagQuery`, `Rng`; capabilities `logic.*` | R11-06, R11-10 | luna-logic (new) | timers fire on the same step at 1 and 8 threads; a state machine driven by a timer and an event; scoped entities despawn on exit; tag subtree query |
| R11-19 | World snapshot and layout migration | binary snapshot (descriptors, symbols, allocator, rows, blobs, optional channels); exact restore and remapped load; migration by field name for snapshots and for owner reloads of hot modules; `ecs.snapshot.save`/`restore`; C `luna_world_snapshot`/`_restore` | R11-06, R11-09, R11-13 | luna-ecs, luna-app (core caps, hot/), luna-capi | round trip is bit-identical; remapped load rewrites entity fields; hot-counter `wide` reload migrates its counters instead of failing |
| R11-20 | Module APIs | API table descriptions, `provide_api`/`use_api` in manifests, broker with one provider per name, `api_call` host function and C `luna_api_call`, thread classes, typed Rust facades generated by a macro; hot-counter provides `counter.v1`, a test module uses it | R11-14 | luna-app, luna-abi, luna-capi, luna-example-hot-counter | a wasm module calls a static module's API from a chunk; a missing provider fails resolution; append-only test covers API descriptions |
| R11-21 | Invoke boundary; agent link as a module | invocation queue run after `Last`; `invoke_async` and `InvokeResult`; module enable, disable and reload deferred to the boundary; agent link queues and replies from its systems; `pump` removed from the facade; `luna_app_update` serves agents | R11-14 | luna-app, luna-agent-link, luna, luna-capi, luna-mcp | `mcp_smoke.py` passes; a C-hosted App answers `module.list` over the link; disabling a module from a capability takes effect after the frame |
| R11-22 | C API parity | C systems with `SystemDesc` (labels, the `Fixed` stage); a C system's error status faults its module; C capabilities keep `INVALID`; `luna_module_begin` takes a manifest; `luna_platform_*` renames; `luna_app_add_module` by name | R11-02, R11-10, R11-14 | luna-capi (+ header), tests/c | C smoke with `-Wall -Wextra -Werror`; a failing C system faults its module |
| R11-23 | Platform module and the frame loop | `luna-platform-module` crate with `luna.platform` moved from the facade; `First` systems ingest the runner's queue; `Time` and `Window` singletons; UI screen roots sized from `Window` by `luna.ui`; `luna::step` reduced to hand-off and `update`; C `luna_platform_step` uses the module | R11-06, R11-10, R11-14 | luna-platform-module (new), luna, luna-ui, luna-capi, luna-demo | disabling `luna.platform` stops input publication; facade has no `luna_ui` call; browser smoke |
| R11-24 | Renderer module cache; render assets as entities | `Renderer` and `RenderAssets` resources move into the module; `Mesh`, `Material`, `Texture` entities with blobs; `MeshInstance { mesh, material: entity }`; adding one mesh uploads one mesh; removal frees slots; `RenderSettings` singleton; `RenderWindow` from the platform's window API | R11-14, R11-16 | luna-renderer, luna-physics-module, luna-capi, luna-demo, luna | despawning a mesh entity frees its GPU slot; adding a mesh uploads only it; disable/enable rebuilds from the World; renderer GPU tests and demo |
| R11-25 | Physics in the fixed step | `luna.physics` systems in `Fixed` after `fixed.gameplay` with labels; private accumulator removed; `physics.step` runs fixed steps through the schedule; hair on `FixedTime` | R11-10, R11-16 | luna-physics-module | continuity and determinism tests pass; pause stops fixed physics; hair advances per fixed step |
| R11-26 | Hot module parity II: manifest, grants, limits | `<stem>.toml` sidecar manifest; grants checked at host and API boundaries for every build; wasm linked with granted groups only; fuel per frame, memory cap, stack limit; `LIMIT` faults; hot-counter keeps only caches | R11-14, R11-15, R11-20 | luna-app (hot/), luna-abi, luna-example-hot-counter | `hot_limits`: a looping wasm module faults and the frame ends; an ungranted `world_write` is `DENIED`; hot-counter has no persistent statics |
| R11-27 | Input and actions as World data | `KeyboardState`, `PointerState` (with delta), `GamepadState` singletons; `InputEvent` channel; `Action` and `ActionSet` entities with a gameplay set; `StepInput` in `Fixed` before `fixed.gameplay`; no per-frame clone of `Input` | R11-23 | luna-platform-module, luna-capi, luna-demo | a hot module reads `jump` presses; press counters survive two fixed steps in one frame; `platform.input.simulate` reaches the channel |
| R11-28 | Render slots and GPU data | `GpuBuffer`, `GpuTexture`, `GpuReadback`, `RenderPass` entities; named slots in the frame; WGSL pipelines cached per shader blob version; grant `gpu` | R11-24 | luna-renderer | a hot module's compute pass in `simulate` writes a buffer read back next frames; command count independent of instance count; pixel test of a `post_process` pass |
| R11-29 | UI names, kinds and settings as World data | `UiNames` → symbols; `UiKindDef` entities replace `KINDS`; layout and tree caches, `EventState` and `UiMeasureFns` (typed resources today) move into the module cache, measure functions keyed by kind symbol; `UiSettings` on the `luna.ui` singleton | R11-06, R11-17, R11-23 | luna-ui, luna-capi | a hot module spawns a kind it registered; U1 and U2 tests pass |
| R11-30 | UI draw data through the World | `RenderUi` and `UiChanges` become reflected data on UI root entities (primitive, transform, clip and order blobs with change ranges); the renderer's `ui` slot reads them | R11-24, U3 (#71) | luna-ui, luna-renderer | U3 goldens and command-count tests pass; unchanged frame uploads 0 bytes; `ecs.get` on a root shows its batches |
| R11-31 | Physics: shape entities (PHYS §8 step 4) | shapes as entities with the binary shape blob; `RigidBody::shape` an entity field; cache rebuilt on blob change; `PhysicsShapes` goes; `physics.body.create` and C create shape entities | R11-25 | luna-physics-module, luna-capi, luna-demo | despawning a shape entity frees it; a shared shape edited once updates every body; C creates a shape with `luna_blob_set` |
| R11-32 | Scenes and prefabs | `luna.scene` scene JSON and binary forms, `scene.load`/`scene.save`, `Prefab` and `Disabled` core tags excluded from default queries, instantiate with remap (`scene.instantiate`), `PrefabInstance`, `Guid`, blob codecs (`luna.scene.codec.v1`) | R11-16, R11-19, R11-20 | luna-scene, luna-ecs (tags) | a prefab with an internal joint instantiates with remapped references; JSON → binary → JSON round trip |
| R11-33 | Renderer extraction by change; cheap graph build | lights, materials and cameras uploaded from change logs; several cameras; render graph without per-frame `String`s, boxed closures per pass or maps per pass | R11-24, R11-28 | luna-renderer, luna-render-graph | gate: steady frame with 10k static instances and 100 lights uploads 0 bytes; graph build ≤ 30 µs for the demo frame |
| R11-34 | Debug lines, dynamic meshes and strands as World data | `LineSet`, `DynamicMesh`, `StrandSet` entities; `DebugDraw`, `RenderDynamicMeshes`, `RenderStrands` resources go; physics debug draw and the demo's soft-body meshes write entities | R11-28 | luna-renderer, luna-physics-module, luna-demo | debug draw and soft-body rendering tests pass; an agent draws a line set with `ecs.spawn` |
| R11-35 | Assets and the importer registry | `luna.assets`: `Asset` entities, importer API `luna.assets.importer.v1`, cache by hash and version, `asset.import`; importers for vgeo meshes (builder) and RGBA images | R11-20, R11-24, R11-32 | luna-scene, luna-vgeo, luna-renderer | importing twice hits the cache; a version bump re-imports; a scene references a mesh by GUID |
| R11-36 | Physics: declarative joints (PHYS §8 step 5) | one POD component per joint kind, path as a blob, gear and rack-and-pinion name joint entities; `physics.constraint.*` writes components; sync-in creates, edits and removes constraints; the shape blob codec for scene files | R11-31 | luna-physics-module, luna-capi | spawning a hinge with `ecs.spawn` creates a constraint; constraint tests pass |
| R11-37 | Physics: characters and vehicles (PHYS §8 step 6a) | settings as components and blobs; inputs as components; one write-back rule; wheels as child entities; O(n²) character pre-step replaced by a broadphase query | R11-36, R11-16 | luna-physics-module, luna-capi | `ecs.spawn` creates a working character and car; character and vehicle tests pass |
| R11-38 | Physics: soft bodies and ragdolls (PHYS §8 step 6b) | shared soft-body settings as a blob entity; ragdoll settings as a blob; parts as entities with one write-back rule | R11-37 | luna-physics-module, luna-capi | soft-body and ragdoll tests pass; both built from components alone |
| R11-39 | Physics query API; C and capabilities through components | `luna.physics.query.v1` (raycast honouring layers and sensors, shape cast, overlap, contacts of a body, forces and torques); C physics functions become API wrappers or component writes; capability renames with aliases; no full sync-in per create | R11-20, R11-38 | luna-physics-module, luna-capi (+ header) | creating 10k bodies one call at a time is O(N) (gate: ≤ 20 ms); a wasm module raycasts from a chunk; C smoke |
| R11-40 | Physics: grooms on render slots (PHYS §8 step 6c) | `PhysicsHair` declarative; hair compute as `simulate`-slot passes over GPU data entities; readback only when debug draw or a capability asks; collision with every body shape | R11-25, R11-34, R11-38 | luna-physics-module, luna-physics-hair | hair tests and save/restore of hair pass; no readback per frame with debug draw off; hair collides with a box floor |
| R11-41 | Demo on the paradigm | demo as `demo.*` modules; scene file; meshes as assets; wheels as children; meshes for agent-made bodies from the `RigidBody` change log; gameplay actions; `determinism.rs` | R11-27, R11-35, R11-37, R11-38 | luna-demo | `mcp_smoke.py` and `browser_smoke.py` pass; `determinism.rs` passes; no system outside a module |
| R11-42 | Gameplay examples | `crates/luna-example-gameplay` (static module), its hot variant (native and wasm), a C program and an agent script, each building the same small feature as `docs/guides/gameplay.md` shows | R11-18, R11-22, R11-26, R11-32, R11-36 | new example crates, tests/c, tools | all four variants pass the same behaviour test; the guide's snippets compile |
| R11-43 | Physics: save and restore through the state blob (PHYS §8 step 8) | state blob on the `luna.physics` singleton; `PhysicsSnapshot` shrinks to it; `physics.save_state` slots as blobs; cold restore from a World snapshot and exact restore from snapshot plus blob | R11-19, R11-39, R11-40 | luna-physics-module, luna-capi | exact restore continues bit for bit; cold restore is deterministic; disable/enable continuity tests pass |
| R11-44 | Enforcement and cleanup | typed resource map removed; `crates/luna/tests/paradigm.rs`; module crates split into `contract` and `module` features; `clippy.toml` disallowed methods in simulation crates; legacy capability allowlist and aliases emptied; every design document reread against the code; checklist | all | all | every check of §18 passes; `docs/checklist.md` E reruns green |

### 20.2 Batches

Batches are earliest-start levels: every ticket depends only on earlier batches. Tickets in one batch can run in parallel; the notes say where they meet.

| Batch | Tickets | Conflicts to watch |
|---|---|---|
| 1 | R11-01, R11-02, R11-03, R11-04, R11-05 | R11-02 and R11-03 both touch `luna-app/src/capability.rs` (status kinds vs descriptor fields); merge R11-02 first |
| 2 | R11-06, R11-07, R11-08 | R11-06 and R11-07 both touch `luna-ecs/src/world.rs` (registration vs structural paths) |
| 3 | R11-09, R11-10, R11-11, R11-12 | R11-11 and R11-12 both in `luna-physics-module/src/lib.rs` (listener vs layers); R11-09 and R11-10 both add core capabilities in `core_module.rs` |
| 4 | R11-13, R11-14, R11-15, R11-16, R11-17, R11-18 | R11-14 and R11-15 in `luna-app` (`module.rs`/`app.rs` vs `hot/`); R11-16 renames `Transform` in physics, renderer, C and demo: merge it last in the batch; R11-14 touches every module's manifest (one line each) |
| 5 | R11-19, R11-20, R11-21, R11-22, R11-23, R11-24, R11-25 | `abi.json` and `luna.h` gain entries from R11-19, R11-20, R11-21, R11-22 (append both sides, regenerate the header); R11-21 and R11-23 both edit `luna/src/lib.rs`; R11-24 and R11-25 both touch `luna-physics-module` (renderer types vs schedule) |
| 6 | R11-26, R11-27, R11-28, R11-29, R11-30, R11-31, R11-32 | R11-29 and R11-30 both in `luna-ui` (`names.rs`/`kinds.rs` vs `draw/`); R11-28 and R11-30 both in `luna-renderer` (slots vs the `ui` pass) |
| 7 | R11-33, R11-34, R11-35, R11-36 | R11-33 and R11-34 both in `luna-renderer/src/gpu.rs`; R11-34 and R11-36 both in `luna-physics-module` (debug draw vs joints) |
| 8 | R11-37, R11-42 | — |
| 9 | R11-38 | — |
| 10 | R11-39, R11-40, R11-41 | R11-39 and R11-40 both touch `luna-capi/src/physics_objects.rs` (hair functions) |
| 11 | R11-43 | — |
| 12 | R11-44 | — |

Critical path (12 tickets): R11-01 → R11-06 → R11-10 → R11-16 → R11-25 → R11-31 → R11-36 → R11-37 → R11-38 → R11-39 / R11-40 → R11-43 → R11-44. The physics chain is the long pole: each of its tickets rewrites a part of `luna-physics-module`, so they run one after another. The renderer chain (R11-24 → R11-28 → R11-34) and the UI tickets have slack.

### 20.3 Physics migration steps

PHYS §8's nine steps map to R11-05 (1), R11-08 (2), R11-11 (3), R11-31 (4), R11-36 (5), R11-37, R11-38 and R11-40 (6), R11-12 (7), R11-43 (8). Step 9 (docs and the ADR) is done by this ticket: ADR 0018 and `docs/design/physics.md` "Physics on luna's terms".

### 20.4 UI tickets

`docs/design/ui.md` §13.3 says per pending UI ticket what changes. In short: text tickets (U7, U8a, U8c) are unaffected; U2 and U3 (batch 2, finishing now) land as designed with the notes there; batch 3 onward resumes in stages: U4, U5, U8b and U3c after R11-17, U9, U10, U11 and U40 after R11-27, widget tickets (U13 onward) after R11-29, U3b, U27 and U27c after R11-30 and R11-28.
