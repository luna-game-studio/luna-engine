+++
id = "luna-app::InvokeResult"
summary = "The result of the invocation with `ticket`: `status` from the status table."
+++

The result of the invocation with `ticket`: `status` from the status table. The payload is the JSON output when `status` is 0, else `{"message"}` (`{"unknown", "suggestions"}` for an unknown capability). Any system reads the channel, a script module's among them, so the output is what a script may see of it: without what its capability keeps for the host (`script.list`'s `interpreted_ms`). The host's own readers, such as the agent link, get the whole result at the invoke boundary.

## Example: Read a channel's events from a cursor; keep `next` for the next read

```eval
import { InvokeResult } from "luna.core";
const events = luna.registry.events(InvokeResult, 0);
const tickets = [];
for (let i = 0; i < events.len; i++) tickets.push(events.ticket(i));
return { tickets, next: events.next };
```
