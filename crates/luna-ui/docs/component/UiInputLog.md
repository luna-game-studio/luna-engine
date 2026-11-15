+++
id = "luna-ui::UiInputLog"
summary = "Tag: the node's routed input is appended to the event log as `input` events."
+++

Tag: the node's routed input is appended to the event log as `input` events (`i0` the record's `kind` (1 key, 2 text, 3 IME start, 4 IME preedit, 5 IME end, 6 IME commit, 7 IME delete surrounding, 8 modifiers, 9 pointer moved, 10 pointer left, 11 mouse button, 12 wheel, 13 touch, 14 gamepad connected, 15 gamepad disconnected, 16 gamepad button, 17 gamepad axis, 18 magnify, 19 pan, 20 files dropped, 21 focus lost, 22 window, 23 close requested, 24 accessibility), `i1` the record's sequence number in the `InputEvent` channel, `f0`, `f1` the pointer in the node's rect space, payload the `InputEvent` record bytes).
