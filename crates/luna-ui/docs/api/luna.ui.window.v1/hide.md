+++
id = "luna.ui.window.v1.hide"
summary = "Hides window root `window` at once: a held window focus goes to its parent window (or the screen), a popup emits `popup_hidden`."
+++

Hides window root `window` at once: a held window focus goes to its parent window (or the screen), a popup emits `popup_hidden`, then the window `visibility_changed`. `NOT_FOUND` if `window` is not a window root.
