+++
id = "luna-ui::UiTreeColumn"
summary = "A tree column, a record of the tree's `luna-ui::columns` blob (missing records are defaults): at least `custom_min_width` wide."
+++

A tree column, a record of the tree's `luna-ui::columns` blob (missing records are defaults): at least `custom_min_width` wide; with `expand` it shares the room left by `expand_ratio`; with `clip_content` its cells do not widen it; its title (in `luna-ui::column_titles`) is aligned by `title_alignment` (`text::ALIGN_*`, not fill) in direction `title_direction` (`text::TEXT_DIR_*`).
