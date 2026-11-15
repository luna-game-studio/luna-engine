+++
id = "luna-ui::UiSplit"
summary = "Lays the visible children out as panes along a row (a column when `vertical`), a bar of the theme's `separation` (at least the grabber icon) between each two."
+++

Lays the visible children out as panes along a row (a column when `vertical`), a bar of the theme's `separation` (at least the grabber icon) between each two. Bar `i` sits at its default position plus offset `i` of the `luna-ui::split_offsets` blob, clamped to the panes' minimum and maximum sizes; `collapsed` puts every bar at its default and stops dragging. `dragger_visibility` shows the grabber (0), hides it (1) or hides the grabber and the gap (2). The drag area of a bar is inset by the margins across the axis and shifted by `drag_area_offset` along it.
