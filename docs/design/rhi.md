# RHI (`luna-rhi`)

Resolves the map ticket "RHI abstraction and backend strategy". Evidence: `docs/research/rhi-vulkan-webgpu.md`, `docs/research/virtual-geometry.md` §8. Requirements R4.1–R4.3, R5.1, R5.3, R5.4. Decision record: ADR 0002.

## Shape

```
 render graph / renderer
        │  CommandList (Vec<Command>) + handles
        ▼
 Device ── owns Box<dyn Backend>, validates every CommandList before submit
        │
        ├── NullBackend    no GPU: checks handles, usages and bounds, emulates buffer memory
        ├── WgpuBackend    feature `webgpu` (default): wgpu 30, browser WebGPU on wasm32, Vulkan natively
        │                  (WebGPU-restricted; `webgpu_native_extended` adds binding arrays)
        └── VulkanBackend  feature `vulkan` (native only): ash 0.38, Vulkan 1.3, dynamic rendering, sync2 barriers
```

- The RHI is modelled on the explicit (Vulkan) side; the WebGPU backend degrades (drops barriers, emulates what it lacks).
- Everything the upper layers see is plain data: handles, descriptors, `Command` enums, `Capabilities`.

## Handles

- `BufferHandle`, `TextureHandle`, `TextureViewHandle`, `SamplerHandle`, `ShaderHandle`, `BindGroupLayoutHandle`, `PipelineLayoutHandle`, `BindGroupHandle`, `ComputePipelineHandle`, `RenderPipelineHandle`, `QuerySetHandle`, `SurfaceHandle`.
- Each is `#[repr(transparent)] struct X(u64)`, `Copy + Eq + Hash`. The field is private: only a backend makes handles, and they never leave the renderer (ADR 0017), so there is no C or JSON form. Bits 0–31: slot index; bits 32–47: generation, starting at 1; bits 48–63: epoch. `0` is never a handle.
- Backends store objects in a generational `Pool<T>`; a destroyed handle fails with `RhiError::InvalidHandle` instead of aliasing a new object. A slot whose generation reaches 2^16 − 1 is retired when its object is destroyed and never reused (one retired slot per 65 535 reuses).
- Every pool draws its own epoch from a process-wide counter (16 bits, wrapping), so a handle from another device, live or dropped, fails with `InvalidHandle` instead of naming that device's object in the same slot. The epoch is per pool rather than per device: each device has its own pools, so this rejects everything a device epoch would.
- `Device::destroy(handle)` takes any handle (`impl Into<AnyHandle>`). Destroying a texture does not destroy its views.

## Backend trait

Object-safe, `Send + Sync` (the `Device` lives in the renderer's module cache, which its systems and capabilities share). All methods take `&mut self`.

| Group | Methods |
|---|---|
| Info | `capabilities() -> &Capabilities` |
| Create | `create_buffer`, `create_texture`, `create_texture_view`, `create_sampler`, `create_shader`, `create_bind_group_layout`, `create_pipeline_layout`, `create_bind_group`, `create_compute_pipeline`, `create_render_pipeline`, `create_query_set` |
| Update | `update_bind_group(group, &[BindGroupWrite])` (binding array slots) |
| Destroy | `destroy(AnyHandle)` |
| Host transfer | `write_buffer(buffer, offset, &[u8])`, `write_texture(TextureRegion, &[u8], bytes_per_row)`, `read_buffer(buffer, offset, size) -> Vec<u8>` (blocking), `read_buffer_async(buffer, offset, size) -> PendingRead` |
| Work | `begin_frame()` (starts a frame; bounds the frames in flight), `submit(&CommandList)`, `wait_idle()`, `poll()` (delivers finished async reads without waiting) |
| Present | `create_surface(Box<dyn SurfaceWindow>)`, `configure_surface(surface, SurfaceConfig) -> TextureFormat`, `acquire_frame(surface) -> SurfaceFrame`, `present(surface)` |

`Device` derefs to `dyn Backend` and adds an inherent `submit` that runs `CommandList::validate(&capabilities)` first, so structural rules hold on every backend.

### Ordering

- `write_buffer` / `write_texture` take effect before the next `submit` and are visible to it (WebGPU `queue.writeBuffer`; Vulkan: staging copy plus a barrier owned by the backend). `Device::uploaded_bytes()` counts the bytes written through both since the device was made (R11-33: the renderer reports a frame's uploads from it).
- `write_texture` leaves the written subresources in `CopyDst`; the caller transitions them from there.
- `read_buffer` waits for all submitted work, then copies. It needs `COPY_SRC` usage. It blocks, so it is unavailable on wasm32 (`RhiError::Unsupported`).
- `read_buffer_async` queues the copy after the work submitted so far and returns at once; the bytes land in the `PendingRead` (`take()` returns them once) during a later `poll` natively, or a browser task on wasm32, where it is the only readback. wgpu copies into a staging buffer and maps it; Vulkan copies into a host-visible staging buffer and `poll` delivers it once the timeline semaphore passed the copy's submission; the null backend (the trait default) reads at once.
- Frames in flight: `begin_frame` starts a frame, and what is submitted until the next call belongs to it. It waits until the frame `FRAMES_IN_FLIGHT` (2) back has finished on the GPU, so after any frame at most two frames are submitted and not finished, with a window or without; an asynchronous read started in frame N has landed by the `poll` of frame N + 2. A window adds no rule of its own: `acquire_frame` waits only until its semaphore can be reused. Vulkan waits on the timeline value where that frame's submissions ended; wgpu marks each frame's end with an empty submission and polls until that submission finished (in a browser the wait does nothing and the page's frame callbacks pace the frames); the null backend finishes everything at once. The conformance check `the_cpu_runs_at_most_frames_in_flight_ahead_of_the_gpu` gives every frame a dispatch far slower than recording it.
- Offsets and sizes of buffer writes, reads, copies and clears are multiples of 4. `bytes_per_row` of buffer↔texture copies is a multiple of 256 (WebGPU rule, adopted for both backends).

## Resources

- Buffer: `size`, `BufferUsage` (`VERTEX`, `INDEX`, `UNIFORM`, `STORAGE`, `INDIRECT`, `COPY_SRC`, `COPY_DST`, `QUERY_RESOLVE`).
- Texture: 2D (with array layers) or 3D, mips, `TextureFormat`, `TextureUsage` (`COPY_SRC`, `COPY_DST`, `SAMPLED`, `STORAGE`, `RENDER_TARGET`). One sample per pixel: no MSAA in v1 (the visibility buffer does not need it).
- Formats: `R8Unorm`, `Rgba8Unorm(Srgb)`, `Bgra8Unorm(Srgb)`, `R32Uint`, `Rg32Uint`, `Rgba32Uint`, `R32Float`, `Rg32Float`, `Rgba16Float`, `Rgba32Float`, `Depth16Unorm`, `Depth32Float`. `R32Uint` is a valid color target (visibility buffer), `R32Float` a valid storage texture (HZB).
- Texture view: `texture`, `dimension`, `TextureRange { base_mip, mip_count, base_layer, layer_count }` (`REMAINING = u32::MAX`, as Vulkan).
- Shader: WGSL source text. The WebGPU backend passes it through; the Vulkan backend compiles it with naga (wgsl-in → spv-out). Portable shaders never use `enable wgpu_*` extensions.
- Binding: bind group layout = Vulkan descriptor set layout, ≤ 4 groups in portable code. Entry kinds: uniform buffer, storage buffer (read-only or read-write), sampled texture, storage texture, sampler; each with `ShaderStages` visibility and optional dynamic offsets. A bind group has one entry per layout entry.
- Binding arrays (capability `bindless`): see "Binding arrays" below.
- Pipelines: compute (shader + entry + layout); render (vertex state with optional vertex buffer layouts, optional fragment state with color targets and a `BlendMode`, primitive state, optional depth state). Layouts are always explicit (no auto layout: Vulkan needs them up front).
- Query sets: timestamp queries only.

## Binding arrays

- `BindGroupLayoutEntry.count: Option<NonZeroU32>`: `Some(n)` declares an array of up to `n` descriptors of a storage buffer, sampled texture, storage texture or sampler kind, partially bound and updatable after bind. Every backend checks at layout creation: arrays need `bindless`; `n` ≤ `limits.max_binding_array_elements` (`max_binding_array_sampler_elements` for samplers); no uniform-buffer arrays; a layout holding an array holds no uniform buffers and no dynamic offsets (Vulkan forbids dynamic descriptors in update-after-bind layouts, wgpu forbids both).
- Resources: `BindingResource::BufferArray(Vec<BufferBinding>)`, `TextureViewArray(Vec<TextureViewHandle>)`, `SamplerArray(Vec<SamplerHandle>)` fill slots `0..len`; the rest stay unbound (an empty array binds nothing). A single resource on an array binding fills slot 0. `BindingResource` is `Clone`, no longer `Copy`.
- `update_bind_group(group, &[BindGroupWrite { binding, array_index, resource }])` writes slots `array_index..array_index + len` of array bindings only. Writes are visible to the next `submit`. Slots that submitted work may still read must not be rewritten; other slots may be written while that work runs.
- Checks on creation and update (`validate::check_binding`): the binding is in the layout, the resource kind matches the entry, slots fit `count` (only slot 0 for a non-array binding), every handle exists, buffer ranges fit.
- Shaders declare `binding_array<T, N>` and start with `enable wgpu_binding_array;` (naga 30 requires it). naga's uniformity analysis puts the SPIR-V `NonUniform` decoration on data-dependent indices (with `SPV_EXT_descriptor_indexing`); WGSL needs no annotation. These shaders form the bindless variant; portable shaders never use them.
- Vulkan: array bindings get `PARTIALLY_BOUND | UPDATE_AFTER_BIND | UPDATE_UNUSED_WHILE_PENDING` and their layout `UPDATE_AFTER_BIND_POOL`; their sets come from `UPDATE_AFTER_BIND` pools of one set each (pool sizes scale with `count`). Creation and updates are `vkUpdateDescriptorSets` with `dstArrayElement`. No variable descriptor count: the set always has `count` slots. The naga validator gets the binding-array and non-uniform-indexing capabilities when `bindless`.
- wgpu: bind groups are immutable, so a group keeps its bound resources (refcounted wgpu objects) and `update_bind_group` rebuilds it; work already recorded keeps the old group alive. wgpu arrays bind slots `0..n` without holes and never zero slots, so unbound slots below the highest bound one repeat the first bound descriptor, and a group with an empty array has no wgpu bind group until a slot is written (`SetBindGroup` on it fails with `Unsupported`).

## Command list

`CommandList { commands: Vec<Command> }`, recorded with `push`. `Command` variants:

- Passes: `BeginRenderPass(RenderPassDesc)` / `EndRenderPass` (attachments with `LoadOp`/`StoreOp`, optional pass timestamps; Vulkan: dynamic rendering), `BeginComputePass(ComputePassDesc)` / `EndComputePass` (WebGPU needs them; Vulkan only uses them for timestamps).
- State: `SetRenderPipeline`, `SetComputePipeline`, `SetBindGroup { index, group, dynamic_offsets }`, `SetVertexBuffer`, `SetIndexBuffer`.
- Viewport and scissor (render pass only): `SetViewport { x, y, width, height }` and `SetScissor { x, y, width, height }`, see "Viewport and scissor" below.
- Draws (render pass only): `Draw`, `DrawIndexed`, `DrawIndirect { buffer, offset, count }`, `DrawIndexedIndirect { buffer, offset, count }`. `count > 1` is multi-draw: it draws `count` consecutive argument blocks in order and is valid on every device. The backend decides whether it is one GPU command, and there is no capability for it: validation never rejects it and a recorder asks nothing before issuing one. The Vulkan backend records one `vkCmdDrawIndirect` when the device has `multiDrawIndirect` and takes that many blocks, and one draw per block otherwise. The WebGPU backend hands the count to wgpu, which records one command on a native adapter that can and one `drawIndirect` per block elsewhere, always in a browser (WebGPU has no multi-draw call). `DrawIndirectCount { buffer, offset, count_buffer, count_offset, max_count }` draws up to `max_count` blocks, the GPU reading how many from a `u32` in `count_buffer` (both need `INDIRECT` usage); it needs `capabilities.draw_indirect_count` (Vulkan `vkCmdDrawIndirectCount`; wgpu `multi_draw_indirect_count`, which the WebGPU backend never enables, so validation rejects it there).
- Dispatch (compute pass only): `Dispatch { x, y, z }`, `DispatchIndirect { buffer, offset }`.
- Transfer (outside passes): `CopyBufferToBuffer`, `CopyBufferToTexture`, `CopyTextureToBuffer`, `ClearBuffer`.
- Sync (outside passes): `Barrier { buffers, textures }` with `ResourceState` before/after.
- Queries: `WriteTimestamp` (outside passes, needs `Timestamps::Anywhere`), `ResolveQuerySet` (outside passes).

Indirect argument layouts are the WebGPU/Vulkan ones: draw = 4 × u32 (`vertex_count, instance_count, first_vertex, first_instance`), indexed draw = 5 × u32 (`index_count, instance_count, first_index, base_vertex: i32, first_instance`), dispatch = 3 × u32. Non-zero `first_instance` needs `indirect_first_instance`.

`CommandList::validate(&Capabilities)` checks: passes do not nest and are closed by the end of the list; draws happen in a render pass after a render pipeline is set; viewports and scissors are set in a render pass; dispatches happen in a compute pass after a compute pipeline is set; transfer, barrier and query commands happen outside passes; timestamp commands match `capabilities.timestamps`.

### Viewport and scissor

Both commands name a rectangle of texels of the render pass's attachments: `x`, `y` is its top-left texel, `y` counted down from the top row, and `width`, `height` its size. The same four numbers are the same texels on every backend.

- `SetViewport` is where clip space lands: clip-space x from −1 to 1 runs from the rectangle's left edge to its right, y from −1 to 1 from its bottom edge to its top (y up, as without a viewport), and depth from 0 to 1. A triangle is clipped to the rectangle, so a draw under a viewport changes no texel outside it.
- `SetScissor` is the texels a draw may change, whatever the viewport. It may be empty (width or height 0): draws under it change nothing, so a clip rectangle that collapses needs no special case in the caller.
- Every render pass starts with both as the whole attachment. A pass that sets neither draws over all of it, and what one pass sets does not reach the next. Within a pass each stays until it is set again.
- A rectangle lies inside the attachments (`x + width` and `y + height` do not pass their size): inside the smallest when they differ in size, and a view of mip *n* has that mip's size. A viewport is also not empty, which Vulkan forbids. Otherwise `submit` fails with `RhiError::Validation` and records nothing. The check is the RHI's own (`validate::check_rects`), run by every backend with the sizes of its views, the null backend included, because wgpu accepts a viewport that reaches outside the attachment.
- There is one viewport and one scissor, and no depth range other than 0 to 1.
- No command clears a rectangle (WebGPU has none), and `LoadOp::Clear` clears the whole attachment. A pass that owns one rectangle of a texture loads the attachment and clears its rectangle with a draw inside the scissor.

### Barriers and resource states

`ResourceState`: `Undefined`, `CopySrc`, `CopyDst`, `VertexBuffer`, `IndexBuffer`, `IndirectArgs`, `ShaderRead(ShaderStages)`, `ShaderReadWrite(ShaderStages)`, `ColorTarget`, `DepthWrite`, `DepthRead`, `Present`.

- `ShaderRead` covers uniform reads, read-only storage buffers and sampled textures (Vulkan layout `SHADER_READ_ONLY_OPTIMAL`). `ShaderReadWrite` covers writable storage buffers and any storage texture (layout `GENERAL`). The stages select the Vulkan pipeline stages.
- Texture barriers carry a `TextureRange`, so a HZB build can transition one mip at a time.
- The caller (the render graph) states every transition; the RHI never inserts barriers of its own between commands. New resources start `Undefined`.
- The conformance checks state every barrier Vulkan needs, so they double as the spec of correct barrier use (chosen over having the Vulkan backend insert conservative barriers).
- The Vulkan backend translates each `Barrier` into one `vkCmdPipelineBarrier2`: buffer barriers over the whole buffer, image barriers per subresource. It tracks the current image layout of every texture subresource (as of the end of all recorded work) and takes the old layout from that tracking, not from `before`, so a stale `before` never discards texels; when the two disagree the barrier waits for all earlier work. Render pass attachments and copies need their subresources in the matching state (`ColorTarget`, `DepthWrite`/`DepthRead`, `CopySrc`, `CopyDst`, or `ShaderReadWrite`'s `GENERAL` layout); otherwise `submit` fails with `RhiError::Validation` and records nothing. Sampled and storage bindings are not checked.
- The WebGPU backend ignores barriers. The render graph must still obey WebGPU usage scopes (no storage-write and sampled use of one subresource in the same render pass), so it splits passes where Vulkan alone would only need a barrier.

## Capabilities (R4.3)

`Capabilities` is filled per adapter at device creation; upper layers branch on it.

- `backend: BackendKind` (`Null`, `WebGpu`, `Vulkan`), `adapter_name`.
- Features: `draw_indirect_count`, `indirect_first_instance`, `immediate_size` (push constants; 0 = none), `bindless`, `subgroups: Option<SubgroupSize { min, max }>`, `int64_atomics: Int64Atomics { None, MinMax, All }`, `shared_int64_atomics`, `image_int64_atomics`, `mesh_shader`, `timestamps: Timestamps { None, PassBoundaries, Anywhere }`, `timestamp_period_ns`, `async_compute`, `shader_f16`.
- `limits: Limits`: `max_bind_groups`, `max_buffer_size`, `max_storage_buffer_binding_size`, `max_storage_buffers_per_stage`, `max_compute_workgroup_storage_size`, `max_compute_invocations_per_workgroup`, `max_compute_workgroups_per_dimension`, `max_texture_dimension_2d`, `max_color_attachments`, `max_binding_array_elements`, `max_binding_array_sampler_elements` (descriptors a stage reaches through binding arrays; 0 without `bindless`).

The WebGPU backend requests only WebGPU-standard features the adapter supports (`Features::all_webgpu_mask()`) and the WebGPU default limits (`Limits::default()`), natively too, so native tests see what a browser allows. Under that rule: `draw_indirect_count = false`, `subgroups = None`, `int64_atomics = None`, `mesh_shader = false`, `immediate_size = 0`, `bindless = false`, `timestamps = PassBoundaries` when `timestamp-query` exists. `Device::webgpu_native_extended()` (`WgpuBackend::new_extended`) is the same device plus, when the adapter has all of `TEXTURE_BINDING_ARRAY`, `BUFFER_BINDING_ARRAY`, `STORAGE_RESOURCE_BINDING_ARRAY`, `PARTIALLY_BOUND_BINDING_ARRAY` and `SAMPLED_TEXTURE_AND_STORAGE_BUFFER_ARRAY_NON_UNIFORM_INDEXING` (plus `STORAGE_TEXTURE_ARRAY_NON_UNIFORM_INDEXING` when present), those features, the adapter's binding-array limits and `bindless = true`. In the browser it equals `webgpu()`. The Vulkan backend reports raw Vulkan feature bits (e.g. buffer int64 atomics on the Arc B580 that wgpu hides).

The Vulkan backend fills every field from `vkGetPhysicalDevice{Features2,Properties2}` and enables every feature the device has (except robustness, which shaders replace with bounds checks): `int64_atomics = All` when `shaderBufferInt64Atomics`, `shared_int64_atomics` from `shaderSharedInt64Atomics`, `image_int64_atomics` from `VK_EXT_shader_image_atomic_int64`, `subgroups` from the 1.3 min/max subgroup size, `timestamps = Anywhere` when the queue has timestamp bits, `immediate_size = maxPushConstantsSize`, limits from `VkPhysicalDeviceLimits` (`max_buffer_size` from 1.3 properties). `bindless` requires `runtimeDescriptorArray`, `descriptorBindingPartiallyBound`, `descriptorBindingUpdateUnusedWhilePending`, `descriptorBindingSampledImageUpdateAfterBind`, `descriptorBindingStorageImageUpdateAfterBind`, `descriptorBindingStorageBufferUpdateAfterBind`, `shaderSampledImageArrayNonUniformIndexing` and `shaderStorageBufferArrayNonUniformIndexing` (all enabled when present, like every feature); `max_binding_array_elements` is the smallest of the per-stage update-after-bind limits for storage buffers, sampled images, storage images and resources, `max_binding_array_sampler_elements` the per-stage update-after-bind sampler limit. Features without an RHI command yet (mesh shaders, async compute, immediates) are reported but not usable.

Render paths derived from capabilities: see `docs/research/virtual-geometry.md` §8.5. The base tier (compute culling, `DrawIndirect` with vertex pulling into an `R32Uint` visibility target, `DispatchIndirect`) runs on every backend.

## Vulkan backend

- `Device::vulkan()` loads the Vulkan loader at run time (`ash::Entry::load`) and picks a Vulkan 1.3 device with a graphics + compute queue: discrete, then integrated, virtual, CPU. `LUNA_VK_DEVICE=<substring>` keeps only devices whose name contains it (case-insensitive). No loader or no such device is `RhiError::NoAdapter`.
- The Khronos validation layer is enabled when installed; debug-utils messages go to `log` (target `luna_rhi::vulkan`, validation errors at `Error`). Where it is not installed the device opens without it, unless the environment variable `LUNA_VK_REQUIRE` (a comma-separated list of what the machine's Vulkan must have) names `validation`: then opening the device is an error.
- Shaders: naga parses and validates the WGSL against the device's features (int64, int64 atomics, f16, …), then writes SPIR-V 1.6 with `@group(N) @binding(M)` as set N, binding M and bounds-checked accesses. Pipelines check that the entry point exists for their stage. The vertex stage keeps WebGPU's y-up clip space through a negative viewport height: the viewport every render pass begins with and the one `SetViewport` sets both start at the rectangle's bottom edge and have its height negated. Viewport and scissor are dynamic state of every render pipeline.
- Bind groups are descriptor sets allocated from per-layout pools of 64 sets (one set for layouts with binding arrays; a new pool when one is full). Each pipeline owns a `VkPipelineLayout` built from its layout's bind group layouts, so destroying RHI layouts never invalidates a pipeline. Bind groups set before a pipeline are bound at the next draw or dispatch.
- Submission: one queue, one timeline semaphore; each submit signals the next value. Host writes are recorded into an upload command buffer that runs first in the next submit, followed by a memory barrier to all commands.
- Host writes (`write_buffer`, `write_texture`) copy their bytes into a persistently mapped 4 MiB staging ring, created by the first write, and record a copy from it. The upload command buffer starts with a barrier from all earlier commands' reads and writes to transfer writes, so a write never races a submission still reading or writing its destination, and a copy overlapping an earlier copy of the same upload into the same buffer gets a transfer-to-transfer barrier first (R11-33: found by synchronization validation; `conformance::rewrites_land_in_order_with_earlier_submits`). Ranges are 16-byte aligned (every texel size divides 16) and never wrap the end of the ring; the ranges handed out before a submission are given back once the timeline passes it. A write that finds no room, after giving back what completed, gets a staging buffer of its own, freed after the next submission, so writes never wait for the GPU and writes larger than the ring still work. `read_buffer` submits a copy into a host-visible buffer and waits. Destroyed objects are freed once the timeline passes the last submission that could use them.
- `DrawIndirect`/`DrawIndexedIndirect` with `count > 1` is one `vkCmdDrawIndirect` when `multiDrawIndirect` exists and `count` is within the device's `maxDrawIndirectCount`, else one draw per block. Tests open the device with the feature left off (`Device::vulkan_without_multi_draw()`, hidden from the documentation) to run that loop on hardware that has the feature. Pass timestamps reset their queries and write at the pass's begin (top of pipe) and after its end (all commands); `ResolveQuerySet` is `vkCmdCopyQueryPoolResults` (64-bit, wait).
- Surfaces: `create_surface` uses ash-window (all window-system surface extensions are enabled at instance creation); `configure_surface` waits idle and (re)creates the swapchain (FIFO for vsync, else mailbox or immediate); `acquire_frame` signals a semaphore the next submission waits on; `present` submits an empty batch signalling a per-image semaphore and presents. Not covered by headless tests.

## Surfaces

`create_surface` takes a `Box<dyn SurfaceWindow>` (any `raw-window-handle` 0.6 window + display, e.g. `Arc<winit::Window>`; on the web a winit window bound to a canvas). `configure_surface` returns the chosen format. `acquire_frame` returns `SurfaceFrame { texture, view }`; both handles are valid until `present`. The caller transitions the frame texture to `Present` before presenting.

## Errors

`RhiError`: `NoAdapter`, `InvalidHandle(&'static str)`, `Validation(String)`, `Unsupported(&'static str)`, `Backend(String)`. The WebGPU backend wraps wgpu calls in validation error scopes and returns their errors natively. On the web a scope's result arrives asynchronously, so calls run without scopes and every error reaches the uncaptured-error handler (`Device::on_uncaptured_error`), which the backend registers where it creates the device, natively too. The handler keeps the first error, and `Backend::device_error` returns it from then on (`None` on the other backends); a device loss is not an error there. `WgpuBackend::without_error_scopes` (hidden, for tests) runs natively the way the web does: `an_error_raised_outside_any_call_stays_the_device_error` creates an invalid shader, the call succeeds and the parse error is the device error, and stays after a second one.

## Testing

- `luna_rhi::conformance` holds backend-generic checks, each a `conformance::Check = fn(&mut Device)` and listed in `conformance::ALL`: buffer round trip, host writes several megabytes in all between submits that are never waited on plus one write larger than the Vulkan staging ring (also on the null backend), compute writes a storage buffer, dispatch indirect with GPU-written arguments, triangle render-to-texture with pixel readback, viewports and a scissor (two triangles land in the two halves of one target through two viewports and a third in the part of a smaller viewport that a scissor leaves, none crossing its viewport's edge; the next pass starts with both as the whole target and, loading, keeps the texels it does not draw; a draw under an empty scissor changes no texel; an empty viewport, a rectangle past an edge and one larger than the attached mip are refused; on the null backend, which draws nothing, the same list is accepted and the same rectangles refused), multi-draw indirect with vertex pulling and a zeroed (culled) argument slot, an indirect draw and an indexed indirect draw of two argument blocks that both draw (on WebGPU, and on Vulkan with the device's multi-draw feature and with it left off; whether a count is one command or a loop on Vulkan has a unit test), draw indirect count reading its count from a buffer (without the capability: the submit is refused as invalid, so the command reaches no backend), `R32Uint` color target with reverse-Z depth and an all-ones integer clear, pass timestamps (skipped without the capability), a render target sampled by compute and then copied (layout sequence), a `write_texture` upload sampled by compute, a dynamic uniform offset set before the pipeline, and (skipped without `bindless`) a partially bound storage buffer array read with per-invocation indices from a buffer, a sampled texture array plus sampler array sampled with such indices, and `update_bind_group` replacing one slot and filling an unbound one between two submits. The WebGPU and Vulkan backends run the same functions. Two async readback checks run beside them: `async_readback_after_submitted_work` (also on the null backend) and `async_readback_does_not_wait_for_the_gpu` (nothing delivered before a poll; GPU backends only).
- The checks follow WebGPU usage scopes. Example: a buffer written as storage and then read as indirect arguments must not be bound as storage in the dispatch that reads it, so writer and reader get separate bind groups.
- WebGPU backend tests run natively on wgpu+Vulkan with WebGPU limits on whatever adapter wgpu picks; the binding array checks run on `webgpu_native_extended()` (B580, lavapipe with `VK_ICD_FILENAMES=/usr/share/vulkan/icd.d/lvp_icd.json`). Without an adapter they print a skip message and pass.
- Vulkan backend tests (`--features vulkan`) run the conformance checks plus capability, shader and barrier-error checks on the default Vulkan device, or the one `LUNA_VK_DEVICE` picks; without a Vulkan 1.3 device they print a skip message and pass. Error-level debug-utils messages (validation layer, when installed) fail the test. The capability check asserts on any adapter that the report agrees with itself (binding arrays have room exactly where `bindless` is true), and asserts the capabilities `LUNA_VK_REQUIRE` names (`bindless`, `draw_indirect_count`, `int64_atomics`, `shared_int64_atomics`, `image_int64_atomics`, `mesh_shader`); with the variable set, a machine without a Vulkan device fails these tests instead of skipping them.
- A test file whose tests open GPU devices opens one at a time: each test takes the file's lock before it opens its device and holds it until the device is dropped, so the harness's parallel threads never hold two devices at once (without the lock, up to 16 of the Vulkan file's devices are open together). wgpu devices created on parallel threads crash the Vulkan loader inside wgpu's object naming, and Vulkan devices opened by every test at once have left all the test threads parked inside the NVIDIA driver until the run was killed. On an idle B580 the Vulkan file takes 1.0 s this way, 0.5 s with every test's device open at once.
- Handle tests: a destroyed handle never aliases, even after 70 000 reuses of its slot; a handle from another live device, or from a dropped device, is rejected by a new one (null backend, and the dropped-device case on Vulkan). The staging ring's bookkeeping has unit tests (no overlap, reuse after completion, no wrap, oversized writes).
- The null backend is tested for command-list validation, handle checks and binding array validation (`NullBackend::with_capabilities` fakes `bindless`); render graph tests use it. It emulates buffer bytes (host writes, reads, buffer copies, clears) but not textures or shaders.

## Out of v1

MSAA, several viewports or a viewport depth range, a clear of a rectangle, immediates/push constants, stencil, mesh-shader commands, async compute queue, render bundles, barrier state validation in the null backend.
