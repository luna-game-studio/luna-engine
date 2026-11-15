+++
id = "luna.ui.tree.v1.propagate_check"
summary = "Godot's `propagate_check`: spreads the check state of `item` in `column` down its subtree and settles the items above it."
+++

Godot's `propagate_check`: the items below `item` take its check state in `column`, the items above it become checked, unchecked or indeterminate from their children. With `report` 1 the tree emits `check_propagated_to_item` for `item`, each item below it in pre-order, then each item above it. `NOT_FOUND` if `item` is no item of a tree or `column` is out of range.
