+++
id = "luna.ui.text_edit.v2.clipboard"
summary = "Runs clipboard operation `op` on text edit `node` with every caret, as its keys would."
+++

Runs clipboard operation `op` on text edit `node` with every caret, as its keys would: 0 cut and 1 copy the selections (whole lines without one while `empty_selection_clipboard`), 2 paste the clipboard, 3 paste the primary selection at the pointer (one caret) or at every caret and take the focus. Cutting and pasting do nothing while not editable. Emits what the edit does (`lines_edited_from` at once; `text_changed`, `caret_changed` at the end of the frame), cause api. `NOT_FOUND` if `node` is no text edit, `INVALID` for another operation.
