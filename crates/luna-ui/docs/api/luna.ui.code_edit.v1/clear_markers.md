+++
id = "luna.ui.code_edit.v1.clear_markers"
summary = "Turns the main gutter markers `marker` off on every line of code edit `node` (Godot's `clear_breakpointed_lines` and its twins)."
+++

Turns the main gutter markers `marker` (bits: 1 breakpoint, 2 bookmark, 4 executing line) off on every line of code edit `node` (Godot's `clear_breakpointed_lines` and its twins); each breakpoint emits `breakpoint_toggled` (`i0` the line), cause api. `NOT_FOUND` if `node` is no code edit, `INVALID` for another bit.
