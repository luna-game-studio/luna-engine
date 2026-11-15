+++
id = "luna-ui::UiGraphEdit"
summary = "A graph edit: a pannable, zoomable canvas whose elements sit at `position_offset × zoom − scroll_offset`, scaled by `zoom`, over a grid they snap to."
+++

A graph edit: elements are placed at `position_offset × zoom − scroll_offset` and scaled by `zoom` (within `zoom_min`..`zoom_max`; the toolbar steps by `zoom_step`). The grid (`show_grid`, `grid_pattern` 0 lines or 1 dots) has `snapping_distance` spacing (2..100), to which dragged elements snap while `snapping_enabled` (Ctrl inverts it). `minimap_enabled` is the minimap toggle's state; `show_menu` shows the toolbar and the other `show_*` its controls. Written by `luna.ui` while elements are dragged: `drag_accum` (the pointer's movement since the press), `drag_last` (the pointer as last seen), `dragging`, `moving` (`begin_node_move` was sent) and `just_selected`. Connections are curves (`connection_lines_curvature`, 0 straight) `thickness` wide; `right_disconnects` lets a press on any connected input port detach its connection. The minimap is `minimap_size` big at `minimap_opacity`.
