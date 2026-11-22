+++
id = "luna-app::ProjectFileChanged"
summary = "A project file changed on disk or through a save in the engine."
keywords = ["file change", "editor", "reload", "disk"]
+++

The native file watches send this event when they reload an asset or a script module. The JSON payload is `{path, reloaded}`. `path` names the changed file relative to the project for assets or using the loaded module's directory for scripts. `reloaded` names the reloaded asset's path or module, or is null for an engine save. The record's `author` is the symbol `disk` for the watches, the calling module's name for its saves, or `engine` for a host save. The channel omits saves invoked through MCP, including saves from eval. Keep `next` across reads and check `seq(0)` for a gap when the channel drops old events.

## Example: Read changes and save the cursor

```eval
import { fromUtf8 } from "luna";
import { ProjectFileChanged } from "luna.core";
const since = args?.since ?? 0;
const events = luna.registry.events(ProjectFileChanged, since);
const changes = [];
for (let i = 0; i < events.len; i++) {
  const body = JSON.parse(fromUtf8(events.payload(i)));
  changes.push({ ...body, author: luna.registry.symbolName(events.author(i)) });
}
return { changes, next: events.next };
```
