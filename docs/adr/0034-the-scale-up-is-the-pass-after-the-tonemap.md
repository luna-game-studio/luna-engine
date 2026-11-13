# The scale-up is the pass after the tonemap

`RenderSettings::render_scale` draws the frame at a fraction of the target's size. Something then has
to make those pixels fill the target, and where that happens decides how much of the renderer has to
know about it.

**The seam is the tonemap's output, and nothing before it changes.** Every pass up to and including
the tonemap reads its sources by pixel index — `textureLoad(hdr, p, 0)` with `p` the fragment's
coordinate. Those lookups only line up when the pass runs at the size the buffers are. So the frame
is drawn at the smaller size end to end and the tonemap writes an intermediate at that same size; one
pass after it reads by normalised coordinate and writes the target at full size. Flax names this
seam `RenderingUpscaleLocation` and makes it a setting, because a temporal upscaler wants to sit on
one side of it and a spatial one on the other.

Two consequences fall out of that and are worth stating.

- **FXAA stays on the frame's side.** It also reads by pixel index, so it runs against the
  frame-sized intermediate and the scale-up is last. The order is tonemap, antialiasing, scale-up.
- **The filter writes itself.** The pass makes its filter weights from `textureLoad`s instead
  of binding a sampler, which keeps it identical on the portable and the bindless paths — a sampler
  has no global array to be rewritten into on the bindless path.

The first attempt at this skipped the seam and read the half-size image with full-size coordinates.
Every pixel came out black: the index ran off the end of the texture and read zero. That is not a
filtering problem and no filtering change fixes it.

## Considered options

- **Scale the lookup inside the tonemap.** Rejected: the fragment's coordinate is in the target's
  pixels and the shader cannot query the target's size, so the ratio would have to ride in a uniform
  for one pass — a worse coupling than one small pass.
- **A fixed small render scale with no setting.** Rejected: the point of the family is that a game
  chooses it per frame as the load changes.
- **A temporal upscaler instead.** Not attempted: it needs jittered history and motion vectors at
  the frame's resolution, which is a different and much larger piece of work.

## Status

Amended 2026-11-12.

- The filter is Catmull-Rom over four texels on each axis, sixteen loads, where this record first described bilinear weights from four. The reason for loads rather than a sampler is unchanged.
- The pass also sharpens, by `RenderSettings::sharpen`, after its filter, limited by the contrast of the source texels around the pixel.
- An output pixel's centre maps to the same place in the source, so the scaled image stays where it was drawn.

Amended 2026-11-13.

- Sharpening is this pass's alone, with one filter at every render scale. A frame drawn at the target's own size with `sharpen` above 0 records the pass too, each pixel reading its own texel, and the tonemap sharpens nothing: a `render_scale` that crosses 1.0 keeps the same sharpening on both sides.
- The debug overlay and the `overlay` slot draw into the frame-sized image, with the frame's depth, before this pass. The order is tonemap, antialiasing, overlay, scale-up, UI.
- "A game chooses it per frame as the load changes" overstates what a change costs. A new scale is a new frame size, which re-creates the view's images and drops the temporal histories (antialiasing, reflections) for that frame, so a scale that moves every frame has no history to resolve against.
- "It needs jittered history and motion vectors at the frame's resolution" is not what keeps a temporal scale-up out: `antialiasing` 2 has both. What it lacks is a history at the target's size and a resolve that resamples the frame into it. Flax's default places the scale-up there, inside temporal antialiasing; this renderer's is the spatial one after it.

Amended 2026-11-13, by the temporal scale-up.

- The pass after the tonemap is the scale-up of a frame that is not resolved over time: `antialiasing` 0 or 1, and every debug view. With `antialiasing` 2 in a lit view the seam is the temporal resolve: its history is the target's size, each frame's jittered samples are taken into the history texels around them by their distance to the texels' centres, and the bloom, the tonemap, the debug overlay and the `overlay` slot work at the target's size. No pass after the tonemap scales such a frame; `upscale` is recorded for it only to sharpen, each pixel reading its own texel. Such a frame also samples its material images at the mip a pixel of the target selects, a bias of the scale's logarithm, so the history gathers texture detail as well as edges. The weights, the sizes and the measurements are in `docs/design/renderer.md`, "The temporal scale-up".
- "Every pass up to and including the tonemap reads its sources by pixel index" at the frame's size holds up to the temporal resolve. After it, what the tonemap reads in a lit view (the resolved image and the bloom chain) is the target's size together, and the tonemap takes its sizes from the image it reads. The G-buffer it reads by pixel index is read in debug views alone, which are never resolved.
- The argument that a temporal upscaler "needs jittered history and motion vectors at the frame's resolution, which is a different and much larger piece of work" did not hold because the temporal resolve had all three: the jitter, the velocity and a reprojected, clamped history. The scale-up added the history's size, the place each frame sample was taken (the texel's centre less the jitter), a weight by distance, a jitter sequence as many times longer as the frame has fewer pixels, and the sizes of the passes after the resolve. It is a change to one shader and to the sizes around it, not a second resolve.
- The argument that "a game chooses it per frame as the load changes" did not hold for the spatial pass under temporal antialiasing, and holds better without it: there a new scale is a new frame size, which re-creates a frame-sized antialiasing history, so a scale that moves every frame resolves against nothing. With the history at the target's size a change of scale keeps the antialiasing history (the reflection history, still the frame's size, is dropped). Nothing moves the scale by itself: there is no controller.
- What the temporal scale-up costs that the spatial one does not: the two history images and the bloom chain at the target's size, and the bloom, the tonemap and the overlay at the target's size: at 3840 × 2160 and 0.5 a frame of the measured scene took 0.93 ms against 0.82 ms with the resolve at the frame's size and 1.18 ms at scale 1; at 1920 × 1080 the difference was within the noise.
