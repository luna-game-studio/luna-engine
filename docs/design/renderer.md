# Renderer: GPU-driven deferred pipeline (`luna-renderer`)

Resolves the map ticket "GPU-driven deferred pipeline". Evidence: `docs/research/virtual-geometry.md` §8, `docs/research/rhi-vulkan-webgpu.md`. Builds on `docs/design/rhi.md`, `docs/design/render-graph.md`, `docs/design/virtual-geometry-assets.md`. Requirements R5.2, R5.3, R6.

## Decisions

1. **One geometry path.** All opaque geometry is drawn as clusters from `luna-vgeo` meshes. A small mesh is a `VgMesh` with a single LOD level. GPU-driven culling, virtual geometry and the visibility buffer are one pipeline, not three.
2. **Visibility-buffer deferred.** Rasterization writes only `vis: R32Uint` (`visible_cluster << 7 | triangle`) and `depth: Depth32Float` (reverse-Z). A compute **material resolve** pass rebuilds each pixel's surface from the visibility buffer and writes the G-buffer. A compute **lighting** pass shades from the G-buffer.
3. **Materials are parameter sets** in a storage buffer: `base_color: vec4`, `metallic`, `roughness`, `emissive: vec3`, plus three texture indices (`base_color_tex`, `normal_tex`, `metal_rough_tex`). All materials resolve in one compute dispatch, so the per-material depth-equal trick is not needed. Textures are fetched by slot on the bindless path and from one array texture otherwise (`docs/design/bindless.md`).
4. **Portable path first.** Every pass uses only what WebGPU guarantees (`drawIndirect`, `dispatchWorkgroupsIndirect`, storage buffers, R32Uint color targets, 32-bit atomics). Vulkan-only accelerations stay optional and are picked from `Capabilities`.
5. **The renderer is a static engine module** (`luna.renderer`). It reads ECS components, owns GPU resources, adds one `Stage::Render` system and registers capabilities. Disabling it releases its GPU resources and keeps World data.

## ECS vocabulary (POD components, registered by the module)

| Component | Fields |
|---|---|
| `Transform` | `translation: [f32;3]`, `rotation: [f32;4]` (quaternion xyzw), `scale: [f32;3]` |
| `Camera` | `fov_y: f32` (radians), `near: f32`, `active: u32` (nonzero = main camera) |
| `MeshInstance` | `mesh: u32` (index into `RenderAssets` meshes), `material: u32` (the material of cluster slot 0; slot `s` draws `material + s`) |
| `DirectionalLight` | `direction: [f32;3]`, `color: [f32;3]`, `illuminance: f32` |
| `PointLight` | `color: [f32;3]`, `intensity: f32`, `range: f32` (position from `Transform`) |

Assets live in the `RenderAssets` resource: `add_mesh(VgMesh) -> u32`, `add_material(Material) -> u32`, `add_texture(width, height, rgba8) -> u32`. Meshes are sub-allocated into global GPU pools: clusters, groups, vertices, triangles.

## GPU data

- Pools: `VgCluster[]`, `VgGroup[]`, `VgVertex[]` (quantized, 16 B), triangle bytes as `u32` words, and `MeshInfo { cluster_offset, cluster_count, vertex_offset, triangle_offset }` per mesh.
- Per frame:
  - `Instance { world_from_local: mat4x4, normal_matrix (mat3 in mat4), mesh, material, max_scale }[]` (built: persistent, only changed slots rewritten);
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
3. **cluster cull** (compute; built as GPU instance culling, then BVH traversal down to the clusters of reached groups, see Implementation). It keeps a cluster when:
   - the LOD cut holds (`project(parent_error) > τ && project(self_error) ≤ τ`, with errors projected from the cluster's group LOD spheres, scaled by the instance's `max_scale`); and
   - its cull sphere intersects the frustum; and
   - its normal cone does not face away from the eye (back-face culling, see Implementation).

   Kept clusters are appended to `visible_clusters`; the triangle count goes into `draw_args.vertex_count` with `atomicAdd(3 * n)`; the expansion goes into `dispatch_args`.
4. **expand** (compute, indirect dispatch, one workgroup per visible cluster): write the cluster's triangle ids into `visible_triangles`.
5. **raster** (render, `drawIndirect`): vertex pulling from pools via `visible_triangles[vertex_index / 3]`, flat id output, reverse-Z depth test `Greater`, back faces culled, clear vis to `0xFFFFFFFF` and depth to 0.
6. **material resolve** (compute, per pixel):
   - decode `vis` into the triangle, fetch its 3 vertices, transform them, and compute barycentrics from the pixel ray;
   - interpolate the normal and uv;
   - write the G-buffer: `albedo_metal: Rgba8Unorm`, `normal_rough: Rgba16Float` (world normal xyz + roughness), `emissive: Rgba16Float`.
7. **lighting** (compute, per pixel): GGX/Lambert for the directional light and point lights, plus a constant ambient term → `hdr: Rgba16Float`. Background pixels get a sky color.
8. **tonemap** (render, fullscreen triangle): ACES-fit tonemap of `hdr` into the output target, which is the surface frame or an offscreen `Rgba8Unorm` target for headless runs and tests. With debug views it instead shows albedo, normals, cluster ids or LOD level.

Phase 2 adds **two-pass HZB occlusion culling** to steps 3–5 (built; see Implementation):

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
| `render.stats` | read_only | backend, bindless or not, frame time, visible instances/clusters/triangles, clusters tested, instances/nodes/clusters culled by occlusion, back-facing clusters culled, uploaded and scanned instances, recorded commands, budget overflow |
| `render.set_debug_view` | mutating | `lit`, `albedo`, `normal`, `clusters`, `lod` |
| `render.set_lod_threshold` | mutating | screen-space error threshold in pixels |
| `render.set_occlusion` | mutating | two-pass HZB occlusion culling on or off |
| `render.set_backface_culling` | mutating | back-face culling of clusters and triangles on or off |
| `render.describe_frame` | read_only | the compiled render graph (`describe()` JSON) |
| `render.screenshot` | read_only | write the last frame as PNG to a path (native) |
| `render.add_mesh_sphere` | mutating | add a procedural sphere mesh asset (for agent-built test scenes) |
| `render.add_checker_texture` | mutating | add a procedural checkerboard texture asset |
| `render.set_material` | mutating | change a material's fields (or add one), including its textures |

## Implementation (v1: phase 1, HZB occlusion, BVH traversal, GPU instance culling, bindless)

`crates/luna-renderer`. What the code does where it differs from or adds to the plan above:

- **Configuration.** `RendererModule::new(RendererConfig { target, backend, max_visible_clusters, max_visible_triangles, bindless })`. `Target::Offscreen { width, height }` or `Target::Window`; `Backend::Auto | WebGpu | WebGpuExtended | Vulkan | Null` (`WebGpuExtended`: wgpu with binding arrays where the native adapter has them). `bindless` (default true) takes the bindless path when the device supports it. The crate feature `vulkan` enables `luna-rhi/vulkan`. `Auto` tries Vulkan (with the feature), then wgpu, then falls back to the null backend with a warning, so headless runs without a GPU still record and validate frames. `Vulkan` without the feature uses wgpu.
- **Window.** The renderer depends on `luna-platform` and reads its own resource `RenderWindow(Arc<luna_platform::Window>)`, so `luna` can depend on the renderer without a cycle. The `luna` runner (or a game) inserts it next to `MainWindow`; frames are skipped while it is missing or the window has zero size. On wasm32 the device is created asynchronously and the first frames are skipped until it exists. A browser can leave the WebGPU adapter request pending forever: after 10 s without a device the renderer logs `no GPU device after 10 s: ...` once and `render.stats` reports it as `error` (with `backend: null`); frames stay skipped, the rest of the App keeps running, and a device that still arrives later is taken. Natively the adapter request does not wait (wgpu answers it synchronously, Vulkan has no asynchronous step), so there is no timeout there.
- **World resources.** `Renderer` owns the `luna_rhi::Device`, the transient pool, the pipelines and all GPU buffers; disabling the module removes it, which releases every GPU object. `RenderAssets` (CPU copies of meshes and materials) and `RenderSettings` (debug view, LOD threshold) are World data and survive disable/enable; on re-enable the pools are uploaded again.
- **Pools.** Pool copies of `VgCluster`/`VgGroup`/`VgBvhNode` get global vertex, triangle, group, cluster and node offsets at upload, so shaders need no per-mesh offsets. Two pools are added at upload: `node_bounds` (per node, a mesh-space sphere around the cull spheres of every cluster below it, since node LOD spheres do not bound geometry) and `meshes` (`{ bounds, node_offset, level_count, position_min, position_extent, uv }`; `bounds` encloses every cluster cull sphere, the rest is the mesh's `VgQuantization`). Raster and material resolve decode vertices through their instance's mesh (`vertex_position`, `vertex_uv` in the prelude, on both shader variants). The CPU keeps per mesh only its node and cluster counts, and the tallest BVH tree height of all meshes. Adding a mesh re-uploads every mesh (marked shortcut).
- **Instances (GPU-driven).** The instance buffer is persistent: one slot per entity with `Transform` + `MeshInstance` (`src/instances.rs`), `Instance { world_from_local, normal_from_local, prev_world_from_local, material, max_scale, mesh }`. Each frame the CPU reads the luna-ecs change logs of `Transform` and `MeshInstance` (`World::track_changes` / `read_changes`: entities whose component was inserted, written, removed or despawned since the last read), looks only those entities up and writes only their slots, merged into contiguous ranges (the whole buffer when it grows); an entity that lost either component frees its slot, written as `mesh = u32::MAX`. CPU work per frame follows the changed instances, not all of them: `render.stats` reports `scanned_instances` (tested: 0 for an unchanged frame and 2 after one move and one despawn, with 10 or 2000 instances). The first frame, a change of the material count, and a log that dropped entries before they were read (it keeps at least four per live entity) fall back to looking at every instance once. A changed instance gets `prev_world_from_local` = its last uploaded transform and is written once more the next frame with prev = current. A change of the material count re-sends every instance (material indices are clamped on the CPU). The CPU neither culls instances nor iterates clusters: node and cluster queue capacities come from per-mesh instance counts. `render.stats` reports `uploaded_instances` and `commands` (the frame's recorded command count, independent of the instance count).
- **Per-frame lists.** `visible_clusters` entries are `vec4<u32>` `(instance, global cluster, first triangle slot, kept triangle count)` instead of `vec2`, so expand needs no second counter. Triangle slots are reserved with one `atomicAdd`; a reservation past the budget fails, and every later one too, so kept triangles stay contiguous. Cluster overflow and triangle overflow are counted separately.
- **Back-face culling.** On by default; `RenderSettings::backface_culling` and `render.set_backface_culling { enabled }` switch it. `cluster_cull` drops a cluster in the LOD cut and the frustum whose normal cone (`VgCluster::cone`) faces away from the eye, before the occlusion test, and counts it in `backfacing_clusters`. The test runs in mesh space with the eye moved there by the inverse instance transform (`transpose(normal_from_local)`): facing is invariant under any invertible affine map, so rotated, non-uniformly scaled and mirrored instances need no special case. The raster pipeline culls back faces (`CullMode::Back`, front faces counter-clockwise); for an instance whose transform has a negative determinant the vertex shader swaps corners 1 and 2, which restores the winding. Closed meshes draw the same image either way (tested: three spheres, one mirrored and squashed, 512 px at 0.25 px: 111 instead of 159 clusters and 12 994 instead of 18 772 triangles, 0 pixels differ, on every backend).
- **Material slots.** A cluster's `material` slot picks among its instance's materials: slot `s` of an instance with material `m` draws material `m + s`, or `m` when that index does not exist (the view uniform carries the material count).
- **Passes.** `upload` is host `write_buffer` before the graph is built (not a pass). `clear` is a transfer `ClearBuffer` of the 32 counter words. `instance_cull` (one thread per instance slot; a direct dispatch sized from the slot count, the only CPU-sized dispatch) tests each instance's mesh bounds against the frustum and seeds the node queue with its `level_count` BVH roots. Then the BVH traversal (below) and `cluster_cull` (indirect). A one-thread `finalize_args` pass after the cull writes `draw_args` (offset 0) and the expand dispatch (offset 16, a 2D grid when there are more than 65535 visible clusters) into one 112-byte args buffer. Then `expand`, `raster` (`CullMode::Back`, or `None` with back-face culling off; `DrawIndirectCount` with the GPU-written count at byte 112 / 116 of the args buffer, now 128 bytes, where `draw_indirect_count` exists), `material_resolve` (ray/triangle barycentrics for normals and UVs, analytic UV derivatives from the neighbouring pixels' rays, material textures sampled with `textureSampleGrad`), `lighting`, `tonemap`. With `Target::Window` a `present` pass copies the offscreen output to the surface (manual sRGB encode when the surface format is not sRGB).
- **Output.** Every frame is tonemapped into a persistent `Rgba8UnormSrgb` texture (not `Rgba8Unorm`), which `render.screenshot` and `Renderer::read_frame` read back. Shading units are not physical yet: radiance is `color * illuminance` (directional) or `color * intensity / d²` with a smooth range window (point); ambient is `0.03 * albedo`, the sky a constant HDR color.
- **LOD.** `LodProjection` is the CPU form of the shader's test, written as `error * max_scale * proj_scale <= threshold * max(dist - r * max_scale, near)` (no division, so `parent_error = f32::MAX` is always perceptible). Tests pass it to `luna_vgeo::select_cut`.
- **Agent capabilities.** `render.stats` reads the cull counters back on demand (a blocking read, so `visible_*` are null in the browser). `render.describe_frame` rebuilds and compiles the last frame's graph without running it (no `present` pass). `render.screenshot` takes an optional `path` (default `luna-screenshot.png` in the temp directory). `render.add_mesh_sphere { subdivisions }` uses the native builder and fails on wasm32.
- **BVH traversal.** Per cull pass, `bvh_args_0`, `bvh_0`, …, `bvh_{D-1}`, `bvh_args_D` with `D` the tallest tree height: each one-thread `bvh_args_*` pass turns the counters into the next level's node range in a transient `node_queue` of `(instance, node)` and its indirect dispatch (offset 80), and sizes the cluster cull (offset 32) over the clusters queued so far. A `bvh_*` thread drops its node when `project(max_parent_error)` at the node's LOD sphere (radius widened by `1.0001 r + 1e-6`, the nesting slack the builder allows) is ≤ τ, or when its `node_bounds` sphere is outside the frustum or hidden; otherwise it appends its children to the node queue, or for a leaf its group's clusters to a transient `cluster_work` list `(instance, cluster)`. `cluster_cull` then runs the exact per-cluster test, so the cut equals `select_cut`. Capacities: forward node entries ≤ the nodes of all instances `N`, candidate entries from index `N` ≤ `N`; cluster work ≤ 2 × the clusters of all instances. `tested_clusters` counts clusters queued from leaves.
- **Occlusion culling (phase 2).** On by default; `RenderSettings::occlusion` and `render.set_occlusion { enabled }` switch it. One persistent `hzb` texture (R32Float, mip 0 is `ceil(w/2) x ceil(h/2)`, mips down to 1 x 1; texel `(x, y)` of mip `m` holds the farthest reverse-Z depth, the minimum, of pixels `[x, x+1] * 2^(m+1)` by `[y, y+1] * 2^(m+1)`) is imported every frame and serves as both the previous and the current HZB. Instances, BVH nodes and clusters are each tested at their level:
  - Pass 1 (`instance_cull`, `bvh_*`, `cluster_cull`) tests against the HZB, which still holds the last frame's depth, with the last frame's `clip_from_world` and the instance's `prev_world_from_local`. Hidden instances go to an `instance_candidates` list, hidden nodes to the node queue's candidate region (from `N`), hidden clusters are appended to `cluster_work` after the pass-1 range. `finalize_args`, `expand`, `raster` draw the rest.
  - `hzb_0..n` rebuild the HZB from the pass-1 depth: one compute pass per mip, mip 0 from `depth`, mip `i` from mip `i-1` (manual 2 x 2 `textureLoad`s and `min`, clamped at odd edges; per-mip `subresource` accesses).
  - Pass 2 tests the candidates against it with current transforms: `instance_args_2` + `instance_cull_2` (indirect) seed the roots of instances now visible into the candidate region, `bvh_2_*` traverse from the candidate region, `cluster_cull_2` covers the work queued after pass 1's range. Still hidden → counted in `occluded_instances` / `occluded_nodes` / `occluded_clusters`. `finalize_args_2` and `expand_2` cover only the new visible clusters, and `raster_2` draws them (`first_vertex` = 3 x pass-1 triangles) with `LoadOp::Load` on `vis` and `depth`.
  - `next_hzb_0..n` rebuild the HZB from the final depth for the next frame.
  - The occlusion test projects the 8 corners of the bounding sphere's world box: any corner behind the near plane, or a rectangle entirely off screen, means visible. Otherwise it picks the finest mip where the pixel rectangle spans at most 2 x 2 texels and calls the sphere hidden when its nearest depth is smaller than the minimum of those 4 texels.
  - The first frame, a resize (new HZB), a change of the active camera entity (camera cut) and a frame after occlusion was off have no previous depth: pass 1 then draws everything and pass 2 gets no candidates. Pass 1 is only a prediction; pass 2 tests against depth actually drawn this frame, so the image equals the one without occlusion culling.
- **Bindless path.** On devices with binding arrays every pass binds the global arrays as group 0 and its slot table as group 1; shaders are the bindless variants derived from the portable WGSL. Vulkan keeps one group 0 for every frame, wgpu-extended builds one per pass (its usage validation spans whole groups). Details: `docs/design/bindless.md`.
- **Tests.** Naga validation of every shader in both variants (CPU), the null-backend module tests (capability check, stats, `describe_frame` pass order with and without occlusion, the same command count for 1 and 1000 instances with nothing uploaded for an unchanged frame, only moved/removed instances uploaded, disable/enable keeping World data), and GPU tests on wgpu, wgpu with binding arrays and, with `--features vulkan`, Vulkan (Vulkan validation errors fail them): a lit sphere's center against the same sphere lit from behind and the corner against a sky-only frame; the GPU cluster count equals `select_cut` minus the clusters that `VgCluster::faces_away_from` the eye in mesh space, and `backfacing_clusters` equals the clusters it removed, for a rotated, scaled instance at five distances and two thresholds (512 px, `cube_sphere(64)`; at distance 1.4 and 1 px: 59 of a cut of 120); back-face culling leaves the image of mirrored and squashed spheres unchanged; each cluster draws the material its slot picks; a quantized sphere covers its analytic silhouette within 2 pixels; far fewer triangles than near; a coarser threshold draws fewer triangles; debug views change the image; a despawned instance is no longer drawn; behind a wall covering the view, 100 balls stop being drawn after one warm-up frame (`cube_sphere(32)` balls, 256 px: 113 → 1 visible clusters, 10 600 → 48 triangles, all 100 balls culled as instances); a dense sphere close up hides its own back with back-face culling off (`cube_sphere(64)`, 512 px: 140 → 118 clusters, 22 occluded clusters) with an identical image; over 10 frames of a moving camera and a moving ball the image with occlusion culling equals the one without (no channel differs by more than 2); BVH traversal tests 1 of 803 clusters of a `cube_sphere(64)` at distance 40 (299 at 1.4), where the flat cull tested all 803. Bindless: the lit sphere is pixel-identical to the portable path on the same device (Vulkan B580 and wgpu-extended: 0 of 9216 pixels differ); each pass binds group 0 once, one global group on Vulkan (36 passes, 1 group); a 4 x 4 checker sphere shows both checker colors at the pixels where cells (1, 2) and (2, 2) project, on the portable fallback (wgpu, Vulkan with `bindless: false`) and the bindless path (wgpu-extended, Vulkan); 1 and 100 instances record the same command count on every path. The oracle test turns occlusion off, since `select_cut` knows nothing of it. The same GPU tests pass on lavapipe (`VK_ICD_FILENAMES` set to its ICD). Quantized vertices against the float vertices of LVGM version 1, same scenes at 256 px: at a 0.02 px threshold (source resolution) at most 1 of 65 536 pixels differs by more than 8 levels; at 1 px the DAG itself differs (it is built from the quantized positions), so silhouette and checker-edge pixels move by up to one pixel. GPU tests run one at a time behind a lock: devices created and dropped on parallel threads crash the Vulkan loader inside wgpu's object naming.
