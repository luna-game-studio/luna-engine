+++
id = "luna-renderer::RenderSettings"
summary = "Renderer settings on the `luna.renderer` singleton, read every frame."
+++

Renderer settings on the `luna.renderer` singleton, read every frame. Games write them; agents set them with `luna.registry.set` in `script.eval`. `debug_view` is the number of the view the output shows, 0 the lit frame and 1 to 11 the debug views the first example's title lists; `lod_threshold_px` the largest screen-space error, in pixels, a drawn cluster may have; `occlusion` turns two-pass occlusion culling against a depth pyramid (HZB) on, which never changes the image; `backface_culling` culls clusters whose normal cone faces away from the eye and back-facing triangles, which does not change the image of closed opaque meshes; a closed see-through mesh is one layer with it and two without; `render_scale` is the fraction of the target's size the frame is drawn at. With `antialiasing` 2 in a lit view the temporal resolve scales it up: its history is the target's size and gathers, over the frames, detail finer than the frame's pixels, and the bloom, the tonemap, the debug overlay and the `overlay` slot then work at the target's size. With any other antialiasing, and in a debug view, a scale-up pass after the tonemap, antialiasing and the debug overlay brings it back to the target's size (1.0 draws at full size and runs that pass only for `luna-renderer::AntialiasingSettings.sharpen`); `shadow_map_size` (2048 by default, from 16 to 8192) is the side of each cascade map of the sun's shadow in texels and `shadow_cascades` (4 by default, from 1 to 4) how many cascades its range is split into, each ending at half of where the next one ends; a view drawn into a texture holds maps of the smaller of `shadow_map_size` and twice the texture's longer side rounded up to a power of two, so a small view holds small maps. These are the renderer's own switches, the same for every view, and no volume changes them; a view's look is in the post-process setting groups (`luna-renderer::BloomSettings` and the others), which volumes blend.

The `luna.renderer` singleton holds it and the project's post-process setting groups, one of each.

## Example: Color pixels by cluster (0 lit, 1 albedo, 2 normal, 3 clusters, 4 lod, 5 velocity, 6 reflections, 7 cascades, 8 depth, 9 sky, 10 fog, 11 light complexity)

```eval
import { RenderSettings } from "luna.renderer";
const renderer = luna.registry.singleton("luna.renderer");
luna.registry.set(renderer, RenderSettings, { debug_view: 3 });
return luna.registry.get(renderer, RenderSettings);
```

## Example: Tune culling: coarser LODs, no occlusion or back-face culling

```eval
import { RenderSettings } from "luna.renderer";
const renderer = luna.registry.singleton("luna.renderer");
luna.registry.set(renderer, RenderSettings, { lod_threshold_px: 4, occlusion: false, backface_culling: false });
return luna.registry.get(renderer, RenderSettings);
```
