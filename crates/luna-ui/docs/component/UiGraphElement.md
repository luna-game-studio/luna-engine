+++
id = "luna-ui::UiGraphElement"
summary = "A graph element, a child of a graph edit: at `position_offset` in graph space, `size` big (at least its minimum; 0 is the minimum)."
+++

A graph element, a child of a graph edit: at `position_offset` in graph space, `size` big (at least its minimum; 0 is the minimum). Only `selectable` elements are `selected`; selected `draggable` ones move with the pointer; a `resizable` one resizes from its `resizer` icon at the bottom-right. Written by `luna.ui`: `drag_from` (the offset when a drag began), `resizing`, `resize_from` (the pointer at the resize's start, in the element's space) and `resize_size` (its size then), `box_was` (selected when a box selection began). `frame` is the graph frame it is attached to.
