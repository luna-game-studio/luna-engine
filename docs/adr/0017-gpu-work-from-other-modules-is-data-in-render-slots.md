# GPU work from other modules is data in named render slots

The renderer owns the device, the render graph and every RHI handle. Other modules describe what they want drawn or computed as Registry data: built-in drawables (mesh instances, dynamic meshes, line sets, strands, UI draw data), and GPU buffers, textures, readbacks and passes as entities, with WGSL shaders in blobs and passes placed in named slots of the frame (`simulate`, `after_gbuffer`, `after_lighting`, `post_process`, `overlay`, `ui`). The renderer compiles them into its graph, uploads blob changes and caches pipelines. Creating GPU data needs the grant `gpu`. We chose this because hair, UI, dynamic meshes and debug draw were wired into the renderer or reached its device through Rust, hot modules could add no GPU work at all, and data passes are visible to agents, survive module reload and keep the command count independent of scene size.

## Considered options

- **An RHI API table** (create buffers, record commands over the C ABI): rejected. It exposes handles whose lifetime nobody else can manage, and every recorded command would cross the ABI each frame.
- **Callbacks at injection points** (Unity renderer features, Godot compositor effects): rejected with ADR 0005: function pointers into module code inside the frame.
- **Each module owning its own GPU objects on the renderer's device** (the UI plan before this): rejected. A renderer restart would invalidate other modules' objects behind their back.

## Consequences

- `luna-physics-hair`'s compute is expressed as `simulate`-slot passes over buffer entities.
- Readbacks are asynchronous results in blobs, so read-only capabilities never block on the GPU.
