+++
id = "luna-platform-module::StepInput"
summary = "An action's input for the current fixed step, written in `Fixed` before `fixed.gameplay`."
+++

An action's input for the current fixed step, written in `Fixed` before `fixed.gameplay`: held state, and the presses and releases since the last step, so each one reaches exactly one step however many steps a frame runs. `seen_*` are the action's counters already handed to a step.
