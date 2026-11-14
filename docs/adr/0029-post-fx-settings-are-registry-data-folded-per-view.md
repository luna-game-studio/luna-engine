# Post-process settings are Registry data, folded per view from volumes

Post-process effects read one settings block per view: `luna-renderer::PostFxSettings`, folded from
the block on the `luna.renderer` singleton and every `luna-renderer::PostFxVolume` the view's eye
reaches, in ascending priority then larger-box-first order, each volume changing only the fields its
`overrides` bit mask marks, by its blend weight and its blend-radius fade. Both the settings and the
volumes are POD components; nothing else decides an effect's parameters. A volume's box is its own
pose, so rotation, scale and parenting need no second field.

We chose this because post-processing is the one render feature whose parameters are art, not
simulation: they arrive from levels, cutscenes and gameplay fades, must blend as the camera moves
between areas, and must be readable and writable by agents like every other setting (R6.1, R12.4).
Unreal's `APostProcessVolume` and Flax's `PostFxVolume` solve exactly this with a priority, a blend
radius, a blend weight, an unbound flag and a per-option override mask, so the *management* is not
worth inventing; what is worth deciding is where it lives here, and it is the Registry, like every
other component, rather than a renderer-private list of actors.

## Considered options

- **A renderer-private `Vec<Volume>` filled by a capability** (`render.post_fx.volume.add`): rejected.
  It is the shape Flax's actor list has, and it hides the settings from `ecs.get`, from change logs,
  from snapshots and from agents; R12.4 asks for data or an API table, and data is the smaller
  interface here.
- **The whole of `PostProcessSettings`** (Flax's thirteen groups, 100+ fields): rejected for now. Every
  field is a reflected descriptor that must be documented (R6.5), serialised by the asset format and
  read by the fold, and eleven of Flax's groups have no pass in this renderer. The block grows one
  group at a time, with the pass that draws it.
- **`Option<f32>` per setting instead of one mask**: rejected. Components are POD (R3.3), so an
  `Option` is a padded value plus a flag, and the fold becomes fifteen branches per volume instead of
  a bit test per field.
- **Blend radius measured inside the box (Flax)**: rejected in favour of Unreal's outside-the-bounds
  reading. A camera enters from outside, so Flax's version switches at the boundary and only then
  fades; Unreal's fades *in*, which is what "walk into the room" means, and it needs no
  distance-to-surface query inside the box.
- **A per-camera `PostFxSettings` and blend weight** (Unreal's camera component): not built. A camera
  parented inside a bounded volume is the same effect with the components already here; if a camera
  later needs to override on its own, it gets the component then.
- **A second mechanism for custom screen effects** (Flax's post-FX materials with a location enum):
  rejected. `RenderPass` entities in `Slot::AfterLighting`, `Slot::PostProcess` and `Slot::Overlay`
  already give a module-supplied effect a data-defined place in the frame (ADR 0017), with no fixed
  eight-slot list and no extra location enum.
- **Applying post-FX to debug views**: rejected. A debug view shows data; bloom on a normal buffer
  would be a lie, and it would invalidate every existing expected image.

## Consequences

- Changing the look is an entity write: `ecs.set` on the singleton for the project default, a
  `PostFxVolume` + `PostFxSettings` pair for a place. `render.stats` reports the block the main view
  drew with and how many volumes blended into it, so an agent sees the answer without pixels.
- `luna_renderer::post_fx_at` answers the same question for any point without a GPU, which is how the
  fold is tested.
- A frame's cost follows the volumes that changed (change logs) and, per view, every volume there
  is: the fold tests each one's box against the eye before it blends the ones in reach.
  A frame with no volume and no effect at a non-neutral value records exactly the passes it recorded
  before post-processing existed.
- Effects are drawn from the block throughout the frame: in the lighting pass (the shadow
  settings, indirect light and ambient occlusion), in the passes between it and the tonemap
  (reflections, depth of field, motion blur, the temporal resolve, the bloom chain), in the tonemap
  itself (exposure, tone mapping mode, grading, vignette, grain, chromatic aberration, fade), and in
  FXAA after it.
- The settings block is where an effect lands once its pass exists. Of the effects this record
  first listed as waiting, only colour-grading LUTs still wait, for a 3D LUT path.
- Grading happens in linear light in the display primaries, without Flax's sRGB→ACEScg round trip, so
  saturated colours grade slightly differently at the edges of the gamut. A LUT pipeline is the place
  to fix that, and it is out of scope for this map.

## Status

Amended 2026-11-12. "Nothing else decides an effect's parameters" held until the block's 64-bit override mask filled. A setting added after that has no bit to blend by, so it is a `luna-renderer::RenderSettings` field on the `luna.renderer` singleton, the same for every view, and no volume changes it: `render_scale`, `shadow_blend`, `sharpen`, `fog_shadows`, `clouds`, `atmosphere`, `lens_flare`, `white_temp` and `white_tint`. Widening the mask would bring them back under this decision.

Superseded in part by ADR 0036. The block has no shadow field: a shadow's strength, distance and bias are fields of the light that casts it, `shadow_blend` with them, and no volume blends them. The mask has 61 fields and three bits free.

The two consequences about where effects are drawn and what waits were rewritten on the same date. They had said that effects are drawn in two places, the bloom chain and the tonemap, and that depth of field, motion blur, screen-space reflections, temporal anti-aliasing, lens flares and FXAA waited for motion vectors, a history buffer, a cubemap or a second image; all of those are built.

Amended 2026-11-13. The fog is not part of the block: it is scene data, a `luna-renderer::Fog` component, one per scene, which every view looks through and no volume blends.

Superseded by ADR 0040 in what the settings are: `PostFxSettings` and its override mask are gone. A view's look is ten setting groups, one component each, and a volume marks each setting it changes with an `override_<setting>` bool, written and stored by name. The amendment that put settings added after the mask filled in `RenderSettings` is undone: those that are a view's look are in the groups, and the fog's shadowing is the `Fog`'s. The fold, its order and the volume's box and blend radius stand.
