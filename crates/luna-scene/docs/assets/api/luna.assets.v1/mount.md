+++
id = "luna.assets.v1.mount"
summary = "Mounts a pack, whose assets and files then win over the project's files and earlier mounts."
+++

Mounts the pack (`.lpk`) whose bytes are blob `luna-scene::source` of entity `source`: from then on `find`, `find_path`, `load` and `load_path` find its assets by id and path, and `scene.load` its scenes and files by path, newest mount first and before the project's files, so a later pack overrides an asset of an earlier one. A pack entry loads as its file would: a `scene` as a prefab, a data kind live, an import as its imported entities. A truncated or malformed pack is refused before anything loads. `INVALID` for such a pack or a missing `source`, `NOT_FOUND` when `source` holds no such blob. A packaged build mounts the packs it ships when `luna.assets` loads, and scans no files.
