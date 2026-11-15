+++
id = "luna-renderer::AmbientOcclusionSettings"
summary = "Screen-space ambient occlusion, a post-process setting group."
+++

`ambient_occlusion` (0 off, 1 fully dark in a crevice) is how much of the hemisphere around a surface (whose light comes from `luna-renderer::Sky`) the geometry around a pixel leaves open, measured once a view by a pass of its own from the depth buffer and the normals within `ao_radius` meters (held to a tenth of the frame's height, and fading out where it spans under 2% of it) and filtered over each surface before the lighting reads it; it only ever removes indirect light, and a see-through surface takes none. Read and blended as `luna-renderer::BloomSettings` is.
