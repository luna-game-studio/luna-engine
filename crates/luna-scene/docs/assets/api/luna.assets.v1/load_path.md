+++
id = "luna.assets.v1.load_path"
summary = "The asset of a project path, loaded or imported when it is not in the Registry."
+++

The asset of the file at the path named by symbol `path` (relative to the project root), loaded or imported as `load` does when it is not in the Registry. `NOT_FOUND` when no file is there; `FAILED` when it does not load, with the reason in the log.
