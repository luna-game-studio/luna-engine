+++
id = "luna.ui.foldable.v1.set_folded"
summary = "Folds foldable container `node` (`folded` 1) or expands it (0) with its group's rules."
+++

Folds foldable container `node` (`folded` 1) or expands it (0) with its group's rules: expanding folds the group's other members (silently) after the group emits `expanded` (`item` the container); folding the group's expanded container does nothing unless the group allows folding all. With `report` 1 the container then emits `folding_changed` (`i0` 1 folded) with the state it is in, even when nothing changed (Godot's `fold` and `expand`); with 0 it emits nothing (Godot's `set_folded`). Cause api. `NOT_FOUND` if `node` is no foldable container.
