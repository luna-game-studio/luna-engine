+++
id = "luna.assets.v1.find"
summary = "The asset entity with an id, when it is loaded or imported; never loads."
+++

The asset entity with id `id` (below 2^50) when it is loaded or imported, a stub too (`luna-scene::Asset.state` says which); when the project has no file with that id and `path` (a symbol, `u32::MAX` for none) is given, the asset of that path instead. `NOT_FOUND` when neither is in the Registry: `load` loads it. Callable from chunks.
