+++
id = "op.render.scene"
summary = "Build a small lit scene for the renderer from data: a mesh, a material, an instance, a camera and a light."
keywords = ["scene", "mesh", "material", "camera", "light", "draw something"]
refs = [
    "luna.renderer.procedural.v1.sphere",
    "luna.renderer.procedural.v1.checker",
    "luna-renderer::Material",
    "luna-renderer::MeshInstance",
    "render.stats",
]
+++

Something visible on screen, built only from entity edits and API calls in one eval.

1. In `script.eval`, make a mesh with `luna.renderer.procedural.v1` `sphere` and a texture with its
   `checker`.
2. Spawn a `luna-renderer::Material` entity naming the texture in `base_color_tex`.
3. Spawn an entity with `luna-renderer::MeshInstance` (mesh, material) and `luna-scene::Transform`.
4. Make sure a `luna-renderer::Camera` and a `luna-renderer::DirectionalLight` exist, then check
   `render.stats` for visible instances.

## Example: A checkered ball three meters up

```eval
import { procedural, Material, MeshInstance } from "luna.renderer";
import { Transform } from "luna.scene";
const renderer = luna.api(procedural);
const mesh = renderer.sphere({ subdivisions: 8 }).mesh;
const texture = renderer.checker({ size: 256, cells: 8, color_a: [0.9, 0.1, 0.1, 1], color_b: [1, 1, 1, 1] }).texture;
const material = luna.registry.spawn([[Material, { base_color: [1, 1, 1, 1], roughness: 0.5, base_color_tex: texture }]]);
return luna.registry.spawn([[Transform, { translation: [0, 3, 0] }], [MeshInstance, { mesh, material }]]);
```
