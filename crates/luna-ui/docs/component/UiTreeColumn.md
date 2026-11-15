+++
id = "luna-ui::UiTreeColumn"
summary = "A tree column, a record of the tree's `luna-ui::columns` blob (missing records are defaults): at least `custom_min_width` wide."
+++

A tree column, a record of the tree's `luna-ui::columns` blob (missing records are defaults): at least `custom_min_width` wide; with `expand` it shares the room left by `expand_ratio`; with `clip_content` its cells do not widen it; its title (in `luna-ui::column_titles`) is aligned by `title_alignment` (0 left, 1 centre, 2 right) in direction `title_direction` (0 auto, 1 left to right, 2 right to left, 3 the node's layout direction).
