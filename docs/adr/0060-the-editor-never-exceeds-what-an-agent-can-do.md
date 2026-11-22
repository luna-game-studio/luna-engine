# The editor never exceeds what an agent can do

Accepted 2026-11-21 in [map #543](https://github.com/luna-game-studio/luna-engine/issues/543).

luna is built for agents, and what an agent can do through `script.eval` is the measure of the engine. People still get an editor, but it is a Tooling Module like any other: a script module whose TypeScript source compiles with the official `tsc` against luna's generated `.d.ts` to JavaScript committed beside it, with Rust added only where the script surface lacks something. It runs natively only. We chose this over having no editor, since people want to look at and adjust a running game directly. We also rejected a traditional editor in Rust, because editors tend to grow powers and data of their own that the code and agents cannot reach.

- **One surface.** The editor changes the game only through Registry data, API tables and Capabilities, the same surface eval reaches. There are no editor-only API tables, Capabilities, channels or file data.
- **Agents first.** When the editor needs a missing ability, it is first added as an API entry or Capability with docs, eval examples and tests, in the module that owns it. Then the editor calls it. Rust in the editor's own module (a mixed module) is exposed to eval like any API table.
- **Replayable.** Every editor action is logged as the eval JavaScript that does the same thing. A test replays the log through `script.eval` on a fresh App and requires the same Registry and the same files. Any editor change outside an agent's abilities fails it.
- **State is data.** What a person is doing (selection, active tool) is Registry data, so an agent can read what the person points at.
- **Files stay the truth.** The editor saves through `scene.save` and `asset.save` as edits of the TOML files, like an agent's saves.

## Considered options

- **No editor; people edit files in their own tools with hot reload**: this already works and stays, but people asked to point at and adjust the running game directly.
- **An editor in Rust beside the engine**: rejected. It would reach the engine through paths that agents and scripts do not have.
- **JavaScript only, without TypeScript**: rejected for the editor's own source. The editor is a large codebase, and it is the first real user of the generated `.d.ts`. Committing the compiled JavaScript keeps luna's own build free of Node, and luna still loads only JavaScript.
