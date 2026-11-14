# A volume overrides settings by name, in setting groups

What a view looks like is Registry data folded per view from the `luna.renderer` singleton and
every `PostFxVolume` that reaches the view's eye, in priority order, then by the larger box, then
by the older entity, each volume by its blend weight and its blend-radius fade. That much of
ADR 0029 stands. What changes is what the settings are, how they are cut up, and how a volume
says which of them it changes.

ADR 0029 kept one component, `PostFxSettings`, with a `u64` override mask, bit n for field n. The
mask was full, and the representation was wrong for everything that writes it: a script's shifts
are 32-bit, so `1 << 36` marked bit 4; scene text stores integers as `i64`, so bit 63 printed
negative; and inserting a field renumbered every later bit of every saved volume. Settings that
arrived after the mask filled went to `RenderSettings`, so the line between the two components was
the date a field was added.

**The line is what a setting is.** A volume blends a view's look: tone, grading, white balance,
bloom, exposure, grain, aberration, fade, vignette, lens flare, depth of field, motion blur,
antialiasing, sharpening, ambient occlusion and reflection strengths. A property of the scene's
sky, fog or lights is that thing's component (`Sky`, `Fog`, the light's own shadow fields, ADR
0036), and whether the sun shadows the fog's glow is the `Fog`'s `shadows`. A property of the
renderer is `RenderSettings`, the same for every view, and no volume changes it: `render_scale`,
`debug_view`, the culling and level-of-detail switches, and the shadow maps' size and count.

**The look is ten setting groups, one component each.** As Flax splits `PostProcessSettings`:

| Component | Settings |
| --- | --- |
| `BloomSettings` | `bloom_intensity`, `bloom_threshold`, `bloom_threshold_knee`, `bloom_clamp`, `bloom_base_mix`, `bloom_high_mix` |
| `ExposureSettings` | `exposure`, `auto_exposure`, `exposure_min`, `exposure_max`, `adapt_to_bright`, `adapt_to_dark` |
| `ToneMappingSettings` | `tonemap`, `white_temp`, `white_tint` |
| `ColorGradingSettings` | `saturation`, `contrast`, `gamma`, `gain`, `offset`, the same five per tonal range, `shadows_max`, `highlights_min`, `grading_lut`, `grading_lut_weight` |
| `CameraArtifactsSettings` | `vignette`, `vignette_shape`, `grain`, `grain_size`, `grain_speed`, `chromatic_aberration`, `fade`, `lens_flare` |
| `DepthOfFieldSettings` | `dof_focus`, `dof_region`, `dof_near`, `dof_far`, `dof_blur` |
| `MotionBlurSettings` | `motion_blur`, `motion_blur_max` |
| `AntialiasingSettings` | `antialiasing`, `sharpen` |
| `AmbientOcclusionSettings` | `ambient_occlusion`, `ao_radius` |
| `ReflectionSettings` | `reflections`, `reflection_distance`, `reflection_roughness`, `reflection_temporal` |

The singleton holds one of each, the project's look, which every view starts from. A volume holds
the groups it changes and no others; one with no group blends nothing and is not counted. A
group's size does not limit another's. The settings keep the names they had, so the names a
script, a scene file and `render.stats` use did not change.

**A volume marks a setting with a bool named for it.** After a group's settings comes one
`override_<setting>: bool` for each, in the same order, as Unreal's `bOverride_*` fields are. The
singleton ignores them. They are fields like any other, so a script writes
`{ override_reflection_temporal: true }`, `luna.registry.set` the same, and a scene file
`ReflectionSettings.override_reflection_temporal = true`; a snapshot migrates them by field name
and a scene file stores them by name, so a setting inserted into a group changes no stored volume.

**A setting that cannot blend says that a volume switches it.** The modes, `tonemap` and
`antialiasing`, take a volume's value from a blend weight of one half. The grading table takes the
volume's wherever the volume reaches, and `grading_lut_weight`, a number, fades it in.
`auto_exposure` is an amount from 0 to 1 and blends like any number. Every other setting is a
number and blends by the weight, exactly the volume's at a full weight.

**`motion_vectors` is gone.** Every reader of the motion-vector pass turns it on itself: motion
blur, the temporal resolve, the reflection resolve and the motion debug view.

## Considered options

- **The component macro's `#[flags(...)]` hint for each group's overrides.** Scene text reads and
  writes a flags field by name (`[a, b]`). Nothing else does: `luna.registry.set` and the JSON
  write path take its number, a script's view reads and writes the number (a `BigInt` for a
  `u64`), and a snapshot copies the bits, which migration by field name does not remap. A setting
  inserted into a group would still renumber the bits after it in every snapshot, and a script
  would still compose bits by hand. Making flags by name everywhere is a change to the ECS
  snapshot, the reflection layer and the script runtime for one user; the bool per setting needs
  none of it. Rejected.
- **A second `u64` (`[u64; 2]`).** Rejected: it keeps every hazard of the one mask and adds a word
  to pick.
- **`Option<T>` per setting.** Rejected for the reason ADR 0029 gave: a component is POD, and an
  `Option` is a padded value plus a flag. A bool beside the value is the same flag without the
  padding rule, and the fold tests one bool per setting either way.
- **A per-volume override component apart from the settings** (one bool component per group).
  Rejected: twice the components, and a volume's group and its marks would be two writes that can
  disagree.
- **Shorter names inside a group** (`BloomSettings.intensity`). Not taken: every script, scene,
  test and document names the settings as they were, and the group already says which effect.

## Consequences

- A group on a volume costs one byte per setting for its marks, and each group's fold is one bool
  test per setting.
- A view's sharpening, lens flare and white balance are now per view and blend from volumes; they
  were the same for every view.
- `render.stats` reports `post_fx` as before, every setting by name, without the marks.
- Adding a setting to a group is a field and its `override_` field; a test checks every setting
  has one and that each override blends its own setting and no other.

## Status

Supersedes ADR 0029's `PostFxSettings` and its override mask, and its amendment that put settings
added after the mask filled in `RenderSettings`. The fold, its order, the volume's box and blend
radius, and the rest of ADR 0029 stand.
