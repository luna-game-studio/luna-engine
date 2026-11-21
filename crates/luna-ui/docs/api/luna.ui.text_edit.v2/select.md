+++
id = "luna.ui.text_edit.v2.select"
summary = "Selects from an origin to a caret position with one caret of a text edit (clamped to the text; nothing when they meet)."
+++

Selects from (`origin_line`, `origin_column`) to (`caret_line`, `caret_column`) with caret `caret` of text edit `node` (Godot's `select`; lines and columns in characters, clamped to the text), moving the caret there; nothing is selected when the two meet or selecting is off. Emits `caret_changed` at the end of the frame when the caret moved, cause api. `NOT_FOUND` if `node` is no text edit, `INVALID` if it has no caret `caret`.
