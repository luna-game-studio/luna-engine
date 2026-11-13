# Indirect light is an irradiance term in the lighting pass, and ambient occlusion multiplies it

A lit pixel's colour is the sum of direct light and indirect light. luna's lighting pass has had
only a constant: `AMBIENT * albedo`, with `AMBIENT = 0.03`. Indirect light becomes one function,
`indirect(normal)`, that returns the irradiance a surface receives from the rest of the scene, and
everything that supplies or removes indirect light plugs into that function.

Three things follow from choosing the lighting pass as the home.

- **A sky ambient term replaces the constant.** The view already carries its sky colour, so the
  cheapest correct indirect light is already on the GPU: a hemisphere tinted sky-up and
  ground-down, scaled by `sky_ambient`. Its default is picked so the total flux matches the constant
  it replaces, which keeps every existing frame in the same exposure range while making what
  indirect light *is* visible for the first time: things facing the sky are lit bluer than things
  facing the ground.
- **Ambient occlusion multiplies that term.** AO is a screen-space estimate of how much of the
  hemisphere a pixel can see. It is meaningless applied to direct light and invisible applied to
  nothing, so it needs exactly the term above: `indirect(normal) * ao`. AO therefore arrives as a
  function of the lighting pass that estimates an occlusion factor from the depth and normal the
  G-buffer already has, and the pass multiplies the indirect term by it. No new geometry data, no new buffers on the
  cluster side.
- **Reflections and a prefiltered sky are later bodies of the same function.** A sky cubemap
  replaces `indirect`'s body with a texture fetch, and screen-space reflections add a term inside
  it; neither changes a call site. Both are deferred for reasons that already exist elsewhere in the
  renderer: a prefiltered sky needs the cubemap path the engine does not have (the same missing
  piece lens flares wait for), and screen-space reflections without motion vectors and a history
  buffer are noisy in a way that looks worse than no reflections, which is the family after this
  one.

## Considered options

- **A constant plus AO** (keep `0.03`, multiply it by AO): rejected. It makes AO visible but keeps
  indirect light a flat number, so a red wall lights nothing next to it and the sky's colour never
  reaches the scene. The whole point of the family is that indirect light has a colour and a
  direction.
- **Screen-space GI now**: rejected for the same reason as screen-space reflections — it is a noisy,
  ray-marched estimate that needs denoising and temporal accumulation to look like anything, and both
  of those need the motion-vector family. It is the third body of `indirect`, not the first.
- **A separate indirect-light pass writing its own texture**: rejected. The lighting pass is the only
  consumer, it runs per pixel already, and a texture would add a resource and a barrier to save a
  handful of ALU per pixel.
- **Light probes / irradiance volumes**: not rejected, just not first. They are how Flax and Unreal
  get indirect light that responds to the *scene* rather than to one global colour, and they belong
  behind the same seam.

## Consequences

- `sky_ambient` is a `PostFxSettings` field like the rest, so a volume can change the indirect light
  per view; 0 turns it off and leaves emissive as the only unlit source.
- The ground half of the hemisphere reuses `fog_color` rather than adding a second colour field: the
  atmosphere's colour is the closest thing the block already has to "what is down there", and one
  setting fewer is one fewer thing to keep consistent.
- Tests that pinned an ambient-only pixel's exact value move with the term they measure; tests that
  compare a lit pixel against a shadowed one, or off against on, do not.

## Status

Amended 2026-11-12.

- Ambient occlusion is not a pass, as the second point first said: `ssao` is a function the lighting pass calls, reading the depth texture that pass already binds. The reason the third considered option gives against a separate indirect-light pass applies to it too.
- The bodies the third point deferred have arrived, in a different shape. The prefiltered sky is `indirect`'s sky source: its coarsest mip, a hemisphere of sky around each cube face's axis, mixed over the three faces the normal leans towards, replaces the flat sky colour. A probe the surface stands in replaces the term by its coverage, scaled by `sky_ambient` as the sky is. Screen-space reflections are passes of their own after the lighting pass, not a term inside `indirect` (ADR 0032).
- Indirect light is two terms, not one: beside the irradiance `indirect` returns, which the surface scatters, the lighting pass adds the environment specular, the sky (or a probe) along the mirror direction weighted by an analytic environment BRDF, and the scattered share loses what the surface reflects and, for a metal, all of it. Both are scaled by `sky_ambient` and multiplied by the occlusion. Screen-space reflections replace the environment specular where they are confident (ADR 0032).
- Baked light (`Material::lightmap_tex`) does not go through `indirect`: it is added with the emissive radiance, after the occlusion, because the bake already counted what reached the surface.

Amended 2026-11-13.

- Indirect light is one function for every surface, not for the lighting pass alone: `indirect(normal)` is what the lighting pass, the forward pass (see-through surfaces) and the strands pass (hair) each call, and each binds the prefiltered sky it reads.
- There is no strength. The sky lights at the radiance it is drawn with: `sky_ambient` is removed, and so a mirror under any sky shows that sky as it is drawn, and a black sky turns indirect light off. The default exposure is set so a sunlit wall under the default sky reads what it read when the term was 6 % of the sky's radiance.
- The ground half no longer reuses `fog_color`, as the second consequence said: the ground bounces a fraction of the irradiance the sky sends straight down, so a fog colour, with fog on or off, tints nothing it does not fog.
- The sky the term reads is a `Sky` component with its own colours, atmosphere and clouds, not the view's constant colour.
