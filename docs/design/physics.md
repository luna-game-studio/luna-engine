# Physics (`luna-physics`, `luna-physics-module`)

Resolves the map ticket "Physics engine design". Evidence: `docs/research/jolt-architecture.md` (architecture and performance strategies) and `docs/research/jolt-feature-inventory.md` (complete capability list with test oracles). Requirements R9.0–R9.4.

## Goal

Re-implement **every** Jolt Physics capability in Rust using Jolt's data structures, algorithms and optimization strategies. We do not port code line by line: the design and the observable behavior follow Jolt, and the implementation is idiomatic Rust on our ECS, modules, rayon and RHI. For every slice, Jolt's unit tests are re-expressed as Rust tests with the same scenarios and expected values. They are the oracle.

## Crates

- `crates/luna-physics`: the simulation library. It does not depend on the ECS. Dependencies are `glam` and `rayon`, and it builds for wasm32. Modules:
  - `math`: aliases and helpers over glam `Vec3A`, `Quat`, `Mat3A`, `Affine3A`. Feature `double-precision` switches positions to `DVec3`.
  - `geometry`: AABox, OrientedBox, Plane, ray tests, ClosestPoint, GJK, EPA, convex hull builder, polygon clipping.
  - `shape`: every shape listed in the inventory, plus the user shape extension.
  - `collision`: dispatch table, queries, collectors, filters, internal edges.
  - `body`: `BodyId`, body storage, creation settings, interface.
  - `broadphase`: per-layer 4-wide quad trees, plus a brute-force reference used by tests.
  - `contact`: manifolds, caches, listener.
  - `constraint`: framework and all constraint types.
  - `island`: union-find builder, large island splitter, sleeping.
  - `step`: the fixed phase pipeline.
  - `character`, `vehicle`, `softbody`, `skeleton`/`ragdoll`, `buoyancy`.
  - `state`: save and restore, determinism validation, binary serialization.
  - `debug`: a debug-draw trait.
- `crates/luna-physics-module`: the static module `luna.physics`. It owns ECS components, transform sync, MCP capabilities and debug drawing through the renderer. C API functions are added to `luna-capi` (`luna_physics_*`).

## Core decisions

- **Ids**: `BodyId(u64)` uses the same layout as `Entity`: a 32-bit index, plus a 32-bit generation starting at 1, so 0 means none. Constraints and characters have their own generational ids.
- **Storage**: the world owns `Vec<BodyCore>` (16-byte aligned). Movable bodies get separate motion properties, split into a hot part (velocities, inverse inertia) and a cold part (sleep test data). Shapes are `Arc<Shape>` and can be shared between bodies and between worlds. Bodies never store their contacts.
- **Layers**: Jolt's model, with `ObjectLayer` (u16, or u32 behind `object-layer-u32`), `BroadPhaseLayer` (u8) and filter interfaces. Both the table and the mask implementations exist.
- **Broadphase**: one quad tree per broadphase layer. A node holds 4 children in SoA form (`[f32;4]` per min/max axis, 128 B, 64-byte aligned) and tests 4 boxes at a time with `Vec4` plus bitmasks. Bodies are inserted in batches as prebuilt subtrees. Bounds only grow when bodies move. The double-buffered tree rebuild runs in parallel with the narrow phase. The step takes `&mut World`, so per-body locks are not needed: Rust borrowing replaces Jolt's locking layer, and queries take `&World`.
- **Narrow phase**: GJK on shrunk shapes with a convex radius, falling back to EPA only for deep penetration. Supporting-face clipping, manifold reduction to 4 points, active edges for meshes and height fields, and a shape-pair dispatch table.
- **Contacts**: a double-buffered contact cache keyed by body pair and sub-shape pair, a body-pair skip when the relative transform changed by less than 1 mm or 2°, warm starting, and contact constraints specialized per motion-type pair. Default combine rules: friction `sqrt(a·b)`, restitution `max`.
- **Solver**: sequential impulses built from axis/dual-axis/rotation constraint parts, with `PhysicsSettings` defaults exactly as in Jolt (10 velocity steps, 2 position steps, penetration slop, speculative distance, …). Springs and motors follow Jolt's modes.
- **Islands**: rebuilt every step by a lock-free union-find (`AtomicU32` CAS) filled in during constraint setup and narrow phase. The large island splitter colors big islands so they solve in parallel. Islands sleep as a whole.
- **Step pipeline**: a fixed list of phases, each a `rayon::scope` or `par_chunks` over atomic batch counters (16–256 items), with two `rayon::join` overlaps: tree rebuild ∥ narrow phase, and constraint setup ∥ find collisions. Per-worker output `Vec`s are concatenated serially in a fixed order. On wasm32 the same code runs on one thread.
- **Temporary memory**: buffers live on the world and are reused every step. A test asserts that nothing grows after warm-up.
- **Determinism**:
  - Mandatory from the first step slice: results are identical across thread counts in the same binary. Work is sorted per island by unique keys, CCD is sorted by (fraction, id), and nothing iterates a randomly seeded hash map. Tests hash all body states every frame and compare 1 thread against N threads.
  - Feature `cross-platform-deterministic`: no FMA, `libm` trigonometry, canonical −0. A native-vs-wasm golden-state test checks it.
- **State**: save and restore covers bodies, contacts and constraints (rollback and hot reload), and shapes and settings have a binary format.
- **Not ported**: Jolt's text `ObjectStream` format. Binary state covers serialization.

## ECS integration (`luna.physics`)

- POD components:
  - `RigidBody`: shape handle, motion type, motion quality, mass, friction, restitution, layer, gravity factor, damping, allowed DOFs, sensor flag, …
  - `PhysicsBody`: the `BodyId` written by the module.
  - `Velocity`: linear and angular, read and written.
  - Plus small components for characters and vehicles.
- Shapes live in a `PhysicsShapes` resource and are referenced by a `u32` handle.
- Systems:
  - **sync-in** (`Stage::PreUpdate`): creates bodies for new `RigidBody` entities in batches, removes despawned ones, and turns kinematic `Transform` changes into `move_kinematic`;
  - **step** (`Stage::Update`, fixed timestep with an accumulator and collision sub-steps);
  - **sync-out**: writes `Transform` and `Velocity` of active dynamic bodies, using row-range parallelism.
- On disable, the module saves the world state into a `PhysicsSnapshot` resource. On enable, it restores the snapshot, so a disable/enable or reload continues the simulation exactly (rule 2 of `docs/design/modules.md`).
- Capabilities:
  - read-only: `physics.stats`, `physics.raycast`, `physics.shape_cast`, `physics.overlap`, `physics.get_body`, `physics.save_state`;
  - mutating: `physics.add_body`, `physics.remove_body`, `physics.apply_impulse`, `physics.set_velocity`, `physics.set_gravity`, `physics.settings`, `physics.restore_state`, `physics.debug_draw`;
  - plus character, vehicle and ragdoll capabilities in their slices.

## Implementation tasks (map tickets)

The inventory's 22 slices are merged into the tickets below. A later ticket starts only when its dependencies are merged.

| Ticket | Slices | Depends on |
|---|---|---|
| Physics foundation: math, GJK/EPA, convex shapes | P0, P1 | — |
| Decorated and compound shapes, narrow phase | P2, P3 | foundation |
| Bodies, layers, quad-tree broadphase, queries | P6 | foundation |
| Mesh and height field shapes | P4, P5 | narrow phase |
| Rigid dynamics, contacts and solver | P7, P8 | narrow phase, broadphase |
| Islands, sleeping, sensors, parallel step, CCD | P9, P10 | dynamics; mesh for internal edges |
| ECS module, capabilities, C API, demo | R9.2–R9.4 | islands |
| Constraints | P11, P12 | islands |
| Determinism, state, serialization, buoyancy | P13, P14 | constraints |
| Characters | P15 | islands |
| Vehicles | P16 | constraints |
| Skeleton and ragdoll | P17 | state |
| Soft bodies I | P18 | islands |
| Soft bodies II | P19 | soft bodies I, state |
| Debug rendering and tooling | P20 | soft bodies II, ECS module |
| Hair on the GPU | P21 | soft bodies I |
