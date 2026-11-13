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
| 4 | Shadows | `ShadowsPass`: directional CSM, point/spot, static caching, distance-field shadows | CSM, VSM, ray-traced | **partly**: four cascades of frustum-fitted `Depth32Float` maps from the first directional light, drawn from the frame's own visible triangle list, chosen per pixel by distance and **faded across the boundary between cascades** (`shadow_blend`, a share of each cascade's own range), 4 x 4 texel filter and slope-scaled bias in the lighting pass (`shadow_strength` / `shadow_distance` / `shadow_bias`); **one spot light** casts a shadow (its cone is the field of view, one depth map drawn from the frame's visible triangle list, the same 4 x 4 filter and bias the cascades use -- the first spot light only, and a caster the camera cannot see casts nothing, as for the cascades, which means not only one outside the frame but also one standing behind another visible surface: an occluder hidden behind the object it should darken casts no shadow at all); and the four cascade maps are **kept between frames** (`ViewState::shadows`): a frame that wrote no instance and no mesh, and whose whole view block -- the four fitted cascades included -- is unchanged, reads last frame's maps instead of redrawing them, and `render.stats` counts the cascade passes it recorded, four or none; the maps are the view's own and are dropped with it, and every other frame redraws, because a stale shadow is worse than a repeated pass; **no point light shadows**, no distance-field shadows |
| 5 | Direct lighting | `LightPass`: directional/point/spot, IES profiles, BRDF, clustered light lists (`Lighting/LightPass.cpp`, `Lighting/BRDF.hlsl`) | deferred lighting, clustered | **yes**, clustered: **each view keeps a light grid** (`ViewState::light_counts` / `light_indices`), 16 x 16 tiles of the screen cut into **8 depth slices** with up to 16 lights each, built on the CPU from that view's own projection -- a light's screen extent depends on the camera looking at it, so the grid is per view and not per frame -- and the lighting pass walks only its tile's run instead of every light in the frame, with a tile that could not list them all marked so it walks every light rather than dropping one. A light whose range or cone does not cover the surface is skipped before the shading rather than shaded with a zero radiance. Twenty small lights across a frame hold **2704 pairs against the 43008 that walking every light at every cluster would cost**, and the image is unchanged to the digit. The slices are what stop a light far behind a surface in the same part of the screen being visited: on sixteen lights overlapping on screen but spread over 3 m of depth, a pixel walks **1.22 lights with the slices against 2.17 with one**, and on lights that barely overlap on screen they change nothing, which is why that scene is the one the test uses. The grid is **portable only**: a bindless pass shares one pipeline layout built once and cannot add a storage binding to it, so that variant still walks every light, which is the same shading. Rebuilding it is not free -- a moved light or camera rewrites about 138 KB, since a cluster is a slice as well as a tile -- and the grid costs nothing on a frame where neither moved. Directional, point and **spot** lights, the spot as a point lamp with a cone whose edge softens over the last quarter of its angle |
| 6 | Ambient / indirect | sky light, environment probes, lightmaps, surface atlas, DDGI (`GI/`, `Reflections/`) | Lumen, SSGI, lightmaps | **partly**: one irradiance term in the lighting pass — the sky's own irradiance read from the **last mip of the prefiltered six-face cube**, mixed with a ground bounce by the surface's facing and scaled by `sky_ambient`, which occlusion then multiplies; **a lightmap** (`Material::lightmap_tex`: baked light in an image at the surface's own coordinates, added to what the surface gives off so occlusion does not remove light the bake already counted -- Flax reads a second UV channel for this, so a mesh here must be unwrapped for the lightmap rather than for its own map), no DDGI, and a probe's radiance is still whatever its colour says because nothing captures one from the scene (`Probe` exists and a reflection takes it, but its radiance is whatever its colour says) |
| 7 | Reflections | `ReflectionsPass` (probe cubemaps), `ScreenSpaceReflectionsPass` (`Reflections/SSR.hlsl`) | Lumen reflections, SSR, reflection captures | **partly**: screen-space reflections marching the depth buffer, one GGX-lobe sample per pixel per frame and a temporal resolve that averages the frames; and where the march misses it takes the **prefiltered sky at the mip the surface's roughness stands for**, so a mirror keeps the sun and a satin finish only the glow around it; a `Probe` the surface stands in replaces that fallback, though **nothing captures a probe from the scene**; a `DebugView::Reflections` buffer shows the result; no DDGI |
| 8 | Ambient occlusion | `AmbientOcclusionPass` (`Lighting/SSAO.shader`) | SSAO/GTAO, RTAO | **partly**: screen-space ambient occlusion inside the lighting pass (8 golden-angle depth taps within `ao_radius`, indirect light only) |
| 9 | Atmosphere, sky, fog | `AtmospherePreCompute`, `Sky.shader`, `VolumetricFogPass`, `ExponentialHeightFog.hlsl`, `Fog.shader` (`Lighting/`) | sky atmosphere, height fog, volumetric fog/clouds | **partly**: a constant sky colour with a sun glow, **prefiltered into six cube faces with a mip chain** whose last mip is the irradiance; analytic distance + height fog in the lighting pass, **scattering the sun through a forward lobe so it glows towards it** -- along the view ray, not a froxel volume; **atmosphere scattering behind `RenderSettings::atmosphere`** (Rayleigh plus a Mie lobe, off by default), **the fog's own glow is shadowed along the view ray** (`fog_shadows`, eight midpoints between the eye and the surface): the surface's own shadow says whether it is lit, not what the air in front of it sees, so a single sample there made the air over a shadow as dark as the shadow itself even though most of that air is in sun. Read off the fog's own buffer, air over a shadow reads **417 against 687** in the sun with the march, and **36** -- the fog colour alone -- with one sample at the surface, a **procedural cloud layer** behind `RenderSettings::clouds` (fractal noise on a plane, lit by the sun) |
| 10 | Transparency / translucency | `ForwardPass` with the translucency lighting modes, distortion | forward translucency, order-independent | **partly**: material alpha takes a triangle out of the deferred path, and a forward pass after lighting blends it source-alpha-over the scene depth, lit by the sun and the sky or not at all (`Material::translucency`), **taking the sun's shadow** from the same cascade maps the lighting pass reads; **`Material::distortion` shifts what shows through**, sampled from a copy of the frame taken before that pass; back to front in 256 depth slices, not per triangle, spread over the scene's distances by taking the fourth root of the frame's reverse-Z depth (slicing on the depth itself put everything past 12.8 m in one slice and left it unordered) -- **each slice's entries are then put in depth order by a compute pass**, one workgroup per slice ranking each entry by how many of the slice's entries sort before it, so the order comes from the data rather than from the atomics and a scene draws the same twice. Three lighting modes -- unlit, lit, and lit-and-transmitting, where the sun also arrives through the surface. **The forward pass samples all four material images** -- base colour (rgb and alpha together, so a see-through surface varies across itself), metal-roughness, emission, and the normal in a tangent frame built from the screen-space derivatives since a forward draw has no triangle to take one from; **a base-colour image that has transparency makes its material see-through** (decided once at upload, since which pass a triangle belongs to is settled before any texture is read); glTF's `alphaMode: MASK` imports as **`Material::alpha_cutoff`**, and the raster pass drops a fragment below that alpha before it claims a texel, so a cutout surface stays in the deferred path with its shadows, occlusion and reflections. No order independence |
| 11 | Decals | deferred decals in the forward/deferred passes | deferred decals, DBuffer | **partly**: a `Decal` box repaints the albedo of the surfaces inside it in the lighting pass, where the world position and normal already are; one base colour and **three blend modes** — `Decal::mode` mixes by the alpha as paint does, adds, or multiplies what is under it; **no decal texture**: `Decal::texture` and the image layer in the decal block are already plumbed (`DecalGpu::of` packs it into `params.y`), but the one call site passes the absent sentinel and the shader never reads the field, so a decal is one flat colour across the surface. The rest is **blocked rather than unfinished**: reading the image needs the material array bound in the lighting pass, and giving a second compute pass a sampled array segfaults lavapipe even when the shader never samples it -- bisected three ways, and the same failure the transparency pass already skips Vulkan for (see the Vulkan ticket). Uploading an image for a decal is safe and was verified working on all three backends; only sampling it is blocked |
| 12 | Anti-aliasing | `FXAA`, `SMAA`, `TAA` + CAS sharpening (`AntiAliasing/`) | TSR, TAA, FXAA, MSAA | **partly**: FXAA after the tonemap and TAA over a jittered history (Halton(2, 3), reprojected with motion vectors, neighbourhood-clamped); **a morphological antialias at `antialiasing` 3**, following SMAA's shape (edge-directed blending) without its precomputed tables; no MSAA (the renderer is deferred over a visibility buffer, so multisampling has no attachment to apply to), and **sharpening follows the scale-up when the frame is drawn smaller than the target**, as a Laplacian limited to a quarter of the local contrast, with the tonemap's own mask standing down for that frame so the edge is not steepened twice -- at the target's own size there is no scale-up pass and the tonemap keeps the job |
| 13 | Upscaling | `MultiScaler`, `RenderingUpscaleLocation` | TSR, DLSS/FSR/XeSS | **partly**: `RenderSettings::render_scale` draws the frame at a fraction of the target's size and a bilinear pass scales it up, placed at the tonemap's output as Flax's `RenderingUpscaleLocation` names; the filter is **Catmull-Rom over four texels on each axis**, measured at 84 against bilinear's 69 for the steepest step across an edge at a quarter of the target's size; no DLSS/FSR/XeSS and no temporal upscaler |
| 14 | Post-processing | bloom, tone mapping, colour grading, eye adaptation, camera artifacts, lens flares, DoF, motion blur (`PostFX/`) | the same under post process volumes | **yes**, one gap named below: bloom, exposure, eye adaptation, ACES/Neutral/None tone mapping, master + per-tonal-range grading, vignette, film grain, chromatic aberration, screen fade, depth of field, FXAA, **white balance** (`RenderSettings::white_temp` / `white_tint`: the temperature the image is shown at, from a blackbody fit divided by the 6500 K default so the neutral setting multiplies by exactly one -- Flax keeps this in `ToneMappingSettings`, where a post-process volume can override it, and here it is a per-view setting that a volume cannot), and **lens flares** (`RenderSettings::lens_flare`: five ghosts along the line from the sun through the middle of the frame, drawn only while the sun is in view and uncovered). Flax's flare is an authored texture with per-element placement; this one is procedural |
| 15 | Motion | motion vectors, `MotionBlurPass`, TAA reprojection | velocity pass | **yes**: motion vectors from the frame's previous transforms, motion blur along them, and the same velocity feeding the temporal resolve's reprojection -- Flax's three parts, and nothing in its column is unnamed here |
| 16 | Debug / editor views | debug view modes, quad overdraw, complexity, LOD preview | show flags, buffer visualization | **yes**: twelve debug views -- lit, albedo, normal, clusters, lod, velocity, reflections, cascades, depth, sky, fog, and **light complexity** (how many lights reach each pixel, which is what the flat light loop costs); no overdraw or shader-complexity views, and with a visibility buffer a quad's overdraw is one by construction |

## Where the gap is, ranked by what a viewer notices

Every row above that says "partly" is where the family is in and how far; nothing is left wholly
missing except the families below, each of which is a subsystem rather than a variation of a pass
luna already has.

1. **Reflections** (#7). Screen-space reflections sample the lobe and average over frames; probes and
   captures remain, and need a probe component and a capture pass, not new device support.
2. **The temporal family** (#12 SMAA, #13 upscaling). Motion vectors, motion blur, TAA and the
   reflection resolve are in, so what is left is a filter and a scaler, not a dependency.
3. **Transparency, decals, particles, terrain, water** (#10, #11 and the geometry families around
   them): each is its own pass and its own data model. Transparency is in as far as blending and
   depth-sliced ordering.
4. **The missing post effects** (#14): lens flares need a cubemap renderer feature.

## What the temporal map (#249) took

- **Motion vectors** (#250): one compute pass writing `current_ndc - previous_ndc` from the frame's
  own previous transforms, behind `motion_vectors`.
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
  shadow. Ambient occlusion reaches it too, through a copy of the scene depth taken before the
  forward pass — a pass may not sample the depth it attaches — so the taps see the opaque geometry
  that a see-through fragment is not itself part of.
- **Shadows** (#267, #268, #269): four cascades ending at an eighth, a quarter, a half and all of
  `shadow_distance`, each drawn through its own entry point with its own transform, each fading into
  the next over a share of its own range. A `DebugView::Cascades` shows which one shades a pixel.
- **Temporal** (#250–#252) and the reflection resolve (#255): velocity, motion blur, TAA, and a
  stochastic SSR resolved over frames.
- **Screen-space reflections** (#254, #256): one GGX-lobe sample a pixel a frame, with an analytic
  sky where the march misses.
- **Decals** (#272): a box that repaints the albedo of the surfaces inside it, in the lighting pass.
- **Upscaling** (#271): `render_scale` draws the frame below the target and a bilinear pass scales it
  back up, at the seam Flax calls `RenderingUpscaleLocation`.
- **Anti-aliasing** (#274): sharpening of the lit image, so antialiasing does not leave it soft.
- **Debug views** (#269, #273): cascades and depth, both written by the lighting pass because the
  tonemap binds no depth buffer; and the prefiltered sky, its finest mip on one half of the frame
  and its coarsest on the other.
- **A prefiltered sky** (#261): six cube faces with a mip chain in one `rgba16float` texture, written
  by one compute pass that declares each mip as its own subresource and takes the face from the
  invocation's z. Its last mip is the cosine-weighted average over the hemisphere, so it is the
  irradiance over pi rather than the plain mean radiance.
- **Indirect light from it** (#262): the ambient term reads that last mip in the surface's own
  direction instead of one hemisphere colour, and keeps its magnitude.
- **A roughness-aware reflection fallback** (#263): where a screen-space ray leaves the frame the
  reflection reads the mip the surface's roughness stands for.
- **Environment probes** (#264): a `Probe` component carrying a radiance and a blend band; a
  reflection takes the probe the surface stands in, mixed by how much of it there is, and falls back
  to the sky outside every probe. **The capture is not built** -- a probe is what its colour says.
- **Decal blend modes** (#278): `Decal::mode` mixes, adds or multiplies, so the same colour and alpha
  land three different ways.

What that leaves at **partly** rather than **yes**, and why: **no capture of a probe from the
scene**, though a `Probe` carries an environment and a reflection takes the one it stands in; no
DDGI, though a `Material` takes a baked lightmap; **no point light shadows** (a spot light's cone does cast one, on the first
spot light only); no MSAA or SMAA; no volumetric fog; and no decal texture. Distance-field shadows are absent too. Nothing is left at **no**, and the prefiltered sky closed the gap that used to be the
largest single one — the ambient term and the reflection fallback both read it now.

Transparency sorts: a surface takes a slice from its depth, and a compute pass then puts each
slice's entries in depth order, ranking every entry by how many of the slice's own entries sort
before it, so the order comes from the data rather than from the atomics and a scene draws the same
twice. Two surfaces closer together than one slice of 256 still blend in the order the ranking
gives them, which is a total order, so the result is stable however close they are. What is not
there is a per-triangle sort; that matches Flax, whose translucency sorts per object.

## What is deliberately not taken, and what each waits for

- **Captures behind reflection probes** (#7) are the half of that work still open. A `Probe` and the
  rule by which a reflection takes one landed; what a probe holds is still its own colour, because
  rendering the scene into six faces from a probe's position needs **six views in one frame**, and
  the frame builder builds one today. That is a design question before it is an implementation.
- **SMAA** (#12) is spatial and needs only its area/search textures; it is a small standalone ticket.
- **A temporal upscaler** (#13) needs the history machinery this map built, plus its own resampling
  and sharpening pass: the next family, not this one.
- **Transparency, decals, particles, terrain, water** (#10, #11) are each a pass plus a data model.
- **Lens flares** (#14) wait on the same probe/capture work as reflections.
- **Volumetric fog, sky atmosphere scattering, DDGI, light probes, lightmaps** (#6, #9) replace the
  body of `indirect` and the sky shader; they need a prefiltered environment or a probe system.
