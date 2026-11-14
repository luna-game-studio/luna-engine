# Unused imports become stubs after an idle time, under a RAM budget

An imported asset that nothing uses lets its bytes go and keeps its entities. Unloading removes the payload, the blobs its import put on its tree, and sets `Asset.state` to `UNLOADED`; the entities, their rows and the blobs code wrote on them stay, so every entity field, script id and VRAM entry that named the asset still names it, and a reload writes the payload back into the same entities with `load_into`, as a reimport does. Entity files (scenes, prefabs, data assets) are not unloaded: their payload is rows a stub would keep, and some act by being present.

An asset is in use when a mark reaches it. On the sweep interval the mark starts from every live entity outside an asset tree, follows entity fields and the blobs their owners declare as entity lists into asset trees, and from a reached asset through its own fields. A hold is an entity whose field names the asset (`luna-scene::Preload`); there is no count and no hold API.

An import that leaves use stays resident for `idle_ms`, then becomes a stub; while resident imports exceed `ram_budget_mb`, the one unused longest goes first; one in use never goes, and the budget is then reported exceeded. Below that, a reload reads the memory-mapped pack, the browser's fetched pack or the import cache, copying the payload once into the Registry. The state (`Asset.state`, `AssetResidency`) and the policy (`AssetSettings`) are Registry data run by a plain system.

We chose this because an asset stayed in the Registry for the session (twice in a packaged build), with no bound on what loaded assets hold; because references are POD entity fields with no hook on write (ADR 0012), so the one handle that cannot go stale is the entity itself; and because the descriptors already mark entity fields, so a walk finds every use whoever wrote it. The research (`docs/research/asset-residency.md`) found that no engine keeps a RAM copy of an unloaded asset and that the ones that bring assets back cheaply delay the unload.

## Considered options

- **Despawn the asset on unload** (Flax, Godot, Bevy, O3DE delete the object): rejected. Every field that named it would be stale for good (the generation check makes that safe, not correct), and luna has no id-keeping handle to repoint them.
- **Count references** (Flax, Godot, Bevy, Addressables): rejected. Fields are written in place with no hook; counting them means reading the old and new value of every changed row.
- **Holds by scene: a loaded scene holds the closure of assets its file names** (the research's recommendation, `cook`'s closure) **plus an explicit hold API**: rejected. The Registry has no list of loaded scenes, and fields scripts write at run time would be invisible; the walk covers both with no API.
- **A RAM warm cache of unloaded payloads** keyed by asset id: rejected for now. The pack, mapped or fetched, already is one (6 ms for 16 MiB against 0.5 ms for a copy that would hold the bytes a third time). It returns with a compressed pack or a decode at load and a measured hit rate.
- **`luna_resource::ResourceCache` for the policy**: rejected. Its entries are Rust state outside snapshots while a stub is visible in the Registry, and its pins do not fit a use set recomputed by every mark.
- **Move asset payloads out of the Registry behind handles** (Bevy's `Assets<T>`): rejected, as ADR 0027 rejected it; it reverses ADR 0021 for scenes, packs, change logs and every importer.
- **Load in the background with placeholders**: deferred. A reload runs in the frame, bounded in bytes per frame when a field write causes it; a background load needs a load that writes the Registry only when it lands.

## Consequences

- Consumers treat an unload as a payload blob removed and a reload as one written. The renderer already does; the UI holds what rich text names and draws a material texture's own texels instead of copying them, the `FontDb` drops a face whose font is unloaded, and the physics module makes a body whose shape arrives late.
- A reference the mark cannot see (an id in a script variable, a module's Rust state, a blob of variable-size records) does not keep an asset: the asset may become a stub after the idle time, and `load` or a field pointed at it brings it back. Code that needs an asset kept spawns `Preload`.
- The mark costs about 15 ns a row of components with entity fields on one thread (1.8 ms for 120,700 rows on an Intel Core i5-14490F) and walks chunks in parallel, once per `sweep_ms` (1000 by default); `sweep_ms = 0` turns residency off, which runs that compare snapshot hashes do, since residency follows the wall clock.
- Loads stay synchronous and reload the stubs they reach, so simulation never depends on when the residency system runs.
- Snapshots carry whatever is resident: stubs restore as stubs.
- A packaged native build maps its pack instead of reading it whole, and a load copies each payload byte once.

## Status

Accepted 2026-11-14. Amends ADR 0021 (an asset holds its imported form in blobs while it is resident) and ADR 0027 (authored asset bytes no longer stay in the Registry for the session; the RAM half of R15.1 is this record, not a RAM cache of resources). Design: `docs/design/residency.md`.
