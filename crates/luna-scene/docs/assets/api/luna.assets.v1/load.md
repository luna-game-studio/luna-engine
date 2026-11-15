+++
id = "luna.assets.v1.load"
summary = "The asset entity with an id, loaded from the project's files when it is not in the Registry."
+++

The asset entity with id `id`, loaded from the project when it is not in the Registry: an entity file is read once and shared, a `scene` tagged `luna-ecs::Prefab`, a data kind live, and the assets it references are loaded the same way (the asset counts as loaded before them, so files that reference each other load); a source is imported. A stub is loaded again into its entities first, from the mounted pack or through its import. An id the project does not know falls back to the file at the path named by symbol `path` (`u32::MAX` for none), with a warning. `NOT_FOUND` when no file has the id or the path; `FAILED` when the file does not load, with the reason in the log.
