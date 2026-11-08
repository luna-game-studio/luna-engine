# Research: architecture of a self-rendered UI in luna

Question (map #59, ticket "Research: architecture of a self-rendered UI in luna"): how should luna build a UI that it draws itself through the RHI and render graph, on native (Vulkan, wgpu) and in the browser (WebGPU, wasm32)? The questions are the text stack, GPU drawing, layout, how the UI tree lives in the ECS, events, input and IME, accessibility, and what existing Rust UIs teach.

Context: R10.0–R10.4 in `docs/requirements.md`. R10.1 makes Godot 4.7's `scene/gui` the reference for **features and behaviour** (every control, what it can do, its configurable look and its interactions). R10.1a says the **architecture is luna's own**: data model, layout, drawing, events and API follow from the archetype ECS with POD components, hot-pluggable modules, the GPU-driven render graph, the C ABI, MCP progressive disclosure and multithreading, with luna names. Events Godot reports as signals must be observable from game code, scripts, C and MCP, through a mechanism luna chooses. Godot is therefore cited below for *what must exist and how it behaves*, never as the shape to copy.

Researched 2026-11-05 to 2026-11-07. Godot source: 4.7.2-stable, read locally (`version.py`: 4.7.2 stable).

Link prefixes used below:
- `GODOT` = https://github.com/godotengine/godot/blob/4.7.2-stable (line numbers from the 4.7.2 tree)
- `LUNA` = this repository at the commit of this note

## TL;DR

- **Text:** WIP (see §1).
- **Drawing:** one UI pass family in the render graph, drawn from a persistent GPU primitive pool by vertex pulling. Every primitive (SDF box, nine-patch, glyph, image, triangle) is a fixed-size instance in one buffer; draw order is a `u32` index list; clipping happens in the shader, not with scissors. Batches break only on blend mode, custom shader, render target and, on the portable path, texture page. CPU work and commands follow what changed, not how many widgets exist (the R5.3 rule applied to UI).
- **Color:** UI blends in sRGB-encoded space into an `Rgba8Unorm` target by default (what Godot does without HDR 2D, and what UI designers expect), with an optional linear `Rgba16Float` mode.
- **Layout:** a luna layout system, not taffy and not a port of Godot's `Control`: per-node POD placement (anchors, offsets, grow, min/max size, size policy) plus a closed set of arrangers (stack, grid, flow, padding, center, aspect, split, scroll, overlay, tabs). Two passes: measure (bottom-up by depth level, parallel per level) and arrange (top-down, parallel per level). Godot's container behaviours are the test oracle.
- **ECS:** a widget is an entity with POD components; there is no class hierarchy. Tree links are POD entity fields (`UiNode`), behaviours are systems keyed by components (`Pressable`, `Toggle`, `RangeValue`, `TextEditing`, …), styles are data. Variable-size data (strings, rich text, item lists of huge trees) lives in World-owned blob stores referenced by handle, or as child entities.
- **Events:** an ordered, typed, POD **event log** in the World (generalised as a luna-app "event channel"), written by UI systems in a deterministic order and read with cursors by Rust systems, C, hot modules and MCP. No callbacks, so unloading a module can never leave a dangling handler. State changes are additionally visible through component change logs.
- **Input:** WIP for crates (see §5); the routing rules come from Godot's observable behaviour (§5.1).
- **Accessibility:** AccessKit on native; Godot itself has none on web (§6).

## 1. Text stack

WIP: crate evidence pending (shaping, BiDi, line breaking, fallback, color fonts, cosmic-text vs parley, glyph rasterization).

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

WIP: Godot's rules (§3.1) are collected; crate evidence on taffy, morphorm, Clay and Yoga pending.

### 3.1 Godot's observable rules (the feature reference)

- Placement: each edge is `offset + anchor × parent_size`; when the size falls below the minimum, the grow direction (begin / end / both) decides which edges move (`GODOT/scene/gui/control.cpp#L2165-L2260`). Maximum size (new in 4.7, `custom_maximum_size`) is applied after the minimum and wins. Rotation, scale and pivot never affect layout (`#L742-L776`).
- Minimum size = max(widget minimum, custom minimum) (`#L2131-L2149`). Changes propagate upward, deduplicated and deferred (`#L1893-L1929`); containers re-sort children when a child's size flags, min/max size or visibility change (`GODOT/scene/gui/container.cpp#L37-L63`, `#L156-L168`). Everything settles before rendering.
- Height-for-width is a feedback loop: an autowrapping Label reports minimum width 1, reshapes when resized and requests a new minimum (`GODOT/scene/gui/label.cpp#L360-L363`, `#L1002-L1009`).
- Fitting a child into a slot: without FILL the child gets `max(min(desired, slot), min)`, aligned begin / center (floored) / end, RTL-aware horizontally (`container.cpp#L109-L154`).
- Box distribution, integer pixels: `free = max(0, size − (n−1)·separation − Σmin)`; expanding children share their own minimums plus the free space by stretch ratio; a child violating its min or max is frozen and the loop restarts; fractional pixels go to an error accumulator; the last expanding child snaps to the end (`GODOT/scene/gui/box_container.cpp#L45-L289`).
- Grid: a column expands if any cell in it expands, expanding columns share equally, leftovers go to the first columns (`GODOT/scene/gui/grid_container.cpp#L93-L260`). Flow: greedy wrap, expanding children get `min + free × ratio`, plus last-line alignment and reverse fill (`GODOT/scene/gui/flow_container.cpp#L69-L330`). Also margin, panel, center, aspect ratio (fit / cover), split (N children in 4.7), scroll, tab and foldable containers.

## 4. The UI tree in an archetype ECS

WIP (see §9 for the draft decision).

## 5. Input

### 5.1 Godot's observable routing rules

- Stage order per event: subwindow forwarding, `_input`, GUI input, shortcuts, unhandled key input, unhandled input, physics picking (`GODOT/scene/main/viewport.cpp#L3489-L3554`).
- Hit test: roots by canvas layer then tree order; children in reverse order; only inside a clipping parent; skips invisible and IGNORE controls; **z_index is ignored** (`viewport.cpp#L1816-L1886`).
- Pointer events bubble to parents in their local coordinates until accepted, a top-level control, or a STOP control (`#L1740-L1783`). **Key events go only to the focus owner and never bubble** (`#L2310-L2319`); then focus navigation (`ui_focus_next`, directional `ui_up` … with a geometric neighbour search, `GODOT/scene/gui/control.cpp#L3290-L3500`).
- Mouse capture: the first press captures; capture is released before the release event is delivered (`viewport.cpp#L1920-L2041`). Touch captures per finger. Drag starts after 10 px; drop walks up `can_drop_data` / `drop_data`. Tooltips after 0.5 s, reset on 5 px movement.
- IME at the widget: inline preedit at the caret, candidate window at the caret's screen position, preedit applied on blur and on click (`GODOT/scene/gui/line_edit.cpp#L124-L147`, `#L1694-L1714`, `GODOT/scene/gui/text_edit.cpp#L3452-L3492`).
- Web: IME through a hidden `contenteditable` div re-focused every 100 ms (`GODOT/platform/web/js/libs/library_godot_input.js#L47-L155`); IME and the virtual keyboard exclude each other (`display_server_web.cpp#L1226-L1230`); the clipboard read returns a cached value refreshed asynchronously, so the first paste can be stale (`#L1030-L1039`).

WIP: winit, browser and crate evidence pending.

## 6. Accessibility

- Godot 4.7 has an `AccessibilityServer` over accesskit-c 0.22.3 (`GODOT/thirdparty/README.md#L8-L17`). Each node lazily creates an element; controls set role, name, bounds, actions and relations on `NOTIFICATION_ACCESSIBILITY_UPDATE` (`GODOT/scene/gui/control.cpp#L4422-L4475`); a throttled flush runs only while a screen reader is active (`GODOT/scene/main/scene_tree.cpp#L252-L318`).
- Platforms: Windows, macOS, Linux/BSD (AT-SPI). **Web, Android and iOS have no accessibility in Godot.**

WIP: AccessKit crate evidence pending.

## 7. Lessons from existing Rust UIs

WIP.

## 8. Events and notifications

WIP (draft below in §9).

## 9. Recommendation (draft)

WIP.

## 10. Risks and open questions

WIP.
