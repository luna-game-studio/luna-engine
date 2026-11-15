+++
id = "luna-ui::UiGraphGesture"
summary = "What `luna.ui` keeps of a graph edit's gestures."
+++

What `luna.ui` keeps of a graph edit's gestures. A connection drag (`connecting`, from the keyboard while `keyboard_connecting`) starts at port `connecting_port` of `connecting_from` (an output port when `from_output`) of type `connecting_type` and colour `connecting_color`; its line ends at `connecting_to` (the graph edit's rect space), at the port of `connecting_target` and `target_port` while `target_valid`. `connecting_valid` once the pointer left the port by 20 graph units from `click_pos` (or the drag detached a connection, `just_disconnected`); `port_pressed` while the left button held since a press on a port. Box selection (`box_selecting`) spans `box_from` to `box_to`, selecting (`box_additive`) or deselecting. `hovered` is the index of the connection under the pointer (-1 none). The minimap is `minimap_pressing` (moving the view) or `minimap_resizing` from `minimap_last`.
