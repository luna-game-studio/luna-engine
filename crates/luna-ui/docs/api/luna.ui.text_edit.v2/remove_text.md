+++
id = "luna.ui.text_edit.v2.remove_text"
summary = "Removes a range of a text edit's text as one undoable step; carets inside go to its start, carets after it move back."
+++

Removes the text of text edit `node` from (`from_line`, `from_column`) to (`to_line`, `to_column`) as one undoable step, also while not editable (Godot's `remove_text`): carets inside go to its start, carets after it move back. Emits `lines_edited_from` (`i0` `to_line`, `i1` `from_line`) at once and `text_changed` at the end of the frame, cause api. `NOT_FOUND` if `node` is no text edit, `INVALID` for a position outside the text or an end before the start.
