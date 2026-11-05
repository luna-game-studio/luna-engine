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

## Implementation (v1, phase 1)

`crates/luna-renderer`. What the code does where it differs from or adds to the plan above:

- **Configuration.** `RendererModule::new(RendererConfig { target, backend, max_visible_clusters, max_visible_triangles })`. `Target::Offscreen { width, height }` or `Target::Window`; `Backend::Auto | WebGpu | Vulkan | Null`. The crate feature `vulkan` enables `luna-rhi/vulkan`. `Auto` tries Vulkan (with the feature), then wgpu, then falls back to the null backend with a warning, so headless runs without a GPU still record and validate frames. `Vulkan` without the feature uses wgpu.
- **Window.** The renderer depends on `luna-platform` and reads its own resource `RenderWindow(Arc<luna_platform::Window>)`, so `luna` can depend on the renderer without a cycle. The `luna` runner (or a game) inserts it next to `MainWindow`; frames are skipped while it is missing or the window has zero size. On wasm32 the device is created asynchronously and the first frames are skipped until it exists.
- **World resources.** `Renderer` owns the `luna_rhi::Device`, the transient pool, the pipelines and all GPU buffers; disabling the module removes it, which releases every GPU object. `RenderAssets` (CPU copies of meshes and materials) and `RenderSettings` (debug view, LOD threshold) are World data and survive disable/enable; on re-enable the pools are uploaded again.
- **Pools.** `MeshInfo` stays on the CPU. Pool copies of `VgCluster`/`VgGroup` get global vertex, triangle, group and cluster offsets at upload, so shaders need no per-mesh offsets. Adding a mesh re-uploads every mesh (marked shortcut).
- **Instances.** The CPU frustum-culls instances with a mesh bounding sphere (from all cluster cull spheres) and emits one cull chunk `(instance, first cluster, count ≤ 64)` per 64 clusters of each visible instance; the cull pass runs one 64-thread workgroup per chunk. `Instance` is `{ world_from_local, normal_from_local, material, max_scale }`; the mesh index is not needed on the GPU.
- **Per-frame lists.** `visible_clusters` entries are `vec4<u32>` `(instance, global cluster, first triangle slot, kept triangle count)` instead of `vec2`, so expand needs no second counter. Triangle slots are reserved with one `atomicAdd`; a reservation past the budget fails, and every later one too, so kept triangles stay contiguous. Cluster overflow and triangle overflow are counted separately.
- **Passes.** `upload` is host `write_buffer` before the graph is built (not a pass). `clear` is a transfer `ClearBuffer` of the 32-byte counters. A one-thread `finalize_args` pass after the cull writes `draw_args` (offset 0) and `dispatch_args` (offset 16, a 2D grid when there are more than 65535 visible clusters) into one 32-byte buffer. Then `expand`, `raster` (`CullMode::None`), `material_resolve` (ray/triangle barycentrics, normals only: no UVs until materials have textures), `lighting`, `tonemap`. With `Target::Window` a `present` pass copies the offscreen output to the surface (manual sRGB encode when the surface format is not sRGB).
- **Output.** Every frame is tonemapped into a persistent `Rgba8UnormSrgb` texture (not `Rgba8Unorm`), which `render.screenshot` and `Renderer::read_frame` read back. Shading units are not physical yet: radiance is `color * illuminance` (directional) or `color * intensity / d²` with a smooth range window (point); ambient is `0.03 * albedo`, the sky a constant HDR color.
- **LOD.** `LodProjection` is the CPU form of the shader's test, written as `error * max_scale * proj_scale <= threshold * max(dist - r * max_scale, near)` (no division, so `parent_error = f32::MAX` is always perceptible). Tests pass it to `luna_vgeo::select_cut`.
- **Agent capabilities.** `render.stats` reads the cull counters back on demand (a blocking read, so `visible_*` are null in the browser). `render.describe_frame` rebuilds and compiles the last frame's graph without running it (no `present` pass). `render.screenshot` takes an optional `path` (default `luna-screenshot.png` in the temp directory). `render.add_mesh_sphere { subdivisions }` uses the native builder and fails on wasm32.
- **Tests.** Naga validation of every shader (CPU), the null-backend module tests (capability check, stats, CPU instance culling, `describe_frame` pass order, disable/enable keeping World data), and GPU tests on wgpu and, with `--features vulkan`, Vulkan: a lit sphere's center against the same sphere lit from behind and the corner against a sky-only frame; the GPU cluster count equals `select_cut` for a rotated, scaled instance at five distances and two thresholds (512 px, `cube_sphere(64)`); far fewer triangles than near; a coarser threshold draws fewer triangles; debug views change the image.
