# RHI research: Vulkan 1.3 (`ash`) vs WebGPU (`wgpu` / browser)

Question (issue #4): what common subset and what hard differences between Vulkan 1.3 and browser WebGPU must the luna-engine RHI model? How do existing Rust RHIs structure their backends? Is "`ash` for Vulkan + `wgpu` for WebGPU" a sensible split? Which crate versions are current?

Context: requirements R1.2 (native Vulkan + browser WebGPU), R4.1–R4.3 (RHI with per-backend feature/limit negotiation), R5.3 (GPU-driven rendering) and R5.4 (virtual geometry / meshlets) in `docs/requirements.md`.

Researched 2026-11-05. Primary sources pinned to: WebGPU spec `gpuweb/gpuweb@4e829b3` (2026-10-31), wgpu tag `v30.0.1`, Vulkan-Docs `main`, ash `master@8844f6b`.

Link prefixes used below:
- `GPUWEB` = https://github.com/gpuweb/gpuweb/blob/4e829b310ba7381034b93b974eb1a6aabfb464f7
- `WGPU` = https://github.com/gfx-rs/wgpu/blob/v30.0.1
- `VKDOCS` = https://github.com/KhronosGroup/Vulkan-Docs/blob/main

## TL;DR

- The **common subset** is: explicit pipelines and pipeline layouts, ≤4 descriptor sets / bind groups, uniform/storage buffers with dynamic offsets, compute, `drawIndirect` / `drawIndexedIndirect` / `dispatchIndirect`, one graphics+compute queue, and 128 MiB storage-buffer bindings.
- The **hard differences** on WebGPU are:
  - no explicit barriers (the implementation syncs at usage-scope boundaries);
  - no multi-draw-indirect and no draw-indirect-count;
  - no mesh shaders;
  - no bindless (it is still a draft proposal);
  - no buffer device address and no async-compute queue;
  - WGSL is the only shader input;
  - timestamps only at pass boundaries, and quantized;
  - 64-bit atomics only as `atomic<vec2u>` min/max behind an optional feature;
  - push constants ("immediates") capped at 64 bytes and only just shipping.
- **`ash` (Vulkan) + `wgpu` (WebGPU) is a reasonable split.** wgpu-hal itself depends on `ash ^0.38` and `gpu-allocator ^0.28`, so the native tree has a single `ash`. wgpu running natively on Vulkan/lavapipe lets the WebGPU backend's Rust code run headlessly in CI. Caveat: native wgpu runs wgpu-core plus naga, not the browser's implementation (Dawn/Tint, etc.), so browser-specific behaviour still needs a real-browser test lane.
- **Local probe:**
  - Intel Arc B580 (Mesa 26.0.8) and lavapipe both report Vulkan 1.4.335 with every probed feature present, including mesh shaders.
  - One exception: on the B580, `shaderSharedInt64Atomics` is false, so **wgpu hides 64-bit atomics on the B580** even though raw Vulkan exposes buffer int64 atomics. This is a concrete case where the `ash` backend sees more of the hardware than wgpu does.

## 1. Current crate versions (crates.io, 2026-11-05)

| Crate | Latest | Released | Notes |
|---|---|---|---|
| `ash` | 0.38.0+1.3.281 | 2024-04-01 | Still the newest release. `master` is `0.38.0+1.4.352` (Vulkan 1.4 headers) but unreleased ([ash master Cargo.toml](https://github.com/ash-rs/ash/blob/master/ash/Cargo.toml), commit `4347a09` "Update Vulkan-Headers to 1.4.352"). The 1.3.281 headers already contain `VK_EXT_mesh_shader` (the probe below compiles against it). |
| `wgpu` / `wgpu-hal` | 30.0.1 | 2026-08-22 | MSRV 1.87 (`cargo info wgpu`). |
| `naga` | 30.0.1 | 2026-08-22 | Versioned with wgpu. |
| `winit` | 0.30.13 stable; 0.31.0-beta.4 | 2026-03-02 / 2026-10-24 | 0.31 is still in beta ([crates.io versions API](https://crates.io/api/v1/crates/winit/versions)). |
| `gpu-allocator` | 0.28.0 | 2025-09-26 | Depends on `ash ^0.38` (optional) ([deps](https://crates.io/api/v1/crates/gpu-allocator/0.28.0/dependencies)). |
| `ash-window` | 0.13.0 | 2024-04-01 | raw-window-handle → `VkSurfaceKHR`. |
| `raw-window-handle` | 0.6.2 | | Used by wgpu 30 ([deps](https://crates.io/api/v1/crates/wgpu/30.0.1/dependencies)). |

`wgpu-hal 30.0.1` depends on `ash ^0.38` and `gpu-allocator ^0.28` (non-wasm only), plus `web-sys`/`js-sys` on wasm ([deps](https://crates.io/api/v1/crates/wgpu-hal/30.0.1/dependencies)). An `ash` backend at 0.38 therefore shares one `ash` with wgpu's native Vulkan path.

## 2. Local machine probe

Two throwaway programs live outside the repo:
- `/tmp/claude-1000/ash-probe/src/main.rs` (ash 0.38): `vkGetPhysicalDeviceFeatures2`/`Properties2` with the 1.1/1.2/1.3, mesh-shader and image-int64-atomic chains.
- `/tmp/claude-1000/wgpu-probe/src/main.rs` (wgpu 30): adapter features/limits, plus a WGSL compute smoke test.

Loader: libvulkan 1.4.341. Only Mesa layers are installed (`/usr/share/vulkan/explicit_layer.d`); **the Khronos validation layer is not installed.**

| Vulkan property | Intel Arc B580 (BMG G21, Mesa 26.0.8 ANV) | lavapipe (llvmpipe, LLVM 21.1.8) |
|---|---|---|
| apiVersion | 1.4.335 | 1.4.335 |
| shaderInt64 / shaderInt16 / shaderFloat16 | yes / yes / yes | yes / yes / yes |
| multiDrawIndirect, drawIndirectFirstInstance | yes, yes | yes, yes |
| drawIndirectCount (1.2) | yes | yes |
| shaderBufferInt64Atomics | **yes** | yes |
| shaderSharedInt64Atomics | **no** | yes |
| shaderImageInt64Atomics (`VK_EXT_shader_image_atomic_int64`) | yes | yes |
| descriptorIndexing, runtimeDescriptorArray, partiallyBound, variableCount, nonUniform sampled | all yes | all yes |
| bufferDeviceAddress, timelineSemaphore, scalarBlockLayout | yes | yes |
| dynamicRendering, synchronization2, maintenance4 (1.3) | yes | yes |
| subgroupSizeControl, computeFullSubgroups | yes | yes |
| `VK_EXT_mesh_shader` meshShader / taskShader | yes / yes | yes / yes |
| Other extensions present | swapchain, descriptor_buffer, ray_query, acceleration_structure, shader_object, maintenance5/6, push_descriptor, dynamic_rendering_local_read, memory_budget | same set |
| Subgroup size (min/max) | 32 (16/32); ops: basic, vote, arithmetic, ballot, shuffle(+relative), clustered, quad, rotate | 8 (8/8); same ops; stages: fragment, compute, task, mesh only |
| maxPushConstantsSize / maxBoundDescriptorSets | 256 / 8 | 256 / 8 |
| maxStorageBufferRange | 4 GiB − 1 | 128 MiB |
| maxComputeSharedMemorySize | 48 KiB | 32 KiB |
| timestamps | all queues, 64 valid bits, period 52.08 ns | 64 bits, period 1 ns |
| Queue families | gfx+compute+transfer, compute+transfer, transfer (async compute available) | one family |

wgpu 30 on the same devices (Vulkan backend):
- Both report MULTI_DRAW_INDIRECT_COUNT, SHADER_INT64, TEXTURE_INT64_ATOMIC, SUBGROUP, EXPERIMENTAL_MESH_SHADER, TIMESTAMP_QUERY(+INSIDE_PASSES), IMMEDIATES (max 256 B), TEXTURE_BINDING_ARRAY and INDIRECT_FIRST_INSTANCE, with max_bind_groups 8.
- **On the B580, `SHADER_INT64_ATOMIC_MIN_MAX` and `SHADER_INT64_ATOMIC_ALL_OPS` are false.** wgpu-hal sets both flags only when buffer **and** shared int64 atomics are present ([`WGPU/wgpu-hal/src/vulkan/adapter.rs#L775-L780`](https://github.com/gfx-rs/wgpu/blob/v30.0.1/wgpu-hal/src/vulkan/adapter.rs#L775-L780)).
- A device created with `Features::all_webgpu_mask()` features and `Limits::default()` (the WebGPU default tier) ran a WGSL storage-buffer + atomic compute shader correctly on both devices (sum 4032 = expected). This also works with `VK_ICD_FILENAMES=/usr/share/vulkan/icd.d/lvp_icd.json` alone, so the headless CI path is confirmed.

## 3. Common subset and hard differences

| Area | Vulkan 1.3 | WebGPU (browser) | RHI consequence |
|---|---|---|---|
| Binding | Descriptor sets; core minimum maxBoundDescriptorSets is 4 (7 in the 1.4 profile) ([`VKDOCS/chapters/limits.adoc`](https://github.com/KhronosGroup/Vulkan-Docs/blob/main/chapters/limits.adoc)) | Bind groups; `maxBindGroups` = 4, `maxBindingsPerBindGroup` = 1000, `maxStorageBuffersPerShaderStage` = 8 ([`GPUWEB/spec/index.bs#L1690-L1760`](https://github.com/gpuweb/gpuweb/blob/4e829b310ba7381034b93b974eb1a6aabfb464f7/spec/index.bs#L1690)) | Model "bind group = descriptor set", ≤4 groups, with dynamic offsets |
| Bindless | Descriptor indexing (optional in 1.2; true on both probes) ([`VKDOCS/xml/vk.xml`](https://github.com/KhronosGroup/Vulkan-Docs/blob/main/xml/vk.xml) VK_VERSION_1_2 `depends="VK_EXT_descriptor_indexing"`) | Draft proposal only ([`GPUWEB/proposals/bindless.md`](https://github.com/gpuweb/gpuweb/blob/4e829b310ba7381034b93b974eb1a6aabfb464f7/proposals/bindless.md), "Status: Draft") | Capability; fallback to bounded per-material groups or atlases |
| Push constants | ≥128 B (256 B in the 1.4 profile) | `immediates`: `maxImmediateSize` = 64 ([spec L1704](https://github.com/gpuweb/gpuweb/blob/4e829b310ba7381034b93b974eb1a6aabfb464f7/spec/index.bs#L1704); [proposal](https://github.com/gpuweb/gpuweb/blob/4e829b310ba7381034b93b974eb1a6aabfb464f7/proposals/immediate-data.md) "Merged") | `immediate_size` limit; fall back to a dynamic-offset uniform buffer |
| Sync | Explicit `vkCmdPipelineBarrier2`, layouts, semaphores (sync2 required in 1.3) | Implicit, validated per usage scope | RHI carries resource states; WebGPU backend ignores them |
| Indirect | draw/drawIndexed/dispatch indirect; `multiDrawIndirect` (1.0 feature); `drawIndirectCount` (1.2, optional) | draw/drawIndexed/dispatch indirect only; `indirect-first-instance` optional | MDI and count are capabilities |
| Storage size | `maxStorageBufferRange` ≥ 2^27 (128 MiB) | `maxStorageBufferBindingSize` = 128 MiB, `maxBufferSize` = 256 MiB (defaults; can be raised to the adapter limit) ([spec L1817, L1851](https://github.com/gpuweb/gpuweb/blob/4e829b310ba7381034b93b974eb1a6aabfb464f7/spec/index.bs#L1817)) | Same 128 MiB floor on both: design pools around it |
| GPU pointers | `bufferDeviceAddress` required in 1.3 | None | Do not expose to upper layers |
| 64-bit atomics | `shaderBufferInt64Atomics` optional (1.2) | `atomic-vec2u-min-max` feature: min/max only, on `atomic<vec2u>` ([spec](https://github.com/gpuweb/gpuweb/blob/4e829b310ba7381034b93b974eb1a6aabfb464f7/spec/index.bs#L17667)) | Tiered capability |
| Subgroups | Core 1.1; size control required in 1.3 | Optional `subgroups` feature | Capability + size range |
| Mesh shaders | `VK_EXT_mesh_shader` | Not in `GPUFeatureName` ([spec L1549-1575](https://github.com/gpuweb/gpuweb/blob/4e829b310ba7381034b93b974eb1a6aabfb464f7/spec/index.bs#L1549)) | Vulkan-only accelerator |
| Timestamps | Anywhere (`vkCmdWriteTimestamp2`) | Optional `timestamp-query`; only `timestampWrites` at pass begin/end; coarsened | Tiered capability |
| Queues | Multiple families (B580: dedicated compute + transfer) | One `device.queue` (multi-queue is marked `POSTV1`, [spec L1200](https://github.com/gpuweb/gpuweb/blob/4e829b310ba7381034b93b974eb1a6aabfb464f7/spec/index.bs#L1200)) | Async compute is a capability |
| CPU mapping | Persistent maps | `mapAsync` ([spec L849](https://github.com/gpuweb/gpuweb/blob/4e829b310ba7381034b93b974eb1a6aabfb464f7/spec/index.bs#L849)) + `queue.writeBuffer` | Upload/readback API must be async-shaped |
| Shaders | SPIR-V | WGSL text only (`GPUShaderModuleDescriptor.code` is WGSL, [spec L7194-7205](https://github.com/gpuweb/gpuweb/blob/4e829b310ba7381034b93b974eb1a6aabfb464f7/spec/index.bs#L7194)) | Author WGSL; naga → SPIR-V |
| Presentation | `VK_KHR_surface` + swapchain | `GPUCanvasContext` on an HTML canvas | Surface abstraction differs per target |

### 3.1 Resource and binding model

- Vulkan 1.3 requires these features ([`vk.xml`](https://github.com/KhronosGroup/Vulkan-Docs/blob/main/xml/vk.xml) `VK_VERSION_1_3` "Feature requirements" block): `dynamicRendering`, `synchronization2`, `maintenance4`, `bufferDeviceAddress`, `vulkanMemoryModel`, `subgroupSizeControl`, `computeFullSubgroups`, `inlineUniformBlock`, `shaderZeroInitializeWorkgroupMemory`, `robustImageAccess`.
- Vulkan 1.3 does **not** require `descriptorIndexing`, `drawIndirectCount` or `shaderBufferInt64Atomics`. In `VK_VERSION_1_2` they sit under `<require depends=...>`, and the spec appendix calls them optional ([versions appendix](https://docs.vulkan.org/spec/latest/appendices/versions.html)).
- WebGPU binding:
  - Bind groups are immutable and are created against a `GPUBindGroupLayout`.
  - Pipelines take a pipeline layout of up to `maxBindGroups` (4) layouts.
  - Dynamic offsets are limited by `maxDynamicUniform/StorageBuffersPerPipelineLayout`.
  - Compat-mode devices may report 0 storage buffers in the vertex stage (`maxStorageBuffersInVertexStage` compat value 0, [spec ~L1755](https://github.com/gpuweb/gpuweb/blob/4e829b310ba7381034b93b974eb1a6aabfb464f7/spec/index.bs#L1753)). Only core-feature devices are relevant here.
- naga's SPIR-V writer maps WGSL `@group(N) @binding(M)` to `DescriptorSet N / Binding M` when the binding has no `binding_map` entry and `fake_missing_bindings` is set. An explicit `binding_map` can remap it ([`WGPU/naga/src/back/spv/writer.rs#L527-L540`](https://github.com/gfx-rs/wgpu/blob/v30.0.1/naga/src/back/spv/writer.rs#L527)). That is why "bind group == descriptor set" is the natural shared shape.

### 3.2 Push constants / immediates

- WebGPU merged "immediate data" (`var<immediate>`, `maxImmediateSize` 64) ([proposal](https://github.com/gpuweb/gpuweb/blob/4e829b310ba7381034b93b974eb1a6aabfb464f7/proposals/immediate-data.md)).
- Chrome lists "Immediates" under Chrome 149–150 and advises feature-detecting the `immediate_address_space` WGSL language extension ([New in WebGPU 149–150](https://developer.chrome.com/blog/new-in-webgpu-149-150)).
- wgpu 30 has `Features::IMMEDIATES` but says "WebGPU support is currently a proposal" ([`WGPU/wgpu-types/src/features.rs` ~L1785-1812](https://github.com/gfx-rs/wgpu/blob/v30.0.1/wgpu-types/src/features.rs)). On wasm, treat it as unavailable until wgpu's web backend catches up.
- naga lowers `AddressSpace::Immediate` to SPIR-V `PushConstant` ([`WGPU/naga/src/back/spv/helpers.rs#L57`](https://github.com/gfx-rs/wgpu/blob/v30.0.1/naga/src/back/spv/helpers.rs#L57)), so one WGSL source covers both backends.

### 3.3 Barriers vs implicit sync

- WebGPU builds and validates **usage scopes** during encoding: each compute dispatch is one scope, and a whole render pass is one scope ([spec L1198-1240](https://github.com/gpuweb/gpuweb/blob/4e829b310ba7381034b93b974eb1a6aabfb464f7/spec/index.bs#L1198)). Within a scope a subresource may only have compatible usages, e.g. not storage-write plus sampled in the same render pass. The storage exception allows the same buffer as storage across draws in a pass, and disjoint ranges at once (L1176-1186).
- The implementation inserts the hardware barriers itself. The engine cannot express or elide them.
- wgpu-hal (the layer under wgpu-core) instead requires explicit `transition_buffers` / `transition_textures` calls ([`WGPU/wgpu-hal/src/lib.rs#L1448`](https://github.com/gfx-rs/wgpu/blob/v30.0.1/wgpu-hal/src/lib.rs#L1448); README "You must record explicit barriers"). That is the shape a Vulkan-first RHI should have.
- R5.1's RenderGraph already derives barriers, so it emits explicit transitions. The WebGPU backend drops them, and the graph must also respect the usage-scope rules: split passes where Vulkan would only need a barrier inside one render pass.

### 3.4 Indirect draw, MDI, draw-indirect-count

- WebGPU core has `drawIndirect`, `drawIndexedIndirect` and `dispatchWorkgroupsIndirect`. `indirect-first-instance` is an optional feature ([spec feature list](https://github.com/gpuweb/gpuweb/blob/4e829b310ba7381034b93b974eb1a6aabfb464f7/spec/index.bs#L1549)).
- WebGPU has neither multi-draw-indirect nor indirect-count. Chrome has had "Experimental support for multi-draw indirect" since Chrome 131 ([Chrome blog index](https://developer.chrome.com/blog/new-in-webgpu-149-150)).
- wgpu's web backend **emulates** `multi_draw_indirect` with a CPU loop of `drawIndirect` calls (16- or 20-byte stride) ([`WGPU/wgpu/src/backend/webgpu.rs#L3725-L3750`](https://github.com/gfx-rs/wgpu/blob/v30.0.1/wgpu/src/backend/webgpu.rs#L3725)).
- `MULTI_DRAW_INDIRECT_COUNT` is native-only (DX12, Vulkan 1.2+) ([features.rs ~L870-887](https://github.com/gfx-rs/wgpu/blob/v30.0.1/wgpu-types/src/features.rs)).
- Consequence for R5.3: the GPU culling output must work without a GPU-side count. For example, write `instanceCount = 0` for culled slots and issue a CPU-known max count. Or compact into one argument block for a single indirect draw with vertex pulling.

### 3.5 Storage buffer limits and memory

- Both APIs guarantee only 128 MiB per storage binding (Vulkan `maxStorageBufferRange` ≥ 2^27, [limits.adoc](https://github.com/KhronosGroup/Vulkan-Docs/blob/main/chapters/limits.adoc); WebGPU default 128 MiB).
- The B580 reports 4 GiB − 1 to Vulkan, which wgpu clamps to 2 GiB − 4. lavapipe reports exactly 128 MiB.
- WebGPU `maxBufferSize` defaults to 256 MiB; a higher value must be requested at device creation.
- Vulkan memory allocation is manual (`gpu-allocator` handles it). WebGPU has no memory-type concept.

### 3.6 64-bit atomics

- Vulkan: `shaderBufferInt64Atomics` (1.2, optional) gives all ops. `VK_EXT_shader_image_atomic_int64` gives image int64 atomics, which is what Bevy's meshlet renderer needs: `MeshletPlugin` requires `WgpuFeatures::TEXTURE_INT64_ATOMIC` and "works only on the Vulkan and Metal backends" ([docs.rs bevy_pbr 0.20.1 MeshletPlugin](https://docs.rs/bevy_pbr/0.20.1/bevy_pbr/experimental/meshlet/struct.MeshletPlugin.html)).
- WGSL has no 64-bit integer type. The merged WebGPU feature `atomic-vec2u-min-max` allows only `atomicMin`/`atomicMax` on `atomic<vec2u>` in storage buffers ([proposal](https://github.com/gpuweb/gpuweb/blob/4e829b310ba7381034b93b974eb1a6aabfb464f7/proposals/atomic-64-min-max.md); [spec L17667](https://github.com/gpuweb/gpuweb/blob/4e829b310ba7381034b93b974eb1a6aabfb464f7/spec/index.bs#L17667)).
- That proposal cites support on gpuinfo: 87.7% on Linux and 31% on Android for `shaderBufferInt64Atomics`.
- wgpu 30 does not expose `atomic-vec2u-min-max` (no occurrence in `wgpu-types/src/features.rs`). Its own `SHADER_INT64*` features are native-only, and naga's WGSL `i64/u64` is a native extension.
- So a visibility-buffer software rasterizer using 64-bit `atomicMax(depth<<32 | id)` (R5.4) is Vulkan-first. Browsers need a hardware-raster visibility-buffer fallback until wgpu exposes vec2u min/max.

### 3.7 Subgroups

- WebGPU `subgroups` feature: merged. It requires Vulkan 1.1 ops (basic/vote/ballot/shuffle/arithmetic/quad) in compute and fragment, plus 1.3 size control ([proposal](https://github.com/gpuweb/gpuweb/blob/4e829b310ba7381034b93b974eb1a6aabfb464f7/proposals/subgroups.md)).
- Shipped in Chrome 134 ([New in WebGPU 134](https://developer.chrome.com/blog/new-in-webgpu-134)). `subgroup-size-control` is now also a `GPUFeatureName` (spec L1572).
- wgpu 30 keeps `SUBGROUP` native-only "for now" ([features.rs ~L1128-1142](https://github.com/gfx-rs/wgpu/blob/v30.0.1/wgpu-types/src/features.rs)).
- Subgroup size varies a lot: 16/32 on the B580, 8 on lavapipe. Shaders must not hard-code it.

### 3.8 Mesh shaders

- WebGPU has none.
- wgpu's `EXPERIMENTAL_MESH_SHADER` is native-only, with "Naga is only supported on vulkan". The docs note that "Some Mesa drivers including LLVMPIPE ... fail to run the naga generated code" ([features.rs ~L1280-1302](https://github.com/gfx-rs/wgpu/blob/v30.0.1/wgpu-types/src/features.rs)).
- Both local devices expose `VK_EXT_mesh_shader`.
- R5.4 therefore needs a compute + indirect path anyway. Mesh shading is an optional Vulkan accelerator.

### 3.9 Timestamp queries

- WebGPU `timestamp-query` adds only `timestampWrites` on compute/render pass descriptors ([spec L17429](https://github.com/gpuweb/gpuweb/blob/4e829b310ba7381034b93b974eb1a6aabfb464f7/spec/index.bs#L17429)). Values pass through "coarsen time" (spec L14858).
- Chrome: timestamps in passes in 121, quantization in 120 ([Chrome blog index](https://developer.chrome.com/blog/new-in-webgpu-149-150)). The WebGPU "timestamp-query-inside-passes" proposal is "Inactive" ([proposal](https://github.com/gpuweb/gpuweb/blob/4e829b310ba7381034b93b974eb1a6aabfb464f7/proposals/timestamp-query-inside-passes.md)).
- In wgpu, `TIMESTAMP_QUERY_INSIDE_ENCODERS/PASSES` are native-only.
- Vulkan: `vkCmdWriteTimestamp2` anywhere, scaled by `timestampPeriod`.
- Profiler design: per-pass GPU timings are portable. Finer granularity is Vulkan-only.

### 3.10 Shader languages

- Browsers accept only WGSL.
- naga front-ends: SPIR-V, WGSL (fully validated), GLSL. Back-ends: SPIR-V, WGSL, MSL, HLSL, GLSL ([`WGPU/naga/README.md`](https://github.com/gfx-rs/wgpu/blob/v30.0.1/naga/README.md)).
- naga WGSL enable-extensions include `f16`, `subgroups`, `primitive_index`, `draw_index`, and native-only `wgpu_mesh_shader`, `wgpu_binding_array`, `wgpu_int16`, `wgpu_ray_query` ([`enable_extension.rs#L131-L145`](https://github.com/gfx-rs/wgpu/blob/v30.0.1/naga/src/front/wgsl/parse/directive/enable_extension.rs#L131)). Shaders using `wgpu_*` extensions will not compile in a browser, so they need capability-gated variants.

### 3.11 Surface / swapchain

- Native: winit window → `raw-window-handle` 0.6 → `ash-window` creates a `VkSurfaceKHR` → `VK_KHR_swapchain`.
- Web:
  - winit's `WindowAttributesExtWebSys::with_canvas(Option<HtmlCanvasElement>)` binds the window to a canvas; `with_append` inserts it into the page ([docs.rs winit 0.30.13](https://docs.rs/winit/0.30.13/winit/platform/web/trait.WindowAttributesExtWebSys.html)).
  - wgpu's web backend configures the canvas context using `navigator.gpu.getPreferredCanvasFormat()` ([`webgpu.rs#L4133`](https://github.com/gfx-rs/wgpu/blob/v30.0.1/wgpu/src/backend/webgpu.rs#L4133)).
  - On web, `SurfaceTarget` panics if the window handle is not a canvas ([`WGPU/wgpu/src/api/surface.rs` ~L291-308](https://github.com/gfx-rs/wgpu/blob/v30.0.1/wgpu/src/api/surface.rs)).
- The RHI should take `raw-window-handle` traits, which winit provides on both targets.

### 3.12 Browser availability (affects the web test lane)

From the [gpuweb Implementation Status wiki](https://github.com/gpuweb/gpuweb/wiki/Implementation-Status):
- Chrome: Windows/macOS/ChromeOS since 113. Linux since 144 for Intel Gen12+ (the B580 qualifies) and 147 for NVIDIA on Wayland. Android since 121.
- Firefox: Windows since 141, macOS 145/147, Linux Nightly only.
- Safari: 26 on macOS and iOS.

## 4. How existing Rust RHIs structure backends

- **wgpu-hal** ([README](https://github.com/gfx-rs/wgpu/blob/v30.0.1/wgpu-hal/README.md)):
  - An `Api` trait with associated types (`Instance`, `Adapter`, `Device`, `Queue`, `CommandEncoder`, `Buffer`, `Texture`, `BindGroup`, `QuerySet`, …; [lib.rs#L595](https://github.com/gfx-rs/wgpu/blob/v30.0.1/wgpu-hal/src/lib.rs#L595)).
  - Per-object traits (`Device`, `CommandEncoder`, …) with **unsafe** contracts and minimal validation.
  - Static dispatch, plus a `dynamic` module for dyn dispatch.
  - Explicit barriers; persistently mapped buffers.
  - Backends: `vulkan` (ash), `metal`, `dx12`, `gles`, `noop` ([`wgpu-hal/src`](https://github.com/gfx-rs/wgpu/tree/v30.0.1/wgpu-hal/src)).
  - **WebGPU is not a hal backend.** wgpu's `webgpu` backend lives in the `wgpu` crate (`wgpu/src/backend/webgpu.rs`) beside `wgpu_core.rs`. wgpu-core adds validation and state tracking on top of hal.
  - Interop: `as_hal::<A>()` on Instance/Adapter/Device/Buffer/Texture/Surface, plus `create_device_from_hal`, `create_texture_from_hal` and `create_buffer_from_hal` (e.g. [`adapter.rs#L77`](https://github.com/gfx-rs/wgpu/blob/v30.0.1/wgpu/src/api/adapter.rs#L77), [`device.rs#L341`](https://github.com/gfx-rs/wgpu/blob/v30.0.1/wgpu/src/api/device.rs#L341)).
- **rafx-api** ([lib.rs](https://github.com/aclysma/rafx/blob/master/rafx-api/src/lib.rs)):
  - Shaped after The Forge: "does not track resource lifetimes or states", "unsafe", "opinionated".
  - **Enum dispatch**: `enum RafxDeviceContext { Dx12, Vk, Metal, Gles2, Gles3, Empty }`, each variant behind a cargo feature ([device_context.rs#L30](https://github.com/aclysma/rafx/blob/master/rafx-api/src/device_context.rs#L30)).
  - Objects follow The Forge: `RafxRootSignature`, `RafxDescriptorSetArray`, `RafxShader`, `RafxSwapchain`.
  - Uses `ash 0.37` ([Cargo.toml](https://github.com/aclysma/rafx/blob/master/rafx-api/Cargo.toml)). Last crates.io release 0.0.16 (2024-03); last commit 2024-08. Effectively dormant; no web backend.
- **Bevy** (`bevy_render 0.20.1`):
  - No own RHI. It depends directly on `wgpu ^30` ([deps](https://crates.io/api/v1/crates/bevy_render/0.20.1/dependencies)).
  - `RenderDevice` wraps `wgpu::Device` (`wgpu_device()`, `features()`, `limits()`) ([docs.rs](https://docs.rs/bevy_render/0.20.1/bevy_render/renderer/struct.RenderDevice.html)).
  - Upper layers branch on wgpu features. Example: the meshlet plugin is gated on `TEXTURE_INT64_ATOMIC` and is native-only (§3.6).

Pattern summary:
- Both low-level RHIs (hal, rafx) are unsafe, stateless, with explicit barriers, and leave validation and tracking to a layer above.
- They differ in dispatch: generic associated types (hal) vs a closed enum (rafx).
- Bevy shows the cost of borrowing wgpu's API as the RHI: features exist only if wgpu exposes them (e.g. the B580 int64-atomic gap in §2).

## 5. Is `ash` (Vulkan) + `wgpu` (WebGPU) reasonable?

**Yes, with the RHI modelled on the explicit (Vulkan-like) side and the wgpu backend degrading.**

For:
- Full Vulkan 1.3/1.4 reach through ash: draw-indirect-count, buffer int64 atomics on the B580, mesh shaders, async compute, descriptor indexing/buffer, BDA, fine timestamps. wgpu hides or experimentally gates several of these (§2, §3.4–3.9).
- One shared `ash 0.38` / `gpu-allocator 0.28` across the ash backend and native wgpu (§1).
- On wasm, `wgpu` is a thin binding over the browser's `navigator.gpu` (the `webgpu` backend). It saves hand-writing web-sys glue and tracks spec renames.
- The same wgpu-based backend compiles natively and runs on Vulkan/lavapipe. Its Rust code, WGSL and WebGPU-default limits can be tested headlessly in Linux CI (§2 smoke test). wgpu-core implements WebGPU validation, so many web-only failures show up natively.

Against / caveats:
- Native wgpu ≠ browser. Shader compilation in the browser goes through the browser's own WGSL compiler, and adapter limits differ. A real-browser lane is still needed (Chrome on Linux supports the B580 per §3.12; Firefox Linux is Nightly only).
- wgpu lags the spec on web: IMMEDIATES is still marked "proposal", `subgroups` is native-only in wgpu, and `atomic-vec2u-min-max` is not exposed. Raw `web-sys` would get these sooner at the cost of hand-written glue. wgpu also has a `custom` backend hook (`wgpu/src/backend/custom.rs`) as a possible escape hatch.
- Two code paths for every RHI feature. The ash backend must reimplement validation that wgpu-core provides for free. Mitigation: debug-only RHI validation plus Khronos validation layers in CI. They are not installed on this machine yet; installing them is an action for the user.
- `ash` releases are slow (0.38 is from 2024-04; 1.4 headers are only on `master`). That is fine for a 1.3 target, but VK 1.4-only features need either a git dependency or raw extension loading.

Alternative considered: wgpu for both targets (Bevy's choice). It is simpler, but it caps native at wgpu's feature surface (no int64 atomics on the B580, MDI-count native only, experimental mesh shaders with Mesa issues). That conflicts with R5.3/R5.4 ambitions and with R4.2's explicit Vulkan backend.

## 6. Recommendations for luna-engine

### RHI shape
- Low-level, `unsafe`-contract, stateless RHI in the wgpu-hal / rafx style.
  - Objects: `Instance`, `Adapter`, `Device`, `Queue`, `Surface`, `CommandEncoder` (render/compute pass encoders), `Buffer`, `Texture`/`TextureView`, `Sampler`, `BindGroupLayout`/`BindGroup`, `PipelineLayout`, `RenderPipeline`/`ComputePipeline`, `QuerySet`, `Fence`.
- **Enum dispatch over two backends** (`Vulkan`, `WebGpu`) behind cargo features, like `RafxDeviceContext`.
  - This keeps an object-safe, `extern "C"`-friendly surface (R7.1) and avoids generic infection of the ECS and render code.
  - The closed set of two backends makes the enum cheap.
- Binding: bind groups == descriptor sets.
  - At most 4 groups in portable code.
  - Layouts declared up front; dynamic offsets supported.
  - Bindless only behind a capability.
- Barriers: `transition_buffers` / `transition_textures` with abstract states (`StorageRead`, `StorageWrite`, `Sampled`, `ColorAttachment`, `IndirectArgs`, `CopySrc/Dst`, `Present`…). The Vulkan backend emits sync2 barriers; the WebGPU backend treats them as no-ops. The RenderGraph (R5.1) must also enforce WebGPU usage-scope rules when it builds passes.
- Render passes: begin/end with attachments (Vulkan dynamic rendering ↔ `beginRenderPass`). No subpasses.
- Uploads: `queue.write_buffer` / `write_texture` plus async readback (`map_async` + poll). Vulkan implements these with a staging ring. No raw persistent pointers in the portable API.
- One graphics+compute queue in the portable API. Async compute is a capability.

### Backend crates
- Vulkan: `ash 0.38.0+1.3.281`, `ash-window 0.13`, `gpu-allocator 0.28`, `raw-window-handle 0.6`. Target Vulkan 1.3 core: require dynamicRendering, sync2, BDA (all mandatory) and optionally use 1.2 extras.
- WebGPU: `wgpu 30.0.1` with the `webgpu` feature on wasm32, and native `vulkan` for tests. Restrict the device to `Features::all_webgpu_mask()` and `Limits::default()` unless running the test lane's "native-extended" mode.
- Windowing: `winit 0.30.13` (stable) for now. Revisit 0.31 when it leaves beta.
- naga 30.0.1 as a build-time tool: it ships with wgpu and keeps versions in lockstep.

### Shader strategy
- Author all shaders in **WGSL**. One source per shader feeds both backends:
  - Vulkan: naga `wgsl-in` → `spv-out`, done offline in a build script or asset pipeline, cached as SPIR-V.
  - WebGPU: ship the WGSL text.
- Shaders that need native-only features (`enable wgpu_mesh_shader;`, `wgpu_binding_array`, i64) are separate variants, selected by capability. The portable variant must never use `wgpu_*` enables.
- `var<immediate>` maps to Vulkan push constants via naga. Keep immediates ≤ 64 bytes in portable shaders, with a uniform-buffer fallback when `immediate_size == 0`.
- Validate every portable WGSL shader with naga in unit tests. That is cheap, CPU-only TDD.

### Capability flags upper layers should branch on (R4.3)

`Capabilities { features, limits }`, negotiated per adapter:
- multi-draw indirect needs no flag: a count above one is valid everywhere and the backend decides whether it is one command (Vulkan: `multiDrawIndirect`; WebGPU: wgpu, a loop in a browser)
- `draw_indirect_count` (Vulkan 1.2 feature; WebGPU false)
- `indirect_first_instance`
- `immediate_size: u32` (0 / 64 / 128–256)
- `bindless` (descriptor indexing: runtime arrays + partially bound + non-uniform)
- `subgroups { min_size, max_size, stages }`
- `int64_atomics: None | MinMax | All`, plus `image_int64_atomics: bool`. Fill from the raw Vulkan bits: the B580 has buffer int64 atomics but no shared-memory int64 atomics, so track `shared_int64_atomics` separately.
- `mesh_shader`
- `timestamps: None | PassBoundaries | Anywhere`
- `async_compute`
- `shader_f16`
- Limits: `max_bind_groups`, `max_storage_buffer_binding_size`, `max_buffer_size`, `max_storage_buffers_per_stage`, `max_compute_workgroup_storage_size`, `max_compute_invocations_per_workgroup`, `max_immediate_size`.

Render-path tiers derived from these:
- **R5.3 GPU-driven.** Tier A (Vulkan): compute cull → `drawIndexedIndirectCount`. Tier B (WebGPU): compute cull → fixed-capacity argument array with zeroed culled entries, or one compacted indirect draw with vertex pulling.
- **R5.4 virtual geometry.**
  - Cluster selection in compute is portable.
  - Rasterization: mesh shaders, or compute software raster with 64-bit atomics, on Vulkan when available.
  - Otherwise hardware raster of selected clusters into a 32-bit visibility buffer.

### Testing strategy (headless)
- Use **lavapipe** for both backends in CI: `VK_ICD_FILENAMES=/usr/share/vulkan/icd.d/lvp_icd.json`, plus `LVP_POISON_MEMORY=true` as wgpu's CI does ([`WGPU/docs/testing.md#L282`](https://github.com/gfx-rs/wgpu/blob/v30.0.1/docs/testing.md#L282)).
  - lavapipe exposes every probed feature (mesh, int64 atomics incl. shared, MDI-count), so tier-A paths are testable without a GPU. Note the 128 MiB storage range and subgroup size 8.
  - Later finding (2026-11-14), which ended this lane: lavapipe's Mesa 26.0.8, and Mesa main at that date, lets a plain `vkCmdDrawIndirect` reuse the count buffer of an earlier `vkCmdDrawIndirectCount` in the same command buffer. `indirect_info.indirect_draw_count` is never cleared in `lvp_execute.c`. A renderer that mixes the two draws gets wrong frames there, so the GPU tests run on one real GPU instead.
- Run one RHI conformance suite against both backends (backend-generic tests): buffer round-trip, compute dispatch, indirect args, render-to-texture + readback, timestamps if present.
- The **WebGPU backend natively** runs the same suite on wgpu+Vulkan with WebGPU defaults: `all_webgpu_mask` features and `Limits::default()`. This was verified in §2.
- **Browser lane** (later, not blocking): `wasm32-unknown-unknown` is installed. Run the same suite in a real browser. The B580 is supported by Chrome 144+ on Linux. Firefox here only has WebGPU on Nightly. Headless-browser WebGPU automation was not verified in this research.
- Install the Khronos validation layer (e.g. `vulkan-validationlayers`) and enable it in Vulkan-backend tests. It is not currently installed. This is a system change for the user.
- The hardware lane (B580) runs the same suite locally. Its results differ from lavapipe in subgroup size, shared int64 atomics and storage range, which exercises the capability branches.

## Open questions / not verified

- Browser support for `atomic-vec2u-min-max` and `subgroup-size-control` (Chrome, Firefox, Safari): not checked.
- Whether wgpu's web backend will expose IMMEDIATES or `subgroups` soon: only the v30.0.1 state was checked.
- Whether headless Chrome on Linux exposes WebGPU (flags, GPU process): not tested.
- Alternative shader front-ends (Slang, rust-gpu) were not evaluated.
