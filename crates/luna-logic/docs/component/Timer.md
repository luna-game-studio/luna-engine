+++
id = "luna-logic::Timer"
summary = "A countdown ticked once per fixed step by `luna.logic.timers` with `FixedTime.dt` (or by one with `TIMER_STEPS`)."
+++

A countdown ticked once per fixed step by `luna.logic.timers` with `FixedTime.dt` (or by one with `TIMER_STEPS`). When `remaining` runs out the timer fires: `fired` grows and a `TimerFired` record is sent. A repeating timer adds `period` to `remaining` (firing once per period that ended this step, or once per step for a `period` of 0 or less); a one-shot timer sets `TIMER_DONE`.
