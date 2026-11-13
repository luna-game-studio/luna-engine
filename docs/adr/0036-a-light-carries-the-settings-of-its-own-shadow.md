# A light carries the settings of its own shadow

A shadow is made by one light, and everything that says what it looks like was kept somewhere
else. `shadow_strength`, `shadow_distance` and `shadow_bias` were fields of `PostFxSettings`,
blended per view by post-process volumes; `shadow_blend` was a `RenderSettings` field. One
strength and one bias served the sun and the spot, no light said whether it cast, and
`shadow_strength` started at 0, so a scene with a sun had no shadow until that field was found in
the post-process block. Flax keeps the strength, the bias, the distance and the fade on the light
(`Light.h`, `DirectionalLight.h`) and only the quality in the project's settings.

**The light's components hold them.** `DirectionalLight` and `SpotLight`, the two kinds that cast
today, each have `cast_shadows`, `shadow_strength` and `shadow_bias`. The directional light also
has `shadow_distance`, `shadow_fade` (the share of that distance the shadow fades out over, which
was a constant tenth) and `shadow_blend`. `PostFxSettings` has no shadow field and `RenderSettings`
no `shadow_blend`. Nothing reads the old places: scenes, scripts and the glTF import set the
light.

**A light casts as it comes.** `cast_shadows` is on and `shadow_strength` is 1 in the components'
defaults, which are also what a scene file or a script that leaves the fields out gets. A light
casts a shadow when `cast_shadows` is on and its strength is above 0; either one turns it off.

Six more decisions travel with the move.

- **A post-process volume does not blend shadows.** A volume changes how a view looks from where
  its eye stands. A shadow that changed strength as the camera crossed a box would be the light
  changing, seen from one view only. The override mask of `PostFxSettings` is 61 bits wide again.
- **The map size and the cascade count are `RenderSettings`.** `shadow_map_size` (2048) and
  `shadow_cascades` (4, from 1 to 4) are what the frame may spend, not what a light looks like, so
  they are the renderer's, the same for every light. Each cascade still ends at half of where the
  next one ends, whatever the count. The view block and the lighting keep four places: the places
  past the last cascade repeat it, its transform and its map, so no shader knows the count.
- **A view into a texture holds smaller maps.** Its cascade maps are the smaller of
  `shadow_map_size` and twice the texture's longer side, rounded up to a power of two. A cascade's
  map is between one and one and a half times as wide as the view is at the far end of the
  cascade's range, so at twice the view's pixels a map texel is about as wide as a pixel of the
  view where the cascade's range starts and narrower from there on: a larger map holds detail the
  view has no pixels to show. The main view takes the setting as it is. No view carries a field
  for it: the rule needs nothing a view does not already know.
- **The light's record is 64 bytes.** A fourth `vec4` joins the three: the spot's inner cosine has
  no free lane in 48 bytes (the kind, the range and the outer cosine take the spare ones). The
  shadow's strength and bias ride in the same `vec4`, and a directional light, which has no cone,
  keeps its distance, fade and blend in the cone's lanes. The record reserves nothing for a
  shadow atlas; the atlas adds what it needs when it exists.
- **Both aimed lights shine down their entity's −Z.** `DirectionalLight::direction` was a world
  direction and `SpotLight::direction` one in the entity's frame. Neither field exists: the
  entity's rotation aims the light, as it aims a camera, and as a glTF light's node aims it. A
  directional light on an entity with no pose shines down the world's −Z. A spot has an
  `inner_angle` beside its `outer_angle`; the light is whole inside the inner one and falls off to
  the outer one, so the glTF default of 0 falls off across the whole cone.
- **The sun is chosen by a rule in two parts.** The sun is the brightest directional light,
  whatever its shadow settings, and of two as bright the one with the lower entity id; brightness
  is the luminance of the colour times the illuminance. The cascades are drawn for the sun only,
  and only while it casts (`cast_shadows` on and `shadow_strength` above 0): there is one
  shadowing sun and it is the sun, so a sun that casts none leaves the frame without cascades and
  no dimmer directional light casts in its place. That one light is the sun everywhere: the sky,
  the fog and the lens flare follow it, because a sky lit from one direction over shadows cast
  from another is two suns, and turning a shadow off does not move the sun in the sky. The list
  keeps it at its head, where the shaders already look. The one spot whose shadow a frame draws
  is the brightest of the spots that cast, by the same order.

The view block's lanes are named for what they hold: `spot_shadow_light`, `decal_count`,
`probe_count` and `sky_switches` are four words of their own, where the last three rode in lanes
of a vector named for the first and of `extra`.

## Considered options

- **Keep the settings in the post-process block and add per-light multipliers.** Rejected: two
  places decide one number, and the block's default of 0 still hides every shadow.
- **A per-view field for the cascade map size.** Rejected while the target's own size answers it:
  a field would be one more thing to set for every render target, and the rule is what anyone
  would set it to.
- **The cascade count and the split fractions on the directional light, as Flax has them.**
  Rejected for now: one light casts cascades, so a count on the light and a count in the settings
  say the same thing, and the count decides how many maps a view allocates, which is a budget.
  The split stays the fixed halving ADR 0033 argues for.
- **Keep `direction` and add a rotation on top.** Rejected: two ways to aim one light, in two
  different frames for the two kinds, is the defect.
- **The sun is the first directional light.** Rejected: the list is a dense array that moves its
  last entry into a removed one's place, so "first" changes when an unrelated light is removed.
- **The brightest directional light that casts is the sun.** Rejected: the sky's sun would then
  depend on shadow settings, and turning a bright sun's shadow off would hand the sky, the fog and
  the lens flare to a dimmer light from another direction.
- **A sun index in the view block instead of the head of the list.** Not needed: the list already
  reorders itself on a change, and every shader that asks reads entry 0.

## Consequences

- A sun or a spot spawned with nothing but a colour casts a shadow, and the frame pays for it:
  the cascade maps of a view and their passes exist as soon as a directional light does. A light
  that should not cast says so with `cast_shadows`.
- A scene that had two directional lights may have another sun than before: the brighter of the
  two, not the one spawned first.
- A scene whose brightest directional light casts no shadow has no cascades, however many dimmer
  directional lights cast: to shadow from one of them, it has to be the brightest.
- With fewer than four cascades the lighting still declares four maps; the repeated ones cost a
  binding each and no memory.
- More than one shadowing sun or spot, point-light shadows and the atlas are not decided here.

## Status

Supersedes, in ADR 0033: the fixed count of four cascades, which is `RenderSettings::shadow_cascades`
(1 to 4, four by default, each still ending at half of where the next one ends);
`RenderSettings::shadow_blend`, which is `DirectionalLight::shadow_blend`; and `shadow_distance` as
a post-process setting, which is `DirectionalLight::shadow_distance`. The halving split, the fit,
the choice of a cascade by distance from the eye and one entry point per cascade stand.

Supersedes, in ADR 0029: the shadow fields of the post-process block, and with them the claim that
its override mask is full.

Superseded in part by ADR 0038: spots that cast hold tiles of one shadow atlas, eight at once, ranked by how large their reach looks from the nearest view; no single shadowing spot is chosen. The fourth lane of the record's shadow vector carries the light's tile.
