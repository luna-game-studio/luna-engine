+++
id = "luna.ui.window.v1.popup_centered"
summary = "Shows window root `window` centred in the screen, at least `size` big (zero: its own size), as `popup`."
+++

Shows window root `window` centred in the screen, at least `size` big (zero: its own size), as `popup`. After this frame's layout the window grows to its minimum (`wrap_controls`), shrinks to the screen and a popup (`luna-ui::UiPopup`) moves inside it; `luna-ui::UiWindow` on the root then holds the rect. `ratio` is unused. `NOT_FOUND` if `window` is not a window root.
