# Virtual geometry assets (`luna-vgeo`)

Asset half of the map ticket "Virtual geometry design" (the runtime half, culling and raster passes, is `docs/design/virtual-geometry-runtime.md`). Evidence: `docs/research/virtual-geometry.md` §1, §2, §8.2, §8.3. Requirement R5.4.

## Crate shape

- `luna-vgeo` always compiles the **format** (POD structs, `VgMesh`, serialization, octahedral normals) and the **CPU reference cut** `select_cut`. This part builds for `wasm32-unknown-unknown`.
- The **builder** (`luna_vgeo::builder`) sits behind the `builder` feature and is native only: it uses `meshopt` 0.7 (meshoptimizer 1.3 + `clusterlod.h`), whose `clusterlod` code is not compiled for wasm32.
- Tests enable `builder` through a dev-dependency on the crate itself, so `cargo test -p luna-vgeo` runs everything.

## GPU structs

All `#[repr(C)]`, `bytemuck::Pod`, 4-byte scalars and `[f32; 4]` spheres (`center.xyz, radius`, mesh space). `VgCluster`, `VgGroup` and `VgBvhNode` match a WGSL struct with the same field order (`vec4<f32>` spheres) byte for byte. `VgVertex` is 16 B, read in WGSL as four `u32` words.

| Struct | Size | Fields |
|---|---|---|
| `VgCluster` | 64 B | `vertex_offset u32`, `triangle_offset u32` (bytes), `vertex_count u8`, `triangle_count u8`, `material u8` (material slot), `_reserved u8` (the four read as one `u32` word in shaders), `group u32`, `cull_sphere vec4`, `self_lod_sphere vec4`, `self_error f32`, `parent_error f32`, `cone [i8;4]` (normal cone axis xyz and cutoff, snorm8, `unpack4x8snorm`), `_pad u32` |
| `VgGroup` | 32 B | `lod_sphere vec4`, `parent_error f32` (`f32::MAX` if terminal), `first_cluster u32`, `cluster_count u32`, `depth u32` |
| `VgBvhNode` | 32 B | `lod_sphere vec4`, `max_parent_error f32`, `child_offset u32`, `child_count u32` (0 = leaf), `group u32` (leaf only, else `u32::MAX`) |
| `VgVertex` | 16 B | `position [u16;3]` + `_pad u16` (unorm16 in the mesh's position bounds, `unpack2x16unorm`), `normal_oct u32` (octahedral, `unpack2x16snorm`), `uv [u16;2]` (unorm16 in the mesh's UV bounds) |
| `VgQuantization` | 40 B | `position_min [f32;3]`, `position_extent [f32;3]`, `uv_min [f32;2]`, `uv_extent [f32;2]`: a value is `min + extent * q / 65535` |

`VgQuantization::{position, uv}` decode a vertex exactly as the shaders do; `covering`, `quantize_position` and `quantize_uv` encode.

Pools in `VgMesh`:

- `clusters`, grouped: the clusters of group `g` are `clusters[first_cluster..][..cluster_count]`.
- `vertices`: each cluster owns a contiguous copy of its vertices at `vertex_offset` (no sharing between clusters; keeps streaming per cluster possible later), quantized by the mesh's `quantization`.
- `triangles`: `u8 × 3` local indices per triangle at `triangle_offset` (byte offset, not 4-aligned; shaders read `u32` words and extract bytes). The pool is padded to a multiple of 4 bytes.
- `nodes`: BVH forest, one tree per DAG level; `nodes[0..level_count]` are the roots.

Error semantics (same as Nanite / clusterlod):

- `self_error` / `self_lod_sphere`: the simplification that **produced** the cluster (0 and the cluster's own bounds for source-resolution clusters).
- `parent_error` / `VgGroup::lod_sphere`: the simplification of the cluster's **own group** into the next level. Copied into the cluster so the cull shader reads one struct for the error, the sphere comes from the group.
- Draw iff `project(parent_error, group sphere) > τ && project(self_error, self sphere) ≤ τ`.
- Offline guarantees (tested): `group.parent_error ≥ self_error` of each member, group LOD sphere contains each member's self LOD sphere, BVH node error is the max of its children and its sphere contains theirs.

`cull_sphere` is the tight sphere of the cluster's own triangles (`meshopt_computeClusterBounds`) and is only for frustum/occlusion culling. `cone` is the same call's normal cone (`cone_axis_s8`, `cone_cutoff_s8`, rounded conservatively by meshoptimizer). `VgCluster::faces_away_from(eye)` is the back-face test the cull shader runs, for a mesh-space eye: `dot(c - eye, axis) >= cutoff * |c - eye| + r` with `(c, r)` the cull sphere; every triangle of a cluster it accepts faces away (tested on the decoded positions). BVH node spheres are LOD spheres, which only approximately bound the geometry, so the renderer computes separate node cull spheres at upload (`node_bounds`, see `docs/design/renderer.md`).

## Serialization

`VgMesh::to_bytes` / `from_bytes`: a 72-byte header (`magic "LVGM"`, `version = 2`, `level_count`, the element counts of clusters, groups, nodes, vertices and triangle bytes, then the `VgQuantization`), followed by the five sections in that order as raw little-endian struct arrays. Version 1 (float vertices, no cones or material slots) is rejected. The crate refuses to compile on big-endian targets.

`from_bytes` rejects wrong magic, other versions, truncated data, and any reference outside its pool (cluster vertex/triangle ranges, local indices ≥ `vertex_count`, cluster → group, group → clusters, node → children/group, `level_count` > nodes). A loaded mesh is therefore safe to upload without the shaders bounds-checking.

## Builder

`builder::build(&SourceMesh) -> VgMesh`, with `SourceMesh { positions, normals, uvs, indices, materials }` (`materials`: one slot per triangle, empty = slot 0):

1. Validate input (equal attribute lengths, index count multiple of 3, indices in range, `materials` empty or one per triangle); panics otherwise.
2. Weld bit-identical vertices (position, normal and UV; `meshopt_generateVertexRemap`), so a triangle soup or a mesh split per face simplifies as one surface.
3. Quantize positions and UVs to 16 bits in their bounds. Clustering, bounds, cones and errors use the decoded positions, so they describe exactly the geometry the GPU draws.
4. Each material slot is built on its own (its triangles only, with every vertex at a position shared by several slots locked, so the slots keep meeting without cracks; tested: every cut is watertight), so every cluster has one material; all slots share the group, cluster and BVH arrays.
5. `clod_build` with `clod_default_config(128)` (≤128 triangles and ≤128 vertices per cluster, partition size 16, simplify ratio 0.5, stuck threshold 0.85, permissive simplification with sloppy fallback). Attributes = normal (weight 0.5) + uv (weight 1.0); all five channels are in `attribute_protect_mask`, so permissive simplification does not collapse across normal or UV seams.
6. In the per-group callback: append the `VgGroup`, then each cluster with `clod_local_indices` → copied vertices + `u8` triangles, `self_*` from the producing group, `cull_sphere` and `cone` from `compute_cluster_bounds`, `material` from the slot.
7. `clod_build_hierarchy(groups of every slot, 8, level_count)` → `VgBvhNode`s.

`builder::cube_sphere(n)` makes a `6·n²·2`-triangle unit sphere with UV seams on the cube edges; tests and the `cook` example use it.

Stats for `cube_sphere(64)` (49 152 triangles, release build, 120 ms):

| depth | groups | clusters | triangles |
|---|---|---|---|
| 0 | 23 | 387 | 49 152 |
| 1 | 13 | 205 | 24 572 |
| 2 | 6 | 107 | 12 276 |
| 3 | 3 | 53 | 6 136 |
| 4 | 2 | 26 | 3 064 |
| 5–9 | 1 each | 13, 6, 3, 2, 1 | 1 530 … 94 |

Total 803 clusters, 52 groups, 10 levels, 62 BVH nodes, 65 847 vertices. Cut at uniform mesh-space error τ: 0 → 49 152 triangles, 1e-3 → 12 276, 1e-2 → 1 530, 1e-1 → 190, coarsest → 94. The LVGM file is 1 403 144 bytes, 27% less than the 1 930 608 bytes of version 1 with 24-byte float vertices. Seen from distance 4, 367 of the 803 clusters face away.

## CPU reference cut

`select_cut(mesh, imperceptible)` tests every cluster with the draw condition above and returns cluster indices in order; `imperceptible(sphere, error)` does the projection and threshold. It is the oracle for the GPU cull shader. A test also traverses the BVH forest the way the GPU does (descend while `max_parent_error` is perceptible, test the leaf group's clusters by `self_error`) and checks it finds the same cut.

## Not yet done

- No `optimize_vertex_fetch` (each cluster copies its vertices anyway) and no entropy coding of the sections (`meshopt_encodeVertexBuffer`); the GPU reads the pools as stored.
- The coarsest level can stay above one cluster when groups get stuck; such groups are terminal (`parent_error = f32::MAX`) and always drawn at coarse thresholds.
