+++
id = "luna-ui::UiSlider"
summary = "A slider over the node's `UiRange`; the minimum is at the left, or at the bottom when `vertical`."
+++

A slider over the node's `UiRange` (Godot's Slider; the minimum is at the left, or at the bottom when `vertical`). While `editable`: a left press jumps the value under the pointer and drags it (`drag_started`, `value_changed` even when the value stays, then `value_changed` per move, `drag_ended` with `i0` 1 when the value moved), the wheel steps it while `scrollable`, and the focused slider steps it with `ui_left` / `ui_right` (or `ui_up` / `ui_down`) by `custom_step` (the range's step while below 0) and jumps to the ends with `ui_home` / `ui_end`; it consumes those actions. `tick_count` ticks (2 or more) are drawn at `ticks_position` (0 bottom or right, 1 top or left, 2 both sides, 3 centre), the end ones only with `ticks_on_borders`. `luna.ui` writes `dragging`, `grab_pos`, `grab_ratio`, `ratio_before` and `held`.
