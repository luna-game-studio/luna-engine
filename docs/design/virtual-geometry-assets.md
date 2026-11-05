# Virtual geometry assets (`luna-vgeo`)

Asset half of the map ticket "Virtual geometry design" (the runtime half, culling and raster passes, is added later). Evidence: `docs/research/virtual-geometry.md` §1, §2, §8.2, §8.3. Requirement R5.4.

## Crate shape

- `luna-vgeo` always compiles the **format** (POD structs, `VgMesh`, serialization, octahedral normals) and the **CPU reference cut** `select_cut`. This part builds for `wasm32-unknown-unknown`.
- The **builder** (`luna_vgeo::builder`) sits behind the `builder` feature and is native only: it uses `meshopt` 0.7 (meshoptimizer 1.3 + `clusterlod.h`), whose `clusterlod` code is not compiled for wasm32.
- Tests enable `builder` through a dev-dependency on the crate itself, so `cargo test -p luna-vgeo` runs everything.

## GPU structs

All `#[repr(C)]`, `bytemuck::Pod`, 4-byte scalars and `[f32; 4]` spheres (`center.xyz, radius`, mesh space). `VgCluster`, `VgGroup` and `VgBvhNode` match a WGSL struct with the same field order (`vec4<f32>` spheres, `vec2<u32>` padding) byte for byte. `VgVertex` is 24 B, so its WGSL struct must use scalar `f32` fields for position (a `vec3<f32>` member would align to 16 and make the stride 32).

| Struct | Size | Fields |
|---|---|---|
| `VgCluster` | 64 B | `vertex_offset u32`, `triangle_offset u32` (bytes), `vertex_count u8`, `triangle_count u8`, `_reserved [u8;2]` (the three read as one `u32` word in shaders), `group u32`, `cull_sphere vec4`, `self_lod_sphere vec4`, `self_error f32`, `parent_error f32`, `_pad [u32;2]` |
| `VgGroup` | 32 B | `lod_sphere vec4`, `parent_error f32` (`f32::MAX` if terminal), `first_cluster u32`, `cluster_count u32`, `depth u32` |
| `VgBvhNode` | 32 B | `lod_sphere vec4`, `max_parent_error f32`, `child_offset u32`, `child_count u32` (0 = leaf), `group u32` (leaf only, else `u32::MAX`) |
| `VgVertex` | 24 B | `position vec3`, `normal_oct u32` (octahedral, `unpack2x16snorm`), `uv vec2` |

Pools in `VgMesh`:

- `clusters`, grouped: the clusters of group `g` are `clusters[first_cluster..][..cluster_count]`.
- `vertices`: each cluster owns a contiguous copy of its vertices at `vertex_offset` (no sharing between clusters; keeps streaming per cluster possible later).
- `triangles`: `u8 × 3` local indices per triangle at `triangle_offset` (byte offset, not 4-aligned; shaders read `u32` words and extract bytes). The pool is padded to a multiple of 4 bytes.
- `nodes`: BVH forest, one tree per DAG level; `nodes[0..level_count]` are the roots.

Error semantics (same as Nanite / clusterlod):

- `self_error` / `self_lod_sphere`: the simplification that **produced** the cluster (0 and the cluster's own bounds for source-resolution clusters).
- `parent_error` / `VgGroup::lod_sphere`: the simplification of the cluster's **own group** into the next level. Copied into the cluster so the cull shader reads one struct for the error, the sphere comes from the group.
- Draw iff `project(parent_error, group sphere) > τ && project(self_error, self sphere) ≤ τ`.
- Offline guarantees (tested): `group.parent_error ≥ self_error` of each member, group LOD sphere contains each member's self LOD sphere, BVH node error is the max of its children and its sphere contains theirs.

`cull_sphere` is the tight sphere of the cluster's own triangles (`meshopt_computeClusterBounds`) and is only for frustum/occlusion culling. BVH node spheres are LOD spheres, which only approximately bound the geometry; the runtime design decides whether nodes need separate cull bounds.

## Serialization

`VgMesh::to_bytes` / `from_bytes`: a 32-byte header (`magic "LVGM"`, `version = 1`, `level_count`, then the element counts of clusters, groups, nodes, vertices and triangle bytes), followed by the five sections in that order as raw little-endian struct arrays. The crate refuses to compile on big-endian targets.

`from_bytes` rejects wrong magic, other versions, truncated data, and any reference outside its pool (cluster vertex/triangle ranges, local indices ≥ `vertex_count`, cluster → group, group → clusters, node → children/group, `level_count` > nodes). A loaded mesh is therefore safe to upload without the shaders bounds-checking.

## Builder

`builder::build(&SourceMesh) -> VgMesh`, with `SourceMesh { positions, normals, uvs, indices }`:

1. Validate input (equal attribute lengths, index count multiple of 3, indices in range); panics otherwise.
2. `clod_build` with `clod_default_config(128)` (≤128 triangles and ≤128 vertices per cluster, partition size 16, simplify ratio 0.5, stuck threshold 0.85, permissive simplification with sloppy fallback). Attributes = normal (weight 0.5) + uv (weight 1.0); all five channels are in `attribute_protect_mask`, so permissive simplification does not collapse across normal or UV seams.
3. In the per-group callback: append the `VgGroup`, then each cluster with `clod_local_indices` → copied vertices + `u8` triangles, `self_*` from the producing group, `cull_sphere` from `compute_cluster_bounds`.
4. `clod_build_hierarchy(groups, 8, level_count)` → `VgBvhNode`s.

`builder::cube_sphere(n)` makes a `6·n²·2`-triangle unit sphere with UV seams on the cube edges; tests and the `cook` example use it.

Stats for `cube_sphere(64)` (49 152 triangles, release build, 85 ms):

| depth | groups | clusters | triangles |
|---|---|---|---|
| 0 | 24 | 387 | 49 152 |
| 1 | 13 | 206 | 24 574 |
| 2 | 7 | 108 | 12 278 |
| 3 | 3 | 54 | 6 136 |
| 4 | 2 | 26 | 3 066 |
| 5–9 | 1 each | 14, 6, 3, 2, 1 | 1 532 … 94 |

Total 807 clusters, 54 groups, 10 levels, 64 BVH nodes. Cut at uniform mesh-space error τ: 0 → 49 152 triangles, 1e-3 → 12 278, 1e-2 → 1 532, 1e-1 → 190, coarsest → 94.

## CPU reference cut

`select_cut(mesh, imperceptible)` tests every cluster with the draw condition above and returns cluster indices in order; `imperceptible(sphere, error)` does the projection and threshold. It is the oracle for the GPU cull shader. A test also traverses the BVH forest the way the GPU will (descend while `max_parent_error` is perceptible, test the leaf group's clusters by `self_error`) and checks it finds the same cut.

## Not yet done

- No vertex welding or `optimize_vertex_fetch` before building; no position quantization or other compression.
- One material per mesh (`_reserved` bytes are where a material slot and flags go).
- The coarsest level can stay above one cluster when groups get stuck; such groups are terminal (`parent_error = f32::MAX`) and always drawn at coarse thresholds.
