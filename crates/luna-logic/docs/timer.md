+++
id = "op.logic.timer"
summary = "Run something on a timer: spawn a `Timer` and read its `TimerFired` events."
keywords = ["timer", "delay", "cooldown", "repeat", "every n seconds"]
refs = ["luna-logic::Timer", "luna-logic::TimerFired"]
+++

A gameplay system reacts every period, on the same fixed steps in every run.

1. Spawn an entity with `luna-logic::Timer` (in `script.eval`, `luna.registry.spawn`): `remaining`,
   `period` and `flags` (1 repeat, 2 paused, 4 count in steps instead of seconds).
2. Let fixed steps run; `luna.logic.timers` ticks every timer before `fixed.gameplay`.
3. Read the `luna-logic::TimerFired` channel (`luna.registry.events(TimerFired, since)`): one record
   per firing with the entity and how often it fired.

## Example: A timer firing every two fixed steps; read its firings in a later eval

```eval
import { Timer, TimerFired } from "luna.logic";
const timer = luna.registry.spawn([[Timer, { remaining: 2, period: 2, flags: 5 }]]);
const fired = luna.registry.events(TimerFired, 0);
return { timer, firings: fired.len, next: fired.next };
```
