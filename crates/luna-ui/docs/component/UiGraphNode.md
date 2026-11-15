+++
id = "luna-ui::UiGraphNode"
summary = "A graph element that is a graph node (its slots, ports, title bar and drawing)."
+++

A graph element that is a graph node (its slots, ports, title bar and drawing). Its slots take the keyboard (`ui_up`, `ui_down` move `selected_slot`, -1 none; `ui_left`, `ui_right` connect its ports) while `slots_focus_mode` is 2 (all), or 3 (accessibility) while a screen reader is attached; with `ignore_invalid_connection_type` a dragged connection of any type may end at it.
