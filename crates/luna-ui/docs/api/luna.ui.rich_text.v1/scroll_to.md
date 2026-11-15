+++
id = "luna.ui.rich_text.v1.scroll_to"
summary = "Scrolls rich text label `node` to wrapped line `index` (Godot's `scroll_to_line`), or with `paragraph` 1 to paragraph `index` (`scroll_to_paragraph`)."
+++

Scrolls rich text label `node` to wrapped line `index` (Godot's `scroll_to_line`), or with `paragraph` 1 to paragraph `index` (`scroll_to_paragraph`): 0 and below to the top, past the last to the end. Emits `value_changed` of its scroll bar when it moves. `NOT_FOUND` if `node` is no rich text label.
