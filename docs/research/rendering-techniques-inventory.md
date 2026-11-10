# Research: the rendering technique families, benchmarked against Flax and Unreal

Question (map "the rest of Flax's post-process groups", re-scoped by the human: "要实现的渲染类技术种类对标"): which *kinds* of rendering technique do the reference engines ship, which of them does luna render today, and for each gap what it actually takes.

The unit here is the **technique family**, not the effect: a family is a kind of work with its own passes, its own data and its own place in the frame. A family luna has no pass for cannot be faked by a settings field.

## Sources

| Source | Version | Short name |
|---|---|---|
| Flax Engine source | `master` = commit `24fdd2c64aa4` (2026-11-08) | `F` = https://github.com/FlaxEngine/FlaxEngine/blob/master/Source |
| Flax renderer pass list | `Source/Engine/Renderer/Renderer.cpp:83-104` | `F/passes` |
| Flax manual, post effects | site as read 2026-11 | https://docs.flaxengine.com/manual/graphics/post-effects/index.html |
| Unreal Engine 5.8, post process effects | UE 5.8 | `U` = https://dev.epicgames.com/documentation/en-us/unreal-engine/post-process-effects-in-unreal-engine |
| luna's own design docs | this repo | `docs/design/renderer.md`, `docs/design/virtual-geometry-runtime.md` |

## Flax's families, in the order its renderer runs them

`F/passes` registers: `GBufferPass`, `ShadowsPass`, `LightPass`, `ForwardPass`,
`ReflectionsPass`, `ScreenSpaceReflectionsPass`, `AmbientOcclusionPass`, `DepthOfFieldPass`,
`ColorGradingPass`, `VolumetricFogPass`, `EyeAdaptationPass`, `PostProcessingPass`,
`MotionBlurPass`, `MultiScaler`, `FXAA`, `TAA`, `SMAA`, `HistogramPass`,
`GlobalSignDistanceFieldPass`, `GlobalSurfaceAtlasPass`, `DynamicDiffuseGlobalIlluminationPass`.
Unreal's equivalents are named in the fourth column where they differ.

| # | Family | Flax techniques (`F/…`) | Unreal equivalent | luna today |
|---|---|---|---|---|
| 1 | Geometry / rasterization | deferred G-buffer, forward pass for transparent and forward materials, terrain, skinned meshes, instancing (`Renderer/GBufferPass.cpp`, `ForwardPass.cpp`) | Nanite + base pass + forward translucency | **yes**, different shape: virtual geometry clusters into a visibility buffer, one raster pass (`docs/design/virtual-geometry-runtime.md`) |
| 2 | Level of detail | model LODs, per-object | Nanite's cluster DAG, HLOD | **yes**: per-cluster LOD cut on the GPU by screen error |
| 3 | Visibility / culling | frustum, distance, hardware + HZB occlusion (`Renderer/Culling/`) | HZB, per-primitive GPU culling | **yes**: instance/BVH/cluster culling with two-pass HZB occlusion |
| 4 | Shadows | `ShadowsPass`: directional CSM, point/spot, static caching, distance-field shadows | CSM, VSM, ray-traced | **no** for the lit scene (`docs/design/renderer.md`: "The renderer has no shadow maps of its own"); only the debug overlay owns a small map for its own casters |
| 5 | Direct lighting | `LightPass`: directional/point/spot, IES profiles, BRDF, clustered light lists (`Lighting/LightPass.cpp`, `Lighting/BRDF.hlsl`) | deferred lighting, clustered | **yes**, simpler: one flat loop over every light per pixel |
| 6 | Ambient / indirect | sky light, environment probes, lightmaps, surface atlas, DDGI (`GI/`, `Reflections/`) | Lumen, SSGI, lightmaps | **a constant**: `AMBIENT = 0.03` times albedo |
| 7 | Reflections | `ReflectionsPass` (probe cubemaps), `ScreenSpaceReflectionsPass` (`Reflections/SSR.hlsl`) | Lumen reflections, SSR, reflection captures | **no** |
| 8 | Ambient occlusion | `AmbientOcclusionPass` (`Lighting/SSAO.shader`) | SSAO/GTAO, RTAO | **no** |
| 9 | Atmosphere, sky, fog | `AtmospherePreCompute`, `Sky.shader`, `VolumetricFogPass`, `ExponentialHeightFog.hlsl`, `Fog.shader` (`Lighting/`) | sky atmosphere, height fog, volumetric fog/clouds | **a constant sky colour** (`SKY = [0.30, 0.50, 0.85]`) |
| 10 | Transparency / translucency | `ForwardPass` with the translucency lighting modes, distortion | forward translucency, order-independent | **no** (dynamic meshes and strands are opaque) |
| 11 | Decals | deferred decals in the forward/deferred passes | deferred decals, DBuffer | **no** |
| 12 | Anti-aliasing | `FXAA`, `SMAA`, `TAA` + CAS sharpening (`AntiAliasing/`) | TSR, TAA, FXAA, MSAA | **no** (the nearest-neighbour upscale of a fixed-resolution frame aliases) |
| 13 | Upscaling | `MultiScaler`, `RenderingUpscaleLocation` | TSR, DLSS/FSR/XeSS | **no** (render scale is not exposed) |
| 14 | Post-processing | bloom, tone mapping, colour grading, eye adaptation, camera artifacts, lens flares, DoF, motion blur (`PostFX/`) | the same under post process volumes | **partly**: bloom, exposure, tone mapping modes, master-range grading, vignette — the rest is what this map's tickets add |
| 15 | Motion | motion vectors, `MotionBlurPass`, TAA reprojection | velocity pass | **no** |
| 16 | Debug / editor views | debug view modes, quad overdraw, complexity, LOD preview | show flags, buffer visualization | **yes**: five debug views; no profiler-style views |

## Where the gap is, ranked by what a viewer notices

1. **Shadows** (#4). Nothing in the lit scene casts one, so every object floats. One directional map fitted to the view, PCF in the lighting pass, reusing the culling the frame already does, is the smallest honest version.
2. **Atmosphere** (#9). The sky is one constant colour and there is no fog, so distance reads as depth only through LOD. Height + distance fog is a few lines in the lighting pass; a sky gradient with a sun term is a few more.
3. **Indirect light** (#6). A single ambient constant is why surfaces facing away from the sun look flat; AO (#8) and reflections (#7) are only meaningful once there is an indirect term for them to modulate, which is why this map rules them out rather than shipping invisible effects.
4. **Anti-aliasing** (#12). FXAA needs no history and no motion vectors — one image pass over the tonemapped frame, plus a second image because the tonemap writes the persistent output.
5. **The rest of post-processing** (#14): tonal-range grading, film grain, chromatic aberration, screen fade, eye adaptation, DoF, motion blur.
6. **Transparency, decals, particles, terrain, water** (#10, #11): each is a family with its own pass and its own data, and none is a variation of a pass luna has.

## What this map takes

- The post-processing remainder that fits the current frame (#239–#243): tonal-range grading, the remaining camera artifacts, eye adaptation, FXAA, depth of field.
- **Atmosphere** as the next family with a pass of its own: height and distance fog in the lighting pass, then a sky with a sun term.
- Shadows as the family after that: one directional cascade fitted to the view, sampled with PCF, and the culling the frame already performs.
- Ambient occlusion, reflections, GI, transparency, decals, motion blur, TAA/SMAA, upscaling and lens flares stay out with the reason each one waits on a family above it — mostly #6, which is a subsystem, not a pass.
