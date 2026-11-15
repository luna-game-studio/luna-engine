+++
id = "luna.ui.window.v1.popup"
summary = "Shows window root `window` at `rect` (an empty rect keeps its rect), taking the window focus unless its flags hold 16 (never takes the focus)."
+++

Shows window root `window` at `rect` (x, y, width, height in the screen's logical units; an empty rect keeps its rect): `about_to_popup`, then the window shows (taking the window focus unless its `luna-ui::UiWindow` flags hold 16, never takes the focus) and emits `visibility_changed`. After this frame's layout the window grows to its minimum (`wrap_controls`), shrinks to the screen and a popup (`luna-ui::UiPopup`) moves inside it; `luna-ui::UiWindow` on the root then holds the rect. `NOT_FOUND` if `window` is not a window root.
