+++
id = "luna-logic::Transition"
summary = "One transition of a definition, on a child of the definition entity."
+++

One transition of a definition, on a child of the definition entity: from `from` (or any state for `NONE`, 4294967295) to `to` when the condition `on` holds: 0 `ON_TIMER` (a `TimerFired` for the machine's entity since the last evaluation), 1 `ON_EVENT` (an event aimed at the machine on the channel whose record name is the symbol `channel`), 2 `ON_TAG` and 3 `ON_NO_TAG` (the machine's entity holds a tag, or none, in the subtree of the symbol `tag`, spilled tags included), 4 `ON_FIELD` (the field named by the symbol `field` of the component named by the symbol `component` on the machine's entity compares to `value` by `op`: 0 ==, 1 !=, 2 <, 3 <=, 4 >, 5 >=; false without the component or a numeric scalar field of that name). Among the transitions that hold, the highest `priority` wins, then the first in sibling order. Edits apply from the next evaluation.
