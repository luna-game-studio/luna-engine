+++
id = "luna.ui.code_edit.v1.edit"
summary = "Indents, unindents, converts indentation, creates a code region or duplicates selections of code edit `node` as its carets say."
+++

Edits code edit `node` as its carets and selections say: `op` 0 indents (Godot's `do_indent`: the selected lines, else an indent at each caret), 1 indents the carets' lines, 2 unindents them, 3 converts every line's indentation to tabs or spaces as `indent_use_spaces` says, 4 wraps the selected lines in a new code region and folds it (`create_code_region`), 5 duplicates each selection after itself, or the caret's line without one. Nothing while not editable. Emits what the edit does (`lines_edited_from` at once; `text_changed`, `caret_changed` at the end of the frame), cause api. `NOT_FOUND` if `node` is no code edit, `INVALID` for another operation.
