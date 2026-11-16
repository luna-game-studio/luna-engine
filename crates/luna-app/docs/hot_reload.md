+++
id = "op.module.hot_reload"
summary = "Load a hot module from a native shared library, then reload it after rebuilding it."
keywords = ["hot reload", "hot module", "plugin", "dll", "shared library"]
refs = ["module.load", "module.reload", "module.list"]
+++

New module code runs in the engine without restarting it, and the Registry keeps its data.

1. Put the module's manifest `module.toml` (and its `docs/` directory) in the built file's
   directory.
2. Call `module.load` with the file's path; the result names the module.
3. Rebuild the file, then call `module.reload` with the module's name. Its components keep their
   rows; a changed layout of its own components migrates by field name.
4. Check the module's state with `module.list`: `faulted` means its code failed and was unloaded.
