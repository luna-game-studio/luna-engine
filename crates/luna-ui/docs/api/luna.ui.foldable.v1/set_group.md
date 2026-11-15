+++
id = "luna.ui.foldable.v1.set_group"
summary = "Moves foldable container `node` into the `luna-ui::UiFoldableGroup` entity `group` (0: out of any group)."
+++

Moves foldable container `node` into the `luna-ui::UiFoldableGroup` entity `group` (0: out of any group). Joining folded where nothing is expanded and folding all is not allowed expands it; joining expanded where a member is expanded folds it. Emits nothing. `NOT_FOUND` if `node` is no foldable container, `INVALID` if `group` is no foldable group.
