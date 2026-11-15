+++
id = "luna.ui.api.v1.button_press"
summary = "Presses button `node` as an accessibility click does."
+++

Presses button `node` as an accessibility click does: a toggle button flips (turning on, it unpresses the rest of its group, which emits `pressed` with `item` the button) and emits `toggled`, then the button emits `pressed`; no `button_down` or `button_up`. `NOT_FOUND` if `node` has no `luna-ui::UiPressable`, `FAILED` if it is disabled.
