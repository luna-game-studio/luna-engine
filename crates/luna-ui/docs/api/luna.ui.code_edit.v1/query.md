+++
id = "luna.ui.code_edit.v1.query"
summary = "The string or comment region around (`line`, `column`) of code edit `node`, where it starts and ends, and the line's folding flags."
+++

Reads code edit `node` at (`line`, `column`): the index of the string and comment delimiter whose region it is in (-1 for none; Godot's `is_in_string`, `is_in_comment`), where that region starts and ends (Godot's `get_delimiter_start_position` and `_end_position`; -1 when it does not), and the line's `flags`: 1 can fold, 2 folded, 4 hidden, 8 starts a code region, 16 ends one. Emits nothing. `NOT_FOUND` if `node` is no code edit, `INVALID` for a position past the text.
