+++
id = "luna.ui.tree.v1.create_item"
summary = "Creates an item in tree `node` (Godot's `create_item`): under item `parent` at `index` (-1 or past the end: last)."
+++

Creates an item in tree `node` (Godot's `create_item`): under item `parent` at `index` (-1 or past the end: last); with `parent` 0 the root when the tree has none, else a child of the root. Returns the new item. `NOT_FOUND` if `node` is no tree or `parent` is no item of it.
