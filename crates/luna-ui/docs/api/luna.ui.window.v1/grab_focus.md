+++
id = "luna.ui.window.v1.grab_focus"
summary = "Gives window root `window` the window focus, which `luna-ui::UiOverlays` on the `luna.ui` singleton shows, and raises it."
+++

Gives window root `window` the window focus, which `luna-ui::UiOverlays` on the `luna.ui` singleton shows, and raises it: the window losing it emits `window_focus_exited`, `window` `window_focus_entered`, and popups below `window` close at the end of the frame. A window whose `luna-ui::UiWindow` flags hold 16 (never takes the focus) is only raised and the focused window loses the focus. `NOT_FOUND` if `window` is not a window root.
