# luna-ui's basic controls and how user code builds the rest

Research for map #529: `luna-ui` keeps only basic, customisable controls, and user code (games,
scripts, third-party modules) and the engine build complex controls on one public surface. It
measures what each control family costs today, proposes the rule and the set, lists what each
complex control would be composed of, and audits the surface user code has for customising,
writing and assembling controls. Numbers are from `main` at `3fa6048a` (2026-11-21).

## 1. Where the lines are

`luna-ui` is 112.8k lines: `src` 73.8k, `tests` 38.7k (90 files). Control families account for
53.1k of the source and 23.9k of the tests; the rest is the shared machinery (layout 3.8k, draw
4.5k, style 3.8k, input 3.7k, overlay 1.4k, a11y 2.1k, text 1.7k, events, kinds, caps) and its
tests (layout, routing, focus, draw, GPU, i18n, residency).

Per family: source and test lines (tests matched by file name, so shared tests are not
counted), component doc files, API entries (`docs/api/luna.ui.<family>.v1`), string-table
entries (`strings/en.strings`), and default-theme items (`style/default_theme.rs`).

| Family | src | tests | comp | api | strings | theme |
|---|---:|---:|---:|---:|---:|---:|
| containers (box, center, margin, panel, aspect, grid, flow) | 904 | 1001 | 7 | 0 | 0 | 10 |
| scroll_container | 1138 | 648 | 2 | 2 | 0 | 6 |
| split | 1286 | 1055 | 2 | 0 | 0 | 17 |
| foldable | 935 | 383 | 2 | 4 | 0 | 18 |
| label | 2357 | 692 | 12 | 0 | 0 | 16 |
| rich_text | 2819 | 1109 | 3 | 8 | 0 | 29 |
| button family (button, check, link, texture button) | 1675 | 831 | 6 | 0 | 0 | 69 |
| visuals (panel, color/texture/nine-patch/reference rect, separator) | 371 | 0 | 7 | 0 | 0 | 5 |
| range (slider, scroll bar, progress bars) | 2415 | 717 | 5 | 0 | 1 | 11 |
| line_edit | 2489 | 512 | 1 | 4 | 7 | 19 |
| text_edit | 5316 | 4917 | 3 | 8 | 0 | 24 |
| code_edit + highlighter | 2796 | 1390 | 3 | 7 | 0 | 38 |
| spin_box | 1001 | 344 | 1 | 0 | 0 | 15 |
| menu (popup menu, menu bar, menu button, option button) | 2764 | 738 | 9 | 4 | 0 | 77 |
| tabs + tab_container | 3386 | 1721 | 4 | 4 | 0 | 15 |
| item_list | 2063 | 780 | 3 | 2 | 0 | 20 |
| tree | 6470 | 2441 | 8 | 7 | 0 | 34 |
| graph editor | 5354 | 1523 | 5 | 17 | 9 | 32 |
| color picker | 3365 | 873 | 6 | 5 | 45 | 28 |
| dialog (accept, confirmation) | 692 | 453 | 2 | 3 | 2 | 2 |
| file_dialog | 2092 | 748 | 4 | 2 | 41 | 6 |
| video_player | 215 | 0 | 2 | 0 | 0 | 0 |
| sub_viewport_container | 342 | 423 | 1 | 0 | 0 | 0 |
| virtual_joystick | 343 | 291 | 2 | 0 | 0 | 4 |
| view panner | 473 | 342 | 1 | 0 | 0 | 0 |

Every family also carries Chinese translations of its doc files and strings, MCP visibility
through the generic node capabilities, accessibility entries in `a11y/roles.rs`, and API locks
(`api/*.lock.json`).

Users outside `luna-ui`: `examples/fps-and-replay/src/ui.rs` (code edit, colour picker, file dialog, text
edit, item list, tab container, spin box) and `examples/fps-and-replay/tests/ui_panel.rs` (rich text,
video). No other crate depends on a complex control.

## 2. What other kits treat as basic

Coverage reference only, not a design template.

- **Godot** puts everything in `scene/gui` on one footing; its game-facing core is Control,
  the containers, Label, RichTextLabel, the BaseButton family, Range (sliders, scroll bars,
  progress), LineEdit, TextEdit, TextureRect/NinePatchRect/ColorRect/Panel and the popup and
  window machinery. Tree, GraphEdit, CodeEdit, ColorPicker and FileDialog exist mainly because
  the editor is built on them.
- **Unity uGUI** ships Text, Image, RawImage, Button, Toggle (with groups), Slider, Scrollbar,
  Dropdown, InputField, ScrollRect, Mask and the layout groups; anything else (tabs, lists,
  dialogs, trees) is assembled by games. **UI Toolkit** lets users write a `VisualElement`
  subclass with its own drawing (`generateVisualContent`) and expose it to UXML.
- **egui** has Label, Button, Checkbox, RadioButton, Slider, DragValue, TextEdit (single and
  multi-line), ComboBox, ProgressBar, Image, Hyperlink, ScrollArea, CollapsingHeader, Window
  and menus; custom widgets implement `Widget` with an allocated rect, a `Response` for input
  and a painter, the same way the built-in ones do.
- **Flutter** composes almost everything from a few render primitives; a custom layout or paint
  is a `RenderObject`, a custom control is usually a composition of existing widgets.

What they share: the basic set is the controls that hold a primitive (a layout algorithm, text
display, text input, a value, a press, scrolling and clipping, popups), and the built-in
controls are written on the same surface users get.

## 3. The rule and the proposed set

**Rule.** A control is basic when it holds a primitive that cannot be assembled from other
controls without engine internals, or when nearly every game needs it and each game would
otherwise write the same composition. Everything else is complex: an arrangement of basic
controls plus behaviour.

**Basic** (proposal):

| Kind | Primitive it holds |
|---|---|
| `control` | the node itself: placement, anchors, focus, mouse filter |
| box/hbox/vbox, center, margin, panel_container, aspect, grid, flow/hflow/vflow | layout algorithms (arrangers) |
| scroll_container | scrolling and clipping of content |
| label | text display (shaping through `luna-text`) |
| rich_text_label | styled text in one paragraph flow: inline images, effects, links; cannot be split into labels |
| button, check box/button (radio through groups), link_button, texture_button | press, toggle and group behaviour (`UiPressable`) |
| panel, color_rect, texture_rect, nine_patch_rect, separator | drawing a style box, colour or texture |
| h/v slider, h/v scroll bar, progress_bar, texture_progress_bar | a value (`UiRange`) and dragging it |
| line_edit | single-line text input: IME, clipboard, selection, undo |
| text_edit (reduced) | multi-line text input: the same, across lines; no code-editor features |
| popup_menu | the overlay list primitive: keyboard navigation, submenus, shortcuts, check/radio items; option buttons, menu buttons, menu bars and the text inputs' context menu sit on it |
| sub_viewport_container | showing an offscreen render target and forwarding input to it |
| windows and popups (overlay) | layers above the tree, modality, placement |

**Complex** (proposal), with what each is made of:

| Control | Composed of | Primitive it still needs |
|---|---|---|
| spin_box | line_edit + two buttons + `UiRange` | none |
| option_button, menu_button | button + popup_menu | none |
| menu_bar | hbox of menu buttons + popup_menu | keyboard hand-over between menus (focus navigation API) |
| tab_bar, tab_container | toggle buttons in a group inside a scroll_container; pages shown one at a time | tab dragging needs the existing drag and drop (`UiDragSource`/`UiDropTarget`) |
| foldable | toggle button + container whose child is shown or hidden | none |
| accept/confirmation dialog | window + label + buttons | none |
| split | a custom arranger + a dragger node | an open arranger interface (§4) |
| item_list | scroll_container + rows of labels/texture rects | a virtualised list for large counts (§4) |
| tree | the same list, rows indented, foldable | virtualised list, cell editing via line_edit |
| graph editor (graph node, frame, connections, minimap) | panels in a pannable, zoomable layer + custom drawing for connections | custom drawing on a node (exists), a transform on a subtree (exists: `UiTransform`) |
| code_edit, highlighter; text_edit's gutters | text_edit + gutter nodes + colour spans | text_edit hooks for per-line decorations and colour spans |
| color picker (+button) | sliders, spin boxes, line_edit, custom-drawn shapes, swatch buttons | custom drawing (exists) |
| file_dialog | dialog + tree/list + line_edit + option_button | file system access (platform) |
| video_player | texture_rect fed by `luna-video` frames | none; belongs with `luna-video` |
| virtual_joystick | panel + custom drawing + pointer events | multi-touch events (exist) |
| view panner | an input helper, not a control | none |
| reference_rect | panel with `UiStyleBoxLine` | none |

Under this set about 30k source lines and 13k test lines leave `luna-ui` (tree, graph, code
edit, colour picker, file dialog, item list, tabs, spin box, menu bar/button and option button,
foldable, split, dialogs, video, joystick, panner, text_edit's editor features), with their doc
files, translations, string-table entries (97 of 123), default-theme items (285 of 570), API
tables (9 of 17: code edit, colour picker, dialog, file dialog, foldable, graph, item list,
tabs, tree) and their locks.

## 4. The surface user code has today

Levels: a Rust module (static or hot), a script (`luna.registry` in JS), C (`luna-capi`), and
entity files (TOML scenes and prefabs).

| Capability | Today | Gap |
|---|---|---|
| Define a kind | open: spawn a `UiKindDef` entity whose other components are the defaults; any level | none |
| Reuse behaviour | capability components on any node: `UiPressable`, `UiRange`, `UiFocus`, `UiMouse`, `UiDragSource`/`UiDropTarget`, `UiShortcut`, `UiA11y` | each is documented per component, not as "the parts a custom control is made of" |
| Style | themes are entities keyed by (type name, item, data type); any type name works, so a custom control can have its own theme type; per-node overrides (`theme_overrides` blob); style boxes are shared entities (flat, line, texture, empty) | `style::resolve` is Rust only; scripts and C read items only by walking theme blobs |
| Draw | a node's look is exactly its `draw` blob (`DrawList`), written by the control's own code; custom fragment functions per material (`set_wgsl`) | the blob's byte format has no script or C encoder; a built-in control owns its node's blob, so extra drawing goes on a child node |
| Measure | `UiModule::with_measure(kind, fn)` adds a measure function per kind, plus each node's custom minimum | Rust only, fixed when the module is built: hot modules and scripts cannot add one |
| Layout of children | a closed set of arrangers (ADR 0009) | user code cannot add an arranger; split, tabs and graph-like layouts need one |
| Input | pointer routing by rect and `UiMouse` filter, keys to the focus owner; every result is a `UiEvent` record any level can read | no custom hit shape (a round joystick takes its whole rect) |
| Emit events | `events::emit` and `queue` append `UiEvent` records with any kind symbol | Rust only; scripts write channels generically but without the coalescing and ordering rules |
| Accessibility | `UiA11y` overrides the role from a fixed list and the live setting | a custom control cannot give its name, value, state or actions; `a11y/roles.rs` describes built-in kinds in a closed table |
| MCP | generic node capabilities read and write any component | none for custom kinds; family APIs (`luna.ui.<family>.v1`) are per built-in family |
| Compose | `UiPart` names a node's internal parts; built-in compositions (spin box, tab container, colour picker, file dialog) use crate-internal helpers | no public way to declare "this subtree is one control with these properties and events"; no prefab convention for a composed control |

The engine's own complex controls today use internals in three places user code cannot reach:
built-in measure functions chained in `layout::measure_fn`, the closed arranger set, and
`a11y/roles.rs`'s widget table. Those three are the gaps to open before compositions move out.

## 5. What composing needs, summed up

1. **Open arrangers**: a registration for a layout of children (Rust first; scripts later
   through the same table the measure functions use), with ADR 0009's Godot-exact arrangers
   staying the built-in ones.
2. **Open measure registration** at runtime (hot modules, scripts), not only at module build.
3. **A draw-list encoder** for scripts and C, matching `DrawList`.
4. **Accessibility for custom controls**: name, value, state and actions on `UiA11y` (or a
   sibling component), and the roles table driven by data, not by a closed widget list.
5. **A composed control's contract**: a root node holding the control's own component (its
   properties), its parts as `UiPart` children, its events emitted with its own kind symbols,
   structure written as a prefab, behaviour as a module system or script.
6. **A virtualised list** (rows spawned only for the visible range) for item lists and trees.
7. **Text edit hooks** (per-line decorations, colour spans) for code editors.
8. **Public `emit`/`queue` and `resolve`** at every level.
