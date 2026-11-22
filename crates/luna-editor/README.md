# Editor

Open the native demo with the scene inspector over the game window.

```sh
cargo run -p luna-demo -- --editor
```

The demo project enables `ScriptSettings.eval` for the editor. Select an entity in the scene
tree to see the nearest asset's file and the location of its entry. The component panel uses
the registered field layouts. Hover over a field to see its input format and available names.

Click a visible mesh in the game view to select it. The renderer outlines the selection and
the inspector shows its source location. Drag **Move** to translate in the camera's plane,
**Rotate** to turn about the viewing axis, or **Scale** to resize uniformly. The same
transform fields are available for direct entry in the inspector.

While the editor is open it suspends the game's action sets and keeps UI actions available.
Select **Play** or press **F8** to pass the input back to the game. **F8** opens the editor again.

Press Enter to apply a field to the running scene. **Save** writes edited fields of the selected
scene through `scene.save` and keeps the rest of the file. **Undo** applies the latest editor
edit's inverse invocation. If the edit was saved, Undo also saves that field.

## Game tools

A Tooling Module can read `luna-editor::Selection` on the `luna.editor.selection` window.
From the tool's capability handler, call `cx.invoke("editor.action.submit", { source, action, inverse })`
with the tool's name and an `action` shaped as `{ id, args }`. The editor dispatches the Capability
and returns its result. Give `inverse` the same shape to make a successful action available from
the editor's **Undo** button. `editor.action.undo` also applies the inverse when a game tool edit
is next in the shared undo history. [Canal Delivery waypoint tool](../../examples/demo/games/canal/waypoint-tool/waypoint-tool.js)

`editor.actions` returns the current session's invocation log. Each entry includes `source`,
Capability `id` and `args`, with `inverses` when available. Successful undo also records the
inverse as an invocation. A dispatched invocation that fails records its numeric `status`, and
the editor returns the dispatch error to the caller.

On a fresh App, disable the systems that write editor actions and replay the entries' `id` and
`args` through the dispatcher in execution order. Keep the scene and the replayed Capabilities
available. Compare any recorded failure status with the result and continue replay.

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
