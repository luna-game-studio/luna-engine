+++
id = "luna.ui.graph.v1.attach_to_frame"
summary = "Attaches graph element `node` to graph frame `frame` of the same graph edit."
+++

Attaches graph element `node` to graph frame `frame` of the same graph edit, which then fits around it with `frame_rect_changed` (Godot's `attach_graph_element_to_frame`), or with `frame` 0 detaches it (`detach_graph_element_from_frame`). `NOT_FOUND` if `node` is no graph element, `INVALID` if `frame` is no frame of its graph edit, is `node` or is attached to it.
