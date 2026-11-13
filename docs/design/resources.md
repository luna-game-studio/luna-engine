# Resources: caches for the runtime forms of assets

Resolves issues #213 and #214 of map #212 (requirement R15). Builds on ADR 0021 (assets are entities), ADR 0017 (GPU work is data in render slots), ADR 0012 (the entity is the one handle) and paradigm §3.4 (module settings are Registry data). Decision record: ADR 0027.

luna already says where **authored** data lives: an asset is an entity, its payload is blobs, the database shares it, packs ship it (map #190). This document answers a different question: where the **runtime forms** live — the mip chains the renderer uploads, the GPU textures those become, the geometry a mesh is expanded into, a decoded font, a frame of video — who owns them, what a user of one holds, and what happens when RAM or VRAM runs out.

## 0. The design in eight points

1. **An asset is authored; a resource is derived.** A texture asset is its `Texture` component and `luna-renderer::pixels` blob. A resource is its mip chain in RAM and its GPU texture in VRAM. Assets stay entities (ADR 0021); resources live in caches.
2. **Caches live outside the consumer and outside any one Registry.** They are owned by modules and found from a Registry through a `ModuleCache` (§3), as the renderer's device and the UI's text state already are. When an App holds several Registries, one set of caches is to be shared by all of them (§5).
3. **A user holds a `ResourceRef`**, an index and a generation (8 bytes, POD). A stale reference fails a lookup instead of touching freed memory; a slot reuse bumps the generation.
4. **A reference can be pinned.** `acquire` counts a use and `release` drops it; an entry with a count is never evicted. A consumer pins what the running frame or the live scene data names.
5. **Eviction is by idle time and by budget.** Each cache has a byte budget (0 means none), an LRU order by last use, and an idle time in milliseconds (0 means none). A sweep evicts every unpinned entry unused for the idle time, even under budget; then, while the cache is over budget, the least recently used unpinned entry goes. An entry's last use is its insert, a touch, or the release of its last reference, so both run from the end of a use.
6. **Eviction returns the entry to its owner, which frees it; the next reference reloads it.** The cache never knows what a GPU handle is. It hands back the payload, and the owner frees it. Reloading goes back to the asset — the Registry blob — never to another consumer.
7. **Policy is Registry data.** `ResourceSettings` on the `luna.resource` singleton carries the RAM and VRAM budgets and the idle time; games and agents change it with ordinary writes, and both caches read it.
8. **First consumer: material textures.** Their GPU textures are VRAM entries pinned by the live materials that name them; their mip chains are RAM entries nothing pins, kept for as long as the RAM budget and idle time allow so that a later upload need not build them again. A texture no live material names is evicted after the idle time, and named again later, it is uploaded again from its blob. `render.stats` reports the numbers.

## 1. Concepts

| Concept | Meaning | Today |
|---|---|---|
| Asset | Authored data, addressed by `AssetId` and path, loaded as entities | `luna-scene::Asset`, ADR 0021, `docs/design/assets.md` |
| Resource | A runtime form derived from an asset or from code: bytes in RAM, GPU objects in VRAM | owned ad hoc by the renderer, UI text, video |
| Resource cache | A bounded map from key to resource, with references, LRU order and idle eviction | none |
| `ResourceRef` | A handle to a cache entry: `{ index: u32, generation: u32 }` | none |
| Pin | An acquired reference that forbids eviction | none |
| Sweep | One pass that evicts idle and over-budget entries and returns them to the owner | glyph atlas page LRU (text only) |

A resource is **not** an entity. Making it one would put a `ResourceRef`-shaped hole in the Registry and force every cache to be Registry data, which is what ADR 0021 already does for assets. Resources are per-App and may be shared by several Registries later; entities are per Registry.

## 2. The cache

`luna_resource::ResourceCache<K, V>` (`crates/luna-resource/src/cache.rs`):

```rust
pub struct ResourceCache<K, V> { /* entries, free slots, key map, policy, stats */ }

impl<K: Copy + Eq + Hash, V> ResourceCache<K, V> {
    pub fn new(budget_bytes: u64, idle_ms: u64) -> Self;
    pub fn insert(&mut self, key: K, value: V, bytes: u64, now: u64) -> ResourceRef;
    pub fn find(&mut self, key: &K) -> Option<ResourceRef>; // counts a hit or a miss
    pub fn get(&self, r: ResourceRef) -> Option<&V>;
    pub fn acquire(&mut self, r: ResourceRef, now: u64) -> Option<&V>; // pins
    pub fn release(&mut self, r: ResourceRef, now: u64) -> bool;
    pub fn touch(&mut self, r: ResourceRef, now: u64) -> bool;
    pub fn remove(&mut self, r: ResourceRef) -> Option<(K, V)>;
    pub fn remove_key(&mut self, key: &K) -> Option<(ResourceRef, V)>;
    pub fn sweep(&mut self, now: u64) -> Vec<Evicted<K, V>>;
    pub fn sweep_where(&mut self, now: u64, keep: impl Fn(ResourceRef, &K) -> bool) -> Vec<Evicted<K, V>>;
    pub fn sweep_due(&self, now: u64) -> bool;
    pub fn sweep_when_due(&mut self, now: u64) -> Option<Vec<Evicted<K, V>>>;
    pub fn set_policy(&mut self, budget_bytes: u64, idle_ms: u64);
    pub fn stats(&self) -> CacheStats;
}
```

Rules:

- **Time is a number the caller passes**, in milliseconds. The cache holds no clock, so its own tests are deterministic and wasm32 and native behave the same. The engine's callers all pass `luna_resource::now_ms()`, one monotonic clock for the process, so whoever stamps an entry and whoever sweeps it agree on how long it has been idle. `insert`, `acquire` and `touch` set an entry's last use to `now`, and so does the `release` that drops its last reference: idle time and the LRU order run from the end of a use, not from its start.
- **Generations.** A slot's generation starts at 0, and `remove`, `remove_key` and an eviction bump it before the slot is reused. `get`, `acquire`, `touch` and `release` check it; a stale ref does nothing and returns `None`/`false`.
- **Inserting a key that is present** replaces the value and byte count, keeps its slot, generation and pins, and touches it. The replaced value is dropped: the cache is for values whose owner can drop them. The renderer removes first when the old value needs a GPU free.
- **Sweep order.** Pinned entries are skipped. Idle eviction first: every unpinned entry with `idle_ms > 0` and `now − last_used ≥ idle_ms`. Then budget eviction: while total bytes exceed `budget_bytes`, the unpinned entry with the smallest `last_used` goes. An entry larger than the whole budget still goes in and is evicted on the next sweep; pinning it keeps it. `sweep_where` is the same sweep leaving alone the entries its predicate names, for an owner whose cache also holds entries outside the policy.
- **When a sweep is due.** `sweep_due` is true when no sweep has run, when `idle_ms / 2` (at least 100 ms; 1 s when idle eviction is off) has passed since the last one, and when `now` is earlier than the last sweep, which was then timed on another clock. `sweep_when_due` sweeps only then, so an owner keeps no clock of its own. `set_policy` before the check makes a shortened idle time shorten the wait.
- **Evicted values are returned**, never dropped by the cache: `Evicted { key, value, bytes, reason }` with `reason` `Idle` or `Budget`. The cache is generic over `V`, so it cannot free a GPU object, close a file or notify anybody. The owner does that.
- **Stats.** `entries`, `bytes`, `pinned`, `hits`, `misses` (`find`), `inserted`, `evicted`, `evicted_idle`, `evicted_budget`, `evicted_bytes`. `sweep` counts what it evicts.

Complexity: insert, find, get, acquire, release, touch and remove are O(1). A sweep is O(n) for idle plus O(n²) worst case for the budget loop; caches hold hundreds to thousands of entries and a sweep runs per second, not per frame. If a larger cache needs it, a heap keyed by last use replaces the scan.

## 3. The `luna.resource` module

`crates/luna-resource/src/module.rs`; name `luna.resource`.

- **`ResourceSettings`** on its singleton: `ram_budget_mb: u32`, `vram_budget_mb: u32`, `idle_ms: u32 #[unit(ms)]`. Defaults: 256 MB, 512 MB, 10 s. 0 disables that budget or idle eviction. Both caches read it; the renderer defaults to the same values when the module is not loaded. Settings are written with `luna.registry.set` in `script.eval` or with any Registry write, like every module setting (paradigm §3.4).
- **The RAM cache.** The module owns a `RamCache` (`ResourceCache<u64, Vec<u8>>`) behind an `Arc<Mutex<…>>` and a `ModuleCache`, so code that holds only the Registry finds it: `luna_resource::ram(registry) -> Option<Arc<Mutex<RamCache>>>`. Its keys are `u64`s the consumer defines; the first consumer is the renderer, keyed by texture entity. It stores opaque bytes and accounts their length.
- **The sweep system.** Every frame `luna.resource.sweep` (`Stage::Last`) reads the settings, sets the RAM cache's policy from them and sweeps when the cache says a sweep is due (§2). A changed budget or idle time is obeyed by the next due sweep. A frame between sweeps costs one component read and one lock of the cache. `luna_resource::sweep(registry, now_ms)` sweeps at once, for a consumer that wants the bytes back sooner.
- **Capability `resource.stats`** (read-only): the policy and the RAM cache's `CacheStats`. VRAM statistics are the renderer's and appear in `render.stats`; the capability's description says so. Agents change the policy with `script.eval` and read the result.
- **Docs** in `crates/luna-resource/docs/resources.luna`: the operation of configuring the caches, `ResourceSettings`, the singleton, the capability, and `luna-resource`'s terms.

The VRAM cache is not in the module's handle because only its owner can free the GPU objects. The renderer holds a `ResourceCache<Entity, TextureGpu>` and reads the same `ResourceSettings`. This keeps ownership where the device is and the policy in one place.

## 4. The renderer's textures

`crates/luna-renderer/src/gpu.rs`.

| Before | After |
|---|---|
| `material_textures: Vec<Option<(TextureHandle, TextureViewHandle)>>` | a `ResourceCache<Entity, TextureGpu>` where `TextureGpu { texture, view, slot }`; `material_textures` stays as the slot table the bindless path binds, rebuilt from the cache |
| a texture uploaded once per blob change, never freed while its entity lives | uploaded when needed, pinned while a live `Material` or `MaterialSlots` names it, evicted when idle and unreferenced, re-uploaded on the next need |
| mip chains built and dropped inside the upload | mip chain bytes in the module's RAM cache, keyed by texture entity, unpinned; evicted by that cache's budget and idle time |

Flow:

1. `sync_textures` follows the change logs as today. A changed texture is removed from the VRAM cache (freeing its GPU objects and slot) and, if it is a valid `Texture` entity, uploaded and inserted. Render targets stay outside the cache, as now, because the frame draws into them every frame.
2. `sync_materials` resolves a material's texture fields through the cache. A named texture that is not resident (evicted, or named by a changed material for the first time) is uploaded before the material row is written, so a reference never observes a hole.
3. Every frame the renderer sets its cache's policy from `ResourceSettings`; when the cache says a sweep is due, it scans the live `Material` and `MaterialSlots` entities. Each texture entity they name is **used**: the cache entry is acquired (once), which also stamps it. A texture no longer named is released once, which stamps its last use, so its idle time runs from that release. The scan is O(materials) on an interval; the renderer already walks materials on change.
4. `cache.sweep_where(now_ms, …)` runs after the scan, with `budget_bytes = vram_budget_mb << 20` and `idle_ms` from `ResourceSettings`, leaving alone the textures no material has named (see "What is eligible"). Evicted entries are freed: the texture and view are destroyed after a device idle, the bindless slot is cleared, the slot comes out of `texture_slots`, and the portable material array is rebuilt. Materials are re-synced so their texture indices become `NO_TEXTURE`.
5. Uploading a texture builds its mip chain through the RAM cache when the module is loaded: a hit reuses the bytes and touches the entry, a miss builds them from `luna-renderer::pixels` and inserts them. The chain is not pinned: once uploaded, the GPU texture does not need it, so resident textures never hold the RAM cache over its budget, and the chain stays only as long as the RAM budget and idle time allow. The next upload of the same texture hits the chain when it is still there and rebuilds it otherwise. Changed texels drop the chain: `sync_textures` removes the RAM key of every texture whose texels changed, resident or evicted, before anything is uploaded, so an old chain is never uploaded.
6. Both caches are stamped and swept on `luna_resource::now_ms()`, one clock for the process, so a chain uploaded long after the module loaded is not idle at once. Nothing depends on wall time or frame count. The interval is the cache's (§2), so a frame between sweeps reads the settings and returns.

**What is eligible.** Only textures a `Material` or `MaterialSlots` has named are subject to the policy. A texture no material ever names (an image asset the UI copied into its own `UiTexture`, a procedural texture before a material uses it) is outside the cache's policy and lives as long as its entity, as before. Render targets are never cached. This keeps the policy from guessing at consumers it cannot see; the UI's own textures already have their own lifetime.

**The portable path.** The bindless path holds one GPU texture and view per entry, so eviction frees them. The portable path (WebGPU without binding arrays) draws from one array texture with a layer per texture index; evicting an entry frees its slot but the array keeps its layer count, so VRAM savings there are bounded by how indices are reused, not by the bytes the cache reports. The cache still evicts and reloads on that path; the counters say so, and a later slice can compact the array or bind a texture per draw.

**As built (S2).**

- `TextureGpu { texture: Option<(TextureHandle, TextureViewHandle)>, slot }`: the GPU objects are `None` on the portable path.
- The renderer keeps `textures: ResourceCache<Entity, TextureGpu>`, `texture_refs: HashMap<Entity, ResourceRef>` for the pins live materials hold, and `known_material_textures` for eligibility.
- `sync_textures` frees and re-uploads changed textures; `sync_materials` uploads a named texture that the policy evicted before writing the row that names it; `sweep_textures` reads `luna-resource::ResourceSettings`, pins the textures of live materials, protects the ineligible ones for the sweep, evicts, destroys the GPU objects after a device idle, clears their slots and rewrites materials; the portable array is rebuilt when a texture index changes.
- `luna-renderer` depends on `luna-resource` with `contract` only, as module crates must; the module crate's contract carries `ResourceSettings`, `RamCache`, `ram`, `settings`, `ram_stats`, `sweep` and `now_ms`.
- Disabling the renderer leaves nothing pinned in the RAM cache; a texture whose upload fails gives its slot back.
- Tests (`crates/luna-renderer/tests/resources.rs`, null backend, so the portable path only): upload and pin; eviction only after the material stops naming the texture; reload on the next reference; a texture no material names is left alone; a changed blob drops the cached chain, also while the texture is evicted; the budget evicts the least recently used unpinned textures, the one let go longest ago first, and reports the over-budget state while everything is pinned; resident textures do not keep the RAM cache over its budget; a chain uploaded long after the module loaded is not idle at once; a shortened idle time shortens the wait for the next sweep; the renderer works without the module.

New `render.stats` fields: `textures` (resident), `texture_bytes`, `texture_budget_bytes`, `texture_uploads`, `texture_evicted`, and `texture_over_budget` (true while the resident bytes exceed the budget; after a sweep that means the pinned textures alone exceed it, so the cache cannot obey it). The RAM cache's bytes are in `resource.stats`. The existing `uploaded_bytes` keeps its meaning.

## 5. Sharing, Registries and Apps

The RAM cache is a `ModuleCache` slot keyed by the Registry, like the renderer's device and the UI's text state. With one Registry per App that is one cache per App. Sharing across the Registries of one App later means keying the cache by the App rather than the Registry; RAM entries are keyed by a `u64` the consumer defines (the renderer uses the texture entity), which can become the asset id and part once assets are shared. The VRAM cache belongs to the renderer, one per Registry, like the device it frees objects on. Nothing here depends on an App holding more than one Registry.

## 6. What this does not do

- **Asset bytes stay in the Registry.** A resource is the derived runtime form. Moving authored bytes out is a later map with its own ADR, because it changes scenes, packs, change logs and every importer.
- **No mip-level streaming.** A texture is resident whole or not at all. Mip streaming is Unreal's answer to a much larger pool; luna's textures fit this granularity.
- **No priority beyond LRU.** Distance and screen coverage could order eviction later; idle time and last use are enough for the first consumer.
- **No mesh pools, fonts, video frames or physics shapes in the cache yet.** Each is a slice, and each needs the same reference and reload treatment against its own owner.
- **No cross-process sharing.** Two Apps in one process keep separate caches, as they keep separate devices and Registries.

## 7. Slices and measurements

| Slice | Contents | Depends on |
|---|---|---|
| S1 | `luna-resource`: `ResourceRef`, `ResourceCache`, `CacheStats`, tests; `luna.resource` module with settings, RAM cache, sweep system, `resource.stats`, docs; module list and demo project | — |
| S2 | Renderer textures: VRAM cache with pinning, idle and budget eviction, reload, mip chains in the RAM cache, stats, tests | S1 |
| S3 | Docs as built, ADR 0027, requirement and checklist, demo, measurements | S1, S2 |

**Measured.**

- A 4 × 4 RGBA8 mip chain is 4·4·4 + 2·2·4 + 1·1·4 = 84 bytes; a 512 × 512 chain is 1,398,100 bytes. The cache reports the chain length, which is also what the GPU texture holds (alignment aside).
- `crates/luna-renderer/tests/resources.rs` runs the whole cycle on the null backend: upload, pin across an idle interval, release, evict, reload. The file takes several seconds, nearly all of it waiting for sweeps: 150 ms where the interval is at its 100 ms minimum and just over a second where idle eviction is off. The cache itself takes time as a number, but the renderer reads `luna_resource::now_ms()`, so these tests cannot pass a clock of their own.
- The module's settled frame costs one `ResourceSettings` read (through `find_singleton` and `get`) and one lock of the cache, under which it sets the policy and asks whether a sweep is due. A shrunken budget is obeyed on the next interval (at most half the idle time, else 1 s). The scan of live materials costs O(materials) once per interval, not per frame.

Not yet measured: the demo scene's material count and resident texture bytes under a small budget, and the portable path's array bytes. They need a benchmark scene with enough textures to cross a budget, which belongs with the next slice.

Not yet tested: eviction on the bindless path, where an evicted entry's GPU texture and view are destroyed (the null backend has no binding arrays); the caches on wgpu and Vulkan; and a device dropped while entries are resident.
