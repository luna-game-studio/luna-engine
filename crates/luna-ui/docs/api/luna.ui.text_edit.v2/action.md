+++
id = "luna.ui.text_edit.v2.action"
summary = "Runs an editing action on a text edit: undo, redo, history, selection, next occurrence, carets above or below, clear."
+++

Runs editing action `action` on text edit `node` with every caret, as Godot's method of that name: 0 undo, 1 redo (both nothing while not editable), 2 clear the undo history, 3 tag the saved version, 4 select all, 5 deselect, 6 delete the selections, 7 select the word under each caret, 8 add a selection for the next occurrence, 9 skip to the next occurrence, 10 add a caret below each caret, 11 above, 12 remove the secondary carets, 13 clear the text. Emits what the action does (`lines_edited_from`, `text_set`; `text_changed`, `caret_changed` at the end of the frame), cause api. `NOT_FOUND` if `node` is no text edit, `INVALID` for another action.
