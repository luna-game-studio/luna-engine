+++
id = "luna-ui::UiTreeItem"
summary = "A row of a tree (Godot's TreeItem): the root item hangs under the tree node, the others under their parent item."
+++

A row of a tree (Godot's TreeItem): the root item hangs under the tree node, the others under their parent item. A `collapsed` item hides its children; a hidden one (`visible` false) hides its subtree; `disable_folding` removes its fold arrow; its row is at least `custom_min_height` tall. Its cells are its `luna-ui::cells`, `luna-ui::cell_text` and `luna-ui::cell_buttons` blobs.
