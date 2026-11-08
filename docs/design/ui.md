# UI: self-rendered UI (`luna-ui`, `luna-text`)

Resolves the map ticket "UI design" (map #59). Evidence: `docs/research/self-rendered-ui.md` (architecture, crate survey; cited as RES §n) and `docs/research/godot-ui-inventory.md` (every Godot 4.7 UI capability, event, styleable part, algorithm and test oracle; cited as INV §n). Requirements R10.0–R10.4, R6, R7, R8.2, R11. Decision records: ADR 0004–0009; the development paradigm (`docs/design/paradigm.md`, ADR 0010–0022) governs how the UI meets the rest of the engine, see "Paradigm alignment" below.

Godot 4.7 is the feature and behaviour reference only (R10.1a). Where this document says "as Godot", the behaviour, defaults, event order and pixel arithmetic of the cited INV section are the specification and its Godot tests are the oracle; the structure (classes, signals, nodes, notifications) is not copied.

## Decisions

1. **Two new crates.** `luna-text` (fonts, shaping, paragraph layout, carets, editing buffer, rich-text document, glyph rasterization and CPU atlases; no ECS, no RHI) and `luna-ui` (the static engine module `luna.ui`). The `ui` render pass and its shader live in `luna-renderer`, which draws what `luna.ui` publishes in the `RenderUi` resource, as it does for strands and dynamic meshes. After R11-30 the published data are reflected entities and blobs read by the renderer's `ui` render slot (see "Paradigm alignment").
2. **A widget is an entity with POD components, one per capability.** A widget kind is a named bundle of components plus the systems keyed by those components. There is no class hierarchy; a Godot class becomes a spawn helper (ADR 0004).
3. **Variable-size data are Blobs**: bytes an entity holds under a registered name (`text`, `tooltip`, `items`, `draw`), freed with the entity and tracked by change logs (ADR 0006). Shared resources (themes, style boxes, fonts, textures, shortcuts, button groups) are entities, referenced by `entity` fields.
4. **Layout is luna's own**: per-node placement plus a closed set of arrangers, each a literal port of its Godot algorithm and rounding. Measure bottom-up and arrange top-down by depth level, parallel within a level, incremental from change logs, settled within the frame (ADR 0009).
5. **Events are records in a World event channel** (generic, in `luna-ecs`; exposed by `luna-app`, the hot-module ABI, C and MCP). UI events go to channel `luna_ui::UiEvent` in a deterministic order, in two tiers (immediate, end-of-frame coalesced). No callbacks, no observers (ADR 0005).
6. **One sequential routing system** consumes the platform's ordered input queue (U0) in Godot's stage order. Agents' synthetic input enters the same queue.
7. **All windows are embedded** (popups, menus, dialogs, tooltips, sub-windows), on native and web. Native OS sub-windows are not supported.
8. **Themes are data** with Godot's lookup cascade. Godot's default theme is reproduced value for value, with Godot's default font (Open Sans SemiBold) and its 98 icons.
9. **Text**: parley 0.12 behind luna-text's own glyph-run model; skrifa outlines, hinting and COLR; zeno rasterization; etagere atlases; fdsm MSDF. luna-text adds what parley lacks (ellipsis, kashida, tab stops, visible characters, multi-caret editing, structured BiDi overrides) (ADR 0007).
10. **Rendering**: a persistent pool of fixed 96-byte primitives drawn by one uber-shader with vertex pulling and per-instance clipping. Triangles are primitives too, so polygons never break a batch. One `Draw` per batch; batches break only on blend mode, custom material, target and (portable path) texture-slot overflow. CPU work and uploads follow changed widgets (R5.3 spirit).
11. **Colour**: UI blends in sRGB-encoded space; the frame output becomes `Rgba8Unorm` holding encoded values (tonemap encodes in the shader). A root can opt into a linear `Rgba16Float` target (Godot's HDR 2D) (ADR 0008).
12. **HiDPI**: layout in logical units; a root's scale = platform scale factor × content scale; glyphs, SDF edges and icons raster at physical size; positions snap to physical pixels.
13. **Accessibility**: AccessKit natively (adapter in `luna-platform`, tree built by `luna.ui` from change logs while a reader is attached). Web: announcements through an `aria-live` region and the text bridge; no tree.
14. **Agents and C**: `ui.*` capabilities in groups; agents find widgets by name, text, kind or role, drive them with synthetic input through normal routing and read the event log; `ui.screenshot` crops the frame to a widget. C gets `luna_ui_*` plus generic `luna_blob_*` and `luna_events_*`.
15. **Testing**: every Godot `tests/scene/test_*.cpp` and `tests/servers/test_text_server.cpp` case covering a slice is ported as a Rust test through a headless `UiTestApp` that mirrors Godot's test harness; event order is asserted on the event log.

## Paradigm alignment (R11)

`luna.ui` is a module under the one module contract of `docs/design/paradigm.md` (ADR 0010). Most of this design already follows it (POD bundles, blobs, the event channel, change-log driven layout). What changes, and the refactor ticket that changes it:

| Topic | Before | After | Ticket |
|---|---|---|---|
| Tree links | `UiNode { parent, first_child, last_child, next_sibling, prev_sibling, flags }`; Rust `luna_ui::tree::*`; request components `UiAttach`, `UiDetach`, `UiDespawn`, `UiSpawnKind` for C, hot modules and MCP; the repair system `luna.ui.tree` | links are the core `luna-ecs::Hierarchy` (ADR 0016), edited through `World::attach` / `detach` / `move_before`, `Commands`, the host functions `attach` / `detach`, C `luna_entity_attach` / `_detach` and `ecs.attach`; the World does linked despawn; `UiNode` keeps only `flags`; request components and the repair system are removed | R11-17 (built) |
| Interned names | `UiNames` Rust resource | World symbols (paradigm §5.2), readable by C, hot modules and agents | R11-29 |
| Widget kinds | `const KINDS`, `UiKinds` resource filled in Rust | `UiKindDef` entities (theme type chain, default bundle, parts, accessibility role); any module, hot and wasm included, adds a kind by spawning one | R11-29 |
| Settings | `UiSettings` on an entity spawned at load | `UiSettings` on the `luna.ui` singleton entity | R11-29 |
| Screen size | `luna::step` calls `luna_ui::set_screen_size` | `luna.ui` reads the `Window` singleton written by `luna.platform` in `First`; the facade calls no UI function | R11-23 (built) |
| Caches | pre-order arrays, layout scratch, paint state, shaping caches in module memory | unchanged: they are the module cache (paradigm §3.3), rebuilt from the World on load | — |
| Draw data | `RenderUi` / `UiChanges` (a `luna-renderer` Rust type in the World) | reflected data on UI root entities (primitive, transform, clip, order and batch blobs with change ranges), read by the renderer's `ui` render slot; `luna.ui` owns no GPU objects (ADR 0017) | R11-30 |
| Input | the platform's `Input::events` queue and `Actions` resource | the `luna-platform-module::InputEvent` channel and input singletons (`KeyboardState`, `PointerState`, `Action` entities); `ui.route` reads the channel with its own cursor; `handled` marks live in the UI's routing state, not in platform data | R11-27 |
| Systems | `add_system(stage, name, closure)` | `SystemDesc` with declared access; exported labels `luna.ui.route`, `luna.ui.layout`, `luna.ui.paint` that game modules order against | R11-10, R11-17 |
| Events | `luna-ui::UiEvent` channel; `luna_ui::on` closures drained by a system of the crate | unchanged (ADR 0005; closures stay because closure and owner unload together) | — |
| Capability ids | `ui.tree`, `ui.reparent`, groups per §11.1 | verb list of paradigm §15.2: `ui.tree` → `ui.tree.get`, `ui.reparent` → `ui.attach`, `ui.stats` stays; old ids kept as aliases for one minor version | R11-29 (R11-17 kept `ui.tree` and `ui.reparent` as they are: renames wait for the trim of paradigm §15.1) |
| Status codes | C `LunaStatus`, `CapError` | the one status table of paradigm §15.3 | R11-02 |
| C functions | hand-written `luna_ui_*` that pack JSON for capabilities | typed wrappers generated from the API table `luna.ui.api.v1` (spawn a kind, press, set value, text get and set, focus get and set, find, synthetic input) | R11-29 and each widget ticket |

## Deviations from the research note

| RES recommended | This design | Why |
|---|---|---|
| Everything in one `luna-ui` crate | Text in its own crate `luna-text` | Text is the longest dependency chain (INV §16 notes); a separate crate lets U6–U8 run in parallel with UI-core tickets without file conflicts, its Godot oracles need no ECS, and it walls off parley's 0.x API churn behind luna's glyph model. Same split as `luna-physics` / `luna-physics-module`. |
| World blob stores keyed by `u32` handles with generations | Blobs keyed by (entity, blob name) in `luna-ecs` | No handle to leak, dangle or reference-count; the blob dies with its entity; writes reuse the change-log machinery; one ABI serves every module, not only UI (ADR 0006). |
| Event channel in `luna-app` | Storage in the `luna-ecs` World; `luna-app`, ABI, C and MCP expose it | Systems only see `&mut World`; parallel writers need the per-chunk `Commands` ordering that lives in `luna-ecs`. |
| Controlled widgets (`UiControlled`) | Not in v1 | Godot parity needs only self-updating widgets. A game that wants to veto writes the state back after reading the event. Two semantics per event would double every widget test. |
| `luna.ui` records its pass through the renderer's device | `luna.ui` publishes the primitive pool, entries, order lists, batches and atlas pages with change ranges in `RenderUi`; `luna-renderer` owns the GPU copies, uploads the changed ranges and records the `ui` pass | A module cannot add passes to another module's graph without a callback across modules (modules rule 3). Keeping the GPU objects with the renderer (as the debug overlay does) survives a renderer restart without `luna.ui` noticing and keeps upload accounting in one place. |
| Triangle-list primitive referencing a vertex range | Each triangle is one primitive | Keeps painter's order and one `Draw` per batch for polylines, polygons, arcs, graph connections and colour-picker meshes; Godot breaks a batch per polygon. |
| Accessibility as the last slice (U40) | Foundation early; every widget ticket delivers its roles | Roles, names and actions are per widget; retrofitting 27 widget tickets later is a merge-conflict storm. |
| Fonts: system fonts natively, fetched bundles on the web | Plus Open Sans SemiBold compiled in on every target | Godot's tests assume its default font; exact pixel expectations and deterministic tests need the same font everywhere. |
| (not decided) root scale | Default root scale = platform scale factor | Godot defaults to no HiDPI scaling, which leaves UI tiny on DPR-2 screens and browsers. Tests set scale 1, so oracles are unaffected. |

Everything else in RES §9 is accepted: parley/skrifa/zeno/etagere/fdsm, SDF instanced boxes, per-instance clipping, own layout instead of taffy, encoded-space blending, AccessKit, the platform text bridge, arboard/gilrs (in U0).

## 1. Crates and modules

| Crate | Role | Depends on | wasm32 |
|---|---|---|---|
| `luna-text` (new) | Font database and fallback, shaping and paragraph layout, luna glyph-run model, line breaking, justification, overrun, tab stops, carets / selection / hit testing, `TextBuffer` (multi-caret editing with undo), rich-text document and BBCode parser, glyph rasterization (gray, LCD, color, MSDF, outlines, synthetic bold/slant) into CPU atlas pages | parley_engine 0.12 (+ fontique, parlance; line layout is luna's port of Godot's, parley itself is not used), icu_segmenter / icu_properties / icu_normalizer 2.4 (the versions parley_engine uses), skrifa (parley_engine's version), wuff 0.2 (WOFF / WOFF2), zeno 0.3, etagere 0.3, fdsm 0.8 (feature `msdf`) | yes; feature `system-fonts` native only, `icu-dictionary` default native, opt-in web |
| `luna-ui` (new) | Static module `luna.ui`: components, layout, themes and style boxes, input routing, focus, shortcuts, drag and drop, tooltips, overlays, widget behaviour systems, draw-data building (published as World data; the renderer owns the GPU copies), AccessKit tree, `ui.*` capabilities, the `luna.ui.api.v1` API table | luna-app, luna-ecs, luna-text, luna-renderer and luna-platform-module through their `contract` features only (draw-data and input types), resvg (default-theme icons, SVG textures), accesskit (feature `a11y`) | yes |
| `luna-renderer` (extended) | `ui` pass family and `ui.wgsl` (portable and bindless variants) drawing `RenderUi`; encoded frame output; render-target textures usable as material textures | + | yes |
| `luna-rhi` (extended) | `BlendMode::{Subtract, Multiply, Constant}`, `Command::SetBlendConstant`, `Command::CopyTextureToTexture` | + | yes |
| `luna-ecs` (extended) | Blobs and event channels | + | yes |
| `luna-app`, `luna-abi`, `luna-capi` (extended) | Host functions `blob_*`, `events_*`; C `luna_blob_*`, `luna_events_*`, `luna_ui_*`; `ecs.events`, blob fields in `ecs.get` | + | capi no |
| `luna-platform` (extended by U0 #62, U40) | Ordered input event queue, input actions with the `ui_*` table, clipboard, IME and web text bridge, cursors, virtual keyboard, gamepads, file drops; AccessKit adapter (native) and `aria-live` announcer (web) | + accesskit_winit 0.34 (native) | yes |
| `luna` (extended) | default plugin gains `luna.ui`; AccessKit updates and IME requests travel through `luna.platform`'s services API and World data, not through calls from `luna::run` into `luna-ui` (R11-23) | + | yes |

`luna.ui` has no manifest dependency on `luna.renderer`: layout, routing and events run headless (Godot-test ports run without a renderer). The paint and upload systems do nothing while no `Renderer` resource exists.

**Hot-plug.** Disabling `luna.ui` removes its systems and capabilities and drops GPU buffers, atlases, shaping caches and tree caches. Entities, components, blobs, theme / font / texture entities, event channels, undo histories (`UiUndo` resource) and the `UiNames` interning table stay in the World; enabling rebuilds every cache, relays out and uploads everything once. **Hot modules** can be widget modules (new kinds composed from built-in components, their own systems, custom drawing through the `draw` blob, their own capabilities) and game HUD logic. Since R11-29 they also add widget kinds by spawning `UiKindDef` entities. Custom UI materials are WGSL text registered as data (U3c); any other GPU work goes through the renderer's render slots as data with the grant `gpu` (paradigm §16.1), as for every module. Unloading a widget module stops its behaviour; its entities keep their look and layout.

**Source layout** (keeps tickets in separate files):

```
crates/luna-text/src/   fonts.rs (with stacks) bmfont.rs shape.rs placeholder.ttf paragraph.rs breaks.rs justify.rs overrun.rs caret.rs
                        buffer.rs undo.rs rich/{doc,bbcode}.rs raster/{glyph,color,msdf,atlas}.rs
crates/luna-ui/src/     lib.rs (module) components.rs names.rs kinds.rs (one line per family) tree.rs events.rs
                        layout/{place,measure,arrange,fit}.rs layout/arrangers/<kind>.rs
                        style/{theme,cascade,stylebox,default_theme}.rs text.rs
                        input/{queue,route,hit,hover,capture,focus,nav,shortcut,dnd,tooltip,ime}.rs
                        overlay/{window,popup,stacking,decor,content_scale}.rs
                        draw/{prim,pool,order,paint,clip,upload,custom}.rs a11y/{tree,roles}.rs
                        widgets/<family>.rs caps/<group>.rs testing.rs
crates/luna-renderer/src/ui.rs, ui shader in shaders.rs
crates/luna-capi/src/ui.rs, ui_<family>.rs
```

Shared hot spots: `kinds.rs` and `caps/mod.rs` (one line per family), `crates/luna-capi/include/luna.h` (generated: resolve conflicts by regenerating), `GLOSSARY.md`, `docs/checklist.md`.

## 2. Data model

### 2.1 Rules

- Every UI node is an entity with `UiNode`. Roots (screen, embedded window, offscreen target, world panel) also have `UiRoot`.
- Components follow the ECS rules (POD, reflected, named `luna-ui::<Type>` after the crate like every `component!`; capabilities take the short name `UiPlace`). Fields are ordered for alignment (entity fields first). A component that is absent means its defaults (`UiTransform` absent = identity, `UiModulate` absent = white), which keeps archetypes small.
- Strings, arrays and documents are Blobs on the node (§2.4). References are `Option<Entity>` fields, reflected as `entity` (`0` = none; a zeroed column reads as none); Godot `NodePath`s become entities.
- Interned names (theme types, variations, theme items, kinds, actions, event kinds, part names) are `u32` ids: today from the `UiNames` World resource, after R11-29 World symbols (paradigm §5.2) that C, hot modules and agents resolve too; capabilities show them as strings. Ids are stable while the World lives and travel in snapshots.
- Colours are `[f32; 4]` in the UI colour space (sRGB-encoded, straight alpha), exactly Godot's `Color` values; values above 1 are allowed (overbright modulate).
- A freshly spawned kind has Godot's defaults (the INV coverage block of the class).
- Settings that Godot keeps in project settings or the root Viewport live in the `UiSettings` component on one entity that `luna.ui` spawns at load (`luna_ui::settings_entity`): `tooltip_delay` 0.5 s, `tooltip_offset` (10, 10), `drag_threshold` 10, `theme_scale` 1.0, `snap_controls_to_pixels` true, `show_focus_on_pointer` (never / text input (default) / always), `project_theme: entity`, `default_font: entity`, `locale: u32`, `root_layout_direction`, `emulate_mouse_from_touch` true, `emulate_touch_from_mouse` false. `locale` defaults to `en`; `root_layout_direction` takes the `layout_dir` values (locale (default), ltr, rtl).
- `luna.ui` also spawns a screen root at load when there is none (`luna_ui::screen_root`; a fresh App's entity 0). The exclusive system `luna.ui.screen` (`PreUpdate`) copies the main window's logical size and scale factor from the `Window` singleton of `luna.platform` into every screen root (`luna_ui::set_screen_size`); headless, with no `Window`, the roots keep the size last set, which is how tests size them.

### 2.2 Core components

Written by users (inputs):

| Component | Fields | Godot origin |
|---|---|---|
| `UiNode` | `flags: u32` (`TOP_LEVEL`, `PART`); the links are the core `luna-ecs::Hierarchy` | marks a node; `top_level` |
| `UiPart` | `owner: entity`, `part: u32` (interned name) | internal parts (X13): scroll bars of a scroll container, the line edit of a spin box. Parts are not arranged by the owner's arranger, are hit-testable, styleable and reachable by API |
| `UiRoot` | `kind: u8` (screen, window, offscreen, world_panel), `layer: i32`, `size: [f32; 2]` (logical; written by `luna.ui` for screen and window roots), `scale: f32`, `target: entity` (texture entity for offscreen), `flags: u32` (`LINEAR_HDR`, `TRANSPARENT`, `DISABLE_INPUT`) | Viewport, Window, SubViewport, CanvasLayer |
| `UiPlace` | `anchors: [f32; 4]`, `offsets: [f32; 4]` (left, top, right, bottom), `grow: [u8; 2]` (begin, end, both), `size_flags: [u8; 2]` (FILL 1, EXPAND 2, SHRINK_CENTER 4, SHRINK_END 8), `stretch_ratio: f32`, `min_size: [f32; 2]`, `max_size: [f32; 2]` (-1 = none), `propagate_max: bool`, `layout_dir: u8` | anchors, offsets, grow, size flags, custom min / max (INV §2.2) |
| `UiTransform` | `rotation: f32`, `scale: [f32; 2]`, `pivot: [f32; 2]`, `pivot_ratio: [f32; 2]` | applied after layout, never affects it |
| `UiOffsetTransform` | `position, position_ratio, scale, pivot, pivot_ratio: [f32; 2]`, `rotation: f32`, `visual_only: bool` | 4.7 offset transform |
| `UiCanvas` | `visible: bool`, `clip_contents: bool`, `clip_children: u8`, `show_behind_parent: bool`, `z_index: i32`, `z_relative: bool`, `texture_filter: u8`, `texture_repeat: u8`, `material: entity` | CanvasItem + Control drawing flags |
| `UiModulate` | `color: [f32; 4]`, `self_color: [f32; 4]` | modulate, self_modulate |
| `UiMouse` | `filter: u8` (stop, pass, ignore), `force_pass_scroll: bool`, `behavior_recursive: u8`, `cursor: u8` | mouse filter, default cursor shape |
| `UiFocus` | `mode: u8` (none, click, all, accessibility), `behavior_recursive: u8`, `next, prev: entity`, `neighbors: [entity; 4]`, `shortcut_context: entity` | focus mode and neighbours |
| `UiStyle` | `type_name: u32`, `variation: u32`, `theme: entity` | theme type, variation, own theme |
| `UiKind` | `kind: u32` | widget kind (§2.5) |
| `UiA11y` | `role: u32` (0 = kind default), `live: u8` | accessibility overrides; name and description are blobs, relations a blob of entities |

Written by `luna.ui` (outputs; users read them, writes are overwritten):

| Component | Fields |
|---|---|
| `UiMeasure` | `min, desired, max: [f32; 2]` (combined and bound, INV §3.0) |
| `UiRect` | `position: [f32; 2]` (parent-local), `size: [f32; 2]` |
| `UiGlobal` | `xform: [f32; 6]` (root-space affine), `clip: u32`, `modulate: [f32; 4]` (accumulated), `z: i32`, `flags: u32` (`VISIBLE_IN_TREE`, `RTL`, `DISABLED`) |
| `UiState` | `flags: u32` (`HOVERED`, `HOVERED_SELF`, `PRESSED`, `FOCUSED`, `FOCUS_VISIBLE`, `DRAG_OVER`) |

`luna_ui::{set_anchor, set_position, set_size, set_rect, set_anchors_preset, set_offsets_preset, set_anchors_and_offsets_preset, set_grow_direction_preset}` rewrite `UiPlace` exactly as Godot's setters (presets, preset modes, keep-offset and push-opposite rules, C++ defaults) do (INV §2.2, U1). They return `Err` for a non-node or a non-finite size. They compute the node's current rect by placing its ancestor chain, so they see their own effect before the next layout. `set_offsets_preset` takes the node's own (content) minimum as zero until measure exists (U2).

**Tree edits** (as built in R11-17). The links are the core `luna-ecs::Hierarchy` (ADR 0016), edited the same way from every side: Rust `World::attach(child, parent, before)` / `detach` / `move_before` and `Commands::attach` / `detach`, hot modules through the host functions `attach` / `detach`, C through `luna_entity_attach` / `_detach` (the older `luna_ui_attach` / `_detach` call the same and are deprecated in the ABI), agents through `ui.reparent` or `ecs.attach`. `World::despawn` of a node despawns its subtree in pre-order (Godot frees children with their parent); `detach` children first to keep them. The UI tree is that hierarchy restricted to UI nodes: `luna_ui::tree::{parent, children}` skip entities without `UiNode`, so other entities may hang under a node and a node under a non-UI entity tops its own tree. Child order is sibling order; Godot's `move_child` is `move_before`. `UiNode` keeps only `flags`, and `ui.set` may write them.

### 2.3 Capability components (by family)

Each family's ticket fixes the field list from the INV coverage block of its classes (every configurable aspect with its Godot default; strings and arrays become blobs; references become entities). The components and their split:

| Component | Holds | Families |
|---|---|---|
| `UiPressable` | `action_mode`, `button_mask`, `toggle_mode`, `pressed`, `disabled`, `keep_pressed_outside`, `group: entity`, `shortcut: entity`, `shortcut_feedback`, `shortcut_in_tooltip` | every button, tab-like and menu item behaviour (one press state machine) |
| `UiButton` | `flat`, `align`, `icon_align`, `v_icon_align`, `expand_icon`, `clip_text`, `overrun`, `autowrap`, `icon: entity`; blob `text` | Button, MenuButton, OptionButton, ColorPickerButton |
| `UiCheck` | `style: u8` (box, radio, switch) | CheckBox, CheckButton |
| `UiLink`, `UiTextureButton` | link underline mode, blob `uri`; six textures, click mask, stretch | LinkButton, TextureButton |
| `UiButtonGroup` (group entity) | `allow_unpress` | ButtonGroup |
| `UiRange` | `min, max, step, page, value: f64`, `exp_ratio`, `rounded`, `allow_greater`, `allow_lesser`, `share: entity` | Range and every value widget |
| `UiSlider`, `UiScrollBar`, `UiProgress`, `UiTextureProgress`, `UiSpinBox` | per-kind configuration | Slider, ScrollBar, ProgressBar, TextureProgressBar, SpinBox |
| `UiLabel` | alignment, autowrap, justification flags, overrun, `visible_chars`, `visible_ratio`, `chars_behavior`, `lines_skipped`, `max_lines`, `uppercase`, `settings: entity`; blobs `text`, `tab_stops` | Label |
| `UiTextEdit` | `editable`, `max_length`, `secret`, `secret_char`, `placeholder` (blob), `select_on_focus`, `context_menu`, `virtual_keyboard_type`, caret options | LineEdit, TextEdit, CodeEdit (shared edit model) |
| `UiLineEdit`, `UiTextArea`, `UiCodeEdit` | per-kind options (clear button, wrap, minimap, gutters, folding, completion) | LineEdit, TextEdit, CodeEdit |
| `UiRichText` | `bbcode`, `fit_content`, `scroll_active`, `scroll_following`, `selection_enabled`, `visible_chars`, `threaded`; blobs `text`, `doc` | RichTextLabel |
| `UiItemList` + `UiListItem` (child entities) | list options; per item: `selectable`, `selected`, `disabled`, `icon`, colours; blobs `text`, `tooltip` | ItemList |
| `UiTree` + `UiTreeItem` (nested child entities) | tree options; per item: `collapsed`, `visible`, cells blob (`UiTreeCell` records per column), blob `cell_text` | Tree, TreeItem |
| `UiTabBar` + `UiTab` (child entities), `UiTabContainer` | tab options; per tab: `disabled`, `hidden`, `icon`, button icon; blobs `title`, `tooltip` | TabBar, TabContainer |
| `UiWindow`, `UiPopup`, `UiDialog`, `UiFileDialog` | window properties (§6) | Window, Popup, dialogs |
| `UiMenu` + `UiMenuItem` (child entities), `UiMenuBar` | per item: `id`, `kind` (normal, check, radio, separator, submenu), `checked`, `disabled`, `accel`, `shortcut: entity`, `submenu: entity` | PopupMenu, MenuBar, MenuButton, OptionButton |
| `UiScroll`, `UiSplit`, `UiFoldable`, `UiFoldableGroup` | container state (scroll values, split offsets blob, folded) | ScrollContainer, SplitContainer, FoldableContainer |
| `UiColorPicker` | colour, mode, shape, toggles; blob `presets`, `recent` | ColorPicker, ColorPickerButton |
| `UiGraphEdit`, `UiGraphElement`, `UiGraphNode`, `UiGraphFrame`, `UiGraphConnection` (entities) | graph state; slots blob per node; one entity per connection | GraphEdit family |
| `UiColorRect`, `UiTextureRect`, `UiNinePatch`, `UiSeparator`, `UiReferenceRect`, `UiJoystick`, `UiViewPanner`, `UiSubViewportHost`, `UiVideo` | per-kind configuration | static visuals and the rest |
| `UiDragSource`, `UiDropTarget` | `kinds` (interned payload kinds), acceptance area | custom drag and drop (§5.6) |
| `UiInputLog` (tag) | node wants its routed input in the event log | custom widgets (`gui_input`) |

### 2.4 Blobs and shared resources

- **Blobs** (ADR 0006, `luna-ecs`): `world.register_blob("luna_ui::text") -> BlobId`, `world.blob(e, id) -> Option<&[u8]>`, `world.blobs_of(e)`, `world.set_blob(e, id, bytes) -> bool`, `Commands::set_blob`, freed on despawn, logged in the blob's change log like a component (`world.track_blob_changes(id)`, read with `read_changes`). There is no blob removal: a widget clears a blob by setting it empty. Blobs are not table columns, so setting one never moves the entity between tables. UI blob names: `text`, `tooltip`, `placeholder`, `name` (node name, Godot's `Node.name`), `a11y_name`, `a11y_description`, `a11y_relations`, `theme_overrides`, `tab_stops`, `items`, `cells`, `cell_text`, `carets`, `doc`, `draw`, `split_offsets`, `presets`, `highlight`, `fx`, plus per-family ones.
- **Shared resources are entities**, referenced by `entity` fields; despawning one makes every reference fall back (theme → default theme, font → theme default font, texture → nothing drawn):

| Resource entity | Component (+ blobs) | Godot |
|---|---|---|
| Theme | `UiTheme { default_font, default_font_size, default_base_scale }` + blobs `items`, `variations` | Theme |
| Style box | one of `UiStyleBoxFlat`, `UiStyleBoxTexture`, `UiStyleBoxLine`, `UiStyleBoxEmpty` (all Godot fields: content margins, radii, corner detail, borders, border blend, expand, shadow, skew, AA, draw center, texture region and axis modes, line thickness / grow / vertical) | StyleBox* |
| Font | `UiFont { source: u8 (data, system), size_hint, antialiasing, hinting, subpixel, msdf, msdf_pixel_range, msdf_size, oversampling, … }` + blobs `data`, `fallbacks` (entities), `features`, `variation`, `system_names` | FontFile, FontVariation, SystemFont |
| Texture | `UiTexture { width, height, format, source: u8 (pixels, svg, render_target), scale }` + blob `pixels` or `svg` (U3 has `width`, `height` and blob `luna-ui::pixels`, RGBA8; the rest comes with SVG icons and render targets) | Texture2D, DPITexture, ViewportTexture |
| Label settings | `UiLabelSettings` + blob `layers` (stacked outlines and shadows) | LabelSettings |
| Shortcut | `UiShortcutDef` + blob `events` (key / button chords) | Shortcut |
| Button group, foldable group | `UiButtonGroup`, `UiFoldableGroup` | ButtonGroup, FoldableGroup |
| Highlighter | `UiHighlighter { kind }` + blob `rules` | SyntaxHighlighter, CodeHighlighter |
| Translation | `UiTranslation { locale }` + blob `table` | TranslationServer (auto-translate of UI text) |
| Text effect | `UiTextEffect { kind, params }` | RichTextEffect |
| Material | `UiMaterial { blend }` (U3) + blob `luna-ui::wgsl` and, written back, `luna-ui::wgsl_error` (U3c, §9.8) | CanvasItemMaterial, ShaderMaterial |

### 2.5 Widget kinds and spawn helpers

- Kinds are `UiKindDef` entities after R11-29 (a `UiKinds` resource before): `luna.ui` spawns the built-in ones at load and widget modules of any build spawn their own. A kind maps its name (a symbol) to: theme type chain (`["Button", "BaseButton", "Control"]`: Godot's type names are kept as theme type names so Godot themes and the default theme table map one to one), default bundle (component values), parts to spawn (internal children with `UiPart`), default accessibility role.
- A kind's behaviour is the systems of its components, registered once per family. A new kind made from existing components needs no code.
- Spawning: Rust `luna_ui::spawn(world, "control", Some(parent)) -> Result<Entity, String>` (a builder with `.text` comes with blobs) and `luna_ui::spawn_root(world, kind, size)`; `luna_ui::KINDS` lists the kinds (U1: `control`); capability `ui.spawn { kind, parent, props, text }`; C `luna_ui_spawn`; hot modules spawn the bundle and attach it until the `luna.ui.api.v1` spawn entry (R11-29). All produce the same bundle.
- `UiBase` = `UiNode, UiPlace, UiCanvas, UiMouse, UiFocus, UiStyle, UiKind` (+ outputs `UiMeasure, UiRect, UiGlobal, UiState` inserted by `luna.ui`).

### 2.6 Godot class → luna mapping

Every class of INV §1 maps to a kind (bundle beyond `UiBase`), the systems that give it behaviour, and the ticket that delivers it.

| Godot class(es) | luna kind / entity | Components | Systems | Ticket |
|---|---|---|---|---|
| CanvasItem (UI parts), Control | `control` | `UiBase` | tree, layout, route, focus, paint | U1, U2, U9, U10 |
| Container | (any kind with an arranger) | arranger component | layout | U2 |
| BoxContainer, HBoxContainer, VBoxContainer | `box`, `hbox`, `vbox` | `UiBox` | arrange_box | U2 |
| CenterContainer | `center` | `UiCenter` | arrange_center | U2 |
| MarginContainer, PanelContainer, AspectRatioContainer, GridContainer, FlowContainer, HFlow, VFlow | `margin`, `panel_container`, `aspect`, `grid`, `flow`, `hflow`, `vflow` | `UiMargin`, `UiPanelBox`, `UiAspect`, `UiGrid`, `UiFlow` | arrangers | U17 |
| ScrollContainer | `scroll_container` | `UiScroll`; parts `h_scroll`, `v_scroll` | arrange_scroll, scroll input, kinetic | U18 |
| SplitContainer, H/V, SplitContainerDragger, SplitContainerMultiDragger | `split`, `hsplit`, `vsplit` | `UiSplit`; parts `dragger_<i>` | arrange_split, drag | U19 |
| FoldableContainer, FoldableGroup | `foldable`; group entity | `UiFoldable`, `UiFoldableGroup` | fold, arrange | U20 |
| SubViewportContainer, SubViewport | `sub_viewport_container`; offscreen root | `UiSubViewportHost`, `UiRoot{offscreen}` | input forwarding, offscreen pass | U27 |
| Panel, ColorRect, ReferenceRect, TextureRect, NinePatchRect, Separator, H/VSeparator | `panel`, `color_rect`, `reference_rect`, `texture_rect`, `nine_patch_rect`, `hseparator`, `vseparator` | `UiColorRect`, `UiReferenceRect`, `UiTextureRect`, `UiNinePatch`, `UiSeparator` | paint | U13 |
| Label, LabelSettings | `label`; settings entity | `UiLabel`, blob `text` | measure_text, paint_text | U14 |
| BaseButton, Button, CheckBox, CheckButton, LinkButton, TextureButton, ButtonGroup | `button`, `check_box`, `check_button`, `link_button`, `texture_button`; group entity | `UiPressable`, `UiButton`, `UiCheck`, `UiLink`, `UiTextureButton`, `UiButtonGroup` | press state machine, groups, shortcut feedback | U15 |
| Range, Slider, H/VSlider, ScrollBar, H/VScrollBar, ProgressBar, TextureProgressBar | `hslider`, `vslider`, `hscroll_bar`, `vscroll_bar`, `progress_bar`, `texture_progress_bar` | `UiRange` + per-kind | value model, drag, page, smooth scroll | U16 |
| SpinBox, SpinBoxLineEdit | `spin_box` | `UiRange`, `UiSpinBox`; part `line_edit` | expression commit, arrows, drag-adjust | U21 |
| LineEdit | `line_edit` | `UiTextEdit`, `UiLineEdit`, blobs `text`, `carets` | edit, IME, clipboard | U21 |
| TextEdit | `text_edit` | `UiTextEdit`, `UiTextArea` | buffer, undo, multi-caret, viewport | U28, U29 |
| CodeEdit, SyntaxHighlighter, CodeHighlighter | `code_edit`; highlighter entity | `UiCodeEdit`, `UiHighlighter` | folding, gutters, completion | U30, U31 |
| RichTextLabel, RichTextEffect, CharFXTransform | `rich_text_label`; effect entities | `UiRichText`, `UiTextEffect`, blob `fx` | parse, layout, effects | U32, U33 |
| ItemList | `item_list` + `list_item` children | `UiItemList`, `UiListItem` | selection core, layout, paint | U25 |
| Tree, TreeItem | `tree` + `tree_item` children | `UiTree`, `UiTreeItem` | model, selection, editing | U34, U35 |
| TabBar, TabContainer | `tab_bar` + `tab` children, `tab_container` (part `tab_bar`) | `UiTabBar`, `UiTab`, `UiTabContainer` | tabs, rearrange | U24 |
| Window, Popup, PopupPanel | window roots `window`, `popup`, `popup_panel` | `UiRoot{window}`, `UiWindow`, `UiPopup` | overlay manager | U12 |
| PopupMenu, PopupMenuItems, MenuButton, OptionButton, MenuBar | `popup_menu` + `menu_item` children, `menu_button`, `option_button`, `menu_bar` | `UiMenu`, `UiMenuItem`, `UiMenuBar` | menu navigation, submenus | U22 |
| AcceptDialog, ConfirmationDialog | `accept_dialog`, `confirmation_dialog` | `UiWindow`, `UiDialog` | dialog keys and buttons | U23 |
| FileDialog | `file_dialog` | `UiFileDialog` | listing, filters, modes | U39 |
| ColorPicker (+ ColorMode*, ColorPickerShape*, ColorPresetButton, ColorPickerPopupPanel), ColorPickerButton | `color_picker`, `color_picker_button` | `UiColorPicker` (mode and shape enums) | colour maths, shapes | U38 |
| GraphEdit (+ GraphEditArranger, GraphEditFilter, GraphEditMinimap), GraphElement, GraphNode, GraphFrame | `graph_edit`, `graph_node`, `graph_frame`; connection entities | `UiGraphEdit`, `UiGraphElement`, `UiGraphNode`, `UiGraphFrame`, `UiGraphConnection` | pan / zoom, slots, connections, arrange | U36, U37 |
| VirtualJoystick, ViewPanner | `virtual_joystick`; `UiViewPanner` on a host | `UiJoystick`, `UiViewPanner` | interpreters | U26 |
| VideoStreamPlayer | `video_player` | `UiVideo` | playback state over a frame source | U27 |
| Theme, ThemeDB, StyleBox, StyleBoxEmpty/Flat/Texture/Line | theme and style-box entities, `UiSettings` | §2.4 | cascade, paint_stylebox | U4, U5 |
| Font, FontFile, FontVariation, SystemFont, TextLine, TextParagraph, TextServer | font entities; `luna-text` API | §2.4 | — | U6, U7, U8a, U8b |
| Shortcut, InputEventShortcut | shortcut entity | `UiShortcutDef` | shortcut stage | U10 |
| AccessibilityServer | — | `UiA11y` | a11y tree | U40 |
| DisplayServer UI services, NativeMenu | `luna-platform` | — | — | U0 (#62); NativeMenu out of scope |

## 3. Layout

### 3.1 Placement

A node whose parent has no arranger (or which is `TOP_LEVEL`) gets its rect from `UiPlace` and the parent rect, Godot's pure function (INV §2.2, X2): `edge = offset + anchor × parent_size` per side; below the combined minimum the grow direction (begin, end, both) decides which edge moves; the maximum is applied after the minimum and wins; offsets are stored mirrored under RTL so rects are physical; rotation, scale, pivot and offset transform never affect layout. The combined minimum is the measured one (§3.2); `UiMeasure` holds the combined minimum, the bound desired size and the combined maximum. Roots are `UiRoot` nodes without a parent; their rect is `(0, UiRoot.size)`. Children of an arranger get the rect the arranger computes; their `UiPlace` offsets are not rewritten (Godot rewrites them; luna keeps inputs and outputs apart so layout never writes its own inputs).

Fitting a child into an arranger's slot is Godot's `fit_child_in_rect` (INV §3.0): FILL takes the slot; otherwise `max(min(desired, slot), min)` clamped to max, aligned begin / center (floored) / end, horizontally RTL-aware. As in Godot the fitted rect is then placed like an anchored rect (`layout::fit::fit`), so a slot smaller than the child's minimum grows in the child's grow direction. Godot also resets the child's rotation and scale; luna keeps `UiTransform` (layout never writes its inputs).

### 3.2 Passes

`ui.layout` (PostUpdate) runs per root on the pre-order cache (§3.4):

1. **Measure, bottom-up by depth level.** For a dirty node: content minimum from its kind's measure function (text, icon, style box minimum size and content margins; RES §3.3) and its arranger over its children's bound minimums; combined = max(content, custom min); bound by the combined max (INV §3.0 bound / desired rules). If `UiMeasure` changed, the parent becomes dirty.
2. **Arrange, top-down by depth level.** Root rect from `UiRoot.size`; placement or the parent's arranger per child; `UiRect` written only when it changed bit for bit.
3. **Height for width.** Kinds whose height depends on width (autowrap labels and buttons, fit-content rich text and text edits, flow containers) re-measure with the width they were given; a changed minimum height dirties the ancestors and repeats 1–2, at most 4 rounds per frame; anything left is finished next frame and counted in `ui.stats` (`layout_rounds_overflow`). Godot settles these one frame late (X1); luna settles them in the same frame and keeps Godot's reported minimum sizes (an autowrapping label still reports minimum width 1).
4. **Globals.** `UiGlobal` (affine, accumulated modulate, z, visibility in tree, clip index, RTL) for nodes whose rect, transform or ancestors changed.

Layout events (`resized`, `rect_changed`, `sort_children`, `minimum_size_changed`) are appended in pre-order after the pass (§4). Rust code that needs layout inside `Update` calls `luna_ui::layout_now(world)` (Godot's forced update).

As built (U2): `luna.ui.layout` is `layout_now`; its memory (`layout::Cache`, change-log cursors, pre-orders, dirty flags) is a World resource, so a forced update and the system share it. Pass 1 is preceded by a top-down **maximum** pass over nodes whose placement or parent changed (the combined maximum depends on ancestors that propagate theirs). Per node, `rect_changed` (f0..f3 the rect) and `resized` (f0, f1 the size) compare the rect at the end of the frame with the rect before it (Godot's `is_equal_approx`), so a node that moves and comes back in one frame reports nothing; a container that re-sorted adds `pre_sort_children` then `sort_children` after its own rect events. All of a node's layout events precede its children's (Godot sends a container's `sort_children` after its children's `resized`). `minimum_size_changed` is coalesced (one per node and frame, cause `api`) and reported whatever changed the minimum, a raw `UiPlace.min_size` write included: it is the layout's derived effect, as Godot's test expects after `set_custom_minimum_size`. Godot defers it for hidden nodes until they are shown; luna does not. Pass 3 needs a kind's measure function: `layout::set_measure(world, kind, MeasureFn { min, height_for_width })` (widget families register theirs at load; U2 ships none). The counters are the `UiLayoutStats` resource (`ui.stats`): `nodes`, `measured`, `arranged`, `rounds`, `rounds_overflow` (cumulative), `measure_ms`, `arrange_ms`.

### 3.3 Arrangers

Each arranger is a pure function `(container rect, theme constants, children's measures and placement) → children's rects`, ported literally from the cited algorithm, with its own rounding (X3; do not unify). Oracles compare exact integer rects.

| Component | Godot | Algorithm and rounding | Oracle |
|---|---|---|---|
| `UiBox { separation, vertical, alignment }` | Box/H/V | INV §3.1: `ceil` minimums, float ratio share with an error accumulator, freeze-and-restart on min / max violation, last expanding child snaps to the end, RTL iterates last to first | `test_box_container.cpp` |
| `UiCenter { use_top_left }` | CenterContainer | INV §3.2: `floor` centring; with `use_top_left` under RTL the child is centred on the top-right corner | `test_center_container.cpp` |
| `UiMargin` | MarginContainer | INV §3.3: theme `margin_*` constants | `test_margin_container.cpp` |
| `UiPanelBox` | PanelContainer | INV §3.4: style box content margins | `test_panel_container.cpp` |
| `UiAspect { ratio, stretch, align_h, align_v }` | AspectRatioContainer | INV §3.5 | `test_aspect_ratio_container.cpp` |
| `UiGrid { columns }` | GridContainer | INV §3.6: truncated minimums, min-fit and max-cap loops, `int` share with the first `rem_px` expanded columns +1 | `test_grid_container.cpp` |
| `UiFlow { vertical, alignment, last_wrap_alignment, reverse_fill }` | Flow/H/V | INV §3.7: greedy wrap, truncation, no remainder pass | `test_flow_container.cpp` |
| `UiSplit` | Split/H/V | INV §3.8: N panes, offsets relative to defaults, clamping priority, collapse | `test_split_container.cpp` |
| `UiScroll` | ScrollContainer | INV §3.9: content at its minimum, offset by scroll, scroll bars as parts | `test_scroll_container.cpp` |
| `UiFoldable` | FoldableContainer | INV §3.10 | `test_foldable_container.cpp` |
| `UiTabContainer` | TabContainer | INV §10.5: current page only | `test_tab_container.cpp` |
| `UiSubViewportHost` | SubViewportContainer | INV §3.11: stretch, shrink | — |

Widget-internal arrangement (GraphNode slots, SpinBox, dialogs' button rows) lives in the family file as private arrangers.

As built (U2): arrangers are `layout::arrangers::Arranger` (`measure` over the children's measures, `slots` for a size), components live in `layout/arrangers/<kind>.rs`; kinds `box`, `hbox`, `vbox` and `center` spawn them with Container's defaults (mouse filter pass, `propagate_max`); `luna_ui::add_spacer` is Godot's `add_spacer`. An arranger lays out the children that are not `TOP_LEVEL`, not parts and visible; the others are placed by their anchors (parts, top-level nodes) or keep their rect (hidden children, as in Godot). `UiBox.separation` is the theme constant until themes resolve it (U5): -1 means the theme's value, 4. Godot's centre container leaves a `use_top_left` child at its mirrored position after an RTL switch only because it does not re-sort; luna makes that the rule (centred on the start corner) so a re-sort keeps it. Not ported: the box's per-child parent-maximum reduction while propagating a maximum (each child's cache shrinks by the space before it); children get the container's combined maximum.

### 3.4 Incremental relayout

- `luna.ui` keeps a **pre-order cache** per root (module memory, rebuilt from the World): arrays of entity, depth, parent index, subtree end, and level start offsets; rebuilt for a subtree when `Hierarchy` or `UiNode` changes in it (change logs). As built: every root's pre-order is rebuilt on any `Hierarchy`, `UiNode` or `UiRoot` change (a `Hierarchy` change of non-UI entities included) (rebuilding is not counted as visiting; per-subtree rebuilds come when trees get large).
- **Dirty sources** (change logs, read once per frame): `Hierarchy`, `UiNode`, `UiPlace`, `UiCanvas.visible`, arranger components, measure-relevant kind components (`UiLabel`, `UiButton`, …), blobs `text` / `tab_stops` / `items`, resolved-style changes (§7), font changes, `UiRoot.size` / `scale`, locale and layout direction. A dirty node is re-measured; propagation upward stops where the measured value did not change (Godot `control.cpp:1877-1891`); arrangement re-runs only below nodes whose rect or children changed.
- A change log that dropped entries (the reader fell behind) relays out the whole root once.
- Unchanged frame: no node visited (`ui.stats.measured = arranged = 0`, tested).

### 3.5 Parallelism

Within one depth level, dirty nodes are independent: measure and arrange run `par_iter` over the level's dirty indices when there are at least 64 of them, else serially (and always serially on wasm32). Results go to per-index scratch arrays and are written to components afterwards in pre-order, so the output and the change logs do not depend on the thread count. Text shaping inside measure runs in the same parallel loop with one `luna_text::ShapeContext` per worker, checked out from a pool.

### 3.6 Text measurement

A text-bearing kind's measure function calls `luna_text::Paragraph::layout(width, flags)`. Shaped paragraphs are cached per (node, text blob version, resolved font and size, flags) and re-laid-out (not re-shaped) when only the width changes. Unwrapped text measures once; wrapped text measures at the arranged width in pass 3. Shaping cost is reported in `ui.stats` (`shaped_paragraphs`, `shape_ms`).

As built (U8b, `text.rs`): kind `label` registers `text::measure_label` (height for width). The cache is the World resource `text::UiText` (until R11-29 moves module caches out of the World): the `FontDb` behind an `RwLock`, font entity → `FontId`, the translation catalogs, and per node its paragraphs (`luna_text::Paragraph`, the text split at `\n` as Godot's label) behind a `Mutex`; a measuring worker takes a node's entry out, so labels shape in parallel. A paragraph is kept while its text, font, size, language and direction stay (its own `is_stale` covers font setting and script-fallback changes); `ui.stats.layout.shaped_paragraphs` counts the paragraphs shaped in the frame (`shape_ms` is not measured). `layout_now` first calls `text::sync`, which loads changed font entities and catalogs from the change logs. Dirty sources added: `UiLabel` and the `text` blob dirty the node; `UiLabelSettings`, `UiFont`, `UiTranslation` and the font and catalog blobs relayout everything (unchanged paragraphs are not reshaped). The content minimum is Godot's label's: the widest line by Σ max(line ascent + descent, font height) + line spacing, less one line spacing, at least one font height; width 1 when it wraps, clips or trims, and height 1 when it wraps and clips or trims. Not yet (U14): the style box minimum, max lines, lines skipped, uppercase, tab stops, visible characters, justification, vertical alignment, structured text.

### 3.7 Pixel snapping, transforms, RTL

Layout values are `f32` logical units; arrangers do their own integer arithmetic where Godot does. With `snap_controls_to_pixels` (default on) global positions are rounded to physical pixels when building draw data and hit-testing, never in the stored rects. RTL is resolved per node (`layout_dir`: inherited, locale, ltr, rtl) into `UiGlobal.flags RTL`; a locale is right to left when its language is ar, dv, he, fa, ff, ku or ur (Godot's list). `UiGlobal.xform` is Godot's global transform (position, then rotation and scale about the pivot, then an offset transform that is not `visual_only`), so it is what hit testing uses; visual-only offset transforms and pixel snapping are applied when drawing (U3). `UiGlobal` also accumulates `modulate` and relative `z`; `clip` stays 0 until U3.

## 4. Events

### 4.1 Event channels (generic, ADR 0005)

```rust
// luna-ecs
let ch = world.register_channel(ChannelDesc { record: ComponentDesc, capacity: 8192, payload_bytes: 1 << 20 })?;
let seq = world.send_event(ch, &record_bytes, &payload)?;       // or Commands::send_event in parallel chunks
let mut cursor = world.channel_cursor(ch);                        // EventCursor { channel, next: u64 }, at the end
match world.read_events(&mut cursor) {
    Ok(events) => for ev in events { ev.seq; ev.record; ev.payload; },
    Err(Missed { lost }) => { /* cursor moved to the oldest retained record */ }
}
```

- A channel is named by its record's component descriptor (`luna_ui::UiEvent`); registering it again with the same descriptor returns the same id, like components (the first registration's bounds stay). The record is not registered as a component.
- Bounded: it keeps the newest `capacity` records and their payloads (`payload_bytes` total, oldest dropped first); a reader behind the bound gets `Missed { lost }`, exactly the change-log contract.
- `seq` is per channel, global and monotonic. Records appended from parallel queries go through `Commands` and are applied in chunk order, so the log is identical for every thread count.
- `seq` starts at 0; a cursor with `next: 0` reads everything still kept.
- Access: Rust as above; C `luna_events_register` (JSON descriptor), `luna_events_channel` (by record name), `luna_events_describe`, `luna_events_read(app, ch, *cursor, LunaBuf *out, *count)` (one buffer of `LunaEventHeader {seq, record_len, payload_len}` + record + payload, 8-byte aligned; dropped events show as a gap between the old cursor and the first `seq`), `luna_events_send`; hot modules `register_channel` (load), `channel_id`, `events_send` (`run_chunk` and `invoke`, deferred, chunk order) and `events_read` (`invoke` only: a running query holds the World, so `run_chunk` cannot read it; same packed format and gap rule) appended to `LunaHostV1`; MCP `ecs.events { channel, since, limit }` → `{events: [{seq, record, payload}], next, missed}` with record fields decoded by reflection and payloads as text or byte arrays.

### 4.2 The UI event record

`luna_ui::UiEvent` (96 bytes, channel `luna-ui::UiEvent` after the `component!` naming rule; `LunaUiEvent` in `luna.h`):

| Field | Type | Meaning |
|---|---|---|
| `seq`, `frame` | u64 | order and frame |
| `kind` | u32 | interned event name (`pressed`, …) |
| `cause` | u32 | `pointer`, `key`, `text` (IME / typing), `api` (programmatic), `accessibility`, `agent` |
| `source` | entity | widget that emits (Godot's emitting object) |
| `item`, `other` | entity | item entity (list item, tree item, tab, menu item, graph node) and a second entity (connection target, previous focus) |
| `i` | [i64; 2] | integer payload (index, id, column, button, port) |
| `f` | [f64; 4] | float payload (value, position, size, colour) |
| payload | bytes | strings and lists (submitted text, file paths, entity lists), held by the channel |

### 4.3 Order and tiers (X4)

- **Immediate.** Appended where Godot emits synchronously, in Godot's relative order, while routing input (PreUpdate) or inside the API call that caused it. Each widget ticket ports its event-order table (e.g. button group: other button `toggled(false)` → group `pressed` → `toggled(true)` → `pressed` → `button_up`).
- **Coalesced.** Kinds Godot defers (TextEdit `text_changed`, `caret_changed`, `minimum_size_changed`, popup hide, Tree type-ahead, TabContainer page visibility) set a pending bit per (entity, kind); `ui.flush_events` at the end of PostUpdate appends one record per pending pair in pre-order.
- **Layout.** `resized`, `rect_changed`, `sort_children` come from the layout pass in pre-order, before the coalesced flush.

### 4.4 Programmatic changes (X5)

Each event kind's row in the table (§4.7) says whether a programmatic change emits it, copied from Godot per widget. `luna_ui::api` setters (`set_pressed`, `set_value`, `select`, `set_text`, …), their `ui.*` capabilities and C functions emit according to that row; `*_silent` variants (Godot's `set_value_no_signal`) never emit. Raw component and blob writes never emit; `luna.ui` still applies their derived effects (clamping, button-group exclusivity, relayout) from change logs.

### 4.5 Changes during handling (X6)

No game code runs during routing: readers react in their own systems. Built-in behaviours change component state immediately, but structural changes they cause (spawn, despawn, reparent, show or hide a window, open a popup) go to a routing command buffer applied after the current input event is fully dispatched and before the next one. Game reactions take effect for layout and drawing in the same frame (PostUpdate runs after Update) and for routing on the next frame. Godot's ad-hoc guards (Tree rejecting edits during mouse selection, deferred popup hide) become this one rule. As built (U2): `events::dispatch(world, inputs, |world, commands, input| …)` runs one handler per input with a fresh `Commands` and applies it before the next input; routing (U9) dispatches through it.

### 4.6 Readers

- Rust: `UiEvents` reader helper (`reader.read(world).filter_kind("pressed").from(button)`), cursor stored in a component, resource or system state. Systems in `Update` see the frame's routing events; layout and coalesced events arrive at the next frame's `Update`.
- C, scripts, hot modules, MCP: §4.1; `ui.events { since, kinds, source, limit }` returns records with kind and entity names resolved and a `next` cursor; agents poll between invocations, `missed` reports drops.
- Rust game code may register closures (`luna_ui::on(world, "pressed", button, |w, ev| …)`); a system of the registering crate drains the log and calls them, so closure and owner unload together.
- As built (U2): `events::emit` (immediate; fills `seq` and `frame`), `events::queue` (coalesced), `events::event(world, kind, cause, source)` to build a record, `events::cursor` and `events::read` for Rust readers; the frame number advances at the flush. The `UiEvents` reader with filters and `luna_ui::on` come with the first widget ticket that needs them. Programmatic setters so far: `set_size_flags` and `set_stretch_ratio` emit `size_flags_changed` when the value changes; a raw `UiPlace` write relayouts silently.

### 4.7 Event kinds

Payload notation: `item`, `other`, `i0`, `i1`, `f0..f3`, `text` (payload). Prog. = emitted on programmatic change. Tier I = immediate, C = coalesced, L = layout.

| Family | Kinds (payload) | Prog. | Tier |
|---|---|---|---|
| Every node | `focus_entered`, `focus_exited` | yes (focus API) | I |
| | `focus_changed` (on the window root; `item` new owner) | yes | I |
| | `mouse_entered`, `mouse_exited` | no | I |
| | `visibility_changed`, `hidden` | yes | I |
| | `resized` (f0,f1 size), `rect_changed` (f0..f3) | yes | L |
| | `minimum_size_changed`, `maximum_size_changed`, `theme_changed` | yes | C |
| | `size_flags_changed` | yes | I |
| | `input` (text: input record; only with `UiInputLog`) | no | I |
| Containers | `sort_children`, `pre_sort_children` | yes | L |
| | split `dragged` (i0 offset, i1 dragger), `drag_started`, `drag_ended`; scroll `scroll_started`, `scroll_ended`; foldable `folding_changed` (i0); foldable group `expanded` (item) | per INV §3 | I |
| Buttons | `button_down`, `button_up`, `pressed` | no | I |
| | `toggled` (i0) | yes | I |
| | group `pressed` (source = group, item = button) | no | I |
| Ranges | `value_changed` (f0), `changed` | yes (not `*_silent`) | I |
| | slider `drag_started`, `drag_ended` (i0 value changed); scroll bar `scrolling` | no | I |
| Joystick | `pressed`, `released` (f0,f1), `tapped`, `flicked` (f0,f1), `flick_canceled` | no | I |
| Windows | `about_to_popup`, `popup_hidden`, `close_requested`, `window_focus_entered`, `window_focus_exited`, `window_mouse_entered`, `window_mouse_exited`, `files_dropped` (text: paths), `title_changed`, `dpi_changed`, `go_back_requested` | per INV §6.1.9 | I (`popup_hidden` C) |
| Menus | `id_pressed` (item, i0 id, i1 index), `id_focused` (i0), `menu_changed`; option `item_selected` (i0), `item_focused` (i0) | per INV §6.5–6.8 | I |
| Dialogs | `confirmed`, `canceled`, `custom_action` (text); file `file_selected`, `files_selected`, `dir_selected`, `filename_filter_changed` (text) | no | I |
| Single-line text | `text_changed` (text), `text_submitted` (text), `text_change_rejected` (text), `editing_toggled` (i0) | per INV §7.1 | I |
| Multi-line text | `text_changed`, `caret_changed` | yes | C |
| | `lines_edited_from` (i0, i1), `text_set`, `gutter_added`, `gutter_removed`, `gutter_clicked` (i0 line, i1 gutter) | per INV §7.2 | I |
| Code | `breakpoint_toggled` (i0), `code_completion_requested`, `symbol_hovered` / `symbol_lookup` (text, i0 line, i1 column), `symbol_validate` (text) | no | I |
| Rich text | `meta_clicked`, `meta_hover_started`, `meta_hover_ended` (text), `finished` | no | I |
| Item list | `item_selected` (i0), `multi_selected` (i0, i1), `item_activated` (i0), `item_clicked` (i0, i1 button, f0,f1), `empty_clicked` (f0,f1, i1) | no (INV §10.1) | I |
| Tree | `item_selected`, `cell_selected`, `multi_selected` (item, i0 column, i1), `item_mouse_selected` (f0,f1, i1), `item_activated`, `item_edited`, `item_collapsed` (item), `button_clicked` (item, i0 column, i1 id, f0 button), `column_title_clicked` (i0, i1), `custom_item_clicked` (i1), `custom_popup_edited` (i0), `item_icon_double_clicked`, `check_propagated_to_item` (item, i0), `empty_clicked` (f0,f1, i1), `nothing_selected` | single / row: yes, multi: no (INV §10.2) | I (type-ahead C) |
| Tabs | `tab_changed`, `tab_selected`, `tab_clicked`, `tab_hovered`, `tab_rmb_clicked`, `tab_close_pressed`, `tab_button_pressed` (i0), `active_tab_rearranged` (i0), `pre_popup_pressed` | `tab_selected` yes even if unchanged | I |
| Colour | `color_changed` (f0..f3), `preset_added`, `preset_removed` (f0..f3), `picker_created`, `popup_closed` | no | I |
| Graph | `connection_request`, `disconnection_request` (item from, other to, i0 from port, i1 to port), `connection_from_empty`, `connection_to_empty` (item, i0, f0,f1), `connection_drag_started` (item, i0 port, i1 is output), `connection_drag_ended`, `node_selected`, `node_deselected` (item), `delete_nodes_request` (text: entity list), `copy_nodes_request`, `cut_nodes_request`, `paste_nodes_request`, `duplicate_nodes_request`, `popup_request` (f0,f1), `scroll_offset_changed` (f0,f1), `begin_node_move`, `end_node_move`, `frame_rect_changed` (item, f0..f3), `elements_linked_to_frame_request` (item frame, text: entity list); element `dragged` (f0..f3), `position_offset_changed`, `raise_request`, `delete_request`, `resize_request`, `resize_end` (f0,f1); node `slot_updated` (i0), `slot_sizes_changed`; frame `autoshrink_changed` | no (`connect_node` silent) | I |
| Drag and drop | `drag_begin` (text: payload kind), `drag_over` (item target, f0,f1), `dropped` (item target, other source, f0,f1, text: payload), `drag_end` (i0 success) | no | I |
| Media | video `finished`; nine patch `texture_changed` | — | I |
| Accessibility | `action` (i0 AccessKit action, text: data) | no | I |

## 5. Input routing and focus

### 5.1 Schedule

| Stage | Systems (in order) |
|---|---|
| `First` | game systems that must see input before the UI (Godot `_input`) mark events handled |
| `PreUpdate` | `ui.tree`, `ui.requests`, `ui.route` (all queued input of the frame, in order), `ui.timers` (tooltip delay, submenu open / close, kinetic scroll, key repeat of spin arrows, caret blink) |
| `Update` | game; reads `ui.*` events and unhandled input (Godot `unhandled_input`, `unhandled_key_input`) |
| `PostUpdate` | `ui.style`, `ui.layout`, `ui.overlay` (popup placement, stacking, content scale), `ui.flush_events`, `ui.a11y`, `ui.paint`, `ui.upload` |
| `Render` | renderer records the `ui` passes from `RenderUi` |

Systems are registered as `luna.ui.<name>` (`luna.ui.layout`). Routing in `PreUpdate` hit-tests against last frame's layout, which is what the user saw. After R11-10 and R11-17 each system has a `SystemDesc` with declared access (`luna.ui.tree` and `luna.ui.requests` are gone since R11-17), and `luna.ui` exports the labels `luna.ui.route`, `luna.ui.layout` and `luna.ui.paint`; game modules order against them (`after(luna.ui.route)` to read this frame's events in `Update`). The UI uses no fixed stage: it is presentation, not simulation (paradigm §9.1).

### 5.2 Input queue and stages

After R11-27 the queue is the channel `luna-platform-module::InputEvent` (records with a `cause` field and text payloads) plus the input singletons; `ui.route` reads it with its own cursor, keeps the `handled` marks in its routing state and publishes what it left unhandled for the game as the channel `luna-ui::UnhandledInput`. Agents' input from `platform.input.simulate` and `ui.input.*` enters the same channel with `cause = agent`. The text below describes U0's queue as built.

U0 provides `InputEvents`, the frame's ordered queue (keys with logical / physical key, text, repeat and modifiers; text commit, preedit, delete-surrounding; pointer motion, buttons, wheel; touch and gestures; gamepad; actions; window focus, leave and file drops; accessibility actions), each with a `handled` mark (`none`, `game`, `ui`). Agents' synthetic events are appended to it (`cause = agent`). As delivered by U0 (`docs/design/platform.md`), the queue is `Input::events` (`InputEvent`: keys, text, IME start / preedit / end / commit, modifiers, pointer, wheel, touch, gamepad, focus lost) and actions are state in the `Actions` resource; agents' events enter through the same path (`Services::queue_input`, `platform.input.simulate`) without a cause tag. The `handled` mark and the cause are added by U9 with routing. U0b (#114) added `Ime::DeleteSurrounding`, `MagnifyGesture` / `PanGesture` (trackpads, two-finger touch, Ctrl + wheel in the browser) and `FilesDropped` to the queue; accessibility actions are not in it yet. Per event, `ui.route` runs Godot's stages (X7, INV §2.4.1):

1. Skip if handled or the root has `DISABLE_INPUT`; map physical pixels to root logical units through the inverse content-scale transform (§6).
2. Pointer events: update the hover chain (§5.3), before anything consumes them.
3. Overlay manager: window move / resize / close state machine; the focused window takes all events; outside clicks change window focus (closing popups) (§6).
4. GUI: pointer events by hit test, capture and bubbling; key and action events to the focus owner only, then focus navigation (§5.4).
5. Shortcuts (§5.5).
6. Left unhandled for the game (Godot's unhandled stages).

### 5.3 Hit testing, capture, hover

- **Hit test** (INV §2.4.2): window roots topmost first (stacking list), then screen roots by layer descending; within a root children last to first, children before parents; invisible nodes skipped; `ignore` skips the node, not its children; `clip_contents` hides children outside; `TOP_LEVEL` children are separate roots; the drag preview is never hit; `z_index` is ignored. Linear traversal of the pre-order cache; a spatial index is added only if the benchmark asks.
- **Three pointer concepts** (X7): hit target, capture target (first press captures, further buttons join its mask, capture is released before the release is delivered; touch captures per finger), and hover chain.
- **Bubbling** (INV §2.4.4): from the target up: `stop` consumes pointer events (wheel keeps bubbling while `force_pass_scroll`), `pass` delivers and continues, `ignore` skips. Built-in behaviours decide consumption synchronously from their component state inside `luna.ui`; custom widgets decide declaratively (`UiMouse.filter`, `UiDragSource`, `UiDropTarget`) and see their input through `UiInputLog`.
- **Hover** (INV §2.4.5): chain rebuilt from the new hover target up to the common ancestor, a `stop` node or a top-level; exits innermost first, enters outermost first; re-evaluated without motion when filters, top-level or visibility change; leaving the window drops the chain but keeps capture.
- **Cursor shape** walk; while dragging, can-drop / forbidden.
- Disabled subtrees (`behavior_recursive = disabled`, Godot's process mode disabled) receive nothing.

### 5.4 Focus and navigation

- One focus owner per window root (`UiWindowFocus { owner, hidden }` on the root); the overlay manager decides which window gets keys.
- Modes none / click / all / accessibility, with `behavior_recursive`. Click focus walks up from the pressed node to the first focusable node in the hover chain, stopping at `stop` and top-level (INV §2.4.3); right and middle buttons never focus.
- Focus visibility (INV §2.4.6): pointer focus hides the focus style unless `show_focus_on_pointer` says otherwise; keyboard navigation shows it.
- Order on A → B: A `focus_exited`, root `focus_changed`, B `focus_entered`. Hiding or despawning the owner releases focus.
- Key and action events go to the focus owner only and never bubble. Unconsumed pressed events navigate: `ui_focus_next` / `ui_focus_prev` (tree order with `next` / `prev` overrides) and `ui_left/right/up/down` (Godot's geometric neighbour search, `control.cpp:3290-3500`, ported literally, with `neighbors` overrides). Matching is `allow_echo = true, exact_match = true`; joypad motion moves one step per push.

### 5.5 Actions and shortcuts

- The `ui_*` and `ui_text_*` action table (every Godot built-in, with platform variants and the Ctrl / Cmd remap) is U0's, in `luna-platform`; `luna.ui` only matches events against it. Shift is stripped before caret-movement actions are matched; text widgets take printable keys with modifiers they do not bind (X8).
- `UiShortcutDef` entities hold chords; a button, menu item or any node with `UiPressable` and a shortcut is triggered in the shortcut stage. Nodes with a `shortcut_context` fire only when the focus owner is inside that context; context-free ones fire after all others (INV §2.4.1 step 6). Shortcut feedback, tooltips with the shortcut text and menu accelerators as Godot.

### 5.6 Drag and drop

`UiDrag` (resource per main window) is Godot's state machine (INV §2.4.8, X14): armed on left press; starts when the accumulated motion exceeds `drag_threshold` (strictly, so 11 px with 10); the source loses capture and never receives the release; right press or `ui_cancel` cancels; release drops on the node under the cursor, walking up through `pass` nodes. A drag payload is typed: `kind: u32` (interned: `tab`, `tree_items`, `text`, `list_items`, `files`, `color`, or a game kind), a payload blob and the source entity. Built-in widgets produce and accept their payloads in Rust (tabs between tab bars of one rearrange group, Tree drop sections −1 / 0 / 1 / 2 / −100, text selections, colour swatches). Custom widgets declare `UiDragSource { kind }` (payload from the node's `drag_data` blob) and `UiDropTarget { kinds, area }`; position-dependent acceptance updates `area` or `accepting` in response to `drag_over` events (one-event latency). Preview: an entity shown in the drag layer above all windows. Keyboard drag and drop through `ui_accessibility_drag_and_drop`. Drags cross embedded windows and sub-viewports because they share the main window's `UiDrag`.

### 5.7 Tooltips

INV §2.4.9: delay `tooltip_delay` (0.5 s, real time), re-armed on hover change or > 5 px motion; text from the `tooltip` blob of the hovered node, else its parents (stopping at `stop` or top-level); per-item tooltips of lists, trees, tabs and menus come from their item entities; `UiTooltipCustom { content: entity }` shows a custom subtree; placed at cursor + `tooltip_offset`, flipped at the right and bottom edges, clamped; an overlay window of kind tooltip (no focus, mouse passthrough) with theme types `TooltipPanel` / `TooltipLabel`; closed by any button press, gesture, `ui_cancel` (consumed), hover loss, focus loss or the owner hiding.

### 5.8 Text input, IME, clipboard

- When the focus owner has an editable `UiTextEdit`, `luna.ui` writes the platform's `TextInputRequest` (U0, shaped like winit 0.31's `ImeRequest`): enabled, purpose (normal, password, number, email, url, multiline, from `virtual_keyboard_type`), caret rectangle in physical pixels (updated when it moves), surrounding text. The same request shows the mobile keyboard through the web text bridge. U0 delivered it as `Services::request_ime(ImeRequest::{Enable { purpose, area }, Update { area }, Disable})` with `TextPurpose` (Godot's eight virtual keyboard types) and, separately, `show_virtual_keyboard(purpose)`. U0b added the surrounding text as `Services::set_ime_surrounding(ImeSurrounding { text, cursor, anchor })` while the IME is enabled (the browser bridge holds it in its field so mobile keyboards correct and recompose it, answering with `Ime::DeleteSurrounding` and `Commit`; winit 0.30 cannot pass it natively).
- Preedit is drawn inline at the caret (underlined, with the IME's cursor range), never inserted into the document; it is committed or dropped on blur and on click as Godot does (INV §5.1, `line_edit.cpp:124-147`).
- Clipboard reads are asynchronous on both targets: a paste action issues a read and the text is inserted when it arrives (same frame natively, the browser `paste` event carries it on the web). Copy and cut write synchronously (inside the browser's `copy` / `cut` events on the web, U0). Middle-click pastes the Linux primary selection. As delivered by U0, `Services::clipboard()` is synchronous on both targets: natively a live arboard read; on the web a cache that the `paste` event fills before the frame handling Ctrl/Cmd+V runs, so a key paste sees the new text; `refresh_clipboard()` re-reads it asynchronously for menu pastes. Web copies are written with `navigator.clipboard.writeText` right after the frame (Chrome and Firefox allow it within the key press's user activation). For Safari, which only allows writes inside the `copy` event, the focused widget offers its selection with `Services::set_copy_text` whenever it changes, and the bridge's `copy` / `cut` handlers write it there (U0b). Clipboard pictures (`clipboard_image` / `set_clipboard_image`), `open_uri` for link buttons and rich-text meta, per-shape cursor pictures (`set_cursor_image`) and a smithay-clipboard fallback on Wayland without data-control came with U0b too.

## 6. Overlays

- **A window is a root**: `UiRoot { kind: window }` + `UiWindow` with Godot's properties (title blob, position, size, min / max size, mode, flags: resize disabled, borderless, always on top, transparent, no focus, popup, mouse passthrough, exclusive, transient, `wrap_controls`, `unparent_when_invisible`; content scale fields; initial position) and `owner: entity` (the node it belongs to, Godot's parent; theme inheritance and transient parent follow it). Popups, menus, dialogs and tooltips are window kinds. Hidden windows keep existing (`visible = false`).
- **Overlay manager** (`UiOverlays` resource per main window): the stacking list (INV §6.2.1: always-on-top partition, an exclusive child just above its parent, raise = move to end), the focused window and its focus transfer events (§6.2.2), the move / resize / close state machine on title bars and resize margins (§6.2.4), popup safe rects (§6.2.5), and decorations (border style boxes, title, close icon; §6.2.3) drawn as primitives of the window.
- **Draw order**: screen roots by layer, then windows in stacking order (Godot's layer 1024), then the drag preview, then tooltips.
- **Modality**: a window with a visible exclusive child ignores close requests and input (INV §6.1.6); transient windows follow their parent. **Popup auto-close** (INV §6.3): `ui_cancel`, focus returning to an ancestor window (outside click), close request, application focus loss; hiding is applied at the end of the frame, emitting `popup_hidden` then `visibility_changed`. `popup`, `popup_centered`, `popup_centered_ratio`, `popup_centered_clamped`, `popup_exclusive*`, Popup's rect adjustment and `wrap_controls` sizing are ported from INV §6.1.3, §6.1.7, §6.3.
- **Content scale** (INV §6.1.4, ported literally): `UiContentScale { mode, aspect, stretch, size, factor }` on the screen root (project stretch settings) and on windows; it sets the root's logical size, transform and font oversampling; input maps through its inverse, so letterbox bars are never hit (`test_window.cpp:66`).
- **Embedded only**: every window is drawn inside the main surface on both targets. `force_native` is accepted and ignored (logged once). The platform has one window (R1.3 v1), the web has no sub-windows, and Godot embeds by default. Native file dialogs (rfd) are a mode of the file dialog, not a luna window (U39).
- **In-control overlays** (CodeEdit completion list and code hint, Tree inline editors' popups excepted) are parts drawn inside the control with a high `z_index`, as Godot does.

## 7. Theming

- **Theme entity** (§2.4): blob `items` = sorted array of `UiThemeItem { type_name: u32, item: u32, kind: u8 (color, constant, font, font_size, icon, stylebox), value: [u8; 16] }`; blob `variations` = `(variation, base)` pairs. Node overrides (Godot `add_theme_*_override`) are the node's `theme_overrides` blob in the same format. Rename, merge, clear and batched updates are API functions over these blobs.
- **Style boxes** are entities (§2.4) so that one box shared by many nodes restyles them all when changed.
- **Cascade** (INV §12.2.4, X10, ported literally): local override (only for the node's own type or variation) → tree-owner themes nearest first, each trying the whole type chain before the next theme → global themes (`UiSettings.project_theme`, then the default theme) → fallback values (`Color(0,0,0,1)`, 0, theme default font and size, fallback icon and style box). Owners are found along `UiNode.parent` and continue from a window root through `UiWindow.owner`. A theme with `default_font` answers every font query except for declared variations. Type chains come from the kind definitions (`UiKinds`, after R11-29 `UiKindDef` entities).
- **Resolved styles** are a module cache per node, holding only the items its kind reads; rebuilt when `UiStyle`, the owner chain, a theme's blobs, a referenced style box or font, the theme scale, locale or layout direction change. `ui.theme.resolve` answers any lookup on demand. `theme_changed` is emitted after the cache is refreshed (Godot emits before; recorded as a quirk not copied).
- **Default theme**: a generated Rust table (`style/default_theme.rs`) built into the theme entity `luna_ui.default_theme` at load, for `UiSettings.theme_scale` (0.5–8): every item of INV §12.3 and the per-class coverage blocks (about 820 values), the shared colours of §12.3.3, every style box of §12.3.4 (`make_flat_stylebox` rules: `round(v × scale)` margins, `corner_detail = min(ceil(1.5 r), 6) × scale` clamped to 1–20, AA on), the type variations (`FlatButton`, `FlatMenuButton`, `HeaderSmall/Medium/Large`, `TooltipPanel`, `TooltipLabel`, `GraphNodeTitleLabel`, `GraphFrameTitleLabel`), and Godot's scale quirks kept (unscaled and double-scaled values) so oracles hold at scale 1. A test checks the table against the values listed in INV.
- **Icons**: Godot's 98 SVG icons (MIT, copied with attribution to `crates/luna-ui/assets/icons/`) as texture entities with `source = svg`, rastered by resvg at icon scale × root scale × oversampling into the image atlas, re-rastered when the scale changes (Godot's `DPITexture`). Non-SVG defaults (hue gradient, 2 × 2 white, empty textures) are generated.
- **Default font**: Open Sans SemiBold (OFL 1.1, Godot's embedded default) compiled into `luna-ui`, grayscale AA, light hinting, automatic subpixel positioning, no MSDF (Godot's project-setting defaults, INV §12.3.5); bold, italic and bold-italic font variations as Godot builds them (embolden 1.2, slant 0.2) for rich text.
- **Style box drawing** (U4): flat → one SDF box primitive (+ one shadow primitive when `shadow_size > 0`) reproducing Godot's geometry: radius clamping and scaling to fit (`adapt_values`), per-side borders, `border_blend` (gradient across the border), `draw_center`, expand margins, skew (a shear in the primitive's transform), shadow as a linear falloff ring of `shadow_size` with offset, AA feather of one physical pixel, and `corner_detail` reproduced by an SDF of the polygonised arc (visible facets at 1–3). Texture → one nine-patch primitive (stretch, tile, tile-fit per axis, region, modulate, draw center, expand margins). Line → one line primitive (thickness, grow begin / end, vertical). Empty → nothing. Content-margin model (`-1` = unset, intrinsic margins, minimum size) as INV §12.4.

  **As built (U4)** (`style/stylebox.rs`). A style box is an entity with one of `UiStyleBoxEmpty { content_margins }`, `UiStyleBoxFlat { bg_color, border_color, shadow_color, content_margins, expand_margins, border_widths: [i32; 4], corner_radii: [i32; 4], skew, shadow_offset, aa_size, corner_detail, shadow_size, draw_center, border_blend, anti_aliasing }`, `UiStyleBoxTexture { texture, modulate, content_margins, texture_margins, expand_margins, region, axis_stretch: [u8; 2], draw_center }` or `UiStyleBoxLine { color, content_margins, grow_begin, grow_end, thickness, vertical }`, with Godot's defaults as descriptor defaults (so `ecs.spawn` makes Godot's box); sides are left, top, right, bottom and corners top-left, top-right, bottom-right, bottom-left. Fields are plain data: Godot's setter clamps (corner detail 1–20, AA size 0.01–10, axis modes up to tile-fit) apply when drawn, and negative border widths and radii draw as 0. `StyleBox::get(world, e)` answers `content_margins()`, `margin(side)`, `min_size()`, `offset()` and `draw_rect(rect)` (INV §12.4, §12.6.1, §12.7). A node draws a box with the `draw` blob op `style_box(entity, rect)` (`DrawList::style_box`, Godot's `draw_style_box`); a node is painted again when a box it draws changes or is despawned (a despawned box draws nothing). Until themes (U5) give nodes their boxes, that op is the only way to draw one. Primitives: line → one `Box` on Godot's integer rect; texture → one `NinePatch` (a zero region is the whole texture); flat → up to two primitives of the kind `StyleBox`, its shadow (`STYLE_SHADOW`) then its body, in place of the SDF box and shadow planned above. The CPU does Godot's `adapt_values` (borders, then radii) and the skew (a custom transform entry shearing about the reference rect's centre); the shader derives Godot's contours from the clamped radii and borders per fragment: `set_inner_corner_radius` and `set_corner_scale` (inner corners become ellipses under uneven thick borders), arcs cut into `corner_detail` chords at Godot's vertex angles, the box's contour and the centre's each smoothed over `aa_size` physical pixels centred on it, with radii measured from the box less that width on its bordered sides (so a bordered corner's radius grows by the smoothed width, as in Godot). A blended border shades by `d_centre / (d_centre − d_box)`; the shadow fades the same way from its box to that box grown by `shadow_size`, unsmoothed, as Godot's ring. Differences from Godot: colours across a gradient interpolate per pixel, not per triangle, so the corners of shadows and blended borders shade slightly differently; the smoothed width follows the node's scale (Godot: the canvas oversampling only); the skew centre's inset assumes root scale 1 (off by a fraction of a pixel times the skew at other scales). Tests port Godot's `test_style_box_empty`, `_line` and `_texture` cases, and GPU goldens check that smoothed edges, chords, elliptical corners, skew and the shadow's half-faded line lie within 0.5 px of Godot's tessellated rings (worst measured 0.35 px) from `tests/support/godot_flat.rs`, a port of `StyleBoxFlat::draw`.

## 8. Text

### 8.1 Stack

| Crate | Version | Use |
|---|---|---|
| parley, parley_engine, fontique | 0.12.0 | shaping (HarfRust), ICU4X segmentation and BiDi, fallback by script and locale, line breaking, alignment, selection geometry |
| skrifa | the version parley_engine pins (one fontations copy; 0.44 with parley_engine 0.12) | names, charmaps, metrics tables, outlines, hinting (TrueType interpreter, autohinter), variable fonts, COLRv0 / v1 painting, embedded bitmaps |
| wuff | 0.2.10 | WOFF and WOFF2 decoding to SFNT at load (pure Rust, builds for wasm32) |
| zeno | 0.3.3 | outline rasterization into coverage (gray, 3× horizontal for LCD, strokes for outlines and synthetic bold) |
| etagere | 0.3.0 | atlas allocation |
| fdsm | 0.8.0 (feature `msdf`) | MSDF generation |
| resvg | 0.49.0, in `luna-ui` and `luna-text` | SVG icons and SVG textures; SVG-in-OpenType glyphs |
| icu_casemap, icu_provider_blob | the ICU4X release parley_engine uses (2.4) | locale-aware case mapping; loadable segmentation packs |

Versions are pinned in `Cargo.lock`; a parley upgrade is a ticket of its own. Neither cosmic-text nor swash is used.

### 8.2 `luna-text` model

- **Fonts** (U6, `fonts.rs`, `bmfont.rs`): `FontDb` is a plain struct with `&self` reads (`luna-ui` keeps it behind an `RwLock`); font bytes are fontique `Blob`s (shared `Arc`). `load(bytes)` sniffs TTF, OTF, TTC/OTC, WOFF and WOFF2 (decoded to SFNT with wuff) and BMFont text/binary descriptors, and returns one `FontId` per face; malformed data is an error and adds no face. Per face: `FontInfo` (family = name ID 1, style = name ID 2, weight and stretch from OS/2, every Unicode/Windows name string keyed by BCP-47 language, e.g. `en-US` where Godot says `en`, under Godot's key names), `glyph_index`, metrics ported from FreeType's scaled metrics (ascent ceiled, descent floored to whole pixels in 26.6 fixed point, underline from `post` as FreeType adjusts it; bitmap fonts: `base` and `lineHeight − base` scaled by size / native size, Godot's importer default). `FontSettings` per face: variation coordinates, OpenType features, embolden, transform, extra spacing (glyph, space, top, bottom), baseline offset; `derive(base)` makes a face sharing the data (Godot's font variation). Font stacks: `set_fallbacks` rejects any list through which a font would reach itself; `stack(id)` is the font then its fallbacks depth first, each once; `metrics(id, size)` is the maximum over the stack plus the font's top / bottom spacing, as Godot's `Font`. BMFont non-Unicode charsets are read as Latin-1 (the OEM code-page tables are not ported). Charmaps are read once per face into a sorted table on first use. Script fallbacks (U7): `set_script_fallbacks(script, fonts)` lists faces tried, per ISO 15924 script, for graphemes no face of a span's stack has (fallback packs on the web, system fonts natively); feature `system-fonts` (native; fontique with fontconfig opened at run time) adds `add_system_fallback(script, language)`, which loads fontique's first fallback family for the script and appends it. `ShapedText::missing_scripts()` names the scripts still drawn as hex boxes, so the owner knows which pack to fetch. Godot's priority of stack fallbacks by script and language support is not ported: stack fallbacks are tried in stack order.
- **Glyph runs** (X11, U6 `shape.rs`): a `Paragraph` collects spans (`add_text(text, TextStyle { font, size, features, language })`, `add_object(size, length, InlineAlign { object, line, baseline })` inserting U+FFFC; `set_direction(Auto | Ltr | Rtl)`; `set_bidi_override(ranges)`) and `shape(&db)` returns a `ShapedText` (`glyphs`, `runs`, `width`, `ascent`, `descent`, `chars`, `rtl`, `ellipsis`) for one line in visual order: `Glyph { cluster: Range<u32> (chars), span, font: Option<FontId>, id, size, advance, offset, count, repeat, flags }` with Godot's flags (RTL, virtual, elongation, soft / hard break, space, tab, punctuation, …) and `repeat` (drawn that many times: 0 for an unused kashida point, 3 for the periods of an ellipsis) and `Run { glyphs, chars, level, script }`. Shaping calls parley_engine's `Analyzer` and `Shaper` directly: luna picks the face per grapheme (the first of the span's stack that has every character; none → one hex-box glyph per character with `font: None`, the character code as `id` and Godot's box size), and shaping items split where the face changes, so each face's own features and variations reach only its glyphs (span features apply after the face's). Objects and bitmap text run through an empty placeholder face and are replaced by one object glyph (advance = object width; vertical alignment is line layout, U7) or by per-character bitmap glyphs with BMFont kerning; line layout places an object vertically by its `InlineAlign` (Godot's inline alignment: an object point on a line point, `offset[1]` = the object's top) and widens the line's ascent / descent to it. Post-processing as Godot: embolden adds `strength × size / 64` to each advance; above 20 px advances and x offsets round to whole pixels carrying the remainder (Godot's automatic subpixel rule); y offsets round; baseline offset shifts by a fraction of ascent + descent; glyph / space spacing goes on every glyph but the paragraph's last with an advance; transform only reaches rasterization (U8a). The engine drops newline glyphs; luna keeps one zero-advance glyph so every cluster has one. Invalidation: adding to a paragraph clears its shape; `FontDb` keeps a revision per face, bumped by `set_settings` and `set_fallbacks`; a paragraph records the revisions of every face in its stacks, and `is_stale(&db)` / `shape(&db)` reshape only when one changed. Accessibility text runs, carets, selection, hit tests, rich-text effects and drawing all read this one model.
- **BiDi and segmentation** (U7, `shape.rs`, `unicode.rs`, `structured.rs`): the paragraph direction is explicit or from the first strong character (left-to-right without one). Structured-text overrides (`structured_text(Uri | File | Email | List(sep) | Default, text)`, Godot's parsers; GDScript's is not ported) become directional isolates (LRI / RLI / FSI … PDI) inserted only into the text the analyzer sees; clusters map back to paragraph characters and the isolates keep splitting bidi runs when lines are reordered. In a right-to-left paragraph the override ranges therefore run right to left (Godot concatenates them left to right). Per character the paragraph keeps its bidi level and script; each line (`substr(&db, chars)`, Godot's substring without reshaping) applies rule L1 (trailing whitespace and isolates, whitespace before tabs, to the paragraph level) and L2 to its clusters; a soft hyphen ending a line gets the hyphen glyph of its face or of its stack. Graphemes, words and line breaks come from ICU4X (parley_engine's `Analysis` for shaping; `icu_segmenter` directly for `character_breaks`, `word_breaks` and kashida word ends); the string utilities (identifiers, letters, diacritics) are U8a's `strings.rs`. `word_breaks` takes no language (ICU4X picks dictionaries by script); Godot's `chars_per_line` variant is not ported.
- **Line layout** (U7, `line.rs`): break and justification flags are set when the paragraph is shaped, not lazily as in Godot: Godot's `update_breaks` (space / tab / punctuation / underscore / soft-hyphen flags, soft and hard breaks, a zero-width virtual soft break after every break opportunity that is not a space, e.g. between Thai words) then `update_justification_ops` (elongation on tatweels, a virtual tatweel with `repeat` 0 at the kashida point of every Arabic word by Godot's priority rules, a zero-width virtual space after words not ending at one). So `glyphs` always holds these zero-width virtual glyphs (the oracles assert the final state; Godot's intermediate state after breaks only is not observable). HarfRust's safe-to-insert-tatweel flag is not exposed by parley_engine, so kashidas go wherever the rules place them (as Godot with HarfBuzz < 5.1); `CONNECTED` is not set. `line_breaks(&db, widths, BreakFlags)` merges Godot's `get_line_breaks` and `get_line_breaks_adv`: widths are used per line, cycled and restarted after a hard break, with the former's adaptive / grapheme semantics and no `start` or `once`. `fit_to_width(width, JustifyFlags)` (kashida repeats, word-bound spaces, trim edge spaces, after last tab), `tab_align(stops)` and `overrun_trim(&db, width, OverrunFlags, ellipsis)` port Godot's; overrun removes the cut glyphs and inserts the ellipsis glyphs (virtual; `ellipsis` is their range, which justification leaves alone), so Godot's `CONSTRAIN_ELLIPSIS` and `JUSTIFICATION_AWARE` flags are gone and `layout` applies the same sequence. `layout(&db, &LineLayout { width, breaks, justify, overrun, ellipsis, max_lines, tab_stops })` ports `TextParagraph::_shape_lines` (justify unless the last line is skipped, enforce an ellipsis on the last of `max_lines`, trim lines that do not wrap) and returns only the visible lines. Visible characters: `visible_glyphs(lines, mode, visible, total)` returns the drawn repeats of every glyph for Godot's modes (after shaping, glyphs auto / LTR / RTL; `BeforeShaping` is the owner cutting the text before shaping); glyph modes count draws (repeats), where Godot's total counts glyph entries. Drop caps are rich text (U33); locale-aware case mapping is U8c's `to_upper` / `to_lower` / `to_title`.
- **Carets** (U7, `caret.rs`): `carets(pos)` (leading after the previous grapheme, trailing before the next: split at BiDi boundaries, as Godot's `CaretInfo`), `selection(start, end)` as x ranges, `hit_test_position(x)` → caret character, `hit_test_grapheme(x)` → glyph, `grapheme_bounds`, next / previous grapheme and character positions, `closest_character_pos`, `word_breaks(separators, skip)`, `dominant_direction`.
- **`TextBuffer`**: the editing model for LineEdit, TextEdit and CodeEdit: UTF-8 text with a line index and per-line paragraph caches, edit operations returning edited line ranges (`lines_edited_from`), multiple carets with selections, an operation-log undo with complex-operation grouping and versions (INV §7.2), search. The text blob is authoritative: edits splice it; an outside write of the blob rebuilds the buffer cache. Undo history lives in the `UiUndo` World resource.
- **Rich text**: a span / item document (text, images, tables, lists, indents, drop caps, rules, meta, effects) built by the push / pop API or the BBCode parser (INV §9.4, full tag table and literal fallbacks), laid out into paragraphs.
- **Rasterization** (U8a, `raster/`, `atlas.rs`): `rasterize(&db, &GlyphKey { font, glyph, size (physical, 1/64 px), subpixel, mode (gray, mono, LCD with RGB / BGR / vertical RGB / vertical BGR layout, MSDF), outline, sideways })` → `GlyphImage { format (coverage, LCD, colour, MSDF), width, height, data, left, top, scale }`. Embolden, transform, variations, hinting and the MSDF size / range are font settings (`FontSettings::hinting` none / light / normal, light by default as Godot; `msdf_size` 48, `msdf_pixel_range` 16), so the key holds none of them; the atlas re-rasterizes a glyph when `FontDb::revision` of its font changed. Outlines come from skrifa (hinting through its `HintingInstance`: light and normal smooth targets, TrueType interpreter or autohinter as FreeType picks), are moved to their subpixel bin, emboldened by a port of `FT_Outline_EmboldenXY` (strength = embolden × size / 16, growing right and up as FreeType), transformed by the font's `[xx, xy, yx, yy]` (slant: `[1, s, 0, 1]`) and filled with zeno. LCD is FreeType's unfiltered Harmony mode Godot ships with: three renders shifted by ±21/64 px along the subpixel axis; BGR layouts swap red and blue. Outlines are zeno strokes of radius outline / 4 px with round joins (Godot's `FT_Stroker` setting). Physical size = `physical_size(size, oversampling)` (oversampling clamped to 0.1–100 and quantized to 1/64 as Godot); `subpixel_position(positioning, size, x)` splits a pen x into the pixel and bin by the font's `SubpixelPositioning` (Godot's: automatic is 4 bins up to 16 px, 2 up to 20 px, 1 above; disabled, one half and one quarter fix them; shaping keeps fractional advances unless disabled or automatic above 20 px). Colour is chosen per glyph, not requested: any mode but MSDF yields a colour image when the font has sbix / CBDT bitmaps (PNG or BGRA, kept at the nearest strike with `scale` = size / strike ppem, placed as Skia) or a COLR glyph (COLRv0 / v1 through skrifa's `ColorPainter` into a CPU painter: solid, linear, two-point radial and sweep fills, glyph and box clips, transforms, layers with all 28 composite modes; palette 0, foreground white), premultiplied RGBA. Outline keys stroke the plain glyph. MSDF images are MTSDF (three channels plus true distance) from fdsm (feature `msdf`, default on) at `msdf_size` with `msdf_pixel_range` px of border, quantized × 256 as Godot; `scale` maps them to the requested size. `GlyphAtlas::new(page_size, max_pages)` packs images with etagere into page sets per format (coverage `R8`; colour and LCD `RGBA8`; MSDF `RGBA8`, one entry per glyph for every size) with a one-pixel transparent border, returns `AtlasGlyph { kind, page, format, uv, rect }`, reports `take_dirty()` rectangles for upload, and evicts whole pages: a glyph used since the last `next_frame()` is live, a full kind adds pages up to `max_pages`, then clears the least recently used page with no live glyph, else grows past the limit. U8c adds: `RasterMode::Mono` (coverage thresholded at half, Godot's antialiasing off; embedded gray bitmaps keep their levels), `FontSettings::force_autohinter` (skrifa's autohinter even for instructed fonts; no effect without hinting), `subpixel_positioning`, `embedded_bitmaps` (EBDT 1/2/4/8-bit strikes drawn as coverage at their exact ppem only, as FreeType; off by default, Godot's `disable_embedded_bitmaps`), `palette` (CPAL index, falling back to the first) and `palette_colors` (entry → sRGB RGBA, Godot's custom palette colours), Godot's x-shift for emboldened COLR glyphs (clip glyphs grow in place by embolden × size / 16 as HarfBuzz's synthetic bold, and the painting moves right by embolden × size / 64), and SVG-in-OpenType glyphs (`svg.rs`: the document holding the glyph is parsed by usvg, gzip included, and its `glyphN` element rendered with resvg in font units, y down from the origin, through the font transform and subpixel bin; tried after bitmaps and COLR). `GlyphKey::sideways` turns a glyph 90° clockwise about the pen (outlines rotated before filling, COLR and SVG through the device transform, bitmaps rotated) for sideways glyphs of vertical text. `test_text_server.cpp:737-870` are Godot's string utilities, not rasterization: `strings.rs` implements `is_valid_identifier` (UAX #31 with its ZWNJ / ZWJ contexts and recommended scripts), `is_valid_letter` (`Alphabetic`) and `strip_diacritics` (NFKD without combining marks) on ICU4X. Case mapping (U8c, Godot's `string_to_upper` / `_lower` / `_title`): `to_upper(text, language)`, `to_lower`, `to_title` with icu_casemap full mappings and the language's rules (Turkish dotted i, Greek accents, Dutch IJ); title case maps every UAX #29 word.
- **What parley lacks and luna-text adds**: ellipsis and trimming, kashida justification (tatweel insertion at Arabic joining positions, `test_text_server.cpp` values), tab stops, visible-character limits, max lines with ellipsis, structured BiDi overrides, multi-caret editing and undo (parley's `PlainEditor` is single-caret and unused), hex boxes for missing glyphs (drawn by `luna-ui` from a built-in 3 × 5 digit font), per-glyph transforms (rich-text effects), hyphenation (soft hyphens as Godot, and Knuth-Liang patterns: U8c's `Hyphenator::new(patterns, exceptions)` reads TeX patterns such as hyph-utf8's, with left / right minimums 2 / 3, and `TextStyle::hyphenation` gives a span one; shaping adds a zero-width virtual `SOFT_HYPHEN | BREAK_SOFT` glyph after each cluster ending at a point, so line breaking treats it as a soft hyphen; a shown hyphen is the face's soft hyphen glyph, else its hyphen-minus; Godot has no patterns, so none ship), vertical text (below). Graphite shaping is not supported (no Rust implementation).
- **Vertical text** (U8c, `shape.rs`): `Paragraph::set_orientation(Orientation::Vertical)` lays lines top to bottom. Per grapheme, UAX #50 (`VerticalOrientation` of the first character) decides: `U`, `Tu` and `Tr` stand upright, shaped with `vert` alternates, with HarfBuzz's vertical metrics (advance from `vmtx`, else the em; vertical origin from `VORG`, else top side bearing plus the glyph's top, else the ascent; `vmtx` variations are not applied) and offsets `[−h advance / 2, origin]` from the pen on the line's axis, rounded as Godot rounds vertical text (no embolden advance); `R` characters (Latin, Arabic, …) are shaped horizontally and flagged `SIDEWAYS`: their advance runs down the line, offsets turn clockwise and the baseline sits so the em box is centred on the axis. Godot shapes everything top to bottom with HarfBuzz and has no sideways runs. Extents across the line are half the horizontal advance per upright glyph (Godot's) and half the em box per sideways one; objects advance by their height and align their width by `InlineAlign`; hex boxes advance by their height. Everything downstream is unchanged and reads along the line: advances, widths, `line_breaks`, justification, overrun, carets (`x` down the line, `y` and `height` across it), selection ranges and hit tests; `ShapedText::orientation` says which. Inserted glyphs (ellipsis, spaces, shown hyphens) are placed upright or sideways by the same rule, without `vert`.
- **Fonts on each target**: Open Sans SemiBold compiled in everywhere (§7). Native: system fallback through fontique, and Godot's `SystemFont` as `FontDb::load_system_font(names, weight, stretch, italic)` (feature `system-fonts`, U8c): the first of the names (family names or CSS generic families) fontique knows, its face chosen by Godot's score (family name 80, weight and stretch up to 20 each, slant 30), and a variable face that does not score 150 gets `wght` / `wdth` / `ital` set; `None` lets the owner fall back to its bundled fonts. `FontInfo::italic` is new. Web: `query_local_font(names, weight, stretch, italic)` (wasm32, async) reads the browser's `queryLocalFonts` where the page may, scores the faces of each matching family the same way and returns the file and face index for `FontDb::load`, else `None`. Web: fallback packs fetched with `luna-platform` asset IO on demand when shaping meets a script without a font (`fonts/fallback/manifest.json` → Noto Sans Arabic, Hebrew, Thai, Devanagari, …; optional `noto-cjk` and `noto-emoji` COLRv1 packs, several MB, never in the base bundle); affected paragraphs reshape when a pack arrives. The same packs serve native machines lacking a script. Test fonts (Inter, Noto Sans Hebrew, Noto Sans Thai, Vazirmatn; OFL, with their licence files) are copied from Godot's `thirdparty/fonts` into `crates/luna-text/tests/fonts` as tickets need them (U6: Inter and Noto Sans Hebrew; U7: Noto Sans Thai and Vazirmatn; U8b: `cjk_subset.ttf`, four ideographs of Godot's Droid Sans Fallback (Apache 2.0), and `emoji_subset.ttf`, two Noto Color Emoji bitmaps, cut by `make_fixtures.py` from files outside the repository); `make_fixtures.py` there regenerates the small TTF / OTF / WOFF / TTC subsets, a one-glyph variable font, the BMFont descriptors and the placeholder face from them. Font tests run natively and under `wasm-bindgen-test` (fonts are `include_bytes!`).
- **wasm size**: ICU4X dictionary data (needed for Thai, Lao, Khmer, Burmese and CJK word and line breaking) is feature `icu-dictionary` (parley_engine's `complex-scripts`; luna's own word segmenter switches with it). Measured on the release wasm32 `line_breaks` test binary: 5.8 MB with it, 2.7 MB without, so the dictionaries cost about 3.1 MB. It is a default feature (native); web builds turn default features off and lose dictionary breaking (Thai, Lao, Khmer and Burmese then break only at spaces, Chinese and Japanese words are single ideographs; ideographs still break per UAX #14). Cargo has no per-target default features, so U8c adds a loadable pack instead: `load_dictionary_pack(blob)` takes an ICU4X blob exported by `icu4x-datagen --format blob` with the `SegmenterBreak*` and `SegmenterDictionary*` markers (`--segmenter-models` picks the dictionaries: `thaidict` alone is 179 KB) and builds dictionary line and word segmenters from it, shared by every thread; the word segmenter replaces the compiled one, and its line breaks are added to the analysis's (parley_engine's analyzer takes no provider). Paragraphs shaped before go stale. The pack is fetched like a font pack; a malformed blob changes nothing.

- **Text in the UI** (U8b, `luna-ui` `text.rs`, `draw/glyphs.rs`). **Font entities**: `UiFont { base, face, oversampling, embolden, transform, spacing [glyph, space, top, bottom], baseline_offset, msdf_pixel_range, msdf_size, antialiasing (none, gray, LCD), hinting, subpixel, msdf, force_autohinter, embedded_bitmaps }` (Godot's FontFile / FontVariation defaults) with blobs `font_data` (the file; `face` picks a collection's face), `fallbacks` (font entities as `u64`), `scripts` (ISO 15924 tags: the font is the script fallback for them, i.e. a font pack), `variations` and `features` (8-byte tag + value records). A font with `base` is a variation: a derived face of its base with its own settings. A face that changes data or base is loaded again (the old face stays in the `FontDb`, which cannot unload); settings, fallbacks and script fallbacks are applied only when they differ, so other fonts' paragraphs stay shaped. A file that does not load is logged and its users fall back. `spawn_font`, `set_fallbacks`, `set_scripts` are the Rust helpers; other callers set the blobs. System fonts (`source: system`) are not entities yet. **Labels**: kind `label` (Godot's mouse filter ignore and vertical shrink-centre) with `UiLabel { settings, h_align (left, centre, right; left and right swap under RTL layout, offsets truncated as Godot), autowrap, overrun, text_direction (auto, ltr, rtl, inherited = the node's layout direction), clip_text, auto_translate }` and blob `text` (`text::set_text`); `UiLabelSettings { font, font_color, font_size, line_spacing, paragraph_spacing }` is Godot's LabelSettings. Without settings the label uses the default theme's values (size 16, colour (0.875, 0.875, 0.875), line spacing 3) and `UiSettings::default_font`, else Open Sans SemiBold, compiled into `luna-ui` (`assets/fonts`, OFL). **Locale**: `UiSettings::locale` (`text::set_locale`) is every paragraph's shaping language, picks the catalog, and makes the layout right to left as §3.7 says. **Translation**: `UiTranslation { locale }` entities with blob `translations` (`message\0translation\0` pairs; `spawn_translation`); a label with `auto_translate` (default on) shows the translation from the catalog of its exact locale, else of a locale with the same language (`fr_CA` → `fr`), else its text. Godot's inherited `auto_translate_mode` per node is a per-label flag here. **Drawing**: a label's own primitives come before its `draw` blob's. `draw::glyphs` lays the label out at its width with its overrun, places each glyph's repeats from the pen at the line's baseline (line top + ascent grown to the font height), rasterizes through one `luna_text::GlyphAtlas` (1024² pages, 8 per kind before LRU clearing) at `physical_size(size, oversampling)` with oversampling = `UiFont::oversampling` when set, else the root's scale, and the subpixel bin of the physical pen x; the glyph rect is the atlas rect / oversampling, y rounded on physical pixels. Coverage → `GlyphGray`, LCD → `GlyphLcd` (RGB), MSDF → `GlyphMsdf` (pixel range from the font), colour → `Image` modulated by the text colour's alpha only (Godot). Atlas pages are `RenderUi` textures (ids shared with image textures); `take_dirty` rectangles are copied into them and listed in `UiChanges::textures`, so the renderer uploads only those: coverage expands to white RGBA (4 × the bytes; the renderer has no R8 UI textures), colour texels are un-premultiplied (UI images are straight alpha). No renderer change was needed. A cleared page repaints every label. Glyphs without a face (`font: None`, not virtual, not an object) draw Godot's hex box (`draw_hex_code_box`: a frame and the code in two rows of seven-segment digits, `round(size / 15)` px strokes) as unsmoothed box primitives. Repaints: the label's `UiLabel` or `text` change, a change of its width or layout direction (a label that only moves keeps its primitives), and every label on font, settings, catalog, `UiSettings` or `UiRoot` changes. Not yet (U14): clip text, outlines and shadows, BMFont glyphs (their pages are textures, not rasterized), vertical alignment.

## 9. Rendering

### 9.1 Flow

`ui.paint` rebuilds the draw list of each node whose look changed (style, state, rect, text, modulate, custom draw blob) into the primitive pool; `ui.upload` writes changed pool ranges, rebuilt order lists, clip and transform buffers and atlas dirty rectangles through `Renderer::device()`, and publishes `RenderUi { roots: [{ root, target, size_px, linear, batches: [UiBatch { blend, material, texture_group, first, count }] }], buffers, atlases }`. The renderer records one `ui` pass per screen-target root group and one per offscreen root. Painting is parallel per dirty node.

**As built (U3).** One system, `luna.ui.draw` (`PostUpdate`, after layout, only while a `Renderer` resource exists), reads change logs: nodes whose `draw` blob changed, and nodes using a texture that moved, are painted again; any change to `UiNode`, `UiCanvas`, `UiGlobal`, `UiModulate`, `UiRoot`, `UiRect`, `UiMaterial` or `UiSettings`, or any repaint, re-walks the screen and window roots (`shortcut`: a full O(nodes) walk, cheap next to layout) and compares the new order list, batches, clip entries and transform entries with the published ones. `RenderUi` (a `luna-renderer` type, World data) holds the CPU pool (`prims`, `xforms`, `clips`, `order`, `batches`, `textures`) and `UiChanges` (changed prim and entry ranges, order / clip flags, written texture rectangles); the renderer owns the GPU copies, uploads only `UiChanges` (everything on its first frame), writes `UiUploadStats { uploaded_bytes, draws }` back, and records one `ui` pass over `output` for all screen and window roots, sorted by `layer`. Painting is sequential. Offscreen and world-panel roots are not drawn yet (U3b).

### 9.2 Primitives

One storage buffer of fixed 96-byte instances, slot-allocated per node (a node owns a run; a run that grows is moved):

| Field | Type | Use |
|---|---|---|
| `rect` | vec4<f32> | x, y, w, h in root logical units, before `xform` |
| `p0`, `p1` | vec4<f32> | kind data: corner radii, border widths, UV rect, nine-patch margins, triangle vertices, gradient points |
| `c0`, `c1`, `c2` | vec2<u32> | colours as packed RGBA16F (fill, border / gradient end, shadow / third vertex) |
| `kind_flags` | u32 | kind (box, shadow, nine_patch, image, glyph_gray, glyph_color, glyph_msdf, glyph_lcd, triangle, line, gradient_linear / radial / conic, hsv_wheel, ok_rect, …) and flags (AA, draw center, tile modes, transpose, snap) |
| `texture` | u32 | bindless slot, or portable slot / atlas layer |
| `clip`, `xform`, `extra` | u32 | clip entry, transform entry (0 = identity), kind extra (corner detail, AA px, shadow size, MSDF range) |

Every Godot `draw_*` primitive has a kind: rect (filled or outlined), line and dashed line, polyline and multiline with AA feather, polygon and coloured polygon, circle, arc, texture rect and region (tile, transpose, modulate), nine-patch, string and multiline string with outline, char, MSDF and LCD texture rects, primitives (points, lines, triangles). Polylines, polygons and arcs are tessellated on the CPU (`luna-ui`) into triangle primitives with feathered edges, Godot's AA approach.

**As built (U3).** `UiPrim` (`luna-renderer`) has the fields above plus a spare word `extra2`; positions are in the node's space (or a custom transform's) and `xform` names a **transform entry** `UiXform { axes, origin, flags, clip, modulate }`: the node's root-space affine (origin snapped), its modulate times self-modulate, its texture filter and repeat mode and blend mode, and its clip entry. So a transform, modulate, clip or material change rewrites 48-byte entries, never primitives; `UiPrim::clip` overrides the entry's clip when nonzero (for widgets clipping a part). Kinds built: `Box` (per-corner radii, per-side borders, draw centre, analytic AA), `Shadow` (linear falloff over its size), `NinePatch` (Godot's axis modes), `Image` (also colour glyphs), `GlyphGray` (texture alpha as coverage), `GlyphMsdf` (Godot's formula), `GlyphLcd`, `Triangle`, `Line`, `GradientLinear` / `Radial` / `Conic` (two colours). `hsv_wheel` and `ok_rect` come with the colour picker (U38). Polygonised corners, skew and border blend came with style boxes as the kind `StyleBox` (U4, §7). Rects and circles are analytic boxes, not Godot's tessellated rect and 64-gon: outlines are box borders straddling the edge (a width of −1 is a one-pixel border inside), and anti-aliasing is analytic, not Godot's grown feather. Triangles are rasterised from their three vertices (corners 3–5 collapse); their anti-aliasing is Godot's CPU feather strips, so there are no per-edge feather flags.

### 9.3 Order and batches

- **Order list** (`array<u32>` per root) = Godot's draw order (INV §2.1, RES §2.1): pre-order with z buckets (−4096..4096, `z_relative`), `show_behind_parent` drawn before the parent, a node's own primitives (style box, custom `draw` blob, content) before its children; nodes with accumulated alpha < 0.007 and clip rectangles < 0.5 px are skipped. Rebuilt only when order inputs change.
- **Batches** are runs of the order list with the same blend mode, material and texture group. Bindless: every texture has a global slot, so textures never break a batch. Portable (WebGPU): the four atlas arrays are always bound, plus up to 8 loose textures (large images, render targets); the 9th distinct loose texture starts a new batch.
- **Commands**: per batch one `Draw { vertex_count: 6 × count }`; the vertex shader maps `vertex_index / 6` through the order list to a primitive. A root records: one pipeline per blend / material change, one bind group per texture group, one draw per batch. The command count depends on batches, never on widgets; an unchanged frame uploads nothing (both tested, §12).
- **As built (U3).** All roots' order lists are one array; a batch is `UiBatch { first, count, blend, constant, textures: [u32; 8], scale }` and its `Draw` passes the batch index as `first_instance`, which the shader uses to read the batch's texture ids and root scale. Both paths bind a texture group of 8 `texture_2d` (atlas pages count as one texture each; unused slots hold a 1 × 1 placeholder), so on the bindless path too a 9th distinct texture starts a batch: per-primitive global texture slots would need the slot of each texture before its primitives are uploaded, which the bindless binder only assigns while recording. Batches break on blend mode, custom material (U3c), LCD text colour and texture-group overflow. Tested: 1 and 10 000 nodes record the same commands; an unchanged frame paints 0 nodes and uploads 0 bytes; one changed node uploads only its primitives.

### 9.4 Shader

`ui.wgsl`, written once in portable form; the bindless variant comes from the renderer's existing transform. The vertex stage pulls the primitive, expands the quad by the AA feather and shadow, applies `xform`, snaps to physical pixels and emits local coordinates. The fragment stage evaluates the kind: rounded-box SDF with per-side borders, per-corner radii, polygonised corners and border blend; shadow falloff; nine-patch axis modes; images; glyph coverage tinted, colour glyphs, MSDF (Godot `canvas.glsl:606-626` with outline); triangles with per-edge feather flags; gradients and colour-picker programs. Coverage is multiplied by the clip SDF; output is premultiplied.

As built (U3): the shader is `UI` in `shaders.rs` (with the prelude); storage buffers are `array<vec4u>` / `array<u32>` so the bindless variant reuses existing global arrays. Pixel snapping is done on the CPU: an axis-aligned node's transform origin is rounded to physical pixels when `UiSettings::snap_controls_to_pixels`. Halves are decoded by hand (`unpack2x16float` needs a capability some validators lack). Multiply outputs `1 − a + rgb·a` so coverage fades to "no change"; disabled outputs straight colour.

### 9.5 Blend modes, textures, clipping

- **Blend modes** (Godot CanvasItemMaterial): mix (premultiplied over), add, subtract, multiply, premultiplied alpha, disabled. LCD subpixel glyphs use a constant blend colour per text colour (Godot's portable trick), one batch per text colour run.
- **Textures**: texture entities get GPU textures on demand. Small images (≤ 256 px, icons, SVG rasters) go into the image atlas; larger ones and render targets are loose textures. Four samplers (nearest / linear × clamp / repeat, plus mirror) cover Godot's texture filter and repeat modes.
  As built (U3): atlas pages are 1024 × 1024 RGBA8 with shelf packing; an image that changes size moves and leaves its old spot unused (no eviction or repacking yet). There are no samplers: the shader reads texels with `textureLoad` and filters by hand (nearest or bilinear on premultiplied texels; clamp, repeat or mirror inside the image's own atlas rect, so nothing bleeds), because the bindless global texture arrays are unfilterable. No mipmaps (Godot's `*_WITH_MIPMAPS` filters act as their plain filter). `UiCanvas::texture_filter` (0 inherit, 1 nearest, 2 linear, 3–6 by parity) and `texture_repeat` (0 inherit, 1 disabled, 2 enabled, 3 mirror) inherit down the tree from linear / disabled at the root.
- **Clipping**: `clip_contents` adds a clip entry (rounded or plain rectangle + transform + parent clip); nested axis-aligned clips are intersected on the CPU into one entry, others chain (the shader walks up to 4 levels). No scissors, so clips never break batches and rotated clips clip exactly (Godot clips to the AABB). `clip_children` (only / and draw) renders the subtree into a transient target in an earlier pass and composites it with the parent's alpha (U3b). As built (U3): clip entries are `UiClip { axes, origin, size, radii, parent, px_per_unit }` (radii stay 0 until style boxes clip rounded), entry 0 is no clip, and a clipping node is clipped by its own rect too (Godot).

### 9.6 Colour space (ADR 0008)

UI blends in sRGB-encoded space, like Godot without HDR 2D and like every UI designer's tools. Impact:

| Part | Change |
|---|---|
| `tonemap` | writes encoded values into `output: Rgba8Unorm` (encode in the shader) instead of `Rgba8UnormSrgb` |
| debug overlay | blends in encoded space: colours interpolate and shade linearly, the fragment shader encodes (tests keep their tolerances) |
| `present` | sRGB surface: decode in the shader (the hardware re-encodes); non-sRGB surface: plain copy (today's rule inverted) |
| `render.screenshot`, `read_frame` | bytes unchanged in meaning (encoded RGBA8) |
| `ui` pass | `Load` on `output`, blends directly; theme colours are already encoded |
| offscreen UI targets | `Rgba8Unorm` encoded; usable as material textures directly (materials already decode base colour in the shader) and as UI images |
| HDR option | a root with `LINEAR_HDR` renders into `Rgba16Float` with linearised colours and is composited onto `output` with encoding (Godot `use_hdr_2d`, U3b) |

### 9.7 UI in render targets

- **Offscreen roots** (`UiRoot { kind: offscreen, target }`): rendered in passes declared before the scene passes, so the scene samples them in the same frame.
- **SubViewportContainer** draws an offscreen root's texture as an image primitive and forwards input with its transform (stretch and shrink as INV §3.11). It hosts UI roots only; a 3D scene inside a sub-viewport needs renderer multi-view (not in this map).
- **World-space UI**: `UiWorldPanel { root, size: [f32; 2] }` on an entity with `Transform` + `MeshInstance` (a quad); the renderer exposes the root's target as a material texture (`RenderAssets::add_render_target_texture`: a bindless slot, or on the portable path a `CopyTextureToTexture` into the material array layer each frame it changed). Pointer input: `luna.ui` intersects the camera ray with the panel plane, maps to UV and root coordinates and routes the event to that root.

### 9.8 Custom drawing

Any node may carry a `draw` blob: a sequence of `UiDrawCmd` records (`op: u16, words: u16`, then `f32` / `u32` data), covering the Godot `draw_*` set and `draw_set_transform`. It is painted after the node's style box and before its children (Godot `_draw` order) and re-painted when the blob changes. Hot-module widgets draw this way; built-in heavy widgets (GraphEdit connections on their own part layer between grid and nodes, colour-picker shapes and gradients, minimap) emit primitives in Rust. Custom materials: a `UiMaterial` entity holds a WGSL fragment function body compiled into a variant of the UI pipeline; a node using it breaks the batch (U3c).

As built (U3): the blob is `luna-ui::draw`, built in Rust with `luna_ui::draw::DrawList` and set with `draw::set_draw`. Ops: `set_transform`, `rect`, `line`, `dashed_line`, `polyline` (one colour or one per point), `multiline`, `polygon` (colours, texture coordinates 0..1, texture), `primitive`, `circle`, `arc`, `texture`, `texture_rect`, `texture_rect_region`, `msdf_texture_rect_region`, `lcd_texture_rect_region`, plus luna's `rounded_box`, `shadow`, `nine_patch`, `gradient` and `glyph`, and `style_box` (U4). A texture is the entity's bits in two words; a missing texture draws nothing. Not yet: `draw_ellipse` and `draw_ellipse_arc`, text (`draw_string`, `draw_char`; U8b draws label text, not draw ops), `draw_mesh`, `draw_multimesh`, `draw_animation_slice`. Primitives the node's own content and style box emit join the blob's when those tickets land; today a node's primitives are its blob's.

As built (U3c): a material's custom fragment function is the blob `luna-ui::wgsl` on the `UiMaterial` entity (`draw::set_wgsl`), the UTF-8 WGSL body of `fn ui_material(f: UiFragment) -> vec4f`. `UiFragment { color, uv, local, root, pixel }`: `color` is what the default material draws (premultiplied, after modulate, before clipping); `uv` runs 0..1 across the primitive's rect; `local`, `root` and `pixel` are the position in the primitive's space, in root units and in target pixels. The result is premultiplied; clipping and the blend-mode output adjustment (multiply, disabled) apply after it, so a material cannot draw outside its clip. Godot's `TIME`, `SCREEN_TEXTURE`, uniforms and the vertex function are not built. The walk publishes `RenderUi::materials` (entity bits → body) for the materials drawn nodes use and tags each batch with `UiBatch::material`; subpixel glyphs keep the default material. The renderer compiles each new or changed body once into a variant of the UI shader (the function is placed first, so line `n` of the body is line `n + 1` of an error), with one pipeline per blend mode sharing the default pipeline layout. Every body is first parsed and validated with naga against the portable form, so errors are the same on WebGPU, Vulkan and the null backend, and the browser (which reports shader errors only asynchronously) never receives an invalid module. A body that does not compile is listed in `RenderUi::material_errors`; its batches draw with the default material. `luna.ui.draw` copies each error, once, into the material's blob `luna-ui::wgsl_error` and logs a warning; the blob becomes empty when the body compiles. A material is compiled only while a drawn node uses it, and its error is cleared when no node does. Tested: batches split only around material changes (null backend); a broken body gets its error, draws with the default and loses the error when fixed; goldens of a uv material, a broken one and an additive one on WebGPU, WebGPU with binding arrays and Vulkan.

### 9.9 HiDPI

Layout in logical units; `UiRoot.scale` = platform scale factor (watched for changes) × content-scale factor; glyphs, SVG icons and SDF feathers are rastered at physical size; snapping rounds to physical pixels; `UiSettings` can force scale 1 (tests do).

### 9.10 RHI and renderer additions

| Where | Addition | Why |
|---|---|---|
| `luna-rhi` | `BlendMode::Subtract` (reverse subtract, factors one / one, colour and alpha: premultiplied source), `BlendMode::Multiply` (dst colour, zero; alpha dst alpha, zero), `BlendMode::Constant` (constant, one minus src colour; alpha one, one minus src alpha) + `Command::SetBlendConstant([f32; 4])` (render passes only; the constant is zero at the start of every render pass) | Godot canvas blend modes; LCD text |
| `luna-rhi` | `Command::CopyTextureToTexture { src: TextureRegion, dst: TextureRegion }` (equal sizes, same format, outside passes; WebGPU `copyTextureToTexture`, `vkCmdCopyImage2`) | render-target textures on the portable material path |
| `luna-renderer` | encoded output, present decode, `RenderUi` + `ui` passes, render-target material textures | §9.6, §9.7 |
| not needed | scissor / viewport commands, stencil, MSAA, dual-source blending | clipping is in the shader, AA is analytic; Godot's `msaa_2d` is replaced by analytic AA (recorded deviation) |

## 10. Accessibility

- **Native**: `luna-platform` owns an `accesskit_winit` 0.34 adapter on the main window. Activation sets `A11yActive`; `luna.ui`'s `ui.a11y` system then builds `TreeUpdate`s from change logs (`UiNode`, `UiGlobal`, `UiState`, kind components, `text` / `a11y_name` / `a11y_description` blobs) at most once per frame, only while active, and `luna::run` hands them to the adapter. `NodeId = Entity::to_bits()`; list items, tree items, tabs and menu items are entities and get their own nodes; text fields expose text runs (character positions, widths, word starts) from luna-text's glyph model.
- **Roles, names, values, actions** per kind come from the kind definitions (`UiKindDef` after R11-29) and the per-widget table INV §14.6; each widget ticket delivers its rows. `UiA11y` overrides role and live mode; relations (labelled by, described by, controls, flows to) are an entity-list blob.
- **Actions** arrive as input events (`accessibility` cause) and are routed: click → press, focus, blur, set value, increment / decrement, scroll into view, set text selection, replace selected text, expand / collapse, show context menu.
- **Announcements**: `luna_ui::announce(world, text, polite)` and live regions.
- **Web**: no AccessKit adapter exists; v1 ships the text bridge (U0) and an `aria-live` region fed by announcements and focus changes (role + name of the new focus owner). A mirrored-DOM adapter is not in this map.
- The AccessKit-shaped view is also the test surface (`UiTestApp::a11y_tree()`) and what `ui.tree` returns.

## 11. Agent and C surface

### 11.1 Capabilities

Ids follow `docs/design/mcp.md` (`ui.<verb>` or `ui.<group>.<verb>`); keywords include Godot class names so agents can search with Godot vocabulary. Groups disclose progressively: an agent finds `ui.tree` and `ui.find` first, the rest by search.

| Id | Effects | Purpose |
|---|---|---|
| `ui.tree` | read-only | subtree of a root or node (paged, flat pre-order): entity, kind, depth, parent, rect, visible, child count (U1); name, role, text and state join with their tickets |
| `ui.find` | read-only | nodes by `name`, text substring, kind, role, or under a root; returns entities and rects |
| `ui.get`, `ui.set` | read-only, mutating | a node's components and blobs as JSON (reflection; blobs as strings or arrays) |
| `ui.spawn`, `ui.despawn`, `ui.reparent` | mutating, destructive, mutating | build and edit trees by kind |
| `ui.text.get`, `ui.text.set` | read-only, mutating | the `text` blob through the widget API (events as for programmatic changes) |
| `ui.events` | read-only | event log since a cursor (§4.6) |
| `ui.focus.get`, `ui.focus.set` | read-only, mutating | focus owner per window |
| `ui.input.click`, `.move`, `.drag`, `.scroll`, `.key`, `.type`, `.action`, `.touch`, `.ime` | mutating | synthetic input queued for the next routing pass; `click` / `drag` take an entity (its centre) or a point; results return `queued`, effects show in `ui.events` after a frame |
| `ui.screenshot` | read-only | the renderer's frame readback, cropped to a node's global rect rounded out to whole pixels, written as a PNG file (native only, like `render.screenshot`; web PNG bytes through async readback are not built) |
| `ui.theme.list`, `.get`, `.set`, `.resolve` | read-only / mutating | themes, items, overrides, cascade answer for a node |
| `ui.window.list`, `.popup`, `.close` | read-only / mutating | overlays and their stacking |
| `ui.layout.explain` | read-only | why a node has its rect: placement inputs, measure, arranger, slot, rounding |
| `ui.stats` | read-only | nodes, measured / arranged / painted nodes, shaped paragraphs, primitives, uploaded bytes, batches, draws, atlas pages, ms per phase; grouped by phase (`{"layout": {…}, "draw": {…}}`; `draw` as of U3: painted and drawn nodes, primitives, batches, draws, uploaded bytes, atlas pages, loose textures) |
| `ui.settings.get`, `.set` | read-only / mutating | `UiSettings` |
| per family | — | delivered by widget tickets: `ui.button.press`, `ui.range.set`, `ui.list.select`, `ui.tree.select`, `ui.tree.edit`, `ui.menu.activate`, `ui.tab.select`, `ui.text_edit.caret`, `ui.text_edit.undo`, `ui.rich.append`, `ui.graph.connect`, `ui.color.set`, `ui.file_dialog.navigate`, … |

### 11.2 C API

- Generic: `luna_blob_register`, `luna_blob_get` (pointer and length, so no `luna_blob_len`), `luna_blob_set`, `luna_events_register`, `luna_events_channel`, `luna_events_describe`, `luna_events_read`, `luna_events_send`.
- UI: `luna_ui_add_module`, `luna_ui_spawn(app, kind, kind_len, parent, props_json, len, *out)` (parent 0 = screen root), `luna_ui_attach(app, node, parent, before)` and `luna_ui_detach` (deprecated: `luna_entity_attach` / `_detach` do the same, `luna_entity_despawn` despawns a subtree), `luna_ui_text_get`, `luna_ui_text_set`, `luna_ui_find(app, query_json, len, LunaBuf *out)`, `luna_ui_input(app, const LunaUiInput*)`, `luna_ui_focus_get`, `luna_ui_focus_set`, `luna_ui_rect(app, e, LunaUiRect*)` (`position`, `size` in the parent, root-space `xform`), `luna_ui_press`, `luna_ui_set_value`, `luna_ui_set_value_silent`; `LunaUiEvent` matches the event record. Widget families add `luna_ui_<family>_*` functions for their hot paths; everything else goes through `luna_capability_invoke`.
- After R11-29 the `luna_ui_*` functions are typed wrappers generated from the API table `luna.ui.api.v1`, which every module (static, native, wasm) calls the same way; widget tickets add their entries to that table, not hand-written C. Tree edits use the core `luna_entity_attach` / `_detach`; statuses follow the one table of paradigm §15.3.

### 11.3 Hot modules and scripts

Queries over UI components (by name through reflection), tree edits (the core `attach` / `detach` host functions and deferred despawn, which takes the subtree; spawning a kind through the `luna.ui.api.v1` entry after R11-29), new kinds as `UiKindDef` entities (R11-29), reads of UI data and events inside their own systems' chunks (R11-15), `blob_id` / `blob_get` (invoke) / `blob_set` (deferred, also in `run_chunk`), `events_read` (invoke) / `events_send`, custom drawing through the `draw` blob, own capabilities. Scripts use the same through the C API or the hot-module ABI.

## 12. Testing

- **`luna_ui::testing::UiTestApp`**: a headless App with `luna.ui`, no renderer by default, a mock platform (window 1920 × 1080, scale 1, in-memory clipboard and primary selection), the default theme at scale 1 and Open Sans, mirroring Godot's test harness (INV "Sources and conventions"). Helpers equal to Godot's `SEND_GUI_*`: `mouse_button`, `mouse_motion`, `double_click`, `key`, `action`, `touch`, `text`, `ime_preedit`, `ime_commit`; `step()`; `events()` and `assert_events!` (Godot's `SIGNAL_CHECK`: ordered kinds with arguments); `a11y_tree()`.
- As built (U2): `UiTestApp::new()` (1920 × 1080, scale 1; no mock platform or theme yet), `spawn`, `step`, `get` / `get_mut` / `place`, `position`, `size`, `events()` (every unread record), `take(kinds)`; `assert_events!(ui, "kind", [sources])` (exact list, `[]` for none, Godot's `SIGNAL_CHECK` / `SIGNAL_CHECK_FALSE`) and `assert_events!(ui, [("kind", source), …])` (order across kinds). Input helpers arrive with routing (U9, U10).
- **Godot oracles**: each ticket ports every case of the Godot tests it lists with the same inputs and expected values (exact integer rects for layout, glyph flags and break arrays for text, event lists for interaction). Test names describe the behaviour; the Godot-case → Rust-test mapping goes into the ticket's Resolution comment, not into code (conventions). Where Godot has no test, the ticket writes tests from the cited INV section (event-order tables, formulas, defaults).
- **Pixel tests** per backend (wgpu, wgpu with binding arrays, Vulkan; on the dev GPU and lavapipe; Vulkan validation errors fail): golden images per primitive kind, style box configuration, text mode (gray, LCD, MSDF, colour) and blend mode, with a tolerance of 2 levels on at most 0.5 % of pixels; bindless equals portable.
- **Null-backend command tests**: 1 and 10 000 widgets record the same commands; an unchanged frame uploads 0 bytes and paints 0 nodes; one label change uploads only that label's primitives.
- **Browser smoke** (`browser_smoke.py`, extended by U41): the UI scene renders (pixel probe on a button), `ui.input.click` produces `pressed`, real key events typed into a line edit through CDP change its text, an IME composition through CDP `Input.imeSetComposition` commits, a `paste` event pastes.
- **Fuzzing** (cargo-fuzz, native, 10 minutes per target in each owning ticket's acceptance; proptest variants in unit tests): `text_buffer_ops` (random edits, caret moves, multi-caret, undo / redo: valid UTF-8, carets on grapheme boundaries, undo then redo is identity, line index consistent), `ime_sequences`, `paragraph_layout` (random text and widths: clusters cover the text, line ranges monotonic, no panic), `bbcode_parse`, `layout_tree` (random trees and placements: finite rects, children inside non-overflowing containers, results equal across thread counts).
- **Performance budgets** (release build on the dev machine; `crates/luna-ui/benches/ui_bench.rs` and the `ui_bench` demo scene; asserted by an `#[ignore]` release test run in acceptance, reported by `ui.stats`). Scene: 10 000 widgets (4 000 labels, 3 000 buttons, 1 000 line edits, 1 000 sliders, 1 000 containers).

| Measure | Budget |
|---|---|
| cold build: spawn to first published draw data (shaping dominated) | ≤ 50 ms |
| steady frame, nothing changed (UI CPU, all systems) | ≤ 0.2 ms, 0 bytes uploaded |
| one label's text changed | ≤ 0.3 ms |
| window resize, full relayout | ≤ 6 ms with the thread pool, ≤ 10 ms on one thread |
| pointer motion across buttons | ≤ 0.1 ms per event |
| batches for the scene | ≤ 3 bindless, ≤ 8 portable; commands independent of widget count |

## 13. Implementation tickets

Slice ids follow INV §16, re-cut for luna: U2a, U3a, U3b, U3c, U8a, U8b and U41 are new; U8 is split into U8a / U8b; U40 moves forward as a foundation; each widget ticket delivers its own capabilities, C functions, accessibility rows and event-order tests (R6.4). Every ticket: TDD, its Godot tests ported, `cargo test --workspace`, clippy and fmt clean, wasm32 builds of the crates it touches, this document updated where it differs. U0 (platform services, #62) is in progress separately.

| Id | Ticket | Contents | Depends on | Crates / files touched | Godot tests to port | Acceptance |
|---|---|---|---|---|---|---|
| U2a | ECS blobs and event channels | Blob registration, storage, despawn, change logs, `Commands::set_blob`; event channels (§4.1) with cursors, bounds, payloads, chunk-ordered parallel sends; host functions `blob_*`, `events_*`; C `luna_blob_*`, `luna_events_*`; `ecs.events`, blobs in `ecs.get` / `ecs.spawn`; Miri | — | luna-ecs, luna-app, luna-abi, luna-capi (+ header), luna-example-hot-counter | — | blob freed with entity; reader behind bound gets `Missed`; log identical at 1 and 8 threads; hot module (native and wasm) reads events and blobs; C smoke |
| U3a | RHI blend and copy additions, encoded frame output | §9.10 RHI rows; conformance checks per backend; tonemap encodes, output `Rgba8Unorm`, present decode, overlay and screenshot adjusted | — | luna-rhi, luna-renderer | — | conformance passes on null, wgpu, wgpu-extended, Vulkan; existing renderer GPU tests pass; screenshot of the demo unchanged within 1 level |
| U1 | `luna-ui` crate, tree and rect model | crate and `luna.ui` module, `UiNames`, `UiSettings`, core components (§2.2), tree API and request components, `ui.tree` repair, pre-order cache, placement function, presets, setters, RTL mirroring, transforms; `ui.tree`, `ui.get`, `ui.set`, `ui.spawn` (control only), `ui.reparent`; `luna_ui_add_module`, `luna_ui_spawn`, `_attach`, `_detach`, `_rect` | — | luna-ui (new), luna (plugin), luna-capi | `test_control.cpp:45`, `:1013`, `:1104`, `:1172`, `:1204` | anchors / grow / min / max oracles exact; despawned parent despawns children; disable / enable keeps the tree |
| U6 | Text I: `luna-text`, fonts and shaping | crate; FontDb (TTF/OTF/TTC/WOFF/WOFF2/BMFont), metrics, font stacks and cycle rejection, variations and features, embolden / transform / spacing, shaping into the glyph model, invalidation | — | luna-text (new) | `test_fontfile.cpp:41-126`; `test_text_server.cpp:45-59`, `:979-1015` | oracles pass on native and wasm32 (wasm via `wasm-bindgen-test` or a native-only marker where fonts come from files) |
| U2 | Layout passes and UI events | measure / arrange by level, dirty propagation from change logs, height for width loop, fit-in-rect, parts, `UiBox`, `UiCenter`, parallel levels; `ui` channel, tiers, programmatic rule, routing command buffer rule; `UiTestApp` skeleton, `assert_events!`; `ui.events`, `ui.layout.explain`, `ui.stats` (layout) | U1, U2a | luna-ui (layout/, events.rs, testing.rs) | `test_control.cpp:1104`, `:1204`; `test_box_container.cpp:42-623`; `test_center_container.cpp:42-101` | oracles exact; unchanged frame visits 0 nodes; same rects at 1 and 8 threads |
| U7 | Text II: BiDi, segmentation, line layout | itemization, BiDi with structured overrides, fallback by script, grapheme / word / line segmentation with dictionaries, line breaking flags, justification incl. kashida, tab stops, overrun / ellipsis, max lines, visible characters, carets / selection / hit test | U6 | luna-text | `test_text_server.cpp:61-977` (all groups) | all oracle arrays equal; `paragraph_layout` fuzz 10 min clean |
| U8a | Text III-a: glyph rasterization and atlases | gray / LCD / colour (COLRv0/v1, CBDT, sbix) / MSDF / outline rasters, synthetic bold and slant, hinting modes, subpixel bins, oversampling, CPU atlas pages with dirty rects and LRU eviction; string utilities (identifiers, letters, diacritics) | U6 | luna-text (raster/, atlas.rs, strings.rs) | `test_text_server.cpp:737-870` (string utilities); golden bitmaps | raster goldens per mode; atlas eviction keeps live glyphs |
| U3 | UI primitives and the `ui` pass | primitive pool, kinds (§9.2), CPU tessellation of polylines / polygons / arcs, order list with z buckets, batches, clip entries, modulate, visibility, snapping, custom `draw` blob, image atlas and loose textures, samplers, blend modes; renderer `RenderUi` + `ui` pass + `ui.wgsl` both variants; `ui.screenshot`, `ui.stats` (draw) | U1, U3a | luna-ui (draw/), luna-renderer (ui.rs, shaders.rs) | none (golden images, command-count tests) | pixel goldens per kind on every backend; commands equal for 1 and 10 000 nodes; unchanged frame uploads 0 bytes |
| U4 | Style boxes | style-box entities, content-margin model, empty, line, texture (nine-patch modes), flat (radius clamping and scaling, borders, border blend, corner detail, skew, shadow, expand, AA) as primitives | U3 | luna-ui (style/stylebox.rs) | `test_style_box_empty.cpp:39-98`, `test_style_box_line.cpp:39-91`, `test_style_box_texture.cpp:39-189`; flat: goldens from INV §12.6 geometry | Godot margin / min-size values exact; flat goldens match Godot's tessellated geometry at sampled edge points within 0.5 px |
| U8b | Text in the UI | text measure in layout, shaped-paragraph cache, glyph primitives and GPU atlas upload, hex boxes, oversampling from root scale, translation catalog and auto-translate, locale and layout direction; font entities and `UiFont` fields | U7, U8a, U2, U3 | luna-ui (text.rs, draw/), luna-renderer (atlas bindings) | `test_label.cpp:45` (sizes) as smoke | Arabic, Hebrew, Thai, CJK (with pack), emoji goldens; label relayout shapes only the changed paragraph |
| U5 | Themes and the default theme | theme entities, variations, overrides, cascade, resolved-style cache and invalidation, `theme_changed`; default theme table, icons via resvg, Open Sans; `ui.theme.*` | U4, U2, U6 | luna-ui (style/theme.rs, cascade.rs, default_theme.rs, assets/) | `test_theme.cpp:60-268`; `test_panel_container.cpp:56-107` | table matches INV values; nearer-theme base-type item beats farther exact-type item |
| U9 | Pointer routing and hover | input queue consumption, stages, hit test, capture and masks, bubbling with filters and wheel pass, hover chain and `_SELF` variants, cursor shapes, disabled subtrees; `ui.input.click/move/drag/scroll/touch` | U2, U0 | luna-ui (input/route, hit, hover, capture) | `test_viewport.cpp:251-1146`, `:1520` | all hover / focus-click / filter cases; synthetic and real input take one path |
| U10 | Focus, navigation, stages, shortcuts | focus owner per window, modes, click focus, hidden focus, next / prev and directional search, owner-only key delivery, full stage order, `shortcut_context`, shortcut entities, action matching; `ui.input.key/type/action`, `ui.focus.*` | U9, U0 | luna-ui (input/focus, nav, shortcut) | `test_control.cpp:69`, `:205`; `test_viewport.cpp:303-467` | oracles; arrows consumed by a focused slider do not navigate |
| U11 | Drag and drop | `UiDrag` state machine, typed payloads, source / target components, preview layer, cancel, keyboard DnD, cross-root drags | U9 | luna-ui (input/dnd.rs) | `test_viewport.cpp:1160-1517` | 10 px no drag, 11 px drag; drop success / failure cases |
| U40 | Accessibility foundation | AccessKit adapter in luna-platform, `ui.a11y` incremental tree, roles for base kinds, actions routing, announcements, web `aria-live`; test surface | U10, U8b | luna-platform (a11y), luna-ui (a11y/), luna | none; scenarios from INV §14.6 | Orca / Narrator / VoiceOver smoke documented; tree updates only for changed nodes |
| U12 | Overlays | window roots, overlay manager (stacking, focus transfer, move / resize / close, decorations, safe rects), modality, transient, popups and close rules, popup placement family, `wrap_controls`, content scale and inverse mapping, tooltips; `ui.window.*` | U10, U5, U8b | luna-ui (overlay/, input/tooltip.rs) | `test_viewport.cpp:1129`, `:1470-1496`, `:1963-1976`; `test_window.cpp:66` | oracles; outside click closes popup with `popup_hidden` before `visibility_changed` |
| U3b | Offscreen UI | `clip_children` layers, offscreen roots, render-target textures as material textures, world panels with ray input, linear HDR roots | U3, U9 | luna-ui (draw/, input/), luna-renderer | — | goldens; a world panel button is pressed by a ray click |
| U3c | UI materials | `UiMaterial` WGSL fragment variants, compile errors reported, batch breaks | U3 | luna-ui, luna-renderer | — | custom material goldens on every backend |
| U13 | Static visuals | panel, colour rect, reference rect, separators, nine-patch rect, texture rect (expand and stretch modes, flips) | U5 | luna-ui (widgets/visuals.rs) | `test_nine_patch_rect.cpp:43-253`, `test_reference_rect.cpp:41-124`, `test_texture_rect.cpp:44-220` | oracles; goldens |
| U14 | Label | paragraphs, autowrap, trim, alignment, justification, overrun, visible characters, max lines, tab stops, uppercase, label settings with stacked outlines and shadows | U8b, U5 | luna-ui (widgets/label.rs) | `test_label.cpp:45`, `:136` | oracles; goldens |
| U15 | Buttons | press / toggle state machine and draw modes, action modes, groups, shortcuts with feedback, text + icon layout, check box / check button / radio, link button, texture button with click mask, event order | U10, U14 | luna-ui (widgets/button.rs) | `test_button.cpp:42-65`, `test_texture_button.cpp:49-350` | event-order table of INV §4.9 |
| U16 | Value widgets | value model (snap, rounded, greater / lesser, exp ratio, sharing), sliders, scroll bars, progress bar (indeterminate), texture progress bar (9 fill modes) | U10, U5, U8b | luna-ui (widgets/range.rs) | `test_texture_progress_bar.cpp:42`, `:62`; `test_spin_box.cpp:44`, `:59` (value model) | oracles |
| U17 | Basic containers | margin, panel container, aspect ratio, grid, flow | U5 | luna-ui (layout/arrangers/) | `test_margin_container.cpp`, `test_panel_container.cpp`, `test_aspect_ratio_container.cpp`, `test_grid_container.cpp`, `test_flow_container.cpp` (all cases) | oracles exact |
| U18 | Scroll viewport | scroll container modes, content placement, wheel and pan, ensure visible, follow focus, focus border, scroll hints, kinetic touch scrolling | U16, U17 | luna-ui (widgets/scroll.rs) | `test_scroll_container.cpp:42`, `:114`, `:289`, `:357`, `:447` | oracles |
| U19 | Splitter | N-pane split, clamping and priority, drag areas, collapse, dragger visibility, drag events, keyboard steps, pane-size preservation | U17, U9 | luna-ui (widgets/split.rs) | `test_split_container.cpp:127`, `:192`, `:262`, `:364`, `:401`, `:1770` | oracles |
| U20 | Disclosure panel | foldable container and groups with event order | U17, U14, U10 | luna-ui (widgets/foldable.rs) | `test_foldable_container.cpp:44`, `:93`, `:154`, `:202` | oracles |
| U21 | Line edit and spin box | edit model on `TextBuffer`, edit mode vs focus, submit / cancel, mouse selection, DnD of text, middle-click paste, clear button, secret, placeholder, IME, shared text context menu; spin box expression commit, arrows, drag-adjust | U8b, U10, U12, U16 | luna-ui (widgets/line_edit.rs, spin_box.rs), luna-text (buffer) | `test_spin_box.cpp:44-162`; `test_text_edit.cpp:6458` | oracles; `text_buffer_ops` and `ime_sequences` fuzz clean |
| U22 | Menus and dropdowns | popup menu items, drawing, keyboard / gamepad navigation, type-to-search, press-drag-release, submenus with timers and safe area, search bar; menu button, option button, menu bar | U12, U15 | luna-ui (widgets/menu.rs) | `test_option_button.cpp:41`, `:52`, `:87`; `test_viewport.cpp:1967` | oracles |
| U23 | Dialogs | accept / confirmation dialogs, button order, Enter / Escape / close, event order | U12, U15 | luna-ui (widgets/dialog.rs) | none; INV §6.9 | event-order tests |
| U24 | Tabs | tab bar (clipping, offset arrows, close buttons, keyboard, hover) and tab container (pages, visibility, popup button, theme forwarding, rearrange groups) | U15, U11, U12 | luna-ui (widgets/tabs.rs) | `test_tab_bar.cpp:45`, `:629`, `:728`, `:874`; `test_tab_container.cpp:46`, `:331`, `:532`, `:665` | oracles |
| U25 | Item list | selection core, column / grid layout, icon modes, auto size, drawing, events | U16, U8b | luna-ui (widgets/item_list.rs) | none; INV §10.1 | event rules tested |
| U26 | Input interpreters | virtual joystick, view panner (schemes, gestures) | U10 | luna-ui (widgets/joystick.rs, panner.rs) | none; INV §5.7–5.8 | scenario tests |
| U27 | Sub-viewport host and video | sub-viewport container (stretch, shrink, input forwarding, cursor), video player widget over a frame-source entity (image sequence source built in; codecs not in this map) | U12, U3b | luna-ui (widgets/subviewport.rs, video.rs) | `test_viewport.cpp:1402`, `:1521-1550` | oracles |
| U28 | Multi-line text I | line storage and caches, editing primitives with immediate `lines_edited_from` and coalesced `text_changed`, undo with complex operations and versions, multi-caret, search | U21 | luna-text (buffer, undo), luna-ui (widgets/text_edit.rs) | `test_text_edit.cpp` text / undo / caret groups (INV §7 table) | oracles; fuzz clean |
| U29 | Multi-line text II | every `ui_text_*` action, overtype, tab input, typing undo grouping, wrapping, scrolling, fit content, minimap, mouse selection modes, Alt-click carets, DnD, gutters, highlights, highlighter hook, IME, caret drawing | U28, U18 | luna-ui (widgets/text_edit*.rs) | `test_text_edit.cpp` input / viewport / gutter groups | oracles |
| U30 | Code editing I | delimiters, indentation, gutter markers, folding and regions, auto brace completion, highlighter framework, code highlighter | U29 | luna-ui (widgets/code_edit.rs) | `test_code_edit.cpp:45-3895` | oracles |
| U31 | Code editing II | completion model and popup, code hint, line commands, symbol lookup, guidelines | U30 | luna-ui (widgets/code_edit*.rs) | `test_code_edit.cpp:3897-5711` | oracles |
| U32 | Rich text I | document, push / pop API, BBCode, paragraph layout with lists / indents / tab stops / alignment, invalidation, scrolling and follow, fit content | U8b, U16 | luna-text (rich/), luna-ui (widgets/rich_text.rs) | `test_rich_text_label.cpp:43`, `:85` | oracles; `bbcode_parse` fuzz clean |
| U33 | Rich text II | images, rules, drop caps, tables, per-glyph drawing passes, built-in and custom effects (`fx` blob), meta / hint events, selection, copy, context menu, background layout with main-thread completion | U32, U12 | luna-ui (widgets/rich_text*.rs) | none; INV §9 | scenario and golden tests |
| U34 | Tree I | item model (create, move, remove, traverse, collapse, visibility, check propagation, cells, buttons), columns, drawing, scrolling, selection modes and events, keyboard, type-ahead | U25, U18 | luna-ui (widgets/tree.rs) | `test_tree.cpp:41` (all subcases) | oracles |
| U35 | Tree II | inline editors (line, multi-line, range with slider and spinner, enum popup), commit / cancel, custom cells, drop sections and indicators, auto-unfold, edge scroll | U34, U21, U22, U11 | luna-ui (widgets/tree*.rs) | none; INV §10.2 | scenario tests |
| U36 | Graph canvas, nodes and ports | element model, zoom / pan / scroll range, grids, snapping, toolbar, slot table and ports, node layout and drawing | U26, U17, U3 | luna-ui (widgets/graph*.rs) | `test_graph_node.cpp:41-58` | oracles |
| U37 | Graph connections, selection, frames | connections and AA curves, drag-to-connect with event order, hover, keyboard connecting, box selection, frames with autoshrink, minimap, deterministic arrange | U36, U11 | luna-ui (widgets/graph*.rs) | none; INV §11.3 tables | event-order tests |
| U38 | Colour editor | colour maths, modes, picker shapes, swatches and recents, hex field, eyedropper, colour button with popup | U16, U21, U12, U3 | luna-ui (widgets/color*.rs) | `test_color_picker.cpp:48-59` | oracles; goldens per shape |
| U39 | File dialog | filesystem access over luna-platform IO, listing, filters, sorting, modes, validation, history, favourites, options, shortcuts; optional native mode via rfd | U22, U23, U25, U0 | luna-ui (widgets/file_dialog.rs), luna-platform | none; INV §6.10 | scenario tests on a temp directory |
| U41 | UI demo, benchmark, browser smoke | UI panel in luna-demo (native and web) driven over MCP, `ui_bench` scene and budgets (§12), `browser_smoke.py` UI checks | U15, U16, U17, U21 | luna-demo, tools, luna-ui (benches/) | — | budgets met; browser smoke ok |

### 13.1 Critical path and parallel batches

Batches are earliest-start levels of the dependency graph: every ticket in a batch depends only on earlier batches.

Critical path (10 tickets): **U3a (or U1) → U3 → U4 → U5 → U12 → U21 → U28 → U29 → U30 → U31**. Drawing, style boxes and the default theme gate overlays, which gate text input and the editors. The text chain **U6 → U7 → U8b** has one batch of slack (U8b is needed by U12 and U14 in batch 5); U7 is the largest single ticket, so start U6 first and treat a U7 slip as a critical-path slip.

| Batch | Tickets (can run in parallel) | Conflicts to watch |
|---|---|---|
| 1 | U0 (running), U1, U2a, U3a, U6 | U1 and U2a both touch luna-capi (separate files; regenerate `luna.h`) |
| 2 | U2, U3, U7, U8a | U2 and U3 in luna-ui, disjoint directories; U7 and U8a in luna-text, disjoint files |
| 3 | U4, U9, U8b, U3c | U4, U8b and U3c all add to `draw/` and the renderer's UI shader (separate files; shader kinds appended) |
| 4 | U5, U10, U11, U3b | U10 and U11 in `input/` (separate files) |
| 5 | U12, U13, U14, U16, U17, U26, U40 | one line each in `kinds.rs` |
| 6 | U15, U18, U19, U20, U21, U25, U27, U32, U36 | U21 and U32 both touch luna-text (buffer vs rich/) |
| 7 | U22, U23, U24, U28, U33, U34, U37, U38, U41 | U28 in luna-text `buffer.rs` and `undo.rs` |
| 8 | U29, U35, U39 | — |
| 9 | U30 | — |
| 10 | U31 | — |

### 13.2 Added after review

Coverage of every Godot UI capability (R10.1) brings four more tickets: U8c (SVG-in-OpenType glyphs via resvg, vertical text orientation; after U8a), U12b (native OS sub-windows on desktop for `embed_subwindows = false`; after U12, touches luna-platform), U27b (Ogg Theora video decoding for the video player, native and wasm; audio decoded to PCM for a future audio module; after U27), U27c (renderer multi-view: any camera rendered into a texture for 3D inside a sub-viewport; after U3b, touches luna-renderer). Only NativeMenu global menus (macOS-only), Graphite shaping (no Rust implementation) and a web AccessKit adapter (none exists) stay out.

### 13.3 Changes from the paradigm (R11)

The development paradigm (`docs/design/paradigm.md` §20) pauses the UI tickets that build ECS-facing APIs until the refactor tickets they need have landed, so widgets are built once on the final shape. Every ticket below still follows §13's rules; this table adds what changes and what it now waits for.

| Ticket | What changes | Waits for |
|---|---|---|
| U7 (#69), U8a (#70) | nothing: `luna-text` is a library | — |
| U8c (#110) | nothing in the text work; resvg colour glyphs land in `luna-text` atlases (built: §8.2) | — |
| U4 (#72) | style boxes stay entities; their primitives are emitted into the published draw data; no new resources | R11-17 |
| U8b (#73) | font entities map to `FontId`s in the module cache; glyph atlas pages are published draw data, uploaded by the renderer; translation tables are blobs keyed by locale symbols (built: §8.2 "Text in the UI"; the cache is a World resource and locales are `UiNames` ids until R11-29) | R11-17 |
| U3c (#81) | the `UiMaterial` WGSL blob is compiled by the renderer from the published draw data, as for any data pass (built: §9.8; published in `RenderUi` until R11-30, errors written back by the renderer and copied to the material entity by `luna.ui`) | R11-17 |
| U5 (#74) | theme item names are symbols after R11-29; type chains come from kind definitions; the default theme is spawned as entities by `luna.ui` | R11-17 |
| U9 (#75) | routing reads the `InputEvent` channel and input singletons; `handled` marks in the UI's routing state; unhandled input published as `luna-ui::UnhandledInput`; agents' input arrives through `platform.input.simulate` with `cause = agent`; `ui.input.*` capabilities queue into the same channel | R11-27 |
| U10 (#76) | actions are `Action` entities of the `ui_*` action set; shortcuts match against them; focus and navigation capabilities use the verb list (`ui.focus.get`, `ui.focus.set`) | R11-27 |
| U11 (#77) | drag state is a component on the `luna.ui` singleton, not a resource; payload kinds are symbols | R11-27 |
| U40 (#78) | the AccessKit adapter sits behind `luna.platform`'s services API; the tree is built from change logs; actions arrive as `InputEvent` records with `cause = accessibility` | R11-27 |
| U3b (#80) | offscreen roots and world panels publish their draw data per root; render targets are `GpuTexture` entities in render slots; world-panel ray input maps the camera ray through the panel's `luna-scene::GlobalTransform` | R11-28, R11-30 |
| U12 (#79) | overlay state (stacking list, focused window) on the `luna.ui` singleton; window kinds are `UiKindDef` entities | R11-29 |
| U12b (#111) | native OS sub-windows are a `luna.platform` services API entry plus a `Window` entity per OS window; `luna.ui` draws into a root per window | R11-29, R11-23 |
| U13 (#82) – U26 (#95), U28 (#97) – U39 (#108) (every widget ticket) | each kind is a `UiKindDef` entity; each widget's C functions are entries of `luna.ui.api.v1`, not hand-written C; capability ids follow the verb list (`ui.button.press`, `ui.range.set`, `ui.list.select`, `ui.tree.select`, `ui.menu.select`, `ui.tab.select`, …); widget-internal state stays in components and blobs; event records unchanged | R11-29 |
| U27 (#96) | the sub-viewport host shows an offscreen root's `GpuTexture`; the video frame source is a texture entity updated by blob ranges | R11-29, R11-30 |
| U27b (#112) | decoding unchanged; decoded frames are written into a texture entity's `pixels` blob; audio PCM stays a blob for a future audio module | U27 |
| U27c (#113) | renderer multi-view is cameras with target entities, delivered by R11-33; the ticket keeps only the sub-viewport wiring | R11-33, R11-30 |
| U41 (#109) | the UI panel is a `demo.ui` module in the demo's scene file, driven over MCP; the benchmark scene is a scene file | R11-41 (the demo becomes modules and a scene file there; building the panel before would be done twice) |

**Batch 2 adjustments (U2 #68, U3 #71).** Both land as designed; the refactor tickets then move them.

- U2: keep the per-root pre-order and layout scratch in module memory (they are the module cache); read dirty sources from change logs as §3.4 says; register systems as `luna.ui.<name>` so R11-10 can turn them into labels; the `luna-ui::UiEvent` channel and `UiTestApp` stay as they are. U2 merged with three typed resources (`EventState` in `events.rs`, `UiMeasureFns` and the layout cache in `layout/mod.rs`); R11-29 moves them into the module cache, with measure functions keyed by kind symbol. Leave the request components and `luna.ui.tree` repair untouched, R11-17 removes them in one place (done).
- U3: publishing `RenderUi` / `UiChanges` as a World resource is accepted until R11-30; keep the publish step in one function that builds the published data from the pool, so R11-30 only swaps the container for reflected data on root entities; do not call `Renderer::device()` from `luna-ui`; `luna.ui.draw` runs only while a `Renderer` resource exists today and will test for the renderer's singleton after R11-24.

## Godot quirks not copied

| Godot behaviour | luna | Why |
|---|---|---|
| ItemList, Tree, autowrap buttons settle their minimum size one frame late (layout inside draw) | settled in the same frame | X1 calls the lag incidental |
| `theme_changed` fires before the theme caches refresh | after | readers see the new values |
| Container children's offsets are rewritten by `fit_child_in_rect` | only `UiRect` is written | layout never writes its own inputs |
| `fit_child_in_rect` resets the child's rotation and scale | kept | layout never writes its own inputs |
| CenterContainer leaves a `use_top_left` child mirrored after an RTL switch until something re-sorts | centred on the top-right corner under RTL, always | one rule instead of a stale state |
| clipping to the AABB of a rotated clipping control | exact rotated clip | per-instance SDF clip |
| `GraphEditArranger.arrange_nodes` uses unseeded randomness | fixed seed | determinism (R9-style replay, tests) |
| SVG-in-OpenType glyphs are centred in their advance and sized from the document's viewport (ThorVG hook) | drawn where the document puts them in font units | the OpenType SVG specification |
| vertical text shapes every character upright, top to bottom | UAX #50: upright or sideways per character | Latin and Arabic in vertical CJK |
| FileDialog `filename_filter_changed` passes the OptionButton | passes the filter string | payloads are data |
| drop-cap lines shift the wrong way in LTR; vertical `hit_test` uses the wrong axis; `[rli]` emits U+2027 | fixed (U+2067 for `[rli]`) | bugs |
| `RichTextLabel.finished` can fire on a worker thread | always from the main schedule | events are appended in order |
| ViewPanner wheel zoom 1.1 vs GraphEdit `zoom_step` 1.2 | both kept as each widget's default | they are defaults, not a bug |
| `msaa_2d` | analytic AA only | SDF and feathered primitives need no MSAA |
| Godot does not scale UI for HiDPI by default | root scale = platform scale factor | §9.9 |

## Out of scope (this map)

NativeMenu global menus; Graphite shaping; an AccessKit web adapter (mirrored DOM); audio playback (decoded PCM is handed on, see U27b); editor-only theme contexts; CanvasItem 2D lighting, light masks and y-sort (not UI).
