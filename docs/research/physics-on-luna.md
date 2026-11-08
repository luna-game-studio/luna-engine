# Research: physics architecture on luna's terms

Question (map #115, ticket "Research: physics architecture on luna's terms"): is the way `luna.physics` keeps its data and meets the rest of the engine right for luna, rather than right for Jolt? Today `luna-physics` is an ECS-free library with Jolt's data structures, and `luna-physics-module` keeps a separate `PhysicsWorld` that it syncs with ECS components every frame. The alternatives to weigh: body state in ECS columns or in a side world; shapes as entities, blobs or assets; contact and trigger events as event channels; collision layers; constraints as relationships; broadphase reuse of ECS chunks; the sync cost at 10k and 100k bodies; determinism and save/restore.

Context: R11.3 in `docs/requirements.md` keeps Jolt's capabilities, algorithms and optimization strategies (R9.0, R9.1); only where data lives and how it meets the engine is open. luna's terms are an archetype ECS with POD components (R2.2, R2.4), parallelism by id and row range inside a system (R2.3), change ticks and change logs, hot-plug modules whose state lives in the World (R3.2, R3.3), blobs and event channels (ADR 0005, ADR 0006), the C ABI (ADR 0001), MCP (R6), wasm32 on one thread (R9.3) and determinism across thread counts and, with a feature, across platforms.

Researched 2026-11-08. Other engines are evidence for what works and what it costs, not a shape to copy.

Link prefixes used below:
- `LUNA` = this repository at the commit of this note. In §2 and §5, bare `lib.rs`, `joint.rs`, `objects.rs`, `layers.rs`, `soft.rs` and `vehicle.rs` are in `crates/luna-physics-module/src`; `body/`, `contact/` and `disjoint.rs` are in `crates/luna-physics/src`
- `AVIAN` = https://github.com/Jondolf/avian/blob/2c2d6934e3a1dac8cbac8efd3d0c42d66b9ac56e (main after 0.8.0)
- `RAPIER` = https://github.com/dimforge/rapier/blob/475caa3ff4646fd9a796b67d14116256f4962bc7 (rapier 0.36.1; bevy_rapier 0.37.0 lives in `bindings/bevy_rapier`, the old `dimforge/bevy_rapier` repository now only holds a README pointing there)
- `JOLT` = https://github.com/jrouwe/JoltPhysics/blob/1edfc5d8b9fb9737d9e52d6bec425a41cc059af7; `JOLT/Docs/Architecture.md:N` is a line of the architecture document
- `UPHYS` = the `com.unity.physics` 1.5.0 package (https://download.packages.unity.com/com.unity.physics/-/com.unity.physics-1.5.0.tgz, sha256 `5a43f3c90af5e85fb45621cc0e9615806292fae7fc53dcd0fd37dc960decc855`); its manual pages `Documentation~/<page>.md` are published as https://docs.unity3d.com/Packages/com.unity.physics@1.5/manual/<page>.html
- `HAVOK` = the `com.havok.physics` 1.4.2 package (https://download.packages.unity.com/com.havok.physics/-/com.havok.physics-1.4.2.tgz, sha256 `2c9e9aa4b08572072fd3a6e7e05c91ca96935b59012889c0426320ffceda93cc`), C# glue and its own manual
- `SAMPLES` = https://github.com/Unity-Technologies/EntityComponentSystemSamples/blob/6786a741ee1f118ed14cecfa02beae8e926937b0
- `PHYSX` = https://nvidia-omniverse.github.io/PhysX/physx/5.6.1/docs (PhysX 5.6.1 manual)

## TL;DR

- **Keep the simulation in a side world.** Every engine surveyed, including avian, which was built to "utilize the ECS as much as possible", copies hot body state into a dense array addressed by a stable index before solving, and keeps its broadphase outside the ECS. luna-physics' `BodyManager` already is that dense array (a `Vec` of bodies indexed by `BodyId`), with hot/cold splitting and island-disjoint parallel writes. Putting bodies into archetype columns would add a copy per step and tie determinism and indices to archetype moves, and it gains nothing that a better sync cannot.
- **Make the World the complete description.** Today shapes live in an append-only `Vec<Arc<dyn Shape>>` resource, and joints, characters, vehicles, soft bodies and ragdolls are entities whose components only *record* what a JSON capability created in the side world. C, hot modules, `ecs.spawn` and a World snapshot cannot create or rebuild them. The World should hold everything needed to rebuild the physics world: POD components, entity references, and blobs for variable-size settings. The side world is the module's cache plus the simulation state (contact cache, warm-start impulses, sleep timers), which can be saved as a blob.
- **Sync by change, not by count.** Measured here (i5-14490F, release): at 100k bodies, sync-in costs **14.6 ms per frame on one thread and 9.5 ms on 16** when every body sleeps and nothing changed, while the step costs nothing. Sync-out of 100k awake bodies costs **14.1 ms**, and it does not get faster with threads. With all bodies awake, sync-in plus sync-out (29 ms on one thread, 24 ms on 16) costs about as much as the step (33 ms and 17 ms). Reading the same three columns densely takes 0.1 ms, and writing every pose back in row order takes 2.1 ms. The cost is per-body `BTreeMap` lookups and `World::get` calls over *every* body, not the side world. Sync-in should read the ECS change logs; sync-out should walk the active list. This is the same advice bevy_rapier's authors leave in a TODO, and the pattern Jolt and PhysX expose (`GetActiveBodies`, `getActiveActors`).
- **Events go to event channels** (ADR 0005): contact begin/end and trigger enter/exit as POD records, opt-in per body, sorted after the step so the order is the same for any thread count. Today no contact event reaches the World at all.
- **Shapes are entities holding a blob** (ADR 0006) in `luna-physics`' existing binary shape format. `RigidBody::shape` becomes an `entity` field and the module caches the `Arc<dyn Shape>` per entity.
- **Layers stay Jolt's** (object layer → broadphase layer → pair filter; the per-layer quad trees are an R9.1 strategy). The table moves into the World as POD on a singleton entity, with up to 32 object layers and one bit row per layer.
- **Constraints are entities with entity fields, not ECS relationships.** luna-ecs has no relationships, and avian and Unity Physics both model joints as entities referencing two bodies. Settings move into POD components (one per joint kind) or blobs.
- **No broadphase over ECS chunks.** Chunks group entities by component set, not by space. No engine stores its broadphase in ECS storage.
- **Save/restore** gets two levels: a World snapshot rebuilds the physics world cold (as Unity Physics does every step), and a state blob on the physics singleton entity makes it bit-exact (Jolt's `SaveState`).

## 1. What luna asks of physics

The constraints a design must meet, from luna's own documents:

| Constraint | Source | What it means for physics |
|---|---|---|
| Archetype storage; a structural change moves the entity to another table, removal is swap-remove | `docs/design/ecs.md` (Storage) | an entity's row is not stable; any index into columns must be refreshed or go through the entity location table |
| Components are POD, no pointers, at most 16-byte alignment | ecs.md (Components), modules rule 1 | `Arc<dyn Shape>`, `Box<MotionProperties>`, `Box<dyn Constraint>` cannot be components |
| Parallelism by row range inside a system; a query with write access stamps every row it hands out | ecs.md (Multithreading, Change ticks) | a parallel write pass over all bodies marks sleeping bodies changed, so the renderer would re-upload them |
| Change logs: readers whose work follows the changes, bounded to `max(4096, 4 × live entities)` entries, `None` when a reader fell behind | ecs.md (Change ticks) | a sync can cost O(changes) and fall back to a full pass only when the log overflowed |
| Blobs on entities; shared data lives on its own entity referenced by `entity` fields | ADR 0006 | variable-size physics data (meshes, hulls, joint paths, vehicle wheels) has a home that C, hot modules and MCP can read |
| Events are records in bounded World channels, read with cursors; no callbacks | ADR 0005 | contact and trigger events are channel records written in a deterministic order |
| Module state lives in the World; module statics are caches rebuilt in `load` | modules.md (Rules 2, 3) | the side world is acceptable as a cache if the World can rebuild it |
| C ABI of integers, byte ranges and JSON; MCP sees components through reflection (`ecs.*`) | ADR 0001, modules.md, ecs.md (Agent capabilities) | whatever is only in a Rust resource is invisible to C, hot modules and agents unless a capability exposes it |
| wasm32 runs the same code on one thread | R9.3 | per-frame work that scales with the body count is paid in full; parallel sync passes do not help there |
| Determinism across thread counts; cross-platform behind a feature | `docs/design/physics.md` (Core decisions) | iteration and event orders must not depend on thread timing or on archetype layout |
| Jolt's algorithms, capabilities and optimizations stay | R9.0, R9.1, R11.3 | quad tree per broadphase layer, hot/cold body data, island-disjoint writes, contact cache and warm starting, sleeping, `SaveState` all stay |

## 2. luna today

How `luna.physics` meets the rest of the engine at the commit of this note.

- **Two stores.** `luna-physics` owns every body in `PhysicsWorld`: a `BodyManager` with `Vec<Option<Body>>` slots reserved to `max_bodies` (`LUNA/crates/luna-physics/src/body/manager.rs:24-49`), and a 144-byte `Body` with an `Arc<dyn Shape>`, a `Box<MotionProperties>` and an `Arc` group filter (`body/rigid.rs:24-40`). Contact constraints name bodies by slot index (`contact/manager.rs:41-45`), and the parallel solver writes bodies through `BodySlots`, disjoint per island (`disjoint.rs:69-83`). The module keeps the World side: `RigidBody` (the creation settings as POD), `PhysicsBody { id }`, `Velocity`, and the renderer's `Transform` (`crates/luna-physics-module/src/lib.rs:78-170`).
- **The `Physics` resource** holds the world plus two `BTreeMap`s, body → entity and body → the `RigidBody` it was made from (`lib.rs:384-386`), the awake list of the last sync-out and the kinematic targets. The entity is also stored in the body's `user_data` (`lib.rs:1112`).
- **sync-in** (`PreUpdate`, `lib.rs:1196-1374`):
  1. object hooks (ragdolls, soft bodies, characters, joints, vehicles), each walking its own `BTreeMap<Entity, _>`;
  2. `remove_stale_bodies` walks **every** body in the body → entity map and makes two `World::get` calls per body to check that the entity still owns it;
  3. `create_bodies` queries `RigidBody + Transform` without `PhysicsBody` and inserts `PhysicsBody` and `Velocity` one entity at a time, which moves each entity to another table;
  4. `apply_changes` compares **every** body with its `Transform`, `Velocity` and `RigidBody` in a `par_for_each` (a `BTreeMap` lookup and a body lookup per row), collects the differences under a `Mutex`, sorts them by entity and applies them serially.
- **step** (`Update`): fixed steps with an accumulator; `run_steps` calls `PhysicsWorld::update` (`lib.rs:609-652`).
- **sync-out** (`PostUpdate`, `lib.rs:1377-1396`): for every body awake now or at the last sync-out, a `BTreeMap` lookup for the entity, then `write_back`, which calls `World::get::<PhysicsBody>`, `World::get_mut::<Transform>` and `World::get_mut::<Velocity>`. Each call costs a `TypeId` hash lookup, the entity location, a binary search for the column, and for writes a fresh tick and a change-log entry (`luna-ecs/src/world.rs:198-203,457-493`, `table.rs:87-89`). The loop is serial.
- **Shapes** are `Arc<dyn Shape>` in the `PhysicsShapes` resource, an append-only `Vec` indexed by `u32` (`lib.rs:272-299`). Nothing is ever freed. A shape is invisible to C, hot modules and `ecs.*`, and outside Rust only `ShapeDesc` primitives can be made (through `physics.create_body`).
- **Joints, characters, vehicles, soft bodies, ragdolls** are entities whose components are receipts, not descriptions: `PhysicsJoint { body1, body2, kind, enabled }` (`joint.rs:47-52`), `Vehicle { kind, wheels }` (`vehicle.rs:33-36`), `SoftBody { preset, vertices, faces, pinned }` (`soft.rs:27-32`). Their settings arrive as JSON through `physics.*` capabilities (`joint.rs:155`) and live only in the side world (`objects.rs:13-21`). An entity spawned with `PhysicsJoint` through `ecs.spawn`, C or a hot module creates nothing.
- **Events**: `luna-physics` has Jolt's `ContactListener` (`contact/mod.rs:144`), but the module installs none, so no contact or trigger event reaches the World.
- **Layers**: Jolt's object layers, broadphase layers and pair table, configured by the `PhysicsLayers` resource and `physics.layer.set`, which rebuilds the world through a snapshot (`layers.rs:15-55`).
- **Save and restore**: on unload, `PhysicsSnapshot` holds bytes of every body's creation settings and the world state, plus the constraints as values (`lib.rs:928-1046`). `physics.save_state` slots live in the `PhysicsSavedStates` resource (`lib.rs:870`). Neither is visible outside Rust.
- **Other findings of the architecture audit** (`docs/research/luna-architecture-audit.md` §7) that the same design addresses: every capability or C call that creates or removes a body runs a full sync-in, so creating N bodies one call at a time is O(N²); objects differ in which components are inputs and in how they write back; the event channels have no producer in any engine module.
- **Capacity**: `MAX_BODIES = 65536` (`lib.rs:76`). This ticket adds `Physics::with_capacity(layers, max_bodies)`; insert it as a resource before the module loads, and the snapshot keeps the capacity across disable/enable (test `a_world_built_with_room_for_two_bodies_gives_the_third_none` in `crates/luna-physics-module/tests/module.rs`).

## 3. Measured sync cost

Benchmark: `crates/luna-physics-module/tests/sync_cost.rs`, run with `cargo test --release -p luna-physics-module --test sync_cost -- --ignored --nocapture`. The scene has N dynamic spheres on a grid 2 m apart, 1000 m up. They fall without touching, so the step does no contact work and every frame costs the same. The test calls the module's own `sync_in`, `PhysicsWorld` stepping (`Physics::run_steps(1)`) and `sync_out` on the App's World and times each. It reports the median of 20 frames after 3 warm-up frames, in two states: all awake, and all put to sleep with `deactivate_bodies`. Three reference passes run on the same World:

- *dense read*: one serial query over `(PhysicsBody, Transform, Velocity)`, the columns sync-in compares;
- *dense write*: one serial query over `(PhysicsBody, &mut Transform, &mut Velocity)` that reads each body through the id in `PhysicsBody` and writes its pose and velocity; this is what a row-order sync-out of all bodies costs;
- *3 lookups/body*: `World::get::<PhysicsBody>`, `get_mut::<Transform>` and `get_mut::<Velocity>` for every entity, the ECS-side cost of today's `write_back` without touching the bodies.

Machine: Intel i5-14490F (6 P + 4 E cores, 16 threads), Linux, Rust release profile. Other builds were running (1-minute load average 32 to 40 during the runs), so absolute times are pessimistic. The table shows the lower of two consecutive runs; the two agreed within about 10% in every cell. A first run under heavier load is not used. One thread is the pool installed with `rayon::ThreadPoolBuilder::num_threads(1)`, which is also how wasm32 runs.

Milliseconds per frame (create: the first sync-in, once):

| Bodies | State | Threads | create | sync-in | step | sync-out | dense read | dense write | 3 lookups/body |
|---|---|---|---|---|---|---|---|---|---|
| 10k | awake | 1 | 10.4 | 1.23 | 2.47 | 1.16 | 0.009 | 0.11 | 0.47 |
| 10k | asleep | 1 | 8.5 | 1.17 | 0.00 | 0.00 | 0.008 | 0.09 | 0.46 |
| 100k | awake | 1 | 103.7 | 14.7 | 33.1 | 14.1 | 0.095 | 2.07 | 4.81 |
| 100k | asleep | 1 | 89.8 | 14.6 | 0.00 | 0.00 | 0.081 | 2.02 | 4.78 |
| 10k | awake | 16 | 9.6 | 0.83 | 1.34 | 1.21 | 0.010 | 0.12 | 0.45 |
| 10k | asleep | 16 | 6.1 | 0.80 | 0.00 | 0.00 | 0.014 | 0.12 | 0.45 |
| 100k | awake | 16 | 94.4 | 9.3 | 17.4 | 14.3 | 0.084 | 2.09 | 4.63 |
| 100k | asleep | 16 | 84.1 | 9.5 | 0.00 | 0.00 | 0.094 | 2.13 | 4.62 |

What the numbers say:

- **Sync-in costs the same whether anything moved or not**: about 120 to 150 ns per body per frame on one thread, for every body, awake or asleep. A world of 100k sleeping bodies spends 14.6 ms per frame (88% of a 60 Hz frame) on one thread and 9.5 ms on 16 checking that nothing changed. The step of that world costs nothing, because sleeping islands are skipped. Jolt's sleeping is undone by the sync.
- **Sync-in barely scales with threads** (14.6 → 9.5 ms at 100k): only the comparison pass is parallel. Walking the body → entity `BTreeMap` with two `World::get` per body (`remove_stale_bodies`) and the `BTreeMap` lookups run serially.
- **Sync-out does not scale at all** (14.1 → 14.3 ms) and costs about 140 ns per awake body. The three `World::get`/`get_mut` calls of `write_back` (each with its `TypeId` hash lookup) cost about 48 ns per body (the *3 lookups/body* column). Reading every body and writing its row costs about 21 ns per body (the *dense write* column). The remaining 70 ns or so is the body → entity `BTreeMap` lookup and sorting and deduplicating the awake list.
- **With everything awake, the sync is as large as the step**: 29 ms of sync against 33 ms of step on one thread, and 24 ms against 17 ms on 16 threads, in a scene with no contacts. With contacts the step grows and the sync does not, so the ratio falls in busy scenes, but every sleeping or static body keeps paying sync-in.
- **The data is cheap to move**: reading the three columns of 100k bodies takes 0.1 ms. So the side world itself is not the cost. The cost is visiting every body through ordered maps and per-entity lookups each frame.
- **Creation** costs about 1 µs per body (90 to 104 ms for 100k): a body, a broadphase batch, and two component inserts that each move the entity to another table. It is paid once per body.

## 4. How other engines meet their host

### 4.1 avian (Bevy): state in components, solver on a dense side array

- Design goal: "Utilize the ECS as much as possible. The engine should feel like a part of Bevy, and it shouldn't need to maintain a separate physics world." (`AVIAN/README.md:19-20`)
- Body state is components required by `RigidBody`: `Position`, `Rotation`, `LinearVelocity`, `AngularVelocity`, `ComputedMass`, `ComputedAngularInertia`, `ComputedCenterOfMass` and more (`AVIAN/src/dynamics/rigid_body/mod.rs:265-285`). Bevy `Transform` is synced to `Position`/`Rotation` before the step and back after it, filtered by `Changed` (`src/physics_transform/mod.rs:95-123,189,323,338`).
- **The solver does not run on those components.** `SolverBodies { entities: Vec<Entity>, bodies: Vec<SolverBody>, inertias: Vec<SolverBodyInertia> }` is a resource, "storing `SolverBody`s contiguously for awake, active bodies", with a `SolverBodyIndex(u32)` component pointing back (`src/dynamics/solver/solver_body/mod.rs:1-10,543-547,571-576`). The module doc gives the reason: "This helps improve memory locality and makes random access faster for the constraint solver" (`mod.rs:1-10`). Each step `prepare_solver_bodies` copies the components in with a parallel query and `writeback_solver_bodies` copies them back (`solver_body/plugin.rs:236-364`). Only awake dynamic and kinematic bodies have a solver body. Observers swap-remove it on sleep, disable or removal and fix up the moved body's index (`plugin.rs:29-125,211-235`).
- History: 0.3 → 0.4 moved the solver from separate components to `SolverBody` components "to drastically improve the performance of the solver" (`AVIAN/migration-guides/0.3-to-0.4.md:203-209`); 0.7 → 0.8 moved them out of the entities into the `SolverBodies` resource (`migration-guides/0.7-to-0.8.md:98-102`). The ECS-first engine moved its hot data out of ECS storage twice.
- Broadphase: BVHs (`obvhs::bvh2::Bvh2`) in a `ColliderTrees` resource, separate trees for dynamic, kinematic and static colliders; the static tree is updated incrementally, the others rebuilt each step, and an adaptive mode picks reinsert, partial or full rebuild (`src/collider_tree/mod.rs:1-11,123-133`, `optimization.rs:91-141`). The proxy copies the layers out of the ECS and the entity holds a `ColliderTreeProxyKey(u32)` component (`tree.rs:111-120`, `proxy_key.rs:20-22`).
- Contacts: a `ContactGraph` resource keyed by entities (`src/collision/contact_types/contact_graph.rs:14-19,76-106`). The narrow phase updates contacts in parallel, then "writes collision events … in a fast serial loop to preserve determinism" (`src/collision/narrow_phase/mod.rs:1-18`). `CollisionStart`/`CollisionEnd` are both messages and entity events, sent only for colliders with the `CollisionEventsEnabled` marker (`src/collision/collision_events.rs:13,45,163-190,297`).
- Shapes: `Collider { shape: SharedShape, … }`, where parry's `SharedShape` is an `Arc<dyn Shape>` (`src/collision/collider/parry/mod.rs:382-392`).
- Layers: `CollisionLayers { memberships: LayerMask, filters: LayerMask }`, both `u32`, with a symmetric AND test (`src/collision/collider/layers.rs:86,362-369,424-427`).
- Joints: "Each joint is spawned as its own entity, providing the `Entity` identifiers of the bodies it should constrain" (`src/dynamics/joints/mod.rs:37-54`), for example `RevoluteJoint { body1: Entity, body2: Entity, … }` (`revolute.rs:48-58`), plus a `JointGraph` resource for connectivity (`joint_graph/mod.rs:1-4,23`).
- Determinism: feature `enhanced-determinism` (libm) and a CI test that hashes positions after 500 steps on several platforms (`crates/avian3d/Cargo.toml:30-36`, `src/tests/determinism_2d.rs:1-14`). No snapshot API; state is spread over components and resources (`ContactGraph`, `SolverBodies`, `ColliderTrees`, `JointGraph`).

### 4.2 bevy_rapier and rapier: components mirrored into a side world

- rapier keeps bodies in generational arenas, `RigidBodySet { bodies: Arena<RigidBody>, modified_bodies, … }` (`RAPIER/src/dynamics/rigid_body_set.rs:43-79`), and copies them into dense `SolverBodies { vels, poses }` for the solver (`src/dynamics/solver/solver_body.rs:1-60`). Its broadphase is a persistent BVH with an incremental pair map (`src/geometry/broad_phase_bvh/mod.rs:11-104`).
- bevy_rapier stores the rapier sets as components on a context entity, with `entity2body: HashMap<Entity, RigidBodyHandle>` and `user_data = entity.to_bits()` as the way back (`RAPIER/bindings/bevy_rapier/src/plugin/context/mod.rs:1244-1266`, `src/plugin/systems/rigid_body.rs:759,787-793`). The user's components are mirrors.
- Sync: `PhysicsSet::{SyncBackend, StepSimulation, Writeback}` (`src/plugin/plugin.rs:247-264`). Sync-in runs one query per property filtered by `Changed<…>`, and compares against `last_body_transform_set` to tell a user's edit from its own writeback (`rigid_body.rs:51-165,222-238`). This is the same problem luna's sync-in has, solved there with a per-body map.
- **Writeback iterates every ECS body.** The authors' TODO: "do this the other way round: iterate through Rapier's RigidBodySet on the active bodies, and update the components accordingly. That way, we don't have to iterate through the entities that weren't changed by physics (for example because they are sleeping)." (`rigid_body.rs:524-526`)
- Events: rapier's `EventHandler` is implemented by a queue of `RwLock<Vec<CollisionEvent>>`, re-sent as Bevy messages after the step (`src/pipeline/events.rs:273-298`, `context/mod.rs:2500-2512`); `ActiveEvents::COLLISION_EVENTS` opts in. Joints: `ImpulseJoint { parent: Entity, data }` on the child body's entity (`src/dynamics/joint.rs:90-115`).
- Snapshot: the context components serialize; the entity maps are skipped and rebuilt from `user_data`; "a deserialized physics context is only meaningful in a world where the same entities exist with the same identifiers", and user components "must be saved separately" (`RAPIER/website/docs/user_guides/templates/serialization.mdx:30-57`).
- Determinism in Bevy requires a fixed timestep and spawning, modifying and despawning physics entities "in the same order … since this is what determines the order in which the plugin inserts them into the sets" (`determinism.mdx:50-66`). rapier's parallel solver gives results identical to the sequential one, independent of thread count (`determinism.mdx:12-37`).

### 4.3 Jolt: the side world, the host syncs

- `BodyID` is a 23-bit index and an 8-bit sequence number (`JOLT/Jolt/Physics/Body/BodyID.h:17-21,38`); `BodyManager` holds `Array<Body*>` indexed by it plus per-type active-body arrays (`BodyManager.h:37,120-148`); `Body::mUserData` is the link back to the host object (`Body.h:333-334`).
- Adding bodies: "Always use the batch adding functions when possible! Adding many bodies, one at a time, results in a really inefficient broadphase" (`JOLT/Docs/Architecture.md:42`).
- While `Update` runs, the host may not touch bodies; "Collision callbacks … are called from within the PhysicsSystem::Update call from multiple threads. You can only read the body data during a callback." (`Architecture.md:153-164`, `Jolt/Physics/Collision/ContactListener.h:69-75`)
- Sync-out: `GetActiveBodies` copies the awake body ids (`Jolt/Physics/PhysicsSystem.h:237-244`); `SetPositionAndRotationWhenChanged` "avoids updating the broadphase/waking up a body when the resulting position/orientation doesn't really change" (`BodyInterface.h:188`). Jolt's documents do not prescribe a sync scheme in words; the API implies the host keeps its own objects and copies from the active bodies after `Update`.
- Broadphase: a quad tree per broadphase layer, widened lock-free when bodies move and rebuilt in the background during the step, then swapped (`Architecture.md:581-597,922-928`).
- Constraints: "Bodies do not keep track of the constraints that are connected to them" (`Architecture.md:489`). Shapes are ref-counted and "The only object that can be shared between PhysicsSystems is a Shape" (`Architecture.md:861`).
- Determinism: same binary and same API call order; cross-platform with `CROSS_PLATFORM_DETERMINISTIC`, about 8% slower; listener callback order and `GetActiveBodies` order are not deterministic (`Architecture.md:789-840`).
- State: `SaveState`/`RestoreState` with `EStateRecorderState { Global, Bodies, Contacts, Constraints }` and a filter; it "only records the state that the physics engine modifies during its update step … If you start adding/removing objects … the RestoreState function will not work", and client/server needs matching ids through `CreateBodyWithID` (`Architecture.md:842-846`, `Jolt/Physics/StateRecorder.h:20-28,78-88`).

### 4.4 Unity Physics (DOTS): rebuild from ECS every step

- "Stateless": "Modern physics engines maintain large amounts of cached state in order to achieve high performance and simulation robustness. This comes at the cost of added complexity … It also complicates use cases like networking where you may want to roll back and forward physics state. Unity Physics forgoes this caching in favor of simplicity and control." (`UPHYS/Documentation~/design.md:7-9`)
- Pipeline: `PhysicsInitializeGroup` builds the world from ECS data, `PhysicsSimulationGroup` steps, `ExportPhysicsWorld` copies `LocalTransform` and `PhysicsVelocity` back (`physics-pipeline.md:3-21`).
- Build: `PhysicsWorldBuilder` resets flat `NativeArray`s every step and fills them in chunk jobs; a body's index is its position in the query's chunk iteration (`rbIndex = FirstBodyIndex + ChunkBaseEntityIndices[chunk] + i`), and `EntityBodyIndexMap` is rebuilt every step (`UPHYS/Unity.Physics/ECS/Base/Systems/PhysicsWorldBuilder.cs:83-200,648-724`). Export uses the same chunk-order index (`PhysicsWorldExporter.cs:126-171`). Joints resolve their two entities through that map, with the TODO: "make a map from entity to rigid body index? Sounds bad" (`PhysicsWorldBuilder.cs:884-888`).
- What keeps it affordable: the static tree is rebuilt only when a static chunk changed (`CheckStaticBodyChangesJob`, `PhysicsWorldBuilder.cs:113-121,593-620`), and an opt-in incremental broadphase keeps last frame's indices in a per-entity cleanup component, `PhysicsTemporalCoherenceInfo` (`ECS/Base/Components/PhysicsComponents.cs:279-314,358-385`; `concepts-simulation.md:28-30`). The stateless design grows state back where performance needs it.
- Colliders: `PhysicsCollider { BlobAssetReference<Collider> Value }`, immutable blobs shared automatically between bodies with the same geometry, filter and material (`PhysicsComponents.cs:51-59`, `physics-collider-components.md:61-66,85-89`). Filter: `CollisionFilter { BelongsTo, CollidesWith, GroupIndex }` (`Unity.Physics/Collision/Filter/CollisionFilter.cs:10-23,59-72`). Joints: entities with `PhysicsConstrainedBodyPair` and `PhysicsJoint` (`PhysicsJointComponents.cs:16-40,205`).
- Events live in streams inside the simulation until the next step, read through `ICollisionEventsJob`/`ITriggerEventsJob` (`simulation-results.md:13-20`); enter/stay/exit is user code that diffs sorted buffers of two frames (`SAMPLES/PhysicsSamples/Assets/6. Events/Scripts/Stateful/StatefulSimulationEventBuffers.cs:30-45`).

### 4.5 Havok Physics for Unity: same data, persistent world

- "shares the same input and output data formats as Unity Physics"; "a stateful engine, which means simulation time is over two times faster than Unity Physics in scenes that have a significant number of rigid bodies. This is due to automatic sleeping of inactive rigid bodies and other advanced caching techniques." (`HAVOK/Documentation~/index.md:20-24`)
- Every step the rebuilt Unity arrays are pushed into a persistent native world, statics only when they changed, and motions are copied back after the step (`HAVOK/Havok.Physics/HavokSimulation.cs:284-369`).
- The price: "a copy of a physics world will not simulate identically to the original world unless all of the internal simulation caches are also copied. Therefore, for networking use cases that depend on deterministic simulation of a 'rolled back' physics world, you should rather use the Unity Physics simulation" (`HAVOK/Documentation~/faq.md:13-16`).

### 4.6 PhysX 5: scene, simulate/fetchResults, active actors

- No edits while `simulate()` runs; results after `fetchResults()`; event callbacks are delivered when `fetchResults()` completes and may not write (`PHYSX/Simulation.html`).
- Active actors: "an efficient way to reflect actor transform changes in a PhysX scene to an associated external object … Because only actors that have moved will be included in the list" (`PHYSX/RigidBodyDynamics.html`, "Active Actors", `PxSceneFlag::eENABLE_ACTIVE_ACTORS`).
- Filtering: 128 bits of `PxFilterData` per shape and a filter shader per pair (`PHYSX/RigidBodyCollision.html`). Scene queries use pruning structures separate from the broadphase, by design (`PHYSX/SceneQueries.html`, "Rationale for decoupled broadphases & scene-query system").
- Determinism is "limited"; "the results of the simulation can change if actors are inserted in a different order"; `eENABLE_ENHANCED_DETERMINISM` adds more (`PHYSX/RigidBodyDynamics.html`, "Enhanced Determinism").

### 4.7 Comparison

| | avian | bevy_rapier | Jolt | Unity Physics | Havok for Unity | PhysX 5 | luna today |
|---|---|---|---|---|---|---|---|
| Authoritative between steps | components | rapier sets | `BodyManager` | components | components in, native world keeps caches | `PxScene` | side world (components for creation settings) |
| Solver data | dense resource, awake bodies, copied in and out per step | dense arrays from the arena | the body array itself | flat arrays rebuilt per step | native | native | the body array itself |
| Body index | `SolverBodyIndex` component, fixed on swap-remove | generational handle | `BodyID` index + sequence | chunk order, rebuilt per step | as Unity | pointer | `BodyId` index + generation |
| Sync in | `Changed` filters | `Changed` filters + per-body last pose | host calls setters | full rebuild; statics on change | full rebuild; statics on change | host calls setters | full compare of every body |
| Sync out | parallel over awake solver bodies | every ECS body (TODO: active) | active bodies | every body, by chunk | every body | active actors | awake bodies, per-entity lookups |
| Shapes | `Arc` in component | `Arc` in component | ref-counted | shared immutable blob | same | shared or exclusive `PxShape` | `Arc` in resource, `u32` handle, never freed |
| Layers | 2 × u32 masks | 2 × u32 groups | object → broadphase layer + pair filter | belongs/collides u32 + group | same | 4 × u32 + shader | Jolt's, table in a resource |
| Joints | entity with `body1/body2` | component with `parent` | owned objects | entity with body pair | same | `PxJoint` | entity receipt, settings in side world |
| Events | messages + entity events, opt-in, serial | `RwLock<Vec>` → messages | callbacks on workers | streams until next step | same | callbacks at fetch | none |
| Broadphase | BVH resource | BVH | quad tree per broadphase layer | 2 BVHs | native | SAP/ABP/GPU + query pruners | quad tree per broadphase layer |
| Save/restore | serde of components and resources | serde of context; same entity ids needed | `SaveState`, same ids | the components are the state | caches must be copied | object serialization | `save_state` bytes + snapshot in Rust resources |

No engine publishes a measured cost of syncing between its ECS and its physics per body.

## 5. The alternatives, one by one

### 5.1 Body state: ECS columns or a side world

**ECS columns (avian's shape).** What it would take in luna: `Body`'s pose, velocities and mass properties as POD components, the solver reading them. Problems on luna's terms:

1. *Index stability.* Jolt's step addresses bodies by slot index everywhere: contact constraints (`contact/manager.rs:41-45`), islands (one `AtomicU32` link per active index), the broadphase leaves, CCD sort keys and the active list. In an archetype ECS a row changes whenever a component is added or removed anywhere on the entity, and swap-remove moves the last row. Either every one of those indices goes through the entity location table on each access, or the state is gathered into a dense array per step. avian does the gather (`SolverBodies`, §4.1); Unity rebuilds the world from chunk order every step and needs a hash map per step for joints (§4.4).
2. *Locality.* Bodies are spread over as many tables as there are component sets among body entities (with or without `MeshInstance`, `Character`, `RagdollPart`, game tags…). Jolt's active list, hot/cold split and 64-byte aligned motion properties assume one array.
3. *Parallel writes.* luna's parallel step writes bodies disjoint *per island* (`BodySlots`), not per row range. A row-range query cannot express "this task owns these islands' bodies".
4. *Change ticks.* Writing state into columns from the solver stamps ticks of every written row, which is the same as today's sync-out, just earlier.
5. *Non-POD parts.* The shape (`Arc<dyn Shape>`), the group filter (`Arc<dyn GroupFilter>`) and constraints (`Box<dyn Constraint>`) cannot be components, so a side store remains anyway.
6. *Determinism.* Iteration order would follow archetype layout, which depends on the order components were added. bevy_rapier documents the same hazard for insertion order (§4.2). The current step is deterministic because it orders by body index, island root and sort keys, none of which depend on the ECS.

What it would buy: no second copy of the pose. But the copy that remains is avian's per-step gather and scatter, which costs at least what a well-built sync costs. The table in §3 shows the dense-write floor for 100k bodies at about 2.1 ms, a fraction of the step, and a side world can get close to it.

**Side world (Jolt, rapier, PhysX, Havok).** The step keeps Jolt's data structures unchanged (R11.3). Its costs are the sync and a second representation. §3 shows the sync is expensive today because of *how* it is done, not because of the side world: the dense passes over the same data take well under a millisecond.

**Rebuild from ECS every step (Unity Physics).** Stateless rebuild loses the contact cache, warm starting, persistent islands and sleeping: exactly the temporal-coherence strategies R9.1 requires. Havok's own documents put the gap at "over two times" (§4.5). The measured first-frame creation through today's path is 90 to 104 ms for 100k bodies, so a rebuild per frame would also need a different build path.

**Verdict:** side world, with the sync redone (§6).

### 5.2 Shapes: entities, blobs or assets

- *Today*: `Arc<dyn Shape>` in an append-only resource indexed by `u32`; nothing frees a shape; nothing outside Rust can make anything but four primitives.
- *Assets*: luna has asset IO (`Assets::read_bytes` in `luna-platform`, `docs/design/platform.md` "Asset IO") but no asset registry or handles. An asset handle in a POD component would be a number with no owner, the problem ADR 0006 rejected for blob handles. A shape file read through asset IO becomes a shape entity's blob (below).
- *Blob on the body entity*: works for unique shapes, but ADR 0006 says a blob cannot be shared by reference; one shape for 10,000 crates would be stored 10,000 times.
- *Shape entities with a blob* (ADR 0006's rule for shared data): a shape is an entity holding blob `luna-physics-module::shape` in `luna-physics`' binary shape format (`save_shape_with_children`, children and materials included). `RigidBody::shape` becomes an `entity` field. The module keeps a cache `Entity → Arc<dyn Shape>`, built when the blob is first used or changes (`track_blob_changes`); this is the kind of cache modules rule 2 allows. Despawning the shape entity frees the blob; bodies keep their `Arc` until they are rebuilt or point elsewhere. C and hot modules create shapes with `blob_set`; agents read them with `ecs.get`. This is Unity's `BlobAssetReference<Collider>` (shared, immutable data referenced from a component, §4.4) in luna's form. Editing a shared shape means writing a new blob: every body that references the entity gets the new shape at the next sync-in (`set_shape`), which is what an edit to shared data should do.

**Verdict:** shape entities with a blob.

### 5.3 Contact and trigger events as event channels

- ADR 0005 already decides the mechanism. avian and bevy_rapier deliver contacts as ECS messages after the step (§4.1, §4.2), and Unity as streams read after the simulation group (§4.4).
- Cost: a busy scene has thousands of contacts per step. Every engine makes events opt-in per collider (`CollisionEventsEnabled`, `ActiveEvents::COLLISION_EVENTS`, PhysX pair flags). luna should too, with a flag field on `RigidBody`.
- Determinism: luna's `ContactListener` runs on worker threads, as Jolt's does (`ContactListener.h:69-75`). The module's listener appends to per-batch buffers. After the step the events are sorted by `(entity1, entity2, sub shape ids, kind)` and sent to the channel, so the order does not depend on the thread count, the way avian emits serially (§4.1).
- Records: `ContactEvent { kind (began, ended), entity1, entity2, sub_shape1, sub_shape2, point, normal, relative_speed }` and `TriggerEvent { kind (entered, exited), sensor, other }`; "persisted" is state, not an edge, and stays a query (as Unity leaves stay to user code). C, hot modules and MCP read them with the existing `events_read` and `ecs.events`.

**Verdict:** two channels, opt-in per body, sorted after each fixed step.

### 5.4 Collision layers

- Every engine has two `u32`-like masks with a symmetric AND (avian, rapier, Unity, PhysX word0/word1). Jolt has those as `ObjectLayerPairFilterMask`, plus the coarse `BroadPhaseLayer`, which picks the quad tree; a static tree that is rarely dirty and a dynamic tree rebuilt every step is a Jolt strategy (`Architecture.md:595`) and stays.
- luna's version: keep the object layer field on `RigidBody`, and move `PhysicsLayers` from a Rust resource into POD on a singleton entity, so C and agents see it through `ecs.get`: `PhysicsLayerTable { count: u32, broad_phase: [u8; 32], collides: [u32; 32] }`, one bit row per layer. Thirty-two layers is what every mask-based engine offers. A change is seen through the change log and triggers today's rebuild (`layers.rs:15-55`). `luna-physics` itself keeps Jolt's table of up to 65,535 object layers.

**Verdict:** Jolt's model, its table as POD in the World.

### 5.5 Constraints as relationships

- luna-ecs has no relationships ("Out of v1" in ecs.md). avian, Unity and bevy_rapier all model joints as entities holding `Entity` fields for the two bodies (§4.1, §4.2, §4.4) and keep a side graph or a per-step map. luna's `PhysicsJoint { body1, body2 }` already does this; what is missing is the settings.
- Settings as one POD component per joint kind (`HingeJoint`, `SliderJoint`, …: the frames, limits, springs, motor settings), so C and agents can create and read them field by field. The path joint's Hermite path, the one variable-size setting, is a blob. Gear and rack-and-pinion joints name the two joint entities they couple, again as entity fields. Runtime inputs (`enabled`, motor state and targets) are fields read through the change log. Sync-in creates, edits and removes constraints from these components, like bodies. A joint whose body entity is despawned is removed (as today).
- An ECS relationship feature would add cascading despawn and fast reverse lookup. The module needs neither: Jolt bodies do not track their constraints (§4.3), so the module already removes a body's constraints before the body (`objects.rs:40-61`), and the reverse lookup belongs in the side world.

**Verdict:** entities with entity fields and POD settings; no ECS relationship feature needed.

### 5.6 Broadphase reuse of ECS chunks

- A chunk groups entities that have the same component set, in insertion order. It says nothing about space. A broadphase over chunks would be brute force per chunk. Every engine keeps a separate spatial structure (§4.7), and PhysX even keeps a second one for queries.
- Jolt's quad tree per broadphase layer, with lock-free widening and the background rebuild overlapping the narrow phase, is an R9.1 strategy.

**Verdict:** no.

### 5.7 The sync

See §3 for the numbers. Both directions are fixable within the side-world design:

- **In, by change log.** `track_changes` on `RigidBody`, `Transform`, `Velocity` and `PhysicsBody` (removal and despawn are logged too). Sync-in looks only at logged entities, compares them with their body as today, and applies the differences sorted by entity. Sync-out's own writes must not come back as work (100k awake bodies would mean 100k log entries every frame), so sync-out first reads the logs and keeps the entities that game code edited since sync-in, then writes, then moves its cursors past its own writes. The next sync-in looks at those kept entities plus whatever the logs gained since. A kept entity that sync-out overwrote compares equal and changes nothing, which is today's behaviour. A reader that fell behind (`None`) does today's full pass once. The body → `RigidBody` map becomes a `Vec` indexed by body slot, and the body → entity map goes, since the entity is in `user_data`.
- **Out, by active list.** Walk `active_bodies()` plus the bodies that fell asleep this frame (as today), take the entity from `user_data`, and write with component ids resolved once (`get_raw_mut` by id) instead of `get_mut::<T>` with a `TypeId` hash per call.
- Later, if profiles ask: a luna-ecs call that writes rows of a list of distinct entities in parallel (distinct entities have distinct rows, so the writes are disjoint).

### 5.8 Determinism and save/restore

- Determinism stays where it is today: the step orders by body index, island and sort keys. Sync-in applies changes in entity order. Body creation runs in query row order today, which follows the table layout; sorting new bodies by entity before creating them makes `BodyId`s depend only on the order entities were created, which the game controls. Events are sorted (§5.3). On wasm32 the same code runs serially.
- Save/restore in two levels:
  1. *Cold*: a World snapshot (entities, components, blobs) rebuilds the physics world at the next sync-in. Warm starting and the contact cache start empty, which is what Unity Physics does every step. Deterministic, but not bit-identical to an uninterrupted run.
  2. *Exact*: the module also writes `PhysicsWorld::save_state` bytes (bodies, contacts, constraints) as a blob on the physics singleton entity. Restoring the World and then that blob continues bit for bit, because bodies are recreated with their saved ids (`create_body_with_id`, Jolt's `CreateBodyWithID` rule, §4.3).
- Hot reload and disable/enable become level 2 within one process: the snapshot no longer needs to carry creation settings or constraint values, since the components describe them. `physics.save_state` slots become blobs, visible to C and MCP.

## 6. Recommendation

**The World describes, the module simulates.** Keep `luna-physics` as it is: ECS-free, Jolt's data structures, algorithms and optimizations. Change only `luna-physics-module`:

1. The World holds the complete description of the physics scene as POD components, entity references and blobs: bodies (`RigidBody`, as today), shapes (shape entities with a blob), joints (one POD component per kind, path as a blob), characters, vehicles (a wheel as a child entity with POD settings), soft bodies (shared settings as a blob on their own entity), ragdolls (parts are entities already; settings as a blob), the layer table (POD singleton). Anything C, a hot module or an agent can spawn through `ecs.spawn` and blobs becomes real physics at the next sync-in.
2. The side `PhysicsWorld` is the module's cache of that description plus the simulation state. It can always be rebuilt from the World (cold), or restored exactly from a state blob.
3. Sync-in follows the change logs; sync-out follows the active list. Neither walks all bodies.
4. Contacts and triggers are records in two event channels, opt-in per body, in a deterministic order.
5. Capabilities and the C API keep their ids and arguments but work by writing components (and running sync-in when they need the result at once, as today).

This is the bevy_rapier/Jolt/PhysX/Havok model (persistent side world, components in and out), with the sync scoped the way Jolt and PhysX recommend and the way bevy_rapier's own TODO asks for, and with the World complete enough for luna's C ABI, MCP and hot-plug rules.

## 7. Benefits and costs

Benefits:

- **Sync cost follows changes.** A sleeping or static world costs nothing to sync. From §3, at 100k sleeping bodies sync-in drops from 14.6 ms per frame (one thread) to the cost of reading an empty log; sync-out of 100k awake bodies drops from 14.1 ms towards the lookup floor of about 4.8 ms. On wasm32, which runs all of it on one thread, this matters most.
- **The step keeps Jolt's performance** with no gather/scatter added: bodies stay in one array, indices stay stable, the parallel step keeps island-disjoint writes.
- **Everything is reachable from every side.** C, hot modules, scripts and agents can build any physics object from components and blobs, read contacts from channels, and inspect shapes, joints and layers through `ecs.get`. Today only Rust and the `physics.*` capabilities can.
- **Save, load and network snapshots work from the World.** A scene saved as entities restores its physics; adding the state blob makes it exact. No second Rust-only snapshot format for module data.
- **Shapes are freed** when their entity is despawned.

Costs:

- **Work**: most of `luna-physics-module` (about 8.4k lines) is rewritten around components; `luna-capi` physics functions and the `physics.*` capabilities change their internals; tests move with them. `luna-physics` does not change: the module installs its contact listener through the existing trait.
- **More components**: about a dozen joint components and the character, vehicle, soft body and ragdoll settings, each with a reflection descriptor. Large settings (six-DOF joints, vehicle engines) make large POD components.
- **Two representations stay**: the creation settings in components and in bodies, a few hundred bytes per body.
- **Change-log bound**: more changes per frame than the log keeps (`max(4096, 4 × live entities)`) fall back to today's full pass for that frame.
- **Layers capped at 32** object layers in the World table, where Jolt's table allows 65,535.
- **A semantic edge to settle**: today a `Transform` written by game code in `Update` to an awake body is overwritten by sync-out. The change-log design keeps that behaviour; changing it is a separate decision.

## 8. Migration steps

Each step is one ticket, test-first, with the module's existing tests passing after it. `sync_cost.rs` is the performance gate.

1. **Change-driven sync-in.** Change logs for `RigidBody`, `Transform`, `Velocity`, `PhysicsBody`, with sync-out skipping its own writes (§5.7); new bodies created in entity order; body → `RigidBody` as a `Vec` by slot; the entity from `user_data`; no full pass unless a log overflowed. Gate: 100k sleeping bodies, sync-in under 0.5 ms; all module tests unchanged.
2. **Active-list sync-out** with component ids resolved once. Gate: 100k awake bodies within 1.5× the "3 lookups/body" floor.
3. **Contact and trigger channels**, opt-in flag on `RigidBody`, sorted per fixed step; tests that the records match across 1 and 8 threads and that C reads them with `events_read`.
4. **Shape entities** with the binary shape blob; `RigidBody::shape` becomes an `entity`; `PhysicsShapes` goes; `physics.create_body` and the C API create shape entities; cache rebuilt on blob change.
5. **Declarative joints**: one POD component per kind, path as a blob; `physics.constraint.*` writes components; spawning a joint through `ecs.spawn` creates the constraint.
6. **Declarative characters, vehicles, soft bodies, ragdolls, hair**, same pattern.
7. **Layer table** as POD on a physics singleton entity; `physics.layer.set` writes it.
8. **Save/restore**: the state blob on the singleton entity; `PhysicsSnapshot` shrinks to it; tests for a cold restore from a World snapshot and an exact restore from World plus state blob.
9. **Docs**: rewrite the ECS integration section of `docs/design/physics.md` and record an ADR, "The World describes physics; the module simulates in a side world".

Steps 1 and 2 change no public data and give most of the performance; 3 adds one flag; 4 comes before 5 and 6, which reference shapes; 7 is independent; 8 needs 4 to 6.

## 9. Open questions

- Whether a game write to the `Transform` of an awake dynamic body during `Update` should win over the simulation (today it is overwritten). bevy_rapier detects user edits with a per-body last-pose map (§4.2); luna's change log can do the same cheaply.
- Whether `PhysicsBody` and `Velocity` should be part of the spawn bundle so body creation moves no entity between tables. The first-frame creation cost in §3 (about 1 µs per body) includes those moves.
- Whether persisted-contact data (impulses per pair per step) is needed in the World for gameplay (damage from impact force), or a capability query is enough.
