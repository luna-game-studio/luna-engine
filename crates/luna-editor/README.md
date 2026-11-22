# Editor

Open the native demo with the selection panel over the game window.

```sh
cargo run -p luna-demo -- --editor
```

The demo project enables `ScriptSettings.eval` for the editor. The panel cycles through named
entities with a `Transform`. The current entity is in `luna-editor::Selection` on the
`luna.editor.selection` window. The `editor.actions` capability returns the editor's invocation
log for this load of the module.

## TypeScript

Install the repository's pinned TypeScript compiler with `tools/fetch-js-sources.sh`.
Run the check with Node on `PATH`.

```sh
cargo test -p luna --test editor editor_typescript_matches_committed_javascript -- --nocapture
```

The test generates the declarations from a native App and compiles `editor.ts`. If the JavaScript
has changed, the test prints the path of the generated file to copy beside `editor.ts`. Rerun the
test after copying it. The check skips when Node is absent. Cargo builds and Luna runs with the
committed JavaScript.
