+++
id = "luna.ui.graph.v1.set_type_rule"
summary = "Adds (`on` 1) or removes a type rule of graph edit `node`."
+++

Adds (`on` 1) or removes a type rule of graph edit `node`: with `rule` 0 an output of type `a` may connect to an input of type `b` (Godot's `add_valid_connection_type`); with 1 or 2 a press on a connected output or input port of type `a` detaches its connection (`add_valid_left_disconnect_type`, `add_valid_right_disconnect_type`). `NOT_FOUND` if `node` is no graph edit, `INVALID` for another rule.
