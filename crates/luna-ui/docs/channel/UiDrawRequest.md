+++
id = "luna-ui::UiDrawRequest"
summary = "Asks the UI to replace a node's custom drawing with a JSON draw list."
+++

Systems send this record with a UTF-8 JSON array as the payload during Update. The UI encodes the list before layout in PostUpdate. An empty array clears the node's drawing. An invalid list preserves its previous drawing. The channel retains 8192 requests and 1 MiB of payload bytes.

Each object has an `op` and fields for its drawing arguments. Points and sizes use logical UI units, colors are RGBA, and rectangles are [x, y, width, height]. Angles are in radians. Pass resource entities as decimal strings or unsigned integers. Convert JavaScript entities to strings before serializing them.

| `op` | Fields |
|---|---|
| `set_transform` | `matrix` with six numbers for the x axis, y axis and origin |
| `set_transform_parts` | `offset`, `rotation`, `scale` |
| `rect` | `rect`, `color`, `filled`, `width`, `aa` |
| `line` | `from`, `to`, `color`, `width`, `aa` |
| `dashed_line` | `from`, `to`, `color`, `width`, `dash`, `aligned`, `aa` |
| `polyline` and `multiline` | `points`, `colors`, `width`, `aa` |
| `polygon` and `primitive` | `points`, `colors`, optional `uvs`, optional `texture` |
| `circle` | `center`, `radius`, `color`, `filled`, `width`, `aa` |
| `arc` | `center`, `radius`, `start`, `end`, `point_count`, `color`, `width`, `aa` |
| `texture` | `texture`, `position`, `modulate` |
| `texture_rect` | `texture`, `rect`, `tile`, `modulate`, `transpose` |
| `texture_rect_region` | `texture`, `rect`, `src`, `modulate`, `transpose`, `clip_uv` |
| `msdf_texture_rect_region` | `texture`, `rect`, `src`, `modulate`, `outline`, `pixel_range`, `scale` |
| `lcd_texture_rect_region` | `texture`, `rect`, `src`, `modulate` |
| `rounded_box` | `rect`, `radii`, `borders`, `fill`, `border`, `draw_center`, `aa` |
| `shadow` | `rect`, `radii`, `color`, `size` |
| `nine_patch` | `texture`, `rect`, `src`, `margins`, `modulate`, horizontal and vertical `axis` modes, `draw_center` |
| `gradient` | `shape`, `rect`, `params`, `from`, `to` |
| `glyph` | `texture`, `rect`, `src`, `color` |
| `style_box` | `style_box`, `rect` |

The axis modes are `stretch`, `tile` and `tile_fit`. Gradient shapes are `linear`, `radial` and `conic`. Gradient parameters hold the start and end points, the center and radius, or the center and start angle, respectively. A list of colors can be empty (white), one color for the whole shape, one per point or one per segment for `multiline`. Texture coordinates, when supplied, have one pair per point.
