# Jolt Physics feature inventory

Research for issue #33 (requirement R9.0: "implement all of Jolt Physics' capabilities"). It lists
every user-facing capability of Jolt Physics with its settings and defaults, key behavior, edge
cases, and the Jolt unit tests / samples that exercise it, so that a Rust re-implementation can be
cut into tasks and tested against the same semantics. The last section orders the features into
dependency-ordered implementation slices.

## Sources and conventions

All facts were read from one snapshot of the Jolt source:

| Source | Snapshot |
|---|---|
| JoltPhysics `master` (after v5.6.0, "Unreleased changes" in `Docs/ReleaseNotes.md`) | commit `0f69a6b8f0bd562f23a29b27a665d2dab1524917` (2026-11-04) — https://github.com/jrouwe/JoltPhysics/tree/0f69a6b8f0bd562f23a29b27a665d2dab1524917 |

Short path names used below (all relative to that commit):

| Short | Path |
|---|---|
| `J/` | `Jolt/Physics/` |
| `UT/` | `UnitTests/Physics/` (test names are doctest `TEST_CASE` names, cited `file:line`) |
| `UG/` | `UnitTests/Geometry/` |
| `SA:n` | `Samples/SamplesApp.cpp` line *n* (sample registry; each sample lives in `Samples/Tests/<Category>/<Name>.cpp`) |
| `AR:n` | `Docs/Architecture.md` line *n* |

The unit-test harness `UnitTests/PhysicsTestContext.h:28` defaults to a 1/60 s step, 1 collision
step, gravity (0, -9.81, 0); its `PredictPosition` (`UnitTests/PhysicsTestContext.cpp:134`)
integrates with symplectic Euler (`v += a*dt; x += v*dt`), which is the integrator the expected
values in the tests assume.

Where a file is cited without a line number the whole file is the source.

---

## 1. Shapes

All shapes derive from `Shape` (`J/Collision/Shape/Shape.h`). Types are enumerated by
`EShapeType` (Convex, Compound, Decorated, Mesh, HeightField, SoftBody, User1-4; `Shape.h:55`) and
`EShapeSubType` (`Shape.h:75-124`): Sphere, Box, Triangle, Capsule, TaperedCapsule, Cylinder,
ConvexHull, StaticCompound, MutableCompound, RotatedTranslated, Scaled, OffsetCenterOfMass, Mesh,
HeightField, SoftBody, User1-8, UserConvex1-8, Plane, TaperedCylinder, Empty.

Shapes are built from a serializable `*ShapeSettings` (`ShapeSettings::Create()` returns
`Result<Ref<Shape>>`, cached in `mCachedResult`; `Shape.h:153,160-163`) or constructed directly.
`ShapeSettings::mUserData` (uint64, default 0) is copied to the shape.

### 1.1 Common shape interface (what every shape must implement)

From `Shape.h:196-454`:

| Method | Semantics |
|---|---|
| `MustBeStatic()` | true for Mesh, HeightField, Plane (and compounds/decorators containing them). Bodies using them must be static unless mass is provided (see §1.5). |
| `GetCenterOfMass()` | Shapes **recenter themselves around their COM at creation**; most APIs work in COM space (`AR:317`). |
| `GetLocalBounds()`, `GetWorldSpaceBounds(com_xform, scale)` | AABB in COM space / world. |
| `GetInnerRadius()` | radius of largest sphere that fits; used by LinearCast CCD thresholds. |
| `GetMassProperties()` | mass + inertia from density (§1.5). |
| `GetLeafShape`, `GetMaterial`, `GetSubShapeUserData`, `GetSubShapeTransformedShape` | resolve a `SubShapeID`. |
| `GetSurfaceNormal(subshape, local_pos)` | outward normal at a surface point. |
| `GetSupportingFace(subshape, dir, scale, com_xform, out)` | world-space polygon (max 32 vertices, `SupportingFace = StaticArray<Vec3,32>`, `Shape.h:256`) of the face most aligned with `dir`, including convex radius; empty for e.g. spheres. Feeds contact-manifold generation. |
| `GetSubmergedVolume(com_xform, scale, plane, out total, out submerged, out center_of_buoyancy)` | for buoyancy (§10.1). |
| `CastRay` (closest-hit and collector variants), `CollidePoint`, `CollideSoftBodyVertices` | per-shape queries (§2). |
| `CollectTransformedShapes`, `TransformShape` | flatten hierarchy into leaf `TransformedShape`s. |
| `GetTrianglesStart/Next` | triangulate the shape inside an AABox (batches of ≥ `cGetTrianglesMinTrianglesRequested` = 32). |
| `GetVolume()`, `GetStats()`, `GetStatsRecursive()` | volume, memory stats. |
| `IsValidScale(scale)`, `MakeScaleValid(scale)`, `ScaleShape(scale)` (`:344`) | scale support (§1.4). |
| `SaveBinaryState/RestoreBinaryState`, `SaveWithChildren/sRestoreWithChildren` (`:398-401`) | binary serialization with shape/material de-duplication maps (§10.3). |
| `Draw`, `DrawGetSupportFunction`, `DrawGetSupportingFace` | debug rendering. |

Global constants (`J/PhysicsSettings.h:10-28`): `cDefaultCollisionTolerance = 1e-4`,
`cDefaultPenetrationTolerance = 1e-4`, `cDefaultConvexRadius = 0.05`, `cCapsuleProjectionSlop =
0.02`, `cDefaultInternalEdgeRemovalVertexToleranceSq = 1e-8`.

### 1.2 Convex radius

Convex shapes are shrunk by the convex radius, then inflated again by it, producing rounded edges;
GJK/EPA run on the shrunk core plus radius (`AR:311`). Larger radius = faster, less accurate; 0 is
allowed. All convex shapes inherit `ConvexShapeSettings` with `mMaterial` (null = default) and
`mDensity = 1000` kg/m³ (`J/Collision/Shape/ConvexShape.h:30-31`). Under scaling the radius
becomes `min(r * min|scale|, cDefaultConvexRadius)` (`ScaleHelpers.h:30`).

### 1.3 Shape catalogue

| Shape | Settings (defaults) | Behavior / edge cases | Oracles |
|---|---|---|---|
| **Sphere** (`SphereShape.h:26`) | `mRadius = 0` | Radius < 0 → "Invalid radius" (`SphereShape.cpp:46`). Only **uniform** scale valid (`:328`). No supporting face. | `UT/RayShapeTests.cpp:411`, `UT/CollidePointTests.cpp:118`, `UT/CollideShapeTests.cpp:49,184`; SA:233, SA:271 |
| **Box** (`BoxShape.h:23-29`) | `mHalfExtent = 0`, `mConvexRadius = cDefaultConvexRadius` in ctor (0 in default-constructed settings) | Convex radius clamped to `min(radius, min half extent)` (`BoxShape.cpp:58`); negative extents/radius → error. Any non-zero scale valid. | `UT/ShapeTests.cpp:913 TestBoxShape`, `UT/RayShapeTests.cpp:399`, `UT/CollidePointTests.cpp:104`; SA:234, SA:272 |
| **Capsule** (`CapsuleShape.h:21,33-34`) | `mHalfHeightOfCylinder`, `mRadius` (0) | Along Y. Uniform scale only (`CapsuleShape.cpp:419`). Supporting face is a 2-point segment if axis is within `cCapsuleProjectionSlop` of perpendicular (`:208`). | `UT/RayShapeTests.cpp:444`, `UT/CollidePointTests.cpp:132`, `UT/ShapeTests.cpp:70 TestCapsuleVsConvexHullInertia`; SA:235 |
| **TaperedCapsule** (`TaperedCapsuleShape.h:24,36-38`) | `mHalfHeightOfTaperedCylinder`, `mTopRadius`, `mBottomRadius` | Error if one sphere is embedded in the other ("please use sphere shape", `TaperedCapsuleShape.cpp:119`). Uniform scale only. | `UT/TaperedCapsuleShapeTests.cpp:13`, `UT/RayShapeTests.cpp:454`, `UT/CollidePointTests.cpp:154`; SA:236 |
| **Cylinder** (`CylinderShape.h:23,28-30`) | `mHalfHeight`, `mRadius`, `mConvexRadius = cDefaultConvexRadius` | Along Y; radius clamped to `min(r, half height, radius)`. Scale must be uniform in XZ (`CylinderShape.cpp:399`). "Least stable shape" (`AR:174`). | `UT/ShapeTests.cpp:967`, `UT/RayShapeTests.cpp:464`, `UT/CollidePointTests.cpp:184`, `UT/CastShapeTests.cpp:201`; SA:237 |
| **TaperedCylinder** (`TaperedCylinderShape.h:22,28-31`) | `mHalfHeight`, `mTopRadius`, `mBottomRadius`, `mConvexRadius = cDefault…` | XZ-uniform scale. Mass/inertia closed form. | `UT/TaperedCylinderShapeTests.cpp:13,42,89`, `UT/ShapeTests.cpp:1027`; SA:238 |
| **ConvexHull** (`ConvexHullShape.h:27-36`) | `mPoints`, `mMaxConvexRadius = cDefault…` (ctor), `mMaxErrorConvexRadius = 0.05`, `mHullTolerance = 1e-3` | Builds hull with `ConvexHullBuilder`; max 256 points (`:47`); errors on degenerate input, points off-hull beyond tolerance, or a point with < 2 faces (`ConvexHullShape.cpp:53-205`). Convex radius is reduced until hull error ≤ `mMaxErrorConvexRadius`. Supports `GetSubmergedVolume` exactly (polyhedron clipping). | `UT/ConvexHullShapeTests.cpp:44-278` (invalid, surface normal, support function, supporting face, submerged volume, flat ray cast, get triangles, save/restore), `UT/ShapeTests.cpp:31`, `UG/ConvexHullBuilderTest.cpp:14-200`; SA:239, SA:430-431 |
| **Triangle** (`TriangleShape.h:22,27-30`) | `mV1..mV3`, `mConvexRadius = 0` | Single CCW triangle as a convex shape; convex radius is only used for shape-vs-shape, otherwise infinitely thin (`TriangleShape.h:20-21`); non-uniform scale valid only if radius = 0 (`TriangleShape.cpp:391`). | `UT/CollideShapeTests.cpp:625 TestCollideTriangleVsTriangle`, `UT/CastShapeTests.cpp:376-485` (degenerate/line/point triangles); SA:246 |
| **Plane** (`PlaneShape.h:25-36`) | `mPlane`, `mMaterial`, `mHalfExtent = 1000` | Infinite plane, **negative half-space is solid** (`AR:178`); bounding box limited to ±half extent; normal must be normalized (`PlaneShape.cpp:95`); `MustBeStatic`; returns default mass properties. | SA:247, SA:283 |
| **Mesh** (`MeshShape.h:28-78`) | `mTriangleVertices` + `mIndexedTriangles` (or `TriangleList`), `mMaterials`, `mMaxTrianglesPerLeaf = 8` (range [1,8]), `mActiveEdgeCosThresholdAngle = 0.996195` (cos 5°), `mPerTriangleUserData = false`, `mBuildQuality = FavorRuntimePerformance` (or `FavorBuildSpeed`) | Triangles CCW, **single sided for simulation**; ray/collide/cast can opt into back faces (`MeshShape.h:42-48`). Degenerate triangles removed. Max 32 materials (`FLAGS_MATERIAL_BITS = 5`, `:212`), material index must be < list size, or all 0 when no materials (`MeshShape.cpp:129-187`). Too many triangles for 32-bit SubShapeID → error (`:242`). Active edges precomputed (convex edges with angle > threshold are active; concave always inactive). Negative threshold → all edges active (requires `mEnhancedInternalEdgeRemoval` on interacting bodies). Per-triangle user data via `GetTriangleUserData` (+~25% memory). Cannot compute mass → `MassAndInertiaProvided` needed for dynamic meshes (`MeshShape.cpp:381`); dynamic mesh vs mesh/heightfield collisions are ignored (asserts, `AR:213`). Internally an AABB tree (`Jolt/AABBTree/`). | `UT/ShapeTests.cpp:786 TestSaveMeshShape`, `:840 TestMeshShapePerTriangleUserData`, `UT/CollidePointTests.cpp:345`, `UT/ActiveEdgesTests.cpp:116,173,240,314,344`; SA:240-241, SA:160 (Dynamic Mesh), SA:132 (Friction per triangle) |
| **HeightField** (`HeightFieldShape.h:48-110`) | `mOffset = 0`, `mScale = 1`, `mSampleCount = 0`, `mMinHeightValue = +large`, `mMaxHeightValue = -large` (override quantization range), `mMaterialsCapacity = 0`, `mBlockSize = 2` ([2,8]), `mBitsPerSample = 8` ([1,16]), `mHeightSamples`, `mMaterialIndices` ((N-1)² per square), `mMaterials`, `mActiveEdgeCosThresholdAngle = cos 5°` | N×N grid, position `(x*scale.x+off.x, h*scale.y+off.y, y*scale.z+off.z)`. **Holes**: sample = `cNoCollisionValue` (FLT_MAX). **Block compression**: each `mBlockSize²` block stores a min/max and samples quantized to `mBitsPerSample` relative to the block range; `CalculateBitsPerSampleForError` (`:67`) picks bits for a max error. Sample count rounded up to a multiple of block size; `N/blockSize` must be ≥ 2 and ≤ 2¹⁴ (`HeightFieldShape.cpp:448-486`). Max 256 materials. Runtime: `GetPosition`, `IsNoCollision`, `ProjectOntoSurface` (`:190-197`), `GetHeights`/`SetHeights` (block-aligned, recompresses neighbours, `:218-231`), `GetMaterials`/`SetMaterials` (`:243-256`), `GetMinHeightValue/GetMaxHeightValue` (`:207-208`), `Clone` (`:129`, use to avoid query races). `MustBeStatic`. | `UT/HeightFieldShapeTests.cpp:19-971` (create errors, plane, random, empty, get/set heights incl. non-power-of-2 block count, set materials, cast sphere/ray, project onto surface, collide soft body vertices, supporting face, clone, get triangles), `UT/ActiveEdgesTests.cpp:129,186,255,329`; SA:242-243 (incl. deformed height field), SA:279 |
| **StaticCompound** (`CompoundShape.h:22-48`, `StaticCompoundShape.h`) | `AddShape(pos, rot, shape_settings or shape, user_data)`; `SubShapeSettings::mUserData` (uint32) | **≥ 2 sub shapes required** (else use RotatedTranslated, `StaticCompoundShape.cpp:186`); sub shapes in a bounding-volume tree; sub-shape user data is read via `GetSubShape(i).mUserData`, not `GetSubShapeUserData` (`CompoundShape.h:40-42`). Scale validity depends on children & their rotation (`CompoundShape.cpp:393-423`). `GetIntersectingSubShapes(box/oriented box)`. | `UT/RayShapeTests.cpp:522`, `UT/CollidePointTests.cpp:275`, `UT/SensorTests.cpp:520`; SA:244, SA:280 |
| **MutableCompound** (`MutableCompoundShape.h:23-117`) | same settings | Flat list, optimized for edits: `AddShape` (insert index, returns index, `:77`), `RemoveShape` (`:81`), `ModifyShape` (pose / pose+shape, `:85-89`), `ModifyShapes` (batch, `:99-111`), `AdjustCenterOfMass` (`:117`), `Clone` (`:42`). Edits are not thread safe; SubShapeIDs of others may change; after edit call `BodyInterface::NotifyShapeChanged`. Can be empty. | `UT/MutableCompoundShapeTests.cpp:16,128,175`, `UT/ShapeTests.cpp:752`, `UT/RayShapeTests.cpp:558`, `UT/CollidePointTests.cpp:310`; SA:245, SA:281 |
| **ScaledShape** (`ScaledShape.h:33`) | `mScale = (1,1,1)` | Zero scale → error. Validity delegated to inner shape (`inner.IsValidScale(scale*mScale)`). Negative scale allowed (mirrors; inside-out handled via `mScaleSign`). Rotate-then-scale shear unsupported (`AR:189`). | `UT/ShapeTests.cpp:123 TestIsValidScale`, `UT/RayShapeTests.cpp:493`, `UT/CollidePointTests.cpp:244`; SA:271-285 (incl. Dynamic Scaled Shape) |
| **RotatedTranslatedShape** (`RotatedTranslatedShape.h:32-33`) | `mPosition`, `mRotation` | Non-uniform scale only valid if rotation is identity or scale is uniform (`RotatedTranslatedShape.cpp:283`). | `UT/CollidePointTests.cpp:225`; SA:248 |
| **OffsetCenterOfMassShape** (`OffsetCenterOfMassShape.h:31`) | `mOffset` | Shifts COM without changing geometry (e.g. lower a vehicle's COM). | `UT/OffsetCenterOfMassShapeTests.cpp:13-155`, `UT/CollidePointTests.cpp:259`; SA:249, SA:284, SA:140 |
| **EmptyShape** (`EmptyShape.h:23`) | `mCenterOfMass = 0` | Collides with nothing, any scale valid, mass 1 / identity inertia (`EmptyShape.cpp:30`). Placeholder body. | `UT/ShapeTests.cpp:752`; SA:250 |
| **SoftBodyShape** (`J/SoftBody/SoftBodyShape.h`) | internal | Shape view of a soft body for queries (sub shape ID = face index). | §8 |
| **User shapes** | `User1-8`, `UserConvex1-8` + `CollisionDispatch::sRegisterCollideShape/sRegisterCastShape` (`J/Collision/CollisionDispatch.h:81-84`) | Extension point; Jolt registers all built-in pairs in `sInit`. | `AR:382` |

`DecoratedShape` (`DecoratedShape.h`) is the base of Scaled / RotatedTranslated / OffsetCOM; inner
shape null → error.

### 1.4 Scale rules

`Shape::IsValidScale` = not zero (`Shape.cpp:223`, `ScaleHelpers.h:15` `cMinScale = 1e-6`).
Sphere, Capsule, TaperedCapsule: uniform |scale| only. Cylinder, TaperedCylinder: uniform in XZ.
Triangle: any if convex radius 0. Box, ConvexHull, Mesh, HeightField: any non-zero (incl.
negative). Compound: each child must accept the transformed scale. `MakeScaleValid` returns the
closest valid scale; `PhysicsScene::FixInvalidScales` applies it to a scene. Oracle:
`UT/ShapeTests.cpp:123 TestIsValidScale`, SA:271-285.

### 1.5 Mass properties

`MassProperties { mMass, mInertia (Mat44) }` with `SetMassAndInertiaOfSolidBox`, `ScaleToMass`,
`DecomposePrincipalMomentsOfInertia`, `Rotate`, `Translate`, `Scale` (`J/Body/MassProperties.h`).
Convex shapes: density × volume. Compounds: sum of children (parallel-axis theorem). Mesh,
HeightField, Plane: no volume → default (invalid) properties; dynamic use requires
`EOverrideMassProperties::MassAndInertiaProvided` (`AR:46-60`). Body-level overrides are in §3.
Oracles: `UT/PhysicsTests.cpp:378 TestPhysicsOverrideMassAndInertia`, `UT/ShapeTests.cpp:70`,
`UT/TaperedCylinderShapeTests.cpp:42`.

### 1.6 Sub-shape IDs

32-bit path through the hierarchy, bits allocated from the LSB one level at a time, each level
taking `ceil(log2(children))` bits; empty ID = `0xFFFFFFFF` (`J/Collision/Shape/SubShapeID.h:36,86`,
`AR:191-211`). Exceeding 32 bits is a creation error for meshes/heightfields/compounds. IDs become
invalid when a MutableCompound changes. Oracles: `UT/SubShapeIDTest.cpp:52`,
`UT/ShapeTests.cpp:681 TestIsValidSubShapeID`, `:710 TestOutOfSubShapeIDBits`.

Other shape-level tests: `UT/ShapeTests.cpp:402 TestEmbeddedShape`, `:436 TestClearCachedResult`,
`:642 TestShapeUserData`.

---

## 2. Collision queries

Layers of query API (`AR:561-577`):

1. **Shape-local**: `Shape::CastRay`, `Shape::CollidePoint`, `CollisionDispatch::sCollideShapeVsShape`,
   `sCastShapeVsShapeLocalSpace / WorldSpace` (`J/Collision/CollisionDispatch.h:33-90`).
2. **TransformedShape** (`J/Collision/TransformedShape.h:37-64`): shape + COM position/rotation +
   scale + BodyID snapshot; `CastRay`, `CollidePoint`, `CollideShape`, `CastShape`,
   `CollectTransformedShapes`, `GetTrianglesStart/Next`. Oracle `UT/TransformedShapeTests.cpp:18`.
3. **NarrowPhaseQuery** (`J/Collision/NarrowPhaseQuery.h:31-67`): broadphase + body lock +
   TransformedShape: `CastRay` (closest / collector), `CollidePoint`, `CollideShape`,
   `CollideShapeWithInternalEdgeRemoval`, `CastShape`, `CollectTransformedShapes`. All take
   `BroadPhaseLayerFilter`, `ObjectLayerFilter`, `BodyFilter`, `ShapeFilter`. A `NoLock` variant
   exists (`PhysicsSystem::GetNarrowPhaseQueryNoLock`).
4. **BroadPhaseQuery** (`J/Collision/BroadPhase/BroadPhaseQuery.h:35-50`): AABB-only, returns
   BodyIDs: `CastRay`, `CollideAABox`, `CollideSphere`, `CollidePoint`, `CollideOrientedBox`,
   `CastAABox`.

Results:

| Result | Fields |
|---|---|
| `RayCastResult` (`CastResult.h:34`) | `mBodyID`, `mFraction` (hit = origin + fraction × direction), `mSubShapeID2` |
| `CollidePointResult` (`CollidePointResult.h:21-22`) | `mBodyID`, `mSubShapeID2` |
| `CollideShapeResult` (`CollideShape.h:55-72`) | `mContactPointOn1/On2`, `mPenetrationAxis` (move shape 2 out; `-axis.normalized()` is the contact normal), `mPenetrationDepth` (negative = separated, when `mMaxSeparationDistance > 0`), `mSubShapeID1/2`, `mBodyID2`, optional `mShape1Face/mShape2Face` |
| `ShapeCastResult` (`ShapeCast.h:173`) | CollideShapeResult + `mFraction`, `mIsBackFaceHit` |
| `BroadPhaseCastResult` | `mBodyID`, `mFraction` (default 1 + ε) |

Settings:

| Struct | Fields (defaults) |
|---|---|
| `RayCastSettings` (`RayCast.h:78-84`) | `mBackFaceModeTriangles = IgnoreBackFaces`, `mBackFaceModeConvex = IgnoreBackFaces`, `mTreatConvexAsSolid = true` (ray starting inside a convex shape hits at fraction 0) |
| `CollideSettingsBase` (`CollideShape.h:77-89`) | `mActiveEdgeMode = CollideOnlyWithActive` (or `CollideWithAll`), `mCollectFacesMode = NoFaces` (or `CollectFaces`), `mCollisionTolerance = 1e-4`, `mPenetrationTolerance = 1e-4`, `mActiveEdgeMovementDirection = 0` |
| `CollideShapeSettings` (`:100-106`) | `mMaxSeparationDistance = 0`, `mBackFaceMode = IgnoreBackFaces`, `mInternalEdgeRemovalVertexToleranceSq = 1e-8` |
| `ShapeCastSettings` (`ShapeCast.h:100-112`) | `mExtraConvexRadius = 0` (inflate cast shape), `mBackFaceModeTriangles/Convex = Ignore`, `mUseShrunkenShapeAndConvexRadius = false`, `mReturnDeepestPoint = false` (when initially intersecting, return deepest penetration instead of first contact) |

Enums: `EBackFaceMode {IgnoreBackFaces, CollideWithBackFaces}`, `EActiveEdgeMode
{CollideOnlyWithActive, CollideWithAll}`, `ECollectFacesMode {CollectFaces, NoFaces}`
(`J/Collision/BackFaceMode.h`, `ActiveEdgeMode.h`, `CollectFacesMode.h`).

**Collectors** (`J/Collision/CollisionCollector.h`, `CollisionCollectorImpl.h:14-179`): base class
with an *early-out fraction* (`UpdateEarlyOutFraction`, `ForceEarlyOut`, `ShouldEarlyOut`,
`:84-96`); for casts the fraction is the hit fraction (early out at 0), for collide queries it is
`-penetration` (early out at −∞). Implementations: `AllHitCollisionCollector` (+ `Sort`),
`ClosestHitCollisionCollector`, `ClosestHitPerBodyCollisionCollector`, `AnyHitCollisionCollector`.
Collectors can be templated on ray, point, collide-shape, cast-shape, transformed-shape and
broadphase result types.

**Filters**:

| Filter | Signature | Notes |
|---|---|---|
| `BroadPhaseLayerFilter` | `ShouldCollide(BroadPhaseLayer)` (`BroadPhaseLayer.h:100`) | default-accept; `DefaultBroadPhaseLayerFilter` built from `ObjectVsBroadPhaseLayerFilter` |
| `ObjectLayerFilter` | `ShouldCollide(ObjectLayer)` (`ObjectLayer.h:33`) | `DefaultObjectLayerFilter`, `SpecifiedObjectLayerFilter` |
| `BodyFilter` | `ShouldCollide(BodyID)` + `ShouldCollideLocked(const Body&)` (`J/Body/BodyFilter.h:22-28`) | `IgnoreSingleBodyFilter`, `IgnoreMultipleBodiesFilter`, `IgnoreSingleBodyFilterChained` |
| `ShapeFilter` | `ShouldCollide(shape2, subid2)` and `(shape1, subid1, shape2, subid2)` (`ShapeFilter.h:26,39`); `mBodyID2` is set during queries | `ReversedShapeFilter` |
| `SimShapeFilter` | `ShouldCollide(body1, shape1, subid1, body2, shape2, subid2)` (`SimShapeFilter.h:33`) | filters sub shapes during **simulation** (`PhysicsSystem::SetSimShapeFilter`); used for LOD shapes (`AR:661-669`) |

**Internal edge removal for queries**: `CollideShapeWithInternalEdgeRemoval` /
`InternalEdgeRemovingCollector` (`J/Collision/InternalEdgeRemovingCollector.h`) voids contacts on
edges/vertices shared with an already-reported face (vertex tolerance `mVertexToleranceSq`).

**CollideSoftBodyVertices** (`Shape.h:328`, `CollideSoftBodyVertexIterator.h:101-107`): for each
soft-body vertex (position, inverse mass), each shape finds the closest collision plane and
updates `mCollisionPlane`, `mLargestPenetration`, `mCollidingShapeIndex` if deeper. Oracle:
`UT/HeightFieldShapeTests.cpp:849`.

**Algorithms** behind the queries: GJK closest point / ray cast, EPA penetration depth, convex hull
builder, clip-polygon manifold (`Jolt/Geometry/`, `J/Collision/ManifoldBetweenTwoFaces.cpp`),
dedicated sphere-vs-triangles and convex-vs-triangles paths (`CollideSphereVsTriangles`,
`CollideConvexVsTriangles`, `CastSphereVsTriangles`, `CastConvexVsTriangles`).

Oracles: `UT/RayShapeTests.cpp:399-558`, `UT/CollidePointTests.cpp:104-345`,
`UT/CollideShapeTests.cpp:49-625` (incl. `:520 BoxVsConvexHullNoConvexRadius`, `:574/599 Large
separation distance`), `UT/CastShapeTests.cpp:131-720` (incl. `:223 PenetrationDepthOrdering`,
`:302 DeepestPenetrationAtFraction0`, `:504 ClosestHitPerBodyCollisionCollector`, `:602
Cast2DBoxVsBox`, `:655 ExtraConvexRadius`, `:720 InitiallyIntersecting`),
`UT/ConvexVsTrianglesTest.cpp:353-368`, `UT/ActiveEdgesTests.cpp:116-186`,
`UG/GJKTests.cpp:23-241`, `UG/EPATests.cpp:126-202`, `UG/ClosestPointTests.cpp:50-95`,
`UG/RayAABoxTests.cpp:11`, `UT/BroadPhaseTests.cpp:17`. Samples: the SamplesApp probe tool covers
every query type (`Samples/SamplesApp.h:163-181`: Ray, RayCollector, CollidePoint, CollideShape,
CollideShapeWithInternalEdgeRemoval, CastShape, CollideSoftBody, TransformedShape, GetTriangles,
BroadPhase Ray/Box/Sphere/Point/OrientedBox/CastBox), SA:413-414 (broadphase), SA:427-433
(convex collision).

### 2.1 Broad phase and layers

- `ObjectLayer` is uint16 / uint32 / uint64 (`JPH_OBJECT_LAYER_BITS`, `J/Collision/ObjectLayer.h:13-23`;
  64-bit is new in this snapshot). `BroadPhaseLayer` is uint8.
- `BroadPhaseLayerInterface` maps ObjectLayer → BroadPhaseLayer; `ObjectVsBroadPhaseLayerFilter`
  and `ObjectLayerPairFilter` decide what can collide. Stock implementations:
  `BroadPhaseLayerInterfaceTable` / `ObjectVsBroadPhaseLayerFilterTable` /
  `ObjectLayerPairFilterTable` (layer-pair table), and the `*Mask` trio (group/mask bits: collide
  if `g1 & m2 && g2 & m1`; broadphase layer = first whose include/exclude masks match, else last;
  `ObjectLayerPairFilterMask.h:11-24`, `BroadPhaseLayerInterfaceMask.h:12-16`).
- `BroadPhaseQuadTree` (one 4-ary AABB tree per broadphase layer, lock-free node widening while
  bodies move, background rebuild of a tight tree each step, `AR:579-595`) and
  `BroadPhaseBruteForce` (reference). `PhysicsSystem::OptimizeBroadPhase` rebuilds after bulk adds.
- Broadphase queries are **not deterministic** (widened boxes), narrowphase results are but their
  order is not (`AR:806-807`).

Oracles: `UT/ObjectLayerPairFilterTableTests.cpp:13,107`, `UT/ObjectLayerPairFilterMaskTests.cpp:18,84`,
`UT/PhysicsTests.cpp:1412 TestPhysicsBroadPhaseLayers`, `:2374 TestOptimizeBroadPhase`,
`UT/BroadPhaseTests.cpp:17`; SA:146 (Change Object Layer), SA:413-414.

### 2.2 Collision groups

`CollisionGroup { mGroupFilter, mGroupID = cInvalidGroup, mSubGroupID = cInvalidSubGroup }`
(`J/Collision/CollisionGroup.h:104-106`). `CanCollide` calls the first non-null group filter
(`:83-92`). `GroupFilterTable` (`GroupFilterTable.h:96-112`): invalid group → collide; different
group → collide; same group but different filter → no; same sub group → no; otherwise lookup in a
symmetric N×N bit table (`EnableCollision/DisableCollision(sub1, sub2)`). Used by ragdolls
(§9). Oracles: `UT/CollisionGroupTests.cpp:11,26`, `UT/RagdollTests.cpp:181`.

---

## 3. Bodies

`BodyCreationSettings` (`J/Body/BodyCreationSettings.h:84-125`):

| Field | Default | Notes |
|---|---|---|
| `mPosition`, `mRotation` | 0, identity | position of body (not COM) |
| `mLinearVelocity`, `mAngularVelocity` | 0 | world space, of COM |
| `mUserData` | 0 | uint64 |
| `mObjectLayer` | 0 | |
| `mCollisionGroup` | none | §2.2 |
| `mMotionType` | `Dynamic` | `EMotionType {Static, Kinematic, Dynamic}` (`MotionType.h`) |
| `mAllowedDOFs` | `All` | bit flags TranslationX/Y/Z, RotationX/Y/Z, `Plane2D = TX|TY|RZ`; `None` is invalid (`AllowedDOFs.h`) |
| `mAllowDynamicOrKinematic` | false | create MotionProperties for a static body so it can later change motion type |
| `mIsSensor` | false | §3.3 |
| `mCollideKinematicVsNonDynamic` | false | kinematic generates contacts vs kinematic/static |
| `mUseManifoldReduction` | true | merge coplanar manifolds from different sub shapes |
| `mApplyGyroscopicForce` | false | Dzhanibekov effect |
| `mMotionQuality` | `Discrete` | or `LinearCast` (§3.4) |
| `mEnhancedInternalEdgeRemoval` | false | §4.3 |
| `mAllowSleeping` | true | |
| `mFriction` | 0.2 | |
| `mRestitution` | 0.0 | |
| `mLinearDamping`, `mAngularDamping` | 0.05, 0.05 | `v *= max(0, 1 - c*dt)` (`MotionProperties.inl:143-144`) |
| `mMaxLinearVelocity` | 500 m/s | clamped every integration |
| `mMaxAngularVelocity` | 0.25·π·60 rad/s (≈47.1) | |
| `mGravityFactor` | 1.0 | |
| `mNumVelocityStepsOverride`, `mNumPositionStepsOverride` | 0 (= system default) | island uses the max of its bodies/constraints |
| `mOverrideMassProperties` | `CalculateMassAndInertia` | or `CalculateInertia` (mass given, inertia scaled) or `MassAndInertiaProvided` |
| `mInertiaMultiplier` | 1.0 | applies when inertia is computed |
| `mMassPropertiesOverride` | — | |
| `mShape` / `mShapePtr` | — | settings (serializable) or concrete shape |

### 3.1 Integration (per collision sub-step)

`ApplyForceTorqueAndDragInternal` (`J/Body/MotionProperties.inl:127-149`):
`v = lockDOF(v + dt·(gravityFactor·g + invMass·F))`, `ω += dt·I⁻¹_world·τ`, then linear/angular
damping, then clamp to max velocities. Positions then integrate with the solved velocities
(symplectic Euler). Forces/torques accumulate via `AddForce`(at point), `AddTorque`,
`AddForceAndTorque` and are reset after each `PhysicsSystem::Update`. Impulses (`AddImpulse`
(at point), `AddAngularImpulse`) change velocity immediately. Allowed DOFs are enforced by masking
translation and the inverse inertia (`LockTranslation`, `LockAngular`, `MotionProperties.h:166-186`).

### 3.2 Body API

`Body` (`J/Body/Body.h`): ID, type (rigid/soft), motion type, sensor/manifold/gyroscopic/edge
flags, friction/restitution, velocities (`Set*VelocityClamped`), forces, impulses,
`MoveKinematic(target pos, target rot, dt)` (`:226`, sets velocities so the body reaches the target
in dt), `GetSubmergedVolume`/`ApplyBuoyancyImpulse` (`:234-261`), transforms (`GetPosition`,
`GetCenterOfMassPosition`, `GetWorldTransform`, `GetCenterOfMassTransform`), `GetWorldSpaceBounds`,
`GetTransformedShape`, `GetBodyCreationSettings` and `ApplyBodyCreationSettings` (`:343-353`,
new in 5.6), user data, `sFixedToWorld` dummy body for world-anchored constraints (`AR:486`).

`BodyInterface` (`J/Body/BodyInterface.h`, locking and `NoLock` variants): create/destroy
(`CreateBody`, `CreateBodyWithID`, `CreateBodyWithoutID` + `AssignBodyID`, soft-body variants),
add/remove (`AddBody`, `CreateAndAddBody`, `RemoveBody`, `IsAdded`), **batch add**
(`AddBodiesPrepare` → `AddBodiesFinalize`/`AddBodiesAbort`, `:124-133`, builds a broadphase
sub-tree off-thread), activation (`ActivateBody(ies)`, `ActivateBodiesInAABox`,
`DeactivateBody(ies)`, `:142-146`), `ActivateConstraint`, `CreateConstraint`, shape changes
(`SetShape`, `NotifyShapeChanged` with previous COM, `:169-176`), `SetObjectLayer`, pose/velocity
setters/getters with `EActivation {Activate, DontActivate}`, `MoveKinematic` (`:200`),
`AddForce/Torque/Impulse`, `ApplyBuoyancyImpulse`, `SetMotionType`, `SetMotionQuality`,
`Set/GetFriction/Restitution/GravityFactor/MaxLinear/AngularVelocity`, `SetIsSensor`,
`SetUseManifoldReduction` (invalidates contact cache), `GetInverseInertia`, `GetMaterial`,
`InvalidateContactCache`, `SetUserData`. Body locking: `BodyLockRead/Write`, `BodyLockMulti*`
(`J/Body/BodyLock*.h`).

`BodyID`: 23-bit index + 8-bit sequence number, top bit reserved for the broadphase
(`J/Body/BodyID.h:17-21`); re-use of an index bumps the sequence.

Setting a velocity directly on `Body` does **not** wake it; `BodyInterface` setters do (`AR:419`).
Removing a body does not wake neighbours (use `ActivateBodiesInAABox`).

Oracles: `UT/PhysicsTests.cpp:33-2476` — notably `:55/143` body lock(s), `:195/210/233` BodyID
(sequence, override), `:308` user data, `:350` position, `:378` mass/inertia override, `:453` free
fall (1/2/4 collision steps), `:492` apply force, `:533` apply torque, `:837` move kinematic,
`:1310` activation/deactivation, `:1403` activate during step, `:1562` multiple systems, `:1603`
out of bodies, `:1639` add single bodies, `:1876/1935/1973` allowed DOFs, `:2476` apply body
creation settings; `UT/OffsetCenterOfMassShapeTests.cpp:13-118` (impulse/torque with COM offset).
Samples SA:124-164 (Gravity Factor, Damping, Kinematic, Center Of Mass, Heavy On Light, Change
Motion Type/Quality/Shape/Object Layer, Modify Mass, Activate During Update, Allowed DOFs, 2D
Funnel, Gyroscopic Force).

### 3.3 Sensors

Sensor = body that reports contacts but gets no collision response (`Body.h:72-80`, `AR:400-415`).
Static sensors (cheapest) only detect *active* dynamic/kinematic bodies; contacts are lost when the
other body sleeps. Kinematic/dynamic active sensors also detect sleeping bodies and never sleep.
Sensors vs static bodies require `mCollideKinematicVsNonDynamic` and a kinematic, active sensor.
Sensors are Discrete only. A contact listener can also turn a single contact into a sensor contact
(`ContactSettings::mIsSensor`). Oracles: `UT/SensorTests.cpp:21-682` (dynamic/kinematic vs sensor,
kinematic vs kinematic sensor, sleeping vs static/kinematic sensor, sensor vs sensor, listener
makes sensor (+CCD), sensor vs sub shapes, sensor vs static, `SimCollideBodyVsBody` override),
`UT/PhysicsTests.cpp:1165`, `UT/SoftBodyTests.cpp:906`; SA:158, SA:159, SA:394.

### 3.4 Motion quality / CCD

`LinearCast` (`J/Body/MotionQuality.h`): after integration, if the body moved more than
`mLinearCastThreshold` (0.75) × inner radius, cast the shape (start rotation already applied) from
start to end; on hit, place it at the hit ("time stealing"), allowing penetration of
`mLinearCastMaxPenetration` (0.25) × inner radius (`J/PhysicsSettings.h:56-59`, `AR:671-679`).
Long, fast-spinning bodies can still tunnel. May produce added/persisted callbacks for contacts
that end up not happening. Oracles: `UT/MotionQualityLinearCastTests.cpp:20-381`,
`UT/OffsetCenterOfMassShapeTests.cpp:155`, `UT/ActiveEdgesTests.cpp:314,329`,
`UT/PhysicsDeterminismTests.cpp:127`; SA:142 (High Speed), SA:143.

---

## 4. Contacts

### 4.1 Contact listener

`ContactListener` (`J/Collision/ContactListener.h:95-144`), called from multiple threads with all
bodies locked (use `NoLock` interfaces only), serialized per body pair:

| Callback | When | Order of bodies |
|---|---|---|
| `OnContactValidate(b1, b2, baseOffset, CollideShapeResult) → ValidateResult` | after narrow phase, before Added and before the contact constraint is made | b1 motion type ≥ b2 (dynamic > kinematic > static); ties by BodyID |
| `OnContactAdded(b1, b2, ContactManifold, ContactSettings&)` | new sub-shape-pair contact | b1.ID < b2.ID |
| `OnContactPersisted(...)` | contact existed last update | same |
| `OnContactRemoved(SubShapeIDPair)` | contact gone (incl. body went to sleep or was removed) | same |

`ValidateResult` (`:56`): `AcceptAllContactsForThisBodyPair`, `AcceptContact`, `RejectContact`,
`RejectAllContactsForThisBodyPair`. Discrete bodies get at most one Added/Persisted/Removed per
sub-shape pair per collision step; LinearCast may get Added then Persisted.

`ContactManifold` (`:29-35`): `mBaseOffset`, `mWorldSpaceNormal` (move body 2 out),
`mPenetrationDepth` (negative = speculative), `mSubShapeID1/2`, contact points on 1 and 2
(relative to base offset, up to 64 before reduction; solver keeps ≤ 4,
`ContactConstraintManager.h:81`).

`ContactSettings` (`:43-53`), editable in Added/Persisted: `mCombinedFriction`,
`mCombinedRestitution`, `mInvMassScale1/2 = 1`, `mInvInertiaScale1/2 = 1` (0 = infinite mass, 2 =
half mass), `mIsSensor`, `mRelativeLinearSurfaceVelocity`, `mRelativeAngularSurfaceVelocity`
(conveyor belts; now also used by `EstimateCollisionResponse`).

`PhysicsSystem::WereBodiesInContact(id1, id2)` queries the cache.

Oracles: `UT/ContactListenerTests.cpp:22-679` (elastic/inelastic event sequences,
`WereBodiesInContact`, surface velocity, mass override, infinite mass override, kinematic vs
non-dynamic, zero delta time); SA:155 (Contact Listener), SA:133 (Conveyor Belt), SA:156.
Test helper `UnitTests/LoggingContactListener.h` records the callback stream.

### 4.2 Contact solving semantics

- **Combine functions**: friction default `sqrt(f1·f2)`, restitution default `max(r1, r2)`
  (`J/Constraints/ContactConstraintManager.h:555-556`); override with
  `PhysicsSystem::SetCombineFriction/SetCombineRestitution` (signature gets both bodies and
  SubShapeIDs, so per-material values are possible; `AR:79-103`). Per-triangle friction via
  materials: SA:132.
- **Restitution** only applies if approach speed ≥ `mMinVelocityForRestitution` (1 m/s).
- **Speculative contacts** within `mSpeculativeContactDistance` (0.02 m); **penetration slop**
  `mPenetrationSlop` (0.02 m); Baumgarte 0.2; max position correction per iteration
  `mMaxPenetrationDistance` 0.2 m.
- **Friction model (5.6)**: friction applied once at the average contact point: 2 linear
  constraints bounded by `μ·Σλₙ` and 1 angular constraint bounded by `μ·Σ(dᵢ·λₙᵢ)`
  (`Docs/ReleaseNotes.md`, v5.6.0). Needs ≥ 2 velocity steps.
- **Manifold reduction** merges manifolds of different sub shapes with normals within
  `mContactNormalCosMaxDeltaRotation` (cos 5°); per-body opt-out.
- **Body pair cache**: reuse last frame's manifold if relative motion < 1 mm / 2°
  (`mBodyPairCacheMaxDeltaPositionSq`, `mBodyPairCacheCosMaxDeltaRotationDiv2`); warm-start
  impulses carried if points within 1 cm (`mContactPointPreserveLambdaMaxDistSq`); warm start
  ratio is clamped when dt changes wildly (unreleased fix).
- `EstimateCollisionResponse(b1, b2, manifold, out, settings, minVelForRestitution = 1,
  iterations = 10)` predicts post-impact velocities/impulses (e.g. for impact sounds)
  (`J/Collision/EstimateCollisionResponse.h:37`).

Oracles: `UT/PhysicsTests.cpp:612-1207` (elastic, partially elastic, elastic dynamic, inelastic,
min velocity for restitution, penetration slop ×3, speculative contact cases incl. sensor and
moving away), `:1700 TestOutOfContactConstraints`, `:1726/1772/1829` friction, `:2305
TestSwitchUseManifoldReduction`, `:2410 TestContactsVsSimulationIslands`,
`UT/EstimateCollisionResponseTest.cpp:14`; SA:131 (Friction), SA:135 (Restitution), SA:138-139
(Contact Manifold, Manifold Reduction), SA:151 (Big vs Small).

### 4.3 Ghost collisions / active edges / enhanced internal edge removal

Mesh and heightfield mark edges active/inactive at build (§1.3). Hitting an inactive edge uses the
face normal. `mEnhancedInternalEdgeRemoval` (body or CharacterVirtual) additionally removes
contacts with edges shared inside the **same shape** at runtime (`AR:681-701`);
`PhysicsSettings::mCheckActiveEdges = true`. Oracles: `UT/ActiveEdgesTests.cpp:116-344`; SA:152
(Active Edges), SA:153 (Enhanced Internal Edge Removal).

---

## 5. Constraints

Base: `ConstraintSettings` (`J/Constraints/Constraint.h:64-94`): `mEnabled = true`,
`mConstraintPriority = 0` (higher = solved later = more likely correct; unique priorities make
add-order irrelevant for determinism), `mNumVelocityStepsOverride = 0`,
`mNumPositionStepsOverride = 0`, `mDrawConstraintSize = 1`, `mUserData = 0`;
`SaveBinaryState` / `sRestoreFromBinaryState`. `Constraint` runtime (`:128-207`): `SetEnabled`
(the documented way to implement **breakable constraints**: read `GetTotalLambda*` after a step and
disable when over a threshold, `:149-153`, `AR:557-559`; there is no built-in break),
`SetConstraintPriority`, step overrides, `SetUserData`, `NotifyShapeChanged`, `ResetWarmStart`,
`SaveState/RestoreState`, `GetConstraintSettings` (round-trip to settings), debug draw.
`TwoBodyConstraint` is active when enabled and either body is active and at least one is dynamic
(`TwoBodyConstraint.h:38`). Constraints are not tracked by bodies — remove them before the body.
`EConstraintSpace {LocalToBodyCOM, WorldSpace}` (default WorldSpace; local space is relative to
COM, `Constraint.h:57-61`). Subtypes: Fixed, Point, Hinge, Slider, Distance, Cone, SwingTwist,
SixDOF, Path, Vehicle, RackAndPinion, Gear, Pulley, User1-4 (`:33-54`).

Solver: sequential impulses with warm starting (`AR:731-742`), velocity steps (10) then position
steps (2, Baumgarte 0.2); building blocks in `J/Constraints/ConstraintPart/` (Axis, DualAxis,
Point, AngleConstraint, HingeRotation, RotationEuler, RotationQuat, SwingTwist, Gear,
RackAndPinion, IndependentAxis, AngularFriction, Contact, SpringPart).

### 5.1 Springs and motors

`SpringSettings` (`SpringSettings.h:47-84`): `mMode = FrequencyAndDamping` |
`StiffnessAndDamping` | `MassNormalizedStiffnessAndDamping`; `mFrequency = 0` (Hz; ≤ 0 → hard
limit) / `mStiffness` (union); `mDamping = 0` (ratio, or N·s/m, or 1/s). Valid frequencies
(0, ½·sim rate]; damping 0 still loses energy (symplectic Euler) (`AR:539-555`).

`MotorSettings` (`MotorSettings.h:40-80`): `mSpringSettings = {FrequencyAndDamping, 2 Hz, 1}`,
`mMin/MaxForceLimit = ∓FLT_MAX`, `mMin/MaxTorqueLimit = ∓FLT_MAX`; `EMotorState {Off, Velocity,
Position, PositionAndVelocity}` where force = `k(x* − x) + c(v* − v)` (Position uses v* = 0;
Velocity = infinite damping limited by force/torque) (`AR:495-517`).

### 5.2 Constraint catalogue

| Constraint | Settings (defaults) | DOFs removed / behavior | Runtime API (selection) | Oracles |
|---|---|---|---|---|
| **Fixed** (`FixedConstraint.h:26-39`) | `mSpace`, `mAutoDetectPoint = false` (world space only: fix current relative pose), `mPoint1/2`, `mAxisX1/Y1`, `mAxisX2/Y2` | all 6 | `GetTotalLambdaPosition/Rotation` | SA:196 |
| **Point** (`PointConstraint.h:25-32`) | `mSpace`, `mPoint1/2` | 3 translation (ball joint) | `SetPoint1/2`, `GetTotalLambdaPosition` | SA:190 |
| **Distance** (`DistanceConstraint.h:25-40`) | `mPoint1/2`, `mMinDistance = mMaxDistance = -1` (negative → current distance, world space only), `mLimitsSpringSettings` | 1 (stick/rope between limits, soft via spring) | `SetDistance(min,max)`, `SetLimitsSpringSettings` | `UT/DistanceConstraintTests.cpp:13 TestDistanceSpring`; SA:191, SA:206 (Spring) |
| **Hinge** (`HingeConstraint.h:28-57`) | `mPoint1/2`, `mHingeAxis1/2 = Y`, `mNormalAxis1/2 = X`, `mLimitsMin/Max = ∓π`, `mLimitsSpringSettings`, `mMaxFrictionTorque = 0`, `mMotorSettings` | 5 (rotation about hinge axis free); limits in [−π, π] | `SetMotorState`, `SetTargetAngularVelocity`, `SetTargetAngle`, `SetLimits`, `GetCurrentAngle`, `GetTotalLambdaPosition/RotationHinge/RotationLimits/Motor` | `UT/HingeConstraintTests.cpp:14 TestHingeSpring`; SA:192-193 |
| **Slider** (prismatic) (`SliderConstraint.h:32-59`) | `mAutoDetectPoint`, `mPoint1/2`, `mSliderAxis1/2 = X`, `mNormalAxis1/2 = Y`, `mLimitsMin/Max = ∓FLT_MAX`, `mLimitsSpringSettings`, `mMaxFrictionForce = 0`, `mMotorSettings` | 5 (translation along axis free) | `SetMotorState`, `SetTargetVelocity`, `SetTargetPosition`, `SetLimits`, `GetCurrentPosition`, lambdas | `UT/SliderConstraintTests.cpp:15-510` (limits min/max, drive velocity static/dynamic, drive position, friction, all motion-type pairs, reference frame, spring, constraints vs islands); SA:194-195 |
| **Cone** (`ConeConstraint.h:26-37`) | `mPoint1/2`, `mTwistAxis1/2 = X`, `mHalfConeAngle = 0` | point + `t1·t2 ≥ cos θ` (twist free) | `SetHalfConeAngle` | SA:197 |
| **SwingTwist** (`SwingTwistConstraint.h:32-60`) | `mPosition1/2`, `mTwistAxis1/2 = X`, `mPlaneAxis1/2 = Y`, `mSwingType = Cone` (`Pyramid` allows asymmetric), `mNormalHalfConeAngle = mPlaneHalfConeAngle = 0`, `mTwistMinAngle = mTwistMaxAngle = 0`, `mMaxFrictionTorque = 0`, `mSwingMotorSettings`, `mTwistMotorSettings` | point + swing (elliptic cone or pyramid) + twist limits; shoulder joint | `SetSwingMotorState`, `SetTwistMotorState`, `SetTargetOrientationCS/BS`, `SetTargetAngularVelocityCS` | SA:198-200 (incl. friction) |
| **SixDOF** (`SixDOFConstraint.h:24-97`) | `mPosition1/2`, `mAxisX1/Y1`, `mAxisX2/Y2`, `mMaxFriction[6] = 0`, `mSwingType = Cone`, `mLimitMin[6] = −FLT_MAX`, `mLimitMax[6] = FLT_MAX`, `mLimitsSpringSettings[3]` (translation only), `mMotorSettings[6]`; helpers `MakeFreeAxis`, `MakeFixedAxis`, `SetLimitedAxis` (min > max → fixed) | per-axis free/limited/fixed; rotation X ∈ [−π, π] asymmetric; Y/Z cone (symmetric, [0, π]) or pyramid | `SetMotorState(axis)`, `SetTargetVelocityCS`, `SetTargetAngularVelocityCS`, `SetTargetPositionCS`, `SetTargetOrientationCS/BS`, `SetTranslationLimits`, `SetRotationLimits`, `SetMaxFriction` | `UT/SixDOFConstraintTests.cpp:14,92,142` (spring, motor velocity acceleration, locked rotation); SA:201, SA:352 (car with SixDOF) |
| **Path** (`PathConstraint.h:53-71`) | `mPath` (`PathConstraintPath`), `mPathPosition`, `mPathRotation`, `mPathFraction = 0`, `mMaxFrictionForce = 0`, `mPositionMotorSettings`, `mRotationConstraintType = Free` (`ConstrainAroundTangent/Normal/Binormal`, `ConstrainToPath`, `FullyConstrained`) | body 2 slides along a path attached to body 1 | `SetPath`, `SetPositionMotorState`, `SetTargetVelocity`, `SetTargetPathFraction`, `GetPathFraction` | `UT/PathConstraintTests.cpp:14 TestPathConstraintPathHermite`; SA:202 |
| — `PathConstraintPath` (`PathConstraintPath.h:19-72`) | abstract: `GetPathMaxFraction`, `GetClosestPoint(pos, hint)`, `GetPointOnPath(fraction) → pos, tangent, normal, binormal`, `IsLooping` | | | |
| — `PathConstraintPathHermite` | `AddPoint(position, tangent, normal)`; looping joins last→first | cubic Hermite spline | | |
| **Gear** (`GearConstraint.h:34-43`) | `mHingeAxis1/2 = X`, `mRatio = 1`; `SetRatio(teeth1, teeth2)` → teeth2/teeth1 | `rot1 = −ratio·rot2`; use together with 2 hinges; `SetConstraints(hinge1, hinge2)` fixes drift | `GetTotalLambda` | SA:204 (fix for wrong torque on body 2 is in this snapshot) |
| **RackAndPinion** (`RackAndPinionConstraint.h:36-45`) | `mHingeAxis = X`, `mSliderAxis = X`, `mRatio = 1`; `SetRatio(teethRack, rackLength, teethPinion) = 2π·teethRack/(rackLength·teethPinion)` | body 1 pinion (hinge), body 2 rack (slider): `pinionRot = ratio·rackTrans` | `SetConstraints(hinge, slider)` | SA:203 |
| **Pulley** (`PulleyConstraint.h:30-51`) | `mBodyPoint1/2`, `mFixedPoint1/2` (world), `mRatio = 1`, `mMinLength = 0`, `mMaxLength = -1` (−1 → current) | `min ≤ |p1−f1| + ratio·|p2−f2| ≤ max` (rope / block and tackle) | `SetLength(min,max)`, `GetCurrentLength` | SA:205 |
| **Vehicle** | §7 | | | |

Cross-cutting oracles: `UT/SliderConstraintTests.cpp:510 TestConstraintsVsSimulationIslands`,
`UT/PhysicsTests.cpp:328 TestPhysicsConstraintUserData`, `UT/PhysicsDeterminismTests.cpp:185
TestGridOfBoxesConstrained`, `UT/RagdollTests.cpp:164` (priorities); SA:207 (Constraint
Singularity), SA:208 (Constraint vs COM change), SA:209 (Constraint Priority).

---

## 6. Characters

`CharacterBaseSettings` (`J/Character/CharacterBase.h:33-49`): `mUp = Y`, `mSupportingVolume =
Plane(Y, -1e10)` (contacts behind the plane can support; default accept all), `mMaxSlopeAngle =
50°`, `mEnhancedInternalEdgeRemoval = false`, `mShape` (bottom at origin, usually capsule).
`EGroundState {OnGround, OnSteepGround, NotSupported, InAir}`; `IsSupported()` = OnGround or
OnSteepGround; `IsSlopeTooSteep(normal)`; ground position/normal/velocity/material/body/sub-shape
getters (`CharacterBase.h:65-104`).

### 6.1 Character (rigid body)

`CharacterSettings` (`Character.h:27-39`): `mLayer = 0`, `mMass = 80`, `mFriction = 0.2`,
`mGravityFactor = 1`, `mAllowedDOFs = TranslationX|Y|Z` (no rotation). Simulated as a normal
dynamic body; call `PostSimulation(maxSeparationDistance)` after each update to refresh ground
contacts; `SetLinearVelocity`, `SetShape(shape, maxPenetrationDepth)` (when depth ≠ FLT_MAX, refuses the switch if the new shape
would collide), `SetLayer` (`Character.h:74-126`). Cheap; meant for simple AI (`AR:707`). Oracle: SA:325
(no unit tests).

### 6.2 CharacterVirtual (collide-and-slide)

`CharacterVirtualSettings` (`CharacterVirtual.h:34-68`): `mID` (deterministic `CharacterID`),
`mMass = 70`, `mMaxStrength = 100` N (max push force on dynamic bodies), `mShapeOffset = 0`,
`mBackFaceMode = CollideWithBackFaces`, `mPredictiveContactDistance = 0.1`,
`mMaxCollisionIterations = 5`, `mMaxConstraintIterations = 15`, `mMinTimeRemaining = 1e-4`,
`mCollisionTolerance = 1e-3`, `mCharacterPadding = 0.02`, `mMaxNumHits = 256`,
`mHitReductionCosMaxAngle = 0.999`, `mPenetrationRecoverySpeed = 1.0`, `mInnerBodyShape` (optional
inner rigid body that follows the character so sensors/raycasts/LinearCast bodies see it),
`mInnerBodyIDOverride`, `mInnerBodyLayer = 0`.

Behavior: not in the broadphase; `Update(dt, gravity, filters…)` gathers contacts with
`CollideShape` (predictive distance), solves a small velocity constraint system against contact
planes (sliding along walls), casts along the resulting displacement, iterates, pushes dynamic
bodies with impulses bounded by `mMaxStrength`, inherits ground velocity (moving platforms,
`UpdateGroundVelocity`). Steep-slope detection is "enhanced" (a funnel of steep slopes still
counts as ground). `CancelVelocityTowardsSteepSlopes`. `WalkStairs(dt, stepUp, stepForward,
stepForwardTest, stepDownExtra, …)` (`:414`), `CanWalkStairs`, `StickToFloor(stepDown, …)`
(`:426`), `ExtendedUpdate(dt, gravity, ExtendedUpdateSettings, …)` combines them (`:429-451`;
defaults: stick-to-floor step down (0,−0.5,0), stair step up (0,0.4,0), min step forward 0.02,
step forward test 0.15, cos forward contact angle cos 75°, step down extra 0). `RefreshContacts`,
`SetShape(shape, maxPenetrationDepth, …)`, `SetInnerBodyShape`, `GetActiveContacts`,
`HasCollidedWith(body | character)`, local coordinate frame support (space ships, planets).

`CharacterContactListener` (`:155-213`): `OnAdjustBodyVelocity`, `OnContactValidate`,
`OnContactAdded`, `OnContactPersisted`, `OnContactRemoved`, `OnCharacterContactValidate/Added/
Persisted/Removed`, `OnContactSolve`, `OnCharacterContactSolve`; `CharacterContactSettings
{mCanPushCharacter = true, mCanReceiveImpulses = true}`. Sensor contacts for CharacterVirtual go
through this listener, not `ContactListener`. Character vs character: `CharacterVsCharacterCollision`
interface with `CharacterVsCharacterCollisionSimple` (list of characters) (`:219-246`).

Oracles: `UT/CharacterVirtualTests.cpp:197-827` (falling & jumping, moving on slope, stick to
floor, walk stairs, rotating platform, moving platform up, contact point limit, stair walk along
wall, initially intersecting ×2, character vs character); helper
`UnitTests/LoggingCharacterContactListener.h`. Samples SA:325-329 (Character, Character Virtual,
vs Space Ship, vs Planet, Character Gathering).

---

## 7. Vehicles

`VehicleConstraint` is a constraint on one body **and** a `PhysicsStepListener`
(`J/Vehicle/VehicleConstraint.h`). Settings (`:25-36`): `mUp = (0,1,0)`, `mForward = (0,0,1)`
(body local), `mMaxPitchRollAngle = π`, `mWheels`, `mAntiRollBars`, `mController`. Runtime:
`SetVehicleCollisionTester` (`:80`), `SetPreStepCallback`, `SetPostCollideCallback`,
`SetPostStepCallback` (`:99-111`), `OverrideGravity` (`:114`), `GetWheelWorldTransform`
(`:164`), wheel contact info. Auto-disabled when the body is not in the system.

`WheelSettings` (`Wheel.h:25-41`): `mPosition`, `mSuspensionForcePoint`, `mSuspensionDirection =
(0,−1,0)`, `mSteeringAxis = (0,1,0)`, `mWheelUp = (0,1,0)`, `mWheelForward = (0,0,1)` (camber/toe),
`mSuspensionMinLength = 0.3`, `mSuspensionMaxLength = 0.5`, `mSuspensionPreloadLength = 0`,
`mSuspensionSpring = {FrequencyAndDamping, 1.5 Hz, 0.5}`, `mRadius = 0.3`, `mWidth = 0.1`,
`mEnableSuspensionForcePoint = false`.

`VehicleAntiRollBar` (`VehicleAntiRollBar.h:26-28`): `mLeftWheel = 0`, `mRightWheel = 1`,
`mStiffness = 1000`.

**VehicleCollisionTester** (`VehicleCollisionTester.h`): `VehicleCollisionTesterRay(layer, up = Y,
maxSlope = 80°)` (`:94`), `VehicleCollisionTesterCastSphere(layer, radius, up, maxSlope)` (`:116`),
`VehicleCollisionTesterCastCylinder(layer, convexRadiusFraction = 0.1)` (`:137`).

**WheeledVehicleController** (`WheeledVehicleController.h`): settings `mEngine`, `mTransmission`,
`mDifferentials`, `mDifferentialLimitedSlipRatio = 1.4`; input `SetDriverInput(forward ∈[−1,1],
right ∈[−1,1], brake ∈[0,1], handBrake ∈[0,1])` (`:105`); `SetTireMaxImpulseCallback` (`:149-151`,
custom tire model). `WheelSettingsWV`: `mInertia = 0.9`, `mAngularDamping = 0.2`,
`mMaxSteerAngle = 70°`, `mLongitudinalFriction` curve (slip ratio → μ, default (0,0) (0.06,1.2)
(0.2,1.0)), `mLateralFriction` curve (slip angle deg → μ, default (0,0) (3,1.2) (20,1.0))
(`WheeledVehicleController.cpp:48-55`), `mMaxBrakeTorque = 1500`, `mMaxHandBrakeTorque = 4000`.

- `VehicleEngineSettings` (`VehicleEngine.h:34-39`): `mMaxTorque = 500`, `mMinRPM = 1000`,
  `mMaxRPM = 6000`, `mNormalizedTorque` curve (default (0,0.8) (0.66,1) (1,0.8),
  `VehicleEngine.cpp:28-30`), `mInertia = 0.5`, `mAngularDamping = 0.2`.
- `VehicleTransmissionSettings` (`VehicleTransmission.h:33-41`): `mMode = Auto` (or `Manual`),
  `mGearRatios = {2.66, 1.78, 1.3, 1.0, 0.74}`, `mReverseGearRatios = {−2.90}`, `mSwitchTime =
  0.5`, `mClutchReleaseTime = 0.3`, `mSwitchLatency = 0.5`, `mShiftUpRPM = 4000`, `mShiftDownRPM =
  2000`, `mClutchStrength = 10` (torque = strength × (ω_engine − avg ω_wheels)).
- `VehicleDifferentialSettings` (`VehicleDifferential.h:31-36`): `mLeftWheel = mRightWheel = −1`
  (−1 = none), `mDifferentialRatio = 3.42`, `mLeftRightSplit = 0.5`, `mLimitedSlipRatio = 1.4`,
  `mEngineTorqueRatio = 1`.

**MotorcycleController** (extends wheeled; `MotorcycleController.h:24-40`): `mMaxLeanAngle = 45°`,
`mLeanSpringConstant = 5000`, `mLeanSpringDamping = 1000`, `mLeanSpringIntegrationCoefficient =
0`, `…Decay = 4`, `mLeanSmoothingFactor = 0.8`.

**TrackedVehicleController** (`TrackedVehicleController.h`): `mEngine`, `mTransmission`,
`mTracks[2]`; `VehicleTrackSettings` (`VehicleTrack.h:35-40`): `mDrivenWheel`, `mWheels`,
`mInertia = 10`, `mAngularDamping = 0.5`, `mMaxBrakeTorque = 15000`, `mDifferentialRatio = 6`;
`WheelSettingsTV`: `mLongitudinalFriction = 4`, `mLateralFriction = 2`; input
`SetDriverInput(forward, leftRatio, rightRatio, brake)` (ratios ≠ 0, `:91`).

`LinearCurve` (`Jolt/Core/LinearCurve.h`) is the piecewise-linear curve type (oracle
`UnitTests/Core/LinearCurveTest.cpp`).

Oracles: `UT/WheeledVehicleTests.cpp:151 TestBasicWheeledVehicle`, `:256 TestLSDifferential`;
SA:349-353 (Car, Motorcycle, Tank, Car via SixDOF, Vehicle Stress Test).

---

## 8. Soft bodies

Created via `SoftBodySharedSettings` (shared, immutable while in use) +
`SoftBodyCreationSettings` + `BodyInterface::CreateAndAddSoftBody`; the body is a `Body` with
`IsSoftBody()`, state in `SoftBodyMotionProperties` (`AR:425-435`).

`SoftBodyCreationSettings` (`J/SoftBody/SoftBodyCreationSettings.h:49-75`): `mSettings`,
`mPosition`, `mRotation`, `mUserData`, `mObjectLayer`, `mCollisionGroup`, `mNumIterations = 5`,
`mLinearDamping = 0.1`, `mMaxLinearVelocity = 500`, `mRestitution = 0`, `mFriction = 0.2`,
`mPressure = 0` (n·R·T), `mGravityFactor = 1`, `mVertexRadius = 0`, `mUpdatePosition = true`,
`mMakeRotationIdentity = true`, `mAllowSleeping = true`, `mFacesDoubleSided = false`.

`SoftBodySharedSettings` (`SoftBodySharedSettings.h`):

| Element | Fields (defaults) | Meaning |
|---|---|---|
| `Vertex` (`:135-137`) | `mPosition`, `mVelocity`, `mInvMass = 1` | inv mass 0 = kinematic/pinned vertex |
| `Face` (`:150-153`) | 3 vertices, `mMaterialIndex = 0` | collision + pressure surface; degenerate rejected |
| `Edge` (`:169-170`) | 2 vertices, `mRestLength = 1`, `mCompliance = 0` | XPBD distance (stretch/shear/distance-bend) |
| `DihedralBend` (`:203`) | 4 vertices, `mCompliance`, rest angle | bend between two triangles |
| `Volume` (`:220-221`) | 4 vertices (tetrahedron), `mSixRestVolume`, `mCompliance` | volume preservation |
| `Skinned` (`:279-283`) | `mVertex`, weights (`SkinWeight {mInvBindIndex, mWeight}`), `mMaxDistance = FLT_MAX` (0 = hard skin), `mBackStopDistance = FLT_MAX`, `mBackStopRadius = 40` | keep vertex within sphere around skinned position and outside back-stop sphere (`AR:447-455`) |
| `InvBind` (`:234`) | `mJointIndex`, inverse bind matrix | |
| `LRA` (`:302`) | 2 vertices, `mMaxDistance` | long-range attachment (max distance to a kinematic vertex) |
| `RodStretchShear` (`:324-326`) | 2 vertices, `mLength`, `mCompliance` | Cosserat rod segment |
| `RodBendTwist` (`:340`) | 2 rods, `mCompliance`, rest Darboux | Cosserat bend/twist between rods |
| `mMaterials` | `{PhysicsMaterial::sDefault}` | |

Builders: `CreateConstraints(VertexAttributes*, n, EBendType = Distance, angleTolerance = 8°)`
(`:57`; `VertexAttributes {mCompliance = 0, mShearCompliance = 0, mBendCompliance = FLT_MAX,
mLRAType = None, mLRAMaxDistanceMultiplier = 1}`, `:45-49`; `EBendType {None, Distance,
Dihedral}`; `ELRAType {None, EuclideanDistance, GeodesicDistance}`), `CalculateEdgeLengths`,
`CalculateRodProperties`, `CalculateLRALengths(multiplier)`, `CalculateBendConstraintConstants`,
`CalculateVolumeConstraintVolumes`, `CalculateSkinnedConstraintNormals`, `Optimize` (reorders
constraints into parallel update groups + one sequential group, returns remap tables; `:83-96`),
`SaveBinaryState/RestoreBinaryState`, `SaveWithMaterials`.

**Simulation** (`SoftBodyMotionProperties.cpp`): XPBD with sub-steps — `dt_sub = dt /
mNumIterations` (`:952-953`); each iteration: `ApplyPressure`, `IntegratePositions` (`:962-966`),
then per update group: volume → dihedral bend → skin → edge → rod stretch-shear → rod bend-twist →
LRA (`:1037-1054`), then `ApplyCollisionConstraintsAndUpdateVelocities`; finally
`UpdateSoftBodyState` / `UpdateRigidBodyVelocities` (two-way coupling with rigid bodies).
Collision: `DetermineCollidingShapes` (broadphase + `CollideSoftBodyVertices` per shape, §2),
`DetermineCollisionPlanes`, `DetermineSensorCollisions`. Runtime API: `GetVertices`,
`SetNumIterations`, `SetPressure`, `SetEnableSkinConstraints`, `SetSkinnedMaxDistanceMultiplier`,
`SetVertexRadius`, `SkinVertices(com_xform, joints, n, hardSkinAll, alloc)` (`:141`),
`CustomUpdate(dt, body, system)` (`:166`, step outside `PhysicsSystem::Update`), `AddForce` on the
body (applies to all vertices).

`SoftBodyContactListener` (`SoftBodyContactListener.h:45-52`): `OnSoftBodyContactValidate(soft,
other, SoftBodyContactSettings&) → {AcceptContact, RejectContact}` with `mInvMassScale1/2`,
`mInvInertiaScale2`, `mIsSensor`; `OnSoftBodyContactAdded(soft, SoftBodyManifold)` (per-vertex
contact info after the step) (`AR:437-445`).

Limits (`AR:457-465`): no soft-vs-soft collision; torque/velocity setters and impulses have no
effect; no buoyancy; constraints cannot attach to soft bodies (pin vertices with inv mass 0 and
drive them by velocity); combine functions receive an empty SubShapeID.

`SoftBodyCreator` (`Samples/Utils/SoftBodyCreator.h:16-25`): `CreateCloth`,
`CreateClothWithFixatedCorners`, `CreateSphere` (hollow) — sample-only helpers, useful as test
fixtures.

Oracles: `UT/SoftBodyTests.cpp:198-945` (bend constraint, apply force, linear-cast sphere vs soft
body, LRA, Cosserat rods, skinned constraints, pressure, shared settings save/restore, state
save/restore, custom update, vs sensor, vs convex hull); helper
`UnitTests/LoggingSoftBodyContactListener.h`. Samples SA:377-394 (vs shapes, vs fast moving,
friction, restitution, pressure, gravity factor, force, kinematic, update position, stress, vertex
radius, contact listener, custom update, LRA, bend, skinned, Cosserat rod, sensor).

---

## 9. Skeleton and ragdoll

`Jolt/Skeleton/`: `Skeleton` (joints with name + parent; `AddJoint`, `GetJointIndex`,
`CalculateParentJointIndices`, `AreJointsCorrectlyOrdered`), `SkeletonPose` (per-joint
translation/rotation, root offset, `CalculateJointMatrices`, `CalculateJointStates`,
`CalculateLocalSpaceJointMatrices`), `SkeletalAnimation` (keyframes, looping, `Sample`,
`ScaleJoints`), `SkeletonMapper` (`SkeletonMapper.h:12-74`: maps a low-detail ragdoll skeleton to a
high-detail animation skeleton and back: 1-on-1 mappings, chains with unmappable intermediate
joints, unmapped joints, locked translations; default name-equality predicate).

`RagdollSettings` (`J/Ragdoll/Ragdoll.h:20-132`): `mSkeleton`, `mParts` (each a
`BodyCreationSettings` + `mToParent` TwoBodyConstraintSettings, null for root),
`mAdditionalConstraints` (body index pairs + constraint). Functions: `Stabilize()` (limit
parent/child mass ratio to [0.8, 1.2] and raise parent inertia to ≥ sum of children, capped ×2;
based on Strunk "Stop my constraints from blowing up", `Ragdoll.cpp:53-179`),
`CalculateConstraintPriorities(base)` (leaves lower than root), `DisableParentChildCollisions(
jointMatrices = null, minSeparation)` (creates a `GroupFilterTable`, sub group = joint index,
disables parent/child and optionally initially-overlapping pairs), `SaveBinaryState(saveShapes,
saveGroupFilter)` / `sRestoreFromBinaryState`, `CreateRagdoll(groupID, userData, system)` (null when
out of bodies), body↔constraint index maps.

`Ragdoll` runtime: `AddToPhysicsSystem`, `RemoveFromPhysicsSystem`, `Activate`, `IsActive`,
`SetGroupID`, `SetPose` (teleport), `GetPose`, `ResetWarmStart`, `DriveToPoseUsingKinematics(pose,
dt)` (sets velocities to reach pose), `DriveToPoseUsingMotors(pose)` and the position+velocity
variant `(prevPose, pose, dt)` (new in 5.6), `SetLinearAndAngularVelocity`, `SetLinearVelocity`,
`AddLinearVelocity`, `AddImpulse`, `GetRootTransform`, `GetWorldSpaceBounds`.

Oracles: `UT/RagdollTests.cpp:81-550` (stabilize: no joints / normal / static root, constraint
priorities, disable parent-child collisions, save/restore, out of bodies, life cycle, set/get pose,
drive to pose with kinematics, with motors). Samples SA:303-313 (create, load, load/save
text/binary, kinematic, soft keyframed, powered rig, skeleton mapper, rig pile, big world).

---

## 10. Other subsystems

### 10.1 Buoyancy / water

`Body::GetSubmergedVolume(surfacePos, surfaceNormal, out total, out submerged, out
relCenterOfBuoyancy)` and `ApplyBuoyancyImpulse(surfacePos, surfaceNormal, buoyancy (1 = neutral,
<1 sinks, >1 floats), linearDrag (~0.5), angularDrag (~0.01), fluidVelocity, gravity, dt) → bool`
(+ variant taking precomputed volumes) (`J/Body/Body.h:234-261`), also on `BodyInterface`. Shapes
compute submerged volume by plane clipping (`PolyhedronSubmergedVolumeCalculator.h`). There is no
wind/water field system; fluid velocity is an input. Oracles: `UT/ShapeTests.cpp:454
TestGetSubmergedVolume`, `UT/ConvexHullShapeTests.cpp:156`; SA:337-338 (Water Shapes, Boat).

### 10.2 State recording, determinism, rollback

- `PhysicsSystem::SaveState(StateRecorder&, EStateRecorderState = All, const StateRecorderFilter*
  = null)` / `RestoreState(...)`; `SaveBodyState`/`RestoreBodyState`. `EStateRecorderState {None,
  Global, Bodies, Contacts, Constraints, All}` (`J/StateRecorder.h:20-30`); `StateRecorderFilter`
  (`:78-101`: `ShouldSaveBody`, `ShouldSaveConstraint`, `ShouldSaveContact`,
  `ShouldRestoreContact`). `StateRecorderImpl` is an in-memory stream; `SetValidating(true)` makes
  restore compare instead of overwrite (determinism checks, `:121`). Only state the simulation
  changes is saved (positions, velocities, sleep, contacts cache, constraint impulses, …); adding
  or removing bodies/constraints between save and restore is unsupported (`AR:840-844`).
- Determinism: same API call order + same binary ⇒ identical results; `CROSS_PLATFORM_DETERMINISTIC`
  gives cross-compiler/OS/arch determinism (~8 % slower); rules: no std trig/sort/heap/hash, precise
  FP, no FMA contraction, consistent FTZ/DAZ (`AR:787-838`). Simulation is now always deterministic
  (`mDeterministicSimulation` removed in this snapshot). `DeterminismLog` (`J/DeterminismLog.h`)
  logs intermediate values. Listener callback order is not deterministic.
- Oracles: `UT/PhysicsDeterminismTests.cpp:100,127,185`, `UT/PhysicsTests.cpp:1998
  TestSelectiveStateSaveAndRestore`, `:2202 TestMultiPartRestoreState`, `UT/RagdollTests.cpp:253`,
  `UT/SoftBodyTests.cpp:813`; Samples "Check Determinism" option.

### 10.3 Serialization

- **Binary state**: `Shape::SaveBinaryState` / `SaveWithChildren` + `sRestoreWithChildren` with
  `ShapeToIDMap`/`MaterialToIDMap` de-duplication; `PhysicsMaterial`, `GroupFilter`,
  `ConstraintSettings`, `PathConstraintPath`, `SoftBodySharedSettings`, `SoftBodyCreationSettings`
  (`SaveWithChildren`), `BodyCreationSettings`, `RagdollSettings`, `Skeleton`, `SkeletalAnimation`,
  `PhysicsScene` all have binary save/restore. Oracles: `UT/ShapeTests.cpp:786`,
  `UT/ConvexHullShapeTests.cpp:278`, `UT/SoftBodyTests.cpp:731`; SA:150 (Load/Save Binary), SA:307.
- **ObjectStream** (`Jolt/ObjectStream/`, optional `JPH_OBJECT_STREAM`): reflection-based text and
  binary object serialization of all `*Settings` classes via `JPH_DECLARE_SERIALIZABLE_*`.
  Oracle `UnitTests/ObjectStream/ObjectStreamTest.cpp:213,238`; SA:148, SA:306.
- **PhysicsScene** (`J/PhysicsScene.h`): bag of body creation settings, soft body settings and
  connected constraints; `AddBody`, `AddSoftBody`, `AddConstraint`, `FromPhysicsSystem`,
  `CreateBodies(system)`, `FixInvalidScales`, `SaveBinaryState`/`sRestoreFromBinaryState`.
  SA:440 (Load Snapshot).

### 10.4 Sleeping and islands

Bodies are grouped into islands (dynamic bodies connected by contacts/constraints; static bodies
are not part of islands; `J/IslandBuilder.h`). An island sleeps when all its bodies have been at
rest for `mTimeBeforeSleep` (0.5 s): rest = 3 test points (COM and the two farthest bounding-box
face centers) moved slower than `mPointVelocitySleepThreshold` (0.03 m/s) (`J/PhysicsSettings.h:95-102`,
`MotionProperties.h:315-345`). Sleeping bodies wake on contact with non-sleeping bodies or via API.
`BodyActivationListener::OnBodyActivated/OnBodyDeactivated(id, userData)`
(`J/Body/BodyActivationListener.h:21-25`). Large islands are split into parallel batches by
`LargeIslandSplitter` (`mUseLargeIslandSplitter = true`). Oracles: `UT/PhysicsTests.cpp:1310,
1403, 2410`; SA:128 (Island). Helper `UnitTests/LoggingBodyActivationListener.h`.

### 10.5 PhysicsSystem and step pipeline

`PhysicsSystem::Init(maxBodies, numBodyMutexes, maxBodyPairs, maxContactConstraints,
BroadPhaseLayerInterface, ObjectVsBroadPhaseLayerFilter, ObjectLayerPairFilter)`
(`J/PhysicsSystem.h:59`); `Update(dt, collisionSteps, TempAllocator*, JobSystem*) →
EPhysicsUpdateError` flags `ManifoldCacheFull`, `BodyPairCacheFull`, `ContactConstraintsFull`
(`:162`, `J/EPhysicsUpdateError.h`). Each update is split into `collisionSteps` sub-steps of
collision + integration (`AR:735-742`). Other API: `SetGravity` (default (0,−9.81,0); Y-up,
right-handed, SI units, dynamic objects 0.1-10 m, `AR:744-750`), `Set/GetPhysicsSettings`,
`AddConstraint(s)`, `RemoveConstraint(s)`, `GetConstraints`, `AddStepListener`,
`SetContactListener`, `SetSoftBodyContactListener`, `SetBodyActivationListener`,
`SetSimShapeFilter`, `SetSimCollideBodyVsBody` (replace body-vs-body narrow phase, default
`sDefaultSimCollideBodyVsBody`, `:100-108`), `GetActiveBodies` (non-deterministic order),
`GetBodies`, `GetBounds`, `OptimizeBroadPhase`, `SaveState/RestoreState`, `DrawBodies`,
`DrawConstraints(Limits/ReferenceFrame)`, stats reporting.

Pipeline jobs (`AR:912-1037`, `J/PhysicsSystem.h` `Job*`): broadphase update prepare/finalize →
step listeners → apply gravity → determine active constraints → build islands from constraints →
find collisions (`ProcessBodyPair`) → setup velocity constraints → finalize islands → set body
island idx → solve velocity constraints → pre-integrate → integrate & clamp velocities →
post-integrate → find CCD contacts → resolve CCD contacts → finalize contact cache / contact removed
callbacks → solve position constraints & update broadphase → soft body prepare / collide / simulate
/ finalize. Single-threaded mode uses the same jobs (relevant to R9.3 wasm32).

`PhysicsSettings` (`J/PhysicsSettings.h:36-123`): `mMaxInFlightBodyPairs = 16384`,
`mStepListenersBatchSize = 8`, `mStepListenerBatchesPerJob = 1`, `mBaumgarte = 0.2`,
`mSpeculativeContactDistance = 0.02`, `mPenetrationSlop = 0.02`, `mLinearCastThreshold = 0.75`,
`mLinearCastMaxPenetration = 0.25`, `mManifoldTolerance = 1e-3`, `mMaxPenetrationDistance = 0.2`,
`mBodyPairCacheMaxDeltaPositionSq = 1e-6`, `mBodyPairCacheCosMaxDeltaRotationDiv2 = cos 1°`,
`mContactNormalCosMaxDeltaRotation = cos 5°`, `mContactPointPreserveLambdaMaxDistSq = 1e-4`,
`mInternalEdgeRemovalVertexToleranceSq = 1e-8`, `mNumVelocitySteps = 10` (≥ 2 for friction),
`mNumPositionSteps = 2`, `mMinVelocityForRestitution = 1`, `mTimeBeforeSleep = 0.5`,
`mPointVelocitySleepThreshold = 0.03`, debug toggles `mConstraintWarmStart`,
`mUseBodyPairContactCache`, `mUseManifoldReduction`, `mUseLargeIslandSplitter`, `mAllowSleeping`,
`mCheckActiveEdges` (all true).

`PhysicsStepListener::OnStep(PhysicsStepListenerContext {dt, isFirstStep, isLastStep, system})`
called before every collision step, in parallel batches (`J/PhysicsStepListener.h:12-34`).
Oracles: `UT/PhysicsStepListenerTests.cpp:75-93`.

### 10.6 Materials

`PhysicsMaterial` (`J/Collision/PhysicsMaterial.h`, `sDefault`), `PhysicsMaterialSimple
{mDebugName, mDebugColor = grey}`. Materials are per convex shape, per mesh triangle, per height
field square, per soft body face; returned by `GetMaterial(subShapeID)` and passed to combine
functions via SubShapeIDs. No friction/restitution fields by default — per-material values are
implemented by the application (SA:132).

### 10.7 Debug rendering

`Jolt/Renderer/DebugRenderer.h` (abstract triangle/line/text/geometry-with-LOD renderer),
`DebugRendererSimple` (lines+triangles only), `DebugRendererRecorder` / `DebugRendererPlayback`
(record to stream, replay in JoltViewer). `BodyManager::DrawSettings` (`J/Body/BodyManager.h`):
support function, support direction, supporting face, shape (+wireframe, color by
`EShapeColor {InstanceColor, ShapeTypeColor, MotionTypeColor, SleepColor, IslandColor,
MaterialColor}`), bounding box, COM transform, world transform, velocity, mass & inertia, sleep
stats, soft body vertices/velocities/edge/bend/volume/skin/LRA/rods/rod states/rod bend-twist/
predicted bounds (+ constraint color mode). Constraints: `DrawConstraints`, `DrawConstraintLimits`,
`DrawConstraintReferenceFrame`. Also `SkeletonPose::Draw`, `PathConstraintPath::DrawPath`,
`VehicleConstraint` draws wheels.

### 10.8 Double precision and big worlds

`JPH_DOUBLE_PRECISION` makes positions `RVec3` (double) while velocities, rotations and shapes
stay float; queries take a `baseOffset` and return float results relative to it; 5-10 % slower;
broadphase remains float (`AR:752-766`). Velocities/rotations are float, which limits space sims
(`AR:768-785`).

### 10.9 Hair (GPU strand simulation, new in 5.6, work in progress)

`J/Hair/` + `Jolt/Compute/` (DX12 / Vulkan / Metal / CPU compute back ends) + `Jolt/Shaders/`.
Cosserat-rod strands with guide (simulated) and follow (render) hairs, long-range attachments,
hair-vs-hair via a velocity/density grid, collision only with ConvexHull and compound shapes,
skinned roots. Settings (`HairSettings.h:209-357`): `mEnableCollision = true`, `mEnableLRA = true`,
`mLinearDamping = 2`, `mAngularDamping = 2`, `mMaxLinearVelocity = 10`, `mMaxAngularVelocity = 50`,
`mGravityFactor` gradient, `mFriction = 0.2`, `mBendCompliance = 1e-7`, `mStretchCompliance =
1e-8`, `mInertiaMultiplier = 10`, `mHairRadius`, `mWorldTransformInfluence`,
`mGridVelocityFactor`, `mGridDensityForceFactor = 0`, `mGlobalPose`, `mSkinGlobalPose`,
`mSimulationStrandsFraction = 0.1`, `mGravityPreloadFactor = 0` (not functional),
`mNumIterationsPerSecond`, `mMaxDeltaTime = 1/30`, `mGridSize = 32³`, `mSimulationBoundsPadding =
0.1`, `mInitialGravity`. Missing per its own header (`Hair.h:5-20`): LOD, wind, grid advection,
non-convex collision. Oracles: `UT/HairTests.cpp:110-764`; SA:403-405.

### 10.10 Exhaustive scan of `Jolt/Physics/**` — anything not covered above

| Directory / file | Covered in |
|---|---|
| `Body/` (AllowedDOFs, BodyAccess, BodyActivationListener, Body, BodyCreationSettings, BodyFilter, BodyID, BodyInterface, BodyLock*, BodyManager, BodyPair, BodyType, MassProperties, MotionProperties, MotionQuality, MotionType) | §3, §1.5, §10.4, §10.7 |
| `Character/` (CharacterBase, Character, CharacterID, CharacterVirtual) | §6 |
| `Collision/BroadPhase/` (BroadPhase, BruteForce, QuadTree, QuadTree node, Layer, LayerInterfaceMask/Table, ObjectVsBroadPhaseLayerFilterMask/Table, BroadPhaseQuery) | §2, §2.1 |
| `Collision/Shape/` (all shapes, CompoundShapeVisitors, GetTrianglesContext, PolyhedronSubmergedVolumeCalculator, ScaleHelpers, SubShapeID, SubShapeIDPair) | §1 |
| `Collision/` remaining: AABoxCast, ActiveEdgeMode/ActiveEdges, BackFaceMode, Cast*/Collide*VsTriangles, CastResult, CollectFacesMode, CollidePointResult, CollideShape, CollideShapeVsShapePerLeaf, CollideSoftBody*, CollisionCollector(Impl), CollisionDispatch, CollisionGroup, ContactListener, EstimateCollisionResponse, GroupFilter(Table), InternalEdgeRemovingCollector, ManifoldBetweenTwoFaces, NarrowPhaseQuery, NarrowPhaseStats (`JPH_TRACK_NARROWPHASE_STATS` profiling), ObjectLayer, ObjectLayerPairFilterMask/Table, PhysicsMaterial(Simple), RayCast, ShapeCast, ShapeFilter, SimShapeFilter(Wrapper), SortReverseAndStore, TransformedShape | §2, §4, §10.6 |
| `Constraints/` (all constraint types, ConstraintManager, ContactConstraintManager, CalculateSolverSteps, MotorSettings, SpringSettings, PathConstraintPath(Hermite), ConstraintPart/*) | §4, §5 |
| `Hair/` | §10.9 |
| `Ragdoll/` | §9 |
| `SoftBody/` (ContactListener, CreationSettings, Manifold, MotionProperties, Shape, SharedSettings, UpdateContext, Vertex) | §8 |
| `Vehicle/` (Motorcycle, Tracked, AntiRollBar, CollisionTester, Constraint, Controller, Differential, Engine, Track, Transmission, Wheel, WheeledVehicleController) | §7 |
| root: DeterminismLog, EActivation, EPhysicsUpdateError, IslandBuilder, LargeIslandSplitter, PhysicsLock (debug lock-order checking), PhysicsScene, PhysicsSettings, PhysicsStepListener, PhysicsSystem, PhysicsUpdateContext, StateRecorder(Impl) | §10 |

Outside `Jolt/Physics` but needed by it: `Jolt/Geometry` (AABox, OrientedBox, ClosestPoint, GJK,
EPA, ConvexHullBuilder(2D), ClipPoly, Ray*-tests, Plane, Ellipse, MortonCode, Indexify),
`Jolt/AABBTree` (mesh tree builder + node/triangle codecs), `Jolt/TriangleSplitter`, `Jolt/Core`
(JobSystem(ThreadPool), TempAllocator, LinearCurve, QuickSort, BinaryHeap, Hash, FPU control),
`Jolt/Math` (SIMD Vec3/Vec4/Mat44/Quat/DVec3/DMat44, HalfFloat, trig), `Jolt/Skeleton`,
`Jolt/Renderer`, `Jolt/ObjectStream`, `Jolt/Compute`. Unit tests for these live in
`UnitTests/{Core,Geometry,Math,ObjectStream}`.

---

## 11. Suggested implementation slices for luna-engine

Each slice is sized for one agent session and lists the Jolt unit tests to port as Rust tests
(same scenario, same expected values; tolerance as in `CHECK_APPROX_EQUAL`). Dependencies flow
top to bottom. Slices that only need a sample (no Jolt unit test) should add a scenario test that
reproduces the sample's observable outcome.

| # | Slice | Contents | Depends on | Jolt tests to mirror |
|---|---|---|---|---|
| P0 | Math & geometry kernel | SIMD-friendly Vec3/Quat/Mat44 (+ f64 positions behind a feature), AABox, OrientedBox, Plane, ray-vs-AABox/sphere/capsule/cylinder/triangle, ClosestPoint, GJK, EPA, ConvexHullBuilder (3D + 2D), ClipPoly, deterministic sort/hash/trig | — | `UG/*` (ClosestPoint, ConvexHullBuilder, Ellipse, EPA, GJK, Plane, RayAABox); relevant `UnitTests/Math/*`, `Core/QuickSortTest`, `BinaryHeapTest`, `LinearCurveTest` |
| P1 | Convex shapes | Shape trait + Sphere, Box, Capsule, TaperedCapsule, Cylinder, TaperedCylinder, Triangle, ConvexHull; convex radius, support functions, inner radius, volume, mass properties, local bounds, supporting face, surface normal, CastRay, CollidePoint, GetTriangles, materials, user data | P0 | `UT/RayShapeTests` (convex), `UT/CollidePointTests` (convex), `UT/ConvexHullShapeTests` (except save/restore), `UT/ShapeTests:31,70,913,967,1027,642`, `UT/TaperedCapsuleShapeTests`, `UT/TaperedCylinderShapeTests` |
| P2 | Decorators, compounds, sub-shape IDs | SubShapeID creator, Scaled (+ scale validity rules), RotatedTranslated, OffsetCOM, StaticCompound (BVH), MutableCompound (edits, AdjustCenterOfMass, clone), Empty, Plane | P1 | `UT/SubShapeIDTest`, `UT/ShapeTests:123,402,436,681,710,752`, `UT/MutableCompoundShapeTests`, `UT/RayShapeTests:493-558`, `UT/CollidePointTests:225-310` |
| P3 | Narrow phase shape-vs-shape | CollisionDispatch table, CollideShape (convex-convex GJK/EPA, manifold from supporting faces, max separation distance, collect faces), CastShape (conservative advancement / GJK cast, deepest point, extra convex radius, back faces), sphere/convex vs triangles, collectors (all/closest/closest-per-body/any, early-out) | P2 | `UT/CollideShapeTests`, `UT/CastShapeTests`, `UT/ConvexVsTrianglesTest` |
| P4 | Mesh shape | AABB tree builder + triangle codec, materials (≤32), per-triangle user data, active-edge precompute, back-face modes, mesh CastRay/CollidePoint/CollideShape/CastShape/GetTriangles, binary save | P3 | `UT/ShapeTests:786,840`, `UT/CollidePointTests:345`, `UT/ActiveEdgesTests:116,173,344` |
| P5 | Height field shape | block-compressed samples, holes, materials, active edges, all queries, Get/SetHeights, Get/SetMaterials, ProjectOntoSurface, Clone, CollideSoftBodyVertices | P3 (P4 for shared triangle code) | `UT/HeightFieldShapeTests` (all 16), `UT/ActiveEdgesTests:129,186` |
| P6 | Bodies, broadphase, layers, queries | BodyID/BodyManager/locks, BodyCreationSettings, BodyInterface (create/add/remove/batch add/activate), layer interfaces (table + mask), quad-tree broadphase per layer (+ brute force reference), broadphase queries, NarrowPhaseQuery, TransformedShape, filters, collision groups | P2 (P4/P5 for full coverage) | `UT/BroadPhaseTests`, `UT/ObjectLayerPairFilter*Tests`, `UT/CollisionGroupTests`, `UT/TransformedShapeTests`, `UT/PhysicsTests:33,55,143,195,210,233,308,350,1412,1603,1639,2374,2476` |
| P7 | Rigid dynamics without contacts | PhysicsSystem::Update skeleton (collision steps, temp allocator, single-threaded first), gravity, forces/torques/impulses, damping, velocity clamp, gyroscopic force, allowed DOFs, mass override modes, kinematic MoveKinematic, motion type changes, step listeners | P6 | `UT/PhysicsTests:378,453,492,533,837,1876,1973`, `UT/OffsetCenterOfMassShapeTests:13-118`, `UT/PhysicsStepListenerTests` |
| P8 | Contacts & solver | body-pair finding, ContactConstraintManager (manifold cache, body-pair cache, manifold reduction, ≤4 points), speculative contacts, sequential-impulse solver with warm start, new friction model, restitution threshold, penetration slop, position solve, combine functions, ContactListener + ContactSettings (mass scales, surface velocity, sensor flag), EstimateCollisionResponse, SimCollideBodyVsBody, SimShapeFilter | P7 | `UT/ContactListenerTests` (all), `UT/PhysicsTests:612-1207,1700,1726,1772,1829,1935,2305`, `UT/EstimateCollisionResponseTest`, `UT/ShapeFilterTests`, `UT/SensorTests:682` |
| P9 | Islands, sleeping, sensors, multithreading | IslandBuilder, LargeIslandSplitter, sleep test points/timer, activation listener, ActivateBodiesInAABox, sensors (static/kinematic, vs static), kinematic-vs-non-dynamic, job-graph stepping (native threads; same code single-threaded for wasm32) | P8 | `UT/PhysicsTests:1310,1403,1562,2410`, `UT/SensorTests` (all), `UT/PhysicsStepListenerTests:93` |
| P10 | CCD + internal edge removal | LinearCast motion quality (cast, time stealing, inner-radius thresholds), enhanced internal edge removal, InternalEdgeRemovingCollector, CollideShapeWithInternalEdgeRemoval | P8 (P4/P5) | `UT/MotionQualityLinearCastTests`, `UT/OffsetCenterOfMassShapeTests:155`, `UT/ActiveEdgesTests:240-329`, `UT/SensorTests:446` |
| P11 | Constraint framework + basic joints | Constraint/TwoBodyConstraint, ConstraintManager, constraint parts, priorities, step overrides, enable/disable, SpringSettings (3 modes), MotorSettings (4 states), Point, Distance, Fixed, Hinge, Slider (limits, springs, friction, motors), GetTotalLambda* | P9 | `UT/DistanceConstraintTests`, `UT/HingeConstraintTests`, `UT/SliderConstraintTests` (all 14), `UT/PhysicsTests:328` |
| P12 | Advanced joints | Cone, SwingTwist (cone/pyramid), SixDOF, Path + Hermite path, Gear, RackAndPinion, Pulley | P11 | `UT/SixDOFConstraintTests`, `UT/PathConstraintTests`; sample scenarios SA:197-209 |
| P13 | Determinism, state recording, serialization | StateRecorder (+ filter, validating mode), Save/RestoreState for bodies/contacts/constraints, binary save/restore of shapes (with ID maps), constraints, body settings, PhysicsScene; cross-run determinism harness | P12 | `UT/PhysicsDeterminismTests`, `UT/PhysicsTests:1998,2202`, `UT/ConvexHullShapeTests:278`, `UT/ShapeTests:786` |
| P14 | Buoyancy | submerged volume per shape (plane clipping), ApplyBuoyancyImpulse (both variants) | P8 | `UT/ShapeTests:454`, `UT/ConvexHullShapeTests:156`; SA:337-338 |
| P15 | CharacterVirtual (+ Character) | collide-and-slide solver, ground states, max slope, supporting volume, push strength, moving platforms, WalkStairs, StickToFloor, ExtendedUpdate, inner body, contact listener, character-vs-character; rigid Character | P10 | `UT/CharacterVirtualTests` (all 11); SA:325-329 |
| P16 | Vehicles | VehicleConstraint + step listener, wheels/suspension, collision testers (ray, sphere, cylinder), WheeledVehicleController (engine, transmission auto/manual, clutch, differentials incl. limited slip, anti-roll bars, tire friction curves, tire impulse callback), Motorcycle, Tracked | P12 | `UT/WheeledVehicleTests`; SA:349-353 |
| P17 | Skeleton & ragdoll | Skeleton, SkeletonPose, SkeletalAnimation, SkeletonMapper, RagdollSettings (Stabilize, priorities, DisableParentChildCollisions, save/restore), Ragdoll (pose set/get, drive by kinematics/motors) | P12, P13 | `UT/RagdollTests` (all 11); SA:303-313 |
| P18 | Soft bodies I: model & XPBD | SoftBodySharedSettings (all constraint types, CreateConstraints, Calculate*, Optimize groups), creation settings, sub-stepped XPBD solve (pressure, edge, dihedral, volume, LRA, Cosserat rods), damping, gravity, AddForce, CustomUpdate, sleeping | P9 | `UT/SoftBodyTests:198,279,438,503,697,731,880` |
| P19 | Soft bodies II: coupling | soft-vs-rigid collision (CollideSoftBodyVertices for all shapes, collision planes, friction/restitution, two-way velocity coupling, vertex radius), SoftBodyContactListener, sensors, skinning (SkinVertices, back stop), state save/restore, soft-body queries (SoftBodyShape) | P18, P10, P13 | `UT/SoftBodyTests:335,574,813,906,945`, `UT/HeightFieldShapeTests:849` |
| P20 | Debug rendering & tooling | DebugRenderer trait mapped to luna's renderer, BodyManager draw settings, constraint/skeleton/vehicle/soft-body drawing, recorder/playback | P12, P19 | (no unit tests; visual samples) |
| P21 | Hair (optional, last) | GPU Cosserat strands on luna RHI compute | P18, RHI compute | `UT/HairTests`; SA:403-405 — Jolt itself marks this work in progress |

Notes for planning:

- P0-P5 are pure functions and can be tested without a `PhysicsSystem`; they are the safest to
  parallelize across agents once P1's `Shape` trait is fixed.
- R9.3 (wasm32 single-threaded) is cheapest if P7 already runs the job graph through an
  abstraction with a single-threaded executor; P9 then only adds a threaded executor.
- R9.2 (ECS POD components) and R9.4 (MCP / C API) are luna-specific and not covered by Jolt tests;
  they fit naturally after P9 (bodies + queries + stepping are stable).
- ObjectStream text serialization (§10.3) is optional in Jolt (`JPH_OBJECT_STREAM`); binary state
  (P13) covers the R9.0 "serialization" requirement and rollback.
