# Bindless resources and the fully GPU-driven frame

Requirements R5.3 and R5.5: rendering is fully GPU-driven, and the Vulkan path is bindless throughout. Builds on `docs/design/rhi.md` and `docs/design/renderer.md`.

## RHI: binding arrays (capability `bindless`)

Built in `luna-rhi`; details in `docs/design/rhi.md` ("Binding arrays").

- `Capabilities.bindless` is true when the device supports all of:
  - runtime descriptor arrays;
  - partially bound bindings;
  - update-after-bind for sampled images, storage images and storage buffers, and updates of unused descriptors while work is pending;
  - non-uniform indexing of sampled images and storage buffers.

  Vulkan: Vulkan 1.2 descriptor indexing features (`runtimeDescriptorArray`, `descriptorBindingPartiallyBound`, `descriptorBindingUpdateUnusedWhilePending`, `descriptorBinding{SampledImage,StorageImage,StorageBuffer}UpdateAfterBind`, `shader{SampledImage,StorageBuffer}ArrayNonUniformIndexing`), enabled at device creation. wgpu natively, only on `Device::webgpu_native_extended()`: `TEXTURE_BINDING_ARRAY`, `BUFFER_BINDING_ARRAY`, `STORAGE_RESOURCE_BINDING_ARRAY`, `PARTIALLY_BOUND_BINDING_ARRAY` and `SAMPLED_TEXTURE_AND_STORAGE_BUFFER_ARRAY_NON_UNIFORM_INDEXING`. `Device::webgpu()` and the browser report `false`. Measured on three devices: an Arc B580 and lavapipe are `bindless` on both Vulkan and wgpu-extended, and an NVIDIA GeForce RTX 5090 D v2 (the build machine) is `bindless` on Vulkan.
- `Limits.max_binding_array_elements` / `max_binding_array_sampler_elements` bound one array's `count` (Vulkan: per-stage update-after-bind limits; wgpu: `max_binding_array_(sampler_)elements_per_shader_stage`). On Vulkan: B580 33554432 / 67108864; lavapipe 1000000 / 1000000; RTX 5090 D v2 1048576 / 1048576.
- `BindGroupLayoutEntry` has `count: Option<NonZeroU32>`. `Some(n)` declares a binding array of up to `n` descriptors that is partially bound and updatable after bind. On a device without `bindless`, creating such a layout fails validation. Arrays hold storage buffers, sampled textures, storage textures or samplers; a layout with an array holds no uniform buffers and no dynamic offsets (so the per-pass uniform below lives in its own group).
- `BindingResource` has array forms: `BufferArray(Vec<BufferBinding>)`, `TextureViewArray(Vec<TextureViewHandle>)`, `SamplerArray(Vec<SamplerHandle>)`. They fill slots `0..len`; the remaining slots stay unbound.
- `Backend::update_bind_group(group, &[BindGroupWrite { binding, array_index, resource }])` writes slots of an existing group's arrays without rebuilding it (wgpu rebuilds internally). Writes are visible to the next `submit` (update-after-bind), and a slot must not be rewritten while a submitted frame may still read it; other slots may be written meanwhile. The renderer writes a slot only when it is fresh or after every frame that could read it has retired (it waits for the GPU first).
- Shaders index binding arrays with `binding_array<T, N>` after `enable wgpu_binding_array;` (WGSL as accepted by naga 30). Indices derived from data get `nonuniform` semantics from naga's uniformity analysis (SPIR-V `NonUniform` decoration). These shaders form the bindless shader variant; the portable variant never uses binding arrays.

## Renderer: one global descriptor set on Vulkan

Built in `luna-renderer` (`src/bindless.rs`, `src/shaders.rs`, `src/textures.rs`). The path is chosen at device creation: bindless when `Capabilities.bindless` is true, `RendererConfig::bindless` is true (the default) and `max_binding_array_elements` holds the material array; otherwise portable. `render.stats` reports `bindless`. Backends: Vulkan and `Backend::WebGpuExtended` (`Device::webgpu_native_extended()`) run bindless on a device that has the capability; `Backend::WebGpu` and the browser run portable. Without a GPU, `Backend::NullExtended` records and validates the bindless path and `Backend::Null` the portable one.

### Group 0: global binding arrays

naga accepts one variable per binding in an entry point, and a storage buffer array has one element type, so group 0 has **one array per (address space, type)** the portable shaders bind, not one array for all buffers. The list is derived from the portable WGSL itself (every `@group(0)` declaration except uniforms, numbered in order of first use across all pass shaders; a type no row below covers panics when the layout is built), then two fixed arrays:

| Bindings | Array of | Count | Visibility |
|---|---|---|---|
| one per `var<storage, read> T` type | read-only storage buffers (`struct { v: T }`) | 128 | vertex, fragment, compute |
| one per `var<storage, read_write> T` type | writable storage buffers | 128 | compute |
| `texture_2d<f32>`, `texture_2d<u32>`, `texture_depth_2d` | sampled textures (unfilterable float, uint, depth) | 128 | vertex, fragment, compute |
| `texture_2d_array<f32>` | sampled array textures (unfilterable float, read with `textureLoad`, so they need no sampler): the prefiltered sky's six faces | 128 | vertex, fragment, compute |
| one per storage format (`rgba8unorm`, `rgba16float`, `r32float`, `rg32float`) | write-only storage textures | 128 | compute |
| `texture_storage_2d_array<rgba16float, write>` | write-only storage array textures (the sky prefilter writes its faces as layers) | 128 | compute |
| material textures | filterable `texture_2d<f32>`, slot = the texture index of a `Texture` entity | 1024 | vertex, fragment, compute |
| sampler | linear, repeat, linear mips | 1 | vertex, fragment, compute |

The material textures and the sampler are visible to every stage because two kinds of pass sample materials: the resolve in a compute pass, the forward pass in a fragment stage.

The view uniform and the pass's slot table live in **group 1** (array layouts exclude uniforms and dynamic offsets): binding 0 the view, binding 1 a `PassSlots { s: array<vec4u, 6> }` at a dynamic offset (256-byte stride, up to 512 passes per frame) into one uniform buffer. The table has twenty-four entries, so a portable shader uses bindings 0 to 23 of group 0 and no more (building the bindless variant of one that uses a higher binding panics). Entry `N` of the table is the slot of the resource the portable shader had at binding `N`; the CPU writes it with `write_buffer` while recording the pass.

### One shader source, two variants

Each pass shader is written once in portable form. `shaders::bindless` turns it into the bindless variant: it prepends `enable wgpu_binding_array;`, replaces each `@group(0) @binding(N) var<…> name: T;` with the declaration of its global array (once per array), moves the view to group 1, and rewrites every use of `name` (identifiers, not member accesses or declarations) to `bindless_A[pass_slots.s[N / 4][N % 4]].v` (textures without `.v`). All logic, including material evaluation, is the same text in both variants. Only material texture fetch differs: `sample_material(texture, uv, ddx, ddy)` is `textureSampleGrad` on `material_textures[texture]` (bindless) or on layer `texture` of one `texture_2d_array` (portable). Tests naga-validate both variants of every shader (the bindless one with the binding-array capabilities) and check that bindless variants declare only binding arrays in group 0 and the view and slot table in group 1.

### Slots (Vulkan): one group for every frame

On Vulkan the renderer creates one group 0 for its lifetime; every pass of every frame binds it, and then group 1 at its own offset, so each pass records exactly one `SetBindGroup` for set 0 (tested from the recorded `CommandList`, `Renderer::last_commands`).

- Two slot spaces: buffers and texture views. A resource takes a slot the first time a pass binds it; the descriptor is written into the array the pass uses (`update_bind_group`, a bit per array remembers which are written). The slot is fresh or recycled, so no submitted frame reads it.
- Transient render-graph resources (vis, depth, G-buffer, HDR, visible lists, queues) stay graph transients. The transient pool hands a frame the same objects as the last one while sizes stay the same, so their slots stay; a resize or a grown buffer brings new handles, which take new slots. The HZB and the output texture are persistent and get persistent views (all mips, each mip) for the same reason. Chosen over making every target persistent: no change to the graph or the portable path.
- After each frame, handles that frame did not bind give their slots back. Given-back slots are reused only when fewer than 32 free slots remain: the renderer then waits for the GPU (`wait_idle`) at the start of a frame, so every frame that could read them has retired.
- A material texture is uploaded by the first frame that draws it, into its own mipmapped `Rgba8Unorm` texture, and written at its texture index of the material array. It is given back when the resource policy evicts it or its entity goes (`docs/design/resources.md` §4): the renderer waits for the GPU, destroys the texture and its view and frees the index, which the next texture reuses. Until then the array keeps the dead entry, which a partially bound array allows while no material row points at it. The row of a material that names an evicted texture names no texture, and the frame that draws the texture again uploads it again from its texels.

### wgpu with binding arrays: a group per pass

wgpu validates usage per bound group over every resource in it: one texture in a storage array and in a sampled array of the same group conflicts even in different slots, and a storage-bound argument buffer conflicts with its indirect use. So on `WebGpuExtended` each pass builds a group 0 of the same layout holding only its own resources (each array numbered from 0), the material textures and the sampler; unused arrays hold a 1 x 1 placeholder (wgpu binds no empty arrays), and so does a material texture index whose texture was destroyed or is not made yet. Shaders and slot tables are the same as on Vulkan; one `SetBindGroup` for set 0 per pass holds there too.

A pass's group 0 is kept, keyed by its entries, while frames keep binding the same resources, and destroyed at the end of the first frame no pass binds it; the render graph keeps the views of imported textures (shadow maps, history, the HZB) while frames ask for them, so their handles, and the groups holding them, survive from frame to frame. A settled frame creates no bind group on this path (`render.stats` `bind_groups`, tested on it and on Vulkan); the portable path still builds every pass's group anew each frame. The global arrays are read from the shader parts once per process: building a pass's group asks for the binding of the material array, and reading the shaders again for it cost about 0.75 ms a pass.

Measured on an Intel Arc B580, one lit sphere, optimized build, median of 60 settled frames, CPU time of `Gpu::render`: 3.13 ms at 512² and 3.12 ms at 1080² on this path, against 3.25 / 3.27 ms on portable WebGPU and 0.70 / 0.70 ms on Vulkan; waiting for the frame's readback takes the same on the two WebGPU paths (4.2 to 4.5 ms at 512², 10.2 to 10.7 ms at 1080²). Before, this path took 43.9 ms: 33 ms reading the shaders again on each of 44 passes, 6.4 ms creating 44 groups of 1520 descriptors (wgpu validates and writes every element; 0.8 ms for the portable path's 230), the rest destroying them. So binding arrays cost no CPU time of their own once a frame stops creating groups, and this path stays what it is for: the bindless shaders on WebGPU, at the portable path's frame cost.

### Textured materials

`spawn_texture(registry, width, height, rgba8) -> Entity` spawns a `Texture` entity; `Material` has `base_color_tex` (sRGB, multiplied into `base_color`), `normal_tex` (tangent space; the tangent frame comes from the triangle's positions and texture coordinates) and `metal_rough_tex` (glTF: roughness in green, metalness in blue), each a `Texture` entity or none. The renderer gives each texture entity an index (freed indices are reused) and writes it, or `u32::MAX` for none, into the GPU material. A cluster's material slot `s` selects the `s`-th material of the instance material's slot list. The material resolve interpolates the vertex UVs with the ray barycentrics and gets analytic derivatives from the barycentrics of the rays through the pixels one to the right and one below, on the same triangle plane, for `textureSampleGrad`. Mips are built on the CPU (2 x 2 box filter). Without `bindless` all textures share one mipmapped `texture_2d_array` of 1024² layers (1 x 1 while there are none); images are bilinearly resized at upload, and adding, changing, removing or evicting a texture rebuilds the array. The array has a layer for every texture index in use or freed, so an eviction there frees an index for reuse, not memory. Capabilities: `render.checker_texture.create { size, cells, colors }` (procedural, also on wasm32) and `render.material.set { material, …fields }` (without `material` a material entity is spawned).

## Fully GPU-driven frame (R5.3)

- Instances live in a persistent GPU buffer. The CPU uploads only dirty ranges: changed transforms, spawned or despawned instances.
- A GPU **instance cull** pass reads every instance and tests it against the frustum (and the HZB when occlusion is on). Visible instances seed the BVH traversal queues. Every later stage is driven by indirect dispatch or draw arguments written on the GPU.
- The number of commands the CPU records per frame is constant, independent of instance, cluster and material counts.
- On Vulkan with `draw_indirect_count`, the raster passes use `vkCmdDrawIndirectCount` (`Command::DrawIndirectCount` in the RHI) over GPU-written draw records, one per raster bin (two bins, each with a pipeline of its own: the opaque triangles and the cutouts): the finalize passes write each bin's draw count (1 when it has triangles, else 0) next to its record, so a bin needs no CPU readback. On other backends one `DrawIndirect` per bin with GPU-written arguments stays the path. The recorded command count per frame stays independent of the instance count on every path (tested on the null backend and on each GPU backend, portable and bindless).
