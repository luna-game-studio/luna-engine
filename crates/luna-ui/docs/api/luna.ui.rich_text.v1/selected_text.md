+++
id = "luna.ui.rich_text.v1.selected_text"
summary = "Writes the selected text of rich text label `node` (Godot's `get_selected_text`) to its `luna-ui::rich_selected` blob."
+++

Writes the selected text of rich text label `node` (Godot's `get_selected_text`: text, a newline per paragraph end, a space per image) to its `luna-ui::rich_selected` blob; empty without a selection or with `selection_enabled` off. `NOT_FOUND` if `node` is no rich text label.
