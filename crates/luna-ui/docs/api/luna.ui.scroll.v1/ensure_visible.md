+++
id = "luna.ui.scroll.v1.ensure_visible"
summary = "Scrolls scroll container `node` by the least that shows its descendant `control` whole, from the last layout (Godot's `ensure_control_visible`)."
+++

Scrolls scroll container `node` by the least that shows its descendant `control` whole, from the last layout (Godot's `ensure_control_visible`); a control larger than the view shows its right and bottom end. Axes whose bar cannot move stay. `NOT_FOUND` if `node` is no scroll container, `INVALID` if `control` is not inside it.
