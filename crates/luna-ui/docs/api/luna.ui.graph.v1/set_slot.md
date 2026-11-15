+++
id = "luna.ui.graph.v1.set_slot"
summary = "Sets slot `index` of graph node `node` (Godot's `set_slot`): its ports' enabling, types, colours and icons and whether its `slot` box is drawn."
+++

Sets slot `index` of graph node `node` (Godot's `set_slot`): its left (input) and right (output) ports' enabling, type, colour and icon (0: the theme's `port`) and whether the `slot` box is drawn. It emits `slot_updated` (`i0` the index), cause api; a blank slot (both ports off, types 0, white, no icons) is erased instead, silently. `NOT_FOUND` if `node` is no graph node, `INVALID` for a negative index.
