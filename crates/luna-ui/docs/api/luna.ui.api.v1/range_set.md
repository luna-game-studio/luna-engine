+++
id = "luna.ui.api.v1.range_set"
summary = "Sets the value of the value widget `node` (any UI node with `luna-ui::UiRange`) and of the ranges sharing it, snapped, rounded and clamped as the range says."
+++

Sets the value of the value widget `node` (any UI node with `luna-ui::UiRange`) and of the ranges sharing it, snapped, rounded and clamped as the range says. Unless `silent`, a change emits `value_changed` (`f0` the value) from each of them. `NOT_FOUND` if `node` is not a UI node with a range.
