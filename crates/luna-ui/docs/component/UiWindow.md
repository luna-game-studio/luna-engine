+++
id = "luna-ui::UiWindow"
summary = "An embedded window (a root of kind `ROOT_WINDOW`): position and size in the screen's logical units, limits (0 = none), `WINDOW_*` flags."
+++

An embedded window (a root of kind `ROOT_WINDOW`): position and size in the screen's logical units, limits (0 = none), `WINDOW_*` flags. `owner` is the node it belongs to: the window holding `owner` is its parent window (none: the screen). A window is shown while its root's `UiCanvas::visible` is set. `luna.ui` writes `position` and `size` when it places, fits, moves or resizes the window. `force_native` shows it as its own OS window where the platform opens them (Godot's `force_native`); elsewhere it stays embedded.
