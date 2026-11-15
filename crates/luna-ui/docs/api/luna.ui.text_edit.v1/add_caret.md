+++
id = "luna.ui.text_edit.v1.add_caret"
summary = "Adds a caret to a text edit at a line and column and returns its index (-1 where a caret or selection already is)."
+++

Adds a caret to text edit `node` at (`line`, `column`), clamped to the text, and returns its `index`; -1 while multiple carets are off or where a caret or selection already is. Emits `caret_changed` at the end of the frame, cause api. `NOT_FOUND` if `node` is no text edit.
