+++
id = "luna-ui::UiTree"
summary = "A tree's configuration: `columns` (at least 1), `select_mode` (0 single cell, 1 row, 2 multiple), `column_titles_visible`, `hide_root`, `hide_folding`."
+++

A tree's configuration: `columns` (at least 1), `select_mode` (0 single cell, 1 row, 2 multiple), `column_titles_visible`, `hide_root`, `hide_folding` (no fold arrows), `enable_recursive_folding` (Shift folds a whole branch), `allow_reselect`, `allow_rmb_select`, `allow_search` (type-ahead), `scroll_horizontal_enabled` and `scroll_vertical_enabled` (an axis that does not scroll makes the content the tree's minimum), `scroll_hint_mode` (0 none, 1 both edges, 2 top, 3 bottom) tiled with `tile_scroll_hint`, `drop_mode_flags` (where a drag over it would drop, shown while one is in progress: 1 on an item, 2 between items) and `enable_drag_unfolding` (a drag resting on a folded row unfolds it). Written by `luna.ui`: `content`, the size of all rows (Godot's internal minimum size), `title_height`, and `scroll`, the whole-pixel scroll position.
