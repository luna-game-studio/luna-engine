+++
id = "luna.ui.line_edit.v1.menu_option"
summary = "Runs a line edit's context-menu action: 0 cut, 1 copy, 2 paste, 3 clear, 4 select all, 5 undo, 6 redo."
+++

Runs context-menu action `option` on line edit `node` as its menu would: 0 cut, 1 copy, 2 paste, 3 clear, 4 select all, 5 undo, 6 redo. Actions that change the text do nothing on a field that is not editable; a changed text emits `text_changed` (payload the text), cause api. `NOT_FOUND` if `node` is no line edit, `INVALID` for another option.
