# Asset residency: how engines unload assets and bring them back, and what luna's loaded assets hold

Research for issue #393 (map #389). It answers how Flax, Godot 4, Unreal 5, Unity 6, Bevy and O3DE decide that a loaded asset is in use, what unloading it frees, whether anything keeps a warm copy for when it returns, what a reload reads and what references to an unloaded asset see; then it inventories what luna's loaded assets hold in RAM, measures the load paths, and recommends answers for the design ticket (#394).

[`resources.md`](resources.md) already covers the runtime GPU caches derived from assets (ADR 0027, [`docs/design/resources.md`](../design/resources.md)); this document covers the authored asset itself: the asset entity and its blobs, which [`docs/design/resources.md`](../design/resources.md) §7 leaves in the Registry for the session.

Sources: shallow clones of Flax `533d933` (2026-11-12), Godot `960f4db` (4.8-dev), Bevy `7ea4827` (0.20-dev) and O3DE `32d6edd` (2026-11-13), cited as `path:line` from each repository's root; Unreal and Unity through their official documentation, since their source is gated. A claim not confirmed in those sources says so.

---

## TL;DR

- **Nobody keeps a RAM copy of an unloaded asset.** For one that comes back soon, engines **delay** the unload (Flax unloads 10 s after the last reference, Unreal at the next garbage collection, Unity at the next unused-asset sweep) or **overlap** the holders (Godot loads the next scene before it frees the last, O3DE can suspend release). The warm tier below is the file layer: Flax's package chunks, Unity's bundle caches, the OS page cache.
- **"In use" is a counted handle** (Flax, Godot, Bevy, O3DE, Unity's Addressables) or reachability (Unreal, Unity's `UnloadUnusedAssets`), with coarse explicit holds on top for preloading (Unreal's primary assets and bundles, Addressables handles, Godot's `ResourcePreloader`). None of the six has a RAM byte budget for loaded assets; the budgets are for GPU texture mips.
- **Unloading deletes the object** everywhere; only handles that keep the id (O3DE's `Asset<T>`, Unreal's soft pointer) can load it again, and weak references turn null.
- **luna keeps every loaded asset for the session.** The demo's assets hold 6.3 MB of the Registry's 15.4 MB of blobs; a packaged build also keeps the whole pack in RAM, so each loaded asset is held twice; every Registry snapshot carries asset payloads; the font and the checker texture are held a second time by the UI.
- **Measured** (i5-14490F, release): a 2048 × 2048 texture loads in 92 ms through the importer, 30–34 ms from `.luna-cache`, 6 ms from the resident pack and 0.5 ms from a RAM copy; a 196,608-triangle mesh in 12, 9, 0.7–1.1 and 0.23 ms.
- **Recommendation for #394:** "in use" is a hold (a loaded scene's asset closure, explicit holds, and what a held asset references); an unloaded asset keeps its entities and drops its payload blobs, so references stay valid and a reload is `load_into`; unload after an idle time and under a RAM budget on `luna-resource`'s cache; no separate RAM warm cache now, because the resident (or memory-mapped) pack already is one.

---

## 1. Flax

- **In use** is the atomic `Asset::_refCount` (`Source/Engine/Content/Asset.cpp:230-266`). `AssetReference` and `SoftAssetReference` count, `WeakAssetReference` does not (`Asset.cpp:93`, `:146-148`, `:206-217`); a live C# object and a running load task hold one each (`Asset.cpp:327-335`, `Loading/Tasks/LoadAssetTask.h:49-57`).
- **Unload by idle time, no budget.** `ContentService::LateUpdate`, every `AssetsUpdateInterval` (500 ms), queues each asset whose count is at most 0 with a timestamp, takes it out again if a reference returns, and unloads it once it has waited `AssetsUnloadInterval` (10 s) (`Source/Engine/Content/Content.cpp:47-48`, `:197-246`). Unloading deletes the object, GPU memory included; no stub stays (`Content.cpp:1133-1138`, `Asset.cpp:273-310`, `Graphics/Textures/TextureBase.cpp:805-813`, `Content/Assets/Model.cpp:587-594`).
- **Warm copy.** The 10 s queue is the only one: an asset nobody references stays whole, GPU memory included, and `Content::LoadAsync` hands back the live object (`Content.cpp:1428-1443`). Below it the storage layer keeps a `.flax` package open while any of its assets lives, closes it 0.5 s after the last (`UnusedStorageLifetime`, `Storage/ContentStorageManager.cpp:49`; `Storage/FlaxStorage.cpp:292-297`) and drops a chunk's bytes after 10 s unused unless it is flagged `KeepInMemory` (`FlaxStorage.cpp:1509-1538`).
- **Reload** after the delete is a fresh load: registry lookup, a new object, the storage opened again, header and chunks read from the file (`Content.cpp:1468`, `Factories/BinaryAssetFactory.cpp:221`, `FlaxStorage.cpp:711`).
- **References** to an unloaded asset: `AssetReference` and `WeakAssetReference` become null and fire an unload event (`Asset.cpp:75-83`, `:130-137`); `SoftAssetReference` clears its id too, so it cannot reload by itself (`Asset.cpp:178-186`); a raw pointer dangles, with `AssetDisposing` as the hook (`Asset.cpp:279-281`).
- **Async.** `LoadAsync` runs on loader threads and `Content::Load<T>` waits for it (`Content.h:249-260`). No placeholder: a model not loaded is not drawn, and LOD selection clamps to resident LODs (`Content/Assets/ModelBase.h:221-245`).
- **Budget.** None for loaded assets. Texture streaming halves the target quality of a texture not rendered for 20 s (`Streaming/StreamingHandlers.cpp:14-56`), and its low-memory case is still a comment (`Source/Engine/Streaming/Streaming.cpp:186-199`).

## 2. Godot 4

- **In use** is a strong `Ref<>`: when `unref` takes the count to 0 the object is deleted (`core/object/ref_counted.h:200-213`). `ResourceCache` maps paths to raw `Resource *` and holds no reference (`core/io/resource.h:201`); `~Resource` removes the entry (`core/io/resource.cpp:790-802`). `ResourcePreloader` holds strong refs (`scene/main/resource_preloader.h:38`).
- **Unload** frees the object and, in its destructor, its `RenderingServer` RIDs (`scene/resources/image_texture.cpp:240-243`, `mesh.cpp:2382-2385`).
- **Warm copy: none.** `CACHE_MODE_REUSE` hits only while the resource lives (`core/io/resource_loader.cpp:800-809`). A scene change keeps shared resources alive by order: `change_scene_to_file` loads and instantiates the new scene before the old one is removed and deleted at the end of the frame (`scene/main/scene_tree.cpp:1719-1756`, `:726-727`), so whatever both scenes use is never freed.
- **Reload** reads the imported file the `.import` file points to (`core/io/resource_importer.cpp:92-103`, `:171-190`); in an exported game through `PackedData` (`core/io/file_access_pack.h:64`). That the imported files are what the `.pck` carries is unconfirmed (the export code was not read).
- **References** to an unloaded resource cannot exist; `WeakRef::get_ref` returns null once it is freed (`core/core_bind.cpp:2382-2394`).
- **Async.** `load_threaded_request`, `_get_status`, `_get` on the `WorkerThreadPool`; `_get` blocks until done (`core/io/resource_loader.h:249-251`, `doc/classes/ResourceLoader.xml:118-124`). No placeholder for an in-flight load was found (unconfirmed).
- **Budget.** None for loaded resources.

## 3. Unreal 5

- **In use** is reachability: garbage collection marks from the root set, and a `UPROPERTY` reference keeps an object alive while a raw pointer neither keeps it nor is nulled ([Object handling](https://dev.epicgames.com/documentation/en-us/unreal-engine/unreal-object-handling-in-unreal-engine), [Object pointers](https://dev.epicgames.com/documentation/en-us/unreal-engine/object-pointers-in-unreal-engine)). Explicit holds sit on top: `FStreamableManager` keeps its hard references only until the load's delegate runs, so the caller must hold a reference or the `FStreamableHandle` ([Asynchronous asset loading](https://dev.epicgames.com/documentation/en-us/unreal-engine/asynchronous-asset-loading-in-unreal-engine)); `UAssetManager` loads primary assets and their bundles and unloads them with the matching `Unload*` calls ([Asset management](https://dev.epicgames.com/documentation/en-us/unreal-engine/asset-management-in-unreal-engine)). How `ReleaseHandle` behaves is unconfirmed (the API reference pages could not be fetched).
- **Unload** only drops references; memory returns at the next collection. `BeginDestroy` queues the release of the render resources behind a fence and `FinishDestroy` frees the object once the render thread passes it ([Threaded rendering](https://dev.epicgames.com/documentation/en-us/unreal-engine/threaded-rendering-in-unreal-engine)). Collection runs every `gc.TimeBetweenPurgingPendingKillObjects` = 61.1 s (30 s under low memory), and `s.ForceGCAfterLevelStreamedOut` = 1 collects right after a level streams out ([Console variables](https://dev.epicgames.com/documentation/en-us/unreal-engine/unreal-engine-console-variables-reference)). So an unreferenced asset lingers until the next collection, a delay rather than a cache.
- **Warm copy.** None of unloaded objects was found in the docs (unconfirmed). A reload reads the cooked package again from the IoStore containers (`.utoc`, `.ucas`) through the I/O dispatcher ([Zen loader](https://dev.epicgames.com/documentation/en-us/unreal-engine/zen-loader-in-unreal-engine)).
- **References.** `TSoftObjectPtr` keeps a path, does not keep the object, and turns valid and pending as it loads and unloads; `TWeakObjectPtr` becomes null when its target is collected ([Object pointers](https://dev.epicgames.com/documentation/en-us/unreal-engine/object-pointers-in-unreal-engine)).
- **Async.** `RequestAsyncLoad` calls back when everything loaded; `SynchronousLoad` blocks and can spike the frame ([Asynchronous asset loading](https://dev.epicgames.com/documentation/en-us/unreal-engine/asynchronous-asset-loading-in-unreal-engine)). A placeholder while loading is unconfirmed.
- **Budget.** No RAM budget for objects is documented (unconfirmed); the texture streaming pool (`r.Streaming.PoolSize`) bounds texture mips ([Texture streaming configuration](https://dev.epicgames.com/documentation/en-us/unreal-engine/texture-streaming-configuration-in-unreal-engine)).

## 4. Unity 6

- **In use.** Addressables counts each load per asset and per AssetBundle; `Release` drops a count, and a bundle unloads with all its assets only when its count reaches 0: "you can't unload part of an AssetBundle", so one asset in use keeps the whole bundle ([Addressables memory management](https://docs.unity3d.com/Packages/com.unity.addressables@2.7/manual/memory-assets.html)). Outside Addressables, `Resources.UnloadUnusedAssets` frees assets that a walk of the GameObject hierarchy, script components and statics does not reach ([UnloadUnusedAssets](https://docs.unity.com/en-us/engine/6000.0/script-reference/unityengine/resources/unloadunusedassets)).
- **Unload.** "Unity doesn't unload released assets from memory immediately" (Addressables page above); `UnloadUnusedAssets` frees a released asset whose bundle stays and is slow, to be run behind a loading screen ([Addressables 1.21](https://docs.unity3d.com/Packages/com.unity.addressables@1.21/manual/MemoryManagement.html)). A Single-mode scene load calls it automatically ([SceneManager.LoadScene](https://docs.unity.com/en-us/engine/6000.0/script-reference/unityengine/scenemanagement/scenemanager/loadscene)). `AssetBundle.Unload(false)` frees the bundle and leaves its objects alive and detached (a reload duplicates them); `Unload(true)` destroys them and scene references become missing ([AssetBundle.Unload](https://docs.unity.com/en-us/engine/6000.0/script-reference/unityengine/assetbundle/unload)).
- **Warm copy.** No RAM cache of unloaded objects was found (unconfirmed). The caches are file-level: a disk cache of downloaded bundles with a byte limit and an expiry in seconds ([Cache](https://docs.unity.com/en-us/engine/6000.0/script-reference/unityengine/cache)), and small page caches of loaded bundles ([Optimizing bundles](https://docs.unity.com/en-us/engine/6000.6/manual/assets-and-media/assets-managing-runtime/assetbundles-section/optimizing)).
- **References.** A destroyed object's managed wrapper compares equal to `null` through Unity's overloaded `==` while `ReferenceEquals` says it is not ([Object](https://docs.unity.com/en-us/engine/6000.0/script-reference/unityengine/object)).
- **Async.** `LoadAssetAsync` returns an `AsyncOperationHandle`; `WaitForCompletion` blocks and completes every active load ([Synchronous Addressables](https://docs.unity3d.com/Packages/com.unity.addressables@2.7/manual/SynchronousAddressables.html)). A placeholder is unconfirmed.
- **Budget.** None for assets found (unconfirmed); `QualitySettings.streamingMipmapsMemoryBudget` bounds texture memory, and non-streaming textures ignore it ([streamingMipmapsMemoryBudget](https://docs.unity.com/en-us/engine/6000.0/script-reference/unityengine/qualitysettings/streamingmipmapsmemorybudget)).

## 5. Bevy 0.20-dev

- **In use** is a strong `Handle` (`Arc<StrongHandle>`); its drop sends a `DropEvent` (`crates/bevy_asset/src/handle.rs:89-96`, `:115-122`; the weak variant is now `Handle::Uuid`). `Assets::track_assets` removes the asset and emits `Unused` and `Removed` (`crates/bevy_asset/src/assets.rs:492-511`, `:570-588`).
- **Unload** frees the asset in `Assets<A>` and, on `Unused`, the prepared GPU object (`crates/bevy_render/src/render_asset.rs:331-338`, `:443-446`). With `RenderAssetUsages::RENDER_WORLD` only, extraction takes the CPU data out of the asset after upload and leaves a metadata stub in `Assets<A>` (`crates/bevy_asset/src/render_asset.rs:7-13`; `bevy_render/src/render_asset.rs:347-365`; `Image`, `bevy_render/src/texture/gpu_image.rs:42-57`; `Mesh`, `bevy_mesh/src/mesh.rs:2717-2736`).
- **Warm copy: none.** `AssetInfos` keeps a `Weak` and forgets the path on drop (`crates/bevy_asset/src/server/info.rs:26`, `:758-801`); only a `load` issued before the drop is processed revives the same id (`info.rs:291-311`). Otherwise a new load reads the source, or the processed copy in `imported_assets/Default`, through the `AssetReader` into a slot with a new generation (`server/mod.rs:1379-1477`, `lib.rs:351`, `assets.rs:73-77`).
- **References** cannot dangle: a strong handle keeps the asset, and a stale `AssetId` returns `None` by generation (`assets.rs:205-216`).
- **Async** always, on the `IoTaskPool` (`server/mod.rs:427`); a mesh with no prepared `RenderMesh` is skipped by the draw (`crates/bevy_pbr/src/render/mesh.rs:4703-4711`). `RenderAssetBytesPerFrame` limits upload bytes per frame, whole assets, at least one (`bevy_render/src/render_asset.rs:405-424`).
- **Budget.** None in RAM; the docs advise unloading one asset before loading another on wasm, which cannot return memory (`crates/bevy_asset/src/render_asset.rs:22-27`).

## 6. O3DE

- **In use** is `AssetData::m_useCount`; every `Asset<T>` holds a strong count (`Code/Framework/AzCore/AzCore/Asset/AssetCommon.h:198-199`, `:884-890`, `:1037-1067`). `AssetLoadBehavior` (`PreLoad`, `QueueLoad`, `NoLoad`) is per reference and decides only whether a dependency loads with its parent, not how long it lives (`AssetCommon.h:217-223`; `AssetContainer.cpp:176-180`).
- **Unload is synchronous at count 0**: `OnAssetUnused` releases the asset's containers, then `ReleaseAsset` erases it from the manager and `DestroyAsset` deletes it, on whichever thread dropped the last reference (`AssetManager.cpp:1307-1374`, `:1377-1430`; `AzFramework/Asset/GenericAssetHandler.h:227-230`).
- **Warm copy: none.** The only retention is `SuspendAssetRelease`/`ResumeAssetRelease`, a manual counter with no bound, which a level load can wrap around a transition (`AssetManager.cpp:788-838`). The streamer's 10 MiB block cache holds only the unaligned ends of reads (`IO/Streamer/BlockCache.cpp:275-330`).
- **Reload** reads the catalog's path through `AZ::IO::IStreamer` into a fresh `AssetData` (`AzFramework/Asset/AssetCatalog.cpp:695-715`; `AssetManager.cpp:1019-1118`; `AssetDataStream.cpp:113-177`).
- **References.** `Asset<T>::Release` keeps the id, and `QueueLoad` on the same handle loads it again (`AssetCommon.h:1104-1160`), the nearest thing here to a stub; a weak reference returns null data once the count is 0 (`AssetInternal/WeakAsset.h:182-190`).
- **Async** by default; `BlockUntilLoadComplete` waits (`AssetManager.cpp:840-860`); `AssetContainer` signals once a root and its dependencies are ready (`AssetContainer.h:25-30`).
- **Budget.** None on CPU asset data. Atom's streaming image pool has a GPU byte budget and evicts mips, most evictable first, then least recently used (`Gems/Atom/RPI/Code/Source/RPI.Public/Image/ImageSystem.cpp:40-103`, `StreamingImageController.cpp:366-387`).

## 7. Side by side

| Engine | In use | Unloaded when | What is left | Warm copy after unload | RAM budget |
|---|---|---|---|---|---|
| Flax | strong references counted | 10 s after the count reaches 0, checked every 0.5 s | nothing; references null | the 10 s wait itself; package chunks 10 s | none |
| Godot | `Ref<>` count | at once, count 0 | nothing; `WeakRef` null | none; a scene change loads the new scene before freeing the old | none |
| Unreal | GC reachability, plus streamable handles and primary assets | next GC (61.1 s, or right after a level streams out) | soft pointer's path; weak pointer null | none found | none found |
| Unity | Addressables count per asset and per bundle; reachability for `UnloadUnusedAssets` | bundle at count 0; assets at the next unused-asset sweep (automatic on a Single scene load) | "fake null" wrappers | none in RAM; disk cache of downloaded bundles | none found |
| Bevy | strong `Handle` count | at once, next `track_assets` | `AssetId` returns `None`; with `RENDER_WORLD` only, a metadata stub while loaded | none | none |
| O3DE | `Asset<T>` use count | at once, on the thread that drops the last reference | `Asset<T>` keeps the id and can `QueueLoad` again | none; manual `SuspendAssetRelease` | none |

A reference survives an unload only where something keeps the asset's id: O3DE's handle, Unreal's soft pointer, Bevy's metadata stub.

---

## 8. luna today

### 8.1 How an asset loads and what it holds

`luna.assets` keeps one entity per loaded id in `Database::loaded` (`crates/luna-scene/src/database.rs:28-29`), and nothing takes it out: an asset stays in the Registry for the session. `load_asset` (`database.rs:389`) returns that entity, else reads one of three places:

- **A mounted pack.** A packaged build reads the whole `.lpk` into memory (`crates/luna/src/project.rs:169`) and `Database::mounts` keeps it for the session (`database.rs:41`; in the browser, the fetched bytes). A load copies the entry out (`database.rs:157-159`, `e.data.to_vec()`) and spawns it with `load_remapped`, a second copy. So in a packaged build every loaded asset's bytes are in RAM twice: in the pack and in the Registry.
- **The import cache.** For a source, `import::plan` reads the source file, hashes all of it into the cache key (`crates/luna-scene/src/import.rs:654`), and only then reads `.luna-cache/imports/<id>.scene` (`crates/luna-scene/src/cache.rs:17-24`) and loads it into the asset entity with `load_into`.
- **The importer**, when the key misses: the PNG decoder, the LVGM check, and so on.

What each kind holds (the payload is blobs on the asset entity, or on its parts for a glTF):

| Kind | Payload blob | Decoded by | Also held outside the Registry |
|---|---|---|---|
| Mesh | `luna-renderer::mesh`, LVGM bytes | importer (built at import or cook) | GPU pool ranges |
| Texture | `luna-renderer::pixels`, RGBA8 texels | importer (PNG/JPEG decode at import) | GPU texture while drawn (ADR 0027); a UI copy of the texels in `luna-ui::pixels` when rich text shows the image (`crates/luna-ui/src/widgets/rich_text_assets.rs:117-128`, marked a shortcut) |
| Font | `luna-ui::font_data`, the font file | at use, by the text stack | a second copy of the file in the `FontDb`, never freed (`crates/luna-ui/src/text.rs:796-811`, marked a shortcut) |
| Video | `luna-video::ogg`, the Ogg file | at use, per player | decoded RGBA frames per player (`crates/luna-video/src/module.rs`) |
| Physics shape | `luna-physics-module::shape` | at import | the shape in the physics side world |
| Scene, prefab, data asset | rows and `luna-scene::asset_refs` records | at load | none |

### 8.2 Who holds an asset entity

Asset entities are reached by plain `Entity` fields, which are POD and carry no count: `MeshInstance.mesh` and `.material`, `Material.base_color_tex` and the other texture fields, `MaterialSlots.materials`, `DynamicMesh.material`, `UiFont.base` and the UI's `font`, `default_font`, `texture` and `stream` fields, the physics `shape` fields, `PrefabInstance.prefab`. Scripts hold entity ids as numbers, and `luna.assets.v1` `load` hands them out. The renderer keys its pool ranges and texture entries by the entity; the UI keys its font map by it. `asset_refs` records name assets by id inside saved trees. Every Registry snapshot (save, rollback, replay) carries every live entity's blobs, asset payloads included (`docs/design/ecs.md`, Snapshots): the demo's snapshot is 15.8 MB, 6.3 MB of it asset blobs (§9).

### 8.3 What unloading can do today

- **A scene** loaded with `scene.load` is a live tree; despawning its root frees its rows and nothing of the assets it used.
- **An asset** can be despawned by hand. The database then forgets it (`loaded_entity` checks the `AssetId`, `database.rs:123-126`), and the next `load` reads it again into a **new** entity, so every field that pointed at the old one is stale for good (the generation check makes it fail safe). The renderer frees what it held through the change logs. The watch system imports a changed source again even when its asset was despawned (`import.rs:750-756`).
- **Dropping only the payload blob works already for meshes and textures.** `sync_meshes` frees a mesh's pool ranges when its blob changes or goes and uploads nothing for a `Mesh` without one (`crates/luna-renderer/src/gpu.rs:4426-4437`); a texture without texels is not uploaded and its materials draw their factors (`docs/design/resources.md` §4). `load_into` writes an import into the same entities (`docs/design/assets.md` §7, "As built (A7)", Running), which is how reimport and hot reload keep references.

---

## 9. Measurements

This host: Intel Core i5-14490F (16 threads; its Intel Arc B580 is not used, the renderer is the null backend), release build, page cache warm, medians of 7 loads in each of three runs. A throwaway test in `examples/fps-and-replay/tests/` (not kept) started the demo project from a copy, added a 2048 × 2048 PNG (12,271,854 bytes, synthetic) and the demo's 196,608-triangle cube sphere as an LVGM file (5,604,536 bytes), and loaded each one repeatedly in a fresh App, despawning it between loads.

**RAM held by the demo's assets** (native start, before any frame draws more):

| Asset | Blobs |
|---|---|
| `sphere.lvgm` | 5,604,536 (mesh) |
| `checker.png` 256 × 256 | 262,144 (texels) + 262,144 (the UI's copy) |
| `fonts/Inter_Regular.woff2` | 111,268 (+ the same again in the `FontDb`, not measured) |
| `video/clip.ogv` | 56,057 (+ decoded frames, not measured) |
| `cube.lvgm` | 21,032 |
| **All asset blobs** | **6,317,181** of 15,433,055 blob bytes in the Registry; the rest is mostly two 1024 × 1024 UI atlas pages (8.4 MB) and UI draw data |

**Load time of one asset** (texel or mesh bytes in brackets):

| Path | Texture 2048 × 2048 (16,777,216) | Mesh (5,604,536) |
|---|---|---|
| Importer from source (`asset.import` with `force`) | 92 ms | 11.6 – 12.4 ms |
| Import cache hit (`.luna-cache`) | 30 – 34 ms | 8.5 – 9.9 ms |
| Mounted pack, already in RAM | 6.2 ms (1.8 ms fastest) | 0.7 – 1.1 ms |
| RAM copy of the blobs onto a new entity | 0.52 ms | 0.23 ms |
| RAM copy of the binary scene, `load_remapped` | 0.54 – 0.57 ms | 0.23 ms |

The pack holding these two and the demo's assets was 28,305,628 bytes: `fs::read` 4.1 ms with the page cache warm, `Pack::read` 18 ms (cold-disk reads were not measured). How the cache hit's time splits between reading and hashing the source and reading the entry was not measured. The pack path pays two copies of the entry into freshly allocated memory; the RAM copy reuses freed memory, which flatters it. A GPU upload comes on top of every path: a frame that uploads three returning 1024 × 1024 textures took 16 to 19 ms on the build machine (`docs/design/resources.md` §8).

---

## 10. Recommendation for the design ticket

1. **"In use" is a hold, not a count of fields.** The engines above count handles or trace reachability; luna's references are POD entity fields with no hook on write (ADR 0012, 0021), and counting them would mean reading every entity field of every changed row. Holds are coarse, like Unreal's primary assets and Addressables' handles: (a) a scene loaded with `scene.load` holds the closure of assets its file references, the set `cook` already follows through `asset_refs` (`crates/luna-scene/src/cook.rs:255`), until its root is despawned; (b) a script or module takes an explicit hold through `luna.assets.v1` to preload; (c) a held asset holds what it references (O3DE's containers). Code that points a field at an asset it does not hold gets the asset unloaded under it, which with (2) means a mesh not drawn or a texture showing factors, not a crash.
2. **Unload drops the payload, keeps the entities.** Keep the asset's tree with its rows (`AssetId`, `Asset`, `Name`, the small components), drop its payload blobs, and mark `Asset.state` unloaded (`asset.list` already says `unloaded`). Every `Entity` field, script id and VRAM entry keeps pointing at the same entity, the change logs tell the renderer to free the mesh's ranges and the texture, and a reload is `load_into` into the same entities, the path reimport already uses. Despawning instead, as Flax, Godot, Bevy and O3DE delete the object, would leave every field stale; luna has no id-keeping handle to repoint them (O3DE's `Asset<T>` and Unreal's soft pointer do).
3. **No RAM warm cache now; delay first.** Like Flax, an asset whose last hold goes stays whole for an idle time, and a RAM budget unloads the least recently released first; a scene switch that takes the next scene's holds before releasing the last (Godot's order) reloads nothing it shares. The policy can be a `luna_resource::ResourceCache<asset id, ()>` (`docs/design/resources.md` §2: pins, LRU, idle time, a byte budget) owned by `luna.assets`, with `ram_budget_mb` and `idle_ms` on `AssetSettings`; `luna.resources.v1` stays VRAM accounting.
4. **The pack is the warm tier.** A packaged build already holds the whole pack in RAM, and reloading from it took 6 ms for a 16 MiB texture and under 1.1 ms for the mesh, against 0.5 and 0.23 ms from a RAM copy that would cost the bytes a third time. Make the load read the entry without the extra `to_vec`, and decide the pack's own residency: natively a memory-mapped pack lets the OS page cache be the bounded warm copy; the browser keeps the fetched bytes. In development a reload reads `.luna-cache` (30 ms, 9 ms); the index already keeps each source's hash, size and time (`docs/design/assets.md` §7.4), so an asset whose files did not change need not be read and hashed again to find its entry. A RAM cache of unloaded payloads comes back only with a measured case: a compressed pack (format 1 reserves the flag) or a decode at load.
5. **References, logs, snapshots and hot reload.** With stubs, entity references stay valid by construction; a blob removed is a logged change like a reimport. Two things need a decision: a Registry snapshot carries asset payloads today (6.3 MB of the demo's 15.8 MB), so either a stub's missing payload is part of the state it restores, or asset payloads leave snapshots and come back by id; and the watch system must not load a changed asset back while it is unloaded, only mark it so its next reload reads the new file.
6. **Reload in the frame, bounded.** Native loads finish inside the call (`docs/design/assets.md` §7.5). One returning asset from a resident pack fits a frame; a level's worth does not. A hold taken between levels reloads at once; a reload a frame asks for is bounded in bytes per frame, as returning textures are (16 MiB), with the existing placeholders meanwhile (a mesh not drawn, a texture's material factors). Loading on a worker thread needs a load that writes the Registry only when it lands, which is later work.
7. **Cheap wins on the way:** the `FontDb`'s second copy of every font, the UI's copy of a texture's texels, and the pack's extra copy on load.
