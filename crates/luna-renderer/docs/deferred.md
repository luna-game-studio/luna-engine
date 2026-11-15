+++
id = "op.render.deferred"
summary = "How a frame is drawn: GPU cluster culling, a visibility buffer, material resolve into a G-buffer, lighting, tonemap."
keywords = [
    "deferred rendering",
    "visibility buffer",
    "gbuffer",
    "pipeline",
    "frame",
    "virtual geometry",
]
refs = [
    "render.stats",
    "luna-renderer::RenderSettings",
    "luna-renderer::BloomSettings",
    "luna-renderer::PostFxVolume",
    "render.screenshot",
    "render.frame.describe",
]
+++

Know what the renderer draws each frame and which switches change it.

1. Spawn `Camera`, `DirectionalLight` / `PointLight` / `SpotLight` and `MeshInstance` entities (with
   `luna-scene::Transform`); meshes are `Mesh` entities, materials `Material` components.
2. Read the frame's counters with `render.stats`: visible clusters and triangles, culled clusters,
   uploads.
3. Give the frame a look with the post-process setting groups on the `luna.renderer` singleton
   (`luna-renderer::BloomSettings`, `luna-renderer::ExposureSettings`,
   `luna-renderer::ToneMappingSettings`, `luna-renderer::ColorGradingSettings`,
   `luna-renderer::CameraArtifactsSettings`, `luna-renderer::DepthOfFieldSettings`,
   `luna-renderer::MotionBlurSettings`, `luna-renderer::AntialiasingSettings`,
   `luna-renderer::AmbientOcclusionSettings`, `luna-renderer::ReflectionSettings`) and place
   `luna-renderer::PostFxVolume` boxes holding the groups they change, which blend in where the
   camera stands.
4. Switch what the output shows (`debug_view`: 0 lit, 1 albedo, 2 normal, 3 clusters, 4 lod, 5
   velocity, where grey is still, 6 reflections, what each surface reflects on its own: the
   environment, with what screen-space reflections put in its place, and black on the sky, 7
   cascades, where red rises with the directional-shadow cascade a pixel falls in, 8 depth,
   brightest nearest the eye and black where nothing was drawn, 9 sky, where the left half is its
   finest mip and the right its coarsest, 10 fog, where the fog's own radiance sits before it is
   mixed in, the nearest see-through surface's or strand's where one covers the pixel, and 11 light
   complexity, where red is how many lights a pixel's loop walks and green how many of them reach
   it, each out of 32: the lighting pass's loop, or where a see-through surface or a strand covers
   the pixel the nearest one's own) and tune culling (`lod_threshold_px`, `occlusion`,
   `backface_culling`) by setting `luna-renderer::RenderSettings` on the `luna.renderer` singleton
   with `script.eval`.
5. Save the last frame with `render.screenshot`, or read the compiled render graph with
   `render.frame.describe`.

Every opaque mesh is drawn as clusters of a `luna-vgeo` mesh. Culling runs on the GPU (instances,
then a BVH down to clusters, with the LOD cut, frustum, back-face and two-pass HZB occlusion tests).
Rasterization writes only a visibility buffer (cluster and triangle id) and depth; a compute
material resolve rebuilds each pixel's surface into the G-buffer (`albedo_metal`, `normal_rough`,
`emissive`), a compute lighting pass shades it into HDR, and a tonemap writes the output. Modules
add GPU work as `RenderPass` entities in render slots.

## Example: Show normals, then read the frame's counters

```eval
import { RenderSettings } from "luna.renderer";
luna.registry.set(luna.registry.singleton("luna.renderer"), RenderSettings, { debug_view: 2 });
return luna.invoke("render.stats", {});
```
