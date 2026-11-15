+++
id = "luna-ui::UiProgress"
summary = "A progress bar over the node's `UiRange`: a fill as far as the value, an optional percentage, or an indeterminate sweep."
+++

A progress bar over the node's `UiRange` (Godot's ProgressBar): the theme's `background` box, then its `fill` box as far as the value (`fill_mode` 0 begin to end, 1 end to begin, 2 top to bottom, 3 bottom to top), and the rounded percentage in the part label `percentage` while `show_percentage`. While `indeterminate` a fill twice the bar's thickness sweeps along it at least 200 units a second instead; `offset` is how far (written by `luna.ui`).
