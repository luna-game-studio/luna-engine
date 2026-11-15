+++
id = "luna.ui.item_list.v1.select"
summary = "Selects `item` of item list `node`, alone and as the current item with `single` 1 or in single select mode, else in addition."
+++

Selects `item` of item list `node` (Godot's `select`): with `single` 1, or in single select mode, it becomes the only selected item and the list's current one; else it joins the selection. An item that is not selectable or is disabled stays as it is. Emits nothing. `NOT_FOUND` if `node` is no item list or `item` is not one of its items.
