+++
id = "luna.ui.code_edit.v1.completion"
summary = "Requests, confirms, cancels or moves code edit `node`'s completion."
+++

Drives code edit `node`'s completion: `op` 0 emits `code_completion_requested` when the caret is after a word char, inside a string or after a completion prefix (Godot's `request_code_completion`), 1 emits it always (unless the options shown are all paths or all signals), 2 inserts the selected option over the text typed (`confirm_code_completion`), 3 also replaces the rest of the word or string, 4 closes the popup (`cancel_code_completion`), 5 selects option `index` of the open popup (`set_code_completion_selected_index`; nothing while closed). Candidates come from the `luna-ui::completion_options` blob; the options shown are the `luna-ui::completion_shown` blob and the selected one `UiCodeEdit::completion_selected`. Confirming emits what the edit does, cause api. `NOT_FOUND` if `node` is no code edit, `INVALID` for another operation or an index outside the open popup's options.
