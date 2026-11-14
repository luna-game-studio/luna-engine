# Research: the rendering technique families, benchmarked against Flax and Unreal

Question (map "the rest of Flax's post-process groups", re-scoped by the human: "要实现的渲染类技术种类对标"): which *kinds* of rendering technique do the reference engines ship, which of them does luna render today, and for each gap what it actually takes.

The unit here is the **technique family**, not the effect: a family is a kind of work with its own passes, its own data and its own place in the frame. A family luna has no pass for cannot be faked by a settings field.

## Sources

| Source | Version | Short name |
|---|---|---|
| Flax Engine source | `master` = commit `533d9332` (2026-11-12) | `F` = https://github.com/FlaxEngine/FlaxEngine/blob/master/Source |
| Flax renderer pass list | `Source/Engine/Renderer/Renderer.cpp:83-104` (registration), `:681-982` (a frame) | `F/passes` |
| Flax manual, post effects | site as read 2026-11 | https://docs.flaxengine.com/manual/graphics/post-effects/index.html |
| Unreal Engine 5.9 documentation, post process effects and the pages of each feature | UE 5.9, as read 2026-11-13 | `U` = https://dev.epicgames.com/documentation/en-us/unreal-engine/post-process-effects-in-unreal-engine |
| luna's own design docs | this repo | `docs/design/renderer.md`, `docs/design/virtual-geometry-runtime.md` |

## Flax's families

`F/passes` registers: `GBufferPass`, `ShadowsPass`, `LightPass`, `ForwardPass`,
`ReflectionsPass`, `ScreenSpaceReflectionsPass`, `AmbientOcclusionPass`, `DepthOfFieldPass`,
`ColorGradingPass`, `VolumetricFogPass`, `EyeAdaptationPass`, `PostProcessingPass`,
`MotionBlurPass`, `MultiScaler`, `FXAA`, `TAA`, `SMAA`, `HistogramPass`,
`GlobalSignDistanceFieldPass`, `GlobalSurfaceAtlasPass`, `DynamicDiffuseGlobalIlluminationPass`
(and the helpers `BitonicSort` and, in development builds, `QuadOverdrawPass`). That is the order
they are registered in, not the order they run in. A deferred frame runs: the G-buffer with its
decals, motion vectors, ambient occlusion, shadow maps, lights, DDGI, reflections, volumetric fog
and the forward pass; then temporal antialiasing, which is also where the frame is scaled up by
default; depth of field, motion blur, eye adaptation and the rest of post-processing with the
colour-grading table; FXAA or SMAA with sharpening; and last the scale-up when it is set to come
after antialiasing. Unreal's equivalents are named in the fourth column where they differ.

| # | Family | Flax techniques (`F/…`) | Unreal equivalent | luna today |
|---|---|---|---|---|
| 1 | Geometry / rasterization | deferred G-buffer, forward pass for transparent and forward materials, terrain, skinned meshes, instancing (`Renderer/GBufferPass.cpp`, `ForwardPass.cpp`) | Nanite + base pass + forward translucency | **yes**, different shape: virtual geometry clusters rasterised into a visibility buffer, which one compute pass resolves into the G-buffer and another lights (`docs/design/virtual-geometry-runtime.md`); see-through surfaces leave that path for a forward pass (row 10); no terrain and no skinned meshes |
| 2 | Level of detail | model LODs, per-object | Nanite's cluster DAG, HLOD | **yes**: per-cluster LOD cut on the GPU by screen error |
| 3 | Visibility / culling | frustum culling per view and a cull of objects below a size on screen (`Engine/Renderer/RenderList.cpp`); occlusion queries submitted from the G-buffer pass behind `Engine/Renderer/Culling/IOcclusionCulling.h` (a test against a depth pyramid was not found in the files read) | HZB, per-primitive GPU culling | **yes**: instance/BVH/cluster culling with two-pass HZB occlusion; the cluster cull also settles each kept cluster's path by its material -- opaque and cutout clusters into ranges of their own in the visible triangle list, blended ones into the list the transparent gather reads -- so no later stage tells them apart per fragment |
| 4 | Shadows | `ShadowsPass` (`Engine/Renderer/Lighting/ShadowsPass.cpp`): one atlas for every shadowed light, in which a directional light takes a tile per cascade, a point light six and a spot light one, with no fixed number of lights (tiles shrink when the atlas is over its budget, and far local lights update less often); a second atlas that caches static geometry; every tile culls its own casters by its own frustum; cascades fitted to a sphere and snapped to whole texels; a blended material casts where its opacity passes a threshold; contact shadows marched in screen space (`Shaders/Shadows/Shadows.shader`). No distance-field shadows in that pass | CSM, VSM, ray-traced | **partly**: **a shadow's settings are its light's** (`cast_shadows`, `shadow_strength`, `shadow_bias` on every kind of light, and `shadow_distance`, `shadow_fade`, `shadow_blend` on the directional one), a light casts as it comes, and a sun and a spot differ in strength in one frame. Cascades of `Depth32Float` maps from the sun, which is the brightest directional light (the lower entity id of two as bright), drawn while it casts and with no other directional light casting in its place: four by default (`RenderSettings::shadow_cascades`, 1 to 4) of 2048² (`RenderSettings::shadow_map_size`), smaller in a view drawn into a small texture, ending at an eighth, a quarter, a half and all of `shadow_distance`, each fitted to a sphere around its part of the view and moved a whole texel at a time so **shadow edges hold still as the camera moves and turns**, drawn from **a list the sun's own cull chain builds**, chosen per pixel by its distance from the eye and **faded across the boundary between cascades** (`shadow_blend`, a share of each cascade's own range), with a point its own cascade's map does not hold answered by the next; 4 x 4 texel filter and a bias taken from the map's texel and the surface's slope alone, so **a slab 3 cm thick casts its contact shadow at the default settings**, in the lighting pass (`shadow_bias` is an extra offset that starts at 0). **Shadows fade out over the last `shadow_fade` of `shadow_distance`, a tenth by default, and end there**, not where the last map happens to end. **A caster the camera cannot see casts**: each camera view runs the camera's cull chain once more for its sun, first pass only, against the box in the light's frame around every cascade (its four sides and its far end, open towards the sun), with no occlusion and no cone test, the camera's level-of-detail cut and the camera's routing by material, into lists of its own at a quarter of the camera's budgets (20 MiB a view at the defaults, counted in `render.stats` as `shadow_visible_*` and `shadow_dropped_*`); every cascade draws that one list once. A ball lit from the side casts its whole shadow from either side of it, a pillar behind a wall casts past it and a ball behind the camera casts into view. The cascade maps are **kept between frames** (`ViewState::shadows`): a frame that wrote no geometry and no material row, whose cascades have the same transforms and lanes, whose casters are cut at the same level of detail and whose maps have the same size and count runs neither the sun's chain nor a cascade pass, and since the cascade boxes snap to whole texels in depth too, **a camera moving inside a texel of the nearest cascade keeps them**; `render.stats` counts the cascade passes a frame recorded (`shadow_passes`), one for each cascade or none; a view holds the maps only while the sun casts. **Spot and point lights cast into tiles of one shadow atlas** the renderer owns and every view reads (ADR 0038, ADR 0039): a 4096 x 2048 depth texture of eight 1024² tiles, held only while a light holds a tile; a spot takes one and a point light six, one face down each axis in a block three tiles across and two down, so **one point light and two spots, or eight spots, cast at once**. The lights that cast and that a view sees compete in one ranking, by how large their reach looks from the nearest view (the lower entity id of two as large), so neither the light list's order nor removing a light decides who casts; each takes its tiles while enough are left, a point light that finds no free block is left out while the lights below it still take tiles, a holder keeps the same tiles, and `render.stats` counts the tiles held and drawn and the casters left out. Each tile culls its own casters with the sun's chain from its own view block (its projection, frustum and level of detail), so a caster the camera cannot see casts, and is drawn into its place with a viewport and scissor; a tile is kept while its light, the level of detail and the geometry stay the same, so the views share it and a still frame draws none. The lookup builds the tile's projection from its light's record (a point light's face from the dominant axis of the direction), filters 4 x 4 inside the tile and moves the receiver out by the camera's level-of-detail slack; **a point light's faces are drawn four texels past their quarter turn, so a shadow edge crosses from one face to the next with no step** larger than the filter's own; **see-through surfaces read the atlas too**. Three spots each cast their own shadow in one frame, each darkening only its own light, and a point light shadows a wall down each of the six axes. **A cutout casts the shadow of what is drawn of it**: every cascade and every tile draw the cutout range through a second pipeline whose fragment stage drops what the raster pass drops, recorded only while a cutout is drawn. **Dynamic meshes, strands and the debug overlay's casters cast into the cascades and every tile**, drawn after the cluster casters in the same passes; a dynamic mesh its owner writes redraws only the maps its old or new bounds reach, and strands are shaded under the sun's cascades and the local lights' tiles. What is missing: tiles of one size, so a second point light is left out, with no static-geometry cache and no slower updates for far lights; no distance-field shadows. **A blended surface casts no shadow**, by decision: its clusters are in no shadow pass, where Flax casts a solid shadow past an opacity threshold, and a shadow thinned by alpha is not built |
| 5 | Direct lighting | `LightPass` (`Engine/Renderer/Lighting/LightPass.cpp`): directional, point and spot lights with IES profiles, each light drawn on its own (a sphere or the full screen) with its own shadow mask. There are no clustered or tiled light lists: a forward or transparent material takes at most four local lights, picked on the CPU by the object's bounds, and they are unshadowed (`Engine/Graphics/Materials/MaterialShaderFeatures.cpp`) | deferred lighting, clustered | **yes**: directional, point and **spot** lights, both aimed down their entity's own -Z, the spot as a point lamp inside a cone that is whole inside its `inner_angle` and falls to nothing at its outer angle, across the whole cone when the inner angle is 0. A light whose range or cone does not cover the surface is skipped before the shading rather than shaded with a zero radiance, and the lighting pass, the forward pass and the strands shade a point or spot light by **one function**, so they cannot disagree; the forward pass shades every directional light. **Each view keeps a light grid** (`ViewState::light_runs` / `light_indices`): 16 x 16 tiles of the screen cut into **8 depth slices**, each cluster an offset and a count into **one list of 65 536 light indices a view**, built on the CPU from that view's own projection -- a light's screen extent depends on the camera looking at it, so the grid is per view and not per frame. **Every light loop walks only its cluster's run** -- the lighting pass, the forward pass and the strands, which find the cluster with one WGSL function -- and a cluster lists every light that reaches it: twenty lights overlapping in one cluster are twenty entries, each walked once. A cluster whose run no longer fits in the list walks every light rather than dropping one, and `render.stats` counts it (`light_overflow`). A light behind the eye is in no cluster and one around the eye only in the depth slices it reaches. Twenty small lights across a frame hold under a quarter of the **43008 pairs** that walking every light at every cluster would cost. The slices are what stop a light far behind a surface in the same part of the screen being visited: on sixteen lights overlapping on screen but spread over 3 m of depth, a pixel walks **1.22 lights with the slices against 2.17 with one**. The grid is 278,528 bytes a view, rewritten when a light or the camera moves and left alone on a frame where neither did. **Every loop reads the grid on both shader variants**: among 64 small lamps and a sun, a pixel of a wall walks 7 lights, of a see-through ball 6 and of a strand 6 on all three backends, read from each loop itself through the light complexity view, and the frame is the one walking every light draws, to the bit. No IES profiles |
| 6 | Ambient / indirect | sky light, environment probes, lightmaps, surface atlas, DDGI (`GI/`, `Reflections/`) | Lumen, SSGI, lightmaps | **partly**: two terms, split as direct light is, which the lighting pass and the forward pass take through one function (`environment_light`), at the radiance the sky is drawn with. The diffuse one is an irradiance, **one `indirect` function that the lighting pass, the forward pass and the strands all call** — the **last mip of the prefiltered six-face sky**, a cosine-weighted hemisphere around each face's axis mixed over the three faces the normal leans towards, mixed by the surface's facing with a ground bounce of the sky's own irradiance — times what the surface does not reflect and does not absorb as a metal; the **environment specular** is the sky along the mirror direction at the roughness's place on the prefiltered chain, weighted by an **analytic environment BRDF** (Karis's fit, no lookup texture), so a metal reflects in its own colour and a white dielectric gives back what it takes; occlusion multiplies both; a `Probe` the surface stands in replaces the sky in both by its coverage (in the lighting and forward passes; the strands take the sky alone): a **`Probe` is a sphere or a box captured from its centre**, one face a frame through the ordinary view passes, prefiltered into eight mips whose last is the irradiance around the surface's normal (see row 7); **a lightmap** (`Material::lightmap_tex`: baked light in an image at the surface's own coordinates, added to what the surface gives off so occlusion does not remove light the bake already counted -- Flax reads a second UV channel for this, so a mesh here must be unwrapped for the lightmap rather than for its own map); no surface atlas and no DDGI |
| 7 | Reflections | `ReflectionsPass` (`Engine/Renderer/Reflections/`): any number of environment probes, drawn as spheres or boxes and blended in the deferred pass, captured by hand, when moved or every frame, one face a frame; `ScreenSpaceReflectionsPass` (`Shaders/Reflections/SSR.hlsl`, `SSR.shader`): a hierarchical march of the depth pyramid, the global distance field where the march misses, a resolve over neighbouring pixels and a temporal pass that clips the history to the neighbourhood | Lumen reflections, SSR, reflection captures (static by default; 5.9 adds captures at run time, off by default) | **partly**: every surface reflects the environment in the lighting pass (row 6), screen-space reflections or not: a mirror the sky itself and a rougher surface the **prefiltered sky, filtered inside a face and between the two mips its roughness lies between**, so a mirror keeps the sun and a satin finish only the glow around it; a `Probe` the surface stands in replaces the sky: **captured from the scene at its centre, one face a frame**, when placed, when moved or every frame, into one array of eight slots of 128-texel faces with eight prefiltered mips (8 MiB); read where the reflected ray leaves its sphere or box (**parallax**), blended with its neighbours over a band at its edge by one weight rule, at most four a pixel, and what is past the slots or that bound counted in `render.stats`. **Screen-space reflections replace that term where they are confident**, as Flax lerps its SSR over the probe result: they march the depth buffer, one GGX-lobe sample per pixel per frame and a temporal resolve that averages the frames (with `reflection_temporal` at 0, the mirror ray and nothing to average), and write the hit less the environment, times the share the surface reflects and a confidence that falls to zero at `reflection_distance` and over the last quarter of the roughness below `reflection_roughness`, so neither the reach nor the limit is an edge; a ray that misses changes nothing; `DebugView::Reflections` shows what each surface reflects; the step that goes behind a surface is halved down to the crossing, the history is clamped to the new frame's neighbourhood, and a pixel with no history is filtered over its own surface; the march takes even steps in world space and not the depth pyramid |
| 8 | Ambient occlusion | `AmbientOcclusionPass` (`Lighting/SSAO.shader`) | SSAO/GTAO, RTAO | **partly**: screen-space ambient occlusion in **a pass of its own and a one-channel target the lighting pass reads** (`ao`, then `ao_blur`), once a view at the frame's size, from the depth and the G-buffer normals: 8 golden-angle depth taps within `ao_radius`, **held to a tenth of the frame's height** and **fading out where the radius spans under 2% of it**, turned by a 4 x 4 pattern that **a 4 x 4 blur over each pixel's own plane averages away** (a flat, partly occluded wall's pixel-to-pixel variance 4.8 where unfiltered per-pixel taps gave 477); indirect light only; **see-through surfaces take none**. It runs at the frame's size (0.12 ms on Vulkan at 1080p): half size saved 0.05 ms there and failed the smoothness bound. What is missing: no horizon-based (GTAO) estimate, no bent normals |
| 9 | Atmosphere, sky, fog | `AtmospherePreCompute`, the `Sky` actor, `ExponentialHeightFog.hlsl`, `Fog.shader`, and `VolumetricFogPass` (`Engine/Renderer/Lighting/`, `Shaders/Lighting/`): a froxel volume with cells 10 to 24 pixels wide in 50 to 128 depth slices, local lights rasterised into it with their shadows, the sun shadowed per cell, and each frame blended with the last | sky atmosphere, height fog, volumetric fog/clouds | **partly**: a **`Sky` component**, one per scene, with a horizon-to-zenith gradient, **prefiltered into six cube faces with a mip chain** whose last mip is the irradiance, once a frame at most and only when it changed; **atmosphere scattering** mixed in by `Sky::atmosphere` (Rayleigh plus a Mie lobe in the sun's light after the air it crosses, so a low sun reddens the sky and a set one leaves it dark); a **sun disc** drawn in the sky alone; a **procedural cloud layer** by `Sky::cloud_coverage` (fractal noise on a plane, sized by `cloud_scale`, drifting with the scene's clock at `cloud_speed`, lit by the sky and the sun); **height fog as a `Fog` component**, one per scene, with its own height, falloff, start, cutoff and maximum opacity, **one shader function that fogs the sky, opaque and see-through surfaces and strands alike** (the optical depth along the ray in closed form, the sky's ray endless, so even fog hides the horizon and fog that thins with height leaves the zenith), **scattering the sun through a forward lobe** with **its glow shadowed along the view ray** (`Fog::shadows`, eight points at equal shares of the ray's opacity, read from the pass's own shadow), and **every point and spot light glowing in it** out to its range and inside its cone (each light the grid lists for the ray's clusters integrated along the ray in closed form). All of it is computed along each pixel's ray: **no froxel volume**, so a lamp's glow casts no shadow and the sun's is eight samples |
| 10 | Transparency / translucency | `ForwardPass` (`Engine/Renderer/ForwardPass.cpp`): transparent draw calls sorted by a sort key and then by distance along the view; two lighting modes (surface, and non-directional for smoke and dust); distortion shifts the frame as it is before any transparent surface is drawn, so a transparent surface is never distorted and never refracts another | forward translucency sorted per object by distance and a sort priority; order-independent translucency is experimental and off by default | **partly**: **`Material::blend` says how a surface covers what is behind it** -- opaque, cutout, blend or add -- and no alpha chooses it; a material that blends or adds leaves the deferred path when its clusters are culled -- they are in neither the visibility buffer nor a shadow pass, so the surface casts no shadow -- and a forward pass after lighting and the reflections blends it over the scene depth, with the normals its vertices carry and the faces an opaque surface would show. An additive surface is drawn in the same sorted list by the same premultiplied blend, writing its light with an alpha of 0, so it never darkens what is behind it. **Three shadings (`Material::shading`), on the deferred path as on the forward one**, handed to the lighting pass in the emission's alpha: unlit, which also takes no screen-space reflection; lit -- by the sun under its cascade shadow, by every point and spot light, and by the sky, the probes and the environment specular as the same surface opaque is (a ball at alpha 0.999 reads within 2 of 255 of the same ball opaque); and lit-and-transmitting, where every light also arrives through the surface. **`Material::distortion`, the index of refraction minus one, shifts the opaque scene that shows through**, sampled from a copy of the frame taken before that pass, and keeps the see-through surfaces behind it. Back to front as one list, **each triangle by the depth of its own middle**: the triangles are counted into 65 536 slices of depth, evenly spaced in the logarithm of distance from the near plane to the farthest of them, each slice is given the room it counted out of **one budget of 262 144 triangles a view**, and **each slice's entries are then put in depth order by a compute pass**, equal depths ordered by instance, cluster and triangle, so the order comes from the data rather than from the atomics and a scene draws the same twice; `render.stats` counts the triangles past the budget and those past what the ordering can compare in a frame (`dropped_transparent_triangles`). **The forward pass samples all four material images** -- base colour (rgb and alpha together, so a see-through surface varies across itself), metal-roughness, emission, and the normal in a tangent frame built from the screen-space derivatives; an image's alpha means what the material's blend says, on a file and a render target alike; a **cutout** drops a fragment below `Material::alpha_cutoff` in the raster pass before it claims a texel, so the surface stays in the deferred path with its occlusion and reflections, and **the shadow passes drop the same fragments**, so a cutout casts the shadow of what is drawn of it. glTF's `alphaMode` maps to the blend directly: `OPAQUE` to opaque, `MASK` to cutout with its cutoff, `BLEND` to blend. **Dynamic meshes take the blend too**: a cutout one is kept or dropped whole by its material's alpha (they have no texture coordinates) and casts as it is drawn, and a blended or additive one is drawn by the same forward pass and lit by the same fragment stage, between the list's triangles at the depth of its own middle, which a compute pass finds in the ordered list. Strands have no transparency. What is missing: more than 16 384 triangles at one depth, or several such groups whose squares add up to more than 2^28, are dropped past that and counted; triangles that cross, or one larger than the gap between two surfaces, blend by their middles; the shift of a distorting surface is not dimmed by a see-through surface that lies between; a see-through dynamic mesh is ordered as a whole, by its middle, and its own triangles in the order its indices list them; a see-through surface takes no screen-space reflection and no ambient occlusion, which are the opaque surfaces' own; no order independence |
| 11 | Decals | a decal is a material of the decal domain, drawn onto the G-buffer after the surfaces that take decals (`Engine/Renderer/GBufferPass.cpp`): it writes colour and roughness, metalness and specular, and optionally the normal and emission; decals are ordered by `SortOrder`, filtered by a layer mask and culled below a size on screen (`Engine/Level/Actors/Decal.h`) | deferred decals, DBuffer | **yes**: a `Decal` is a box that **paints a `Material` into the G-buffer by a pass of its own**, after the material resolve and before the lighting, so its cost follows the pixels its box covers and the lighting pass knows no decal: each box's far faces are drawn, the fragment stage rebuilds the surface from the depth and samples the material's images over the box's XY. **`Decal::channels` names what it writes** -- albedo, normal (the material's normal image in the box's tangent frame), roughness and metalness, emission, which adds light -- each mixed by the base colour's alpha times its image's, in two draws (multiply what stays, add the decal's share), since the G-buffer's alphas hold data. Overlapping decals **land by `order`, then by entity**, so removing one reorders none; `fade` softens the box's ends and `normal_threshold` keeps it off surfaces facing away; an instance with **`NoDecals`**, an unlit surface and a dynamic mesh take none; the albedo view shows decals. What is missing: no layer mask and no minimum size on screen; see-through surfaces, dynamic meshes and strands take no decal; a decal's normal replaces the surface's by its weight rather than bending it |
| 12 | Anti-aliasing | `FXAA`, `SMAA`, `TAA` + CAS sharpening (`AntiAliasing/`) | TSR, TAA, FXAA, MSAA | **partly**: FXAA after the tonemap; TAA over a jittered history (Halton(2, 3), reprojected with motion vectors, neighbourhood-clamped); **SMAA is not built**: `antialiasing` is 0 off, 1 FXAA or 2 TAA, and any other value is off; the family's done-when asks for one spatial mode, one temporal mode and sharpening, which FXAA, TAA and the sharpening below are; no MSAA (the renderer is deferred over a visibility buffer, so multisampling has no attachment to apply to); **sharpening** by `RenderSettings::sharpen`: one filter at every render scale, in the pass that scales the frame up (which a frame drawn at the target's own size runs for the sharpening alone), limited to a quarter of the contrast among the source texels around the pixel |
| 13 | Upscaling | `MultiScaler`; `RenderingUpscaleLocation` says where the frame is scaled up: by default inside temporal antialiasing, before post-processing, and after antialiasing when that mode is not the temporal one (`Engine/Graphics/RenderTask.h:297`, `Engine/Renderer/Renderer.cpp:392-394`) | TSR, DLSS/FSR/XeSS | **yes**: `RenderSettings::render_scale` draws the frame at a fraction of the target's size, and where it is scaled up follows the antialiasing, as Flax's `RenderingUpscaleLocation` does by default. Under temporal antialiasing the **temporal resolve scales it up**: the history is the target's size, each frame's jittered samples are taken into the history texels around them by their distance to the texels' centres, and the bloom, the tonemap and the overlay work at the target's size; bars with a period of 3 target pixels, drawn at half size, show at 127 where the spatial filter shows 59 and a full-size frame 160. Under every other mode and in debug views a pass after the tonemap scales it up with a **Catmull-Rom filter over four texels on each axis**, measured at 84 against bilinear's 69 for the steepest step across an edge at a quarter of the target's size; the same pass sharpens (row 12). Under the temporal scale-up material textures are sampled at the target's mip, a **mip bias** of the scale's logarithm, so the history gathers texture detail too: stripes 3 target pixels apart in an image show at 150 to 184 against 72 to 94 without the bias (186 to 235 at full size); under the spatial filter they are sampled at the frame's mip. No DLSS/FSR/XeSS |
| 14 | Post-processing | bloom, tone mapping, colour grading, eye adaptation, camera artifacts, lens flares, DoF, motion blur (`PostFX/`) | the same under post process volumes | **yes**: bloom, exposure, eye adaptation (every view its own, on the GPU, from the mean log luminance of its frame with no readback, as Flax keeps it in the view's buffers, #375), ACES/Neutral/None tone mapping, master + per-tonal-range grading, vignette, film grain, chromatic aberration, screen fade, depth of field (a focal distance, a sharp region around it and separate near and far transitions, as Flax has), every length on the screen a share of the frame's height so the look holds at any resolution and render scale, **white balance** (`ToneMappingSettings::white_temp` / `white_tint`: the white the image is balanced for, running the way Flax's and Unreal's settings of these names run -- a higher temperature warms the image and a positive tint leans it magenta -- as an RGB gain from a blackbody fit, the 6500 K default over the chosen white, so the neutral setting multiplies by exactly one -- in the tone mapping group, as Flax keeps it, where a volume blends it), and **lens flares** (`CameraArtifactsSettings::lens_flare`: five ghosts along the line from the sun through the middle of the frame, each a soft disc of the colour of the sun's own pixel that changes only the pixels it covers, drawn only while the sun is in view and uncovered; Flax's flare is made from the image itself: the pixels brighter than a threshold become ghosts and a halo, tinted by a lens colour texture with a star and a dirt texture over them, so anything bright flares; this one is drawn for the sun alone), and **colour-grading tables** (`ColorGradingSettings::grading_lut`, a `Texture` that is a strip of N slices of N x N, and `grading_lut_weight`, which a volume blends while a volume that marks the table replaces it: the tone map looks the tone-mapped colour up after its own grading, encoded for the screen as an image editor's table is, in the two slices of blue around it, a texture of its own in the VRAM cache, #381; Flax bakes its whole grade into a table each frame and blends an authored one over it, and here the grade is computed per pixel, which measured cheaper than a bake would save). Every one of these settings is in one of ten setting groups, one component each as Flax splits its settings, and a post-process volume blends any of them, marking each setting it changes with an `override_<setting>` bool written and stored by name (#313); a mode (the tone curve, the antialiasing) and the grading table switch rather than blend. Antialiasing is row 12 and motion blur row 15 |
| 15 | Motion | motion vectors, `MotionBlurPass`, TAA reprojection | velocity pass | **yes**: motion vectors from the frame's previous transforms, with the sky following a camera that turns, motion blur along them for a shutter time in seconds, so its length does not follow the frame rate, up to a share of the frame's height, and the same velocity feeding the temporal resolve's and the reflection resolve's reprojection -- Flax's three parts. A dynamic mesh writes its own motion from last frame's vertices, and strands from their positions and transform of the frame before (two positions buffers that take turns while a pass writes them); positions written only from the CPU move with their transform alone |
| 16 | Debug / editor views | debug view modes, quad overdraw, complexity, LOD preview | show flags, buffer visualization | **yes**: twelve debug views -- lit, albedo, normal, clusters, lod, velocity, reflections, cascades, depth, sky, fog, and **light complexity** (how many lights the pixel's loop walks and how many of them reach it); no overdraw or shader-complexity views, and with a visibility buffer a quad's overdraw is one by construction |

## Done when

A family is done when a GPU test shows every behaviour listed for it here, on each of the three
backends (WebGPU portable, WebGPU with binding arrays, Vulkan) and in a second view as well as the
first, and when everything left out of it is named in this document as left out. A tick in
`docs/checklist.md` section C22 means exactly that. The table says what has to be seen, never
which technique shows it.

| # | Family | Done when |
|---|---|---|
| 1 | Geometry / rasterization | Clusters, dynamic meshes and strands are drawn and lit. Terrain and skinned meshes are subsystems of their own and not part of this row |
| 2 | Level of detail | A cluster is drawn at the level its error on screen allows |
| 3 | Visibility / culling | An instance, a BVH node or a cluster outside the view or behind an occluder is not drawn, and the image is the same with culling off |
| 4 | Shadows | A directional, a spot and a point light each cast a shadow. A caster casts whether or not the camera sees it. A cutout casts the shape of its cutout. Opaque and see-through surfaces both receive. Shadow edges hold still while the camera moves and turns. How many lights cast and how much map they share is a stated budget, and what goes over it is counted in `render.stats` |
| 5 | Direct lighting | The three light types light opaque and see-through surfaces alike. On every backend a pixel is shaded by the lights listed for its part of the view and by no others, so the lights it walks are bounded and counted (the light complexity view) |
| 6 | Ambient / indirect | The sky's term, and one source captured from the scene: a surface inside a captured probe takes the colour of what stands around it |
| 7 | Reflections | A reflected point is no further from the true hit than the march's last step. Where the march misses, a probe the surface stands in answers, and the sky outside every probe. A reflected object that moves leaves no trail |
| 8 | Ambient occlusion | A crease darkens indirect light and never direct light. Nothing more is asked of it |
| 9 | Atmosphere, sky, fog | Fog covers opaque surfaces, the sky and see-through surfaces alike. It is lit by the sun where the sun reaches it, and by local lights |
| 10 | Transparency / translucency | Separate see-through objects blend back to front, and one inside another blends under it. A see-through surface receives every shadow an opaque one does, and the fog. A distorting surface keeps the see-through surfaces behind it. Every limit is counted in `render.stats` |
| 11 | Decals | A decal projects an image onto the surfaces in its box. Decals that overlap land in an order the user sets, the same every frame. A decal writes the colour and at least one of roughness and normal |
| 12 | Anti-aliasing | One spatial mode, one temporal mode, and sharpening |
| 13 | Upscaling | A smaller frame is scaled up by a filter sharper than bilinear. A temporal upscaler is built, or named here as left out |
| 14 | Post-processing | Every look setting blends from a volume: two views standing in different volumes differ in it. Colour-grading tables are built, or named here as left out |
| 15 | Motion | Everything drawn that moves writes its own motion: a dynamic mesh or strands moving under a still camera have a velocity and blur |
| 16 | Debug / editor views | Each view in the row's list shows what its name says |

Rows 8 and 12 ask for nothing the renderer does not do. "Named here as left out" means a line
under "What is deliberately not taken" that says the family is complete without it; a line that
says what a technique waits for is not one.

Not re-read against the sources for this document: Flax's `AtmospherePreCompute` and its lightmap
texture coordinates, and the Unreal column apart from translucency sorting and reflection captures.

## Where the gap is, ranked by what a viewer notices

Every row above that says "partly" is where the family is in and how far. What is open, with the
ticket that owns it (a row number is the table's, a ticket number has three digits):

1. **Transparency** (row 10). More than 16 384 see-through triangles at one depth are dropped
   past that number, and counted: the ordering inside a slice compares every pair.
2. **Fog** (row 9) has no froxel volume: a lamp's glow in it is not shadowed, and the sun's shadow
   in it is eight samples along each ray.

Particles, terrain and water have no row: each is a subsystem with its own pass and its own data
model rather than a variation of a pass luna already has.

## What the temporal map (#249) took

- **Motion vectors** (#250): one compute pass writing `current_ndc - previous_ndc` from the frame's
  own previous transforms, recorded when something reads it.
- **Motion blur** (#252): nine taps along that motion, motion-adaptive and depth-aware.
- **TAA** (#251): a jittered projection resolved against a reprojected, neighbourhood-clamped
  history, as `antialiasing` mode 2.

## What this map took

All closed, with the shipped form recorded on each ticket:

- The post-processing remainder (#239–#243): tonal-range grading, camera artifacts, eye adaptation,
  FXAA, depth of field.
- **Atmosphere** (#245): distance and height fog plus a sunlit sky, in the lighting pass.
- **Shadows** (#246): one frustum-fitted directional map drawn from the frame's own visible triangle
  list, filtered in the lighting pass.
- **Indirect light and AO** (#247, #248): the constant ambient became one hemispheric irradiance
  term, and screen-space occlusion multiplies it.

## What came after, family by family

The list above stops where the first map did. Since then, in the order it landed:

- **Transparency** (#258, #259, #265, #270, #275): material alpha takes a triangle out of the
  deferred path; a forward pass blends it source-alpha-over the scene depth, sorted back to front
  into 256 depth slices; an unlit mode shows a surface for what it is made of; and the fragment
  stage binds the light list and the four cascade maps, so glass takes the point lights and the sun's
  shadow. Ambient occlusion does not reach it: the occlusion is the opaque surfaces' own, found in
  a depth the see-through surface is not in.
- **Shadows** (#267, #268, #269, #339, #364): four cascades ending at an eighth, a quarter, a half and all of
  the sun's `shadow_distance`, each drawn through its own entry point with its own transform, each fading into
  the next over a share of its own range. The settings of a shadow are fields of the light that
  casts it, and the map size and the cascade count are the renderer's. Each map is fitted to a sphere whose size the range and
  the lens alone decide and moves by whole texels, so its texels lie still on the world. A
  `DebugView::Cascades` shows which one shades a pixel.
- **Temporal** (#250–#252) and the reflection resolve (#255): velocity, motion blur, TAA, and a
  stochastic SSR resolved over frames.
- **Screen-space reflections** (#254, #256): a march of the depth buffer, with the sky where the
  march misses.
- **Decals** (#272, #335): a box that paints a material's images into the G-buffer channels it
  names, by a pass of its own between the material resolve and the lighting.
- **Upscaling** (#271): `render_scale` draws the frame below the target and a pass scales it back
  up after the tonemap (Flax's `RenderingUpscaleLocation` puts that inside temporal antialiasing by
  default).
- **Anti-aliasing** (#274): sharpening of the lit image, so antialiasing does not leave it soft.
- **Debug views** (#269, #273): cascades and depth, both written by the lighting pass because the
  tonemap binds no depth buffer; and the prefiltered sky, its finest mip on one half of the frame
  and its coarsest on the other.
- **A prefiltered sky** (#261): six cube faces with a mip chain in one `rgba16float` texture, written
  by one compute pass that declares each mip as its own subresource and takes the face from the
  invocation's z. Its last mip is the cosine-weighted average over the hemisphere, so it is the
  irradiance over pi rather than the plain mean radiance.
- **Indirect light from it** (#262): the ambient term reads that last mip around the surface's
  own normal instead of one hemisphere colour, and keeps its magnitude.
- **A roughness-aware reflection fallback** (#263): where a screen-space ray leaves the frame the
  reflection reads the prefiltered sky at the place along its mips the surface's roughness stands
  for.
- **Environment probes** (#264): a `Probe` sphere or box captured from the scene at its centre, one
  face a frame, when placed, when moved or every frame; a surface inside takes its irradiance by
  its normal and its prefiltered light along the reflected ray where that ray leaves the volume,
  mixed by how much of the probe there is, and the sky outside every probe.
- **Transparency** (#280, #281, #298–#304, #309): a see-through surface bends what is behind it,
  transmits the sun from its far side, and samples its material's images; an image's transparency
  makes its surface see-through; a cutout drops fragments in the raster pass and stays in the
  deferred path; and each slice's entries are put in depth order.
- **Sky and fog** (#282, #289, #290, #291, #337, #373): the fog scatters the sun towards it and its glow
  is shadowed along the view ray; the sky is a component with its colours, an atmosphere that
  follows the sun's height, a sun disc and a drifting cloud layer, and it lights every surface at
  the radiance it is drawn with; the fog is a component of the scene with its own height, and it
  reaches the sky, see-through surfaces and strands, and lamps glow in it.
- **Lens flare** (#284) and **white balance** (#312).
- **The scale-up** (#288, #294): a Catmull-Rom filter, and sharpening after it.
- **The temporal scale-up** (#380): under temporal antialiasing the resolve scales a smaller frame
  up into a history of the target's size, and the passes after it work at that size.
- **Spot lights** (#295, #297), **one spot light's shadow** (#305) and the **light complexity**
  debug view (#296).
- **Kept cascade maps** (#311) and the **light grid** (#314).
- **Transparent slices share one budget** (#367): the see-through triangles are counted by
  slice of depth, each slice is given the room it counted, and each triangle is moved to its
  place, so a slice holds what it needs out of the 262 144 a view blends. The slices are 65 536,
  spaced by the logarithm of distance, and the forward pass draws the ordered list in one draw.
  A view lists as many blended clusters as it blends triangles.
- **A cluster's path, settled at the cull** (#368): the cluster cull reads the material of each
  cluster it keeps. Opaque clusters and cutouts get ranges of their own in the visible triangle
  list, so the opaque fragment stage of the visibility pass writes the id and reads nothing; a
  blended cluster is in no triangle list, so it reaches neither the visibility buffer nor a
  shadow pass and casts no shadow, and the transparent gather runs over the blended clusters
  alone.
- **A material says how it blends and how it is shaded** (#371): `Material::blend` is opaque,
  cutout, blend or add, and no alpha chooses it, so an image with transparent texels draws whole
  on an opaque material, from a file and a render target alike; an additive surface goes in the
  forward pass's one sorted list through the same premultiplied blend and never darkens what is
  behind it. `Material::shading` is lit, unlit or transmitting on either path: the material
  resolve hands it to the lighting pass in the emission's alpha, so a cutout leaf transmits and an
  opaque sign can be unlit. glTF's `alphaMode` maps to the blend directly.
- **A cutout's shadow** (#341): every cascade and every atlas tile draw the cutout range through a
  second pipeline that samples the base colour's alpha and drops what is under the cutoff, as
  the raster pass does, so a leaf card casts the leaf's shadow and not its quad's.
- **The environment specular** (#369): every surface reflects the environment in the lighting
  pass, weighted by an analytic environment BRDF and occluded as the diffuse term is, which loses
  what the surface reflects and, for a metal, all of it. Screen-space reflections stop adding:
  they replace that term by their confidence, which falls to zero at the reach and towards the
  roughness limit.
- **The sun's own casters** (#338, ADR 0037): the cascades draw a list culled from the sun's own
  view, once a frame per camera view and only in a frame that redraws them, so what the camera
  cannot see casts; the maps are kept while the camera moves inside a texel.
- **The local-light shadow atlas** (#347, ADR 0038): eight spots cast at once, each into a tile
  of one atlas the renderer owns, culled from its own light's view and kept between frames and
  across views; the casters left out are counted, and see-through surfaces take the shadows.
- **Point light shadows** (#334, ADR 0039): a point light casts into six tiles of the atlas, one
  face down each axis, drawn past their edges so the filter reads across a seam without a step;
  points and spots share one ranking, and one point light and two spots fit at once.

What that leaves at **partly** rather than **yes** is the list under "Where the gap is". Nothing
is left at **no**.

Transparency sorts: a triangle takes a slice from the depth of its own middle, and a compute pass
then puts each slice's entries in depth order, ranking every entry by how many of the slice's own
entries sort before it, so the order comes from the data rather than from the atomics and a scene
draws the same twice. Two surfaces closer together than one slice still blend in the order the
ranking gives them, which is a total order, so the result is stable however close they are, and
a surface inside another blends under it. What is not there is an order inside a triangle: two that
cross, or one larger than the gap between two surfaces, blend by their middles. A see-through
dynamic mesh is one key: it goes between the list's triangles by the depth of its middle, and its
own triangles blend in the order its indices list them.

## What is deliberately not taken, and what each waits for

Row numbers here are the table's.

- **Probes past eight holding a capture** (row 7): the array has eight slots, and a probe past
  them shows its colour stand-in and is counted. A larger scene needs more slots or a probe's
  capture streamed in and out by distance.
- **SMAA** (row 12) is not built, and the family is complete without it: its done-when asks for
  one spatial mode, one temporal mode and sharpening, which FXAA, the temporal resolve and
  `sharpen` are. `antialiasing` 3 and above are off.
- **Particles, terrain, water** are each a pass plus a data model.
- **Baking the grade into a table each frame** (row 14), as Flax does, is not taken: measured on
  the build machine at 1440 x 1440, the tonal-range grading costs about 15 µs a tonemap pass and a
  table lookup about 8 µs, so a bake would save under 10 µs a view a frame for a bake pass and a
  table whose input has to cover the HDR range. The grade stays per pixel and an authored table is
  applied after it.
- **IES light profiles** (row 5) are not built: they are authored photometric data, and luna has
  no importer or asset kind for them, so a light's shape is its cone and its range alone.
- **A second UV channel for lightmaps** (row 6) is not built: a mesh vertex holds one pair of
  texture coordinates, so a `Material::lightmap_tex` is read at the same coordinates as the
  material's other images, and a lightmap needs a mesh whose coordinates do not overlap.
- **Volumetric fog** (row 9), a froxel volume, would shadow lamps' glow and remove the eight-step
  banding of the sun's shadow in the fog; it needs a 3D binding class on the bindless variant and a
  history per view first. **DDGI and light probes** (row 6)
  replace the body of `indirect` and need a probe system.
