+++
id = "op.script.compile"
summary = "Compile a script module, written in JavaScript or built to JavaScript by your own tool, and see which of its functions run compiled."
keywords = ["compile", "javascript", "typescript", "tsc", "esbuild", "bundler", "source map", "library"]
refs = ["script.load", "script.list", "script.describe"]
+++

A script module's functions run as native code where luna can type them completely; the rest of the
module keeps running interpreted, and the module means the same in both forms.

1. Write the module in JavaScript, or in TypeScript that your own tool (`tsc`, esbuild, swc, …)
   builds to JavaScript: luna loads `.js` files only, and a `.ts` file is a load error. The entry is
   the manifest's stem with `.js`. What a tool writes compiles as the code it came from does: `var`,
   `void 0`, optional chaining and nullish coalescing written out for older targets, enums as `tsc`
   and esbuild write them, and a bundle's renamed bindings and export list.
2. Keep ES modules and a source map when a tool builds the JavaScript: `tsc --module es2020
   --target es2020 --sourceMap` (or a later module and target), or `esbuild --format=esm
   --target=es2020 --sourcemap`. Put each `.js.map` beside its `.js` inside the module's directory,
   or have the tool write the map into the file (`--inlineSourceMap`, `--sourcemap=inline`).
3. List the module in the project with a `[module <name>]` section: `path`, its manifest from
   the project root, and `form`, the form of a release build. Choose `compiled` for its built
   library or `interpreted` for the script backend. Debug builds default to `interpreted`
   unless a matching `[when]` section sets the form. Existing `form = jit` is read as
   `interpreted`.
4. Run `luna-module build --release` (a game with modules of its own runs `luna::module_tool`
   from its binary). It loads the project headless, so every module writes its contract file,
   which types the scripts; builds each module crate, whose build script calls `luna_js2rs::build`,
   once the modules it imports have loaded, and loads the project again; builds each compiled module's library, and refuses a module that
   imports one that did not load; prints each function that stays interpreted with its reason,
   which `luna-module report <module>` prints again; and writes the TypeScript declarations and
   a `tsconfig.json` to `.luna-cache/types/`. The project's App opens the libraries by module
   name. To link modules into the game binary, run `luna-module build --linked --release`
   natively or `luna-module build --web --release` for WebAssembly. Add the generated
   `luna-project-modules` crate at `linked-modules/` to the game's Cargo dependencies
   and pass `luna_project_modules::linked()` to `Project::run` or `Project::app_with`.
   Set `linked_modules = true` in a native package to ship the modules in the binary.
   Build the game binary with that generated crate before shipping the pack. The game
   validates the linked module fingerprints as it loads. Configure the target CPU in the
   game's Cargo build for linked modules.
   A compiled module
   whose library is missing, stale or built for a CPU this one is not runs interpreted, and
   `library_error` says why. A module crate of Rust
   and JavaScript, whose Rust part runs only from its library, fails to load instead. Outside a
   project, name the library with `luna_script::add_library` before `script.load`.
5. Call `script.list`: the module's `form` is `compiled`, with how many functions are `compiled`,
   `interpreted` and `stale`. `script.describe` with `module` lists every function with its form
   and reason. `source_map_error` says why a `.js` file's source map was ignored.
6. Read faults at the author's positions: an error in a `.js` file a tool built names the file,
   line and column of the author's file (the TypeScript) its source map gives, in both forms.

## Example

```invoke
[{"id": "script.list", "args": {}}]
```
