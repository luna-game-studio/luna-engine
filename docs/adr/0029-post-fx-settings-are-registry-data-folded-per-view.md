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
- A frame's cost follows the volumes that changed (change logs) and, per view, the volumes in reach.
  A frame with no volume and no effect at a non-neutral value records exactly the passes it recorded
  before post-processing existed.
- Effects are drawn from the block in two places: a bloom chain between the last `post_process` slot
  pass and the tonemap, and the tonemap itself (exposure, tone mapping mode, grading, vignette). A new
  effect that is not a full-screen pass over `hdr` needs a new decision, not just a field.
- The settings block is where a deferred effect lands once its pass exists. What each waits for is
  written in the design doc: motion vectors and a history buffer for depth of field, motion blur,
  screen-space reflections and temporal anti-aliasing, a 3D LUT path for colour-grading LUTs, a
  cubemap for lens flares, and — for FXAA, which needs none of those — a second full-size image per
  view, since the tonemap writes the persistent output image.
- Grading happens in linear light in the display primaries, without Flax's sRGB→ACEScg round trip, so
  saturated colours grade slightly differently at the edges of the gamut. A LUT pipeline is the place
  to fix that, and it is out of scope for this map.
