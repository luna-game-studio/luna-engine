# Editor

Open the native demo with the scene inspector over the game window.

```sh
cargo run -p luna-demo -- --editor
```

The demo project enables `ScriptSettings.eval` for the editor. Select an entity in the scene
tree to see the nearest asset's file and the location of its entry. The component panel uses
the registered field layouts. Hover over a field to see its input format and available names.

Press Enter to apply a field to the running scene. **Save** writes edited fields of the selected
scene through `scene.save` and keeps the rest of the file. **Undo** applies the latest editor
edit's inverse invocation. If the edit was saved, Undo also saves that field.

Scripts can read `luna-editor::Selection` on the `luna.editor.selection` window.
`editor.actions` returns the editor's invocation log for the current load. An entry with
field edits includes its inverse invocations after the next update reads the results.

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
