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
- The morphological antialias (`antialiasing` 3) reads by pixel index like FXAA and stays on the frame's side of the seam with it.
- An output pixel's centre maps to the same place in the source, so the scaled image stays where it was drawn.

Amended 2026-11-13.

- Sharpening is this pass's alone, with one filter at every render scale. A frame drawn at the target's own size with `sharpen` above 0 records the pass too, each pixel reading its own texel, and the tonemap sharpens nothing: a `render_scale` that crosses 1.0 keeps the same sharpening on both sides.
- The debug overlay and the `overlay` slot draw into the frame-sized image, with the frame's depth, before this pass. The order is tonemap, antialiasing, overlay, scale-up, UI.
- "A game chooses it per frame as the load changes" overstates what a change costs. A new scale is a new frame size, which re-creates the view's images and drops the temporal histories (antialiasing, reflections) for that frame, so a scale that moves every frame has no history to resolve against.
- "It needs jittered history and motion vectors at the frame's resolution" is not what keeps a temporal scale-up out: `antialiasing` 2 has both. What it lacks is a history at the target's size and a resolve that resamples the frame into it. Flax's default places the scale-up there, inside temporal antialiasing; this renderer's is the spatial one after it.
