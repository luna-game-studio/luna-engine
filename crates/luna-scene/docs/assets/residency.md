+++
id = "op.assets.residency"
summary = "Bound what loaded imports hold in RAM, and let the ones nothing uses go after an idle time."
keywords = ["asset", "memory", "ram", "budget", "unload", "reload", "residency"]
refs = [
    "asset.stats",
    "asset.list",
    "luna-scene::AssetSettings",
    "luna-scene::Preload",
    "luna-scene::AssetResidency",
    "luna.assets.v1.load",
]
+++

Imports nothing uses give their bytes back, the ones in use stay, and one that comes back is loaded
again into the same entities.

1. Set `luna-scene::AssetSettings` on the `luna.assets` singleton with `script.eval` and
   `luna.registry.set`, or in a `[singleton."luna.assets"]` table of the project: `ram_budget_mb`
   (0: no budget), `idle_ms` (0: no unloading by idle time), `sweep_ms` (0 turns residency off),
   `reload_mb` (how many MiB of stubs a field write brings back a frame).
2. An import is in use while a live entity outside every asset tree names it, or a part of it, in an
   entity field (prefab and disabled entities count), directly or through an asset in use that names
   it, such as a material naming its texture. Entity files (scenes, prefabs, data assets) are never
   unloaded and pass use on to what they name.
3. Blobs count too once a module declares them: records naming an entity at a fixed offset
   (`luna_scene::entity_blob`; the UI's fallbacks, font pages, frames, theme items and overrides,
   and the assets each rich text label shows), or a blob whose holder is in use wherever it is
   (`luna_scene::holding_blob`; a font pack's `luna-ui::scripts`). A module keeps what the call
   returns for as long as it is loaded.
4. To keep an asset that only a script variable or a module's own state names, spawn
   `luna-scene::Preload { asset }` after loading it; despawn it to let go.
5. An import nothing used for `idle_ms` becomes a stub (`asset.list` says `unloaded`): its entities,
   rows and the blobs code wrote on it stay, its payload goes; while the resident imports hold more
   than the budget, the warm one unused longest goes first. One in use is never unloaded, nor one
   imported from bytes with no file, which could not be read back: over the budget, `asset.stats`
   then says `over_budget`.
6. `luna.assets.v1` `load` and `load_path` load a stub again before they return, and `scene.load`
   and `luna.scene.v1` `instantiate` every stub the new tree reaches, through the assets it names
   too (a material file's texture), whatever their size. A field pointed at a stub brings it back
   from the next sweep on, at most `reload_mb` MiB a frame: the first waiting stub always goes, then
   the others lowest entity first, and until then consumers show what they show for a missing
   payload. Read `asset.stats` for what each kind of payload holds and the unload and reload
   counters.

## Example: Keep 512 MiB of imports, let unused ones go after 30 seconds

```eval
import { AssetSettings } from "luna.assets";
const singleton = luna.registry.singleton("luna.assets");
luna.registry.set(singleton, AssetSettings, { ram_budget_mb: 512, idle_ms: 30000 });
return luna.invoke("asset.stats", {});
```
