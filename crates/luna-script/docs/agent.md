+++
id = "op.script.agent"
summary = "Script the engine as an agent: find what you need, read its TypeScript declarations, then run JavaScript with script.eval."
keywords = ["agent", "script", "javascript", "typescript", "automate", "eval"]
refs = ["docs.search", "script.describe", "script.eval"]
+++

Read and change the running engine with a few lines of JavaScript instead of one capability call per
step. The App enables this debugger with `ScriptSettings.eval = 1`.

1. Find the module, component or API table you need with `docs.search` (the bridge's `luna_search`).
2. Call `script.describe` with its `module`, `component`, `channel` or `api` to get its TypeScript
   declarations, doc summaries and eval examples; without arguments it gives the `luna` runtime
   (`EvalLuna` is what your code gets as `luna`). The declarations are the reference for names and
   types; the code you run is JavaScript.
3. Call `script.eval` with JavaScript code: import handles from the contract modules
   (`import { Transform } from "luna.scene"`), read and write through `luna.registry`, call tables
   with `luna.api(name)` and capabilities in every area with `luna.invoke(id, args)`.
   Use `return` for what you want to see. Writes apply at once. Frames run between evals.
4. On an error, the message names the status and the line of your code; `console.log` lines come
   back in `logs`.

## Example

```invoke
[{"id": "script.describe", "args": {"component": "luna-script::ScriptSettings"}}, {"id": "script.eval", "args": {"code": "return luna.registry.query().length;"}}]
```
