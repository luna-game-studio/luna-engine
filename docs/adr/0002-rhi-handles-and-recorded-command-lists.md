# The RHI hands out small Copy handles and records backend-agnostic command lists

GPU objects are named by `#[repr(transparent)]` `u64` handles (`BufferHandle`, `TextureHandle`, …) that are `Copy`, comparable and C-ABI friendly; the backend owns the real objects. Commands are recorded into a plain `CommandList` (a `Vec<Command>` of enums) that each backend translates at `submit`, and backends are one small object-safe `Backend` trait behind a `Device` that owns a `Box<dyn Backend>`.

## Considered options

- **Enum dispatch over the backends (rafx style)**: rejected. A closed enum couples every backend into one crate and its `match` arms; a trait object keeps the null, WebGPU and later Vulkan backends independent and lets tests plug in their own.
- **Generic associated types (wgpu-hal style)**: rejected. Generics would infect the render graph, the renderer and the C ABI.
- **Typed Rust objects with lifetimes (wgpu style) as the RHI surface**: rejected. They cannot cross the C ABI or live in POD components, and a render graph wants to store and compare resource ids.
- **Immediate-mode encoders that call the backend per command**: rejected. A recorded list can be built, inspected and validated without a GPU (render graph tests on the null backend), and translated at submit by any backend.

## Consequences

- Use-after-destroy is caught by generation checks in the handle, not by the type system.
- Recording allocates (`Vec<Command>`); this is fine at the planned command counts (GPU-driven rendering issues few commands).
