+++
id = "luna-ui::UiProgress"
summary = "A progress bar over the node's `UiRange`: a fill as far as the value, an optional percentage, or an indeterminate sweep."
+++

A progress bar over the node's `UiRange` (Godot's ProgressBar): the theme's `background` box, then its `fill` box as far as the value (`FILL_BEGIN_TO_END`, `_END_TO_BEGIN`, `_TOP_TO_BOTTOM`, `_BOTTOM_TO_TOP`), and the rounded percentage in the part label `percentage` while `show_percentage`. While `indeterminate` a fill twice the bar's thickness sweeps along it at least 200 units a second instead; `offset` is how far (written by `luna.ui`).
