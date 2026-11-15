+++
id = "luna-ui::UiWindow"
summary = "An embedded window (a root of kind 1): position and size in the screen's logical units, limits (0 = none), `flags`."
+++

An embedded window (a `luna-ui::UiRoot` of `kind` 1): position and size in the screen's logical units, limits (0 = none), and `flags`, a bit each: 1 not resizable, 2 borderless, 4 always on top, 8 transparent, 16 never takes the focus, 32 a popup, 128 lets the mouse through. `owner` is the node it belongs to: the window holding `owner` is its parent window (none: the screen). A window is shown while its root's `UiCanvas::visible` is set. `luna.ui` writes `position` and `size` when it places, fits, moves or resizes the window. `force_native` shows it as its own OS window where the platform opens them (Godot's `force_native`); elsewhere it stays embedded.
