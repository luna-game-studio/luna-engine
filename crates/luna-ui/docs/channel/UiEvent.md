+++
id = "luna-ui::UiEvent"
summary = "One UI event."
+++

One UI event. `kind` is an interned name (`pressed`, `resized`, ...), `source` the node that emits it; `item`, `other`, `i` and `f` carry the kind's arguments. Strings and lists travel as the event's payload.

## Example: Read UI events (pressed, toggled, resized, ...) from a cursor; keep `next` for the next read

```eval
import { UiEvent } from "luna.ui";
const events = luna.registry.events(UiEvent, 0);
const out = [];
for (let i = 0; i < events.len; i++) {
  out.push({ kind: luna.registry.symbolName(events.kind(i)), source: events.source(i), frame: events.frame(i) });
}
return { events: out.slice(-20), next: events.next };
```
