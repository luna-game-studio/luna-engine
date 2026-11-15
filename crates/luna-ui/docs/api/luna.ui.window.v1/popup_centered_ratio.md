+++
id = "luna.ui.window.v1.popup_centered_ratio"
summary = "Shows window root `window` centred in the screen at `ratio` of the screen's size, as `popup`."
+++

Shows window root `window` centred in the screen at `ratio` of the screen's size, as `popup`. After this frame's layout the window grows to its minimum (`wrap_controls`), shrinks to the screen and a popup (`luna-ui::UiPopup`) moves inside it; `luna-ui::UiWindow` on the root then holds the rect. `size` is unused. `NOT_FOUND` if `window` is not a window root, `INVALID` unless 0 < `ratio` <= 1.
