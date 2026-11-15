+++
id = "luna.ui.graph.v1.select_only"
summary = "Selects exactly graph element `element` among the elements of graph edit `node` (0: none), last child first."
+++

Selects exactly graph element `element` among the elements of graph edit `node` (0: none), last child first, with the events of `set_selected` (Godot's `GraphEdit.set_selected`). `NOT_FOUND` if `node` is no graph edit, `INVALID` if `element` is no graph element.
