+++
id = "luna.ui.code_edit.v1.fold"
summary = "Folds, unfolds or toggles a line of code edit `node`, every line, or the carets' lines, while `line_folding`."
+++

Folds lines of code edit `node` while `line_folding`: `op` 0 folds line `line` (what is indented deeper below it, a block of whole-line comments or strings, or a code region; carets inside move to its end), 1 unfolds it, 2 toggles it, 3 folds every line, 4 unfolds every line, 5 toggles the lines the carets are on (`line` unused from 3). The hidden lines are the `luna-ui::hidden_lines` blob. Emits `caret_changed` at the end of the frame when carets moved, cause api. `NOT_FOUND` if `node` is no code edit, `INVALID` for another operation or, for 0 to 2, a line out of range.
