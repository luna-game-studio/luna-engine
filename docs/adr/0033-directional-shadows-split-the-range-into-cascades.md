# Directional shadows split the range into four cascades

One shadow map fitted to the whole range has to serve two jobs it cannot both do: be sharp where
the camera's own geometry is, and still reach the hillside behind it. Widening `shadow_distance`
coarsens every texel; narrowing it drops the distance. Cascaded shadow maps are the standard
answer. Flax uses them with a different split: each directional light carries its own cascade
count (four by default) and its own split fractions (0.05, 0.15, 0.5 and 1 of the range by
default, against luna's fixed eighth, quarter, half and whole), and it blends between cascades
only where the project allows it, which is off by default.

The split is the cheapest one that changes what a viewer sees: **four cascades, each the map the
renderer already had**, fitted to an eighth, a quarter, a half and all of the range. Each boundary
is a fraction of the range, so each cascade covers twice the distance of the one before it and is
half as dense. The first is then eight times denser than the single map was, and the last keeps
exactly the density that map gave the whole range — so nothing gets worse, and the near field gets
much better. Two cascades proved the mechanism first and are what this document was written for;
four is the same rule with a longer ladder, and the arithmetic is the only thing that changed.

Four details are load-bearing.

- **The split comes from `shadow_distance`, never from the scene.** Fixed fractions of the range,
  always. A split that followed the geometry would move whenever an object entered or left the
  view, and every cascade boundary would crawl. A fixed fraction is also trivially stable as the
  camera moves, since `shadow_distance` is a setting and not a function of the frame.
- **Each cascade is the same fit, over a slice.** `scene_shadow_view` already derived the frustum's
  corners as rays from the eye, because an infinite reverse projection has no finite far plane. A
  slice is those same rays taken between two distances, so nothing new had to be derived and the
  near plane's own corners are simply the first slice's `from = 0`.
- **The pixel picks its cascade by distance from the eye**, which is what the split is expressed in.
  Expressing the split in the light's depth instead would need a different number per light
  direction and would not match the number the fit was built from.
- **Every cascade draws through its own entry point.** All four matrices ride in the view uniform,
  so no map needs a binding of its own: `shadow_vs`, `shadow_far_vs`, `shadow_c2_vs` and
  `shadow_c3_vs` each project with their own cascade's transform, and each pass sets its own
  pipeline. The alternative, the
  pass swapping a per-cascade uniform between two draws in one command list, is the thing this
  renderer cannot do — a resource's contents are fixed once recording starts. A first attempt that
  put the two transforms behind one uniform drew the far map with the near transform and left
  eleven stray pixels where a real shadow should be.

A pixel is tested against exactly one cascade. That makes the boundary a visible seam where the
density changes — a step of one texel's worth of bias. Blending across it is the ticket after the
cascades themselves.

## Considered options

- **One map with a higher resolution.** Rejected: it buys the same improvement at four times the
  memory for every frame, including frames whose shadows are off, and it still cannot cover a large
  range without going soft at one end.
- **A split that follows the scene's depth distribution.** Rejected: it makes the cascades move as
  the camera looks around, and a shadow that changes density when an object walks past is worse than
  a shadow that is uniformly a little softer than it could be.
- **Per-object shadow maps.** Rejected: the light is directional and the receiver is the ground; the
  fit has to be to the camera's frustum, not to what casts.
- **Four cascades straight away.** Rejected for the first ticket only, and taken since, as the
  second paragraph says: two proved the mechanism with one extra map and one extra pass per raster
  pass, and the first tests that pinned the ordering and the density were written against the
  two-cascade shape.

## Status

Supersedes the single map of ADR 0030.

Amended 2026-11-12. The record was written for two cascades and half the range; three places that still said so were corrected to the four cascades and the fixed fractions the second paragraph describes.

- A pixel is no longer tested against exactly one cascade. Over the last `RenderSettings::shadow_blend` of a cascade's range it is mixed with the next cascade, and a point its own cascade's map does not hold is answered by the next cascade that holds it.
- A cascade's box is drawn around the smallest sphere on the view's axis that holds every visible point between its two splits, measured from the eye as a pixel picks its cascade, and it moves across the light's plane a whole texel at a time. The sphere depends on the range and the lens alone, so a texel keeps its size and its place in the world while the camera moves and turns, and shadow edges do not crawl. A sphere is larger than a box hugging the slice for some suns, so those maps are less dense than a box that changed size with the camera would be.
- Casters standing between a cascade's box and the sun are flattened onto the front of the box instead of being clipped away.
- The maps are kept between frames and redrawn only when geometry or the view block changed, with the temporal jitter left out of that comparison; a view holds them only while its shadows are on.
- `shadow_distance` is never taken as less than 0.8 m.

Superseded in part by ADR 0036. The cascade count is `RenderSettings::shadow_cascades`, from one to four with four the default, each cascade still ending at half of where the next one ends; `shadow_distance` and `shadow_blend` are fields of the directional light, with the rest of a shadow's settings; and the maps' size is `RenderSettings::shadow_map_size`, smaller for a view drawn into a small texture. The split by halving, the fit, the choice of a cascade by distance from the eye and one entry point per cascade stand.

Superseded in part by ADR 0038: that each shadow map needs an entry point of its own holds for the cascades, whose transforms ride in the camera's view block, and not for a shadow view in general. A tile of the local lights' atlas binds a view block of its own and draws through one entry point.
