# The editor never exceeds what an agent can do

Accepted 2026-11-21 in [map #543](https://github.com/luna-game-studio/luna-engine/issues/543).

luna is built for agents, and what an agent can do through `script.eval` is the measure of the engine. People still get an editor, but it is a Tooling Module like any other: a script module whose TypeScript source compiles with the official `tsc` against luna's generated `.d.ts` to JavaScript committed beside it, with Rust added only where the script surface lacks something. It runs natively only. We chose this over having no editor, since people want to look at and adjust a running game directly. We also rejected a traditional editor in Rust, because editors tend to grow powers and data of their own that the code and agents cannot reach.

- **One way in.** Every write the editor makes to the Registry goes through `luna.invoke`, the same Capability dispatcher an agent's `luna_invoke` reaches: Capabilities, and `script.eval` with JavaScript for Registry writes and API table calls. That includes the editor's own UI, selection, highlight and camera; there is no data the editor writes directly, and no notion of entities or data belonging to the editor, since an entity usually combines components of many modules. The editor reads the Registry directly, because eval already reads all of it. A Tooling Module's direct Registry write is refused, so the limit is structural rather than a rule to follow.
- **Agents first.** When the editor needs a missing ability, it is added as an API entry or Capability with docs, eval examples and tests, in the module that owns it, and the editor calls it through `luna.invoke`. Rust in the editor's own module (a mixed module) is reached the same way. If eval is too slow for the editor (a gizmo drag each frame), eval is made faster for everyone; the editor gets no faster path of its own.
- **The log is the calls.** The editor's action log is the sequence of invocations it made. A test replays them on a fresh App and requires the same Registry and the same files.
- **State is data.** What a person is doing (selection, active tool) is Registry data, written like everything else through `luna.invoke`, so an agent can read what the person points at. The editor's UI is ordinary entities that agents can read and change too.
- **Files stay the truth.** The editor saves through `scene.save` and `asset.save` as edits of the TOML files, like an agent's saves.
- **Eval is on while editing.** `ScriptSettings.eval` is off by default; the editor needs it on, which suits a Tooling Module that only runs while developing.

## Considered options

- **No editor; people edit files in their own tools with hot reload**: this already works and stays, but people asked to point at and adjust the running game directly.
- **An editor in Rust beside the engine**: rejected. It would reach the engine through paths that agents and scripts do not have.
- **The editor calls the same API tables as eval, checked by a replay test**: rejected for the stronger form above. It relied on every change keeping to the rule; routing every change through `luna.invoke` leaves no other path.
- **The editor writes data it owns directly**: rejected. Ownership is per component type, so the editor's own panels, highlights and camera use components of `luna.ui`, `luna.renderer` and `luna.scene`. Making the editor's spawned entities its own would add an entity ownership the engine does not have and should not have.
- **The editor as a separate process and App, an MCP client of the game**: kept as the fallback if eval proves too slow for the editor in-process. It needs two windows, picking across processes and more than one agent link.
- **JavaScript only, without TypeScript**: rejected for the editor's own source. The editor is a large codebase, and it is the first real user of the generated `.d.ts`. Committing the compiled JavaScript keeps luna's own build free of Node, and luna still loads only JavaScript.
