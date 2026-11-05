# Virtual geometry: cluster LOD DAG, GPU culling and visibility buffer

Research for issue #5 (requirements R5.2–R5.4, R1.2, R4.3). Scope: how Nanite, Bevy's meshlet
renderer and meshoptimizer's `clusterlod.h` build the cluster LOD DAG, cull, select LOD and
rasterize; how a visibility-buffer deferred pipeline shades; what works on WebGPU; which Rust
crates to use. The last section gives recommendations for luna-engine.

Sources were read on 2026-11-05 at these snapshots (links below are pinned to them):

| Source | Snapshot |
|---|---|
| Karis, "A Deep Dive into Nanite Virtualized Geometry", SIGGRAPH 2021 Advances (`Nanite p.N` = PDF page) | https://advances.realtimerendering.com/s2021/Karis_Nanite_SIGGRAPH_Advances_2021_final.pdf |
| meshoptimizer (v1.3, `MESHOPTIMIZER_VERSION 1030`) | commit `f0a684f` — https://github.com/zeux/meshoptimizer/tree/f0a684f11ead064e176775c9b796f82a55910e92 |
| Bevy `bevy_pbr/src/meshlet` (0.20.0-dev) | commit `571276a` — https://github.com/bevyengine/bevy/tree/571276a7562b56a65300404c55d9f67d96d3a776/crates/bevy_pbr/src/meshlet |
| WebGPU / WGSL specs | gpuweb commit `4e829b3` — https://github.com/gpuweb/gpuweb/tree/4e829b310ba7381034b93b974eb1a6aabfb464f7 |
| wgpu feature flags | `wgpu-types/src/features.rs` at tag v30.0.1 — https://github.com/gfx-rs/wgpu/blob/v30.0.1/wgpu-types/src/features.rs |
| JMS55 blog | https://jms55.github.io/posts/2024-06-09-virtual-geometry-bevy-0-14/, …/2024-11-14-virtual-geometry-bevy-0-15/, …/2025-03-27-virtual-geometry-bevy-0-16/ |

Short link names used below: `CL` = `demo/clusterlod.h`, `MO.h` = `src/meshoptimizer.h`,
`BV/x` = `crates/bevy_pbr/src/meshlet/x` at the snapshots above.

---

## 1. Offline build: clusters and the LOD DAG

### 1.1 Nanite (the reference algorithm)

- Build loop: cluster the original triangles; then while more than one cluster remains: group
  clusters, merge each group's triangles, simplify to 50 % of the triangles, split the result back
  into 128-triangle clusters (Nanite p.45).
- Why groups: simplifying clusters independently with locked borders leaves the same borders
  locked level after level and the "cruft" stops the halving. Grouping clusters and locking only
  the *group* boundary, with different group boundaries at each level, means an edge locked at one
  level is interior (unlocked) at the next (Nanite p.31–39: "Locked one level, unlocked the next").
- Grouping is a graph partition: clusters are nodes, shared boundary edges are weighted edges;
  minimum edge cut == fewest locked edges; Nanite uses METIS (Nanite p.48).
- Leaf clusters are the same partition problem on the mesh dual graph (triangles as nodes), with
  goals: small bounds, ≤128 triangles, vertex limit, few boundary edges; partitioners don't give
  strict upper bounds, so that needs care (Nanite p.50).
- Error: quadric error with attributes, turned into an object-space scalar error; the error
  estimate is "the most challenging aspect to get right" (Nanite p.55–56).
- Monotonicity: parent error and the bounds used to project it are forced offline to be at least
  as large as all children's (Nanite p.66).

### 1.2 meshoptimizer `clusterlod.h` (reference implementation, MIT)

`clusterlod.h` is a single-header library on top of meshoptimizer "to generate cluster LOD
hierarchies", meant to be used as-is or as reference (CL L1–10,
https://github.com/zeux/meshoptimizer/blob/f0a684f11ead064e176775c9b796f82a55910e92/demo/clusterlod.h).
`clodBuild` (CL L748–869):

1. `meshopt_generatePositionRemap` maps vertices with equal position to one canonical index, used
   for connectivity and consistent locking across UV/normal seams (CL L758–760).
2. Initial clusters: `meshopt_buildMeshletsFlex` (or `…Spatial` for RT) (CL L57–107); precise
   bounds via `meshopt_computeClusterBounds`, error 0 (CL L785–787).
3. Loop while `clusters.size() > 1` (CL L800):
   - `partition()` → `meshopt_partitionClusters` on position-remapped indices, optionally spatial,
     target `partition_size` (CL L308–364).
   - `lockBoundary()`: a vertex is locked if a different group already used it; lock bit is
     propagated to all vertices with the same position (CL L366–416).
   - Per group: concatenate indices; target = `simplify_ratio` × triangles; group bounds =
     `boundsMerge` of child cluster bounds — "it is incorrect to use the precise bounds of the
     merged or simplified mesh, because this may violate monotonicity" (CL L816–824).
   - `simplify()` = `meshopt_simplifyWithAttributes` with `Sparse | ErrorAbsolute` (+ optional
     `ErrorClamped`, `Permissive`, `Regularize`), falling back to `simplifySloppy` (error × 2) when
     stuck (CL L458–525).
   - If the result keeps more than `simplify_threshold` of the triangles, the group is emitted as
     terminal with `error = FLT_MAX` and its clusters are not merged further (CL L828–833).
   - Else `bounds.error = max(bounds.error * merge_previous, error) + error * merge_additive`
     (monotonic error, CL L835–836); emit the group (its *original* clusters + this "simplified"
     bounds); re-clusterize the simplified triangles; each new cluster records `refined = group id`
     and inherits the merged bounds (CL L839–851).
4. The final single cluster becomes a terminal group (CL L859–868).

Defaults (`clodDefaultConfig(max_triangles)`, CL L702–730): `max_vertices = max_triangles`,
`min_triangles = max_triangles/3`, `partition_size = 16` (spatial), `simplify_ratio = 0.5`,
`simplify_threshold = 0.85`, permissive simplification + sloppy fallback, clamped attribute error.
`meshopt_partitionClusters` groups clusters that share vertices (and, with positions, are close);
result sizes go up to `target + target/3` (MO.h L845–856; README "Cluster partitioning",
https://github.com/zeux/meshoptimizer/blob/f0a684f11ead064e176775c9b796f82a55910e92/README.md).

Output semantics (CL L104–150):
- `clodCluster.refined`: the group (more detailed) that produced this cluster, or -1 for LOD0.
- `clodCluster.bounds`: for culling only — "bounds.error is not monotonic across DAG".
- `clodGroup.simplified`: bounds + error of the simplified version of this group (`FLT_MAX` for
  terminal groups). Render a cluster iff `groups[its group].simplified` is **over** the threshold
  and (`refined == -1` or `groups[refined].simplified` is **at or under** the threshold).
- `clodBuildHierarchy` builds a BVH forest (one tree per DAG depth) over groups using
  `meshopt_spatialClusterPoints`; node bounds hold the worst-case error of the subtree; traverse
  while node error is over the threshold (CL L152–191, L886–936).

### 1.3 Bevy `MeshletMesh::from_mesh`

(BV/from_mesh.rs, https://github.com/bevyengine/bevy/blob/571276a7562b56a65300404c55d9f67d96d3a776/crates/bevy_pbr/src/meshlet/from_mesh.rs)

- LOD0 clusters: METIS on the triangle graph, `UFactor = 1`, `partition_count =
  triangles.div_ceil(126)` to stay ≤128 triangles, then `meshopt::build_meshlets` per partition
  (L284–395, L346). JMS55 explains METIS was chosen so meshlets "share as few vertices as
  possible" (0.16 post).
- Grouping: METIS over the meshlet adjacency graph, `TARGET_MESHLETS_PER_GROUP = 8`,
  `UFactor = 200`, seeded for determinism (L24, L445–489); a code TODO notes Nanite uses 8–32.
- Locking: position-remapped vertices claimed by more than one group are locked (L491–524).
- Simplify each group to 50 % with `simplify_with_attributes_and_locks` (normals as attributes,
  weight 0.5), `Sparse | ErrorAbsolute`; reject if >60 % of triangles remain (L526–570, L27).
- `group_error = max(group_error, child errors)`; stuck groups are retried at later levels when
  enough triangles passed, otherwise appended as a final LOD (L134–209).
- Builds a BVH8 over groups (`BvhBuilder`, L723+); vertex positions quantized per meshlet into a
  bitstream, normals octahedral `pack2x16snorm`, UVs f32 (L586–670; asset.rs L41–100; 0.15 post
  reports 110 MB → 64 MB for a test mesh).

### 1.4 Error terminology (all three agree)

| Term | Meaning | Nanite | clusterlod.h | Bevy |
|---|---|---|---|---|
| self/cluster error | error of the group simplification that *created* this cluster (0 for LOD0) | ClusterError (p.70) | `groups[refined].simplified` | cluster `aabb` error + `lod_group_sphere` |
| parent error | error of simplifying *this cluster's group* further | ParentError (p.70) | `groups[group].simplified` (`FLT_MAX` if terminal) | BVH node child error |
| monotonic bounds | LOD sphere of a group = merge of children's LOD spheres, not the tight sphere | p.66 | CL L822–824 | 0.15 post, "group's sphere encloses its children's spheres" |

---

## 2. Runtime LOD selection (the DAG cut)

- Cut condition, evaluated per cluster in parallel: **render iff ParentError > threshold &&
  ClusterError ≤ threshold**; cull iff ParentError ≤ threshold || ClusterError > threshold. Unique
  cut requires the projected error to be monotonic along every root-to-leaf path (Nanite
  p.65–66, p.70).
- Threshold: 1 pixel — "if < 1 pixel error, they are imperceptibly different" and TAA hides the
  switch, so no geomorphing (Nanite p.67). meshoptimizer's demo uses `2e-3` of screen height
  ("2 pixels at 1080p") (`demo/nanite.cpp` L138).
- Projected error (meshoptimizer, also what Bevy cites):
  `error / max(distance(center, camera) - radius, znear) * proj[1][1] * 0.5` → fraction of screen
  height; "for DAG cut to be valid, boundsError must be monotonic" (`demo/nanite.cpp` L23–31; CL
  L101–106). Bevy multiplies by viewport height and tests `< 1.0`, scales sphere radius and error
  by the instance's max axis scale, and has an orthographic branch (BV/cull_shared.wesl L13–37).
- Hierarchy: since the test is local, any acceleration structure works. Nanite builds a BVH8 whose
  nodes store the **max ParentError** of their children (not ClusterError); leaves are the
  clusters of one group (Nanite p.70). clusterlod builds an N-ary BVH forest per DAG level (CL
  L886–936) and the demo prunes when `node error <= threshold` (`demo/nanite.cpp` L41–66).
- Traversal: Nanite uses one persistent-threads dispatch with an MPMC queue, ~25 % faster than one
  dispatch per level, but it "relies on scheduling behavior" not defined by D3D/HLSL and is "an
  optimization, not a requirement" (Nanite p.72–74). Bevy instead loops `max_bvh_depth` times over
  `dispatch_workgroups_indirect`, ping-ponging two queues (BV/visibility_buffer_raster_node.rs
  L338–423, BV/cull_bvh.wesl). Each BVH thread tests one of 8 children: cull if the child's parent
  error is imperceptible or it is outside the frustum (cull_bvh.wesl L28–47); cluster cull draws
  if the cluster's own error is imperceptible (cull_clusters.wesl L41–45).

---

## 3. Culling: frustum, HZB occlusion, two-pass

- Pipeline: instance cull → hierarchical cluster cull → rasterize; all mesh data in large shared
  resources; depth-only can be one `DrawIndirect` (Nanite p.15).
- HZB occlusion: test a cluster's screen rect against a hierarchical Z mip whose texel footprint
  covers it (Nanite p.17). Bevy: projects the AABB (zeux's "approximate projected bounds"), skips
  occlusion if the box crosses the near plane, picks a mip so the rect spans ≤4×4 texels and takes
  the min of 16 `textureLoad`s ("switch to min samplers when wgpu has them") (BV/cull_shared.wesl
  L84–168).
- Two-pass occlusion (basic form Nanite p.19, refined p.75): (1) test against the **previous** frame's HZB with the
  **previous** transforms; draw visible; (2) build an HZB from this partial depth; re-test what
  was rejected in (1) with current transforms; draw newly visible; (3) build the full HZB for the
  next frame. Bevy implements exactly this for instances, BVH nodes and clusters: pass 1 pushes
  occluded items into second-pass queues (placed at the right end of shared buffers) and pass 2
  re-tests only those (BV/cull_instances.wesl, cull_bvh.wesl L49–72, cull_clusters.wesl L47–57,
  cull_shared.wesl L170–203). Frame order in Bevy: clear → first cull → raster → downsample depth
  → second cull → raster → resolve depth → resolve material depth → downsample depth; shadow views
  run the same sequence (BV/visibility_buffer_raster_node.rs L21–312).
- HZB build: Bevy uses a port of AMD FidelityFX SPD in two dispatches because wgpu lacks globally
  coherent buffers (0.14 post).

---

## 4. Rasterization

### Hardware raster

- Nanite's HW raster binds no color/depth targets and writes the visibility buffer with 64-bit
  atomics from the pixel shader, so HW and SW results merge in one buffer (Nanite p.87).
- Bevy today: one `draw_indirect` with `vertex_count = 128 * 3`, `instance_count` = number of HW
  clusters; `instance_index` picks the cluster, `vertex_index / 3` the triangle; triangles past the
  cluster's count emit a NaN position; the fragment does `textureAtomicMax(vis, (u64(depth) << 32)
  | (cluster_id << 7 | triangle_id))` (BV/visibility_buffer_hardware_raster.wesl;
  resource_manager.rs L720). It offsets with a "previous raster count" instead of `first_instance`.
- Bevy 0.14 (before 64-bit atomics): culling `atomicAdd`ed `triangle_count * 3` to a single
  non-indexed `DrawIndirectArgs.vertex_count` and wrote one `u32` per triangle
  (`cluster_id << 6 | triangle_id`) into a triangle buffer; the vertex shader reads
  `buf[vertex_index / 3]` and pulls vertices from storage buffers; output was an **R32Uint**
  visibility texture + regular depth + R16Uint material depth. It rejected padded-cluster draws
  (NaN padding to 64 tris: "performed poorly"), one draw per cluster, and GPU-written index buffers
  (~12 B/triangle) (0.14 post).

### Software raster (needs 64-bit atomics)

- Without ROP/depth hardware, depth test + payload write are one 64-bit `InterlockedMax`:
  `[30 bits depth | 27 bits visible cluster index | 7 bits triangle index]` (Nanite p.84).
- Clusters whose triangle edges are < 32 px go to the SW rasterizer; 128-triangle clusters map to
  128-thread groups (Nanite p.85–88).
- Bevy: clusters whose projected AABB is ≤64 px in both axes (and not crossing the near plane) go
  to SW raster (BV/cull_clusters.wesl L59–91); one workgroup per cluster, vertices projected into
  workgroup memory, one triangle per thread, edge functions, scanline loop for wider triangles
  (BV/visibility_buffer_software_raster.wesl). Bevy 0.15 measured the bunny scene's visbuffer
  total go from 4.97 ms to 0.93 ms (RTX 3080) after adding SW raster (0.15 post).
- Bevy requires `TEXTURE_INT64_ATOMIC | TEXTURE_ATOMIC | SHADER_INT64 | SUBGROUP |
  DEPTH_CLIP_CONTROL | IMMEDIATES` and "currently works only on the Vulkan and Metal backends"
  (BV/mod.rs L93–126).

---

## 5. Visibility buffer → materials → lighting

- Visibility buffer = depth + (instance/cluster id, triangle id); a per-pixel material shader loads
  it, fetches the triangle's 3 vertices, transforms them, computes barycentrics, interpolates
  attributes; the material pass **writes the G-buffer** and the rest of the deferred renderer is
  unchanged (Nanite p.23–24).
- Material selection: write material ID as a depth value into a "material depth" buffer, then per
  material draw a full-screen quad at `z = material depth` with depth test **EQUAL**; HiZ rejects
  most non-matching pixels (Nanite p.102). Refinement: draw an 8×4 tile grid per material, tiles
  killed in the vertex shader (X = NaN) from a 32-bit mask built with the material depth; Epic
  expected to move to "completely compute" (Nanite p.104).
- Derivatives: no hardware quads, so compute analytic attribute derivatives across the triangle
  and use `SampleGrad`; fall back to finite differences when not analytic (Nanite p.106–107).
- Bevy: `resolve_material_depth` writes `material_id / 65535.0` from the visibility buffer
  (BV/resolve_render_targets.wesl); each material draws a fullscreen triangle at that depth with
  `CompareFunction::Equal` (BV/material_pipeline_prepare.rs L232, L428;
  meshlet_mesh_material.wesl); `resolve_vertex_output` reconstructs barycentrics and ddx/ddy
  following The Forge's `vb_shading_utilities` (BV/visibility_buffer_resolve.wesl L37–102);
  tangents are derived from UV derivatives at runtime. Materials must be opaque, can't use
  implicit-derivative builtins, and get no custom vertex shader (BV/asset.rs L28–37). Output feeds
  Bevy's normal prepass/deferred G-buffer and lighting.

---

## 6. WebGPU constraints and fallbacks

| Capability | Core WebGPU | Status | Source |
|---|---|---|---|
| Atomics | `atomic<u32>`/`atomic<i32>` only, storage/workgroup memory | core | WGSL `index.bs` L3160–3175 |
| 64-bit atomics | optional feature `"atomic-vec2u-min-max"`: `atomicStoreMin/Max` on `atomic<vec2<u32>>` in **storage buffers only** (no textures), no return value | merged into spec; Dawn has it experimentally (Vulkan, Metal Apple9, D3D12); wgpu: "isn't implemented" | `spec/index.bs` L17667–17676; `proposals/atomic-64-min-max.md`; https://dawn.googlesource.com/dawn/+/f8bb650b474fcec02e883472cf4e31abb5f02dcc ; wgpu `cts_runner/skip.lst` |
| Texture atomics | none (wgpu `TEXTURE_ATOMIC`, `TEXTURE_INT64_ATOMIC` are "native only") | — | wgpu features.rs L990–1006, L1248–1257 |
| Multi-draw-indirect(-count) | not in spec; Chrome only `"chromium-experimental-multi-draw-indirect"` behind `chrome://flags/#enable-unsafe-webgpu`; wgpu `MULTI_DRAW_INDIRECT_COUNT` is native only | experimental | https://developer.chrome.com/blog/new-in-webgpu-131 ; Dawn `docs/dawn/features/multi_draw_indirect.md`; wgpu features.rs L870–887 |
| `drawIndirect` / `dispatchWorkgroupsIndirect` | core; non-zero `firstInstance` needs `"indirect-first-instance"` | core / optional | `spec/index.bs` L13476, L17449 |
| Subgroups, `primitive_index` | optional features `"subgroups"`, `"primitive-index"` | merged | `spec/index.bs` L1567–1570; `proposals/subgroups.md`, `primitive-index.md` |
| Bindless | proposal | Draft | `proposals/bindless.md` |
| Limits (defaults) | storage binding 128 MiB, buffer 256 MiB, 8 storage buffers/stage, 65535 workgroups/dimension, 16 KiB workgroup memory, 256 invocations/workgroup | core | `spec/index.bs` L1753–1921 |

Consequences:

- **No SW raster on core WebGPU**, hence no 64-bit visibility buffer; and no persistent-threads
  culling (nothing in WGSL guarantees inter-workgroup forward progress — inferred from the absence
  of such a guarantee; Nanite itself calls it undefined behaviour on D3D, p.73).
- **Common path that works:** Bevy-0.14 style — HW raster only, **one non-indexed `drawIndirect`**
  over a compacted per-triangle list (or one instanced draw of `128*3` vertices per cluster),
  vertex pulling from storage buffers, output to an **R32Uint color attachment**
  (`visible_cluster << 7 | triangle`) plus a real **depth attachment** doing the depth test. No
  atomics on the raster path at all. Avoid `first_instance` (needs an optional feature) by adding a
  base offset from a storage buffer, as Bevy does.
- Workgroup counts above 65535 need a 1D→2D remap (Bevy `remap_1d_to_2d_dispatch.wesl`).
- 32-bit SW-raster alternatives (not used by any of the three sources; unmeasured, inferred):
  (a) two-phase — `atomicMax` 32-bit depth into a storage buffer, then re-rasterize and store the
  id where depth matches (2× raster cost, ties nondeterministic); (b) pack fewer depth bits with
  the id (e.g. 16 + 16) — too few bits for both. Neither is recommended for v1.
- Forward path: on adapters with `"atomic-vec2u-min-max"`, the 64-bit SW raster can target a
  **storage buffer** visibility buffer (not a texture) — the same layout works on Vulkan with
  `shaderBufferInt64Atomics`, which has 87.7 % support on Linux per the proposal's gpuinfo query
  (`proposals/atomic-64-min-max.md`).

---

## 7. Rust crates (checked with `cargo search` / `cargo info`, 2026-11-05)

| Crate | Version | Notes |
|---|---|---|
| `meshopt` | **0.7.0** (MIT/Apache-2.0, MSRV 1.87, edition 2024) | Vendors meshoptimizer 1.3 (`vendor/src/meshoptimizer.h` `MESHOPTIMIZER_VERSION 1030`). Exposes `build_meshlets`, `build_meshlets_flex`, `build_meshlets_spatial`, `optimize_meshlet_level`, `partition_clusters`, `partition_clusters_with_positions`, `compute_cluster_bounds`, `compute_sphere_bounds`, `generate_position_remap`, `simplify_with_attributes_and_locks`, `simplify_sloppy_with_locks`, `simplify_scale`, `SimplifyOptions::{LockBorder, Sparse, ErrorAbsolute, Permissive, ErrorClamped, …}` (`src/clusterize.rs`, `src/simplify.rs`). **Also wraps `clusterlod.h`**: `clod_default_config`, `clod_build`, `clod_local_indices`, `clod_build_hierarchy` (`src/clusterlod.rs`). `clusterlod.cpp` is not compiled for `wasm32` (`build.rs` L67–69); `clod_build` panics if `simplify_dilate_borders` is set. Bevy pins `meshopt = "0.7.0"`. |
| `metis` | 0.2.2 (+ `metis-sys` 0.3.2, default feature `vendored` builds METIS C via `cc`) | Graph partitioning used by Bevy for LOD0 meshlets and grouping (`bevy_pbr/Cargo.toml` L82–83). Not needed if `meshopt_partitionClusters` is used. |
| `meshopt-pure` | 1.3.0 (MIT) | Pure-Rust port of meshoptimizer incl. `partition_clusters`, simplifier, clusterizer; no `clusterlod`. Option if a C++ toolchain is unwanted. |
| `meshoptimizer-sys` | 1.1.0 (meshoptimizer 1.1.1) | Raw bindings, older than `meshopt` 0.7. |

---

## 8. Recommendations for luna-engine

### 8.1 Decisions

1. **Offline builder = `meshopt` 0.7 `clod_build`** in the native-only asset cooker. It is the
   maintained reference implementation of the Nanite build (grouping via
   `meshopt_partitionClusters`, group-boundary locking on position-remapped vertices, monotonic
   merged bounds, stuck-group handling). No METIS / extra C dependency. The cooker never runs in
   wasm, so the missing wasm32 `clusterlod` build doesn't matter.
2. **One common runtime path for Vulkan and WebGPU**: GPU culling in compute with per-level BVH
   dispatches, two-pass HZB occlusion, **hardware raster via a single non-indexed `drawIndirect`**
   into an **R32Uint visibility attachment + D32 depth attachment**, material resolve with the
   depth-equal trick into a G-buffer, then the normal deferred lighting pass.
3. **Vulkan-only accelerations behind RHI capabilities (R4.3)**, added later and never required:
   64-bit atomic visibility buffer in a storage buffer + compute SW raster for small clusters
   (`shaderBufferInt64Atomics`); persistent-threads culling; subgroup ops. Enable the same SW path
   on WebGPU when `"atomic-vec2u-min-max"` is exposed.

### 8.2 Offline build algorithm (step by step)

Input: indexed triangle mesh with position + attributes (normal, uv0). Output: `VgMesh` asset.

1. Weld/deduplicate vertices (`generate_vertex_remap`), optional `optimize_vertex_fetch`.
2. `config = clod_default_config(128)` (`max_vertices = 128`, `min_triangles = 42`,
   `partition_size = 16`, `simplify_ratio = 0.5`, `simplify_threshold = 0.85`). Keep
   `max_triangles = 128` so a triangle index fits in 7 bits.
3. Build `ClodMesh` with attributes = normal (3 floats) + uv (2 floats), weights ~0.5 for normals
   and ~1.0 for UV (tunable), `attribute_protect_mask` = UV channels so permissive simplification
   doesn't collapse across UV seams (required when `simplify_permissive`, CL L49–50).
4. Call `clod_build`; in the callback, for each group `g` (returns its id):
   - push `Group { depth, lod_sphere: g.simplified.{center,radius}, parent_error:
     g.simplified.error (FLT_MAX if terminal), first_cluster, cluster_count }`;
   - for each cluster: `clod_local_indices` → `(local_vertices: Vec<u32>, local_tris: Vec<u8>)`;
     record `self_error`/`self_sphere = groups[refined].simplified` (0 / any sphere when
     `refined == -1`); culling bounds = `cluster.bounds` (sphere) or an AABB computed from the
     cluster's vertices; `group = g`.
5. `clod_build_hierarchy(groups, 8, max_depth + 1)` → BVH forest; store the per-level roots.
   (Alternative: one BVH over all groups like Bevy's BVH8; either is valid because the node test
   uses max ParentError.)
6. Lay out per-cluster vertex data contiguously in cluster order (copy vertices per cluster like
   Bevy, simplifies streaming later) and triangles as packed `u8×3`. Compression (quantized
   positions, octahedral normals) is a later step.
7. Validate invariants in the cooker (unit tests, TDD): every cluster ≤128 tris/≤128 verts;
   `group.parent_error ≥ max(self_error of its clusters)`; each group LOD sphere contains its
   clusters' LOD spheres; for a sweep of thresholds the cut's triangle count is monotonic and the
   cut at threshold 0 equals the source triangle set.

### 8.3 Runtime GPU data layout

Global pools (sub-allocated per mesh, one storage buffer each; respect 128 MiB binding default):

```
struct VgCluster {            // 48 B
  vertex_offset: u32,         // into vertex pool
  triangle_offset: u32,       // byte offset into triangle pool (u8 x3, read as u32 words)
  counts: u32,                // vertex_count u8 | triangle_count u8 | material_slot u8 | flags
  group: u32,
  cull_sphere: vec4<f32>,     // center.xyz, radius (object space)
  self_lod: vec4<f32>,        // sphere of the group that created this cluster
  self_error: f32, parent_error: f32, _pad: vec2<u32>,  // parent_error copied from its group
}
struct VgBvhNode { lod_sphere: vec4<f32>, max_parent_error: f32, cull_sphere_or_aabb: …,
                   child_offset: u32, child_count: u32 /* leaf: group index */ }
struct VgVertex { position: vec3<f32>, normal_oct: u32, uv: vec2<f32> }   // 24 B, compress later
struct VgInstance { world_from_local: mat3x4, prev_world_from_local: mat3x4,
                    mesh_root_nodes: u32, cluster_base: u32, material_base: u32, flags: u32 }
```

Per view, per frame:

- `visible_clusters: array<vec2<u32>>` — (instance, cluster); index < 2^25.
- `visible_triangles: array<u32>` — `visible_cluster << 7 | triangle`; the raster input.
- `draw_args: DrawIndirectArgs` (`vertex_count = 3 × triangles`, `instance_count = 1`),
  `dispatch_args` for each cull stage, counters; pass-2 candidate queues for instances, nodes and
  clusters (Bevy places these at the far end of the same buffers).
- `vis: R32Uint` attachment, `depth: Depth32Float` (reverse-Z), `hzb: R32Float` full mip chain,
  `material_depth: Depth16Unorm`, G-buffer targets.

### 8.4 Frame passes (RenderGraph nodes, R5.1/R5.3)

1. **Upload**: dirty instances/transforms (sparse), keep `prev_world_from_local`.
2. **Clear** counters and indirect args (compute).
3. **Instance cull (pass 1)**: frustum + previous HZB with previous transforms; visible → seed BVH
   queue with root nodes; occluded → instance candidates.
4. **BVH cull (pass 1)**, `max_depth` indirect dispatches: drop a node if
   `project(max_parent_error) ≤ τ` (too detailed) or outside frustum; occluded vs previous HZB →
   node candidates; leaves → cluster queue.
5. **Cluster cull (pass 1)**: draw iff `project(parent_error) > τ && project(self_error) ≤ τ`,
   frustum, previous HZB; visible → append to `visible_clusters` and expand its triangles into
   `visible_triangles` (one workgroup per cluster, atomicAdd on `draw_args.vertex_count`);
   occluded → cluster candidates. `τ` = 1 px; error projected as in §2 with instance scale.
6. **Raster pass 1**: one `drawIndirect`, vertex pulling, `flat` id output, depth test
   GreaterEqual (reverse-Z), clears vis/depth.
7. **HZB build** from depth (compute downsample; min for reverse-Z; manual 2×2/4×4 loads since no
   min-reduction sampler).
8. **Cull pass 2** (instances → BVH → clusters) on the candidate queues with current transforms and
   current HZB; append to the same lists after pass-1 entries.
9. **Raster pass 2**: second `drawIndirect` over the new range (offset via storage buffer, not
   `first_instance`); `LoadOp::Load`.
10. **HZB build** for the next frame (and for pass-2 of shadow views).
11. **Material classify**: fullscreen pass writes `material_depth = material_id / 65535`
    (discard background, as Bevy does for a 2× win, 0.16 post).
12. **Material passes**: per material pipeline, fullscreen triangle at its material depth with
    `depth_compare = Equal`; decode vis → (cluster, triangle), fetch 3 vertices, barycentrics +
    analytic derivatives (`textureSampleGrad`), evaluate material, write G-buffer. Later: tile
    classification in compute (8×4 or 64×64 bins per Nanite p.104) to skip empty regions.
13. **Lighting** (compute or fullscreen) from G-buffer + depth — shared with non-virtual meshes.
14. **Shadow views**: steps 2–10 depth-only per view (Bevy runs the same sequence per shadow view).

### 8.5 Capability tiers in the RHI

| Tier | Requirements | Adds |
|---|---|---|
| Base (WebGPU core, Vulkan) | storage buffers, compute, `drawIndirect`, `dispatchWorkgroupsIndirect`, R32Uint render target | everything in 8.4 |
| Atomic64 | Vulkan `shaderBufferInt64Atomics`; WebGPU `"atomic-vec2u-min-max"` | 64-bit vis buffer in a storage buffer (`depth:32 | cluster:25 | tri:7`), compute SW raster for clusters ≤ ~32–64 px; HW raster writes through the same atomics |
| Subgroups | WebGPU `"subgroups"`, Vulkan subgroup ops | faster compaction/prefix sums in cull and expand |
| Persistent culling | Vulkan only, opt-in | single-dispatch BVH traversal (Nanite: ~25 % faster, relies on undefined scheduling) |

### 8.6 Risks / open items

- Per-triangle expansion (step 5) writes 4 B per visible triangle; non-indexed draws shade each
  corner separately (no post-transform cache). Measure against the instanced `128*3` + NaN-padding
  variant; Bevy found padding slow at 64-triangle clusters before it had SW raster (0.14 post).
- Material count drives the number of fullscreen draws; tile classification is the mitigation.
- Streaming/paging of cluster data (Nanite) is out of scope here; per-cluster vertex copies keep
  that option open.
- Visible-cluster ids are limited to 2^25 per view (Bevy hit this limit with 1042 × 32217-meshlet
  instances, 0.15 post); size buffers from a configurable budget and degrade by raising `τ`.
