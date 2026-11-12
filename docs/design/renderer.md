# Renderer: GPU-driven deferred pipeline (`luna-renderer`)

Resolves the map ticket "GPU-driven deferred pipeline". Evidence: `docs/research/virtual-geometry.md` §8, `docs/research/rhi-vulkan-webgpu.md`. Builds on `docs/design/rhi.md`, `docs/design/render-graph.md`, `docs/design/virtual-geometry-assets.md`. Requirements R5.2, R5.3, R6.

> **Paradigm (R11).** Under `docs/design/paradigm.md` the renderer's state becomes its module cache, meshes, materials and textures become entities (ADR 0012), extraction follows change logs, and other modules' GPU work arrives as data in render slots (§16.1, ADR 0017). Tickets R11-16, 24, 28, 33, 34.

## Decisions

1. **One geometry path.** All opaque geometry is drawn as clusters from `luna-vgeo` meshes. A small mesh is a `VgMesh` with a single LOD level. GPU-driven culling, virtual geometry and the visibility buffer are one pipeline, not three.
2. **Visibility-buffer deferred.** Rasterization writes only `vis: R32Uint` (`visible_cluster << 7 | triangle`) and `depth: Depth32Float` (reverse-Z). A compute **material resolve** pass rebuilds each pixel's surface from the visibility buffer and writes the G-buffer. A compute **lighting** pass shades from the G-buffer.
3. **Materials are parameter sets** in a storage buffer: `base_color: vec4`, `metallic`, `roughness`, `emissive: vec3`, plus three texture indices (`base_color_tex`, `normal_tex`, `metal_rough_tex`) and `translucency` (0 unlit, 1 lit by every light and the sky; a transparent surface shown for what it is made of, like a glow or a stained-glass window). All materials resolve in one compute dispatch, so the per-material depth-equal trick is not needed. Textures are fetched by slot on the bindless path and from one array texture otherwise (`docs/design/bindless.md`).
4. **Portable path first.** Every pass uses only what WebGPU guarantees (`drawIndirect`, `dispatchWorkgroupsIndirect`, storage buffers, R32Uint color targets, 32-bit atomics). Vulkan-only accelerations stay optional and are picked from `Capabilities`.
5. **The renderer is a static engine module** (`luna.renderer`). It reads ECS components, owns GPU resources, adds one `Stage::Render` system and registers capabilities. Disabling it releases its GPU resources and keeps Registry data.

## ECS vocabulary (POD components, registered by the module)

| Component | Fields |
|---|---|
| `Camera` | `fov_y: f32` (radians), `near: f32`, `active: u32` (nonzero = renders), `target: Option<Entity>` (none: the main camera, drawn to the output; a `GpuTexture` entity: a view of its own, see "Several cameras") |
| `MeshInstance` | `mesh: Option<Entity>` (a `Mesh` entity), `material: Option<Entity>` (a `Material` entity; none or an entity without `Material` draws the default material) |
| `Mesh` | tag; the geometry is the blob `luna-renderer::mesh` (LVGM bytes, `VgMesh::to_bytes`) |
| `Material` | `base_color: [f32;4]`, `metallic`, `roughness`, `emissive: [f32;3]`, `base_color_tex`, `normal_tex`, `metal_rough_tex: Option<Entity>` (`Texture` entities), `translucency: u32` (0 unlit, 1 lit by every light and the sky) |
| `MaterialSlots` | `materials: [Option<Entity>; 16]`: a material list; an instance whose `MeshInstance.material` names it draws cluster slot `s` with `materials[s]` (none: the default material) |
| `Texture` | `width`, `height: u32`; the texels are the blob `luna-renderer::pixels` (RGBA8, rows top to bottom, exactly `4 * width * height` bytes) |
| `RenderSettings` | on the `luna.renderer` singleton: `debug_view: u32` (a `DebugView`), `lod_threshold_px: f32`, `occlusion: bool`, `backface_culling: bool` |
| `DirectionalLight` | `direction: [f32;3]`, `color: [f32;3]`, `illuminance: f32` |
| `PointLight` | `color: [f32;3]`, `intensity: f32`, `range: f32` (position from the entity's pose) |
| `LineSet` | `depth_test`, `cast_shadow: bool`; debug geometry in blobs `lines`, `triangles`, `text`, `batch_draws` ("Debug draw overlay") |
| `DebugBatch` | tag; triangles in local space for line sets to draw: blobs `batch_vertices`, `batch_indices` |
| `DynamicMesh` | `material: Option<Entity>`; world-space triangles in blobs `dynamic_vertices`, `dynamic_indices` ("Dynamic meshes") |
| `StrandSet` | `positions`, `segments: Option<Entity>` (`GpuBuffer` entities), `world_from_local: [f32;16]`, `color: [f32;3]`, `width: f32` ("Strands") |

Poses come from `luna-scene` (`docs/design/paradigm.md` §16.6): the renderer reads an entity's `RenderTransform` when it has one (an `Interpolated` entity) and its `GlobalTransform` otherwise (`luna_scene::render_pose`); it never reads the local `Transform`. Without `luna.scene` in the App nothing writes those poses, so meshes, cameras and point lights are not drawn (UI-only Apps need no scene); the renderer does not require the module so they keep working. Instances and point lights whose `InheritedVisibility` is false are not drawn; the camera's scale is ignored.

Meshes, materials and textures are entities (ADR 0012): `spawn_mesh(registry, &VgMesh) -> Entity`, `spawn_texture(registry, width, height, rgba8) -> Entity` (panics on a size mismatch), `registry.spawn((Material { .. },))` and `registry.spawn((MaterialSlots { .. },))` for a mesh with several material slots, in Rust; C, hot modules and agents spawn the same components and set the same blobs. Despawning an asset entity frees it on the GPU; instances of a missing mesh are not drawn, a missing material falls back to the default, a missing texture to none. Meshes are sub-allocated into global GPU pools: clusters, groups, nodes, vertices, triangles.

Meshes and textures can also be imported as assets (R11-35, `docs/design/paradigm.md` §11.3): the separate module `luna.render_import` (`RenderImportModule`, `src/import.rs`, requires `luna.renderer` and `luna.assets`) registers the `.obj` importer (`luna.render_import.mesh.v1`: OBJ text through `luna_vgeo::obj::parse` and the vgeo builder into `Mesh` plus the `mesh` blob; native only) and the `.png` importer (`luna.render_import.image.v1`: decoded to straight-alpha RGBA8 into `Texture` plus the `pixels` blob) with `luna.assets`, so `asset.import { path }` fills the asset entity the renderer then uploads like any other mesh or texture entity. It is a module of its own so that Apps rendering without assets need neither `luna.assets` nor `luna.scene`. Since A7 the tables are `luna.render_import.mesh.v2`, `image.v2` and `lvgm.v2` on `luna.assets.importer.v2`, with the settings components `MeshImport { scale }` and `ImageImport { max_size, flip_y }` (`docs/design/assets.md` "As built (A7)"). A8 adds `.jpg` and `.jpeg` to `image.v2`, `luna.render_import.svg.v1` (`SvgImport { width, height }`, rasterized with resvg) and `luna.render_import.gltf.v1` for `.gltf` and `.glb` (`GltfImport { scale, cameras, lights, max_texture_size }`; the parts `textures/`, `materials/`, `meshes/` and the `scene` node tree; native only), and makes `max_size` scale to fit instead of halving (`docs/design/assets.md` "As built (A8)").

## GPU data

- Pools: `VgCluster[]`, `VgGroup[]`, `VgVertex[]` (quantized, 16 B), triangle bytes as `u32` words, and `MeshInfo { cluster_offset, cluster_count, vertex_offset, triangle_offset }` per mesh.
- Per frame:
  - `Instance { world_from_local: mat4x4, normal_matrix (mat3 in mat4), mesh, material, max_scale }[]` (built: persistent, only changed slots rewritten);
  - `View { clip_from_world, world_from_clip, position, viewport size, lod_threshold_px, frustum planes }` per view (built: written only when it changes);
  - `Light[]` (built: persistent, only changed lights rewritten).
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
   Transparent triangles are discarded by the raster pass and blended by the forward pass after
   the lighting pass (see Transparency).
8. **tonemap** (render, fullscreen triangle): ACES-fit tonemap of `hdr` into the output target, which is the surface frame or an offscreen `Rgba8Unorm` target for headless runs and tests. With debug views it instead shows albedo, normals, cluster ids, LOD level, velocity, reflections or the shadow cascade a pixel falls in. The cascade view is written by the *lighting* pass, not this one: choosing a cascade needs the world position, and only that pass has it — the tonemap would need the depth buffer it does not bind. Red is the cascade index over three and green the share of the fade into the next cascade, which is 0 until a blend width is set. The depth view is written there for the same reason: the depth is reverse-Z, so it is shown as it is, brightest nearest the eye and black where nothing was drawn. Both are data, so the tonemap shows them as written instead of grading them.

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
| `render.stats` debug fields | read_only | `debug_lines`, `debug_triangles`, `debug_texts`, `debug_batch_draws` the last frame drew with the debug draw overlay, `debug_batches` it keeps, `debug_uploaded_batch_bytes` of batch vertices and indices it uploaded |
| `render.stats` strand fields | read_only | `strand_draws` and `strand_segments` the last frame's strand pass drew |
| `render.stats` dynamic mesh fields | read_only | `dynamic_meshes` and `dynamic_triangles` the last frame's dynamic mesh pass drew |
| `render.stats` extraction fields | read_only | `uploaded_bytes` the last frame wrote to GPU buffers and textures, `graph_build_us` it spent building and compiling its render graph, `views` it rendered |
| `render.debug_view.set` | mutating | `lit`, `albedo`, `normal`, `clusters`, `lod` |
| `render.lod_threshold.set` | mutating | screen-space error threshold in pixels |
| `render.occlusion.set` | mutating | two-pass HZB occlusion culling on or off |
| `render.backface_culling.set` | mutating | back-face culling of clusters and triangles on or off |
| `render.frame.describe` | read_only | the compiled render graph (`describe()` JSON) |
| `render.screenshot` | read_only | write the last frame as PNG to a path (native) |
| `render.mesh_sphere.create` | mutating | spawn a `Mesh` entity holding a procedural sphere (for agent-built test scenes); returns `mesh` (the entity) |
| `render.checker_texture.create` | mutating | spawn a `Texture` entity holding a procedural checkerboard; returns `texture` (the entity) |
| `render.material.set` | mutating | write a `Material` on `material` (an entity), or spawn one without it; texture fields take `Texture` entities or null |

**As built (S9), the move to `script.eval`.** `render.debug_view.set`, `render.lod_threshold.set`, `render.occlusion.set` and `render.backface_culling.set` are deprecated for setting `RenderSettings` on the `luna.renderer` singleton, `render.material.set` for spawning or setting `Material`, and `render.mesh_sphere.create` and `render.checker_texture.create` for the entries `sphere` (`SphereMesh { subdivisions }` → `MadeMesh { mesh, triangles, clusters, levels }`) and `checker` (`CheckerTexture { size, cells, color_a, color_b }` → `MadeTexture { texture }`) of `luna.renderer.procedural.v1`, which `luna.renderer` provides (`crates/luna-renderer/api/`, facade `procedural_api`; zero sizes and colors take the capabilities' defaults). Each capability's doc entry holds the eval code. `render.stats`, `render.frame.describe` and `render.screenshot` stay: they read the GPU and the last frame, not the Registry (`docs/design/scripting.md` §8.5).

**As built (S10).** The seven deprecated `render.*` capabilities are gone, with their doc entries; their eval examples are on `luna-renderer::RenderSettings`, `luna-renderer::Material` and the `luna.renderer.procedural.v1` entries `sphere` and `checker`, and `op.render.deferred` and `op.render.scene` are written as eval. The catalog keeps `render.stats`, `render.frame.describe` and `render.screenshot`. Tests set `RenderSettings` on the singleton and make meshes and textures through the table's facade; `a_material_draws_with_a_checker_texture_from_the_procedural_table` and `a_checker_texture_out_of_range_is_refused_and_spawns_nothing` replace the capability tests (`tests/module.rs`).

## Implementation (v1: phase 1, HZB occlusion, BVH traversal, GPU instance culling, bindless)

`crates/luna-renderer`. What the code does where it differs from or adds to the plan above:

- **Configuration.** `RendererModule::new(RendererConfig { target, backend, max_visible_clusters, max_visible_triangles, bindless })`. `Target::Offscreen { width, height }` or `Target::Window`; `Backend::Auto | WebGpu | WebGpuExtended | Vulkan | Null` (`WebGpuExtended`: wgpu with binding arrays where the native adapter has them). `bindless` (default true) takes the bindless path when the device supports it. The crate feature `vulkan` enables `luna-rhi/vulkan`. `Auto` tries Vulkan (with the feature), then wgpu, then falls back to the null backend with a warning, so headless runs without a GPU still record and validate frames. `Vulkan` without the feature uses wgpu.
- **Window.** With `Target::Window` the renderer presents to the platform's window: the window of the `PlatformHost` the runner attaches, read with `luna_platform_module::main_window(registry)` (the renderer depends on `luna-platform-module`'s `contract` feature for it). Frames are skipped while it is missing or the window has zero size. Native windows (U12b): each `luna-platform-module::NativeWindow` entity with a `present` texture whose OS window is open (`Services::native_window`) gets its own surface, and a `present_native` pass after the UI target passes copies that texture into it; all surfaces are presented after the frame. On wasm32 the device is created asynchronously and the first frames are skipped until it exists. A browser can leave the WebGPU adapter request pending forever: after 10 s without a device the renderer logs `no GPU device after 10 s: ...` once and `render.stats` reports it as `error` (with `backend: null`); frames stay skipped, the rest of the App keeps running, and a device that still arrives later is taken. Natively the adapter request does not wait (wgpu answers it synchronously, Vulkan has no asynchronous step), so there is no timeout there.
- **Module cache (R11-24).** `Renderer` (the `luna_rhi::Device`, the transient pool, the pipelines, every GPU buffer and what was uploaded from the Registry) is the module's cache: `RendererModule` owns it behind a `RendererHandle` (`Arc<Mutex<Option<Renderer>>>`, `with(|r| ..)`) that its render system and capabilities capture, so a frame takes no Registry lookup and takes nothing out of the Registry. Disabling the module drops it, which releases every GPU object; enabling builds an empty cache that the first frame fills from the Registry with one full pass over `Mesh`, `Texture` and `Material` entities and every instance (tested: after disable/enable the mesh and the instance are uploaded again and the LOD threshold set before is kept). While enabled, `luna_renderer::renderer_handle(registry)` finds the handle from the Registry (a `luna_app::ModuleCache` keyed by the Registry) for Rust code that reads frames back (tests, `ui.screenshot`; until R11-40 also GPU hair, which recorded on the renderer's device); `RendererModule::handle()` gives it before the module is added. The manifest lists the module's components and blobs as its contract and `check_module` passes. `RenderSettings` is a component on the `luna.renderer` singleton (inserted with defaults when missing) and read every frame, so `ecs.get` shows it and `ecs.set` changes the next frame like the `render.set_*` capabilities do.
- **Pools.** Pool copies of `VgCluster`/`VgGroup`/`VgBvhNode` get global vertex, triangle, group, cluster and node offsets at upload, so shaders need no per-mesh offsets. Two pools are added at upload: `node_bounds` (per node, a mesh-space sphere around the cull spheres of every cluster below it, since node LOD spheres do not bound geometry) and `meshes` (`{ bounds, node_offset, level_count, position_min, position_extent, uv }` per mesh slot; `bounds` encloses every cluster cull sphere, the rest is the mesh's `VgQuantization`). Raster and material resolve decode vertices through their instance's mesh (`vertex_position`, `vertex_uv` in the prelude, on both shader variants). The CPU keeps per mesh slot its entity, its node and cluster counts, its tree height and its range in each pool, and the tallest tree of all meshes.
- **Meshes as entities (R11-24).** The renderer follows the change logs of `Mesh` and the `mesh` blob (`src/assets.rs`). A logged entity frees its mesh slot and its pool ranges (first-fit free lists that merge neighbours; a free range at a pool's end shortens it), then, if it still holds `Mesh` and a valid blob, takes a free mesh slot and free ranges and writes only its own bytes with `write_buffer`. A pool whose buffer is too small grows to the next power of two by a `CopyBufferToBuffer` on the GPU (pool buffers carry `COPY_SRC`), so growing uploads nothing old. A blob that is not LVGM is logged as a warning and not drawn. When meshes come or go every instance is resolved again (marked shortcut), so instances of a despawned mesh stop drawing and instances spawned before their mesh start. `render.stats` reports `meshes`, `uploaded_meshes` and `uploaded_mesh_bytes` of the frame, and `mesh_pool_bytes` up to the last mesh in use (tested: a second sphere uploads exactly the first one's bytes and the pools hold twice them; after a mesh is despawned, its instance is no longer drawn and a mesh of the same size takes its place without growing the pools; an instance of a `Mesh` without a blob draws once the blob is set; on the GPU, the lit sphere re-added after a larger mesh grew the pools and a small mesh took the start of its freed ranges, so it lands at new offsets in grown pools, draws the same image, 0 pixels differing on wgpu, wgpu with binding arrays and Vulkan). Unchanged frames read empty logs and upload nothing.
- **Extraction by change (R11-33).** What a frame uploads follows what changed in the Registry; `render.stats` reports the frame's `uploaded_bytes`, counted by the device (`luna_rhi::Device::uploaded_bytes`, every `write_buffer` and `write_texture`). Cameras and lights follow one set of change-log cursors on `Camera`, `DirectionalLight`, `PointLight`, `GlobalTransform`, `RenderTransform` and `InheritedVisibility` (`src/views.rs`): only logged entities are looked at, so a frame where 1000 instances move looks at those 1000 and finds no light among them. Lights live in a dense persistent buffer, one 32-byte entry per light, written only where an entry changed (a removed light's place takes the last one, writing two entries; a directional light, when there is one, stays at index 0, the one the debug shadow map darkens). Each view's uniform is computed every frame from the cached camera and written only when it differs from what the buffer holds; after a camera moves it is written twice (the second frame catches the previous clip-from-world up). Materials: each material entity owns a range of the materials buffer (itself, then its slot materials; index 0 is the default material) taken from a first-fit allocator; a changed material, or one listing a changed material as a slot, is evaluated again and only entries that differ are written. A material whose slot count changes moves, and every instance is resolved again; a change of the textures evaluates every material (marked shortcut) but still uploads only entries that differ. On the bindless path a pass's slot table is written only when it differs from what that table held last frame. So a steady frame uploads 0 bytes (tested on the null backend: 10 000 static instances, 100 point lights and a sun; moving one light uploads 32 bytes, editing one material 48, moving the camera only its view uniform; lights come and go and a hidden point light is not counted).
- **Several cameras (R11-33).** Every active camera renders: the first active camera (in entity order) without a `target` is the main camera and draws to the output as before; a camera whose `target` names a `GpuTexture` entity of format `RGBA8` with usage `RENDER_TARGET` renders a view of its own into that texture every frame, sized to the texture, with its own view uniform, cull counters, indirect arguments and HZB (occlusion culling against its own previous frame). Its transient lists (visible clusters and triangles at the configured budgets, queues, G-buffer at its size) are its own too, since the graph pool does not alias transients, so each target view costs another set of them. Offscreen UI roots and the material render-target copies (U3b) run once per frame before every view, so all views sample them; target views then run before the main view in the frame's graph, with the scene passes only (culling, raster, material resolve, lighting, tonemap): no debug overlay, strands, dynamic meshes, UI or slot passes. The texture is imported through the frame's GPU data imports, so a slot pass or a UI batch sampling it in the same frame reads the finished view; it rests in shader-read state afterwards. A camera whose target is missing or does not fit renders nothing; a despawned camera frees its view. On the bindless path each view's uniform buffer has its own group 1, made on first use and dropped after a frame that did not render the view. `render.stats` reports `views`; cull counters (`visible_*`) are the main view's. Tested on the null backend (a second camera adds a second set of scene passes, steady frames upload nothing, unfitting targets add no view) and on the GPU (wgpu, wgpu with binding arrays, Vulkan; RTX 5090 with synchronization validation): with the main camera turned away, a second camera where it stood renders into a 96² texture that an `overlay` slot pass shows, and the frame matches the main camera's own image of the scene within 2 levels in every pixel.
- **Textures and materials as entities (R11-24).** `Texture` entities with valid texels get a texture index (freed indices are reused) from the logs of `Texture` and the `pixels` blob; on the bindless path each is its own mipmapped texture at that index of the material array (`Bindless::set_material_texture`; a freed index keeps its texture until reused, and reusing waits for the device to go idle first, since frames in flight may still sample it), on the portable path any change rebuilds the array texture with a layer per index. Materials follow the logs of `Material` and the `slots` blob, each entity in a range of its own since R11-33 ("Extraction by change"). An instance's material index is its entity's place there; when those places move, every instance is resolved again. `render.stats` reports `materials` and `textures`.
- **Instances (GPU-driven).** The instance buffer is persistent: one slot per visible entity with `GlobalTransform` + `MeshInstance` (`src/instances.rs`), `Instance { world_from_local, normal_from_local, prev_world_from_local, material, max_scale, mesh }`. Each frame the CPU reads the luna-ecs change logs of `GlobalTransform`, `RenderTransform`, `InheritedVisibility` and `MeshInstance` (`Registry::track_changes` / `read_changes`: entities whose component was inserted, written, removed or despawned since the last read), looks only those entities up and writes only their slots, merged into contiguous ranges (the whole buffer when it grows); an entity that lost its pose or `MeshInstance`, or became hidden, frees its slot, written as `mesh = u32::MAX`. CPU work per frame follows the changed instances, not all of them: `render.stats` reports `scanned_instances` (tested: 0 for an unchanged frame and 2 after one move and one despawn, with 10 or 2000 instances). The first frame, a change of the material count, and a log that dropped entries before they were read (it keeps at least four per live entity) fall back to looking at every instance once. A changed instance gets `prev_world_from_local` = its last uploaded transform and is written once more the next frame with prev = current. A change of the material count re-sends every instance (material indices are clamped on the CPU). The CPU neither culls instances nor iterates clusters: node and cluster queue capacities come from per-mesh instance counts. `render.stats` reports `uploaded_instances` and `commands` (the frame's recorded command count, independent of the instance count).
- **Per-frame lists.** `visible_clusters` entries are `vec4<u32>` `(instance, global cluster, first triangle slot, kept triangle count)` instead of `vec2`, so expand needs no second counter. Triangle slots are reserved with one `atomicAdd`; a reservation past the budget fails, and every later one too, so kept triangles stay contiguous. Cluster overflow and triangle overflow are counted separately.
- **Back-face culling.** On by default; `RenderSettings::backface_culling` and `render.backface_culling.set { enabled }` switch it. `cluster_cull` drops a cluster in the LOD cut and the frustum whose normal cone (`VgCluster::cone`) faces away from the eye, before the occlusion test, and counts it in `backfacing_clusters`. The test runs in mesh space with the eye moved there by the inverse instance transform (`transpose(normal_from_local)`): facing is invariant under any invertible affine map, so rotated, non-uniformly scaled and mirrored instances need no special case. The raster pipeline culls back faces (`CullMode::Back`, front faces counter-clockwise); for an instance whose transform has a negative determinant the vertex shader swaps corners 1 and 2, which restores the winding. Closed meshes draw the same image either way (tested: three spheres, one mirrored and squashed, 512 px at 0.25 px: 111 instead of 159 clusters and 12 994 instead of 18 772 triangles, 0 pixels differ, on every backend).
- **Material slots.** A cluster's `material` slot picks among its instance's materials: slot `s` of an instance whose material is at index `m` draws index `m + s`, or `m` when that index does not exist (the view uniform carries the material count). Slot `s` is the `s`-th entity of the material's `slots` blob; a slot past that list draws whichever material the renderer placed next.
- **Passes.** `upload` is host `write_buffer` before the graph is built (not a pass). `clear` is a transfer `ClearBuffer` of the 32 counter words. `instance_cull` (one thread per instance slot; a direct dispatch sized from the slot count, the only CPU-sized dispatch) tests each instance's mesh bounds against the frustum and seeds the node queue with its `level_count` BVH roots. Then the BVH traversal (below) and `cluster_cull` (indirect). A one-thread `finalize_args` pass after the cull writes `draw_args` (offset 0) and the expand dispatch (offset 16, a 2D grid when there are more than 65535 visible clusters) into one 112-byte args buffer. Then `expand`, `raster` (`CullMode::Back`, or `None` with back-face culling off; `DrawIndirectCount` with the GPU-written count at byte 112 / 116 of the args buffer, now 128 bytes, where `draw_indirect_count` exists), `material_resolve` (ray/triangle barycentrics for normals and UVs, analytic UV derivatives from the neighbouring pixels' rays, material textures sampled with `textureSampleGrad`), `lighting`, `tonemap`. With `Target::Window` a `present` pass copies the offscreen output to the surface (manual sRGB encode when the surface format is not sRGB).
- **Output.** Every frame is tonemapped into a persistent `Rgba8UnormSrgb` texture (not `Rgba8Unorm`), which `render.screenshot` and `Renderer::read_frame` read back. Shading units are not physical yet: radiance is `color * illuminance` (directional) or `color * intensity / d²` with a smooth range window (point); ambient is `0.03 * albedo`, the sky a constant HDR color.
- **Projection.** `Camera::fov_y` is the vertical field of view up to a 16:9 view; wider views keep the horizontal field of view 16:9 has (and see less vertically). Pixels are square at every aspect (`lod::perspective`; tested: equal view-space offsets across and up cover equal pixels at 1280 x 577, 600 x 800, 3000 x 400 and square views, and 1280 x 577 has the horizontal extent of 1280 x 720). Added after Chrome screenshots of the demo looked stretched sideways: the headless page is 1280 x 577 (2.2:1), where a fixed vertical field of view of 57° means 101° across, and perspective stretches balls off center by up to 1.6 at the sides. Canvas, surface and camera agreed (see `platform.md`); a ball straight ahead was round.
- **LOD.** `LodProjection` is the CPU form of the shader's test, written as `error * max_scale * proj_scale <= threshold * max(dist - r * max_scale, near)` (no division, so `parent_error = f32::MAX` is always perceptible). Tests pass it to `luna_vgeo::select_cut`.
- **Agent capabilities.** `render.stats` never waits for the GPU: each frame starts an asynchronous readback of the cull counters (`read_buffer_async`, at most three in flight) and takes the ones that arrived, so `visible_*` and the other cull counts are those of a recent frame, null until the first read arrives and on the null backend; this works in the browser too. `Renderer::counters()` stays the blocking read of the last frame, for tests. `render.frame.describe` rebuilds and compiles the last frame's graph without running it (no `present` pass). `render.screenshot` takes an optional `path` (default `luna-screenshot.png` in the temp directory). `render.mesh_sphere.create { subdivisions }` uses the native builder and fails on wasm32.
- **BVH traversal.** Per cull pass, `bvh_args_0`, `bvh_0`, …, `bvh_{D-1}`, `bvh_args_D` with `D` the tallest tree height: each one-thread `bvh_args_*` pass turns the counters into the next level's node range in a transient `node_queue` of `(instance, node)` and its indirect dispatch (offset 80), and sizes the cluster cull (offset 32) over the clusters queued so far. A `bvh_*` thread drops its node when `project(max_parent_error)` at the node's LOD sphere (radius widened by `1.0001 r + 1e-6`, the nesting slack the builder allows) is ≤ τ, or when its `node_bounds` sphere is outside the frustum or hidden; otherwise it appends its children to the node queue, or for a leaf its group's clusters to a transient `cluster_work` list `(instance, cluster)`. `cluster_cull` then runs the exact per-cluster test, so the cut equals `select_cut`. Capacities: forward node entries ≤ the nodes of all instances `N`, candidate entries from index `N` ≤ `N`; cluster work ≤ 2 × the clusters of all instances. `tested_clusters` counts clusters queued from leaves.
- **Occlusion culling (phase 2).** On by default; `RenderSettings::occlusion` and `render.occlusion.set { enabled }` switch it. One persistent `hzb` texture (R32Float, mip 0 is `ceil(w/2) x ceil(h/2)`, mips down to 1 x 1; texel `(x, y)` of mip `m` holds the farthest reverse-Z depth, the minimum, of pixels `[x, x+1] * 2^(m+1)` by `[y, y+1] * 2^(m+1)`) is imported every frame and serves as both the previous and the current HZB. Instances, BVH nodes and clusters are each tested at their level:
  - Pass 1 (`instance_cull`, `bvh_*`, `cluster_cull`) tests against the HZB, which still holds the last frame's depth, with the last frame's `clip_from_world` and the instance's `prev_world_from_local`. Hidden instances go to an `instance_candidates` list, hidden nodes to the node queue's candidate region (from `N`), hidden clusters are appended to `cluster_work` after the pass-1 range. `finalize_args`, `expand`, `raster` draw the rest.
  - `hzb_0..n` rebuild the HZB from the pass-1 depth: one compute pass per mip, mip 0 from `depth`, mip `i` from mip `i-1` (manual 2 x 2 `textureLoad`s and `min`, clamped at odd edges; per-mip `subresource` accesses).
  - Pass 2 tests the candidates against it with current transforms: `instance_args_2` + `instance_cull_2` (indirect) seed the roots of instances now visible into the candidate region, `bvh_2_*` traverse from the candidate region, `cluster_cull_2` covers the work queued after pass 1's range. Still hidden → counted in `occluded_instances` / `occluded_nodes` / `occluded_clusters`. `finalize_args_2` and `expand_2` cover only the new visible clusters, and `raster_2` draws them (`first_vertex` = 3 x pass-1 triangles) with `LoadOp::Load` on `vis` and `depth`.
  - `next_hzb_0..n` rebuild the HZB from the final depth for the next frame.
  - The occlusion test projects the 8 corners of the bounding sphere's world box: any corner behind the near plane, or a rectangle entirely off screen, means visible. Otherwise it picks the finest mip where the pixel rectangle spans at most 2 x 2 texels and calls the sphere hidden when its nearest depth is smaller than the minimum of those 4 texels.
  - The first frame, a resize (new HZB), a change of the active camera entity (camera cut) and a frame after occlusion was off have no previous depth: pass 1 then draws everything and pass 2 gets no candidates. Pass 1 is only a prediction; pass 2 tests against depth actually drawn this frame, so the image equals the one without occlusion culling.
- **Bindless path.** On devices with binding arrays every pass binds the global arrays as group 0 and its slot table as group 1; shaders are the bindless variants derived from the portable WGSL. Vulkan keeps one group 0 for every frame, wgpu-extended builds one per pass (its usage validation spans whole groups). Details: `docs/design/bindless.md`.
- **Tests.** Naga validation of every shader in both variants (CPU), the null-backend module tests (capability check, stats, `describe_frame` pass order with and without occlusion, the same command count for 1 and 1000 instances with nothing uploaded for an unchanged frame, only moved/removed instances uploaded, disable/enable keeping Registry data), and GPU tests on wgpu, wgpu with binding arrays and, with `--features vulkan`, Vulkan (Vulkan validation errors fail them): a lit sphere's center against the same sphere lit from behind and the corner against a sky-only frame; the GPU cluster count equals `select_cut` minus the clusters that `VgCluster::faces_away_from` the eye in mesh space, and `backfacing_clusters` equals the clusters it removed, for a rotated, scaled instance at five distances and two thresholds (512 px, `cube_sphere(64)`; at distance 1.4 and 1 px: 59 of a cut of 120); back-face culling leaves the image of mirrored and squashed spheres unchanged; each cluster draws the material its slot picks; a quantized sphere covers its analytic silhouette within 2 pixels; far fewer triangles than near; a coarser threshold draws fewer triangles; debug views change the image; a despawned instance is no longer drawn; behind a wall covering the view, 100 balls stop being drawn after one warm-up frame (`cube_sphere(32)` balls, 256 px: 113 → 1 visible clusters, 10 600 → 48 triangles, all 100 balls culled as instances); a dense sphere close up hides its own back with back-face culling off (`cube_sphere(64)`, 512 px: 140 → 118 clusters, 22 occluded clusters) with an identical image; over 10 frames of a moving camera and a moving ball the image with occlusion culling equals the one without (no channel differs by more than 2); BVH traversal tests 1 of 803 clusters of a `cube_sphere(64)` at distance 40 (299 at 1.4), where the flat cull tested all 803. Bindless: the lit sphere is pixel-identical to the portable path on the same device (Vulkan B580 and wgpu-extended: 0 of 9216 pixels differ); each pass binds group 0 once, one global group on Vulkan (36 passes, 1 group); a 4 x 4 checker sphere shows both checker colors at the pixels where cells (1, 2) and (2, 2) project, on the portable fallback (wgpu, Vulkan with `bindless: false`) and the bindless path (wgpu-extended, Vulkan); 1 and 100 instances record the same command count on every path. The oracle test turns occlusion off, since `select_cut` knows nothing of it. The same GPU tests pass on lavapipe (`VK_ICD_FILENAMES` set to its ICD). Quantized vertices against the float vertices of LVGM version 1, same scenes at 256 px: at a 0.02 px threshold (source resolution) at most 1 of 65 536 pixels differs by more than 8 levels; at 1 px the DAG itself differs (it is built from the quantized positions), so silhouette and checker-edge pixels move by up to one pixel. A scene without mesh instances renders only sky on every backend and path: storage buffers are at least 256 bytes, so an empty pool still holds one element of the array its shader declares, which WebGPU requires of every binding (checked on the CPU for every storage binding of every shader). GPU tests run one at a time behind a lock: devices created and dropped on parallel threads crash the Vulkan loader inside wgpu's object naming.

## Strands

`crates/luna-renderer/src/strands.rs` (added with the ticket "Hair state and strand rendering"). Strands, such as GPU simulated hair, drawn as camera-facing ribbons straight from GPU buffers on the renderer's device, without reading anything back. Strand sets are Registry data since R11-34.

- **API.** A `StrandSet { positions, segments, world_from_local, color, width }` entity draws every frame until it changes or is despawned: `positions` and `segments` name `GpuBuffer` entities with `STORAGE` usage (`positions` packed little-endian `f32` x, y, z per vertex in local space, `segments` one `u32` per segment, the first of the two consecutive vertices it joins; the segment count is its size / 4), `world_from_local` is a column-major matrix, `color` linear RGB, `width` meters. A set whose buffers are not (yet) there is skipped. `luna.physics_hair` names per groom its render positions buffer, which its `simulate` passes write, and a segments buffer with a `data` blob (since R11-40; before, `Renderer::share_buffer` shared a buffer the hair made on the renderer's device under an entity).
- **Pass.** One render pass `strands` after `lighting`, before `tonemap`: it draws into `hdr` (which gained `RENDER_TARGET`) with the scene `depth` as its depth attachment, tested `GreaterEqual` and written, so tonemapping, debug views and the overlay see strands like the scene. Each strand set is one `Draw` of 6 vertices per segment with `first_instance` = its item; the vertex shader pulls both ends of its segment, transforms them by the item's matrix and offsets the corner sideways by half the width along `cross(tangent, to_eye)`, never less than 1.5 pixels wide. The fragment shader lights with Kajiya-Kay per light (diffuse `sin(t, l)` times albedo / π, specular `sin(t, h)^80` times 0.08) plus an ambient 0.06 times albedo. `GpuBuffer` entities come in and leave in the shader-read state they rest in, imported once per frame with the slot passes' imports, so the graph puts the barriers after `simulate` passes that wrote them. Same WGSL for the bindless variant (`strand_positions: array<f32>` and the item array add global arrays); each draw binds its own buffers (one `binder.bind` per draw).
- **Cost (R5.3).** No strand sets: no pass, no pipeline (made on the first frame with strands), nothing uploaded. With sets, CPU work and commands follow the number of strand sets, never their strand or segment count: per set one 80-byte item (matrix, color, width) is uploaded per frame.
- **Tests.** Naga validation of both variants. Null backend: the pass sits between `lighting` and `tonemap`, 10 and 100 000 segments from `GpuBuffer` entities record the same commands, `strand_segments` reports them, and despawning the set returns to the plain command count; a set naming an entity without a `GpuBuffer` draws once it has one and stops when it is removed. GPU (96 px; wgpu, wgpu with binding arrays, Vulkan; B580 and lavapipe; no validation errors): a vertical 0.3 m strand from `GpuBuffer` entities 1.5 m from the eye is brown at the view center over the lit sphere and leaves the sphere 8 pixels to the side unchanged; behind the sphere it is hidden at the center and shows above it.
- Not done: self-shadowing, shadows, transparency or thickness falloff, per-vertex colors or widths, anti-aliasing of thin ribbons. Soft bodies are drawn as dynamic meshes (below).

## Dynamic meshes

`crates/luna-renderer/src/dynamic_meshes.rs` (added with the ticket "Soft body mesh rendering"). Triangle meshes whose vertices change every frame, such as soft bodies, drawn into the same G-buffer as the cluster geometry, so the lighting pass (and its debug shadows), the strands, the overlay and the debug views treat them like the rest of the scene.

- **API.** A `DynamicMesh { material }` entity draws every frame until it changes or is despawned: blob `luna-renderer::dynamic_vertices` holds world-space positions and normals (24 bytes per vertex, little-endian `f32`, as `DynamicVertex { position, normal }` lays them out; normals need not be normalized), blob `luna-renderer::dynamic_indices` three little-endian `u32` per triangle, and `material` a `Material` entity (none, or an entity without `Material`, draws the default material). `set_dynamic_mesh(registry, entity, &vertices, &indices)` writes both blobs; the owner rewrites them every frame (the demo puts the mesh on the soft body's own entity). Materials apply without their textures (no texture coordinates). A mesh whose index count is not a multiple of 3 or with an index past its vertices is not drawn.
- **Pass.** One render pass `dynamic_meshes` right after `material_resolve`, before `lighting`. Its color attachments are the three G-buffer targets (`albedo_metal`, `normal_rough`, `emissive`, which gained `RENDER_TARGET`) and `vis`, all `Load`; the scene `depth` is its depth attachment, tested reverse-Z `GreaterEqual` and written. The fragment shader writes the material's base color, metalness, roughness and emissive, the interpolated normal and the id `0xFFFFFFFE` into `vis` (no visible cluster id reaches it: the cluster budget is clamped to `2^25 - 2`), so the `albedo` and `normal` debug views show dynamic meshes and the `clusters` and `lod` views show their albedo. Both sides are lit: triangles are not culled, and the fragment shader turns the normal to the side of the triangle the eye sees (the sign of the screen-space derivative cross product against the eye direction), independent of winding. The vertex shader pulls positions and normals (`array<f32>`, six per vertex) by index (`array<u32>`) from storage buffers; the draw's `first_instance` carries the material. Every mesh, in entity order, is packed into one vertex and one index buffer per frame (indices rebased onto the packed vertices), uploaded with `write_buffer`; the pass binds once and draws once per mesh. The same WGSL serves the bindless variant (all its arrays are existing global array types).
- **Cost (R5.3).** No meshes (or none drawable): no pass, no pipeline (made on the first frame with a mesh), nothing uploaded. With meshes, commands follow the number of meshes, never their vertex or triangle count; the CPU copies their vertices and indices into the upload once per frame. Dynamic meshes are drawn after the HZB is built, so they occlude nothing in occlusion culling (they are never culled either).
- **Tests.** Naga validation of both variants. Null backend: the pass sits between `material_resolve` and `lighting`, 1 and 100 000 triangles record the same commands (also with a second mesh of 1 and 50 000), `dynamic_triangles` reports them, despawning the meshes returns to the plain command count and pass list, and a mesh with an index past its vertices is not drawn. GPU (96 px; wgpu, wgpu with binding arrays and Vulkan, each with `bindless` false and true; B580 and lavapipe; no validation errors): the source triangles of `cube_sphere(32)` as a dynamic mesh render the same image as the sphere as a static instance at a 0.02 px LOD threshold (0 of 848 covered pixels differ by more than 8 levels; the test allows 1%); a square in front of the sphere is lit green and the same square with reversed winding and normals looks the same (the side the eye sees is lit); a large square behind the sphere is hidden at the center and shows beside it.
- Not done: texture coordinates and textured materials, vertex data that stays on the GPU (a buffer the owner writes), culling, motion vectors.

## Post-process effects

`crates/luna-renderer/src/post_fx.rs` and the bloom chain in `src/gpu.rs` (added with the map
"post-process effects and the volumes that manage them"). Effects are driven by one settings block
per view, folded from volumes the way Unreal's post process volumes and Flax's PostFx volumes work;
`docs/research/flax-post-fx.md` has the primary sources.

- **Settings.** `PostFxSettings` holds what the renderer can draw: bloom (`bloom_intensity` — 0
  turns it off — `bloom_threshold`, `bloom_threshold_knee`, `bloom_clamp`, `bloom_base_mix`,
  `bloom_high_mix`), `exposure` in EV, `tonemap` (0 ACES, 1 Neutral, 2 None), grading
  (`saturation`, `contrast`, `gamma`, `gain`, `offset`), and `vignette` / `vignette_shape`. Each
  field has a bit in `overrides` (`PostFxSettings::BLOOM_INTENSITY` … `VIGNETTE_SHAPE`, `ALL`), so
  a holder changes only what it means to change. On the `luna.renderer` singleton the block is the
  project's look and its mask is ignored; on an entity with a `PostFxVolume` it is that volume's
  contribution.
- **Volumes.** `PostFxVolume { half_extents, priority, blend_radius, blend_weight, bounded }` over
  the entity's own pose (`GlobalTransform`, else `RenderTransform`), so a rotated, scaled or
  parented volume is a rotated, scaled or parented box. An unbounded volume reaches every view; a
  bounded one is collected while the eye is inside the box or within `blend_radius` of it, fading
  in with the distance outside.
- **Fold.** Per view, ascending `priority`, then the larger box, then the older entity: the tighter
  volume wins, and the answer is deterministic. Each collected volume lerps its marked fields from
  the running block by its weight (`blend_weight` × the radius fade); `tonemap` does not lerp and
  takes the volume's mode from a weight of 0.5. The volume list follows the change logs, so a frame
  reads only the volumes that changed; the fold itself is O(volumes in reach) per view, which is
  the cost both reference engines pay.
- **Bloom.** One compute pass chain between the last `post_process` slot pass and `tonemap`, into a
  half-resolution `Rgba16Float` pair of textures in the view's state (re-created on resize):
  `bloom_bright` (13-tap Karis-weighted average of `hdr`, soft-knee threshold, clamp) into mip 0,
  `bloom_down_<i>` (3×3 tent) down the chain, `bloom_up_<i>` (`tent(fine) · lerp(base_mix,
  high_mix, mip/(mips−1)) + coarse`) back up into the second texture. Mips: half the view, halved
  until the smaller dimension is 16, at most 6. The shader derives its mip from
  `textureDimensions`, so one uniform serves every pass. Textures are module-scope globals in the
  WGSL, never function parameters: a texture parameter makes the bindless variant's SPIR-V call
  types disagree and `spirv-val` rejects it.
- **Tonemap.** The existing `tonemap` pass applies, in order and only for the lit view:
  `hdr + bloom·intensity`, `· 2^exposure`, grading (in linear light, Flax's order and its 0.18
  middle-grey contrast pivot), the tone mapping mode, vignette, then the sRGB encode. Debug views
  keep their diagnostic pixels: no bloom chain, no grading. A frame with every effect at its
  neutral value records exactly the passes it recorded before this feature.
- **Reach and reporting.** Everything is Registry data, so `ecs.set` on the singleton and
  `ecs.spawn` of a volume are the whole interface (R6.1, R12.4); `luna_renderer::post_fx_at`
  answers "what would a view at this point draw with" without a GPU, and `render.stats` reports the
  main view's `post_fx` block, `post_fx_volumes` and `bloom_passes`.
- **What landed after the first slice.** Tonal-range grading (`*_shadows`, `*_midtones`,
  `*_highlights` with `shadows_max` / `highlights_min`), `grain` / `grain_size` / `grain_speed`,
  `chromatic_aberration` and `fade` in the tonemap; `fog_density` / `fog_start` /
  `fog_height_falloff` / `fog_color` and `sky_sun` in the lighting pass; `auto_exposure` with its
  measure pass and `exposure_ev`; FXAA after the tonemap into a transient `ldr` image; depth of
  field as a compute pass before bloom. Custom screen effects stay where they are: `RenderPass`
  entities in `Slot::AfterLighting`, `Slot::PostProcess` and `Slot::Overlay`.
- **Decals are applied in the lighting pass.** A `Decal` entity is a box: its `Transform` gives the
  centre and the half extents, and `color` is the rgb the surface becomes with how much of it is the
  decal. The lighting pass already has the world position, the normal and the albedo of the pixel it
  is shading, so it projects that position into each decal's unit cube — three comparisons — and
  mixes the colour into the albedo before any light is applied. Doing it there means a decal changes
  what a surface is *made of*, so it takes the same lighting as the surface would; it also costs no
  pass and no texture write. `normal_threshold` keeps the box from painting the back of what it
  covers: a surface facing further than that from the box's own axis keeps its colour.
- **Render scale and where the scale-up happens.** `RenderSettings::render_scale` is the fraction of
  the target's size the frame is drawn at; the target keeps its own size, so a scale below one is
  what makes an upscale necessary. The seam is the tonemap's output: every pass before it reads its
  sources by *pixel index* (`textureLoad(hdr, p, 0)`), so it must run where the frame is, and the
  `upscale` pass after it is the first thing that reads by normalised coordinate and writes the
  target. It filters with four loads rather than a sampler, so the pass needs no sampler binding and
  is the same on the bindless path. FXAA, which also reads by pixel index, stays on the frame's side
  of the seam and the scale-up is the last pass; the view uniform carries `output_size` for it.
  The filter is fixed bilinear: this is spatial upscaling, not a temporal one, so it cannot recover
  detail the way TSR or DLSS/FSR do.
- **Not here, and what each waits for.** Motion blur, screen-space reflections and temporal or SMAA
  anti-aliasing all need one thing this renderer does not have: per-object motion
  vectors plus a history buffer. Lens flares need a cubemap *renderer* feature (the RHI has cube
  textures and cube views — see "Cubemaps" below), and colour-grading LUTs a 3D LUT texture path. Prefiltered sky light, light probes, lightmaps, DDGI and volumetric fog replace
  the body of `indirect` (below) and the sky shader, and need a probe or environment-capture system.
  Transparency, decals, particles, terrain and water are each a pass plus a data model rather than a
  variation of one that exists.

## Indirect light

`crates/luna-renderer/src/shaders.rs`, the `indirect` function in the lighting pass (ADR 0031).

- **One term.** A lit pixel is direct light plus `indirect(normal)`, the irradiance the rest of the
  scene sends it. It replaces the constant `AMBIENT * albedo` the pass started with, which was
  neither coloured nor directional.
- **Sky and ground.** `indirect` is a hemisphere: `view.sky.rgb` upward, the atmosphere's
  `fog_color` times `GROUND_BOUNCE` (0.35, a ground receives a fraction of the sky's irradiance)
  downward, mixed by `n.y` and scaled by `sky_ambient`. The default (0.06) gives an up-facing
  surface `0.06 · sky`, so the total flux stays in the range the constant gave while things facing
  the sky take a blue cast and things facing the ground lose it.
- **Occlusion.** `ambient_occlusion` (0 off) multiplies the term: `ssao(position, normal, pixel)`
  casts 8 golden-angle taps into the hemisphere within `ao_radius`, projects each to the screen,
  reconstructs the depth buffer's surface there and counts a tap blocked when that surface is closer
  to the eye than the sample. It reads the depth texture the pass already binds, so it costs no
  pass, no texture and no extra pipeline variant; the taps turn per pixel so the estimate does not
  read as a fixed dot pattern. Emissive is not occluded, only indirect light is.
- **The seam.** `indirect` is the function ambient occlusion multiplies; a prefiltered sky cubemap
  and a screen-space bounce replace its body, and light probes would sit inside it. No call site
  changes.

## Cubemaps

`crates/luna-rhi` (conformance: `cube_texture_honours_a_cube_view`, `cube_view_is_sampled_by_direction`).

A cube is a six-layer 2D texture with a `ViewDimension::Cube` view; there is no separate cube
texture type, which is what both wgpu and Vulkan do underneath. Checked on wgpu and Vulkan: six
layers can be created, written face by face, viewed as a cube, and sampled by direction in a compute
shader (`texture_cube<f32>` with `textureSampleLevel`), and each direction reads its own face.

What is *not* there is a renderer feature that uses one: there is no probe component, no capture
pass, no prefiltered mip chain and no sky cubemap. So the device support for reflections captures,
lens flares and a prefiltered sky exists; the renderer work is what those three wait on.

## Reflections

`crates/luna-renderer/src/gpu.rs` and the `ssr` pass in `src/shaders.rs` (ticket "screen-space
reflections in one march, resolve and combine pass"), the screen-space half of Flax's reflection
family — `ReflectionsPass` (cubemap probes) is the other half and needs a probe component plus a
capture pass, not new device support (see "Cubemaps").

- **One sample per frame, averaged.** The direction a pixel reflects is drawn from the surface's own
  GGX lobe, seeded by the pixel's position and the frame's index, so a smooth surface reflects along
  the mirror direction and a rough one spreads out — and every pixel gets a different sample. With
  `reflection_temporal` at 0 each frame stands alone and the result is noise; above 0 the frames are
  averaged, and the average is the lobe's reflection. Flax splits the same work into ray trace,
  resolve, temporal blur and combine; luna's resolve is one pass.
- **The resolve** takes the previous frame's reflections where *this* pixel's surface was, which the
  velocity buffer gives, and blends with a weight that falls to zero as that motion grows past six
  pixels: a reflection that swept across is not the last frame's. Two history images take turns, so
  the resolve never reads what it writes. A camera cut or a resize empties the history, and the
  strength is forced to 0 until a frame has written one.
- **What it marches.** From the depth buffer it rebuilds the world position and normal, reflects the
  view ray in the sampled half-vector and walks it in world space in 24 even steps up to
  `reflection_distance`, testing each step's screen projection against the depth buffer with a
  thickness of 0.6 m. The first step's offset is the sample's own, so the step boundaries do not line
  up across the screen. A hit samples the lit image.
- **What it weights.** Fresnel (a grazing surface reflects much more than a facing one), metalness,
  the setting, and the ray's own length, so a reflection does not reach across the scene. Surfaces
  rougher than `reflection_roughness` are skipped outright.
- **Separate passes, on purpose.** `ssr` writes the reflection and its confidence into a buffer of
  its own, the resolve averages it, and `ssr_add` adds it to the lit image. Separating them is what
  lets `DebugView::Reflections` show the buffer directly and what the resolve works on without
  touching the image.
- **What it falls back to.** A ray that leaves the screen or finds nothing takes the sky, which is a
  function of direction and needs no capture: the same `sky_colour` the lighting pass draws. That is
  the fallback Flax and Unreal take from a captured environment, done analytically. Off-screen
  *geometry* still does not appear in a reflection, and a reflection of the reflector itself is
  limited by the depth buffer's one layer.
- **Tests.** Null backend: one pass, after `lighting`, before `tonemap`, only while asked for. GPU on
  all three backends: a metallic ball beside a red one gains up to +214 red on the shoulder facing
  it and the red ball itself is untouched; and through `DebugView::Reflections` — the buffer, not the
  exposed image — a lone metallic ball's 830 covered pixels all hold sky blue where the march found
  nothing, while a frame with reflections off holds none. Asserting on the buffer rather than the
  image is deliberate: an earlier attempt to read the fallback off the final image kept failing
  because the mirror was already clipped to white there. The temporal resolve is measured through the
  same buffer: a rough mirror's frame-to-frame change falls from 1.679 to 0.178 out of 255 — a little
  more than the 90% the setting keeps — and the null backend shows `ssr_resolve` exactly between
  `ssr` and `ssr_add`, and only while `reflection_temporal` is on.

## Directional shadows

`crates/luna-renderer/src/gpu.rs`, sharing the fitting code with the debug overlay's shadow map
(`src/debug_draw.rs::shadow_view`, added with the ticket "Directional shadow map").

- **Settings.** `shadow_strength` (0 turns shadows off — the default, so a frame that asks for
  nothing records nothing), `shadow_distance` (how far from the eye the map reaches) and
  `shadow_bias` (metres of depth offset). They are `PostFxSettings` fields like the rest, so
  volumes blend them per view.
- **Four cascades.** One map cannot be sharp near the eye and long at once, so the range is split
  into four and each slice gets the same 2048² map: the cascades end at an eighth, a quarter, a half
  and all of `shadow_distance`, so each covers twice the distance of the one before it and is half as
  dense. The first is eight times denser than a single map over the whole range; the last has exactly
  that map's density. Every boundary is a fraction of `shadow_distance` alone, never of the scene's
  contents, so nothing jumps when geometry enters or leaves.
- **Maps.** Four transient 2048² `Depth32Float` per view, fitted by `scene_shadow_view` to the eight
  corners of a slice of the camera frustum: the corners come from `world_from_clip` at z = 1, taken
  along their own rays from the eye at the slice's near and far distances, so an infinite reverse
  projection (whose far plane has no finite corner) fits too. The fitting gives the texels to what
  the camera sees instead of to one object, and each map's depth is 0 nearest the light.
- **Passes.** `scene_shadow`, `scene_shadow_far`, `scene_shadow_c2` and `scene_shadow_c3`, right
  after the raster passes and before `lighting`: the same visible triangle list, drawn depth-only
  from the sun into each cascade's own map. All four matrices ride in the view uniform, so no map
  needs a binding of its own: each cascade draws through its own entry point (`shadow_vs`,
  `shadow_far_vs`, `shadow_c2_vs`, `shadow_c3_vs`) and each pass sets its own pipeline. Swapping a
  per-cascade uniform between draws in one command list is not something this renderer can do — a
  resource's contents are fixed once recording starts — and a first attempt that tried it drew the
  far map with the near transform. Both faces are drawn so the nearest surface wins the depth test
  — culling front faces would store the far side of a closed mesh and shadow nothing. When occlusion
  culling is on each cascade is drawn twice, its first pass clearing the map and its second adding
  to it. The view uniform carries each cascade's `scene_shadow_from_world` and `scene_shadow`
  (strength, unused, one texel in metres, extra bias) plus `scene_shadow_split`, the distance at
  which each of the four ends.
- **The seams are ramps.** `RenderSettings::shadow_blend` (0.1 by default, 0 cuts) is the share of a
  cascade's own range over which it fades into the next one: `cascade_of` returns the cascade and how
  far into its band the point sits, and `light_visibility` mixes the two cascades by that weight. The
  width is a share of the range rather than meters, so it scales with `shadow_distance` and needs no
  per-cascade arithmetic. It rides in `scene_shadow.y`, the lane that was unused, because
  `PostFxSettings` is out of bits and this is a pipeline switch like `occlusion`, which is where
  `RenderSettings` already keeps them.
  What the fade is worth is bounded and measured: on the test scenes the two cascades agree where
  they overlap — both maps hold the same casters and the 4x4 filter hides most of the density
  difference — so the fade changes **no pixel** there. It matters where a shadow edge falls inside a
  band, which those scenes do not produce. The tests therefore assert the weight (a band holds
  hundreds of distinct weights, not one) and the reach (not one pixel outside a band changes), and
  not an image difference that does not exist.
- **Lighting.** A third lighting variant (`lighting_scene_shadowed`) binds all four maps after the
  post-FX block, picks the cascade whose range holds the pixel, and scales the first directional
  light by the share of a 4 x 4 texel filter whose casters are not in front of the receiver; outside
  the map, or where no caster wrote depth, it is lit. The
  bias grows with the cosine: `scene_shadow_from_world`'s third row is linear in world space, so one
  world unit along it is that row's length, and a texel's offset is divided by |cos| before it is
  converted to depth. A scene shadow takes precedence over the overlay's own map; the overlay keeps
  its map only for frames that ask for both, in which case its casters' shadows are not drawn.
- **Cost and tests.** Shadows off (the default) add no pass, no texture and keep the plain lighting
  pipeline. Null backend: two depth passes only while on, in the order raster, shadow, lighting, and
  none after turning it off. CPU: the fitted map is finite under an infinite reverse projection,
  contains both balls of the test scene, and puts the far one deeper along the sun than the near one.
  GPU (three backends): a near ball darkens 223 pixels of the one behind it, never brightens a pixel,
  leaves the sky alone, and — with nothing to cast onto — changes no pixel of the same ball alone
  (no self-shadow acne). For the cascades: the same pair is shadowed with `shadow_distance` 40, 20,
  10 and 6, which put it inside the first, second, third and last cascade in turn, and darkens 224,
  228, 228 and 228 pixels — the same shadow at four densities, each drawn with its own transform. A
  pair wholly past every split is shadowed by the last cascade alone, 136 pixels, which is 0 with
  another cascade's transform reaching it. CPU: the first cascade's texel is at least eight times
  finer than a single map over the whole range, and each cascade is at least twice as coarse as the
  one before it.

## Motion vectors

`crates/luna-renderer/src/gpu.rs` and the `velocity` pass in `src/shaders.rs` (ticket "a velocity
buffer from the previous frame's transforms"), the first half of the temporal family.

- **Setting.** `motion_vectors` (0 off — the default, so no frame pays) records one compute pass and
  one `Rg32Float` image per view. The debug view (`DebugView::Velocity`) asks for the pass on its
  own, so the map can be looked at without any effect consuming it.
- **What it reads.** The inputs were already uploaded every frame: the visibility buffer gives the
  pixel's instance slot (through `visible`), the depth buffer gives its world position (the same
  reconstruction the lighting pass does), and `InstanceGpu.prev_world_from_local` — kept for the HZB
  — gives where that instance was. A slot that moved holds the old transform for one frame and then
  catches up, which is exactly the "moved once, then stopped" behaviour a velocity needs.
- **What it writes.** `current_ndc − previous_ndc`, so a temporal consumer reprojects with
  `previous_uv = current_uv − velocity`. The path goes through local space
  (`transpose(normal_from_local)` is `inverse(world_from_local)`, so no matrix is inverted per
  pixel), which also makes an animated mesh's deformation visible. Sky pixels write zero.
- **Why not an MRT.** Writing velocity from the raster pass would need a second raster pipeline (a
  third with occlusion culling), a wider G-buffer for every frame that never asks, and a change to
  every raster test. A compute pass over buffers that already exist costs nothing when off.
- **Debug view.** `DebugView::Velocity` shows it through the tonemap's existing debug branch (grey
  is still, red to the right, green upward), with a 1 x 1 placeholder bound on frames that have no
  map so the binding type never changes.
- **Tests.** Null backend: the pass exists exactly while `motion_vectors` is on, once per frame, and
  the rest of the frame is untouched. GPU, three backends: a still scene reprojects onto itself in
  grey (the sky too); a camera that slides right gives the ball a negative x velocity and no y; a
  ball that moves left does the same, and a ball that stops returns to zero.
- **Temporal anti-aliasing** is the bigger consumer: `antialiasing` mode 2. Each frame's
  projection is jittered by a fraction of a pixel (Halton(2, 3), eight samples then repeat), the
  frame is resolved against the reprojected previous one and the result becomes the next frame's
  history. Two history images take turns, so the resolve never reads what it writes. The previous
  frame is clamped to the 3 x 3 neighbourhood of the new one, and the history weight falls to zero
  as the pixel's motion grows past a few pixels — a silhouette that swept across does not trust the
  past. A camera cut or a resize empties the history, so the first frame after one resolves to
  itself. The velocity the resolve uses is the un-jittered one: the pass subtracts the frame's
  jitter delta, which is exactly the difference, so no second pair of matrices is needed.
- **Motion blur**: `motion_blur` (0 off) smears up to `motion_blur_max` pixels
  along the velocity with nine weighted taps, after depth of field and before bloom, so a defocused
  background smears too. A tap whose surface is closer to the eye than the pixel's own is the
  foreground crossing the smear and is skipped, so a fast camera does not drag the background over
  the ball. A frame with nothing moving is bit-identical.

## Transparency

`crates/luna-renderer/src/shaders.rs` (`raster_fs`, the `FORWARD` part) and the `forward` pass in
`src/gpu.rs`.

- **What makes a surface transparent.** The alpha of its material's `base_color`. The deferred path
  has no way to blend — it resolves one triangle per pixel into a G-buffer — so the raster pass's
  fragment stage discards any triangle whose material is not fully opaque. Transparent geometry
  therefore claims no G-buffer texel and writes no depth, and every deferred consumer (lighting,
  AO, shadows, velocity, SSR, TAA) is unaffected by it.
- **The forward pass** draws those same triangles a second time, after the lighting and before
  reflections, into `hdr`: the scene's own depth is bound read-only with `GreaterEqual`, so a
  transparent surface behind an opaque one is hidden and transparent surfaces do not hide each
  other; the colour target blends source-alpha-over.
- **Back to front, in depth slices.** Blending is order-dependent, so a gather pass sorts the
  transparent triangles into two hundred and fifty-six slices of the projected depth and appends each
  to its own draw. Reverse-Z puts 1 at the near plane, so slicing the depth gives thin slices near the eye and
  thick ones far away, and drawing slice 0 first lays the farthest surfaces down before the near
  ones. A triangle takes its depth from its cluster's cull sphere transformed to the eye, so a
  cluster — a small piece of a mesh — is the unit of ordering. Two hundred and fifty-six draws
  replace the one indirect draw the pass used to make, and a slice that fills up past 1024 triangles
  drops what does not fit. That capacity is not spare: at 256 triangles a slice overflowed and the
  bindless backend lost the transparent geometry entirely while the portable one still drew it, which
  read as a backend difference and was an overflow.
- **Each draw reads its own slice.** The forward vertex shader reads `transparent[vertex_index / 3]`
  and a draw's `vertex_index` starts at the arguments' `first_vertex`, so the gather writes that
  field for its slice: three vertices per triangle times the slice's capacity times the slice index.
  Without it every draw read the first slice, which went unnoticed while there were sixteen slices
  because the slices near the eye held most of the geometry — but with a hundred and twenty-eight
  the first slice was empty and the forward pass drew nothing at all. That is what made finer
  slicing look like it broke the pass; it had never been addressed correctly.
- **What the slicing delivers, measured.** Two half-transparent balls three and six meters from a
  camera at four land in different slices, and swapping their depths swaps the pixel exactly:
  `[50, 13, 225]` with the blue one in front against `[225, 13, 51]` with it behind, identical on all
  three backends. So the sort and the per-slice draw order are right when the surfaces are a slice
  apart.
- **The ordering is still coarse**, and the limit is the slice again but for a different reason:
  the depth comes from a cluster's centre, so a cluster whose triangles span a range of depth is one
  slice, and two surfaces inside one slice resolve in the order the culling pass appended them. That
  order is not depth order, but it is the same every frame: four frames of an overlapping pair give
  one pixel, not a flicker, which is the property worth having when the order cannot be right. The
  GPU test that measures the depth-ordered finer case is ignored until per-triangle depth lands.
  Per-triangle slicing does not fit in one gather stage at all, and that is now known rather than
  guessed. It needs `vertices`, `triangles` and `meshes` — a vertex is stored quantised against its
  mesh's bounds, so a corner cannot be decoded without the mesh — which puts the stage at nine
  against the eight it may declare. Merging the triangle list with the draw arguments would have
  bought one back, and the graph refuses it: a pass may not use one buffer as both `IndirectArgs` and
  a shader read. So the way forward is a second gather stage, where stage A walks the clusters and
  writes a triangle work list with world positions already decoded and stage B reads only that list.
- **Vertex pulling, again.** The pass reads the same pools the deferred path does and the vertex
  shader sends every opaque instance off the clip volume, so one indirect draw covers the frame and
  no second cull exists.
- **What it can light with.** A stage may declare eight storage buffers and this pass needs all eight
  for geometry in its **vertex** stage (triangles, clusters, vertices, indices, instances, meshes,
  materials, visibility). The two sides of a pipeline may declare different ones —
  `layout_split`'s `fragment_from` gives the bindings before it to the vertex stage and the ones from
  it on to the fragment stage alone — so the fragment stage has room for the light list and the
  post-process block, which is what it would take to light transparency with the point lights.
  It uses that room: the fragment stage binds the light list and the post-process block, and it runs
  the same loop over the lights that the lighting pass does, with the same windowed inverse square
  (`1 - d⁴/range⁴` squared, over `d²`) and the same `shade` call. So a lamp in front of a window
  shows through it. The first directional light's direction and colour still ride in the view
  uniform, which is what lets the loop skip it.
  **The sun's shadow reaches it too.** The four cascade maps are sampled depth textures rather than
  storage buffers, so they fit beside the light list: this pass binds them at 9 to 12, the lights and
  the post block at 13 and 14, and includes the same `SCENE_SHADOWED` part the lighting pass uses,
  unchanged — names do not depend on binding numbers. `forward_fs` scales the sun by
  `light_visibility`, which is the lighting pass's own cascade test. A frame with no shadow map binds
  four 1 x 1 placeholders and the test returns 1, since the split is zero, so one pipeline serves
  both. That is what Flax calls the lit-and-shadowed translucency mode.
  Ambient occlusion reaches the stage as well, through a copy of the scene depth taken by a transfer
  pass before the forward pass: a pass may not sample the depth it attaches, so the taps read the
  copy while the pass still draws against the real one. The copy is bound beside the four cascade
  maps, and with occlusion off it is a 1 x 1 placeholder nothing reads.
- **The normal** comes from the screen-space derivatives of the world position, flipped towards the
  eye: a forward draw has no G-buffer to read a smooth normal from, and the geometry's own face is
  what it is. The BRDF is the same `shade` function the lighting pass calls, so the two paths agree
  on what a surface of a given roughness and metalness looks like.
- **Unlit translucency.** `Material::translucency` at 0 sends the fragment stage home before any
  light is added, so the pixel is `base_color + emissive` and nothing else: a glow, a flame or a
  stained-glass window should show what it is made of and take nothing from the scene. 1 is the
  default and shades the surface. A third mode Flax has, lit and shadowed, waits for the shadow map
  to reach this pass: the fragment stage has the two bindings the light list and the post block
  take, and the four cascade maps are four more.
- **Tests.** Null backend: a fully opaque scene records no forward pass and a transparent one
  records exactly one. GPU, three backends: a transparent ball against the sky with the sun on and
  off and the ambient term at zero gives byte-identical pixels at `translucency` 0 and different
  ones at 1. And: a half-transparent blue ball in front of a red one lets
  the red through and pushes the pixel past the bare red ball towards blue; the same ball at alpha 1
  hides it completely; the same ball placed behind the red one changes nothing; and alpha 0 also
  changes nothing. Two overlapping transparent balls, one blue and one red, swap which colour
  dominates when their depths swap, which is what the slices are for: without them both orders
  would give the same pixel.

## Debug draw overlay

`crates/luna-renderer/src/debug_draw.rs`. Debug tools (physics debug drawing, gizmos) draw world-space lines, triangles, text and retained triangle batches over the lit frame.

- **API (Registry data since R11-34).** A `LineSet { depth_test, cast_shadow }` entity draws every frame until it changes or is despawned, from four blobs (all little-endian, any of them may be missing or empty): `luna-renderer::lines` vertex pairs and `luna-renderer::triangles` vertex triples (16 bytes per vertex: `f32` x, y, z, then sRGB RGBA8; counter clockwise is the front, both sides are drawn), `luna-renderer::text` records (`f32` x, y, z of the lower left corner, RGBA8, `f32` height, `u32` byte length, the UTF-8 bytes padded to 4; camera facing, characters outside printable ASCII show as `?`) and `luna-renderer::batch_draws` (80 bytes each: `u64` bits of a `DebugBatch` entity, 16 `f32` of a column-major `world_from_local`, RGBA8 multiplied into the vertex colors, `u32` flags: cull in bits 0 and 1 as none, back, front, wireframe in bit 2). `depth_test` hides the set's items behind the scene; `cast_shadow` makes its triangles and batch draws cast a shadow and draws no lines. A `DebugBatch` entity keeps triangles in local space: blobs `luna-renderer::batch_vertices` (vertices as in `lines`) and `luna-renderer::batch_indices` (`u32`, three per triangle; a batch with an index past its vertices is not drawn); despawning it frees it, and a draw of a missing batch draws nothing. Agents draw with `ecs.spawn` (tested: a line set spawned with a `lines` blob draws until `ecs.despawn`). In Rust, `DebugDraw` builds geometry with `line(from, to, color, depth_test)`, `triangle`, `triangle_casting_shadow`, `text`, `text_depth_tested`, `draw_batch(batch, world_from_local, color, DebugCull::{Back, Front, None}, wireframe, depth_test)` and `draw_batch_casting_shadow`, and `write(registry, &mut sets)` writes it into line set entities, one per (depth test, cast shadow) mode in use, reusing the entities of `sets` and despawning those left over; `spawn_debug_batch(registry, &vertices, &indices)` spawns a batch (out-of-range indices panic). Colors are sRGB RGBA8, alpha blended; a batch draw's color multiplies its vertex colors. The renderer reads every line set each frame in entity order and merges them per depth mode, so the draw count follows the modes in use, not the number of sets.
- **Pass.** One render pass `debug_draw` right after `tonemap` (before `present`): `color_attachment(output, Load)` and the frame's scene `depth` as a read-only depth attachment. Depth-tested items compare reverse-Z `GreaterEqual`, the others `Always`; nothing writes depth. One shader (`debug_vs`, `debug_line_fs`, `debug_triangle_fs`) pulls vertices from storage buffers, written once in portable form, so the bindless variant comes from the same text and the pass binds through `Binder` like every other pass (one `SetBindGroup` for group 0, one slot table). It reads four buffers, all of existing global array types: batch vertices (`array<vec4u>`: position bits and color), batch indices (`array<u32>`: triangles, then the edges of each triangle for wireframe draws, made at `create_batch`), draw items (`array<vec4u>`, five per draw: the model matrix bits and `(color, first index or none, first vertex, unlit)`) and immediate vertices (`array<vec4u>`, already in world space). Each draw is one `Draw` with `first_instance` = its item: immediate lines and immediate triangles one draw per depth mode, text one draw per depth mode, each batch draw one draw. Triangles are shaded flat by `|cos|` of their face normal (from screen-space derivatives) and the view direction (`0.45 + 0.55 |cos|`); lines and text are unlit. The 8 pipelines (lines, and triangles per cull mode, each with and without depth test), the 2 shadow pipelines and the shadowed lighting pipeline are made on the first frame that draws something. Text is CPU-made: each lit pixel of a built-in 5 x 7 font (printable ASCII, other characters show as `?`) becomes a quad `height / 7` square in the plane of the camera's right and up axes, glyphs 6 cells apart.
- **Shadows.** The overlay brings the smallest shadow map that is correct for its own casters (the scene has its own, see "Directional shadows"): when something casts a shadow and a `DirectionalLight` exists, a depth-only render pass `debug_shadow` (right before `lighting`) draws the shadow casters into a transient 2048² `Depth32Float` map with an orthographic view along the first directional light, fitted to the casters' bounds (immediate triangles, the transformed local bounds of batch draws). It uses the overlay's buffers and items with a second vertex entry (`debug_shadow_vs`) and two depth-only pipelines (triangles, lines), so it is portable and bindless like the overlay pass. `lighting` then runs a second variant of the lighting shader (`lighting_shadowed`, made with the overlay's pipelines) that binds the map and scales the first directional light by the share of 4 x 4 texels (a 3 x 3 filter with bilinear edges) whose casters are not in front of the receiver; outside the map, or where no caster wrote depth, it is lit. The view uniform carries `shadow_from_world` and a depth bias of 3 cm plus a receiver offset of 1.5 texels along its normal, so a debug shape drawn over its own mesh does not shadow it. The plain lighting variant multiplies by 1.0, so frames without shadow casters are bit-identical to before. Shadows fall on the lit scene only, not on overlay items (they are drawn after tonemapping, unlit). Drawing the casters into the visibility buffer instead would give them no shadow either, since nothing in the scene casts any.
- **Cost (R5.3).** No line sets, or only empty ones, add nothing: no pass, no upload, no pipelines; the frame records the same commands as without the overlay (tested on the null backend). Overlay items that cast no shadow add no shadow pass and keep the plain lighting pipeline. When something is drawn, CPU work and commands follow what is drawn (it is a debug tool): every set's blobs are read and uploaded each frame. Batch pools follow the change logs of `DebugBatch` and its two blobs and are append-only: a new or changed batch is written after the others (only its bytes), a despawned one is only forgotten, and the pools are written again, compacted, only when new batches do not fit (the pool buffer doubles) or freed batches take more than half of either pool.
- **Tests.** CPU: geometry written into line sets reads back the same with one set per mode, writing less reuses the first set and despawns the rest, wireframe edge lists, out-of-range indices rejected by `spawn_debug_batch` and a batch entity with them not loaded, text quads (2 triangles per lit pixel, `I` has 11, placement of `|` from the lower left corner, the second glyph 6 cells over, unknown characters as `?`). Null backend: an empty line set leaves the pass list and command count unchanged; a line, text and a batch draw add `debug_draw` after `tonemap` every frame until their sets are despawned, then the frame is back to the plain command count and the batch is kept; a line set spawned with `ecs.spawn` draws until `ecs.despawn`. GPU (96 px, wgpu, wgpu with binding arrays, Vulkan, each portable and bindless; B580 and lavapipe; no Vulkan validation errors): a depth-tested blue triangle in front of the lit sphere covers the center (`[0, 0, 255]`); a green quad behind the sphere leaves the sphere's pixels unchanged but shows beside it, and shows over it without depth test; a triangle batch moved to x = 1 is green at its centroid and leaves the left half of the image sky, drawn as wireframe its centroid is sky and it covers 46 instead of 128 pixels; a 2 m line covers 32 pixels and the text `LUNA` 0.4 m tall 52 pixels; depth-tested text behind the sphere is hidden while the same text otherwise shows; batches made and destroyed over three frames (an append, then a compaction) each draw their own vertex colors; a debug wall casting a shadow between a side light and the sphere leaves only ambient light on the lit side (203 → 35 gray), while the same wall not casting leaves every pixel outside it unchanged, on the portable and bindless paths. Null backend: shadow casters add `debug_shadow` right before `lighting` while they are written, not without casters or without a directional light; spawning a batch uploads only its 84 bytes and despawning one uploads nothing.
- Not done: line width (always 1 pixel), shadows on overlay items and from more than the first directional light, sorting of transparent items.

## Render slots

GPU work from other modules is data (`docs/design/paradigm.md` §16.1, ADR 0017); `src/slots.rs`.

- **GPU data.** `GpuBuffer { size, usage }` (`STORAGE`, `UNIFORM`, `INDIRECT` or-ed) starts zeroed; its blob `luna-renderer::data` is uploaded from offset 0 whenever it is set (whole: the Registry logs no byte ranges). `GpuTexture { width, height, format, usage }` (`RGBA8`, `RGBA16F`, `R32F`, `R32U`, `DEPTH32`; `SAMPLED`, `STORAGE`, `RENDER_TARGET`) uploads its `luna-renderer::pixels` blob when it has exactly `width * height` texels. `DEPTH32` is `depth32float`, declared as `texture_depth_2d` and nothing else — a colour shader that names it is refused rather than handed the view, since a pass may not sample the depth it attaches and a copy of the frame's depth is the one way a pass reads it. A changed size, format or usage makes a new object; a despawned entity frees it. `GpuReadback { source, offset, size }` starts an asynchronous copy of the source buffer after every frame's submit (at most three in flight per readback) and sets blob `luna-renderer::readback` to the newest copy that arrived, so it trails the frame by a few frames and works in the browser.
- **Passes.** `RenderPass { shader, args, target, slot, kind, order, groups, args_offset }`. `slot` is the symbol of a slot name; `kind` is `COMPUTE` (entry `main`; `groups` workgroups, or `DispatchIndirect` from `args` at `args_offset`), `FULLSCREEN` (entry `fs_main`; the renderer appends the vertex entry and draws one triangle) or `INDIRECT_DRAW` (entries `vs_main`, `fs_main`; one `DrawIndirect` from `args`). Draws go into `GpuTexture` `target` or the slot's frame image: `hdr` in `after_lighting` and `post_process`, `output` in `overlay` and `ui`; `simulate` and `after_gbuffer` need a `target`. The shader entity's `luna-renderer::wgsl` blob holds the WGSL; the pass's `luna-renderer::bindings` blob holds one little-endian `u64` per group 0 binding: a `GpuBuffer` or `GpuTexture` entity's bits, `FRAME_TARGET | n` for frame image `n` (`depth`, `albedo_metal`, `normal_rough`, `emissive`, `hdr`, `output`), or 0 for a sampler (the renderer's linear, clamped one). Rust has `spawn_shader`, `set_pass_bindings`, `Slot`, `FrameTarget` and `Binding`, `read_gpu_buffer(registry, e)` (what a `STORAGE` `GpuBuffer` holds after the frames rendered so far; blocking, native only; tested on the null backend) and `gpu_backend(registry)` (the device's backend, `None` before there is one).
- **Where slots run.** `simulate` before `clear` (the first pass), `after_gbuffer` after the material resolve and dynamic meshes, `after_lighting` right after `lighting`, `post_process` after strands and before `tonemap`, `overlay` after the debug overlay, `ui` after the UI pass. Within a slot passes run by `order`, then entity. Pass names in `render.frame.describe` are `<slot>.<entity bits>`. Frame images exist from the slot that produces them (`hdr` from `after_lighting`, `output` from `overlay`).
- **Compiling.** Each shader is validated with naga, and its group 0 read from the module (uniform and storage buffers, `texture_2d<f32|u32|i32>`, `texture_depth_2d`, write-only storage textures of the four formats, filtering samplers; bindings numbered from 0 without gaps) to build its bind group layout, so the bindings blob needs no kinds. Pipelines are cached per (shader entity, kind, target format) and dropped when the shader's WGSL blob is set again or the entity despawned. Pass shaders always bind a group 0 of their own, also on the bindless path.
- **Checking.** Every frame each pass is resolved against what it binds: the right kind of entity with the right usage, buffers at least the size the shader's type needs, texture formats that fit the sample type, frame images that exist at the slot, one use per resource. A pass that does not fit records nothing and its blob `luna-renderer::error` says why (emptied when it records again, and logged once); the frame goes on. A pass that samples the transient frame image it draws into draws into a fresh image that replaces it for later passes (`output` cannot, it is persistent).
- **Grant.** The manifest lists the four components in `contract.gpu`, so a module granted `gpu` writes them without `registry_write = ["luna.renderer"]`. Blobs are not checked against owners yet.
- **Stats.** `render.stats` reports `slot_passes` (recorded last frame) and `compiled_slot_passes` (shaders compiled last frame; 0 when nothing changed).
- **Tests.** Null backend (`tests/slots.rs`): slot positions in the frame, the same command count for 1 and 1000 instances with an indirect dispatch and an indirect draw sized by a buffer, compile once per WGSL version with the error blob set and cleared, bindings that do not fit. GPU (`tests/gpu.rs`, wgpu, wgpu with binding arrays and Vulkan): a `post_process` pass dropping the red channel leaves red 0 and green and blue unchanged in every pixel; a `simulate` compute pass adds 1 per frame to a buffer that started from its data blob and the readback blob shows the count growing. `tests/hot.rs` builds `luna-example-hot-gpu` (grant `gpu`) and reads back its `simulate` pass's counts through its own capability, frames later.
- Not done: blending, depth attachments and several color targets for draws; readback of textures; byte-range uploads.

## UI draw lists

The UI is Registry data the built-in `ui` pass draws (`docs/design/paradigm.md` §16.3, `docs/design/ui.md` §9); `src/ui.rs`. Written by `luna.ui`; any module may publish one.

- **Draw lists.** A root entity holds `UiDrawList { layer, version }` and the blobs `luna-renderer::ui_prims` (`UiPrim`, 96 bytes each), `ui_order` (`u32` indices into the primitives, back to front), `ui_xforms` (`UiXform`, 48 bytes), `ui_clips` (`UiClip`, 48 bytes; entry 0 is no clip) and `ui_batches` (`UiBatch { first, count, blend, scale, constant, textures: [u32; 8], material }`, 72 bytes; `material` is the bits of an entity whose `luna-ui::wgsl` blob holds a custom material function, 0 the default). Every publish adds one to `version` and lists what it changed in `ui_changes` as `UiRange { buffer, start, end }` records (in elements; `buffer` is `ui_buffer::PRIMS`, `ORDER`, `XFORMS`, `CLIPS` or `BATCHES`). `UiDrawData::read(registry, root)` decodes a list.
- **Textures.** A `UiDrawTexture { id, width, height, version }` entity holds texture `id` (the number `UiPrim::texture` and `UiBatch::textures` name) as RGBA8 texels in `luna-renderer::pixels`; every publish adds one to `version` and lists the rectangles it wrote in `ui_written` (four `u32` each).
- **Uploads.** Each frame the pass reads the `UiDrawList` entities (few: one per root) and the `UiDrawTexture` entities and compares versions with its GPU copies. The version right after the uploaded one uploads only its listed ranges of primitives and transform entries, and the whole order list, clip entries or batches when listed; any other version (a new root, a missed publish) uploads everything. A texture one version on with the same size gets its written rectangles; otherwise it is created again. A root or texture entity that is gone frees its GPU objects. So an unchanged frame uploads 0 bytes. Batches are cut to the order list and an unknown blend mode draws as `Mix`; the shaders' storage reads are bounds-checked on every backend, so bad indices in the data cannot read outside a buffer.
- **Drawing.** One pass over `output` after the debug overlay (before the `ui` slot's passes): roots by `layer`, then entity; per root its five buffers and per batch a pipeline when the blend mode or material changes, a bind group when the textures or the root change, the blend constant for subpixel text, and one `Draw` (`first_instance` = the batch's index in its root). The command count depends on roots and batches, never on primitives.
- **Materials.** A batch's material entity's function is compiled when first used or when its body changes, validated with naga against the portable shader first; one that does not compile gets the error in its `luna-renderer::error` blob (logged once, emptied when it compiles or no batch uses it any more) and its batches draw with the default material.
- **Stats.** `render.stats` reports `ui_uploaded_bytes` and `ui_draws` of the last frame.
- **Tests** are in `luna-ui` (`tests/draw.rs` on the null backend, `tests/gpu.rs` goldens on wgpu, wgpu with binding arrays and Vulkan).
- **Targets, layers, linear lists** (U3b, `docs/design/ui.md` §9.7). `UiDrawList { target, clear, layer, version, flags }`: a list with a `target` (`GpuTexture`, `RGBA8` or `RGBA16F`, `RENDER_TARGET`) is drawn into it, cleared to `clear`, in passes `ui.<root bits>` (layers `ui.layer.<root bits>`) before the render slots and the scene; `UI_LIST_LINEAR` blends in linear space (a list without a target then draws into a transient `Rgba16Float` image composited over `output` with encoding, pass `ui.composite`). `UiBatch::layer` names the image a batch draws into (0 the target; others are transient copies of the image drawn last, pass `ui.layer_copy`), and a batch with `UI_LAYER_TEXTURE | k` among its textures shows layer `k` through its primitives' alpha (`clip_children`). Pipelines exist per target format. `Material` texture fields may name a `SAMPLED` render target: copied each frame into an owned texture bound at its index (bindless, pass `material_target`) or into every mip of its layer of the material array by a compute pass (portable, `material_layers`). `camera_ray(registry, pixel, size)` is the main camera's ray (the first active camera without `target`, in entity order) through a pixel, as drawn (UI world panels pick with it).
- Not done: blobs are set whole by the publisher, so a change copies a whole blob on the CPU while the GPU gets only the ranges.
