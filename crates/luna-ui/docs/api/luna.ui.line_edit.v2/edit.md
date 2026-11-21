+++
id = "luna.ui.line_edit.v2.edit"
summary = "Puts a line edit in edit mode (`edit` 1, taking the focus and the IME) or takes it out (0)."
+++

With `edit` 1 puts line edit `node` in edit mode (taking the focus, asking for the IME and the virtual keyboard); with 0 leaves edit mode, dropping an unfinished IME composition. Emits `editing_toggled` (`i0` 1 on) when the mode changes, cause api. `NOT_FOUND` if `node` is no line edit.
