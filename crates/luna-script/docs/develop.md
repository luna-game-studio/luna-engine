+++
id = "op.script.develop"
summary = "Develop a script module with the typed tier: save a file, the module reloads at the next frame, and its typed functions run compiled code without a build."
keywords = ["script", "javascript", "reload", "watch", "jit", "typed tier", "save", "hot reload"]
refs = ["script.list", "script.describe", "module.reload"]
+++

Edit a script module while the game runs, at the speed of compiled code and without building
its library.

1. Start a module with `luna-module new <js|ts> <name>` (`--addon` puts a module from outside
   in `addons/` instead of `modules/`): it writes the module's manifest, entry, test and docs,
   and lists it in the project. A TypeScript module is a TypeScript project of its own, `ts/`
   built into `js/` (the manifest's `script` names `js/<name>.js`), referenced from the game's
   `tsconfig.json`; `luna-module build` writes the declarations it is typed against to
   `.luna-cache/types/`, and `tsc -b --watch` at the game's root keeps `js/` current. A
   JavaScript module gets a `jsconfig.json` for an editor's completion.
2. Turn watching on: set `watch_ms` of `luna-script::ScriptSettings` on the `luna.script`
   singleton to how often the module's files are looked at, in milliseconds (the example projects
   use 250 in debug builds; 0, the default, is off). Watching is native only and covers trusted
   script modules loaded from a directory.
3. Save a file. Once two looks in a row see the module's files the same (so a file still being
   written is not loaded), the module unloads and loads again at that frame's boundary: the
   Registry's data stays, the module's own variables are the new load's, and `load()` runs again. A save that
   does not read (a syntax error, an import the manifest does not allow) leaves the module
   running as it was; `script.list` shows the error with its file, line and column until the
   next save. A tool in watch mode (`tsc --watch`, `esbuild --watch`) writes a file's JavaScript
   and its source map one after the other; the module reloads once both are saved.
4. In a build with the typed tier (`jit` of `luna-script::ScriptSettings`: on in debug builds
   unless it is set), the functions `luna-tsc` types completely are compiled in memory at each
   load. `script.list` counts them as `jit`, and `script.describe` of the module lists every
   function with its `form`: `jit`, `compiled` (linked from the module's library), `stale` or
   `interpreted`.
5. After a save, every typed function is compiled again from the saved source on another
   thread. Until that code is linked at a frame boundary, a few milliseconds later, the module
   runs interpreted: no code of the load before runs. Results are the same before and after the
   switch.
6. A sandboxed module (`trust` 1) and `script.eval` never use the typed tier, and a sandboxed
   module is not watched.

## Example

```invoke
[{"id": "script.list", "args": {}}]
```
