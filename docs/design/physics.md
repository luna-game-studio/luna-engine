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

## Implementation notes: foundation

What the foundation ticket built, and the shape contract every later shape plugs into.

- **Math**: glam `Vec3A`/`Quat`/`Mat3A`/`Affine3A` for shape-local work. `Real`/`RVec3` switch to `f64`/`DVec3` under `double-precision`, for world positions only. Under `cross-platform-deterministic`, `math::{sin, cos, acos, atan2}` and glam use `libm`.
- **Geometry kernel** (`geometry`): `AABox`, `OrientedBox` (SAT), `Plane`, `Sphere`, `Ellipse`, ray tests, `closest_point`, `GjkClosestPoint`, `EpaPenetrationDepth`, `ConvexHullBuilder` (3D and 2D) and `clip_poly`. GJK and EPA work on any `ConvexObject` (one `support(dir)` method), composed with `TransformedConvexObject`, `AddConvexRadius` and `MinkowskiDifference`.
- **`Shape`** is an object-safe trait (`Any + Send + Sync + Debug`), shared as `ShapeRef = Arc<dyn Shape>`. Every shape answers:
  - identity: `shape_type`, `sub_type` and user data
  - bounds and mass: local and world bounds, inner radius, center of mass, `MassProperties`, volume and stats
  - sub-shapes: `sub_shape_id_bits_recursive`, `leaf_shape(id)`, `material(id)` and `surface_normal(id, p)`
  - contact data: `supporting_face`
  - queries: `cast_ray` (closest hit), `cast_ray_with_collector`, `collide_point` and `get_triangles`
  - scale validation: `is_valid_scale` and `make_scale_valid`
- **Creating shapes**: `ShapeSettings::create() -> Result<ShapeRef, ShapeError>`. The error carries Jolt's message text. Primitive shapes also have a `new` constructor that skips validation. `ConvexHullShape::new(&settings)` returns the `Result` directly. Downcast with `<dyn Shape>::downcast_ref::<T>()`.
- **Convex shapes** also implement `ConvexShape` (`as_convex()` returns it). `support_function(mode, scale)` returns `ShapeSupport<'_>`, an enum over the built-in support functions, so GJK runs without allocation or virtual calls. Its `Custom(Box<dyn SupportFunctionDebug>)` variant lets user convex shapes plug in. Generic GJK-based fallbacks (`cast_ray_gjk`, `collide_point_gjk`, `get_triangles_from_support`) live in `shape::convex`.
- **Queries**:
  - Results go through `CollisionCollector<R>`. `AllHitCollector`, `ClosestHitCollector` and `AnyHitCollector` handle early-out fractions the way Jolt does.
  - `ShapeFilter` can reject any shape or sub-shape.
  - Results carry a `BodyId`. Shapes leave it `INVALID`, and the body-level query layer fills it in.
  - `SubShapeIdCreator` is passed by value while descending into a shape. Leaf convex shapes use 0 bits.
- **Triangles**: `get_triangles` pushes into a `TriangleSink` callback, which returns `ControlFlow::Break` to stop. Jolt's resumable context is not ported.
- **Materials**: `MaterialRef = Arc<dyn PhysicsMaterial>`. A shape with no material reports the shared `default_material()`.
- **Extending the trait**: a later slice adds a capability as a provided method with a safe default, so existing shapes keep compiling. Planned additions:
  - decorated and compound shapes: `collect_transformed_shapes`, `scale_shape`, and ids built through `leaf_shape`/`SubShapeIdCreator`
  - the narrow phase: a dispatch table indexed by `ShapeSubType`
  - meshes and height fields: active edges
  - binary state: save and restore
  - buoyancy: submerged volume
  - soft bodies: vertex collision
- **Known foundation gaps**:
  - Settings don't cache the created shape.
  - The test random sequences differ from Jolt's mt19937.

## Implementation notes: bodies and broadphase

What the bodies/layers/broadphase/queries ticket (P6) built.

- **Modules**: `layers` (layers, layer filters, collision groups), `body` (ids, settings, storage), `broadphase` (quad tree and brute force), `query` (`TransformedShape`, `NarrowPhaseQuery`), `world` (`PhysicsWorld`). `settings::PhysicsSettings` holds Jolt's simulation defaults.
- **`PhysicsWorld`** merges Jolt's `PhysicsSystem` and `BodyInterface`. Edits take `&mut self` and queries take `&self`, so there are no body locks. It is built from a max body count plus the three layer objects (`BroadPhaseLayerInterface`, `ObjectVsBroadPhaseLayerFilter`, `ObjectLayerPairFilter`), which it owns.
- **Ids and storage** (`BodyManager`):
  - Slots are a `Vec<Option<Body>>` reserved to `max_bodies`. `create_body` returns `None` when it is full.
  - Freed slots go on a LIFO free list and keep their generation. The generation goes up by one on every reuse and wraps past 0.
  - `create_body_with_id` takes a chosen slot (pulling it out of the free list, or putting the skipped slots on it) and sets the slot's generation.
  - `create_body_without_id` returns a `Body` value. `assign_body_id` brings it in, and `unassign_body_id` takes it back out. Dropping it destroys it.
- **`Body`** is `#[repr(C, align(16))]` with the hot data first: center of mass position, rotation, world bounds. It is 144 bytes (160 with `double-precision`): the fat `Arc<dyn Shape>`, the 64-bit id and the `Arc` group filter don't fit Jolt's 128. Flags are a `u8` bit set, as in Jolt.
- **Motion properties**: kinematic and dynamic bodies (or static ones created with `allow_dynamic_or_kinematic`) own a `Box<MotionProperties>`, `#[repr(C, align(64))]`. Hot fields come first: velocities, inverse inertia, inverse mass, gravity factor, active index, quality, DOFs. Cold fields follow: damping, limits, step overrides. Inverse inertia is a full body-space `Mat3A`, not Jolt's principal axes.
- **Active list**: a `Vec<BodyId>` plus each body's `index_in_active_bodies`. Removal swaps with the last entry. Deactivating zeroes the velocities. Static bodies, and bodies not in the broadphase, are never activated. Activation listeners are not ported yet.
- **`BodyCreationSettings`** has every Jolt field and default. The shape is a `ShapeRef` (call `ShapeSettings::create` first). `mass_properties()` follows the three override modes. `Body::body_creation_settings` round-trips with `PartialEq` (shape and group filter compare by identity).
- **Layers**:
  - `ObjectLayer` is `u16`, or `u32` with `object-layer-u32`. The mask filters split it into equal group and mask halves.
  - Both the table and the mask implementations exist for all three layer interfaces. `ObjectVsBroadPhaseLayerFilterMask` keeps its own copy of the mapping instead of borrowing it.
  - Query filters are `BroadPhaseLayerFilter`, `ObjectLayerFilter` and `body::BodyFilter`. `NoFilter` accepts everything. Default and specified filters exist as in Jolt.
  - `CollisionGroup` holds an `Option<Arc<dyn GroupFilter>>`. `GroupFilterTable` matches Jolt bit for bit.
- **Quad tree** (`BroadPhaseQuadTree`):
  - One tree per broadphase layer. Nodes live in a shared pool (`Vec` plus free list) and are 128 bytes, 64-byte aligned, with `[f32; 4]` per axis.
  - All box, point, sphere, oriented box (15-axis SAT) and ray/swept box tests run 4 children at a time on `Vec4`, and hit children come out as a `bitmask()`.
  - A child is a node index (top bit set) or a body *index*, so ids stay 32-bit. The id, layers and node slot of each body live in a tracking table indexed by body index.
- **Prepare/finalize**:
  - `add_bodies_prepare(&self)` sorts the batch by broadphase layer and builds each layer's subtree into a standalone `PreparedTree`, using Jolt's split (midpoint of the longest axis of the centers, applied three times for 4 groups). It changes nothing, so dropping the `AddState` aborts the add.
  - `add_bodies_finalize(&mut self)` copies the nodes into the pool and puts the subtree in a free root slot, or under a new root. The old root gets its exact bounds, not Jolt's infinite ones, which only exist for lock freedom.
  - `update_prepare(&self)` rebuilds the next dirty tree (round robin) off to the side. Unchanged subtrees are reused whole, and the top 5 levels are always rebuilt. `update_finalize` swaps the new tree in and frees the old nodes immediately: with `&mut` no query can still be on them.
  - A finalize whose tree was edited after its prepare is dropped (a revision counter), so the tree stays dirty.
  - `optimize` fully rebuilds every tree.
- **Moving bodies** only grow node bounds up the parent chain and mark nodes changed. Removing a body leaves an empty slot with no-hit bounds. `notify_bodies_layer_changed` moves a body to another tree only when its broadphase layer changed.
- **Pair finding**: active bodies are sorted by object layer. Each run queries only the trees `ObjectVsBroadPhaseLayerFilter` allows, with bounds grown by the speculative distance. Candidates are re-checked against the real body bounds and against `Body::find_colliding_pairs_can_collide`, Jolt's rule: the pair is reported only from the body with the lower active index, inactive and static bodies always pass, and collision groups apply. The world uses `PhysicsSettings::speculative_contact_distance`.
- **Brute force** (`BroadPhaseBruteForce`) copies each body's bounds and layers when it is added or notified, and tests all of them. Unlike Jolt's, it applies the broadphase layer filters, so its results can be compared one to one with the tree's.
- **Queries**:
  - `BroadPhaseQuery` (`cast_ray`, `collide_aabox`, `collide_sphere`, `collide_point`, `collide_oriented_box`, `cast_aabox`) is object safe, and both broadphases implement it.
  - Ray hits use `BroadPhaseCastResult`. Swept boxes use `BroadPhaseShapeCastResult`, which keeps going below fraction 0 like Jolt's cast-shape collectors. Overlap queries collect `BodyId`s.
  - `NarrowPhaseQuery` offers `cast_ray` (closest hit, returns true only when it found a closer hit), `cast_ray_with_collector`, `collide_point` and `collect_transformed_shapes`. Each forwards broadphase candidates that pass the body filter and are in the broadphase to `Body::transformed_shape()`.
  - `TransformedShape` (center of mass position in `RVec3`, rotation, scale, body id, sub shape id prefix) moves rays and points into shape space and stamps the body id on the hits.
  - World rays are `query::RRayCast` (`RVec3` origin).
- **Tests mirrored**:
  - `BroadPhaseTests::TestBroadPhaseOptimize`, `ObjectLayerPairFilterTableTests` (both), `ObjectLayerPairFilterMaskTests::ObjectLayerPairFilterMaskTest` and `CollisionGroupTests` (both): same values.
  - `PhysicsTests` 55, 195, 210, 233, 308, 1603, 1639, 2374: same scenarios. Sequence numbers keep counting past 255 because generations are 32-bit.
  - `PhysicsTests` 350: the rotated, translated box is a convex hull at an offset.
  - `PhysicsTests` 2476: the settings round trip only, no simulation.
  - `PhysicsTests` 1412 and `ThreeFloorTest`: their layer bookkeeping and pair-finding parts.
  - `TransformedShapeTests`: the decorated transform is set directly on the `TransformedShape`.
  - Randomized: the quad tree against the brute force over 4 seeds of adds (batch and single), moves, layer changes, removes, activations and every query type. Exact match after `optimize` or incremental rebuilds. Before that the tree may report more bodies, never fewer. Pair finding always matches exactly, once per pair.
- **Known gaps**:
  - `collect_transformed_shapes` reports one shape per body until shapes can split compounds and decorators into their leaves.
  - No `SetShape`/`NotifyShapeChanged`.
  - No fixed node capacity, so the pool grows instead of reporting "out of nodes".
  - `BodyLockMulti` has no equivalent: borrowing does the job.

## Implementation notes: narrow phase

What the decorated/compound and narrow phase tickets built on top of the shape contract.

- **Decorated shapes** (`ScaledShape`, `RotatedTranslatedShape`, `OffsetCenterOfMassShape`) implement `DecoratedShape` (`as_decorated()` returns the inner shape). Each forwards queries to its inner shape with an adjusted transform and scale, and follows Jolt's scale validity rules: a rotation only accepts a non-uniform scale that it maps onto the axes. A `TaperedCapsuleShape` whose spheres nest off center now becomes a translated sphere.
- **Compounds** implement `CompoundShape` (`as_compound()`). Children are `SubShape`s stored around the compound's center of mass, and the child index takes `ceil(log2(n))` sub shape id bits.
  - `StaticCompoundShape` builds Jolt's 4-wide bounding volume tree (same partitioning, same depth-first node order). The walk visits the closest child first, so casts can early out.
  - `MutableCompoundShape` keeps a flat list of child bounds. Edits take `&mut self`: clone the shape (or own it uniquely) to change it. `adjust_center_of_mass` recenters the children; bodies must then be told the center of mass moved.
  - All compound queries go through one visitor trait (`CompoundVisitor`). A visitor scores a child's bounds (a ray distance, or 0/`f32::MAX` for overlap tests), and the walk prunes children that cannot beat the collector's early-out value.
- **`EmptyShape`** collides with nothing and reports mass 1 with unit inertia. **`PlaneShape`** is static only: its negative half space is solid, and its bounds are a `half_extent` square plus that depth below it.
- **Dispatch** (`collision::dispatch`): a global table of collide and cast function pointers indexed by (`ShapeSubType`, `ShapeSubType`). Built-in shapes register in Jolt's order, so later registrations override earlier ones. `register_collide_shape` and `register_cast_shape` let applications add or replace pairs. `reversed_collide_shape` and `reversed_cast_shape` swap a pair's arguments and flip the results. A pair with no entry asserts in debug builds and does nothing in release builds.
- **Collide shape** (`collide_shape_vs_shape`):
  - Convex pairs run GJK on the shrunk shapes and fall back to EPA on the full shapes when the cores overlap.
  - `CollideShapeResult` has contact points on both shapes, a penetration axis and depth, both sub shape ids, and optional supporting faces (`CollectFacesMode`).
  - `max_separation_distance` also reports shapes that are this close (negative depth).
  - `manifold_between_two_faces` clips faces into a contact manifold, and `prune_contact_points` reduces it to 4 points.
- **Cast shape** (`cast_shape_vs_shape_local_space` / `_world_space`):
  - Convex pairs use the GJK cast on the Minkowski difference. `ShapeCastResult` adds `fraction` and `is_back_face_hit`.
  - When the shapes overlap at the start, `return_deepest_point` runs EPA, and the penetration ordering puts the deepest hit first.
  - `use_shrunken_shape_and_convex_radius` and `extra_convex_radius` behave as in Jolt.
- **Triangles**: `CollideConvexVsTriangles`, `CollideSphereVsTriangles`, `CastConvexVsTriangles` and `CastSphereVsTriangles` take one triangle at a time with its active edge bits. Meshes and height fields feed them. `active_edges::fix_normal` replaces the normal of a hit on an inactive edge. Degenerate (zero area) triangles follow Jolt master: a fixed start axis and no active edge fix.
- **Collectors**: `ClosestHitPerBodyCollector` joins the all, closest and any collectors. Body-level queries call the new provided methods `on_body`/`on_body_end` around each body's hits. The shape-level functions never need a body or a `TransformedShape`.
- **Deviations from Jolt**:
  - A convex cast onto a rotated plane adds the travelled distance in the plane's space. Jolt adds it in world space, which only agrees when the plane is not rotated.
  - `get_triangles` recurses through decorated and compound shapes. Jolt leaves that to `TransformedShape`.
- **Known narrow phase gaps**:
  - Static compound tree nodes store `f32` bounds instead of half floats (twice the node memory).
  - `collect_transformed_shapes`, `TransformedShape` and `scale_shape` belong to the body/query slice and are not here.
  - Jolt's body-level tests (layers, filters, broad phase) are mirrored at shape level. The mesh-dependent tests (sphere cast vs a mesh triangle, deepest penetration at fraction 0, mesh variants in the triangle tests) arrived with the mesh slice.
  - The sub shape id bits test uses a stand-in leaf that reports a height field's 21 bits.

## Implementation notes: mesh and height field

What the mesh and height field ticket added. Both shapes are static only (no mass, `must_be_static`), and both feed their triangles to the narrow phase triangle colliders.

- **Shared triangle walk** (`shape::triangle_queries`): a shape implements `WalkTriangles`, which walks its bounds hierarchy closest first and hands each triangle (vertices, active edge bits, sub shape id) to a `TriangleVisitor`. A visitor scores 4 child bounds at once, so the walk can prune against the collector's early-out value. The visitors cover ray casts (with and without a collector), `get_triangles`, soft body vertices, convex and sphere collide, and convex and sphere casts. `triangle_queries::register` adds (convex, X), (X, convex) and the sphere fast path to the dispatch table for both shapes.
- **`MeshShape`** (`MeshShapeSettings`, `geometry::indexify`, `geometry::Triangle`/`IndexedTriangle`):
  - Settings weld vertices and remove degenerate, quantized-degenerate and duplicate triangles, as Jolt's `Sanitize` does. Up to 32 materials and optional per-triangle user data.
  - The tree builder uses Jolt's binning SAH splitter (or the mean splitter for `BuildQuality::FavorBuildSpeed`) with up to 8 triangles per leaf, and packs the same buffer as Jolt: 4-wide nodes with half-float bounds rounded outwards, triangle blocks of 4 with 8-bit vertex indices, and vertices quantized to 21 bits per axis.
  - Active edges are precomputed per triangle from `active_edge_cos_threshold_angle`. Unshared edges and edges with 3 or more triangles are always active.
  - Sub shape id: the block offset, then 3 bits for the triangle in the block.
  - `save_binary_state` / `restore_binary_state` write the packed tree as is (sub type, user data, tree length, tree bytes); materials are passed back on restore.
  - `collide_point` counts ray crossings (odd means inside), so it only makes sense for closed meshes.
  - Memory: a 100 x 100 quad grid (20,000 triangles) packs into 293,176 tree bytes, byte for byte the same as Jolt. With the shape struct that is 14.66 B per triangle, against Jolt's 14.66 (struct 56 B against 80 B). Tests pin the tree size and id bits of three grids to Jolt's numbers.
- **`HeightFieldShape`** (`HeightFieldShapeSettings`), ported from Jolt master:
  - Samples are quantized to 16 bits, then stored with `bits_per_sample` bits relative to the range of their `block_size` block. A hierarchy of 2 x 2 range blocks culls queries; the leaf level is split once more into 4 quarter blocks at query time. `NO_COLLISION_VALUE` makes a hole, and the sample count is padded with holes to a multiple of the block size.
  - Active edges are 3 bits per cell (the upper triangle reuses its neighbours' bits). Material indices are bit-packed per cell, up to 256 materials.
  - Sub shape id: `(x + y * sample_count) * 2 + triangle`.
  - `get_heights` / `set_heights` read and replace block-aligned regions. `set_heights` recompresses the region and the blocks before it, recomputes active edges around it and propagates the ranges up (with the master fix: coarser levels use a stride of `2^level`). `get_materials` / `set_materials` grow the bits per index when new materials are added. Edits take `&mut self`; `Clone` gives an editable copy.
  - Also: `position`, `is_no_collision`, `project_onto_surface`, `sub_shape_coordinates`, `min_height_value` / `max_height_value`, `calculate_bits_per_sample_for_error`.
  - Memory: the packed buffers are the same size as Jolt's (pinned by a test on three configurations). 1024 x 1024 samples take 1.36 B per triangle with 2 x 2 blocks and 0.86 B with 4 x 4 blocks at 8 bits per sample.
- **Soft body hook**: `Shape::collide_soft_body_vertices` has a no-op default; mesh and height field find the closest triangle per vertex (`CollideSoftBodyVerticesVsTriangles`, `SOFT_BODY_TRIANGLE_THICKNESS`).
- **Deviations from Jolt**:
  - Height field settings also check the length of `height_samples` and `material_indices`, which Jolt does not.
  - `get_triangles` sends triangles to a callback instead of Jolt's resumable `GetTrianglesStart`/`GetTrianglesNext` context.
  - `get_heights` / `set_heights` take a positive row stride only.
- **Known mesh and height field gaps**:
  - Binary save/restore exists for the mesh only, and restore checks the header but not the whole tree.
  - The body-level tests that slide a dynamic body over a mesh or height field (the remaining active edge tests) need the rigid dynamics slice.

## Implementation notes: dynamics and contacts

What the rigid dynamics ticket (P7, P8) built: `PhysicsWorld::update`, motion integration, the contact cache and the sequential impulse solver. It follows Jolt master's contact code, including the averaged friction point and angular friction.

- **Step** (`step` module): `update(dt, collision_steps)` runs a fixed phase list (`STEP_PHASES`).
  - The phases, per collision step: step listeners, broad phase prepare, apply gravity, find collisions, broad phase finalize, solve velocity constraints, integrate velocity, contact removed callbacks, solve position constraints.
  - Each phase walks the active bodies or the contact constraints in fixed-size batches (64 bodies for gravity and integration, 16 for finding collisions). The islands ticket runs these batches on rayon (see below).
  - Scratch lists (body pairs, manifolds, constraint order, bodies to wake) live in `StepBuffers` and are reused. After warm-up, a step allocates nothing.
  - With no active bodies and no step listeners (or `dt <= 0`), only the broad phase is updated. The contact cache is finalized only when `dt > 0`, so a zero step sends no callbacks.
  - Warm starting scales the cached impulses by `min(dt / previous_dt, 4)` on the first collision step only.
  - The active body count is snapshotted before the step listeners run. A body woken later in the step gets no gravity that step, as in Jolt.
- **Motion**:
  - `MotionProperties` integrates `v += dt * (gravity_factor * g + inv_mass * F)` and `w += dt * I_world⁻¹ τ`.
  - Damping multiplies by `max(0, 1 - c * dt)`, then velocities are clamped to the max linear and angular velocity.
  - Allowed DOFs mask the linear velocity and the rows and columns of the world inverse inertia.
  - The gyroscopic term keeps the magnitude of the angular momentum constant.
  - Mass and inertia override modes, `move_kinematic`, motion type changes and the force, torque and impulse setters behave as in Jolt. The world setters wake sleeping bodies under the same rules.
  - Fix on the way: `OffsetCenterOfMassShape` now shifts the inertia with the parallel axis theorem, as Jolt does.
- **Finding contacts** (`step::narrow_phase`):
  - Body 1 of a pair is the one with the higher motion type (or the lower id), and the collision runs relative to its center of mass.
  - `max_separation_distance` is the speculative contact distance.
  - Manifold reduction merges hits whose normals are within 5° (up to 32 manifolds) and prunes each to 4 points. `NonReductionCollector` keeps every sub shape pair separate.
  - `set_sim_collide_body_vs_body` replaces the collision function, and `SimShapeFilter` filters sub shape pairs.
- **Contact cache** (`contact::cache`, `contact::manager`):
  - Two `ManifoldCache`s are swapped each step. Each is a `Vec` plus a fixed-hasher `HashMap`, so iteration order never depends on a random seed.
  - When a body pair moved less than 1 mm and turned less than 1° relative to each other, its manifolds are copied from the cache and the narrow phase is skipped.
  - A contact point inherits its old impulse when both local points are within 1 cm.
  - Removed callbacks fire for every old manifold that was not persisted.
  - Constraints are sorted by an FNV-1a hash of the `SubShapeIdPair`, which hashes body ids in the same compact 32-bit form as Jolt, and then by body ids. The solve order is stable and matches Jolt's.
  - The capacity limits are `set_contact_limits` (body pairs, contact constraints). When they are exceeded, `update` returns `PhysicsUpdateError` flags.
- **Solver** (`contact::constraint`):
  - Contact constraints are specialized per motion type pair through const generics.
  - Friction acts at each body's average contact point. It is bounded by `friction * Σλn`, and the twist by `friction * Σ(distance * λn)`.
  - Restitution applies above `min_velocity_for_restitution` and compensates for gravity and forces. Speculative contacts bias with `max(0, -separation / dt)`.
  - The position solve uses Baumgarte stabilization on the separation plus `penetration_slop`, capped at `max_penetration_distance`.
  - Combine functions are replaceable. The defaults are the geometric mean for friction and the maximum for restitution.
  - `ContactListener` (validate, added, persisted, removed) is called in Jolt's order and body order, and `ContactSettings` can change the mass and inertia scales, friction, restitution, surface velocities and sensor flag. `estimate_collision_response` ports Jolt's estimator.
- **Queries**:
  - `NarrowPhaseQuery::collide_shape` and `cast_shape` run through the broad phase into `TransformedShape::collide_shape` and `cast_shape`. Inputs and hits are relative to a `base_offset`, which keeps precision far from the origin. The results get the body id.
  - Every collector query calls `on_body` and `on_body_end` around each body.
- **Tests**:
  - Mirrored from Jolt:
    - `PhysicsTests`: gravity, forces and torques, mass and inertia overrides, allowed DOFs, move kinematic, the elastic, partially elastic and inelastic bounces, min velocity for restitution, penetration slop, speculative contacts, out of contact constraints, friction, angular friction, friction on speculative points, allowed DOFs against collision, manifold reduction switching, damping, velocity clamps, the gyroscopic force and motion type changes.
    - `ContactListenerTests`: all, with sleeping emulated by `deactivate_body`.
    - `PhysicsStepListenerTests`, `EstimateCollisionResponseTest`, `OffsetCenterOfMassShapeTests` (forces), the simulation shape filter test and the `SimCollideBodyVsBody` test (on a compound of boxes instead of a mesh).
    - `CastShapeTests` against bodies (sphere vs scaled box, penetration depth ordering, closest hit per body).
  - Checked against a build of Jolt master:
    - A two box stack matches Jolt step for step to 6 digits.
    - A ten box stack matches Jolt to 3-4 digits for about 14 s and has the same peak sway (0.091 m at the top in the first 10 s).
    - Past that point both engines are chaotic. Without sleeping, both keep the stack swaying by centimeters (Jolt's peak lean over 40 s is 0.05 to 0.5 m across tiny perturbations).
  - Acceptance:
    - A ten box stack stays in place for 40 s: the bottom box moves less than 1 cm, no box slips off or tips, and the boxes sink no further than the slop.
    - A six layer pyramid of 91 boxes moves less than 5 cm in 10 s.
    - A sphere with restitution 0.5 bounces to 0.25 of its drop height within 2%.
    - Two runs of the same scene give bit-identical states.
- **Deviations from Jolt**:
  - The friction cone clamp uses an exact square root instead of Jolt's approximate reciprocal square root.
  - The test context draws random numbers from SplitMix64, not Jolt's mt19937, so the randomized tests use other values.
- **Known gaps**:
  - `collect_transformed_shapes` still reports one shape per body.
  - Islands, sleeping, CCD and enhanced internal edge removal came with the next ticket (below).

## Implementation notes: islands, sleeping, parallel step, CCD

What the islands ticket (P9, P10) built: simulation islands with the large island splitter, sleeping, the sensor rules, the step on rayon, linear cast CCD and enhanced internal edge removal. It follows Jolt master.

- **Step phases**, per collision step: step listeners, apply gravity, find collisions (the broad phase tree rebuild runs beside the first narrow phase round in a `rayon::join`), broad phase finalize, build islands, solve velocity constraints, integrate velocity, find CCD contacts, resolve CCD contacts, contact removed callbacks, solve position constraints (which also updates bounds, runs the sleep test and puts islands to sleep).
- **Islands** (`island` module):
  - `IslandBuilder` keeps one `AtomicU32` link per active body. Linking two bodies points the higher root at the lower one with a compare-and-swap and shortens both chains with `fetch_min`, so the root of an island is its lowest active index whatever order the threads link in.
  - Only contacts between two dynamic bodies link. A contact belongs to the island of its first dynamic body; kinematic bodies and sensors stay in islands of their own.
  - `finalize` numbers islands from low to high root, buckets bodies and contacts with prefix sums, resets the links, and sorts the islands by contact count (largest first, stable). The island index of a body is its position in that order; sleeping bodies have `INACTIVE`.
  - Velocity and position step overrides take the maximum over the island's bodies.
- **Large island splitter** (`island::splitter`): islands with at least 128 contacts are split into 32 groups by greedy coloring with a 32-bit mask per body, so no group touches a dynamic body twice. Group 31 and groups under 32 contacts go to a non-parallel group. Groups are solved one after another, each in batches of 16 contacts on all threads; iteration 0 is the warm start and split solving never stops early. The position solve reuses the groups.
- **Sleeping**:
  - Each body keeps three sleep test spheres (center of mass plus two points along the two largest axes of its local bounds, Jolt's tie rule). A sphere that has to grow beyond `point_velocity_sleep_threshold * time_before_sleep` resets the timer. The timer advances by the collision step only on the last collision step.
  - An island sleeps when all its bodies have been at rest for `time_before_sleep`. Sensors and bodies with `allow_sleeping == false` never sleep. Sleeping zeroes the velocities and calls `BodyActivationListener::on_body_deactivated`.
  - Activation resets the sleep timer, also of bodies that are already awake, and calls `on_body_activated` for newly woken bodies. A contact with a sleeping dynamic body wakes it, and its pairs are found in another narrow phase round of the same step. Forces, impulses, `move_kinematic`, position changes and `activate_bodies_in_aabox` wake bodies as in Jolt.
- **Sensors**: a sensor contact is reported but never becomes a constraint and never links islands. A kinematic body collides with sensors; static and kinematic sensors detect static bodies only with `collide_kinematic_vs_non_dynamic`. A contact listener can make any contact a sensor contact, also for linear cast bodies.
- **Parallel step** (rayon; the same code runs on one thread on wasm32, where rayon falls back to the current thread):
  - Gravity and integration run in `par_chunks` of 64 active bodies. The narrow phase runs in batches of 16 active bodies, each writing its own output (body pairs, manifolds, constraints, persisted marks, bodies to wake).
  - `ContactConstraintManager::merge` concatenates the batch outputs in batch order: the copying runs in parallel into precomputed ranges, the two cache lookups fill side by side. Capacity limits are checked during the narrow phase with atomic counters, each on its own cache line.
  - Island linking runs in parallel over the constraints. Islands are solved in parallel, one task per island, large islands first; large islands spread over all threads through their split groups.
  - Disjoint parallel writes to bodies and constraints go through `DisjointSlice` / `BodySlots`, which carry the safety argument (a body or constraint belongs to one island or one batch).
  - Determinism does not depend on the thread count: batch outputs merge in batch order, island roots are lowest indices, island order is a stable sort, splits are built serially per island, CCD bodies are sorted by active index and resolved by (fraction, body id), deactivation is serial.
- **CCD** (`step::ccd`, `MotionQuality::LinearCast`):
  - Integration rotates every body but does not move a dynamic, non-sensor linear cast body whose movement exceeds `linear_cast_threshold` times its inner radius. That body is swept instead, allowing `min(penetration_slop, linear_cast_max_penetration * inner_radius)` of penetration.
  - The sweep casts the shape (shrunken by its convex radius, back faces ignored, deepest point, faces collected, active edges per `check_active_edges`) through the broad phase. Candidates are skipped for the same body, a swept body with a lower id (it handles the pair), collision groups, sensors, relative motion below the threshold and a ray against the grown bounds that starts later than the best hit. Hits are validated with the contact listener and corrected for the motion of body 2.
  - The contact added callbacks run serially in active index order (`on_ccd_contact_added`, Jolt's semantics: combined friction and restitution, persisted or added, a cached manifold without points). A listener that makes the contact a sensor lets the body pass.
  - Resolution sorts by (fraction plus slop, body id). When two swept bodies hit each other, the later one stops where it was hit. The impact applies one non-penetration impulse (with restitution above `min_velocity_for_restitution`) and one friction impulse along the tangential relative velocity bounded by friction times the normal impulse. Hit dynamic bodies are woken. Each swept body then moves to its hit plus the allowed penetration ("time stealing": the rest of its motion is lost for this step).
- **Enhanced internal edge removal**:
  - `InternalEdgeRemovingCollector` passes face contacts (normal within 1° of the triangle normal, or faces with fewer than three vertices or degenerate) at once and records their vertices as voided, per sub shape of shape 1. The other hits wait for `flush` and are handled deepest first: a hit whose closest vertex or edge consists of voided vertices is dropped; either way its vertices become voided.
  - `collide_shape_vs_shape_with_internal_edge_removal` and `NarrowPhaseQuery::collide_shape_with_internal_edge_removal` wrap it. The default body-vs-body collision uses it (with `ActiveEdgeMode::CollideWithAll`) when either body has `enhanced_internal_edge_removal`.
- **API**: `BodyActivationListener` and `PhysicsWorld::set_body_activation_listener`; `Body::allow_sleeping` / `set_allow_sleeping`; `MotionProperties::island_index`; `InternalEdgeRemovingCollector`, `collide_shape_vs_shape_with_internal_edge_removal`, `NarrowPhaseQuery::collide_shape_with_internal_edge_removal`.
- **Tests**:
  - Mirrored from Jolt:
    - `PhysicsTests`: activation and deactivation (three step configurations), activate during step (both orders), broad phase layers (settling to sleep), multiple physics systems, contacts vs simulation islands (all 27 motion type combinations).
    - `SensorTests`: all, including sub shapes, sensor vs static, the contact listener making a sensor (discrete and CCD) and `SimCollideBodyVsBody` on Jolt's floor of mesh pyramids.
    - `MotionQualityLinearCastTests`: all. `OffsetCenterOfMassShapeTests`: linear cast vs offset center of mass. `ActiveEdgesTests`: the discrete and linear cast cube slides over the mesh and the height field, unscaled and scaled by (-1, 1, 1).
    - `PhysicsStepListenerTests`: activating in a step listener (already there).
  - Checked against a build of Jolt master:
    - A ten box stack falls asleep after 106 steps in Jolt. Here it sleeps within 100 to 112 steps, at positions within 2 mm of Jolt's, and stays put afterwards.
    - A box sliding over a mesh whose edges are all active, with enhanced internal edge removal: Jolt ends at (2.999228, 0.080606, 0.000277) after 2 s, this engine within 2 mm of that.
  - Islands: links made from 8 threads give the connected components, island numbering and link reset, and no parallel split group touches a body twice (randomized).
  - Parallel:
    - A busy scene (4 pyramids of 55 boxes, 48 falling boxes and spheres of which 16 are linear cast, a sensor; large split islands and sleeping) gives bit-identical body states every frame for 240 frames on 1 and on 8 threads.
    - A settled scene stepped on 8 threads grows no buffer after warm-up (also the existing single threaded test).
    - `step_time_by_thread_count` (ignored, run with `--release --ignored --nocapture`) prints ms per step for 1, 2, 4, 8 and 16 threads on 36 pyramids plus debris (2412 awake bodies). On a 16 core machine: 10.4, 5.8, 3.3, 2.3 and 2.0 ms.
- **Deviations from Jolt**:
  - Contacts are collected per batch and merged in order instead of written into lock-free hash maps. The hash map inserts of the merge are serial (about 0.4 ms of the 2.0 ms step above).
  - Islands are linked in a parallel pass over the merged constraints, not while the narrow phase adds them (constraint indices are only final after the merge).
  - Bodies hit by CCD are woken after all CCD contacts are resolved, not in batches of 64 while resolving. The bodies, velocities and callbacks are the same.
  - The contact validate callback passes the body with the higher or equal motion type first; the narrow phase breaks ties by lower id and a linear cast sweep passes the swept body first (Jolt's contract is the same).
  - The per leaf variant of the `SimCollideBodyVsBody` test keeps one hit per compound child with a collector, since shapes cannot collect their leaves yet.
- **Known gaps**:
  - No joint constraints yet, so islands link through contacts only and the second overlap of the pipeline (constraint setup ∥ find collisions) has nothing to overlap.
  - No soft bodies in islands or CCD.
  - `MotionQuality::LinearCast` sweeps only translate; fast rotation can still tunnel, as in Jolt.

## Implementation notes: soft bodies I

What the soft bodies I ticket (P18) built: the soft body model, its XPBD solver and its place in the step, without collision against rigid bodies. It follows Jolt master. Everything lives in the `soft_body` module.

- **`SoftBodySharedSettings`** holds the vertices (position, velocity, inverse mass; 0 pins a vertex), faces with material indices, the materials and every constraint type: `Edge`, `DihedralBend`, `Volume`, `Lra`, `RodStretchShear`, `RodBendTwist`, plus `Skinned`/`SkinWeight`/`InvBind` as data only (skinning is the next ticket). Bodies share it through an `Arc`, so it is frozen once in use.
  - `create_constraints(attributes, bend_type, angle_tolerance)` derives edges, shear edges (quad diagonals within the tolerance), bend constraints (`BendType::None`/`Distance`/`Dihedral`) and long range attachments (`LraType::EuclideanDistance`/`GeodesicDistance`, Dijkstra to the closest kinematic vertex) from the faces and `VertexAttributes`.
  - `calculate_edge_lengths`, `calculate_rod_properties` (lengths, Bishop frames transported along bend twist connections, flipping rods that point backwards, rod inverse masses, rest rotations), `calculate_lra_lengths`, `calculate_bend_constraint_constants`, `calculate_volume_constraint_volumes`, `calculate_skinned_constraint_normals`.
  - `optimize()` builds Jolt's update groups: greedy groups of up to 256 connected vertices, starting at the lowest ungrouped vertex along the longest axis; a last group too small to stand alone, and every constraint that spans groups, go to a final non-parallel group. Parallel groups are sorted big first and each group's constraints closest to a kinematic vertex first (rod bend twists by hops, then interleaved). It returns the remap tables. A soft body can only be created from optimized settings.
  - Jolt's quick sort, insertion sort and binary heap are ported (`soft_body::sort`): its orderings are not total, so only the same algorithms give the same constraint order. The closest kinematic vertex is cached from `create_constraints` until `optimize`, as in Jolt.
  - `create_cube(grid_size, spacing)` is Jolt's test cube (edges, 6 tetrahedra per cell, outward faces).
  - `save_binary_state` / `restore_binary_state` write and read everything but the materials, including the update groups.
- **`SoftBodyCreationSettings`** has every Jolt field and default (5 iterations, damping 0.1, max vertex speed 500, friction 0.2, ...). `PhysicsWorld::create_soft_body`, `create_soft_body_without_id` and `create_and_add_soft_body` create the body; `Body::soft_body_creation_settings` gives them back.
- **Soft bodies are bodies**: dynamic, with an empty shape (center of mass at the origin, so queries see nothing of them yet), and with `MotionProperties::soft` holding a `SoftBodyMotionProperties`. `Body::is_soft_body`, `soft_body`, `soft_body_mut` reach it.
  - Mass and inertia come from the vertices; a kinematic vertex makes both infinite (`calculate_soft_body_mass_and_inertia`).
  - The world bounds are the vertex bounds placed by the body transform.
  - `BodyManager` keeps a second active list for soft bodies (`active_soft_bodies`); a soft body's active index is its place there. Activation, deactivation and the activation listener work for both lists.
  - Broadphase pairs of an active rigid body with a soft body skip the active index rule (soft bodies are never body 1). The narrow phase wakes a sleeping soft body in such a pair and does nothing else with it.
- **The solver** (`SoftBodyMotionProperties::update`): per collision step, `num_iterations` sub steps, each: pressure (impulse `n R T / V * A * dt` per face), integration of velocities (gravity times gravity factor, the body force spread over the vertices, damping) and positions (and rod rotations), then every update group in order (volume, dihedral bend, edge, rod stretch shear, rod bend twist, LRA; XPBD with compliance over `dt_sub^2`), then the XPBD velocity update. Afterwards: vertex speeds are clamped, the body velocity becomes the vertex average, the body moves to the center of the vertex bounds, the predicted bounds are updated, the force is cleared and the sleep test runs.
  - The dihedral bend uses Jolt's approximate arc cosine both when building and when solving.
  - `AddForce` on the body applies to all vertices. Velocity setters and impulses have no effect on soft bodies, as in Jolt; drive vertices through `vertices_mut()`.
  - Sleeping: a soft body sleeps after `time_before_sleep` with every vertex below the threshold (Jolt compares the squared speed to `point_velocity_sleep_threshold`). Sleeping zeroes the body velocity, not the vertex velocities.
  - `PhysicsWorld::soft_body_custom_update(id, dt)` runs the same update immediately on the calling thread, also for a body that is not in the broadphase.
- **Step**: a `SoftBodies` phase after `SolvePositionConstraints` in every collision step, where Jolt runs its soft body jobs. It sorts the active soft bodies by id, updates them on rayon one body per task (on one thread on wasm32), then serially moves each body, recomputes its bounds, notifies the broadphase and puts sleeping ones to sleep. The update allocates nothing after warm-up. A world with only soft bodies awake still steps.
- **Collision seam**: the update marks where colliding shapes are gathered and their planes found; `Shape::collide_soft_body_vertices` (mesh and height field already implement it) is what the next ticket calls there.
- **Tests**:
  - Mirrored from Jolt's `SoftBodyTests`: bend constraint (all 6 shapes, 4 perturbations), apply force, LRA constraints (both types), Cosserat rods, pressure, shared settings save/restore (clone and binary round trip; the restored copy simulates bit for bit the same) and custom update.
  - Checked against a build of Jolt master:
    - `create_constraints` + `optimize` on a 6 x 6 cloth with dihedral bends and geodesic LRAs give the same edge, bend and LRA lists in the same order; `create_cube(6, 0.2)` gives the same edge and volume lists. On a 40 x 40 cloth the groups hold the same edges, but 159 of 9126 edges sit in another order where two geodesic distances tie exactly and the float sums round differently (Jolt's build uses FMA).
    - After 2 s: a 20 x 20 cloth pinned at its corners is within 0.1 mm of Jolt's body position and 0.7 mm at the center vertex; a pressurized polar sphere's volume agrees to 3e-6 and a vertex to 3e-5; Jolt's L shaped rod chain tip agrees to 3e-7.
  - Acceptance: the corner pinned cloth falls asleep with every edge stretched less than 20% (mean below 2%) and sags; a pressurized sphere keeps its volume within 0.5% for 3 s; a horizontal rod chain droops, keeps its segment lengths within 1% and comes to rest.
  - Grouping: on a 40 x 40 cloth, parallel groups share no vertex, hold at most 256, and the remaps are permutations. A sleeping soft body stays still and a rigid body entering its bounds wakes it.
  - Parallel: two cloths, a pressurized sphere, a cube and a rod chain among falling boxes give bit-identical states every frame for 120 frames on 1 and on 8 threads (the rigid body test still passes too).
  - `soft_body_step_time_by_thread_count` (ignored, run with `--release --ignored --nocapture`): 32 cloths of 900 vertices. On a 16 core machine: 3.9, 2.5, 1.5, 0.8 and 0.5 ms per step for 1, 2, 4, 8 and 16 threads.
- **Deviations from Jolt**:
  - Update groups of one body are solved one after another on one thread; Jolt spreads the groups of a big body over threads. The groups share no vertex, so the result is the same.
  - `MulRSqrtApproximate` is an exact division by the square root (Jolt's cross-platform deterministic form).
  - `restore_binary_state` returns `None` for cut off data or trailing bytes.
  - A custom update always sets the body position (refreshing its bounds), also when `update_position` is off.
- **Known gaps** (next ticket unless noted):
  - No collision with rigid bodies, `SoftBodyContactListener`, sensors, friction and restitution, vertex radius in use, two-way coupling, skinning (`SkinVertices`, skin and back stop constraints), soft body state save/restore, and the soft body shape for queries.
  - `SaveWithMaterials`/`sRestoreWithMaterials` wait for material serialization (state and serialization ticket).
  - No soft vs soft collision (as in Jolt).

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
