# Renderer: GPU-driven deferred pipeline (`luna-renderer`)

Resolves the map ticket "GPU-driven deferred pipeline". Evidence: `docs/research/virtual-geometry.md` §8, `docs/research/rhi-vulkan-webgpu.md`. Builds on `docs/design/rhi.md`, `docs/design/render-graph.md`, `docs/design/virtual-geometry-assets.md`. Requirements R5.2, R5.3, R6.

> **Paradigm (R11).** Under `docs/design/paradigm.md` the renderer's state becomes its module cache, meshes, materials and textures become entities (ADR 0012), extraction follows change logs, and other modules' GPU work arrives as data in render slots (§16.1, ADR 0017). Tickets R11-16, 24, 28, 33, 34.

## Decisions

1. **One geometry path.** All opaque geometry is drawn as clusters from `luna-vgeo` meshes. A small mesh is a `VgMesh` with a single LOD level. GPU-driven culling, virtual geometry and the visibility buffer are one pipeline, not three.
2. **Visibility-buffer deferred.** Rasterization writes only `vis: R32Uint` (`visible_cluster << 7 | triangle`) and `depth: Depth32Float` (reverse-Z). A compute **material resolve** pass rebuilds each pixel's surface from the visibility buffer and writes the G-buffer. A compute **lighting** pass shades from the G-buffer.
3. **Materials are parameter sets** in a storage buffer, one 64-byte row each: `base_color: vec4`, `metallic`, `roughness`, `emissive: vec3`, five texture indices (`base_color_tex`, `normal_tex`, `metal_rough_tex`, `lightmap_tex`, `emissive_tex`), `distortion`, and one `modes` word: the shading (0 lit, 1 unlit, 2 transmitting) in bits 0-1, the blend (0 opaque, 1 cutout, 2 blend, 3 add) in bits 2-3, and a cutout's `alpha_cutoff` in 255ths in the second byte (see "Transparency"). All materials resolve in one compute dispatch, so the per-material depth-equal trick is not needed. Textures are fetched by slot on the bindless path and from one array texture otherwise (`docs/design/bindless.md`).
4. **Portable path first.** Every pass uses only what WebGPU guarantees (`drawIndirect`, `dispatchWorkgroupsIndirect`, storage buffers, R32Uint color targets, 32-bit atomics). Vulkan-only accelerations stay optional and are picked from `Capabilities`.
5. **The renderer is a static engine module** (`luna.renderer`). It reads ECS components, owns GPU resources, adds one `Stage::Render` system and registers capabilities. Disabling it releases its GPU resources and keeps Registry data.

## ECS vocabulary (POD components, registered by the module)

| Component | Fields |
|---|---|
| `Camera` | `fov_y: f32` (radians), `near: f32`, `active: u32` (nonzero = renders), `target: Option<Entity>` (none: the main camera, drawn to the output; a `GpuTexture` entity: a view of its own, see "Several cameras") |
| `MeshInstance` | `mesh: Option<Entity>` (a `Mesh` entity), `material: Option<Entity>` (a `Material` entity; none or an entity without `Material` draws the default material) |
| `NoDecals` | a marker: the `MeshInstance` beside it takes no decal ("Decals") |
| `Mesh` | tag; the geometry is the blob `luna-renderer::mesh` (LVGM bytes, `VgMesh::to_bytes`) |
| `Material` | `base_color: [f32;4]`, `metallic`, `roughness`, `emissive: [f32;3]`, `base_color_tex`, `normal_tex`, `metal_rough_tex`, `lightmap_tex`, `emissive_tex: Option<Entity>` (`Texture` entities; `lightmap_tex` is baked light added to what the surface gives off, `emissive_tex` multiplies `emissive`), `blend: u32` (`opaque`, `cutout`, `blend`, `add`: how the surface covers what is behind it, which no alpha changes), `alpha_cutoff: f32` (a cutout's threshold), `shading: u32` (`lit`, `unlit`, `transmitting`, on either path), `distortion: f32` (a see-through surface's index of refraction minus one: how far it shifts the opaque scene behind it, in fractions of the frame); see "Transparency" |
| `MaterialSlots` | `materials: [Option<Entity>; 16]`: a material list; an instance whose `MeshInstance.material` names it draws cluster slot `s` with `materials[s]` (none: the default material) |
| `Texture` | `width`, `height: u32`; the texels are the blob `luna-renderer::pixels` (RGBA8, rows top to bottom, exactly `4 * width * height` bytes) |
| `RenderSettings` | on the `luna.renderer` singleton: `debug_view: u32` (a `DebugView`), `lod_threshold_px: f32`, `occlusion: bool`, `backface_culling: bool`, `render_scale: f32`, `shadow_map_size: u32`, `shadow_cascades: u32` (each named in the section of the family it switches): the renderer's own switches, the same for every view |
| `BloomSettings`, `ExposureSettings`, `ToneMappingSettings`, `ColorGradingSettings`, `CameraArtifactsSettings`, `DepthOfFieldSettings`, `MotionBlurSettings`, `AntialiasingSettings`, `AmbientOcclusionSettings`, `ReflectionSettings`, `PostFxVolume` | the post-process setting groups and the volumes that blend them per view ("Post-process effects") |
| `DirectionalLight` | `color: [f32;3]`, `illuminance: f32`, and its shadow: `cast_shadows: bool`, `shadow_strength: f32`, `shadow_bias: f32`, `shadow_distance: f32`, `shadow_fade: f32`, `shadow_blend: f32`; it travels down the entity's own −Z ("Lights", "Directional shadows") |
| `PointLight` | `color: [f32;3]`, `intensity: f32`, `range: f32` (position from the entity's pose) |
| `SpotLight` | `color: [f32;3]`, `intensity: f32`, `range: f32`, `inner_angle: f32`, `outer_angle: f32` (the cone's half-angles, radians), and its shadow: `cast_shadows: bool`, `shadow_strength: f32`, `shadow_bias: f32`; position from the entity's pose, and the cone points down its own −Z ("Lights") |
| `Decal` | `material: Option<Entity>` (a `Material` entity), `channels: u32` (flags: albedo 1, normal 2, roughness and metalness 4, emission 8), `order: i32`, `fade: f32`, `normal_threshold: f32`; a box placed by the entity's pose ("Decals") |
| `Probe` | `color: [f32;4]`, `blend: f32`, `intensity: f32`, `shape: u32` (0 sphere, 1 box), `update: u32` (0 when moved, 1 once, 2 every frame); a volume placed by the entity's pose, captured from its centre ("Probes") |
| `Fog` | `density: f32`, `color: [f32;3]`, `height: f32` (world meters), `height_falloff: f32`, `start_distance: f32`, `max_opacity: f32`, `cutoff_distance: f32` (0 for no end); one per scene, the lowest entity id of several ("Sky, atmosphere and fog") |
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

Each frame first calls `Device::begin_frame`, which waits until the frame two back has finished on the GPU (`luna_rhi::FRAMES_IN_FLIGHT`), offscreen or into a window, so the CPU never runs further ahead than that.

1. **upload**: write dirty instances, view and lights with `write_buffer`.
2. **clear**: zero counters and indirect args (compute).
3. **cluster cull** (compute; built as GPU instance culling, then BVH traversal down to the clusters of reached groups, see Implementation). It keeps a cluster when:
   - the LOD cut holds (`project(parent_error) > τ && project(self_error) ≤ τ`, with errors projected from the cluster's group LOD spheres, scaled by the instance's `max_scale`); and
   - its cull sphere intersects the frustum; and
   - its normal cone does not face away from the eye (back-face culling, see Implementation).

   Kept clusters are appended to `visible_clusters`; the triangle count goes into `draw_args.vertex_count` with `atomicAdd(3 * n)`; the expansion goes into `dispatch_args`. The cull also sends each kept cluster down the path of its instance's material: opaque, cutout or blended (see Implementation, "Per-frame lists").
4. **expand** (compute, indirect dispatch, one workgroup per visible cluster): write the cluster's triangle ids into `visible_triangles`.
5. **raster** (render, `drawIndirect`): vertex pulling from pools via `visible_triangles[vertex_index / 3]`, flat id output, reverse-Z depth test `Greater`, back faces culled, clear vis to `0xFFFFFFFF` and depth to 0. Two draws: the opaque triangles through a fragment stage that writes the id and nothing else, the cutouts through one that samples the material's alpha and discards.
6. **material resolve** (compute, per pixel):
   - decode `vis` into the triangle, fetch its 3 vertices, transform them, and compute barycentrics from the pixel ray;
   - interpolate the normal and uv;
   - write the G-buffer: `albedo_metal: Rgba8Unorm`, `normal_rough: Rgba16Float` (world normal xyz + roughness), `emissive: Rgba16Float`.
7. **lighting** (compute, per pixel): GGX/Lambert for the directional, point and spot lights ("Lights"), plus indirect light ("Indirect light") and fog ("Sky, atmosphere and fog") → `hdr: Rgba16Float`. Background pixels get the sky seen through the fog, with alpha 0 where every drawn pixel has 1.
   Clusters the forward pass blends are never in the raster pass's triangle list; they are
   drawn after the lighting pass (see Transparency).
8. **tonemap** (render, fullscreen triangle): tonemap of `hdr` into the output target, which is the surface frame or an offscreen `Rgba8Unorm` target for headless runs and tests. With a debug view it instead shows data (see "Debug views").

Phase 2 adds **two-pass HZB occlusion culling** to steps 3–5 (built; see Implementation):

- Pass 1 tests clusters against the previous frame's HZB using the previous transforms. The rejected clusters become candidates.
- Raster pass 1 draws the kept clusters.
- An HZB is then built from the new depth.
- Pass 2 re-tests the candidates against it, and raster pass 2 draws them with `LoadOp::Load`.
- Finally the HZB is rebuilt for the next frame.

The effect families described below add passes around these eight. A frame with every family on records, in order: `decals` after the material resolve and the dynamic meshes ("Decals"), `velocity` and `dynamic_motion` after it; the sun's cull chain (`shadow_clear`, `shadow_instance_cull`, `shadow_bvh_args_*` and `shadow_bvh_*`, `shadow_cluster_cull`, `shadow_finalize_args`, `shadow_expand`), the cascade passes; in the frame's first view, for each shadow atlas tile it draws, the tile's cull chain (`tile_clear`, `tile_instance_cull`, `tile_bvh_args_*` and `tile_bvh_*`, `tile_cluster_cull`, `tile_finalize_args`, `tile_expand`) and the tile (`shadow_tile_*`); `sky_prefilter`; `ao`, `ao_blur`; `lighting`; `ssr`, `ssr_resolve`, `ssr_add`; `transparent_clear`, `transparent_gather`, `transparent_count`, `transparent_sum`, `transparent_place`, `transparent_scatter`, `transparent_sort`, `behind_copy` and `forward`; the strands and `strand_motion`; `exposure_measure`, `exposure_adapt`; `dof`; `motion_blur`; `taa`; the bloom chain; `tonemap`; `fxaa`; `overlay_depth`, the debug overlay and the `overlay` slot; `upscale`; then the UI and `present`. With a dynamic mesh whose material blends or adds, `transparent_split` follows `transparent_sort` ("Dynamic meshes"). Each exists only in a frame that asks for it; `sky_prefilter` only in a frame whose sky is not the one the kept texture holds. Every pass up to `taa` works at the frame's size, the target's times `render_scale`. A `taa` that resolves a smaller frame writes at the target's size, and the bloom chain, the tonemap, the debug overlay and the `overlay` slot then work at the target's size with no `upscale` after them unless the frame is sharpened; in every other frame they work at the frame's size and `upscale` is where it becomes the target's ("Render scale" and "The temporal scale-up" under "Post-process effects"). The UI and `present` work at the target's size always.

### Debug views

`RenderSettings::debug_view` is a `DebugView` as its number. A debug view shows data, not a look: the frame records no depth of field, motion blur, temporal resolve, FXAA, bloom or exposure measurement, the projection is not jittered, the tonemap applies no grading, nothing is sharpened, and a frame drawn below the target's size is scaled up by the nearest texel instead of the cubic, so no pixel holds a value between two that stands for neither.

| View | Shows |
|---|---|
| 0 `lit` | the frame |
| 1 `albedo`, 2 `normal` | the G-buffer |
| 3 `clusters`, 4 `lod` | one colour per cluster, one per LOD DAG depth (dynamic meshes show their albedo) |
| 5 `velocity` | the motion vectors: grey is still, red is motion to the right, green upward ("Motion vectors") |
| 6 `reflections` | what each surface reflects on its own: the environment before occlusion, with what screen-space reflections put in its place; black on the sky ("Reflections") |
| 7 `cascades` | red is the cascade index plus one over four, so the nearest cascade is a quarter red and the fourth full red; green the share of the fade into the next cascade ("Directional shadows") |
| 8 `depth` | the fourth root of the reverse-Z depth (the near plane over the distance): white at the near plane, a mid grey a meter away, still grey at a hundred meters, black where nothing was drawn |
| 9 `sky` | the prefiltered sky: its finest mip on the left half of the frame; on the right the irradiance the lighting reads from its coarsest mip, by the same lookup, around each direction as a normal ("Sky, atmosphere and fog") |
| 10 `fog` | with fog on, the fog's own radiance along each pixel's ray, before it is mixed into the colour: to the nearest see-through surface or strand where one covers the pixel (the forward pass and the strands write theirs), to the opaque surface or out into the sky elsewhere ("Sky, atmosphere and fog") |
| 11 `light complexity` | two counts, each out of 32: red is how many lights the pixel's loop walks, green how many of them reach it, so red without green is a light walked for nothing ("Lights") |

The cascade, depth, fog and light complexity views are written by the *lighting* pass, not the tonemap: each needs the depth buffer, or the world position rebuilt from it, and the tonemap binds no depth. Cascades, depth and light complexity are data, so the tonemap shows them as written instead of tone mapping them.

## Backends and testing

- Native default backend: Vulkan when the `vulkan` feature is built and a device exists, otherwise wgpu. On the web: wgpu (WebGPU). `RendererConfig` can force one.
- All shaders are WGSL validated by naga in unit tests (CPU-only).
- Every derivative (`dpdx`, `dpdy`, or a call to a function that takes one) is taken at the top of its function, before any branch or loop, and a unit test walks every pass shader's naga module to hold that. WGSL allows a derivative only in uniform control flow, and browsers reject a module that takes one under a branch on a per-pixel value (a material read through a triangle's id, a flat input), so on the web its pipelines are invalid and the frame draws nothing, while naga does not check fragment stages and the native backends run the same source.
- GPU tests render small scenes offscreen and read pixels back on wgpu, wgpu with binding arrays and, only when the tests are built with `--features vulkan`, the Vulkan backend (a plain `cargo test` runs the two wgpu paths alone):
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
| `render.stats` decal field | read_only | `decals` the last frame's decal pass drew |
| `render.stats` extraction fields | read_only | `uploaded_bytes` the last frame wrote to GPU buffers and textures, `graph_build_us` it spent building and compiling its render graph, `views` it rendered |
| `render.stats` effect fields | read_only | the main view's `post_fx` settings, `post_fx_volumes`, `bloom_passes`, `motion_vector_passes`; `shadow_passes`, `shadow_maps`, `history_images`; `shadow_tiles`, `shadow_tile_passes`, `shadow_casters_left_out`; `shadow_visible_clusters`, `shadow_visible_triangles`, `shadow_dropped_clusters`, `shadow_dropped_triangles`; `light_entries`, `light_entries_flat`, `light_entries_tiles`, `light_occupied`, `light_overflow`, `light_grid_writes`; `dropped_transparent_triangles`; `probes`, `probes_captured`, `probes_left_out`, `probe_overflow`, `probe_faces_drawn`; each is described in the section of its family |
| `render.stats` texture fields | read_only | `textures`, `texture_bytes`, `texture_budget_bytes`, `texture_pinned`, `texture_uploads`, `texture_reloads`, `texture_uploads_deferred`, `texture_evicted`, `texture_evicted_idle`, `texture_evicted_budget`, `texture_over_budget` (`docs/design/resources.md`) |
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

- **Configuration.** `RendererModule::new(RendererConfig { target, backend, max_visible_clusters, max_visible_triangles, bindless })`. `Target::Offscreen { width, height }` or `Target::Window`; `Backend::Auto | WebGpu | WebGpuExtended | Vulkan | Null | NullExtended` (`WebGpuExtended`: wgpu with binding arrays where the native adapter has them; `NullExtended`: the null backend reporting binding arrays, so the bindless path is recorded and validated without a GPU). `bindless` (default true) takes the bindless path when the device supports it. The crate feature `vulkan` enables `luna-rhi/vulkan`. `Auto` tries Vulkan (with the feature), then wgpu, then falls back to the null backend with a warning, so headless runs without a GPU still record and validate frames. `Vulkan` without the feature uses wgpu.
- **Window.** With `Target::Window` the renderer presents to the platform's window: the window of the `PlatformHost` the runner attaches, read with `luna_platform_module::main_window(registry)` (the renderer depends on `luna-platform-module`'s `contract` feature for it). Frames are skipped while it is missing or the window has zero size. Native windows (U12b): each `luna-platform-module::NativeWindow` entity with a `present` texture whose OS window is open (`Services::native_window`) gets its own surface, and a `present_native` pass after the UI target passes copies that texture into it; all surfaces are presented after the frame. On wasm32 the device is created asynchronously and the first frames are skipped until it exists. A browser can leave the WebGPU adapter request pending forever: after 10 s without a device the renderer logs `no GPU device after 10 s: ...` once and `render.stats` reports it as `error` (with `backend: null`); frames stay skipped, the rest of the App keeps running, and a device that still arrives later is taken. Natively the adapter request does not wait (wgpu answers it synchronously, Vulkan has no asynchronous step), so there is no timeout there.
- **Module cache (R11-24).** `Renderer` (the `luna_rhi::Device`, the transient pool, the pipelines, every GPU buffer and what was uploaded from the Registry) is the module's cache: `RendererModule` owns it behind a `RendererHandle` (`Arc<Mutex<Option<Renderer>>>`, `with(|r| ..)`) that its render system and capabilities capture, so a frame takes no Registry lookup and takes nothing out of the Registry. Disabling the module drops it, which releases every GPU object; enabling builds an empty cache that the first frame fills from the Registry with one full pass over `Mesh`, `Texture` and `Material` entities and every instance (tested: after disable/enable the mesh and the instance are uploaded again and the LOD threshold set before is kept). While enabled, `luna_renderer::renderer_handle(registry)` finds the handle from the Registry (a `luna_app::ModuleCache` keyed by the Registry) for Rust code that reads frames back (tests, `ui.screenshot`; until R11-40 also GPU hair, which recorded on the renderer's device); `RendererModule::handle()` gives it before the module is added. The manifest lists the module's components and blobs as its contract and `check_module` passes. `RenderSettings` is a component on the `luna.renderer` singleton (inserted with defaults when missing) and read every frame, so `ecs.get` shows it and `ecs.set` changes the next frame like the `render.set_*` capabilities do.
- **Pools.** Pool copies of `VgCluster`/`VgGroup`/`VgBvhNode` get global vertex, triangle, group, cluster and node offsets at upload, so shaders need no per-mesh offsets. Two pools are added at upload: `node_bounds` (per node, a mesh-space sphere around the cull spheres of every cluster below it, since node LOD spheres do not bound geometry) and `meshes` (`{ bounds, node_offset, level_count, position_min, position_extent, uv }` per mesh slot; `bounds` encloses every cluster cull sphere, the rest is the mesh's `VgQuantization`). Raster and material resolve decode vertices through their instance's mesh (`vertex_position`, `vertex_uv` in the prelude, on both shader variants). The CPU keeps per mesh slot its entity, its node and cluster counts, its tree height and its range in each pool, and the tallest tree of all meshes.
- **Meshes as entities (R11-24).** The renderer follows the change logs of `Mesh` and the `mesh` blob (`src/assets.rs`). A logged entity frees its mesh slot and its pool ranges (first-fit free lists that merge neighbours; a free range at a pool's end shortens it), then, if it still holds `Mesh` and a valid blob, takes a free mesh slot and free ranges and writes only its own bytes with `write_buffer`. A pool whose buffer is too small grows to the next power of two by a `CopyBufferToBuffer` on the GPU (pool buffers carry `COPY_SRC`), so growing uploads nothing old. A blob that is not LVGM is logged as a warning and not drawn. When meshes come or go every instance is resolved again (marked shortcut), so instances of a despawned mesh stop drawing and instances spawned before their mesh start. `render.stats` reports `meshes`, `uploaded_meshes` and `uploaded_mesh_bytes` of the frame, and `mesh_pool_bytes` up to the last mesh in use (tested: a second sphere uploads exactly the first one's bytes and the pools hold twice them; after a mesh is despawned, its instance is no longer drawn and a mesh of the same size takes its place without growing the pools; an instance of a `Mesh` without a blob draws once the blob is set; on the GPU, the lit sphere re-added after a larger mesh grew the pools and a small mesh took the start of its freed ranges, so it lands at new offsets in grown pools, draws the same image, 0 pixels differing on wgpu, wgpu with binding arrays and Vulkan). Unchanged frames read empty logs and upload nothing.
- **Extraction by change (R11-33).** What a frame uploads follows what changed in the Registry; `render.stats` reports the frame's `uploaded_bytes`, counted by the device (`luna_rhi::Device::uploaded_bytes`, every `write_buffer` and `write_texture`). Cameras and lights follow one set of change-log cursors on `Camera`, `DirectionalLight`, `PointLight`, `SpotLight`, `GlobalTransform`, `RenderTransform` and `InheritedVisibility` (`src/views.rs`): only logged entities are looked at, so a frame where 1000 instances move looks at those 1000 and finds no light among them. Lights live in a dense persistent buffer, one 48-byte entry per light, written only where an entry changed (a removed light's place takes the last one, writing two entries; the sun, when there is one, stays at index 0). Each view's uniform is computed every frame from the cached camera and written only when it differs from what the buffer holds; after a camera moves it is written twice (the second frame catches the previous clip-from-world up). Materials: each material entity owns a range of the materials buffer (itself, then its slot materials; index 0 is the default material) taken from a first-fit allocator; a changed material, or one listing a changed material as a slot, is evaluated again and only entries that differ are written. A material whose slot count changes moves, and every instance is resolved again; a change of the textures evaluates every material (marked shortcut) but still uploads only entries that differ. On the bindless path a pass's slot table is written only when it differs from what that table held last frame. So a steady frame uploads 0 bytes (tested on the null backend: 10 000 static instances, 100 point lights and a sun; moving one light uploads that light's entry and the view's light grid, which is rebuilt ("Lights"), and not the other lights; editing one material uploads its 64-byte row; moving the camera uploads its view uniform and its light grid; lights come and go and a hidden point or directional light is not counted).
- **Several cameras (R11-33).** Every active camera renders: the first active camera (in entity order) without a `target` is the main camera and draws to the output as before; a camera whose `target` names a `GpuTexture` entity of format `RGBA8` with usage `RENDER_TARGET` renders a view of its own into that texture every frame, sized to the texture, with its own view uniform, cull counters, indirect arguments and HZB (occlusion culling against its own previous frame). Its transient lists (visible clusters and triangles at the configured budgets, queues, G-buffer at its size) are its own too, since the graph pool does not alias transients, so each target view costs another set of them. Offscreen UI roots and the material render-target copies (U3b) run once per frame before every view, so all views sample them; target views then run before the main view in the frame's graph, with the scene passes only (culling, raster, material resolve, lighting, tonemap): no debug overlay, strands, dynamic meshes, UI or slot passes. The texture is imported through the frame's GPU data imports, so a slot pass or a UI batch sampling it in the same frame reads the finished view; it rests in shader-read state afterwards. A camera whose target is missing or does not fit renders nothing; a despawned camera frees its view. On the bindless path each view's uniform buffer has its own group 1, made on first use and dropped after a frame that did not render the view. `render.stats` reports `views`; cull counters (`visible_*`) are the main view's. Tested on the null backend (a second camera adds a second set of scene passes, steady frames upload nothing, unfitting targets add no view) and on the GPU (wgpu, wgpu with binding arrays, Vulkan; RTX 5090 with synchronization validation): with the main camera turned away, a second camera where it stood renders into a 96² texture that an `overlay` slot pass shows, and the frame matches the main camera's own image of the scene within 2 levels in every pixel.
- **Textures and materials as entities (R11-24).** `Texture` entities with valid texels get a texture index (freed indices are reused) in the first frame that draws a material naming them; on the bindless path each is its own mipmapped texture at that index of the material array (`Bindless::set_material_texture`; a freed index keeps its texture until reused, and reusing waits for the device to go idle first, since frames in flight may still sample it), on the portable path each is a layer of one array texture: an upload into a layer the array has writes that layer alone, an index past its last layer builds the array again larger, and it is built again smaller, the indices compacted and the material rows written again, once half its layers have stayed free for the resource policy's idle time (`docs/design/resources.md` §4). Materials follow the logs of `Material` and the `slots` blob, each entity in a range of its own since R11-33 ("Extraction by change"). An instance's material index is its entity's place there; when those places move, every instance is resolved again. `render.stats` reports `materials` and `textures`. A texture is kept on the GPU while frames draw it: an instance inside the frustum of a view of the frame, hidden or not, has a material that names it. Once none does, it is freed after the resource policy's idle time, or sooner under its VRAM budget (the one drawn longest ago first), though its material is alive, and its material rows name no texture, so its surfaces show the material's own factors. The frame that draws it again uploads it again from its blob, 16 MiB of returning textures a frame (`docs/design/resources.md` §4).
- **Instances (GPU-driven).** The instance buffer is persistent: one slot per visible entity with `GlobalTransform` + `MeshInstance` (`src/instances.rs`), `Instance { world_from_local, normal_from_local, prev_world_from_local, material, max_scale, mesh }`. Each frame the CPU reads the luna-ecs change logs of `GlobalTransform`, `RenderTransform`, `InheritedVisibility` and `MeshInstance` (`Registry::track_changes` / `read_changes`: entities whose component was inserted, written, removed or despawned since the last read), looks only those entities up and writes only their slots, merged into contiguous ranges (the whole buffer when it grows); an entity that lost its pose or `MeshInstance`, or became hidden, frees its slot, written as `mesh = u32::MAX`. CPU work per frame follows the changed instances, not all of them: `render.stats` reports `scanned_instances` (tested: 0 for an unchanged frame and 2 after one move and one despawn, with 10 or 2000 instances). The first frame, a change of the material count, and a log that dropped entries before they were read (it keeps at least four per live entity) fall back to looking at every instance once. A changed instance gets `prev_world_from_local` = its last uploaded transform and is written once more the next frame with prev = current. A change of the material count re-sends every instance (material indices are clamped on the CPU). The CPU neither culls instances nor iterates clusters: node and cluster queue capacities come from per-mesh instance counts. `render.stats` reports `uploaded_instances` and `commands` (the frame's recorded command count, independent of the instance count).
- **Per-frame lists.** `visible_clusters` entries are `vec4<u32>` `(instance, global cluster, first triangle slot, kept triangle count)` instead of `vec2`, so expand needs no second counter. Triangle slots are reserved with one `atomicAdd`; a reservation past the budget fails, and every later one too, so kept triangles stay contiguous. Cluster overflow and triangle overflow are counted separately.
- **A cluster's path is settled when it is culled.** Which path a surface takes — deferred, cutout or blended — is a fact about its instance's material, so `cluster_cull` reads the material row of every cluster that passed its tests (`draw` in the `CULL` part; the materials are the stage's seventh storage buffer of the eight a stage may declare, counted by a unit test) and routes it. An **opaque** cluster takes a slot of `visible_clusters` from 0 up and a range at the front of `visible_triangles`. A **cutout** (blend `cutout`) takes a slot the same way and a range from the end of `visible_triangles` down. The two ranges share `max_visible_triangles`: one counter is the gate — a reservation past the budget fails and so does every later one — and each range has a counter of its own for the place, so each is contiguous from its own end and the two never meet. A **blended** cluster (blend `blend` or `add`: `blended` in the shader prelude, which the cull alone calls) takes no slot among those and reserves no triangle: it is written after the `max_visible_clusters` slots, in room for 262 144 more entries, and that tail is the list the transparent gather reads. That is as many clusters as a view blends triangles, and a cluster holds at least one, so the list is never what runs out first; a view with more blended clusters in sight drops the rest and counts them as dropped clusters. So a blended triangle is in neither the visibility buffer nor any shadow pass, which draw the two ranges. `raster` has a pipeline for each range over one set of bindings: `raster_vs` / `raster_fs` for the opaque range, whose fragment stage returns the id and reads nothing — no `discard`, so the depth test runs before it — and `cutout_vs` / `cutout_fs` for the cutouts, which carries the texture coordinate, reads the material and discards below the cutoff. `finalize_args` writes a draw record for each range of each cull pass (the cutouts' at bytes 144 and 160 of the args buffer, their counts at 120 and 124) and the gather's dispatch (byte 128), a grid of at least one workgroup per listed cluster. `render.stats` reports `blended_clusters`; `visible_clusters` includes them, and `visible_triangles` is the two ranges, which is what the visibility pass draws. The sun's cull chain routes the same way into lists of its own, which the cascades draw, and so does each shadow atlas tile's chain, except that its view block lists no blended cluster (`extra.z`), so its lists have no room for them ("Directional shadows"). Dynamic meshes and strands have passes of their own and are not routed.
- **Back-face culling.** On by default; `RenderSettings::backface_culling` and `render.backface_culling.set { enabled }` switch it. `cluster_cull` drops a cluster in the LOD cut and the frustum whose normal cone (`VgCluster::cone`) faces away from the eye, before the occlusion test, and counts it in `backfacing_clusters`. The test runs in mesh space with the eye moved there by the inverse instance transform (`transpose(normal_from_local)`): facing is invariant under any invertible affine map, so rotated, non-uniformly scaled and mirrored instances need no special case. The raster pipeline culls back faces (`CullMode::Back`, front faces counter-clockwise); for an instance whose transform has a negative determinant the vertex shader swaps corners 1 and 2, which restores the winding. Closed opaque meshes draw the same image either way, and a closed see-through one is one layer with it and two without ("Transparency") (tested: three spheres, one mirrored and squashed, 512 px at 0.25 px: 111 instead of 159 clusters and 12 994 instead of 18 772 triangles, 0 pixels differ, on every backend).
- **Material slots.** A cluster's `material` slot picks among its instance's materials: slot `s` of an instance whose material is at index `m` draws index `m + s`, or `m` when that index does not exist (the view uniform carries the material count). Slot `s` is the `s`-th entity of the material's `slots` blob; a slot past that list draws whichever material the renderer placed next.
- **Passes.** `upload` is host `write_buffer` before the graph is built (not a pass). `clear` is a transfer `ClearBuffer` of the 32 counter words. `instance_cull` (one thread per instance slot; a direct dispatch sized from the slot count, the only CPU-sized dispatch) tests each instance's mesh bounds against the frustum and seeds the node queue with its `level_count` BVH roots. Then the BVH traversal (below) and `cluster_cull` (indirect). A one-thread `finalize_args` pass after the cull writes `draw_args` (offset 0) and the expand dispatch (offset 16, a 2D grid when there are more than 65535 visible clusters) into one 112-byte args buffer. Then `expand`, `raster` (`CullMode::Back`, or `None` with back-face culling off; `DrawIndirectCount` with the GPU-written count at byte 112 / 116 of the args buffer, 176 bytes with the cutouts' draw records and the gather's dispatch, where `draw_indirect_count` exists), `material_resolve` (ray/triangle barycentrics for normals and UVs, analytic UV derivatives from the neighbouring pixels' rays, material textures sampled with `textureSampleGrad`), `lighting`, `tonemap`. With `Target::Window` a `present` pass copies the offscreen output to the surface (manual sRGB encode when the surface format is not sRGB).
- **Output.** Every frame is tonemapped into a persistent `Rgba8UnormSrgb` texture (not `Rgba8Unorm`), which `render.screenshot` and `Renderer::read_frame` read back. Shading units are not physical yet: radiance is `color * illuminance` (directional) or `color * intensity / d²` with a smooth range window (point and spot, the spot times its cone); the ambient term is "Indirect light" and the sky is "Sky, atmosphere and fog".
- **Projection.** `Camera::fov_y` is the vertical field of view up to a 16:9 view; wider views keep the horizontal field of view 16:9 has (and see less vertically). Pixels are square at every aspect (`lod::perspective`; tested: equal view-space offsets across and up cover equal pixels at 1280 x 577, 600 x 800, 3000 x 400 and square views, and 1280 x 577 has the horizontal extent of 1280 x 720). Added after Chrome screenshots of the demo looked stretched sideways: the headless page is 1280 x 577 (2.2:1), where a fixed vertical field of view of 57° means 101° across, and perspective stretches balls off center by up to 1.6 at the sides. Canvas, surface and camera agreed (see `platform.md`); a ball straight ahead was round.
- **LOD.** `LodProjection` is the CPU form of the shader's test, written as `error * max_scale * proj_scale <= threshold * max(dist - r * max_scale, near)` (no division, so `parent_error = f32::MAX` is always perceptible). Tests pass it to `luna_vgeo::select_cut`.
- **Agent capabilities.** `render.stats` reports as `error` the last frame's error, logged once: what a device call returned, else the device's own error (`Backend::device_error`), which on the web is the first WebGPU validation error the browser raised and stays, so a page whose pipelines the browser rejected keeps reporting why (`an_error_the_device_reports_on_its_own_is_the_render_stats_error_and_stays`, natively on wgpu without error scopes; the browser smoke fails on it). `render.stats` never waits for the GPU: each frame starts an asynchronous readback of the cull counters (`read_buffer_async`, at most three in flight) and takes the ones that arrived, so `visible_*` and the other cull counts are those of a recent frame, null until the first read arrives and on the null backend; this works in the browser too. `Renderer::counters()` stays the blocking read of the last frame, for tests. `render.frame.describe` rebuilds and compiles the last frame's graph without running it (no `present` pass). `render.screenshot` takes an optional `path` (default `luna-screenshot.png` in the temp directory). `render.mesh_sphere.create { subdivisions }` uses the native builder and fails on wasm32.
- **BVH traversal.** Per cull pass, `bvh_args_0`, `bvh_0`, …, `bvh_{D-1}`, `bvh_args_D` with `D` the tallest tree height: each one-thread `bvh_args_*` pass turns the counters into the next level's node range in a transient `node_queue` of `(instance, node)` and its indirect dispatch (offset 80), and sizes the cluster cull (offset 32) over the clusters queued so far. A `bvh_*` thread drops its node when `project(max_parent_error)` at the node's LOD sphere (radius widened by `1.0001 r + 1e-6`, the nesting slack the builder allows) is ≤ τ, or when its `node_bounds` sphere is outside the frustum or hidden; otherwise it appends its children to the node queue, or for a leaf its group's clusters to a transient `cluster_work` list `(instance, cluster)`. `cluster_cull` then runs the exact per-cluster test, so the cut equals `select_cut`. Capacities: forward node entries ≤ the nodes of all instances `N`, candidate entries from index `N` ≤ `N`; cluster work ≤ 2 × the clusters of all instances. `tested_clusters` counts clusters queued from leaves.
- **Occlusion culling (phase 2).** On by default; `RenderSettings::occlusion` and `render.occlusion.set { enabled }` switch it. One persistent `hzb` texture (R32Float, mip 0 is `ceil(w/2) x ceil(h/2)`, mips down to 1 x 1; texel `(x, y)` of mip `m` holds the farthest reverse-Z depth, the minimum, of pixels `[x, x+1] * 2^(m+1)` by `[y, y+1] * 2^(m+1)`) is imported every frame and serves as both the previous and the current HZB. Instances, BVH nodes and clusters are each tested at their level:
  - Pass 1 (`instance_cull`, `bvh_*`, `cluster_cull`) tests against the HZB, which still holds the last frame's depth, with the last frame's `clip_from_world` and the instance's `prev_world_from_local`. Hidden instances go to an `instance_candidates` list, hidden nodes to the node queue's candidate region (from `N`), hidden clusters are appended to `cluster_work` after the pass-1 range. `finalize_args`, `expand`, `raster` draw the rest.
  - `hzb_0..n` rebuild the HZB from the pass-1 depth: one compute pass per mip, mip 0 from `depth`, mip `i` from mip `i-1` (manual 2 x 2 `textureLoad`s and `min`, clamped at odd edges; per-mip `subresource` accesses).
  - Pass 2 tests the candidates against it with current transforms: `instance_args_2` + `instance_cull_2` (indirect) seed the roots of instances now visible into the candidate region, `bvh_2_*` traverse from the candidate region, `cluster_cull_2` covers the work queued after pass 1's range. Still hidden → counted in `occluded_instances` / `occluded_nodes` / `occluded_clusters`. `finalize_args_2` and `expand_2` cover only the new visible clusters, and `raster_2` draws them (`first_vertex` = 3 x pass-1 triangles) with `LoadOp::Load` on `vis` and `depth`.
  - `next_hzb_0..n` rebuild the HZB from the final depth for the next frame.
  - The occlusion test projects the 8 corners of the bounding sphere's world box: any corner behind the near plane, or a rectangle entirely off screen, means visible. Otherwise it picks the finest mip where the pixel rectangle spans at most 2 x 2 texels and calls the sphere hidden when its nearest depth is smaller than the minimum of those 4 texels.
  - The first frame, a resize (new HZB), a change of the active camera entity (camera cut) and a frame after occlusion was off have no previous depth: pass 1 then draws everything and pass 2 gets no candidates. Pass 1 is only a prediction; pass 2 tests against depth actually drawn this frame, so the image equals the one without occlusion culling.
- **Bindless path.** On devices with binding arrays every pass binds the global arrays as group 0 and its slot table as group 1; shaders are the bindless variants derived from the portable WGSL. Vulkan keeps one group 0 for every frame, wgpu-extended builds one per pass (its usage validation spans whole groups). Details: `docs/design/bindless.md`.
- **Tests.** Naga validation of every shader in both variants (CPU), the null-backend module tests (capability check, stats, `describe_frame` pass order with and without occlusion, the same command count for 1 and 1000 instances with nothing uploaded for an unchanged frame, only moved/removed instances uploaded, disable/enable keeping Registry data), and GPU tests on wgpu, wgpu with binding arrays and, with `--features vulkan`, Vulkan (Vulkan validation errors fail them): a lit sphere's center against the same sphere lit from behind and the corner against a sky-only frame; the GPU cluster count equals `select_cut` minus the clusters that `VgCluster::faces_away_from` the eye in mesh space, and `backfacing_clusters` equals the clusters it removed, for a rotated, scaled instance at five distances and two thresholds (512 px, `cube_sphere(64)`; at distance 1.4 and 1 px: 59 of a cut of 120); back-face culling leaves the image of mirrored and squashed spheres unchanged; each cluster draws the material its slot picks; a quantized sphere covers its analytic silhouette within 2 pixels; far fewer triangles than near; a coarser threshold draws fewer triangles; debug views change the image; a despawned instance is no longer drawn; behind a wall covering the view, 100 balls stop being drawn after one warm-up frame (`cube_sphere(32)` balls, 256 px: 113 → 1 visible clusters, 10 600 → 48 triangles, all 100 balls culled as instances); a dense sphere close up hides its own back with back-face culling off (`cube_sphere(64)`, 512 px: 140 → 118 clusters, 22 occluded clusters) with an identical image; over 10 frames of a moving camera and a moving ball the image with occlusion culling equals the one without (no channel differs by more than 2); BVH traversal tests 1 of 803 clusters of a `cube_sphere(64)` at distance 40 (299 at 1.4), where the flat cull tested all 803. Bindless: the lit sphere is pixel-identical to the portable path on the same device (Vulkan B580 and wgpu-extended: 0 of 9216 pixels differ); each pass binds group 0 once, one global group on Vulkan (36 passes, 1 group); a 4 x 4 checker sphere shows both checker colors at the pixels where cells (1, 2) and (2, 2) project, on the portable fallback (wgpu, Vulkan with `bindless: false`) and the bindless path (wgpu-extended, Vulkan); 1 and 100 instances record the same command count on every path. The oracle test turns occlusion off, since `select_cut` knows nothing of it. The GPU tests run on real GPUs (an Intel Arc B580 and an NVIDIA card), not on lavapipe: in one command buffer lavapipe lets a plain `vkCmdDrawIndirect` reuse the count buffer of an earlier `vkCmdDrawIndirectCount`, so the transparent draws after the counted opaque draws come out empty there. Quantized vertices against the float vertices of LVGM version 1, same scenes at 256 px: at a 0.02 px threshold (source resolution) at most 1 of 65 536 pixels differs by more than 8 levels; at 1 px the DAG itself differs (it is built from the quantized positions), so silhouette and checker-edge pixels move by up to one pixel. A scene without mesh instances renders only sky on every backend and path: storage buffers are at least 256 bytes, so an empty pool still holds one element of the array its shader declares, which WebGPU requires of every binding (checked on the CPU for every storage binding of every shader). GPU tests run one at a time behind a lock: devices created and dropped on parallel threads crash the Vulkan loader inside wgpu's object naming.

## Strands

`crates/luna-renderer/src/strands.rs` (added with the ticket "Hair state and strand rendering"). Strands, such as GPU simulated hair, drawn as camera-facing ribbons straight from GPU buffers on the renderer's device, without reading anything back. Strand sets are Registry data since R11-34.

- **API.** A `StrandSet { positions, segments, world_from_local, color, width }` entity draws every frame until it changes or is despawned: `positions` and `segments` name `GpuBuffer` entities with `STORAGE` usage (`positions` packed little-endian `f32` x, y, z per vertex in local space, `segments` one `u32` per segment, the first of the two consecutive vertices it joins; the segment count is its size / 4), `world_from_local` is a column-major matrix, `color` linear RGB, `width` meters. A set whose buffers are not (yet) there is skipped. `luna.physics_hair` names per groom its render positions buffer, which its `simulate` passes write, and a segments buffer with a `data` blob (since R11-40; before, `Renderer::share_buffer` shared a buffer the hair made on the renderer's device under an entity).
- **Pass.** One render pass `strands` after `lighting`, before `tonemap`: it draws into `hdr` (which gained `RENDER_TARGET`) with the scene `depth` as its depth attachment, tested `GreaterEqual` and written, so tonemapping, debug views and the overlay see strands like the scene. Each strand set is one `Draw` of 6 vertices per segment with `first_instance` = its item; the vertex shader pulls both ends of its segment, transforms them by the item's matrix and offsets the corner sideways by half the width along `cross(tangent, to_eye)`, never less than 1.5 pixels wide. The fragment shader lights with Kajiya-Kay per light (diffuse `sin(t, l)` times albedo / π, specular `sin(t, h)^80` times 0.08) plus the albedo times `indirect` around the direction to the eye across the strand, the indirect light every lit surface takes ("Indirect light"), with the prefiltered sky bound after the strand buffers; a point or spot light arrives by the rule every pass shares (`local_light`, see "Lights"), so a spot lights a strand only inside its cone. The sun's term is darkened by the cascades and a local light's by its atlas tiles, looked up as for a surface whose normal is the light direction across the strand (`light_visibility`, `local_visibility`); the four cascade maps and the atlas are bound after the sky on every variant. `GpuBuffer` entities come in and leave in the shader-read state they rest in, imported once per frame with the slot passes' imports, so the graph puts the barriers after `simulate` passes that wrote them. Same WGSL for the bindless variant (`strand_positions: array<f32>` and the item array add global arrays); each draw binds its own buffers (one `binder.bind` per draw).
- **Shadows cast.** Every strand set draws depth-only into each cascade and every atlas tile that is redrawn, after the cluster casters in the same pass ("Directional shadows", "Local light shadows"): the same 6 vertices per segment, the ribbon turned across the direction to the light (the sun's direction, or the tile's light position) at its own width with no pixel minimum. The maps are redrawn when the strand sets drawn change, when a slot pass binds a strand's positions buffer (a simulation writes it), or when a strand's `GpuBuffer` or its data changes; strands that stay still redraw nothing.
- **Motion.** A set's positions buffer is two buffers that take turns, so nothing is copied: the renderer hands the render slots the positions entity of every strand set, and in a frame a slot pass writes it (binds it writable and dispatches work; a pass with a zero group count writes nothing) the slot passes bind the second buffer, which still holds the frame before last's positions, while the first keeps the frame before's. A pass writing strand positions therefore writes all of them and reads none, as `luna.physics_hair`'s render-position kernel does. A frame no pass writes them swaps nothing, and the frame before's positions are this frame's. The renderer keeps each set's transform of the frame before; a set drawn the frame before from the same positions entity of the same size and with as many segments moves from there, any other (its first frame, other positions, another segment count) takes this frame's positions and transform for the frame before's, so only the camera's motion is written for it. One render pass `strand_motion`, right after `strands` and only in a frame with motion vectors, draws the ribbons again into the `velocity` target with the scene depth read-only, tested `GreaterEqual` (the position is `@invariant`, so the same fragments pass as in `strands`), and writes this frame's clip position less the frame before's through the previous view, without the frames' jitter, over what `velocity` wrote there (the surface behind the strand, drawn before it). A corner's place the frame before is where it is now moved as the strand point it stands beside moved, by the previous positions and transform. Positions written only from the CPU (a data blob) move with their transform alone.
- **Cost (R5.3).** No strand sets: no pass, no pipeline (made on the first frame with strands), nothing uploaded. With sets, CPU work and commands follow the number of strand sets, never their strand or segment count: per set one 144-byte item (matrix, color, width, the matrix of the frame before) is uploaded per frame. A positions buffer a pass writes takes a second buffer of its size.
- **Tests.** Naga validation of both variants. Null backend: the pass sits between `lighting` and `tonemap`, and `strand_motion` right after it only with motion vectors on; the shadow maps are redrawn on the frame a set appears, its buffer is written by a slot pass or its data changes, and not while it stays; 10 and 100 000 segments from `GpuBuffer` entities record the same commands, `strand_segments` reports them, and despawning the set returns to the plain command count; a set naming an entity without a `GpuBuffer` draws once it has one and stops when it is removed. GPU (96 px; wgpu, wgpu with binding arrays, Vulkan; B580 and lavapipe; no validation errors): a vertical 0.3 m strand from `GpuBuffer` entities 1.5 m from the eye is brown at the view center over the lit sphere and leaves the sphere 8 pixels to the side unchanged; behind the sphere it is hidden at the center and shows above it; a strand over a floor shadows it under the sun, a spot and a point light (more than 60 pixels darker than with shadows off); a strand behind a wall from the sun reads darker than one beside it; in the velocity debug view a strand that comes while the camera slides right moves left (the camera's motion at its depth), a still one reprojects onto itself, one its transform moves right moves right and then stops, and one a `simulate` pass sways left moves left, has no motion in a frame the pass dispatches nothing and none when written in place again; a strand crossing the frame under TAA, moved by its transform or by such a pass, leaves no trail (20 pixels allowed) and keeps at least nine tenths of a still strand's smoothed outline pixels (225 against 101; 1 without its own motion).
- **No transparency.** A strand set has a colour and no material, and every ribbon is drawn whole, writing the scene's depth: nothing of a strand blends, and a strand has no `blend` to read. What would justify it: hair or fur whose tips should thin out to nothing instead of ending in a ribbon's hard edge, or a groom sparse enough that the eye should see through it. It would take coverage per fragment, and the strands' segments ordered against the see-through surfaces the way the clusters' triangles are, with a key per segment, since one strand set spans the whole depth of a head of hair.
- Not done: self-shadowing finer than a shadow map texel (no deep opacity maps), thickness falloff, per-vertex colors or widths, anti-aliasing of thin ribbons, motion of positions written from the CPU. Soft bodies are drawn as dynamic meshes (below).

## Dynamic meshes

`crates/luna-renderer/src/dynamic_meshes.rs` (added with the ticket "Soft body mesh rendering"). Triangle meshes whose vertices change every frame, such as soft bodies, drawn into the same G-buffer as the cluster geometry, so the lighting pass, the strands, the overlay and the debug views treat them like the rest of the scene. They cast shadows and write their own motion (below). A mesh whose material blends or adds is drawn by the forward pass instead, among the see-through triangles of the clusters (below).

- **API.** A `DynamicMesh { material }` entity draws every frame until it changes or is despawned: blob `luna-renderer::dynamic_vertices` holds world-space positions and normals (24 bytes per vertex, little-endian `f32`, as `DynamicVertex { position, normal }` lays them out; normals need not be normalized), blob `luna-renderer::dynamic_indices` three little-endian `u32` per triangle, and `material` a `Material` entity (none, or an entity without `Material`, draws the default material). `set_dynamic_mesh(registry, entity, &vertices, &indices)` writes both blobs; the owner rewrites them every frame (the demo puts the mesh on the soft body's own entity). Materials apply without their textures (no texture coordinates). A mesh whose index count is not a multiple of 3 or with an index past its vertices is not drawn.
- **Pass.** One render pass `dynamic_meshes` right after `material_resolve`, before `lighting`. Its color attachments are the three G-buffer targets (`albedo_metal`, `normal_rough`, `emissive`, which gained `RENDER_TARGET`) and `vis`, all `Load`; the scene `depth` is its depth attachment, tested reverse-Z `GreaterEqual` and written. The fragment shader writes the material's base color, metalness, roughness and emissive, its shading in the emission's alpha (an unlit surface's roughness as 1), as the material resolve writes them ("Three shadings, on either path"), the interpolated normal and the id `0xFFFFFFFE` into `vis` (no visible cluster id reaches it: the cluster budget is clamped to `2^25 - 2`), so the `albedo` and `normal` debug views show dynamic meshes and the `clusters` and `lod` views show their albedo. Both sides are lit: triangles are not culled, and the fragment shader turns the normal to the side of the triangle the eye sees (the sign of the screen-space derivative cross product against the eye direction), independent of winding. The vertex shader pulls positions and normals (`array<f32>`, six per vertex) by index (`array<u32>`) from storage buffers; the draw's `first_instance` carries the material. Every mesh, in entity order, is packed into one vertex and one index buffer per frame (indices rebased onto the packed vertices), uploaded with `write_buffer`; the pass binds once and draws once per mesh. The same WGSL serves the bindless variant (all its arrays are existing global array types).
- **Motion.** The renderer keeps last frame's packed vertices in a second buffer and swaps the two each frame, so nothing is copied. Each draw carries two words in a small storage buffer: its material and the signed offset from its first vertex this frame to the same vertex last frame, or none when the mesh is new or its vertex count changed. One render pass `dynamic_motion`, right after `velocity`, draws every mesh again into the `velocity` target (which gained `RENDER_TARGET`) with the scene depth read-only, tested `GreaterEqual` (the position is `@invariant`, so the same fragments pass as in `dynamic_meshes`), and writes this frame's clip position less last frame's through the previous view, without the frames' jitter, as `velocity` writes for the camera. A mesh without last frame's vertices writes the camera's motion only (it keeps what `velocity` wrote).
- **Blend.** The material's `blend` says which passes draw a mesh, read from its row on the CPU when the meshes are packed each frame. `opaque`: the passes of this section. `cutout`: those passes or none. A dynamic mesh has no texture coordinates, so its alpha is the material's own, the same at every fragment: the mesh is kept whole when that alpha reaches `alpha_cutoff` and dropped whole below it, from the G-buffer, the motion pass and every shadow map at once, by the rule `cut_away` applies to a cluster cutout without an image (the alpha against the cutoff in 255ths). `blend` and `add`: the forward pass alone ("Transparency"), so the mesh has no G-buffer or `vis` texel, writes no depth and no motion, and casts no shadow, as a blended cluster casts none. Its vertex stage, `forward_dynamic_vs`, reads the packed vertices, indices and draws in the place of the clusters' geometry (bindings 1 to 4; the pipeline layout is the clusters' forward layout, so 5 to 8 stay bound and unread) and hands `forward_fs`, the fragment stage the clusters' see-through triangles take, the material without its images. A see-through dynamic mesh is therefore lit as a see-through cluster is: the sun under its cascades, the lights of its grid cluster under their atlas tiles, `environment_light`, the fog, the three shadings and distortion. Its normal turns to the side of the triangle the eye sees, as in the dynamic mesh pass (bit 4 of the `modes` interpolant, `TURNS_TO_THE_EYE`, asks for that rule instead of the front-facing one), and both faces are drawn whatever `backface_culling` says.
- **Its place among the see-through triangles.** A see-through dynamic mesh is ordered as a whole, by the middle of its bounds. The CPU puts the meshes farthest first along the main camera's axis, which orders them as their reverse-Z depths do, and uploads their middles. One compute pass, `transparent_split`, after `transparent_sort` and with one thread, finds for each mesh how many of the ordered list's triangles lie nearer than its middle: the key of the middle, by the function `transparent_count` keys a triangle with (`transparent_key`), names a slice, and where that slice's room starts (`SLICE_BEGINS`) is the number of triangles in nearer slices, so a mesh is drawn after every triangle of its own slice; a mesh farther than the farthest triangle comes first. It writes one indirect draw of the list before each mesh and one after the last, and never one that goes back, so meshes stay in the CPU's order. The forward pass then alternates the clusters' pipeline with a draw of the list and the meshes' pipeline with one mesh: each pipeline's resources are bound once and the same binding commands pushed again (`Binder::binding`), so the bindless path spends two of the 512 bindings a frame may make on the pass, however many meshes it draws. Without a see-through dynamic mesh the pass is the one indirect draw of the list, and no split is made.
- **Shadows.** Every mesh the G-buffer pass draws draws depth-only into each cascade and every atlas tile that is redrawn, after the cluster casters in the same pass, from the same packed buffers (three bindings: the view, the vertices, the indices). A mesh written by its owner counts as changed geometry for the maps its bounds reach, where it was and where it is: the renderer keeps each mesh's bounding sphere, and a write tests the old and new spheres against the cascades' culling planes and each tile's planes, so a mesh written where no map reaches redraws none. A mesh not written redraws nothing.
- **The limit of one key per mesh.** A see-through dynamic mesh is drawn before or after a see-through cluster triangle as a whole, by its middle: a mesh that passes through a see-through cluster surface, or reaches from in front of one to behind it, has the part on the wrong side of its middle blend in the wrong order there. Its own triangles blend in the order its indices list them, both faces, with nothing put in order inside the mesh: where a closed see-through dynamic mesh lists its far side after its near one, the far side lies over the near one. Two see-through dynamic meshes are ordered by their middles, so the same holds between two that pass through each other. Ordering a mesh's own triangles needs their depths on the GPU, which the gather would have to take from the dynamic buffers as well as the clusters' — more storage buffers than its stage has (the gather declares all eight).
- **Cost (R5.3).** No meshes (or none drawable): no pass, no pipeline (made on the first frame with a mesh), nothing uploaded. With meshes, commands follow the number of meshes, never their vertex or triangle count; the CPU copies their vertices and indices into the upload once per frame. A see-through mesh adds a pipeline switch, a draw of the list and its own draw to the forward pass, and its middle (16 bytes) to the upload; the split is one thread in one dispatch. Measured on the Arc B580 at 1080p, 64 see-through balls (`cube_sphere(32)`) in the list and see-through dynamic balls of `cube_sphere(8)` among them, the forward pass's GPU time with the meshes put between the list's triangles against all of them drawn after the list (the same draws, one switch): Vulkan 0.65 ms with 1 mesh either way, 1.39 against 1.30 ms with 64, 2.91 against 2.56 ms with 256; wgpu with binding arrays 1.51 either way with 1, 2.95 against 2.94 with 64, 4.80 against 5.35 with 256; portable wgpu 1.04 against 1.42 with 1, 2.61 against 1.20 with 64 and 5.26 against 2.16 with 256. The split took under a microsecond in every case. Drawing them after the list would put a mesh behind a see-through cluster surface over it, so the order is kept and its price is the switches, which grow with the see-through meshes in view. A frame whose only see-through surfaces are dynamic meshes records the forward chain from `transparent_clear` on, whose passes then gather nothing. Dynamic meshes are drawn after the HZB is built, so they occlude nothing in occlusion culling (they are never culled either).
- **Tests.** Naga validation of both variants. Null backend: the pass sits between `material_resolve` and `lighting`, 1 and 100 000 triangles record the same commands (also with a second mesh of 1 and 50 000), `dynamic_triangles` reports them, despawning the meshes returns to the plain command count and pass list, and a mesh with an index past its vertices is not drawn; `dynamic_motion` follows `velocity` only with meshes; a mesh written inside the cascades and a spot's tile redraws the four cascades and the tile, one written a kilometre away none, one moved in or out of their reach all of them, and one not written none. GPU (96 px; wgpu, wgpu with binding arrays and Vulkan, each with `bindless` false and true; B580 and lavapipe; no validation errors): the source triangles of `cube_sphere(32)` as a dynamic mesh render the same image as the sphere as a static instance at a 0.02 px LOD threshold (0 of 848 covered pixels differ by more than 8 levels; the test allows 1%); a square in front of the sphere is lit green and the same square with reversed winding and normals looks the same (the side the eye sees is lit); a large square behind the sphere is hidden at the center and shows beside it; in the velocity debug view a still dynamic ball reprojects onto itself, one written half a meter to the left moves left and one written in place again stops; a dynamic ball crossing the frame under TAA leaves no more trail than an instance (20 pixels allowed) and keeps at least nine tenths of the instance's smoothed outline pixels (without its own motion it keeps a fifth fewer); a dynamic mesh over a floor shadows it under the sun, a spot and a point light (more than 60 pixels darker than with shadows off). Blend: on the null backend an opaque mesh and a cutout above its cutoff take the dynamic mesh pass and no forward pass, a cutout below its cutoff takes neither and is not counted, a blended or additive one takes the forward pass and not the dynamic mesh pass, and a see-through mesh of 1 and of 100 000 triangles records the same commands; on the GPU, every backend, a square shaded `lit`, `unlit` and `transmitting` with blend `opaque`, `blend` and `add` gives the same middle pixel as the same square as a cluster sheet (all nine are byte-identical), a square half see-through in front of the red ball shows both, three unlit squares letting a fifth through give the same middle pixel as dynamic meshes as they do as cluster sheets — one dynamic between two clusters, two dynamic around one cluster, three dynamic spawned nearest first — and over the floor, under the sun and a spot, a cutout above its cutoff shadows more than 60 pixels while a cutout below it and a blended mesh of alpha 0 leave the frame byte-identical to one without them.
- Not done: texture coordinates and textured materials (so a cutout is kept or dropped whole), order inside a see-through mesh, vertex data that stays on the GPU (a buffer the owner writes), culling.

## Post-process effects

`crates/luna-renderer/src/post_fx.rs` and the bloom chain in `src/gpu.rs` (added with the map
"post-process effects and the volumes that manage them"). Effects are driven by one set of settings
per view, folded from volumes the way Unreal's post process volumes and Flax's PostFx volumes work;
`docs/research/flax-post-fx.md` has the primary sources.

- **Settings.** A view's look is ten setting groups, one component each (ADR 0040), and
  `PostFx` is one of each, the settings a view renders with: `BloomSettings` (`bloom_intensity`
  — 0 turns it off — `bloom_threshold`, `bloom_threshold_knee`, `bloom_clamp`, `bloom_base_mix`,
  `bloom_high_mix`), `ExposureSettings` (`exposure` in EV and eye adaptation), `ToneMappingSettings`
  (`tonemap`, 0 ACES, 1 Neutral, 2 None, and the white balance), `ColorGradingSettings`
  (`saturation`, `contrast`, `gamma`, `gain`, `offset`, the same five per tonal range, and the
  grading table), `CameraArtifactsSettings` (vignette, grain, chromatic aberration, fade, lens
  flare), `DepthOfFieldSettings`, `MotionBlurSettings`, `AntialiasingSettings` (`antialiasing` and
  `sharpen`), `AmbientOcclusionSettings` and `ReflectionSettings`. Every setting `x` of a group is
  followed, after the group's settings, by a bool `override_x`. On the `luna.renderer` singleton
  the groups are the project's look and the overrides are ignored; on an entity with a
  `PostFxVolume` a group is that volume's contribution, each setting only where its override is
  true, and a volume holds only the groups it changes. An override is a field like any other: a
  script, `luna.registry.set` and a scene file write it by name, and a snapshot or a scene file
  keeps it by name, so a setting added to a group changes no stored volume.
  What a volume blends is a view's look and nothing else. The fog (with whether the sun shadows
  its glow) is scene data, a `Fog` component ("Sky, atmosphere and fog"); a shadow's settings are
  its light's ("Directional shadows") and the sky's its `Sky` component's; `render_scale`, the
  debug view, the culling and level-of-detail switches and the shadow maps' size and count are
  `RenderSettings` fields on the singleton, the same for every view. No volume blends any of them.
- **Volumes.** `PostFxVolume { half_extents, priority, blend_radius, blend_weight, bounded }` over
  the entity's own pose (`GlobalTransform`, else `RenderTransform`), so a rotated, scaled or
  parented volume is a rotated, scaled or parented box. An unbounded volume reaches every view; a
  bounded one is collected while the eye is inside the box or within `blend_radius` of it, fading
  in with the distance outside. That distance is in meters on every axis, however the entity's
  scale stretches the box. The default radius is 1 m: measured outside the box as Unreal's is,
  and Unreal's default.
- **Fold.** Per view, ascending `priority`, then the larger box, then the older entity: the tighter
  volume wins, and the answer is deterministic. Each collected volume lerps the settings it marks from
  the running settings by its weight (`blend_weight` × the radius fade); the modes (`tonemap`,
  `antialiasing`) do not lerp: a volume switches them, taking its value from a weight of
  0.5. `auto_exposure` is an amount, 0 to 1, and lerps: a volume a quarter of the way in takes a
  quarter of the adapted exposure. The grading table cannot lerp either, and switches rather than
  blends: a volume that marks it replaces it wherever it reaches, at any weight, and
  `grading_lut_weight`, an amount, fades it in with the volume. Two different tables do not
  cross-fade; going from one to the other is a cut. The volume list follows the change logs, so a frame reads only the volumes
  that changed. The fold itself tests every volume of the Registry against each view's eye (one
  box test a volume a view), then sorts and blends the ones in reach: its cost follows the
  number of volumes times the number of views, not the volumes in reach.
- **Bloom.** One compute pass chain between the last `post_process` slot pass and `tonemap`, into a
  half-resolution `Rgba16Float` pair of textures in the view's state (re-created on resize, and
  kept until then: a view that turns bloom off keeps its pair allocated):
  `bloom_bright` (13-tap Karis-weighted average of `hdr` times the eye adaptation's exposure,
  soft-knee threshold, clamp: the threshold and the clamp are levels of the adapted scene, so a
  scene the eye has adapted to blooms the same whatever its light) into mip 0,
  `bloom_down_<i>` (a 4×4 tent centred on the 2×2 block of the finer mip that one texel covers)
  down the chain, `bloom_up_<i>` (`tent(fine) · lerp(base_mix, high_mix, mip/(mips−1)) + coarse`,
  the coarser mip fetched bilinearly at the finer texel's centre) back up into the second texture.
  Every mip covers the whole image. Mips: half the view, halved until the smaller dimension is 16,
  however many that takes, which is Flax's rule: the widest mip covers the same share of a frame
  of any size. A view too small for a second mip has one, and the bright pass is its bloom. The
  shader derives its mip from `textureDimensions`, so one uniform serves every pass. Textures are
  module-scope globals in the WGSL, never function parameters: a texture parameter makes the
  bindless variant's SPIR-V call types disagree and `spirv-val` rejects it.
- **Tonemap.** The `tonemap` pass applies, in order and only for the lit view: chromatic
  aberration (it reads the scene, so what the next two add is kept in every channel), the lens
  flare, the eye
  adaptation's exposure, `+ bloom·intensity`, `· 2^exposure` (the artist's), white balance, grading (in linear light, Flax's order and
  its 0.18 middle-grey contrast pivot: the shadow, midtone and highlight ranges, each corrected
  once and blended by the luma of the image as it arrives), the tone mapping mode, the grading
  table, vignette, grain, fade, then the sRGB encode. The CPU prepares what is the same for every pixel: the
  white balance arrives as the three numbers the image is multiplied by, and the grade of the
  whole image is multiplied into each tonal range (its offset added), so a gain over the whole
  image scales what a range does and never moves a pixel into another range. A block whose
  white balance and grading are all neutral sets a flag instead, and the shader then skips both
  rather than computing an identity; a vignette of 0 is skipped the same way.
  Debug views keep their diagnostic pixels: no bloom chain, no grading. A frame with every effect
  at its neutral value records the scene passes only, and `sky_prefilter` when the sky changed.
- **Grading table.** `grading_lut` names a `Texture` that is a strip of slices: N slices of
  N x N side by side, N² x N texels (16 and 32 are the usual sizes; the size is read from the
  image, and an image of any other shape is no table). Red runs across a slice, green down it and
  blue from slice to slice, and the table is indexed by and holds colours encoded for the screen,
  as an image editor makes one. The tonemap applies it after the tone mapping mode: the colour is
  encoded, looked up in the two slices of blue around it and mixed between them, mixed in by
  `grading_lut_weight` and decoded again, so the vignette, grain and fade come after it. A strip
  needs no 3D texture binding on either variant. Each slice is read bilinearly with four
  `textureLoad`s clamped inside the slice, so a slice never bleeds into its neighbour: the
  bindless variant's per-pass texture arrays are unfilterable and its one sampler belongs to the
  material array, so a hardware tap would need a binding class of its own there. An identity
  table of 32 slices is off by at most one level in eight bits, which is the table's own
  rounding. The table is a texture of its own (one level, `Rgba8Unorm`), never a layer of the
  portable material array, which scales every image into a 1024 x 1024 layer and filters across
  slices. It lives in the engine's VRAM cache as the material textures do, keyed by its own consumer name
  (`luna-renderer.grading_luts`) and its entity, so one image can be both a material's and a table: pinned while a view applies it, then
  idle and budget eviction like any texture, and freed when its texels change. A view whose weight
  is 0, that has no table or that draws a debug view applies none and binds a 1 x 1 placeholder,
  which the shader reads as none.
  Baking the whole grade (white balance, the tonal ranges, the tone curve) into a table each frame,
  as Flax does, is not built: measured on the build machine at 1440 x 1440 by repeating the tonemap
  draw, the tonal-range grading costs about 15 µs a pass over an ungraded one and a table lookup
  about 8 µs, so baking would save under 10 µs a view a frame and add a bake pass and a table
  whose input range has to cover the HDR image.
- **Reach and reporting.** Everything is Registry data, so `luna.registry.set` on the singleton and
  `luna.registry.spawn` of a volume with the groups it changes are the whole interface (R6.1,
  R12.4); `luna_renderer::post_fx_at` answers "what would a view at this point draw with" without
  a GPU, and `render.stats` reports the main view's settings as `post_fx` (every setting of every
  group by name, without the overrides), `post_fx_volumes` and `bloom_passes`.
- **The other settings.** Tonal-range grading (`*_shadows`, `*_midtones`,
  `*_highlights` with `shadows_max` / `highlights_min`), `grain` / `grain_size` (the particle's
  size as a share of the frame's height, 1.6 pixels at 1080 rows by default) / `grain_speed`,
  `chromatic_aberration` (the red and blue channels read apart, growing from nothing in the middle
  of the image to `chromatic_aberration` of the frame's height at its edges; a fraction of a pixel
  still fringes, since the fetches are bilinear) and `fade` in the tonemap; depth of field as a
  compute pass over the lit image with its reflections, before motion blur and bloom: sharp over
  `dof_region` meters centred on `dof_focus`, its blur growing over `dof_near` meters nearer than
  that region and over `dof_far` meters farther, to a radius of `dof_blur` of the frame's height
  past either, so a near object blurs fully whatever the far side asks. Every length on the
  screen (these, and motion blur's longest smear) is a share of the frame's height, so the look
  is the same at any resolution and any `render_scale`. Custom screen effects stay where they are: `RenderPass` entities in
  `Slot::AfterLighting`, `Slot::PostProcess` and `Slot::Overlay`.
- **Eye adaptation.** Every lit view, the main one and each camera with a target, adapts on its
  own, on the GPU; nothing of it is read back. `auto_exposure` above 0 records two compute passes
  for the view, and is the share of the adapted exposure the view applies. Both read the lit
  image as the `post_process` slot left it, which is with the reflections in it and before depth
  of field, motion blur and the temporal resolve. `exposure_measure` runs one workgroup per
  64 × 64 tile, each of its 256 invocations summing the log2 luminance of 16 pixels; the group
  adds its invocations' sums in one word of workgroup memory and then its own sum into the
  frame's, a 64-bit count of 1/256 stops above -14 in the view's state, with atomic adds.
  (Workgroup memory is that one word, not an array to halve: naga gives every array type a
  stride, which Vulkan forbids in workgroup memory.) The luminance is held between 1e-4 (a black
  pixel is not minus infinity) and 65504, the largest half float, so one firefly weighs its
  stops and no more: one pixel at 60 000 in a 96 × 96 frame of middle grey moves the exposure
  by 0.002 EV. A single invocation of `exposure_adapt` divides the sum by the frame's pixels,
  empties it for the next frame, and takes the exposure that puts middle grey (0.18) on that
  mean, between `exposure_min` and `exposure_max`, as the target. Any limit is reachable up to
  what the image can hold: a target runs from -18.5 EV (a frame at 65504) to 10.8 (a frame at
  1e-4). The view's adapted exposure, a word of its persistent state beside whether a frame has
  been measured, starts at its first measured frame's target and then approaches each new one
  exponentially, at
  `adapt_to_bright` while the scene got brighter (the exposure falls, default 3 per second) and
  `adapt_to_dark` while it got darker (the exposure rises, default 10), over the time since the
  frame before: the directions and defaults of Flax's `SpeedUp` and `SpeedDown`. The two passes
  come before the bloom and the tonemap, which read that word in the same frame: 2 to the power
  of it times `auto_exposure` multiplies the scene before the bloom threshold and before the
  bloom is added; `exposure`, the artist's own, multiplies after. The state lives and dies with the view's
  other state, so a camera that stops drawing into a target drops it and one that comes back
  starts again from its first frame. A view with `auto_exposure` at 0 records neither pass and
  keeps what it adapted to, unchanged, for when it is turned on again. Tests read the word back
  with `Renderer::adapted_exposure`, a blocking readback; `render.stats` does not report it.
- **Antialiasing.** `antialiasing` is a mode: 0 none, 1 FXAA, 2 temporal ("Motion vectors"); any
  other value is off. FXAA runs after the tonemap, reading a transient `ldr` image at the
  frame's size; the temporal resolve runs before bloom and adds no pass after the tonemap, and
  is also what scales up a frame drawn below the target's size ("The temporal scale-up"). SMAA
  is not built: one spatial mode and one temporal mode are what the family asks for.
- **Lens flare.** `CameraArtifactsSettings::lens_flare` (0 off) adds, in the tonemap, five ghosts strung
  along the line from the sun's place on screen through the middle of the frame, on the far side
  of the middle: each a soft disc of the colour of the sun's own pixel, tinted, larger and weaker
  than the last (radius 0.03 + 0.025·i of the frame's height, weight 0.5 / i). A pixel outside
  every disc is unchanged. They are drawn only
  while the sun is in the frame and its pixel is sky: the lighting pass
  writes alpha 0 for sky and 1 for geometry, and every pass between it and the tonemap
  (reflections, depth of field, motion blur, the temporal resolve) carries that alpha through.
- **White balance.** `ToneMappingSettings::white_temp` (kelvin, 6500 neutral, from 2000) and
  `white_tint` (−1 to 1) are the white the image is balanced for: the colour of the light that
  should come out white, which is what the two settings of these names are in Flax and Unreal.
  The exposed image is multiplied before grading by a blackbody fit's value at 6500 K divided by
  its value at `white_temp` (computed per view on the CPU), the latter leaned green by a positive tint, so a higher temperature
  warms the image, a positive tint leans it magenta, and the neutral setting multiplies by
  exactly one. It is an RGB gain, not a chromatic adaptation through a cone space.
- **Render scale and where the scale-up happens.** `RenderSettings::render_scale` (0.05 to 1) is
  the fraction of the target's size the frame is drawn at; the target keeps its own size, so a
  scale below one is what makes an upscale necessary. Which pass scales the frame up follows the
  antialiasing: the temporal resolve in a lit view with `antialiasing` 2 ("The temporal
  scale-up", next), and the `upscale` pass after the tonemap with every other mode and in every
  debug view, which the rest of this paragraph describes. The seam is the tonemap's output: every pass
  before it reads its sources by *pixel index* (`textureLoad(hdr, p, 0)`), so it must run where the
  frame is, and the `upscale` pass after it is the first thing that reads by normalised coordinate
  and writes the target. FXAA, which also reads by pixel index, stays on
  the frame's side of the seam. So do the debug overlay and the `overlay` slot's passes: they
  draw into the frame-sized image with the frame's own depth, so an overlay item lands where the
  scene put it at every scale. The scale-up is the last pass before the UI; the view uniform
  carries the target's size in `output` for it.
  The filter is Catmull-Rom over four texels on each axis, sixteen loads rather than a sampler, so
  the pass needs no sampler binding and is the same on the bindless path. A bilinear filter leaves
  a ramp where the cubic reconstructs the edge. An output pixel's centre is mapped to the same
  place in the source, so the scaled image stays where it was drawn. This filter is spatial: it
  works on one frame and cannot show detail finer than that frame's pixels, which the temporal
  scale-up can.
- **The temporal scale-up.** With `antialiasing` 2 in a lit view, a frame drawn below the
  target's size is scaled up by the `taa` pass itself. The two history images are the target's
  size; the pass runs over the target's texels, reads the frame's colour, depth and velocity, and
  what it writes is what every later pass reads. The jitter is what makes this more than a
  filter: it moves the frame's sample points across the history's texels from frame to frame, so
  over the frames each history texel is given samples taken inside it and the history holds
  detail finer than one frame's pixels. The sequence is Halton(2, 3) with eight samples for every
  history texel a frame texel covers (32 at `render_scale` 0.5), where a frame resolved at its own
  size repeats after eight.
  - *The weight.* The frame's texel `k` holds the scene at `k + 0.5` less the jitter, in frame
    pixels. For a history texel the resolve finds the frame sample nearest its centre and takes
    it into the reprojected, clamped history with the weight `(1 − 0.9^n) · exp(−2.29 d²)`. `d`
    is the distance from that sample to the texel's centre in pixels of the target: the weight is
    whole on the centre, 0.56 half a pixel off and 0.10 a pixel off. `n` is how many history
    texels a frame texel covers (4 at 0.5): a history texel has a sample of its own in one frame
    of `n`, and the factor takes that sample in by as much more, so the history lasts as many
    frames as it does at full size. The neighbourhood the history is clamped to, and the nearest
    surface whose velocity the texel follows, are the 3 × 3 frame texels around that sample;
    `motion_trust` is the same function of the same share of the view's height.
  - *With no history.* The frame that starts a history, the first frame after a camera cut or a
    resize of the target (both leave the history empty), and a texel whose surface was outside
    the frame a frame ago have nothing to accumulate from. They show that one frame scaled up
    spatially: the four frame texels around the texel's centre, at the places the jitter put
    them, mixed bilinearly, which is softer than the `upscale` pass's Catmull-Rom. Where the
    motion trust falls the image goes over to the same mix by the same share. A change of
    `render_scale` alone keeps the history, which is the target's size whatever the scale.
  - *After the resolve.* The bloom chain is half the target's size, with the mips that size
    has. The tonemap writes at the target's size (it takes its sizes from the image it reads,
    not from the view's viewport), so its lengths, the grain's particle and the chromatic
    aberration's shift, are shares of the target's height as they are at scale 1; unless the
    frame is sharpened it writes the output itself, and no `upscale` pass is recorded.
    With `sharpen` above 0 `upscale` runs as it does for a frame drawn at the target's size, each
    pixel reading its own texel, so sharpening is that pass's alone here too. The `overlay`
    slot's `output` is the target's size, while the frame images a pass can read (`depth`, the
    G-buffer, `hdr`) stay the frame's: a pass that reads them by pixel index has to scale its
    coordinates. The debug overlay draws at the target's size against the scene's depth brought
    to that size by `overlay_depth`, a pass recorded only in such a frame that draws the overlay:
    each target pixel takes the depth of the frame texel it lies in.
  - *What keeps the frame's size.* The G-buffer, the lighting, the reflections and their history,
    the forward pass, depth of field, motion blur, the velocity map, and `exposure_measure` and
    `exposure_adapt`, which read the image as it is before the resolve.
  - *Debug views.* A debug view is neither jittered nor resolved, so no debug view is affected:
    each goes through the `upscale` pass, taking the nearest texel, at any antialiasing mode.
  - *What it costs.* Memory: the two history images are `Rgba16Float` at the target's size for
    each view that resolves, 16 bytes a target pixel (33 MB at 1920 × 1080, 133 MB at
    3840 × 2160) where a frame-sized history at 0.5 took a quarter of that, and the bloom chain
    grows by the same factor. Time: the bloom, the tonemap and the overlay cost what they cost at
    scale 1. Measured on the build machine on Vulkan with the validation layer on, a scene of 35
    lit balls with the sun's cascades and bloom, as the median of 300 frames from the start of
    the update to the end of a blocking readback after it: at 3840 × 2160 and 0.5, 0.82 ms with
    the resolve at the frame's size and 0.93 ms with the temporal scale-up, against 1.18 ms at
    scale 1 and 0.76 ms at 0.5 without antialiasing; at 1920 × 1080 and 0.5 the two are 0.70 ms
    each, within the noise.
  - *Textures.* A material image is sampled at the mip a pixel of the target selects, not one
    of the frame: `sample_material` multiplies the gradients it is given by the view block's
    `texture_scale`, the frame's width over the history's, which is a mip bias of the scale's
    logarithm (−1 at 0.5), as Flax applies when it scales up. It is one function on both
    variants, so the material resolve, the cutout stage of the raster pass and the forward pass
    all take it, and the decal pass ("Decals"); the strands and the dynamic meshes sample no material image. One
    frame alone is then sampled finer than its pixels and aliases; the jitter moves those samples
    across the target's pixels, and the history gathers the image's detail as it gathers the
    edges'. Every other frame, at scale 1, under modes 0 and 1 and in debug views, has
    `texture_scale` 1 and samples as before.
  - *Limits.* A detail thinner than a frame pixel that all nine
    texels of a frame's neighbourhood miss is clamped out of the history in that frame, so it
    shimmers: on the 3-pixel bars below the mean change from one frame to the next is 21 levels of
    765 against 19 at full size, the worst pixel 141 against 56, and the false wave of twice the
    period comes and goes between 30 and 66 over the jitter's cycle. The reflection history stays the frame's size. The debug overlay is projected with
    the jittered matrix, as it is at full size, so over a scaled-up frame it sits up to half a
    frame pixel off its place, differently in each frame.
  - *Tests.* Null backend: at 0.5 with `antialiasing` 2 the frame records `taa` and no `upscale`,
    the G-buffer is the frame's size and the history, the bloom chain and the tonemap's output
    the target's; `sharpen` brings `upscale` back; `overlay_depth` exists exactly while the
    overlay draws; modes 0 and 1 and a debug view record `upscale` at the frame's size. GPU,
    three backends: dark bars with a period of 3 target pixels (a third of a cycle a pixel, past
    what a half-size frame can hold) on a 192 × 192 target at 0.5, measured as the amplitude of
    that wave in the rows' luminance: 127 once the history settled against 59 through the
    spatial filter and 160 at full size, with the false wave of twice the period that the
    half-size frame shows in their place at 52 against 294; the resolve's first frame shows 51,
    and the frame after `render_scale` goes from 0.5 to 0.75 still shows 108. A ball crossing the frame
    at ten pixels a frame leaves no pixel of trail at 0.5, as at full size. The frame that
    starts a history and the frame after a camera cut are within 3 levels of 765 in the mean
    luminance of the same frames through the spatial filter. A second camera rendering into a texture at 0.5
    resolves into a history of its own (`history_images` 4) and an `overlay` pass copying that
    texture texel for pixel shows the scene as the main view shows it at full size. A debug line
    over a scaled-up frame is one target pixel thick and a depth-tested quad behind the ball is
    hidden by it. `crates/luna-ui/tests/gpu.rs`: a rect, a hairline and text over a scaled-up
    frame are pixel for pixel what they are over a full-size frame. A sheet in a striped image
    whose stripe pairs are 3 target pixels apart, at 0.5 after the history settled, shows the
    stripes at 150 on the portable path and 184 on the bindless ones against 186 and 235 at full
    size; without the bias it showed 72 and 94. Under modes 0 and 1 the same sheet at 0.5 on a
    192² target spreads as a 96² target drawing the same frame does (74 against 87, 96 against
    112, the scale-up's filter accounting for the difference), where the bias in those modes
    would give 152 and 191.
- **Sharpening.** `AntialiasingSettings::sharpen` (0 off) is one filter at every render scale, in the
  `upscale` pass after its own filter: the correction is four times the filtered colour minus
  the four source texels around the nearest one, limited to a quarter of the local contrast —
  the spread between the least and the greatest of that texel and those four — so a flat area
  gains nothing and a strong edge gains only so much. A frame drawn at the target's own size
  records `upscale` for the sharpening alone, each pixel reading its own texel in place of the
  cubic; with `sharpen` at 0 such a frame records no `upscale`. The tonemap sharpens nothing, and
  a debug view is not sharpened.
- **Not here, and what each waits for.** Particles, terrain and water are each a pass plus a data model rather than a variation of
  one that exists. What the families that are here still lack is named in their own sections.

## Lights

`crates/luna-renderer/src/views.rs` (the light list), `LightGrid` in `src/gpu.rs` and the
`lighting` function in `src/shaders.rs`.

- **Three kinds, one list.** `DirectionalLight`, `PointLight` and `SpotLight` entities become
  64-byte entries of one buffer, four `vec4`s: a direction or a position with the kind in `w` (0
  directional, 1 point, 2 spot); the colour times the illuminance or intensity with the range in
  `w`; a spot's direction with the cosine of its outer angle; and the light's shadow, its strength
  (0 for a light that casts none) and its extra bias, with the cosine of a spot's inner angle in
  the third lane, which the first three vectors have no room for, and in the fourth one more than
  the first shadow atlas tile the light holds, 0 for none ("Local light shadows"). A directional light has no cone,
  and the CPU keeps the range of its shadow in those lanes: `shadow_distance`, `shadow_fade` and
  `shadow_blend`. No shader reads them there; they reach the frame through the view block.
- **Both aimed lights shine down their entity's −Z.** A directional light travels, and a spot's
  cone points, down the entity's own −Z, so the entity's rotation aims the light as it aims a
  camera, and a glTF light, which shines down its node's −Z, needs nothing but the node's
  rotation. A directional light on an entity with no pose shines down the world's −Z.
  `luna_scene::Transform::looking_along` makes the pose that points −Z along a direction.
- **The sun.** The sun is the brightest directional light, whatever its shadow settings, and of
  two as bright the one with the lower entity id; brightness is the luminance of `color` times
  `illuminance`. The list keeps the sun at entry 0, and it is one light everywhere: the sky, the
  fog and the lens flare follow it, and the cascades are drawn from it while it casts a shadow,
  which it does when `cast_shadows` is on and `shadow_strength` is above 0. A sun that casts
  none leaves the frame without cascades: no dimmer directional light casts in its place, so
  turning a shadow off never moves the sun in the sky. A hidden directional light is not in the
  list. The choice is made again when a directional light appears, goes or changes, never when
  another kind of light does. Spots and point lights that cast hold tiles of the shadow atlas
  ("Local light shadows").
- **Spot lights.** A spot is a point light times a cone. The light is whole inside `inner_angle`
  and nothing outside `outer_angle`, and between the two it is a smoothstep of the cosine, so an
  `inner_angle` of 0 falls off across the whole cone, which is what a glTF spot that names no
  inner angle has, and one equal to `outer_angle` cuts at the edge. The glTF importer keeps both
  angles.
- **Units.** A directional light's `color` times `illuminance` is what it delivers to a surface
  facing it, per unit of area: a white diffuse surface facing it reflects `illuminance / π`. A
  point or spot light's `color` times `intensity` is what it delivers at one meter: a surface
  facing it at distance `d` receives `intensity / d²` inside the window below. The glTF importer
  takes a directional light's lux and a point or spot light's candela as these numbers unchanged.
  `range` is in meters and the angles are in radians.
- **One rule for a local light.** `local_light` in the shader prelude gives a point or spot
  light's direction and radiance at a point: the intensity over `d²`, inside the window
  `(1 − d⁴/range⁴)²` that takes it to exactly zero at the range, times a spot's cone. The lighting
  pass, the forward pass and the strands all call it, so a light cannot fall off one way on a wall
  and another on glass or hair.
- **The loops.** Every light loop walks the lights of its surface's cluster, found by one WGSL
  function, `light_run`, from the world position: the lighting pass shades each with `shade` (GGX
  specular plus Lambert), the forward pass the same, the sun with its shadow, and the strands with
  Kajiya-Kay; the lighting and forward passes and the strands shade the sun under the cascades
  and a spot or point light that holds tiles under its shadow. In
  all three a local light whose radiance is zero at the surface is skipped before
  the BRDF runs.
- **The light grid.** Each view keeps a grid of light clusters: 16 × 16 tiles of
  the screen, each cut into 8 depth slices spanning twelve octaves of view depth from one meter,
  each cluster a run of the view's one light list: `light_runs`, an offset and a count per
  cluster (16 KB), and `light_indices`, the list, 65 536 entries (256 KB), which is room for 32
  lights in every cluster at once. `LightGrid::assign` builds it on the CPU from the view's own projection
  without the temporal jitter: a point or spot light goes to the clusters the screen rectangle and
  depth span of its range box reach, and a directional light to every cluster. A light whose box
  lies wholly behind the eye's plane goes to no cluster. One whose box crosses that plane has no
  screen rectangle, so it goes to every tile, from the first slice to the slice its farthest
  corner falls in. The lighting pass, the forward pass and the strands each find their cluster
  and walk only its run, on both shader variants; on the bindless path the grid's two buffers are
  two slots of each pass's slot table. The grid is built and written only when the lights or the
  projection changed.
- **Where the grid's buffers sit.** The lighting layouts end with them. The forward pass has them
  at bindings 17 and 18, then the prefiltered sky at 19, the material images, the shadow atlas,
  the probes and the probe array last: its vertex stage binds eight storage buffers of the eight a
  stage may and its fragment stage four (the lights, the grid's two and the probes), and on the
  bindless path its slot table holds bindings 0 to 21 of its 24. The strands have them at 5 and 6 and the sky at 7, six storage
  buffers in each stage.
- **A crowded cluster lists all its lights.** Twenty lights overlapping in one cluster are twenty
  entries of its run, walked once each. The runs are laid end to end in cluster order, nearest
  slice first; a cluster whose run no longer fits in what is left of the list walks every light
  in the frame instead, so no light is dropped, and `render.stats` counts those clusters as
  `light_overflow`. shortcut: the clusters past a full list fall back whatever their own count;
  hand out the room by count, or grow the list, when a scene shows it.
- **The baseline.** A hidden test switch (`Renderer::walk_every_light`) gives every cluster the
  fallback: every loop walks every light at every pixel. It draws the same image, which is what
  the grid is tested against.
- **Reporting.** `render.stats`: `lights`; `light_entries`, the (cluster, light) pairs the main
  view's pixels can walk (a marked cluster counts as every light); `light_entries_flat`, what
  walking every light in every cluster costs; `light_entries_tiles`, the same grid with one depth
  slice; `light_occupied`, clusters
  holding a light; `light_overflow`, clusters the list had no room for; `light_grid_writes`, grids
  built this frame. `DebugView::LightComplexity` shows how many lights each pixel's loop walks and
  how many of them reach it, read from the shader's own loop: the lighting pass's, or where a
  see-through surface or a strand covers the pixel, the nearest one's own (an unlit see-through
  surface walks none and shows what is behind it, and an unlit opaque one walks none). It is the measure the grid is judged by, where
  `light_entries` only says what was built.
- **Not here.** Eight spots, or one point light and two spots, cast shadows at once ("Local light
  shadows"). A second directional
  light is shaded but not shadowed. A hidden light of
  any kind is not in the list, which needs the entity to have a `Transform`: visibility is
  inherited through the scene's poses.

## Decals

`crates/luna-renderer/src/decals.rs` (the pass and `DecalGpu`), the `DECALS` shader in
`src/shaders.rs`.

- **A decal is a box that paints a material.** A `Decal` entity's pose places it: the translation
  is the centre, the scale the half extents, the rotation its axes; it projects along its own +Z,
  and the images of its `material` (a `Material` entity, none for the default material) lie over
  the box's XY, u along +X and v along −Y. The material is sampled as a surface samples it (base
  colour and its image, metal-roughness, normal, emissive; no lightmap), and its base colour's
  alpha times its image's is the decal's weight: how much of the surface becomes the decal.
- **Channels.** `channels` names what the decal writes, so one material serves a coloured stain, a
  dent or a lit sign: `ALBEDO` (1) mixes the albedo towards the base colour, `NORMAL` (2) the normal
  towards the material's normal image in the box's own tangent frame (+X along u, −Y along v,
  around +Z; without an image, the box's +Z), `ROUGHNESS_METALNESS` (4) the roughness and the
  metalness towards the material's, and `EMISSION` (8) *adds* the material's emission, times the
  weight, to what the surface gives off. Nothing adds to the albedo, so reflectance never passes 1.
  The default is albedo, roughness and metalness, and emission.
- **A pass of its own.** `decals` runs after the material resolve and the dynamic meshes, before
  the `after_gbuffer` slot, ambient occlusion and the lighting, in every view, only in a frame with
  decals. Each decal's box is drawn as 36 vertices made in the vertex stage, its far faces only
  (`CullMode::Front`), so a box the eye stands in is drawn too and each pixel once, with no depth
  attachment. The fragment stage rebuilds the surface point from the depth, maps it into the box
  (three comparisons) and samples the material. The G-buffer targets are the pass's colour
  attachments: they are render targets on all three backends already (the dynamic meshes draw into
  them), and `Rgba8Unorm` and `Rgba16Float` blend on every backend. So the decal is a raster pass,
  not a compute pass over a screen tile list, and its cost follows the pixels its box covers; the
  lighting pass binds no decal and loops over none.
- **Two draws a decal.** A G-buffer target's alpha holds data -- the metalness, the roughness, the
  shading in the emission's alpha -- so one blend cannot mix all four lanes by the decal's own
  weight (that needs dual-source blending, which core WebGPU does not have). Each decal draws
  twice with blends the RHI has: `Multiply` scales each lane it writes by `1 − weight` (1 for the
  lanes it does not write, and for the emission), then `Additive` adds its own value times the
  weight (0 elsewhere). The emission's alpha is multiplied by 1 and added 0, so the shading it
  carries survives every decal.
- **Order.** Decals land sorted by `order`, lower first, and by entity index at the same order, so
  removing one never reorders the rest (the Registry's storage order changes on a removal).
- **Fade and facing.** `fade` is the share of the box's half depth over which the weight falls to
  0 towards each end (0 cuts at the ends). `normal_threshold` is how far a surface may face away
  from the box's axis and still take the decal: it keeps its own when the cosine between its
  facing and the axis is below minus the threshold, so at 0 only surfaces facing the axis are
  painted and at 1 everything in the box is. The facing and the images' gradients come from the
  neighbouring pixels' depths, the nearer neighbour on each axis, so a depth edge on one side is
  not taken for the slope.
- **Who takes none.** The fragment stage finds the surface under the pixel as the material resolve
  does (visibility id → visible cluster → instance and material). An instance with `NoDecals` takes
  none: the instance record carries it in its flags word (`TAKES_NO_DECAL`), written when the marker
  comes or goes. An unlit surface takes none, so it keeps the roughness 1 that marks it and stays
  out of screen-space reflection. A dynamic mesh takes none: the pixel reaches neither its
  instance nor its material, and its surface moves under a box that does not. Where the pixel
  holds the sky nothing is painted.
- **Debug views.** The tonemap's `albedo` and `normal` views read the G-buffer after the decals,
  so they show them.
- **Residency.** A decal's material images are kept on the GPU while the sphere around its box is
  inside a view, as an instance's are while its bounds are.
- **Cost (R5.3).** No decals: no pass, no pipeline (made on the first frame with decals), and the
  decal buffer is not written. With decals, commands follow their number (four a decal: two
  pipelines, two draws) and the CPU writes every decal's 176-byte record each frame. Measured at 1920 × 1080 on an Intel Arc
  B580 over a wall filling the frame: the lighting pass takes 0.71 to 0.73 ms on Vulkan with no
  decal, one, a hundred small ones (about 1 600 pixels each) or a hundred five times larger
  (about 9 800 pixels each); the decal pass takes 0.013 ms for one, 0.12 ms for the hundred small
  and 0.39 ms for the hundred large, so it follows the pixels covered plus a small part per decal
  (0.24 and 0.31 ms on WebGPU, 0.26 and 0.78 ms on WebGPU with binding arrays, read from the pass's
  own timestamps).
- **Tests.** Naga validation of both variants. Null backend: the pass sits right after the material
  resolve and before the lighting, a hundred decals record 99 times one decal's commands more than
  one, `render.stats` reports `decals`, and without decals the frame is the plain one. GPU (96 px;
  wgpu, wgpu with binding arrays and Vulkan; no validation errors): an image whose left half is
  opaque paints the left half of its box and leaves the right half and the wall outside the box as
  they were, and a wall half way into the fade takes half the decal; a normal image tilted towards
  the sun brightens a flat wall and one tilted away darkens it, and a smooth decal writing roughness
  alone puts a highlight where the rough wall has none, both without writing the colour; three
  decals of one order land by entity, removing the first changes nothing, and raising one's order
  lands it last; an instance with `NoDecals` and an unlit wall are not painted, and the albedo view
  shows a decal; a decal writing emission alone lights a dark wall red and leaves the albedo view as
  it was; a decal facing away paints a ball only at threshold 1; a camera's target view shows two
  overlapping decals (an image writing colour and roughness under a normal one) exactly as the main
  view does.
- **Not here.** Decals do not reach see-through surfaces, which the forward pass shades, or dynamic
  meshes and strands. No layer mask and no minimum size on screen; a decal's normal replaces the
  receiver's normal by the weight rather than bending it, so a normal decal over a curved surface
  flattens it inside the box. Every pixel under a box's far faces runs the fragment stage, also
  where the surface lies far in front of the box (marked shortcut).

## Indirect light

`crates/luna-renderer/src/shaders.rs`, the `indirect` and `environment` functions (ADR 0031).

- **Two terms, split as direct light is.** A lit pixel is direct light plus what the environment
  sends it: the share the surface reflects along its mirror direction, the *environment
  specular*, and what it does not reflect scattered, the albedo times `indirect(normal)`, the
  irradiance the rest of the scene sends it: a colour and a direction, not a constant. A metal
  scatters nothing, so its diffuse share goes to zero as its metalness goes to one.
- **One function for every surface.** `indirect(n)` is what every pass that lights a surface
  calls: the lighting pass for the opaque scene, the forward pass for see-through surfaces and the
  strands pass for hair, which has no normal and takes it around the direction to the eye across
  the strand. Each binds the prefiltered sky it reads.
- **One function for both terms.** The lighting pass and the forward pass take the two terms
  through `environment_light(position, normal, view, albedo, metallic, roughness)`: the probe mix,
  the environment BRDF's weight, the environment specular and the diffuse term. So a see-through
  surface takes from its surroundings what the same surface takes opaque. The strands take
  `indirect` alone.
- **Sky and ground.** `indirect` mixes two sources by how far the normal faces up
  (`n.y · 0.5 + 0.5`): the sky's irradiance around the normal, from the last mip of the
  prefiltered sky (`sky_irradiance`, "Sky, atmosphere and fog"), and the ground's bounce of the
  sky, the irradiance from straight up times `GROUND_BOUNCE` (0.35, the ground's albedo). It is
  the sky's light at the radiance the sky is drawn with, with no strength to scale it: a black
  sky turns indirect light off and leaves emissive as the only unlit source. Fog's colour is no
  part of it.
- **The exposure that goes with it.** The default `exposure` is −0.6 EV (`ExposureSettings::default()`; `NEUTRAL` keeps 0): a grey wall (base
  colour 0.5) lit at 45 degrees by a sun of illuminance 3 under the default sky then reads
  [174, 183, 196] at 96 pixels, where it read [184, 184, 185] with indirect light at 6% of the sky's
  radiance and exposure 0, within 6 of 765 in the three channels' sum; the light the sky
  adds is blue, so the wall is bluer than it was. The sky above it reads [148, 183, 211] where it read
  [177, 206, 227]: a sky that lights as bright as it looks has to look darker for a sunlit wall to
  keep its brightness.
- **Probes.** A surface inside a probe takes the probe's irradiance around its normal in place of
  that term, by the probe's coverage there ("Probes"). The lighting pass and the forward pass read
  the probes; the strands take the sky.
- **The environment specular.** `environment(position, mirror, roughness)` is the light that
  arrives along the mirror direction: a mirror reads `sky_colour` itself, a rougher surface the
  prefiltered sky at the place along its mips the roughness stands for (the rule "Reflections"
  describes), and a probe the surface stands in replaces that by its coverage. It is weighted by
  `environment_brdf(f0, roughness, n·v)`, Karis's analytic fit of the GGX specular integrated
  over the hemisphere ("for mobile"): a reflectance and a bias from the roughness and the view
  angle, with `f0` the one direct light uses, 0.04 for a dielectric and the base colour for a
  metal, so a gold surface reflects gold. It is a fit, not a lookup texture, so nothing is baked
  or bound. The diffuse term is multiplied by one minus that weight and by one minus the
  metalness, so the energy a surface reflects is not also scattered: a white dielectric inside a
  probe of one radiance shows that radiance at every angle (0 of 255 off it is measured, 2 is
  allowed), and a white dielectric floor of roughness 0.5 seen at 45° reads the same as with the
  diffuse term alone, to the last of 255 levels in every channel, under the flat sky and under
  the atmosphere: what it gains is its Fresnel share of the
  difference between the sky along its mirror direction and its irradiance. A ball of base colour
  0.8 and roughness 0.5 lit by point lights gains 2 of 765 (the three channels' sum) at a pixel a
  third of the way to its rim, nothing at its middle. The environment specular is always on: `reflections` at 0 turns off only the
  screen-space part that replaces it ("Reflections"). One function, `environment`, computes it
  for the lighting pass, the forward pass and the reflection pass; `probes_around` is the one
  probe rule all three read, which gives the diffuse term too, so `environment_light` walks the
  probes once for both.
- **Occlusion.** `ambient_occlusion` (0 off) multiplies both terms, in the lighting pass, by the
  open share it reads from the occlusion target: one channel (`R32Float`) at the frame's size,
  bound after the light grid's two, which two compute passes write before the lighting, only while
  occlusion is on (otherwise the binding is a 1 x 1 placeholder the pass does not read). `ao`
  works from the depth and the G-buffer normal alone: it casts 8 golden-angle taps into the
  hemisphere around each opaque pixel's surface, each starting 8 cm off the surface, projects each
  to the screen, reconstructs the depth buffer's surface there and counts a tap blocked when that
  surface is closer to the eye than the sample by more than 4 cm and by less than the radius —
  something further in front than that is not around this surface, it only shares its part of the
  screen. The radius is `ao_radius`, held to a tenth of the frame's height at the surface's
  distance (from the view's pixels per meter at one meter), so a surface near the eye keeps its
  taps around itself instead of scattering them over the frame. Where `ao_radius` spans less than
  2% of the frame's height the strength fades, and under 1% nothing is occluded: the taps resolve
  nothing there (at a 60° field of view a 1 m radius fades from 43 m to 87 m). Each pixel of a
  4 x 4 block turns its taps by its own sixteenth of a turn, and `ao_blur` writes each pixel as the
  mean of the 4 x 4 block around it over the pixels on its own plane (off it by at most 2% of the
  pixel's distance from the eye), which averages the sixteen turns on a flat surface and keeps the
  edges. The pattern is the same every frame: the blur removes it, not the temporal resolve, so a
  frame without TAA is as smooth. On a flat wall partly occluded by a ball, the variance of the
  light it loses against each pixel's 3 x 3 mean is 4.8 (luminance, three channels of 255; the
  test's bound is 9), where taps turned per pixel and never filtered gave 477. The tap count is
  one set per pixel of the frame, however many see-through layers cover it: see-through surfaces
  take no screen-space occlusion ("Transparency").
- **Occlusion cost.** At 1920 x 1080, a frame of 28 balls on a floor under the sun (median of
  300 frames on the build machine), occlusion on costs 0.12 ms on Vulkan (0.740 ms off, 0.858 ms
  on), 0.15 ms on WebGPU (2.16 / 2.31 ms) and 1.2 ms on WebGPU with binding arrays (27.9 /
  29.1 ms; that path's frame is slow with or without it). Taps inside the lighting pass, unfiltered,
  cost 0.06, 0.04 and 0.09 ms in the same frame. The occlusion runs at the frame's size: at half
  size, with a depth-aware bilinear upsample in the lighting pass, it saves 0.05 ms on Vulkan and
  nothing measurable on WebGPU, holds the corner tests, and fails the smoothness bound (variance
  14.0, 21.8 with a nearest-depth upsample).
- **Lightmaps and emissive are not occluded.** The material resolve writes one emitted radiance
  per pixel: `emissive`, times `emissive_tex` where the material has one, plus `lightmap_tex`
  times the albedo (its alpha carries the material's shading, "Transparency"). A lightmap is light baked into an image at the surface's own texture
  coordinates — the mesh has one set, so a lightmapped mesh is unwrapped for the bake. The
  lighting pass adds that radiance after the occlusion: the bake already counted what reached the
  surface.
- **Tests of the one term.** GPU, three backends: under the sky alone a red wall, a ribbon of
  strands and a glass ball each read above 30 of 765, and under a black sky each reads at most 3;
  a ball's underside reads the same with a red fog colour and a blue one while fog is off; a
  chrome wall under the default sky reads within 2 levels of the sky above it in each channel; the
  sunlit wall above reads within 6 of its tuned brightness.
- **The seam.** `indirect` and `environment` are the functions ambient occlusion multiplies; a
  screen-space bounce or a probe grid would replace their bodies. No call site changes.
- **Not here.** Indirect light that answers to the scene's own geometry everywhere (DDGI, a
  screen-space bounce); a probe answers to it where one is placed ("Probes").

## Sky, atmosphere and fog

`Sky` in `src/lib.rs`; `sky_colour`, `sun_disc` and `sky_prefilter` in
`crates/luna-renderer/src/shaders.rs`, and the `FOG` part (`fog_along`, `fogged`); `Fog` in `src/lib.rs` and `fog_of` in `src/gpu.rs`.

- **The sky is a component.** A `Sky` holds what the sky is: `zenith` and `horizon` colours,
  `atmosphere`, `sun_disc`, `cloud_coverage`, `cloud_scale` and `cloud_speed`. One per scene:
  the lowest entity's is drawn and lights, the tie-break the sun has, and a scene with none has
  `Sky::default()`, one light blue (0.30, 0.50, 0.85) with no atmosphere, disc or cloud. The sun
  is not part of it: the sky follows the sun of "Lights", the brightest directional light. The
  frame copies the sky into the view block (zenith and atmosphere, horizon, the disc's radius, the
  cloud lanes), so every pass that includes the sky function reads it from there.
- **The sky is a function of direction.** `sky_colour` runs from `horizon`, at and below the
  horizon, to `zenith` straight up, by the direction's height. The lighting pass draws it where no
  triangle was drawn, with the sun's disc over it.
- **Atmosphere.** `atmosphere` (0 to 1) mixes that gradient towards light scattered along the
  view ray: a Rayleigh term weighted towards blue that grows with the air the ray crosses, about
  one unit at the zenith and about eight at the horizon, and a Mie lobe around the sun, both in
  the light the sun has where it reaches the sky (`sunlight`), over a fifth of the gradient. That
  light crossed `1 / (h + 0.03)` units of air on its way in, `h` the sun's height, less the one
  unit it crosses from overhead, losing `(0.22, 0.48, 1) · 0.1` of itself per unit: a high sun
  keeps its colour, one a few degrees up reaches the sky orange and one on the horizon red. It
  fades out as the sun sinks from 0.02 to −0.1 of height, so a set sun leaves the fifth of the
  gradient alone. Evaluated per direction with no precomputed table; without a directional light
  the sky is the gradient.
- **The sun's disc.** `sun_disc` is its angular radius in radians, 0 for none. The lighting pass
  adds it to the sky pixels it draws, at 50 times the light the sun has where it reaches the sky,
  its edge softened over the outer tenth of the radius. It is not part of `sky_colour`, so the
  prefiltered sky, the indirect light and the environment a surface reflects hold none of it: the
  sun's light reaches a surface as a light, and a mirror shows the sun as that light's highlight.
  The disc is a fixed multiple of the sun's illuminance rather than that illuminance spread over
  the disc's solid angle, which overflows a half float at the sun's real size.
- **Clouds.** `cloud_coverage` above 0 mixes a cloud layer over whichever sky that is: four
  octaves of value noise on a plane, projected along the ray so it compresses towards the
  horizon, nothing below it. The noise lies between 0 and 0.94, and a direction is cloud over a
  band 0.24 wide above `0.95 − 1.2 · coverage`, so 0 has none and 1 is overcast. `cloud_scale`
  divides the plane's coordinates (2 makes clouds twice as large), and the layer drifts along +X
  by `cloud_speed` times the elapsed seconds of `luna_ecs::Time` on the `luna.core` singleton, so
  a paused clock holds it still and a scene without one never moves it. A cloud is grey in the
  horizon's light (that colour taken 80% of the way to its luminance, times 1.2), and brighter
  towards the sun in the light the sun has there: an overcast night is dark.
- **The prefiltered sky.** The `sky_prefilter` compute pass writes `sky_faces`, an
  `Rgba16Float` texture the renderer keeps, of six 16 × 16 layers, one per cube face, with five
  mips: one dispatch per mip, each mip declared as its own subresource, the face taken from the
  invocation's z. A face's axes are `face_basis`'s, the turn of a camera looking down the face's
  axis, which the probes' captures draw with: the sky and the probes lay their faces out alike and
  share the lookup from a direction to a face and a place on it (`cube_texel`) and the lobe the
  prefilter averages (`lobe`). The prefilter reads nothing of a camera, so the views of a frame share the
  texture, and the pass runs only in a view that finds another sky in it than the texture holds:
  what the sky is made of is the sun's direction and colour and the sky's lanes of the view block
  (`SkyKey`). None of that belongs to a view, so the views of a frame agree and the sky is made
  once a frame at most, before the first view's lighting: a still frame records no prefilter, a
  frame whose sun moved records one for all its views, and a drifting cloud layer, whose lanes
  change with the clock, records one every frame. Its cost then is 2 046 texels of 16 taps each,
  five dispatches: a 256 × 256 frame read back every frame took 0.23 ms longer with the clouds
  drifting than with them still on Vulkan (1.13 against 1.36 ms) and 0.72 ms longer on wgpu
  (2.52 against 3.24 ms), on the build machine. The sky with no blur is `sky_colour`, which whoever wants it calls, so the chain
  holds none:
  each mip averages `sky_colour` over a cone, a fifth of the way to the hemisphere wider than the
  mip before it — 16 taps on a golden-angle spiral, spread so that their plain mean is the
  cosine-weighted mean — up to the last, one texel per face, which is the whole hemisphere around
  that face's axis: the sky's irradiance over pi. Consumers read it as an array with
  `textureLoad`, so no sampler and no cube view is bound. `sky_radiance` reads it at a place
  along the chain: four texels of the face of the direction's dominant axis, mixed bilinearly,
  in each of the two mips the place lies between (the last one read as the irradiance is).
  The four texels stop at the face's edge, so a faint seam is left where two faces meet.
  `sky_irradiance` reads the last mip for `indirect`: it mixes the three faces the normal leans
  towards by the squares of the normal's components, so the term has no step where the normal
  passes from one face to the next. `DebugView::Sky` shows the first mip and the last.
- **Tests.** Null backend: the sky is prefiltered once for both views of a frame and only when it
  changed (the sun, the atmosphere, the clouds, the horizon; not the disc); a second `Sky` on a
  later entity changes nothing until the first goes; a drifting cloud layer is prefiltered once a
  frame, for both views, while the clock moves and not once it stops. GPU, three backends: a night
  sky darkens the sky and a ball it alone lights to under a quarter, and an overcast one turns both
  grey; a low sun reddens the atmosphere above the horizon (red minus blue up by more than 20) and
  a set one darkens it by more than a third; the sun's disc is white where the sun is and changes
  no pixel of the ball or of the sky away from it; the upper sky changes between two frames a
  second apart with a wind and not without one; a cloud layer gives the sky structure; the
  atmosphere's colour changes from the zenith to the horizon where a flat sky's does not.
- **Fog is a component.** `Fog { density, color, height, height_falloff, start_distance,
  max_opacity, cutoff_distance }` on an entity; a scene has one, and with several the one on the
  entity with the lowest id is used (`fog_of`, the sun's tie-break). It is scene data, not part
  of the post-process block, so no volume blends it, and every view of the scene looks through
  it: the frame reads it once into `ViewCommon` and each view block carries it (`fog`,
  `fog_colour`, `fog_reach`), which is how the strands, which bind no post-process block, see it.
  No `Transform` is read: `height` is in world meters.
- **One function.** `fogged(colour, direction, distance)` in the `FOG` part is the fog, called by
  the lighting pass for every surface and for every sky pixel, by the forward pass for every
  see-through fragment, lit or unlit, and by the strands, on every lighting variant. It mixes
  the colour towards the fog's radiance by the fog's opacity along the ray, and in
  `DebugView::Fog` returns the radiance alone; a see-through surface or a strand then shows its
  own fog over what is behind it.
- **Density and opacity.** The density is `density · exp(−height_falloff · (y − height))`, so
  0 falloff is even fog. The fog fills the ray from `start_distance` to `cutoff_distance` (0 for
  no end); the height changes linearly along a ray, so the optical depth over that stretch has a
  closed form (`fog_depth`), and the opacity is `1 − exp(−depth)`, capped at `max_opacity`. A
  ray that meets nothing runs to `FOG_ENDLESS` (10⁹ m): even fog hides the sky at every
  elevation, and fog that thins with height leaves the zenith nearly its own colour, since the
  integral straight up converges to `density / height_falloff`.
- **The fog scatters the sun.** The fog's radiance is `color` plus the sun's colour times a
  forward Henyey-Greenstein phase (g = 0.6, `fog_phase`), so fog glows towards the sun and not
  away from it.
- **Fog shadows.** `Fog::shadows` (on by default) multiplies that sun term by the
  share of the fog along the ray that the sun reaches: the variant's own `light_visibility` at
  eight points, each where an equal share of the ray's opacity has gathered (the inverse of the
  optical depth), so each counts the same and the points crowd where the fog is thick and near:
  a shadow in clear air, or behind fog that already hides it, takes nothing away. In the lighting
  variant with cascades it reads the cascades ("Directional shadows"), and with none the share is
  1; the forward pass and the strands read the cascades too.
- **Lamps scatter in it.** Every point and spot light whose range the ray crosses adds its glow:
  the light grid's run of the ray's tile in each depth slice, each light integrated over the
  stretch of the ray inside that slice and inside its range, so no light counts twice and none
  the ray crosses is missed. The inverse square is integrated in closed form
  (`(atan((b − c)/h) − atan((a − c)/h)) / h` for a ray passing `h` from the light, nearest at `c`);
  the density, what the fog in front hides, the range window, a spot's cone and the phase are
  taken where the stretch passes nearest the light. The glow ends at the light's range and keeps
  to a spot's cone. The sum is radiance added in front of what lies behind, divided by the opacity
  so the one mix carries it. A frame whose only light is the sun walks no slice.
- **Cost.** The lighting pass at 1920 × 1080 on the build machine, timed with timestamps around
  it, a floor and thirty balls, the sun casting four cascades, fog with a height falloff: 0.06 to
  0.07 ms with fog off, 0.30 to 0.38 ms with fog and the sun only (almost all of it the eight cascade
  reads), 0.51 to 0.64 ms with 64 lamps in view (0.09 to 0.12 ms with them and no fog). Reading
  the lights of each of the eight points' clusters instead, with `local_light` at each point,
  cost 0.66 to 0.70 ms with the 64 lamps, and it misses a narrow beam that crosses the ray
  between two points.
- **Not here.** A froxel volume (a 3D texture of the fog's light, lit per cell, with a history
  per view): the fog is evaluated along each pixel's ray, so a lamp's glow is not shadowed
  (neither by its own spot map nor by the sun's), a spot's cone is tested at one point of the
  stretch (a ray crossing the beam far from where it passes nearest the light misses the glow),
  and the sun's shadow in the fog is eight samples, which band on a long ray through a narrow
  beam. The froxel volume needs a 3D binding class on the bindless variant first. Volumetric
  clouds, a precomputed atmosphere, and a cloud layer's height or seed: every sky's
  clouds are the same noise.

## Probes

`Probe` in `src/lib.rs`; `ProbeGpu`, `crowded` and the CPU mirror of the weight in `src/views.rs`;
which probe holds which slot and which face is drawn next in `src/probes.rs` (`Captures`); the
capture view, `ProbeFaces` and the `probe_face` and `probe_prefilter` passes in `src/gpu.rs`;
`probes_around` and the `PROBE_FACES` lookups in `src/shaders.rs`.

- **A probe is a volume that captures its surroundings.** A `Probe` entity's pose places it: a
  sphere (`shape` 0) whose centre is the translation and whose radius the largest scale
  component, or a box (`shape` 1) whose half extents are the scale, turned with the entity. Its
  light is what the scene looks like from its centre, multiplied by `intensity`; `blend` is the
  share of the volume over which it fades.
- **The capture.** One face of one probe a frame: a view keyed to the probe, drawn first in the
  frame through the ordinary view passes (cull, raster, material resolve, shadows, lighting,
  see-through surfaces) at 128 × 128 with a quarter turn's field of view, near plane 5 cm, from
  the centre down the face's axis, turned by `face_turn`, the shaders' `face_basis`. It is taken
  lit before the tone map, with `PostFx::NEUTRAL` (no post-process volume, ambient occlusion,
  screen-space reflection or eye adaptation) and the lit debug view whatever the settings say;
  like a camera with a target it draws no overlay, strands or dynamic meshes. Its HDR image is
  copied into mip 0 of the face's layer, and after the sixth face `probe_prefilter` writes mips 1
  to 7 of the probe's six layers from mip 0, one dispatch a mip, 64 taps a texel on the sky's
  golden-angle spiral: mip `m` is the capture averaged over the cone of spread `m / 7`, so mip 0
  is a mirror's reflection and the last, one texel a face, the irradiance. The next frame's list
  points the probe at its layers. One view state serves every capture; a capture's next face
  looks another way, so no capture keeps a depth pyramid for occlusion culling. A capture sees the
  probes as every view does, its own included: a probe captured over and over gathers light that
  has bounced more than once.
- **When.** `update` 0 (the default) captures a probe when it appears and again whenever its
  centre moves; 1 once, when it appears; 2 over and over. One capture runs at a time, from the
  centre it started at; the next is the first probe due after the slot that finished last, so
  probes that capture every frame take turns. A change shows in a probe that captures every frame
  within twelve frames, one more for each other probe capturing every frame.
- **Storage.** One `Rgba16Float` array, `probe_faces`: 128 × 128 faces with 8 mips, six layers
  for each of 8 slots (layer = slot × 6 + face), 1 048 560 bytes a slot and 8 388 480 for the
  eight, made when the first probe appears and kept. The capture view adds its view state (a
  light grid and the cull lists) and, while the sun casts, four 256 × 256 cascade maps, plus the
  frame images of a 128 × 128 view. Slots go to probes in entity order and a probe keeps its slot
  while it exists; a probe without one, and one whose first capture has not landed, shows its
  `color`, its alpha how much of it covers the sky (0 by default, which leaves the sky).
  `render.stats` counts `probes`, `probes_captured`, `probes_left_out` (no slot) and
  `probe_faces_drawn` (0 or 1), and the capture view in `views`.
- **The rule.** At a point in the probe's own space, where it is the unit sphere or cube, `d` is
  the distance from the centre (a box's largest component), and the weight is
  `clamp((1 − d) / blend, 0, 1)²`: full in the middle, zero at the edge, and with `blend` at 0 full
  up to the edge. Where probes overlap both terms are averaged by weight, and the *coverage* is
  the largest weight; a stand-in's weight is multiplied by its alpha. A pixel takes at most four
  probes, the first in the list, which puts the smallest volumes first; `render.stats` counts in
  `probe_overflow` the probes four before them reach into, by the spheres around the volumes, so
  it errs high. `ProbeGpu::weight` and `probe_environment` are the rule on the CPU, which the unit
  tests measure; the shaders' one copy is `probes_around`.
- **What a surface takes.** The diffuse term is the probe's last mip around the normal, mixed
  over three faces as the sky's irradiance is; the specular is the probe along the reflected ray,
  at `roughness · 7` along its mips. The reflected ray starts at the surface and is followed to
  where it leaves the volume, and the probe is read in the direction from its centre to there
  (parallax): a box that fits a room shows each wall where it is, and a sphere is right at its
  centre and close to it. The lighting pass and the forward pass mix both terms towards the
  probes' by the coverage, through `environment_light`, and the reflection pass's `environment`
  takes the specular the same way; outside every probe both keep the sky. Strands take the sky.
- **Bindings.** The probe array is bound after everything else a pass binds: 13 in the unshadowed
  lighting variant and 18 in the shadowed one, 23 in the portable forward pass (21 of the
  bindless slot table), 10 in the reflection pass. On the portable variant the lighting pass
  then samples 12 textures of 16.
- **Tests.** GPU, three backends: in a room of glowing walls (red, green, blue in front, grey) a
  mirror ball 2 m from the centre of a box probe that fits the room shows, on all 448 of its
  pixels where the wall seen from the ball and the wall in the reflection's own direction from
  the centre differ, the wall seen from the ball, and on none without the parallax; a rough white
  ball in the middle of the room, lit by nothing else, is red on the side facing the red wall and
  green on the side facing the green one, and black without the capture; a red probe and a green
  one, each captured from inside a glowing shell, light a floor red over the one, green over the
  other, a mix between them and the sky past both, the largest step between neighbouring pixels
  15 of 255 (151 without the blend band); after a shell around a probe moves away, a probe
  capturing every frame turns from red to green and one captured once stays red; nine probes
  over one place count one left out and five in `probe_overflow`. Unit tests: the schedule's
  three policies, the slots and the turns; the weight's sphere, box, stand-in, bound and fade.
- **Not here.** The seam where two faces meet (a texel's four taps stop at the face's edge, as
  the sky's do); the overlay, strands and dynamic meshes in a capture; a probe per cluster of the
  light grid (every pixel walks the frame's list until it has four); probes past eight holding a
  capture; relighting a capture without drawing it again. A very rough surface in a box probe
  shows soft creases where its reflected rays leave the box through different faces: the lobe is
  read along one parallax-corrected direction. The capture's cost is a 128 × 128 view
  a frame while one runs, not timed.

## Cubemaps

`crates/luna-rhi` (conformance: `cube_texture_honours_a_cube_view`, `cube_view_is_sampled_by_direction`).

A cube is a six-layer 2D texture with a `ViewDimension::Cube` view; there is no separate cube
texture type, which is what both wgpu and Vulkan do underneath. Checked on wgpu and Vulkan: six
layers can be created, written face by face, viewed as a cube, and sampled by direction in a compute
shader (`texture_cube<f32>` with `textureSampleLevel`), and each direction reads its own face.

The renderer binds no cube view. Its cubes, the prefiltered sky and the probes' captured faces,
are layers of 2D arrays read with `textureLoad` ("Sky, atmosphere and fog", "Probes"), which the
bindless variant's unfilterable arrays can hold.

## Reflections

`crates/luna-renderer/src/gpu.rs` and the `ssr` pass in `src/shaders.rs` (ticket "screen-space
reflections in one march, resolve and combine pass"), the screen-space half of Flax's reflection
family. The other half, `ReflectionsPass` (cubemap probes), is the environment specular every
surface takes in the lighting pass ("Indirect light"), from the sky or the probes it stands in
("Probes").

- **Over the environment, not on top of it.** The lighting pass has already reflected the
  environment at every surface. Where a ray finds something on screen, the hit replaces that
  environment by the confidence `c` of the hit, as Flax lerps its screen-space result over the
  probes: the `ssr` pass writes `c · environment_brdf(f0, roughness, n·v) · (hit − environment)`,
  with the same `environment` function and the same weight the lighting pass used, and `ssr_add`
  adds that to the lit image. At `c` = 1 the pixel shows the hit times the share the surface
  reflects, and at 0 the environment, unchanged. `c` is `reflections` times
  `1 − travelled / reflection_distance`, so a hit at the reach shows the environment as the ray
  that went on past it does (a floor reflecting a wall 1.80 m away differs by 0.070, in linear
  light summed over the channels, between a reach a tenth past the wall and a reach a tenth short,
  where a reach four times as long differs by 0.693), times a fade over the last quarter of the roughness below
  `reflection_roughness`, reaching 0 at it, so a surface that crosses the limit does not step
  (0.085 from roughness 0.29 to 0.31 at the default limit 0.3, of 0.687 from 0.1). A ray
  that leaves the screen or finds nothing writes nothing; the alpha marks the pixels that were
  marched, so a miss is averaged and filtered with the hits around it. The environment taken away
  is the one before ambient occlusion: under occlusion a
  confident hit lands darker by what the occlusion removed (a code comment marks this).
- **One sample per frame, averaged.** The direction a pixel reflects is drawn from the surface's own
  GGX lobe, seeded by the pixel's position and the frame's index, so a smooth surface reflects along
  the mirror direction and a rough one spreads out — and every pixel gets a different sample. That
  is what happens with `reflection_temporal` above 0: the frames are averaged, and the average is
  the lobe's reflection. At 0 nothing averages, so the ray follows the mirror direction, the same
  one every frame, and the reflection is still; a sample that would dip below the surface takes
  the mirror direction too. Flax splits the same work into ray trace, resolve, temporal blur and
  combine; luna's resolve is one pass.
- **The resolve** takes the previous frame's reflections where *this* pixel's surface was, which the
  velocity buffer gives, and blends with a weight that holds up to a motion of a fiftieth of the
  view's height in one frame and falls to zero at a fifth of it (`motion_trust`, the rule
  temporal anti-aliasing uses), so a pan keeps averaging. A still reflector keeps its place in
  the history while what it reflects moves on, so the history is clamped to the reflections of
  this frame's 3 x 3 neighbourhood: the image of something that has left is not among them, and
  leaves no trail. A pixel that reflects nothing keeps nothing and has no say in a neighbour's
  clamp. Where a pixel has no history to use (its surface came in from outside the frame, moved
  too far, or the history starts with this frame) its sample is mixed with the samples of the
  3 x 3 neighbours on its own surface, those about as far from the eye (within a tenth) and
  facing about the same way: nine samples of the lobe instead of one, so a disoccluded region is
  not left at one sample of noise. The mix opens with the roughness and is fully open from 0.25,
  because a mirror's neighbours show other things, not other samples. What the resolve writes is
  the history, so the filtered frame is what the next one averages with. Two history images take
  turns, so the resolve never reads what it writes. The values are differences and signed: the
  clamp bounds each channel between the least and the greatest of the neighbourhood, negatives
  included, and a pixel whose ray missed holds 0. A surface that came in from outside the frame has no
  history there and keeps what this frame found. A camera cut or a resize empties the history, and
  the weight kept is forced to 0 until a frame has written one. A frame drawn without the resolve
  releases the two images, as the cascade maps are released: `render.stats` counts what the views
  hold in `history_images`.
- **What it marches.** It rebuilds the world position from the depth buffer, takes the normal from
  the G-buffer, reflects the view ray and walks it in world space in 24 even steps up to
  `reflection_distance`, comparing each step with the depth buffer's surface at its place on
  screen. The ray starts one pixel's span off the surface along the normal, because the depth
  buffer holds one depth a pixel and cannot tell a point nearer the surface than that from one
  behind it. The first step that finds the ray behind a surface is narrowed down: the stretch
  since the last step in front is halved five times, which leaves the last point in front and the
  first behind a 32nd of a step apart (1 cm at the default reach of 8 m). The first point behind
  is a hit when it is behind the surface, along the eye's ray through it, by no more than that
  stretch plus the 25 cm a surface is taken to be thick: a ray that crossed the surface's front
  is then on it to within the last halving. A point further behind went behind something nearer
  the eye, which says nothing about what the ray meets, and the march goes on. The depth buffer
  holds the front of a surface and nothing of what is behind it, so the one thickness is a
  guess: a ray that passes less than 25 cm behind an object's outline takes the outline's
  colour, and a ray that enters an object thicker than that from behind its outline misses it.
  A step that leaves the screen or passes behind the eye ends the march. A hit reads the lit
  image at its place, bilinearly.
- **Where the steps start.** While frames average (`reflection_temporal` above 0) each pixel
  starts at its own point of the first step, another one every frame, so what one frame steps
  over another finds. With nothing to average every pixel takes the same steps: a still
  reflection carries no grain, and an object thinner than a step (33 cm at the default reach) is
  stepped over along whole bands of the reflector instead of in grain.
- **Separate passes, on purpose.** `ssr` writes the difference into a buffer of its own, the
  resolve averages it, and `ssr_add` adds it to the lit image. Separating them is what lets
  `DebugView::Reflections` show the buffer directly and what the resolve works on without touching
  the image. In that view the pass writes what a surface reflects on its own, the environment
  before occlusion plus the difference, and runs at `reflections` 0 too, where it marches
  nothing and shows the environment alone; the sky is black.
- **Before anything see-through.** The three passes run right after `lighting`, and `ssr_add`
  writes the image every later pass takes as `hdr`. So the forward pass and the strands draw over
  a reflection as they draw over the surface that carries it — glass that lets a tenth through
  lets a tenth of the reflection through — and the copy a distorting surface bends holds it. A
  ray reads the lit opaque scene: a see-through surface, a strand and what a render-slot pass
  draws after lighting are in no reflection. Nor does a see-through surface take one: it takes the
  environment specular where the same surface opaque would also take the screen-space
  reflection.
- **The environment it replaces.** `environment` reads the sky along the mirror direction, not
  along the frame's sample of the lobe: the prefiltered sky is the lobe already, and reading it
  along a sample would put the sample's noise back into it. The roughness is a place along the
  prefiltered chain (`roughness · 5`, the first mip standing for 0.2 and the last for 1): a mirror
  reads `sky_colour` itself, which is exact where the prefiltered copy is 16 texels a face, a
  surface up to 0.2 mixes that with the first mip, and a rougher one reads the two mips around its
  place, so the blur grows with the roughness and never steps, and a satin finish keeps only the
  broad shape of the sky. A probe the surface stands in replaces that by its coverage, read where
  the reflected ray leaves the probe's volume ("Probes").
  That is what Flax and Unreal take from a captured environment. Off-screen *geometry* does not
  appear in a reflection, and a reflection of the reflector itself is limited by the depth
  buffer's one layer.
- **Not here.** A march through the depth pyramid, which is what Flax takes its steps on: the
  24 steps are even in world space, so a longer reach means longer steps. A resolve that reuses
  the neighbours' rays weighted by the surface's BRDF, as Flax's does with one to eight of them.
- **Tests.** Null backend: one pass, after `lighting`, before `tonemap`, only while asked for, and
  `ssr_add` before `behind_copy`, `forward` and `strands`; `ssr_resolve` exactly between `ssr`
  and `ssr_add`, and only while `reflection_temporal` is on. GPU on all three backends, in linear
  light where a value is quoted: a white mirror wall under the atmosphere shows the sky as the sky
  is, 0.00 of 255 off it on average, with screen-space reflections off and on; a gold ball's
  reflection has 0.35 of a chrome ball's blue over red, off and on; a floor reflecting a wall
  1.80 m away differs by 0.070 between a reach a tenth past the wall and one a tenth short, where
  a confident hit differs by 0.693, and by 0.085 between roughness 0.29 and 0.31 at the limit 0.3,
  of 0.687 from 0.1; a mirror ball behind a black pane of alpha 0.9, written without a tone curve,
  gains 0.109 from the environment bare and a tenth of that through the pane; a metallic ball
  beside a red one gains up to +201 red on the shoulder facing it when reflections are turned on,
  every changed pixel on the shiny ball. Through `DebugView::Reflections` — the buffer, not the
  exposed image — a lone metallic ball's 832 covered pixels all hold sky blue, the same with
  reflections off but for one pixel of its outline. The temporal resolve is measured through the
  same buffer, on a rough metal floor reflecting a glowing ball, where rays do hit: its
  frame-to-frame change falls from 37.5 to 4.5 out of 255 with 90% of the history kept, and a
  rough wall whose every ray misses does not change at all, sampled or not. The same scene
  measures the rest: the first frame with no history carries a grain of 4.4 where one sample a
  frame carries 15.7; under a camera crossing ten pixels a frame at 480 the averaged grain is 5.9
  against 13.6 sampled; a ball rolling over a still mirror floor leaves 199 pixels of trail
  beside an image of 6405; of the 6296 pixels of a still mirror floor that show the ball, none
  is one whose mirror ray passes the ball by more than a tenth of its radius. A mirror floor
  shows the line between the two colours of a wall on row 189 of 256 where its mirror image
  lies on row 190.2.

## Directional shadows

`crates/luna-renderer/src/gpu.rs`, with the box fitting in `src/debug_draw.rs::sphere_shadow_view`
(added with the ticket "Directional shadow map").

- **Settings.** A shadow's settings are the fields of the light that casts it. On
  `DirectionalLight`: `cast_shadows` (on by default), `shadow_strength` (1 by default: 1 takes
  all of the light away where it is blocked, 0 casts none), `shadow_bias` (meters of depth offset
  added to the automatic one, 0 by default), `shadow_distance` (how far from the eye the shadow
  reaches, 40 by default), `shadow_fade` (the share of that distance over which it fades out, a
  tenth by default) and `shadow_blend` (the fade between cascades, below). `SpotLight` has the
  first three. A light casts while `cast_shadows` is on and its strength is above 0, so a sun or
  a spot that sets nothing casts a shadow, and a scene file or a script that leaves the fields
  out gets the same. The sun's shadow is the one drawn; without a sun that casts, the view casts
  no directional shadow. No setting group has a shadow field and no volume blends one.
- **The frame's budget.** `RenderSettings::shadow_map_size` (2048 by default, from 16 to 8192)
  is the side of each cascade map in texels and `RenderSettings::shadow_cascades` (4 by default,
  from 1 to 4) how many cascades the range is split into. They are what a frame may spend rather
  than what a light looks like, so they are the renderer's. A view drawn into a texture takes
  the smaller of `shadow_map_size` and twice the texture's longer side, rounded up to a power of
  two: a cascade's map is between one and one and a half times as wide as the view is at the far
  end of the cascade's range, so at twice the view's pixels a texel is about as wide as a pixel
  where the cascade's range starts and narrower from there on, and a larger map holds detail the
  view has no pixels to show. A view into a 256 x 256 texture holds 512² maps, 4 MiB for four
  where the main view's are 64 MiB.
- **Cascades.** One map cannot be sharp near the eye and long at once, so the range is split and
  each slice gets a map of the same size: the last cascade ends at `shadow_distance` and each one
  before it at half of where the next one ends, so four end at an eighth, a quarter, a half and
  all of it, each reaching twice as far as the one before it and about half as dense. The first
  of four is eight times denser than a single map over the whole range; the last is at least as
  dense as that map. Every boundary is a fraction of `shadow_distance` alone, never of the scene's
  contents, so nothing jumps when geometry enters or leaves. The range is never taken as shorter
  than 0.8 m, so the first of four cascades is at least 10 cm long. The view block and the
  lighting have four places whatever the count: the places past the last cascade repeat its
  transform, its split and its map, so no shader knows how many there are.
- **Maps.** One `Depth32Float` texture per cascade and view, kept between frames. A view holds
  them only while it casts the sun's shadow and gives them back when it does not, or when the
  size or the count changes, which makes new ones: four of 2048² are 64 MiB. `render.stats`
  reports `shadow_maps`, and `render.frame.describe` lists each map with its size.
- **The sun's casters.** Each camera view runs one more cull chain for its sun, in a frame that
  redraws its cascades and in no other, and every cascade draws that one list. It is the camera's
  chain -- `shadow_instance_cull`, `shadow_bvh_*`, `shadow_cluster_cull`,
  `shadow_finalize_args`, `shadow_expand`, after `shadow_clear` zeroes its counters -- with a
  view block of its own (`ViewState::sun_view`, written in the frames that redraw): the camera's
  block with other planes, budgets and switches. Its planes are the box in the light's frame around
  every cascade's box (`sun_cull_planes`): the four sides and the far end, each the farthest of
  the cascades' own, and nothing towards the sun, since anything between a cascade and the sun
  can shadow it. It runs the first pass only, with no depth pyramid (`budgets.y` 0: the camera's
  pyramid says nothing about what the sun sees, though a texture is still bound) and no cone
  test (`extra.y` 0: a cluster facing away from the camera may face the sun). Its level-of-detail
  cut is the camera's -- the eye and the projection scale in its block are the camera's -- so what
  casts is cut as what receives, and a caster out of the camera's view is cut by its distance from
  the camera's eye. It routes by material as the camera's cull does: the opaque range and the
  cutout range, drawn by the two pipelines below, and no blended cluster. So a caster the camera
  cannot see casts: one outside its view, one facing away from it, one hidden behind another
  surface. The chain shares the camera's node queue and cluster work, which the scene sizes, and
  has its own counters and indirect arguments (`sun_counters`, `sun_args`).
- **The sun's lists and their memory.** `sun_visible_clusters` and `sun_visible_triangles` hold a
  quarter of `max_visible_clusters` and `max_visible_triangles` (`SUN_LIST_SHARE`, a constant):
  at the default budgets 262 144 clusters of 16 bytes and 4 194 304 triangles of 4 bytes, 4 MiB
  and 16 MiB, so 20 MiB per camera view with shadows -- the main view and every view into a texture
  that casts the sun's shadow, each running its own chain -- beside the camera's own 84 MiB (20 MiB
  of clusters with the blended list, 64 MiB of triangles). They are transient: a frame whose
  cascades are kept runs no chain and creates neither. The view block, counters and arguments a
  view keeps are 1 KiB. What is past the budget is dropped and counted: `render.stats` reports
  the main view's `shadow_visible_clusters`, `shadow_visible_triangles`,
  `shadow_dropped_clusters` and `shadow_dropped_triangles`, from the last frame that ran the
  chain, read back without waiting as the camera's are.
- **The fit.** A pixel picks its cascade by its distance from the eye, so what a cascade has to
  hold is the part of the view between two spheres around the eye, its two splits. `scene_shadow_view`
  takes the smallest sphere centred on the view's axis that holds that part, and
  `sphere_shadow_view` draws the map's orthographic box around it, a hundredth larger for the
  texels the filter reads around a point. With θ the angle between the view's axis and its corner
  rays, a cascade from `from` to `to` has, when `2·to·cos²θ ≤ from + to` (a wide view), the sphere
  through its four far corners: centre `to·cosθ` along the axis, radius `to·sinθ`. A narrower view
  needs the sphere through its near corners as well: centre `(from + to) / (2·cosθ)` along the
  axis, radius `√(centre² − from·to)`. The lens is read off the rows of the camera's matrix without
  the temporal jitter, never by unprojecting, so a camera far from the world's origin gets the
  same sphere every frame. Each map's depth is 0 nearest the light.
- **The texels lie still.** The sphere's radius depends on the range and the lens alone, and the
  light's frame turns with the sun alone, so a texel has the same size and the same direction
  wherever the camera stands and whichever way it faces. The box's middle is rounded to a whole
  texel across the light's plane, so the map moves over the world a texel at a time and a caster
  that has not moved is drawn into the same texels: a shadow's edge does not crawl as the camera
  moves or turns. The grid is laid again when the sun, the field of view, the aspect,
  `shadow_distance`, the cascade count or the map size changes.
- **Density.** A map's side is 2.02 times the sphere's radius over `shadow_map_size` texels, 2048 here. A view 60° tall
  and 16:9 has θ = 49.7° and is wide for every cascade, so a cascade ending at `to` is `1.54·to`
  across: with `shadow_distance` 40 the four maps are 7.7, 15.4, 30.8 and 61.6 m across and a
  texel is 3.8, 7.5, 15 and 30 mm. A box drawn tightly around the same part of the view would be
  smaller for some suns — down to about two thirds of that side at this lens, with the sun
  shining across the view — but its texels would change size with every turn of the camera, which
  is what the sphere is for.
- **Passes.** `scene_shadow`, `scene_shadow_far`, `scene_shadow_c2` and `scene_shadow_c3`, as
  many of them as there are cascades, after the sun's cull chain and before `lighting`: the sun's
  list, drawn depth-only from the sun into each cascade's own map, once. All four matrices ride in the view uniform, so no map
  needs a binding of its own: each cascade draws through its own entry point (`shadow_vs`,
  `shadow_far_vs`, `shadow_c2_vs`, `shadow_c3_vs`) and each pass sets its own pipeline. A pass
  draws the opaque range of the list through a pipeline with no fragment stage and the cutout
  range through a second one (`shadow_cutout_vs` and its siblings, then `shadow_cutout_fs`) whose
  fragment stage drops what the raster pass's cutout stage drops, by the same function
  (`cut_away`, the `CUTOUT` part): the base colour's alpha, the material's times its image's,
  under the material's cutoff. The two pipelines share one set of bindings, the raster pass's:
  the geometry, the material table and the material images (the texture array and its sampler on
  the portable variant, the global arrays on the bindless one). On the portable variant that is
  eight storage buffers seen by each stage, which is as many as a stage may have. The second draw
  is recorded only while an instance is drawn with a material whose row says cutout, the
  test the cull routes by; a frame with no cutout records one draw per pass. A frame that writes a
  material row redraws the kept cascades, so a changed cutoff or image shows in the next frame.
  Swapping a
  per-cascade uniform between draws in one command list is not something this renderer can do — a
  resource's contents are fixed once recording starts. Both faces are drawn so the nearest surface
  wins the depth test — culling front faces would store the far side of a closed mesh and shadow
  nothing. The view uniform carries each
  cascade's `scene_shadow_from_world` and `scene_shadow` (the sun's shadow strength, the share
  of a cascade that fades into the next, one texel in meters, the sun's extra bias) plus
  `scene_shadow_split`, the distance at which each of the four ends, and the share of the range
  the shadow fades out over in `sun_colour.w`.
- **Casters in front of a box are flattened onto it.** A cascade's box starts at the slice of the
  view it is fitted to, but what shadows that slice may stand anywhere between it and the sun.
  The cascade vertex stage clamps such a vertex to the front of the box instead of letting it be
  clipped: it is nearer the sun than every receiver in the box either way. The clamp is per
  vertex, so a triangle reaching from in front of the box deep into it reads nearer than it is
  between its corners.
- **Casters outside the cluster lists.** Dynamic meshes, strands and the overlay's casters (a
  debug triangle, line or batch drawn with `cast_shadow`) are in no cluster list, so each cascade
  pass draws them after its cluster draws, depth only, through pipelines of their own made the
  same way (no fragment stage, both faces, `Less`, the same front clamp through the shared
  `cascade_clip`): each kind's shader carries one vertex entry point per cascade and one for an
  atlas tile, generated from the function that places its vertex in the world, and binds only the
  view and its own buffers, never a map. A strand's ribbon is turned across the sun's direction.
  Only the main view's casters draw: a view into a texture has no dynamic meshes, strands or
  overlay of its own.
- **The maps are redrawn only when they would change.** A frame skips the sun's cull chain and
  every cascade pass and reads last frame's maps when it wrote no instance, no mesh and no
  material row to the GPU, no other caster changed where the cascades reach, the maps have been
  drawn before, and what they were drawn from is the same: each cascade's transform and lanes (`scene_shadow*_from_world`, `scene_shadow*`,
  `scene_shadow_split`, `sun_direction`, which carry the sun's direction, distance, strength,
  fade and bias), the casters' level-of-detail inputs (`viewport.zw`: the projection scale and
  the threshold), the maps' side and their number. A material row counts because it decides
  whether its surfaces cast: an opaque material edited to a blended one stops casting in the frame
  of the edit. Nothing else in the view block feeds a map -- not the camera's own projection, its
  jitter, the lights or probes. A cascade's box snaps its depth to a texel as it snaps its
  other two axes (half a texel deeper each way to keep the sphere inside), so a camera that moves
  less than a texel of the finest cascade, any way, gives the same transforms and keeps the maps.
  While it does, the maps hold casters cut at the level of detail of the frame that drew them; the
  camera's cut moves by no more than that texel's worth of eye. A stale shadow is worse than a
  repeated pass, so anything else redraws. A dynamic mesh its owner writes counts as changed
  geometry for the maps its bounds reach: its bounding sphere where it was and where it is is
  tested against the planes the sun's cull uses, so one written where no cascade reaches redraws
  none. A change to the strands drawn, a slot pass that binds a strand's positions buffer, a
  change to a strand's `GpuBuffer` or its data, and a change to the overlay's casters redraw every
  map. A dynamic mesh not written, strands that stay still and an overlay drawn again the same
  redraw nothing. `render.stats` reports `shadow_passes`, one for each cascade in a frame that
  redraws and none in one that does not.
- **The seams are ramps.** `DirectionalLight::shadow_blend` (0.1 by default, 0 cuts, at most 0.9)
  is the share of a cascade's own range over which it fades into the next one: `cascade_of` returns
  the cascade and how far into its band the point sits, and `light_visibility` mixes the two
  cascades by that weight. The width is a share of the range rather than meters, so it scales with
  `shadow_distance` and needs no per-cascade arithmetic. It rides in `scene_shadow.y`. Where both cascades
  hold the same casters and the filter hides the density difference the fade changes no pixel; it
  shows along a shadow edge inside a band, where the coarser cascade is twice as soft.
- **Lighting.** A second lighting variant (`lighting_scene_shadowed`) binds all four maps after the
  post-FX block. `cascade_of` picks the cascade by the pixel's distance from the eye, and the
  sun is scaled by the share of a 4 x 4 texel filter whose casters are not in
  front of the receiver. A point its own cascade's map does not hold is answered by the next
  cascade that holds it, and is lit only when none does; where no caster wrote depth it is lit.
  The bias is automatic: the receiver is moved 1.5 texels along its normal, and two texels of
  depth are divided by the cosine between the normal and the light, held above 0.05, before they
  are converted to depth (`scene_shadow_from_world`'s third row is linear in world space, so one
  world unit along it is that row's length). `shadow_bias` adds meters to that and is 0 by
  default, because a constant hides the shadow of whatever is thinner than it: with the first
  cascade's 3.8 mm texel a slab 3 cm thick shadows the floor beside it, which 5 cm of constant
  bias would remove whole.
- **Where shadows end.** `light_visibility` mixes the sun's shadow towards lit over the last
  `shadow_fade` of `shadow_distance` (a tenth by default; 0 ends it without a ramp), by the
  point's distance from the eye, and tests nothing past it.
  The last cascade's map reaches further than the range it is fitted to — its sphere holds the
  whole view out to the range, and the map is the square around that sphere — so it is the range
  and not the map's edge that ends the shadows.
- **Spots and point lights.** A spot that casts draws into a tile of the shadow atlas the renderer
  owns, and a point light into six, with its own `shadow_strength` and `shadow_bias`, so a sun and
  a local light can differ in both in one frame; it needs no sun ("Local light shadows").
- **Not here.** **A blended surface
  casts no shadow**, however much or little it lets through: the cull reserves no triangle for
  a blended cluster, so it is in no shadow pass ("A cluster's path is settled when it is
  culled"). That is a decision, not a gap: Flax casts a solid shadow where a blended material's
  opacity passes a threshold, which darkens the floor behind a pane as a wall would, and a
  shadow thinned by the surface's alpha is not built. A cutout casts the shadow of what is
  drawn of it ("Passes"). Point lights cast none, and a directional light that is not the sun
  casts none.
- **Cost and tests.** A frame in which no light casts adds no pass, no texture and keeps the plain
  lighting pipeline. Null backend: four depth passes only while the sun casts, after the sun's
  cluster cull and expand and before lighting, with no second cull pass for the sun, and none
  once `cast_shadows` is off; a frame that changed nothing runs no pass of the sun's chain and
  draws no cascade, and one whose caster moved runs both again; a camera moved a few micrometres
  every way, the sun's axis among them, draws no cascade and culls nothing, and one moved a meter
  draws all four; the maps
  are held only while the sun casts, and new ones enter their first frame undefined; a view into a
  48 x 24 texture holds 128² maps beside the main view's 2048², both follow a smaller
  `shadow_map_size`, and `shadow_cascades` is how many maps a view holds and how many passes it
  draws; the sky is prefiltered again when another light becomes the sun. Null backend: a bright sun
  that casts none stays the sun, the sky is not made again when a dimmer light that casts
  comes, and no cascade is drawn or held. CPU: the sun is the brightest directional light
  whether or not it casts, in whatever order the lights arrive, and the lower entity id of two
  as bright; the shadowing spot is the brightest spot that casts. CPU: the fitted map is finite under an infinite reverse projection,
  contains both balls of the test scene, and puts the far one deeper along the sun than the near one.
  GPU (three backends with `--features vulkan`): a near ball darkens 225 pixels of the one behind it, never brightens a pixel,
  leaves the sky alone, and — with nothing to cast onto — changes no pixel of the same ball alone
  (no self-shadow acne). At the settings the renderer starts with, a slab 3 cm thick on a floor
  shadows 358 pixels of the floor beside it under the sun, and 432 under a spot two meters away
  whose range is forty, with no other pixel darkened; a spot whose cone is a quarter turn either
  side of its axis casts a blocker's shadow. The same slab as a pane that lets 95 percent
  through darkens no pixel under the sun or under the spot, and the opaque slab stops casting
  in the frames after its material's alpha is set to 0.05. A square half a meter across, 50 cm
  over the floor, drawn with a 4 x 4 checker whose light cells are holes at its cutoff, shadows
  328 to 341 of the 576 pixels the whole square shadows under the sun and 626 to 630 of 1194 under
  a spot; lowering the cutoff below the holes' alpha makes the next frame's shadow the whole
  square's, with the camera still. Null backend: each shadow pass records one draw while no
  instance is drawn with a cutout, two while one is, and one again once its cutoff is 0. A dynamic
  mesh, a strand and an overlay caster each over a floor shadow it under the sun, a spot and a point
  light, more than 60 pixels darker than with shadows off (182, 1324 and 182 under the sun; three
  backends); the redraw rules for them are tested on the null backend ("Dynamic meshes",
  "Strands", "Debug draw overlay"). For the cascades: the same pair is shadowed with `shadow_distance` 40, 20,
  10 and 6, which put it inside the first, second, third and last cascade in turn, and darkens 225,
  227, 227 and 226 pixels — the same shadow at four densities, each drawn with its own transform. A
  ball past the first three splits and inside the range is shadowed by the last cascade alone, 135
  pixels, which is 0 with another cascade's transform reaching it. With the range set short of
  that ball no pixel of it is shadowed, and a point half-way through the last tenth of the range
  reads between lit and shadowed (666 lit, 573 there, 77 in full shadow). CPU: the first cascade's texel is at least 7.5 times
  finer than a single map over the whole range, and each cascade is at least 1.9 times as coarse as
  the one before it. For the fit: for suns from
  five directions, points on the middle and the corner rays of the view, at a cascade's start, at
  0.7 and 0.9 of its split and at the split, land inside that cascade's own map; walking the whole
  range in four hundred steps along the middle, two corners and an edge of the view, every distance
  is picked by exactly one cascade and lies inside that cascade's map, also for a sun along the
  axis of a camera rolled so the view's corners lie on the map's own axes, where the box has
  nothing to spare. For the stillness: a camera moved without turning, by a centimeter or a
  kilometer, leaves every cascade's texel the same size; and for cameras a fraction of a texel
  apart, a walk apart and turned three ways, three fixed points of the world keep their place
  within a texel of every cascade to a fiftieth of a texel; a camera moved a thousandth of the
  first cascade's texel along each axis, along the sun and along all three gives every cascade
  the same transform, bit for bit; the sun's box holds every corner of every cascade and every
  point a kilometre towards the sun from one, and nothing 100 m past the far end or beside it.
  GPU: a long lens looks at a wall 22 m
  away with a small ball in front of it and creeps forward four millimeters at a time; over five
  stops no pixel's shadow swings by more than 24 of 765 (the widest swing is 7) — a box hugging the slice, whose
  texels slide under the casters, makes 105 of the 96² pixels flicker by up to 292; each of those
  moves crosses a texel of the first cascade, so each redraws the four maps. A pair only the near cascade of a 48 m range reaches is drawn pixel for pixel as a
  6 m range draws it with its last cascade alone, 118 pixels shadowed, since at that camera's wide
  angle both are fitted to the same sphere. GPU: a tall caster far ahead of the camera shadows the ground at its feet; a
  still scene stops redrawing its cascades, also while the frame is jittered, and a caster that
  moves takes its shadow with it; a shadow edge inside a fade band differs between a fade of 0
  and one of a half; a spot light casts a shadow with and without a sun and away from the middle
  of its cone, and its shadow does not darken a point light. A sun and a spot with no shadow
  field touched each cast a shadow, apart from one another, and neither does with `cast_shadows`
  off, which shades as a strength of 0 does; with one of the two at half strength its shadow
  reads between none and all while the other light's keeps its own. The pair is shadowed alike
  with one, two, three and four cascades, and the cascades view shows none past the last. Of two
  suns the brighter one that casts is the one whose shadow is drawn, whichever was spawned first.
  GPU, for the sun's own casters, at 256² with the ball and the pillar drawn at a 0.25 px cut so
  they are many clusters: a ball lit from the side shadows 4245 pixels of ground seen from either
  side of its shadow, with the camera's occlusion and cone tests on or off (the camera's list cast
  3984 to 4109 with them on, the part of the ball facing away from the camera missing); a pillar
  behind a wall shadows 791 pixels of ground past the wall's end, as many as with occlusion culling
  off (357 from the camera's list), and changes no pixel with the shadows off; a ball behind the
  camera shadows 14 897 pixels in front of it and changes none with the shadows off, and the sun
  lists more clusters with it than without (none from the camera's list). With the camera's
  cluster budget twice what it lists of a ball seen from the front, the camera drops nothing and
  the sun, listing the whole ball, keeps its quarter of the budget and counts the rest dropped;
  `render.stats` reports the same count without waiting.
  Measured on the build machine (release, 1024², 400 balls on a ground under the sun, one frame
  from `update` to the read-back, averaged over 200): on a frame whose cascades are kept the sun's
  chain costs nothing, 0.48 to 0.52 ms on Vulkan and 0.38 on WebGPU, against 0.43 to 0.56 and
  0.37 before it; on a frame whose cascades redraw, with the balls cut finely (255 thousand
  triangles in the camera's list, 590 thousand in the sun's) it costs 0.06 to 0.13 ms on Vulkan
  (0.60 to 0.67 against 0.54) and 0.12 on WebGPU (0.66 against 0.54), and at the default cut
  (70 thousand and 130 thousand) 0.05 ms on WebGPU and less than the run-to-run spread on
  Vulkan.

## Local light shadows

`ShadowAtlas` and `tile_view` in `crates/luna-renderer/src/gpu.rs`, `Lights::assign_tiles` in
`src/views.rs` and the `local_shadows` part in `src/shaders.rs`.

- **The atlas.** One `Depth32Float` texture of 4096 x 2048 texels that the renderer owns, not a
  view: eight tiles of 1024² (`ATLAS_TILE`), four across and two down (`ATLAS_COLUMNS`,
  `ATLAS_ROWS`), 32 MiB. It is held while a light holds a tile and given back with the last one,
  so a frame in which no local light casts has no atlas and no tile pass. The budget is these
  constants, not a setting. A spot takes one tile and a point light six, a block of three tiles
  across and two down (`POINT_FACE_TILES`), so the atlas holds eight spots, or one point light and
  two spots, at once. `render.frame.describe` lists it as `shadow_atlas`.
- **Who holds a tile.** A spot or point light competes while it casts (`cast_shadows` on,
  `shadow_strength` above 0) and its range, as a sphere around it, touches the frustum of some
  view: the main view's or a view into a texture's, a pixel wider than drawn. The competitors,
  both kinds in one ranking, are ranked by how large the reach looks from the nearest view that
  sees it, the range over the distance from that view's eye, and of two as large the lower entity
  id first; the light list's order plays no part, so removing a light changes no holder. Down the
  ranking each competitor is in while the atlas has as many tiles left as it takes. A light that
  held tiles keeps the same ones while it stays in, so what is drawn in them stays good while
  others come and go. A newcomer spot takes a free tile of the first column, then of the last,
  then of those between, so spots leave a block free; a newcomer point light takes the free block
  furthest right. A point light that is in but finds no free block is left out, and the ranking
  is walked again without it, so the lights below it still take tiles. shortcut: holders never
  move, so two spots left in the first and last columns keep a point light out while six tiles
  are free; move a spot's tile when a scene shows it. `render.stats` reports `shadow_tiles` (held,
  six for a point light), `shadow_tile_passes` (drawn this frame) and `shadow_casters_left_out`
  (competitors with no tile).
- **The record carries the tile.** The fourth lane of a light's shadow vector is one more than
  its tile, or the first of a point light's block, 0 for none, written when the assignment
  changes it; nothing else is stored for the shadow. The tile's projection is a function of the
  record and the face (`shadow_face`, `shadow_face_matrix`). A spot's one tile looks down the
  cone's axis, half the field of view the outer angle and never more than 80°. A texel's width
  grows with the tangent of half that view, so a cone wider than 160° casts its shadows inside
  those 160° and none in the rim outside them. A point light's six look down +X, −X, +Y, −Y, +Z
  and −Z, left to right along the block's top row and then its bottom one, each a quarter turn
  wide and four texels more on every side (`POINT_FACE_TAN`, the guard band below). Each has its
  far plane at the range and its near one 5 cm from the light.
- **Seams.** A point light's faces meet along the diagonals of the cube around it, and the 4 x 4
  filter reads two texels past the one the surface falls in. Each face is drawn four texels past
  its quarter turn, so for any direction the lookup gives that face, all sixteen taps are in its
  own tile: what lies past the seam is drawn there too, from the same light. A shadow edge
  crossing the seam at 45° shows no step larger than the filter's own: measured along the rows of
  a frame twelve centimetres across with a black sky, the largest step between neighbouring
  pixels is 45 of 765 within four pixels of the seam and 48 in the 24 beside it on either side,
  where the face looking along +X, which sees the edge at a shallower angle to its texels, makes
  steeper steps than the face looking down; drawn exactly a quarter turn wide, the taps past the
  edge clamp to it and the step at the seam is 72. Each tap finding its own face would
  answer the same seam with a face choice and a projection per tap, sixteen of each per lookup;
  the guard band costs one, and eight of the 1024 texels across a face.
- **Drawing a tile.** Each tile has a view block of its own (`tile_view`): the face's projection
  as `clip_from_world`, the planes of that frustum (four sides and the far end at the range), the
  light's position as the eye, the level of detail of 1024 texels across the field of view at the
  renderer's `lod_threshold_px`, the light's range (`tile_reach`), and the budgets and switches of
  the sun's chain. The frame's first view runs, for each tile it draws, the sun's chain with that
  block -- first pass only, no depth pyramid, no cone test, routed by material with no blended
  cluster listed -- lending its own node queue and cluster work, through counters, arguments and
  lists every tile uses in turn; the lists are a quarter of the camera's budgets, as the sun's,
  and exist only in a frame that draws a tile. A caster no camera sees casts. The tile's pass
  loads the atlas, sets the viewport and scissor to the tile, empties it with one triangle at the
  far end written whatever the texels held (`shadow_tile_clear_vs`, compared `Always`), and draws
  the opaque and cutout ranges through `shadow_tile_vs` and `shadow_cutout_tile_vs`, which project
  with the bound block's own transform, so one entry point serves every tile, a point light's six
  faces among them. Dynamic meshes, strands and overlay casters follow through their own tile
  entry points (`dynamic_shadow_tile_vs` and its siblings, "Directional shadows"), a strand's
  ribbon turned across the direction to the light. A tile stores the distance from the light along
  the axis it looks down over its range, which is linear where a perspective depth is not.
- **Kept tiles.** A tile is drawn again when its view block differs from the one it was drawn
  with -- its light moved, turned or changed its cone or range, or the level of detail changed --
  and in a frame that wrote an instance, a mesh or a material row, or changed another caster
  where the tile reaches, the rule the cascades are kept by: a dynamic mesh written where its old
  or new bounding sphere meets the tile's planes, or any change to the strands or the overlay's
  casters. A new atlas, and a tile nobody held, hold nothing and are drawn by whoever takes them. No
  camera is in the block, so the views of a frame share every tile and a moving camera draws none.
- **The lookup.** `local_visibility` reads the light's tile from its record and builds the
  tile's frame from the record as the renderer does. It moves the receiver out along its normal
  by 1.5 texels at its distance from the light (along the axis the tile looks down), plus the
  error the camera's level-of-detail cut allows there (`lod_threshold_px` times the distance from
  the eye over the projection scale). For a point light it then takes the face of the moved
  point's dominant axis, and that face's tile in the block. It projects the point, and applies
  the cascades' 4 x 4 filter inside the tile, clamped to the tile's edge,
  with their slope-scaled bias taken with the texel where the receiver stands (a twentieth as wide
  two meters from a light whose range is forty) and the light's `shadow_bias` on top. The slack is
  there because a tile's casters are cut at the light's level of detail and the receiver at the
  camera's, and a coarser cut of a rounded surface lies inside a finer one: without it a spot
  aimed at a ball, which it cut finer than the camera did, darkened 231 of the ball's pixels with
  nothing in its way. Only the light the tile was drawn for is darkened by it.
- **Who reads it.** The lighting pass, in its shadowed variant (`lighting_scene_shadowed`, the
  binding after the probes', 15 on the portable variant): a frame in which a local light holds a
  tile and no sun casts takes that variant with the cascades' placeholders. The forward pass, as
  its last binding (after the material images on the portable variant, after the bindings the
  bindless one keeps in slots), shades each spot or point light that holds tiles under its shadow
  and a transmitting surface's far side under the far side's; its portable fragment stage then samples eight of the
  sixteen textures a stage may. The strand pass, after the four cascade maps (binding 12 on the
  portable variant), shades each spot or point light under its tiles. A frame with no atlas binds a 1 x 1 placeholder, which reads as
  lit.
- **Not here.** Every tile has one size, so one point light and two spots fill the atlas: a
  larger atlas, or tiles sized by how large a light looks, is the step when a scene needs more. A
  far light is not drawn less often, and no second atlas caches static geometry. A frame that writes an instance, a mesh
  or a material row draws every held tile again, wherever the write was.
- **Tests.** CPU: the casters whose reach looks largest hold the tiles in whatever order they
  arrive, the lower entity id of two as large, and a spot that casts none or that no view sees
  holds none; a caster keeps its tile while an unrelated light leaves (and no record is written),
  while a larger caster comes and pushes the smallest out, and while a holder stops casting and
  the largest left out takes its tile; a point light keeps its block of six, three across and two
  down, while two spots fit beside it, a third is left out, one that ranks above it pushes the
  lowest spot out and a holder that stops casting lets the next spot in; a second point light
  finds six tiles too many and the spots below it take the two left, and a point light that ranks
  first but finds no free block between two spots in the outer columns is left out and counted
  while a spot below it takes a tile. Null backend: three spots each draw a tile after its own
  cull chain and before the lighting, and a still frame draws none; turning one draws its tile
  alone, a caster that moves draws all three, and spots that stop casting give their tiles and
  then the atlas back; ten spots that a view sees and one it does not hold eight tiles with two
  counted out, frame after frame, and a lamp that comes and goes draws no tile; a view into a
  texture and the main view share two tiles drawn once; a point light draws six tiles after six
  cull chains, two spots fit beside it and a third is counted out, and moving the point light
  draws its six again and nothing else; a dynamic mesh written inside a spot's tile draws it, one
  written a kilometre away draws none. GPU (three backends with
  `--features vulkan`): three spots, red, green and blue, over three balls cast their own shadows
  in one frame, darkening 202, 316 and 203 pixels of their own light at 192², none of either
  other light's, and each shadow is the same with the other two on; a see-through pane under a
  ball shows the spot's shadow on 95 of its 818 lit pixels, and a point light's in the same
  place; a point light at the middle of six walls in turn, one down each axis, shadows 1468 pixels
  of each behind a ball and none with the ball gone; the seam measurement above; the spot's tests under "Directional
  shadows" -- with and without a sun, away from the cone's middle, a cone a quarter turn wide, a
  slab 3 cm thick, a cutout's holes, a blocker in its first frame out from behind another, a point
  light left whole -- hold with the atlas.

## Motion vectors

`crates/luna-renderer/src/gpu.rs` and the `velocity` pass in `src/shaders.rs` (ticket "a velocity
buffer from the previous frame's transforms"), the first half of the temporal family.

- **When.** No setting turns the pass on: whatever reads it records it, so a frame that reads
  none pays nothing. It is one compute pass and one `Rg32Float` image per view, recorded for
  motion blur, the temporal resolve, the reflection resolve, and the debug view
  (`DebugView::Velocity`), so the map can be looked at without any effect consuming it. `render.stats` reports
  `motion_vector_passes`, the views that recorded one, the main view among them.
- **What it reads.** The inputs were already uploaded every frame: the visibility buffer gives the
  pixel's instance slot (through `visible`), the depth buffer gives its world position (the same
  reconstruction the lighting pass does), and `InstanceGpu.prev_world_from_local` — kept for the HZB
  — gives where that instance was. A slot that moved holds the old transform for one frame and then
  catches up, which is exactly the "moved once, then stopped" behaviour a velocity needs.
- **What it writes.** `current_ndc − previous_ndc`, in NDC: y points up and the whole width is two
  units. Every consumer converts it the same way, with `motion_pixels` (x times half the width, y
  negated times half the height), and the pixel a surface was at is this pixel minus that. The
  path goes through local space (`transpose(normal_from_local)` is `inverse(world_from_local)`, so
  no matrix is inverted per pixel), which also makes an animated mesh's deformation visible. A
  dynamic mesh writes its own motion over its pixels in the `dynamic_motion` pass that follows,
  from last frame's vertices ("Dynamic meshes"), and a strand in the `strand_motion` pass after the
  strands, from its positions and transform of the frame before ("Strands"). A sky
  pixel is the point at infinity along its ray (a direction, w = 0): it moves when the camera
  turns and reads zero when the camera only travels. The previous frame's projection is kept whether or not occlusion culling is on.
- **Why not an MRT.** Writing velocity from the raster pass would need a second raster pipeline (a
  third with occlusion culling), a wider G-buffer for every frame that never asks, and a change to
  every raster test. A compute pass over buffers that already exist costs nothing when off.
- **Debug view.** `DebugView::Velocity` shows it through the tonemap's existing debug branch (grey
  is still, red to the right, green upward), with a 1 x 1 placeholder bound on frames that have no
  map so the binding type never changes.
- **Tests.** Null backend: the pass exists exactly while something reads it, once per frame. GPU, three backends: a still scene reprojects onto itself in
  grey (the sky too); a camera that slides right gives the ball a negative x velocity and no y; a
  ball that moves left does the same, and a ball that stops returns to zero; a dynamic ball
  written to the left does the same and one written in place again returns to zero; so does a
  strand moved by its transform or by the pass that writes its positions.
- **Temporal anti-aliasing** is the bigger consumer: `antialiasing` mode 2. Each frame's
  projection is jittered by a fraction of a pixel (Halton(2, 3), eight samples then repeat), the
  frame is resolved against the reprojected previous one and the result becomes the next frame's
  history. Two history images take turns, so the resolve never reads what it writes. The previous
  frame is clamped to the 3 x 3 neighbourhood of the new one, which is what keeps a ghost out: the
  history's weight is 0.9 up to a motion of a fiftieth of the view's height in one frame and falls
  to zero at a fifth of it (`motion_trust`: 22 and 216 pixels at 1080 rows, the range Flax rejects
  over), so a pan keeps its history and stays antialiased. A pixel follows the motion of the
  surface nearest the eye in its 3 x 3 neighbourhood, because the ramp along a silhouette lies a
  pixel outside the surface that makes it. A camera cut or a resize empties the history, so the
  first frame after one resolves to itself, and a frame drawn without the resolve (another mode, a
  debug view) releases the two images (`history_images` in `render.stats`). The history is the
  target's size, and a frame drawn below it is scaled up as it is resolved ("The temporal
  scale-up" under "Post-process effects"). Mode 2 adds no pass
  after the tonemap. The velocity the resolve uses is the un-jittered one: the pass subtracts the frame's
  jitter delta, which is exactly the difference, so no second pair of matrices is needed.
- **Motion blur**: `motion_blur` is the shutter time in seconds (0 off). The smear is the
  motion since the last frame over the seconds the scene's clock stepped (`Time.delta` on the
  `luna.core` singleton; a sixtieth of a second when it did not step) times the shutter, so it is
  as long at 30 frames a second as at 120, and 1/60 is one frame's motion at 60. It reaches at
  most `motion_blur_max` of the frame's height
  (0.022 by default, 24 pixels at 1080 rows, so the look does not change with the resolution or
  `render_scale`) along the velocity with nine weighted taps, after depth of field and before bloom, so a defocused
  background smears too. A tap whose surface is closer to the eye than the pixel's own is the
  foreground crossing the smear and is skipped, so a fast camera does not drag the background over
  the ball. A frame with nothing moving is bit-identical.

## Transparency

`crates/luna-renderer/src/shaders.rs` (`draw` in the `CULL` part, `cutout_fs`, and the
`TRANSPARENT`, `ORDER_TRANSPARENT`, `SORT_TRANSPARENT`, `SPLIT_TRANSPARENT`, `FORWARD_CLUSTERS`, `FORWARD_DYNAMIC` and `FORWARD` parts) and the `forward` pass in `src/gpu.rs`.

- **What makes a surface see-through.** `Material::blend` and nothing else: `opaque` (the
  default), `cutout`, `blend` or `add`. No alpha is looked at to choose — not `base_color`'s, not
  an image's, a file and a render target alike — because which pass a triangle belongs to is
  decided from the material row before any texture is read, and an image's alpha is what the
  material's blend says it means. A `blend` or `add` surface is see-through. The deferred path has no way to blend — it
  resolves one triangle per pixel into a G-buffer — so the cluster cull keeps the clusters of
  such a material out of the visible triangle list and lists them for this section's passes
  instead ("A cluster's path is settled when it is culled"). They claim no G-buffer texel and
  write no depth, so lighting, ambient occlusion, velocity, reflections and the temporal resolve
  do not see them, and neither do the shadow passes: a blended surface casts no shadow
  ("Directional shadows").
- **Cutouts.** Blend `cutout` draws each fragment whole or not at all, by
  `Material::alpha_cutoff`: it is never blended. Its clusters are a range of their own in the visible triangle list, drawn by the
  raster pass's second pipeline, which keeps a fragment whose alpha — the material's times its
  base-colour image's — reaches the cutoff and drops the rest, so what is kept stays in the
  deferred path with its lighting, occlusion and reflections. The shadow passes drop the same
  fragments, so a cutout casts the shadow of what is drawn of it ("Directional shadows",
  "Passes"). Without an image the whole surface is kept or
  dropped by the material's own alpha. The row carries the cutoff in 255ths, in the second byte
  of the `modes` word, for a cutout alone: a cutoff of 0 keeps every fragment.
- **glTF.** The importer maps a material's `alphaMode` to `blend` directly: `OPAQUE` to `opaque`,
  `MASK` to `cutout` with its `alphaCutoff` (0.5 when the file names none), `BLEND` to `blend`.
  The factor's alpha is kept as the file has it; only `MASK` writes a cutoff.
- **The forward pass** draws the blended triangles, which no pass before it drew, after the
  lighting and the reflections, into `hdr`: the scene's own depth is bound read-only with `GreaterEqual`, so a
  see-through surface behind an opaque one is hidden and see-through surfaces do not hide each
  other; the colour target blends premultiplied-alpha-over, and the fragment stage multiplies its
  colour by its alpha.
- **Additive surfaces, in the same list.** Blend `add` is drawn by the same pipeline in the same
  sorted list: its fragment writes its colour times its alpha with an alpha of 0
  (`onto_the_frame`), so the premultiplied blend adds it to what the attachment holds and keeps
  all of that, and it brightens and never darkens. The fog in front of it hides a share of its
  light and adds none of its own, since the fog over what is behind is in the frame already. It
  bends nothing whatever its `distortion`. A second pipeline with an additive blend state would
  be the only other way, and nothing here needs one: the premultiplied state is both.
- **Only while something is blended.** The passes in this section are recorded while an instance
  is drawn with a material whose row says `blend` or `add`, which is the cull's own test, or a
  dynamic mesh is drawn with one ("Dynamic meshes"). The
  renderer counts the live instances of each material index for it. A see-through material no
  instance names records none of them, and neither does a cutout.
- **Back faces.** The pass has two pipelines, as the raster pass has, and follows
  `RenderSettings::backface_culling`. On, back faces are not drawn: a closed see-through object
  is its near half, one layer. Off, both faces of every triangle are drawn and it is two. The
  cluster cull drops the clusters that face wholly away whatever their material, so drawing the
  back faces of the rest would put a second layer on some patches of a closed object and not on
  others. A sheet with one face is not drawn from behind while the setting is on, as an opaque
  one is not.
- **Back to front, as one list.** Blending is order-dependent, so the blended triangles are put
  in one list, farthest first, and the forward pass draws that list with one indirect draw: a
  draw rasterises its triangles in the order they are listed. A triangle takes its depth from
  its own middle — the mean of its three corners, projected — so the triangle is the unit of
  ordering, wherever the rest of its mesh is. The list is made by six compute passes, after a
  transfer pass (`transparent_clear`) that empties the counts: `transparent_gather` lists the
  triangles, `transparent_count` counts them by slice of depth, `transparent_sum` and
  `transparent_place` give each slice the room it counted, `transparent_scatter` moves each
  triangle into its slice's room, and `transparent_sort` puts each slice in order.
- **One budget.** A view blends 262 144 triangles (`TRANSPARENT_TOTAL`), wherever they are in
  depth: a slice has no capacity of its own and holds what it counted. What the gather meets
  past the total is not listed, and `render.stats` counts it in
  `dropped_transparent_triangles`.
- **The gather walks the blended list and nothing else.** The cluster cull has already told
  which clusters are blended and written them after the visible clusters' slots, so
  `transparent_gather` is one compute pass with one workgroup per listed cluster: workgroup `i`
  reads entry `max_visible_clusters + i`, decodes each triangle and appends it and its depth to
  the list, one thread per triangle. A triangle's own depth takes the clusters, the vertices,
  the indices and the meshes — a vertex is stored quantised against its mesh's bounds, so a
  corner cannot be decoded without the mesh — and with the visible clusters, the instances and
  the two buffers the gather writes that is exactly the eight storage buffers a stage may
  declare; a unit test counts them. The dispatch is indirect and written by the finalize step
  of each cull pass from the count of listed clusters, so it covers the clusters of both cull
  passes and is the same pass whether or not occlusion culling is on. It is a grid, because one
  dimension of a dispatch holds 65 535 workgroups and the list 262 144 clusters; a grid can be
  longer than the list, so the transfer pass copies the count of listed clusters from the
  frame's counters into the list's header and a workgroup past it returns. The gather also
  keeps, in that header, how many triangles it met and the smallest depth among them, and
  writes the dispatch of the passes that follow, 128 triangles a workgroup. A small glass
  object in a large opaque scene dispatches its own clusters and no more.
- **Slices by distance.** Reverse-Z depth is the near plane's distance over the surface's, so
  the logarithm of a triangle's depth over the logarithm of the farthest triangle's depth is
  how far along it is from the near plane to that triangle, in the logarithm of distance.
  `transparent_count` turns that into a 24-bit key — 0 at the near plane, the largest at the
  farthest transparent triangle of the frame — and the top 16 bits of the key are the
  triangle's slice: 65 536 slices (`TRANSPARENT_BUCKETS`), each as thick as its distance times
  ln(farthest / near) / 65 536. The key is computed in that pass alone and stored, so the
  passes after it agree on a triangle's slice bit for bit. With the near plane at 0.1 m:

  | A slice's thickness at | farthest triangle at 24 m | at 100 m | at 1 km |
  |---|---|---|---|
  | 0.5 m | 0.042 mm | 0.053 mm | 0.070 mm |
  | 5 m | 0.42 mm | 0.53 mm | 0.70 mm |
  | 24 m | 2.0 mm | 2.5 mm | 3.4 mm |
  | 100 m | — | 1.1 cm | 1.4 cm |

  A slice is 0.008 to 0.014 % of its distance, at every distance. The order of two triangles
  never depends on where the slices fall: slices are drawn in order and each is in order
  inside, so the list is ordered by key, and the slices only decide how much the ordering
  costs.
- **Room for each slice.** `transparent_sum` and `transparent_place` are one workgroup of 128
  threads each, a thread taking 512 slices in a row: the first adds up what a thread's slices
  counted, so that in the second a thread knows where its slices start from 127 sums rather
  than from every nearer slice. A slice's room starts where the nearer slices' rooms end, so
  slice 0, the nearest, is first. `transparent_scatter` then gives each triangle the next place
  in its slice's room, with an atomic.
- **In order inside a slice.** The gather and the scatter place with atomics, so entries land
  in a slice in whatever order the threads ran. `transparent_sort`, one thread per triangle,
  gives each entry its place by counting the entries of its slice that are drawn after it: by
  key, and at equal key — which the triangles either side of a mesh's own symmetry have — by
  instance, then cluster, then the triangle's index. Nothing in that depends on arrival, so a
  scene draws the same image every run. The ordered list is written from the end of its region
  down, so the nearest triangle is last and the draw starts as many triangles before that end
  as the frame keeps.
- **The bound on the ordering.** Counting inside a slice compares every pair, so a slice of n
  triangles costs n² comparisons, and what bounds a frame is the sum of those squares. A frame
  has 2²⁸ of them (`TRANSPARENT_SORT_BUDGET`): one slice alone may hold 16 384 triangles, four
  may hold 8192 each, and 262 144 triangles spread 64 to a slice cost a sixteenth of it.
  `transparent_place` pays nearest first: a slice the budget still covers keeps every triangle,
  the first one it does not cover keeps as many as what is left pays for (the whole square root
  of the rest), and the slices behind it keep none; what is not kept is counted in
  `dropped_transparent_triangles`. Only triangles within one slice of each other in depth can
  run into this — a sheet of more than 16 384 triangles facing the camera squarely — because a
  slice is the 65 536th part of the range and a triangle further away than that is in another
  slice. Dividing such a slice again by depth does not help where the depths are the same; an
  order that does not compare every pair (a radix sort on the key and the tie) would, and is
  not here. Which triangles of a slice are dropped, and which are past the total, is whatever
  the atomics gave, so a frame that drops triangles does not repeat byte for byte; a frame that
  drops none does.
- **Three buffers.** `transparent`, the list: a 16-word header (triangles met, the smallest
  depth, blended clusters listed) and four regions of 262 144 words — the entries as gathered,
  their depths (replaced by their keys), the entries moved to their slices, and those entries'
  keys. The sort reads the last two and writes the ordered entries over the first, which
  nothing reads any more, so no thread reads what another writes. The forward vertex shader
  reads `transparent[vertex_index / 3]` and a draw's `vertex_index` starts at the arguments'
  `first_vertex`, which `transparent_place` sets to three times the place of the farthest kept
  triangle. `transparent_slices`: the forward pass's draw arguments, the 128 pairs of sums,
  and three words a slice — its count (then the scatter's cursor), where its room starts, and
  how many it keeps. `transparent_args`: the two dispatches the gather writes, of the passes
  that walk the list and of the two that give the slices their room. It is a buffer of its own
  because a pass cannot bind the buffer its dispatch is read from.
- **Memory, per view.** The list is 4 MiB (16 + 4 × 262 144 words), the slices 769 KiB
  (260 + 3 × 65 536 words) and the dispatches 32 bytes. Of these a frame clears 257 KiB: the
  list's header, the dispatches, and the slices' draw, sums and counts. All three exist only in
  a frame that draws a blended instance: no pass names them otherwise, and the graph makes no
  buffer that no pass uses. The list of blended clusters is the last 262 144 entries of the
  visible clusters' buffer, 4 MiB beside the 16 MiB that buffer takes at the default budget of
  2²⁰ clusters, in every frame.
- **A frame with nothing to blend.** While no instance is drawn with a blended material none of
  these passes is recorded. While one is, and none of its triangles is in sight, the cull lists
  no blended cluster, so the gather's dispatch is empty and it writes no dispatch for the
  passes after it: the frame records the passes, clears 257 KiB, and runs no workgroup of any
  of them. The draw's arguments stay zero.
- **What the order delivers, measured.** Two half-transparent balls three and six meters from a
  camera at four land in different slices, and swapping their depths swaps the pixel exactly:
  `[50, 13, 224]` with the blue one in front against `[225, 13, 47]` with it behind, identical on all
  three backends. So the order across slices is right.
- **Surfaces that interleave, measured.** A red ball of radius 2 and a blue one of radius 1.2, a
  metre apart on the camera's axis, so the small one sits mostly inside the large one and pokes
  out of it by two tenths. The middle pixel reads `[126, 13, 220]` with the blue one poking out
  towards the camera and `[219, 17, 139]` with it poking out behind: the front of whichever is
  nearer is the last thing blended. Identical on all three backends, with occlusion culling on
  and off. The middles of the balls and of their clusters are all inside the large ball, so an
  order taken from them reads red both ways.
- **What a triangle's middle does not settle.** A triangle has one depth, so it blends whole.
  Two triangles that cross blend one over the other, which is wrong on one side of the line they
  cross along. A triangle larger than the gap between two surfaces — a wall-sized pane close in
  front of small pieces, a long triangle seen nearly edge-on — can have its middle behind a
  neighbour it is in front of, and then blends under it. Surfaces at the same depth blend by
  instance. Getting those right takes an order per pixel, which is not here. The order is total
  and the same every frame, so what is wrong does not flicker.
- **What is dropped, measured.** A ball 24 m from the camera at full detail through a long
  lens (58 blended clusters after the back-facing ones are culled, thousands of triangles
  within two metres of depth) drops none, and no pixel inside it shows the sky. Twenty-one
  such balls with both faces drawn are 258 048 triangles and drop none; a
  twenty-second makes 270 336, and 8192 are counted. 9216 triangles at one depth (4608 sheets
  on 2304 places) all draw, the same frame byte for byte in four renderers; 17 424 at one depth
  drop 1040; and 10 000 at one depth before 14 336 at another keep the nearer whole and 12 978
  of the farther. Seventy thousand see-through sheets of two triangles, each a cluster, are all
  listed and all drawn. Identical on all three backends.
- **What the ordering costs, measured.** Whole frames, 96 × 96, on the Vulkan backend: twenty
  frames timed to the end of the GPU's work, the median of seven runs, in milliseconds a frame,
  on machines other builds shared while it ran. The sheets are two triangles each, a red and a
  blue one on every place of a grid before the camera.

  | Frame | RTX 5090 | Intel Arc B580 |
  |---|---|---|
  | two see-through balls, one inside the other | 0.52 | 0.82 |
  | 16 384 triangles, each sheet at a depth of its own | 0.50 | 0.91 |
  | 8100 triangles at one depth | 1.61 | 3.05 |
  | 16 384 triangles at one depth: the whole budget, every comparison a tie | 3.05 | 5.86 |

  So a frame at the bound spends about 2.5 ms on the first card and 5 ms on the second putting
  one slice in order, and the same triangles apart in depth cost nothing that shows. On wgpu
  the runs differed from each other by more than the rows do.
- **What it costs, measured.** The renderer reports no time per pass, so this is whole frames on
  the build machine: 512 × 512, two see-through balls filling the frame, 300 frames timed to the
  end of the GPU's work, the median of nine runs, in milliseconds a frame. These rows were
  measured with a gather of two stages over every visible cluster, the first telling which are
  blended; what the cull's routing changes is the bullet after this one.

  | Frame | Vulkan | wgpu | wgpu, binding arrays |
  |---|---|---|---|
  | 5 971 see-through triangles | 0.760 | 2.375 | 26.19 |
  | 12 265 see-through triangles | 0.867 | 2.428 | 25.80 |
  | the same balls opaque, 5 971 triangles | 0.441 | 1.626 | 22.74 |
  | 5 971 see-through, occlusion culling off | 0.596 | 1.631 | 11.52 |

  Ordering by cluster instead — one gather stage that never reads a vertex — measured 0.769,
  2.348 and 25.97 for the first row and 0.857, 2.418 and 30.97 (25.57 at its fastest) for the
  second: the difference is inside what two runs of one build differ by, which the opaque row
  puts at 3 % on Vulkan and wgpu and 8 % with binding arrays. With occlusion culling off the second stage is one pass more than ordering
  by cluster took, and that row measured 0.581, 1.594 and 11.05: 0.015, 0.04 and 0.5 ms more. A
  frame that draws no blended instance records none of these passes.
- **What routing at the cull changes, measured.** Whole frames again, rough: 1024 × 1024 on
  Vulkan, 64 balls at full detail before a wall under a sun and a spot that both cast (275 958
  triangles in the visibility pass), every eighth ball drawn with the material under test, 200
  frames timed to the end of the GPU's work, fifteen runs, on an Intel Arc B580 that other work
  shared while it ran — so the fastest run is given beside the range of the medians, in
  milliseconds a frame. "Before" is a per-fragment decision in the visibility pass, blended
  triangles in every shadow pass, and a gather of two stages over every visible cluster.

  | Scene | before, fastest | before, medians | after, fastest | after, medians |
  |---|---|---|---|---|
  | all opaque | 0.95–1.00 | 1.04–1.15 | 0.97–1.05 | 1.14–1.36 |
  | 8 balls cutouts with an image | 1.00 | 1.02 | 0.97–1.09 | 1.20–1.35 |
  | 8 balls blended (315 clusters) | 3.04–3.09 | 3.07 | 2.94–3.01 | 3.00–3.05 |

  The opaque and the cutout frame do not move outside what two runs of one build differ by
  here; the blended frame is 1 to 3 % shorter. The same three scenes on an RTX 5090, before
  and after measured back to back, read 0.55 and 0.55, 0.55 and 0.55, and 1.12 and 1.09. At
  this size the visibility pass's fragments are a small share of a frame, so what the opaque
  stage no longer loads does not show in a whole frame's time.
- **Vertex pulling, again.** The pass reads the same pools the deferred path does and draws the
  triangles the gather sliced, which are those of the clusters the cull listed as blended: no
  second cull exists, and the vertex stage does not ask the material which path it is on.
- **What it can light with.** A stage may declare eight storage buffers and this pass needs all eight
  for geometry in its **vertex** stage (the sorted list, the visible clusters, clusters, vertices,
  triangles, instances, meshes, materials). The two sides of a pipeline may declare different ones —
  `layout_split`'s `fragment_from` gives the bindings before it to the vertex stage and the ones from
  it on to the fragment stage alone — so the fragment stage has room for the light list, the light
  grid's two and the probes, four of its eight, and the post-process block. It runs a loop over the
  lights of its cluster with the rule the lighting pass shades a point or spot light by
  (`local_light`, see "Lights") and the same `shade` call. So a lamp in front of a
  window shows through it. The sun's direction and colour ride in the view
  uniform; the other directional lights are shaded in the loop, unshadowed as they are on
  an opaque surface, and a spot that holds a tile of the shadow atlas under its shadow, read by
  the lighting pass's own lookup from the atlas bound as the pass's last binding ("Local light
  shadows").
  **The sun's shadow reaches it.** The four cascade maps are sampled depth textures rather than
  storage buffers, so they fit beside the light list: this pass binds them at 9 to 12, the lights and
  the post block at 13 and 14, and includes the same `SCENE_SHADOW_MAPS` and `CASCADE_BODIES` parts
  the lighting pass uses, unchanged — names do not depend on binding numbers. `forward_fs` scales
  the sun by `light_visibility`, which is the lighting pass's own cascade test. A frame with no
  shadow map binds four 1 x 1 placeholders and the test returns 1, since the split is zero, so one
  pipeline serves both.
  Its light from the surroundings is the lighting pass's own `environment_light` ("Indirect
  light"): `indirect` from the prefiltered sky bound after the scene behind, the environment
  specular, and the probes and their captured faces, bound last (22 and 23 on the portable variant,
  after the atlas at 21; 20 and 21 of the bindless slot table, after the atlas at 19). Two screen-space terms read the opaque scene
  and stay that scene's, so a see-through surface takes neither: ambient occlusion, which is
  found in the opaque depth the surface is not in, so the value behind a pane is the occlusion of
  what lies behind it and would darken the pane by that; and the screen-space reflection, which
  marches the opaque depth ("Reflections"). The pass binds no depth to sample: it only attaches
  the scene's depth to test against.
- **The material's images.** The fragment stage samples the base-colour image (rgb and alpha
  together, so a see-through surface varies across itself), the metal-roughness image (roughness
  in green and metalness in blue, as the deferred path reads it), the emissive image and the
  normal image, with the screen-space derivatives of the texture coordinates. It does not read
  the lightmap.
- **The normal** is the vertices' own. The vertex stage decodes each corner's normal with its
  position and hands it on through the instance's normal matrix, interpolated across the face as
  the material resolve interpolates the three corners', so a curved see-through surface shades as
  smoothly as the same surface opaque. Where back faces are drawn, the back of a face turns it
  round. A normal image is applied in a tangent frame built from the derivatives of the
  position and of the texture coordinates. The BRDF is the same `shade` function the lighting pass
  calls, so the two paths agree on what a surface of a given roughness and metalness looks like.
- **Three shadings, on either path.** `Material::shading` is `lit` (the default), `unlit` or
  `transmitting`, for any blend. Unlit: the pixel is the base colour plus the emission and
  nothing else — a glow, a flame, a sign or a stained-glass window shows what it is made of and
  takes nothing from the scene's lights, sky, occlusion or shadow. Lit shades the surface.
  Transmitting is lit, and besides that a light that reaches the surface's far side shows
  through it, as through a leaf or a lampshade — the albedo over π times the light's radiance
  times the cosine between the light and the normal of the far side (`transmitted`, in the
  `SHADE` part both passes take), so it is there only while the light is behind the surface and
  is never more than the same light gives the side it falls on. Every light transmits: the sun,
  under its shadow on the far side, and each point, spot and further directional light in the
  loop, a light that holds atlas tiles under its shadow on the far side. The forward pass reads
  the shading from the row; on the deferred path the material resolve writes it into the alpha
  of `emissive`, which is otherwise unused, and the lighting pass switches on it per pixel: an
  unlit pixel is its albedo (after decals) plus its emission, fogged, and walks no light; a
  transmitting one adds `transmitted` for every light it walks. So a cutout leaf transmits and an
  opaque sign can be unlit. The resolve also writes an unlit surface's roughness as 1, which its
  lighting never reads: screen-space reflection's confidence falls to nothing at its roughness
  limit, and that limit is at most 1, so an unlit surface takes no reflection at any setting
  without the reflection pass reading the shading. Flax calls its transparent lighting modes `Surface` and
  `SurfaceNonDirectional`; unlit and foliage are shading models of any surface there, as they
  are here.
- **Distortion.** A surface whose `Material::distortion` is above 0 shows the opaque scene
  behind it shifted. The number is the surface's index of refraction minus one, the number Flax
  multiplies its view-space normal by: the shift is the surface's facing as the eye sees it —
  the normal in view space — times `distortion` times the frame's size, so the rim of a ball
  moves what is behind it further than its middle does, 0 moves nothing, and a shift past the
  frame reads the frame's edge. A transfer pass (`behind_copy`) copies `hdr` before the forward pass draws: the
  lit opaque scene with its reflections. The fragment reads the copy at its own pixel and at the
  shifted one, and blends over what the attachment holds. Of that it keeps the share of the
  scene at its own pixel that the shifted pixel still holds — the smallest ratio of the two over
  the three channels, at most 1 — and it adds what the shifted pixel has beyond that share; both
  are weighted by what the surface lets through, and the surface's own shaded colour times its
  alpha is added. Where nothing see-through was drawn behind it the attachment holds the scene
  at its own pixel, and the result is the shifted scene under the surface's tint. A see-through
  surface behind it stays, unshifted, which is what Flax's order gives. Neither part is
  negative, so no pixel ends below zero.
- **Not here.** Order inside a triangle — crossing triangles, and a triangle larger than the gap
  between two surfaces, blend by their middles — and order independence. More than 16 384
  triangles at one depth, or several such groups whose squares add up to more than 2²⁸, are
  dropped past that ("The bound on the ordering"). A distorting surface shifts the opaque scene alone, and the shift
  is not dimmed by a see-through surface that lies between: where it lands on something
  brighter the excess comes through that surface whole, and where it lands on something darker
  that surface is dimmed with the scene. Measured with a pane that lets a tenth through, before
  a black ball on a wall giving off 0.8, and a clear distorting ball before the pane: where the
  shift moves the wall onto the ball the pixel reads 0.81, and 0.10 would be right. See-through
  surfaces take no decals, and cast no shadow ("Directional shadows"). A see-through dynamic mesh
  is ordered among the triangles as a whole, by its middle, and its own triangles in the order
  its indices list them ("Dynamic meshes"). Strands have no transparency ("Strands").
- **Tests.** Null backend: a fully opaque scene records no forward pass and a transparent one
  records exactly one; an unused see-through material and a cutout in use record none of this
  section's passes, an instance drawn with the see-through material records them, and they go
  when it does. GPU, on wgpu, wgpu with binding arrays and (with `--features vulkan`)
  Vulkan, every assertion on every backend: a ball under a black sky with the sun on and off
  gives byte-identical pixels unlit, showing its base colour, and different ones lit, blended,
  cut out and opaque alike. An image a quarter opaque, as a file and as a render target, on a
  material marked opaque hides the red ball behind it and is part of the deferred frame, and
  marked blend lets the red through and adds its blue. A mirror-smooth floor before a glowing
  wall, with the roughness limit at 1, shows the wall when lit, and when unlit reads the same
  with reflections on and off. A dark additive ball over a grey one
  brightens it and darkens no pixel of the frame, where the same ball blended darkens it.
  A half-transparent blue ball in front of a red one lets the red through and pushes
  the pixel past the bare red ball towards blue; the same ball at alpha 1 hides it completely; the
  same ball placed behind the red one changes nothing; and alpha 0 also changes nothing. Two
  overlapping transparent balls, one blue and one red, swap which colour dominates when their
  depths swap. A ball mostly inside a larger one blends over it when it pokes out towards the
  camera and under it when it pokes out behind, with occlusion culling on and off. Surfaces
  a centimetre apart twenty metres out give the same whole frame on every run. A detailed ball
  far away draws whole and drops nothing; thousands of triangles at one depth all draw, the
  same frame every run; the count says how many are past the view's total and past what one
  depth can order; a view lists more blended clusters than one dimension of a dispatch holds;
  and a see-through instance out of sight changes no pixel ("What is dropped, measured"). A closed see-through ball before a white wall is one tint inside its
  silhouette, green 201 with back-face culling and 171 without, and a sheet with one face shows
  from behind only without it. A see-through ball of 192 triangles lit from the side has a
  largest step between neighbouring pixels of 14, where the same ball opaque has 16. A
  transmitting surface is brighter than a lit one with the sun behind it and equal to it with
  the sun in front, blended, cut out and opaque alike; with the sun straight behind it reads 203,
  straight in front 204; and a lamp behind it lights its near side, blended and opaque. A distorting surface keeps its tint, bends the same whichever
  way the camera faces, reads inside the frame at its edge, and shows a red see-through sheet
  behind it as it does when it does not bend. A cutout is drawn once
  and never blended over itself, and without an image is kept or dropped whole. A see-through
  surface reads roughness from green and metalness from blue. A glossy ball at alpha 0.999 is lit
  as the same ball opaque, every channel of every pixel inside its rim within 2 of 255 (1
  measured), in the sun, in a cascade shadow, inside a probe, in fog and under a spot whose atlas
  tile holds a small ball's shadow, with screen-space reflection and occlusion off, on all three
  backends. A small glass ball lists 2
  blended clusters alone and 2 in front of a hundred opaque balls, where the frame has 102
  visible clusters, and alone it puts no triangle in the visibility pass. CPU: the opaque
  fragment stage names no `discard`, no material and no buffer; the cluster cull is the one
  caller of `blended`; the cull and the gather each declare at most eight storage buffers; the
  shaders' total, slice count and header sizes are the ones the buffers are sized by.

## Debug draw overlay

`crates/luna-renderer/src/debug_draw.rs`. Debug tools (physics debug drawing, gizmos) draw world-space lines, triangles, text and retained triangle batches over the lit frame.

- **API (Registry data since R11-34).** A `LineSet { depth_test, cast_shadow }` entity draws every frame until it changes or is despawned, from four blobs (all little-endian, any of them may be missing or empty): `luna-renderer::lines` vertex pairs and `luna-renderer::triangles` vertex triples (16 bytes per vertex: `f32` x, y, z, then sRGB RGBA8; counter clockwise is the front, both sides are drawn), `luna-renderer::text` records (`f32` x, y, z of the lower left corner, RGBA8, `f32` height, `u32` byte length, the UTF-8 bytes padded to 4; camera facing, characters outside printable ASCII show as `?`) and `luna-renderer::batch_draws` (80 bytes each: `u64` bits of a `DebugBatch` entity, 16 `f32` of a column-major `world_from_local`, RGBA8 multiplied into the vertex colors, `u32` flags: cull in bits 0 and 1 as none, back, front, wireframe in bit 2). `depth_test` hides the set's items behind the scene; `cast_shadow` makes its triangles and batch draws cast a shadow and draws no lines. A `DebugBatch` entity keeps triangles in local space: blobs `luna-renderer::batch_vertices` (vertices as in `lines`) and `luna-renderer::batch_indices` (`u32`, three per triangle; a batch with an index past its vertices is not drawn); despawning it frees it, and a draw of a missing batch draws nothing. Agents draw with `ecs.spawn` (tested: a line set spawned with a `lines` blob draws until `ecs.despawn`). In Rust, `DebugDraw` builds geometry with `line(from, to, color, depth_test)`, `triangle`, `triangle_casting_shadow`, `text`, `text_depth_tested`, `draw_batch(batch, world_from_local, color, DebugCull::{Back, Front, None}, wireframe, depth_test)` and `draw_batch_casting_shadow`, and `write(registry, &mut sets)` writes it into line set entities, one per (depth test, cast shadow) mode in use, reusing the entities of `sets` and despawning those left over; `spawn_debug_batch(registry, &vertices, &indices)` spawns a batch (out-of-range indices panic). Colors are sRGB RGBA8, alpha blended; a batch draw's color multiplies its vertex colors. The renderer reads every line set each frame in entity order and merges them per depth mode, so the draw count follows the modes in use, not the number of sets.
- **Pass.** One render pass `debug_draw` after `tonemap` and antialiasing and before `upscale`: `color_attachment(Load)` on the tonemapped image, which is the output itself in a frame with no `upscale` pass, and the scene's depth at that image's size as a read-only depth attachment, so the two attachments are always the same size. That is the frame's own `depth`, except over a frame the temporal resolve scaled up, where the image is the target's size and the pass `overlay_depth` before this one writes the depth at that size (`Depth32Float`, each pixel the depth of the frame texel it lies in). Depth-tested items compare reverse-Z `GreaterEqual`, the others `Always`; nothing writes depth. One shader (`debug_vs`, `debug_line_fs`, `debug_triangle_fs`) pulls vertices from storage buffers, written once in portable form, so the bindless variant comes from the same text and the pass binds through `Binder` like every other pass (one `SetBindGroup` for group 0, one slot table). It reads four buffers, all of existing global array types: batch vertices (`array<vec4u>`: position bits and color), batch indices (`array<u32>`: triangles, then the edges of each triangle for wireframe draws, made at `create_batch`), draw items (`array<vec4u>`, five per draw: the model matrix bits and `(color, first index or none, first vertex, unlit)`) and immediate vertices (`array<vec4u>`, already in world space). Each draw is one `Draw` with `first_instance` = its item: immediate lines and immediate triangles one draw per depth mode, text one draw per depth mode, each batch draw one draw. Triangles are shaded flat by `|cos|` of their face normal (from screen-space derivatives) and the view direction (`0.45 + 0.55 |cos|`); lines and text are unlit. The 8 pipelines (lines, and triangles per cull mode, each with and without depth test) and the 10 caster pipelines (triangles and lines, each per cascade and for an atlas tile) are made on the first frame that draws something. Text is CPU-made: each lit pixel of a built-in 5 x 7 font (printable ASCII, other characters show as `?`) becomes a quad `height / 7` square in the plane of the camera's right and up axes, glyphs 6 cells apart.
- **Shadows.** The overlay's casters (immediate triangles of a `cast_shadow` set and its batch draws, a wireframe one by its edges) draw depth-only into each cascade and every atlas tile that is redrawn, after the cluster casters, so they shadow the scene under the sun and under every spot or point light that holds tiles, through the scene's maps and lookups like any surface ("Directional shadows", "Local light shadows"). They use the overlay's buffers and items with a vertex entry per cascade and one for a tile (`debug_shadow_vs` and its siblings, from `debug_shadow_world`), so they are portable and bindless like the overlay pass. The maps are redrawn when what the casters are drawn from changes (the immediate triangles' bytes, each casting batch draw's batch, transform and wireframe flag, a batch pool write) and when the last caster goes; the same casters written again redraw nothing. Shadows fall on the lit scene only, not on overlay items (they are drawn after tonemapping, unlit).
- **Cost (R5.3).** No line sets, or only empty ones, add nothing: no pass, no upload, no pipelines; the frame records the same commands as without the overlay (tested on the null backend). Overlay casters add no pass: they are drawn in the shadow passes the scene's lights already have, and a frame whose casters did not change redraws no map. When something is drawn, CPU work and commands follow what is drawn (it is a debug tool): every set's blobs are read and uploaded each frame. Batch pools follow the change logs of `DebugBatch` and its two blobs and are append-only: a new or changed batch is written after the others (only its bytes), a despawned one is only forgotten, and the pools are written again, compacted, only when new batches do not fit (the pool buffer doubles) or freed batches take more than half of either pool.
- **Tests.** CPU: geometry written into line sets reads back the same with one set per mode, writing less reuses the first set and despawns the rest, wireframe edge lists, out-of-range indices rejected by `spawn_debug_batch` and a batch entity with them not loaded, text quads (2 triangles per lit pixel, `I` has 11, placement of `|` from the lower left corner, the second glyph 6 cells over, unknown characters as `?`). Null backend: an empty line set leaves the pass list and command count unchanged; a line, text and a batch draw add `debug_draw` after `tonemap` every frame until their sets are despawned, then the frame is back to the plain command count and the batch is kept; a line set spawned with `ecs.spawn` draws until `ecs.despawn`. GPU (96 px, wgpu, wgpu with binding arrays, Vulkan, each portable and bindless; B580 and lavapipe; no Vulkan validation errors): a depth-tested blue triangle in front of the lit sphere covers the center (`[0, 0, 255]`); a green quad behind the sphere leaves the sphere's pixels unchanged but shows beside it, and shows over it without depth test; a triangle batch moved to x = 1 is green at its centroid and leaves the left half of the image sky, drawn as wireframe its centroid is sky and it covers 46 instead of 128 pixels; a 2 m line covers 32 pixels and the text `LUNA` 0.4 m tall 52 pixels; depth-tested text behind the sphere is hidden while the same text otherwise shows; batches made and destroyed over three frames (an append, then a compaction) each draw their own vertex colors; a debug wall casting a shadow between a side sun and the sphere leaves under a quarter of the lit side's luminance, while the same wall not casting leaves every pixel outside it unchanged, on the portable and bindless paths; an overlay triangle over a floor shadows it under the sun, a spot and a point light. Null backend: overlay casters add no pass of their own; a triangle that casts nothing redraws no map, a caster that comes, moves, becomes a batch draw or goes redraws the four cascades, and the same casters written again none; spawning a batch uploads only its 84 bytes and despawning one uploads nothing.
- Not done: line width (always 1 pixel), shadows on overlay items, sorting of transparent items.

## Render slots

GPU work from other modules is data (`docs/design/paradigm.md` §16.1, ADR 0017); `src/slots.rs`.

- **GPU data.** `GpuBuffer { size, usage }` (`STORAGE`, `UNIFORM`, `INDIRECT` or-ed) starts zeroed; its blob `luna-renderer::data` is uploaded from offset 0 whenever it is set (whole: the Registry logs no byte ranges). `GpuTexture { width, height, format, usage }` (`RGBA8`, `RGBA16F`, `R32F`, `R32U`, `DEPTH32`; `SAMPLED`, `STORAGE`, `RENDER_TARGET`) uploads its `luna-renderer::pixels` blob when it has exactly `width * height` texels. `DEPTH32` is `depth32float`, declared as `texture_depth_2d` and nothing else — a colour shader that names it is refused rather than handed the view, since a pass may not sample the depth it attaches and a copy of the frame's depth is the one way a pass reads it. A changed size, format or usage makes a new object; a despawned entity frees it. `GpuReadback { source, offset, size }` starts an asynchronous copy of the source buffer after every frame's submit (at most three in flight per readback) and sets blob `luna-renderer::readback` to the newest copy that arrived, so it trails the frame by at most two frames natively (the frames in flight; the copy started after frame N has landed by the end of frame N + 2) and works in the browser.
- **Passes.** `RenderPass { shader, args, target, slot, kind, order, groups, args_offset }`. `slot` is the symbol of a slot name; `kind` is `COMPUTE` (entry `main`; `groups` workgroups, or `DispatchIndirect` from `args` at `args_offset`), `FULLSCREEN` (entry `fs_main`; the renderer appends the vertex entry and draws one triangle) or `INDIRECT_DRAW` (entries `vs_main`, `fs_main`; one `DrawIndirect` from `args`). Draws go into `GpuTexture` `target` or the slot's frame image: `hdr` in `after_lighting` and `post_process`, `output` in `overlay` and `ui`; `simulate` and `after_gbuffer` need a `target`. The shader entity's `luna-renderer::wgsl` blob holds the WGSL; the pass's `luna-renderer::bindings` blob holds one little-endian `u64` per group 0 binding: a `GpuBuffer` or `GpuTexture` entity's bits, `FRAME_TARGET | n` for frame image `n` (`depth`, `albedo_metal`, `normal_rough`, `emissive`, `hdr`, `output`), or 0 for a sampler (the renderer's linear, clamped one). Rust has `spawn_shader`, `set_pass_bindings`, `Slot`, `FrameTarget` and `Binding`, `read_gpu_buffer(registry, e)` (what a `STORAGE` `GpuBuffer` holds after the frames rendered so far; blocking, native only; tested on the null backend) and `gpu_backend(registry)` (the device's backend, `None` before there is one).
- **Where slots run.** `simulate` before `clear` (the first pass), `after_gbuffer` after the material resolve and dynamic meshes, `after_lighting` after `lighting`, the reflections and the forward pass and before the strands, `post_process` after strands and before `tonemap`, `overlay` after the debug overlay and before `upscale` (its `output` is the tonemapped image: at the frame's own size, the size of the frame images it can read, or at the target's size when the temporal resolve scaled the frame up, where those frame images stay the frame's size and a pass that reads them by pixel index scales its coordinates), `ui` after the UI pass. Within a slot passes run by `order`, then entity. Pass names in `render.frame.describe` are `<slot>.<entity bits>`. Frame images exist from the slot that produces them (`hdr` from `after_lighting`, `output` from `overlay`).
- **Compiling.** Each shader is validated with naga, and its group 0 read from the module (uniform and storage buffers, `texture_2d<f32|u32|i32>`, `texture_depth_2d`, write-only storage textures of the four formats, filtering samplers; bindings numbered from 0 without gaps) to build its bind group layout, so the bindings blob needs no kinds. Pipelines are cached per (shader entity, kind, target format) and dropped when the shader's WGSL blob is set again or the entity despawned. Pass shaders always bind a group 0 of their own, also on the bindless path.
- **Checking.** Every frame each pass is resolved against what it binds: the right kind of entity with the right usage, buffers at least the size the shader's type needs, texture formats that fit the sample type, frame images that exist at the slot, one use per resource. A pass that does not fit records nothing and its blob `luna-renderer::error` says why (emptied when it records again, and logged once); the frame goes on. A pass that samples the transient frame image it draws into draws into a fresh image that replaces it for later passes (`output` cannot, it is persistent).
- **Grant.** The manifest lists the four components in `contract.gpu`, so a module granted `gpu` writes them without `registry_write = ["luna.renderer"]`. Blobs are not checked against owners yet.
- **Stats.** `render.stats` reports `slot_passes` (recorded last frame) and `compiled_slot_passes` (shaders compiled last frame; 0 when nothing changed).
- **Tests.** Null backend (`tests/slots.rs`): slot positions in the frame, the same command count for 1 and 1000 instances with an indirect dispatch and an indirect draw sized by a buffer, compile once per WGSL version with the error blob set and cleared, bindings that do not fit. GPU (`tests/gpu.rs`, wgpu, wgpu with binding arrays and Vulkan): a `post_process` pass dropping the red channel leaves red 0 and green and blue unchanged in every pixel; a `simulate` compute pass adds 1 per frame to a buffer that started from its data blob and the readback blob shows the count growing; with that pass made far slower than recording a frame, the readback after frame N still holds frame N - 2's count or later. `tests/hot.rs` builds `luna-example-hot-gpu` (grant `gpu`) and reads back its `simulate` pass's counts through its own capability, frames later.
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
