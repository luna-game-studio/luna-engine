+++
id = "luna.ui.tree.v1.drop_target"
summary = "Where a drag at point (`x`, `y`) of tree `node` would drop: the item and its drop section (Godot's `get_drop_section_at_position`)."
+++

Where a drag at point (`x`, `y`) of tree `node`'s rect space would drop with the tree's `drop_mode_flags` (Godot's `get_drop_section_at_position` with the item there): the `item` and its `section`, -1 before it, 0 on it, 1 after it, 2 as its first child; no item and `section` -100 where it would not drop or without a drop mode. `NOT_FOUND` if `node` is no tree.
