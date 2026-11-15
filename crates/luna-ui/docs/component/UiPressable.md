+++
id = "luna-ui::UiPressable"
summary = "Press and toggle behaviour of a button: `pressed` is the toggle state, `group` a `UiButtonGroup`; the rest is written by `luna.ui`."
+++

Press and toggle behaviour (Godot's BaseButton). `pressed` is the toggle state; `group` a `UiButtonGroup` entity whose toggle members are exclusive. Written by `luna.ui`: `press_attempt` (a press is held), `pressing_inside` (the pointer is over the button while held), `down` (a `button_down` awaits its `button_up`), `touch` (the finger holding the press, its id + 1; 0 none) and `feedback_until` (`Time::elapsed` until which a shortcut press shows; 0 none).
