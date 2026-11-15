+++
id = "luna-ui::UiViewPanner"
summary = "A view panner's configuration and state."
+++

A view panner's configuration and state. `shortcut` is the `UiShortcutDef` entity of the hold-to-pan key (none: Space). `scroll_speed` is the pan per wheel line, below 1 counting as 1; `scroll_zoom_factor` the zoom per wheel step, at most 1 counting as 1.1. `enable_rmb` lets the right button drag, `force_drag` the left one; with `simple_panning` the pan key alone pans. `scheme` is what the wheel does without Ctrl (0 zooms, 1 pans), `pan_axis` the axes the wheel pans (0 both, 1 horizontal, 2 vertical, both wheel axes folded onto it), `zoom_style` the pointer axis a Ctrl + middle drag zooms with (0 vertical, 1 horizontal). `luna.ui` feeds the panner the node's routed input, emits `panned` (`f0`, `f1` the move) and `zoomed` (`f0` the factor, `f1`, `f2` the fixed point) in the node's rect space, and writes what it keeps between inputs: `drag` (0 none, 1 panning, 2 zooming), `pan_key` (held), `zoom_origin` (a drag zoom's fixed point), `last` (the pointer as last seen), `finger` (the touch driving a pan, its id + 1; 0 none) and `finger_at` (where it was).
