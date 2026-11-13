# Resource caches: what other engines do, and what luna owns today

Research for issue #213 (map #212). It covers the storage of loaded resource data, the reference model, budgets and eviction, the RAM/VRAM split, and the reload paths of Bevy, Godot 4, Unreal 5, Unity 6, O3DE and Flecs, and then inventories luna's own resource handling. Every claim about another engine names its primary source.

The question this research answers is narrower than "asset management": luna already has an asset database, an import pipeline and packs (map #190). What it has no answer for is **runtime resource data**: the CPU bytes and GPU objects the engine derives from assets, who owns them, how long they live, and what happens under memory pressure. The map's goal is RAM and VRAM caches with LRU plus idle-time eviction, and references instead of copies.

---

## TL;DR

- **Every engine separates the asset (authored data, addressed by id or path) from its runtime form.** Bevy splits the main world's `Assets<T>` from the render world's prepared GPU objects; Unreal splits the `UObject` from its `FTexture2DResource`; Unity splits the `Texture2D` object from its native memory; Godot splits `Resource` from the `RenderingServer` RID it holds. luna does the latter half inside the renderer today, without a named owner.
- **References are handles with counts, not pointers.** Bevy's `Handle<T>` (strong/weak), Unreal's `TSharedPtr`/`FStreamableHandle`, Unity's `AsyncOperationHandle`, O3DE's `AZ::Data::Asset<T>`, and Godot's `Ref<Resource>` all count references; an object is not freed while a count is held.
- **Budgets are usually a streaming concern, not a cache concern.** Unreal is the only engine here with a first-class byte budget (`r.Streaming.PoolSize`, texture streaming) and it evicts *mips*, by priority and distance, not whole resources. Bevy bounds bytes per frame for extraction but not resident memory. Unity and Godot free when the count reaches zero, otherwise never. None of the six engines surveyed here has an explicit **idle-time** eviction of loaded resources; they rely on reference counts and scene lifetime. Flax, which this survey did not cover, has one: it unloads an asset 10 s after its reference count reaches zero (`Content::AssetsUnloadInterval`, checked every 500 ms, `Source/Engine/Content/Content.cpp`), and it has no byte budget (its streaming update leaves the low-memory case as a comment, `Source/Engine/Streaming/Streaming.cpp`).
- **luna's asset entities are the reference model today** (ADR 0021): an `Entity` is the one handle across module boundaries, and asset parts are entities. What luna lacks is a runtime cache that outlives the consumer, a byte budget, and idle eviction; and its renderer keeps every derived GPU object until the entity or the module goes away.
- **Recommendation:** a runtime resource cache outside any one consumer, keyed by the asset entity and blob revision, with `ResourceRef` handles and generations, byte budgets for RAM and VRAM, LRU order, idle-time eviction of unreferenced entries, and reload from the asset's blob on the next reference. Authored asset bytes stay in the Registry (ADR 0021); the cache owns the runtime forms derived from them.

---

## 1. Bevy 0.20

- **Where the data lives.** `Assets<T>` is the main world's storage of loaded assets, addressed by `Handle<T>`; the render world receives extracted copies and `prepare_assets` turns them into GPU objects ([Assets](https://docs.rs/bevy/latest/bevy/asset/struct.Assets.html), [RenderAsset](https://docs.rs/bevy/latest/bevy/render/render_asset/trait.RenderAsset.html)). The split is App-level, not World-level: each `World` has its own `Assets<T>`.
- **References.** `Handle<T>` counts strongly or weakly; `Assets::get` follows a handle, `Handle::strong_count` reports the count, and an asset is removed once no strong handle remains and the server drops its own ([Handle](https://docs.rs/bevy/latest/bevy/asset/enum.Handle.html), [AssetServer](https://docs.rs/bevy/latest/bevy/asset/struct.AssetServer.html)).
- **Eviction and budget.** There is no resident-memory budget. On the render side, `RenderAssetBytesPerFrame` bounds how many bytes are extracted into the render world per frame, a throughput limit, not a residency limit ([RenderAssetBytesPerFrame](https://docs.rs/bevy/latest/bevy/render/render_asset/struct.RenderAssetBytesPerFrame.html)). GPU objects are prepared when the asset changes and dropped when it is removed.
- **Takeaway for luna.** The handle-and-count model and the main-world/render-world split are the same ideas luna's Entity and renderer already approximate. The missing piece is an explicit budget.

## 2. Godot 4.7

- **Where the data lives.** `ResourceLoader.load` returns a `Resource`; `ResourceCache` keeps loaded resources under `res://` paths and decides whether a second load returns the cached instance (`CACHE_MODE_REUSE`, the default, vs `CACHE_MODE_REPLACE`, `IGNORE`, and their deep variants) ([ResourceLoader](https://docs.godotengine.org/en/stable/classes/class_resourceloader.html), [ResourceFormatLoader](https://docs.godotengine.org/en/stable/classes/class_resourceformatloader.html)).
- **References.** `Resource` is a `RefCounted`; `reference_count` returns its count, and `ResourceCache::clear` is what actually frees entries. `ResourceLoader.exists`/`load` never evict on their own.
- **VRAM.** Textures are RIDs on `RenderingServer`, created by the resource and freed on its destruction; the engine has no texture budget, and `RenderingServer` frees on RID release ([RenderingServer](https://docs.godotengine.org/en/stable/classes/class_renderingserver.html)).
- **Takeaway for luna.** Godot confirms the reference-count model and the path-keyed cache, and confirms that neither a byte budget nor idle time is standard. luna can do better on the memory side.

## 3. Unreal 5

- **Where the data lives.** `UObject`s in packages, loaded by `FLinkerLoad`; streamable assets (`UTexture2D`, `UStaticMesh`) own a render resource (`FTexture2DResource`) that carries the GPU-side data ([UTexture2D](https://dev.epicgames.com/documentation/en-us/unreal-engine/API/Runtime/Engine/UTexture2D), [FStreamableRenderAsset](https://dev.epicgames.com/documentation/en-us/unreal-engine/API/Runtime/Engine/Engine/FStreamableRenderAsset)).
- **References.** `FStreamableManager::RequestAsyncLoad` returns a `TSharedPtr<FStreamableHandle>`; the handle holds the loaded objects, and releasing it lets them unload ([FStreamableManager](https://dev.epicgames.com/documentation/en-us/unreal-engine/API/Runtime/Engine/Engine/FStreamableManager)). `UAssetManager` is the game-wide registry over it.
- **Budget and eviction.** Texture streaming has a byte pool (`r.Streaming.PoolSize`, MB) and `FTextureStreamingManager` moves mips in and out by priority, distance and `StreamingDistanceFactor`; `NeverStream` opts an asset out. It evicts **mips**, not whole objects, and it reloads a mip when the priority returns ([Texture Streaming](https://dev.epicgames.com/documentation/en-us/unreal-engine/texture-streaming-in-unreal-engine), [Texture2D properties](https://dev.epicgames.com/documentation/en-us/unreal-engine/texture-properties-in-unreal-engine)).
- **Takeaway for luna.** This is the closest prior art for the VRAM half: a budget, a priority order, and a reload path. luna's granularity is the whole derived resource (a texture, a mip chain), which is simpler and enough for its scope.

## 4. Unity 6

- **Where the data lives.** `Texture2D` and other `UnityEngine.Object`s hold native memory; the C# wrapper is a handle. Addressables loads them through `AsyncOperationHandle`s ([Addressables](https://docs.unity3d.com/Packages/com.unity.addressables@2.7/manual/index.html)).
- **References and eviction.** Addressables counts handles per location; `Addressables.Release(handle)` drops one, and the asset unloads when the count reaches zero. `Resources.UnloadUnusedAssets` frees unreferenced objects, and `AssetBundle.Unload(true)` unloads all objects loaded from a bundle ([Addressables.Release](https://docs.unity3d.com/Packages/com.unity.addressables@2.7/api/UnityEngine.AddressableAssets.Addressables.html), [Resources.UnloadUnusedAssets](https://docs.unity3d.com/ScriptReference/Resources.UnloadUnusedAssets.html)).
- **Takeaway for luna.** Unity's "count reaches zero, then the next unused-asset sweep frees it" is the same shape as an idle sweep. There is no time budget.

## 5. O3DE

- **Where the data lives.** `AZ::Data::Asset<T>` is a handle to an `AssetData`; `AssetManager` maps asset ids to data and loads them through `AssetHandler`s registered by type ([Asset](https://www.docs.o3de.org/docs/api/frameworks/azcore/class_a_z_1_1_data_1_1_asset.html), [AssetData](https://www.docs.o3de.org/docs/api/frameworks/azcore/class_a_z_1_1_data_1_1_asset_data.html), [AssetManager](https://www.docs.o3de.org/docs/api/frameworks/azcore/class_a_z_1_1_data_1_1_asset_manager.html)).
- **References.** `Asset<T>` is intrusive-reference-counted; copying it adds a count, and the data is freed when the last handle goes. `AssetContainer` holds several for a lifetime.
- **Takeaway for luna.** The same handle-and-count model, with ids at the centre. O3DE also keeps the loaded data in an App-wide manager rather than in any one simulation object, which is the shape luna's shared cache needs.

## 6. Flecs

- **Shared data is a singleton component.** Flecs has no resource concept of its own: `ecs_singleton_set` and `ecs_singleton_get` store one value per component type on the World (`flecs.h`, the singletons group). There is no asset database, reference count, budget or eviction; game code owns that.
- **Takeaway for luna.** Flecs's "shared data = singleton data in the World" is the opposite of what this map needs: luna's runtime resources must be shareable and evictable, so they cannot be plain World data. It does point at the right Registry side: settings and counters as singleton components.

---

## 7. What luna owns today

### 7.1 Authored assets

Assets are entities (ADR 0021) and are shared by every reference, identified by `AssetId` (ADR 0025, [`docs/design/assets.md`](../design/assets.md)). The database in `crates/luna-scene/src/database.rs` keeps every loaded asset entity in `loaded` for the life of the Registry; imports are binary scenes under `.luna-cache/imports/<id>.scene`, read into entities. An asset's payload is one or more blobs on the entity or its parts: a mesh's LVGM bytes (`luna-renderer::mesh`), a texture's RGBA8 texels (`luna-renderer::pixels`), a font's file (`luna-ui::font_data`), a video's Ogg file (`luna-video::ogg`), a physics shape's serialized shape.

This is deliberate: entities give assets an owner, reflection, change logs and snapshotting (ADR 0021). Nothing here should be dismantled to satisfy a cache: the cache manages the runtime forms, not the authored bytes.

### 7.2 The renderer's derived resources

`crates/luna-renderer/src/gpu.rs` derives:

| Derived resource | Where it lives | When it is freed today |
|---|---|---|
| Mesh geometry (clusters, groups, nodes, vertices, triangles, mesh record) | ranges of five shared pools, `RangeAlloc` | when the `Mesh` entity or its blob changes or the entity is despawned |
| Material texture (mip chain uploaded, texture + view; bindless slot; portable array layer) | `material_textures`, `material_array`, `texture_slots` | when the `Texture` entity or blob disappears; a freed index's texture stays until the slot is reused |
| Material row | ranges of the materials buffer | when the material entity changes |
| Render targets, UI textures and buffers, slot passes, debug and dynamic meshes | their own maps | when the entity goes |

Change logs drive uploads, and nothing is evicted while the entity lives. The whole `Gpu` drops its device on module unload.

### 7.3 The UI's fonts and glyph atlases

`crates/luna-ui/src/text.rs` keeps a `FontDb` and a map from font entity to `FontId`. Replaced faces stay in the `FontDb` (a shortcut marked in the code), because font faces and IDs are referenced by laid-out paragraphs. `crates/luna-text/src/atlas.rs` already evicts glyph atlas pages by whole-page LRU that spares live glyphs, with a page count rather than a byte budget and no idle time. This is luna's only existing eviction policy, and it is local to text.

### 7.4 Physics, video and imports

- Physics (`luna-physics-module`) builds shapes at import and keeps the serialized shapes in Registry blobs; the simulation is a side world (ADR 0018) with its own allocators, outside this cache's scope.
- Video keeps a decoder and frames per player; the Ogg file is the stream entity's blob.
- The import pipeline reads and writes `.luna-cache` files; the in-memory `Database` keeps loaded entities, not file bytes.

### 7.5 Measurements available today

`render.stats` reports `mesh_pool_bytes`, `textures`, `uploaded_meshes`, `uploaded_mesh_bytes` and `uploaded_bytes`, and `render.memory` does not exist. The demo scene has fewer textures than a budget would evict, so a measurement needs a synthetic scene with many textures; the slice for the renderer adds that test.

---

## 8. What luna should take

1. **Separate the asset from its runtime form, and name the owner.** Assets stay entities; `luna.resource` owns RAM and VRAM entries derived from them. This is Bevy's and Unreal's split, with the module as the App-wide owner O3DE and Unreal have.
2. **Handles with generations, not pointers.** A `ResourceRef` is an index plus a generation, like `Entity`. It is POD, crosses API tables and survives in Registry data; a stale ref is detected rather than dereferenced (Bevy and O3DE's guarantee, without Rust lifetimes).
3. **Pin while referenced.** A resource referenced by live engine data (a material that names a texture, an instance that names a mesh) is not evicted. Reference counts are how every engine here expresses this.
4. **A byte budget with LRU order.** Unreal is the prior art for a VRAM budget; luna applies it to whole derived resources rather than mips, which is the right granularity for its pools and textures.
5. **Idle-time eviction on top.** Of the engines surveyed none does it, and Flax does (10 s after the last reference goes); the human asked for it, and it is what bounds a cache whose consumers never unload. LRU alone keeps an unused resource resident until pressure arrives; idle time reclaims it when nothing is loading.
6. **Reload from the asset, never from the consumer.** Evicting a GPU texture leaves the Registry blob alone (`luna-renderer::pixels`), so the next reference re-uploads it. Evicting a RAM mip chain leaves the same blob, so the next upload rebuilds it. This is Godot's and Unity's "the object owns its source" with an explicit reload path.
7. **Settings as Registry data.** Budgets and idle time are `ResourceSettings` on the `luna.resource` singleton, which games and agents change with `luna.registry.set`, as paradigm §3.4 asks for module settings.
