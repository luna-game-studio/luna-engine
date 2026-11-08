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

WIP: winit, browser and crate evidence pending.

## 6. Accessibility

- Godot 4.7 has an `AccessibilityServer` over accesskit-c 0.22.3 (`GODOT/thirdparty/README.md#L8-L17`). Each node lazily creates an element; controls set role, name, bounds, actions and relations on `NOTIFICATION_ACCESSIBILITY_UPDATE` (`GODOT/scene/gui/control.cpp#L4422-L4475`); a throttled flush runs only while a screen reader is active (`GODOT/scene/main/scene_tree.cpp#L252-L318`).
- Platforms: Windows, macOS, Linux/BSD (AT-SPI). **Web, Android and iOS have no accessibility in Godot.**

WIP: AccessKit crate evidence pending.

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

WIP (draft below in §9).

## 9. Recommendation (draft)

WIP.

## 10. Risks and open questions

WIP.
