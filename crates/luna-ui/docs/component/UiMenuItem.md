+++
id = "luna-ui::UiMenuItem"
summary = "An item of the popup menu it is a child of (Godot's PopupMenu item)."
+++

An item of the popup menu it is a child of (Godot's PopupMenu item). `id` below 0 makes the item report its index. `checkable` is `CHECKABLE_*`; `max_states` above 0 makes it a multistate item. `accel` is the symbol of a key binding (`ctrl+s`) shown and matched unless `shortcut` (a `UiShortcutDef` entity) is set. `submenu` is a `popup_menu` window it opens. Its text is its `luna-ui::text` blob, its tooltip its `luna-ui::tooltip` blob.
