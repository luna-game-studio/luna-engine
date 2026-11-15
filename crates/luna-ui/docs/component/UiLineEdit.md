+++
id = "luna-ui::UiLineEdit"
summary = "A single-line text field: alignment, clear button, flat look, submit behaviour, and the scroll and press state luna.ui writes."
keywords = ["line edit", "text field", "entry"]
+++

A line edit: the text's `alignment` (0 left, 1 centre, 2 right), a `clear_button` while it has text, a minimum as wide as the text (`expand_to_text_length`), no box (`flat`), and whether submitting keeps edit mode. `luna.ui` writes the rest: the `scroll` offset (≤ 0) fitted to the field's width, and the press state (a selection being made, the last clicks, a drag attempt, the clear button held).
