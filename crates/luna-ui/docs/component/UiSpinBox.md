+++
id = "luna-ui::UiSpinBox"
summary = "A number field over its `UiRange`: arrow step and rounding, settings handed to its line edit, and the button, repeat and drag state luna.ui writes."
keywords = ["spin box", "number input", "stepper"]
+++

A spin box (its value is its `UiRange`): the arrows step by `custom_arrow_step` (0: the range's step), snapped to it with `custom_arrow_round`; `alignment`, `editable` and `select_all_on_focus` are its line edit's; with `update_on_text_changed` every edit commits. `luna.ui` writes the rest: the buttons' pressed and hovered states, the held arrow's next repeat (`repeat_at`, `Time::elapsed`; 0 none), the drag adjusting the value (`drag_allowed` from a press at `capture`, `drag_enabled` once it moved past 2 units, from `drag_base` by `drag_diff` units down), the pointer's last point, and whether the text was committed (`accepted`).
