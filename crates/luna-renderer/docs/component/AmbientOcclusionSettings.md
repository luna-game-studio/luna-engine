+++
id = "luna-renderer::AmbientOcclusionSettings"
summary = "Screen-space ambient occlusion, a post-process setting group."
+++

`ambient_occlusion` (0 off, 1 the full effect) is the effect's strength: a surface's indirect light (which comes from `luna-renderer::Sky`) is scaled by one less `ambient_occlusion` times the share of the hemisphere around the surface that the geometry around its pixel blocks, so at 1 a surface closed in on every side gets none. That share is measured once a view by a pass of its own from the depth buffer and the normals within `ao_radius` meters (held to a tenth of the frame's height, and fading out where it spans under 2% of it) and filtered over each surface before the lighting reads it; it only ever removes indirect light, and a see-through surface takes none. Read and blended as `luna-renderer::BloomSettings` is.
