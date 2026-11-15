+++
id = "luna.ui.graph.v1.arrange"
summary = "Arranges the selected graph nodes of graph edit `node`, or all of them when none is selected, in layers along their connections."
+++

Arranges the selected graph nodes of graph edit `node`, or all of them when none is selected, in layers along their connections, the same way each time (Godot's `arrange_nodes`): `begin_node_move`, per node `position_offset_changed` and `dragged`, then `end_node_move`, cause api. `NOT_FOUND` if `node` is no graph edit.
