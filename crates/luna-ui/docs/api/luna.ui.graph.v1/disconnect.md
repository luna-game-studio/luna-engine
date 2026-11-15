+++
id = "luna.ui.graph.v1.disconnect"
summary = "Removes the connection from port `from_port` of `from` to port `to_port` of `to` from graph edit `node`, if there is one (Godot's `disconnect_node`)."
+++

Removes the connection from port `from_port` of `from` to port `to_port` of `to` from graph edit `node`, if there is one (Godot's `disconnect_node`). Emits nothing. `NOT_FOUND` if `node` is no graph edit, `INVALID` without `from` or `to`.
