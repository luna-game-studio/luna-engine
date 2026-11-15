+++
id = "op.script.compile"
summary = "Compile a script module, written in TypeScript or built to JavaScript by another tool, and see which of its functions run compiled."
keywords = ["compile", "javascript", "typescript", "tsc", "esbuild", "bundler", "source map", "library"]
refs = ["script.load", "script.list", "script.describe"]
+++

A script module's functions run as native code where luna can type them completely; the rest of the
module keeps running interpreted, and the module means the same in both forms.

1. Write the module in TypeScript, or build it to JavaScript with your own tool. A `.js` entry (the
   manifest's stem with `.js`, where no `.ts` is beside it) compiles as the TypeScript it came from
   does: `var`, `void 0`, optional chaining and nullish coalescing written out for older targets,
   enums as `tsc` and esbuild write them, and a bundle's renamed bindings and export list.
2. Keep ES modules and a source map when a tool builds the JavaScript: `tsc --module es2020
   --target es2020 --sourceMap` (or a later module and target), or `esbuild --format=esm
   --target=es2020 --sourcemap`. Put each `.js.map` beside its `.js` inside the module's directory,
   or have the tool write the map into the file (`--inlineSourceMap`, `--sourcemap=inline`).
3. Build the module's library: a crate whose `build.rs` calls `luna_tsc::build("<manifest>")`, and
   whose `lib.rs` includes the `luna_compiled.rs` that call writes and passes its `COMPILED` to
   `luna_module!`. The build warns once for each function that stays interpreted, with its reason,
   and writes `report.json`.
4. Name the library before the module loads, with `luna_script::add_library`, then call
   `script.load` with the manifest.
5. Call `script.list`: the module's `form` is `compiled`, with how many functions are `compiled`,
   `interpreted` and `stale`. `script.describe` with `module` lists every function with its form
   and reason. `source_map_error` says why a `.js` file's source map was ignored.
6. Read faults at the author's positions: an error in a `.js` file a tool built names the file,
   line and column of the TypeScript its source map gives, in both forms.

## Example

```invoke
[{"id": "script.list", "args": {}}]
```
