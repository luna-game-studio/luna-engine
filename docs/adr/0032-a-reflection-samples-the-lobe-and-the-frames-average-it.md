# A reflection samples the surface's lobe once per frame, and the frames average it

Screen-space reflections arrived deterministic: one mirror ray per pixel, marched in 24 steps, with
the banding that a fixed sample leaves. Flax's SSR is stochastic and resolves the noise over frames,
and so is this one now. The unit of sampling is the surface's own GGX lobe, the unit of accumulation
is the frame, and the history is the same kind of image temporal anti-aliasing already keeps.

Three choices follow from that, and each one buys something specific.

- **The sample is drawn from the lobe, not from the mirror.** A pixel reflects along a half-vector
  drawn from the GGX distribution its roughness implies, seeded by the pixel's position and the
  frame index. A smooth surface then reflects almost along the mirror direction — its lobe is narrow
  — while a rough one spreads over the lobe, which is what a rough surface's reflection *is*.
  `reflection_roughness` no longer has to cut rough surfaces off: it is a limit on how wide a lobe
  is worth sampling, not a switch that hides the ones below it.
- **The frames are averaged where the surface was, not where the pixel is.** The resolve reads the
  previous reflection at the position the velocity buffer says this pixel's surface came from, and
  it drops the past as that motion grows past a few pixels. Without reprojection a moving camera
  would smear every reflection into a trail; without the motion cut a surface that swept across
  would keep the reflection of what it swept past.
- **The resolve writes the history and the frame's reflection into the same image.** The two history
  images take turns: this frame reads one and writes the other, so the pass never reads what it
  writes, and what it wrote is simultaneously the next frame's history and this frame's reflection
  for the combine pass. A separate output image would save nothing and cost a full-resolution
  allocation.

`reflection_temporal` is the fraction of the previous frame kept, and 0 is off. Off is the default,
so no frame pays for a history image it did not ask for, and a scene that wants a single still
reflection still gets one — noisy but exact, frame by frame. A camera cut or a resize empties the
history and forces the strength to 0 for the frame that writes it, so the first frame after one
resolves to itself.

## Considered options

- **Keep the deterministic march and blur the result.** Rejected: a blur hides the banding but also
  the reflection, and it cannot be undone by looking at the buffer through the debug view — the
  information was never there. Sampling the lobe and averaging over frames converges to the
  reflection instead of smearing it.
- **Denoise in a separate pass before the composite, with its own history.** Rejected: one more
  full-resolution image and one more pass for a resolve that fits in the one the composite already
  needs, and the composite would then have to choose between two reflection buffers.
- **Temporal accumulation on the lit image instead.** Rejected: temporal anti-aliasing already owns
  that image, and two resolves over one history is how a renderer ends up with a feedback loop.
  Reflections accumulate in the reflection buffer, which is why the two passes were separated.
- **Sample more than once per frame and skip the history.** Rejected as the default: a rough surface
  needs tens of samples to converge, so it trades one kind of cost for a much larger one. It stays
  available by leaving `reflection_temporal` at 0.

## Status

Amended 2026-11-13.

- With `reflection_temporal` at 0 the ray follows the mirror direction, the same one every frame, so the reflection is still. The record said such a scene gets a reflection that is "noisy but exact, frame by frame", and that sampling without the history "stays available by leaving `reflection_temporal` at 0": one sample of the lobe with nothing to average it is noise that never settles, so the lobe is sampled only while the frames are averaged.
- The history is emptied by a camera cut and a resize, and released by any frame drawn without the resolve; a surface that came in from outside the frame keeps only what this frame found.
- The past loses its weight as the pixel's motion in one frame grows from a fiftieth to a fifth of the view's height, the rule temporal anti-aliasing uses, so a pan keeps averaging. It is clamped to the reflections of the new frame's 3 x 3 neighbourhood, which is what removes the image of something that moved on from a reflector that stood still.
- Where a pixel has no history to use, its sample is mixed with its neighbours' on the same surface, more the rougher the surface is.
- The environment a surface reflects is not the reflection pass's: the lighting pass gives every surface an environment specular term, read along the mirror direction, not along the frame's sample: the sky function itself for a mirror, and for a rougher surface the prefiltered sky, filtered inside a face and between the two mips its roughness lies between, a probe the surface stands in replacing it. It is weighted by the share the surface's BRDF reflects, from an analytic fit, so a metal's reflection takes its colour and a dielectric reflects about 4% head on. The screen-space result replaces that term where it is confident: the pass writes the hit less the environment, times that share and the confidence, and the combine adds it. A ray that finds nothing writes nothing, and `reflections` at 0 leaves the environment term as it is.
- `reflection_roughness` is a limit on the screen-space part, not a switch over a surface's reflection, which the record meant and the code did not do while the environment lived inside the reflection pass: a surface rougher than the limit still reflects the environment, and the confidence falls to zero over the last quarter of the roughness below the limit, so a surface that crosses it does not step. The confidence also falls to zero at `reflection_distance`, so a hit at the reach shows the environment, as the ray that goes on past it does.
- The history holds those differences, which are signed: the clamp bounds each channel between the least and the greatest difference of the 3 x 3 neighbourhood, negatives included, and a pixel whose ray missed holds zero and is averaged and filtered with the rest.
- The step of the march that goes behind a surface is halved five times, and the hit is taken when it is behind the surface by no more than that last stretch and the thickness a surface is taken to have. With `reflection_temporal` at 0 every pixel takes the same steps; the start of the march is jittered only while frames average.
