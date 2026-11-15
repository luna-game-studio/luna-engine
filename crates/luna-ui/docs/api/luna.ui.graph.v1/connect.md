+++
id = "luna.ui.graph.v1.connect"
summary = "Connects output port `from_port` of graph node `from` to input port `to_port` of `to` in graph edit `node` unless they are connected already."
+++

Connects output port `from_port` of graph node `from` to input port `to_port` of `to` in graph edit `node` unless they are connected already (Godot's `connect_node`); `keep_alive` 1 keeps the connection while a node is missing. Emits nothing and checks neither the nodes, the ports nor their types. `NOT_FOUND` if `node` is no graph edit, `INVALID` without `from` or `to`.
