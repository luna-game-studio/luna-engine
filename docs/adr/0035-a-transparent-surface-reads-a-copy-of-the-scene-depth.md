# A transparent surface reads a copy of the scene depth

The forward pass shades the see-through surfaces the deferred path discards, and it wants the same
ambient occlusion the deferred path gets. Screen-space occlusion has to answer one question per tap:
is something nearer than this point? It answers it by reconstructing the surface at the tap's screen
position from the depth buffer and comparing distances. That works for an opaque pixel because the
depth buffer holds the surface being shaded. A transparent fragment is not in it at all, so the taps
compare against whatever opaque geometry lies behind the glass — which is not nearer, and correctly
occludes nothing.

**The occlusion itself needs no change.** `ssao` takes the fragment's own world position as a
parameter and reads the depth buffer only at the taps, so it never assumes the fragment is in it. What
it was missing was a depth buffer it could read while the pass draws against another one.

**A pass may not bind the depth it attaches**, even if the shader reads none of it — the render graph
rejects it as `ShaderRead` and `DepthRead` on one texture. So a transfer pass copies the depth first,
the copy is what the fragment stage samples, and the pass still draws against the real attachment. The
copy is built only when `ambient_occlusion` is above zero; otherwise the binding names a 1 x 1
placeholder and one pipeline serves both frames.

Three consequences fall out.

- **The depth format had to exist as a scene resource.** `GpuTexture` had no depth format and the
  sampler gate that decides whether a texture fits its declared sample type had no depth arm, so
  nothing could author or bind a depth texture. Both are part of this decision rather than of the copy.
- **The copy sits beside the four cascade maps**, after them. Names do not depend on
  binding numbers, so the lighting pass's shadow parts are reused unchanged: the maps are sampled
  depths too, and the fragment stage already had room for one more.
- **What it can see is what is opaque and near.** A glass bowl darkens around the opaque ball resting
  in it and not around anything behind it, because only the ball is in the depth buffer. That is the
  effect being correct, and it is why the test that measures it is a bowl with a ball in it rather
  than the first scenes tried, which put the eye inside the sphere and measured nothing.

## Status

Amended 2026-11-12.

- The shader part this record named `SCENE_SHADOWED` was split into `SCENE_SHADOW_MAPS`, the four declarations, and `CASCADE_BODIES`, the functions that read them. The forward pass includes both.
- The depth copy is bound at 15: the cascade maps are at 9 to 12, the light list at 13 and the post-process block at 14.
- The forward pass takes a second copy for the same reason. A pass may not read the colour it attaches either, so a transfer pass copies the lit image before the pass draws, and a distorting surface reads that copy, bound at 16.

Superseded in part 2026-11-13 (#374, #372).

- A see-through surface takes no screen-space ambient occlusion: occlusion is a pass of its own over the opaque surfaces' depth and normals, and a surface that is not in that depth would only be darkened by what lies behind it. The forward pass no longer calls `ssao`, and the depth copy, its transfer pass and its binding are gone.
- "A pass may not bind the depth it attaches" is the render graph's own rule (it refuses one texture as `ShaderRead` and `DepthRead` in one pass), not a limit of Vulkan or WebGPU. No pass needs it lifted now, so the graph keeps it.
- The copy of the lit image a distorting surface reads stays, for the reason given above for colour.
