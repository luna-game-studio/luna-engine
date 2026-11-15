+++
id = "luna.ui.code_edit.v1.set_marker"
summary = "Turns the main gutter markers `marker` (bits: 1 breakpoint, 2 bookmark, 4 executing line) of line `line` of code edit `node` on (`on` 1) or off (0)."
+++

Turns the main gutter markers `marker` (bits: 1 breakpoint, 2 bookmark, 4 executing line) of line `line` of code edit `node` on (`on` 1) or off (0), as the line's main gutter metadata (Godot's `set_line_as_breakpoint`, `set_line_as_bookmarked`, `set_line_as_executing`). A breakpoint emits `breakpoint_toggled` (`i0` the line), cause api, even when it was already so. `NOT_FOUND` if `node` is no code edit, `INVALID` for no marker, another bit or a line past the last.
