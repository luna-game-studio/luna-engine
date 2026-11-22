# Render graph (`luna-render-graph`)

Resolves the map ticket "RenderGraph design". Evidence: `docs/research/virtual-geometry.md` §8.4 (the frame the graph must express), `docs/design/rhi.md` (barriers, resource states, command lists). Requirements R5.1, R5.3, R6.1. Depends only on `luna-rhi`.

> **Paradigm (R11).** The graph is rebuilt every frame without per-frame `String` names, boxed closures or maps per pass (R11-33); passes from other modules arrive as render-slot data compiled by the renderer (`docs/design/paradigm.md` §16.1).

## Shape

```
 renderer (per frame)
   │  RenderGraph::new / create_* / import_* / add_pass(..).buffer(..).texture(..).record(|ctx| ..)
   ▼
 RenderGraph ──compile()──▶ CompiledGraph ──execute(&mut Device, &mut TransientPool)──▶ CommandList (submitted)
                               │
                               └─ describe() → JSON (passes, resources, barriers) for agents
```

- The graph is rebuilt every frame; there is no graph cache in v1. Building is cheap (R11-33): `TransientPool::graph()` hands out an empty graph that reuses the arrays of the last graph the pool executed, so a frame like the last allocates nothing to build and compile (tested with a counting allocator). Names are `Name`s: a static string, optionally followed by a number (`Name::indexed("bvh_", 2)` reads `bvh_2`; `&'static str` converts), formatted only by `describe` and error messages. Recording closures are stored in one reused, 16-byte aligned buffer instead of a box each (a closure needing more alignment does not compile) and are called or dropped exactly once; `RenderGraph` and `CompiledGraph` are neither `Send` nor `Sync`, as boxed closures made them. `compile` merges each pass's uses per subresource by sorting them in place and tracks culling and states in flat per-subresource arrays: no maps or sets. The renderer's demo frame (53 passes at 1280 x 720) builds and compiles in a median of 6.8 µs against the 30 µs gate (`examples/fps-and-replay/tests/graph_cost.rs`, release, `taskset -c 0-11`, ignored like the other timing gates).
- `TransientPool` lives across frames (in the renderer, next to the `Device`) and owns the transient GPU objects.
- One frame = one `CommandList` = one `Device::submit`. No async compute, no multiple queues.

## Resources

Resources are virtual: a pass names them by `BufferId` / `TextureId` (indices into the graph). RHI handles exist only during `execute`.

| Kind | Created by | Contents at frame start | After the frame |
|---|---|---|---|
| Transient buffer / texture | `create_buffer(name, BufferDesc)`, `create_texture(name, TextureDesc)` | undefined (state `Undefined`) | back to the pool |
| Imported buffer / texture | `import_buffer(name, handle, desc, initial, final)`, `import_texture(..)` | whatever the caller put there, every subresource in `initial` | left in `final` |

- Imported resources are the swapchain image (`SurfaceFrame::texture`, `final = Present`), the persistent GPU scene buffers (instances, cluster data, the previous frame's HZB) and readback buffers. The caller states both ends, so next frame's `initial` is this frame's `final`.
- Transient descriptors carry their usage flags; the graph does not infer usage from accesses in v1.
- Writing an imported resource is an output: it keeps the pass alive.

## Access declarations

A pass declares every resource it touches, with an `Access` (buffers whole; textures whole with `texture` or a `TextureRange` with `subresource`). Attachments are declared separately because they also feed `BeginRenderPass`.

| Declaration | RHI `ResourceState` | Write | Depends on previous contents |
|---|---|---|---|
| `Access::Vertex` / `Index` / `IndirectArgs` | `VertexBuffer` / `IndexBuffer` / `IndirectArgs` | no | yes |
| `Access::Uniform(stages)`, `Access::Sampled(stages)` | `ShaderRead(stages)` | no | yes |
| `Access::StorageRead(stages)` | buffer: `ShaderRead(stages)`; texture: `ShaderReadWrite(stages)` (storage textures are always layout `GENERAL`) | no | yes |
| `Access::StorageWrite(stages)` | `ShaderReadWrite(stages)` | yes | yes (read-modify-write: atomics, appends) |
| `Access::CopySrc` / `CopyDst` | `CopySrc` / `CopyDst` | `CopyDst` only | yes (copies may be partial) |
| `color_attachment(tex, load, store)` (mip 0, layer 0) | `ColorTarget` | yes | only with `LoadOp::Load` |
| `depth_attachment(tex, load, store, write)` | `DepthWrite` / `DepthRead` | `write` | unless written with `LoadOp::Clear` |

- "Depends on previous contents" drives culling: every write except a cleared attachment keeps the previous writer alive. This is conservative on purpose: a `StorageWrite` that appends to a counter cleared by an earlier pass must keep the clear.
- Per-subresource tracking: a texture is tracked per (mip, layer). A HZB build declares `subresource(hzb, TextureRange::mip(i - 1), Sampled)` and `subresource(hzb, TextureRange::mip(i), StorageWrite)` in one pass; the two never conflict. Buffers are tracked whole.
- One subresource has exactly one state within a pass. Declaring it twice with different states (e.g. sampled and storage-written) is a compile error. This is the WebGPU usage-scope rule, and the reason a HZB level is a separate pass.
- Part of an attachment: an attachment is a whole subresource, and a pass draws into one rectangle of it by declaring it with `LoadOp::Load` and recording `SetViewport` (and `SetScissor`, to cut a draw inside the viewport) from its closure; the texels outside the rectangle keep what earlier passes left. The graph does not know the rectangle. It tracks the attachment whole, so such a pass is a write that depends on the previous contents: the earlier writers stay alive and run first, and two passes that draw different rectangles of one texture are ordered like any two writers. `LoadOp::Clear` clears the whole attachment and nothing clears a rectangle, so a pass that owns a rectangle clears it with a draw inside its scissor. A transient starts undefined: the first pass that attaches it clears it, or the texels no pass draws stay undefined. The RHI checks each rectangle against the attachment's size at submit, so one that reaches outside the texture fails `execute`.
- Pass kinds: `Render` (graph emits `BeginRenderPass` with the declared attachments … `EndRenderPass`), `Compute` (`BeginComputePass` … `EndComputePass`), `Transfer` (copies, clears and queries recorded outside any pass). Attachments on a non-render pass are a compile error. `side_effect()` keeps a pass without outputs (debug readback, timestamps).

## Compile

`RenderGraph::compile(self) -> Result<CompiledGraph>` runs four steps. Errors are `RhiError::Validation` naming the pass and resource.

1. **Normalize.** Resolve `TextureRange::REMAINING`, bounds-check every range against the texture's mips/layers, merge each pass's uses per subresource and reject state conflicts.
2. **Cull** (backwards over passes). A pass is live if it is `side_effect`, writes an imported resource, or writes a subresource that a later live pass reads. For a live pass, its writes leave the "needed" set, then its reads (see the table) enter it. Culled passes do not record, do not get barriers and do not allocate their transients.
3. **Order.** Passes run in declaration order. A pass can only consume what earlier-declared passes produced, so declaration order is already a topological order that keeps same-resource writes in the order the renderer wrote them. No reordering in v1 (one queue; reordering only matters for async compute or split barriers).
4. **Barriers** (forwards over live passes). Each subresource tracks `(state, written)`, starting at `Undefined` (transient) or `initial` (imported). Before a pass, a subresource gets a transition `before → after` when its state changes **or** the previous use wrote it (`ShaderReadWrite → ShaderReadWrite` between two storage-writing passes, `ColorTarget → ColorTarget` before a `LoadOp::Load` raster pass: memory dependencies Vulkan needs). Reads in an unchanged state need nothing. Transitions are merged into ranges (runs of layers, then runs of mips) and emitted as one `Command::Barrier` before the pass's begin. After the last pass, imported resources transition to `final` (same rule, so a written resource whose `final` equals its last state still gets a memory barrier for the next frame).

Transient lifetimes (first and last live pass) fall out of step 4 and are reported by `describe`.

## Execute

`CompiledGraph::execute(self, &mut Device, &mut TransientPool) -> Result<CommandList>`:

1. Resolve handles: imported resources use their handle; each transient used by a live pass takes a pooled object with an identical descriptor (one not already taken this frame) or creates one.
2. For each live pass: push its `Barrier`, push the begin command (render attachments get `D2` views of mip 0 / layer 0 from the pool's view cache), call the pass's `record` closure with a `PassContext`, push the end command.
3. Push the final barriers, `Device::submit` the list (which validates it), destroy the frame's bind groups, end the pool's frame, return the list.

`PassContext` gives a recording closure:

- `buffer(id)`, `texture(id)` → RHI handle. Panics if the pass did not declare the resource: an undeclared use would have no barrier.
- `texture_view(id, dimension, range)` → cached view (e.g. one per HZB mip).
- `bind_group(&BindGroupDesc)` → a bind group destroyed after this frame's submit.
- `push(Command)` and `device()` for everything else (pipelines are created outside the graph).

Pooling and aliasing (v1): a pooled object is reused only by a transient with an identical descriptor; objects a frame did not use are destroyed at its end. A view of a non-pooled (imported) texture is kept while frames ask for it and destroyed at the end of the first frame that does not; one whose texture its owner destroyed is never asked for again (handles are not reused), so it goes at the end of the next frame (tested on the null backend). No memory aliasing between transients with disjoint lifetimes in one frame; that needs heap-level allocation in the RHI and comes later. Reused transients start every frame in `Undefined` (contents discarded); a backend translating a barrier whose `before` is `Undefined` must still wait for earlier work on the queue (Vulkan: source stage `ALL_COMMANDS` / `NONE` with the queue's submission order), because the pool hands the same object to the next frame.

## The virtual-geometry frame as passes

How §8.4 maps onto the graph (one HZB `hzb` imported with 1 + N mips, previous frame's copy imported as `prev_hzb`):

| §8.4 step | Kind | Declarations |
|---|---|---|
| 2 Clear counters / args | Compute | `StorageWrite` on `draw_args`, queues |
| 3–5 Cull pass 1 | Compute | `Sampled` on `prev_hzb`; `StorageRead` scene buffers; `StorageWrite` queues, `visible_clusters`, `draw_args`; `IndirectArgs` on the dispatch args of the BVH levels |
| 6 Raster pass 1 | Render | `IndirectArgs` on `draw_args`; `StorageRead(VERTEX)` on `visible_triangles`; `color_attachment(vis, Clear)`, `depth_attachment(depth, Clear, write)` |
| 7 HZB build | Compute, one per mip | mip 0: `Sampled` on `depth`, `StorageWrite` on `hzb` mip 0; mip i: `Sampled` mip i−1, `StorageWrite` mip i |
| 8 Cull pass 2 | Compute | `Sampled` on `hzb` (all mips), `StorageWrite` on the same lists (appends after pass-1 entries) |
| 9 Raster pass 2 | Render | `color_attachment(vis, Load)`, `depth_attachment(depth, Load, write)`: `Load` keeps raster pass 1 alive and orders the two |
| 10 HZB for next frame | Compute | as 7, writing the imported `prev_hzb` (an output, so never culled) |
| 11–12 Material classify / material passes | Render | `Sampled` on `vis`; `depth_attachment(material_depth, Load, write: false)`; G-buffer `color_attachment`s |
| 13 Lighting | Compute or Render | `Sampled` on the G-buffer and depth; writes the swapchain (imported, `final = Present`) |

Step 9's `LoadOp::Load` on both attachments yields `ColorTarget → ColorTarget` and `DepthWrite → DepthWrite` barriers; step 7 yields per-mip `ShaderReadWrite → ShaderRead` transitions exactly like the HZB test.

## Agent view (`describe`)

`CompiledGraph::describe() -> serde_json::Value`, available before `execute`:

```json
{
  "passes": [
    { "name": "cull", "kind": "Compute", "culled": false, "side_effect": false,
      "uses": [ { "resource": "args", "state": "ShaderReadWrite(ShaderStages(COMPUTE))", "write": true } ],
      "barriers": [ { "resource": "args", "before": "Undefined", "after": "ShaderReadWrite(ShaderStages(COMPUTE))" } ] }
  ],
  "resources": [
    { "name": "args", "type": "buffer", "imported": false, "size": 16, "usage": "...", "lifetime": ["cull", "draw"] },
    { "name": "hzb", "type": "texture", "format": "R32Float", "size": [64, 64, 1], "mips": 7, "imported": true,
      "initial": "...", "final": "...", "lifetime": null }
  ],
  "final_barriers": [ ... ]
}
```

- Passes are listed in execution order with culled passes flagged, so an agent can see why a pass did not run. Texture uses and barriers add `mips` / `layers` as `[first, count]`.
- The renderer module keeps the last frame's inputs and, for the capability `render.frame.describe`, builds and compiles that frame's graph again (without running it) and returns its `describe()`; the graph crate itself knows nothing about MCP.

## Testing

- Null backend (`tests/null.rs`): culling of unused passes and of passes feeding only culled ones, side-effect passes, declaration order, `StorageWrite → IndirectArgs` between a cull and a raster pass, per-mip HZB transitions, no barrier for same-state reads and a barrier between repeated writes, imported final states with merged mip ranges, state conflicts / out-of-range subresources / attachments on compute passes as errors, panics on undeclared use, pool reuse across frames and destruction of stale objects, `describe` JSON. The null backend validates every list at submit.
- Allocation (`tests/alloc.rs`): building and compiling a renderer-shaped frame (indexed names, a mip chain, capturing closures) the third time from the pool's storage allocates nothing; indexed names read as base and number in `describe`.
- wgpu backend (`tests/webgpu.rs`, skipped without an adapter, one device open at a time behind a lock): a compute pass writes indirect args and vertex positions, a render pass draws indirect with vertex pulling into a transient `R32Uint` target, a transfer pass copies it into an imported readback buffer; pixel values are checked for two consecutive frames (the second reuses pooled objects). A second frame clears a transient target in one pass and, in the next, loads it and fills a viewport that is one rectangle of it: the rectangle's corner texels are drawn and the texels beside each edge keep the clear colour.

## Out of v1

Pass reordering and async compute, split barriers, memory aliasing of transients, usage inference for transient descriptors, per-range buffer tracking, multiple views/attachments beyond mip 0 layer 0 (e.g. rendering into one cascade layer), MSAA resolve, graph caching between identical frames, timestamps per pass.
