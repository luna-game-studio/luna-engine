+++
id = "luna-scene::Asset"
summary = "An asset: an entity loaded from a file of the project, or imported from a source."
+++

An asset: an entity loaded from a file of the project, or imported from a source. `kind` is the symbol of the file's kind (`scene`, `material`, `import`, …); `importer` the symbol of the importer's API table name and `version` the importer version that wrote the imported form (`u32::MAX` and 0 for an entity file); `key` (most significant word first) the FNV-1a 128 hash of an entity file's bytes, or an import's key: the hash of the source, the importer and its version, the resolved settings, the dependencies and the model of the description's entries; `state` `Asset::READY` (1), `Asset::FAILED` (2) or `Asset::UNLOADED` (3), a stub: an import whose payload went because nothing used it, whose entities, rows and code-written blobs stay, and which a load or a field naming it brings back. Its id is its `luna-scene::AssetId`; where its file is, the project's index knows (`luna.assets.v1`).
