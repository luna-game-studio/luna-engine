# Audit of luna's current development paradigm

Research for issue #119 (map #115, requirement R11). The question: what development paradigm does luna follow today, where are its subsystems inconsistent, and where do the paradigm's rules cost performance or flexibility?

Notes:

- Audited at commit `5c151e4` (2026-11-08). Every claim cites `path:line` (paths relative to `crates/` unless they start with `docs/`). "Derived" marks a conclusion drawn from the cited code rather than stated in it.
- Measured numbers come from throwaway probes that are not committed: a release-build micro-benchmark over `luna-ecs` (an example binary), and release-build test probes against `luna-app`, `luna-physics-module` and the demo App on the null backend. Machine: Linux, 16 hardware threads. Costs nobody measured say "unmeasured".
- Sections 2 to 9 go area by area. Sections 10 to 13 collect the cross-cutting inconsistencies, costs, gameplay gaps and doc drift. Section 14 lists what the paradigm design (#121) has to decide.

## 1. Summary

luna has a written paradigm, the "five rules" of `docs/guides/module-authoring.md:5-11` (POD components, state in the World, systems over queries, modules talk only through World data and capabilities, every feature ships capabilities). The ECS core and the hot-module ABI follow it closely. The big engine modules do not: each one invented its own shape.

- **The ECS core is small and consistent.** Name-keyed POD descriptors, archetype tables, one query engine shared by Rust, C and hot modules, row-range parallelism, bounded event channels, entity-owned blobs and change logs (`luna-ecs/src/*.rs`). Its costs are per-call allocations and coarse write stamping (every `&mut` row counts as changed), not structural flaws (section 2).
- **Systems are opaque closures in a single ordered list.** No declared reads/writes, no ordering constraints, no run conditions, no fixed-timestep stage (`luna-ecs/src/schedule.rs:5-14,40-59`). A module reload moves its systems to the end of their stage (verified by a probe, section 3).
- **"State lives in the World" is honoured in letter, not in spirit.** Apart from the renderer's scene components and the UI tree, engine modules keep their real state in an opaque Rust resource that C, hot modules and MCP cannot see: `Physics` (`luna-physics-module/src/lib.rs:371-396`), `Renderer` (`luna-renderer/src/lib.rs:424-432`), `RenderAssets`, `Input`, `Actions`, `Services`, `UiNames`. Modules take that resource out of the World and put it back every frame (`remove_resource`/`insert_resource`), which reboxes it.
- **There are three ways to talk between modules, used inconsistently**: POD components (renderer, UI tree), opaque resources (physics debug draw, hair, input) and direct Rust calls across crates (the facade calls `luna_ui::set_screen_size`, physics borrows `luna_renderer::Transform`). The event channels of ADR 0005 have no producer in any engine module.
- **Handles come in five shapes**: `Entity` (u64), RHI `XxxHandle(u64)`, render-graph `usize` ids, bare `u32` asset indices (meshes, materials, textures, shapes, group filters), and caller-chosen `u64` keys (strands, dynamic meshes). The C API adds "+1" encodings for layers and group filters.
- **Change detection exists twice.** Tick filters (`changed::<T>()`) have no user in engine code; the renderer and UI use change logs; physics ignores both and diffs every body every frame.
- **Agents and C get the engine through three overlapping surfaces** (capabilities as JSON, hand-written C functions, the hot-module host table) with three status-code tables that disagree.
- **Gameplay basics are missing**: no transform hierarchy, no scenes or prefabs, no assets as data, no collision events, no observers or hooks, no state machines, no timers, no scripting host, no fixed-update stage, no world save. Hot modules cannot read input, time, resources or physics.
- **The docs drift.** `docs/design/ui.md` and `architecture.md` describe a UI module that does not exist yet; `ecs.md` names a query struct and iterators that differ from the code.

## 2. ECS (`luna-ecs`)

### Rules it follows

- **Components are POD by name.** `component!` emits `#[repr(C)]`, `Copy`, and a descriptor named `<crate>::<Type>` from `CARGO_PKG_NAME` (`luna-ecs/src/component.rs:102-127`). Registering a name twice with a different layout is `LayoutMismatch` (`luna-ecs/src/world.rs:171-178`). Fields come from a closed scalar set that includes `Entity` (`component.rs:10-23`).
- **Storage**: one `Table` per sorted id set, 16-byte aligned columns of bytes, a `u32` tick per row (`table.rs:8-12,68-72`). Tables are looked up through `HashMap<Box<[ComponentId]>, u32>` (`world.rs:18,222-235`); there is no add/remove edge cache, so each structural change builds, sorts and hashes a new id list (`world.rs:366-378,441-443`).
- **Resources** are `HashMap<TypeId, Box<dyn Any + Send + Sync>>` (`world.rs:19,699-716`): Rust-only, invisible to reflection, C, hot modules and MCP.
- **Queries**: one engine, `QueryDesc { terms: Vec<Access>, with, without, changed }` (`query.rs:14-21`), built from Rust tuples (`query.rs:534-542`) or at runtime (`query.rs:545-555`). A run needs `&mut World` (`query.rs:427,443,495`), so only one query runs at a time.
- **Parallelism** is row ranges of one query on rayon (`query.rs:252-274,443-458`); wasm runs the same code serially (`query.rs:276-282`). Systems never run in parallel (`schedule.rs:28,71-82`).
- **Commands** are boxed `FnOnce(&mut World)` closures (`commands.rs:6,23-25`). Entity ids are reserved through a `Mutex` shared with the World (`entity.rs:63-80`), and every plain `spawn` also takes that lock (`entity.rs:105-109`).
- **Change ticks**: every write takes a fresh tick (`world.rs:380,466`), every query run takes one (`query.rs:357`), and a write term stamps every row it hands out, whether the closure writes or not (`query.rs:196-200`).
- **Change logs**: per component, opt-in, bounded to `max(4096, 4 × live entities)` (`world.rs:38-90,500-531`). Query writes are logged after the run by rescanning every matched row's tick (`world.rs:549-568`).
- **Blobs** live in `HashMap<Entity, Vec<(BlobId, Box<[u8]>)>>` beside the tables (`world.rs:26,615-627`).
- **Event channels** are `VecDeque<(Box<[u8]>, Box<[u8]>)>`, bounded by count and payload bytes (`event.rs:42-90`). Channel lookup by name is a linear scan (`world.rs:654-660`).

### Measured costs (release, single table unless noted)

| Operation | 1 000 entities | 100 000 entities |
|---|---|---|
| `for_each` `(&mut Pos, &Vel)`, cached `QueryState` | 1.8 µs | 216 µs |
| same, read-only `(&Pos, &Vel)` | 0.7 µs | 80 µs |
| same, `par_for_each` | 12.1 µs | 41 µs |
| `for_each` `&mut` with the component's change log tracked | 3.6 µs | 354 µs |
| same, closure writes nothing | 3.0 µs | 302 µs |
| `get::<Pos>(e)` for every entity | 13.9 µs | 1 375 µs |
| `get_mut::<Pos>(e)` for every entity, log tracked | 16.0 µs | 1 622 µs |
| `send_event` per entity, 8-byte record | 42.6 µs | 2 965 µs |
| insert + remove a tag per entity via `Commands` | 250 µs | 23.7 ms |
| same, direct `insert`/`remove` | 178 µs | 17.3 ms |

10 000 entities spread over many tables:

| | 10 tables | 500 tables |
|---|---|---|
| `for_each`, cached | 11 µs | 92 µs |
| `par_for_each`, cached | 18 µs | 161 µs |
| `changed::<Vel>()` with nothing changed | 5 µs | 65 µs |

What the numbers show:

- **Write access costs 2.7× read access** at 100k rows (216 vs 80 µs), because every `&mut` term writes a tick per row (`query.rs:196-200`). A tracked change log adds another 40 to 65 % and logs every row whether or not it changed (302 µs for a closure that writes nothing). Derived: any system that iterates `&mut Transform` over everything turns the renderer's change-log extraction into a full scan (`luna-renderer/src/instances.rs:73-91`).
- **Random access by id is ~14 ns per call**, for sequential ids. Each `get` hashes a `TypeId` through the default SipHash map (`world.rs:198-203`) and binary-searches the table's ids (`table.rs:87-89`).
- **Per-table overhead is ~180 ns per run** (92 µs over 500 tables vs 11 µs over 10). `table_ptrs` allocates five `Vec`s per matched table per run (`query.rs:376-414`). Fragmented archetypes make `par_for_each` slower than serial: tiny tables each become a rayon task (`query.rs:252-265`).
- **`par_for_each` loses at 10k rows and below** (12 µs vs 1.8 µs at 1k; 18 µs vs 11 µs at 10k) and wins 5× at 100k. Nothing picks serial or parallel for the caller.
- **Each event costs ~30 ns and two boxed slices** (`world.rs:668-678`, `event.rs:65-90`); each command one boxed closure (`commands.rs:23-25`).
- **Structural changes cost ~90 ns each** without an edge cache.
- **Change ticks**: the demo consumes 89 ticks per frame (probe), so a `u32` tick lasts days. But `get_mut` consumes one tick per call (100 000 per 100k-entity loop, measured), so a game that writes 100k components per frame by id crosses 2^31 ticks in about 6 minutes at 60 fps. Nothing clamps old ticks (no hit for `clamp`/`check_tick` in `luna-ecs/src`), so after that `is_newer` (`query.rs:170-172`) reports long-untouched rows as changed. Derived; unmeasured in a running game.

### Weaknesses

- Systems cannot declare access, so the schedule cannot run two systems at once or detect conflicting writers. R2.3 allows this, but it caps scaling at "parallel inside one query".
- Typed chunk iteration (`for_each_chunk` with `&[T]` slices) does not exist; only raw chunks do (`query.rs:495-529`). Rust code cannot get SIMD-friendly slices without `unsafe`.
- `QueryState` caches table matches, but every engine module builds a new one each frame (`world.query::<…>()` inside systems: `luna-renderer/src/gpu.rs:1083,1130,1140`, `luna-physics-module/src/lib.rs:1228,1271`, `fps-and-replay/src/lib.rs:325-456`). Re-matching is cheap today (measured: no difference at 10 tables, +10 % at 500), but it resets `last_run`, so a `changed` filter could never work in those systems, and it hides the cost model from authors.
- No relationships, observers, hooks, sparse storage, per-row added ticks or table freeing (`docs/design/ecs.md:76` lists them as out of v1).

## 3. App, modules, capabilities (`luna-app`)

### Rules it follows

- **Module** = manifest + `load` + optional `unload` + `faulted` (`luna-app/src/module.rs:28-38`). `load` registers systems and capabilities through `ModuleContext`, which records ownership (`module.rs:41-78`). Disabling removes those registrations and runs `unload`; World data stays (`app.rs:266-272,304-309`).
- **Plugin** = named list of modules (`module.rs:142-159`).
- **Ordering**: modules sit in dependency order (`app.rs:123-180`), but systems are ordered only by stage and insertion (`schedule.rs:40-59`).
- **Capabilities** are `Fn(&mut App, serde_json::Value) -> Result<Value, CapError>` in a `BTreeMap` (`module.rs:71-77`, `capability.rs:197,228-249`). The id rule (`<area>.<verb_noun>`) is checked only for syntax and only in tests (`testing.rs:66-73`).
- **Core module** `luna.core` registers `module.*` and `ecs.*` (`core_module.rs:301-532`). `ecs.spawn` fills missing fields with zero bytes (`core_module.rs:136-139`); components have no defaults.
- **Hot modules** (`hot/mod.rs`): native `cdylib` via libloading with a shadow copy (`hot/native.rs:23-35`), wasm via wasmi (`hot/wasm.rs`). Registration is JSON parsed once (`hot/mod.rs:398-450`). Per frame there is no JSON.
- **Faults**: a panic, trap or negative status faults the module; it is unloaded after `update` and dependents keep running (`app.rs:53-68`).

### Weaknesses

- **Reload changes system order.** `add_system` inserts at the end of the stage (`schedule.rs:48`), and reload is disable + enable (`app.rs:106-109`). A probe with modules `a` then `b` gave `["a.sys", "b.sys"]` before `reload_module("a")` and `["b.sys", "a.sys"]` after. Behaviour that depends on order (physics before hair, `docs/design/physics.md` says hair "runs after" the step) silently changes after a reload.
- **No declared ordering between modules' systems.** Physics hair relies on insertion order (`luna-physics-module/src/hair.rs:720-724` declares only a module dependency).
- **Static modules keep state in `self` or resources freely**; only hot modules are told to keep none (ADR 0001). The rule "a module keeps nothing it cannot rebuild in `load`" (`docs/guides/module-authoring.md:8`) has no enforcement for static modules, and physics keeps a whole simulation (section 7).
- **Disabling a module leaves its resources in the World** (`app.rs:304-309`); each module decides on its own whether to remove, snapshot or keep them (physics snapshots, the renderer drops its device, UI keeps everything).
- **App code outside modules is second class.** The demo adds systems straight to `app.schedule` (`fps-and-replay/src/lib.rs:60-65`): they cannot be disabled, reloaded or described to agents, and they break rule 5.
- Faulted modules do not cascade: dependents keep running without them (`app.rs:59-60`, marked as a shortcut).

## 4. Hot ABI, C API, MCP (`luna-abi`, `luna-capi`, `luna-mcp`, `luna-agent-link`)

### Rules they follow

- **Hot ABI** (`luna-abi/src/lib.rs:68-141`): integers, `(ptr, len)` and JSON. At load a module registers components, systems, capabilities and channels; in `run_chunk` it gets raw columns and deferred commands; only in `invoke` can it `get`, run a serial `query`, read events and read blobs (`hot/mod.rs:546-551,629-631`).
  - Native chunks are zero-copy (`hot/native.rs:91-103`) and parallel systems split into 4 096-row parts (`hot/native.rs:119,134-183`).
  - wasm copies every column into module memory and written columns back, per chunk, serially behind a `Mutex` (`hot/wasm.rs:146-199`, `hot/mod.rs:121,767-773`).
  - Each hot system run rebuilds a layout table of every component and channel (`hot/mod.rs:344-354,364`).
- **C API** (`luna-capi`): 108 hand-written `extern "C"` functions; cbindgen generates the header (`luna-capi/include/luna.h`, `cbindgen.toml`). `LunaApp` is used from one thread at a time (`luna-capi/src/lib.rs:43`); errors go to a thread-local `LAST_ERROR` that success never clears (`lib.rs:117-137`).
  - Physics objects, UI spawn, input simulation and actions are capability calls in disguise: C → JSON text → `Value` → handler → `Value` → text (`physics_objects.rs:1-4,68-84`, `ui.rs:75`).
- **MCP**: four static tools (ADR 0003, `luna-mcp/src/server.rs:56-112`). The engine is a WebSocket client; requests are served only in `luna_agent_link::pump`, called by `luna::step` after `app.update()` (`luna/src/lib.rs:46-47`, `luna-agent-link/src/lib.rs:114-163`).

### Inconsistencies

- **Three status tables.** C: −1 NULL, −4 FAILED (`luna-capi/src/lib.rs:30-41`). Hot ABI: −1 FAILED, −4 WRONG_PHASE (`luna-abi/src/lib.rs:33-37`). MCP: JSON-RPC codes (`luna-agent-link/src/protocol.rs`).
- **Queries and stages encode differently.** C uses numeric ids and `u32` constants (`luna-capi/src/ecs.rs:16-34`); the hot ABI uses names and strings (`hot/mod.rs:255-305`). C supports `changed` filters; the hot ABI always passes none (`hot/mod.rs:290`).
- **A failing system means different things.** A C system's status is dropped (`luna-capi/src/ecs.rs:282-291`; `run_chunks` returns it at `ecs.rs:279`); a hot system's negative status faults the module (`hot/mod.rs:775-781`).
- **Invalid arguments are lost from C capabilities**: a C callback returning `LUNA_ERR_INVALID` becomes `Failed` (`luna-capi/src/module.rs:153-157`), while hot modules' `INVALID_ARGS` becomes `InvalidArgs` (`hot/mod.rs:831`).
- **Duplicated parsers disagree.** The C component-descriptor parser (`luna-capi/src/ecs.rs:205,221-226`) and `reflect::parse_descriptor` (`luna-app/src/reflect.rs:136-150`) accept different inputs; the C capability-descriptor parser (`luna-capi/src/module.rs:427-474`) duplicates `CapabilityDesc::from_json` (`capability.rs:82-125`) and defaults example `args` differently.
- **Same mistake, different code**: a bad entity is `INVALID` in the ECS calls (`luna-capi/src/ecs.rs:125`) and `NOT_FOUND` in physics, blobs and UI (`physics.rs:153`, `blob.rs:12`, `ui.rs:25`).
- **Capability ids break their own rule.** Verb-less ids (`platform.input`, `platform.info`, `ecs.components`, `ecs.events`, `render.stats`, `physics.stats`, `ui.tree`, `physics.debug_draw`) and three shapes inside one area (`physics.create_body` next to `physics.character.create`; `platform.set_cursor` next to `platform.clipboard.set` and `platform.virtual_keyboard.set`).
- **`luna_search`'s `module` filter is an id prefix** (`luna-mcp/src/docs.rs:305-313`); passing a real module name (`luna.renderer`) matches nothing.
- **luna-mcp keeps its own copy of `CapabilityDesc`** (`luna-mcp/src/catalog.rs:4-23`).

### Gaps

- Hot modules cannot read resources (`Input`, `Time`, `Actions`), call capabilities, read other entities or events inside a system, raycast, or create physics objects (host table `luna-abi/src/lib.rs:68-141`).
- C cannot add a windowed renderer or the agent link (`luna-capi/Cargo.toml` has no `luna-agent-link`; `luna_app_update` never pumps, `luna-capi/src/lib.rs:249-254`). A C-hosted game is invisible to agents.
- The example hot module keeps statics (`luna-example-hot-counter/src/lib.rs:44-47`) despite ADR 0001's "no state of their own".
- Entity ids exceed 2^53 once a slot's generation passes 2^21 (`luna-ecs/src/entity.rs:12`); JSON clients that read numbers as doubles (JavaScript) would round them. Derived.

## 5. Platform and the facade (`luna-platform`, `luna`)

### Rules they follow

- `luna-platform` has no ECS dependency. `Services` is an `Arc<Mutex<State>>` shared handle (`luna-platform/src/services.rs:248-251`); `Input` is plain state with non-POD collections (`input.rs:277-298`); `Actions` is a `BTreeMap<String, Action>` (`actions.rs:199-202`); `Assets` is an async request API (`assets.rs:43-93`) used only by its own tests.
- `PlatformModule` lives in the facade, not in `luna-platform` (`luna/src/platform_module.rs:19`). It registers about 16 capabilities and no systems (`platform_module.rs:418-873`).
- Input reaches the World as a resource, not as events: `luna::step` deep-clones `Input` into the World every frame (`luna/src/lib.rs:39`), copies `Time` (`lib.rs:40`) and records `RecentInput` (`lib.rs:36-38`, `platform_module.rs:29-35`).

### Weaknesses

- **The frame loop is outside the schedule.** Input publication, action update, UI screen size and agent pumping happen in `luna::step` (`luna/src/lib.rs:27-49`), not in systems. They run whether or not `luna.platform` is enabled, and the C host reimplements them in `luna_platform_step` (`luna-capi/src/platform.rs:115-130`).
- **The facade knows about UI** (`luna/src/lib.rs:41-45` calls `luna_ui::set_screen_size`), so the layering in `docs/design/architecture.md:7-28` (engine modules above the core, the facade a re-export) is inverted: the runner depends on one engine module's API.
- **Per-frame clones**: the whole `Input` (hash sets, maps, event strings; `luna/src/lib.rs:39`), twice on the C path (`luna-capi/src/platform.rs:122`); `Actions::update` allocates a `String` per action per frame (`actions.rs:288`). Unmeasured; small at today's sizes.
- **No mouse delta and no gameplay action set**: the demo keeps its own `DragCursor` resource (`fps-and-replay/src/lib.rs:432-453`) and reads raw `KeyCode`s (`lib.rs:449-451`) while only the `ui_*` action set exists (`platform_module.rs:422-434`).
- Units differ: input and IME in physical pixels (`input.rs:285`), UI in logical units.

## 6. RHI, render graph, renderer, virtual geometry

### Rules they follow

- **RHI** (`luna-rhi`): `#[repr(transparent)]` `u64` handles with slot + generation (`luna-rhi/src/types.rs:5-40`, `pool.rs:20-31`), recorded `CommandList` translated at submit, `Box<dyn Backend>` (ADR 0002; `lib.rs:52`). The handle field is public and handles carry no device identity, so a stale handle from a dropped device can validate on a new one (`pool.rs:24`).
- **Render graph** (`luna-render-graph`): rebuilt every frame with `String` names per resource and pass (`luna-render-graph/src/lib.rs:87,125`), boxed record closures (`lib.rs:122`), a `BTreeMap` per pass plus a `HashMap` in compile (`lib.rs:222-298`); pass names are built with `format!` (`luna-renderer/src/gpu.rs:1583,1588,1758`). `docs/design/render-graph.md:16` says "a few `Vec`s".
- **Renderer** (`luna-renderer`): components `Transform`, `Camera`, `MeshInstance`, `DirectionalLight`, `PointLight` (`luna-renderer/src/lib.rs:44-126`); assets in the `RenderAssets` resource as bare `u32`-indexed `Vec`s (`lib.rs:172-204`); GPU state inside the `Renderer` resource (`lib.rs:424-432`). One exclusive `Render`-stage system takes `Renderer` out of the World and puts it back (`lib.rs:583-593`).
- **Extraction**: instances follow change logs and upload dirty ranges (`instances.rs:73-205`, `gpu.rs:1109-1120`). Camera, lights and materials are rebuilt every frame: two light queries into a fresh `Vec` and a full upload (`gpu.rs:1128-1148,1214-1215`), a new `Vec<MaterialGpu>` compared with the last (`gpu.rs:762-774`). Dynamic meshes are repacked and fully uploaded every frame (`dynamic_meshes.rs:118-129`).
- **Configuration** is a constructor struct (`RendererConfig`, `lib.rs:311-333`) plus a `RenderSettings` resource (`lib.rs:263-283`).
- **Disable/enable** drops the device and rebuilds everything: pipelines, meshes, textures (`lib.rs:639-641`, `gpu.rs:712,750`; tested at `luna-renderer/tests/module.rs:272-300`).
- **C**: no `luna_render_*` functions; C reaches the renderer only through generic components and `luna_capability_invoke`. The only C path that adds a renderer is a 1×1 offscreen one as a side effect of `luna_physics_hair_add_module` (`luna-capi/src/physics_objects.rs:688-696`).
- **MCP**: ten `render.*` capabilities (`luna-renderer/src/caps.rs:277-509`). `render.stats` is tagged read-only and idempotent but does a blocking GPU readback (`lib.rs:541-543`, `gpu.rs:1349-1351`).

### Weaknesses

- **`Transform` is owned by the renderer.** Physics, the C API and gameplay depend on `luna-renderer` to move anything (`luna-physics-module/src/lib.rs:61`, `luna-capi/src/physics.rs:12`). Its stable name is `luna-renderer::Transform`, so moving it later changes the name every C, hot module and agent uses.
- **No extension point.** Hair strands, dynamic meshes and the debug overlay are hard-wired into the frame graph (`gpu.rs:1840,1884,1913`); other modules can only publish into fixed resources (`RenderStrands`, `RenderDynamicMeshes`, `DebugDraw`).
- **Assets cannot be removed or replaced**, and adding one mesh re-uploads every mesh (`gpu.rs:853-856`, marked as a shortcut). Adding a texture on the portable path rebuilds the whole texture array (`gpu.rs:815-848`).
- **Vulkan allocates a staging buffer per `write_buffer`** (`luna-rhi/src/vulkan/mod.rs:1846-1852`), and the bindless path writes a slot table per pass (`luna-renderer/src/bindless.rs:413`). Unmeasured.
- **The renderer is single-threaded**: no rayon in these crates; extraction runs serially in one system.
- Native wgpu is built with only the `vulkan` feature, so on macOS `Backend::Auto` falls back to the null backend with a log line (`luna-renderer/src/lib.rs:370-380`).

## 7. Physics (`luna-physics`, `luna-physics-module`, `luna-physics-hair`)

### Rules they follow

- **`luna-physics` is a side world with no ECS.** `PhysicsWorld` owns its `BodyManager` and is edited through `&mut self` (`luna-physics/src/world/mod.rs:41-57`); its step runs on the global rayon pool with deterministic merges (`step/mod.rs:1-5`).
- **The module keeps it in the `Physics` resource** with `entities: BTreeMap<BodyId, Entity>`, `applied: BTreeMap<BodyId, RigidBody>` and per-kind `Objects` maps (`luna-physics-module/src/lib.rs:371-396`, `objects.rs:15-21`). Entity → body goes through the `PhysicsBody { id: u64 }` component (`lib.rs:159`).
- **Sync-in (PreUpdate)** creates bodies for new `RigidBody` entities, removes stale ones, then compares every `(PhysicsBody, RigidBody, Transform, Velocity)` row against its body in a `par_for_each`, pushing differences into a `Mutex<Vec>` sorted by entity (`lib.rs:1189-1298`). It uses neither change ticks nor change logs.
- **Sync-out (PostUpdate)** writes `Transform`/`Velocity` only for awake bodies (`lib.rs:1370-1380`).
- **Shapes and group filters** are `u32` indices into `PhysicsShapes` / `PhysicsGroupFilters`, with `add` and no remove (`lib.rs:272-315`).
- **Configuration**: `fixed_dt = 1/60`, `max_steps_per_frame = 4` and `MAX_BODIES = 65536` are constants (`lib.rs:76,447-449`), changed at runtime only through `physics.set_settings`. `PhysicsLayers` is read once at load (`lib.rs:1443`).
- **Disable/enable** turns `Physics` into a `PhysicsSnapshot` (bodies as bytes, constraints as values) and rebuilds the world on load (`lib.rs:922-1045,1437-1468`). This is the only engine module that serializes its side world; it satisfies R3.3's "or can be serialized" branch.
- **C**: `LunaPhysicsBodyDesc` encodes `layer` and `group_filter` as "+1, 0 = default" (`luna-capi/src/physics.rs:41-47`), while Rust uses `NO_GROUP_FILTER = u32::MAX` (`lib.rs:75`). Object creation from C goes through JSON and `app.invoke` (`physics_objects.rs:67-99`).
- **MCP**: about 45 `physics.*` ids (`caps.rs:530-884` and the `*_caps.rs` files).

### Inconsistencies inside physics

- **Declarative vs imperative.** Spawning `RigidBody` or `PhysicsHair` creates the object (`lib.rs:1225-1262`, `hair.rs:572-596`). `PhysicsJoint`, `Character`, `Vehicle`, `SoftBody` and `Ragdoll` exist only through `create_*` functions; a hand-spawned component does nothing (`joint.rs:557-577`, `character.rs:266-295`, `soft.rs:357-370`, `ragdoll.rs:424-440`).
- **Rust API shapes differ**: bodies take typed structs (`lib.rs:790`); characters, soft bodies, ragdolls, joint motors and hair take `&serde_json::Value` (`character.rs:124`, `soft.rs:144`, `ragdoll.rs:310`, `joint.rs:634`, `hair.rs:235`); vehicles and joints mix positional args with `Option<&Value>` (`vehicle.rs:345`, `joint.rs:476`).
- **Which components are inputs differs.** Edits to a ragdoll part's or soft body's `Transform` are ignored and overwritten, because `apply_changes` requires `RigidBody` (`lib.rs:1271`); a character treats a `Transform` edit as a teleport (`character.rs:286`).
- **Write-back differs.** Rigid bodies write only when awake; vehicles and ragdolls compare first (`vehicle.rs:543`, `ragdoll.rs:455`); characters write `Transform` and `CharacterState` every frame (`character.rs:383-401`); soft bodies write every frame even asleep (`soft.rs:371-376`).
- **Losing the referenced body differs.** Joints despawn (`joint.rs:589-591`), vehicles leave stale components (`vehicle.rs:443-457`), ragdolls despawn all parts (`ragdoll.rs:415-422`).
- **Timesteps differ.** Rigid bodies use the fixed accumulator; hair uses frame `dt` clamped to 0.1, ignores pause and `physics.step` (`hair.rs:608`).
- **Hair collides only with convex hulls** (`luna-physics-hair/src/hair.rs:1396`), so it passes through every box, sphere, capsule and cylinder body, floors included.
- The module declares no dependency on `luna.renderer` (`lib.rs:1406`) although it uses its `Transform` and `DebugDraw`.

### Costs

- **Sync-in scans every body every frame.** Probe: 10 000 static bodies with nothing changing cost 0.99 ms per frame in `sync_in`, which is the whole `update` (0.99 ms); 1 000 bodies cost 0.11 ms. That is ~100 ns per idle body per frame, before any simulation.
- **Every capability or C create/remove runs a full `sync_in`** (`lib.rs:800-805,830`, `joint.rs:486`, `caps.rs:322,432`), so creating N bodies one call at a time is O(N²). Derived.
- **`remove_resource`/`insert_resource` reboxes `Physics`** in sync-in, sync-out, `apply_impulse` and debug draw (`lib.rs:1190,1197,843-854`), and hair does it to `Renderer` every frame (`hair.rs:544`).
- **Characters**: `pre_step` collects every character, then for each virtual character every other one, every step (`character.rs:302,327-334`). O(n²), unmeasured.
- **Hair**: a GPU→CPU readback every frame even with debug draw off (`hair.rs:687,703`), plus per-frame `Vec`s (`hair.rs:572-580,873`). Unmeasured.
- **Shapes leak**: every create adds a shape that is never removed (`lib.rs:803`, `character.rs:176`, `vehicle.rs:371`, `ragdoll.rs:344`, `hair.rs:211`).
- `world.update`'s `PhysicsUpdateError` is discarded, so contact-buffer overflow is silent (`lib.rs:636`).

## 8. UI and text (`luna-ui`, `luna-text`, `docs/design/ui.md`)

### Rules they follow

- **UI tree as components** (ADR 0004): `UiNode` holds parent, first/last child and sibling links (`luna-ui/src/components.rs:52-62`). C, hot modules and MCP edit the tree through request components (`UiAttach`, `UiDetach`, `UiDespawn`, `UiSpawnKind`, `components.rs:231-246`) applied in change-tick order (`tree.rs:256,264-292`); Rust calls `tree::attach` and friends directly (`tree.rs:39-113`).
- **Side state**: `Repair.seen` is a `HashMap` copy of every `UiNode`, held twice (one `Repair` per stage; `tree.rs:127`, `lib.rs:83-85`). Names are interned in the Rust resource `UiNames` (`names.rs:5`), which C and hot modules cannot read, so `UiSpawnKind.kind` (a `u32`) is unusable outside Rust.
- **Layout places every node every frame** and rebuilds every root's pre-order on any tree change (`layout/mod.rs:103-117`, both marked as shortcuts).
- **`luna-text` is a library with no ECS, module, C API or capabilities**, and no crate depends on it (no hit for `luna_text` outside the crate except a DOM id in `luna-platform/src/web.rs:28`). Its shaper is a `thread_local!` `RefCell` (`luna-text/src/shape.rs:18-21`); fonts are `FontId(u32)` (`fonts.rs:15,133`).
- **UI capabilities**: `ui.tree`, `ui.get`, `ui.set`, `ui.spawn`, `ui.reparent` (`luna-ui/src/caps/mod.rs:249-359`), with the screen root hard-coded as `1 << 32` (`caps/mod.rs:247`). `ui.set` lets agents write outputs such as `UiKind` and `UiRoot` (`caps/mod.rs:47,56`).

### State versus the design

luna-ui is the U1 tree and placement only. Not in code (grep): `UiEvent`, `RenderUi`, input routing, focus, themes, arrangers, widgets, the `ui` render pass, `ui.find`/`ui.despawn`/`ui.events`/`ui.stats`, `luna_ui_despawn`/`luna_ui_text_*`. That matches the checklist (`docs/checklist.md:159-170`), but `docs/design/ui.md` describes it in the present tense. The UI reads no input; `UiState` is written once at creation (`kinds.rs:54`) and never again.

## 9. The demo (`fps-and-replay`)

The demo is the best evidence of what a gameplay programmer must write today (`fps-and-replay/src/lib.rs`):

- **Systems outside any module** (`lib.rs:60-65`); the scene is imperative Rust (`lib.rs:100-288`) and meshes are `include_bytes!` (`lib.rs:28-30`).
- **Polling instead of hooks**: every frame, `draw_bodies` queries bodies, ragdoll parts and characters without a `MeshInstance` and gives them one (`lib.rs:324-358`).
- **Pools instead of hierarchy**: vehicle wheels are a pool of entities re-inserted every frame from `vehicle_wheels` (`lib.rs:401-427`); soft-body meshes are rebuilt and re-inserted into `RenderDynamicMeshes` every frame (`lib.rs:386-399`).
- **Borrow workarounds**: `remove_resource`/`insert_resource` around its own state (`lib.rs:386,428`).
- **Probe**: 62 entities, 9 systems, 89 change ticks and 39 logged `Transform` writes per frame (wheels re-inserted, awake bodies, the camera's `&mut` query), 0.33 ms per frame on the null backend.

## 10. Cross-cutting inconsistencies

| Topic | What differs | Evidence |
|---|---|---|
| Where state lives | ECS components (renderer scene, UI tree), opaque Rust resources (`Physics`, `Renderer`, `RenderAssets`, `Input`, `Actions`, `UiNames`), private closure state (UI `Repair`, layout cache), a side world (physics), statics (hot-counter) | `luna-physics-module/src/lib.rs:371`, `luna-renderer/src/lib.rs:172,424`, `luna/src/lib.rs:39`, `luna-ui/src/tree.rs:127`, `luna-example-hot-counter/src/lib.rs:44-47` |
| Shared data references | ADR 0006 says shared resources are entities; UI uses `Option<Entity>` (`luna-ui/src/components.rs:125,169`); renderer, physics and text use bare `u32` indices | `luna-renderer/src/lib.rs:104-107`, `luna-physics-module/src/lib.rs:272-315`, `luna-text/src/fonts.rs:15` |
| Handles | `Entity` (`NonZeroU64`, private), RHI `XxxHandle(pub u64)`, graph `usize`, asset `u32`, caller-picked `u64` keys, C "+1" encodings | `luna-ecs/src/entity.rs:7`, `luna-rhi/src/types.rs:5-40`, `luna-render-graph/src/lib.rs:17,21`, `luna-renderer/src/strands.rs:39`, `luna-capi/src/physics.rs:41-47` |
| Events | ADR 0005 channels exist; no engine module sends to one. Input is a resource `Vec`, physics has no events, UI has none yet | grep `send_event`/`register_channel`: only `luna-ecs`, `luna-app` hot host, `luna-abi`, `luna-capi`, hot-counter |
| Change detection | tick filters (no engine user), change logs (renderer, UI), full diff (physics), unconditional writes (characters, soft bodies) | `luna-renderer/src/instances.rs:73-91`, `luna-ui/src/layout/mod.rs:96-97`, `luna-physics-module/src/lib.rs:1267-1294`, `character.rs:383-401` |
| Sync style | change-log extraction (renderer instances), rebuild every frame (lights, materials, dynamic meshes, UI layout), O(N) diff (physics) | sections 6 to 8 |
| Configuration | constructor struct (renderer), resource read at load (physics layers), constants + capability (physics step), component on an entity (UI settings) | `luna-renderer/src/lib.rs:311`, `luna-physics-module/src/lib.rs:76,447,1443`, `luna-ui/src/components.rs:213` |
| Module placement | own crate (`luna-ui`), `-module` crate (physics), facade (`PlatformModule`), inside the subsystem crate (renderer) | `luna/src/platform_module.rs:19` |
| Module dependencies | manifest says none while code uses another module's types and resources (physics → renderer) | `luna-physics-module/src/lib.rs:1406`, `lib.rs:61` |
| Capability ids | verb-less, verb-first and group-then-verb mixed in one area | section 4 |
| C naming | `luna_ui_*`, `luna_physics_*` module-prefixed; platform calls are not (`luna_clipboard_get`, `luna_action_state`) | `luna-capi/src/platform.rs` |
| Status codes | three tables (C, hot ABI, JSON-RPC) | section 4 |
| Rust API args | typed structs vs `serde_json::Value` inside one module | section 7 |
| Disable/enable | snapshot and rebuild (physics), drop device and rebuild (renderer), keep everything (UI), not applicable (platform: `luna::step` keeps running its work) | sections 5 to 8 |
| Frame-loop work | systems vs code in `luna::step` (input, actions, UI screen size, agent pump) | `luna/src/lib.rs:27-49` |

## 11. Costs

### Measured

| Cost | Number | Source |
|---|---|---|
| `&mut` query term stamps every row | 2.7× a read-only pass at 100k rows | section 2 table |
| Tracked change log on a written component | +40 to 65 %, logs rows the closure never wrote | section 2 table |
| `get`/`get_mut` by id | ~14 / 16 ns per call | section 2 table |
| Archetype fragmentation | ~180 ns per matched table per query run; `par_for_each` slower than serial over 500 small tables | section 2 table |
| `par_for_each` on small sets | 12 µs vs 1.8 µs serial at 1k rows | section 2 table |
| Event send | ~30 ns and two boxed slices per event | section 2 table |
| Structural change | ~90 ns direct, ~120 ns through `Commands` | section 2 table |
| Physics sync-in with idle bodies | ~100 ns per body per frame (0.99 ms for 10k static bodies) | section 7 |
| Change ticks per `get_mut` | 1 per call: 100k ticks for a 100k-entity loop | section 2 |

### Obvious but unmeasured

- Per-frame rebuilds: render graph with `String` names and boxed closures (`luna-render-graph/src/lib.rs:87,122,125`), lights and materials (`luna-renderer/src/gpu.rs:762-774,1128-1148`), dynamic meshes (`dynamic_meshes.rs:118-129`), UI layout of every node (`luna-ui/src/layout/mod.rs:115-117`).
- Per-frame clones: `Input` (`luna/src/lib.rs:39`), action names (`luna-platform/src/actions.rs:288`), services snapshot with cursor image and IME text (`services.rs:701-708`).
- Per-run allocations in the query engine (`luna-ecs/src/query.rs:376-414`) and per hot system (`luna-app/src/hot/mod.rs:344-354`).
- Resource reboxing through `remove_resource`/`insert_resource` (physics, renderer, hair, demo).
- wasm hot modules copy every column in and written columns out per chunk (`luna-app/src/hot/wasm.rs:146-199`).
- Vulkan staging buffer per `write_buffer` (`luna-rhi/src/vulkan/mod.rs:1846-1852`).
- O(n²) character pre-step (`luna-physics-module/src/character.rs:302,327-334`) and O(N²) one-at-a-time body creation through capabilities and C.
- Hair GPU readback every frame (`luna-physics-module/src/hair.rs:687,703`).
- Serial loops where the ECS offers row ranges: renderer extraction, physics sync-out, UI layout.

## 12. Gameplay gaps (each verified in code)

| Gap | How it was checked | What exists instead |
|---|---|---|
| Transform hierarchy, `Parent`/`Children`, propagation | grep `struct Parent`, `Children`, `ChildOf`, `GlobalTransform`, `fn propagate`: hits only in `luna-ui` | UI-only `UiNode` links; demo pools wheel entities |
| Scenes and prefabs | grep `prefab`: none; `scene` only in debug-draw and smoke scripts | imperative Rust (`fps-and-replay/src/lib.rs:100-288`) or a JSON list of capability calls (`docs/demo.md`) |
| Assets as data | grep `gltf`, `load_mesh`, `AssetHandle`: none; `luna-platform` `Assets` used only in its tests | `include_bytes!` meshes, `u32` indices, no remove; mesh builder native-only (`luna-vgeo/src/lib.rs:3`) |
| World save / load | `ecs.*` has no save; no `serialize_world` | physics alone snapshots its side world |
| Observers, hooks, on-add/on-remove | grep `observer`, `on_insert`, `OnAdd` in `luna-ecs`: none; ADR 0005 rejects observers | polling queries (`fps-and-replay/src/lib.rs:324-358`), change logs |
| Collision and trigger events | no `ContactListener` use in `luna-physics-module` (engine has one at `luna-physics/src/contact/mod.rs:144`) | `physics.overlap` polling; raycast and overlap ignore layers and hit sensors (`luna-physics-module/src/lib.rs:510,528-535`) |
| State machines | grep `StateMachine`, `state_machine`, `NextState`: none | — |
| Scripting host | grep Cargo manifests for mlua, rhai, wasmtime, quickjs, boa, pyo3: none | hot modules (wasmi) and the C API |
| Fixed-update stage, interpolation | `Stage` has no fixed stage (`luna-ecs/src/schedule.rs:5-14`); grep `interpolat`: none | physics' private accumulator (`luna-physics-module/src/lib.rs:383`) |
| Forces and torques | `add_force`/`add_torque` exist in `luna-physics/src/world/dynamics.rs:188-197`, not in the module or capabilities | impulses and velocities |
| Timers | grep `struct Timer`: none | `Time` resource only |
| Gameplay input | no gameplay action set, no mouse delta | raw `KeyCode` reads and a demo `DragCursor` |
| Component defaults | `ecs.spawn` zero-fills missing fields (`luna-app/src/core_module.rs:136-139`) | Rust `Default` impls only |
| Visibility, render layers, spot/area lights, transparency, skinning | grep `SpotLight`, `transparen`, `Visibility`: none | remove `MeshInstance` to hide |
| Multiple cameras, render to texture, ortho | first active camera wins (`luna-renderer/src/gpu.rs:1083-1088`); infinite reverse-Z only (`lod.rs:52-60`) | — |
| Audio | no audio crate | — |
| Hot-module access to input, time, physics, other entities in a system | host table (`luna-abi/src/lib.rs:68-141`) | invoke-only `get`/`query` |

## 13. Where docs and code disagree

| Doc | Says | Code |
|---|---|---|
| `docs/design/ecs.md:39` | `QueryDesc { reads, writes, with, without, changed }` | `QueryDesc { terms: Vec<Access>, with, without, changed }` (`luna-ecs/src/query.rs:15-21`) |
| `docs/design/ecs.md:42` | `for_each_chunk` (whole column slices), `par_for_each_chunk` | only `for_each_chunk_raw`, `par_for_each_chunk_raw` (`query.rs:495-512`) |
| `docs/design/ecs.md:14` | components are identified by name, never by `TypeId` | a `TypeId` map is the first lookup (`world.rs:16,188-203`); name is the fallback |
| `docs/design/ecs.md:56` | resources visible through the ABI are components on a named singleton entity, handled in `luna-app` | no such mechanism (grep `singleton` finds only a test name); resources are Rust-only |
| `docs/design/architecture.md:20,41` | `ModuleManager`, `HostApi` in `luna-app` | no such types; `App` does it (`luna-app/src/app.rs`) |
| `docs/design/architecture.md:47` | `luna-text` "(planned)" | the crate exists and is tested, but unused |
| `docs/design/architecture.md:48` | the crate table lists `luna-ui`'s dependencies as `luna-text`, `luna-renderer`, `luna-platform`, resvg, accesskit | `luna-ui/Cargo.toml` has only `luna-ecs`, `luna-app`, serde_json, log. `docs/design/ui.md:9,46-47` describes these as the plan, which is fair; the architecture table states them as current |
| `docs/design/ui.md:52,172` | "default plugin gains `luna.ui`"; a `UiKinds` resource filled at load and by widget modules | there is no default plugin anywhere; `const KINDS = ["control"]` (`luna-ui/src/kinds.rs:8`), so widget modules cannot add kinds. `ui.md:222` is honest that U1 places every node every frame |
| `docs/design/rhi.md:31` | the Device is a World resource | inside `Renderer.gpu` (`luna-renderer/src/lib.rs:426`) |
| `docs/design/render-graph.md:16,82,93-94` | building is cheap, "a few `Vec`s"; `hzb` and `prev_hzb`; material render passes with `material_depth`; lighting writes the swapchain | `String` names, boxed closures and per-pass maps (section 6); one `hzb` import; compute `material_resolve`; `hdr` → `tonemap` → `present` (`luna-renderer/src/gpu.rs:531,1807,1853,1887,1930`) |
| `docs/design/bindless.md:64` | the CPU uploads only dirty ranges | instances only; view and lights are fully written every frame (`gpu.rs:1214-1215`) |
| `docs/design/physics.md:307` | removing `PhysicsBody` is "the way to apply `RigidBody` edits" | edits are applied in place by `apply_changes` (`luna-physics-module/src/lib.rs:1267-1298`) |
| `docs/design/physics.md:309` | sleeping and static bodies are not touched, so their change ticks stay | characters and soft bodies write every frame, asleep or not (`character.rs:383-401`, `soft.rs:371-376`) |
| `docs/design/physics.md:640` | the hair update runs after the step | nothing enforces it; insertion order only, and a reload of `luna.physics` puts its systems after hair's (section 3) |
| `docs/guides/module-authoring.md:7` | variable-size data belongs in resources or assets | ADR 0006: blobs owned by entities |
| `docs/guides/module-authoring.md:8,10` | a module keeps nothing it cannot rebuild in `load`; modules talk only through World data and capabilities | physics' side world; facade calls `luna_ui` directly; physics uses renderer types |
| `docs/guides/module-authoring.md:52` | hot-counter has a component, a parallel system and two capabilities | four capabilities, a channel and a blob (`luna-example-hot-counter/src/lib.rs:117-172`) |
| ADR 0001 | hot modules keep no state | hot-counter and the SDK keep statics |
| `docs/design/mcp.md:19` | ids are `<area>.<verb_noun>` | about a dozen verb-less ids; nothing checks verbs |
| `docs/design/c-api.md:11` | opaque handles `LunaApp`, `LunaQuery` | also `LunaCommands`, `LunaResult` (`luna.h`) |

## 14. What the paradigm design has to decide

Derived from the findings above; inputs for #121, not decisions.

1. **One home for engine state.** Either side worlds are allowed (with a required snapshot/restore and a visible reflection), or module state moves into components and reflected resources. Today every module chose differently.
2. **Reflected resources.** Resources are Rust-only, which cuts C, hot modules and agents off from input, time, settings and assets. A descriptor-backed resource (or the singleton entity `ecs.md` already promises) would close most hot-module gaps.
3. **One change-detection mechanism**, with stamping that tracks real writes (or typed `Mut` access) so `&mut` iteration does not invalidate every consumer, and a tick-age clamp.
4. **System access declarations and explicit ordering** (before/after or named sets), so reload cannot reorder systems and the schedule can verify conflicting writers. A fixed-update stage belongs here.
5. **One handle story**: when an id is an entity, a generational typed handle or a `u32` index, and whether shared assets are entities (ADR 0006) or handles.
6. **One event story**: either channels become the way engine modules report things (collisions, UI signals, input), or a second mechanism (observers or hooks within a crate) is admitted.
7. **Core gameplay vocabulary outside the renderer**: `Transform`, hierarchy and propagation, visibility, in a crate every module can depend on, decided before the stable component names spread further.
8. **Assets and scenes as data**, loaded through the same reflection that agents and C already use.
9. **One external surface**: whether C, hot modules and MCP share one status table, one query encoding and one id rule, and how much of the C API is generated from capabilities or reflection.
10. **The frame loop inside the schedule**, so platform, agent pumping and UI sizing obey enable/disable like any module.
