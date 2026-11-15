+++
id = "luna.ui.graph.v1.end_connection_drag"
summary = "Ends the connection drag of graph edit `node` without a request and emits `connection_drag_ended`, cause api (Godot's `force_connection_drag_end`)."
+++

Ends the connection drag of graph edit `node` without a request and emits `connection_drag_ended`, cause api (Godot's `force_connection_drag_end`). `NOT_FOUND` if `node` is no graph edit, `INVALID` when no connection is being dragged.
