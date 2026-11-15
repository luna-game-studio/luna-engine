+++
id = "luna.ui.window.v1.popup_centered_clamped"
summary = "Shows window root `window` centred in the screen at `size` (zero: its own size) but at most `ratio` of the screen, as `popup`."
+++

Shows window root `window` centred in the screen at `size` (zero: its own size) but at most `ratio` of the screen, as `popup`. After this frame's layout the window grows to its minimum (`wrap_controls`), shrinks to the screen and a popup (`luna-ui::UiPopup`) moves inside it; `luna-ui::UiWindow` on the root then holds the rect. `NOT_FOUND` if `window` is not a window root.
