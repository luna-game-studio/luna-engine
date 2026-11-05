# Virtual geometry: runtime

Resolves the map ticket "Virtual geometry design" together with `docs/design/virtual-geometry-assets.md` (offline format and builder). Evidence: `docs/research/virtual-geometry.md`. Requirement R5.4.

## Decisions

- **Asset**: `luna-vgeo` LVGM meshes built offline with meshoptimizer's `clod_build`, which produces clusters of ≤128 triangles, a cluster LOD DAG with monotonic errors and nested LOD spheres, and a BVH over groups. Loading validates every offset, so the GPU never reads out of bounds.
- **Selection rule**: a cluster is drawn iff its group's simplification error is perceptible and its own error is not (`project(parent_error) > τ && project(self_error) ≤ τ`). The default τ is 1 px. The CPU `luna_vgeo::select_cut` is the reference oracle the GPU pass is tested against.
- **Error projection**: an error `e` at a LOD sphere `(c, r)` is projected conservatively, as seen from the closest point of the sphere: `e * proj_scale / max(dist(eye, c) - r, near)`, where `proj_scale = viewport_height / (2 * tan(fov_y / 2))`. Instance scale multiplies both `e` and `r`.
- **Traversal, phased**:
  1. *Flat cull* (first version, replaced): one compute thread per (visible instance, cluster), linear in the cluster count of the visible instances.
  2. *BVH traversal* (built): a GPU instance cull seeds a node queue with each visible instance's per-level BVH roots; per-level indirect dispatches over `VgBvhNode`s discard subtrees whose `max_parent_error` projects to ≤ τ, or whose node bounds (a sphere around the cull spheres below the node, computed at upload) are outside the frustum or hidden; leaves queue their group's clusters for the exact cluster test. Cost follows the drawn cut instead of the total (1 of 807 clusters tested for a distant `cube_sphere(64)`), and the cut still equals `select_cut`. CPU work per frame does not depend on the scene's clusters, and its recorded commands not on the instance count.
- **Occlusion**: two-pass HZB culling of instances, BVH nodes and clusters (pass 1 against the previous frame's depth with previous transforms, pass 2 re-tests what pass 1 rejected against the depth pass 1 drew). It never changes the image; `render.set_occlusion` turns it off and `render.stats` reports `occluded_instances`, `occluded_nodes` and `occluded_clusters`. Details in `docs/design/renderer.md`, Implementation.
- **Rasterization**: hardware raster of the expanded triangle list on every backend. The 64-bit atomic software rasterizer for small clusters is a Vulkan-only optional tier (`Capabilities.int64_atomics`), added after BVH traversal, and never required.
- **Streaming**: all cluster data is resident in v1. The per-cluster vertex copies in the asset format keep page-based streaming possible later.
- **Agent visibility**: `render.stats` reports the visible instances, clusters and triangles, the clusters tested, and what occlusion culled. The `lod` debug view colors pixels by DAG depth, and `render.set_lod_threshold` lets an agent watch the cut change.
