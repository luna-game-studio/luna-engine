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

Queue a submission when the Capability runs in or calls back into a Script Module already
handling the call, or when submitting `script.eval` from a running eval. Tooling Modules can
queue `editor.action.submit` with `cx.invoke` in a `readsAll` system. Native callers can queue
it with `invoke_async`. The dispatcher runs the action at the invoke boundary.

`editor.actions` returns one page of the current session's invocation log. Start with `offset`
0 and use the returned `next` as the next offset until it is null. `limit` defaults to 32 and
accepts up to 64 entries. Large entries can shorten a page to fit the invoke result. A tool
submission whose action and inverse cannot fit a one-entry page returns `INVALID`. Pass
`limit` 0 to read the invocation count in `total`. Each entry includes the tool's `source`,
the dispatcher's `origin`, the runner's `frame` as a decimal string, and the Capability `id`
and `args`, with `inverses` when available. A successful undo records the inverse as another
invocation. A dispatched invocation that fails records its numeric `status` and returns the
dispatch error. For a target's `PANIC` or `LIMIT`, the log holds the original status and the
editor returns `FAILED` so the session stays available.

On a fresh App, load the same scene and stop the systems that write editor actions. Keep the
replayed Capabilities available. Queue each frame's entries in recorded order before stepping
that frame, so the renderer can process pick requests before their results are consumed.
Pass the recorded `id`, `args`, and `origin` to `invoke_async_from`. Use `invoke_async` for a
null `origin`. Compare any recorded failure status with the result and continue replay.
Take a copy of the log before disabling the editor. To compare the Registry after the editor's
cleanup, end the replay session at the same point.

## Notes for agents

Select an entity in the scene tree or click it in the game view. Write in **Note for Agent**
and press Enter to save a note with a crop around the entity's projected origin. If the entity
has no visible projection, the note captures the full frame.

For an exact crop, click **Note Region**, then drag a rectangle in the game view. The note
captures that rectangle when you submit the text and includes the currently selected entity,
if any. The note records the camera and component values at the time of capture. An entity
created at runtime can have no source file. The crop uses the displayed frame, including
visible overlays.

Notes live in `notes.scene`. Each entry has a project-local name such as `note-1`, a `Note`
component with an `open` or `resolved` state, and two UTF-8 blobs. `luna-editor::note_text`
holds the text. `luna-editor::note_context` holds JSON with `entities`, `camera`, `region`
in frame pixels and `screenshot` with its project path and dimensions. The captured entity
ids describe the original session. Each source location uses one-based lines and columns.
Component values that JSON cannot represent exactly, including 64-bit integers, use strings.
The accompanying screenshot is `notes/<note id>.png`.

Agents can list both open and resolved notes through `script.eval`, including when the editor
module is absent. Read the project file and decode its context.

```js
const { data } = luna.invoke("asset.get", { path: "notes.scene" });
return (data.entity ?? []).map(entry => ({
    id: entry.name,
    state: (entry["luna-editor::Note"] ?? entry.Note).state,
    text: entry["luna-editor::note_text"] ?? entry.note_text,
    ...JSON.parse(entry["luna-editor::note_context"] ?? entry.note_context),
}));
```

Use `asset.get` with `{ path: "notes/note-1.png", raw: true }` for the PNG bytes as base64.
If no notes have been written, `asset.get` on `notes.scene` returns `NOT_FOUND`.

To resolve a note, use `script.eval` with its project-local id as `args`. The Registry needs the
editor's `Note` type. In a session without the editor module, invoke `script.load` with the
path to its `luna.module`. Invoke `module.disable` with `{ name: "luna.editor" }` to close the
UI and retain the type. In a headless App, call both before stepping the first frame.

```js
import { Name } from "luna.scene";
const r = luna.registry;
const Note = r.handle("luna-editor::Note");
const path = "notes.scene";
const { hash } = luna.invoke("asset.get", { path });
const { root } = luna.invoke("scene.load", { path });
try {
    const note = r.children(root).find(e => r.get(e, Note) && r.get(e, Name)?.name === args);
    if (!note) throw new Error("No note " + args);
    r.set(note, Note, { state: "resolved" });
    return luna.invoke("scene.save", { root, path, expected_hash: hash });
} finally {
    r.despawn(root);
}
```

If the project returns CONFLICT during capture or resolution, submit the note or run the script
again against the latest version. Resolved entries and their PNGs stay in the project. To remove
a note, load the current tree as above, despawn the note, and save with `scene.save`. Remove the
PNG with `asset.remove` once the scene save succeeds.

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
