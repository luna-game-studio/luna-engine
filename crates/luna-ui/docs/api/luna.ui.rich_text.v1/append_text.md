+++
id = "luna.ui.rich_text.v1.append_text"
summary = "Appends the `luna-ui::rich_append` blob of rich text label `node` to its document (Godot's `append_text` with `bbcode`, else `add_text`)."
+++

Appends the `luna-ui::rich_append` blob of rich text label `node` to its document (Godot's `append_text` with `bbcode`, else `add_text`); tags left open stay open for the next append. The `luna-ui::text` blob is left as it is. Emits nothing. `NOT_FOUND` if `node` is no rich text label.
