+++
id = "luna.ui.tree.v1.select"
summary = "Selects cell `column` of `item` in tree `node`: with `add` 0 as the tree's only selection in every mode (Godot's `set_selected`)."
+++

Selects cell `column` of `item` in tree `node`: with `add` 0 as the tree's only selection in every mode (Godot's `set_selected`), with `add` 1 as Godot's `TreeItem.select` (in multi select mode the cell joins the selection and takes the cursor silently). Outside multi mode, and for `set_selected` in it, the tree emits its selection events. With `item` 0 every cell is deselected and the cursor forgotten (Godot's `deselect_all`, silent). `NOT_FOUND` if `node` is no tree, `item` is no item of it or `column` is out of range.
