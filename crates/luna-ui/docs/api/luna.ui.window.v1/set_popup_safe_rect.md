+++
id = "luna.ui.window.v1.set_popup_safe_rect"
summary = "Sets the popup safe rect of shown window root `window`, read from `safe_rect` of `luna-ui::UiWindowState` on the root."
+++

Sets the popup safe rect of shown window root `window`, read from `safe_rect` of `luna-ui::UiWindowState` on the root; it reads empty again once the window hides. `NOT_FOUND` if `window` is not a window root, `FAILED` if it is not shown.
