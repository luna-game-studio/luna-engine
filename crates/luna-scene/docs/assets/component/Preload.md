+++
id = "luna-scene::Preload"
summary = "A hold: keeps an asset in use, so never unloaded, while this entity lives."
+++

An entity holding `Preload { asset }` keeps `asset` in use as any entity field naming it does: spawn one after `luna.assets.v1` `load` for an asset that only a script variable or a module's own state names, and despawn it to let go. The asset then stays warm for `idle_ms` before it becomes a stub.
