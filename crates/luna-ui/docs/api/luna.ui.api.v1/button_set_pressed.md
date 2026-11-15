+++
id = "luna.ui.api.v1.button_set_pressed"
summary = "Turns toggle button `node` on (`pressed` 1) or off (0); nothing changes outside toggle mode."
+++

Turns toggle button `node` on (`pressed` 1) or off (0); nothing changes outside toggle mode. Unless `silent` is 1, a change emits `toggled`, and turning on first unpresses the rest of its group, whose `pressed` names the button. `NOT_FOUND` if `node` has no `luna-ui::UiPressable`.
