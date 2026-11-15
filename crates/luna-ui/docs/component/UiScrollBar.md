+++
id = "luna-ui::UiScrollBar"
summary = "A scroll bar over the node's `UiRange`; the grabber is as long as the page."
+++

A scroll bar over the node's `UiRange` (Godot's ScrollBar; the minimum is at the left, or the top when `vertical`); the grabber is as long as the page. A left press on the `decrement` / `increment` buttons steps by `custom_step` (the range's step while below 0), before or after the grabber pages (smoothly at 500 units a second with `smooth_scroll`), on the grabber drags it; the wheel scrolls an eighth of the page (a sixteenth of the range without one) per line; the focused bar steps with its arrows and jumps with `ui_home` / `ui_end` without consuming them. Each change from these emits `scrolling` after `value_changed`. `luna.ui` writes `target`, `drag_ratio`, `drag_from`, `dragging`, `scrolling`, `incr_active`, `decr_active`, `highlight` and `held`.
