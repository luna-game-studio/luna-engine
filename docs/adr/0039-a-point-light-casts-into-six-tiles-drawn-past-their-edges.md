# A point light casts into six tiles drawn past their edges

No point light cast a shadow. ADR 0038 cut the local lights' atlas into eight tiles, four across
and two down, so that a point light's six faces would fit as a block of three by two; earlier
attempts at one octahedral map per point light landed nothing. Flax draws a point light into six
tiles of its atlas, one cube face each, and filters each lookup inside its face
(`ShadowsPass.cpp`).

**A point light takes a block of six tiles, one face down each axis.** The faces look down +X, −X,
+Y, −Y, +Z and −Z, left to right along the block's top row and then its bottom one, each from the
light out to its range, framed as a spot's tile is framed down its axis. The record carries the
block's first tile in the lane where a spot carries its tile, so nothing more is stored: the lookup
takes the face from the dominant axis of the direction from the light, the face's tile from its
place in the block, and the face's projection from the axis. Each face is a tile with a view block
and a cull chain of its own, drawn through the one entry point every tile uses, and kept by the
rule every tile is kept by.

**The faces are drawn four texels past a quarter turn, so the filter never reads past its own
tile.** The 4 x 4 filter reads two texels beyond the one a surface falls in, and at a tile's edge
it clamps. Each face is drawn as wide as a quarter turn plus four texels on every side, and the
lookup picks the face from the surface's own direction, so every one of its sixteen taps lies in
the face's tile, and what lies past the seam is there, drawn from the same light. Measured with a
shadow edge crossing the seam between the faces looking down and along +X at 45°, in a frame where
a pixel is a quarter of a texel and the sky is black: the largest step between neighbouring pixels
along a row is 45 of 765 at the seam and 48 beside it, where each face's own filter makes the
steps; with the faces drawn exactly a quarter turn wide it is 72 at the seam.

**The budget stays eight tiles, and points and spots share one ranking.** Down the ranking, each
light is in while the atlas has as many tiles left as it takes, so one point light and two spots,
or eight spots, cast at once. A point light that is in but finds no free block is left out and
counted, and the ranking is walked again without it, so the lights below it still take tiles.
Holders keep their tiles; a newcomer spot takes a free tile from the first column, then the last,
then those between, and a point light the free block furthest right, so spots leave a block free.

## Considered options

- **Each tap finds its own face.** Rejected: it answers the same seam with a face choice and a
  projection for each of sixteen taps, where the guard band costs one of each and eight of the 1024
  texels across a face, and the guard band shows no step at the seam.
- **One octahedral map per point light.** Rejected: earlier attempts landed nothing, and a tile of
  the atlas already has a cull chain, a cache and a lookup that six faces reuse.
- **A larger atlas, or tiles sized by how large a light looks, so more point lights cast.** Not
  now: a stated budget keeps a frame's cost known, and the step is there when a scene needs more.
- **Moving a spot's tile to make room for a block.** Not now: a holder keeps its tiles so their
  depth stays good, and spots fill the outer columns first, so a block is blocked only when spots
  were left in both outer columns by others leaving.

## Consequences

- A point light casts every way around it, opaque and see-through surfaces alike, and takes six
  tile passes when it moves; a still frame draws none.
- A second point light, or a point light beside three spots that rank above it, casts nothing and
  is counted in `shadow_casters_left_out`.
- Two spots left in the first and last columns keep a point light out while six tiles are free,
  until one of them leaves.
- `PointLight` carries `cast_shadows`, `shadow_strength` and `shadow_bias`, on by default as a
  spot's are.

## Status

Supersedes, in ADR 0038, the consequence that point lights cast nothing, and its rule that a
newcomer takes the lowest free tile.
