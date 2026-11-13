# Runtime resources live in bounded caches outside the World, referenced by handles

The runtime forms the engine derives from assets (mip chains, GPU textures, parsed geometry, decoded fonts) live in caches owned by modules, not by the consumer that happens to use them and not in the Registry. A cache bounds its bytes, orders entries by last use, evicts unpinned entries by a byte budget and by idle time, returns evicted values to their owner to free, and reloads from the asset's Registry data on the next reference. Consumers hold `ResourceRef` handles (index + generation), never the data. Authored asset bytes stay where ADR 0021 put them: in asset entities.

We chose this because the renderer kept every derived GPU object until its entity or the module went away, no part of the engine had a byte budget for VRAM or idle eviction, and the map's goal (RAM and VRAM LRU plus time eviction, with references instead of assets) cannot be met by data owned by each consumer. A shared `luna.resource` module gives one policy and one RAM store; the renderer keeps its own VRAM cache because only it can destroy GPU objects, under the same policy and cache type. Assets stay entities because scenes, packs, importer output, change logs and reflection all rest on ADR 0021, and a cache needs none of that.

## Considered options

- **Keep resources in their consumers, add eviction there** (each module grows its own cache and policy): rejected. VRAM and RAM budgets would be per consumer, a game mixing UI, textures and video could not bound total memory, and idle time would be implemented repeatedly.
- **Move asset payloads out of the Registry into a store** (`World` holds `Handle`s to asset data, as Bevy): rejected for this map. It reverses ADR 0021 and changes scenes, packs, import caches, change logs, reflection and every importer; it is the map that comes after this one. The cache here manages derived resources, so the reference model can be proven small first.
- **A global `static` cache** (a process-wide singleton): rejected. luna's modules find their state per Registry through `ModuleCache` (paradigm §3.4), which keeps an App's lifetime and its unload semantics; a global would leak between Apps and tests, and would need locking on every access.
- **Reference-counted GPU objects without a cache** (an `Arc` per texture shared by materials): rejected. It bounds nothing, has no idle eviction, and a stale `Arc` is invisible to agents and stats; the map asks for LRU and time.
- **Streaming mips inside a texture** (Unreal's `r.Streaming.PoolSize`): rejected as the first step. It needs per-mip residency, priorities and a defragmented pool; whole-texture residency already gives the map's budget and idle eviction with a fraction of the machinery, and a later slice can refine the eviction unit.
- **Sweeping every frame by scanning all Registry entities**: rejected. The sweep follows the change logs for uploads and scans only live materials on an interval; a settled frame costs one settings read, not a scene walk.

## Consequences

- `luna-resource` is a workspace crate with `ResourceRef`, `ResourceCache` and `CacheStats`, which any module crate can link; `luna.resource` is a module with policy, a RAM store, a sweep system, a capability and docs. No API table offers the caches to a hot or script module, and the renderer is their one consumer: the VRAM cache is its own, and the references it hands out stay inside it.
- The renderer's material textures gain residency: upload when a material first names them, pin while a live material names them, evict on budget or idle, reload from `luna-renderer::pixels`. In use means named by a live material, drawn or not. `render.stats` adds the residency and eviction counters.
- A texture's GPU form is freed at once when its entity is despawned or its texels change, after the idle time once no live material names it, and sooner than that while the cache is over budget. Naming it again uploads it in that frame, so a frame may spend time re-uploading; the budget and idle time are the knobs, and the over-budget counter says when pinned resources exceed the cap.
- Only textures a material names are uploaded for materials, so every entry of the VRAM cache is subject to the policy. A texture no material names (a UI image) holds nothing there; render targets are never entries.
- On the portable path (WebGPU without binding arrays) textures share one array texture, so evicting one frees its index but not its layer. The cache counts each texture at the layer it fills (1024 × 1024 with mips, 5,592,404 bytes); the array never shrinks, so the byte budget is obeyed in what the cache reports, not in the array's allocation.
- Mesh pools, fonts, video frames and physics shapes are not covered yet; their slices reuse the same cache and reference model.
- Asset payloads do not move; a later map that moves them can reuse `ResourceRef` for the Registry-side handle, which is why the handle is POD and generation-checked now.

## Status

Amended 2026-11-13. "World" in the title is the ECS container, which the engine names Registry; the file keeps its name so links to it hold.

Two rules were made exact after the decision. An entry's idle time and its place in the LRU order run from its last use, which includes the release of its last reference, and every cache of a Registry is stamped and swept on one clock (`luna_resource::now_ms(registry)`). A texture's mip chain in the RAM cache is not pinned by its GPU texture: the chain is kept only as long as the RAM budget and idle time allow, so resident textures cannot hold the RAM cache over its budget.
