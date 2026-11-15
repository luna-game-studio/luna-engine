+++
id = "luna.ui.tree.v1.set_collapsed"
summary = "Collapses (`collapsed` 1) or expands `item`, with `recursive` 1 also every item below it (Godot's `set_collapsed` and `set_collapsed_recursive`)."
+++

Collapses (`collapsed` 1) or expands `item`, with `recursive` 1 also every item below it (Godot's `set_collapsed` and `set_collapsed_recursive`): a cursor inside the folded subtree moves to the item, and each change emits `item_collapsed`. `NOT_FOUND` if `item` is no item of a tree.
