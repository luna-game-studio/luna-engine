# Renderer: GPU-driven deferred pipeline (`luna-renderer`)

Resolves the map ticket "GPU-driven deferred pipeline". Evidence: `docs/research/virtual-geometry.md` §8, `docs/research/rhi-vulkan-webgpu.md`. Builds on `docs/design/rhi.md`, `docs/design/render-graph.md`, `docs/design/virtual-geometry-assets.md`. Requirements R5.2, R5.3, R6.

## Decisions

1. **One geometry path.** All opaque geometry is drawn as clusters from `luna-vgeo` meshes. A small mesh is a `VgMesh` with a single LOD level. GPU-driven culling, virtual geometry and the visibility buffer are one pipeline, not three.
2. **Visibility-buffer deferred.** Rasterization writes only `vis: R32Uint` (`visible_cluster << 7 | triangle`) and `depth: Depth32Float` (reverse-Z). A compute **material resolve** pass rebuilds each pixel's surface from the visibility buffer and writes the G-buffer. A compute **lighting** pass shades from the G-buffer.
3. **Materials v1 are parameter sets** in a storage buffer: `base_color: vec4`, `metallic`, `roughness`, `emissive: vec3`. All materials resolve in one compute dispatch, so the per-material depth-equal trick is not needed. Textured materials come later, behind the bindless capability.
4. **Portable path first.** Every pass uses only what WebGPU guarantees (`drawIndirect`, `dispatchWorkgroupsIndirect`, storage buffers, R32Uint color targets, 32-bit atomics). Vulkan-only accelerations stay optional and are picked from `Capabilities`.
5. **The renderer is a static engine module** (`luna.renderer`). It reads ECS components, owns GPU resources, adds one `Stage::Render` system and registers capabilities. Disabling it releases its GPU resources and keeps World data.

## ECS vocabulary (POD components, registered by the module)

| Component | Fields |
|---|---|
| `Transform` | `translation: [f32;3]`, `rotation: [f32;4]` (quaternion xyzw), `scale: [f32;3]` |
| `Camera` | `fov_y: f32` (radians), `near: f32`, `active: u32` (nonzero = main camera) |
| `MeshInstance` | `mesh: u32` (index into `RenderAssets` meshes), `material: u32` |
| `DirectionalLight` | `direction: [f32;3]`, `color: [f32;3]`, `illuminance: f32` |
| `PointLight` | `color: [f32;3]`, `intensity: f32`, `range: f32` (position from `Transform`) |

Assets live in the `RenderAssets` resource: `add_mesh(VgMesh) -> u32`, `add_material(Material) -> u32`. Meshes are sub-allocated into global GPU pools: clusters, groups, vertices, triangles.

## GPU data

- Pools: `VgCluster[]`, `VgGroup[]`, `VgVertex[]`, triangle bytes as `u32` words, and `MeshInfo { cluster_offset, cluster_count, vertex_offset, triangle_offset }` per mesh.
- Per frame:
  - `Instance { world_from_local: mat4x4, normal_matrix (mat3 in mat4), mesh, material, max_scale }[]`;
  - `View { clip_from_world, world_from_clip, position, viewport size, lod_threshold_px, frustum planes }`;
  - `Light[]`.
- Per view, per frame:
  - `visible_clusters: array<vec2<u32>>` (instance, global cluster);
  - `visible_triangles: array<u32>` (`visible_cluster << 7 | tri`);
  - `draw_args: DrawIndirectArgs`;
  - `dispatch_args`;
  - counters.
  - Budgets are configurable (default 2^20 visible clusters, 2^24 triangles). When a budget is exceeded the overflow is dropped and reported in `render.stats`.

## Frame (render graph passes)

1. **upload**: write dirty instances, view and lights with `write_buffer`.
2. **clear**: zero counters and indirect args (compute).
3. **cluster cull** (compute, one thread per (instance, cluster) of visible instances). It keeps a cluster when:
   - the LOD cut holds (`project(parent_error) > τ && project(self_error) ≤ τ`, with errors projected from the cluster's group LOD spheres, scaled by the instance's `max_scale`); and
   - its cull sphere intersects the frustum.

   Kept clusters are appended to `visible_clusters`; the triangle count goes into `draw_args.vertex_count` with `atomicAdd(3 * n)`; the expansion goes into `dispatch_args`.
4. **expand** (compute, indirect dispatch, one workgroup per visible cluster): write the cluster's triangle ids into `visible_triangles`.
5. **raster** (render, `drawIndirect`): vertex pulling from pools via `visible_triangles[vertex_index / 3]`, flat id output, reverse-Z depth test `Greater`, clear vis to `0xFFFFFFFF` and depth to 0.
6. **material resolve** (compute, per pixel):
   - decode `vis` into the triangle, fetch its 3 vertices, transform them, and compute barycentrics from the pixel ray;
   - interpolate the normal and uv;
   - write the G-buffer: `albedo_metal: Rgba8Unorm`, `normal_rough: Rgba16Float` (world normal xyz + roughness), `emissive: Rgba16Float`.
7. **lighting** (compute, per pixel): GGX/Lambert for the directional light and point lights, plus a constant ambient term → `hdr: Rgba16Float`. Background pixels get a sky color.
8. **tonemap** (render, fullscreen triangle): ACES-fit tonemap of `hdr` into the output target, which is the surface frame or an offscreen `Rgba8Unorm` target for headless runs and tests. With debug views it instead shows albedo, normals, cluster ids or LOD level.

Phase 2 adds **two-pass HZB occlusion culling** to steps 3–5:

- Pass 1 tests clusters against the previous frame's HZB using the previous transforms. The rejected clusters become candidates.
- Raster pass 1 draws the kept clusters.
- An HZB is then built from the new depth.
- Pass 2 re-tests the candidates against it, and raster pass 2 draws them with `LoadOp::Load`.
- Finally the HZB is rebuilt for the next frame.

## Backends and testing

- Native default backend: Vulkan when the `vulkan` feature is built and a device exists, otherwise wgpu. On the web: wgpu (WebGPU). `RendererConfig` can force one.
- All shaders are WGSL validated by naga in unit tests (CPU-only).
- GPU tests render small scenes offscreen and read pixels back on every available backend:
  - a lit sphere has its expected center color and background;
  - the cluster cut count equals `luna_vgeo::select_cut` for the same view (GPU against the CPU oracle);
  - a far camera draws fewer triangles than a near one.
- Readback is native-only. Browser runs are checked with the demo.

## Agent capabilities (registered by `luna.renderer`)

| Capability | Effect | Purpose |
|---|---|---|
| `render.stats` | read_only | backend, frame time, visible instances/clusters/triangles, budget overflow |
| `render.set_debug_view` | mutating | `lit`, `albedo`, `normal`, `clusters`, `lod` |
| `render.set_lod_threshold` | mutating | screen-space error threshold in pixels |
| `render.describe_frame` | read_only | the compiled render graph (`describe()` JSON) |
| `render.screenshot` | read_only | write the last frame as PNG to a path (native) |
| `render.add_mesh_sphere` | mutating | add a procedural sphere mesh asset (for agent-built test scenes) |
