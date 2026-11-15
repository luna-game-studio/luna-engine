+++
id = "luna-logic::Timer"
summary = "A countdown ticked once per fixed step by `luna.logic.timers`: by `FixedTime.dt` seconds, or by one step when `flags` has `TIMER_STEPS`."
+++

A countdown ticked once per fixed step by `luna.logic.timers`: `remaining` drops by `FixedTime.dt` seconds each step, or, when `flags` has `TIMER_STEPS`, by 1, so that `remaining` and `period` count fixed steps instead of seconds. When `remaining` runs out the timer fires: `fired` grows and a `TimerFired` record is sent. A repeating timer adds `period` to `remaining` (firing once per period that ended this step, or once per step for a `period` of 0 or less); a one-shot timer sets `TIMER_DONE`.
