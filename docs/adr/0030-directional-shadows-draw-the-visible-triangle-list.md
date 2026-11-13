# Directional shadows draw the frame's own visible triangle list

A view whose settings ask for shadows draws a 2048² `Depth32Float` map from the first directional
light with the triangles the raster pass has already been given, and the lighting pass tests the sun
against it.

Two things make this the small change. First, the map's casters are the frame's visible triangle
list: the geometry has already been culled, clustered and deduplicated by the cull passes, so the
shadow pass reuses the same storage buffers, the same indirect draw records and the same
vertex-pulling shader shape as the raster pass, and a vertex shader that differs only in the matrix
it multiplies by. A second, shadow-specific culling path would be a second copy of the whole cull
pipeline to keep in step. The cost is that anything the camera cannot see casts no shadow. Flax does not pay it: it
culls the casters of every shadow view by that view's frustum, not the camera's (see Status).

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
  point-light shadow cubes. (ADR 0033 made it four cascades.)
- The debug overlay keeps its own map, fitted to its own casters, because it is a debug tool that
  must not disturb what the scene draws. A view that asks for both reads the scene's map; the
  overlay's casters then cast no shadow.

## Status

Superseded by ADR 0037 in its casters: the cascades draw a list the sun's own cull chain builds against the box around them, not the camera's visible list, so a caster the camera cannot see casts; the cascades are kept while the camera moves inside a texel. The spot's map still draws the camera's list.

Superseded in part by ADR 0033: the one map became four cascades. Drawing the frame's visible triangle list, fitting to the camera's frustum, the slope-scaled bias and drawing both faces stand.

Amended 2026-11-12.

- The decision was made on a false premise, and its cost was not known when it was made. The record then justified drawing the camera's list with "which is what the reference engines do anyway (Flax and Unreal both cull casters against the light's view, so the difference is a frustum-sized box of missed casters, not a class of missing shadows)". Culling against the light's view keeps the casters the camera cannot see; drawing the camera's visible list loses all of them: geometry outside the view frustum, clusters facing away from the eye and objects hidden behind others. That is a class of missing shadows, and no option that keeps those casters was weighed. Flax culls every cascade, spot map and cube face as a view of its own, by that view's frustum; Unreal's documentation says so only of virtual shadow maps.
- The second reason given does not hold either. A cull per light view is not a second copy of the cull pipeline: the same chain runs for another view with no shader change (its first pass alone, with that view's planes and without the depth pyramid). What it costs is that view's compute passes and lists: 16 MiB of visible clusters and 64 MiB of visible triangles at the default budgets.
- Dynamic meshes and strands are in no cluster list, so they cast no shadow, and a cull per light view would not give them one: they need a depth draw of their own.
- The shadow passes read no material, so see-through surfaces and the cut-out parts of a cutout cast the shadow of the whole triangle.
- The maps are no longer transient: a view keeps its cascade maps between frames, redraws them only when geometry or its view block changed, and holds them only while its shadows are on.
- One spot light casts a shadow from the same visible list, into a map of its own. Point lights cast none.

Amended 2026-11-13: the shadow passes draw the cutout range through a second pipeline that reads the material and drops what is under its cutoff, so a cutout casts the shadow of what is drawn of it. The opaque range keeps the pipeline with no fragment stage.

Superseded by ADR 0038 for the spot: a spot draws a list culled from its own view, into a tile of the local lights' shadow atlas.
