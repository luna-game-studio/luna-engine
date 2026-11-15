+++
id = "luna.renderer.procedural.v1.checker"
summary = "Spawns a texture entity holding a procedural checkerboard in two colors; returns the entity."
see_also = ["luna-renderer::Material"]
+++

`size` texels per edge (0 for 256, at most 4096), `cells` squares per edge (0 for 8, at most `size`), sRGB colors `color_a` (top-left) and `color_b` as RGBA in 0..=1 (both all zero: light and dark grey). Put the entity in a `luna-renderer::Material`'s `base_color_tex`; textures are mipmapped on upload. `INVALID` for sizes or colors out of range.

## Example: A red and white checkerboard on a new material

```eval
import { procedural, Material } from "luna.renderer";
const made = luna.api(procedural).checker({ size: 256, cells: 8, color_a: [0.9, 0.1, 0.1, 1], color_b: [0.95, 0.95, 0.95, 1] });
const material = luna.registry.spawn([[Material, { base_color: [1, 1, 1, 1], base_color_tex: made.texture }]]);
return { texture: made.texture, material };
```
