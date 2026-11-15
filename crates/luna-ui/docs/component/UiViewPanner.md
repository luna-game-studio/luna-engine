+++
id = "luna-ui::UiViewPanner"
summary = "A view panner's configuration and state."
+++

A view panner's configuration and state. `shortcut` is the `UiShortcutDef` entity of the hold-to-pan key (none: Space). `scroll_speed` is the pan per wheel line, below 1 counting as 1; `scroll_zoom_factor` the zoom per wheel step, at most 1 counting as 1.1. `enable_rmb` lets the right button drag, `force_drag` the left one; with `simple_panning` the pan key alone pans. Written by the interpreter: `drag` (`PAN_DRAG_*`), `pan_key` (held), `zoom_origin` (a drag zoom's fixed point), `last` (the pointer as last seen), `finger` (the touch driving a pan, its id + 1; 0 none) and `finger_at` (where it was).
