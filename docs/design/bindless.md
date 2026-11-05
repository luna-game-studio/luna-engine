# Bindless resources and the fully GPU-driven frame

Requirements R5.3 and R5.5: rendering is fully GPU-driven, and the Vulkan path is bindless throughout. Builds on `docs/design/rhi.md` and `docs/design/renderer.md`.

## RHI: binding arrays (capability `bindless`)

- `Capabilities.bindless` is true when the device supports all of:
  - runtime descriptor arrays;
  - partially bound bindings;
  - update-after-bind for sampled images, storage images and storage buffers;
  - non-uniform indexing of sampled images and storage buffers.

  Vulkan: Vulkan 1.2 descriptor indexing features. wgpu natively: `TEXTURE_BINDING_ARRAY`, `BUFFER_BINDING_ARRAY`, `STORAGE_RESOURCE_BINDING_ARRAY`, `PARTIALLY_BOUND_BINDING_ARRAY` and non-uniform indexing. The browser WebGPU backend reports `false`.
- `BindGroupLayoutEntry` gains `count: Option<NonZeroU32>`. `Some(n)` declares a binding array of up to `n` descriptors that is partially bound and updatable after bind. On a device without `bindless`, creating such a layout fails validation.
- `BindGroupEntry` resources gain array forms: `BufferArray(&[BufferBinding])`, `TextureViewArray(&[TextureViewHandle])`, `SamplerArray(&[SamplerHandle])`. They fill slots `0..len`; the remaining slots stay unbound.
- `Backend::update_bind_group(group, &[BindGroupWrite { binding, array_index, resource }])` writes single slots of an existing group without rebuilding it. Writes are visible to the next `submit` (update-after-bind), and a slot must not be rewritten while a submitted frame may still read it. The renderer only appends to its arrays and frees slots after the frame is retired.
- Shaders index binding arrays with `binding_array<T, N>` (WGSL as accepted by naga). Indices derived from data use `nonuniform` indexing semantics. These shaders form the bindless shader variant; the portable variant never uses binding arrays.

## Renderer: one global descriptor set on Vulkan

When `Capabilities.bindless` is true (Vulkan, and native wgpu where supported), the renderer builds one **global bind group (set 0)** for the whole frame:

| Binding | Array of | Holds |
|---|---|---|
| 0 | storage buffers | every scene buffer: geometry pools (clusters, groups, BVH nodes, vertices, triangles), mesh infos, instances, previous instance transforms, materials, lights, view, visible lists, counters, indirect args |
| 1 | sampled textures | every material texture plus G-buffer, HZB, visibility and depth targets |
| 2 | storage textures | the per-frame write targets (G-buffer, HDR, HZB mips) |
| 3 | samplers | linear repeat, linear clamp, nearest clamp |

Every pass binds set 0 once. A small per-pass uniform (dynamic offset into one buffer) carries the slot indices that pass uses. Materials reference textures by slot (`base_color_tex`, `normal_tex`, `metal_rough_tex`; `u32::MAX` = none), and the material resolve pass interpolates UVs and samples them with analytic derivatives. Resources are registered in a CPU-side slot allocator. Freed slots are reused only after the frame that last used them has retired.

Without `bindless` (browser WebGPU), the renderer keeps per-pass bind groups. Material textures go into one `texture_2d_array` with a fixed size per layer (1024², mipped; larger images are downscaled at upload) and are addressed by layer. The material data and the shaders' material evaluation are shared between both paths; only the resource-fetch functions differ.

## Fully GPU-driven frame (R5.3)

- Instances live in a persistent GPU buffer. The CPU uploads only dirty ranges: changed transforms, spawned or despawned instances.
- A GPU **instance cull** pass reads every instance and tests it against the frustum (and the HZB when occlusion is on). Visible instances seed the BVH traversal queues. Every later stage is driven by indirect dispatch or draw arguments written on the GPU.
- The number of commands the CPU records per frame is constant, independent of instance, cluster and material counts.
- On Vulkan with `draw_indirect_count`, the raster pass uses `vkCmdDrawIndirectCount` over GPU-written draw records (one per raster bin), so future multi-pipeline raster bins need no CPU readback. On other backends one `drawIndirect` with a GPU-written count stays the path.
