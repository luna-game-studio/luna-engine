# Resources: caches for the runtime forms of assets

Resolves issues #213 and #214 of map #212 (requirement R15). Builds on ADR 0021 (assets are entities), ADR 0017 (GPU work is data in render slots), ADR 0012 (the entity is the one handle) and paradigm §3.4 (module settings are Registry data). Decision record: ADR 0027.

luna already says where **authored** data lives: an asset is an entity, its payload is blobs, the database shares it, packs ship it (map #190). This document answers a different question: where the **runtime forms** live — the mip chains the renderer uploads, the GPU textures those become, the geometry a mesh is expanded into, a decoded font, a frame of video — who owns them, what a user of one holds, and what happens when RAM or VRAM runs out.

## 0. The design in eight points

1. **An asset is authored; a resource is derived.** A texture asset is its `Texture` component and `luna-renderer::pixels` blob. A resource is its mip chain in RAM and its GPU texture in VRAM. Assets stay entities (ADR 0021); resources live in caches.
2. **The RAM cache lives outside its consumers; the VRAM cache lives with the device.** `luna.resource` owns the RAM cache, found from a Registry through a `ModuleCache` (§3), as the renderer's device and the UI's text state are. The renderer owns the VRAM cache, because only it can free GPU objects. The renderer is the only consumer of either, and no API table offers them to another module. When an App holds several Registries, one set of caches is to be shared by all of them (§5).
3. **A user holds a `ResourceRef`**, an index and a generation (8 bytes, POD). A stale reference fails a lookup instead of touching freed memory; a slot reuse bumps the generation. The references that exist today are the renderer's own, one per texture a live material pins; scene data names a texture by its entity.
4. **A reference can be pinned.** `acquire` counts a use and `release` drops it; an entry with a count is never evicted. A consumer pins what the running frame or the live scene data names.
5. **Eviction is by idle time and by budget.** Each cache has a byte budget (0 means none), an LRU order by last use, and an idle time in milliseconds (0 means none). A sweep evicts every unpinned entry unused for the idle time, even under budget; then, while the cache is over budget, the least recently used unpinned entry goes. An entry's last use is its insert, a touch, or the release of its last reference, so both run from the end of a use. A sweep runs on the cache's interval, and at once while the cache is over budget and holds an unpinned entry.
6. **Eviction returns the entry to its owner, which frees it; the next reference reloads it.** The cache never knows what a GPU handle is. It hands back the payload, and the owner frees it. Reloading goes back to the asset — the Registry blob — never to another consumer.
7. **Policy is Registry data.** `ResourceSettings` on the `luna.resource` singleton carries the RAM and VRAM budgets and the idle time; games and agents change it with ordinary writes, and both caches read it.
8. **First consumer: material textures.** A texture is uploaded when a material first names it. Its GPU texture is a VRAM entry pinned while a live material names it, drawn or not. On the bindless path its mip chain is a RAM entry nothing pins, kept for as long as the RAM budget and idle time allow so that a later upload need not build it again. A texture no live material names is evicted after the idle time, and named again later, it is uploaded again from its blob. `render.stats` reports the numbers.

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
    pub fn sweep_due(&self, now: u64) -> bool;
    pub fn sweep_when_due(&mut self, now: u64) -> Option<Vec<Evicted<K, V>>>;
    pub fn set_policy(&mut self, budget_bytes: u64, idle_ms: u64);
    pub fn stats(&self) -> CacheStats;
}
```

Rules:

- **Time is a number the caller passes**, in milliseconds. The cache holds no clock, so its own tests are deterministic and wasm32 and native behave the same. The engine's callers all pass `luna_resource::now_ms(registry)`, the clock of that Registry's caches, so whoever stamps an entry and whoever sweeps it agree on how long it has been idle. It is the process's monotonic clock plus what `luna_resource::advance_clock(registry, ms)` moved it ahead while `luna.resource` is loaded there: a test passes an idle time or a sweep interval that way, without sleeping and without moving the clock of a test beside it. `insert`, `acquire` and `touch` set an entry's last use to `now`, and so does the `release` that drops its last reference: idle time and the LRU order run from the end of a use, not from its start.
- **Generations.** A slot's generation starts at 0, and `remove`, `remove_key` and an eviction bump it before the slot is reused. `get`, `acquire`, `touch` and `release` check it; a stale ref does nothing and returns `None`/`false`.
- **Inserting a key that is present** replaces the value and byte count, keeps its slot, generation and pins, and touches it. The replaced value is dropped: the cache is for values whose owner can drop them. The renderer removes first when the old value needs a GPU free.
- **Sweep order.** Pinned entries are skipped. Idle eviction first: every unpinned entry with `idle_ms > 0` and `now − last_used ≥ idle_ms`. Then budget eviction: while total bytes exceed `budget_bytes`, the unpinned entry with the smallest `last_used` goes. An entry larger than the whole budget still goes in and is evicted by the sweep that follows; pinning it keeps it.
- **When a sweep is due.** `sweep_due` is true when no sweep has run, when `idle_ms / 2` (at least 100 ms; 1 s when idle eviction is off) has passed since the last one, and while the cache is over its budget and holds an unpinned entry, so an insert, a release or a shrunken budget is acted on by the caller's next check. Pinned entries alone over the budget wait for the interval: a sweep would free nothing. `sweep_when_due` sweeps only then, so an owner keeps no clock of its own. `set_policy` before the check makes a shortened idle time shorten the wait.
- **Evicted values are returned**, never dropped by the cache: `Evicted { key, value, bytes, reason }` with `reason` `Idle` or `Budget`. The cache is generic over `V`, so it cannot free a GPU object, close a file or notify anybody. The owner does that.
- **Stats.** `entries`, `bytes`, `pinned`, `hits`, `misses` (`find`), `inserted`, `evicted`, `evicted_idle`, `evicted_budget`, `evicted_bytes`. `sweep` counts what it evicts.

Complexity: insert, find, get, acquire, release, touch and remove are O(1). A sweep is O(n) for idle plus O(n²) worst case for the budget loop; caches hold hundreds to thousands of entries and a sweep runs on the interval or in a frame that finds the cache over budget, not every frame. If a larger cache needs it, a heap keyed by last use replaces the scan.

## 3. The `luna.resource` module

`crates/luna-resource/src/module.rs`; name `luna.resource`.

- **`ResourceSettings`** on its singleton: `ram_budget_mb: u32`, `vram_budget_mb: u32`, `idle_ms: u32 #[unit(ms)]`. Defaults: 256 MiB, 512 MiB, 10 s. They are placeholders: no measurement stands behind them, and the demo scene holds one 256 × 256 texture (§7). 0 disables that budget or idle eviction. Both caches read it; without the module the renderer's cache runs on these defaults and nothing can change them. `vram_budget_mb` bounds the renderer's material textures and nothing else: meshes, render targets, the UI's textures and the frame's own targets are outside it. Settings are written with `luna.registry.set` in `script.eval` or with any Registry write, like every module setting (paradigm §3.4).
- **The RAM cache.** The module owns a `RamCache` (`ResourceCache<RamKey, Vec<u8>>`) behind an `Arc<Mutex<…>>` and a `ModuleCache`, so code that holds only the Registry finds it: `luna_resource::ram(registry) -> Option<Arc<Mutex<RamCache>>>`. A `RamKey` is `(consumer, number)`: the consumer's name for what it stores and a `u64` it defines, so two consumers that use the same number hold two entries. The one consumer is the renderer, keyed `("luna-renderer.mip_chains", texture entity)`. It stores opaque bytes and accounts their length.
- **The sweep system.** Every frame `luna.resource.sweep` (`Stage::Last`) reads the settings, sets the RAM cache's policy from them and sweeps when the cache says a sweep is due (§2). A changed budget or idle time is obeyed by the next due sweep. A frame between sweeps costs one component read and one lock of the cache. `luna_resource::sweep(registry)` sweeps at once on the same policy and clock, for a consumer that wants the bytes back sooner; nothing in the engine calls it.
- **Capability `resource.stats`** (read-only): the policy and the RAM cache's `CacheStats`. VRAM statistics are the renderer's and appear in `render.stats`; the capability's description says so. Agents change the policy with `script.eval` and read the result.
- **Docs** in `crates/luna-resource/docs/resources.luna`: the operation of configuring the caches, `ResourceSettings`, the singleton, the capability, and `luna-resource`'s terms.

The VRAM cache is not in the module's handle because only its owner can free the GPU objects. The renderer holds a `ResourceCache<Entity, TextureGpu>` and reads the same `ResourceSettings`. This keeps ownership where the device is and the policy in one place.

## 4. The renderer's textures

`crates/luna-renderer/src/gpu.rs`.

| Before | After |
|---|---|
| `material_textures: Vec<Option<(TextureHandle, TextureViewHandle)>>` | a `ResourceCache<Entity, TextureGpu>` where `TextureGpu { texture: Option<(texture, view)> }`; the views the bindless path binds, by texture index, are kept by `Bindless` |
| a texture uploaded once per blob change, never freed while its entity lives | uploaded when a material first names it, pinned while a live `Material` or `MaterialSlots` names it, evicted when idle and unreferenced, re-uploaded on the next naming |
| mip chains built and dropped inside the upload | on the bindless path, mip chain bytes in the module's RAM cache, keyed by texture entity, unpinned; evicted by that cache's budget and idle time |

Flow:

1. `sync_textures` follows the change logs. A texture whose `Texture`, texels or `GpuTexture` changed or went is removed from the VRAM cache, which frees its GPU objects and its index, and its RAM chain is dropped. Nothing is uploaded here: an image no material names (one the UI copied into its own `UiTexture`, a procedural texture before a material uses it) holds no GPU texture, index or array layer.
2. `sync_materials` resolves a material's texture fields through the cache. A named texture that is not resident (named for the first time, evicted, or changed this frame) is uploaded before the material row is written, so a reference never observes a hole. A render target a material names gets its texture index the same way and is copied for materials every frame from then on; it is never a cache entry.
3. Every frame the renderer sets its cache's policy from `ResourceSettings`; when the cache says a sweep is due, it scans the live `Material` and `MaterialSlots` entities. Each texture entity they name is **used**, drawn or not: the cache entry is acquired (once), which also stamps it. A texture no longer named is released once, which stamps its last use, so its idle time runs from that release. The release is seen by that scan, so a material that stops naming a texture frees it for eviction within one interval. The scan is O(materials) per sweep; the renderer already walks materials on change.
4. `cache.sweep(now)` runs after the scan, with `budget_bytes = vram_budget_mb << 20` and `idle_ms` from `ResourceSettings`. Evicted entries are freed: the texture and view are destroyed after a device idle and the index comes out of `texture_slots`. On extended WebGPU, where each pass's group is built from the list of material views, the index holds a 1 × 1 placeholder from then until it is reused; Vulkan's one group keeps the dead entry, which a partially bound array allows while no row points at it. No live material names an evicted texture, so no material row changes.
5. On the bindless path, uploading a texture builds its mip chain through the RAM cache when the module is loaded: a hit reuses the bytes and touches the entry, a miss builds them from `luna-renderer::pixels` and inserts them. The chain is not pinned: once uploaded, the GPU texture does not need it, so resident textures never hold the RAM cache over its budget, and the chain stays only as long as the RAM budget and idle time allow. Both caches share one idle time, so a texture that left by idle eviction finds its chain as old as itself; the hit happens after a budget eviction. Changed texels drop the chain: `sync_textures` removes the RAM key of every texture whose texels changed, resident or evicted, so an old chain is never uploaded. The portable path scales the texels into its layer, reads no chain and stores none.
6. Both caches are stamped and swept on `luna_resource::now_ms(registry)`, one clock for the Registry, so a chain uploaded long after the module loaded is not idle at once. Nothing depends on wall time or frame count. The interval is the cache's (§2), so a frame between sweeps reads the settings and returns.

**What is in the cache.** Only textures a `Material` or `MaterialSlots` names are uploaded, so every entry is subject to the policy. A texture no material names holds nothing in the renderer's cache; the UI's own textures have their own lifetime. Render targets are never cache entries: the frame draws into them every frame.

**The portable path.** The bindless path holds one GPU texture and view per entry, so eviction frees them. The portable path (WebGPU without binding arrays) draws from one array texture with a layer per texture index, each 1024 × 1024 with its mips (5,592,404 bytes) whatever the size of the image scaled into it. The cache counts a portable entry at that layer. The array's layers are a pool:

- **A free layer is taken by the next upload.** An evicted or despawned texture leaves its layer allocated and free, and writes nothing. The next texture that gets an index takes a free layer, and its texels are written into that layer alone. Only an index past the array's last layer builds the array again, with a layer for every index, which uploads every layer in use from its blob.
- **The array is built again smaller** once at most half of its layers have been in use for `idle_ms` on the caches' clock (for the default 10 s where `idle_ms` is 0 and only the budget evicts). The count is taken at the start of a frame's asset sync, so it is what the frame before left, and the time starts again whenever more than half are in use.
- **Shrinking compacts.** The textures move down into indices 0 to n − 1 in the order they had, the array is built with exactly those n layers, and every material row is looked at again in the same frame (only the rows that differ are uploaded), so no row names a layer that moved or went. The other choice, cutting off the free layers at the end of the array, moves no texture and writes no row, but frees nothing while one texture sits in a high layer: textures loaded second keep every layer of those loaded before them, which is the order levels are loaded and let go in. Both build the array again and upload every layer in use; compacting adds the one pass over the material rows that any texture index change already makes.
- **Hysteresis.** A shrunken array has no free layer, so the next texture grows it by one, and it shrinks again only when the count falls to half of what it then holds. A count that comes and goes by a few textures therefore grows the array to its highest value and leaves it there, and a count that is at half or under for less than the idle time builds nothing.
- **Limits.** A rebuild uploads every layer in use again, scaled and mip-mapped on the CPU from the Registry blob: n × 5,592,404 bytes in the frame that grows or shrinks the array. Growth is by exactly the layers needed, so each frame that needs a layer the array lacks pays that. Free layers stay allocated for the idle time, and after it for as long as they are fewer than half: the array can hold up to twice the layers in use (those of render targets a material samples included) with no end. So on this path `texture_bytes` and the budget measure what the named textures fill; what the array holds is `texture_array_bytes`.

**As built (S2).**

- `TextureGpu { texture: Option<(TextureHandle, TextureViewHandle)> }`: the GPU objects are `None` on the portable path. A texture's index is in `texture_slots` and nowhere else, so compacting the indices leaves no second copy to correct.
- The renderer keeps `textures: ResourceCache<Entity, TextureGpu>` and `texture_refs: HashMap<Entity, ResourceRef>` for the pins live materials hold.
- `sync_textures` frees changed textures; `sync_materials` uploads a named texture that is not resident before writing the row that names it; `sweep_textures` reads `luna-resource::ResourceSettings`, pins the textures of live materials, evicts, destroys the GPU objects after a device idle and frees their indices. On the portable path `upload_texture_at` writes a layer the array has, `shrink_material_array` compacts `texture_slots` (`EntitySlots::compact`) and drops the array when the rule above says so, and `rebuild_material_array` runs when there is no array or a texture index has no layer in it.
- `luna-renderer` depends on `luna-resource` with `contract` only, as module crates must; the module crate's contract carries `ResourceSettings`, `RamCache`, `RamKey`, `ram`, `settings`, `ram_stats`, `sweep`, `now_ms` and `advance_clock`.
- Disabling the renderer leaves nothing pinned in the RAM cache. A texture whose upload fails gives its index back; the frame that tried reports the error and draws nothing, and the material rows it would have written wait for the next change of a material or a texture.
- Tests. `crates/luna-renderer/tests/resources.rs` runs on the null backend and never sleeps (it moves the Registry's clock): with binding arrays (`Backend::NullExtended`, the bindless path) upload on first naming and pin; eviction only after the material stops naming the texture; reload on the next naming; texels that arrive after the naming; a changed blob drops the cached chain, also while the texture is evicted; a chain still in RAM is read by the next upload; the budget evicts the least recently used unpinned textures, the one let go longest ago first, in the frame of the upload that crosses it, and reports the over-budget state while everything is pinned; resident textures do not keep the RAM cache over its budget; a shortened idle time shortens the wait for the next sweep; a texture too wide for the device gives its index back; and without binding arrays (the portable path) a texture weighs its layer, no chain is stored, the array is written only when a texture gets an index, a texture uploaded after an eviction takes the freed layer and writes it alone, the array is built smaller only after half its layers stayed free for the idle time (down to its one white texel when the last texture goes), and it is not built again while textures come and go around half its layers. `crates/luna-renderer/tests/gpu.rs` reads frames back on wgpu, extended wgpu and Vulkan after an eviction, a re-upload into the freed index, a despawn, the despawn of a render target a material samples, a texture named in the same frame as a render target, and an upload that fails; and on both paths of wgpu and of Vulkan across a shrink of the array, for a material whose texture kept its layer and one whose texture moved, and after a new texture was written into a layer another had left. The eviction test ends by dropping its device with a texture still resident, where a Vulkan validation error would fail it; no test is about a dropped device alone.

New `render.stats` fields: `textures` (texture indices in use: the resident material textures and the render targets a material samples), `texture_bytes`, `texture_budget_bytes`, `texture_pinned`, `texture_uploads`, `texture_evicted`, `texture_evicted_idle`, `texture_evicted_budget`, `texture_over_budget` (true while the resident bytes exceed the budget; after a sweep that means the pinned textures alone exceed it, so the cache cannot obey it), and on the portable path `texture_array_layers` (the layers the array is allocated with, of which `textures` are in use) and `texture_array_bytes` (what the array holds: 5,592,404 a layer, 4 for its one white texel without textures); both are 0 on the bindless path. The RAM cache's bytes are in `resource.stats`. The existing `uploaded_bytes` keeps its meaning.

## 5. Sharing, Registries and Apps

The RAM cache is a `ModuleCache` slot keyed by the Registry, like the renderer's device and the UI's text state. With one Registry per App that is one cache per App. Sharing across the Registries of one App later means keying the cache by the App rather than the Registry; RAM entries are keyed by the consumer's name and a `u64` it defines (the renderer uses the texture entity), which can become the asset id and part once assets are shared. The VRAM cache belongs to the renderer, one per Registry, like the device it frees objects on. Nothing here depends on an App holding more than one Registry.

## 6. What this does not do

- **Asset bytes stay in the Registry.** A resource is the derived runtime form. Moving authored bytes out is a later map with its own ADR, because it changes scenes, packs, change logs and every importer.
- **No mip-level streaming.** A texture is resident whole or not at all. Mip streaming is Unreal's answer to a much larger pool; luna's textures fit this granularity.
- **No priority beyond LRU.** Distance and screen coverage could order eviction later; idle time and last use are enough for the first consumer.
- **Use is naming, not drawing.** A texture is in use while a live material names it, whether or not anything draws that material. While every loaded material lives, its textures stay pinned, and a budget below what they weigh is reported as exceeded, not obeyed.
- **The portable array is not kept tight.** It gives layers back only once half of them are free for the idle time, so it can hold up to twice the layers in use, and the budget bounds what the textures fill, not what the array holds (§4, "The portable path").
- **No second consumer and no API table.** Only the renderer uses the caches, from Rust; a hot or script module cannot reach them.
- **No mesh pools, fonts, video frames or physics shapes in the cache yet.** Each is a slice, and each needs the same reference and reload treatment against its own owner.
- **No cross-process sharing.** Two Apps in one process keep separate caches, as they keep separate devices and Registries.

## 7. Slices and measurements

| Slice | Contents | Depends on |
|---|---|---|
| S1 | `luna-resource`: `ResourceRef`, `ResourceCache`, `CacheStats`, tests; `luna.resource` module with settings, RAM cache, sweep system, `resource.stats`, docs; module list and demo project | — |
| S2 | Renderer textures: VRAM cache with pinning, idle and budget eviction, reload, mip chains in the RAM cache, stats, tests | S1 |
| S3 | Docs as built, ADR 0027, requirement and checklist, demo, measurements | S1, S2 |

**Measured.**

- A 4 × 4 RGBA8 mip chain is 4·4·4 + 2·2·4 + 1·1·4 = 84 bytes; a 256 × 256 chain is 349,524 bytes and a 512 × 512 chain 1,398,100. On the bindless path the cache reports the chain length, which is also what the GPU texture holds (alignment aside). On the portable path it reports the layer, 5,592,404 bytes for every texture.
- `crates/luna-renderer/tests/resources.rs` runs the whole cycle on the null backend: upload, pin across an idle interval, release, evict, reload. Its 21 tests take about 2 s, nearly all of it the portable ones scaling 1024 × 1024 layers on the CPU; they move the Registry's clock with `advance_clock`, so none waits for a sweep.
- The module's settled frame costs one `ResourceSettings` read (through `find_singleton` and `get`), one lookup of the cache and one lock of it, under which it sets the policy and asks whether a sweep is due. A shrunken budget is obeyed by the next frame when an unpinned entry is there to evict. The scan of live materials costs O(materials) once per sweep, not per frame.
- The demo scene (1280 × 720 offscreen, ten frames, RTX 5090 D): 33 materials, 56 instances, 2 meshes in 5,629,296 bytes of geometry pools, and one material texture, the 256 × 256 checker. On Vulkan and on extended WebGPU (bindless) `texture_bytes` is 349,524 with 1 pinned, and the RAM cache holds its chain, 349,524 bytes (1 insert, 1 miss, 0 hits). On plain WebGPU (portable) `texture_bytes` is 5,592,404, one layer, and the RAM cache is empty. With `vram_budget_mb = 1` and 40 s on the caches' clock nothing is evicted on any path, because a material names the one texture; the portable path then reports `texture_over_budget`, one layer being more than 1 MiB, and the RAM chain has gone by idle time without ever being read. The scene has too few textures to cross a budget or to make the RAM cache pay.
