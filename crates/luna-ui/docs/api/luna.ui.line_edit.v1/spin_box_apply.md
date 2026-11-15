+++
id = "luna.ui.line_edit.v1.spin_box_apply"
summary = "Commits a spin box's typed text: reads it as a constant arithmetic expression and sets the value, or puts the value back."
+++

Commits the text of spin box `node`'s line edit: its prefix and suffix are left out and the rest is read as a constant arithmetic expression (`10+5`, `2*(3-1)`, `PI`), which sets the value through the range (clamped and snapped; `value_changed` with cause api when it changes); text that does not parse is replaced by the value. `NOT_FOUND` if `node` is no spin box.
