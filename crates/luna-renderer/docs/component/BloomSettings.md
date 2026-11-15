+++
id = "luna-renderer::BloomSettings"
summary = "Bloom, one of the post-process setting groups: the frame's brightest light spread past its edges."
+++

Bloom is off at `bloom_intensity` 0 and otherwise runs a threshold with `bloom_threshold` (a level of the scene as the adapted eye sees it), a soft knee `bloom_threshold_knee`, a highlight cap `bloom_clamp` and `bloom_base_mix` / `bloom_high_mix` for its wide and tight mips. On the `luna.renderer` singleton the group's settings are the project's, where every view starts, and its `override_*` fields are ignored. On an entity with a `luna-renderer::PostFxVolume` it is what the volume blends in: each setting only where its `override_<setting>` is true (`override_bloom_intensity` for `bloom_intensity`, and so on), so a volume changes one setting without restating the rest of the look, and holds only the groups it changes. Overrides are fields like any other, written by name from a script, a scene file or `luna.registry.set`, and stored by name. Every setting group is read and blended this way: numbers blend by the volume's weight, and a setting that cannot blend says that a volume switches it.

## Example: Raise the project's bloom, then read the settings a view renders with

```eval
import { BloomSettings } from "luna.renderer";
const renderer = luna.registry.singleton("luna.renderer");
luna.registry.set(renderer, BloomSettings, { bloom_intensity: 2, bloom_threshold: 1.2 });
return luna.invoke("render.stats", {}).post_fx;
```
