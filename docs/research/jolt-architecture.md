# Research: Jolt Physics architecture and performance strategies

Question (issue #31): how Jolt Physics is architected and which performance strategies make it
fast, in enough depth to re-implement the same strategies in Rust on rayon (native) and
single-threaded wasm32.

Requirements in scope: R9.0–R9.4 (full Jolt feature set, Jolt-style architecture, ECS module,
native multithreading with the same code single-threaded on wasm32, MCP + C API), plus R2.3
(sequential system scheduler) and R3.3 (module state lives in the World or is serializable).

## Sources

| Source | Version | Short name |
|---|---|---|
| Jolt source, `Jolt/` directory | tag `v5.6.0` = commit `e77f175595e6` (2026-07-11), latest release tag | `J` = https://github.com/jrouwe/JoltPhysics/blob/v5.6.0/Jolt |
| `Docs/Architecture.md` | same tag | `D` = https://github.com/jrouwe/JoltPhysics/blob/v5.6.0/Docs/Architecture.md |
| GDC 2022 "Architecting Jolt Physics for Horizon Forbidden West", slides with speaker notes | PDF linked from the README | `G` = https://jrouwe.nl/architectingjolt/ArchitectingJoltPhysics_Rouwe_Jorrit_Notes.pdf |
| "Jolt Physics Multicore Scaling", J. Rouwé, updated 2023-03-10 | PDF linked from the README | `S` = https://jrouwe.nl/jolt/JoltPhysicsMulticoreScaling.pdf |
| rayon release notes | rayon-core 1.11.0 | https://github.com/rayon-rs/rayon/blob/main/RELEASES.md |
| glam source | 0.34.2 (the version luna-engine already uses) | `glam/src/...` in the crates.io package |

Citation format: `Physics/PhysicsSystem.cpp:176` means `J/Physics/PhysicsSystem.cpp#L176`;
`D:916` is a line of `Architecture.md`; `G#22` is slide 22 of the GDC notes PDF.

## Summary of findings

Ranked by how much each strategy contributes, per the author's own measurements and the code:

1. **Concurrency by construction, not by locks.** Bodies never know their contacts or
   constraints (`G#33`, `G#44`); islands are rebuilt from scratch each step with a lock-free
   union-find filled in during narrow phase (`Physics/IslandBuilder.cpp:99-156`), so the only
   serial part is two O(N) loops (`G#39`, 80% less serial time, `G#44`).
2. **Broadphase = a few 4-wide AABB quad trees, one per broadphase layer**, with SoA child bounds
   tested 4-at-a-time in SIMD (`Physics/Collision/BroadPhase/QuadTree.h:119-124`,
   `QuadTree.cpp:1492-1500`). Bodies moving only *widen* bounds lock-free; dirty subtrees are
   rebuilt in a background job that overlaps narrow phase, then swapped (`G#22`, `G#27-28`).
3. **Fine-grained work pulling**: every parallel job is "N workers each `fetch_add` a batch
   index" (batch sizes 16–256, `Physics/PhysicsSystem.h:316-334`), and the find-collisions job
   mixes broadphase and narrow phase through per-thread ring buffers and spawns helpers on demand
   (`Physics/PhysicsSystem.cpp:830-1026`).
4. **Temporal coherence**: body-pair cache skips narrow phase when the relative transform moved
   < 1 mm / 2° (`Physics/Constraints/ContactConstraintManager.cpp:1001-1050`); contact impulses
   are warm-started from the previous step (`:1265-1272`).
5. **Cheap narrow phase**: convex shapes are "shrunk + convex radius" so most contacts are found
   by GJK alone; EPA only runs for deep penetration (`Physics/Collision/Shape/ConvexShape.cpp:79-130`,
   `Geometry/EPAPenetrationDepth.h:104-133`). Manifolds are face-clipped and reduced to 4 points.
6. **Solver**: sequential impulses, 10 velocity + 2 position iterations by default, early-out when
   no impulse was applied, contact constraints templated on motion type to drop static math
   (`Physics/Constraints/ContactConstraintManager.h:433-498`). Large islands are graph-coloured
   into up to 31 parallel splits (`Physics/LargeIslandSplitter.h:20-34`).
7. **No per-step heap allocation**: a stack `TempAllocator`, fixed-size lock-free free lists and
   insertion-only lock-free hash maps sized at `Init` (`Core/TempAllocator.h:11-14`,
   `Core/FixedSizeFreeList.h:13-15`, `Core/LockFreeHashMap.h:68-71`).

Measured result: 4.9x on 8 cores, 5.7x with SMT on 16 threads; scaling stops around 16 cores
because the memory bus and the lock-free contact-cache operations dominate (`S`, pp. 1-2; `G#44`).

## 1. Body storage

- **`BodyID`** is a `u32`: 23-bit index (`cMaxBodyIndex = 0x7fffff`), 8-bit sequence number in
  bits 23..30, bit 31 reserved for the broadphase (`Physics/Body/BodyID.h:17-21,38`). The
  sequence number is bumped per slot on every add (`Physics/Body/BodyManager.h:320,365`), so IDs
  are reused only after 256 add/remove cycles (`D:147`).
- **`Body`** is 128 bytes (160 in double precision) and 16-byte aligned, enforced by
  `static_assert` (`Physics/Body/Body.h:473-474`). Field order is hot-first: position, rotation,
  world AABB (16-byte aligned), then shape ref, `MotionProperties*`, user data, collision group,
  friction, restitution, ID, `ObjectLayer`, broadphase layer, motion type, atomic flags
  (`Body.h:445-470`).
- **`MotionProperties` split**: static bodies carry none. Dynamic/kinematic bodies are allocated
  as `BodyWithMotionProperties` — `Body` followed by `MotionProperties` in one allocation
  (`Physics/Body/BodyManager.cpp:52-58,186-203`). `MotionProperties` is laid out by cache line:
  line 1 linear/angular velocity, inverse inertia diagonal + rotation; line 2 force, torque,
  inverse mass, damping, limits, `mIndexInActiveBodies`, `mIslandIndex`, motion quality;
  line 3 (cold) sleep-test spheres and timer (`Physics/Body/MotionProperties.h:289-325`).
- **`BodyManager`** owns `mBodies: Array<Body*>` reserved to `maxBodies` at `Init` so it never
  reallocates (`BodyManager.h:339-340`, `BodyManager.cpp:118-119`). Freed slots form an intrusive
  free list stored *in the pointer array*: low bit 1 marks "freed, rest is next index"
  (`BodyManager.h:346-355`, `BodyManager.cpp:241-249`).
- **Active body list**: one fixed `BodyID[maxBodies]` array per body type plus an atomic count
  (`BodyManager.h:371-374`). Add writes the ID first, then `fetch_add` with release so lock-free
  readers (find-collisions) only see valid IDs (`BodyManager.cpp:438-455`). Remove is
  swap-with-last, fixing the moved body's `mIndexInActiveBodies` (`:457-487`). The active index
  doubles as the island-builder index and as the pair-dedup tie-breaker (section 3).
- **`BodyInterface` locking vs no-lock**: `PhysicsSystem` holds two `BodyInterface`s that differ
  only in the `BodyLockInterface` they use (`Physics/PhysicsSystem.h:115-118,346-351`,
  `PhysicsSystem.cpp:102-103`). The no-lock variant returns no mutex
  (`Physics/Body/BodyLockInterface.h:57-70`). Locks come from a `MutexArray`: a fixed power-of-two
  number of cache-line-aligned `SharedMutex`es (default `2 * hardware_concurrency`, max 64),
  body index hashed to a mutex (`BodyManager.cpp:110-117`, `Core/MutexArray.h:44-56,86`).
  32 mutexes cut lock waits on PS5 from ~500 µs to ~10 µs per thread (`G#30`). Multi-body locks
  sort by mutex to avoid deadlock (`D:149`). During `Update` every body mutex is held
  (`BodyManager.cpp:688-694`, `PhysicsSystem.cpp:236`), so the step itself never locks per body.

## 2. Layers

- `ObjectLayer` is `u16` (or `u32` with `JPH_OBJECT_LAYER_BITS`)
  (`Physics/Collision/ObjectLayer.h:12-24`); `BroadPhaseLayer` is a `u8` newtype
  (`Physics/Collision/BroadPhase/BroadPhaseLayer.h:17-20,57`).
- `BroadPhaseLayerInterface` maps each object layer to exactly one broadphase layer (one tree
  each); `ObjectVsBroadPhaseLayerFilter` says which trees an object layer queries;
  `ObjectLayerPairFilter` says which object layers collide (`BroadPhaseLayer.h:60-90`,
  `ObjectLayer.h:49-57`, `D:603-620`). Recommended start: two broadphase layers, static and moving
  (`D:591`, `G#27`): the static tree is big but rarely dirty, the dynamic tree is small and fully
  rebuilt each step.
- Filter order: broadphase-layer filter → object-layer pair filter → group filter → body filter →
  shape filter → contact listener validate (`D:650-657`). Stock implementations are bit tables
  (`ObjectLayerPairFilterTable.h:42-75`, `ObjectVsBroadPhaseLayerFilterTable.h:35-46`) or
  group/mask bits (`ObjectLayerPairFilterMask.h:45-49`).
- Pair finding sorts the active-body batch by object layer and, per run of equal layers, queries
  only the trees the filter allows (`BroadPhaseQuadTree.cpp:563-600`).

## 3. Broadphase (`BroadPhaseQuadTree` over `QuadTree`)

- **Node layout** (128 bytes, one cache line pair): `atomic<float> mBoundsMinX[4] .. MaxZ[4]`
  (SoA per axis), `AtomicNodeID mChildNodeID[4]`, parent index, changed flag, padding
  (`QuadTree.h:97-139,152`; `G#21`). A child ID is either a node index (bit 31 set) or a `BodyID`
  (`QuadTree.h:40-61`). Empty slots hold inside-out bounds (`±1e30`) so no query ever enters them
  (`QuadTree.cpp:123`, `G#21`). All trees share one `FixedSizeFreeList<Node>` allocator
  (`BroadPhaseQuadTree.h:74-82`).
- **SIMD test**: traversal loads the six `float[4]` arrays as `Vec4`, `AABox4VsBox` does three
  `sGreater`/`sOr` per axis and returns a `UVec4` mask; `sSort4True` compacts hit children to the
  front and they are stored to the explicit stack in one `StoreInt4`
  (`Geometry/AABox4.h:13-31`, `QuadTree.cpp:1492-1520`, `QuadTree.cpp:1038-1051`). Stack is a
  local 128-entry array that falls back to heap with a warning (`QuadTree.h:142`, `.cpp:1024-1030`).
- **Tracking**: per BodyID, `{broadphase layer, object layer, node index + child slot}` atomics
  (`QuadTree.h:155-167`) give O(1) access to a body's leaf (`G#22`).
- **Move**: `NotifyBodiesAABBChanged` widens the child bounds with `AtomicMin/AtomicMax`, marks
  the node changed and walks parents, stopping when bounds no longer grow
  (`QuadTree.cpp:108-117,684-724`). In-flight queries never miss a hit because bounds only grow
  (`G#22`). `FindCollidingPairs` re-checks the true body AABB because tree bounds may be stale
  (`QuadTree.cpp:1478`).
- **Add in batches**: `AddBodiesPrepare` builds a complete subtree for the batch off-thread
  (`QuadTree.cpp:815-835`) using a cheap split: bounding box of centers, split the longest axis at
  the midpoint, recurse twice to get 4 groups (`sPartition`, `QuadTree.cpp:421-500`; `G#23`).
  `AddBodiesFinalize` inserts the whole subtree at the root in O(1): CAS into an empty root child
  (`TryInsertLeaf`, `:726-763`), else CAS a new root whose child 0 is the old root with infinite
  bounds (`TryCreateNewRoot`, `:765-812`; `G#24-25`). Bounds are published max-first then min,
  `MinX` last, so readers see either a valid box or an empty one (`QuadTree.cpp:59-79`). Adding
  bodies one at a time degenerates the tree into a list (`G#25`). Remove invalidates min first,
  then frees the slot (`QuadTree.cpp:81-92,901-935`; `G#26`, ~0.5 µs on PS4).
- **Rebuild (double-buffered trees)**: `UpdatePrepare` collects leaves, treating any *unchanged*
  node as a single leaf, builds a new tree, and marks the top 5 levels (≤1024 nodes) "changed" so
  they are always rebuilt (`QuadTree.cpp:274-394`; `G#27`). Each tree has two roots;
  `UpdateFinalize` flips `mRootNodeIndex` (`QuadTree.h:338-341`, `.cpp:396-419`). Old nodes go to
  a free batch released at the start of the next `Update` (`FrameSync`), after taking the old
  generation's query lock exclusively so long-running background queries finish first
  (`BroadPhaseQuadTree.cpp:58-70`, `BroadPhaseQuadTree.h:97-102`; `G#28-29`). Per step only one
  dirty tree is rebuilt, round-robin (`BroadPhaseQuadTree.cpp:106-134`).
- **`OptimizeBroadPhase`** does a full rebuild of every tree (`inFullRebuild = true`), meant after
  a bulk load (`BroadPhaseQuadTree.cpp:72-98`, `PhysicsSystem.cpp:110`).
- **Pair finding**: each active body queries its expanded AABB (speculative contact distance)
  against allowed trees (`QuadTree.cpp:1431-1532`). Each pair is reported once:
  `sFindCollidingPairsCanCollide` keeps A–B only if `A.activeIndex < B.activeIndex` (inactive =
  `0xffffffff`, so active-vs-sleeping/static always passes) (`Physics/Body/Body.inl:30-70`).
- A brute-force broadphase exists as a test oracle (`BroadPhase/BroadPhaseBruteForce.cpp`).

## 4. Narrow phase

- **Dispatch**: `CollisionDispatch` holds two `[NumSubShapeTypes][NumSubShapeTypes]` function
  tables, `sCollideShape` and `sCastShape` (`Physics/Collision/CollisionDispatch.h:33-94`); shapes
  register their pairs, e.g. all convex pairs → `sCollideConvexVsConvex`
  (`ConvexShape.cpp:556-562`), convex vs mesh plus a reversed adapter for mesh vs convex
  (`Shape/MeshShape.cpp:1286-1298`). Compound/decorated shapes recurse into children.
- **Convex radius**: convex shapes expose support functions with or without the convex radius
  (`ESupportMode`); a shape is "shrunk by the radius, then inflated" into a rounded shape
  (`D:309-313`, default radius 0.05 m, `Physics/PhysicsSettings.h:16`).
- **GJK → EPA**: `sCollideConvexVsConvex` runs GJK closest points on the *shrunk* shapes with
  max distance = radius A + radius B (+ max separation). If they are within that distance the
  answer is exact after offsetting the points by the radii (`EPAPenetrationDepth.h:104-133`);
  only if the shrunk cores overlap ("Indeterminate") does it rerun EPA on the full shapes
  (`ConvexShape.cpp:79-130`). GJK follows van den Bergen (`Geometry/GJKClosestPoint.h:1-2`);
  EPA builds an incremental convex hull, capped at 128 points / 256 triangles
  (`EPAPenetrationDepth.h:16-41`, `Geometry/EPAConvexHullBuilder.h:36-37`). Shape casts use GJK
  ray casting (conservative advancement) (`GJKClosestPoint.h:506-689`, `EPAPenetrationDepth.h:524`).
- **Manifold**: after the closest points, both shapes return their supporting face along the
  penetration axis (`ConvexShape.cpp:155-158`); `ManifoldBetweenTwoFaces` clips face 2 against face
  1 (poly-vs-poly or poly-vs-edge) and keeps points within speculative distance + manifold
  tolerance (`Physics/Collision/ManifoldBetweenTwoFaces.cpp:137-269`).
- **Reduction**: per body pair, hits whose normals are within 5° are merged into one manifold
  (max 32 manifolds per pair, `PhysicsSystem.cpp:1126-1222`); `PruneContactPoints` keeps 4
  points maximizing (distance to COM × depth) and area (`ManifoldBetweenTwoFaces.cpp:16-135`,
  applied at `PhysicsSystem.cpp:1238`).
- **Active edges**: meshes/height fields precompute per-triangle edge flags at build time
  (edge active if convex and angle > 5°, `Shape/MeshShape.h:63`,
  `Physics/Collision/ActiveEdges.h:11-42`); a hit on an inactive edge gets the face normal,
  removing ghost collisions (`D:679-699`). `InternalEdgeRemovingCollector` does a runtime pass
  when `mEnhancedInternalEdgeRemoval` is set (`InternalEdgeRemovingCollector.h:24-140`).
- **Collectors**: queries report through a virtual `CollisionCollector<Result, Traits>` with an
  early-out fraction that prunes later work (`CollisionCollector.h:43-103`); stock collectors are
  all-hit, closest-hit, closest-per-body and any-hit (`CollisionCollectorImpl.h:14,51,94,179`).
- **Body pair setup**: body 1 is the higher motion type (else lower ID) so collision runs in the
  moving body's space (`PhysicsSystem.cpp:1074-1077`); shapes are collided relative to body 1's
  COM (double-precision friendly) (`:1109-1112`).

## 5. Contacts (`ContactConstraintManager`)

- **Double-buffered cache**: `ManifoldCache mCache[2]`, read = last step, write = this step
  (`ContactConstraintManager.h:427-430`; `D:963`). Each cache is two insertion-only
  `LockFreeHashMap`s sharing one arena: `BodyPair → CachedBodyPair` (relative position/rotation +
  head of manifold list, 28 bytes) and `SubShapeIDPair → CachedManifold` (normal, friction lambdas,
  variable array of `CachedContactPoint {local p1, local p2, normal lambda}`, 28 bytes each)
  (`.h:265-358`). Threads allocate from the arena in 4 KB blocks to avoid contention
  (`.h:411`, `Core/LockFreeHashMap.h:46-48`). The bucket count for the next step is sized from this
  step's counts (`.cpp:1527-1529`).
- **Body pair cache**: if the pair's relative position moved < `mBodyPairCacheMaxDeltaPositionSq`
  and relative rotation < 2°, all manifolds are copied forward and the narrow phase is skipped
  (`.cpp:1001-1050`, `PhysicsSystem.cpp:1081-1082`).
- **Warm starting**: a new contact point inherits the old normal impulse if both local points are
  within 1 cm of an old point (`.cpp:1264-1272`); friction lambdas come from the old manifold
  (`:1284-1297`). On the first collision step the impulses are scaled by `dt / previous dt`
  (`PhysicsSystem.cpp:215-216,1397`).
- **Constraint storage**: one byte buffer; a single 64-bit `fetch_add` reserves index (low 32)
  and byte offset (high 32) for a variable-size constraint (`.h:558-561`, `.cpp:768-778`). The
  constraint type is `ContactConstraint<Type1, Type2>` templated on motion types so
  static/kinematic sides compile out inverse mass/inertia work (`.h:433-498`), max 4 points
  (`.h:81`).
- **Activation/island linking** happens when the constraint is created: sleeping dynamic bodies
  are activated, dynamic–dynamic pairs are linked in the island builder, and the contact is linked
  to its first dynamic body (`.cpp:783-809`).
- **Callbacks**: `OnContactValidate` (before manifold), `OnContactAdded` / `OnContactPersisted`
  (with mutable `ContactSettings`: combined friction/restitution, mass scales, sensor), and
  `OnContactRemoved` (`Physics/Collision/ContactListener.h:96-140`, `.cpp:1167-1184`). Removed
  callbacks fire for read-cache manifolds not flagged `ContactPersisted` when caches swap
  (`.cpp:1500-1529`). Callbacks run on worker threads in nondeterministic order (`D:806`).
- **Combine**: default friction `sqrt(f1·f2)`, restitution `max(r1, r2)`, both overridable
  (`.h:554-555`). Restitution applies only above `mMinVelocityForRestitution`; otherwise
  speculative contacts get bias `max(0, -penetration/dt)` (`.cpp:71-82`).

## 6. Solver

- **Sequential impulses with warm starting** (Catto GDC 2009) (`D:731`; `G#8`). Per island:
  warm start, then up to `mNumVelocitySteps` iterations of non-contact constraints then contacts,
  stopping early when no impulse was applied (`PhysicsSystem.cpp:1514-1540`). Per-body overrides
  raise the island's count (`MotionProperties.h:313-314`).
- **Contact iteration**: friction first, clamped by the *previous* iteration's normal impulse
  (needs ≥2 velocity steps), then angular friction, then non-penetration clamped ≥ 0
  (`ContactConstraintManager.cpp:1701-1767`, `PhysicsSettings.h:82-84`).
- **Position pass**: `mNumPositionSteps` iterations of direct position correction
  `λ = -K⁻¹·β·C` applied as position/rotation steps (Baumgarte split from velocities, Catto GDC 2007)
  (`ConstraintPart/AxisConstraintPart.h:321-345`). Contacts use separation + slop, clamped to
  `-mMaxPenetrationDistance` (`ContactConstraintManager.cpp:1906`).
- **Building blocks** in `Physics/Constraints/ConstraintPart/`: `AxisConstraintPart` (1 DOF along
  an axis), `DualAxisConstraintPart`, `PointConstraintPart` (3 DOF), `AngleConstraintPart`,
  `HingeRotationConstraintPart`, `RotationEulerConstraintPart`, `RotationQuatConstraintPart`,
  `SwingTwistConstraintPart`, `IndependentAxisConstraintPart`, `GearConstraintPart`,
  `RackAndPinionConstraintPart`, `ContactConstraintPart`, `AngularFrictionConstraintPart`,
  `SpringPart`. Each caches effective mass and accumulated `mTotalLambda` and exposes
  CalculateConstraintProperties / WarmStart / SolveVelocityConstraint / SolvePositionConstraint
  (`AxisConstraintPart.h:5-31,244-382`). Constraint types (Fixed, Point, Distance, Hinge, Slider,
  Cone, SwingTwist, SixDOF, Path, Pulley, Gear, RackAndPinion) are composed from these parts.
- **Soft constraints**: `SpringSettings` = frequency+damping, stiffness+damping, or
  mass-normalized stiffness (`Constraints/SpringSettings.h:15-56`). `SpringPart` implements Catto's
  soft constraints: softness `γ = 1/(dt(c + dt·k))`, bias `b += dt·k·γ·C`, effective mass
  `1/(K + γ)` (`ConstraintPart/SpringPart.h:36-86,98-112`). Soft parts skip the position pass
  (`AxisConstraintPart.h:323-324`).

`PhysicsSettings` defaults (`Physics/PhysicsSettings.h`):

| Setting | Default | Line |
|---|---|---|
| `mMaxInFlightBodyPairs` | 16384 | 36 |
| `mStepListenersBatchSize` / `mStepListenerBatchesPerJob` | 8 / 1 | 39, 42 |
| `mBaumgarte` | 0.2 | 45 |
| `mSpeculativeContactDistance` | 0.02 m | 50 |
| `mPenetrationSlop` | 0.02 m | 53 |
| `mLinearCastThreshold` | 0.75 × inner radius | 56 |
| `mLinearCastMaxPenetration` | 0.25 × inner radius | 59 |
| `mManifoldTolerance` | 1e-3 m | 62 |
| `mMaxPenetrationDistance` | 0.2 m | 65 |
| `mBodyPairCacheMaxDeltaPositionSq` | (1 mm)² | 68 |
| `mBodyPairCacheCosMaxDeltaRotationDiv2` | cos(1°) (2° max) | 71 |
| `mContactNormalCosMaxDeltaRotation` | cos(5°) | 74 |
| `mContactPointPreserveLambdaMaxDistSq` | (1 cm)² | 77 |
| `mInternalEdgeRemovalVertexToleranceSq` | 1e-8 m² | 80 |
| `mNumVelocitySteps` / `mNumPositionSteps` | 10 / 2 | 84, 87 |
| `mMinVelocityForRestitution` | 1 m/s | 92 |
| `mTimeBeforeSleep` | 0.5 s | 95 |
| `mPointVelocitySleepThreshold` | 0.03 m/s | 102 |
| `mDeterministicSimulation` | true | 105 |
| `mConstraintWarmStart`, `mUseBodyPairContactCache`, `mUseManifoldReduction`, `mUseLargeIslandSplitter`, `mAllowSleeping`, `mCheckActiveEdges` | all true | 111-126 |

File-level constants: collision and penetration tolerance 1e-4, default convex radius 0.05,
capsule projection slop 0.02, `cMaxPhysicsJobs` 2048, `cMaxPhysicsBarriers` 8
(`PhysicsSettings.h:10-28`).

## 7. Islands and sleeping

- **IslandBuilder**: `BodyLink { atomic<u32> mLinkedTo; u32 mIslandIndex }` per active body,
  sized to max bodies so it never reallocates during lock-free writes (`IslandBuilder.h:92-117`;
  `G#34`). `LinkBodies` = lock-free union: find both roots, CAS the higher root to point at the
  lower, retry from the new roots on failure, then `AtomicMin` both inputs to the root (partial path
  compression) (`IslandBuilder.cpp:86-156`; `G#37-41`). Avg 0.9 extra find loops, max 12; 0.07 µs
  per union (`G#44`). Constraints and contacts are linked to a body index in plain arrays
  (`:158-174`).
- **Finalize** (single thread, O(N)): one pass assigns island indices low→high (a self-linked body
  starts a new island) and counts sizes; prefix sum; second pass scatters bodies into one array
  grouped by island and resets links (`:209-282`; `G#39`). Constraints and contacts are bucketed the
  same way, then islands are sorted largest-first so long jobs start first (`:328-372`).
- **LargeIslandSplitter**: islands with ≥ 128 constraints+contacts (`LargeIslandSplitter.h:34`)
  get greedy colouring: each body has a 32-bit mask of splits it is in; an item takes the lowest
  split free in both bodies' masks, split 31 is the serial "non-parallel" leftover
  (`.cpp:236-285`, Chen et al., `.h:20-23`). Splits under 32 items merge into the leftover
  (`.h:170`). Workers pull 16-item batches with one `fetch_add` on a packed 64-bit
  `{iteration, split, item}` status (`.h:100-131`, `.cpp:19-110`); iteration 0 is warm start
  (`.cpp:362`). Workers prefer split batches and `yield` while waiting
  (`PhysicsSystem.cpp:1400-1452,1552-1555`). Position steps reuse the same splits
  (`.cpp:531-541`; `D:1014-1018`).
- **Sleeping**: per body, 3 points (COM and COM + the two largest bounding-box axes) are tracked by
  growing spheres; if any radius exceeds `threshold × timeBeforeSleep` the spheres reset, else a
  timer accumulates (`Physics/Body/Body.cpp:145-184`, `MotionProperties.inl:169-173`; `D:1020`).
  Checked only in the last collision step, per island: the island sleeps only if *all* bodies can
  (`PhysicsSystem.cpp:2511-2565`). Deactivations are buffered per thread (512) to avoid contention
  on the active-list mutex (`:2464-2510`). Sensors never sleep (`Body.cpp:148`).

## 8. CCD (`EMotionQuality::LinearCast`)

- In `IntegrateVelocity`, a LinearCast dynamic body whose step translation exceeds
  `0.75 × shape inner radius` is not moved; instead it is appended to a CCD list with an atomic
  counter (`PhysicsSystem.cpp:1655-1676`). Rotation is applied first, translation is swept after
  (`:1630-1641`; `D:671-677`).
- `PostIntegrateVelocity` spawns `ceil(n/4)` `FindCCDContacts` jobs (`:1713-1739`,
  `PhysicsSystem.h:334`); each casts the shrunk shape through the broadphase and narrow phase,
  ignoring back faces, allowing penetration up to `min(slop, 0.25 × inner radius)`
  (`:1782-2110`, `:1669`).
- `ResolveCCDContacts` is a single job: sort CCD bodies by hit fraction then BodyID (determinism),
  apply a one-shot contact impulse, move the body to the hit fraction ("time stealing"), activate
  hit bodies (`:2187-2440`).

## 9. The step (`PhysicsSystem::Update`)

`Update(dt, collisionSteps, tempAllocator, jobSystem)` (`PhysicsSystem.cpp:176`):
`FrameSync` the broadphase (`:186`); fast path with no active bodies just updates the broadphase
(`:189-206`); lock everything (`:234-237`); compute job counts (`:241-264`); build a job graph for
every collision step with dependency counters (`:267-579`); add all handles to one barrier and
`WaitForJobs` (`:583-628`); free temp memory in reverse order and unlock (`:643-672`). Each
collision step runs collision + integration on `dt / collisionSteps` (`:215`, `D:733-741`).

Jobs per collision step (counts from `:241-264`, batch sizes from `PhysicsSystem.h:316-334`,
`max_concurrency = min(32, jobSystem)` from `PhysicsUpdateContext.h:34,152`):

| Job | Count | Waits for | Work split |
|---|---|---|---|
| BroadPhasePrepare (`:299`) | 1 | previous step | rebuild one dirty tree |
| StepListeners (`:393`) | ≤ listeners/8 | previous step | atomic read index |
| ApplyGravity (`:350`, `:746`) | ceil(active/64), ≤ conc−2 | listeners | `fetch_add(64)` over bodies active at step start |
| DetermineActiveConstraints (`:379`, `:713`) | ceil(constraints/64), ≤ conc−2 | listeners | batches of 64 |
| BuildIslandsFromConstraints (`:368`, `:813`) | 1 | all DetermineActive | links bodies, may wake bodies |
| SetupVelocityConstraints (`:360`, `:793`) | ceil(constraints/256) | all DetermineActive | batches of 256 |
| FindCollisions (`:317`, `:893`) | max(2, ceil(active/16)), ≤ conc; more spawned on demand (`:830-878`) | ApplyGravity, DetermineActive; job 0 also BuildIslands | CAS 16 active bodies → broadphase → own ring buffer; when no bodies left, steal pairs from any ring and run narrow phase; full ring → process inline |
| UpdateBroadPhaseFinalize (`:281`) | 1 | all FindCollisions + Prepare | swap tree root |
| FinalizeIslands (`:408`, `:1351`) | 1 | all FindCollisions + BuildIslands | island arrays, prepare splitter |
| BodySetIslandIndex (`:434`) | 1 | FinalizeIslands | debug island index |
| SolveVelocityConstraints (`:492`, `:1386`) | conc | FinalizeIslands + all Setup | `mSolveVelocityConstraintsNextIsland++`, split batches first |
| PreIntegrateVelocity (`:507`, `:1566`) | 1 | BroadPhaseFinalize + all SolveVelocity | allocate CCD buffers |
| IntegrateVelocity (`:521`, `:1583`) | ceil(active/64) | PreIntegrate | `fetch_add(64)` |
| PostIntegrateVelocity (`:532`, `:1713`) | 1 | all Integrate | spawns FindCCDContacts |
| FindCCDContacts (`:1731`) | ceil(ccd/4), dynamic | PostIntegrate | atomic next CCD body |
| ResolveCCDContacts (`:543`, `:2187`) | 1 | PostIntegrate + FindCCD | serial, sorted |
| ContactRemovedCallbacks (`:424`, `:2449`) | 1 | FindCCD (or PostIntegrate) | swap contact caches, fire removed |
| SolvePositionConstraints (`:556`, `:2566`) | conc | ResolveCCD + BodySetIslandIndex | next island / split batch; then bounds, sleep, broadphase notify |
| SoftBodyPrepare (`:570`, `:2701`) | 1 | all SolvePosition | sorts active soft bodies (`:2725`), spawns Collide → Simulate → Finalize (`:2748-2779`) |
| StartNextStep (`:445`) | 1 (not last step) | soft bodies + ContactRemoved | reset islands/splitter/contact buffer, kick next step |

Each job declares which body data it may read/write and whether it may activate/deactivate
bodies; no two concurrent jobs write the same data (`D:916`; e.g. `BodyAccess::Grant` at
`:1389-1390`, `:1586`). The job ordering is deliberate: SetupVelocityConstraints is released
before FindCollisions so it gets a thread first (`:419-421,499-501`). Of note: the broadphase
rebuild overlaps the whole collision phase, and constraint setup overlaps narrow phase.

## 10. Infrastructure

- **JobSystem**: abstract interface — `CreateJob(name, fn, numDependencies)`, `JobHandle`
  `AddDependency/RemoveDependency`, `Barrier` that the waiting thread helps execute
  (`Core/JobSystem.h:16-166`). Jobs start in the order their counter reaches zero (`:40-41`); the
  counter is CAS'd to an "executing" sentinel (`:235-266`). `JobSystemThreadPool` = fixed-size
  free list of jobs + 1024-slot lock-free queue with per-thread heads + semaphore
  (`Core/JobSystemThreadPool.h:79-95`). `JobSystemSingleThreaded` simply runs a job the moment it
  is queued (`JobSystemSingleThreaded.cpp:39-42`) — the same graph runs serially.
- **TempAllocator**: per-`Update` stack allocator, frees must be LIFO; thread-safe without locks
  because job dependencies order the alloc/free calls (`Core/TempAllocator.h:11-30,59-95`);
  variants: fixed block, malloc, fixed block with malloc fallback (`:34,135,168`). Small per-job
  scratch uses `JPH_STACK_ALLOC` (`PhysicsSystem.cpp:911`).
- **FixedSizeFreeList**: paged object pool, lock-free alloc/free with an ABA tag, batch free in
  one atomic op (`Core/FixedSizeFreeList.h:13-97`); used for jobs and tree nodes.
- **LockFreeHashMap**: fixed buckets, insert-only, CAS on bucket head, values in a bump arena
  (`Core/LockFreeHashMap.h:68-71`, `.inl:215-222`).
- **Memory layout**: mostly AoS with cache-line hot/cold split (Body, MotionProperties); SoA only
  where SIMD wants it (quad tree nodes, `AABox4`); 4-byte `Float3` storage in caches to save space
  (`ContactConstraintManager.h:274-281`). Every capacity (bodies, body pairs, contact
  constraints) is fixed at `Init` (`PhysicsSystem.cpp:79`) and overflow is reported as an error
  flag, not a reallocation (`ContactConstraintManager.cpp:1203`).
- **SIMD math**: `Vec3` is a 16-byte `__m128`/`float32x4_t` with W kept equal to Z (`sFixW`) to
  avoid FP exceptions/NaNs in the unused lane (`Math/Vec3.h:16-27,306-313`,
  `Vec3.inl:26-53`); `Vec4`, `UVec4` (lane masks, `CountTrues`, `sSort4True`), `Mat44` are all
  16-byte aligned (`Math/Vec4.h:13`, `Math/UVec4.h:11,88,176`, `Math/Mat44.h:12`).
- **Determinism**: on by default for same binary (`mDeterministicSimulation`). The step itself
  makes threading irrelevant by sorting inside each island: constraints by (priority, index)
  (`Constraints/ConstraintManager.cpp:103-115`), contacts by 64-bit hash of the sub-shape pair key,
  then body IDs, asserting no ties (`ContactConstraintManager.cpp:1475-1495`,
  `PhysicsSystem.cpp:1500-1507`); CCD by (fraction, BodyID) (`:2221`); soft bodies by ID
  (`:2725`). Active body order, listener order and broadphase query order stay nondeterministic
  (`D:804-807`). Cross-platform mode (`JPH_CROSS_PLATFORM_DETERMINISTIC`, ~8% slower, `D:792`)
  disables FMA and fast-math (`Core/Core.h:133,175`, `Build/CMakeLists.txt:206-263`), normalizes
  −0 to 0 (`UnitTests/Math/Vec3Tests.cpp:177-183`), and requires own sin/cos, own QuickSort,
  own heap and own hash (`D:828-834`). Verification: record state, rewind, re-step, compare
  (`D:836`).
- **Double precision**: `JPH_DOUBLE_PRECISION` makes positions `RVec3 = DVec3` and transforms
  `RMat44 = DMat44` (float rotation, double translation) (`Math/Real.h:12-31`,
  `Math/DMat44.h:150-151`); collision runs in float relative to a base offset (body 1's COM),
  costing 5-10% instead of >2x (`D:756-765`).

## 11. What matters for a Rust port (rayon native, single-threaded wasm32)

Keep as-is:
- BodyID index + generation; fixed capacities; active list with swap-remove and active index used
  for pair dedup and island links.
- Per-broadphase-layer 4-wide quad trees with SoA bounds, batch subtree insert, widen-on-move,
  rebuild of changed subtrees into a second root, filters as bit tables.
- GJK/EPA with convex radius, face clipping, 4-point reduction, normal merging, active edges.
- Double-buffered contact cache with body-pair skip and warm starting; motion-type specialised
  contact constraints (Rust generics or const generics instead of templates).
- Union-find islands built during narrow phase; largest-first island ordering; large island
  splitting with lane masks and packed atomic status.
- Batch work pulling with `AtomicU32::fetch_add`; per-island sorting for determinism.

Simplify:
- **Locks**: luna systems run sequentially (R2.3) and Rust can express "no mutation during query"
  with `&`/`&mut`. A `PhysicsWorld` borrowed `&` by queries and `&mut` by the step and by
  add/remove removes the need for `MutexArray`, `BodyInterface` locking variants, lock-free root
  CAS insertion and the query-lock generations. Keep only the *structure* (batch add, two roots).
- **Job graph**: rayon has no dependency-counted jobs. Map Jolt's graph onto a short fixed
  sequence of phases; within a phase, run `rayon::scope` with N workers pulling batches from an
  atomic counter (same as Jolt's loops), and use `rayon::join` for the two overlaps that matter:
  broadphase rebuild ‖ (gravity + constraint setup + find collisions), and constraint setup ‖
  find collisions. Dynamic job spawning in FindCollisions becomes plain rayon work stealing.
- **Allocation**: instead of a temp stack allocator, keep step buffers as `Vec`s owned by the
  world, `clear()`ed each step (capacity reused) and per-worker scratch via
  `for_each_init`/thread-local `Vec`s.
- **wasm32**: rayon-core ≥ 1.11 falls back to the current thread when threads are unavailable
  (rayon RELEASES.md, 1.11.0). Every "wait for other workers" loop (Jolt yields in the splitter,
  `PhysicsSystem.cpp:1552-1555`) must be written so a lone worker always makes progress, which
  Jolt's design already satisfies (a single worker never gets `WaitingForBatch` with nothing in
  flight).
- **Unsafe surface**: parallel islands touch disjoint bodies, but the borrow checker cannot see
  that. Use one `SyncUnsafeSlice`-style wrapper over velocity/position arrays with
  `debug_assert` ownership checks, and test it under Miri like `luna-ecs` does
  (`docs/design/ecs.md`).
- **Float atomics**: Jolt reads `atomic<float>[4]` with one SIMD load. In Rust that is a data
  race unless all four are `AtomicU32` loads; with the `&mut` step model, bounds are only written
  in serial or disjoint phases, so plain `[f32; 4]` arrays suffice.

## Recommendations for luna-engine

**Crate layout.**
- `crates/luna-physics`: engine-agnostic simulation library (math aliases, shapes, collision,
  broadphase, contacts, constraints, solver, islands, world, state save/restore). Depends on
  `glam`, `rayon`; builds for wasm32. Testable without ECS; deterministic golden tests live here.
- `crates/luna-physics-module` (or a `module` feature if one crate is preferred): ECS components,
  transform sync systems, MCP capabilities (raycast, stats, settings, create body) and C ABI
  (R9.2–R9.4). Depends on `luna-app` like `luna-renderer` does.

**Data layout.**
- `BodyId(u32)`: 23-bit index + 8-bit generation like Jolt, or a 32+32 split to match `Entity`
  (`docs/design/ecs.md`); store it in a POD `RigidBody` component, never pointers (R3.3).
- World-owned storage: `Vec<BodyCore>` (position `Vec3A`/`DVec3`, rotation `Quat`, `Aabb`, shape
  index, layers, flags; ~128 B, 16-aligned) and `Vec<MotionProps>` for movable bodies split hot
  (velocities, inverse inertia) / cold (sleep spheres). Shapes are `Arc<Shape>` in a shape table,
  shared across bodies and worlds.
- Broadphase node: `#[repr(C, align(64))] struct Node { min_x: [f32;4], …, max_z: [f32;4],
  child: [u32;4], parent: u32, changed: bool }` = 128 B, nodes in a `Vec` with a free list.
- Contact constraints: `Vec<ContactConstraint<D, S>>` per motion-type pair or an enum, max 4
  points; cache as `hashbrown` maps with a fixed hasher (never `RandomState`), double-buffered.

**Step pipeline on rayon** (one `PhysicsWorld::step(&mut self, dt, collision_steps)`):
1. Serial: apply queued adds/removes (batch-insert subtrees), snapshot active count.
2. `join(rebuild_one_dirty_tree, || { par gravity; par active constraints → serial constraint
   islands; join(par setup constraints, par find_collisions) })`. Find collisions: `par_chunks(16)`
   of active bodies → per-worker pair `Vec` → narrow phase on those pairs in the same worker,
   writing manifolds/constraints to per-worker `Vec`s and island links with `AtomicU32` CAS.
   Bodies woken by contacts go to a per-worker list, appended serially, then loop until no new
   active bodies (Jolt's recheck, `D:952`).
3. Serial: swap tree root, concatenate per-worker outputs, finalize islands, split large islands.
4. Par over islands (largest first): sort constraints/contacts, warm start, velocity iterations,
   store impulses; large islands via split batches.
5. Par integrate (`par_chunks(64)`), collect CCD bodies; par CCD casts; serial sorted CCD resolve.
6. Swap contact caches + removed callbacks (serial); par position iterations per island + bounds +
   sleep test; serial deactivate.
On wasm32 the same code runs on one thread via rayon's fallback.

**SIMD via glam.** Use `Vec3A` everywhere Jolt uses `Vec3` (16 B, SIMD on SSE2/NEON/simd128,
`glam/src/lib.rs:55-73`), `Vec4` + `BVec4A::bitmask()` for 4-box tests and child compaction
(`glam/src/f32/sse2/vec4.rs:435-457`, `bool/sse2/bvec4a.rs:77`), `Mat3A`/`Affine3A` for
transforms, `DVec3` only for positions in a double-precision feature. The wasm build currently
sets no `+simd128` target feature (no such flag in the repo's `.cargo`/build files), so glam falls
back to scalar there; enable `-C target-feature=+simd128` for the web build.

**Temp allocator approach.** Reused `Vec` buffers on the world (body pairs, active constraints,
island arrays, CCD bodies) plus per-worker scratch via `for_each_init`; assert no growth after a
warm-up step in tests. No custom allocator needed.

**Determinism plan.**
- Same-binary determinism across thread counts from day one: sort per island by unique keys
  (constraint index, sub-shape-pair hash + body IDs as Jolt does), sort CCD by (fraction, id),
  never iterate a randomly seeded `HashMap`. Test: step a scene with 1 thread and N threads and
  compare a hash of all body states every frame.
- Cross-platform (native ↔ wasm) as a feature: avoid `mul_add` (glam only emits FMA when called,
  `glam/src/f32/sse2/vec4.rs:1166-1175`), route `sin/cos/atan2` through `libm` (glam `libm`
  feature, `glam/Cargo.toml:89`), use a fixed hash, canonicalise −0. Verify with a native-vs-wasm
  golden-state test.
- Save/restore state (positions, velocities, contact cache, constraint lambdas) gives rollback
  and hot-reload state transfer (R3.3, R9.0).

**What to build first.**
1. `luna-physics` skeleton: math aliases, `BodyId`, body storage, layers + filter tables,
   brute-force broadphase (Jolt keeps one as an oracle).
2. Sphere/box/capsule/convex hull with convex radius, GJK + EPA, collision dispatch table,
   face clipping + reduction; tests against Jolt's unit tests for the same shapes.
3. Single-threaded step: gravity, contacts, sequential impulses with warm starting, position pass,
   integrate. Stack of boxes and pyramid samples as acceptance tests.
4. Quad tree broadphase, contact cache + body-pair cache, union-find islands, sleeping.
5. Parallel pipeline on rayon + thread-count determinism test; then large island splitter, CCD.
6. Mesh/height field with active edges; then constraint types, character controllers, vehicles,
   soft bodies, ragdolls, buoyancy (R9.0 backlog), ECS module, MCP capabilities, C API.
