+++
id = "luna_platform_cursor_set_shape_image"
summary = "Shows a `width` x `height` RGBA8 picture wherever the `LUNA_CURSOR_*` `shape` is asked for, pointing with pixel (`hotspot_x`, `hotspot_y`)."
+++

Shows a `width` x `height` RGBA8 picture wherever the `LUNA_CURSOR_*` `shape` is asked for, pointing with pixel (`hotspot_x`, `hotspot_y`); a null `rgba` restores the system cursor.

## Params

- `app`: The App.
- `shape`: The `LUNA_CURSOR_*` shape the picture stands for.
- `rgba`: RGBA8 pixels, row by row.
- `width`: Width in pixels.
- `height`: Height in pixels.
- `hotspot_x`: Hotspot x in pixels.
- `hotspot_y`: Hotspot y in pixels.
