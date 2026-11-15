+++
id = "luna-ui::UiItemList"
summary = "An item list's settings (selection, icons, columns, text lines, auto size, wrapping, scroll hints) and the scroll position luna.ui writes."
+++

An item list's configuration. `select_mode` (0 single, 1 multiple, 2 toggle); `icon_mode` (0 icon above the text, 1 to its left); `max_columns` (0: as many as fit); `max_text_lines` (at least 1) lines of text under a top icon; `fixed_column_width` (0: the item's own); `fixed_icon_size` (both axes above 0 to apply) and `icon_scale`; `same_column_width`; `auto_width` and `auto_height` make the content the list's minimum; `wraparound_items` wraps items into rows (else one row scrolls sideways); `text_overrun` (0 no trimming, 1 trim characters, 2 trim words, 3 ellipsis, 4 word ellipsis, 5 ellipsis always, 6 word ellipsis always); `scroll_hint_mode` (0 none, 1 both edges, 2 top, 3 bottom) tiled with `tile_scroll_hint`; `allow_reselect`, `allow_rmb_select`, `allow_search`. Written by `luna.ui`: `scroll`, the whole-pixel scroll position (the bars' values, truncated).
