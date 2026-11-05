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
  - `constraints`: framework, parts and all constraint types.
  - `island`: union-find builder, large island splitter, sleeping.
  - `step`: the fixed phase pipeline.
  - `character`, `vehicle`, `softbody`, `skeleton`/`ragdoll`, `buoyancy`.
  - `state`: save and restore, determinism validation, binary serialization.
  - `debug`: a debug-draw trait.
- `tools/jolt-reference`: the C++ probes that print the Jolt values the tests pin, with a build script for a Jolt checkout (`JOLT_DIR`), the Jolt commit and flags used, and which test pins come from which probe.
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
  - Feature `cross-platform-deterministic`: results are bit identical between native x86_64 and wasm32. glam is built with `scalar-math`, so every target runs the same scalar vector code; glam's SIMD paths group sums differently (quaternion products, for example) and do not match its scalar path. Trigonometry, in `math::{sin, cos, tan, asin, acos, atan2}` and inside glam, uses `libm` instead of the platform library, and a clippy `disallowed-methods` list keeps `f32::sin` and the like out of non-test code. There is no FMA, because Rust never contracts and nothing calls `mul_add`. +, −, ×, ÷ and sqrt are correctly rounded on every target. Nothing needs to canonicalize −0, because all targets run the same operations and so produce the same zero signs (f32 `min`/`max` ties return the second operand on both targets). Hashes are fed fixed-width words, so `usize` width does not matter, and sort keys are unique. The test `tests/cross_platform_determinism.rs` builds `examples/golden_state.rs` for `wasm32-unknown-unknown`, runs it under Node and compares its per-frame hashes against the native run. The hashes cover 300 frames of every body, every soft body vertex and a virtual character, in a scene with box pyramids, linear cast bodies, a motorized hinge and slider, a joint chain, two soft bodies, a motorized ragdoll, a car, and a virtual and a rigid character. The test skips when Node or the target is missing. Without the feature it is ignored: the default build differs from wasm32 from the first frame (SSE2 versus scalar glam, and glibc versus libm). The feature makes the native step COST.
- **State**: save and restore covers bodies, contacts and constraints (rollback and hot reload), and shapes and settings have a binary format.
- **Object streams**: Jolt's reflection based `ObjectStream` files (text and binary) read and write all serializable settings types, byte compatible with Jolt; see "Implementation notes: object streams".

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
  - No `NotifyShapeChanged` (`set_shape` came with the characters ticket).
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
  - `scale_shape` is not ported.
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
  - `ContactConstraintManager::merge` concatenates the batch outputs in batch order: the copying, then the cache lookup inserts and the persisted marks, run in parallel per batch (see the leftover gaps notes). Capacity limits are checked during the narrow phase with atomic counters, each on its own cache line.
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
  - Contacts are collected per batch and merged in order instead of written into lock-free hash maps during the narrow phase; the merge fills the cache's lock-free lookups in parallel.
  - Islands are linked in a parallel pass over the merged constraints, not while the narrow phase adds them (constraint indices are only final after the merge).
  - Bodies hit by CCD are woken after all CCD contacts are resolved, not in batches of 64 while resolving. The bodies, velocities and callbacks are the same.
  - The contact validate callback passes the body with the higher or equal motion type first; the narrow phase breaks ties by lower id and a linear cast sweep passes the swept body first (Jolt's contract is the same).
- **Known gaps**:
  - No soft bodies in islands or CCD.
  - `MotionQuality::LinearCast` sweeps only translate; fast rotation can still tunnel, as in Jolt.

## Implementation notes: ECS module, capabilities, C API

What the ECS module ticket (R9.2–R9.4) built: `crates/luna-physics-module` (the static module `luna.physics`), the `physics.*` capabilities, `luna_physics_*` in `luna-capi`, and physics in the demo. The design is the section below; this records what it became.

- **Components** (POD, registered in `load`; names `luna-physics-module::<Type>`):
  - `RigidBody { shape, motion_type, motion_quality, layer, mass, friction, restitution, linear_damping, angular_damping, gravity_factor, sensor, allow_sleeping, allowed_dofs, group_filter, group_id, sub_group_id, num_velocity_steps_override, num_position_steps_override }`. `shape` is a `PhysicsShapes` handle; `motion_type` 0 static, 1 kinematic, 2 dynamic; `motion_quality` 0 discrete, 1 linear cast; `mass` 0 takes the mass from the shape (density 1000). `RigidBody::new(shape, MotionType)` fills Jolt's defaults (friction 0.2, damping 0.05).
  - `PhysicsBody { id }`: the `BodyId` bits, written by sync-in. `0` marks a `RigidBody` that could not get a body (unknown shape, a moving body in the non-moving layer, a bad constant, a full world); it is logged once and not retried until `PhysicsBody` is removed.
  - `Velocity { linear, angular }`, inserted with `PhysicsBody`. A `Velocity` already on the entity is the body's start velocity.
  - The body's pose is the entity's `Transform` (`luna-renderer`'s; scale is ignored by physics).
- **Resources**: `PhysicsShapes` (shapes by `u32` handle, `add`, `add_desc(ShapeDesc)` for box, sphere, capsule, cylinder; World data that survives disabling) and `Physics` (the `PhysicsWorld`, fixed step settings, the body → entity map, kinematic targets, step counters).
- **Layers**: by default two object layers, `LAYER_NON_MOVING` (0) and `LAYER_MOVING` (1), each its own broadphase layer; non-moving pairs never collide. A `PhysicsLayers` resource replaces them (see the leftover gaps notes). Room for 65,536 bodies.
- **Systems**:
  - `luna.physics.sync_in` (`PreUpdate`): removes bodies whose entity is gone, lost its `RigidBody`, or no longer carries the body's id (removing `PhysicsBody` rebuilds the body from the current `RigidBody`, the way to apply `RigidBody` edits); creates bodies for `RigidBody` + `Transform` entities without `PhysicsBody` in one `add_bodies_prepare`/`finalize` batch; then compares every body with its entity's `Transform` and `Velocity` in a `par_for_each` over row ranges (read-only terms, so no change ticks are stamped). Differences are applied in entity order: velocities with `set_linear_and_angular_velocity`, a moved kinematic body becomes a target that `move_kinematic` reaches in the next fixed step (it stops there), other moved bodies are placed with `set_position_and_rotation` and woken.
  - `luna.physics.step` (`Update`): adds `Time::delta_secs` to an accumulator and runs `floor(acc / fixed_dt)` fixed steps of `fixed_dt` (default 1/60 s) with `collision_steps` sub-steps (default 1), at most `max_steps_per_frame` (default 4; the rest of a long frame is dropped). Without a `Time` resource (headless Apps, the C API) every update runs one fixed step. Paused, nothing runs.
  - `luna.physics.sync_out` (`PostUpdate`): writes `Transform` translation/rotation and `Velocity` of the bodies awake now or after the previous sync-out (so a body that fell asleep gets its zero velocity once). Sleeping and static bodies are not touched, so their change ticks stay and the renderer does not upload them again. This is a serial loop over the awake bodies: the work per body is a few copies, and a parallel query would have stamped every row.
  - Anything that changes a body directly (`physics.apply_impulse`, `Physics::write_back`) copies the result back into the components, since sync-in treats the components as the truth.
- **Disable, enable, unload**: `unload` moves `Physics` into a `PhysicsSnapshot` resource; `load` takes it back, so a disable/enable or reload continues bit for bit (tested against an uninterrupted run). Components and `PhysicsShapes` stay in the World; entities despawned while disabled lose their bodies at the next sync-in. Since the state ticket the snapshot is bytes, not the live world (see the state notes).
- **`luna-physics` API added**: `PhysicsWorld::num_islands` and `num_contact_constraints` (of the last step that had awake bodies).
- **Capabilities** (`physics.*`, keywords and examples for `luna_search`; each describes itself through `luna_describe`, and links here):

  | Id | Effects | What |
  |---|---|---|
  | `physics.stats` | read_only | bodies, awake bodies, islands, contacts, last frame's step ms, fixed steps so far, paused |
  | `physics.raycast` | read_only | `{origin, direction, max_distance?}` → `{hit, entity, distance, point, normal}` |
  | `physics.shape_cast` | read_only | `{shape, position?, rotation?, direction}` → `{hit, entity, fraction, distance, point, normal, penetration_depth}` |
  | `physics.overlap` | read_only | `{point}` or `{shape, position?, rotation?}` → entities in id order |
  | `physics.get_body` | read_only | `{entity}` → the live body: pose, velocities, motion type and quality, layer, awake, sensor, mass, material, damping, gravity factor, DOFs, group, step overrides, bounds |
  | `physics.create_body` | mutating | `{shape: {kind, half_extents / radius / half_height}, motion_type?, motion_quality?, position?, rotation?, linear_velocity?, angular_velocity?, layer?, mass?, friction?, restitution?, gravity_factor?, sensor?}` → `{entity, shape}`; the body exists on return |
  | `physics.remove_body` | destructive | removes the body and despawns the entity |
  | `physics.set_gravity` | mutating | `{gravity: [x, y, z]}` |
  | `physics.set_settings` | mutating | reads (`{}`) or changes `fixed_dt`, `collision_steps`, `max_steps_per_frame`, solver iterations, Baumgarte, slop, speculative distance, restitution threshold and sleep settings; unknown keys and out-of-range values change nothing |
  | `physics.apply_impulse` | mutating | `{entity, impulse, point?}` on a dynamic body → its new velocity |
  | `physics.set_velocity` | mutating | `{entity, linear?, angular?}` |
  | `physics.pause` / `physics.step` | mutating | pause or resume; run `steps` fixed steps now (with sync-in before and sync-out after) |
  | `physics.save_state` / `physics.restore_state` | mutating | `{name?}` (slot, default `default`): save the simulation state, or roll back to it (see the state notes below) |

  `physics.debug_draw` came with the debug rendering ticket. `physics.settings` of the design is `physics.set_settings`, `physics.add_body` is `physics.create_body`.
- **C API** (`crates/luna-capi/src/physics.rs`, in `include/luna.h`): `luna_physics_add_module`, `luna_physics_create_body` (`LunaPhysicsBodyDesc`), `luna_physics_remove_body`, `luna_physics_raycast` (`LunaPhysicsRayHit`), `luna_physics_set_gravity`, `luna_physics_apply_impulse`, `luna_physics_stats` (`LunaPhysicsStats`), `luna_physics_shape_cast` (`LunaPhysicsShapeCast`, `LunaPhysicsShapeCastHit`), `luna_physics_get_body` (`LunaPhysicsBodyInfo`), and since the state ticket `luna_physics_save_state` / `luna_physics_restore_state`. They share `spawn_body`, `remove_body`, `apply_impulse`, `Physics::raycast` and `Physics::stats` with the capabilities. `luna-capi` now links the renderer through `luna-physics-module` (for `Transform`).
- **Demo**: the 25 spheres are dynamic bodies on a static 80 x 1 x 80 slab, next to a pyramid of 28 boxes; two heavy linear cast balls are thrown into its sides at the start. The demo system `luna_demo.draw_bodies` gives `RigidBody` entities without a mesh (bodies an agent drops with `physics.create_body`) a cube or sphere mesh scaled to the shape. On wasm32 the same code runs on one thread.
- **Tests**: `crates/luna-physics-module/tests/module.rs` (falling and resting, removal by despawn or component removal, rebuild, velocity and teleport input, kinematic targets, untouched sleeping bodies, exact continuation after disable/enable, fixed step accumulation and clamping, bad shape handles), `tests/caps.rs` (`check_capabilities` plus every capability, including island and contact counts), `crates/luna-capi/tests/physics.rs` and the C program `tests/c/smoke.c`, `crates/luna-demo/tests/demo.rs` (the scene's bodies, a box dropped through `physics.create_body` is drawn and lands), and `crates/luna-demo/scripts/mcp_smoke.py` over MCP.

## Implementation notes: characters

What the characters ticket (P15) built in the `character` module: `CharacterVirtual`, the rigid body `Character` and their shared `CharacterBase`. It follows Jolt master.

- **Shared base** (`CharacterBase`, `CharacterBaseSettings`): up axis, max slope angle (stored as its cosine; at or above 0.9999 every slope is walkable), supporting volume plane, shape, and the ground: `GroundState` (`OnGround`, `OnSteepGround`, `NotSupported`, `InAir`), body, sub shape, position, normal, velocity, material and user data. Both characters deref to it.
- **`CharacterVirtual`** is not a body and the world does not own it. Every operation takes `&mut PhysicsWorld` (queries reborrow it as `&`) plus a `CollideWith`:
  - `CollideWith` bundles the layer filters, body filter, shape filter and the other characters. `LayerFilters::Layer(layer)` builds the world's default filters inside each query, so the filters never borrow the world while it is mutated. `CollideWith::layer(layer)` is the usual value.
  - `update` is collide and slide: up to `max_collision_iterations` rounds of gathering contacts (`collide_shape` with the predictive distance plus padding, internal edge removal on request, sorted by body, character and sub shape id, hit reduction merging same-body hits within `hit_reduction_cos_max_angle` when `max_num_hits` is exceeded), dropping opposing penetrating contacts, turning contacts into planes (plus a vertical plane for steep slopes), solving the planes (time of impact order, plane pairs slide along their crease, velocity reversal and min time remaining stop it), and a sweep that checks the path, corrected for the padding against the hit face. First contacts are validated, reported and push dynamic bodies with impulses bounded by `max_strength * dt`; what the character stands on is pressed down with `mass * g`. The ground velocity follows kinematic platforms along the arc of their rotation.
  - `extended_update` adds `cancel_velocity_towards_steep_slopes`, `stick_to_floor` and `walk_stairs` (with `can_walk_stairs`, the forward test and the turn towards the most opposing contact). Also: `refresh_contacts`, `update_ground_velocity`, `set_shape` (refused when the new shape would penetrate more than the given depth), `check_collision`, `active_contacts`, `has_collided_with(_character)`, `character_virtual_settings`.
  - Contact tracking: `start_tracking_contact_changes` / `finish_tracking_contact_changes` nest, so a sequence of operations reports each contact once (added, then persisted at most once, removed at the outermost finish). The listener's view is a `BTreeMap`, so removal callbacks come in key order.
  - The inner body is a kinematic body that never sleeps, created with the character (optionally with a chosen id) and moved by every operation that moves the character. Setters that move the character (`set_position`, `set_rotation`, `set_shape_offset`) and `set_user_data` take the world for it; `destroy` removes it. Character queries ignore it.
- **`CharacterContactListener`** (`Send + Sync`, `&self`): all of Jolt's callbacks. `on_contact_solve` and `on_character_contact_solve` take the `CharacterContact` instead of its fields. Sensor contacts reach this listener only (one added callback, then the character passes through).
- **Character vs character**: `CharacterVsCharacterCollision` collides and casts a character against others and hands hits to a `CharacterCollector` with the other character. `CharacterVsCharacterCollisionSimple` holds `&CharacterVirtual`s and is passed per call through `CollideWith`, so the character being moved is borrowed mutably and the others immutably (Jolt keeps raw pointers on the character). A contact keeps the other character's id, padding, shape and pose; `CharacterId` is a global counter starting at 1.
- **`Character`** is a dynamic body (mass and inertia provided, translation only by default) created with the character and added with `add_to_physics_system`. `post_simulation` collides the shape (sensors and its own body excluded, back faces ignored) and picks the hit whose normal points up most; the supporting volume and the slope give the ground state. Velocity, impulse, position and layer setters forward to the world; `set_shape` refuses a shape that would penetrate more than the given depth.
- **World additions**: `PhysicsWorld::set_shape` (keeps the body origin, optionally takes the new mass and inertia, drops cached contacts, updates the broadphase, wakes on request) for the inner body and the rigid character. `RotatedTranslatedShape::transform_scale` became public for the padding correction.
- **Tests**:
  - Mirrored from Jolt: `CharacterVirtualTests`, all 11 (falling and jumping, moving on slope for 8 angles, stick to floor, walk stairs at 60 to 360 Hz, rotating platform, moving platform up, contact point limit, stair walk along wall, initially intersecting twice, character vs character), with the logging listener. Same scenarios, values and tolerances. Removing the padding, stair walking, platform following, hit reduction, steep slope planes, plane pairs, recovery speed or character collision each fails at least one of them.
  - Samples as scenarios: walking up stairs, sliding down a steep slope, a sideways moving platform, pushing a box (and no push without strength), pressing down on a floating raft, a conveyor belt, a sensor and a rejected wall through the listener, crouching under a ceiling, the inner body seen by ray casts, walking around a planet with a changing up axis, standing on a flying, tumbling space ship (velocity cancelled by `on_adjust_body_velocity`), smooth walking over a mesh with enhanced internal edge removal, and for `Character`: landing and walking without tipping, steep and unsupported contacts, shape and layer changes, and the character gathering sample (8 characters walking to the middle of a bumpy height field).
  - Checked against a build of Jolt master: walking up the 10 stairs at 60 Hz matches Jolt within 2 mm at every 10th step for 1.5 s. Pushing a 10 kg box at 2 m/s keeps the same 0.57 m separation and sideways drift; the push speed is 1.888 m/s against Jolt's 1.894 m/s (2 cm apart after 2 s).
- **Deviations from Jolt**:
  - Contacts and constraints are sorted with a stable sort, so ties may come out in another order than Jolt's quick sort.
  - Nothing borrows the world between calls: there is no `mSystem`, and the other characters come with each call.
- **Known gaps**:
  - Debug drawing came with the debug rendering ticket (`CharacterVirtual::draw`); `SaveState` / `RestoreState` with the state ticket.
  - The contact gathering uses `self.position` as base offset while moving (Jolt's moves with it); this only changes float rounding.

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
  - Update groups of one body are solved one after another on one thread; Jolt spreads the groups of a big body over threads. The groups share no vertex, so the result is the same. (Soft bodies II runs them in parallel.)
  - `MulRSqrtApproximate` is an exact division by the square root (Jolt's cross-platform deterministic form).
  - `restore_binary_state` returns `None` for cut off data or trailing bytes.
  - A custom update always sets the body position (refreshing its bounds), also when `update_position` is off.
- **Known gaps** (next ticket unless noted; soft bodies II closed the first):
  - No collision with rigid bodies, `SoftBodyContactListener`, sensors, friction and restitution, vertex radius in use, two-way coupling, skinning (`SkinVertices`, skin and back stop constraints), soft body state save/restore, and the soft body shape for queries.
  - `SaveWithMaterials`/`sRestoreWithMaterials` wait for material serialization (state and serialization ticket).
  - No soft vs soft collision (as in Jolt).

## Implementation notes: constraints

What the constraints ticket (P11, P12) built: the constraint framework, every constraint part, every two-body joint, and constraints in the step. It follows Jolt master. Everything lives in `constraints`.

- **Framework**:
  - `Constraint` is the solver interface (`setup_velocity_constraint`, `warm_start_velocity_constraint`, `solve_velocity_constraint`, `solve_position_constraint`, `reset_warm_start`, `notify_shape_changed`, constraint-to-body matrices) plus the shared state through `ConstraintBase`: enabled, priority, velocity and position step overrides, draw size, user data. `is_active` is enabled (a path constraint also needs a path). `dyn Constraint` downcasts to the joint types.
  - `TwoBodyConstraintSettings::create(body1, body2)` makes a joint from its settings. Every settings type has Jolt's fields and defaults, and every joint gives its settings back with `settings()` (in `LocalToBodyCom` space).
  - `ConstraintManager` stores boxed constraints in a dense list with generational `ConstraintId`s (removal swaps). `PhysicsWorld`: `add_constraint`, `create_constraint(settings, body1, body2)` (`BodyId::INVALID` is the world, `Body::fixed_to_world()`; `None` for missing or soft bodies), `remove_constraint`, `constraint(_mut)`, `constraint_as(_mut)::<T>`, `with_constraint::<T>(id, |c, b1, b2| ..)` for calls that read the bodies, `activate_constraint`.
  - While solving, a joint sees its bodies as `ConstraintBody`: dynamic bodies are writable, static and kinematic ones are read only (shared by every island).
  - `SpringSettings` (frequency and damping, stiffness and damping, mass normalized stiffness and damping) and `MotorSettings`/`MotorState` (off, velocity, position, position and velocity).
- **Parts** (`constraints::parts`): `AxisConstraintPart`, `AngleConstraintPart`, `PointConstraintPart`, `DualAxisConstraintPart`, `HingeRotationConstraintPart`, `RotationEulerConstraintPart`, `RotationQuatConstraintPart`, `SwingTwistConstraintPart` (cone and pyramid swing), `IndependentAxisConstraintPart`, `GearConstraintPart`, `RackAndPinionConstraintPart` and `SpringPart`. Soft parts take the spring settings for limits and motors as Jolt does; a 3x3 or 2x2 effective mass that cannot be inverted deactivates the part.
- **Joints**: `Point`, `Distance`, `Fixed` (auto detected anchor), `Hinge`, `Slider`, `Cone`, `SwingTwist`, `SixDof` (free, limited, fixed and spring axes, friction, every motor), `Path` (`PathConstraintPathHermite`, the six rotation types, friction and position/velocity motor), `Gear`, `RackAndPinion` and `Pulley`, each with its limits, limit springs, friction, motors and total lambda getters.
  - Gears and racks take copies of their hinges and slider (`set_constraints`). The bodies of those joints are read at setup; a body that the gear itself solves is read live in the position solve.
- **Step**:
  - A `DetermineActiveConstraints` phase after the step listeners keeps the constraints that are active, have a body awake and a dynamic body, and wakes their sleeping dynamic bodies so their contacts are found the same step.
  - Find collisions runs the velocity constraint setup in a `rayon::join` beside the broadphase tree rebuild and the first narrow phase round (in `par_chunks` of 256).
  - Build islands links the dynamic bodies of every constraint before the contacts. Islands are sorted by constraints plus contacts; an island takes the largest step override of its constraints and of the bodies of its contacts.
  - Per island the constraints are sorted by (priority, position in the dense list), warm started, and solved before the contacts in every velocity and position iteration. The large island splitter (128 items) assigns contacts first, then constraints, and solves each split's constraints before its contacts.
  - Constraints never reach a soft body, so the soft body islands and their phase are untouched.
- **Tests**:
  - Mirrored from Jolt: `DistanceConstraintTests`, `HingeConstraintTests`, all 14 `SliderConstraintTests`, `TestPhysicsConstraintUserData`, `SixDOFConstraintTests` (springs on every axis combination, damping only motor, locked rotation) and `PathConstraintTests` (Hermite closest point). The springs follow implicit Euler to 5e-6.
  - Checked against a build of Jolt master: 3 link chains of point, distance, hinge, fixed, cone and swing twist joints falling for 0.5 s and 1 s, and the gear scene of Jolt's sample (2 spheres hinged to the world, 100 and 400 teeth, gear 2 spun at 3 rad/s), give the same positions to 1e-4 and rotations to 1e-5 (in practice about 1e-6).
  - Acceptance, after Jolt's samples: 10 link chains of every joint type stay within 8 cm while swinging; a hinge pendulum keeps its length; cone and swing twist (cone and pyramid) limits hold within 2°; swing twist velocity and position motors reach their targets; gears turn at their tooth ratio and the gear position correction removes drift; a rack follows its pinion; a pulley keeps its rope length while the heavier side pulls the lighter up; unique priorities make the result independent of the add order; bodies teleported into the poses of Jolt's singularity sample are pulled back; a joint wakes the sleeping body it holds; path motors and every path rotation type.
  - Parallel: the busy scene gets a 150 link chain of mixed joints with mixed priorities per pyramid, which makes large split islands with constraints and contacts; it stays bit identical on 1 and 8 threads, and grows no buffer once settled.
  - `step_time_by_thread_count` without chains: 10.5, 5.8, 3.3, 2.3 and 2.0 ms on 1, 2, 4, 8 and 16 threads, the same as before constraints (10.3, 5.9, 3.3, 2.2, 2.1). With the chains (7812 awake bodies): 34.9, 19.6, 12.0, 8.9 and 8.2 ms.
- **Deviations from Jolt**:
  - Gears and racks read the other bodies of their hinges and slider as of the setup of the step, not live; with static frames (the usual case) this is the same.
  - Path constraints have no `settings()` round trip (Jolt does not implement it either), and `set_path` takes the two bodies.
  - Lambda clamps take the maximum and then the minimum like Jolt's `Clamp`, so limits with min > max (a pulling CCD contact) do not panic.
- **Known gaps**:
  - No `SetShape` on the world, so `notify_shape_changed` is only called by hand (`constraint_mut(id).notify_shape_changed(body, delta_com)`), as in Jolt's `ConstraintVsCOMChange` sample.
  - Constraints on soft bodies (none in Jolt either). Vehicle constraints came with the vehicles ticket.

## Implementation notes: state, serialization, buoyancy

What the determinism, state, serialization and buoyancy ticket (P13, P14) built. It follows Jolt master.

- **Streams** (`stream`): `StreamOut` and `StreamIn` are object-safe byte sinks and sources (little endian). `StreamValue` types write themselves and read back in place (`out.write(&v)`, `inp.read(&mut v)`): primitives, `bool`, arrays, `Vec`, `String`, `Vec3`/`Vec3A` (3 floats), `DVec3`, `Vec4`, `Quat`, `Mat3A`, `Mat4`, `BodyId`, `SubShapeId`, the constraint parts and the spring and motor types. `Vec<u8>` is a `StreamOut`; `StreamReader` reads a slice. A reader that runs out of data fails, keeps the value and keeps failing, so restores check `is_failed()` once. Lengths are read element by element, so corrupt data cannot allocate more than the stream holds.
- **State recording** (`state`):
  - `StateRecorder` is the in-memory stream (`data` / `from_data`, `rewind`, `clear`, `is_equal`). `StateRecorderState` is the bit set `GLOBAL | BODIES | CONTACTS | CONSTRAINTS` (`ALL`). `StateRecorderFilter` picks the bodies, constraints and contacts to save and the contacts to restore. `set_is_last_part(false)` restores a state in parts.
  - Validating mode keeps the first difference as a `StateMismatch` (offset, current bytes, recorded bytes) and restores the recorded value. A world restore saves the current state with the same flags and compares the bytes before restoring. Values read in place (characters, user data) are compared one by one.
  - `PhysicsWorld::save_state(recorder, state, filter)` / `restore_state(recorder, filter) -> bool` write the flags, then:
    - global: the previous step's delta time and gravity;
    - bodies: every body in the broadphase in slot order, with id, awake flag, center of mass position and rotation, velocities, accumulated force and torque, sleep test offset, spheres and timer, allow sleeping, and for soft bodies the vertices, rod rotations and bounds;
    - contacts and constraints, below.
  - Restoring a body recomputes its bounds, and the last part tells the broadphase. A body that was awake or asleep is put on or taken off the active list without touching its restored velocities and sleep timer and without activation callbacks. `save_body_state` / `restore_body_state` do one body. A recording that names a missing body or constraint, or is cut off, returns false.
  - **Contact cache**: the cache the next step reads. Body pairs come sorted by body ids, each with the relative transform the body pair skip compares against. Each pair's manifolds come sorted by sub shape ids, with the normal, the friction and angular friction impulses, and every point's local positions and normal impulse. The CCD contacts follow. A restore fills the write cache, and the last part turns it into the read cache. Sorting makes the bytes independent of insertion order, so a state restored in parts saves the same bytes as the original.
  - **Constraints**: `Constraint::save_state` / `restore_state` are provided methods that cover the enabled flag. Every joint writes Jolt's fields through the `constraint_state!` macro: the accumulated impulse of every part, motor states and targets, the normals kept from the last step (distance, cone, pulley), and for the path its friction, motor settings, target and current fraction.
  - **Characters**: `CharacterBase::save_state` covers the ground state, body, sub shape, position, normal and velocity; material and user data come back as defaults. `CharacterVirtual::save_state` adds position, rotation, velocity, the last time step, the hits-exceeded flag and the contacts that had a collision. `Character::save_state` is the base, since its body is in the world state. Save characters into the same recorder after the world.
  - Only simulation state is recorded. Settings, shapes and the set of bodies and constraints must be the same on restore.
- **Determinism and rollback**: save, step k frames, restore, step again gives bit-identical bodies, on 1 or 8 threads, with bodies falling asleep in between. The step does not depend on the order of the active list (contacts sort by key, islands are independent, CCD resolves by fraction and id) or on the order of the cache vectors.
- **Binary serialization** (`serialize`, `shape::serialize`, `scene`):
  - Every save takes a `StreamOut`, every restore a `StreamIn` and returns `Result<_, RestoreError>`.
  - Polymorphic objects are tagged:
    - shapes by their sub type, restored through a registry that user shapes join with `register_shape_serializer`;
    - materials, group filters, paths, vehicle controller settings and user constraint settings by a `type_name()`, with `register_material_type`, `register_group_filter_type`, `register_path_type`, `register_vehicle_controller_type` and `register_constraint_type`. `PhysicsMaterialSimple`, `GroupFilterTable`, `PathConstraintPathHermite` and the wheeled, motorcycle and tracked controller settings are registered by default.
  - **Shapes**: `save_binary_state`, `save_sub_shape_state` / `restore_sub_shape_state` and `save_material_state` / `restore_material_state` on `dyn Shape`. `save_shape_with_children` / `restore_shape_with_children` write each shared shape and material once, through `ShapeToIdMap` / `MaterialToIdMap` and the restore lists. Every built-in shape is covered. Compounds keep their trees as saved (static compound nodes as their half-float words, so a restored tree is byte for byte the same); mesh and height field write their packed buffers.
  - **Settings**: `BodyCreationSettings` and `SoftBodyCreationSettings` have `save_binary_state` / `restore_binary_state` and `save_with_children` / `restore_with_children`, which include the shape, materials, group filter and shared settings maps. `SoftBodySharedSettings::save_with_materials`. `AnyConstraintSettings` is an enum over the 12 joint settings and `User(Box<dyn UserConstraintSettings>)`, with `save_binary_state` / `restore_binary_state` and `from_constraint`.
  - **User constraints** (Jolt's own `TwoBodyConstraintSettings` subclasses with a factory entry): `UserConstraintSettings` is a `TwoBodyConstraintSettings` with `common` / `common_mut`, `clone_box`, a `sub_type` (default `User1`), `type_name` and `save_binary_state`. The format writes the sub type, the shared settings, the type name and the type's data; `register_constraint_type::<T>(restore)` reads it back. A user `Constraint` returns its settings from `user_settings`, which `from_constraint` (so `from_physics_world`) uses.
  - **Vehicles**: `VehicleConstraintSettings::save_binary_state` / `restore_binary_state` write the shared settings, up, forward, the pitch/roll limit, the anti-roll bars, every wheel with its kind (base, wheeled, tracked) and the controller settings by type name. The settings types (wheels, `LinearCurve`, engine, transmission, differentials, tracks, anti-roll bars, the three controllers) are `StreamValue`s with Jolt's fields. A vehicle is not a two body constraint, so scenes leave vehicles out, as Jolt's `PhysicsScene` does.
  - **`PhysicsScene`**: bodies, soft bodies and `ConnectedConstraint`s that name body indices or `FIXED_TO_WORLD`. Methods: `from_physics_world`, `create_bodies`, `fix_invalid_scales`, `save_binary_state` and `restore_from_binary_state`.
  - **Fixing scales** (Jolt's `Shape::ScaleShape` and `TransformShape`): `shape::transform_shape(shape, com_transform, out)` splits a shape into its leaves through compounds and the rotated translated, scaled and offset center of mass decorators, Gram-Schmidt decomposes each leaf's transform into a rotation and a scale (a mirror flips Z) and gives it the closest valid scale (`make_scale_valid`). `shape::scale_shape(shape, scale)` wraps the shape in a `ScaledShape` when the scale is valid (or returns it for a unit scale) and otherwise rebuilds the leaves as a static compound, which a single child turns into a rotated translated or plain shape. `fix_invalid_scales` replaces each body shape that is invalid at unit scale (and drops its kept `shape_settings`, which no longer describe it) and returns false when a rebuild fails.
- **Buoyancy**:
  - `Shape::submerged_volume(com_transform, scale, surface) -> SubmergedVolume { total_volume, submerged_volume, center_of_buoyancy }`:
    - convex shapes clip their scaled local bounds, Jolt's approximation;
    - the sphere computes the cap exactly;
    - the convex hull clips its real faces with `PolyhedronSubmergedVolumeCalculator`, which is public for user shapes;
    - the triangle has no volume;
    - decorated shapes forward with their transform and scale, and compounds add up their children;
    - mesh, height field and plane report 0. Jolt does not support them either (its overrides assert "Not supported" and leave the outputs untouched); reporting 0 is the defined form of the same answer.
  - `Body::submerged_volume`, `Body::apply_buoyancy_impulse` and `apply_buoyancy_impulse_with_volume` follow Jolt's formulas, including the quadratic linear drag, the angular drag and both clamps. `PhysicsWorld::apply_buoyancy_impulse` wakes the body, or restarts its sleep timer, when it applies an impulse.
- **ECS module**:
  - `physics.save_state` / `physics.restore_state` use named slots in `PhysicsSavedStates`, which is World data.
  - `luna_physics_module::save_state` / `restore_state` work on bytes. A restore writes every body's pose and velocity back into its entity.
  - The C functions are `luna_physics_save_state(app, LunaBuf*)` and `luna_physics_restore_state(app, data, len)`.
  - `PhysicsSnapshot`, the disabled-module state, holds bytes: every body's id, its creation settings (with children) and its exact inverse mass and inertia, then the world state. The module's own data (layers, the `RigidBody` each body was last made from, the body to entity map, step settings and counters) stays as it is, so live `RigidBody` edits are still detected after enabling. Rebuilding mass properties from settings would invert the inertia twice and lose bits. `load` recreates the bodies with their ids and restores the state, so the run continues bit for bit. `MotionProperties::set_inverse_mass` and `set_local_space_inverse_inertia` were added for this.
- **Tests**:
  - Mirrored from Jolt, all passing:
    - `PhysicsTests`: `TestSelectiveStateSaveAndRestore` (both modes) and `TestMultiPartRestoreState`.
    - `PhysicsDeterminismTests`: all three (discrete, linear cast and constrained grids), comparing 1 and 16 threads after every step for 5 s.
    - `SoftBodyTests`: `TestSoftBodySaveRestoreState`, without skinning (soft bodies II added it).
    - `ConvexHullShapeTests`: save/restore and the submerged volume.
    - `ShapeTests`: `TestSaveMeshShape` and `TestGetSubmergedVolume` (all 18 cases).
  - Further tests:
    - rollback of the busy scene (chains, CCD, sleeping) on 1 and 8 threads;
    - validating restores, which find nothing after a deterministic rerun and report a changed velocity;
    - every joint type with motors resuming bit for bit, and failing without the constraint state;
    - motor states and targets restored;
    - `CharacterVirtual` pushing a box resuming bit for bit, and a `Character` restoring its ground;
    - round trips of every shape, material, group filter, body and soft body settings, constraint settings (a registered user type included, an unregistered one rejected), vehicle settings of the three controllers (and a registered controller type) and scene;
    - `scale_shape` on a stretched sphere, a sheared rotated box and a mirrored compound gives the children, rotations, scales and centers of mass a Jolt build printed; `fix_invalid_scales` fixes a sheared body and keeps valid shapes;
    - a world built from a restored scene stepping bit-identically to the original;
    - floating boxes, spheres and tetrahedra at the draft their density gives;
    - the Boat sample righting itself.
  - Checked against a build of Jolt master:
    - submerged volumes and centers of buoyancy of 7 shapes on an oblique surface agree to about 1e-6;
    - a box tumbling in a current for 300 steps follows Jolt's trajectory to 6–7 digits.
- **Deviations from Jolt**:
  - The byte formats are not Jolt's, and they are tied to the build (`RVec3` and `ObjectLayer` follow the feature flags).
  - Validation compares the whole state bytes first, instead of each read.
  - The contact cache saves manifolds in sorted order, so after a restore a pair's manifolds sit in that order rather than insertion order. This changes only the order of callbacks.
  - `EmptyShape` also saves its center of mass. With-children saves always write shapes and group filters.
  - `from_physics_world` skips path constraints, as Jolt's `PathConstraint::GetConstraintSettings` returns no settings (it asserts "Not implemented"), and vehicles, which Jolt's scene leaves out too.
  - The buoyancy acceptance scenes give the bodies some linear damping. With Jolt's sample drag alone, light bodies keep bobbing for a long time.
- **Known gaps**:
  - Soft body skin state is not saved: there is no skinning yet. (Saved since soft bodies II.)
  - A restore checks headers and enum values, but not the inner indices of hulls, meshes and height fields. Corrupt data there can panic when first used.
  - Soft bodies get no buoyancy, since there is no soft body shape yet. (Soft bodies II matches Jolt: the soft body shape has no submerged volume.)

## Implementation notes: leftover gaps

What the leftover gaps ticket closed in the physics library and its module.

- **Contact cache merge**: each `ManifoldCache` buffer keeps its `Vec`s, and looks entries up through a lock-free `HandleIndex` per key type instead of a `HashMap`: a power of two number of `AtomicU32` bucket heads (two per entry) plus one chain link per handle. Indexing a handle swaps it into its bucket head, so `merge` indexes the body pairs and manifolds of every batch on all threads, and marks the old manifolds seen again in the same pass (an old manifold belongs to one body pair, which one batch handles). The chain order depends on the threads, so a lookup returns the highest matching handle: the same entry `HashMap`'s last insert gave. Growing the buckets re-indexes the entries already indexed; after warm-up nothing grows. `CachedBodyPair` now carries its key, as Jolt's does. The busy scene with chains (7812 awake bodies, about 12,000 constraints a step): the merge went from 1.9, 1.3, 1.1, 1.0, 1.0 ms to 1.3, 1.0, 0.8, 0.6, 0.7 ms on 1, 2, 4, 8, 16 threads; what is left is copying the batch outputs (720 byte constraints), which is bound by memory bandwidth. The step: 35.3, 19.9, 12.6, 8.9, 8.1 ms before, 35.3, 19.8, 12.2, 8.4, 7.9 ms after.
- **Leaf shapes**:
  - `Shape::collect_transformed_shapes(this, bounds, position_com, rotation, scale, id_creator, collector, filter)` reports the leaves whose bounds may overlap `bounds`, splitting compounds (a tree or list walk testing an oriented box against the scaled child bounds) and the three decorators, as Jolt does. `this` is the `ShapeRef` of the shape, which a leaf reports (a `&self` cannot give out its `Arc`).
  - `Shape::sub_shape_transformed_shape(this, id, ...)` gives the direct child an id leads to and the rest of the id; a leaf gives itself.
  - `TransformedShape::collect_transformed_shapes` and `sub_shape_transformed_shape` work in world space (the `RVec3` position is added on top, the body id is stamped). `NarrowPhaseQuery::collect_transformed_shapes` now reports leaves and takes a `ShapeFilter`, as Jolt's does.
  - `collide_shape_vs_shape_per_leaf::<L>` (Jolt's `CollideShapeVsShapePerLeaf`) collects the leaves of each shape against the other's bounds and collides every overlapping pair once into an `AnyHitCollector` or `ClosestHitCollector` (`SingleHitCollector`). The `SimCollideBodyVsBody` sensor test uses it now, with Jolt's 11 x 11 hits.
- **Half-float compound nodes**: `StaticCompoundShape` nodes hold their 4 child bounds as half floats (min rounded down, max rounded up; unused children get `HALF_FLT_MAX`) plus 4 child properties, 64 bytes as in Jolt. Tests pin the node size, the node bytes of 16 children and hits on children beyond the half-float range.
- **Tests**: `TestDeepestPenetrationAtFraction0` now runs as in Jolt through `NarrowPhaseQuery::cast_shape` on two compound bodies (a convex capsule cast against mesh triangles); the shape-level stand-in is gone. The other mesh cast case (the sphere vs a one triangle mesh) was mirrored already. A counting constraint checks the solver step rule: an island runs the most velocity and position steps any of its constraints and contact bodies asks for, the defaults count when one of them asks for 0, and a body's override counts only through its contacts.
- **`luna.physics`**:
  - Editing `RigidBody` of a live body changes that body at the next sync-in: shape (`PhysicsWorld::set_shape`, then the mass is recomputed), motion type, quality, layer, mass, friction, restitution, damping, gravity factor, sensor, allow sleeping, allowed DOFs, collision group and step overrides, and wakes it. The module keeps the `RigidBody` each body was made from and compares it in the parallel pass of sync-in. A body created static has no motion properties, so making it kinematic or dynamic rebuilds it (a new `BodyId`); an edit the body cannot take (a missing shape or filter, a static-only layer for a moving body, an out-of-range value) is logged and the body stays as it was.
  - `RigidBody` gains `allowed_dofs` (Jolt's bits, 63 all), `group_filter` (a handle into the `PhysicsGroupFilters` resource, `NO_GROUP_FILTER` none), `group_id`, `sub_group_id` and the two step overrides. `physics.create_body` accepts them, and `allow_sleeping`.
  - `PhysicsLayers` (World data) lists the object layers (`ObjectLayerDesc { broad_phase, static_only }`) and the pairs that collide; the world is built from it when the module loads without a snapshot (`Physics::with_layers`; invalid layers log a warning and fall back to the default two). `static_only` replaces the old rule that a moving body may not use layer 0.
  - `physics.shape_cast` / `luna_physics_shape_cast` sweep a primitive shape (deepest point on, so a start inside reports its penetration) and return the closest hit; `physics.get_body` / `luna_physics_get_body` read the live body (`body_info`).
- **Deviations from Jolt**: the contact cache is still filled after the narrow phase from batch outputs (in parallel), not by the narrow phase itself, so constraint order stays the batch order.

## Implementation notes: vehicles

What the vehicles ticket (P16) built: the vehicle constraint, its wheels, collision testers and the wheeled, motorcycle and tracked controllers. It follows Jolt master. Everything lives in the `vehicle` module.

- **`VehicleConstraint`** on one dynamic body, made from `VehicleConstraintSettings` (up, forward, max pitch/roll angle, wheels, anti-roll bars, controller settings; Jolt's defaults). It is a `Constraint` plus a step listener: `PhysicsWorld::add_vehicle_constraint(vehicle)` adds both and returns `(ConstraintId, listener)`.
  - The step (`VehicleStepListener`) runs before every collision step: gravity override, pre-step callback, steering (controller `pre_collide`), the collision test per wheel (every `num_steps_between_collision_test_active/inactive` steps, staggered per wheel like Jolt; in between, and always when the count is 0, the last contact is extrapolated on its plane), suspension length and contact frame, post-collide callback, anti-roll bar impulses, controller `post_collide` (engine, transmission, wheel rotation), post-step callback, and a sleep timer reset while the controller forbids sleep or a wheel still turns. The constraint stays active while its body or a contact body is awake.
  - Solve: per wheel an `AxisConstraintPart` spring for the suspension (stiffness and damping from `suspension_spring`, preload, optional force point, plus the anti-roll bar impulse), one for the hard limit when the suspension bottoms out, and longitudinal and lateral friction parts that the controller fills; an `AngleConstraintPart` keeps pitch/roll within the max angle against the world. Position solve corrects the bottomed out suspension and the pitch/roll limit.
  - `override_gravity` / `reset_gravity_override` (the body's gravity factor is 0 while overridden, the vehicle applies the override itself), `set_combine_friction` (per wheel, default geometric mean), `wheel_local_basis`, `wheel_local_transform`, `wheel_world_transform`, `world_up`, `local_forward/up`, `set_max_pitch_roll_angle`, `controller_as(_mut)::<T>`, `wheels(_mut)`, `anti_roll_bars(_mut)`, `settings()`.
- **Wheels**: `WheelSettings` (every Jolt field: position, suspension force point, direction, steering axis, wheel up/forward, min/max/preload length, spring, radius, width, `enable_suspension_force_point`), `WheelSettingsWv` (inertia, angular damping, max steer angle, longitudinal and lateral friction `LinearCurve`s, brake and hand brake torque) and `WheelSettingsTv` (track friction). `WheelSettingsKind` is the enum of the three. `Wheel` has Jolt's getters (contact body, sub shape, position, normal, point velocity, longitudinal/lateral directions, suspension length and lambdas, hard point, angular velocity, rotation and steer angle).
- **Collision testers** (`VehicleCollisionTester`): `VehicleCollisionTesterRay` (up, max slope), `VehicleCollisionTesterCastSphere` (radius, up, max slope) and `VehicleCollisionTesterCastCylinder` (convex radius fraction), each with `predict_contact_properties` for the steps between tests. `VehicleCollisionFilters` holds the object layer, whose default broad phase and object layer filters are built per query, plus optional replacement filters (body filter default: ignore the vehicle body). Sensors are skipped.
- **Controllers** (`VehicleControllerSettings::construct_controller`, `VehicleController`: `pre_collide`, `post_collide`, `solve_longitudinal_and_lateral_constraints`, `allow_sleep`, state):
  - `WheeledVehicleController`: `VehicleEngine` (max torque, normalized torque curve, min/max RPM, inertia, angular damping), `VehicleTransmission` (auto and manual, gear and reverse ratios, switch time, clutch release time, switch latency, shift up/down RPM, clutch strength), `VehicleDifferentialSettings` (left/right wheel as `Option<usize>`, ratio, left-right split, limited slip ratio, engine torque ratio) and the limited slip ratio between differentials. The engine and the driven wheels are solved together with implicit Euler (a Gaussian elimination with full pivoting, as in Jolt). Tire friction comes from the slip curves, scaled by `TireMaxImpulseCallback` (default: friction times suspension impulse).
  - `MotorcycleController` (derefs to the wheeled one): lean spring (constant, damping, integration coefficient and decay, smoothing), max lean angle, lean steering limit, wheel base.
  - `TrackedVehicleController`: engine, transmission, two `VehicleTrack`s (driven wheel, wheels, inertia, damping, brake torque, differential ratio), `set_driver_input(forward, left_ratio, right_ratio, brake)`.
- **Framework additions** (in `constraints`): a constraint may touch bodies besides its two (`Constraint::other_bodies`, solved through `*_with_others` methods that default to the two-body ones, reading and writing them through `OtherBodies`). Determining active constraints, waking and island building take them into account (the step links the vehicle body with every dynamic contact body). Such a constraint goes to the non-parallel split of a large island. `ConstraintManager::take`/`put_back` lend a constraint out (a placeholder keeps its slot) so the step listener gets `&mut PhysicsWorld`. The vehicle's `Constraint::save_state`/`restore_state` record the enabled flag, the controller state (inputs, engine RPM, gear and clutch timers, track speeds, motorcycle lean), per wheel the angular velocity, angle, contact, suspension length and part impulses, the pitch/roll impulse and the step counter, so `PhysicsWorld::save_state` covers vehicles.
- **Tests**:
  - Mirrored from Jolt: `WheeledVehicleTests` (drive, brake, sleep, reverse, turn right and left, hand brake; all 14 limited slip differential cases driving off a block) and `LinearCurveTest`.
  - Checked against a build of Jolt master without FMA (`USE_FMADD=OFF`, which also passes `-ffp-contract=off`; `CROSS_PLATFORM_DETERMINISTIC=ON` prints the same): Jolt's test car on the floor settles, accelerates for 4 s, brakes for 2 s and turns right for 2 s. Free fall agrees bit for bit, the landing to 1 ulp of a suspension lambda, positions to 5e-10 m at 1 s and 3e-5 m at 5 s; gear and RPM agree at every printed step. Braking with the rear wheels locked is chaotic: a 1e-7 m/s sideways start velocity moves the car by up to 8 cm by 9 s, and FMA and non-FMA Jolt builds end 1.4 to 1.7 cm apart; luna is 5 cm from the non-FMA build at 7 s and 3 cm at 9 s. Steps 60 (no roll, pitch or sideways drift), 300, 420 and 540 are pinned in a test.
  - The landing roll: luna's car picked up 2.5e-5 rad of roll and 1.2e-4 rad of pitch at landing (step 31, all four wheels at their max-up limit) that Jolt's builds do not. A per-step log of both found the cause: the position solve re-read the body transform for every wheel, so each wheel's max-up error was measured against the body already corrected by the wheels before it; Jolt reads the transform once before the wheel loop. luna now does the same.
  - Samples, each pinned to values the same Jolt build printed for the same scene: the car sample (cylinder tester, tenfold tire grip) rests at 0.8447 m, shifts 1 to 5 one gear at a time, drives 44.70 m/s at 55 s and reaches the 6000 RPM limit within a minute (its sideways drift is chaotic: a 1e-7 m/s sideways start velocity moves it between -27 and 5 m, so it is only bounded), brakes from 21.9 m/s in 19.77 m and falls asleep, turns right on a 7.04 m radius; the motorcycle stays upright, leans 0.426 rad into a right turn and keeps its up axis above 0.909; the tank turns on the spot at 3.14 rad/s with its tracks at -24.7 and 24.7 rad/s, then drives at 10.3 m/s; the six-DOF car drives and steers; 225 cars of the stress test (collision test every other step, none while asleep) drive in a walled arena without tipping over and fall asleep.
  - Features: ray, sphere and cylinder testers all land the car; a tester layer that does not collide with the floor finds nothing; a gravity override matches a world with that gravity to 1e-4 and resets on the next step; the pitch/roll limit holds a 2 rad/s roll at 30°; anti-roll bars cut body roll in a turn; callback order; zero combined friction spins the wheels in place; the car stays awake with the throttle down and sleeps once released; restoring the world state (`PhysicsWorld::save_state`/`restore_state`) replays a drive bit for bit, driver input included.
  - Parallel: the busy scene gets a car per pyramid that drives over a loose plank (a dynamic contact body), still bit identical on 1 and 8 threads; in the settled scene the car rests and no buffer grows. The state tests that save and restore the busy scene now include its cars.
- **Deviations from Jolt**:
  - The tire max impulse callback returns `(longitudinal, lateral)` instead of writing out parameters; a differential's or track's missing wheel is `None` instead of -1.
  - Controllers get the vehicle and the world as arguments instead of keeping a pointer to the constraint; the vehicle is lent out of the constraint list during its step.
- **Known gaps**:
  - Scenes leave vehicles out (as Jolt's do): they need their step listener when created. Their settings save and restore on their own (see the state notes).
  - Wheel contact callbacks are only `set_combine_friction` and the tire impulse callback, as in Jolt.

## Implementation notes: skeleton and ragdoll

What the skeleton and ragdoll ticket (P17) built. It follows Jolt master (the files are the same in v5.6.0).

- **`skeleton`**:
  - `Skeleton` holds `Joint`s (name, parent name, `parent_joint_index: Option<usize>`): `add_joint(name, parent)` (by index, records the parent name), `add_joint_named(name, parent_name)` then `calculate_parent_joint_indices`, `joint_index`, `are_joints_correctly_ordered`, binary save and restore.
  - `SkeletonPose::new(Arc<Skeleton>)` keeps local `joints` (`JointState`: rotation and translation), model space `joint_matrices` (`Affine3A`) and a root offset (`RVec3`, so matrices stay single precision). `calculate_joint_matrices`, `calculate_joint_states`, `calculate_local_space_joint_matrices`.
  - `SkeletalAnimation` (`animated_joints` of `Keyframe`s by joint name, `is_looping`, default true): `duration`, `scale_joints`, `sample` (binary search, Jolt's slerp, before the first key the first key, after the last the last, looping wraps with `%`; joints the pose's skeleton lacks are skipped), binary save and restore.
  - `SkeletonMapper`: `initialize(skeleton1, neutral1, skeleton2, neutral2, can_map)` (the first joint of skeleton 2 that `can_map` accepts, `default_can_map_joint` compares names; per mapped joint the longest chain of unmappable joints down to another mapped joint; the rest of skeleton 2 is unmapped), `lock_translations`, `lock_all_translations`, `map` (direct mappings, chains turned towards the next ragdoll joint, which also turns the chain's start, unmapped joints from their local pose, then locked translations), `map_reverse` (direct mappings only), `mapped_joint_idx`, `is_joint_translation_locked`.
- **`ragdoll`**:
  - `RagdollSettings { skeleton: Arc<Skeleton>, parts: Vec<RagdollPart { body, to_parent: Option<AnyConstraintSettings> }>, additional_constraints }`.
  - `stabilize` (the Strunk mass ratio and inertia rules; static parts start new chains; the principal moments come from the new `MassProperties::decompose_principal_moments_of_inertia`, Jolt's Jacobi eigen solver, largest moment first, right handed), `calculate_constraint_priorities(base)`, `disable_parent_child_collisions(Option<&[Affine3A]>, min_separation)` (a shared `GroupFilterTable`, sub group = joint index; with a pose, `collide_shape_vs_shape` with all edges, back faces and the separation as max separation distance, movable shape first).
  - The two lookup tables: `body_index_to_constraint_index` (`Option<usize>`) and `constraint_index_to_body_idx_pair`.
  - `save_binary_state` / `restore_binary_state`: the skeleton, each part's body settings with children (shared shapes, materials and group filters once) and constraint, the additional constraints. Restore rebuilds the tables and rejects body indices out of range and constraints on parts without an earlier parent.
  - `create_ragdoll(self: &Arc<Self>, group_id, user_data, world)` creates the bodies (not in the broadphase yet) and constraints; out of bodies it destroys what it made and returns `None`.
- **`Ragdoll`**: every call takes the world. `add_to_physics_system(world, activation)` adds the bodies as one batch and moves the constraints into the world; `remove_from_physics_system` takes them back. `constraint(world, i)` / `constraint_mut` reach a constraint wherever it lives, `constraint_id(i)` while added. `destroy(world)` removes and destroys the bodies (dropping a ragdoll leaves them, since it holds no world). Also `activate`, `is_active`, `set_group_id`, `set_pose` / `set_pose_matrices`, `get_pose` / `get_pose_matrices`, `reset_warm_start`, `drive_to_pose_using_kinematics` (`_matrices`), `drive_to_pose_using_motors`, `drive_to_pose_using_motors_with_velocity` (Jolt's previous-pose overload: position and velocity motors), `set_linear_and_angular_velocity`, `set_linear_velocity`, `add_linear_velocity`, `add_impulse`, `root_transform`, `world_space_bounds`, body and constraint counts and ids.
  - Ragdoll bodies and constraints are ordinary world bodies and constraints, so `save_state` / `restore_state` covers them (motor states and targets included).
- **Tests**:
  - Mirrored from Jolt: all 11 `RagdollTests` (stabilize with no joints, normal and static root, constraint priorities, disable parent child collisions, save/restore, out of bodies, life cycle, set/get pose, drive with kinematics, drive with motors in both modes), with the same scenes, tolerances and expected values. Jolt has no skeleton unit tests; the skeleton, pose, animation, mapper and eigen decomposition tests use worked examples.
  - Acceptance after the rig samples. The kinematic, soft keyframed, skeleton mapper and pile tests load Jolt's sample assets through the object stream port, as the samples do (`Human.tof`, a 23 joint human, prepared like `RagdollLoader::sLoad`: motion type, moving layer, stabilize, priorities, lookup tables; `walk`, `dead_pose1`-`4`, `skeleton_hd`, `neutral`, `neutral_hd`, `jog_hd`). The constraint type, binary rig and powered rig tests keep the samples' code-made 12 joint human (`RagdollLoader::sCreate`), with the asset's motors (20 Hz, damping 2, 1000 N m, 5 N m friction) where they drive motors and a procedural walk cycle:
    - create rig, and the load rig constraint types (fixed, point, hinge, slider, cone, swing twist): falls, stays together, comes to rest (point and cone joints, which leave the twist free, keep the body awake, in Jolt as well);
    - load/save binary rig: a restored ragdoll steps bit for bit like the original;
    - kinematic rig: follows the walk within 1e-4 through the wall and the bar at head height; soft keyframed rig (dynamic, kinematic drive, gravity cancelled, 10 m/s velocity cap): stays within 6 cm while only the wall boxes push its legs, is held back more than 10 cm while its head hits the bar, and catches up within 5 cm a sixth of a second after it;
    - powered rig: motors hold limbs against gravity (within 0.04 rad, 1.2 rad without), and follow the walk, closer with the velocity motors;
    - skeleton mapper: the 71 joint `skeleton_hd` with the `neutral` and `neutral_hd` poses maps every ragdoll joint by name, the detailed neutral pose maps back to the ragdoll's, and the motor driven ragdoll follows `jog_hd` with mapped joints on their bodies and extra joints keeping the jog's local transforms, with and without locked translations;
    - rig pile: 4 piles of 5 ragdolls in the dead poses are bit-identical on 1 and 8 threads every frame and settle without exploding or sinking; big world: piles at 0 and 1e3 m (and 1e5, 1e7 m with `double-precision`) settle the same way; ragdolls with motors roll back bit for bit on 1 and 8 threads.
  - Checked against a build of Jolt master (the code-made human, lifted 0.5 m and tipped 0.3 rad, falling on the 200 m floor): stabilized masses, inertias and priorities agree to 7 digits; after 0.5 s, just before landing, positions and rotations agree to 5e-6; after landing the arms flop chaotically (2 cm apart at rest, 4 cm with `double-precision`), the torso and legs rest within 3 mm, and both sleep by 3 s. The fixed-joint variant sinks 0.059785 m on landing and rests 0.020360 m deep in both engines.
- **Deviations from Jolt**:
  - No `inLockBodies` parameters: the world is borrowed instead.
  - `save_binary_state` always writes the shapes and group filters (Jolt can leave them out for the caller to restore).
  - The ragdoll does not destroy its bodies when dropped; call `destroy`.
  - `SkeletalAnimation::sample` skips joints the skeleton does not have (Jolt indexes with -1).
- **Known gaps**: no MCP capability, C API or ECS component for ragdolls (#51).

## Implementation notes: soft bodies II

What the soft bodies II ticket (P19) added: soft bodies colliding with rigid bodies, their contact listener, sensors, skinning, the soft body shape for queries, CCD against soft bodies and parallel groups within a body. It follows Jolt master.

- **Vertices**: `SoftBodyVertex` (in `soft_body`) holds the previous position, position, velocity and inverse mass plus the collision state of the step: the collision plane, the colliding shape index, whether it touched and its largest penetration (read through `collision_plane`, `colliding_shape_index`, `has_contact`, `largest_penetration`). The old `CollideSoftBodyVertex` is gone; `Shape::collide_soft_body_vertices` takes `&mut [SoftBodyVertex]`.
- **`collide_soft_body_vertices` for every shape**: sphere, box, capsule, tapered capsule, cylinder, tapered cylinder (through its scaled form), convex hull (planes, inside out when the scale flips), triangle, plane, mesh and height field. Scaled, rotated translated and offset center of mass shapes forward to their child as in Jolt; compounds (static and mutable) loop their children. A vertex keeps the deepest plane over all shapes; kinematic vertices are skipped.
- **Collision in the step**: the soft body phase now has three parts.
  1. On all threads, read only: each active soft body gathers its colliding shapes (`DetermineCollidingShapes`): a broadphase query with the predicted bounds (bounds grown by the step's velocity and gravity), the object layer, broadphase and pair filters and the collision group. Soft bodies are skipped (no soft vs soft, as in Jolt). Hits are sorted by body id, so the result does not depend on the broadphase layout. Each body's leaf shapes (`collect_transformed_shapes`, with the simulation shape filter) are kept relative to the soft body. Sensors go to a separate list; other bodies are validated by the `SoftBodyContactListener` (`on_soft_body_contact_validate`, which may reject, scale the inverse masses and inertia or turn the contact into a sensor contact) and get the combined friction and restitution of the world.
  2. On all threads: each body finds its collision planes, runs its iterations and, when a vertex touched something and a listener is set, calls `on_soft_body_contact_added` with a `SoftBodyManifold` (vertices, `has_contact`, `local_contact_point`, `contact_normal`, `contact_body_id`, sensor contacts). Sensors report only when a vertex is inside.
  3. Serially, in body id order: the velocity changes on dynamic rigid bodies are applied (clamped; a body that is moving and in the broadphase is woken), then the bodies move, get new bounds and sleep.
  - Collision constraints run after the other constraints in every iteration: a vertex below its plane (minus `vertex_radius`) is pushed onto it, then friction (Mueller's XPBD friction with Jolt's mass term) and restitution (only above `2 |g| dt_sub` approach speed) change its velocity. Against a dynamic body the impulse goes both ways through the body's mass and inertia at the start of the step.
  - The buffers of the phase (per body colliding shapes, leaves, sensors, hits) are kept in the world, so the step allocates nothing after warm-up.
- **Skinning**: `SoftBodyMotionProperties::skin_vertices(com_position, com_rotation, joint_matrices, hard_skin_all)` (and `PhysicsWorld::skin_soft_body_vertices(id, joints, hard_skin_all)`, which also refreshes the shape) skins the `Skinned` vertices with their inverse binds and weights, computes skin normals from the surrounding faces and keeps the previous skin for interpolation. Kinematic and hard skinned vertices (zero max distance) are placed directly; `hard_skin_all` places every skinned vertex and zeroes its velocity.
  - The skin constraint moves from the previous to the current skin over the iterations, enforces the back stop (a sphere of `back_stop_radius` behind the skin by `back_stop_distance`) and the max distance (times `skinned_max_distance_multiplier`). `set_enable_skin_constraints(false)` keeps only the kinematic vertices following.
  - Accessors: `skinned_vertex_transform`, `skinned_vertex_positions`, `skinned_vertex_previous_positions`, `skinned_vertex_normals`.
  - The skin state is part of the soft body state (save/restore), after the rods.
- **`SoftBodyShape`**: every soft body has one. It keeps the settings and a copy of the vertex positions, refreshed after every update, custom update, restore and world level skinning (in place when nobody else holds the `Arc`). The sub shape id of a hit is its face index (`face_index`, `sub_shape_id_bits`: enough bits for the faces).
  - `cast_ray` (back faces too when `faces_double_sided`), `collide_point` (ray parity, for closed bodies), `get_triangles`, the triangle walk used by convex shape collision and casts (convex vs soft body and back, with the sphere fast path), bounds and mass properties. It has no buoyancy (submerged volume 0, as in Jolt) and collides with nothing in `collide_soft_body_vertices`.
- **CCD**: soft bodies are never swept, and `ccd_index` is `None` for them. A linear cast rigid body hits a soft body face: the soft body listener validates the pair (with the soft body first; a sensor result rejects it), friction is 0 and restitution combined, and the impulse goes onto the face's three vertices as one point mass moving with their interpolated velocity. With a listener the vertices remember the contact for `on_soft_body_contact_added`.
- **Islands and sleeping**: as in Jolt, soft bodies are in no island. A rigid body in the broadphase pair wakes a sleeping soft body; a soft body wakes a rigid body by changing its velocity.
- **Parallel groups**: the parallel update groups of one body run on rayon when there are several (on one thread on wasm32); the last group runs after them. The groups are checked to share no vertex and no rod when the body is made (otherwise it solves them in order), which is what keeps the shared vertex access sound and the result the same on any thread count.
- **Tests**:
  - Mirrored from Jolt's `SoftBodyTests`: `TestLinearCastSphereVsSoftBody` (a linear cast sphere bounces off a soft body; a discrete one tunnels), `TestSkinnedConstraints` (hard skinning, hanging within the max distance, back stops, following the joint, zero multiplier, skin constraints off), `TestSoftBodySaveRestoreState` (now with skinning), `TestSoftBodyVsSensor` and `TestSoftBodyVsConvexHull` (a cube resting on a hull, the hull twice as big, scaled 2x and scaled inside out). `HeightFieldShapeTests:849` was mirrored already.
  - Shapes: every convex shape reports the closest surface as a plane (inside and outside), a hull box matches the box (scaled, inside out), flat shapes, decorators and compounds report their surface, and the deepest shape wins.
  - Queries: a ray hits a cloth on the face below it and follows it while it falls; back faces count only when double sided; points inside a closed soft body collide; a sphere collides with and sweeps onto a cloth; the shape hands out its faces.
  - Acceptance: a 3 x 3 m cloth drapes over a static sphere and over a box and falls asleep on top, no vertex ever inside them or the floor; a pressurized ball bounces on a mesh terrain, never below it, and settles keeping its volume; a skinned cape (Jolt's `SoftBodySkinnedConstraintTest`: 10 x 50 vertices, 11 animated joints) stays within 2 m of its skin and outside its back stops while the joints wave it; a moving soft cube wakes and pushes a light sleeping box, unless the listener makes the box immovable; friction slows a sliding cube; a vertex radius holds a cube that far above the floor; a cube dropped on every shape type (sphere, box, capsule, tapered capsule, cylinder, tapered cylinder, hull, compound, mesh, height field) never ends inside it.
  - Checked against a build of Jolt master:
    - a box dropped on a soft cube: after 30 steps cube, corner vertex and box agree to 1e-5 (volume to 1e-7); after 120 steps, when the box has slid off, to 1e-3;
    - a soft cube dropped with restitution 0 and 0.9: heights at landing, peak and rest agree to 1e-4. Restitution acts per vertex, so in both engines the cube as a whole rebounds less with 0.9;
    - the skinned cape agrees to 4e-5 after 40 steps (the whipping cloth amplifies rounding afterwards);
    - the cloth draped over the sphere and the box ends within 3 mm of Jolt's center vertex. With stiff edges and friction 0.2 both engines slide the cloth off the sphere and push a corner into the floor at the same step; the scene uses compliance 1e-4 and friction 1.
  - Parallel: the mixed scene of soft bodies I now has boxes landing on a cloth and on the cube and a linear cast sphere shot at the ball, and stays bit identical every frame on 1 and on 8 threads. Kept awake after settling, it steps without growing any buffer.
  - `soft_body_step_time_by_thread_count` (loaded 16 core machine): 32 cloths of 900 vertices take 3.8, 1.9, 1.0, 0.7 and 0.5 ms per step on 1, 2, 4, 8 and 16 threads; one cloth of 22500 vertices takes 3.3, 2.2, 1.7, 1.5 and 1.5 ms (its last, serial group and the per vertex work limit it).
- **Deviations from Jolt**:
  - The shape holds a copy of the positions, not the live vertices: positions changed through `vertices_mut()` reach queries at the next update.
  - Colliding bodies are sorted by id before use.
  - Rigid body velocity changes are applied serially after all soft bodies, in body id order.
- **Known gaps**: none in the ticket's scope. Soft body capabilities and the C interface came with #51 (see the advanced feature exposure notes).

## ECS integration (`luna.physics`)

- POD components:
  - `RigidBody`: shape handle, motion type, motion quality, mass, friction, restitution, layer, gravity factor, damping, allowed DOFs, sensor flag, collision group, step overrides;
  - `PhysicsBody`: the `BodyId` written by the module;
  - `Velocity`: linear and angular, read and written;
  - one entity per constraint (`PhysicsJoint`), character (`Character`, `CharacterInput`, `CharacterState`), vehicle (`Vehicle`, `VehicleInput`, `VehicleState` on the chassis), soft body (`SoftBody`), ragdoll (`Ragdoll` on the root, `RagdollPart` per body) and groom (`PhysicsHair`, module `luna.physics_hair`); despawning the entity removes the object.
- Shapes live in a `PhysicsShapes` resource and are referenced by a `u32` handle; collision group filters in `PhysicsGroupFilters`; the layers in `PhysicsLayers`, which `physics.layer.set` changes at runtime.
- Systems:
  - **sync-in** (`Stage::PreUpdate`): creates bodies for new `RigidBody` entities in batches, removes despawned ones and the objects of despawned entities, applies joint `enabled`, character and vehicle input, and turns kinematic `Transform` changes into `move_kinematic`;
  - **step** (`Stage::Update`, fixed timestep with an accumulator and collision sub-steps; characters and ragdoll drives update around each fixed step); the hair module's update runs after it;
  - **sync-out** (`Stage::PostUpdate`): writes `Transform` and `Velocity` of awake bodies, soft body poses and the character and vehicle state components.
- On disable, the module saves the world (bodies, soft bodies, constraints as values) into a `PhysicsSnapshot` resource. On enable, it restores the snapshot, so a disable/enable or reload continues the simulation exactly (rule 2 of `docs/design/modules.md`); see the advanced feature exposure notes.
- Capabilities:
  - read-only: `physics.stats`, `physics.raycast`, `physics.shape_cast`, `physics.overlap`, `physics.get_body`, `physics.layer.get`, and `get`/`list` of each group;
  - mutating: `physics.create_body`, `physics.remove_body`, `physics.apply_impulse`, `physics.set_velocity`, `physics.set_gravity`, `physics.set_settings`, `physics.pause`, `physics.step`, `physics.save_state`, `physics.restore_state`, `physics.layer.set`, `physics.group_filter.create`, `physics.debug_draw` (debug rendering ticket);
  - grouped: `physics.constraint.*`, `physics.character.*`, `physics.vehicle.*`, `physics.soft.*`, `physics.ragdoll.*`, `physics.hair.*`.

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

## Implementation notes: hair

What the hair ticket (P21) built: Jolt master's hair system, with the simulation as WGSL compute shaders on `luna-rhi`. It lives in a new crate, `crates/luna-physics-hair`, which depends on `luna-physics` and `luna-rhi`, so `luna-physics` stays GPU-free. The crate builds for wasm32. Feature `vulkan` enables the Vulkan backend.

- **`HairSettings`** has every Jolt field and default (360 iterations per second, max delta time 1/30, grid 32³, bounds padding 0.1, initial gravity -9.81 Y), and so does `Material` (gradients, LRA, damping, compliances, grid factors, global pose, skin global pose, gravity preload).
  - `init_render_and_simulation_strands` picks a fraction of the strands per material as guide strands and attaches each render vertex to up to 3 guide vertices.
  - `resample`, `init` (strand fractions, rod lengths, Bishop frames, rest rotations, gravity preload, simulation bounds, neutral density, scalp attach points), `prepare_for_scalp_skinning` and `skin_scalp_vertices`.
  - `save_binary_state` / `restore_binary_state` (little endian; `None` for cut off data or trailing bytes).
  - `init_compute(device)` uploads the settings once. Several hairs share them through an `Arc`.
- **`Hair`**: `new(settings, position, rotation, layer)`, `init(device)`, `update(dt, joint_to_hair, joint_matrices, world, shaders, device)`, `read_back_gpu_state(device)`, then `positions`, `rotations`, `velocities`, `angular_velocities`, `grid_velocity_and_density`, `render_positions` and `scalp_vertices`. It also has buffer getters for rendering straight from the GPU, external scalp and render position buffers, `set_scalp_to_head`, `on_teleported` and `destroy`.
- **`HairShaders::new(device)`** builds the 15 compute pipelines. They are created once per device and shared by every hair.
- **Update**: Jolt's dispatch sequence. Steps:
  - teleport or delta transform, skinning of the scalp and roots, global pose, collision planes;
  - per iteration: grid clear, accumulate and normalize, integrate, update roots, update strands, update velocity (fused with the next integrate);
  - render positions last.
  - Every dispatch runs in its own compute pass, followed by a compute-to-compute barrier on the buffers it wrote. Bind groups are cached per kernel and buffer set.
- **Collision**: the CPU gathers bodies whose bounds overlap the simulation bounds through the broadphase, using the hair's layer filters. It skips soft bodies and sensors. It collects leaf convex hulls through static and mutable compounds, scaled, rotated-translated and offset-center-of-mass shapes, and uploads their planes and velocities into buffers that grow on demand. Other shape types are ignored, as in Jolt.
- **WGSL port**: the shaders port Jolt's HLSL kernels one to one, sharing snippets (static data access, global pose, integrate, update velocity). To stay within WebGPU's 8 storage buffers per stage:
  - all static settings data (fixed flags, strand fractions, vertex counts, material indices, modeled positions, Bishop frames, rest rotations, lengths, neutral density) is packed into one `u32` buffer, with word offsets in the context uniform;
  - float3 arrays are packed `f32`;
  - quaternions are compressed to 9 bits per component as in Jolt;
  - a 256-byte dynamic uniform offset selects the per-iteration context;
  - the grid accumulates fixed point ×1024 with `atomic<i32>`.
  - A naga test validates every kernel and checks its binding count.
- **Tests** pass on wgpu (WebGPU limits) and Vulkan, both on an Intel Arc B580 and on lavapipe. Vulkan runs them with the Khronos validation layer, which reports no errors. Without an adapter, the tests print a skip message.
  - Mirrored from Jolt's `HairTests`: strand under gravity and teleport, settings binary round trip, global pose only, world transform influence, delta time clamp, grid mass and stability, collision with convex hulls (6 shape setups including buffer growth, sensors, spheres and disabled collision), render strands into an external buffer. Jolt's ObjectStream test has no counterpart.
  - Checked against Jolt master's CPU compute backend (the same HLSL), largest vertex distance after 1 s at 60 Hz:

    | Scenario | Distance |
    |---|---|
    | Falling strand | 8e-5 |
    | Strand on a hull floor | 4e-7 |
    | Curly strand, default material, on a moving and turning head | 2.4e-4 |
    | 3 strands coupled by the grid, after 1 frame | 4e-8 |
    | 3 strands coupled by the grid, after 1 s | 2.8e-3 |

    The grid's density force acts on fixed point rounding, so fused multiply-add differences grow.
  - Acceptance (Jolt's hair samples):
    - a kinematic compound of two plates sweeping through a rotated hanging strand pushes its tip ahead;
    - zig-zag and helix strands with and without gravity preload stay stable, stretch less than 5% without LRA, the preloaded strand sags less, and the mean sag matches Jolt to 2 mm;
    - 8 strands on a skinned scalp patch above an animated kinematic convex-hull head: the roots and scalp follow the scalp joint, no vertex enters the head, the hair touches it and sags, and the stretch stays below 5%.
- **Deviations from Jolt**:
  - Choosing the simulated subset uses a fixed-seed xorshift shuffle instead of mt19937 with `std::shuffle`, so another subset is picked when the fraction is below 1.
  - The closest scalp triangle is found by testing every triangle instead of walking an AABB tree.
  - Compound children are culled by their bounds, not by an oriented box test.
  - WGSL `round` rounds half to even.
- **Running state** (added with the ticket "Hair state and strand rendering"): `Hair::read_state_async(device, grid)` starts copying the simulation state back without waiting and returns a `HairStateRead`; its `poll` yields the state as bytes once every copy arrived (natively during `Device::poll`, on wasm32 in a browser task). The bytes hold the transforms (previous and current position and rotation, the teleport flag), then the positions and rotations, velocities and angular velocities, global pose transforms, render positions, the hair's own skinned scalp vertices (or none) and, with `grid`, the velocity and density grid (or none). The copy is queued after the work submitted so far, so updates made while it travels do not change it. `Hair::restore_state(device, bytes)` writes them into the buffers and sets the transforms, so the next updates continue exactly; it refuses cut off or trailing bytes and states of other settings. `Hair::set_read_back(bytes)` only sets what the accessors and `draw` return, for inspecting a running hair on every target. What every update rewrites before reading (previous positions, collision planes, skinning targets, the grid when the materials use it) needs no saving, but the grid is kept when it was read. Tested: a grid-coupled hair on a moving, turning head over a floor runs 30 frames, its state is read, the hair runs 30 more; a new hair restored from the read runs the same 30 frames and every position, rotation, velocity, angular velocity and render position is bit-identical (wgpu and Vulkan on the B580, and lavapipe).
- **Known gaps**:
  - No render-positions format converter. (`Hair::draw` came with the debug rendering ticket.)
  - Only convex hulls collide (as in Jolt).
  - `read_back_gpu_state` blocks, so it is native only. On wasm32 use `read_state_async` (what `luna.physics_hair` does).
  - Not ported: Jolt's LOD and wind (not in Jolt master's hair either).

## Implementation notes: object streams

What the ObjectStream ticket (#52) built: Jolt's reflection based object files, text (`.tof`, `TOS 1.00`) and binary (`.bof`, `BOS 1.00`), in `luna_physics::object_stream`. It follows Jolt master's attribute tables; older files such as the sample assets load too.

- **API**: `read_object::<T>(&[u8]) -> Result<T>` takes the stream's main object (the first one created); `write_object(&T, StreamType::Text | Binary) -> Result<Vec<u8>>`. Errors are `ObjectStreamError` with a message, never panics: truncated, corrupt and wrong-version input fails cleanly.
- **Reflection**: no proc macro. `OsClass` is a type's attribute table (Jolt's class name, then `(name, TypeDecl)` pairs, base class attributes first and flattened, as Jolt writes them), with `write_attributes` / `read_attributes` over a generic `Value` tree. The `os_class!` macro writes it from a field list (`"mAttr": field.path`, `as Codec` for a custom mapping, `[base]` for a base class, `new =` and `finish =` hooks); `os_enum!` maps enums to `uint32`. `OsField` covers the primitives (`uint8` to `uint64`, `int`, `float`, `double`, `bool`, `string`, `float3`, `vec3`, `dvec3`, `vec4`, `uvec4`, `quat`, `mat44`, `dmat44`, `float4`, `double3`), `Vec` (arrays), `[T; N]` (static arrays), nested instances and references. `Codec`s map Rust shapes that differ from Jolt's (colors, `Option<usize>` as `int` -1, `usize` arrays as `int`, `Mat3A` as `mat44`, object layers, spring aliases). A static registry of all declarations backs reading.
- **Covered types**: all 17 shape settings plus `CompoundShapeSettings::SubShapeSettings`, `IndexedTriangle`, `Plane`; `PhysicsMaterial`, `PhysicsMaterialSimple`; `GroupFilterTable`, `CollisionGroup`, `MassProperties`; `BodyCreationSettings` (all 30 attributes); `SoftBodySharedSettings` with its 11 element classes, `SoftBodyCreationSettings`; `PhysicsScene` with `ConnectedConstraint`; `ConstraintSettings`, `SpringSettings`, `MotorSettings`, all 12 two-body constraint settings, `PathConstraintPathHermite` with its points; `VehicleConstraintSettings`, `WheelSettingsWV` / `TV`, the wheeled, motorcycle and tracked controller settings, engine, transmission, differential, track and anti-roll bar settings, `LinearCurve`; `Skeleton`, `SkeletalAnimation` (joint states, keyframes, animated joints), `RagdollSettings` with parts and additional constraints; `HairSettings` with `SkinWeight`, `SkinPoint`, `SVertexInfluence`, `RVertex`, `SVertex`, `RStrand`, `SStrand`, `Gradient`, `Material` and `IndexedTriangleNoMaterial`, in luna-physics-hair (`register_object_stream_types()`; values `init` computes are not streamed, as in Jolt).
- **Identifiers and sharing**: the main object is 1; a referenced object gets the next identifier at its first reference and is written after the objects before it (breadth first), and so are class declarations. References (`Ref<T>`, declared `instance T`, data an identifier) resolve after the whole stream is read, through a cache keyed by identifier and target type, so objects shared in the file are one `Arc` in Rust (materials, group filters, shape settings, soft body shared settings, skeletons); reference cycles fail. Polymorphic references pick the Rust type by the referenced class name.
- **Reading** matches attributes by name and type; unknown attributes and classes are skipped, missing attributes keep their defaults. `vec3` and `dvec3` convert into each other, so single and double precision files load in both builds; writing uses the build's precision (positions as `dvec3` with `double-precision`). Floats are written as `%.9g`, doubles as `%.17g`, strings escaped and, in binary, as a string table, all as Jolt does, so luna's bytes equal Jolt's.
- **Shapes**: `BodyCreationSettings::shape_settings` holds the settings the shape was made from (Jolt's `mShape` next to `mShapePtr`). Reading fills it and writing prefers it, so hulls (input order, tolerance), meshes and height fields round-trip. Without it, the built shape is turned back into settings (convex shapes, hulls from their built points, plane, empty, decorated shapes, compounds sharing children by pointer). Mesh, height field and user shapes cannot be turned back and are written as no shape, byte for byte as Jolt writes a body made from a built shape; reading such a body fails ("Missing shape settings"), as creating it fails in Jolt. Rebuilding mesh settings from the built mesh is not done: it would lose the per-edge active flags. Reading creates each settings object's shape once, so bodies that share settings share the shape. The default material is written as a null reference.
- **Registry** (Jolt's `JPH_IMPLEMENT_SERIALIZABLE_*` plus factory registration): `register_class::<T>()` adds classes from other crates (`luna_physics::os_class!` and `os_enum!` write the tables), and `register_shape_settings`, `register_material`, `register_path`, `register_constraint` (user constraint settings, base `ConstraintSettings`) and `register_vehicle_controller` add classes that polymorphic references can hold. Built-in classes take precedence; registering twice changes nothing.
- **Tests**:
  - Mirrored from Jolt's `ObjectStreamTest`: the `TestSerializable` hierarchy (every primitive, arrays, static arrays, enums, nested instances, a base class and a second base, shared and null references) round trips through text and binary with the same assertions.
  - Checked against a build of Jolt master with `JPH_OBJECT_STREAM` (single and double precision): files it wrote for the test object, every shape settings type, a scene of every constraint and soft body settings, a scene of 15 bodies with all body attributes and a hinge, a ragdoll, the three vehicles and an animation. luna reads each in text and binary and writes it back byte for byte; files of the other precision read and write the build's own bytes. In the other direction, Jolt reads every file luna writes (those, plus `Human.tof` and the test object written by luna in both precisions) and writes back the same bytes.
  - The sample assets: `Human.tof` (23 parts, swing twist motors, shared group filter, a one child compound that becomes a rotated translated capsule), `Human/walk.tof` and the other 8 animations and skeletons load with the file's values; the rig samples load them (see the skeleton and ragdoll notes). `terrain1.bof` and `terrain2.bof` (5135 bodies, meshes, height fields, compounds) load and create their bodies in an ignored test that reads them from `LUNA_JOLT_ASSETS`, as they are too large to copy. Built hulls and compounds rebuild the same mass properties and bounds. Truncated and bit-flipped streams fail without panicking.
  - Jolt wrote a body made from a built mesh (no shape) and a hair settings file; luna reads them and writes both byte for byte. Kept settings round-trip a hull, a mesh and a height field. An integration test registers, from outside the crate, a shape settings type, a material, plain classes and a constraint settings type held by a scene.
  - The copied assets and reference files live in `crates/luna-physics/tests/assets/jolt/` (hair: `crates/luna-physics-hair/tests/assets/jolt/`) with Jolt's license notice.
- **Deviations from Jolt**:
  - A body without kept settings writes its built shape as settings where it can (Jolt writes none): hulls keep their built points and no hull tolerance, and compound child positions may differ in the last bit.
  - Group filters other than `GroupFilterTable` cannot be registered (`GroupFilter` has no `Any`).
- **Known gaps**:
  - `SoftBodySharedSettings` read from a stream are not optimized; call `optimize` as with Jolt.
  - Hermite paths do not stream their looping flag (neither does Jolt).

## Implementation notes: debug rendering

What the debug rendering ticket (P20) built: Jolt's debug renderer and every `Draw*` of the engine in `luna-physics::debug` (GPU-free), hair drawing in `luna-physics-hair`, and the glue that draws a running world into the renderer's debug draw overlay (see the overlay section in `renderer.md`).

- **`DebugRenderer`** (object safe, used as `&mut dyn DebugRenderer`): the backend implements `draw_line`, `draw_triangle` (with `CastShadow`), `draw_text_3d`, `create_triangle_batch` / `create_triangle_batch_indexed` (returning an opaque `Batch = Arc<dyn Any>`), `draw_geometry` (model matrix, world bounds for culling, LOD scale, color, `CullMode`, `CastShadow`, `DrawMode::{Solid, Wireframe}`) and `geometry_cache`. Provided on top, as in Jolt: `draw_wire_box` (axis aligned, oriented, transformed), `draw_marker`, `draw_arrow`, `draw_coordinate_system`, `draw_plane`, `draw_wire_triangle`, `draw_wire_polygon`, `draw_wire_sphere` / `draw_wire_unit_sphere`, `draw_box`, `draw_sphere`, `draw_unit_sphere`, `draw_capsule`, `draw_cylinder`, `draw_open_cone`, `draw_swing_cone_limits`, `draw_swing_pyramid_limits`, `draw_pie`, `draw_tapered_cylinder`, `create_triangle_batch_for_convex` / `create_triangle_geometry_for_convex` and `next_frame`. Colors are Jolt's `Color` (RGBA8, the named constants, `distinct`, `green_red_gradient`, 8-bit fixed point `*`).
  - `Geometry { lods, bounds }`: standard geometries (box, sphere, capsule parts, cone, cylinder) with Jolt's 4 LODs at distances 5, 10, 40 and far; `Geometry::lod(camera, world_bounds, lod_scale_sq)` picks one.
  - `DebugGeometryCache` (owned by the renderer): the standard geometries, swing cones, pyramids, pies and tapered cylinders keyed by their parameters, and shape geometry keyed by the shape's address (the entry holds the `ShapeRef`, so the address is not reused). Entries not used for a frame are dropped at `next_frame`, as Jolt keeps a current and a previous frame.
- **`DebugRendererSimple<R: SimpleRenderer>`**: for backends with lines, triangles and text only (triangles default to their outline). Batches are triangle lists; `draw_geometry` places and colors them, culls by the view planes (`set_view_planes`) and picks the LOD from `set_camera_pos`.
- **`DebugRendererRecorder<W: StreamOut>`** / **`DebugRendererPlayback`**: Jolt's binary stream (create batch, create indexed batch, create geometry, end frame; lines, triangles, texts and geometries per frame). `parse` reads a stream into frames, creating the batches on the target renderer; `draw_frame(i)` draws one again. A geometry is written once while the recorder holds it.
- **What draws**:
  - `PhysicsWorld::draw_bodies(&BodyDrawSettings, r, Option<&dyn BodyDrawFilter>)`: every Jolt `BodyManager::DrawSettings` flag: shape (solid or wireframe; `ShapeColor` instance, shape type, motion type, sleep, island or material), `GetSupport` function and direction, `GetSupportingFace`, bounding box, center of mass and world transforms, velocity, mass and inertia (equivalent box and text), sleep stats, and for soft bodies vertices, velocities, edge, bend, volume, skin, LRA and rod constraints, rod states and bend-twist constraints and predicted bounds (`SoftBodyConstraintColor` type, group or order). `draw_shape` draws one shape; convex shapes use the standard geometries, hulls, meshes, height fields and other shapes their `get_triangles` in a cached batch, decorators and compounds recurse.
  - `draw_constraints`, `draw_constraint_limits`, `draw_constraint_reference_frame` (and `draw_constraints_by_id`): every constraint type, including the path of a path constraint and vehicles (suspension, wheels, contact frames, the RPM meter and lean arrows; `set_rpm_meter` on the wheeled and tracked controllers).
  - `draw_contact_manifolds` (the contacts of the last step: points on both bodies, outline, normal and tangents) and `draw_broad_phase(r, bodies)` (the quad tree node bounds colored by depth, optionally the body bounds).
  - `CharacterVirtual::draw(&CharacterVirtualDrawSettings, r)` (shape colored by ground state, active contacts as constraint planes, supporting volume), `SkeletonPose::draw(&SkeletonPoseDrawSettings, r, offset)`, `Ragdoll::draw(world, &BodyDrawSettings, r, constraints, limits)` (its bodies and constraints only), and `Hair::draw(&HairDrawSettings, r)` in `luna-physics-hair` with every Jolt draw setting and all 7 `RenderStrandColor` modes, from the state read back from the GPU.
- **Drawing while things run** (the step-time debug drawing ticket): Jolt's `#ifdef JPH_DEBUG_RENDERER` toggles that draw inside the simulation and the geometry algorithms.
  - `StepDrawSettings` (`PhysicsWorld::set_step_draw_settings`, all off by default): `contact_point` (`ContactConstraintManager::sDrawContactPoint`: every narrow phase hit, red / green markers and the penetration axis), `supporting_faces` (`sDrawSupportingFaces`: both faces, face 2 clipped against face 1, the plane normal and the points that remain), `contact_point_reduction` (`sDrawContactPointReduction`: manifolds over 4 points, the axis of the first two points kept and the 4 kept), `contact_manifolds` (`sDrawContactManifolds`: each contact constraint as it is made, orange from the narrow phase, yellow from the contact cache) and `motion_quality_linear_cast` (`PhysicsSystem::sDrawMotionQualityLinearCast`: the swept shape at the start and end, and at the hit the shape, the shape plus slop, the normal and the velocities after the impact), plus three that are compile time switches or globals in Jolt: `internal_edge_removal` (`JPH_INTERNAL_EDGE_REMOVING_COLLECTOR_DEBUG`: for bodies with enhanced internal edge removal, accepted face contacts with a green outline and axis, then the other hits deepest first with their index and depth, outline, axis and closest feature vertices, red when voided and dropped, yellow when kept), `height_field_walk` (`JPH_DEBUG_HEIGHT_FIELD`: in the narrow phase and linear cast sweeps, the grid cells tested in green, the quarter blocks in yellow and every triangle visited in white, placed in the world rather than in shape space as Jolt does) and `submerged_volumes` (`Shape::sDrawSubmergedVolumes`: what `PhysicsWorld::apply_buoyancy_impulse` computes, the cut through the surface of polyhedra in green with white edges, the circle where a sphere cuts it, a red sphere at every shape's center of buoyancy, and the body's center of buoyancy as a white marker with `submerged / total` volume). The first three are drawn by `manifold_between_two_faces` / `prune_contact_points` through an optional `ManifoldDraw` (renderer, base offset, settings), for the narrow phase and for CCD manifolds.
  - The step is parallel, so nothing draws into a renderer during it: each narrow phase batch records into the `DebugDrawRecorder` (`DebugRendererSimple<DebugDrawList>`) of its `ContactBatch`, each CCD sweep into one of its own, and the lists are appended to the world's list in batch (and active body) order after the phase; the serial CCD resolve draws into the world's list directly. Code deep inside collision queries (the internal edge removing collector, the height field walk, the submerged volume of shapes) has no renderer passed in: around one query (a narrow phase pair, a CCD sweep, a buoyancy call) a thread local drawer is set up with the query's base offset, and what it records is appended to the batch's (or sweep's, or the world's) list after the query, so it lands in the same fixed order. Collectors and calculators check it once when made; a height field walk is wrapped in a drawing visitor only while it is on. What an update drew is kept until the next update starts, and what was drawn between updates (buoyancy applied before an update) until the end of the next one; `PhysicsWorld::draw_step(r)` draws it, `step_drawing()` returns the `DebugDrawList`. With all settings off no list is touched, so the step does the same work as before; drawing never changes a body, and the busy scene draws the same lists on 1 and on 8 threads.
  - `CharacterVirtual::set_trace_settings(CharacterVirtualTraceSettings)`: `constraints` (`sDrawConstraints`: in `update`, for the first collision iteration, every constraint's contact point, plane and surface normal, and per solver iteration, stacked 2.5 m apart along Z, the planes and the velocity before and after), `walk_stairs` (`sDrawWalkStairs`: every sweep of `walk_stairs`, with the shape where it lands), `stick_to_floor` (`sDrawStickToFloor`) and `supporting_volume` (`sDrawSupportingVolume`, at the start of `update`). The character records into its own list (allocated only while a trace is on), kept from the start of an `update` to the next; `draw_trace(r)` draws it.
  - The geometry algorithms (Jolt's compile time `JPH_GJK_DEBUG`, `JPH_EPA_CONVEX_BUILDER_DRAW`, `JPH_CONVEX_BUILDER_DEBUG`, `JPH_CONVEX_BUILDER_2D_DEBUG`) have drawing variants beside the plain calls, which stay as they were: `GjkClosestPoint::closest_points_drawn` and `EpaPenetrationDepth::penetration_depth_step_epa_drawn` draw into a `StateDrawer` (renderer plus an offset that moves right after every state, so repeated queries line up), `ConvexHullBuilder::initialize_drawn` and `ConvexHullBuilder2D::initialize_drawn` return the `DebugDrawList` of their steps (a flat 3D hull includes the 2D builder's). They draw what Jolt draws: the Minkowski difference, simplex, probe direction and support points (GJK); the hull triangles colored by the step that made them, the horizon, the support points and labels for the stages, at 10 times scale (EPA); faces colored by step with normals and conflict lists, the point being added with its index, the horizon and merged faces, at 10 times scale (hull builders).
  - Jolt's draw-time shape toggles became `BodyDrawSettings::draw_triangle_outlines` (`MeshShape` / `HeightFieldShape::sDrawTriangleOutlines`: active edges as green arrows, the others grey) and `draw_face_outlines` (`ConvexHullShape::sDrawFaceOutlines`).
- **Module** (`luna-physics-module/src/debug_draw.rs`): the `PhysicsDebugDraw` resource holds `PhysicsDebugSettings` (`enabled`, `bodies: BodyDrawSettings`, `constraints`, `constraint_limits`, `constraint_reference_frames`, `contacts`, `broad_phase`, `step: StepDrawSettings`, `characters`, `skeletons`, `character_traces: CharacterVirtualTraceSettings`, `depth_test`; on by default once enabled: wireframe shapes, constraints, limits) and the geometry cache. The system `luna.physics.debug_draw` (`PostUpdate`, after sync-out) draws into `luna_renderer::DebugDraw` through a `DebugRenderer` whose batches are overlay batches (released through `destroy_batch` when the cache drops them) and whose LODs follow the active camera; triangles and geometry drawn with `CastShadow::On` (body shapes, as in Jolt) cast overlay shadows and text stays on top of the scene, as in Jolt's sample renderer. It hands `step` to the world and `character_traces` to every virtual character (from their next update on) and draws what they drew. Disabled, it only drops its cache and turns step drawing and traces off, so it costs nothing; without a `DebugDraw` (no renderer) it does nothing.
  - `physics.debug_draw` (mutating): every boolean by name (`enabled`, `shapes`, `wireframe`, `bounding_boxes`, `velocity`, `mass_and_inertia`, `sleep_stats`, `support_function`, `supporting_face`, `triangle_outlines`, `face_outlines`, `mesh_triangle_groups`, the `soft_body_*` flags, `constraints`, `constraint_limits`, `constraint_reference_frames`, `contacts`, `broad_phase`, `step_contact_points`, `step_supporting_faces`, `step_contact_point_reduction`, `step_contact_manifolds`, `step_linear_cast`, `step_internal_edge_removal`, `step_height_field_walk`, `step_submerged_volumes`, `characters`, `skeletons`, `character_constraints`, `character_walk_stairs`, `character_stick_to_floor`, `character_supporting_volume`, `depth_test`, …) plus `shape_color` and `soft_body_constraint_color`; fields left out keep their value, unknown fields fail, and it returns the settings. C API: `luna_physics_set_debug_draw(app, json, len)` with the same object.
  - The demo smoke scripts (`mcp_smoke.py` native wgpu and Vulkan, `browser_smoke.py` Chrome WebGPU) turn it on, check `render.stats` reports overlay lines and batch draws and save a second screenshot (`*-debug-draw.png`).
- **Tests**: draw calls recorded through `DebugRendererSimple` and asserted by count and position: a box's 12 outward triangles at its transform and 36 wireframe lines; sphere LODs near and far; view plane culling; every shape color mode; bounds, transforms, velocity, mass and inertia, sleep stats; compound and decorated shapes; a mesh batch cached, played back and evicted; a 4 frame recorder round trip (and a cut off stream failing); every primitive helper; hinge, distance, point, swing twist (cone and pyramid) constraints and reference frames; cached limit geometry over frames; contacts at a resting box's corners; broadphase node and body bounds; a ragdoll drawing only itself; soft body vertices, edges, volumes and skin; a resting car's wheels and the RPM meter; character shape, contacts and supporting volume; a rotated skeleton chain; hair strands, grid and colors (CPU, plus one GPU test); mesh triangle and hull face outlines. Mesh triangle groups: 32 triangles in 8 leaves get the first 8 distinct colors, 4 triangles each, and turning it off uses the other cached batch. Step drawing: nothing recorded while off; per setting on a box resting on the floor (one hit's markers and axis, both faces and the 4 points kept, orange then cached yellow manifolds), an octagonal prism's 8 points reduced to 4, a linear cast box's sweep and hit; a sphere next to an internal mesh edge (the face contact green, the voided edge hit red with its index and both edge vertices, one contact constraint left); a box on a height field moved away from the origin (walked triangles, grid and quarter block boxes, all in the height field); buoyancy on a half submerged cube (a 4 m² cut, the shape's and the body's center of buoyancy, `4.000 / 8.000`, kept through the next update and gone after the one after) and a sphere (the circle of the cut, the cap's center of buoyancy); kept until the next update; on the busy scene with everything on, bodies bit-identical to drawing off and the same draw lists on 1 and on 8 threads; the same for bodies with and without internal edge removal and linear casts falling onto a height field into water a step listener applies buoyancy for, with the query drawing on. Character traces: none until on, supporting volume and solver planes in `update`, the sweep of `stick_to_floor`, the sweeps of a stair walk onto a 0.2 m step. Algorithms: drawn GJK, EPA and hull builds give the same results as the plain ones and draw their states (EPA's stage labels, GJK's closest points, hull steps right of the origin, 2D edges and normals). Module: nothing drawn until enabled, one batch draw per body reused across frames, batches released when turned off, extra lines for contacts, bounds and broadphase, step manifolds and character supporting volume traces drawn and turned off with the rest, mesh triangle groups and the query drawing toggles handed to the bodies and the world, bad settings rejected. C: settings set from C are what the capability reports.
- **Deviations from Jolt**:
  - Transforms are `Affine3A` (f32) where Jolt takes `RMat44`; positions are `RVec3`.
  - `draw_contact_manifolds` draws the contacts after the step from the cached manifolds and constraints; `StepDrawSettings::contact_manifolds` draws them during it, as Jolt does.
  - What Jolt draws during the step is recorded and drawn afterwards (`draw_step`), in batch order rather than as threads get to it; character traces likewise (`draw_trace`). The algorithm drawings are separate `*_drawn` calls instead of compile time switches.
  - Ragdolls and the broadphase have no `Draw` in Jolt; ours draw their bodies and constraints and the quad tree nodes.
  - The character's supporting volume is rotated with the character; hair strands get `Color::distinct` per strand and the grid loops use the x, y and z sizes in order.
  - Shadows of `CastShadow::On` overlay triangles fall on the lit scene only, not on other overlay items, and come from the first directional light; text is depth tested only when drawn with `DebugDraw::text_depth_tested`.
- **Known gaps**:
  - `BodyDrawSettings::draw_mesh_triangle_groups` (`MeshShape::sDrawTriangleGroups`): mesh triangles colored per leaf of the tree, one distinct color per leaf in walk order, as a batch cached apart from the other color modes.
  - Query drawing only runs inside the step and `apply_buoyancy_impulse`: `NarrowPhaseQuery`, virtual characters and `Body::submerged_volume` called directly draw nothing (`NarrowPhaseQuery` and the collide / cast visitors have no draw toggles in Jolt either).
  - The module draws the world, virtual characters (`characters`, on by default), ragdoll skeletons (`skeletons`, off by default; added with the advanced feature exposure ticket) and hair (`hair`, on by default, and `hair_grid`, off; added with the hair state ticket): while `hair` is on, `luna.physics_hair` reads each groom's whole state back asynchronously (`read_state_async`, with the grid when `hair_grid` is on) instead of only its render positions, puts it into the `Hair` with `set_read_back`, and the debug system draws its simulated rods and render strands (and grid density and velocity) with `Hair::draw`, a frame or more late, without a blocking read.
  - Overlay items are frame items the render system clears after each frame. `DebugDraw::cleared` counts the clears; the debug system skips a frame when nothing cleared the overlay since it last drew (no renderer, for example the module was disabled), so its items no longer pile up (tested: with nothing clearing, 10 more frames leave one frame of lines and batch draws; drawing resumes once something clears).

## Implementation notes: advanced feature exposure

What the ticket "Physics: MCP capabilities and C API for advanced features" (R6.1, R6.4, R7.1, R9.4) built: constraints, characters, vehicles, soft bodies, ragdolls and hair as ECS objects of `luna.physics` (hair: the new module `luna.physics_hair`), each with `physics.<group>.*` capabilities, `luna_physics_*` C functions and a demo scene, plus collision layers and group filters changed at runtime.

- **Every object is an entity.** Module data (`Physics::objects`) maps the entity to the live object (constraint ids, `CharacterVirtual`/`Character`, vehicle constraint and step listener, `Ragdoll`, soft body id). Despawning the entity removes the object at the next sync-in; removing a body first removes every constraint touching it, and then joints and vehicles that lost a body despawn too. Bodies the module creates for these objects (ragdoll parts, the rigid character's body, the virtual character's inner body, soft bodies) are in the body → entity map, so queries and `physics.get_body` report their entity, but they are not `RigidBody` entities.
- **POD components** (names `luna-physics-module::<Type>`):

  | Component | On | Fields |
  |---|---|---|
  | `PhysicsJoint` | constraint entity | `body1`, `body2` (entity bits, 0 = world), `kind` (index of `JOINT_TYPES`), `enabled` (edit to toggle) |
  | `Character` | character | `kind` (0 virtual, 1 rigid), `shape`, `layer` |
  | `CharacterInput` | character | `velocity` (desired, m/s), `jump` (m/s, used up when on ground) |
  | `CharacterState` | character | `ground_state` (0 on ground, 1 steep, 2 not supported, 3 in air), `ground_entity`, `ground_normal`, `ground_velocity`, `velocity`, `contacts` |
  | `Vehicle` / `VehicleInput` / `VehicleState` | chassis (a `RigidBody` entity) | `kind` (car, motorcycle, tank), `wheels`; `forward`, `right`, `brake`, `hand_brake`; `engine_rpm`, `gear`, `speed`, `wheels_in_contact` |
  | `SoftBody` | soft body | `preset`, `vertices`, `faces`, `pinned`; `Transform` follows the body |
  | `Ragdoll` / `RagdollPart` | root / each part | `parts`; `ragdoll` (root entity), `joint` (skeleton index), `shape` |
  | `PhysicsHair` | head (any entity) | `strands`, `segments`, `length`, `radius` |
- **Disable/enable and save/restore.** The byte `PhysicsSnapshot` now also stores soft bodies (a tag per body, then `SoftBodyCreationSettings::save_with_children`) and takes every constraint out of the world as a value in list order; restore re-adds them, remaps the ids in the module data (`Ragdoll::from_parts`), re-adds vehicle step listeners in creation order and re-applies vertex pins changed at runtime, then restores the world state. Characters stay live objects in the module data; `physics.save_state` appends their state to the world's. A test runs one of everything 30 frames, disables and re-enables the module, runs 30 more and compares every `Transform`, the cloth vertices and character states bit for bit with an uninterrupted run; another rewinds them with `physics.restore_state`. Hair keeps its running state too (see the hair module below).
- **Capabilities.** Capability ids may now have a group: `<area>.<group>.<name>` (`luna-app`'s check accepts two or three segments). Every new capability has a schema, examples run by `check_capabilities` against a fixture (`tests/caps.rs`: balls 0 and 1, hinge 2, character 3, car 4, human ragdoll 5 with parts 6–17, cloth 18; `tests/hair.rs`: a head 0) and links here.

  | Id | What |
  |---|---|
  | `physics.constraint.create` | `{type, body1?, body2, settings}`: all 12 types (`point`, `distance`, `fixed`, `hinge`, `slider`, `cone`, `swing_twist`, `six_dof`, `path`, `gear`, `rack_and_pinion`, `pulley`), Jolt's settings fields in JSON (world space by default; unknown keys are errors); `gear` and `rack_and_pinion` name the hinge/slider joint entities they couple |
  | `physics.constraint.remove` / `.set_enabled` / `.set_motor` / `.get` / `.list` | remove; turn on/off; motor state (`off`, `velocity`, `position`) and targets per axis; type, bodies, enabled, motor state and last step's lambdas |
  | `physics.character.create` / `.move` / `.get` / `.remove` | virtual (default) or rigid character with shape, mass, slope, step, stick-to-floor settings; per-frame `velocity` and `jump`; ground state, contacts, velocity |
  | `physics.vehicle.create` / `.drive` / `.get` / `.remove` | car, motorcycle or tank (Jolt's sample settings, overridable); driver input; rpm, gear, speed, wheel contacts and poses |
  | `physics.soft.create` / `.pin` / `.get` / `.remove` | cloth (pinned corners/edge), rope (Cosserat rods), pressurized sphere, cube, or explicit vertices and faces; pin/unpin vertices; counts, bounds, lowest point, volume, positions |
  | `physics.ragdoll.create` / `.set_pose` / `.activate` / `.get` / `.remove` | Jolt's 12-part human (swing twist joints, motors) or custom parts; pose by teleport, kinematics or motors from `turns` around joint points; wake; parts and drive mode |
  | `physics.layer.get` / `physics.layer.set` | the object layers and colliding pairs; replace them, or `enable`/`disable` one pair |
  | `physics.group_filter.create` | a `GroupFilterTable` with disabled sub group pairs → handle for `group_filter` |
  | `physics.hair.create` / `.get` / `.remove` (`luna.physics_hair`) | strands on a sphere around an entity or a new kinematic head; counts, simulated or why not, frames, bounds, lowest tip, positions |
- **Runtime layers.** `layers::set_layers` validates the new `PhysicsLayers` like `Physics::with_layers`, refuses (changing nothing) when a body would sit in a layer that no longer exists or no longer allows its motion type, then rebuilds the world through the snapshot round trip with the new layer tables, wakes the moving bodies (what held them may no longer collide) and stores the layers as the `PhysicsLayers` resource. `add_group_filter` registers a `GroupFilterTable` in `PhysicsGroupFilters`.
- **Hair module.** `luna.physics_hair` (`PhysicsHairModule`, depends on `luna.physics` and `luna.renderer`) builds a groom per `PhysicsHair` entity on the renderer's device: Fibonacci roots on the sphere above 20% below its equator, strands straight outward, all simulated, no global pose, full gravity, bend compliance 1e-4. Its `Update` system (after the physics step) moves the hair to the entity's `Transform`, runs `Hair::update` against the physics world (the default head is a kinematic convex hull body, which hair collides with), hands the renderer the render positions buffer as a `RenderStrands` draw (see the strands section of `renderer.md`) and keeps one asynchronous read back of the render positions in flight: each frame it polls the device without waiting, takes the read that arrived and starts the next. `physics.hair.get` touches no GPU memory; it reports the latest positions that arrived (a frame or more behind), so it never waits for the GPU on any backend (with the soft body mesh ticket; before, the Vulkan backend read at once, waiting for the GPU every frame).
  - **State** (added with the hair state ticket): disabling the module starts `read_state_async` of every groom and keeps the reads with the frame count in the World (`PhysicsHairSnapshot`); `physics.save_state` does the same under the state's name (`PhysicsHairSavedStates`, World data like `PhysicsSavedStates`). Enabling the module or `physics.restore_state` hands each groom of the same entity and `PhysicsHair` its saved state; the groom is not simulated until the bytes arrived (natively it waits for the GPU right away; on wasm32 the bytes arrive in a browser task, usually by the next frame), then `restore_state` and the next update continue it. Grooms saved by `physics.save_state` that no longer exist are restored when their entity has the same hair again; grooms not saved keep running. Tests (`tests/hair.rs`, GPU): 30 frames, disable, enable, 30 frames gives the same state bytes as 60 frames straight; 30 frames, save, 30 frames, restore, 30 frames gives the same bytes twice. `hair_state(world, entity)` (native) reads a groom's state bytes, blocking. `luna-rhi` gained `Backend::read_buffer_async` → `PendingRead` and `Backend::poll`: wgpu copies into a staging buffer and maps it (a browser task delivers it on wasm32, `poll` natively); Vulkan (since the soft body mesh ticket) submits the copy into a host-visible staging buffer and `poll` delivers it once the timeline semaphore passed the copy's submission (tested: `async_readback_does_not_wait_for_the_gpu`, nothing is delivered before a poll, on wgpu and Vulkan, B580 and lavapipe); the null backend reads at once. On the null backend or before the device exists the hair is not simulated and `physics.hair.get` says why.
- **C API** (`crates/luna-capi/src/physics_objects.rs`): settings go in as the JSON objects of the capabilities, per-frame data as structs and arrays.
  - `luna_physics_remove` (any physics object), `luna_physics_constraint_create` / `_set_enabled` / `_set_motor` / `_get` / `_list`.
  - `luna_physics_character_create` / `_move` / `_state` (`LunaPhysicsCharacterState`).
  - `luna_physics_vehicle_create` / `_drive` / `_state` (`LunaPhysicsVehicleState`).
  - `luna_physics_soft_create` / `_pin` / `_get` / `_vertices` (world space positions into a caller array).
  - `luna_physics_ragdoll_create` / `_set_pose` / `_activate` / `_get`.
  - `luna_physics_set_layers`, `luna_physics_get_layers`, `luna_physics_add_group_filter`.
  - `luna_physics_hair_add_module` (adds a 1 x 1 offscreen renderer on the first GPU when there is no renderer), `luna_physics_hair_create`, `luna_physics_hair_get`.
  - `luna_physics_save_state` / `luna_physics_restore_state` hold the hair (added with the soft body mesh ticket): the bytes are the world's length (u64), the world's bytes, then `save_hair_bytes`: the groom count (u32) and per groom its entity, `PhysicsHair`, frame count and state bytes, read back from the GPU and waited for (C calls are synchronous). Restoring hands them to the grooms exactly like `physics.restore_state` (`restore_hair_bytes`: the same entity and `PhysicsHair` continues, a groom that no longer exists does once its entity has the same hair again, others keep running); cut off or trailing hair bytes are `LUNA_ERR_INVALID`. Tested: hair on a still head runs 20 frames, is saved from C, runs 10 and is saved again (different bytes); restored from the first, it runs 10 frames and saves the same bytes as the second, at frame 30 (`tests/physics_objects.rs`); the C smoke test checks the restored hair continues from its saved frame count.
  - `LunaPhysicsBodyDesc` gained `layer` (plus one; 0 = default), `allowed_dofs` (0 = all), `group_filter` (handle plus one; 0 = none), `group_id`, `sub_group_id` and the two step overrides, so a zeroed desc keeps the old meaning.
- **Demo.** `luna_demo.draw_bodies` also draws ragdoll parts and characters from their shapes; shapes other than box, sphere, capsule and cylinder get a sphere (convex hulls) or box over their bounds. The new `luna_demo.draw_extras` (`PostUpdate`) keeps a pool of entities that draw vehicle wheels as flattened spheres, and hands the renderer every soft body as a dynamic mesh (`RenderDynamicMeshes`, keyed by the entity bits, see the dynamic mesh section of `renderer.md`): `soft::soft_body_mesh(world, entity, rope_radius)` gives its faces in world space with area weighted vertex normals, or for a body without faces (a rope, whose vertices are a chain in index order) a tube of 8 sides around its vertices, oriented by parallel transport. (Soft bodies drew as thin boxes along their edges, one entity per edge, and hair too, until the renderer drew dynamic meshes and strands.) Tested: a flat 4 x 4 cloth gives 16 vertices, 18 triangles and vertical unit normals; a rope of 4 segments a tube of 40 vertices 0.02 m around its vertices with radial normals and 64 triangles. `crates/luna-demo/scripts/advanced_scene.json` lists the capability calls of the advanced scene (a 5-link chain on a hinge, a walking character, a cloth, a rope, a pressurized soft sphere, a soft cube, a car driving in circles, a tipped human ragdoll, a head with 128 strands); `tests/demo.rs`, `mcp_smoke.py` and `browser_smoke.py` build it.
- **`luna-physics` API added**: `Character::from_body` (wrap an existing body after a rebuild) and `Ragdoll::from_parts`.
- **Tests**: `crates/luna-physics-module/tests/constraints.rs`, `characters.rs`, `vehicles.rs`, `soft_bodies.rs`, `ragdolls.rs`, `layers.rs`, `continuity.rs`, `hair.rs` (GPU; skipped without an adapter), `caps.rs`; `crates/luna-capi/tests/physics_objects.rs` and `tests/c/smoke.c`; `luna-rhi`'s `async_readback_after_submitted_work` conformance check on null, wgpu and Vulkan.
- **Known gaps**:
  - None left from this ticket (the C save of hair state and soft body meshes came with the soft body mesh ticket).
