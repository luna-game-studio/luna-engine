+++
id = "luna-app::InvokeResult"
summary = "The result of the invocation with `ticket`: `status` from the status table."
+++

The result of the invocation with `ticket`: `status` from the status table. The payload is the JSON output when `status` is 0, else `{"message"}` (`{"unknown", "suggestions"}` for an unknown capability).

## Example: Read a channel's events from a cursor; keep `next` for the next read

```eval
import { InvokeResult } from "luna.core";
const events = luna.registry.events(InvokeResult, 0);
const tickets = [];
for (let i = 0; i < events.len; i++) tickets.push(events.ticket(i));
return { tickets, next: events.next };
```
