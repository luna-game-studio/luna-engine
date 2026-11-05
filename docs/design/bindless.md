# Bindless resources and the fully GPU-driven frame

Requirements R5.3 and R5.5: rendering is fully GPU-driven, and the Vulkan path is bindless throughout. Builds on `docs/design/rhi.md` and `docs/design/renderer.md`.

## RHI: binding arrays (capability `bindless`)

Built in `luna-rhi`; details in `docs/design/rhi.md` ("Binding arrays").

- `Capabilities.bindless` is true when the device supports all of:
  - runtime descriptor arrays;
  - partially bound bindings;
  - update-after-bind for sampled images, storage images and storage buffers, and updates of unused descriptors while work is pending;
  - non-uniform indexing of sampled images and storage buffers.

  Vulkan: Vulkan 1.2 descriptor indexing features (`runtimeDescriptorArray`, `descriptorBindingPartiallyBound`, `descriptorBindingUpdateUnusedWhilePending`, `descriptorBinding{SampledImage,StorageImage,StorageBuffer}UpdateAfterBind`, `shader{SampledImage,StorageBuffer}ArrayNonUniformIndexing`), enabled at device creation. wgpu natively, only on `Device::webgpu_native_extended()`: `TEXTURE_BINDING_ARRAY`, `BUFFER_BINDING_ARRAY`, `STORAGE_RESOURCE_BINDING_ARRAY`, `PARTIALLY_BOUND_BINDING_ARRAY` and `SAMPLED_TEXTURE_AND_STORAGE_BUFFER_ARRAY_NON_UNIFORM_INDEXING`. `Device::webgpu()` and the browser report `false`. Measured: Arc B580 and lavapipe are `bindless` on both Vulkan and wgpu-extended.
- `Limits.max_binding_array_elements` / `max_binding_array_sampler_elements` bound one array's `count` (Vulkan: per-stage update-after-bind limits; wgpu: `max_binding_array_(sampler_)elements_per_shader_stage`). B580: 33554432 / 67108864 on Vulkan; lavapipe: 1000000 / 1000000.
- `BindGroupLayoutEntry` has `count: Option<NonZeroU32>`. `Some(n)` declares a binding array of up to `n` descriptors that is partially bound and updatable after bind. On a device without `bindless`, creating such a layout fails validation. Arrays hold storage buffers, sampled textures, storage textures or samplers; a layout with an array holds no uniform buffers and no dynamic offsets (so the per-pass uniform below lives in its own group).
- `BindingResource` has array forms: `BufferArray(Vec<BufferBinding>)`, `TextureViewArray(Vec<TextureViewHandle>)`, `SamplerArray(Vec<SamplerHandle>)`. They fill slots `0..len`; the remaining slots stay unbound.
- `Backend::update_bind_group(group, &[BindGroupWrite { binding, array_index, resource }])` writes slots of an existing group's arrays without rebuilding it (wgpu rebuilds internally). Writes are visible to the next `submit` (update-after-bind), and a slot must not be rewritten while a submitted frame may still read it; other slots may be written meanwhile. The renderer only appends to its arrays and frees slots after the frame is retired.
- Shaders index binding arrays with `binding_array<T, N>` after `enable wgpu_binding_array;` (WGSL as accepted by naga 30). Indices derived from data get `nonuniform` semantics from naga's uniformity analysis (SPIR-V `NonUniform` decoration). These shaders form the bindless shader variant; the portable variant never uses binding arrays.

## Renderer: one global descriptor set on Vulkan

When `Capabilities.bindless` is true (Vulkan, and native wgpu where supported), the renderer builds one **global bind group (set 0)** for the whole frame:

| Binding | Array of | Holds |
|---|---|---|
| 0 | storage buffers | every scene buffer: geometry pools (clusters, groups, BVH nodes, vertices, triangles), mesh infos, instances, previous instance transforms, materials, lights, view, visible lists, counters, indirect args |
| 1 | sampled textures | every material texture plus G-buffer, HZB, visibility and depth targets |
| 2 | storage textures | the per-frame write targets (G-buffer, HDR, HZB mips) |
| 3 | samplers | linear repeat, linear clamp, nearest clamp |

Every pass binds set 0 once. A small per-pass uniform (dynamic offset into one buffer, in a group of its own since array layouts exclude uniforms and dynamic offsets) carries the slot indices that pass uses. Materials reference textures by slot (`base_color_tex`, `normal_tex`, `metal_rough_tex`; `u32::MAX` = none), and the material resolve pass interpolates UVs and samples them with analytic derivatives. Resources are registered in a CPU-side slot allocator. Freed slots are reused only after the frame that last used them has retired.

Without `bindless` (browser WebGPU), the renderer keeps per-pass bind groups. Material textures go into one `texture_2d_array` with a fixed size per layer (1024², mipped; larger images are downscaled at upload) and are addressed by layer. The material data and the shaders' material evaluation are shared between both paths; only the resource-fetch functions differ.

## Fully GPU-driven frame (R5.3)

- Instances live in a persistent GPU buffer. The CPU uploads only dirty ranges: changed transforms, spawned or despawned instances.
- A GPU **instance cull** pass reads every instance and tests it against the frustum (and the HZB when occlusion is on). Visible instances seed the BVH traversal queues. Every later stage is driven by indirect dispatch or draw arguments written on the GPU.
- The number of commands the CPU records per frame is constant, independent of instance, cluster and material counts.
- On Vulkan with `draw_indirect_count`, the raster pass uses `vkCmdDrawIndirectCount` over GPU-written draw records (one per raster bin), so future multi-pipeline raster bins need no CPU readback. On other backends one `drawIndirect` with a GPU-written count stays the path.
