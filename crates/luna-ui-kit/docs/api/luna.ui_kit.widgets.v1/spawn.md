+++
id = "luna.ui_kit.widgets.v1.spawn"
summary = "Creates a composed kit widget with its parts."
+++

Pass a kit kind symbol and an optional UI parent. For a dialog, the parent is its window owner. The result's `node` is the widget root. Set its reflected properties and edit the text of its parts after spawning. `NOT_FOUND` means the parent is missing or is outside the UI tree. `INVALID` means the kind is outside the kit.
