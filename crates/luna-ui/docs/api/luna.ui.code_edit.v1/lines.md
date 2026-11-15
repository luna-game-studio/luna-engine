+++
id = "luna.ui.code_edit.v1.lines"
summary = "Moves the lines of code edit `node`'s carets and selections up or down, deletes them or duplicates them."
+++

Runs a line command on the lines of code edit `node`'s carets and selections (a selection ending at column 0 leaves that line out), unfolding what it touches: `op` 0 swaps them with the line above (Godot's `move_lines_up`), 1 with the line below (`move_lines_down`), 2 removes them and deselects (`delete_lines`), 3 inserts a copy of them above themselves (`duplicate_lines`). Carets and selections go with their text. Emits what the edit does (`lines_edited_from` at once; `text_changed`, `caret_changed` at the end of the frame), cause api. `NOT_FOUND` if `node` is no code edit, `INVALID` for another operation.
