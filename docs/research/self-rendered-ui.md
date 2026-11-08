# Research: architecture of a self-rendered UI in luna

Question (map #59, ticket "Research: architecture of a self-rendered UI in luna"): how should luna build a UI that it draws itself through the RHI and render graph, on native (Vulkan, wgpu) and in the browser (WebGPU, wasm32)? The questions are the text stack, GPU drawing, layout, how the UI tree lives in the ECS, events, input and IME, accessibility, and what existing Rust UIs teach.

Context: R10.0–R10.4 in `docs/requirements.md`. R10.1 makes Godot 4.7's `scene/gui` the reference for **features and behaviour** (every control, what it can do, its configurable look and its interactions). R10.1a says the **architecture is luna's own**: data model, layout, drawing, events and API follow from the archetype ECS with POD components, hot-pluggable modules, the GPU-driven render graph, the C ABI, MCP progressive disclosure and multithreading, with luna names. Events Godot reports as signals must be observable from game code, scripts, C and MCP, through a mechanism luna chooses. Godot is therefore cited below for *what must exist and how it behaves*, never as the shape to copy.

Researched 2026-11-05 to 2026-11-07. Godot source: 4.7.2-stable, read locally (`version.py`: 4.7.2 stable).

Link prefixes used below:
- `GODOT` = https://github.com/godotengine/godot/blob/4.7.2-stable (line numbers from the 4.7.2 tree)
- `LUNA` = this repository at the commit of this note

## TL;DR

- **Text:** parley 0.12 (HarfRust shaping, ICU4X segmentation, BiDi, fontique fallback, IME-aware editor) with skrifa for outlines, hinting and color glyphs; bitmap atlases (R8 coverage + RGBA color) with Godot's subpixel bins and oversampling, and an MSDF atlas per font as Godot's optional mode. Fonts are system fonts natively and fetched bundles on the web.
- **Drawing:** one UI pass family in the render graph, drawn from a persistent GPU primitive pool by vertex pulling. Every primitive (SDF box, nine-patch, glyph, image, triangle) is a fixed-size instance in one buffer; draw order is a `u32` index list; clipping happens in the shader, not with scissors. Batches break only on blend mode, custom shader, render target and, on the portable path, texture page. CPU work and commands follow what changed, not how many widgets exist (the R5.3 rule applied to UI).
- **Color:** UI blends in sRGB-encoded space into an `Rgba8Unorm` target by default (what Godot does without HDR 2D, and what UI designers expect), with an optional linear `Rgba16Float` mode.
- **Layout:** a luna layout system, not taffy and not a port of Godot's `Control`: per-node POD placement (anchors, offsets, grow, min/max size, size policy) plus a closed set of arrangers (stack, grid, flow, padding, center, aspect, split, scroll, overlay, tabs). Two passes: measure (bottom-up by depth level, parallel per level) and arrange (top-down, parallel per level). Godot's container behaviours are the test oracle.
- **ECS:** a widget is an entity with POD components; there is no class hierarchy. Tree links are POD entity fields (`UiNode`), behaviours are systems keyed by components (`Pressable`, `Toggle`, `RangeValue`, `TextEditing`, …), styles are data. Variable-size data (strings, rich text, item lists of huge trees) lives in World-owned blob stores referenced by handle, or as child entities.
- **Events:** an ordered, typed, POD **event log** in the World (generalised as a luna-app "event channel"), written by UI systems in a deterministic order and read with cursors by Rust systems, C, hot modules and MCP. No callbacks, so unloading a module can never leave a dangling handler. State changes are additionally visible through component change logs.
- **Input:** winit IME natively; on the web winit has no IME, clipboard or mobile keyboard, so luna-platform owns a hidden `<textarea>` bridge (eframe's text agent ported). arboard natively, `paste` / `copy` / `cut` events on the web, gilrs for gamepads. Routing follows Godot's observable rules in one deterministic system.
- **Accessibility:** AccessKit 0.25 with accesskit_winit 0.34 natively, one node per widget entity, incremental updates from change logs. No AccessKit web adapter exists (Godot has none either); web v1 gets the text bridge and an `aria-live` region.

## 1. Text stack

### 1.1 What Godot covers (the feature reference)

- Godot's advanced text server (`GODOT/modules/text_server_adv`) is FreeType 2.14.3 + HarfBuzz 14.2.0 + ICU4C 78.3 (BiDi through `ubidi_*`, breaking through ICU break iterators) + Graphite 1.3.14 + msdfgen 1.13 (`GODOT/thirdparty/README.md#L359`, `#L444`, `#L472`, `#L486`, `#L878`; `text_server_adv.cpp#L5626-L5638`). A fallback server without BiDi or complex shaping exists (`text_server_fb`).
- Features to cover: font fallback chains and system fonts, OpenType features and variable-font coordinates per font, emoji and color fonts, hinting modes, LCD subpixel AA, subpixel positioning, MSDF fonts (scalable text for 3D and zoomed UI), oversampling for HiDPI, outlines, BiDi with structured-text overrides, justification (kashida, word), ellipsis / trimming, autowrap modes, rich text (`RichTextLabel` with BBCode, inline images, tables, effects).
- Subpixel positioning: in automatic mode Godot uses quarter-pixel positions up to 16 px, half-pixel up to 20 px and none above (`GODOT/servers/text/text_server.h#L172-L173`).

### 1.2 Crates (crates.io, 2026-11-07)

| Crate | Version | Date | License | Role |
|---|---|---|---|---|
| parley | 0.12.0 | 2026-10-09 | Apache-2.0 OR MIT | rich-text layout: styles per range, line breaking, alignment, selection and cursor geometry, `PlainEditor` (with IME preedit) |
| parley_engine | 0.12.0 | 2026-10-09 | Apache-2.0 OR MIT | parley's shaping and analysis core: depends on harfrust ^0.12, skrifa ^0.44, icu_segmenter / icu_properties / icu_normalizer / icu_locale_core ^2.3 ([deps](https://crates.io/api/v1/crates/parley_engine/0.12.0/dependencies)) |
| fontique | 0.12.0 | 2026-10-09 | Apache-2.0 OR MIT | font enumeration and fallback by script and locale; system backends optional (fontconfig, CoreText, DirectWrite; read-fonts ^0.41) ([deps](https://crates.io/api/v1/crates/fontique/0.12.0/dependencies)) |
| harfrust | 0.15.0 | 2026-10-22 | MIT | HarfBuzz's official Rust port of its shaper ([harfbuzz/harfrust](https://github.com/harfbuzz/harfrust)) |
| skrifa | 0.49.0 | 2026-10-21 | MIT OR Apache-2.0 | fontations: outlines, variable fonts, hinting (TrueType interpreter and autohinter), COLRv0/v1 through `ColorPainter`, bitmaps |
| swash | 0.2.10 | 2026-07-17 | Apache-2.0 OR MIT | scaler and rasterizer (Bevy rasterizes parley's glyphs with it) |
| zeno | 0.3.3 | 2025-05-08 | Apache-2.0 OR MIT | path rasterizer used by swash |
| cosmic-text | 0.19.0 | 2026-04-22 | MIT OR Apache-2.0 | alternative stack: fontdb, harfrust ^0.5, skrifa ^0.40, unicode-bidi, unicode-linebreak, optional swash ([deps](https://crates.io/api/v1/crates/cosmic-text/0.19.0/dependencies)) |
| unicode-bidi | 0.3.18 | 2024-12-16 | MIT OR Apache-2.0 | UAX #9 (used by cosmic-text) |
| unicode-linebreak | 0.1.5 | 2023-07-25 | Apache-2.0 | UAX #14, Unicode 15 data, no dictionary breaking |
| icu_segmenter / icu_properties | 2.4.0 | 2026-10-22 | Unicode-3.0 | ICU4X: grapheme, word, line breaking with dictionary / LSTM models for Thai, Lao, Khmer, Burmese and CJK |
| rustybuzz | 0.20.1 | 2024-11-12 | MIT | the older shaper port; harfrust is its successor |
| etagere | 0.3.0 | 2026-03-18 | MIT OR Apache-2.0 | shelf atlas allocator (glyphon, GPUI, iced) |
| fdsm | 0.8.0 | 2025-10-02 | MIT | pure-Rust MSDF generation (msdfgen's algorithm) |

### 1.3 parley vs cosmic-text

- **parley** (linebender) is where the ecosystem converged in 2025–2026: Bevy moved from cosmic-text to parley in 0.19 and uses parley 0.11 + swash in 0.20 ([Bevy 0.19 post](https://bevy.org/news/bevy-0-19/)); Masonry and Slint use it; egui moved to the same building blocks (skrifa + harfrust) without parley itself (§7). It shapes with HarfRust, segments with ICU4X, does BiDi, fallback through fontique, and its `PlainEditor` carries IME preedit, selection and cursor movement. wasm32 builds in upstream CI. Gaps: no ellipsis / trimming, no vertical text, no re-shaping of single lines after breaking; its API changes between 0.x releases.
- **cosmic-text** (System76) is mature for desktop editing (COSMIC terminal / editor, iced via glyphon) but has no IME preedit model, no COLRv1, uses `unicode-linebreak` (Unicode 15, no dictionary breaking for Thai and similar scripts) and older harfrust / skrifa majors.
- **Version fragmentation**: parley_engine 0.12 pins harfrust ^0.12 and skrifa ^0.44 while the latest are 0.15 and 0.49, and cosmic-text pins harfrust ^0.5 / skrifa ^0.40. Using parley plus a direct skrifa dependency means either matching parley's skrifa version or carrying two copies.
- **HarfRust performance**: the HarfRust project reports being within roughly 25% of C HarfBuzz; other reports put it around 2.4× slower. The numbers were not reproduced here; shaping is cached per text node, so it matters for large documents and first frames, not steady state.
- **ICU4X data on wasm**: dictionary and LSTM segmentation data is on the order of 3 MB. It should be a feature (or a fetched asset) so wasm builds that do not need Southeast Asian line breaking do not pay for it.

### 1.4 Fonts on native and in the browser

- Native: fontique enumerates system fonts (fontconfig, CoreText, DirectWrite) and picks fallbacks by script and locale.
- Browser: there is no font enumeration API usable here, so wasm builds ship fonts. A default UI font plus Noto subsets per script and an emoji font are fetched as assets on demand (luna-platform's async asset IO); CJK fonts are several MB each and must not be in the base bundle. Godot's web export also bundles its fonts rather than reading system fonts.

### 1.5 Glyph rendering

- **Bitmap atlas, default**: glyphs rastered at physical size (oversampling = UI scale × content scale, as Godot does), with subpixel x positions in bins following Godot's automatic rule (4 bins ≤ 16 px, 2 bins ≤ 20 px, 1 above). GPUI uses 4 x-variants (`SUBPIXEL_VARIANTS_X = 4`), egui and Bevy use binning too (§7). Atlases: an `R8Unorm` coverage atlas (tinted in the shader) and an `Rgba8Unorm` color atlas for emoji and COLR glyphs, both as `D2Array` pages packed with etagere, updated with partial texture writes. Hinting through skrifa where the font asks for it.
- **MSDF, per font**: Godot's `multichannel_signed_distance_field` font option is a separate atlas of RGBA distance fields generated with fdsm, drawn with Godot's formula (`canvas.glsl#L606-L626`, §2.1). It serves scaled UI, 3D world text and outlines; small text stays on the bitmap path, where MSDF loses hinting and thin features.
- **Color glyphs**: COLRv0/v1 through skrifa's `ColorPainter` rastered into the color atlas; CBDT / sbix bitmaps copied in; SVG-in-OpenType glyphs are not covered by the fontations stack (resvg would be needed; deferred).
- **Gamma and blending**: coverage is blended in the same sRGB-encoded space as the rest of the UI (§2.3), which is what Godot does; a contrast / gamma tweak for light-on-dark text is a shader constant, not a separate path.
- **LCD subpixel AA** (a Godot font option): coverage per channel blended with a constant blend color per text color, Godot's portable trick (§2.1). It needs blend constants in the RHI; deferred after grayscale AA.

## 2. GPU drawing of UI

### 2.1 What Godot does (behaviour to cover, not design to copy)

Batching in the RD canvas renderer:
- Items are culled into z buckets from -4096 to 4096 (`GODOT/servers/rendering/renderer_canvas_cull.cpp#L71-L109`). Within a bucket the order is: children drawn behind the parent, the item, the other children (`#L479-L492`). y-sort orders by `ysort_xform.origin.y`, tie broken by index (`#L434-L464`). Items with accumulated `modulate.a < 0.007` are skipped; clip rects smaller than 0.5 px cull their item (`#L410-L425`).
- Commands become 128-byte `InstanceData` records (`GODOT/servers/rendering/renderer_rd/renderer_canvas_render_rd.h#L356-L380`) bound as an instance-rate vertex buffer (`renderer_canvas_render_rd.cpp#L1962-L2013`). A rect or nine-patch is one instanced draw of 6 indices with the corner from `gl_VertexIndex` (`#L3060-L3083`).
- A batch breaks on: clip owner change (`#L2201-L2205`), material change (`#L2209-L2233`), lighting on/off, command type change (rect / nine-patch / primitive), LCD on/off or a different LCD text color, MSDF parameters, texture state (`#L2464`), and every polygon, mesh, multimesh and particles command (`#L2613-L2857`). Transform and modulate do not break batches.
- Textures are not bindless: set 3 holds color, normal, specular and a sampler, cached in an LRU of uniform sets keyed by texture state (`renderer_canvas_render_rd.h#L468-L503`).
- The instance ring holds 16384 × 128 B by default (`GODOT/servers/rendering/rendering_server.cpp#L3684`).
- **StyleBoxFlat is CPU-tessellated**, not an SDF (`GODOT/scene/resources/style_box_flat.cpp#L316-L645`): arcs of `corner_detail + 1` points (default 8, range 1–20), a feather ring of `aa_size / oversampling` (one physical pixel), a shadow drawn as a ring fading linearly to alpha 0 (not a blur), borders with optional `blend_border`, skew per vertex. It ends in `canvas_item_add_triangle_array`, which creates a **dedicated vertex buffer, index buffer and vertex array per command** (`renderer_canvas_render_rd.cpp#L105-L333`): one GPU allocation and one unbatched draw per flat panel per redraw.
- StyleBoxTexture is one quad sliced in the fragment shader with stretch / tile / tile-fit per axis (`GODOT/servers/rendering/renderer_rd/shaders/canvas.glsl#L435-L476`).
- Clipping: `clip_contents` is a hardware scissor of the item's rounded, axis-aligned bounding box intersected with the ancestor clip (`renderer_canvas_cull.cpp#L383-L428`; `renderer_canvas_render_rd.cpp#L2310-L2319`), so a rotated clipping control clips to its AABB. `clip_children` and CanvasGroup render children into the back buffer and composite them with the parent's alpha (`renderer_canvas_cull.cpp#L192-L264`).
- MSDF text: `px_size = max(0.5 * dot(px_range / msdf_size, 1 / fwidth(uv)), 1)`, distance = median of RGB, outline from alpha as a true SDF (`canvas.glsl#L606-L626`).
- LCD subpixel text uses no dual-source blending: color `src = CONSTANT_COLOR, dst = ONE_MINUS_SRC_COLOR`, the text color set as the blend constant per batch (`renderer_canvas_render_rd.cpp#L1507-L1515`, `#L3067-L3069`), hence one batch per text color.
- Blend modes (CanvasItemMaterial): mix, add, sub (reverse subtract), mul (`DST_COLOR, ZERO`), premultiplied alpha, disabled (`GODOT/servers/rendering/renderer_rd/storage_rd/material_storage.cpp#L651-L712`).
- **Color space:** without `use_hdr_2d` the 2D target is `R8G8B8A8_UNORM` and 2D blends in **sRGB-encoded space**; with it, `R16G16B16A16_SFLOAT` in linear space with every color linearized (`GODOT/servers/rendering/renderer_rd/storage_rd/texture_storage.cpp#L5285-L5291`; `renderer_canvas_render_rd.cpp#L672-L730`). 3D is tonemapped and encoded to sRGB before 2D draws on top (`GODOT/servers/rendering/renderer_rd/renderer_scene_render_rd.cpp#L752`).
- No stencil in 2D; 2D MSAA is opt-in (`Viewport.msaa_2d`).

Embedded windows, SubViewport, scale:
- Web has no native subwindows, so every Window is embedded there (`GODOT/platform/web/display_server_web.cpp#L1201-L1231`). An embedded window is a viewport rendered to a texture and drawn on canvas layer 1024 (`GODOT/scene/main/viewport.cpp#L287-L420`).
- SubViewport renders to a ViewportTexture with update modes; there is no engine path for input into UI shown in 3D, users push input themselves.
- Content scale modes (disabled / canvas items / viewport) and aspects (ignore, keep, keep width, keep height, expand) are in `GODOT/scene/main/window.cpp#L1302-L1446`. Font oversampling follows the stretch scale, so layout is in logical units and glyphs raster at physical size (`viewport.cpp#L1133-L1171`, `GODOT/scene/main/canvas_item.cpp#L143-L180`).

### 2.2 What luna has today

- The render graph and RHI already carry two overlay-style producers: the debug draw overlay (`debug_draw` pass after `tonemap`, vertex pulling from storage buffers, one `Draw` per item kind, bindless and portable from the same WGSL; `LUNA/docs/design/renderer.md`) and strands/dynamic meshes, which other modules feed through renderer-consumed World resources (`RenderStrands`, `RenderDynamicMeshes`). `luna.physics_hair` creates GPU buffers on the renderer's device through `Renderer::device()` (`LUNA/crates/luna-physics-module/src/hair.rs#L396`). A UI module can follow the same pattern.
- RHI gaps for UI (`LUNA/crates/luna-rhi/src/command.rs`, `types.rs`): no `SetScissor` / `SetViewport` command, no stencil, no MSAA, no blend constants and no dual-source blending; `BlendMode` is `Replace | Alpha | PremultipliedAlpha | Additive` (no subtract, no multiply). It has `R8Unorm`, `Rgba8Unorm(Srgb)`, `D2Array` views and partial texture writes (`origin` in `types.rs#L492-L497`), which is what glyph and image atlases need.
- The frame's persistent output is `Rgba8UnormSrgb`; the `present` pass copies it to the surface with a manual sRGB encode where needed.

### 2.3 Design options

| Question | Option A | Option B | Choice for luna |
|---|---|---|---|
| Boxes (flat style) | CPU tessellation (Godot, egui) | Instanced quad + SDF fragment shader (bevy_ui, iced, GPUI) | **B.** One instance per box, resolution independent, nothing re-tessellated on resize. Godot's `corner_detail` look (visible chamfers at 1–3) is reproduced by polygonising the arc in the SDF; its linear shadow ring is a falloff curve in the same shader. |
| Clipping | Scissor per clip (Godot) | Clip-rect index per instance, tested in the shader | **B.** No batch breaks on clip changes, rotated and rounded clips come for free, and the RHI needs no scissor. `clip_children` / canvas groups become offscreen passes in the graph. |
| Textures | Batch per texture | Texture slot per instance | Bindless (Vulkan, wgpu-extended): slot per instance, no breaks. Portable (WebGPU): glyph, icon and small-image atlases as `D2Array` pages; a page change or a large user texture (viewport textures) breaks the batch. |
| Order | CPU sorts, rebuilds an instance stream each frame | Persistent primitive pool + `u32` draw-order list | **B.** Primitives keep their slots; only changed widgets rewrite theirs; the order list is rebuilt only when tree order or z changes. |
| Culling | CPU | GPU compute compaction into an indirect draw | Start with CPU (UI sizes are thousands, not millions); keep the order list on the GPU so a compute pass that drops primitives outside their clip and the viewport can be inserted later without changing producers. |
| Blending space | linear (`-Srgb` target) | sRGB-encoded (`Unorm` target) | **Encoded by default**, linear `Rgba16Float` as an option (Godot's `use_hdr_2d`). Requires the frame output to become `Rgba8Unorm` holding encoded values (tonemap encodes in the shader), so the UI pass can blend straight onto it. |
| LCD text | dual-source (Vulkan only) | blend constant per text color (Godot, portable) | Grayscale AA first; LCD later via blend constants, which need a small RHI addition. |

### 2.4 Integration as render-graph passes

- `ui` render pass per UI root (screen, embedded window layer, or offscreen target), after `tonemap` and the debug overlay, before `present`, color attachment `Load`, no depth. Vertex pulling from storage buffers in portable WGSL; the bindless variant comes from the same text, like every other pass.
- UI drawn into a texture (SubViewport equivalents, world-space UI) is the same pass with an offscreen target; the 3D scene samples it as a material texture. World-space UI input is a ray → UV → local point mapping done by the UI module, not by game code.
- HiDPI: layout in logical units; the pass transforms by the root's scale; glyphs and SDF feathers are rastered at physical size (Godot's oversampling, `style_box_flat.cpp#L500-L512`).

## 3. Layout

### 3.1 Godot's observable rules (the feature reference)

- Placement: each edge is `offset + anchor × parent_size`; when the size falls below the minimum, the grow direction (begin / end / both) decides which edges move (`GODOT/scene/gui/control.cpp#L2165-L2260`). Maximum size (new in 4.7, `custom_maximum_size`) is applied after the minimum and wins. Rotation, scale and pivot never affect layout (`#L742-L776`).
- Minimum size = max(widget minimum, custom minimum) (`#L2131-L2149`). Changes propagate upward, deduplicated and deferred (`#L1893-L1929`); containers re-sort children when a child's size flags, min/max size or visibility change (`GODOT/scene/gui/container.cpp#L37-L63`, `#L156-L168`). Everything settles before rendering.
- Height-for-width is a feedback loop: an autowrapping Label reports minimum width 1, reshapes when resized and requests a new minimum (`GODOT/scene/gui/label.cpp#L360-L363`, `#L1002-L1009`).
- Fitting a child into a slot: without FILL the child gets `max(min(desired, slot), min)`, aligned begin / center (floored) / end, RTL-aware horizontally (`container.cpp#L109-L154`).
- Box distribution, integer pixels: `free = max(0, size − (n−1)·separation − Σmin)`; expanding children share their own minimums plus the free space by stretch ratio; a child violating its min or max is frozen and the loop restarts; fractional pixels go to an error accumulator; the last expanding child snaps to the end (`GODOT/scene/gui/box_container.cpp#L45-L289`).
- Grid: a column expands if any cell in it expands, expanding columns share equally, leftovers go to the first columns (`GODOT/scene/gui/grid_container.cpp#L93-L260`). Flow: greedy wrap, expanding children get `min + free × ratio`, plus last-line alignment and reverse fill (`GODOT/scene/gui/flow_container.cpp#L69-L330`). Also margin, panel, center, aspect ratio (fit / cover), split (N children in 4.7), scroll, tab and foldable containers.

### 3.2 Layout engines available in Rust

| Engine | Version (crates.io, 2026-11-05) | Model | Lays out an external tree (ECS) without a mirror | Parallel | Notes |
|---|---|---|---|---|---|
| taffy | 0.15.1, 2026-10-25, MIT | CSS block, flexbox (incl. wrap), grid, floats, RTL, `calc`, absolute/fixed positioning | Yes: low-level traits `TraversePartialTree`, `LayoutPartialTree`, `CacheTree`, `LayoutFlexboxContainer` / `LayoutGridContainer` / `LayoutBlockContainer`, `RoundTree` (examples `custom_tree_vec.rs`, `custom_tree_owned_*.rs`, [taffy v0.15.1](https://github.com/DioxusLabs/taffy/tree/v0.15.1/examples)) | No: `compute_child_layout(&mut self, ..)`, no rayon | Per-node cache with 9 measure slots + final layout (`tree/cache.rs`, `CACHE_SIZE = 9`); `mark_dirty` clears ancestors. README benchmarks vs Yoga 3.2.1 (M1 Pro): 10k nodes "huge nested" 2.69 ms vs 3.29 ms; 100k deep auto-size 164 ms vs 2.35 s. 0.15 sped grid up ~60%, flex ~15% ([CHANGELOG](https://github.com/DioxusLabs/taffy/blob/v0.15.1/CHANGELOG.md)). Users: Servo/Blitz, Bevy, Slint, Zed, Floem |
| morphorm | 0.9.0, 2026-07-17, MIT | vizia's model: row / column / overlay / grid; units pixels, percentage, stretch, auto; space around children | Yes: generic over `Node { Store, Tree }` and `Cache` | No: one depth-first pass | Closest existing model to Godot's containers (stretch ≈ expand + stretch ratio) |
| Clay (C) | header-only; Rust binding `clay-layout` 0.4.0 | immediate-mode, rebuilt every frame, emits culled render commands | n/a (rebuilt) | No | Its README warns the text-measure callback "can easily become the dominant overall layout cost" ([nicbarker/clay](https://github.com/nicbarker/clay)) |
| Yoga | Rust binding `yoga` 0.5.0 (2025-01) | flexbox | via its own nodes | No | Binding looks stale; taffy matches or beats it in every README benchmark |

How others use them:
- **Bevy 0.20 mirrors the ECS tree into taffy**: a `UiSurface` resource with `entity_to_taffy: EntityHashMap` and a `TaffyTree`, a 778-line style conversion and a children resync on every change, plus an `unsafe impl Send/Sync` that holds "as long as calc is not used" ([bevy_ui v0.20.1 `layout/ui_surface.rs`, `layout/convert.rs`](https://github.com/bevyengine/bevy/tree/v0.20.1/crates/bevy_ui/src/layout)).
- **Masonry** uses Flutter-style box constraints with dirty-flag passes (mutate, update tree, layout, compose, paint, accessibility) and a loop cap that defers leftover work to the next frame ([xilem `masonry/doc/pass_system.md`](https://github.com/linebender/xilem/blob/v0.4.0/masonry/doc/pass_system.md)). It is the cleanest published incremental model.
- No Rust UI lays out in parallel. Servo's parallel layout is the only known precedent (not verified here).

### 3.3 What luna needs from layout, and the options

Requirements that follow from R10.1 / R10.1a: Godot's behaviours must be expressible (anchors relative to the parent rect, grow direction on minimum-size violation, size flags fill / expand / shrink begin / center / end with stretch ratios, min and max sizes, height-for-width text, every container kind); layout state must be POD components; relayout must be incremental (only what changed); it should use row-range parallelism where it pays; C and MCP must see the inputs and results as plain component fields.

| Option | Godot behaviours | ECS fit | Incremental | Parallel | Verdict |
|---|---|---|---|---|---|
| A. taffy (CSS) via low-level traits | Box ≈ `flex-basis:0; grow:ratio`, anchors ≈ absolute insets with `calc(% + px)`. No equivalent for grow begin / both, expand-plus-shrink-center alignment inside an expanded slot, Godot grid column rules or flow's last-line alignment (§3.1). Pixel results differ (integer accumulation, last-child snap) | Style is not POD (grid templates are `Vec`s); needs a conversion per node | Yes (caches) | No | Useful only as an *additional* CSS arranger later; not the base |
| B. morphorm | Close for stacks and stretch, nothing for anchors / grow, would need a fork | Good (external store) | Partial | No | Too close to "almost"; forking costs more than writing the arrangers |
| C. Port Godot's `Control` / `Container` code | Exact | Poor: virtual methods per class, deferred-call cascades, signals between parent and child | Godot's own dirty propagation | No | Contradicts R10.1a |
| **D. luna layout: placement + closed set of arrangers, two passes** | All of §3.1 expressed as data; Godot's algorithms are the test oracle | Native: inputs and outputs are POD components | Dirty sets from change logs | Measure and arrange per depth level | **Chosen** |

Option D in detail:
- **Placement** (`UiPlace` component): anchors `[f32; 4]`, offsets `[f32; 4]`, grow per axis, minimum and maximum size, size policy per axis (fill / expand / begin / center / end) and stretch ratio. A node without an arranging parent resolves its rect from these directly (`edge = offset + anchor × parent_size`, then the grow rule), which is a pure per-node function of the parent rect: trivially parallel.
- **Arrangers** (one POD component each, chosen by the parent): `UiStack { axis, separation, align }`, `UiGrid { columns, h_sep, v_sep }`, `UiFlow { axis, wrap_align, reverse }`, `UiPadding`, `UiCenter`, `UiAspect`, `UiSplit`, `UiScroll`, `UiOverlay` (stacks children, like Godot's panel / margin containers), `UiTabs`. Godot's container classes map onto these plus a style; a "MarginContainer" is `UiPadding`, an "HBoxContainer" is `UiStack { axis: x }`. Each arranger is a pure function `(parent rect, children's measured sizes and policies) → children's rects`, implemented once in Rust and shared by every widget kind.
- **Measure pass, bottom-up**: a node's minimum (and desired) size from its own content (text, icon, style margins) and its arranger over its children's measured sizes. Processed by depth level from the deepest up; nodes in one level are independent, so a level is a parallel loop. Text measurement, the expensive part (Clay's warning above), runs in this pass and is parallel per text node.
- **Arrange pass, top-down**: by depth level from the roots; each arranger writes its children's rects; nodes in a level are independent.
- **Height-for-width**: measure takes an optional width constraint (two-phase like taffy / Flutter) instead of Godot's frame-to-frame feedback, so wrapped text settles in one frame. The observable result (wrapped label gets the height its width needs) is the same.
- **Incremental**: change logs (`World::track_changes`, `LUNA/crates/luna-ecs/src/world.rs#L443-L463`) on `UiPlace`, the arrangers, text and style handles give the dirty set. Measure re-runs for dirty nodes and walks up while a node's measured size actually changes (Godot stops the same way, `control.cpp#L1877-L1891`); arrange re-runs under nodes whose rect or children changed. A node with a fixed size whose rect did not change is a relayout boundary.
- **Pixel rules** (integer distribution, error accumulation, snapping) are part of each arranger's spec and tested against Godot-derived golden cases.
- **taffy** stays an optional future arranger (`UiCss` with flex / grid) for users who want CSS semantics; luna would implement taffy's low-level traits over its own components, never a mirror. Not needed for R10.1.

## 4. The UI tree in an archetype ECS

### 4.1 Constraints from luna

- `luna-ecs` has no hierarchy or relationships (out of v1, `LUNA/docs/design/ecs.md`), so the UI defines its own tree links.
- Components are POD with reflected layouts; variable-size data lives in host-owned blobs referenced by handle (`LUNA/docs/research/hot-plug-modules.md`, rule 7); all persistent state is in the World; modules talk only through World data and capabilities, never function pointers (`LUNA/docs/design/modules.md`, rules 1–3).
- Static modules keep Rust resources in the World that survive disable / enable (`RenderAssets`, `DebugDraw`); hot modules can only query, use deferred commands and call host functions (`LunaHostV1`, prefix-extensible, `LUNA/crates/luna-abi/src/lib.rs#L68-L71`).
- Change logs give exact per-component dirty lists.

### 4.2 Options

| | Entities + POD components (chosen) | A separate tree owned by the UI module |
|---|---|---|
| Hot-plug | Data survives `luna.ui` disable / reload and widget-module reloads; nothing points into module memory | The tree dies with the module unless serialized; a reload must rebuild it |
| C, scripts, hot modules | Already work: `luna_query_*`, `luna_entity_*`, reflection | Need a parallel API for every operation |
| MCP | `ecs.get` / `ecs.query` see widgets for free; `ui.*` capabilities add tree-shaped views | Everything through bespoke capabilities |
| Traversal cost | Random access by entity per link (location-table lookup) | Pointer chasing in one arena |
| Parallelism | Row-range queries and per-level loops | Up to the module |

The traversal cost is handled by a **derived cache**: the module keeps, per UI root, pre-order arrays (entity, depth, parent index, subtree end) rebuilt when tree links change (change log on `UiNode`). Caches are allowed in module memory as long as they can be rebuilt from the World (`modules.md`, rule 2). Masonry's arena (`masonry_core/src/core/widget_arena.rs`) is the same idea as the primary store; luna makes it a cache.

### 4.3 Components (names illustrative; the design ticket fixes them)

- **Tree**: `UiNode { parent, first_child, last_child, next_sibling, prev_sibling }` (all `entity` fields, so C and reflection see them as entities), `UiRoot { target, scale, layer }` for screens, embedded windows and offscreen targets.
- **Layout in**: `UiPlace`, one arranger component (§3.3), `UiVisible`. **Layout out**: `UiRect { position, size, clip_index }`, `UiTransform` (rotation, scale, pivot, applied after layout like Godot), `UiMeasured`.
- **Look**: `UiStyle { class, variation }` (interned name ids), `UiThemeRoot { theme }`, `UiModulate { color, self_color }`, `UiZ { index, relative }`, `UiClip`.
- **Behaviour** (one component per capability, combined freely): `Pressable { mode, state }`, `Toggle { on, group }`, `RangeValue { min, max, step, page, value, flags }`, `Focusable { mode, next, prev, neighbours[4] }`, `PointerFilter { stop | pass | ignore }`, `Hoverable`, `Draggable`, `DropTarget`, `TextLabel { text: blob, align, wrap, .. }`, `TextEditing { caret, anchor, preedit: blob, .. }`, `Scrollable`, `Tooltip { text: blob }`.
- **A "widget" is an archetype**: a button is `UiNode + UiPlace + UiRect + UiStyle + Pressable + Focusable + PointerFilter + TextLabel`; a check box adds `Toggle`; a slider is `RangeValue + Draggable` with a grabber child. Spawn helpers (Rust bundles, C helpers, an MCP `ui.spawn { kind }`) build the common ones; nothing stops a game from building new combinations. Behaviours are systems keyed by their component (one press state machine for every pressable thing), so a new widget kind usually needs no new code.
- **Collections as entities**: items of lists, trees, menus, tab bars and option lists are child entities with an item component (`ListItem`, `TreeItem { collapsed, .. }`, `MenuItem { id, shortcut, checked, .. }`). Godot's `TreeItem` objects and PopupMenu item arrays become ordinary entities that C and MCP can query. Very large lists only spawn entities for visible rows when they opt into virtualization.
- **Blobs**: strings, rich-text runs, large documents (text editors), image bytes and theme tables live in World-owned stores keyed by `u32` handles with generations (`UiText`, …). Rust gets them as resources; C gets `luna_ui_text_get/set`; hot modules need host functions appended to `LunaHostV1` (`blob_get`, `blob_set`) — the one ABI addition the UI needs.
- **Themes as data**: a theme is a table `(class, item) → value` (color, constant, font, font size, icon, style box) held in the theme store. A style box is a POD value (`flat` with radii, borders, colors, shadow, AA, skew; `texture` nine-patch with margins and axis modes; `line`; `empty`). A system resolves each node's effective items into a POD cache (`UiResolvedStyle`) when the node's class, theme root or the theme change. The lookup order is a behaviour to keep (tree distance beats type specificity, variations resolve within one theme; `GODOT/scene/theme/theme_owner.cpp#L178-L262`).

### 4.4 Hot-plug

- `luna.ui` is a **static engine module** (like `luna.renderer`): it owns GPU objects, glyph caches and shaping contexts, which hot modules may not. Disabling it drops those and keeps every UI entity, blob and theme; enabling rebuilds caches from the World.
- **Widget modules are hot-pluggable**: a hot module registers its own components and systems (a color picker, a game HUD) composed from the built-in components. Unloading it removes its systems and capabilities; the entities stay and keep their look and layout (they are plain data drawn by `luna.ui`), they only stop reacting to the removed behaviour.
- Custom drawing from a hot module goes through primitive components (`UiDrawRect`, `UiDrawText`, `UiDrawImage`, `UiDrawPolygon` with a blob) on child entities, never through callbacks.
- Rendering features themselves cannot be hot modules yet (render passes are not data, `LUNA/docs/research/hot-plug-modules.md` rule 16).

## 5. Input

### 5.1 Godot's observable routing rules

- Stage order per event: subwindow forwarding, `_input`, GUI input, shortcuts, unhandled key input, unhandled input, physics picking (`GODOT/scene/main/viewport.cpp#L3489-L3554`).
- Hit test: roots by canvas layer then tree order; children in reverse order; only inside a clipping parent; skips invisible and IGNORE controls; **z_index is ignored** (`viewport.cpp#L1816-L1886`).
- Pointer events bubble to parents in their local coordinates until accepted, a top-level control, or a STOP control (`#L1740-L1783`). **Key events go only to the focus owner and never bubble** (`#L2310-L2319`); then focus navigation (`ui_focus_next`, directional `ui_up` … with a geometric neighbour search, `GODOT/scene/gui/control.cpp#L3290-L3500`).
- Mouse capture: the first press captures; capture is released before the release event is delivered (`viewport.cpp#L1920-L2041`). Touch captures per finger. Drag starts after 10 px; drop walks up `can_drop_data` / `drop_data`. Tooltips after 0.5 s, reset on 5 px movement.
- IME at the widget: inline preedit at the caret, candidate window at the caret's screen position, preedit applied on blur and on click (`GODOT/scene/gui/line_edit.cpp#L124-L147`, `#L1694-L1714`, `GODOT/scene/gui/text_edit.cpp#L3452-L3492`).
- Web: IME through a hidden `contenteditable` div re-focused every 100 ms (`GODOT/platform/web/js/libs/library_godot_input.js#L47-L155`); IME and the virtual keyboard exclude each other (`display_server_web.cpp#L1226-L1230`); the clipboard read returns a cached value refreshed asynchronously, so the first paste can be stale (`#L1030-L1039`).

### 5.2 winit (luna uses 0.30.13)

Prefix `WINIT` = https://github.com/rust-windowing/winit/blob/v0.30.13.

- Keys: `WindowEvent::KeyboardInput { event: KeyEvent, is_synthetic }` with `physical_key`, `logical_key` and `text: Option<SmolStr>` (`WINIT/src/event.rs#L205-L219`, `#L549-L594`). On the web dead keys may arrive as ordinary keys.
- IME: `Ime::{Enabled, Preedit(String, Option<(usize, usize)>), Commit(String), Disabled}`, cursor range in bytes, an empty `Preedit` before each `Commit` (`event.rs#L774-L803`). `set_ime_allowed` (off by default; while on, preedit keys produce no `KeyboardInput`), `set_ime_cursor_area` (X11 uses only the position), `set_ime_purpose` (Wayland only) (`WINIT/src/window.rs#L1213-L1294`). Backends: XIM on X11, `zwp_text_input_v3` on Wayland, IMM32 (not TSF) on Windows, `NSTextInputClient` on macOS.
- **`WindowEvent::Ime` is unsupported on iOS, Android, Web and Orbital** (`event.rs#L224-L230`). The web backend's three IME methods are empty ("no-op as it does not seem there is good support for this on web", `WINIT/src/platform_impl/web/window.rs#L326-L339`); keys are listened to on the focusable canvas (`web_sys/canvas.rs#L100-L108`, `#L270-L316`); `text` is derived from `KeyboardEvent.key` only (`web_sys/event.rs#L172-L183`); there is no composition or `input` event handling anywhere in the web backend. A canvas is not editable, so mobile browsers will not show a keyboard (inferred, not tested on a device). `prevent_default` defaults to true on keydown (`WINIT/src/platform/web.rs#L76-L87`), which eframe's source warns also suppresses copy / paste / cut events (inferred for winit, not measured).
- **winit 0.31.0-beta.4** (2026-10-24, unreleased): `Window::request_ime_update(ImeRequest::{Enable, Update, Disable})` with `ImeCapabilities`, hint, purpose, cursor area and surrounding text; `Ime::DeleteSurrounding`; the old setters deprecated ([winit-core `window.rs#L1376-L1420`](https://github.com/rust-windowing/winit/blob/v0.31.0-beta.4/winit-core/src/window.rs#L1376)). Web still returns `NotSupported` ([winit-web `window.rs#L316-L323`](https://github.com/rust-windowing/winit/blob/v0.31.0-beta.4/winit-web/src/window.rs#L316-L323)). A new clipboard API covers Wayland, X11, macOS and Windows, not the web; file drops become `DragEntered / DragMoved / DragDropped / DragLeft` ([changelog v0.31](https://github.com/rust-windowing/winit/blob/v0.31.0-beta.4/winit/src/changelog/v0.31.md)).
- Other events in 0.30: `Touch` (web through pointer events; not on macOS), pinch / rotation / double-tap gestures on macOS and iOS only, pan on iOS only (`event.rs#L280-L364`); `DroppedFile` / `HoveredFile` on Windows, macOS and X11 only (not Wayland, not web); CSS cursors and custom cursors on the web (`platform_impl/web/cursor.rs`); no clipboard; no gamepads. `ScaleFactorChanged` natively; on the web the scale is `devicePixelRatio` watched with `matchMedia`, and sizes come from a `device-pixel-content-box` `ResizeObserver` (Safari falls back to CSS size × ratio, `web_sys/resize_scaling.rs#L50-L290`).

### 5.3 Text input in the browser

- **eframe's text agent** (egui 0.37.0, [`crates/eframe/src/web/text_agent.rs`](https://github.com/emilk/egui/blob/0.37.0/crates/eframe/src/web/text_agent.rs)) is the only mature Rust implementation. eframe does not use winit on the web. It keeps a hidden `<input>` next to the canvas (opacity 0, `pointer-events: none`, 1×1 px, transparent caret, 16 px font so iOS does not zoom, focused without scrolling). It listens to `compositionstart`, `input` and `compositionend`, and forwards `keydown` / `keyup` from the input while it has focus. In `input` it uses `isComposing` and `inputType` (`insertText`, `insertReplacementText` for iOS autocorrect, `deleteContentBackward`), diffs the field against its previous value to produce delete-surrounding / preedit / text, converts UTF-16 selection offsets for the preedit highlight, and moves the field to the caret rectangle every frame. Special cases: `keyCode` 229 (Android Gboard backspace and correction) and 0 (iOS Korean). Password fields take only `insertText` and never become `type=password`, so password managers stay out.
- Bevy (main, 2026-11) relies on winit's `Ime` events only, so it has no IME and no mobile keyboard on the web (inferred from source).
- Godot web uses a hidden `contenteditable` div for IME and a separate hidden input for the virtual keyboard; the two exclude each other (§5.1).
- Browser APIs ([MDN browser-compat-data](https://github.com/mdn/browser-compat-data)): `CompositionEvent` everywhere; `InputEvent.inputType` Chrome 60, Firefox 66, Safari 10.1; `beforeinput` Chrome 60, Firefox 87, Safari 10.1; `inputmode` Chrome 66, Firefox 95, iOS Safari 12.2. **EditContext** only in Chrome / Edge 121+ and **VirtualKeyboard** only in Chrome 94+: Chromium-only enhancements, not a base.

### 5.4 Clipboard, gamepads, drag and drop, dialogs

- **arboard 3.7.0** (2026-10-15, MIT/Apache; [README](https://github.com/1Password/arboard/blob/v3.7.0/README.md)): Linux, macOS, Windows, text and images. Wayland through `wayland-data-control` (needs `ext-data-control-v1` or `wlr-data-control`, which not every compositor offers; GNOME not verified). On X11 / Wayland a background thread serves paste requests and the content is lost when the `Clipboard` is dropped, so it must be kept alive. No wasm. egui-winit uses smithay-clipboard 0.7.2 on Wayland (standard data-device protocol, no data-control needed) and arboard elsewhere ([egui-winit Cargo.toml](https://github.com/emilk/egui/blob/0.37.0/crates/egui-winit/Cargo.toml#L46)).
- **Browser**: `navigator.clipboard` needs a secure context; reads prompt (Chromium permission, Firefox / Safari a one-item paste menu), writes need a user gesture; `readText` since Chrome 66, Firefox 125, Safari 13.1 ([MDN Clipboard API](https://developer.mozilla.org/en-US/docs/Web/API/Clipboard_API#security_considerations)). The `paste` / `copy` / `cut` events' `clipboardData` works everywhere without prompts. eframe reads pastes from the `paste` event, runs one UI frame synchronously inside `copy` / `cut` handlers to fill `clipboardData` (Safari only allows writes inside the event), and never calls `preventDefault` on Ctrl/Cmd+C/V/X ([`web/events.rs#L237-L420`](https://github.com/emilk/egui/blob/0.37.0/crates/eframe/src/web/events.rs#L237)). Godot web instead returns a cached value and refreshes it asynchronously (§5.1), so its first paste can be stale.
- **gilrs 0.11.2** (2026-05-30, Apache/MIT): Linux evdev, Windows (WGI or XInput), macOS and wasm (browser Gamepad API); events only when `next_event()` is polled ([docs.rs](https://docs.rs/gilrs/0.11.2/gilrs/)).
- **Drops**: native through winit; on the web, `dragover` / `drop` listeners on the canvas reading `DataTransfer.files` (eframe `web/events.rs#L940-L995`).
- **rfd 0.17.2** (2026-01-12, MIT): native dialogs on Windows, macOS, Linux (xdg-desktop-portal by default, GTK3 optional); on wasm only async open (an overlay with `<input type=file>`) and save as a download link, no folder picking ([backend/wasm.rs](https://github.com/PolyMeilex/rfd/blob/0.17.2/src/backend/wasm.rs)). R10.0 forbids OS widgets in the UI itself, and Godot's `FileDialog` is a self-drawn control with an optional native mode, so luna's file dialog is self-rendered over luna-platform file IO; rfd can back the optional native mode on desktop.

### 5.5 Input plan

- `luna-platform` gets a text-input layer shaped like winit 0.31's `ImeRequest` (enable with purpose and cursor area, update, disable) and events `Text`, `Preedit { text, cursor }`, `Commit`, `DeleteSurrounding`, so moving to 0.31 changes only the backend. Natively it drives winit 0.30's `Ime` and `set_ime_*`; `KeyEvent::text` is the text source while IME is off.
- **Web: luna-platform owns a hidden `<textarea>`** (eframe's text agent ported, one element for both IME and the mobile keyboard, which removes Godot's either-or), focused while a text widget has focus, moved to the caret rectangle, with `inputmode` / `enterkeyhint` from the widget's purpose. While it has focus its key events are forwarded as ordinary key input. winit's `prevent_default` must let Ctrl/Cmd+C/V/X through.
- **Clipboard**: arboard natively (one long-lived instance; smithay-clipboard on Wayland compositors without data-control); on the web, paste from the `paste` event and copy / cut inside the `copy` / `cut` events, with `navigator.clipboard` only for explicit menu actions (asynchronous). The engine-facing clipboard read is asynchronous on both targets, like luna's asset IO.
- **Gamepad**: gilrs in luna-platform, polled once per frame; UI navigation actions (focus next / previous, directional, accept, cancel) are an action map over keys and gamepad buttons.
- **Routing** is done by `luna.ui` in one sequential system per frame (hit test, capture, focus, bubbling), in input order, so it is deterministic. The observable rules of §5.1 are the spec, tested with golden cases.

## 6. Accessibility

- Godot 4.7 has an `AccessibilityServer` over accesskit-c 0.22.3 (`GODOT/thirdparty/README.md#L8-L17`). Each node lazily creates an element; controls set role, name, bounds, actions and relations on `NOTIFICATION_ACCESSIBILITY_UPDATE` (`GODOT/scene/gui/control.cpp#L4422-L4475`); a throttled flush runs only while a screen reader is active (`GODOT/scene/main/scene_tree.cpp#L252-L318`).
- Platforms: Windows, macOS, Linux/BSD (AT-SPI). **Web, Android and iOS have no accessibility in Godot.**

- **AccessKit** (2026-10-25 releases): `accesskit` 0.25.2, `accesskit_windows` 0.35.2, `accesskit_macos` 0.27.2, `accesskit_unix` 0.24.1 (AT-SPI), `accesskit_android` 0.9.1, `accesskit_ios` 0.2.2, all MIT OR Apache-2.0; **`accesskit_winit` 0.34.2 is Apache-2.0 only**, depends on `winit = "0.30.5"` (compatible with 0.30.13, no 0.31 version yet) and compiles to an empty adapter on wasm32 ([adapters/winit](https://github.com/AccessKit/accesskit/tree/accesskit_winit-v0.34.2/adapters/winit)).
- Tree model: `TreeUpdate { nodes: Vec<(NodeId, Node)>, tree, tree_id, focus }`; an update carries only new or changed nodes, but a changed node is sent whole; adding or removing a child means resending the parent; `focus` is required in every update; `NodeId(u64)`; actions come back as `ActionRequest { action, target_node, data }` (22 actions: click, focus, blur, set value, replace selected text, set text selection, scroll …) ([accesskit `lib.rs#L703-L750`, `#L3196-L3332`](https://github.com/AccessKit/accesskit/blob/accesskit_winit-v0.34.2/accesskit/src/lib.rs#L3196)). Adapters pull the full tree once a screen reader activates them and then take pushed increments.
- Mappings in practice: Bevy uses `NodeId(entity.to_bits())` and its focus resource ([bevy_winit `accessibility.rs`](https://github.com/bevyengine/bevy/blob/main/crates/bevy_winit/src/accessibility.rs)); egui made AccessKit always on and tests UIs through the tree (egui_kittest).
- **Web**: no released adapter. The README lists "web (for applications that render their own UI elements to a canvas)" as planned; the prototype branch [`web-basics`](https://github.com/AccessKit/accesskit/tree/web-basics) (a mirrored DOM, last commit 2024-07-15) is stale. egui drops AccessKit updates on the web ("not currently implemented", [eframe `web/app_runner.rs#L403`](https://github.com/emilk/egui/blob/0.37.0/crates/eframe/src/web/app_runner.rs#L403)). Godot has nothing on the web either, so luna has no parity gap there.

Plan: each widget entity maps to one AccessKit node with `NodeId = Entity::to_bits()`. Role, name, value, states and actions come from a few small POD components (`A11yRole`, `A11yLabel` blob, flags), not one monolithic component (Bevy's lesson). A system builds incremental `TreeUpdate`s from the change logs of those components, `UiRect` and `UiNode`, only while an adapter is active (Godot does the same, throttled). Actions come back as UI events routed like input. Natively `accesskit_winit` 0.34 drives it. On the web, v1 ships the text agent and an `aria-live` region for announcements; a mirrored-DOM adapter is a separate later project, ideally contributed to AccessKit. The AccessKit tree also serves as a test surface (egui_kittest's approach) and as an MCP view (`ui.tree` can answer in the same roles and names).

## 7. Lessons from existing Rust UIs

Versions from crates.io on 2026-11-05.

| UI | Version | Tree | Layout | Text | Renderer | What luna takes | What luna avoids |
|---|---|---|---|---|---|---|---|
| bevy_ui | 0.20.1 (2026-10-28), MIT/Apache | ECS entities (`Node`, `ComputedNode`, `ChildOf`); `UiStack` back-to-front list per camera | taffy, mirrored (`UiSurface`) | parley 0.11 + swash raster since 0.19 ([Bevy 0.19 post](https://bevy.org/news/bevy-0-19/)); `EditableText` with IME preedit | 4 vertices per node with attributes repeated per vertex; SDF boxes with per-corner and (0.20) elliptical radii, AA `saturate(0.5 - d)` (`fwidth` "was causing artifacts"); shadow, gradient, nine-patch and material each a separate pipeline; clipping on the CPU (Sutherland–Hodgman, `clipping.rs`) | SDF math, ECS widgets, headless "controlled" widgets in `bevy_ui_widgets` (state in components, `Activate` / `ValueChange<T>` events), per-side border flags | the taffy mirror; one pipeline (and batch break) per visual feature; AccessKit node as one monolithic component (Bevy had to add `AccessibleLabel` for composition) |
| egui / epaint | 0.37.0 (2026-10-15), MIT/Apache | immediate mode | rebuilt each frame; "1-2 ms per frame" (README) | skrifa + vello_cpu since 0.34, harfrust since 0.35, subpixel binning ([CHANGELOG](https://github.com/emilk/egui/blob/0.37.0/crates/epaint/CHANGELOG.md)) | CPU tessellation with 1 px feathering; one atlas with a white pixel so shapes and text share draws; egui-wgpu: one draw per mesh, scissor per clip rect, gamma-space blending | pixel snapping to physical pixels; AccessKit always on; testing UIs through the AccessKit tree (egui_kittest) | re-layout every frame; scissor per clip |
| iced | 0.14.0 (2025-12-07), MIT | Elm-style, rebuilt view tree | widget `layout(limits)` | cosmic-text 0.15 via cryoglyph (glyphon fork), R8 mask + RGBA color atlases, etagere | instanced SDF quads; fixed order per layer (quads, meshes, text, images), so a quad cannot cover text in the same layer; scissor per layer; meshes end the render pass | instanced quads, mask/color atlases | kind-ordered layers that break painter's order |
| Slint | 1.18.1 (2026-09-21) | compiled `.slint` DSL | own layouts + taffy 0.10 | parley (native), skrifa, swash | femtovg / Skia / software | reference only | licence: GPL-3.0 or royalty-free (attribution required, embedded excluded) or commercial ([LICENSE.md](https://github.com/slint-ui/slint/blob/master/LICENSE.md)) |
| Xilem / Masonry | 0.4.0 (2025-10-29), Apache | widget arena (`TreeArena`) | Flutter box constraints + `layout_cache.rs` | parley | vello 0.6 (main: an `imaging` abstraction over vello, vello_hybrid, vello_cpu, skia, wgpu) | dirty-flag pass system with a loop cap; an accessibility pass every frame | — |
| vello | 0.11.0 compute renderer "experimental", moved to `research/`; `vello_gpu` 0.3.0 (ex-`vello_hybrid`) sparse strips on CPU + GPU raster, WebGL2 and wgpu without compute; `vello_cpu` "the most mature" ([vello README](https://github.com/linebender/vello)) | | | | | `vello_cpu` for rare arbitrary paths rastered into an atlas | a compute 2D renderer for the core UI: its own authors are moving away from it |
| Makepad | 1.0.0 (2025-05-13), MIT/Apache | turtle layout in a draw pass | own | makepad-rustybuzz, unicode-bidi, unicode-linebreak; coverage → SDF (ESDT via `sdfer`) | every `Draw*` struct is an instanced quad shader | SDF glyphs for scalable text | its own shader DSL |
| Zed GPUI | 0.2.2 (2025-10-22), Apache; Linux renderer moved from blade to wgpu in Feb 2026 ([zed#46758](https://github.com/zed-industries/zed/pull/46758)) | retained element tree | taffy | platform text systems; `SUBPIXEL_VARIANTS_X = 4`; etagere atlas | typed primitive arrays (shadow, quad, path, underline, mono / poly sprites); a **BoundsTree** gives non-overlapping primitives the same order, then each kind sorts by `(order, texture)`, so painter's order holds while batching by kind; per-instance `content_mask` clip in the shader, no scissor; shadows with Evan Wallace's erf formula; paths rastered into an intermediate texture ([Zed blog, 2023](https://zed.dev/blog/videogame)) | per-instance clip, order-level batching, subpixel variants | — |

Conclusions:
- The SDF-instanced-quad renderer is the consensus (Bevy, iced, GPUI, Makepad); CPU tessellation (egui, Godot) costs vertices and, in Godot's case, a GPU allocation per panel.
- Scissor clipping is what breaks batches in Godot, egui and iced; GPUI's per-instance clip avoids it.
- The text-stack consensus has converged on the fontations / linebender crates (parley, skrifa, harfrust, swash): Bevy, Masonry, Slint and egui all moved there in 2025–2026.
- Nobody publishes draw calls, instance throughput or layout times for real UIs, apart from taffy's layout benchmarks and egui's 1–2 ms claim. luna needs its own UI benchmark scene from the start.
- No published UI culls on the GPU; GPUI, Bevy and Godot all sort and cull on the CPU, and vello's compute path is being de-emphasised. GPU-driven culling at UI scale is unproven.

## 8. Events and notifications

R10.1a: every event Godot reports as a signal (pressed, toggled, value changed, text changed / submitted, item selected / activated, focus entered / exited, mouse entered / exited, popup hidden, tab changed, scroll, resized, …) must be observable by game code, scripts, C and MCP; the mechanism is luna's choice.

### 8.1 Constraints

- **Hot-plug**: modules talk through World data and capabilities, never function pointers into each other (`LUNA/docs/design/modules.md`, rule 3; `LUNA/docs/research/hot-plug-modules.md`, rule 5). Unloading a module removes its systems and capabilities; anything else that still points at its code is a crash.
- **ABI**: hot modules (cdylib and wasm) see the World only through queries, deferred commands and host functions; wasm modules cannot share memory with the host.
- **Determinism**: the schedule is sequential; parallel queries apply their command buffers in chunk order so results do not depend on the thread count (`LUNA/docs/design/ecs.md`).
- **MCP**: agents call capabilities between frames; there is no push channel to the agent today.
- `luna-ecs` already has change logs: per-component lists of entities inserted, written or removed, read with cursors, bounded at `max(4096, 4 × live entities)` with a `None` result for readers that fell behind (`LUNA/crates/luna-ecs/src/world.rs#L443-L463`).

### 8.2 Candidate models

| Model | Example | Hot-plug | C / scripts / hot modules | MCP | Determinism and threads | Gaps |
|---|---|---|---|---|---|---|
| 1. Typed event log in the World, read with cursors | Bevy `Messages` (`MessageWriter` / `MessageReader`, double-buffered) | Nothing to unregister: a reader is a cursor, stored as data | One generic "read events after cursor" call returning POD records; descriptors make the layout reflectable like components | `ui.events { since }` polls with a cursor; the log is bounded, so agents see a `missed` flag | Written in system order; parallel writers use per-chunk buffers appended in chunk order | Reaction happens when the reader's system runs (same frame if it runs later in the schedule, else next frame) |
| 2. Event entities (spawn an entity with an event component, despawn after a frame) | early ECS UIs | Same as 1 | Works today with zero new ABI: queries | Too short-lived for polling | Archetype churn every frame; ordering needs a sequence field | Lifetime rules subtle (readers before vs after the writer) |
| 3. Observers / triggers (callbacks run immediately) | Bevy observers (`world.add_observer(\|e: On<E>\| ..)`, entity events with propagation), Godot signals, flecs observers | Callbacks are function pointers into module code; unload must unregister them, and a handler that triggers another handler re-enters a module mid-call | C function pointers fit (`luna_system_add` precedent); wasm handlers are re-entrant calls into an instance | Not observable after the fact | Runs inside whatever system fired it, with `&mut World`; cannot fire from inside a parallel query | Violates "no module-to-module calls"; ordering of nested triggers is hard to reason about |
| 4. Component change detection only | luna change logs, `Changed<T>` | Fine | Fine (`changed` filter in queries) | `ecs.get` | Deterministic | Sees state, not edges: a click that changes no state, an `item_activated`, a `text_submitted` are invisible; intermediate values within a frame are lost; any writer (including the game) triggers it |
| 5. Messages to an app-level reducer | iced / Elm (`update(state, Message)`) | The reducer is one closure owned by the app | Message enum is a Rust type; C and scripts need a translation | Through a mirror | Deterministic | Assumes one app owns the whole UI; multi-module engines have no single reducer |
| 6. Capabilities as callbacks | `luna_capability_register` | Removed with the module | C yes, hot modules no (they cannot call capabilities) | Native | Runs between frames | For agents and tools, not for per-frame game logic |

Bevy's own widgets show the trend: `bevy_ui_widgets` are headless and **controlled**: interaction emits `Activate` or `ValueChange<T>` as a request, and the app (or an optional `*_self_update` observer) writes the new state back into a component ([bevy v0.20.1 release notes, headless tabs / number input](https://github.com/bevyengine/bevy/tree/v0.20.1/_release-content/release-notes)).

### 8.3 Choice: an event channel in the World, plus state in components

- **One mechanism for every module, introduced in `luna-app`**: a named **event channel** is a World-owned, bounded, append-only log of POD records with a registered layout descriptor (the same descriptor format as components, so C, wasm, scripts and MCP reflect it). Readers keep a cursor (`EventCursor`, plain data, storable in a component or resource); reading returns the records after the cursor in write order, or "missed" when the cursor fell behind the bound (exactly the change-log contract). Physics contacts and other future engine events can use the same channel type.
- **UI events** go to channel `ui`: `UiEvent { seq, frame, kind, source: entity, target: entity, a: [i64; 2], b: [f64; 2], blob }`, where `kind` is an interned id with a stable name (`ui.pressed`, `ui.toggled`, `ui.value_changed`, `ui.text_changed`, `ui.text_submitted`, `ui.item_selected`, `ui.item_activated`, `ui.focus_entered`, `ui.popup_hidden`, …). Larger payloads (new text) are blob handles that stay valid for the channel's retention.
- **Order and determinism**: `luna.ui` routes input in one sequential system and appends events in the order input is processed; behaviour systems that run in parallel record into per-chunk buffers appended in chunk order (as `Commands` already are), so the log is identical for any thread count. `seq` is global and monotonic.
- **State lives in components**: the value of a slider, the text of an edit field, the checked state of a toggle are components; games read and write them directly. The event says that it changed and why (user input, keyboard navigation, programmatic set), so the change log is a second, state-level view and not the event source. Writes by game code produce an event only when made through the widget API (`set_value` vs `set_value_silent`, Godot's `set_value_no_signal`), so programmatic writes never loop.
- **Requests vs facts**: built-in widgets apply user changes themselves (uncontrolled, like Godot) and log the fact; a widget can opt into controlled mode (`UiControlled`), in which it logs a request and the game writes the state, as Bevy's headless widgets do. Both are flags, not separate code paths.
- **Readers**:
  - Rust systems: `world.read_events(&mut cursor)` (slice of `UiEvent`).
  - C: `luna_events_read(app, channel, cursor*, LunaBuf*)` returning packed records, plus the descriptor through `luna_events_describe`.
  - Hot modules: one host function appended to `LunaHostV1` (`events_read(run, channel, cursor, dst, len)`), valid during `run_chunk` and `invoke`. Until then they can observe state through queries.
  - Scripts: through C or the hot-module ABI, like everything else.
  - MCP: `ui.events { since, kinds, limit }` returns records with names resolved and a `next` cursor; agents poll between invocations. A push subscription can come later over `luna-agent-link`, which already speaks WebSocket.
- **Input that custom widgets handle** (Godot's `gui_input`): pointer and key events routed to a widget are also logged (`ui.input`), so hot-module widgets can react. Whether an event stops at a widget is decided synchronously by declarative components (`PointerFilter` stop / pass / ignore, `KeyClaim` for keys a widget consumes), not by a callback that calls `accept_event`. Built-in behaviours run inside `luna.ui` and consume synchronously.
- **Why not observers**: they need function pointers into module code, re-enter modules while another handler is running, cannot fire inside parallel queries, and leave nothing for C or MCP to observe afterwards. An observer-style API can still be offered to Rust game code as sugar (a system that reads the channel and calls closures registered by that same crate), because there the closure and its owner unload together.

## 9. Recommendation

### 9.1 Crates

| Where | Crate | Version | Why |
|---|---|---|---|
| `luna-ui` (new) | `parley` (+ `parley_engine`, `fontique`) | 0.12.0 | rich-text layout, shaping (HarfRust), ICU4X segmentation, BiDi, fallback, editor with IME preedit |
| `luna-ui` | `skrifa` | the version parley_engine pins (^0.44 today), not the newest | outlines, hinting, variable fonts, COLR painting, without a second fontations copy |
| `luna-ui` | `zeno` | 0.3.3 | rasterize skrifa outlines into the coverage atlas |
| `luna-ui` | `etagere` | 0.3.0 | atlas packing |
| `luna-ui`, feature `msdf` | `fdsm` | 0.8.0 | MSDF fonts |
| `luna-ui`, feature `a11y` | `accesskit` | 0.25.2 | accessibility tree |
| `luna-platform`, native | `accesskit_winit` | 0.34.2 (Apache-2.0 only, fine for an MIT/Apache engine) | AccessKit adapters for winit 0.30 |
| `luna-platform`, native | `arboard` (+ `smithay-clipboard` 0.7 on Wayland without data-control) | 3.7.0 | clipboard |
| `luna-platform` | `gilrs` | 0.11.2 | gamepads, native and wasm |
| `luna-platform`, native, optional | `rfd` | 0.17.2 | native file dialog mode only |
| `luna-platform`, wasm | `web-sys` features (`HtmlTextAreaElement`, `CompositionEvent`, `InputEvent`, `ClipboardEvent`, `DataTransfer`) | 0.3 (locked at 0.3.107) | text bridge, clipboard events, drops |

Not used: taffy (CSS semantics, not needed for R10.1; possible later arranger), morphorm, cosmic-text, vello's compute renderer, Slint (licence). winit stays at 0.30.13; the text-input API is shaped like 0.31's `ImeRequest` so the upgrade is local.

### 9.2 How it fits luna (R10.1a)

1. **Modules.** A new crate `luna-ui` with the static engine module `luna.ui` (like `luna.renderer`): layout, input routing, behaviour systems for the built-in components, theme resolution, text shaping and glyph caches, draw-data building, `ui.*` capabilities. It uses the renderer's device and feeds a renderer-consumed resource, as `RenderStrands` and `DebugDraw` do. Disabling it drops caches and GPU objects and keeps every UI entity, blob, theme and event channel. Widget modules (extra widget kinds, game HUDs) can be hot modules composed of built-in components and their own systems.
2. **Data model.** Widgets are entities; their features are POD components (§4.3). Tree links are entity fields. Collections are child entities. Strings, rich text, documents and theme tables are World-owned blobs referenced by handle. No class hierarchy: what Godot calls a `Button` is a spawn helper for an archetype. C, scripts and MCP see component names (`luna_ui::Pressable`, …) and fields through reflection, plus `ui.*` capabilities.
3. **Layout.** Placement + arrangers, measure and arrange by depth level, in parallel per level, incremental from change logs, height-for-width in one frame (§3.3). Godot's containers are re-expressed as arrangers and tested against golden cases from Godot's algorithms.
4. **Themes.** Data tables `(class, item) → value`, style boxes as POD values, resolved per node into a POD cache by a system; Godot's lookup order (tree distance before type specificity) is kept as a behaviour.
5. **Rendering.** A `ui` render pass per UI root after `tonemap` and the debug overlay. A persistent primitive pool of fixed-size instances (SDF box with radii, borders, shadow and gradient; nine-patch; glyph; image; triangle-list reference), a `u32` draw-order list rebuilt only when order changes, vertex pulling, one uber-shader, clipping by a per-instance clip index in the shader (rotated and rounded clips included), bindless texture slots on Vulkan and atlas pages on WebGPU. Commands depend on the number of batches, not widgets; CPU work follows changed widgets (R5.3). `clip_children` / canvas groups and UI-to-texture are offscreen passes. The frame output becomes `Rgba8Unorm` holding encoded values so the UI blends in sRGB-encoded space by default; a linear `Rgba16Float` UI target is the HDR option. GPU culling of primitives stays a possible later compute pass over the same order list, added only if a benchmark asks for it.
6. **RHI additions**: blend constants (LCD text) and subtract / multiply blend modes (Godot's canvas blend modes). Scissor, stencil and MSAA are not needed for v1.
7. **Text.** One shaped layout per text component, cached and reshaped only when its text, style or width constraint changes. Shaping runs in the measure pass, in parallel across text nodes with one parley context per worker thread. Glyph atlases as in §1.5. Fonts: system fonts natively, fetched bundles on the web, ICU4X dictionary data as an optional feature.
8. **Events.** A generic event channel in `luna-app` (bounded POD log, layout descriptor, cursors), with `ui` as its first user; deterministic order; Rust, C (`luna_events_read`), hot modules (`events_read` host function) and MCP (`ui.events { since }`) all read it. State lives in components; change logs are the state-level view. No observers or callbacks across modules (§8.3).
9. **Input and IME.** A text-input layer in `luna-platform` shaped like winit 0.31's `ImeRequest`; winit IME natively; a hidden-`<textarea>` bridge on the web for IME, mobile keyboards and `paste` / `copy` / `cut`; arboard natively; gilrs; HTML5 drops on the web; routing per Godot's observable rules (§5.1) in one sequential system. File dialogs are self-rendered over luna-platform IO, with rfd only as an optional native mode.
10. **Accessibility.** One AccessKit node per widget entity (`NodeId = Entity::to_bits()`), roles and labels from small POD components, incremental updates from change logs while an adapter is active, actions routed as UI input; accesskit_winit natively; web v1 limited to the text bridge and an `aria-live` region. The same tree is a test surface and an MCP view.
11. **C API and MCP (R10.4).** C: the existing ECS functions plus `luna_ui_text_get` / `luna_ui_text_set` (blobs), `luna_events_read`, and capability invocation. MCP: a `ui` area with progressive disclosure: `ui.tree` (roles, names, rects; paged), `ui.get` / `ui.set` (component fields), `ui.find`, `ui.spawn`, `ui.input.{click, key, type, drag, scroll}` (synthetic input through the same routing), `ui.events`, `ui.focus`, `ui.theme.*`, `ui.screenshot` (the renderer's readback, cropped to a widget).
12. **Hot-module ABI additions**: `blob_get` / `blob_set` and `events_read`, appended to `LunaHostV1`.
13. **Tests (R8.2)**: arranger golden cases derived from Godot's algorithms; routing and focus-navigation golden cases; null-backend command-count tests (1 and 10 000 widgets record the same commands); GPU pixel tests per primitive kind; text fixtures (Arabic, Hebrew mixed with Latin, Thai, CJK, emoji); a UI benchmark scene (layout ms, shaped glyphs, primitives, batches) tracked from the first slice, since no published numbers exist to compare against.

## 10. Risks and open questions

- **Scope.** Godot's `scene/gui` is 59 `.cpp` files and about 80k lines; text_edit, rich_text_label, tree, code_edit, popup_menu, line_edit and graph_edit hold about 40%. Text editing (multi-caret, undo, syntax highlighting, completion), RichTextLabel (BBCode, tables, effects) and GraphEdit each need their own milestones.
- **Parity without porting.** Own arrangers and an SDF renderer will not be pixel-identical to Godot (integer distribution, `corner_detail` facets, the linear shadow ring, text weight). R10.1 asks for corresponding behaviour and configurability; golden tests decide how close is close enough, and each arranger's spec states its rounding rules.
- **parley maturity.** 0.x API churn; no ellipsis, vertical text or single-line reshaping (luna must add ellipsis for label and button trimming itself, or upstream it); fontations version fragmentation between parley and direct skrifa use.
- **HarfRust performance** is disputed (≤25% vs ~2.4× slower than HarfBuzz) and was not measured here. Cached shaped layouts limit the impact; the benchmark should cover large documents.
- **wasm size and fonts.** ICU4X dictionary data (~3 MB), CJK and emoji fonts (MBs each) must be optional or fetched; browsers expose no system fonts.
- **Web text input** relies on a hidden-element bridge with many browser and IME special cases (Gboard, iOS autocorrect and Korean, Safari's partial `isComposing`) and needs real-device testing. winit's default `preventDefault` on keydown may suppress paste events (inferred, not measured).
- **No web accessibility adapter** in AccessKit; a mirrored-DOM adapter is a project of its own.
- **winit 0.31** (beta) changes IME, clipboard and drag events; accesskit_winit has no 0.31 release yet.
- **Wayland clipboard**: arboard needs data-control protocols that some compositors (GNOME, not verified) lack; smithay-clipboard covers that case.
- **ECS traversal cost.** Tree links are entity lookups; the derived pre-order cache must stay correct under arbitrary structural changes, including from C and hot modules. Per-level parallelism only pays for wide trees; small UIs should run serially.
- **Event latency for hot-module widgets.** A custom widget in a hot module reacts to its input through the event log in its own system, not inside routing, and consumption is declarative. A widget that must decide consumption from its own state at dispatch time (rare) is not expressible without a callback.
- **Color space.** Making the frame output `Rgba8Unorm` with shader-side sRGB encoding touches tonemap, present, screenshot and the debug overlay; the alternative is a separate UI target composited in `present`.
- **GPU-driven UI** is unproven at UI scale (no framework culls UI on the GPU); the design keeps it optional.
- **RHI**: blend constants and extra blend modes are needed for LCD text and Godot's canvas blend modes; dual-source blending stays off the portable path.
- Not verified here: HarfRust's numbers, parley's wasm size, fdsm's quality against msdfgen, Makepad and Slint renderer internals, flecs-based UIs, mobile keyboard behaviour on real devices.
