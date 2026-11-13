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

Amended 2026-11-12.

- With `reflection_temporal` at 0 the ray follows the mirror direction, the same one every frame, so the reflection is still. The record said such a scene gets a reflection that is "noisy but exact, frame by frame", and that sampling without the history "stays available by leaving `reflection_temporal` at 0": one sample of the lobe with nothing to average it is noise that never settles, so the lobe is sampled only while the frames are averaged.
- The history is emptied by a camera cut, a resize, and any frame drawn without the resolve; a surface that came in from outside the frame keeps only what this frame found.
- A ray that finds nothing on screen reads the sky: the sky function itself for a mirror, and for a rougher surface the prefiltered sky at the mip its roughness stands for. A probe the surface stands in replaces that.
- Still absent: a spatial denoise, a clamp of the history against the new frame's neighbourhood, and refinement of a hit between two steps of the march.
