# Research: Flax Engine post-process effects, and how Unreal controls them

Question (map "Post-processing effects and their management"): which post-processing effects Flax
Engine renders, with what parameters and algorithm, and how Flax and Unreal Engine blend artist
settings from space into a frame — so luna can implement the effects and manage them its own way.

Requirements in scope: R5 (renderer: RenderGraph, deferred lighting, GPU-driven, bindless), R6.1
(every feature reachable through eval as Registry data or an API table), R11.1 (modules are the
extension unit; other engines are references, not templates), R15 (runtime resources are
referenced, not owned).

## Sources

| Source | Version | Short name |
|---|---|---|
| Flax Engine source | `master` = commit `24fdd2c64aa4` (2026-11-08) | `F` = https://github.com/FlaxEngine/FlaxEngine/blob/master/Source |
| Flax manual, "Post Process Effects" | site as read 2026-11 | https://docs.flaxengine.com/manual/graphics/post-effects/index.html |
| Flax manual, "PostFx Volumes" | same | https://docs.flaxengine.com/manual/graphics/post-effects/post-fx-volumes.html |
| Flax manual, "Post Process Materials" | same | https://docs.flaxengine.com/manual/graphics/post-effects/post-fx-materials.html |
| Flax manual, "Bloom" | same | https://docs.flaxengine.com/manual/graphics/post-effects/bloom.html |
| Flax manual, "Color Grading" | same | https://docs.flaxengine.com/manual/graphics/post-effects/color-grading.html |
| Unreal Engine 5.8 docs, "Post Process Effects" | UE 5.8 | `U` = https://dev.epicgames.com/documentation/en-us/unreal-engine/post-process-effects-in-unreal-engine |
| Unreal Engine 5.8 API, `APostProcessVolume` | UE 5.8 | `P` = https://dev.epicgames.com/documentation/unreal-engine/API/Runtime/Engine/APostProcessVolume |
| Unreal Engine 5.8 API, `FPostProcessVolumeProperties` | UE 5.8 | `V` = https://dev.epicgames.com/documentation/unreal-engine/API/Runtime/Engine/FPostProcessVolumeProperties |
| Unreal Engine 5.6 API, `EBlendableLocation` | UE 5.6 | `B` = https://dev.epicgames.com/documentation/en-us/unreal-engine/python-api/class/BlendableLocation |

Citation format: `F/Level/Actors/PostFxVolume.cpp:19-42` is a line of
`Source/Engine/Level/Actors/PostFxVolume.cpp` at the commit above; `U` §"Using Post Process Volumes"
is a section of the vendor page.

## Summary of findings

1. **One settings block, per-option overrides.** Flax has a `PostProcessSettings` holding thirteen
   effect groups; every field of every group has a bit in a per-group `OverrideFlags` mask
   (`F/Graphics/PostProcessSettings.h:199-260` for ambient occlusion, `:517-571` for bloom, and the
   same shape for each group). A volume overrides only the fields whose bit it sets, so "make bloom
   louder here" does not have to restate the rest of the look. Unreal does the same with a
   `bOverride_*` bit per setting (`U` §"Using Post Process Volumes").
2. **Volumes are the only management mechanism**, and they are pure data: a box in space plus
   priority, blend radius, blend weight and "is bounded" (`F/Level/Actors/PostFxVolume.h:120-180`,
   defaults in `.cpp:12-15` — priority 0, radius 10, weight 1, bounded). Unreal's
   `APostProcessVolume` carries exactly the same five fields plus a GUID (`P` variables;
   `V` lists `Priority`, `BlendRadius`, `BlendWeight`, `bIsUnbound`, `Settings`, `Size`,
   `VolumeGuid`).
3. **Blending is an ordered fold over the volumes that contain the camera**, starting from the
   project's default settings. Flax sorts ascending by priority, and among equal priorities by size
   *descending* (bigger first, so the smaller volume wins), then folds every volume with
   `settings = lerp(settings, volume.settings, weight)` per overridden field
   (`F/Renderer/RenderList.cpp:323-331`, `:372-381`). Unreal's `Size` is documented as "an
   additional sort key if Priority is equal" (`V`), with a GUID as a deterministic tiebreak (`P`).
4. **Weight**: unbound volumes use their blend weight everywhere; bounded volumes are collected only
   when the camera is inside, and the weight ramps with the distance to the box so entering is a
   transition, not a switch (`F/Level/Actors/PostFxVolume.cpp:19-42`). Unreal measures the same
   transition *outside* the bounds: the blend radius is "the radius around the volume that is used
   for blending" (`U`).
5. **Booleans and enums do not lerp**: Flax takes the volume's value once the weight reaches one
   half (`isHalf = weight >= 0.5`, `F/Graphics/PostProcessSettings.cpp:8-14`).
6. **The effects themselves are a fixed pipeline of full-screen work over a handful of textures**,
   not a graph the artist reorders: bloom runs before tone mapping, and colour grading, vignette
   and grain run after it (`F/Shaders/PostFX/PostProcessing.shader:270-490`, `:683-730`). Bloom is a
   bright pass with a Karis average and a soft-knee threshold, a 9-tap tent downsample chain and a
   dual-filter upsample chain whose per-mip weight is `lerp(BaseMix, HighMix, mipFade)`, all at half
   resolution, with the mip count stopping at a 16-pixel smallest mip
   (`F/Renderer/PostFX/PostProcessingPass.cpp:233-248`).
7. **Grading math**: saturation lerps from luma, contrast pivots around 0.18, then gamma, gain and
   offset, per tonal range, in ACEScg (`F/Shaders/PostFX/ColorGrading.shader:107-130`). Tone mapping
   is a separate axis with `None`, `Neutral`, `ACES` and `AGX` modes (`:141-260`), default ACES
   (`F/Graphics/PostProcessSettings.h:642`).
8. **Custom screen effects are a different mechanism**: post-process *materials*, at most eight per
   volume, each with a location in the pipeline (before/after post-processing, before the forward
   pass, before reflections, after anti-aliasing) and a blendable priority. Unreal models the same
   thing as `WeightedBlendables` with a `BlendableLocation` (before bloom, before DOF, after DOF,
   replacing the tonemapper, SSR input, …) (`B`).

## 1. What Flax renders, group by group

Flax's manual lists thirteen groups; each is a struct with an override mask, a `BlendWith` and a
place in the pipeline.

| Group | Parameters (`F/Graphics/PostProcessSettings.h`) | Where it runs |
|---|---|---|
| Ambient occlusion | `Enabled`, `Intensity`, `Power`, `Radius`, `FadeOutDistance`, `FadeDistance`, `DepthResolution` (`:199-260`) | before lighting |
| Global illumination | `Mode`, `Intensity`, `BounceIntensity`, `TemporalResponse`, `Distance`, `IndirectShadowsStrength`, `FallbackIrradiance`, `IndirectResolution`, `Reflections`, `ReflectionsResolution` | during lighting |
| Bloom | `Enabled`, `Intensity` 1, `Threshold` 1, `ThresholdKnee` 0.5, `Clamp` 3, `BaseMix` 0.6, `HighMix` 1 (`:517-571`) | before grade |
| Tone mapping | `WhiteTemperature` 6500, `WhiteTint`, `Mode` = ACES (`:630-642`) | grade pass |
| Color grading | `ColorSaturation`/`Contrast`/`Gamma`/`Gain`/`Offset` per master/shadows/midtones/highlights, `ShadowsMax`, `HighlightsMin`, LUT + weight (`:810-834`) | grade pass |
| Eye adaptation | `Mode`, `SpeedUp`, `SpeedDown`, `PreExposure`, `PostExposure`, `Min/MaxBrightness`, histogram percentiles | frame start |
| Camera artifacts | `VignetteIntensity` 0.4, `VignetteColor`, `VignetteShapeFactor` 0.125, `GrainAmount`, `GrainParticleSize`, `GrainSpeed`, `ChromaticDistortion`, `ScreenFadeColor` (`:1183-1195`) | after grade |
| Lens flares | textures, `Intensity`, `Ghosts`, `HaloWidth`, `HaloIntensity`, `GhostDispersal`, `Distortion`, threshold bias/scale, dirt intensity | composite |
| Depth of field | `Enabled`, `BlurStrength`, `FocalDistance`, `FocalRegion`, near/far ranges, bokeh shape and thresholds | after AA, before bloom |
| Motion blur | `Enabled`, `Scale`, `SampleCount`, `MotionVectorsResolution` | needs motion vectors |
| Screen space reflections | `Intensity`, `TraceMode`, resolutions, `RoughnessThreshold`, temporal flags | during lighting |
| Anti-aliasing | `Mode` (FXAA/SMAA/TAA), TAA jitter/sharpness/blending, CAS amount | after lighting |
| PostFx materials | up to 8 material references | per location |

Two things matter for luna more than the list: every one of these is a **plain data block** the
renderer reads each frame, and the renderer's decision to run a pass is derived from the blended
block (`F/Renderer/Renderer.cpp:381-430` turns the blend into `RenderSetup` flags such as
`UseMotionVectors`).

## 2. How a frame gets its settings

Flax:

1. `Renderer::Setup` calls `Task->CollectPostFxVolumes(renderContext)` and then
   `List->BlendSettings()` (`F/Renderer/Renderer.cpp:381-382`).
2. Collection walks every scene's registered `PostFxVolume` actors (they register themselves on
   enable, `F/Level/Actors/PostFxVolume.cpp:196-200`) and each computes its weight against
   `View.WorldPosition` (`:19-42`).
3. `BlendSettings` sorts and folds from `Graphics::PostProcessSettings`, the project default
   (`F/Renderer/RenderList.cpp:372-381`).
4. The pass reads the finished `RenderList::Settings`, e.g. `data.BloomIntensity =
   settings.Bloom.Intensity` only when bloom is on (`F/Renderer/PostFX/PostProcessingPass.cpp:305-340`).

Unreal's shape is the same (camera settings, then sorted volumes, then blendables), with two extra
inputs: the **camera component's own post-process settings with a blend weight**, and **project
defaults** in Project Settings → Rendering → Default Settings (`U` §"Using Post Process Volumes";
`P` variables `Settings`, `BlendWeight`). Its sort keys are priority, then volume size, then GUID.

Both engines blend **per view**, not per frame: each camera gets its own folded settings, which is
why a second camera at another place in the level looks different.

## 3. Details worth copying, and details worth refusing

Worth copying:

- **Per-option overrides.** Without them a volume cannot add one effect to the project look; it must
  restate everything, and every new effect breaks every volume.
- **Priority, then size, then a stable tiebreak.** Size breaks ties so that two overlapping volumes
  of the same priority resolve to "the tighter one wins", which is what an artist means by "inside
  the room".
- **Blend weight as an animatable 0..1 knob**, separate from enable, so gameplay can fade a look in.
- **Bool/enum switch at half weight.** Cheap, deterministic, and it is what both engines do.
- **Effects read one resolved settings block.** No effect queries volumes itself.
- **A bright pass with a Karis average and a soft knee.** Without the Karis average a single
  specular pixel dominates the whole mip chain.

Worth refusing, for luna:

- **Thirteen groups in one struct with 100+ fields.** Flax can do it because C++ structs are free
  and the editor is generated from attributes. In luna every such block is Registry data that must
  be reflected, documented (R6.5), serialised by the asset format and readable by agents; a
  200-field component is a bad interface. The groups luna can actually render go in; the rest stay
  out until their passes exist.
- **A `dynamic_cast` per custom actor per frame** (`F/Graphics/RenderTask.cpp:225-233`). In luna the
  volumes are components with a change log, so a frame looks only at what changed.
- **Post-FX materials as a separate concept with their own eight-slot list.** luna already has
  `RenderPass` entities that draw into named slots (`Slot::AfterLighting`, `Slot::PostProcess`,
  `Slot::Overlay`), which is the same idea with a data-defined location and no fixed slot count. The
  mapping is the decision, not a new mechanism.
- **LUT textures and grading in ACEScg.** A 3D LUT pipeline needs texture arrays, unwrapping and a
  separate grade pass; sRGB master-range grading is enough to prove the management and the effect.

## 4. What luna takes

- **`PostFxVolume` and one component per setting group** (`BloomSettings`, `ExposureSettings`
  and the others, as Flax splits `PostProcessSettings`; each group also on the renderer's
  singleton, where it is the project default that Flax and Unreal keep in settings), each setting
  with an `override_<setting>` bool beside it (ADR 0040), blended per view from the camera
  position:
  unbounded volume, priority, size, stable tiebreak, blend radius outside the bounds (Unreal's
  reading — it is the one that makes "walking in" a transition for a camera, and it needs no
  inside-the-box distance), blend weight, half-weight rule for enums.
- **Effects that the existing frame can render**: bloom (bright pass with Karis average, 9-tap tent
  downsample, dual-filter upsample, base/high mix, clamp), exposure (EV), tone mapping (None /
  ACES / Neutral), colour grading (master saturation, contrast, gamma, gain, offset) and vignette.
  Each is one resolved field group in the same settings block the tonemapper already reads.
- **Everything reachable through eval** because it is Registry data: `ecs.spawn` a volume, `ecs.set`
  the singleton's defaults, and `render.stats` reports the folded settings of the main view and how
  many volumes blended into it.
- **Per-frame cost follows the volumes that changed** and the volumes that contain the camera, and
  a frame with no bloom and no grading records exactly the passes it records today.
