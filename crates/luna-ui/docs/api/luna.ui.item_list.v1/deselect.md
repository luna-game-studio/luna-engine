+++
id = "luna.ui.item_list.v1.deselect"
summary = "Deselects `item` of item list `node`, or with `item` 0 every item."
+++

Deselects `item` of item list `node` (Godot's `deselect`; in single select mode the list then has no current item), or with `item` 0 every item, leaving no current item (Godot's `deselect_all`). Emits nothing. `NOT_FOUND` if `node` is no item list or `item` is not one of its items.
