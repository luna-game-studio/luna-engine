+++
id = "luna-resource::ResourceSettings"
summary = "The VRAM budget and the idle time of the engine's one VRAM cache."
+++

On the `luna.resource` singleton. `vram_budget_mb` bounds the bytes every consumer's entries hold together, 0 for no limit: the renderer's material textures and grading tables, the UI's textures, and what modules register through `luna.resources.v1`. Meshes, render targets and the frame's own images are outside it. `idle_ms` is how long an entry nothing uses stays before a sweep evicts it, 0 for no idle eviction. Defaults are 512 MiB and 10 s, placeholders no measurement stands behind; without the `luna.resource` module the cache runs on them and nothing can change them. The cache evicts the least recently used unpinned entries of any consumer while over budget, and never a pinned one: the renderer pins the textures a frame draws and the UI textures the frame's UI batches sample, so `vram_budget_mb` holds whenever what the frame uses fits in it.

Write it like any entity's component, with `script.eval`, a C call or a Rust write; the VRAM cache applies it on its next sweep.

## Example: 128 MiB of VRAM, releasing after 5 seconds

```eval
import { ResourceSettings } from "luna.resource";
const singleton = luna.registry.singleton("luna.resource");
luna.registry.set(singleton, ResourceSettings, { vram_budget_mb: 128, idle_ms: 5000 });
return luna.invoke("resource.stats", {});
```
