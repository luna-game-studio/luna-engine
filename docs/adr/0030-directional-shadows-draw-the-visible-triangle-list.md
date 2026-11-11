# Directional shadows draw the frame's own visible triangle list

A view whose settings ask for shadows draws a 2048² `Depth32Float` map from the first directional
light with the triangles the raster pass has already been given, and the lighting pass tests the sun
against it.

Two things make this the small change. First, the map's casters are the frame's visible triangle
list: the geometry has already been culled, clustered and deduplicated by the cull passes, so the
shadow pass reuses the same storage buffers, the same indirect draw records and the same
vertex-pulling shader shape as the raster pass, and a vertex shader that differs only in the matrix
it multiplies by. A second, shadow-specific culling path would be a second copy of the whole cull
pipeline to keep in step. The cost is that anything the camera cannot see casts no shadow, which is
what the reference engines do anyway (Flax and Unreal both cull casters against the light's view, so
the difference is a frustum-sized box of missed casters, not a class of missing shadows).

Second, the map is fitted to the camera's frustum rather than to its casters. Fitting to casters
gives a sharper map, but it has to be recomputed from caster bounds every frame and it makes the
map's extent — and therefore the depth bias that keeps a surface from shadowing itself — depend on
what is on screen. Fitting to the frustum keeps that extent stable while the camera moves, so a
fixed bias in metres is enough, and `shadow_distance` becomes a setting the artist can reason about.

## Consequences

- The depth bias has to be slope-scaled. `scene_shadow_from_world`'s third row is linear in world
  space, so one world unit of offset along it is that row's length, and one texel's worth of offset
  is that length divided by |cos| of the angle between the normal and the light. Without the cosine
  the terminator of a sphere stripes with self-shadow acne in a frustum-fitted map.
- Both faces are drawn into the map. Culling front faces would store the far side of a closed mesh,
  and a lit front face would always pass the compare: nothing would ever be shadowed. The nearest
  surface has to win the depth test, which is what drawing every face gives.
- One cascade, and the first directional light only. That is one setting's worth of control; more
  cascades (or a shadow atlas across lights) fit the same shape but are a later slice, as is
  point-light shadow cubes.
- The debug overlay keeps its own map, fitted to its own casters, because it is a debug tool that
  must not disturb what the scene draws. A view that asks for both reads the scene's map; the
  overlay's casters then cast no shadow.
