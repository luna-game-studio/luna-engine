+++
id = "luna.ui.tree.v1.edit_selected"
summary = "Edits the cursor cell of tree `node` (Godot's `edit_selected`): an editable check cell toggles and the tree emits `item_edited`."
+++

Edits the cursor cell of tree `node` (Godot's `edit_selected`): an editable check cell toggles and the tree emits `item_edited`; an editable string cell or numeric range opens its inline editor over the cell, an option range its option menu below it, a custom cell emits `custom_popup_edited` then `item_edited`. Returns `edited` 1 when the cell edits. `NOT_FOUND` if `node` is no tree or nothing is selected.
