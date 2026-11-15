+++
id = "luna-ui::UiItemList"
summary = "An item list's settings (selection, icons, columns, text lines, auto size, wrapping, scroll hints) and the scroll position luna.ui writes."
+++

An item list's configuration. `select_mode` (`LIST_SELECT_*`); `icon_mode` (`ICON_MODE_*`); `max_columns` (0: as many as fit); `max_text_lines` (at least 1) lines of text under a top icon; `fixed_column_width` (0: the item's own); `fixed_icon_size` (both axes above 0 to apply) and `icon_scale`; `same_column_width`; `auto_width` and `auto_height` make the content the list's minimum; `wraparound_items` wraps items into rows (else one row scrolls sideways); `text_overrun` (`text::OVERRUN_*`); `scroll_hint_mode` (`LIST_HINT_*`) tiled with `tile_scroll_hint`; `allow_reselect`, `allow_rmb_select`, `allow_search`. Written by `luna.ui`: `scroll`, the whole-pixel scroll position (the bars' values, truncated).
