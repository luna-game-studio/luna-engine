# The sun's casters are culled from the sun's own view

ADR 0030 had the cascades draw the camera's visible triangle list. That list is what the camera
sees, so every caster the camera cannot see cast nothing: geometry outside the view, clusters
facing away from the eye (the cone test, on by default) and objects behind others (occlusion
culling, on by default). A ball lit from the side cast part of its shadow, a different part from
each side, and a pillar behind a wall cast none past it. And since the maps held what the camera
saw, any move of the camera had to redraw all of them. Flax culls the casters of every shadow
view by that view's own frustum (`Renderer/RenderList.cpp`).

**Each camera view runs one more cull chain a frame for its sun, and every cascade draws that
one list.** It is the camera's chain -- instance cull, BVH traversal, cluster cull, finalize,
expand -- with a view block of its own:

- **Its planes are the box around every cascade, open towards the sun.** All cascades are the
  same box turned the same way, so the box around them is each side's farthest plane: four sides
  and the far end, away from the sun. Nothing bounds it towards the sun, since anything between a
  cascade and the sun can shadow what the cascade holds; such a caster is flattened onto the front
  of the cascade's box as before.
- **First pass only, no occlusion, no cone test.** The camera's depth pyramid says nothing about
  what the sun sees, and a cluster facing away from the camera may face the sun.
- **The camera's level-of-detail cut.** The cut is taken from the camera's eye and projection
  scale, as the camera's own chain takes it, so what casts is cut as what receives. A coarse
  fixed level for casters was rejected: caster and receiver would differ by the level's error,
  which shows as acne or as light leaking under a caster. A caster outside the camera's view is
  cut by its distance from the camera's eye.
- **Routing by material, as the camera's chain does.** The opaque range draws with the
  vertex-only pipeline and the cutout range with the one that drops what the cutout drops; a
  blended cluster is not listed, and the view block says so (`extra.z`), so the sun's lists have
  no room for the blended clusters the camera's gather reads.
- **Lists of its own, a quarter of the camera's budgets.** `visible_clusters` and
  `visible_triangles` of the sun's chain hold a quarter of `max_visible_clusters` and
  `max_visible_triangles` (`SUN_LIST_SHARE`): at the default budgets 4 MiB of clusters and 16 MiB
  of triangles, 20 MiB a view, against the camera's 84 MiB. They are transient and exist only in
  a frame that redraws the cascades. The chain shares the camera's node queue and cluster work
  buffers, which are sized by the scene. What does not fit is dropped and counted in
  `render.stats` (`shadow_visible_*`, `shadow_dropped_*`). A quarter is a constant, not a setting:
  no test and no user has needed another.
- **The chain takes a view.** It reads nothing of a cascade but its planes, so a local light's
  tile can run the same chain with the light's own planes and level-of-detail projection.

**The cascades are kept while nothing they were drawn from changed.** The cache compares the
cascades' transforms and lanes (the sun's direction, distance, strength, fade and bias are in
them), the level-of-detail inputs (projection scale and threshold), the maps' side and number,
and whether the frame wrote geometry or a material row. The view block's other fields -- the
camera's own projection, its jitter, the lights, decals and probes -- feed no map. A cascade's box
now snaps its depth to a texel as it already snapped its other two axes, so a camera moving inside
a texel of the finest cascade gives the same transforms, and that frame runs neither the chain nor
the draws.

## Consequences

- A frame that redraws runs the chain once and the cascades draw once each, not twice as they did
  with occlusion culling on: the sun's list has no second pass.
- While the camera stays inside a texel, the kept maps hold casters cut at the level of detail of
  the frame that drew them, and the camera's receivers are cut from where it stands now. Inside one
  texel the two cuts are the same or one level apart on a few clusters.
- The sun's list counts more triangles than the camera's when much of the scene faces away from
  the camera or is hidden from it: 590 thousand against 255 thousand for a field of 400 balls seen
  at a fine cut. A view drawn into a texture with shadows runs its own chain and holds its own
  lists.
- The spot light's map still draws the camera's list (with its second pass under occlusion
  culling) until the local-light atlas gives each tile a chain of its own.
- Dynamic meshes and strands are in no cluster list, and cast nothing either way.

## Status

Supersedes ADR 0030's casters: the cascades draw the sun's own list, not the camera's. The fit to
the camera's view, the slope-scaled bias and drawing both faces stand, as ADR 0033 and ADR 0036
amended them.

Superseded in part by ADR 0038: a spot's casters are culled from the spot's own view, by the same chain with the light's view block, into a tile of the shadow atlas; the spot no longer draws the camera's list.
