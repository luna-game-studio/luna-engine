+++
id = "luna.ui.graph.v1.port"
summary = "Input port (`output` 0) or output port `index` of graph node `node` as last laid out: its position, slot, type and colour."
+++

Port `index` of graph node `node` as last laid out: an input port (`output` 0) or an output port, numbered among the enabled ports of that side over its visible children (Godot's `get_input_port_*` and `get_output_port_*`). Returns its `position` in the node's space (unscaled, whole pixels), the `slot` it belongs to, its `kind` (the slot's type) and `color`. `NOT_FOUND` if `node` is no graph node, `INVALID` if it has no such port.
