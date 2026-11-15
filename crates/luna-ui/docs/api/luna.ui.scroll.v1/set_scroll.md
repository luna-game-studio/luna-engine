+++
id = "luna.ui.scroll.v1.set_scroll"
summary = "Scrolls scroll container `node` horizontally (`vertical` 0) or vertically (1) to `value` pixels."
+++

Scrolls scroll container `node` horizontally (`vertical` 0) or vertically (1) to `value` pixels, clamped to its scroll bar's range (Godot's `set_h_scroll` and `set_v_scroll`). The bar emits `value_changed` when it moved; a finger drag or fling of the container ends, with `scroll_ended` when it had scrolled. Cause api. `NOT_FOUND` if `node` is no scroll container.
