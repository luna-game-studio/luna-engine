+++
id = "luna-renderer::PostFxVolume"
summary = "A box that blends its entity's post-process setting groups into every view whose eye stands inside it, or within `blend_radius` of it."
+++

The box is `half_extents` around the entity's own pose (`luna-scene::GlobalTransform`), so a rotated or scaled entity is a rotated or scaled box. Overlapping volumes apply in `priority` order (the higher later), and at equal priority the larger box first, so the tighter volume wins. `blend_weight` (0 to 1) scales what the volume does and `blend_radius` is how far outside the box it starts to fade in; `bounded` false makes it reach every view whatever the box. What it blends is the setting groups on its own entity (`luna-renderer::BloomSettings` and the others), each setting only where the group's `override_<setting>` is true; a volume without any group blends nothing and is not counted. `render.stats` reports how many volumes reached the main view in `post_fx_volumes`.

## Example: A colder, vignetted room the camera walks into

```eval
import { CameraArtifactsSettings, ColorGradingSettings, PostFxVolume } from "luna.renderer";
import { Transform } from "luna.scene";
return luna.registry.spawn([
    [Transform, { translation: [0, 0, 0] }],
    [PostFxVolume, { half_extents: [8, 4, 8], priority: 1, blend_radius: 3, blend_weight: 1, bounded: true }],
    [ColorGradingSettings, { saturation: 0.6, override_saturation: true }],
    [CameraArtifactsSettings, { vignette: 0.3, override_vignette: true }],
]);
```
