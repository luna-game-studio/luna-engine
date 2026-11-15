+++
id = "luna-ui::UiItemListState"
summary = "What an item list remembers between inputs: its current, hovered and Shift-anchor items, a press awaiting its release, the last click and the type-ahead time."
+++

What an item list remembers between inputs, written by `luna.ui` (and `current` by the selection functions): the `current` item (the keyboard cursor), the `hovered` one, the anchor of a Shift range, a press whose single selection waits for its release (`deferred`), the last left press (`clicked` at `click_at`, `click_time`), when the type-ahead text was last typed (`search_time`), a pending `ensure_visible`, and `layout_key`, the item settings the items were last measured with.
