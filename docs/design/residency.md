# Asset residency: unloading, the warm tier and reloading

Resolves the design ticket #394 of map #389 (requirement R15.1, the RAM half). Evidence: [asset residency research](../research/asset-residency.md) (#393). Builds on ADR 0012 (the entity is the one handle), ADR 0021 (assets are entities), ADR 0025 (imports are regenerable caches), ADR 0027 and [`resources.md`](resources.md) (the VRAM cache), [`assets.md`](assets.md) §5, §7 and §9 (references, the import pipeline, packs) and paradigm §3.4 (module settings are Registry data). Decision record: ADR 0041.

Today an asset, once loaded, stays in the Registry for the session, and a packaged build holds it twice (the pack and the Registry). This document says when a loaded asset may let its bytes go, what is left of it, what brings it back and what that costs.

## 0. The design in ten points

1. **An unloaded asset is a stub.** Its entities stay: `AssetId`, `Asset`, `Name`, its rows and the blobs code wrote on it. The blobs its import put there (the payload) are dropped and `Asset.state` is `UNLOADED`. Every entity field, script id and VRAM entry that named it still names the same entity, and a reload writes the payload back into those entities with `load_into`, as a reimport does (§2).
2. **Only imports are unloaded.** Meshes, textures, fonts, video and glTF trees hold their bytes in payload blobs. Entity files (scenes, prefabs, materials, input maps, themes) hold rows, which a stub would keep anyway, and some act by being present (an input map is read by the platform module whether or not anything names it). They stay loaded, and they pass use on to the imports they name (§3).
3. **In use is reachability.** On the sweep interval a mark starts from every live entity outside an asset tree, follows entity fields (`ScalarKind::Entity`, as `asset_ref::remap` reads them) and the blobs their owners declare as entity lists into asset trees, and from a reached asset through its own fields to the assets it names. Whatever is reached is in use. A hold is an entity like any other: `luna-scene::Preload { asset }`; despawning it lets go. There is no count and no hold API (§3).
4. **The warm tier is a delay.** An import that leaves use stays resident (warm) for `idle_ms`, then becomes a stub. While resident imports exceed `ram_budget_mb`, the warm one unused longest goes first. An import in use is never unloaded; the budget is then exceeded and `asset.stats` says so. One that comes back while warm costs nothing (§4).
5. **Residency is Registry data.** `luna-scene::AssetResidency { bytes, last_used_ms, in_use }` on each import's root and `Asset.state`; the policy is `AssetSettings` on the `luna.assets` singleton. A plain system over those rows runs it, not a `ResourceCache` (§4.3).
6. **Below the warm tier, a reload reads the pack or the import cache.** A packaged native build memory-maps its pack, the browser keeps the fetched pack, and a reload copies an entry once into the Registry. In development a reload reads `.luna-cache` and skips reading and hashing a source whose files did not change. No RAM copy of unloaded payloads is kept (§5).
7. **Loads are synchronous; a field write is caught up within a byte bound.** `load`, `load_path`, `scene.load`, `instantiate` and every load that spawns a tree reload the stubs they reach before they return. A stub the mark finds in use because code pointed a field at it is reloaded by the residency system, at most `reload_mb` a frame, with the consumers' placeholders until then (§5.2).
8. **Consumers treat an unload as a payload blob removed** and a reload as one written. The renderer, the UI, video and physics are checked against that; the UI's and the physics module's gaps are fixed, and the UI's copy of a texture's texels is removed (§6).
9. **Snapshots carry what is resident.** A stub restores as a stub, a resident asset with its payload. Change logs see unloads and reloads as blob removals and writes. Hot reload of a stub does nothing until it reloads, and the reload reads the changed file (§7).
10. **Agents and scripts see it all as data.** `asset.stats` reports resident bytes per payload blob, warm and unloaded counts, unloads, reloads and warm hits; `asset.list` reports each asset's state; policy changes are ordinary writes (§8).

## 1. Concepts

| Concept | Meaning | Where |
|---|---|---|
| Asset | An entity tree loaded from a file or an import, shared by id (ADR 0021) | `AssetId`, `Asset` |
| Payload | The blobs an import's output put on the asset's tree: texels, a mesh, a font file, an Ogg file, a physics shape | `luna-scene::payload` lists their names |
| Resident | The payload is in the Registry | `Asset.state = READY` |
| In use | Reached by the last mark | `AssetResidency.in_use` |
| Warm asset | Resident and not in use: kept for `idle_ms` or until the budget needs its bytes | derived: `READY` and not `in_use` |
| Stub | An asset whose payload was dropped; its entities stay | `Asset.state = UNLOADED` |
| Hold | A live entity whose entity field names an asset; `Preload` is the one made for that alone | `luna-scene::Preload` |
| Mark | The pass that finds the assets in use | system `luna.assets.residency` |
| Sweep | The mark, then reloads of stubs in use, then unloads | same system |

## 2. States

| State | Entities | Payload | `Asset.state` | `asset.list` |
|---|---|---|---|---|
| Not loaded | none | in the pack or the project's files | — | `not_loaded` |
| In use | live | in the Registry | `READY` | `ready` |
| Warm | live | in the Registry | `READY` | `warm` |
| Unloaded | live (stub) | in the pack or `.luna-cache` | `UNLOADED` | `unloaded` |
| Failed | live | whatever the importer wrote | `FAILED` | `failed` |

`asset.list` said `unloaded` for an id with no entity; that is `not_loaded` now (no compatibility kept). A failed import is never unloaded: there is nothing to read back.

**What a stub keeps.** Every entity of the tree with all its components, and every blob that is not payload. **Payload** is exactly what the import's output (the binary scene `load_into` copies in) put on the tree, by blob name: luna.assets writes the names into blob `luna-scene::payload` on the root at every load and reload, and an unload removes those blobs from every entity of the tree. So data code wrote on an asset after it loaded survives an unload and a reload: a font's `fallbacks` and `scripts`, a texture's `UiTexture`. `load_into` already keeps components and blobs the new tree lacks (A7's shortcut), which is what makes that hold.

**Bytes.** `AssetResidency.bytes` is the payload's size, set at every load; it stays on a stub, so a reload can be planned against `reload_mb` before it reads anything.

**What leaves with the payload.** Everything a consumer derived from it: GPU pool ranges and textures, the `FontDb` face, the parsed video stream, the physics module's cached shape (§6).

## 3. In use: the mark

### 3.1 Roots and what the mark follows

- **Roots** are every live entity that is not in an asset tree, Prefab- and Disabled-tagged ones included: scene entities, instances, UI nodes, singletons (whose settings name assets, `UiSettings.default_font`), the UI's and renderer's published entities (`UiDrawTarget`), `Preload` entities. An instance's copy is a root: `instantiate` drops `AssetId` from it.
- **An asset tree** is an entity with `AssetId` and its descendants. Entity files are trees too: they are never unloaded, but use flows through them.
- **Edges** are the entity fields of every component except `luna-ecs::Hierarchy` (the tree's own links), each array element a slot, and the records of **declared entity blobs** (§3.3). A slot is followed when it names an entity of an asset tree; it then marks that tree's asset.
- **Asset to asset.** Slots on entities of an asset tree are kept as edges from that asset, and only a reached asset's edges are followed: a material file names its textures, a prefab its meshes and materials, a glTF's material parts its texture parts or another image asset. `PrefabInstance.prefab` is a field like any other, so an instance holds its prefab and everything the prefab names, including what the instance overrode. That errs on the side of keeping.

### 3.2 Why reachability

The fields are POD and have no hook on write (ADR 0012), so counting them would mean reading every changed row's old and new values; Unity's `UnloadUnusedAssets` and Unreal's collector answer the same question by a walk. The research's alternative, a scene's list of assets held while it is loaded (`cook`'s closure), needs a scene list the Registry does not have and still misses every field a script writes at run time. A walk on an interval sees every field, whoever wrote it, and needs no API.

### 3.3 What a field does not say, and how it is said

Entity fields are not the only references. The mark sees these as well:

- **Entity lists in blobs.** A module declares a blob of fixed-size records with an entity at a fixed offset: `luna_scene::entity_blob(registry, name, stride, offset)`, a contract function that works in any load order (the declarations live in a `ModuleCache` keyed by the Registry). The UI declares `luna-ui::fallbacks` (8, 0), `luna-ui::font_pages` (8, 0), `luna-ui::frames` (8, 0), `luna-ui::theme_items` and `luna-ui::theme_overrides` (28, 12). In a theme record the value is an entity only for fonts, icons and style boxes; a colour or a number read as entity bits names no live asset (the generation check fails) or, at worst, keeps one resident.
- **Blobs that mean "used everywhere".** `luna_scene::holding_blob(registry, name)`: an asset whose tree holds the blob is in use. The UI declares `luna-ui::scripts`: a script-fallback font is used by any text of that script, and nothing names it.
- **Rich text paths.** A label names images and fonts by path inside its text. The label writes the assets its last parse found into its own blob `luna-ui::rich_assets` (8-byte entity bits), declared as an entity blob, so they are held while the label shows them.
- **A script's variable or a module's Rust state** is not seen. An id kept that way may become a stub after the idle time; reading its payload then finds none, pointing a field at it brings it back at the next sweep, and `load` brings it back at once. A script that needs an asset kept spawns `Preload`.
- **Blobs of variable-size records** (a text edit's gutter icons, `luna-ui::line_gutters`) cannot be declared with a stride and are not followed; the owner holds such an icon with an entity field. Recorded in §11.

### 3.4 Cost

One pass over the rows of every table holding a component with entity fields, plus the asset trees: per row one lookup of whether it is in an asset tree, per non-empty slot one lookup of the asset it names; then the asset edges, and every entity holding a declared blob.

Measured with a throwaway test (not kept) of exactly that walk over `luna-ecs` queries, release, Intel Core i5-14490F: 1,000 assets (500 meshes, 300 textures, 200 materials naming two textures each, 50 asset trees of 10 Prefab-tagged parts), `MeshInstance` rows with two entity fields, single-field `UiImage` rows, and rows without entity fields (not read):

| Rows read (slots) | Live entities | Median |
|---|---|---|
| 12,700 (about 25,000) | 23,550 | 0.31 ms |
| 120,700 (about 240,000) | 221,550 | 1.8 ms |
| 1,020,700 (about 2,040,000) | 1,021,550 | 15.7 ms |

About 15 ns a row on one thread. Residency is on by default and luna's scenes reach a million rows, where one thread would spend a whole frame once a second, so the mark walks chunks in parallel from the start (`par_for_each_chunk_raw`: rows are independent; each worker sets bits in its own set of reached assets, and the sets are merged before the asset edges are followed). §10 gates it at 100,000 and at 1,000,000 rows. Marking a share of the tables per frame waits for a scene the parallel walk does not fit. ADR 0027 rejected walking the Registry every frame; this walk runs on the interval, and `sweep_ms = 0` turns it and all unloading off.

## 4. Unloading: idle time and the budget

### 4.1 Data

| Item | Kind | Owner |
|---|---|---|
| `luna-scene::Asset.state` | gains `UNLOADED = 3` | `luna.assets` |
| `luna-scene::AssetResidency { bytes: u64, last_used_ms: u64, in_use: bool }` | component on each import's root | `luna.assets` |
| `luna-scene::payload` | blob on each import's root: the payload's blob names, one a line | `luna.assets` |
| `luna-scene::Preload { asset: Option<Entity> }` | component: a hold | `luna.assets` |
| `luna-scene::AssetSettings` | gains `ram_budget_mb`, `idle_ms #[unit(ms)]`, `sweep_ms #[unit(ms)]`, `reload_mb` | `luna.assets` singleton |

Defaults, which the R4 measurement keeps (§10, §13): `ram_budget_mb` 1024 natively and 256 in the browser (0 for no budget), `idle_ms` 10,000 (Flax's 10 s and the VRAM cache's idle time; 0 for no idle unloading), `sweep_ms` 1000 (0 turns residency off), `reload_mb` 16 (the renderer's `RELOAD_BYTES`). A project sets them in `[singleton luna.assets]`, with `[when web]` for the browser.

Time is `luna_resource::now_ms(registry)`, the one clock of the Registry's caches, so tests move it with `advance_clock` and the VRAM cache and the assets age alike. `luna-scene` depends on `luna-resource` with `contract` only.

### 4.2 The sweep

The exclusive system `luna.assets.residency` (`Last`, after `luna.assets.watch`) runs a sweep when `sweep_ms` has passed since the last one, and at once when a load pushed resident bytes over the budget. Otherwise it reads the settings and the clock and returns, the cost of a settled frame. A sweep:

1. **Marks** (§3).
2. **Stamps.** Each import reached gets `in_use = true` and `last_used_ms = now`; one that was warm counts a warm hit. Each import not reached gets `in_use = false` and keeps its stamp, so its idle time runs from the last sweep that found it in use. A load stamps the asset too, so one loaded and not named yet is warm for `idle_ms` from its load.
3. **Reloads** the stubs found in use (§5.2).
4. **Unloads by idle time:** every warm import with `now − last_used_ms ≥ idle_ms`.
5. **Unloads by budget:** while the resident imports' bytes exceed the budget, the warm one with the smallest `last_used_ms`, ties to the lower entity. When only imports in use are left, `over_budget` is set until a sweep finds the bytes under budget again.

Unloading is: remove the payload blobs from every entity of the tree (each removal logged), set `Asset.state = UNLOADED`. Marking and unloading run in one system, so nothing is unloaded on a stale mark.

### 4.3 Registry rows, not a `ResourceCache`

`luna_resource::ResourceCache` has the same policy (LRU, idle time, a byte budget) and was the research's suggestion. It is not used here:

- **State.** The cache keeps its entries in Rust, outside snapshots. Whether an asset is a stub is visible in the Registry (its blobs are there or not), so the residency state has to be Registry data, or a restored snapshot and the cache disagree.
- **Use.** The cache's "in use" is pins that a consumer acquires and releases. Here use is a set the mark recomputes on every sweep; feeding it to the cache would acquire and release every asset on every sweep.
- **Size.** Imports number in hundreds to thousands; sorting the warm ones by stamp in a sweep is cheap. The policy is fifty lines over rows, and agents read and write it with `luna.registry` like any data.

The VRAM cache keeps its role: it bounds what consumers derived on the GPU. An unload frees those derived forms through the change logs, so the two budgets compose: RAM bounds the payloads, VRAM the GPU copies of the payloads in use.

## 5. Reloading

### 5.1 What a reload reads

| Build | Reads | Measured for a 2048 × 2048 texture / 196,608-triangle mesh: research §9, then R3 (§13) |
|---|---|---|
| Packaged native | the memory-mapped pack, entry copied once into the Registry | research: a load 6.2 ms / 0.7–1.1 ms with two copies (resident pack). R3: a reload 1.0–1.2 ms / 0.50–0.69 ms, a first load 0.52 / 0.25 ms (before R3 4.9–7.6 / 2.1–2.2 ms and 10.1–10.4 / 1.7 ms) |
| Browser | the fetched pack in memory, copied once | as above, not measured in the browser |
| Development | `.luna-cache/imports/<id>.scene`, without reading or hashing the source when its files did not change | research: a load 30–34 ms / 8.5–9.9 ms including the source's read and hash. R3: a reload 2.4 ms / 1.0–1.1 ms (before R3 22–26 / 10–13 ms) |
| Development, files changed | the importer, as a reimport | 92 ms / 12 ms |

- **The pack is mapped.** `Project::open` of a `.lpk` maps it with `memmap2` (in `Cargo.lock` already) instead of `fs::read` and `Arc::from`, which held it whole and copied it once more. `Pack` keeps its bytes behind one shared handle (an `Arc` of a map or of fetched bytes), so the OS page cache is the warm tier below the Registry and is bounded by the OS. The pack must not be rewritten while the game runs. The browser keeps the fetched bytes: there is no page cache to fall back on.
- **One copy.** A load from a pack today copies the entry (`Database::mounted`, `e.data.to_vec()`), spawns it (a copy) and, through `load_into`, copies every row and blob again onto the target. A reload reads the entry where it is (a clone of the pack's handle, outside the database's lock), spawns the scene once, and `load_into` **moves** each blob onto the target with a new `Registry::take_blob` instead of `to_vec` and `set_blob`. Each payload byte is then copied once, from the pack into the Registry.
- **Development without rehashing.** The database keeps, per loaded import, its files with their size and time and the plain cache key it was loaded under (`Watched`). A reload whose files all have the size and time they had reads the cache entry under that key and applies the part sections; it reads and hashes no source and resolves no settings. A file that changed sends the reload through the full import, which finds the new key. After a snapshot restored into a new session the database has no such record, and the first reload takes the full path.
- **No RAM copy of unloaded payloads.** The pack, mapped or fetched, already is one, at 6 ms for 16 MiB against 0.5 ms for a copy that would hold the bytes a third time. A RAM tier comes back with a measured case: a compressed pack (format 1 reserves the flag) or a decode at load.

### 5.2 When a reload happens

- **Loads reload synchronously, as loads are today.** `load_asset` and `load_path`, and so `luna.assets.v1` `load` and `load_path`, reload a stub they find before returning it. Every load that spawns a tree (`scene.load`, an entity file, `instantiate`, `load_into`) walks the new tree's slots and declared blobs once, after its references resolve, and reloads the stubs they name. So a scene or prefab is whole when its call returns, and simulation never sees a stub through a tree it spawned: a physics shape named by a spawned body is loaded in the same call on every run.
- **A field written later is caught up.** A stub that the mark finds in use because code pointed a field at it without a load is reloaded by the residency system in that sweep and the frames after it, at most `reload_mb` MiB of `AssetResidency.bytes` a frame: the first one always goes, so one larger than the bound still returns; the others wait, lowest entity first, and `reloads_deferred` counts them. Until its payload is back, each consumer shows what it shows for a missing blob (§6): a mesh not drawn, a surface with its material's factors, a transparent UI image, the built-in font face. When this happens is wall-clock time, so simulation must load what it uses (it does, through spawned trees and `load`).
- **`find` never loads.** `luna.assets.v1` `find` and `find_path` (chunk threads) return the stub; `Asset.state` says what it is.
- **Not on a worker thread.** A load that streams in the background needs a load that writes the Registry only when it lands; that is later work (§11).

### 5.3 Unload and reload in the change logs

An unload is a `Removed` entry per payload blob and a `Written` `Asset`; a reload is `Inserted` blobs, written rows and a `Written` `Asset`, as a reimport. Consumers that follow those logs need nothing else, and a log that dropped entries makes them resync, as always.

## 6. Consumers

| Consumer | On unload | On reload | Work |
|---|---|---|---|
| Renderer meshes (`sync_meshes`) | frees the mesh's pool ranges, looks at every instance again (its shortcut) | uploads the mesh; waiting instances draw | none; tests |
| Renderer textures (`sync_textures`) | frees the GPU texture and its index; materials draw their factors | uploaded by the first frame that draws it | none; tests |
| UI images (rich text) | — | — | `mirror` stops copying texels: the asset's `UiTexture` has no `luna-ui::pixels`, so the UI draws the `Texture`'s (`resources.md` §5), which removes the second copy and the A7 shortcut it needed; an image whose texture has no texels draws the UI's transparent placeholder (a test pins it) |
| Rich text lookups | — | the label parses again (it follows `Asset`) | a stub is found, not reported missing; the label holds what it found (§3.3) |
| Fonts (`sync_fonts`) | the font falls back to the built-in face; the `FontDb` face stays (it cannot unload) | the face loads again | `FontDb::unload(id)` drops a face's data and keeps its id, called when a font's data goes or changes |
| Video (`luna-video`) | `parse` drops the stream's parsed `Media` | parses again | test that a player started on a stub plays once it reloads |
| Physics shapes | the cached shape goes (`edited_shapes`) | bodies made from it reshape | a body naming a shape without its blob gets no body and nothing makes it later (`edited_shapes` follows only shapes bodies were made from): such bodies wait and are made when the blob arrives |
| VRAM cache | entries of a freed texture leave with it | — | none |

**One copy of each asset's bytes.** The UI's texel copy goes (above). The others:

- **The `FontDb`.** For WOFF and WOFF2 (the demo's Inter is WOFF2) the `FontDb` holds the decompressed font, a derived form like a GPU texture, not a second copy of the blob; it now lives only while the asset is resident. For TTF and OTF it holds the same bytes as the blob, because a Registry blob is a `Box<[u8]>` and the `FontDb` keeps an `Arc`. Sharing them needs blobs that can be shared (`Arc<[u8]>` storage in `luna-ecs`, or a way to lend one), which every `set_blob` caller would feel. Not cheap; a later ticket (§11).
- **Video.** A parsed stream keeps every demuxed packet (`VideoTrack.packets: Vec<Vec<u8>>`), about the file's size again, while the asset is resident. Keeping packet ranges into the blob instead is a change to the demuxer, since a packet may span Ogg pages. A later ticket (§11).
- **The pack.** Natively, mapped pages are the page cache's, not the process's. In the browser the fetched pack is a copy of every asset by design: it is the tier reloads read.

## 7. References, logs, snapshots, hot reload, determinism

- **References.** A stub is a live entity, so no field, id or key goes stale. `save` writes references to a stub as to any asset (its `AssetId` is there), so a scene saved while its assets are stubs is the same file.
- **Snapshots** carry what is resident (decision of this design; moving payloads out of snapshots is §11): `Asset.state`, `AssetResidency` and the payload blobs are Registry data, so a restore gives back stubs as stubs and resident assets with their payloads, and every consumer resyncs from the dropped logs. `last_used_ms` comes from the clock of the session that saved it; restored into another process it reads as just used or long idle, and the next sweep corrects `in_use`. The text writer leaves `AssetResidency` and `luna-scene::payload` out, as it does `Asset`, and `unmark_copy` drops `AssetResidency` from copies.
- **Hot reload.** The watch system skips stubs: it does not import a changed source of an unloaded asset, so a change makes nothing resident. The next reload compares the files' size and time with those it loaded under, finds the change and imports through the full path. A resident asset, warm or in use, is reimported as today.
- **Despawning an asset by hand** is unchanged: the database forgets it and the next load makes a new entity.
- **Determinism.** Unloading and the reloads a field write causes run on the wall clock. Simulation reads only payloads of assets in use, which are never unloaded, and the trees it spawns reload their stubs in the same call, so it does not depend on residency. A script that reads a payload through an id it kept in a variable is the exception; such a script uses `Preload` or `load`. A snapshot's hash does cover residency (payload blobs, `Asset.state`, `AssetResidency`), so runs that compare hashes with each other turn residency off with `sweep_ms = 0`.

## 8. API and capabilities

- **Policy** is `AssetSettings` on the `luna.assets` singleton, written like every module setting: `luna.registry.set` in `script.eval`, a `[singleton luna.assets]` section of the project, any Registry write. A changed policy is obeyed by the next sweep.
- **Holds** are `Preload` entities: `luna.registry.spawn({ "luna-scene::Preload": { asset } })` after `load`, despawned to let go.
- **`luna.assets.v1`** keeps its entries; `load` and `load_path` reload a stub (§5.2). No new table: residency has no verbs beyond loading, holding and settings.
- **Contract functions** for module authors: `luna_scene::entity_blob` and `luna_scene::holding_blob` (§3.3).
- **Capability `asset.stats`** (read-only), beside `resource.stats`: the policy; `resident_bytes` and `resident` (imports), `in_use`, `warm` and `warm_bytes`, `unloaded` (stubs), `over_budget`; `by_blob`, resident bytes per payload blob name (`luna-renderer::pixels`, `luna-renderer::mesh`, `luna-ui::font_data`, `luna-video::ogg`, …), which is what each kind of asset holds; counters since the module loaded: `unloads`, `unloads_idle`, `unloads_budget`, `reloads`, `reload_bytes`, `reloads_deferred`, `warm_hits`; and the last mark's `mark_ms` and `mark_rows`. Counters are in the database, not the Registry: they are statistics, not state.
- **`asset.list`** gives each asset `state` (`ready`, `warm`, `unloaded`, `failed`, `not_loaded`) and, for an import with an entity, `bytes`.
- **C** gets nothing new: capabilities are invoked as today and `AssetSettings` is a component.
- **Docs** in `crates/luna-scene/docs/assets/`: the operation of bounding loaded assets (`residency.md`), `AssetSettings`'s fields, `Preload`, `AssetResidency`, `asset.stats`.

## 9. Native and browser

| | Native, packaged | Native, development | Browser |
|---|---|---|---|
| Below the warm tier | the mapped pack (OS page cache) | `.luna-cache` | the fetched pack |
| Unload frees | payload to the allocator, which returns large blocks to the OS | the same | payload to the allocator; wasm memory never shrinks, so the budget bounds how high it grows |
| Default budget | 1024 MiB | 1024 MiB | 256 MiB |
| Hot reload | none | the watch system, skipping stubs | none |

## 10. Measurements and gates

Measured by R4 in `examples/fps-and-replay/tests/residency.rs`, release, Intel Core i5-14490F, page cache warm, while no build ran: each figure is the median of a run's samples, given as the median and range over 16 runs, on all 16 threads and pinned to four (`taskset -c 2-5`). Each gate is twice its median, rounded up, and asserted in release builds.

- **The mark** (§3.4) over 1,000 assets made by hand as importers make them (500 meshes, 300 textures, 200 materials naming two textures each), `MeshInstance` rows naming a mesh and a material and `UiTextureRect` rows naming a texture; the median of 15 sweeps' `mark_ms`:

  | Rows | 16 threads | 4 threads | Gate (16 threads) | Designed |
  |---|---|---|---|---|
  | 100,000 two-field and 20,000 one-field | 0.38 ms (0.26–0.64) | 0.65 ms (0.62–0.68) | 0.8 ms | 4 ms |
  | 1,000,000 two-field and 20,000 one-field | 1.40 ms (1.36–1.46) | 4.99 ms (4.92–5.15) | 3 ms | 6 ms |

  One thread took 1.8 ms and 15.7 ms (§3.4). Both medians are far below the designed gates, so the gates came down to twice the medians. At 120,000 rows on 16 threads the medians of separate runs spread over a factor of two: waking 16 workers for half a millisecond of work is what varies.
- **The scene switch.** Scenes A and B share a 2048 × 2048 texture (16,777,216 texel bytes) and the 196,608-triangle sphere (5,604,536 bytes) and each has a material file of its own, which, as an entity file, stays loaded; a project packaged for Linux, opened from its mapped pack, null renderer. A frame with a sweep runs between each despawn and the next `scene.load`, so the sweep sees the shared assets unused.
  - **Within `idle_ms`:** A, B, A. The way to B counts `warm_hits` 2, the way back 2 more, and the whole trip `reloads` 0, `reload_bytes` 0 and `unloads` 0 (`returning_to_a_scene_within_the_idle_time_reads_nothing`, a count that holds on every machine). `asset.stats` in A: `resident` 2, `in_use` 2, `resident_bytes` 22,381,752, `by_blob` `luna-renderer::pixels` 16,777,216 and `luna-renderer::mesh` 5,604,536; between the scenes: `in_use` 0, `warm` 2, `warm_bytes` 22,381,752; back in A: `in_use` 2, `warm_hits` 4.
  - **After `idle_ms`:** the clock moved 11 s between the scenes, so the sweep makes both shared assets stubs (`unloaded` 2, `resident_bytes` 0); each `scene.load` then reloads both from the pack in the call (`reloads` +2, `reload_bytes` +22,381,752) and `asset.stats` shows them resident and in use again. The return to A, one `scene.load` of a one-entity scene, median of seven: **1.20 ms** (1.16–1.48 on 16 threads, 1.12–1.57 pinned). Gate **2.5 ms** (`returning_after_the_idle_time_reads_the_pack_within_the_gate`); designed 12 ms, and the research's 6.2 + 1.1 ms read the same two from a resident pack with two copies each. A warm return reads nothing; one after the idle time costs about 1.2 ms per 21 MiB natively with the pages cached, more when the OS has to read them from disk (not measured).
- **The settled frame** of `luna.assets.residency` between sweeps (a throwaway test, not kept: 100,000 frames of an App with `luna.assets`, watch off, `sweep_ms` 1000 against 0, best of seven, pinned): 50–55 ns a frame for the settings read, the clock read and the counters' lock, on `main` before R4 and after it alike.
- **The defaults stand.** `idle_ms` 10,000 keeps a switch back within ten seconds free; a return after it costs about 1.2 ms for 21 MiB from the mapped pack, so a shorter idle time would cost little natively and a longer one is a game's call. `sweep_ms` 1000 runs a mark of a million rows (1.4 ms on 16 threads, 5 ms on four) once a second. `reload_mb` 16 is about 1 ms of copying a frame, the renderer's upload bound too. `ram_budget_mb` 1024 natively and 256 in the browser: no measurement here bears on them.

## 11. What this design does not do

- **Asset payloads stay in snapshots.** A save carries whatever is resident (6.3 MB of the demo's 15.8 MB snapshot is asset blobs). Writing stubs into saves and reloading by id after a restore is a later step.
- **No unloading of entity files.** Scenes, prefabs and data assets stay loaded; a large blob inside one (an inline physics mesh) is not managed.
- **No loading on a worker thread.** Reloads run in the frame, bounded by `reload_mb`; loads are synchronous.
- **No RAM tier for unloaded payloads** until a compressed pack or a decode at load gives one a measured hit rate.
- **No partial residency.** An asset is resident whole: a glTF tree with all its parts, a texture with all its texels.
- **Blobs of variable-size records** are not followed by the mark (`luna-ui::line_gutters`); their owners hold what they name with a field.
- **Shared font bytes** (TTF and OTF held by the blob and the `FontDb`) and **video packets as ranges** (the parsed stream's copy) are later tickets.
- **The mark walks every row** on its interval, in parallel; marking a share of the tables per frame waits for a scene that needs it.
- **No priority beyond least recent use**, as for the VRAM cache.

## 12. Slices

Drafts in [`residency-slices/`](residency-slices/).

| Slice | Contents | Depends on |
|---|---|---|
| R1 | States, payload record, `AssetResidency`, `AssetSettings` fields, `Preload`, the mark over entity fields, the sweep (idle and budget), synchronous reloads of stubs by loads and spawned trees, stubs found in use reloaded at the sweep, the watch skipping stubs, `asset.stats`, `asset.list` | — |
| R2 | Declared entity and holding blobs; the UI's declarations, rich text holds and stubs, the texel copy removed, `FontDb::unload`; physics bodies waiting for a shape; renderer and video tests | R1 |
| R3 | The mapped pack, one copy per reload (`Registry::take_blob`, `load_into` moving blobs, entries read in place), development reloads without rehashing | R1 |
| R4 | Reloads bounded by `reload_mb`, the scene-switch measurement and gates, docs as built, glossary, demo and agent docs | R1, R2, R3 |

## 13. As built

**R1** (`crates/luna-scene/src/residency.rs`, `tests/residency.rs`). Where the build differs from the sections above:

- **Asset trees are the entities holding `Asset`**, not every `AssetId` (§3.1). `scene.load { path }` spawns a live copy whose root carries the file's `AssetId` (the project's main scene loads that way), and as an asset tree that copy would turn the running scene's fields into edges of an asset nothing reaches, so everything the scene shows would be unloaded after the idle time. `Asset` is what the database puts on what it loads, and copies drop it.
- **`AssetResidency` is `OUTPUT | TRANSIENT`**: snapshots, scenes, copies and packs leave it out (§2, §7). `last_used_ms` is the wall clock of the session, so a snapshot holding it never matched another run's byte for byte (the demo's determinism test compares snapshots of two runs), and `sweep_ms = 0` could not help, since loads stamp it. Snapshots carry what makes a stub: `Asset.state`, the payload blobs and `luna-scene::payload`. A sweep that finds an import without the record writes it again from the payload on its tree; a restored stub's `bytes` are known again when it reloads.
- **A load is a use.** A load or reload stamps `last_used_ms = now` and `in_use = true`; the first sweep that does not reach the asset makes it warm, so it still becomes a stub `idle_ms` after its load (§4.2), and `warm_hits` counts only imports that were warm, not ones loaded since the last sweep. Finding an asset already resident stamps nothing.
- **Only what can be read back is unloaded**: a mounted entry, or an import whose source was a project file when it loaded. An import from bytes with no file (natively the demo's generated meshes) stays resident, since unloading it would lose it for the session; it counts toward the budget like an import in use, and `over_budget` then covers both.
- **Reloads.** `load_asset` and `load_path` reload a stub they find, so every spawn path that resolves references by id (`scene.load`, entity files, mounted entries, `load_into`) reloads through them; `instantiate`, whose copies' fields are not resolved by id, walks their slots. A stub reloads from the newest mount holding it, else through `import` (cache or importer).
- **The mark** builds one dynamic query per component with entity fields and per tag set (none, `Prefab`, `Disabled`, both) at each sweep; each chunk call of `par_for_each_chunk_raw` fills its own bit set and edge list and merges them under a lock once.
- **Reloads are not bounded yet**: a sweep reloads every stub it finds in use, whatever its size; nothing reads `reload_mb`, and `asset.stats` has no `reloads_deferred`, until R4 bounds reloads per frame (§5.2).

**R2** (`luna-scene` `residency.rs`; `luna-ui` `text.rs`, `draw/mod.rs`, `widgets/rich_text*.rs`; `luna-text` `fonts.rs`; `luna-physics-module` `lib.rs`; a `tests/residency.rs` in each of those crates and in `luna-renderer` and `luna-video`). Where the build differs from the sections above:

- **Declarations are held by whoever declares.** `entity_blob` and `holding_blob` return the Registry's `Arc<DeclaredBlobs>`; the `ModuleCache` keeps it only while someone holds it, so a declaring module keeps what the call returns (`luna.ui` keeps it with its caches) and `luna.assets` keeps it in its residency system. Either may load first (§3.3).
- **The holders of a declared blob come from its change log.** The mark keeps, per declared blob, the entities holding it and brings that set up to date from the blob's change log; the first sweep, and one after the log dropped entries, look at every entity. `luna-ecs` has no index of a blob's holders, and this needs none.
- **A label does not parse again when a stub it found reloads** (§6 says it does). It found the stub with the size its `Texture` keeps, so the reload changes nothing the parse read: the image is drawn once its texels are back, and a font's new face reaches the layout through `luna-ui::font_data` like any font change. A reimport still resizes the label's images as before.
- **The UI stops publishing a texture no node draws.** A texture drawn from where its owner holds it is published with `UiDrawTarget` naming its entity, and that published entity is a root: an image once shown by rich text stayed in use for the session. The draw system now drops the publication once no node draws it.
- **Fonts.** Besides a font whose data went or changed, `sync_fonts` unloads the face of a despawned font and the faces of a font collection other than the one its font uses (they held the file too). `luna_ui::text::font_data_bytes` reports what the `FontDb` holds. Shaping with a face that has no data draws nothing, where parley's shaper would panic on the empty font.
- **Physics.** A waiting body is kept in the module's cache under its shape entity; when the shape blob's change log shows that entity with a blob, sync-in removes the body's `PhysicsBody` of id 0, so the same sync-in makes it. A body restored from a snapshot with id 0 does not wait (the cache is rebuilt) and stays without a body, as before.
- **Renderer and video needed no change**; their tests pin §6. The video test sees the dropped `Media` through a player started on the stub, which has no frame to show until the reload.
- **No GPU test drew a rich text image** (the slice's done-when names one); `crates/luna-ui/tests/gpu.rs` `a_rich_text_image_is_drawn_from_the_imported_textures_texels` now draws one on wgpu, extended wgpu and Vulkan, from the renderer's copy on the binding-array paths and from the UI's GPU copy of the texture's texels on the portable one.

**R3** (`luna-ecs` `Registry::take_blob`; `crates/luna-scene/src/pack.rs`, `database.rs`, `scene.rs`, `import.rs`, `cache.rs`; `crates/luna/src/project.rs`; tests `crates/luna-ecs/tests/blobs.rs`, `crates/luna-scene/tests/pack.rs`, `residency_copies.rs`, `residency.rs`, `crates/luna/tests/packaged.rs`). Where the build differs from §5.1:

- **The shared handle** is an `Arc<dyn AsRef<[u8]> + Send + Sync>`: `Pack::read`, `Project::from_pack` and `luna_scene::mount` take any bytes and keep them where they are, so the browser's fetched pack is no longer copied into an `Arc<[u8]>` either; `Pack::map(path)` maps a file and exists natively only (`memmap2` is a dependency of `luna-scene` off wasm32). `Project::open` of a `.lpk` maps it: opening an 8 MiB pack allocates under a tenth of it (`a_packaged_project_runs_from_a_mapped_pack`).
- **One copy, counted.** `Database::mounted` hands out a clone of the newest mount holding the id; `load_asset`, `load_path` and the reload read the entry from it after the lock is released. With a counting allocator, a first load and a reload of a 5 MiB payload from a pack each allocate the payload and about 7 KB more; at R1 a first load allocated twice the payload and a reload three times (`residency_copies.rs`). `scene.load { path }` of a mounted entry still copies the entry: it spawns a new live tree, not an asset.
- **Development reloads keep the part sections too.** `Watched.cached` holds the plain cache key and the part sections as the load resolved them, so a reload whose files kept their size and time reads neither the source nor the description. Only an import into the asset writes the record: a cook used to overwrite it with the stats it saw, and with the key it would point a later reload at the cook's entry, which is another platform's output when the package's settings differ (`a_cache_entry_cooked_for_another_platform_is_not_taken_by_the_fast_path`). A failed fast path (a damaged entry) returns the error like a failed pack reload; an entry under another key, a missing one or a changed file takes the full import. Like the watch system, it does not see a preset that only the project's `[importer]` section names, which is not among an import's files.
- **The import cache reads an entry once.** `cache::read` reads the 24-byte header and the rest only when the key matches, into one buffer; it read the whole file and copied the scene out of it. This serves every cache hit, not only reloads.

Measured with a throwaway test in `examples/fps-and-replay/tests/` (not kept), release, Intel Core i5-14490F, null renderer, page cache warm, medians of 7 in three runs: a copy of the demo project with a 2048 × 2048 RGB PNG of noise (12,585,988 bytes, deflate's stored blocks) and the demo's 196,608-triangle sphere as an LVGM file (5,604,536 bytes) under `bench/`. The development App imported both and timed seven reloads of each (a sweep past `idle_ms` makes the stub, `load_path` brings it back); then it cooked a `linux` package of them (28,305,755 bytes), which `Project::open` opened for a packaged App that timed seven first loads (each loaded by path, then despawned) and seven reloads. The same test ran at R1 (`07eb8459`) for the first column.

| Load | Texture, 16,777,216 texel bytes: R1 → R3 | Mesh, 5,604,536 bytes: R1 → R3 |
|---|---|---|
| Development reload, files unchanged | 22.4–25.7 → 2.4 ms | 10.4–12.8 → 1.0–1.1 ms |
| Packaged, first load | 10.1–10.4 → 0.52–0.53 ms | 1.66 → 0.24–0.27 ms |
| Packaged, reload of a stub | 4.9–7.6 → 1.0–1.2 ms | 2.1–2.2 → 0.50–0.69 ms |

At R1 the pack was read whole, a first load copied the entry twice and a reload three times, and a development reload read and hashed the source and copied the cache entry out of the file it read. A reload costs about 0.5 ms more than a first load in the demo's App, the work of `load_into`: matching the trees by name, looking up every registered component on each matched entity to copy its rows, and remapping fields.

**R4** (`crates/luna-scene/src/residency.rs`, `scene.rs`; tests `crates/luna-scene/tests/residency.rs`, `examples/fps-and-replay/tests/residency.rs`). Where the build differs from the sections above:

- **Bounded reloads.** A sweep replaces the list of waiting stubs with the stubs it found in use (one no longer found leaves, one loaded meanwhile is skipped) and reloads from it at once, before it unloads, as §4.2 orders; each frame between sweeps takes from the list too. A frame reloads the first stub whatever its size, then the next ones, lowest entity first, while their `AssetResidency.bytes` stay within `reload_mb` MiB; the first that does not fit ends the frame, so a large stub is not passed over by smaller ones. `reloads_deferred` counts each stub once, in the frame it first had to wait. `reload_mb` 0 brings back one stub a frame.
- **A spawned tree reaches through the assets it names.** R1 reloaded the stubs a new tree named directly, through `load_asset` while resolving its references; a stub named only by an asset that stays loaded (a material file naming a texture) stayed a stub until the next sweep, which the scene switch found: the return to A brought back the mesh and not the texture. `scene.load` (`luna_scene::load`) and `instantiate` now walk the new tree's slots and declared blobs, and from every asset they reach its own tree, once each, reloading each stub on the way (`a_spawned_tree_reloads_the_stubs_named_by_the_entity_files_it_names`). Loads stay unbounded (`loads_are_not_bounded`).
- **The watch's gate measures the watch.** `the_watch_system_costs_nothing_when_off` compares an App with `luna.assets` against one without; since R1 that included the residency system's settled frame (50–55 ns, §10) and measured 99–109 ns against its 100 ns, on `main` as well. It now turns residency off too and measures 59–60 ns; the residency frame is recorded in §10.
- **The scenes' own assets are material files**, so the switch's counts concern the two shared imports, and each switch leaves one frame with a sweep between the scenes; a switch within one frame keeps the shared assets in use throughout and counts no warm hit.
