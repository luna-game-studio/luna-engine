+++
id = "op.script.develop"
summary = "Edit a script module while the game runs. Saving a file reloads its module at a frame boundary."
keywords = ["script", "javascript", "reload", "watch", "save", "hot reload"]
refs = ["script.list", "script.describe", "module.reload"]
+++

Edit a script module while the game runs and reload it from the saved source.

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
4. `script.list` shows whether the module runs compiled or interpreted. If a library becomes
   stale after an edit, its script functions run on the script backend until the library is
   rebuilt. `script.describe` lists the form of each function.
5. Watching applies to trusted modules loaded from a directory.
6. A trusted module can export `unload(cx)` and use `cx.invoke` to release state it set
   through a capability. The App runs the call when the hook returns, while any dependencies
   of the module are still available.

## Example

```invoke
[{"id": "script.list", "args": {}}]
```
