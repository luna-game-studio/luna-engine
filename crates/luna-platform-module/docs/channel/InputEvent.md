+++
id = "luna-platform-module::InputEvent"
summary = "A record of the `luna-platform-module::InputEvent` channel, sent in `First` in the order the input happened."
+++

A record of the `luna-platform-module::InputEvent` channel, sent in `First` in the order the input happened. `kind` is an `INPUT_*` value; the other fields as each kind says. `code` and `key` are symbols (`NONE` when unused). `cause` is an `INPUT_CAUSE_*` value; `buttons` the mouse buttons held after the event (`PointerState::buttons` bits).

`INPUT_POINTER_MOTION` carries relative device movement in `dx` and `dy`. It leaves `PointerState` position unchanged.
