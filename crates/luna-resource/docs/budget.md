+++
id = "op.resource.budget"
summary = "Bound what the engine keeps in VRAM, and let what nothing uses go after an idle time."
keywords = ["resource", "cache", "memory", "vram", "budget", "eviction"]
refs = [
    "resource.stats",
    "luna-resource::ResourceSettings",
    "luna.resource",
    "luna.resources.v1.register",
]
+++

The GPU forms the engine derives from assets (material textures, grading tables, UI textures) and
whatever modules register stay under one budget and release what has gone unused.

1. Set `luna-resource::ResourceSettings` on the `luna.resource` singleton with `script.eval` and
   `luna.registry.set`: `vram_budget_mb` and `idle_ms`. 0 disables that limit.
2. Read `resource.stats` for the policy and the VRAM cache's entries, bytes, pins and evictions, of
   all consumers and of each; read `render.stats` for the renderer's uploads and reloads.
3. An entry in use is pinned and never evicted. A material texture is in use in the frames that draw
   it, a UI texture in the frames whose UI batches sample it. When nothing uses an entry it stays
   until the idle time or the budget takes it, the one used longest ago first, whichever module
   holds it; the frame that uses it again uploads it again from its blob.
4. A script or native module accounts what it holds on the GPU with `luna.resources.v1`: `register`
   an entry with its bytes, `touch` it each frame it is used, take the entries the budget evicted
   with `evicted` and free them, `remove` what it frees itself.
