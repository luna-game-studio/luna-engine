+++
id = "luna-renderer::DirectionalLight"
summary = "Light arriving from infinitely far, travelling down the entity's own -Z, with the shadow it casts."
+++

The light travels down the entity's own -Z, so the entity's rotation aims it (`luna-scene::Transform`), and an entity with no pose shines down the world's -Z. `color` times `illuminance` is what the light delivers to a surface facing it, per unit of area: a white diffuse surface facing it reflects `illuminance` over pi. A glTF directional light's lux are taken as `illuminance` unchanged. The sun is the brightest directional light, whatever its shadow settings, and of two as bright the one with the lower entity id: the sky, the fog and the lens flare follow it, and the cascades are drawn from it while it casts. A sun that casts none leaves the frame without cascades; no dimmer directional light casts in its place. A hidden one is not drawn, which needs the entity to have a `Transform`. The shadow is the light's own. With `cast_shadows` on and `shadow_strength` above 0 (both by default: 1 takes all of this light away where it is blocked, less only darkens) the sun casts one: the triangles that can shadow what the camera sees are culled from the sun's own view, so a caster the camera cannot see casts too, and drawn from it into the cascade maps (`RenderSettings::shadow_cascades` of them, `RenderSettings::shadow_map_size` texels a side) fitted to what the camera sees up to `shadow_distance` meters, each cascade ending twice as far from the eye as the one before it, so the nearest is the densest. The lighting tests the sun against the cascade that reaches the pixel, with an offset taken from the map's texel and the surface's slope so a surface does not shadow itself, and `shadow_bias` meters added to it (0 by default: a constant hides the shadow of anything thinner than it). The shadow fades out over the last `shadow_fade` of `shadow_distance` (a tenth by default) and nothing past it is shadowed; `shadow_blend` is the share of a cascade's own range over which it fades into the next one, so the change of density is a ramp rather than a step (0 cuts at the boundary). The maps are kept, and nothing is culled or drawn for them, while nothing they were drawn from changes; a camera moving inside a texel of the nearest cascade keeps them. A directional light that is not the sun casts no shadow.

## Example: A sun shining straight down whose shadow is half as dark and reaches sixty meters

```eval
import { DirectionalLight } from "luna.renderer";
import { Transform } from "luna.scene";
const sun = luna.registry.spawn([
    [Transform, { rotation: [-0.70710678, 0, 0, 0.70710678] }],
    [DirectionalLight, { color: [1, 0.95, 0.85], illuminance: 3, shadow_strength: 0.5, shadow_distance: 60 }],
]);
return luna.registry.get(sun, DirectionalLight);
```
