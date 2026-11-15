+++
id = "luna.ui.text_edit.v1.merge_gutters"
summary = "Copies what line `from_line` shows in the overwritable gutters of text edit `node` to line `to_line` where it shows something (Godot's `merge_gutters`)."
+++

Copies what line `from_line` shows in the overwritable gutters of text edit `node` to line `to_line` where it shows something (Godot's `merge_gutters`): text and colour, icon and colour, metadata, and clickable when set. Nothing when the lines are the same or one is past the end. `NOT_FOUND` if `node` is no text edit, `INVALID` for a negative line.
