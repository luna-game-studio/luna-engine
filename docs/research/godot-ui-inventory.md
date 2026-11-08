# Godot 4.7 UI inventory

Research for requirement R10 (self-rendered UI that covers everything Godot 4.7's UI can do). It lists every
UI capability of Godot 4.7 — every `scene/gui` control, Window and popups, the GUI input pipeline, themes and
StyleBoxes, fonts and the TextServer, the DisplayServer UI services and accessibility — with the configurable
aspects and their defaults, the events each control emits and when, the styleable parts with their
default-theme values, the interaction and layout behaviour, edge cases, and the Godot unit tests that can serve
as oracles. The last section orders the capabilities into dependency-ordered implementation slices.

## How to read this inventory

R10.1a makes Godot the *coverage and behaviour reference*, not an architecture template. Read every entry as
"a capability luna must have", in luna's own terms:

| Godot term | Read it as | Notes |
|---|---|---|
| class (`Button`, `Tree`, ...) | a capability family / widget kind | Godot's inheritance chains (`CheckBox : Button : BaseButton : Control`) are an implementation choice; the behaviour of each kind is the requirement. |
| property | configurable aspect, with its default | Defaults matter: they are what a freshly created widget looks and behaves like, and the tests below assume them. |
| signal | event the widget emits | Every event must be observable by game code, scripts, the C API and MCP (R10.1a). The notification mechanism is luna's choice. The prose states when each event fires, its payload, its order relative to other events, and whether programmatic changes also fire it. |
| notification (`NOTIFICATION_*`) | lifecycle / layout / input hook | Mostly incidental; where ordering is observable (e.g. resize before sort, focus-exit before focus-enter) the prose says so. |
| theme item | styleable part | Colours, constants, fonts, font sizes, icons and StyleBoxes per widget kind and state, resolved through a cascade (§12). The default values are what an unstyled luna UI should look like. |
| method | operation | Listed for completeness in each coverage block; the prose explains the ones with non-obvious semantics. |
| helper child nodes (scroll bars inside ScrollContainer, the LineEdit inside SpinBox, the popup inside OptionButton) | parts of one widget | Godot builds widgets out of internal nodes; luna may model them as parts of one entity, as separate entities, or as pure drawing. What the user sees and can interact with is the requirement. |

Where a fragment says a design choice is *incidental*, luna is free to differ; where it says *behaviour*, a
port of the cited test must pass.

## Sources and conventions

All facts were read from one snapshot of the Godot source:

| Source | Snapshot |
|---|---|
| Godot Engine 4.7.2-stable (`version.py`: 4.7.2 "stable"), MIT | commit `ed1daf0bf001b61586d9930840f2f1394092c079` (2026-08-16) — https://github.com/godotengine/godot/tree/ed1daf0bf001b61586d9930840f2f1394092c079 |

Paths are relative to the Godot root. Citations are `path:line` or `path:first-last`. Important directories:

| Path | Contents |
|---|---|
| `scene/gui/` | every Control (59 headers, about 80 k lines of `.cpp`) |
| `scene/main/viewport.cpp`, `scene/main/window.cpp` | GUI input routing, focus, drag and drop, tooltips, subwindow embedding, Window |
| `scene/main/canvas_item.cpp` | visibility, modulate, the `draw_*` primitives controls draw with |
| `scene/resources/` | `theme.cpp`, `style_box*.cpp`, `font.cpp`, `text_paragraph.cpp`, `text_line.cpp`, `label_settings.cpp`, `syntax_highlighter.cpp` |
| `scene/theme/` | `theme_db.cpp`, `theme_owner.cpp`, `default_theme.cpp` (the built-in look), `icons/*.svg` |
| `servers/text/` | the TextServer interface; implementations in `modules/text_server_adv` (HarfBuzz + ICU) and `modules/text_server_fb` |
| `servers/display/` | DisplayServer (IME, clipboard, cursors, virtual keyboard, native dialogs), NativeMenu, AccessibilityServer; `drivers/accesskit` |
| `core/input/input_map.cpp` | the built-in `ui_*` actions and their default bindings |
| `doc/classes/*.xml` | the class reference; source of property defaults and theme-item defaults in the coverage blocks |
| `tests/scene/test_*.cpp`, `tests/servers/test_text_server.cpp` | doctest unit tests used as oracles (`TEST_CASE` / `SUBCASE`, cited `file:line`) |

Each widget section has prose (behaviour, interaction, focus, layout, drawing, edge cases, oracles) followed
by a generated **coverage reference** block with:

- every configurable aspect with type, default (from `doc/classes/<Class>.xml`) and the line of its
  `ADD_PROPERTY` in the class's `_bind_methods`;
- every event with its payload and the line of its `ADD_SIGNAL`;
- every enumerated option with its numeric value;
- every styleable part with its kind and its default-theme value: the `scene/theme/default_theme.cpp` line
  and the expression assigned there (resolved to a literal where the class reference states one); "not set in
  default theme" means Godot falls back to the built-in default shown, or to nothing;
- the full list of operations (method names and parameter names).

The blocks were generated mechanically from the snapshot; the generator matched `ADD_PROPERTY`,
`ADD_SIGNAL`, `BIND_ENUM_CONSTANT`/`BIND_BITFIELD_FLAG` and `BIND_THEME_ITEM*` inside each
`_bind_methods` body, and `theme->set_*` calls in `default_theme.cpp`. Inherited aspects are listed only on
the class that introduces them; a subclass's changed defaults appear as "Overridden inherited defaults".

The Godot UI unit tests drive controls through `SEND_GUI_ACTION`, `SEND_GUI_KEY_EVENT`,
`SEND_GUI_MOUSE_BUTTON_EVENT`, `SEND_GUI_MOUSE_MOTION_EVENT`, `SEND_GUI_DOUBLE_CLICK` and
`SEND_GUI_TOUCH_EVENT` (`tests/display_server_mock.h:97-197`), which inject events through a mock
DisplayServer whose window reports 1920×1080 (`tests/display_server_mock.h:81-83`) and which keeps an
in-memory clipboard and primary selection (`:75-78`). Each test case re-initialises the default theme
(`tests/test_main.cpp:197-201`) and uses the dummy accessibility server (`:183-188`). Event emission is
asserted with `SIGNAL_WATCH` / `SIGNAL_CHECK` (`tests/signal_watcher.h`), which records each event's
arguments in order — a ready-made format for luna's event-order tests. Expected pixel sizes in the tests
assume the default theme at scale 1 and the embedded default font.

---

## 1. Coverage map

Every class declared in `scene/gui/*.h` (96 classes, including internal helpers without a class-reference page) and the section that covers it. Sections 2, 6, 12 and 13 also cover the non-`scene/gui` parts: `CanvasItem`, `Viewport`, `Window`, `SubViewport`, `Theme`, `ThemeDB`, the StyleBoxes, the Font family, `TextParagraph`, `TextLine`, `TextServer`, `DisplayServer` UI services, `NativeMenu` and the AccessibilityServer (§14).

| Godot class | Base | Declared | Section |
|---|---|---|---|
| `AcceptDialog` | `Window` | `scene/gui/dialogs.h:42` | §6 |
| `AspectRatioContainer` | `Container` | `scene/gui/aspect_ratio_container.h:35` | §3 |
| `BaseButton` | `Control` | `scene/gui/base_button.h:39` | §4 |
| `BoxContainer` | `Container` | `scene/gui/box_container.h:35` | §3 |
| `Button` | `BaseButton` | `scene/gui/button.h:36` | §4 |
| `ButtonGroup` | `Resource` | `scene/gui/base_button.h:152` | §4 |
| `CenterContainer` | `Container` | `scene/gui/center_container.h:35` | §3 |
| `CharFXTransform` | `RefCounted` | `scene/gui/rich_text_effect.h:36` | §9 |
| `CheckBox` | `Button` | `scene/gui/check_box.h:35` | §4 |
| `CheckButton` | `Button` | `scene/gui/check_button.h:35` | §4 |
| `CodeEdit` | `TextEdit` | `scene/gui/code_edit.h:36` | §8 |
| `ColorModeHSV` | `ColorMode` | `scene/gui/color_mode.h:65` | §11 |
| `ColorModeLinear` | `ColorMode` | `scene/gui/color_mode.h:112` | §11 |
| `ColorModeOKHSL` | `ColorMode` | `scene/gui/color_mode.h:140` | §11 |
| `ColorModeRGB` | `ColorMode` | `scene/gui/color_mode.h:89` | §11 |
| `ColorPicker` | `VBoxContainer` | `scene/gui/color_picker.h:82` | §11 |
| `ColorPickerButton` | `Button` | `scene/gui/color_picker.h:510` | §11 |
| `ColorPickerPopupPanel` | `PopupPanel` | `scene/gui/color_picker.h:506` | §11 |
| `ColorPickerShape` | `Object` | `scene/gui/color_picker_shape.h:35` | §11 |
| `ColorPickerShapeCircle` | `ColorPickerShape` | `scene/gui/color_picker_shape.h:204` | §11 |
| `ColorPickerShapeOKHLRectangle` | `ColorPickerShapeOKHSRectangle` | `scene/gui/color_picker_shape.h:147` | §11 |
| `ColorPickerShapeOKHSLCircle` | `ColorPickerShapeCircle` | `scene/gui/color_picker_shape.h:256` | §11 |
| `ColorPickerShapeOKHSRectangle` | `ColorPickerShape` | `scene/gui/color_picker_shape.h:116` | §11 |
| `ColorPickerShapeRectangle` | `ColorPickerShape` | `scene/gui/color_picker_shape.h:92` | §11 |
| `ColorPickerShapeVHSCircle` | `ColorPickerShapeCircle` | `scene/gui/color_picker_shape.h:235` | §11 |
| `ColorPickerShapeWheel` | `ColorPickerShape` | `scene/gui/color_picker_shape.h:170` | §11 |
| `ColorPresetButton` | `BaseButton` | `scene/gui/color_picker.h:54` | §11 |
| `ColorRect` | `Control` | `scene/gui/color_rect.h:35` | §4 |
| `ConfirmationDialog` | `AcceptDialog` | `scene/gui/dialogs.h:132` | §6 |
| `Container` | `Control` | `scene/gui/container.h:35` | §2 |
| `Control` | `CanvasItem` | `scene/gui/control.h:45` | §2 |
| `FileDialog` | `ConfirmationDialog` | `scene/gui/file_dialog.h:48` | §6 |
| `FlowContainer` | `Container` | `scene/gui/flow_container.h:35` | §3 |
| `FoldableContainer` | `Container` | `scene/gui/foldable_container.h:38` | §3 |
| `FoldableGroup` | `Resource` | `scene/gui/foldable_container.h:153` | §3 |
| `GraphEdit` | `Control` | `scene/gui/graph_edit.h:113` | §11 |
| `GraphEditArranger` | `RefCounted` | `scene/gui/graph_edit_arranger.h:39` | §11 |
| `GraphEditFilter` | `Control` | `scene/gui/graph_edit.h:49` | §11 |
| `GraphEditMinimap` | `Control` | `scene/gui/graph_edit.h:63` | §11 |
| `GraphElement` | `Container` | `scene/gui/graph_element.h:35` | §11 |
| `GraphFrame` | `GraphElement` | `scene/gui/graph_frame.h:37` | §11 |
| `GraphNode` | `GraphElement` | `scene/gui/graph_node.h:37` | §11 |
| `GridContainer` | `Container` | `scene/gui/grid_container.h:35` | §3 |
| `HBoxContainer` | `BoxContainer` | `scene/gui/box_container.h:81` | §3 |
| `HFlowContainer` | `FlowContainer` | `scene/gui/flow_container.h:101` | §3 |
| `HScrollBar` | `ScrollBar` | `scene/gui/scroll_bar.h:136` | §5 |
| `HSeparator` | `Separator` | `scene/gui/separator.h:62` | §4 |
| `HSlider` | `Slider` | `scene/gui/slider.h:116` | §5 |
| `HSplitContainer` | `SplitContainer` | `scene/gui/split_container.h:250` | §3 |
| `ItemList` | `Control` | `scene/gui/item_list.h:38` | §10 |
| `Label` | `Control` | `scene/gui/label.h:36` | §4 |
| `LineEdit` | `Control` | `scene/gui/line_edit.h:36` | §7 |
| `LinkButton` | `BaseButton` | `scene/gui/link_button.h:36` | §4 |
| `MarginContainer` | `Container` | `scene/gui/margin_container.h:35` | §3 |
| `MenuBar` | `Control` | `scene/gui/menu_bar.h:35` | §6 |
| `MenuButton` | `Button` | `scene/gui/menu_button.h:37` | §6 |
| `NinePatchRect` | `Control` | `scene/gui/nine_patch_rect.h:35` | §4 |
| `OptionButton` | `Button` | `scene/gui/option_button.h:37` | §6 |
| `Panel` | `Control` | `scene/gui/panel.h:35` | §4 |
| `PanelContainer` | `Container` | `scene/gui/panel_container.h:35` | §3 |
| `Popup` | `Window` | `scene/gui/popup.h:38` | §6 |
| `PopupMenu` | `Popup` | `scene/gui/popup_menu.h:46` | §6 |
| `PopupMenuItems` | `Control` | `scene/gui/popup_menu.h:460` | §6 |
| `PopupPanel` | `Popup` | `scene/gui/popup.h:77` | §6 |
| `ProgressBar` | `Range` | `scene/gui/progress_bar.h:35` | §5 |
| `Range` | `Control` | `scene/gui/range.h:35` | §5 |
| `ReferenceRect` | `Control` | `scene/gui/reference_rect.h:35` | §4 |
| `RichTextEffect` | `Resource` | `scene/gui/rich_text_effect.h:100` | §9 |
| `RichTextLabel` | `Control` | `scene/gui/rich_text_label.h:50` | §9 |
| `ScrollBar` | `Range` | `scene/gui/scroll_bar.h:35` | §5 |
| `ScrollContainer` | `Container` | `scene/gui/scroll_container.h:39` | §3 |
| `Separator` | `Control` | `scene/gui/separator.h:34` | §4 |
| `Slider` | `Range` | `scene/gui/slider.h:35` | §5 |
| `SpinBox` | `Range` | `scene/gui/spin_box.h:49` | §5 |
| `SpinBoxLineEdit` | `LineEdit` | `scene/gui/spin_box.h:37` | §5 |
| `SplitContainer` | `Container` | `scene/gui/split_container.h:98` | §3 |
| `SplitContainerDragger` | `Control` | `scene/gui/split_container.h:61` | §3 |
| `SplitContainerMultiDragger` | `Control` | `scene/gui/split_container.h:38` | §3 |
| `SubViewportContainer` | `Container` | `scene/gui/subviewport_container.h:35` | §3 |
| `TabBar` | `Control` | `scene/gui/tab_bar.h:39` | §10 |
| `TabContainer` | `Container` | `scene/gui/tab_container.h:41` | §10 |
| `TextEdit` | `Control` | `scene/gui/text_edit.h:40` | §7 |
| `TextureButton` | `BaseButton` | `scene/gui/texture_button.h:35` | §4 |
| `TextureProgressBar` | `Range` | `scene/gui/texture_progress_bar.h:35` | §5 |
| `TextureRect` | `Control` | `scene/gui/texture_rect.h:35` | §4 |
| `Tree` | `Control` | `scene/gui/tree.h:464` | §10 |
| `TreeItem` | `Object` | `scene/gui/tree.h:48` | §10 |
| `VBoxContainer` | `BoxContainer` | `scene/gui/box_container.h:90` | §3 |
| `VFlowContainer` | `FlowContainer` | `scene/gui/flow_container.h:109` | §3 |
| `VScrollBar` | `ScrollBar` | `scene/gui/scroll_bar.h:147` | §5 |
| `VSeparator` | `Separator` | `scene/gui/separator.h:55` | §4 |
| `VSlider` | `Slider` | `scene/gui/slider.h:124` | §5 |
| `VSplitContainer` | `SplitContainer` | `scene/gui/split_container.h:258` | §3 |
| `VideoStreamPlayer` | `Control` | `scene/gui/video_stream_player.h:37` | §4 |
| `ViewPanner` | `RefCounted` | `scene/gui/view_panner.h:39` | §5 |
| `VirtualJoystick` | `Control` | `scene/gui/virtual_joystick.h:35` | §5 |

## 2. Control, layout and the GUI input pipeline

This section specifies the base layer every GUI widget sits on: `CanvasItem` (drawing, visibility, modulate, z),
`Control` (rect, anchors, sizing, focus, mouse filter, theme lookup, tooltip/drag hooks), `Container` (deferred child
sorting) and the GUI half of `Viewport` (event routing, hover, focus, drag and drop, tooltips), plus the `ui_*` input
actions and `Shortcut`. All paths are relative to the Godot root.

### 2.1 CanvasItem (the parts UI relies on)

Role: abstract `Node` subclass owning one RenderingServer canvas item (`scene/main/canvas_item.h:47`). Every Control is
a CanvasItem; all drawing goes through it.

**Coverage reference — Godot `CanvasItem`** (declared `scene/main/canvas_item.h:47` (`: Node`); binds `scene/main/canvas_item.cpp:1435`; reference `doc/classes/CanvasItem.xml`). Abstract base class for everything in 2D space.

| Configurable aspect (Godot property) | Type | Default | Bound at `canvas_item.cpp` |
|---|---|---|---|
| `clip_children` | CanvasItem.ClipChildrenMode | `0` | 1586 |
| `light_mask` | int | `1` | 1588 |
| `material` | Material | — | 1601 |
| `modulate` | Color | `Color(1, 1, 1, 1)` | 1582 |
| `oversampling_with_scale` | CanvasItem.OversamplingWithScale | `0` | 1587 |
| `self_modulate` | Color | `Color(1, 1, 1, 1)` | 1583 |
| `show_behind_parent` | bool | `false` | 1584 |
| `texture_filter` | CanvasItem.TextureFilter | `0` | 1597 |
| `texture_repeat` | CanvasItem.TextureRepeat | `0` | 1598 |
| `top_level` | bool | `false` | 1585 |
| `use_parent_material` | bool | `false` | 1602 |
| `visibility_layer` | int | `1` | 1589 |
| `visible` | bool | `true` | 1581 |
| `y_sort_enabled` | bool | `false` | 1594 |
| `z_as_relative` | bool | `true` | 1593 |
| `z_index` | int | `0` | 1592 |

Events (Godot signals; see the prose for firing rules): `draw()` (canvas_item.cpp:1608); `hidden()` (canvas_item.cpp:1610); `item_rect_changed()` (canvas_item.cpp:1611); `visibility_changed()` (canvas_item.cpp:1609).

Enumerated options:
- `(constants)`: `NOTIFICATION_TRANSFORM_CHANGED`=2000, `NOTIFICATION_LOCAL_TRANSFORM_CHANGED`=35, `NOTIFICATION_DRAW`=30, `NOTIFICATION_VISIBILITY_CHANGED`=31, `NOTIFICATION_ENTER_CANVAS`=32, `NOTIFICATION_EXIT_CANVAS`=33, `NOTIFICATION_WORLD_2D_CHANGED`=36
- `TextureFilter`: `TEXTURE_FILTER_PARENT_NODE`=0, `TEXTURE_FILTER_NEAREST`=1, `TEXTURE_FILTER_LINEAR`=2, `TEXTURE_FILTER_NEAREST_WITH_MIPMAPS`=3, `TEXTURE_FILTER_LINEAR_WITH_MIPMAPS`=4, `TEXTURE_FILTER_NEAREST_WITH_MIPMAPS_ANISOTROPIC`=5, `TEXTURE_FILTER_LINEAR_WITH_MIPMAPS_ANISOTROPIC`=6, `TEXTURE_FILTER_MAX`=7
- `TextureRepeat`: `TEXTURE_REPEAT_PARENT_NODE`=0, `TEXTURE_REPEAT_DISABLED`=1, `TEXTURE_REPEAT_ENABLED`=2, `TEXTURE_REPEAT_MIRROR`=3, `TEXTURE_REPEAT_MAX`=4
- `ClipChildrenMode`: `CLIP_CHILDREN_DISABLED`=0, `CLIP_CHILDREN_ONLY`=1, `CLIP_CHILDREN_AND_DRAW`=2, `CLIP_CHILDREN_MAX`=3
- `OversamplingWithScale`: `OVERSAMPLING_WITH_SCALE_PARENT_NODE`=0, `OVERSAMPLING_WITH_SCALE_DISABLED`=1, `OVERSAMPLING_WITH_SCALE_ENABLED`=2, `OVERSAMPLING_WITH_SCALE_MAX`=3

Operations (Godot methods, 62): `_draw() virtual`, `draw_animation_slice(animation_length, slice_begin, slice_end, offset)`, `draw_arc(center, radius, start_angle, end_angle, point_count, color, width, antialiased)`, `draw_char(font, pos, char, font_size, modulate, oversampling) const`, `draw_char_outline(font, pos, char, font_size, size, modulate, oversampling) const`, `draw_circle(position, radius, color, filled, width, antialiased)`, `draw_colored_polygon(points, color, uvs, texture)`, `draw_dashed_line(from, to, color, width, dash, aligned, antialiased)`, `draw_ellipse(position, major, minor, color, filled, width, antialiased)`, `draw_ellipse_arc(center, major, minor, start_angle, end_angle, point_count, color, width, antialiased)`, `draw_end_animation()`, `draw_lcd_texture_rect_region(texture, rect, src_rect, modulate)`, `draw_line(from, to, color, width, antialiased)`, `draw_mesh(mesh, texture, transform, modulate)`, `draw_msdf_texture_rect_region(texture, rect, src_rect, modulate, outline, pixel_range, scale)`, `draw_multiline(points, color, width, antialiased)`, `draw_multiline_colors(points, colors, width, antialiased)`, `draw_multiline_string(font, pos, text, alignment, width, font_size, max_lines, modulate, brk_flags, justification_flags, direction, orientation, oversampling) const`, `draw_multiline_string_outline(font, pos, text, alignment, width, font_size, max_lines, size, modulate, brk_flags, justification_flags, direction, orientation, oversampling) const`, `draw_multimesh(multimesh, texture)`, `draw_polygon(points, colors, uvs, texture)`, `draw_polyline(points, color, width, antialiased)`, `draw_polyline_colors(points, colors, width, antialiased)`, `draw_primitive(points, colors, uvs, texture)`, `draw_rect(rect, color, filled, width, antialiased)`, `draw_set_transform(position, rotation, scale)`, `draw_set_transform_matrix(xform)`, `draw_string(font, pos, text, alignment, width, font_size, modulate, justification_flags, direction, orientation, oversampling) const`, `draw_string_outline(font, pos, text, alignment, width, font_size, size, modulate, justification_flags, direction, orientation, oversampling) const`, `draw_style_box(style_box, rect)`, `draw_texture(texture, position, modulate)`, `draw_texture_rect(texture, rect, tile, modulate, transpose)`, `draw_texture_rect_region(texture, rect, src_rect, modulate, transpose, clip_uv)`, `force_update_transform()`, `get_canvas() const`, `get_canvas_item() const`, `get_canvas_layer_node() const`, `get_canvas_transform() const`, `get_global_mouse_position() const`, `get_global_transform() const`, `get_global_transform_with_canvas() const`, `get_instance_shader_parameter(name) const`, `get_local_mouse_position() const`, `get_screen_transform() const`, `get_transform() const`, `get_viewport_rect() const`, `get_viewport_transform() const`, `get_visibility_layer_bit(layer) const`, `get_world_2d() const`, `hide()`, `is_local_transform_notification_enabled() const`, `is_transform_notification_enabled() const`, `is_visible_in_tree() const`, `make_canvas_position_local(viewport_point) const`, `make_input_local(event) const`, `move_to_front()`, `queue_redraw()`, `set_instance_shader_parameter(name, value)`, `set_notify_local_transform(enable)`, `set_notify_transform(enable)`, `set_visibility_layer_bit(layer, enabled)`, `show()`.

#### 2.1.1 Visibility propagation

- `is_visible_in_tree() = visible && parent_visible_in_tree` (`scene/main/canvas_item.cpp:72-75`).
- `set_visible`: no-op if unchanged; if the parent is not visible in tree, only `NOTIFICATION_VISIBILITY_CHANGED` is
  sent to self (no RS change, no propagation) (`scene/main/canvas_item.cpp:86-100`).
- `_handle_visibility_change(v)`: sets RS visibility, sends `NOTIFICATION_VISIBILITY_CHANGED` (the `visibility_changed`
  signal is emitted by Node from that notification), then `queue_redraw()` if becoming visible or emits `hidden` if
  becoming hidden, then recurses into all CanvasItem children (top-level children too)
  (`scene/main/canvas_item.cpp:102-121`). A child whose own `visible` is false only records the parent flag and stops
  (`scene/main/canvas_item.cpp:77-84`).
- On ENTER_TREE the parent-visibility flag comes from the parent CanvasItem, else a CanvasLayer's `visible`, else the
  enclosing Window's `visible` (and it connects to the window's `visibility_changed`); a non-Window Viewport counts as
  visible (`scene/main/canvas_item.cpp:384-426`). A newly entered visible item gets a VISIBILITY_CHANGED notification
  (`scene/main/canvas_item.cpp:431-434`).
- Control reacts to VISIBILITY_CHANGED: hidden → `Viewport::_gui_hide_control(this)` (drops hover/focus/drag refs);
  shown → `update_maximum_size()` + `_size_changed()` (`scene/gui/control.cpp:4644-4653`).

#### 2.1.2 Redraw cycle

- `queue_redraw()` is a no-op outside the tree or if already pending; otherwise defers `_redraw_callback`
  (`scene/main/canvas_item.cpp:553-565`). Many redraw requests per frame collapse into one.
- `_redraw_callback`: clears the RS command list, and if visible in tree sets `drawing = true`, sets the TextServer
  oversampling, sends `NOTIFICATION_DRAW`, emits `draw`, calls the script `_draw`, then clears `drawing`
  (`scene/main/canvas_item.cpp:143-181`). Draw order inside one item is therefore: C++ `_notification(DRAW)` of each
  class from base to derived (Control's DRAW handler runs first, then the widget's), then `draw` signal handlers, then
  script `_draw`.
- Every `draw_*` call is rejected outside that window with "Drawing is only allowed inside this node's `_draw()`..."
  (`ERR_DRAW_GUARD`, `scene/main/canvas_item.cpp:53-54`). `draw_mesh`/`draw_multimesh` lack the guard
  (`scene/main/canvas_item.cpp:1100-1113`).
- Control's DRAW handler: updates the canvas-item transform, sets the RS custom (visibility/culling) rect to
  `Rect2(0, size)` unless `disable_visibility_clip`, and sets RS clip to `clip_contents`
  (`scene/gui/control.cpp:4617-4621`).

#### 2.1.3 Modulate, top_level, z, clip_children

- `modulate` affects the item and all descendants; `self_modulate` only the item's own commands. Both map 1:1 to RS
  (`scene/main/canvas_item.cpp:575-583`, `:655-663`). `get_modulate_in_tree()` multiplies `modulate` up the
  `get_parent_item()` chain (`scene/main/canvas_item.cpp:590-599`).
- `top_level`: `get_parent_item()` returns null for a top-level item (`scene/main/canvas_item.cpp:646-653`), so it is
  re-parented directly to the canvas (`_enter_canvas`, `scene/main/canvas_item.cpp:258-309`) and ignores parent
  transform/clip. Toggling it in tree runs exit-canvas, flag change, enter-canvas, notifies transform and tells the
  Viewport (`scene/main/canvas_item.cpp:601-624`). Control uses top-level for popups/tooltips and treats every
  top-level control as a GUI root (`scene/gui/control.cpp:4542-4572`).
- Root canvas items are added to group `_root_canvas<id>`; `update_draw_order()` on such items calls
  `_top_level_raise_self` deferred, which sets the RS draw index to the CanvasLayer sort index or
  `Viewport::gui_get_canvas_sort_index()` (`scene/main/canvas_item.cpp:246-256`, `:534-547`). Otherwise draw index =
  child index. `move_to_front()` = `get_parent()->move_child(this, -1)` (`scene/main/canvas_item.cpp:567-573`).
- `z_index` must be in `[RSE::CANVAS_ITEM_Z_MIN, RSE::CANVAS_ITEM_Z_MAX]` (error otherwise)
  (`scene/main/canvas_item.cpp:769-775`); effective z adds the parent's effective z when `z_as_relative`
  (`scene/main/canvas_item.cpp:796-806`).
- `clip_children` (`CLIP_CHILDREN_ONLY`/`AND_DRAW`) maps to an RS canvas-group mode, ignored on CanvasGroup
  (`scene/main/canvas_item.cpp:1860-1877`). This is the stencil-like "children clipped to parent's alpha"; distinct
  from Control's rectangular `clip_contents`.

#### 2.1.4 Draw primitives and what a renderer needs

Defaults are from the bindings (`scene/main/canvas_item.cpp:1495-1526`). `width = -1` means a thin (1 physical pixel,
non-scaling) primitive in RS terms.

| Primitive | Semantics | RS command(s) / renderer requirement |
|---|---|---|
| `draw_line(from,to,color,width=-1,aa=false)` | single segment | `canvas_item_add_line` (`:855-860`) — thick line quad, AA feather |
| `draw_dashed_line(...,width=-1,dash=2,aligned=true,aa=false)` | `dash<=0` error; shorter than one dash → plain line; step count odd (decremented if even); `aligned` centres the pattern and ends exactly at `to` | `canvas_item_add_multiline` (`:819-853`) |
| `draw_polyline(points,color,width,aa)` / `_colors` | connected strip | `canvas_item_add_polyline` (`:862-875`) — joints, per-vertex colors |
| `draw_multiline(points,color,...)` / `_colors` | disjoint segment pairs | `canvas_item_add_multiline` (`:902-915`) |
| `draw_rect(rect,color,filled=true,width=-1,aa=false)` | rect is `abs()`ed; filled ignores width (warns if width != -1); outline with `width >= w or h` becomes a filled rect grown by width/2; else closed 5-point polyline | `canvas_item_add_rect` / `add_polyline` (`:917-944`) |
| `draw_ellipse(pos,major,minor,color,filled=true,width=-1,aa)` / `draw_circle` | filled → RS ellipse; outline with width >= 2·max radius → filled ellipse grown by width/2; else 64-segment closed polyline | `canvas_item_add_ellipse` / `add_polyline` (`:946-987`) |
| `draw_arc` / `draw_ellipse_arc(center,major,minor,start,end,point_count,color,width,aa)` | `point_count` points evenly over `clamp(end-start, -TAU, TAU)` | polyline (`:877-900`) |
| `draw_texture(tex,pos,modulate=white)` | | `Texture2D::draw` (`:989-996`) — textured quad |
| `draw_texture_rect(tex,rect,tile,modulate,transpose=false)` | stretch or tile into rect | `Texture2D::draw_rect` (`:998-1004`) — needs repeat sampling for tile |
| `draw_texture_rect_region(tex,rect,src_rect,modulate,transpose=false,clip_uv=true)` | sub-region, used by StyleBoxTexture/NinePatch/font glyphs | `Texture2D::draw_rect_region` (`:1006-1011`) |
| `draw_msdf_texture_rect_region(tex,rect,src,modulate,outline=0,pixel_range=4,scale=1)` | MSDF glyph quad | `canvas_item_add_msdf_texture_rect_region` (`:1013-1018`) — MSDF shader with outline |
| `draw_lcd_texture_rect_region(tex,rect,src,modulate)` | subpixel-AA glyph quad | `canvas_item_add_lcd_texture_rect_region` (`:1020-1025`) — dual-source/LCD blend |
| `draw_style_box(sb,rect)` | delegates to `StyleBox::draw` | (`:1027-1034`) — StyleBoxFlat needs rounded/bevelled AA polygons + shadow; Texture needs nine-patch |
| `draw_primitive(points,colors,uvs,tex)` | 1–4 points | `canvas_item_add_primitive` (`:1036-1042`) |
| `draw_polygon(points,colors,uvs=[],tex)` / `draw_colored_polygon` | AtlasTexture UVs are remapped into the atlas region | `canvas_item_add_polygon` (`:1072-1098`) — triangulation of simple polygons |
| `draw_string(font,pos,text,align=LEFT,width=-1,font_size=16,modulate=white,jst=KASHIDA|WORD_BOUND,dir=AUTO,orient=HORIZONTAL,oversampling=0)` | `pos` is the baseline-left | `Font::draw_string` (`:1115-1121`) — shaping + glyph quads |
| `draw_multiline_string(..., max_lines=-1, brk=MANDATORY|WORD_BOUND, ...)` | wraps at `width` | `Font::draw_multiline_string` (`:1123-1129`) |
| `draw_string_outline` / `draw_multiline_string_outline(..., size=1, ...)` | outline pass only | (`:1131-1145`) |
| `draw_char(font,pos,char,font_size,modulate,oversampling)` / `_outline` | `char.length() != 1` is an error | `Font::draw_char` (`:1147-1163`) |
| `draw_set_transform(pos,rot=0,scale=1)` / `_matrix` | sets transform for subsequent commands of this item | `canvas_item_add_set_transform` (`:1044-1057`) |
| `draw_animation_slice` / `draw_end_animation` | time-sliced command visibility | (`:1058-1070`) — not needed by built-in controls |

A self-rendered renderer therefore needs, per canvas item: an ordered command list (rect, line, polyline, multiline,
polygon, primitive, textured rect/region with transpose and clip_uv, nine-patch, MSDF and LCD glyph quads, ellipse,
set-transform), item transform, modulate/self_modulate, optional rectangular clip (`clip_contents`), optional
canvas-group alpha clip (`clip_children`), z index / draw index, and visibility.

#### 2.1.5 Oracles

No dedicated CanvasItem draw-primitive tests exist in `tests/scene/` for UI; CanvasItem behaviour is exercised
indirectly by `tests/scene/test_control.cpp` and `tests/scene/test_viewport.cpp` (visibility → hover/focus loss).

### 2.2 Control

Role: `CanvasItem` subclass (`scene/gui/control.h:45`) adding a rectangle relative to a parent, layout, theme lookup,
focus and GUI input. It creates one internal helper: a `ThemeOwner` allocated in the constructor
(`scene/gui/control.cpp:5166-5172`). An optional `OffsetTransform` struct is lazily allocated on first enable and never
freed until destruction (`scene/gui/control.cpp:2311-2327`, `:4371-4377`). Physics interpolation is forced off
(`scene/gui/control.cpp:5171`).

**Coverage reference — Godot `Control`** (declared `scene/gui/control.h:45` (`: CanvasItem`); binds `scene/gui/control.cpp:4671`; reference `doc/classes/Control.xml`). Base class for all GUI controls. Adapts its position and size based on its parent control.

| Configurable aspect (Godot property) | Type | Default | Bound at `control.cpp` |
|---|---|---|---|
| `accessibility_controls_nodes` | NodePath[] | `[]` | 5026 |
| `accessibility_described_by_nodes` | NodePath[] | `[]` | 5027 |
| `accessibility_description` | String | `""` | 5024 |
| `accessibility_flow_to_nodes` | NodePath[] | `[]` | 5029 |
| `accessibility_labeled_by_nodes` | NodePath[] | `[]` | 5028 |
| `accessibility_live` | AccessibilityServer.AccessibilityLiveMode | `0` | 5025 |
| `accessibility_name` | String | `""` | 5023 |
| `anchor_bottom` | float | `0.0` | 4953 |
| `anchor_left` | float | `0.0` | 4950 |
| `anchor_right` | float | `0.0` | 4952 |
| `anchor_top` | float | `0.0` | 4951 |
| `auto_translate` | bool | — | 4996 |
| `clip_contents` | bool | `false` | 4910 |
| `custom_maximum_size` | Vector2 | `Vector2(-1, -1)` | 4908 |
| `custom_minimum_size` | Vector2 | `Vector2(0, 0)` | 4907 |
| `focus_behavior_recursive` | Control.FocusBehaviorRecursive | `0` | 5011 |
| `focus_mode` | Control.FocusMode | `0` | 5010 |
| `focus_neighbor_bottom` | NodePath | `NodePath("")` | 5007 |
| `focus_neighbor_left` | NodePath | `NodePath("")` | 5004 |
| `focus_neighbor_right` | NodePath | `NodePath("")` | 5006 |
| `focus_neighbor_top` | NodePath | `NodePath("")` | 5005 |
| `focus_next` | NodePath | `NodePath("")` | 5008 |
| `focus_previous` | NodePath | `NodePath("")` | 5009 |
| `global_position` | Vector2 | — | 4968 |
| `grow_horizontal` | Control.GrowDirection | `1` | 4962 |
| `grow_vertical` | Control.GrowDirection | `1` | 4963 |
| `layout_direction` | Control.LayoutDirection | `0` | 4992 |
| `localize_numeral_system` | bool | `true` | 4991 |
| `mouse_behavior_recursive` | Control.MouseBehaviorRecursive | `0` | 5015 |
| `mouse_default_cursor_shape` | Control.CursorShape | `0` | 5017 |
| `mouse_filter` | Control.MouseFilter | `0` | 5014 |
| `mouse_force_pass_scroll_events` | bool | `true` | 5016 |
| `offset_bottom` | float | `0.0` | 4959 |
| `offset_left` | float | `0.0` | 4956 |
| `offset_right` | float | `0.0` | 4958 |
| `offset_top` | float | `0.0` | 4957 |
| `offset_transform_enabled` | bool | `false` | 4981 |
| `offset_transform_pivot` | Vector2 | `Vector2(0, 0)` | 4986 |
| `offset_transform_pivot_ratio` | Vector2 | `Vector2(0.5, 0.5)` | 4987 |
| `offset_transform_position` | Vector2 | `Vector2(0, 0)` | 4982 |
| `offset_transform_position_ratio` | Vector2 | `Vector2(0, 0)` | 4983 |
| `offset_transform_rotation` | float | `0.0` | 4985 |
| `offset_transform_scale` | Vector2 | `Vector2(1, 1)` | 4984 |
| `offset_transform_visual_only` | bool | `true` | 4988 |
| `pivot_offset` | Vector2 | `Vector2(0, 0)` | 4972 |
| `pivot_offset_ratio` | Vector2 | `Vector2(0, 0)` | 4973 |
| `position` | Vector2 | `Vector2(0, 0)` | 4967 |
| `propagate_maximum_size` | bool | `false` | 4909 |
| `rotation` | float | `0.0` | 4969 |
| `rotation_degrees` | float | — | 4970 |
| `scale` | Vector2 | `Vector2(1, 1)` | 4971 |
| `shortcut_context` | Node | — | 5020 |
| `size` | Vector2 | `Vector2(0, 0)` | 4966 |
| `size_flags_horizontal` | Control.SizeFlags (flags) | `1` | 4976 |
| `size_flags_stretch_ratio` | float | `1.0` | 4978 |
| `size_flags_vertical` | Control.SizeFlags (flags) | `1` | 4977 |
| `theme` | Theme | — | 5032 |
| `theme_type_variation` | StringName | `&""` | 5033 |
| `tooltip_auto_translate_mode` | Node.AutoTranslateMode | `0` | 5001 |
| `tooltip_text` | String | `""` | 5000 |
| `translation_context` | StringName | `&""` | 4993 |

Overridden inherited defaults: `physics_interpolation_mode` = `2`.

Events (Godot signals; see the prose for firing rules): `focus_entered()` (control.cpp:5138); `focus_exited()` (control.cpp:5139); `gui_input(event: InputEvent)` (control.cpp:5135); `maximum_size_changed()` (control.cpp:5141); `minimum_size_changed()` (control.cpp:5142); `mouse_entered()` (control.cpp:5136); `mouse_exited()` (control.cpp:5137); `resized()` (control.cpp:5133); `size_flags_changed()` (control.cpp:5140); `theme_changed()` (control.cpp:5144).

Enumerated options:
- `FocusMode`: `FOCUS_NONE`=0, `FOCUS_CLICK`=1, `FOCUS_ALL`=2, `FOCUS_ACCESSIBILITY`=3
- `FocusBehaviorRecursive`: `FOCUS_BEHAVIOR_INHERITED`=0, `FOCUS_BEHAVIOR_DISABLED`=1, `FOCUS_BEHAVIOR_ENABLED`=2
- `MouseBehaviorRecursive`: `MOUSE_BEHAVIOR_INHERITED`=0, `MOUSE_BEHAVIOR_DISABLED`=1, `MOUSE_BEHAVIOR_ENABLED`=2
- `(constants)`: `NOTIFICATION_RESIZED`=40, `NOTIFICATION_MOUSE_ENTER`=41, `NOTIFICATION_MOUSE_EXIT`=42, `NOTIFICATION_MOUSE_ENTER_SELF`=60, `NOTIFICATION_MOUSE_EXIT_SELF`=61, `NOTIFICATION_FOCUS_ENTER`=43, `NOTIFICATION_FOCUS_EXIT`=44, `NOTIFICATION_THEME_CHANGED`=45, `NOTIFICATION_SCROLL_BEGIN`=47, `NOTIFICATION_SCROLL_END`=48, `NOTIFICATION_LAYOUT_DIRECTION_CHANGED`=49
- `CursorShape`: `CURSOR_ARROW`=0, `CURSOR_IBEAM`=1, `CURSOR_POINTING_HAND`=2, `CURSOR_CROSS`=3, `CURSOR_WAIT`=4, `CURSOR_BUSY`=5, `CURSOR_DRAG`=6, `CURSOR_CAN_DROP`=7, `CURSOR_FORBIDDEN`=8, `CURSOR_VSIZE`=9, `CURSOR_HSIZE`=10, `CURSOR_BDIAGSIZE`=11, `CURSOR_FDIAGSIZE`=12, `CURSOR_MOVE`=13, `CURSOR_VSPLIT`=14, `CURSOR_HSPLIT`=15, `CURSOR_HELP`=16
- `LayoutPreset`: `PRESET_TOP_LEFT`=0, `PRESET_TOP_RIGHT`=1, `PRESET_BOTTOM_LEFT`=2, `PRESET_BOTTOM_RIGHT`=3, `PRESET_CENTER_LEFT`=4, `PRESET_CENTER_TOP`=5, `PRESET_CENTER_RIGHT`=6, `PRESET_CENTER_BOTTOM`=7, `PRESET_CENTER`=8, `PRESET_LEFT_WIDE`=9, `PRESET_TOP_WIDE`=10, `PRESET_RIGHT_WIDE`=11, `PRESET_BOTTOM_WIDE`=12, `PRESET_VCENTER_WIDE`=13, `PRESET_HCENTER_WIDE`=14, `PRESET_FULL_RECT`=15
- `LayoutPresetMode`: `PRESET_MODE_MINSIZE`=0, `PRESET_MODE_KEEP_WIDTH`=1, `PRESET_MODE_KEEP_HEIGHT`=2, `PRESET_MODE_KEEP_SIZE`=3
- `SizeFlags` (bitfield): `SIZE_SHRINK_BEGIN`=0, `SIZE_FILL`=1, `SIZE_EXPAND`=2, `SIZE_EXPAND_FILL`=3, `SIZE_SHRINK_CENTER`=4, `SIZE_SHRINK_END`=8
- `MouseFilter`: `MOUSE_FILTER_STOP`=0, `MOUSE_FILTER_PASS`=1, `MOUSE_FILTER_IGNORE`=2
- `GrowDirection`: `GROW_DIRECTION_BEGIN`=0, `GROW_DIRECTION_END`=1, `GROW_DIRECTION_BOTH`=2
- `Anchor`: `ANCHOR_BEGIN`=0, `ANCHOR_END`=1
- `LayoutDirection`: `LAYOUT_DIRECTION_INHERITED`=0, `LAYOUT_DIRECTION_APPLICATION_LOCALE`=1, `LAYOUT_DIRECTION_LTR`=2, `LAYOUT_DIRECTION_RTL`=3, `LAYOUT_DIRECTION_SYSTEM_LOCALE`=4, `LAYOUT_DIRECTION_MAX`=5, `LAYOUT_DIRECTION_LOCALE`=1
- `TextDirection`: `TEXT_DIRECTION_INHERITED`=3, `TEXT_DIRECTION_AUTO`=0, `TEXT_DIRECTION_LTR`=1, `TEXT_DIRECTION_RTL`=2

Operations (Godot methods, 100): `_accessibility_get_contextual_info() virtual const`, `_can_drop_data(at_position, data) virtual const`, `_drop_data(at_position, data) virtual`, `_get_accessibility_container_name(node) virtual const`, `_get_cursor_shape(at_position) virtual const`, `_get_drag_data(at_position) virtual`, `_get_maximum_size() virtual const`, `_get_minimum_size() virtual const`, `_get_tooltip(at_position) virtual const`, `_get_tooltip_auto_translate_mode_at(at_position) virtual const`, `_gui_input(event) virtual`, `_has_point(point) virtual const`, `_make_custom_tooltip(for_text) virtual const`, `_structured_text_parser(args, text) virtual const`, `accept_event()`, `accessibility_drag()`, `accessibility_drop()`, `add_theme_color_override(name, color)`, `add_theme_constant_override(name, constant)`, `add_theme_font_override(name, font)`, `add_theme_font_size_override(name, font_size)`, `add_theme_icon_override(name, texture)`, `add_theme_stylebox_override(name, stylebox)`, `begin_bulk_theme_override()`, `end_bulk_theme_override()`, `find_next_valid_focus() const`, `find_prev_valid_focus() const`, `find_valid_focus_neighbor(side) const`, `force_drag(data, preview)`, `get_anchor(side) const`, `get_begin() const`, `get_bound_minimum_size() const`, `get_combined_maximum_size() const`, `get_combined_minimum_size() const`, `get_combined_pivot_offset() const`, `get_cursor_shape(at_position) const`, `get_end() const`, `get_focus_mode_with_override() const`, `get_focus_neighbor(side) const`, `get_global_rect() const`, `get_maximum_size() const`, `get_minimum_size() const`, `get_mouse_filter_with_override() const`, `get_offset(offset) const`, `get_parent_area_size() const`, `get_parent_control() const`, `get_rect() const`, `get_screen_position() const`, `get_theme_color(name, theme_type) const`, `get_theme_constant(name, theme_type) const`, `get_theme_default_base_scale() const`, `get_theme_default_font() const`, `get_theme_default_font_size() const`, `get_theme_font(name, theme_type) const`, `get_theme_font_size(name, theme_type) const`, `get_theme_icon(name, theme_type) const`, `get_theme_stylebox(name, theme_type) const`, `get_tooltip(at_position) const`, `grab_click_focus()`, `grab_focus(hide_focus)`, `has_focus(ignore_hidden_focus) const`, `has_theme_color(name, theme_type) const`, `has_theme_color_override(name) const`, `has_theme_constant(name, theme_type) const`, `has_theme_constant_override(name) const`, `has_theme_font(name, theme_type) const`, `has_theme_font_override(name) const`, `has_theme_font_size(name, theme_type) const`, `has_theme_font_size_override(name) const`, `has_theme_icon(name, theme_type) const`, `has_theme_icon_override(name) const`, `has_theme_stylebox(name, theme_type) const`, `has_theme_stylebox_override(name) const`, `is_drag_successful() const`, `is_layout_rtl() const`, `release_focus()`, `remove_theme_color_override(name)`, `remove_theme_constant_override(name)`, `remove_theme_font_override(name)`, `remove_theme_font_size_override(name)`, `remove_theme_icon_override(name)`, `remove_theme_stylebox_override(name)`, `reset_size()`, `set_anchor(side, anchor, keep_offset, push_opposite_anchor)`, `set_anchor_and_offset(side, anchor, offset, push_opposite_anchor)`, `set_anchors_and_offsets_preset(preset, resize_mode, margin)`, `set_anchors_preset(preset, keep_offsets)`, `set_begin(position)`, `set_drag_forwarding(drag_func, can_drop_func, drop_func)`, `set_drag_preview(control)`, `set_end(position)`, `set_focus_neighbor(side, neighbor)`, `set_global_position(position, keep_offsets)`, `set_offset(side, offset)`, `set_offsets_preset(preset, resize_mode, margin)`, `set_position(position, keep_offsets)`, `set_size(size, keep_offsets)`, `update_maximum_size()`, `update_minimum_size()`, `warp_mouse(position)`.

Extra enum not in the API table: `LayoutMode { LAYOUT_MODE_POSITION, LAYOUT_MODE_ANCHORS, LAYOUT_MODE_CONTAINER,
LAYOUT_MODE_UNCONTROLLED }` (`scene/gui/control.h:160-165`), exposed as the internal property `layout_mode`
(`scene/gui/control.cpp:4911-4912`), and the internal property `anchors_preset` (default `-1`,
`scene/gui/control.cpp:4946-4947`).

#### 2.2.1 Parent relations and the parent rect

- On PARENTED: `parent_control` / `parent_window` are set from the direct parent (only if it is a Control / Window),
  theme owner assigned, layout mode, focus and mouse recursive behaviour recomputed (`scene/gui/control.cpp:4498-4509`).
- On ENTER_CANVAS the control walks up CanvasItem parents (stopping at top-level); if no Control ancestor is found
  before a non-CanvasItem, it is a **GUI root control**: registered via `Viewport::_gui_add_root_control` (stored in
  `data.RI`) and the parent's `child_order_changed` marks root order dirty (`scene/gui/control.cpp:4542-4572`). It
  connects to the parent CanvasItem's `item_rect_changed`, or the viewport's `size_changed` if it has no parent item,
  to re-run `_size_changed` (`scene/gui/control.cpp:4574-4583`).
- `get_parent_anchorable_rect()`: empty if not in tree; parent CanvasItem's `get_anchorable_rect()` (for Control =
  `Rect2(0, size)`, `scene/gui/control.cpp:1605-1608`), else the viewport visible rect (in editor, the project
  viewport size) (`scene/gui/control.cpp:708-734`). `get_parent_area_size()` is its size (`:736-739`).

#### 2.2.2 Anchors, offsets and the size cache

The rectangle is stored as `anchor[4]` (fractions of the parent rect, index = `Side` L,T,R,B) and `offset[4]`
(pixels). Edge `i` = `offset[i] + anchor[i] * parent_size[i & 1]`.

`_size_changed()` (`scene/gui/control.cpp:2165-2258`) is the single place that recomputes `pos_cache`/`size_cache`:
1. Compute the four edges from anchors/offsets and the parent anchorable rect (`:2166-2177`).
2. If the combined minimum width exceeds the width: grow according to `grow_horizontal` — BEGIN shifts position left
   by the deficit, BOTH shifts by half, END keeps position; width := min width (`:2182-2190`).
3. If `combined_maximum_size.x >= 0` and smaller than width: shrink with the same grow rule (`:2192-2200`).
4. RTL: `pos.x = parent.size.x + 2*parent.pos.x - pos.x - size.x` (mirror inside the parent) (`:2202-2204`).
5. Same min/max clamp vertically with `grow_vertical` (`:2206-2224`).
6. If position or size changed approximately (`is_equal_approx`), and in tree: `_notify_transform()` first (so global
   transform is fresh), then `item_rect_changed(size_changed)` (redraws if size changed, emits `item_rect_changed`),
   then `NOTIFICATION_RESIZED` if the size changed (`:2241-2250`). `NOTIFICATION_RESIZED` emits `resized`
   (`:4613-4615`). Pure position changes only update the RS transform (`:2252-2254`).

Exact setter semantics:

| Method | Semantics |
|---|---|
| `set_anchor(side, a, keep_offset=false (script) / true (C++), push_opposite=true)` | Stores the anchor; if it crosses the opposite anchor (L>R or T>B), either pushes the opposite anchor to the same value or clamps this one. If `!keep_offset`, rewrites offsets so the edge (and the pushed opposite edge) stays at the same pixel position. Calls `_size_changed` if in tree, then `queue_redraw` (`scene/gui/control.cpp:790-821`; script default `DEFVAL(false)` at `:4690`). |
| `set_offset(side, v)` | No-op if equal; else `_size_changed` (`:830-839`). |
| `set_anchor_and_offset(side, a, off, push=false (script))` | `set_anchor(side,a,false,push)` then `set_offset` (`:848-852`, `:4694`). |
| `set_begin(p)` / `set_end(p)` | Set offsets L,T / R,B directly; `set_begin` rejects non-finite (`:854-885`). |
| `set_position(p, keep_offsets=false)` | `keep_offsets` → recompute anchors so offsets stay; else recompute offsets for `Rect2(p, size_cache)` with current anchors; RTL mirrors x first (`_compute_offsets`/`_compute_anchors`, `:921-949`, `:1468-1485`). `_compute_anchors` fails if the parent size is 0 on either axis (`:923-924`). |
| `set_global_position(p, keep)` | Converts through the parent's inverse global transform and subtracts the internal (pivot/rotation/scale) origin (`:1496-1503`). |
| `set_size(s, keep_offsets=false)` | Rejects non-finite; clamps to `[combined_min, combined_max(>=0)]`; clears `expanded_by_desired_size`; recomputes offsets (or anchors) for `Rect2(pos_cache, s)` (`:1525-1561`). Setting size on a control whose opposite anchors differ prints a warning before `_ready` (`:1516-1523`). |
| `reset_size()` | `set_size(Size2())` → shrinks to combined minimum (`:1568-1571`). |
| `set_rect(r)` | Resets all anchors to 0 then computes offsets for `r` — fast path used by containers (`:1573-1583`). |
| `get_rect()` / `get_global_rect()` / `get_screen_rect()` | `Rect2(xform.origin, xform.scale * size)` of local / global / screen transform; rotation is ignored (`:1585-1603`). |

#### 2.2.3 Presets and grow direction

- `set_anchors_preset(preset, keep_offsets)` assigns each anchor to 0, 0.5 or 1 per preset (table at
  `scene/gui/control.cpp:1146-1261`), calling `set_anchor(side, v, keep_offsets)` four times. Script default
  `keep_offsets=false` (`:4685`) whereas the C++ default is `true` (`scene/gui/control.h` declaration).
- `set_offsets_preset(preset, mode=MINSIZE, margin=0)` (`:1263-1397`): new size = current size, with x replaced by
  `get_minimum_size().x` for `MINSIZE`/`KEEP_HEIGHT`, y replaced for `MINSIZE`/`KEEP_WIDTH` (note: `get_minimum_size`,
  not the combined minimum) (`:1269-1276`). Offsets are computed so the rect sits at the preset location with `margin`
  inset from the parent edge(s) and `parent_rect.position` added. Then `_size_changed`.
- `set_anchors_and_offsets_preset` = both (`:1399-1403`).
- `set_grow_direction_preset(preset)`: left-ish presets → h END, right-ish → h BEGIN, centred/wide → h BOTH; top-ish →
  v END, bottom-ish → v BEGIN, centred/vertical-wide → v BOTH (`:1405-1462`).
- Preset detection `_get_anchors_layout_preset` returns the matching preset from exact anchor values, else `-1`
  (custom) (`:1071-1144`). Setting the `anchors_preset` property applies anchors, then offsets with `KEEP_SIZE` for
  the 9 point presets and `MINSIZE` for the 7 wide presets, then grow directions (`:1014-1069`).

| Preset | anchors L,T,R,B | grow h / v |
|---|---|---|
| TOP_LEFT | 0,0,0,0 | END / END |
| TOP_RIGHT | 1,0,1,0 | BEGIN / END |
| BOTTOM_LEFT | 0,1,0,1 | END / BEGIN |
| BOTTOM_RIGHT | 1,1,1,1 | BEGIN / BEGIN |
| CENTER_LEFT | 0,.5,0,.5 | END / BOTH |
| CENTER_TOP | .5,0,.5,0 | BOTH / END |
| CENTER_RIGHT | 1,.5,1,.5 | BEGIN / BOTH |
| CENTER_BOTTOM | .5,1,.5,1 | BOTH / BEGIN |
| CENTER | .5,.5,.5,.5 | BOTH / BOTH |
| LEFT_WIDE | 0,0,0,1 | END / BOTH |
| TOP_WIDE | 0,0,1,0 | BOTH / END |
| RIGHT_WIDE | 1,0,1,1 | BEGIN / BOTH |
| BOTTOM_WIDE | 0,1,1,1 | BOTH / BEGIN |
| VCENTER_WIDE | .5,0,.5,1 | BOTH / BOTH |
| HCENTER_WIDE | 0,.5,1,.5 | BOTH / BOTH |
| FULL_RECT | 0,0,1,1 | BOTH / BOTH |

#### 2.2.4 Layout modes

`_get_layout_mode()` (`scene/gui/control.cpp:978-999`): no parent Control → `UNCONTROLLED`; parent is a `Container` →
`CONTAINER`; anchors not all 0 → `ANCHORS`; else the stored POSITION/ANCHORS value. Setting `layout_mode = POSITION`
resets to the TOP_LEFT preset with `KEEP_SIZE` and TOP_LEFT grow directions (`:951-968`). In a Container, the
properties `offset_*`, `anchor_*`, `position`, `rotation`, `scale`, `size` are owned by the container (editor marks
them read-only, `:305-318`, `:568-578`, `:643-656`); at runtime nothing prevents setting them, the container simply
overwrites them on the next sort.

#### 2.2.5 Transform: pivot, rotation, scale, offset transform

- Internal transform = `T(pivot) · R(rotation) · S(scale) · T(-pivot)` with `pivot = pivot_offset + pivot_offset_ratio
  * size` (`scene/gui/control.cpp:743-753`, `:1695-1699`); full local transform adds `position`
  (`:771-776`).
- When `gui_snap_controls_to_pixels` is on and rotation is a multiple of 90° (`|sin(4θ)| < 1e-5`), the RS transform
  origin is floored after +0.5 (`:755-769`); `get_transform()` itself is not snapped.
- `set_scale` replaces a 0 component by `CMP_EPSILON` (`:1610-1627`). Rotation/scale/pivot setters redraw and notify
  transform only; they do not change `size` or the layout rect.
- Offset transform (4.7): when enabled, `T(pivot+translation) · R · S · T(-pivot)` with `translation = position +
  position_ratio*size`, `pivot = pivot + pivot_ratio*size` (`:2508-2519`). `visual_only = true` (default) applies it
  only to the RS transform after snapping (`:765-767`); `false` folds it into `get_transform()` and hence hit testing
  (`:748-750`).

#### 2.2.6 Minimum, maximum and desired size

- `get_minimum_size()` is the virtual each widget overrides (script `_get_minimum_size`), default `(0,0)`
  (`scene/gui/control.cpp:1935-1940`). `get_combined_minimum_size()` = `max(get_minimum_size(), custom_minimum_size)`
  cached until invalidated (`:2131-2148`). `get_bound_minimum_size()` clamps that by the combined maximum
  (`:2150-2163`).
- `get_maximum_size()` (virtual `_get_maximum_size`, default `(-1,-1)` = unbounded) (`:1813-1818`).
  `get_combined_maximum_size()` takes the per-axis min of the virtual, `custom_maximum_size` and the
  `parent_maximum_size_cache`, where `-1` means "none" (`:1820-1862`). `set_custom_maximum_size` normalises negative
  components to `-1` and ignores non-finite input (`:1784-1806`).
- `propagate_maximum_size` (default false on Control, true on Container): `update_maximum_size()` pushes
  `min(inner_combined_max, combined_max)` into each non-top-level child's `parent_maximum_size_cache` and recurses,
  then (if visible) schedules deferred `_update_minimum_size`, `_update_desired_size` and `_update_maximum_size`
  (`:1732-1777`). Adding a child to a propagating control seeds the cache; removing a child resets it to `(-1,-1)`
  (`:2064-2080`).
- `update_minimum_size()` (`:1893-1928`): no-op outside tree or when `block_minimum_size_adjust`; walks **up** the
  parent-control chain clearing `minimum_size_valid` until it meets an already-invalid ancestor, a top-level control,
  or a Window that wraps controls (which gets `child_controls_changed()`). If not visible, sets `last_minimum_size =
  (-1,-1)` and returns (so it re-fires when shown). Otherwise defers `_update_minimum_size` once.
- `_update_minimum_size()` (deferred) compares the combined minimum to `last_minimum_size`; on change it calls
  `_size_changed()` then emits `minimum_size_changed` (`:1877-1891`). Containers listen to that signal on each child
  (see 2.3) and so the change bubbles up one deferred hop per level.
- `set_custom_minimum_size` ignores non-finite values and calls `update_minimum_size` (`:1942-1956`).
- Desired size (4.7, internal): `get_desired_size()` default `(0,0)` (`:2040-2042`); `get_bound_desired_size()` =
  desired clamped to `[combined_min, combined_max]` (`:2023-2038`). `grow_to_desired_size()` grows the control to the
  desired size when it exceeds the current size (and keeps tracking it while `expanded_by_desired_size`)
  (`:2044-2062`). Changes emit the internal signal `_desired_size_changed` (`:1970-1984`). Containers honour the bound
  desired size for non-FILL children (2.3).
- Layout-pending (internal): Container sets `layout_pending` while a sort is queued and clears it after sorting,
  emitting `_layout_pending_finished`; `call_on_all_layout_pending_finished(callable)` defers a call until no ancestor
  has a pending sort (`:2082-2129`).

#### 2.2.7 Size flags and stretch ratio

`size_flags_horizontal/vertical` (bitfield, default `SIZE_FILL`) and `size_flags_stretch_ratio` (default 1.0) are only
read by containers. Each setter is a no-op when unchanged and otherwise emits `size_flags_changed`
(`scene/gui/control.cpp:2266-2302`); Containers connect that to `queue_sort` (`scene/gui/container.cpp:55`).
Interpretation is in `Container::fit_child_in_rect` (2.3) and each container's sort (BoxContainer etc., other
sections): EXPAND claims a share of leftover space weighted by stretch ratio; FILL fills the allotted cell; without
FILL, SHRINK_BEGIN (0) / SHRINK_CENTER (4) / SHRINK_END (8) position the child at its (bound desired / min) size.

#### 2.2.8 Theme lookup from the Control side

- Each control has a `ThemeOwner`; its owner node is the nearest ancestor Control/Window (or self) with a `theme`
  set. `set_theme(t)` reconnects `t.changed` (deferred) to `_theme_changed` and propagates a new owner down the
  subtree; clearing the theme re-propagates the parent's owner (`scene/gui/control.cpp:3622-3652`).
  `ThemeOwner::propagate_theme_changed` recurses through Control and Window children only (any other node type breaks
  the chain), does not reassign the owner below a node that has its own theme, and sends
  `NOTIFICATION_THEME_CHANGED` to each when notifying (`scene/theme/theme_owner.cpp:130-174`).
- `get_theme_<type>(name, theme_type="")` (`scene/gui/control.cpp:3677-3699` for icon, same for
  stylebox/font/font_size/color/constant through `:3819`):
  1. If `theme_type` is empty, the class name, or `theme_type_variation`: a local override
     (`add_theme_*_override`) wins.
  2. Per-control cache keyed `[theme_type][name]`.
  3. `get_theme_type_dependencies`: for the own class/variation, the first theme in the owner chain (then the global
     context: project theme, default theme) that knows the variation provides the chain `variation → base … → native
     class → native parents`; otherwise the native class inheritance chain from ThemeDB
     (`scene/theme/theme_owner.cpp:178-226`).
  4. `get_theme_item_in_types`: for each owner node walking up (`_get_next_owner_node`), for each type in the chain,
     first hit wins; then each global context theme; finally the fallback theme's value for an empty type (default
     font/size/icon/stylebox or zero) (`scene/theme/theme_owner.cpp:228-262`). `has_theme_*` follows the same chain
     but returns false at the end instead of falling back (`scene/theme/theme_owner.cpp:264-298`).
- Accessing theme items before POSTINITIALIZE warns once (`scene/gui/control.cpp:3679-3681`).
- Overrides: `add_theme_{icon,stylebox,font}_override` connect the resource's `changed` to
  `_notify_theme_override_changed`; font size/color/constant overrides store values. Every add/remove sends
  `NOTIFICATION_THEME_CHANGED` to self only, unless inside `begin_bulk_theme_override()` /
  `end_bulk_theme_override()`, which sends a single notification at the end (`:3583-3587`, `:3990-4093`, `:4150-4161`).
  `end_bulk_theme_override` without begin is an error.
- `set_theme_type_variation` sends THEME_CHANGED to self if in tree (`:3659-3668`).
- `NOTIFICATION_THEME_CHANGED` handler (`:4633-4642`): emit `theme_changed`, clear all six caches, call
  `_update_theme_item_cache()` (ThemeDB fills each class's bound theme-item cache, `:3598-3600`), `queue_redraw`,
  `update_minimum_size`, `_size_changed`. Entering the tree sets the theme context, which emits THEME_CHANGED
  (`:4518-4521`); POSTINITIALIZE also fills the cache (`:4491-4496`). So widgets read theme values from the cache
  struct filled here, never per-draw lookups.
- `get_theme_default_base_scale/font/font_size` delegate to the owner chain (`:4133-4146`).

#### 2.2.9 Layout direction, RTL and localization

- `set_layout_direction(d)` propagates `NOTIFICATION_LAYOUT_DIRECTION_CHANGED` to the whole subtree
  (`scene/gui/control.cpp:4176-4186`).
- `is_layout_rtl()` is cached (`is_rtl_dirty`) (`:4193-4269`):
  - `INHERITED`: if project setting `internationalization/rendering/force_right_to_left_layout_direction` → true.
    Otherwise walk parents **within the same translation domain**; the first Control or Window answers. With no such
    ancestor, use the root direction (`root_layout_direction`: 1 = LTR, 2 = RTL, 3 = OS locale, else app locale
    → `TS->is_locale_right_to_left`).
  - `APPLICATION_LOCALE`: forced-RTL setting or `is_locale_right_to_left(_get_locale())`.
  - `SYSTEM_LOCALE`: forced-RTL setting or OS locale.
  - `LTR`/`RTL`: fixed.
- The cache is dirtied on POST_ENTER_TREE, ENTER/EXIT_CANVAS, TRANSLATION_CHANGED and LAYOUT_DIRECTION_CHANGED; the
  latter two also clear theme caches, redraw, `update_minimum_size`, `_size_changed` (`:4523-4527`, `:4655-4667`).
- RTL effects in Control itself: horizontal mirroring of the rect inside the parent (2.2.2 step 4) and of
  `_compute_offsets`/`_compute_anchors`/`set_offsets_preset` (`:927-929`, `:942-944`, `:1280-1283`). Widgets mirror
  their own drawing by querying `is_layout_rtl()`.
- `localize_numeral_system` (default true) toggling sends `NOTIFICATION_TRANSLATION_CHANGED` to self
  (`:4271-4280`); widgets use it to call `TS->format_number`.
- `auto_translate` (deprecated bool) maps to Node `auto_translate_mode` ALWAYS/DISABLED (`:4288-4296`).
  `translation_context` is used when a `tr()` call passes no context (`:4341-4346`).
- `structured_text_parser(type, args, text)` → script `_structured_text_parser` for `STRUCTURED_TEXT_CUSTOM`, else
  `TS->parse_structured_text` (`:4165-4174`); used by Label/LineEdit BiDi overrides.

#### 2.2.10 Tooltip API

- `tooltip_text` setter only stores (no redraw) (`scene/gui/control.cpp:4320-4324`).
- `get_tooltip(pos)` → script `_get_tooltip(pos)` if implemented, else `tooltip_text` (`:4348-4355`). Widgets with
  per-item tooltips (Tree, ItemList, TabBar, PopupMenu, RichTextLabel) override it.
- `make_custom_tooltip(text)` → script `_make_custom_tooltip` returning a Control or null (`:4364-4369`).
- `get_tooltip_auto_translate_mode_at(pos)` → script override or `tooltip_auto_translate_mode` (`:4309-4316`);
  INHERIT resolves to the control's own `can_auto_translate()` at show time (Viewport, 2.4.9).

#### 2.2.11 Drag and drop API

- `get_drag_data(pos)`: forwarded `drag_func(pos)` if set, else script `_get_drag_data`; default null = no drag
  (`scene/gui/control.cpp:2700-2716`).
- `can_drop_data(pos, data)`: forwarded or `_can_drop_data`, default false (`:2718-2735`).
- `drop_data(pos, data)`: forwarded or `_drop_data` (`:2737-2752`).
- `set_drag_forwarding(drag, can_drop, drop)`: stores three callables (any may be invalid); forwarded callables take
  precedence over the virtuals (`:2693-2698`).
- `set_drag_preview(control)`: only valid while a drag is active (`gui_is_dragging()`), else error
  (`:2889-2894`) — see 2.4.8.
- `force_drag(data, preview)`: `data` must be non-null; starts a drag immediately without threshold
  (`:2754-2763`).
- `is_drag_successful()` = viewport's flag (`:2896-2899`).
- Accessibility drag/drop uses `pos = (INF, INF)` (`:2765-2793`).

#### 2.2.12 Mouse filter and recursive behaviour

- `mouse_filter`: STOP (default for Control) consumes the event after this control's `gui_input`; PASS lets it
  continue to the parent; IGNORE excludes the control from hit testing (children may still be hit). Changing it calls
  `Viewport::_gui_update_mouse_over()` (`scene/gui/control.cpp:2559-2574`).
- `mouse_behavior_recursive`: INHERITED uses the parent's effective state (root → enabled); DISABLED forces
  `get_mouse_filter_with_override() = IGNORE` for this node and inherited descendants; ENABLED re-enables
  (`:2581-2642`). Propagation stops at descendants with a non-INHERITED value (`:2630-2642`).
- `mouse_force_pass_scroll_events` (default true): wheel/pan events pass to the parent even through STOP (2.4.3).
- `mouse_default_cursor_shape`: setting it updates the cursor immediately if the mouse is over the global rect
  (`:3513-3531`); `get_cursor_shape(pos)` → script `_get_cursor_shape` or the default (`:3538-3545`).
- `has_point(p)` (local coords) → script `_has_point` or `Rect2(0, size).has_point(p)` (`:2550-2557`).
- `accept_event()` → `Viewport::_gui_accept_event()` (marks the event handled) (`:2543-2548`).
- `warp_mouse(p)`: `viewport->warp_mouse(global_transform_with_canvas · p)` (`:2654-2658`).
- `shortcut_context`: when set, `is_focus_owner_in_shortcut_context()` is true only if the viewport focus owner is the
  context node or its descendant (and the viewport's `gui_shortcut_use_focus_owner` is on); with no context it is
  always true (`:2660-2691`). Buttons/menus use it to filter `Shortcut` handling.

#### 2.2.13 GUI input dispatch on the Control

`_call_gui_input(ev)` (`scene/gui/control.cpp:2523-2538`): emit `gui_input` signal first (skipped for internal-device
events) → abort if handled or out of tree → script `_gui_input` → abort if handled → C++ `gui_input()` (the method
widgets override). So a `gui_input` signal handler that calls `accept_event()` pre-empts the widget itself.

#### 2.2.14 Focus

- `focus_mode` default `FOCUS_NONE` (`scene/gui/control.h` Data). Setting `FOCUS_NONE` on the current focus owner
  releases focus (`scene/gui/control.cpp:2903-2916`). `FOCUS_CLICK` = focus by click only; `FOCUS_ALL` = click and
  keyboard navigation; `FOCUS_ACCESSIBILITY` = only while a screen reader is active.
- `focus_behavior_recursive` mirrors the mouse variant: DISABLED makes `get_focus_mode_with_override()` return NONE for
  the subtree and releases focus from any affected focused descendant (`:2923-2992`).
- `_is_focusable()` = visible in tree and effective mode CLICK or ALL (or ACCESSIBILITY with AT enabled)
  (`:2947-2950`).
- `grab_focus(hide_focus=false)`: errors out of tree; warns and returns if the effective mode is NONE (or
  ACCESSIBILITY without AT); else `Viewport::_gui_control_grab_focus(this, hide_focus)` (`:2999-3016`). Note
  `grab_focus` does not require visibility.
- `has_focus(ignore_hidden_focus=false)` → `Viewport::_gui_control_has_focus` (2.4.6) (`:2994-2997`).
- `release_focus()`: no-op if not focused; else `Viewport::gui_release_focus()` (`:3025-3032`).
- `grab_click_focus()` → `Viewport::_gui_grab_click_focus(this)` (2.4.4) (`:3018-3022`).
- Exiting the tree releases focus and removes the control from all viewport GUI state (`:4529-4534`).

Focus-next search `find_next_valid_focus()` (`:3062-3149`):
1. If `focus_next` path is set and resolves to a focusable Control, return it (invalid path / non-Control → error and
   null).
2. Depth-first pre-order: first visible, non-top-level Control child; else next sibling (climbing through parents via
   `_next_control`, which stops at top-level controls) (`:3034-3060`).
3. When the subtree is exhausted, climb from `this` to its root control (top-level or GUI root `RI`); if that root's
   parent is a Window, cycle through the Window's other Control children (wrapping by index).
4. Return the first candidate with effective mode `FOCUS_ALL` (or ACCESSIBILITY with AT). `FOCUS_CLICK` controls are
   skipped. A visited set detects loops → null.

`find_prev_valid_focus()` (`:3169-3254`) is the mirror: previous sibling's deepest last descendant
(`_prev_control`, `:3151-3167`), else the parent; at a root it cycles Window children backwards.

Directional neighbour `find_valid_focus_neighbor(side)` → `_get_focus_neighbor(side)` (`:3290-3412`):
1. Explicit `focus_neighbor_<side>` path: if focusable return it, else recurse from that node in the same direction
   (max 512 hops, `MAX_NEIGHBOR_SEARCH_COUNT`).
2. Otherwise geometric search: direction vectors L=(-1,0), T=(0,-1), R=(1,0), B=(0,1). `maxd = max(dir·rect.pos,
   dir·rect.end)` of this control's global rect. Walk ancestors up to the root control; inside each ScrollContainer
   first search within it (respecting `follow_focus`; candidates outside a non-following ScrollContainer's rect are
   discarded), then search the whole root subtree.
3. `_window_find_focus_neighbor` (`:3414-3511`): candidates are FOCUS_ALL controls other than self, not Containers that
   contain self, intersecting the clamp rect, with `max(dir·cand.pos, dir·cand.end) > maxd + ε`. Distance = squared
   length of the positive gap between the two rects along x and y (`ab = |Δcentre| - (size_a+size_b)/2`, negative
   parts dropped). Smallest wins; ties prefer the candidate whose centre offset has smaller `|dir × Δ|` (better
   aligned). Subwindow roots (`RI`) and invisible subtrees are skipped; ScrollContainers clip the clamp rect.

#### 2.2.15 Events (signals) and notifications

Events the control emits. "Prog." = also fires on programmatic changes; "User" = only as a result of input routing.

| Event | Args | Fires when / ordering | Prog.? |
|---|---|---|---|
| `resized` | — | Emitted from `NOTIFICATION_RESIZED` (`scene/gui/control.cpp:4613-4615`), which `_size_changed` sends when the size changes by more than `is_equal_approx`, **after** `_notify_transform()` and `item_rect_changed` (`:2241-2250`). Synchronous inside the setter (`set_size`, `set_offset`, anchor change, parent resize via `item_rect_changed` → child `_size_changed`, container `fit_child_in_rect`). Never fires for position-only changes. Parent `resized` fires before children re-layout (children react to the parent's `item_rect_changed`, which precedes RESIZED). | yes |
| `item_rect_changed` (CanvasItem) | — | Position or size changed approx; emitted before `resized` (`scene/main/canvas_item.cpp:761-767`). Children's `_size_changed` is connected to it (`scene/gui/control.cpp:4577`), so anchored children update synchronously and recursively during the parent's emission. | yes |
| `minimum_size_changed` | — | Deferred: one frame-flush after `update_minimum_size()`, only if the combined minimum actually changed, after `_size_changed()` re-clamps self (`:1877-1891`). Not emitted while hidden (fires later when shown). | yes |
| `maximum_size_changed` | — | Same pattern for the combined maximum (`:1716-1730`). | yes |
| `size_flags_changed` | — | Synchronously from `set_h/v_size_flags`, `set_stretch_ratio` when the value differs (`:2266-2302`). | yes |
| `focus_entered` / `focus_exited` | — | From `NOTIFICATION_FOCUS_ENTER/EXIT` (`:4623-4631`). On a focus switch A→B the order is: A `FOCUS_EXIT` + `focus_exited`, then Viewport `gui_focus_changed(B)`, then B `FOCUS_ENTER` + `focus_entered` (2.4.6). Fires for `grab_focus()`/`release_focus()` and for click/keyboard navigation alike. Re-grabbing the current owner emits nothing. | yes |
| `mouse_entered` / `mouse_exited` | — | Emitted by the Viewport immediately after sending `NOTIFICATION_MOUSE_ENTER/EXIT` (`scene/main/viewport.cpp:3385-3386`, `:3481-3482`). Hierarchical: fires for every non-IGNORE control in the hover chain (2.4.5); moving between a parent and its child does not re-fire on the parent. Also fires when hover state changes without motion (mouse_filter change, top-level change, hide, removal). | user (plus tree changes under the cursor) |
| `gui_input` | `event` | First step of `_call_gui_input`, before script `_gui_input` and C++ `gui_input` (`:2523-2538`); not emitted for internal synthetic events (`DEVICE_ID_INTERNAL`). Event positions are local to this control. | user |
| `theme_changed` | — | First action of `NOTIFICATION_THEME_CHANGED`, emitted **before** the per-control lookup caches are cleared and the theme-item cache is refilled (`:4633-4642`), so a handler calling `get_theme_*` can observe stale cached values; luna should emit after the refresh or document the same quirk. | yes |
| `visibility_changed` / `hidden` / `draw` (CanvasItem) | — | See 2.1.1–2.1.2. `draw` is emitted inside the deferred redraw, after the C++ DRAW notification. | yes |

Notifications (C++/script hooks, not signals):

| Notification | Value | Sent by / when |
|---|---|---|
| `NOTIFICATION_RESIZED` | 40 | see `resized` |
| `NOTIFICATION_MOUSE_ENTER` / `_EXIT` | 41 / 42 | hover chain enter (outer-first) / exit (inner-first) (2.4.5) |
| `NOTIFICATION_MOUSE_ENTER_SELF` / `_EXIT_SELF` | 60 / 61 | only the single control directly under the cursor; `_EXIT_SELF` precedes the chain exits, `_ENTER_SELF` follows the chain enters (2.4.5) |
| `NOTIFICATION_FOCUS_ENTER` / `_EXIT` | 43 / 44 | see `focus_*` |
| `NOTIFICATION_THEME_CHANGED` | 45 | theme set/changed, override changed, variation changed, enter tree (2.2.8) |
| `NOTIFICATION_SCROLL_BEGIN` / `_END` | 47 / 48 | `ScrollContainer` propagates to its subtree when a touch drag-scroll starts/ends (`scene/gui/scroll_container.cpp:283`, `:132`); BaseButton uses BEGIN to cancel a press (`scene/gui/base_button.cpp:181`) |
| `NOTIFICATION_LAYOUT_DIRECTION_CHANGED` | 49 | `set_layout_direction` propagates to subtree (`scene/gui/control.cpp:4185`) |
| `NOTIFICATION_PRE_SORT_CHILDREN` / `SORT_CHILDREN` | 50 / 51 | Container sort (2.3) |
| `NOTIFICATION_DRAG_BEGIN` / `DRAG_END` | 21 / 22 (Node, `scene/main/node.h:468-469`) | Viewport propagates to every node of the section-root viewport (skipping SubViewports not under a SubViewportContainer) when a drag starts/ends (`scene/main/viewport.cpp:1369-1380`) |

Re-entrancy notes:
- `resized`/`item_rect_changed` are synchronous; handlers that resize siblings or the parent re-enter `_size_changed`
  immediately. Min-size and container sorts are deferred and coalesced, which is what keeps layout from recursing.
- `_update_mouse_over` guards against handlers that change hover state during enter/exit emission with
  `sending_mouse_enter_exit_notifications`; nested requests are deferred (`_drop_mouse_over` via `call_deferred`,
  `_gui_update_mouse_over` to the next `process_frame`) (`scene/main/viewport.cpp:2599-2605`, `:3447-3451`).
- Input dispatch re-checks `is_inside_tree()` and `is_input_handled()` after each callback
  (`scene/gui/control.cpp:2527-2537`, `scene/main/viewport.cpp:1761-1774`), so handlers may free or reparent the
  control mid-dispatch.

Incidental vs required: Godot exposes the hover/focus/size events both as notifications and as signals and drives
layout through signal connections between nodes; that wiring is incidental. The required behaviour is the event set,
their payloads, the ordering above, and the deferral/coalescing semantics (min-size change visible one flush later,
one sort per container per flush).

#### 2.2.16 Oracles — `tests/scene/test_control.cpp`

| Test | Line | Checks (reusable values) |
|---|---|---|
| `[SceneTree][Control] Transforms` | `tests/scene/test_control.cpp:45` | global transform works out of tree: `set_global_position(1,1)` → child global pos (1,1); scale 4 → `Transform2D(0,(4,4),0,(2,2))`; rotation 90° + `pivot_offset (1,0)` → origin (3,1) (`:46-66`) |
| `[SceneTree][Control] Focus` | `:69` | default no focus (`:73`); FOCUS_NONE cannot grab (`:77`); FOCUS_ALL grab/release (`:85`, `:92`); only one owner (`:101`); `hide()` releases and `show()` does not restore (`:117`); hiding the parent releases a child's focus (`:129`); `focus_behavior_recursive` DISABLED blocks grab, ENABLED + FOCUS_NONE blocks, ENABLED + ALL allows (`:146`); child with INHERITED under DISABLED parent cannot grab (`:175`) |
| `[SceneTree][Control] Find next/prev valid focus` | `:205` | tree: root Window → `Node intermediate` → `ctrl`. `SEND_GUI_ACTION("ui_focus_next"/"ui_focus_prev")` drives focus. FOCUS_CLICK `ctrl` with no other focusable keeps focus (`:211-224`); root-window siblings `ctrl1`, `ctrl2{ctrl3}` all FOCUS_ALL: next cycles ctrl1→ctrl2→ctrl3→ctrl1, prev ctrl1→ctrl3→ctrl2→ctrl1 (`:226-271`); sibling under a non-Control/Window parent with FOCUS_ALL/CLICK/NONE and explicit `focus_next`/`focus_previous`, incl. hidden explicit target falling back to automatic search (`:273-460`); FOCUS_ALL variants (`:462-660`); "Simple control tree" `ctrl{ctrl_0, ctrl_1, Node2D}`: next ctrl→ctrl_0→ctrl_1→ctrl, prev ctrl→ctrl_1→ctrl_0→ctrl (`:667-709`); skip hidden / FOCUS_NONE / FOCUS_CLICK / top-level controls in both directions (`:711-773`); deeper trees with a top-level sub-tree, explicit next/prev chains, invisible parent, hidden sub-tree (`:775-1010`) |
| `[SceneTree][Control] Anchoring` | `:1013` | parent size (2,2). Anchors R=.75,B=.1 → size (1.5,0.2), pos (0,0); then L=.5,T=.01 → size (0.5,0.18), pos (1,0.02) (`:1021-1039`). Offsets R=.33,B=.2 → size (.33,.2); L=.1,T=.05 → size (.23,.15) pos (.1,.05); anchors R=.5,B=.3,L=.2,T=.1 (keep_offset default) → size (.83,.55) pos (.5,.25); offsets −.1/−.01/−.33/−.16 → size (.83,.55) pos (.07,.04) (`:1041-1081`). Anchors preserved on parent resize: rect (0.45,1.2,0.1,0.6) → parent (4,1) → (0.85,0.65,0.3,0.3) (`:1083-1101`) |
| `[SceneTree][Control] Custom maximum size` | `:1104` | max (4,2): set_size (4,2)→(4,2), (3,1)→(3,1), (5,4)→(4,2), (5,1)→(4,1), (3,3)→(3,2); custom min (5,3) is overridden by max → (4,2) after `process(0)`; child max is (−1,−1) unless parent `propagate_maximum_size`, then (4,2) and child sizes clamp (`:1104-1170`) |
| `[SceneTree][Control] Custom minimum size` | `:1172` | min (4,2) grows size on enter; (5,4) kept; (1,1)→(4,2); (3,3)→(4,3); (10,0.1)→(10,2) (`:1172-1202`) |
| `[SceneTree][Control] Grow direction` | `:1204` | defaults END/END (`:1210`); from size (1,1), after `process(0)` (deferred min-size update) and a `minimum_size_changed` emission: h BEGIN min (2,2) → rect (−1,0,2,2); v BEGIN (4,3) → (0,−2,4,3); END → (0,0,…); h BOTH (2,4) → (−0.5,0,2,4); v BOTH (6,3) → (0,−1,6,3) (`:1218-1285`) |

No test covers directional `find_valid_focus_neighbor`, `mouse_behavior_recursive`, presets other than via the
editor, theme lookup from Control (Theme section has `tests/scene/test_theme.cpp`), RTL mirroring or offset
transform; luna needs its own tests for those.

### 2.3 Container (base)

Role: `Control` subclass (`scene/gui/container.h:35`) that places its Control children; concrete containers
(BoxContainer, GridContainer, MarginContainer, …) implement `NOTIFICATION_SORT_CHILDREN`. Constructor sets
`mouse_filter = PASS` and `propagate_maximum_size = true` (`scene/gui/container.cpp:278-283`). Creates no helper
nodes.

**Coverage reference — Godot `Container`** (declared `scene/gui/container.h:35` (`: Control`); binds `scene/gui/container.cpp:260`; reference `doc/classes/Container.xml`). Base class for all GUI containers.

| Configurable aspect (Godot property) | Type | Default | Bound at `container.cpp` |
|---|---|---|---|
| `accessibility_region` | bool | `false` | 275 |

Overridden inherited defaults: `mouse_filter` = `1`, `propagate_maximum_size` = `true`.

Events (Godot signals; see the prose for firing rules): `pre_sort_children()` (container.cpp:272); `sort_children()` (container.cpp:273).

Enumerated options:
- `(constants)`: `NOTIFICATION_PRE_SORT_CHILDREN`=50, `NOTIFICATION_SORT_CHILDREN`=51

Operations (Godot methods, 4): `_get_allowed_size_flags_horizontal() virtual const`, `_get_allowed_size_flags_vertical() virtual const`, `fit_child_in_rect(child, rect)`, `queue_sort()`.

#### 2.3.1 Child bookkeeping and min-size propagation

- `add_child_notify(child)` (Controls only) connects: `size_flags_changed → queue_sort`; `minimum_size_changed` and
  `maximum_size_changed` and `visibility_changed → _child_minsize_changed`; `_desired_size_changed →
  _child_desired_size_changed`; then `update_minimum_size()` + `queue_sort()` (`scene/gui/container.cpp:47-63`).
  `remove_child_notify` disconnects and does the same two calls (`:76-92`); `move_child_notify` (reorder) re-sorts
  (`:65-74`).
- `_child_minsize_changed()` = `update_minimum_size(); queue_sort();` (`:37-40`); desired-size change =
  `update_desired_size(); queue_sort();` (`:42-45`).
- Resulting propagation chain for a leaf text change: leaf `update_minimum_size()` invalidates caches upward
  synchronously (2.2.6) → deferred leaf `_update_minimum_size` emits `minimum_size_changed` → container
  `update_minimum_size` + `queue_sort` → deferred container `_update_minimum_size` emits its own signal → … Each level
  costs one deferred-call flush; Godot flushes deferred calls repeatedly within a frame, so the whole chain settles
  before drawing.
- `NOTIFICATION_RESIZED` and `NOTIFICATION_THEME_CHANGED` → `queue_sort()`; becoming visible in tree → `queue_sort()`
  (`:225-234`).

#### 2.3.2 Sorting

- `queue_sort()`: no-op outside tree or if already pending; else `layout_pending_start()` and defer `_sort_children`
  (`scene/gui/container.cpp:156-168`). Any number of requests per frame → one sort.
- `_sort_children()`: if out of tree, clear pending and return; else send `NOTIFICATION_PRE_SORT_CHILDREN`, emit
  `pre_sort_children`, send `NOTIFICATION_SORT_CHILDREN`, emit `sort_children`, clear pending,
  `layout_pending_finish()` (`:94-107`). Script containers lay out children in the `sort_children` signal or
  notification.
- `as_sortable_control(node, mode=VISIBLE_IN_TREE)` (protected helper used by every container): returns the node as a
  Control unless it is not a Control, is top-level, or fails the visibility mode (`VISIBLE` uses `is_visible()`,
  `VISIBLE_IN_TREE` uses `is_visible_in_tree()`, `IGNORE` accepts hidden) (`:170-182`, enum at
  `scene/gui/container.h:45-49`).

#### 2.3.3 `fit_child_in_rect(child, rect)`

Errors unless `child.get_parent() == this` (`scene/gui/container.cpp:111`). Algorithm (`:109-154`):

| Axis | Flags | Result |
|---|---|---|
| H | has `SIZE_FILL` | width = rect width, x = rect x |
| H | no FILL | width = `max(min(bound_desired.x, rect.w), min.x)`, then `min(·, max.x)` if max ≥ 0; position: `SHRINK_END` → `x += rtl ? 0 : rect.w - width`; `SHRINK_CENTER` → `x += floor((rect.w - width)/2)`; else (BEGIN) → `x += rtl ? rect.w - width : 0` |
| V | has `SIZE_FILL` | full height |
| V | no FILL | same size rule; `SHRINK_END` → bottom; `SHRINK_CENTER` → `floor` centred; else top |

Then `child.set_rect(r)` (anchors reset to 0), `set_rotation(0)`, `set_scale(1,1)` (`:151-153`). RTL note: in RTL
SHRINK_END yields the left edge and SHRINK_BEGIN the right edge, i.e. begin/end are logical. `set_rect` itself also
mirrors x in RTL via `_compute_offsets` (2.2.2), so container sort code computes rects in LTR terms only where the
specific container does so (each container section states its RTL handling).

#### 2.3.4 Allowed size flags

`get_allowed_size_flags_horizontal/vertical()` → script `_get_allowed_size_flags_*` if implemented, else all of
FILL, EXPAND, SHRINK_BEGIN, SHRINK_CENTER, SHRINK_END (`scene/gui/container.cpp:184-210`). Editor-only: filters the
size-flag property hint of children (`scene/gui/control.cpp:578-618`); has no runtime effect.

#### 2.3.5 Oracles

No dedicated `tests/scene/test_container.cpp`. Concrete container tests exercise `fit_child_in_rect` and the sort
cycle indirectly: `tests/scene/test_box_container.cpp`, `test_grid_container.cpp`, `test_flow_container.cpp`,
`test_margin_container.cpp`, `test_center_container.cpp`, `test_aspect_ratio_container.cpp`,
`test_panel_container.cpp`, `test_split_container.cpp`, `test_scroll_container.cpp`, `test_tab_container.cpp`,
`test_foldable_container.cpp` (all under `tests/scene/`); see the containers section.

### 2.A Coverage reference blocks

**Coverage reference — Godot `Viewport`** (declared `scene/main/viewport.h:96` (`: Node`); binds `scene/main/viewport.cpp:5150`; reference `doc/classes/Viewport.xml`). Abstract base class for viewports. Encapsulates drawing and interaction with a game world.

| Configurable aspect (Godot property) | Type | Default | Bound at `viewport.cpp` |
|---|---|---|---|
| `anisotropic_filtering_level` | Viewport.AnisotropicFiltering | `2` | 5375 |
| `audio_listener_enable_2d` | bool | `false` | 5386 |
| `audio_listener_enable_3d` | bool | `false` | 5388 |
| `canvas_cull_mask` | int | `4294967295` | 5413 |
| `canvas_item_default_texture_filter` | Viewport.DefaultCanvasItemTextureFilter | `1` | 5383 |
| `canvas_item_default_texture_repeat` | Viewport.DefaultCanvasItemTextureRepeat | `0` | 5384 |
| `canvas_transform` | Transform2D | — | 5411 |
| `debug_draw` | Viewport.DebugDraw | `0` | 5367 |
| `disable_3d` | bool | `false` | 5347 |
| `fsr_sharpness` | float | `0.2` | 5376 |
| `global_canvas_transform` | Transform2D | — | 5412 |
| `gui_disable_input` | bool | `false` | 5397 |
| `gui_drag_threshold` | int | `10` | 5400 |
| `gui_embed_subwindows` | bool | `false` | 5399 |
| `gui_snap_controls_to_pixels` | bool | `true` | 5398 |
| `handle_input_locally` | bool | `true` | 5356 |
| `mesh_lod_threshold` | float | `1.0` | 5366 |
| `msaa_2d` | Viewport.MSAA | `0` | 5360 |
| `msaa_3d` | Viewport.MSAA | `0` | 5361 |
| `oversampling` | bool | `true` | 5415 |
| `oversampling_override` | float | `0.0` | 5416 |
| `own_world_3d` | bool | `false` | 5351 |
| `physics_object_picking` | bool | `false` | 5392 |
| `physics_object_picking_first_only` | bool | `false` | 5394 |
| `physics_object_picking_sort` | bool | `false` | 5393 |
| `positional_shadow_atlas_16_bits` | bool | `true` | 5406 |
| `positional_shadow_atlas_quad_0` | Viewport.PositionalShadowAtlasQuadrantSubdiv | `2` | 5407 |
| `positional_shadow_atlas_quad_1` | Viewport.PositionalShadowAtlasQuadrantSubdiv | `2` | 5408 |
| `positional_shadow_atlas_quad_2` | Viewport.PositionalShadowAtlasQuadrantSubdiv | `3` | 5409 |
| `positional_shadow_atlas_quad_3` | Viewport.PositionalShadowAtlasQuadrantSubdiv | `4` | 5410 |
| `positional_shadow_atlas_size` | int | `2048` | 5405 |
| `scaling_3d_mode` | Viewport.Scaling3DMode | `0` | 5372 |
| `scaling_3d_scale` | float | `1.0` | 5373 |
| `screen_space_aa` | Viewport.ScreenSpaceAA | `0` | 5362 |
| `sdf_oversize` | Viewport.SDFOversize | `1` | 5402 |
| `sdf_scale` | Viewport.SDFScale | `1` | 5403 |
| `snap_2d_transforms_to_pixel` | bool | `false` | 5357 |
| `snap_2d_vertices_to_pixel` | bool | `false` | 5358 |
| `texture_mipmap_bias` | float | `0.0` | 5374 |
| `transparent_bg` | bool | `false` | 5355 |
| `use_debanding` | bool | `false` | 5364 |
| `use_hdr_2d` | bool | `false` | 5368 |
| `use_occlusion_culling` | bool | `false` | 5365 |
| `use_taa` | bool | `false` | 5363 |
| `use_xr` | bool | `false` | 5349 |
| `vrs_mode` | Viewport.VRSMode | `0` | 5378 |
| `vrs_texture` | Texture2D | — | 5380 |
| `vrs_update_mode` | Viewport.VRSUpdateMode | `1` | 5379 |
| `world_2d` | World2D | — | 5354 |
| `world_3d` | World3D | — | 5352 |

Overridden inherited defaults: `physics_interpolation_mode` = `1`.

Events (Godot signals; see the prose for firing rules): `gui_focus_changed(node: Control)` (viewport.cpp:5419); `size_changed()` (viewport.cpp:5418).

Enumerated options:
- `PositionalShadowAtlasQuadrantSubdiv`: `SHADOW_ATLAS_QUADRANT_SUBDIV_DISABLED`=0, `SHADOW_ATLAS_QUADRANT_SUBDIV_1`=1, `SHADOW_ATLAS_QUADRANT_SUBDIV_4`=2, `SHADOW_ATLAS_QUADRANT_SUBDIV_16`=3, `SHADOW_ATLAS_QUADRANT_SUBDIV_64`=4, `SHADOW_ATLAS_QUADRANT_SUBDIV_256`=5, `SHADOW_ATLAS_QUADRANT_SUBDIV_1024`=6, `SHADOW_ATLAS_QUADRANT_SUBDIV_MAX`=7
- `Scaling3DMode`: `SCALING_3D_MODE_BILINEAR`=0, `SCALING_3D_MODE_FSR`=1, `SCALING_3D_MODE_FSR2`=2, `SCALING_3D_MODE_METALFX_SPATIAL`=3, `SCALING_3D_MODE_METALFX_TEMPORAL`=4, `SCALING_3D_MODE_NEAREST`=5, `SCALING_3D_MODE_MAX`=6
- `MSAA`: `MSAA_DISABLED`=0, `MSAA_2X`=1, `MSAA_4X`=2, `MSAA_8X`=3, `MSAA_MAX`=4
- `AnisotropicFiltering`: `ANISOTROPY_DISABLED`=0, `ANISOTROPY_2X`=1, `ANISOTROPY_4X`=2, `ANISOTROPY_8X`=3, `ANISOTROPY_16X`=4, `ANISOTROPY_MAX`=5
- `ScreenSpaceAA`: `SCREEN_SPACE_AA_DISABLED`=0, `SCREEN_SPACE_AA_FXAA`=1, `SCREEN_SPACE_AA_SMAA`=2, `SCREEN_SPACE_AA_MAX`=3
- `RenderInfo`: `RENDER_INFO_OBJECTS_IN_FRAME`=0, `RENDER_INFO_PRIMITIVES_IN_FRAME`=1, `RENDER_INFO_DRAW_CALLS_IN_FRAME`=2, `RENDER_INFO_MAX`=3
- `RenderInfoType`: `RENDER_INFO_TYPE_VISIBLE`=0, `RENDER_INFO_TYPE_SHADOW`=1, `RENDER_INFO_TYPE_CANVAS`=2, `RENDER_INFO_TYPE_MAX`=3
- `DebugDraw`: `DEBUG_DRAW_DISABLED`=0, `DEBUG_DRAW_UNSHADED`=1, `DEBUG_DRAW_LIGHTING`=2, `DEBUG_DRAW_OVERDRAW`=3, `DEBUG_DRAW_WIREFRAME`=4, `DEBUG_DRAW_NORMAL_BUFFER`=5, `DEBUG_DRAW_VOXEL_GI_ALBEDO`=6, `DEBUG_DRAW_VOXEL_GI_LIGHTING`=7, `DEBUG_DRAW_VOXEL_GI_EMISSION`=8, `DEBUG_DRAW_SHADOW_ATLAS`=9, `DEBUG_DRAW_DIRECTIONAL_SHADOW_ATLAS`=10, `DEBUG_DRAW_SCENE_LUMINANCE`=11, `DEBUG_DRAW_SSAO`=12, `DEBUG_DRAW_SSIL`=13, `DEBUG_DRAW_PSSM_SPLITS`=14, `DEBUG_DRAW_DECAL_ATLAS`=15, `DEBUG_DRAW_SDFGI`=16, `DEBUG_DRAW_SDFGI_PROBES`=17, `DEBUG_DRAW_GI_BUFFER`=18, `DEBUG_DRAW_DISABLE_LOD`=19, `DEBUG_DRAW_CLUSTER_OMNI_LIGHTS`=20, `DEBUG_DRAW_CLUSTER_SPOT_LIGHTS`=21, `DEBUG_DRAW_CLUSTER_DECALS`=22, `DEBUG_DRAW_CLUSTER_REFLECTION_PROBES`=23, `DEBUG_DRAW_OCCLUDERS`=24, `DEBUG_DRAW_MOTION_VECTORS`=25, `DEBUG_DRAW_INTERNAL_BUFFER`=26, `DEBUG_DRAW_CLUSTER_AREA_LIGHTS`=27, `DEBUG_DRAW_AREA_LIGHT_ATLAS`=28
- `DefaultCanvasItemTextureFilter`: `DEFAULT_CANVAS_ITEM_TEXTURE_FILTER_NEAREST`=0, `DEFAULT_CANVAS_ITEM_TEXTURE_FILTER_LINEAR`=1, `DEFAULT_CANVAS_ITEM_TEXTURE_FILTER_LINEAR_WITH_MIPMAPS`=2, `DEFAULT_CANVAS_ITEM_TEXTURE_FILTER_NEAREST_WITH_MIPMAPS`=3, `DEFAULT_CANVAS_ITEM_TEXTURE_FILTER_PARENT_NODE`=4, `DEFAULT_CANVAS_ITEM_TEXTURE_FILTER_MAX`=5
- `DefaultCanvasItemTextureRepeat`: `DEFAULT_CANVAS_ITEM_TEXTURE_REPEAT_DISABLED`=0, `DEFAULT_CANVAS_ITEM_TEXTURE_REPEAT_ENABLED`=1, `DEFAULT_CANVAS_ITEM_TEXTURE_REPEAT_MIRROR`=2, `DEFAULT_CANVAS_ITEM_TEXTURE_REPEAT_PARENT_NODE`=3, `DEFAULT_CANVAS_ITEM_TEXTURE_REPEAT_MAX`=4
- `SDFOversize`: `SDF_OVERSIZE_100_PERCENT`=0, `SDF_OVERSIZE_120_PERCENT`=1, `SDF_OVERSIZE_150_PERCENT`=2, `SDF_OVERSIZE_200_PERCENT`=3, `SDF_OVERSIZE_MAX`=4
- `SDFScale`: `SDF_SCALE_100_PERCENT`=0, `SDF_SCALE_50_PERCENT`=1, `SDF_SCALE_25_PERCENT`=2, `SDF_SCALE_MAX`=3
- `VRSMode`: `VRS_DISABLED`=0, `VRS_TEXTURE`=1, `VRS_XR`=2, `VRS_MAX`=3
- `VRSUpdateMode`: `VRS_UPDATE_DISABLED`=0, `VRS_UPDATE_ONCE`=1, `VRS_UPDATE_ALWAYS`=2, `VRS_UPDATE_MAX`=3

Operations (Godot methods, 38): `find_world_2d() const`, `find_world_3d() const`, `get_audio_listener_2d() const`, `get_audio_listener_3d() const`, `get_camera_2d() const`, `get_camera_3d() const`, `get_canvas_cull_mask_bit(layer) const`, `get_embedded_subwindows() const`, `get_final_transform() const`, `get_mouse_position() const`, `get_oversampling() const`, `get_positional_shadow_atlas_quadrant_subdiv(quadrant) const`, `get_render_info(type, info)`, `get_screen_transform() const`, `get_stretch_transform() const`, `get_texture() const`, `get_viewport_rid() const`, `get_visible_rect() const`, `gui_cancel_drag()`, `gui_get_drag_data() const`, `gui_get_drag_description() const`, `gui_get_focus_owner() const`, `gui_get_hovered_control() const`, `gui_is_drag_successful() const`, `gui_is_dragging() const`, `gui_release_focus()`, `gui_set_drag_description(description)`, `is_input_handled() const`, `notify_mouse_entered()`, `notify_mouse_exited()`, `push_input(event, in_local_coords)`, `push_text_input(text)`, `push_unhandled_input(event, in_local_coords)`, `set_canvas_cull_mask_bit(layer, enable)`, `set_input_as_handled()`, `set_positional_shadow_atlas_quadrant_subdiv(quadrant, subdiv)`, `update_mouse_cursor_state()`, `warp_mouse(position)`.

**Coverage reference — Godot `Shortcut`** (declared `core/input/shortcut.h:36` (`: Resource`); binds `core/input/shortcut.cpp:113`; reference `doc/classes/Shortcut.xml`). A shortcut for binding input.

| Configurable aspect (Godot property) | Type | Default | Bound at `shortcut.cpp` |
|---|---|---|---|
| `events` | Array | `[]` | 122 |

Operations (Godot methods, 3): `get_as_text() const`, `has_valid_event() const`, `matches_event(event) const`.

## 3. Containers

### 3.0 Shared placement rules (all containers below)

All containers derive from `Container` (`mouse_filter = PASS`, `propagate_maximum_size = true` set in the constructor, `scene/gui/container.cpp:278-283`). The sorting/queueing machinery (`queue_sort`, `NOTIFICATION_PRE_SORT_CHILDREN` then `pre_sort_children`, then `NOTIFICATION_SORT_CHILDREN` then `sort_children`, `scene/gui/container.cpp:96-108`) and the child-signal wiring (`size_flags_changed` -> `queue_sort`; `minimum_size_changed`, `maximum_size_changed`, `visibility_changed` -> `update_minimum_size()+queue_sort()`; `_desired_size_changed` -> `update_desired_size()+queue_sort()`, `scene/gui/container.cpp:36-61`) belong to the Container section; facts every container relies on:

- **Which children take part.** `as_sortable_control(node, mode)` rejects non-`Control` nodes and `top_level` controls; mode `VISIBLE_IN_TREE` (the default) also rejects children with `!is_visible_in_tree()`, mode `VISIBLE` rejects `!is_visible()` (`scene/gui/container.cpp:170-181`, default arg `scene/gui/container.h:52`). Every `get_minimum_size()` below uses `VISIBLE`; every sort uses the default `VISIBLE_IN_TREE`.
- **`fit_child_in_rect(child, rect)`** (`scene/gui/container.cpp:109-154`), per axis, with `min = child.get_combined_minimum_size()`, `des = child.get_bound_desired_size()`, `max = child.get_combined_maximum_size()` (`-1` = unbounded):
  - If the axis flags contain `SIZE_FILL` (bit 1): the child gets the full rect extent on that axis.
  - Otherwise `w = max(min(des, rect_w), min)`, then `w = min(w, max)` when `max >= 0`. Horizontal: `SHRINK_END` -> `x += rtl ? 0 : rect_w - w`; `SHRINK_CENTER` -> `x += floor((rect_w - w)/2)`; else (`SHRINK_BEGIN`=0) -> `x += rtl ? rect_w - w : 0` (`:121-135`). Vertical: `SHRINK_END` -> `y += rect_h - h`; `SHRINK_CENTER` -> `y += floor((rect_h - h)/2)`; no RTL (`:137-149`). `SHRINK_END` is tested before `SHRINK_CENTER`.
  - Then `set_rect(r)`, `set_rotation(0)`, `set_scale(1,1)` (`:151-153`). `EXPAND` (bit 2) is ignored here; only the containers read it.
  - Size flag values: `SHRINK_BEGIN=0, FILL=1, EXPAND=2, SHRINK_CENTER=4, SHRINK_END=8, EXPAND_FILL=3` (`scene/gui/control.h:78-86`); a new Control has `FILL` on both axes (`scene/gui/control.h:273-274`).
- **Rects are physical.** The rect passed to `fit_child_in_rect` is in the container's local, left-origin coordinates even in RTL: `set_rect` stores offsets mirrored (`x' = parent_w - x - w`, `scene/gui/control.cpp:936-948`) and `_size_changed` mirrors them back (`scene/gui/control.cpp:2201-2203`). Consequence: a container that does not re-sort on `NOTIFICATION_LAYOUT_DIRECTION_CHANGED` leaves children at their *mirrored* position after an RTL switch (see the CenterContainer oracle at `tests/scene/test_center_container.cpp:92-97`).
- **Maximum/desired sizes (new in 4.7).** `get_bound_minimum_size()` = combined min clamped per axis to the combined max when that is `>= 0` (`scene/gui/control.cpp:2150-2163`). `get_bound_desired_size()` = desired-size cache, raised to combined min, clamped to combined max (`scene/gui/control.cpp:2023-2038`). A child's combined max includes the parent's "inner" max (`get_inner_combined_maximum_size()`) pushed down by `set_parent_maximum_size_cache` / `update_maximum_size` (`scene/gui/control.cpp:1733-1750`, `:1868-1875`, `:2065-2079`). With no max sizes anywhere all of this reduces to Godot 4.3-era behaviour: bound min = combined min, desired = min.
- **Overflow**: a container whose min size grows beyond its rect is enlarged by `Control::_size_changed` (min-size clamp with grow direction, `scene/gui/control.cpp:2172-2190`), which is why oracles show the container itself resizing (e.g. `tests/scene/test_center_container.cpp:63-68`).

### 3.1 BoxContainer, HBoxContainer, VBoxContainer

`BoxContainer : Container` (`scene/gui/box_container.h:35`); `HBoxContainer` / `VBoxContainer` are `BoxContainer(false/true)` with `is_fixed = true` (`scene/gui/box_container.h:81-97`), which hides the `vertical` property (`scene/gui/box_container.cpp:354-358`) and makes `set_vertical` fail with `"Can't change orientation of <class>."` (`:373`). Theme `separation` is set separately for `BoxContainer`, `HBoxContainer`, `VBoxContainer` (all `round(4*scale)`, `scene/theme/default_theme.cpp:1271-1273`). Creates no internal children.

**Coverage reference — Godot `BoxContainer`** (declared `scene/gui/box_container.h:35` (`: Container`); binds `scene/gui/box_container.cpp:429`; reference `doc/classes/BoxContainer.xml`). A container that arranges its child controls horizontally or vertically.

| Configurable aspect (Godot property) | Type | Default | Bound at `box_container.cpp` |
|---|---|---|---|
| `alignment` | BoxContainer.AlignmentMode | `0` | 440 |
| `vertical` | bool | `false` | 441 |

Enumerated options:
- `AlignmentMode`: `ALIGNMENT_BEGIN`=0, `ALIGNMENT_CENTER`=1, `ALIGNMENT_END`=2

| Styleable part (theme item) | Kind | Default (`default_theme.cpp` line: value) | Bound at `box_container.cpp` |
|---|---|---|---|
| `separation` | constant | 1271: `Math::round(4 * scale)` = `4` | 443 |

Operations (Godot methods, 1): `add_spacer(begin)`.

**Coverage reference — Godot `HBoxContainer`** (declared `scene/gui/box_container.h:81` (`: BoxContainer`); reference `doc/classes/HBoxContainer.xml`). A container that arranges its child controls horizontally.

**Coverage reference — Godot `VBoxContainer`** (declared `scene/gui/box_container.h:90` (`: BoxContainer`); reference `doc/classes/VBoxContainer.xml`). A container that arranges its child controls vertically.

**Property effects.** `set_alignment` returns if unchanged, else calls `_resort()` synchronously (`scene/gui/box_container.cpp:360-366`). `set_vertical` calls `update_minimum_size()` and `_resort()` synchronously, no equality check (`:372-377`). `NOTIFICATION_THEME_CHANGED` -> `update_minimum_size()`; `NOTIFICATION_TRANSLATION_CHANGED` and `NOTIFICATION_LAYOUT_DIRECTION_CHANGED` -> `queue_sort()` (`:343-350`).

**Minimum size** (`_get_minimum_size(false)`, `scene/gui/box_container.cpp:291-327`): over `VISIBLE` children, `s = ceil(bound_min)` as `Size2i`; main axis = `sum(s) + (n-1)*separation`; cross axis = `max(s)`. Empty container -> `(0,0)`. `get_desired_size()` is the same formula with `ceil(bound_desired)` (`:304`, `:333-335`).

**Allowed size flags**: `EXPAND` only on the main axis (`scene/gui/box_container.cpp:401-423`).

**Sort algorithm** (`_resort`, `scene/gui/box_container.cpp:45-289`). All arithmetic is `int` except the ratio math. `L` = main-axis length = `int(get_size())` on that axis (`Size2i new_size`, `:48`); `sep` = theme separation.

1. *Pass 1* over sortable children in child order (`:61-98`): `min = ceil(bound_min)` (int), `max = int(combined_max)` on the main axis; if `max >= 0 && max < min` then `max = min` (`:87-89`). `will_stretch = EXPAND` flag on the main axis. `stretch_min += min` for every child; for stretching children `stretch_avail += min`, `ratio_total += stretch_ratio` (`:91-94`). `final = min`. No sortable children -> return (`:100-102`).
2. `stretch_max = L - (n-1)*sep`; `stretch_diff = max(0, stretch_max - stretch_min)`; `stretch_avail += stretch_diff` (`:104-111`). So `stretch_avail` = free space plus the minimum sizes of the expanding children. If the container propagates a max size on that axis (`propagating_max_size`, `:49-50`), `stretch_avail = min(stretch_avail, combined_max)` (`:115-121`).
3. *Refit loop* (`:123-174`), while `ratio_total > 0`: `error = 0.0`; walk children in order; for each still-stretching child `px = stretch_avail * ratio / ratio_total` (float); `error += px - trunc(px)` (accumulated *before* the checks, `:141`).
   - `px < min`: child stops stretching (`final = min`), `ratio_total -= ratio`, `stretch_avail -= min`, restart the loop (`break`, `:142-150`).
   - `max >= 0 && px > max`: child stops stretching (`final = max`), `ratio_total -= ratio`, `stretch_avail -= max`, restart (`:151-159`).
   - else `final = trunc(px)`; if `error >= 1` and (`max < 0` or `final < max`) then `final += 1`, `error -= 1` (`:160-166`).
   - A full pass with no removal ends the loop. A child removed this way keeps `will_stretch = false` for the rest of the sort (so it is not "the last stretching child" in step 5).
4. *Alignment offset* (`:178-222`): `free = stretch_max - stretch_min - sum(final - min)`, clamped to `>= 0`. Horizontal: `BEGIN` -> `ofs = rtl ? free : 0`; `CENTER` -> `free / 2` (integer division); `END` -> `ofs = rtl ? 0 : free`. Vertical: `BEGIN` 0, `CENTER` `free/2`, `END` `free` (no RTL). Non-zero `free` only happens when no child expands (or all expanders were clamped by min/max).
5. *Placement* (`:224-288`): iteration order is child order, except horizontal + RTL iterates children *last to first* (`:230-238`). Between consecutive placed children `ofs += sep`. `from = ofs`, `to = ofs + final`; if the child is still `will_stretch` and is the last one iterated (`idx == n-1`) then `to = L` ("last one always fits perfect", `:258-263`). Horizontal rect `(from, 0, to-from, H)`, vertical `(0, from, W, to-from)` with the cross extent = full int size (`:269-273`); then `fit_child_in_rect` (cross-axis SHRINK flags apply there; main-axis SHRINK/FILL apply inside the slot). `ofs = to`. While propagating a max size, each child's parent-max cache is set to `max(combined_max - accumulated, 0)` on the main axis (`:275-281`, `:285`).

Consequences to reproduce exactly: a non-expanding child's slot is exactly `ceil(min)` wide; rounding residue goes to the first child whose accumulated fractional error crosses 1, and the last expanding child absorbs everything left to `L` (in RTL horizontal: the *first* child in tree order, because it is iterated last). Example: `L=100`, sep 0, three `EXPAND_FILL` children of ratio 1: `px = 33.33` each -> 33, 33, then the third gets `to = 100` -> 34.

**`add_spacer(begin)`** (`scene/gui/box_container.cpp:383-399`): adds a plain `Control` with `mouse_filter = PASS` and `SIZE_EXPAND_FILL` on the main axis, moves it to index 0 if `begin`, returns it.

**`VBoxContainer::add_margin_child(label, control, expand=false)`** (editor helper, `scene/gui/box_container.cpp:446-460`): appends a `Label` (theme variation `HeaderSmall`, text `label`), then a `MarginContainer` holding `control`; if `expand` the MarginContainer gets `SIZE_EXPAND_FILL` vertically; sets `control`'s accessibility name to `label`; returns the MarginContainer.

No drawing, no input, `FOCUS_NONE` (Container default).

**Oracles** — `tests/scene/test_box_container.cpp` (container 100x100, children plain `Control`s, default separation 4 unless overridden):

| Case | Line | Expected |
|---|---|---|
| HBox default | 50-80 | alignment BEGIN, not vertical; child flags FILL/FILL; child pos (0,0), size (0,100) |
| HBox child H flags (min 20x20) | 82-135 | FILL/SHRINK_BEGIN/CENTER/END without EXPAND all at x=0 (slot is 20 wide); `EXPAND|SHRINK_CENTER` -> x=40; `EXPAND|SHRINK_END` -> x=80 |
| HBox child V flags (min 0) | 137-168 | SHRINK_CENTER -> (0,50); SHRINK_END -> (0,100) |
| HBox alignment | 170-194 | BEGIN x=0, CENTER x=50, END x=100 |
| HBox alignment RTL | 196-221 | BEGIN x=100, CENTER x=50, END x=0 |
| Separation | 223-238 | sep 10 -> 2nd child at x=10 |
| Spacer | 240-255 | `child, spacer, child`, sep 0 -> 2nd child at x=100 |
| Expanding | 257-342 | one EXPAND_FILL -> 100 wide, other 0 at x=100; other min 20 -> 80/20 at x=80; both expand -> 50/50; ratio 1:3 -> 25 at 0, 75 at 25 |
| VBox mirror | 347-623 | same values on the y axis (`EXPAND|SHRINK_CENTER` -> y=40, `EXPAND|SHRINK_END` -> y=80; H SHRINK_CENTER -> x=50, SHRINK_END -> x=100); no RTL case |

### 3.2 CenterContainer

`CenterContainer : Container` (`scene/gui/center_container.h:35`). Property `use_top_left` (default `false`, `scene/gui/center_container.h:38`). No theme items, no internal children.

**Coverage reference — Godot `CenterContainer`** (declared `scene/gui/center_container.h:35` (`: Container`); binds `scene/gui/center_container.cpp:109`; reference `doc/classes/CenterContainer.xml`). A container that keeps child controls in its center.

| Configurable aspect (Godot property) | Type | Default | Bound at `center_container.cpp` |
|---|---|---|---|
| `use_top_left` | bool | `false` | 113 |

- `set_use_top_left` returns if unchanged, else `update_minimum_size()` + `queue_sort()` (`scene/gui/center_container.cpp:69-78`).
- Minimum size: `(0,0)` when `use_top_left`; otherwise per-axis max of children's `bound_min` (`scene/gui/center_container.cpp:35-50`). Desired size the same with `bound_desired` (`:52-67`).
- Allowed size flags: none (empty list on both axes, `:84-90`) — the inspector hides them; `fit_child_in_rect` still honours whatever flags are set.
- Sort (`:94-105`): every child gets size `m = bound_min` (float, not ceiled) at `ofs = floor((size - m)/2)` (both axes), or with `use_top_left` at `floor(-m/2)`, i.e. the child is centred on the container's origin and overflows up/left. No explicit RTL handling and no re-sort on layout-direction change (no `NOTIFICATION_LAYOUT_DIRECTION_CHANGED` case), so after an RTL switch the child sits at its mirrored position until something re-sorts it.
- Children overlap; each is centred independently.

**Oracles** — `tests/scene/test_center_container.cpp`:
- `:42-101` single child in 100x100: min 0 -> (50,50); min 20 -> (40,40); min 200 -> container grows to (200,200), child (0,0); reset -> (50,50), container back to (100,100); `use_top_left` -> (0,0); then RTL -> (100,0) (mirrored, no re-sort).
- `:103-168` two children: both (50,50); child1 min 20 -> (40,40), child2 stays (50,50); child1 min (200,0) -> container (200,100), child1 (0,50), child2 (100,50); child2 min (0,200) -> container (200,200), child1 (0,100), child2 (100,0).

### 3.3 MarginContainer

`MarginContainer : Container` (`scene/gui/margin_container.h:35`). Theme constants `margin_left/top/right/bottom` (default 0, `scene/theme/default_theme.cpp:1274-1277`). No properties of its own, no internal children.

**Coverage reference — Godot `MarginContainer`** (declared `scene/gui/margin_container.h:35` (`: Container`); binds `scene/gui/margin_container.cpp:140`; reference `doc/classes/MarginContainer.xml`). A container that keeps a margin around its child controls.

| Styleable part (theme item) | Kind | Default (`default_theme.cpp` line: value) | Bound at `margin_container.cpp` |
|---|---|---|---|
| `margin_bottom` | constant | 1277: `0` = `0` | 144 |
| `margin_left` | constant | 1274: `0` = `0` | 141 |
| `margin_right` | constant | 1276: `0` = `0` | 143 |
| `margin_top` | constant | 1275: `0` = `0` | 142 |

- Minimum size: per-axis max of children's `bound_min` plus `left+right` / `top+bottom` (`scene/gui/margin_container.cpp:35-52`). Desired size: per-axis max of children's raw `get_desired_size()` (not the bound one) plus margins (`:54-71`).
- Inner max size handed to children = own combined max minus the margins (`:73-80`).
- Sort: every child is fitted into `Rect2(left, top, int(w - left - right), int(h - top - bottom))` (int truncation of the size, `:120-131`). Margins are *not* mirrored in RTL (left stays left).
- `get_margin_size(Side)` returns the cached theme constant; invalid side -> error, returns 0 (`:100-115`).
- `NOTIFICATION_THEME_CHANGED` -> `update_minimum_size()` (`:134-136`); allowed flags: FILL and SHRINK_* only (`:82-98`).
- Negative margins are allowed (they enlarge the child rect beyond the container).

**Oracles** — `tests/scene/test_margin_container.cpp`:
- `:42-84` defaults: all four margins 0; child (min 20x10) in 100x80 -> pos (0,0), size (100,80); container min (20,10).
- `:86-117` margins 10/20/30/40 (L/T/R/B), container 200x150 -> child pos (10,20), size (160,90); container min (60,70).
- `:119-144` margins 1/2/3/4, children min (40,10) and (20,50) -> container min (44,56).

### 3.4 PanelContainer

`PanelContainer : Container` (`scene/gui/panel_container.h:35`). Theme stylebox `panel` (default `make_flat_stylebox(style_normal_color, 0,0,0,0)`, `scene/theme/default_theme.cpp:1296`). Constructor sets `mouse_filter = MOUSE_FILTER_STOP` ("has visible stylebox", `scene/gui/panel_container.cpp:130-133`).

**Coverage reference — Godot `PanelContainer`** (declared `scene/gui/panel_container.h:35` (`: Container`); binds `scene/gui/panel_container.cpp:126`; reference `doc/classes/PanelContainer.xml`). A container that keeps its child controls within the area of a .

Overridden inherited defaults: `mouse_filter` = `0`.

| Styleable part (theme item) | Kind | Default (`default_theme.cpp` line: value) | Bound at `panel_container.cpp` |
|---|---|---|---|
| `panel` | stylebox | 1296: `make_flat_stylebox(style_normal_color, 0, 0, 0, 0)` | 127 |

- Minimum size: per-axis max of children's `bound_min` plus `panel->get_minimum_size()` (sum of content margins) (`scene/gui/panel_container.cpp:35-51`). Desired: raw child `get_desired_size()` max plus the same (`:53-69`). Inner max = own max minus stylebox min size (`:71-79`).
- Sort: `rect = Rect2(panel->get_offset(), size - panel->get_minimum_size())`, i.e. position = (content_margin_left, content_margin_top); every child fitted into it (`:106-122`). No RTL swap of margins.
- Draw: `panel->draw(ci, Rect2(0,0,size))` (`:101-104`), nothing else.
- Allowed flags FILL + SHRINK_* (`:81-97`).

**Oracles** — `tests/scene/test_panel_container.cpp`: `:43-54` default `mouse_filter == STOP`; `:56-86` StyleBoxEmpty content margins (5,6,7,8) (L,T,R,B), container 100x80, child min 20x10 -> child pos (5,6), size (88,66), container min (32,24); `:88-112` margins (2,3,4,5), children min (40,10)/(20,50) -> min (46,58).

### 3.5 AspectRatioContainer

`AspectRatioContainer : Container` (`scene/gui/aspect_ratio_container.h:35`). Defaults: `ratio = 1.0`, `stretch_mode = STRETCH_FIT`, `alignment_horizontal = alignment_vertical = ALIGNMENT_CENTER` (`scene/gui/aspect_ratio_container.h:57-60`). `ratio` hint range `0.001..10, or_greater` (`scene/gui/aspect_ratio_container.cpp:189`). No theme items.

**Coverage reference — Godot `AspectRatioContainer`** (declared `scene/gui/aspect_ratio_container.h:35` (`: Container`); binds `scene/gui/aspect_ratio_container.cpp:176`; reference `doc/classes/AspectRatioContainer.xml`). A container that preserves the proportions of its child controls.

| Configurable aspect (Godot property) | Type | Default | Bound at `aspect_ratio_container.cpp` |
|---|---|---|---|
| `alignment_horizontal` | AspectRatioContainer.AlignmentMode | `1` | 193 |
| `alignment_vertical` | AspectRatioContainer.AlignmentMode | `1` | 194 |
| `ratio` | float | `1.0` | 189 |
| `stretch_mode` | AspectRatioContainer.StretchMode | `2` | 190 |

Enumerated options:
- `StretchMode`: `STRETCH_WIDTH_CONTROLS_HEIGHT`=0, `STRETCH_HEIGHT_CONTROLS_WIDTH`=1, `STRETCH_FIT`=2, `STRETCH_COVER`=3
- `AlignmentMode`: `ALIGNMENT_BEGIN`=0, `ALIGNMENT_CENTER`=1, `ALIGNMENT_END`=2

- Every setter returns if unchanged, else `queue_sort()` only (no min-size update; ratio does not enter min size) (`scene/gui/aspect_ratio_container.cpp:49-79`).
- Minimum size: per-axis max of children's `bound_min` (`:36-47`).
- Sort (`:101-172`), per sortable child, all in float, no rounding:
  - A `TextureRect` child whose `expand_mode` is `EXPAND_FIT_WIDTH_PROPORTIONAL` or `EXPAND_FIT_HEIGHT_PROPORTIONAL` is skipped entirely (left where it is) with a one-time warning (`:110-117`).
  - `cs = (ratio, 1)`; `k` = `WIDTH_CONTROLS_HEIGHT`: `W/ratio`; `HEIGHT_CONTROLS_WIDTH`: `H/1`; `FIT`: `min(W/ratio, H)`; `COVER`: `max(W/ratio, H)` (`:119-136`). `cs = max(cs*k, bound_min)` per axis (`:137-138`).
  - `align` = BEGIN 0.0 / CENTER 0.5 / END 1.0 per axis; `off = (size - cs) * align` (can be negative for COVER/overflow) (`:140-164`).
  - LTR: `fit_child_in_rect(Rect2(off, cs))`; RTL: `x = W - off.x - cs.x` (horizontal alignment mirrored) (`:166-170`). Then `fit_child_in_rect` applies the child's own SHRINK flags *inside that box* (with RTL-swapped begin/end per 3.0).
- Allowed flags FILL + SHRINK_* (`:81-97`).

**Oracles** — `tests/scene/test_aspect_ratio_container.cpp`:
- `:42-71` defaults: STRETCH_FIT, ratio 1.0, child flags FILL/FILL, child at (0,0) before sizing.
- `:73-117` FIT: 200x100 -> child 100x100; 100x200 -> 100x100; ratio 2 -> 100x50; ratio 0.5 -> 100x200; then 200x100 -> 50x100.
- `:119-189` modes at 200x100: FIT 100x100, WIDTH_CONTROLS_HEIGHT 200x200, HEIGHT_CONTROLS_WIDTH 100x100, COVER 200x200; at 100x200: FIT 100x100, WIDTH_CONTROLS_HEIGHT 100x100, HEIGHT_CONTROLS_WIDTH 200x200, COVER 200x200.
- `:191-254` alignment: 200x100 H CENTER x=50, BEGIN 0, END 100; 100x200 V CENTER y=50, BEGIN 0, END 100.
- `:256-356` child flags (min 0, so a non-FILL child collapses to 0 inside the 100x100 box at offset 50): H SHRINK_BEGIN x=50, SHRINK_CENTER 100, SHRINK_END 150; RTL: FILL 50, SHRINK_BEGIN 150, SHRINK_CENTER 100, SHRINK_END 50; V (100x200): SHRINK_BEGIN y=50, CENTER 100, END 150.

### 3.6 GridContainer

`GridContainer : Container` (`scene/gui/grid_container.h:35`). Property `columns` (default 1, range hint `1..1024`, `scene/gui/grid_container.cpp:375`); theme constants `h_separation`, `v_separation` (`round(4*scale)`, `scene/theme/default_theme.cpp:1278-1279`). Extra C++ getter `get_h_separation()` returns the cached constant (`scene/gui/grid_container.cpp:367-369`).

**Coverage reference — Godot `GridContainer`** (declared `scene/gui/grid_container.h:35` (`: Container`); binds `scene/gui/grid_container.cpp:371`; reference `doc/classes/GridContainer.xml`). A container that arranges its child controls in a grid layout.

| Configurable aspect (Godot property) | Type | Default | Bound at `grid_container.cpp` |
|---|---|---|---|
| `columns` | int | `1` | 375 |

| Styleable part (theme item) | Kind | Default (`default_theme.cpp` line: value) | Bound at `grid_container.cpp` |
|---|---|---|---|
| `h_separation` | constant | 1278: `Math::round(4 * scale)` = `4` | 377 |
| `v_separation` | constant | 1279: `Math::round(4 * scale)` = `4` | 378 |

- `set_columns(n)`: `n < 1` -> error, no change; unchanged -> return; else `queue_sort()` + `update_minimum_size()` (`scene/gui/grid_container.cpp:351-361`).
- Notifications: `SORT_CHILDREN` -> `_resort()` then `update_minimum_size()`; `THEME_CHANGED` -> `update_minimum_size()`; `TRANSLATION_CHANGED` / `LAYOUT_DIRECTION_CHANGED` -> `queue_sort()` (`:333-349`).
- Cell assignment: the k-th sortable child (0-based, skipping non-sortable ones) is at `row = k / columns`, `col = k % columns` (`:59-61`). Hidden children do not occupy a cell.

**Minimum size** (`_get_minimum_size`, `scene/gui/grid_container.cpp:381-428`): over `VISIBLE` children, `ms = Size2i(bound_min)` (truncated, not ceiled); `colw[c] = max ms.w`, `rowh[r] = max ms.h`; result = `sum(colw) + h_sep*max_col_index`, `sum(rowh) + v_sep*max_row_index`. Desired size: same with `bound_desired`.

**Sort** (`_resort`, `scene/gui/grid_container.cpp:38-331`):
1. Per column/row (`:53-99`): `col_minw`, `row_minh` = max of `Size2i(bound_min)`; `col_maxw`/`row_maxh` = max of the child's int max size, where an unbounded child (`max < 0`) counts as the container's combined max if `>= 0`, else the container's int size (`:79-91`); then `col_maxw = max(col_maxw, col_minw)` (`:101-111`). A column is *expanded* if any child in it has `EXPAND` on H; a row if any child has `EXPAND` on V (`:93-98`).
2. `max_col = min(count, columns)`, `max_row = ceil(count/columns)` (`:113-114`). Empty column indices `count..columns-1` (only when fewer children than columns) are added to the expanded set (`:116-119`) and take a share of the free width.
3. `remaining = get_size()` (float) minus `colw` of non-expanded columns, minus `rowh` of non-expanded rows, minus `v_sep*max(max_row-1,0)` and `h_sep*max(max_col-1,0)` (`:122-135`).
4. *Min-fit loop* per axis (`:137-179`): while some expanded column has `remaining/count_expanded < col_minw` (float division), remove the expanded column with the largest `col_minw` (lowest index on ties), `remaining -= col_minw`, freeze it at `col_minw`. Same for rows.
5. *Max-cap loop* per axis (`:181-217`): while the first (ascending index) expanded column with `remaining/count_expanded > col_maxw` exists, freeze it at `col_maxw` and subtract.
6. Sizes (`:220-232`): `expand = int(remaining / count_expanded)`, `rem_px = int(remaining - count_expanded*expand)`. The first `rem_px` expanded columns (ascending index, within `max_col`) get `+1` (`:240-259`, `:294-299`); same for rows.
7. Placement (`:264-330`): at `col == 0`, `col_ofs = rtl ? width : 0`; for `row > 0`, `row_ofs += (row-1 expanded ? row_expand : row_minh[row-1]) + v_sep`, `+1` if the previous row got a remainder pixel (`:273-287`). Cell size `w = expanded ? col_expand(+1) : (frozen ? frozen : col_minw)`, same for `h` (`:289-299`). Note: the row offset uses `row_minh` for a *frozen* row, not its frozen size. LTR rect `(col_ofs, row_ofs, w, h)`, then `col_ofs += w + h_sep`; RTL rect `(col_ofs - w, row_ofs, w, h)`, then `col_ofs -= w + h_sep` (`:314-322`). Then `fit_child_in_rect`.

No drawing, no input.

**Oracles** — `tests/scene/test_grid_container.cpp` (separations overridden to 0 unless stated):
- `:42-70` defaults: `columns == 1`; child min 20x10 in 200x200 -> pos (0,0), size (20,10) (no expansion).
- `:72-121` 2 columns, four 10x10 children -> (0,0), (10,0), (0,10), (10,10).
- `:123-182` 2 columns, h_sep 5, v_sep 7, mins (10,20), (30,10), (15,40): `get_h_separation()==5`; min size (50,67); at 50x67: positions (0,0), (20,0), (0,27); sizes (15,20), (30,20), (15,40).
- `:184-231` 2 columns, 100x100, three 20x20 children, child1 EXPAND_FILL both axes -> sizes (80,80), (20,80), (80,20); child2 at (80,0), child3 at (0,80).
- `:233-263` RTL, 40x20, two 20x20 -> child1 (20,0), child2 (0,0).

### 3.7 FlowContainer, HFlowContainer, VFlowContainer

`FlowContainer : Container` (`scene/gui/flow_container.h:35`); `HFlowContainer` / `VFlowContainer` fix `vertical` like the box classes (`scene/gui/flow_container.h:106`, `:114`; hidden property `scene/gui/flow_container.cpp:424-428`; `set_vertical` error `:463`). Defaults: `alignment = BEGIN`, `last_wrap_alignment = INHERIT`, `vertical = false`, `reverse_fill = false` (`scene/gui/flow_container.h:56-59`). Theme `h_separation`/`v_separation` for all three classes (`round(4*scale)`, `scene/theme/default_theme.cpp:1289-1294`). Terminology: a *line* is a row (horizontal) or a column (vertical); "length" is along the flow axis, "height" across it.

**Coverage reference — Godot `FlowContainer`** (declared `scene/gui/flow_container.h:35` (`: Container`); binds `scene/gui/flow_container.cpp:489`; reference `doc/classes/FlowContainer.xml`). A container that arranges its child controls horizontally or vertically and wraps them around at the borders.

| Configurable aspect (Godot property) | Type | Default | Bound at `flow_container.cpp` |
|---|---|---|---|
| `alignment` | FlowContainer.AlignmentMode | `0` | 509 |
| `last_wrap_alignment` | FlowContainer.LastWrapAlignmentMode | `0` | 510 |
| `reverse_fill` | bool | `false` | 512 |
| `vertical` | bool | `false` | 511 |

Enumerated options:
- `AlignmentMode`: `ALIGNMENT_BEGIN`=0, `ALIGNMENT_CENTER`=1, `ALIGNMENT_END`=2
- `LastWrapAlignmentMode`: `LAST_WRAP_ALIGNMENT_INHERIT`=0, `LAST_WRAP_ALIGNMENT_BEGIN`=1, `LAST_WRAP_ALIGNMENT_CENTER`=2, `LAST_WRAP_ALIGNMENT_END`=3

| Styleable part (theme item) | Kind | Default (`default_theme.cpp` line: value) | Bound at `flow_container.cpp` |
|---|---|---|---|
| `h_separation` | constant | 1289: `Math::round(4 * scale)` = `4` | 514 |
| `v_separation` | constant | 1290: `Math::round(4 * scale)` = `4` | 515 |

Operations (Godot methods, 1): `get_line_count() const`.

**Coverage reference — Godot `HFlowContainer`** (declared `scene/gui/flow_container.h:101` (`: FlowContainer`); reference `doc/classes/HFlowContainer.xml`). A container that arranges its child controls horizontally and wraps them around at the borders.

**Coverage reference — Godot `VFlowContainer`** (declared `scene/gui/flow_container.h:109` (`: FlowContainer`); reference `doc/classes/VFlowContainer.xml`). A container that arranges its child controls vertically and wraps them around at the borders.

- Setters for `alignment`, `last_wrap_alignment`, `reverse_fill` return if unchanged, else call `_resort()` synchronously (`scene/gui/flow_container.cpp:438-479`). `set_vertical`: `update_minimum_size()` + `_resort()` (`:462-467`). Notifications as GridContainer (`:406-422`).
- `get_line_count()` returns the line count of the last sort (`:430-432`). C++-only `get_line_max_child_count()` returns the child count of the *first* line (`:434-436`, `:347`).
- `_resort()` returns immediately if `!is_visible_in_tree()` (`:47-50`).

**Minimum size** (`_get_minimum_size`, `scene/gui/flow_container.cpp:350-372`): flow axis = max of children's `Size2i(bound_min)` on that axis (the widest single child); cross axis = `cached_size` from the *previous* `_resort()` (sum of line heights + separations). Empty -> (0,0). Because a sort ends with `update_minimum_size()` (`:409-410`), wrapping changes the min height and may trigger a parent re-sort.

**Sort, pass 1: line breaking** (`scene/gui/flow_container.cpp:60-133`), horizontal shown (vertical swaps axes and uses `v_sep` along the flow, `h_sep` between columns). `S = int(width)`. For each sortable child, `m = Size2i(bound_min)` (truncated):
- If the line already has children, `ofs.x += h_sep`. If `ofs.x + m.x > S`: close the line with `length = ofs.x - h_sep`, `stretch_avail = S - length`, its ratio total, `is_filled = true`; start a new line at `ofs.y += line_height + v_sep`, `ofs.x = 0` (`:101-114`). The child always goes into the (new) line, even if wider than `S`. Edge case: if the *first* sortable child is wider than `S`, an empty line (0 children, height 0) is pushed first, so that child starts at `y = v_sep`.
- `line_height = max(line_height, m.y)`; `ofs.x += m.x` (`:116-120`).
- The final line: `length = ofs.x`, `is_filled = (ofs.x + last_child.bound_min.x > S)` (heuristic; `:128-133`).

**Pass 2: expansion** (per line, at its first child, `:164-240`): expanding children = `EXPAND` on the flow axis. `remain = line.stretch_avail` (the free space only; min sizes are *not* part of the pool, unlike BoxContainer). While `ratio_total > 0`: for each active expander `st = int(remain * ratio / ratio_total)`; if `st > max_stretch` (`max - min` when the child has a max size, else `INT_MAX`), freeze it at `max_stretch`, subtract, restart; otherwise assign every active expander `int(remain * ratio / ratio_total)` and stop (`:193-232`). No remainder distribution: truncated pixels stay in `line.stretch_avail = max(avail - used, 0)` (`:234-239`) and are consumed by alignment below.

**Pass 2: alignment** (only when `line.stretch_avail > 0` after expansion, added to `ofs` at the line's first child, `:244-288`). `A = line.stretch_avail`; `P = previous line's stretch_avail` when the line is not the first and `!is_filled` (only the final line can be unfilled), else `P = 0`; `lw` = `last_wrap_alignment`, applied only when the line is not the first and not filled. Results are converted to `int` (truncation):

| alignment | lw not applicable / INHERIT | lw = BEGIN | lw = CENTER | lw = END |
|---|---|---|---|---|
| BEGIN | 0 | 0 | `(A-P)*0.5` | `A-P` |
| CENTER | `A*0.5` | `P*0.5` | `A*0.5` | `A - P*0.5` |
| END | `A` | `P` | `P + (A-P)*0.5` | `A` |

Effect: the last line's children line up with the grid of the line above (its left edge for BEGIN, centre for CENTER, right edge for END).

**Pass 2: child rect** (`:290-341`): `size = m` (the cached `Size2i(bound_min)`); cross axis set to the line height if the cross-axis flags contain `FILL`, `SHRINK_CENTER` or `SHRINK_END` (a pure `SHRINK_BEGIN` child keeps its min); flow axis `+= stretch` if `EXPAND`. Rect `(ofs, size)`; then mirroring with the container's rect size: horizontal `reverse_fill` -> `y = H - y - h` (lines stack bottom-up); horizontal RTL -> `x = W - x - w`; vertical: `x = W - x - w` when `rtl != reverse_fill` (RTL and reverse_fill cancel) (`:327-333`). Then `fit_child_in_rect`; `ofs += size + sep` along the flow. Lines advance by `line.min_line_height + sep` (`:151-162`).
- A `TextureRect` child with any `EXPAND_FIT_*` expand mode keeps its current size (one-time warning) when there is more than one line (`:290-305`).
- After the loop: `cached_size = ofs.y + last line_height` (horizontal; `ofs.x` for vertical), `cached_line_count = lines`, `cached_line_max_child_count = lines[0].child_count` (`:345-347`).

**Allowed size flags**: `EXPAND` only on the flow axis (`:382-404`).

**Oracles** — `tests/scene/test_flow_container.cpp` (separations 0, container 100x100 unless stated, children 20x10 for H / 20x20 for V):

| Case | Line | Expected |
|---|---|---|
| HFlow defaults | 52-103 | BEGIN, INHERIT, not vertical, no reverse fill; 1 line, max child count 3; x = 0, 20, 40 |
| HFlow wrap (50x100, 3 children) | 105-155 | 2 lines, first line 2 children; (0,0), (20,0), (0,10); lw CENTER -> child3 (10,10); lw END -> (20,10) |
| HFlow alignment/RTL (2 children) | 157-203 | CENTER 30, 50; END 60, 80; BEGIN+RTL 80, 60 |
| HFlow expand | 205-246 | both EXPAND_FILL -> 50 wide each, 2nd at x=50; ratio 1:3 -> 35 and 65 (60 free px split 15/45), 2nd at x=35 |
| HFlow reverse fill (50x100) | 248-302 | normal (0,0) and (0,10); reverse -> (0,90), (20,90), (0,80); + RTL -> (30,90), (10,90), (30,80) |
| VFlow defaults | 317-368 | vertical; 1 line, count 3; y = 0, 10, 20 |
| VFlow wrap (100x50) | 370-420 | 2 lines, count 2; (0,0), (0,20), (20,0); lw CENTER -> (20,10); END -> (20,20) |
| VFlow alignment/RTL | 422-468 | CENTER y 30, 50; END 60, 80; BEGIN+RTL -> (80,0), (80,20) |
| VFlow expand | 470-511 | 20x50 each, 2nd at y=50; ratio 1:3 -> 35/65, 2nd at y=35 |
| VFlow reverse fill (100x30) | 513-571 | columns x = 0, 20, 40; reverse -> 80, 60, 40; + RTL -> 0, 20, 40 |

### 3.8 SplitContainer, HSplitContainer, VSplitContainer (+ SplitContainerDragger, SplitContainerMultiDragger)

`SplitContainer : Container` (`scene/gui/split_container.h:98`); `HSplitContainer`/`VSplitContainer` fix `vertical` (`is_fixed`, `scene/gui/split_container.h:250-264`; `set_vertical` error `scene/gui/split_container.cpp:1564`; property hidden `:1104-1108`). In 4.7 a SplitContainer holds **N children and N-1 split bars**; `split_offsets[i]` belongs to bar i. Theme items are set for all three classes (`scene/theme/default_theme.cpp:1258-1286`, `:1297-1299`); `grabber`/`touch_dragger` icons are only defined for the H/V subclasses, a plain `SplitContainer` uses `h_grabber`/`v_grabber`, `h_touch_dragger`/`v_touch_dragger` by orientation (`scene/gui/split_container.cpp:407-429`). Default grabber icons are `hsplitter.svg` 8x48 / `vsplitter.svg` 48x8 (`scene/theme/icons/hsplitter.svg`), so at scale 1 the effective separation is `max(12, 8) = 12`.

**Coverage reference — Godot `SplitContainer`** (declared `scene/gui/split_container.h:98` (`: Container`); binds `scene/gui/split_container.cpp:1730`; reference `doc/classes/SplitContainer.xml`). A container that arranges child controls horizontally or vertically and provides grabbers for adjusting the split ratios between them.

| Configurable aspect (Godot property) | Type | Default | Bound at `split_container.cpp` |
|---|---|---|---|
| `collapsed` | bool | `false` | 1773 |
| `drag_area_highlight_in_editor` | bool | `false` | 1784 |
| `drag_area_margin_begin` | int | `0` | 1781 |
| `drag_area_margin_end` | int | `0` | 1782 |
| `drag_area_offset` | int | `0` | 1783 |
| `drag_nested_intersections` | bool | `false` | 1778 |
| `dragger_visibility` | SplitContainer.DraggerVisibility | `0` | 1775 |
| `dragging_enabled` | bool | `true` | 1774 |
| `split_offset` | int | `0` | 1808 |
| `split_offsets` | PackedInt32Array | `PackedInt32Array(0)` | 1772 |
| `touch_dragger_enabled` | bool | `false` | 1777 |
| `vertical` | bool | `false` | 1776 |

Events (Godot signals; see the prose for firing rules): `drag_ended()` (split_container.cpp:1770); `drag_started()` (split_container.cpp:1769); `dragged(offset: int)` (split_container.cpp:1768).

Enumerated options:
- `DraggerVisibility`: `DRAGGER_VISIBLE`=0, `DRAGGER_HIDDEN`=1, `DRAGGER_HIDDEN_COLLAPSED`=2

| Styleable part (theme item) | Kind | Default (`default_theme.cpp` line: value) | Bound at `split_container.cpp` |
|---|---|---|---|
| `touch_dragger_color` | color | 1258: `Color(1, 1, 1, 0.3)` = `Color(1, 1, 1, 0.3)` | 1790 |
| `touch_dragger_hover_color` | color | 1260: `Color(1, 1, 1, 0.6)` = `Color(1, 1, 1, 0.6)` | 1792 |
| `touch_dragger_pressed_color` | color | 1259: `Color(1, 1, 1, 1)` = `Color(1, 1, 1, 1)` | 1791 |
| `autohide` | constant | 1286: `1` = `1` | 1795 |
| `minimum_grab_thickness` | constant | 1283: `Math::round(6 * scale)` = `6` | 1794 |
| `separation` | constant | 1280: `Math::round(12 * scale)` = `12` | 1793 |
| `grabber` | icon | set per subclass: VSplitContainer @1268: `icons["vsplitter"]`, HSplitContainer @1269: `icons["hsplitter"]` | 1799 |
| `h_grabber` | icon | 1266: `icons["hsplitter"]` | 1800 |
| `h_touch_dragger` | icon | 1262: `icons["h_dragger"]` | 1797 |
| `touch_dragger` | icon | set per subclass: VSplitContainer @1264: `icons["v_dragger"]`, HSplitContainer @1265: `icons["h_dragger"]` | 1796 |
| `v_grabber` | icon | 1267: `icons["vsplitter"]` | 1801 |
| `v_touch_dragger` | icon | 1263: `icons["v_dragger"]` | 1798 |
| `split_bar_background` | stylebox | 1297: `make_empty_stylebox(0, 0, 0, 0)` | 1802 |

Operations (Godot methods, 3): `clamp_split_offset(priority_index)`, `get_drag_area_control()`, `get_drag_area_controls()`.

**Coverage reference — Godot `HSplitContainer`** (declared `scene/gui/split_container.h:250` (`: SplitContainer`); reference `doc/classes/HSplitContainer.xml`). A container that splits two child controls horizontally and provides a grabber for adjusting the split ratio.

**Coverage reference — Godot `VSplitContainer`** (declared `scene/gui/split_container.h:258` (`: SplitContainer`); reference `doc/classes/VSplitContainer.xml`). A container that splits two child controls vertically and provides a grabber for adjusting the split ratio.

Incidental vs required: the per-bar `SplitContainerDragger` child Controls, the `TextureRect` touch handle and the `SplitContainerMultiDragger` nodes are Godot's implementation vehicle (internal children). The requirement is the observable behaviour: one hit/draw region per bar with the geometry below, its cursor, the drag state machine and events, keyboard/accessibility stepping, and the exact clamping. `get_drag_area_controls()` does expose the per-bar regions to scripts (one `Control` per bar), so luna needs some handle per bar.

#### 3.8.1 Internal children
- Constructor: `split_offsets = [0]`, creates one `SplitContainerDragger` as an `INTERNAL_MODE_BACK` child (`scene/gui/split_container.cpp:1812-1819`). `_update_draggers()` keeps `max(valid_children - 1, 1)` draggers, adding new ones as internal-back children (and enabling their touch dragger if needed), removing extras from the end after `stop_dragging()`, then renumbering `dragger_index` (`:1020-1074`). When the count changes, all nested multi-draggers are removed and re-requested deferred (`:1029-1045`).
- `SplitContainerDragger`: `focus_mode = FOCUS_ACCESSIBILITY` (focusable only while a screen reader / accessibility is active) (`:403-405`); `mouse_filter` set every sort to `STOP` if `dragging_enabled` else `IGNORE` (`:992`). Hidden when fewer than 2 valid children (`:942-944`), else `visible = !collapsed` (`:951-953`).
- **Valid children** (`valid_children`): non-internal, non-top-level `Control` children with `is_visible()` (not `is_visible_in_tree`), kept incrementally in child order by `add_child_notify`/`remove_child_notify`/`move_child_notify`/`visibility_changed` (`:1140-1223`, `_add_valid_child` `:1225-1285`, `_remove_valid_child` `:1287-1326`).

#### 3.8.2 Separation and minimum size
- `_get_separation()` (`:431-442`): `DRAGGER_HIDDEN_COLLAPSED` -> 0; `touch_dragger_enabled` -> theme `separation`; else `max(separation, grabber icon width (H) / height (V))`. So `DRAGGER_HIDDEN` keeps the full gap, only hides the icon.
- Min size (`_get_minimum_size`, `:1076-1094`): main axis `sep*(n-1) + sum(int(bound_min))` (sep only when `n >= 2`); cross axis `max`. Desired size: same with `bound_desired`. Only *valid* children count.
- Allowed size flags: `EXPAND` only on the main axis (`:1606-1628`).

#### 3.8.3 Default bar positions (`_update_default_dragger_positions`, `scene/gui/split_container.cpp:713-825`)
`L = int(size on axis)`. Every child: `min = int(bound_min)`, `max = int(combined_max)`. A child *expands* if it has `EXPAND` on the main axis **and** `stretch_ratio > 0`. `stretchable = L - sep*(n-1) - sum(min of non-expanding)`.
- **Deprecated two-child special case** (compiled unless `DISABLE_DEPRECATED`, so present in normal builds): if exactly two valid children and both expand, `default[0] = int(L * r0/(r0+r1) - sep*0.5)`, ignoring min sizes (`:755-762`). E.g. L=500, sep=12: equal ratios -> 244; ratio 2:1 -> `int(333.33 - 6)` = 327.
- Otherwise a refit loop like BoxContainer's (`:765-804`): `want = ratio/total * stretchable` (float); `error += frac(want)`; `want < min` -> stop expanding (final = min, `stretchable -= min`), restart; `max >= 0 && want > max` -> final = max, restart; else `final = int(want)` (+1 when `error >= 1`).
- Positions (`:806-824`): walk bars i = 0..n-2 accumulating `pos += final[i]` (then `+ sep`); `expands_seen` counts expanding children `<= i`. `expands_seen == 0` -> `default[i] = 0` (bar hugs the start); `expands_seen >= expand_count` -> `default[i] = L - sep` (bar hugs the end); else `default[i] = pos`. With no expanding children every default is 0 (then clamping pushes bars to the children's min sizes).

#### 3.8.4 Actual bar positions (`_update_dragger_positions(clamp_index = -1)`, `scene/gui/split_container.cpp:827-930`)
- `split_offsets` is grown (zero-filled) to `max(1, n-1)` if shorter; never shrunk here (`:838-840`).
- **Valid range** of bar i (`_get_valid_range`, `:444-492`): `lo = sep*i + sum(min of children 0..i)`, `hi = L - sep*(n-1-i) - sum(min of children i+1..n-1)`; if all children `0..i` have a max size, `hi = min(hi, sep*i + sum(their max))`; if all children right of the bar have a max, `lo = max(lo, L - (sep*(n-1-i) + sum(their max)))`.
- **Collapsed** (`:842-855`): `pos[i] = clamp(default[i], range)`; offsets are untouched unless a clamp index was passed (then `offset = pos - default`). Children are laid out as if all offsets were 0; the stored offsets survive un-collapsing.
- Otherwise `pos[i] = clamp(default[i] + offset[i], range)` (`:858-862`), then overlap resolution:
  - `clamp_index == -1` (normal sort, `:865-875`): left to right, if `pos[i+1] < pos[i] + sep + min[i+1]` push bar i+1 right to that value and re-clamp bar i to its range. Net effect: an earlier bar wins over a later one.
  - `clamp_index = k` (drag / `clamp_split_offset(k)`, `:876-915`): bar k keeps its clamped position; bars left of k are pushed so child i+1 keeps `>= min` and `<= max`; bars right of k likewise. Then **all** offsets are rewritten as `pos - default` (`:917-922`), i.e. the clamped result is stored back.
- RTL horizontal: `pos[i] = L - pos[i] - sep` after everything (`:924-929`). Offsets are always in logical (start-relative) space.

#### 3.8.5 Sort (`_resort`, `scene/gui/split_container.cpp:932-1018`)
- Returns if not visible in tree. `n < 2`: the single child (if any) gets the whole rect; draggers hidden (`:936-950`).
- Recompute defaults and positions; child i rect on the main axis: LTR `start = i==0 ? 0 : pos[i-1] + sep`, `end = i==n-1 ? L : pos[i]`; horizontal RTL `start = i==n-1 ? 0 : pos[i] + sep`, `end = i==0 ? L : pos[i-1]` (`:964-982`). Cross axis = full int size. Then `fit_child_in_rect`.
- Bar regions (`:986-1003`): `ctrl = max(sep, minimum_grab_thickness)`, `bo = (ctrl - sep)*0.5`. Horizontal: dragger rect `(pos - bo + drag_area_offset*(rtl?-1:1), margin_begin, ctrl, H - margin_begin - margin_end)`; its local `split_bar_rect = (int(bo) - drag_area_offset*(rtl?-1:1), 0, sep, H - mb - me)`. Vertical: rect `(rtl ? margin_end : margin_begin, pos - bo + drag_area_offset, W - mb - me, ctrl)`, local bar `(0, int(bo) - drag_area_offset, W - mb - me, sep)`. So `drag_area_offset` shifts the hit region but not the drawn bar; margins shrink both along the cross axis (vertical containers swap the margins in RTL, horizontal ones do not).
- `NOTIFICATION_SORT_CHILDREN` -> `_resort()`; `THEME_CHANGED` -> `update_minimum_size()`; `TRANSLATION_CHANGED`/`LAYOUT_DIRECTION_CHANGED` -> `queue_sort()`; hidden -> nested ancestors updated (`:1110-1138`).

#### 3.8.6 Keeping child sizes when the child set changes (`_set_desired_sizes`, `scene/gui/split_container.cpp:494-711`)
- With > 2 valid children, removing / hiding a child, moving a child, or (after the first removal ever, `can_use_desired_sizes`) adding / showing one, captures each child's current size from the offsets (`_get_desired_sizes`, `:494-511`), edits the list (removed child dropped; moved child's size moved with it; a shown/added child inserted with its *current* `get_size()`), and recomputes `split_offsets` so the other children keep their sizes (`:1183-1214`, `:1252-1284`, `:1293-1325`). With 2 or fewer children offsets are simply kept as-is (oracles at `tests/scene/test_split_container.cpp:146-189`, `:1006-1214`).
- Algorithm: `final[i] = max(min[i], desired[i])`; `available = L - sum - sep*(n-1)` (or the propagated max size when expanding children exist). Grow: distribute positive `available` over expanding children (EXPAND && ratio > 0, excluding the *priority* child = the inserted/moved one) by ratio, capped by max, iterate (`:556-590`). Shrink expanding children by ratio down to their min (`:592-625`). Then shrink non-expanding children "largest first": repeatedly reduce all children equal to the largest size toward the second-largest (or just enough), skipping the priority child until nothing else can shrink (`:627-675`). If expanding children make the total exceed the size, the container itself is resized (`:677-690`). Offsets are rebuilt as `pos - default[i]` with an error accumulator (`:694-710`).
- `set_split_offsets(arr)`: if unequal, stores it; `split_offset_pending = arr.size() > 1 && arr.size() != n-1` (a scene can set offsets before its children exist, `:1515-1522`); `queue_sort()`.

#### 3.8.7 Methods
- `set_split_offset(offset, index=0)` (C++; scripts get the deprecated `split_offset` property bound to index 0, `:1804-1809`): index out of range -> error; unchanged -> return; else store and `queue_sort()`. **Not clamped**: the stored value may lie outside the reachable range (oracle `tests/scene/test_split_container.cpp:801-822`: `set_split_offset(1000)` keeps 1000 while the bar sits at `L - sep`). `get_split_offset(index)` -> 0 with error when out of range (`:1500-1513`).
- `clamp_split_offset(priority_index = 0)`: index must be valid; `< 2` valid children -> no-op; else `_update_dragger_positions(priority_index)` (rewrites all offsets to the reachable values, priority bar wins) and `queue_sort()` (`:1528-1537`).
- `set_collapsed`, `set_dragger_visibility`, `set_drag_area_margin_begin/_end`, `set_drag_area_offset`: return if unchanged, else `queue_sort()` (`:1539-1553`, `:1630-1660`). `set_vertical`: updates touch draggers, `update_minimum_size()`, `_resort()` synchronously (`:1563-1575`). `set_dragging_enabled`: stops all drags when disabling, refreshes touch handles, `viewport->update_mouse_cursor_state()`, `_resort()` (`:1581-1600`). `set_drag_area_highlight_in_editor` only redraws the draggers (`:1666-1671`). `set_touch_dragger_enabled` toggles the touch handle on every dragger (`:1686-1694`). `get_drag_area_controls()` returns the dragger Controls in bar order (`:1677-1684`); deprecated `get_drag_area_control()` returns the first (`scene/gui/split_container.h:240`).
- C++ `show_grabber_icon(i)` forces the grabber of bar i to draw (−1 = none) (`:1700-1708`).

#### 3.8.8 Interaction and events
Mouse on a bar region (`SplitContainerDragger::gui_input`, `scene/gui/split_container.cpp:148-211`); everything is ignored when `collapsed`, `< 2` valid children or `!dragging_enabled` (`:154-156`):

| Input | Effect | Events |
|---|---|---|
| LMB press | `_update_dragger_positions(0)` (clamps and stores all offsets, so an out-of-range offset snaps to the visible position), `dragging = true`, remembers `start = offset[i]`, `drag_from` = press position on the axis in parent space; `accept_event` | `drag_started` (immediately, synchronous) |
| Mouse motion while dragging | `new = start + (pos - drag_from)` (horizontal RTL: `start - (x - drag_from)`), `set_split_offset(new, i)`, `_update_dragger_positions(i)` (clamped value stored back), `queue_sort()` | `dragged(offset)` with the **clamped** stored offset, on every motion event, even if unchanged; layout is applied later in the deferred sort |
| LMB release | `stop_dragging()`; `accept_event` | `drag_ended` |
| `ui_left`/`ui_up` (`ui_right` in RTL H), echo allowed | `offset -= int(0.1 * size on axis)`, `clamp_split_offset(i)`, accept | none |
| `ui_right`/`ui_down` (`ui_left` in RTL H) | `offset += 0.1 * size`, clamp | none |

- The drag keeps tracking outside the container (oracle `tests/scene/test_split_container.cpp:1497-1504`: motion to y=1000 puts the bar at `L - sep`, offset `L - sep`).
- `stop_dragging()` (`:308-323`) also fires on `NOTIFICATION_FOCUS_EXIT`, when the dragger becomes invisible in tree while dragging, on `set_dragging_enabled(false)`, and when a dragger is removed (`:376-384`, `:1586-1590`, `:1061`); it emits `drag_ended` once (guarded by `dragging`) and then stops every multi-dragger child.
- Programmatic changes (`set_split_offset(s)`, `clamp_split_offset`, keyboard and accessibility steps) emit **no** signal.
- Cursor: `CURSOR_HSPLIT` / `CURSOR_VSPLIT` while `!collapsed && dragging_enabled`, else the Control default (`:213-219`).
- Accessibility: role `SPLITTER`, numeric value = clamped offset, actions DECREMENT (+10%), INCREMENT (−10%) — note the inverted naming in the source — and SET_VALUE (set then clamp); name "Drag to resize" (`:221-249`, `:325-350`).
- Touch handle (`touch_dragger_enabled`): a centred `TextureRect` with the touch icon, modulate `touch_dragger_color`, `touch_dragger_pressed_color` on LMB press, back on release, `touch_dragger_hover_color` on motion when not dragging, normal on mouse exit; visible only when `dragging_enabled`; cursor H/VSPLIT (`:251-306`). The grabber icon is not drawn when the touch handle is on (`:389`).

#### 3.8.9 Drawing (`SplitContainerDragger` `NOTIFICATION_DRAW`, `scene/gui/split_container.cpp:386-399`)
1. `split_bar_background` stylebox in `split_bar_rect` (always).
2. Grabber icon centred in `split_bar_rect` when `!touch_dragger_enabled && dragger_visibility == VISIBLE && (dragging || mouse_inside || !autohide || forced)` and `cross_size - icon_cross - margin_begin - margin_end > 0` (`autohide` theme constant, default 1, means "only on hover/drag"; mouse enter/exit redraw only when autohide, `:360-374`).
3. Editor-only highlight of the whole region (yellow 0.3 if draggable, red 0.3 otherwise) when `drag_area_highlight_in_editor` and running in the editor.

#### 3.8.10 Nested intersections (`drag_nested_intersections`, `scene/gui/split_container.cpp:1328-1498`, `:1710-1724`)
When an ancestor SplitContainer and an orthogonal descendant SplitContainer both enable it, the descendant is draggable at the bar intersections: for each descendant bar the ancestor adds a square `SplitContainerMultiDragger` (`drag_thickness = max(sep, minimum_grab_thickness)`) as a child of each adjacent ancestor bar (adjacent = the descendant's start/end edge within `minimum_grab_thickness` of the direct child's edge, start/end swapped in horizontal RTL) (`:1349-1446`). Conditions to keep them: descendant dragging enabled, not collapsed, visible in tree, orthogonal, `>= 2` valid children (`:1352`). A multi-dragger's press starts the descendant's drag *without accepting the event*, so the ancestor bar receives the same press and both bars drag together (`:59-107`); cursor `CURSOR_DRAG`; hovering forces the descendant grabber visible (`:43-57`). The traversal stops at top-level controls and edited-scene boundaries (`:1466-1472`).

#### 3.8.11 Oracles — `tests/scene/test_split_container.cpp` (container 500x500, sep = 12 = `max(separation 12, grabber 8)`)
Helper `get_rects(sc, pos, sep)` builds `[(0,0,pos,H), (pos+sep,0,L-pos-sep,H)]`; RTL mirrors (`:51-106`).

| Group | Line | What / expected |
|---|---|---|
| One child | 132-144 | single child rect == container rect, also after `set_vertical(true)` |
| Preserve offset | 146-189 | offset 100 survives adding, hiding, showing, removing, re-adding children (≤2 children) |
| Dragger visibility | 192-260 | dragger hidden with 0/1 child, visible with 2; `DRAGGER_HIDDEN` -> bar at 0 gap 12; `HIDDEN_COLLAPSED` -> gap 0; collapsed hides the dragger |
| Collapsed | 262-362 | while collapsed: cursor ARROW, drag ignored, offset 0; children at default pos (0; `L-sep`=488 for first expanded; 244 both expanded) while the stored offset (10 / −10) is kept |
| Cursor shape | 364-399 | ARROW off the bar, HSPLIT on it at (1,1), VSPLIT after `set_vertical(true)` |
| Min size | 414-430 | children 100x200 each -> min (212, 200); vertical -> (100, 412) |
| Default position | 431-781 | defaults: none expanded 0; first expanded 488; second expanded 0; both 244; ratio 2:1 327; same vertical and RTL (mirrored rects). Min sizes: A min 400 -> bar 400 and `clamp_split_offset()` stores 400 (no expand) or `400-488` (first expanded); B min 400 -> bar 88; mins 200/288 -> bar 200 |
| Set split offset | 783-933 | ±10 moves the bar from the default; 1000 / −1000 are stored unchanged while the bar stops at 488 / 0; RTL offset 10 -> rects mirrored, −10 clamps to 0 |
| Keep offset on min-size change | 935-1004 | offsets 100/−100/20 kept when children's min sizes change but still fit |
| Keep offset on visibility / removal / flags / move | 1006-1259 | 2-child container: offsets unchanged by hide/show, remove/add, changing expand flags (bar = new default + offset), `move_child` |
| Resize | 1261-1462 | bar = default(L) + offset at 600/400/500 widths; at width 80 the bar clamps to `80-12`=68 (or 0 for first expanded) but the stored offset is unchanged and restores at 500 |
| Drag | 1464-1767 | press at (1,1)+bar: no `dragged`; motion to 10 -> bar 10, offset 10, `dragged(10)`; 400 -> 400; mouse at 1000 -> bar 488 and offset 488; back to 100; release -> no signal; motion after release does nothing. First expanded: press at 488 then button-less motion does not move (offset 0). Both expanded: offset = pos − 244 |
| More children: default | 1799-1887 | 3 children min 10: offsets `[0,0]`; none expanded -> bars `[10, 32]` and clamp stores `[10, 32]`; first expanded -> `[456, 478]`, clamp -> `[-32, -10]`; second -> `[10, 478]` (`[10, -10]`); third -> `[10, 32]`; first+second -> `[233, 478]` (`[0, -10]`); first+third -> `[233, 255]` (`[0,0]`); second+third -> `[10, 255]` (`[10, 0]`); all -> `[158, 329]` (+1 pixel error); ratios 1:2:3 -> `[79, 250]` |
| More children: set offsets | 1889-2042 | none expanded: `[50,0]` -> bars `[50,72]`; `[0,50]` -> `[10,50]`; `[-50,-50]` -> `[10,32]`; `[1000,0]` -> `[456,478]`; first bar has priority in conflicts; first expanded and all expanded variants (bars move independently until they collide; earlier bar wins) |
| More children: resize | 2044-2163 | bars follow defaults on resize, offsets kept |
| Visibility changes (3 children) | 2165-2248 | none expanded, offsets `[50,122]`: hide A -> `[60]`; show -> `[50,122]`; hide B or C -> `[50]`. All expanded `[50,60]`: hide/show recomputes; after show the offsets are `[49,59]` (one pixel lost to int rounding) |
| Move children | 2250-2272 | `[50,80]`, move A to 1 -> `[18, 80]` (`30 - sep`); move C to 0 -> `[408, 470]`; move back -> `[50, 80]` |
| Show child without room | 2274-2366 | showing a hidden child (size 100) shrinks the *largest* visible child first: `[360]` -> `[100,360]`; `[60]` -> `[100, 172]`; equal halves -> `[100, 300]` with B and C equal |

### 3.9 ScrollContainer

`ScrollContainer : Container` (`scene/gui/scroll_container.h:39`). Constructor (`scene/gui/scroll_container.cpp:973-1017`): `clip_contents = true`, `propagate_maximum_size = false`, `deadzone = ProjectSettings gui/common/default_scroll_deadzone` (default 0, `:951`). Theme (`scene/theme/default_theme.cpp:653-670`): `panel` = empty StyleBox; `focus` = flat box in the focus colour, expanded 4 px on every side, 2 px border, no centre; `scroll_hint_vertical/horizontal` icons, colours black; `scrollbar_h/v_separation` not set (0). It also reads `Tree`'s `scroll_border` (4) and `scroll_speed` (12) on theme change for drag-hover scrolling (`scene/gui/scroll_container.cpp:510-514`, `scene/theme/default_theme.cpp:952-953`).

**Coverage reference — Godot `ScrollContainer`** (declared `scene/gui/scroll_container.h:39` (`: Container`); binds `scene/gui/scroll_container.cpp:866`; reference `doc/classes/ScrollContainer.xml`). A container used to provide scrollbars to a child control when needed.

| Configurable aspect (Godot property) | Type | Default | Bound at `scroll_container.cpp` |
|---|---|---|---|
| `draw_focus_border` | bool | `false` | 911 |
| `follow_focus` | bool | `false` | 910 |
| `horizontal_scroll_mode` | ScrollContainer.ScrollMode | `1` | 918 |
| `scroll_deadzone` | int | `0` | 921 |
| `scroll_hint_mode` | ScrollContainer.ScrollHintMode | `0` | 924 |
| `scroll_horizontal` | int | `0` | 914 |
| `scroll_horizontal_by_default` | bool | `false` | 920 |
| `scroll_horizontal_custom_step` | float | `-1.0` | 916 |
| `scroll_vertical` | int | `0` | 915 |
| `scroll_vertical_custom_step` | float | `-1.0` | 917 |
| `tile_scroll_hint` | bool | `false` | 925 |
| `vertical_scroll_mode` | ScrollContainer.ScrollMode | `1` | 919 |

Overridden inherited defaults: `clip_contents` = `true`, `propagate_maximum_size` = `false`.

Events (Godot signals; see the prose for firing rules): `scroll_ended()` (scroll_container.cpp:908); `scroll_started()` (scroll_container.cpp:907).

Enumerated options:
- `ScrollMode`: `SCROLL_MODE_DISABLED`=0, `SCROLL_MODE_AUTO`=1, `SCROLL_MODE_SHOW_ALWAYS`=2, `SCROLL_MODE_SHOW_NEVER`=3, `SCROLL_MODE_RESERVE`=4, `SCROLL_MODE_MAXIMIZE_FIRST`=5
- `ScrollHintMode`: `SCROLL_HINT_MODE_DISABLED`=0, `SCROLL_HINT_MODE_ALL`=1, `SCROLL_HINT_MODE_TOP_AND_LEFT`=2, `SCROLL_HINT_MODE_BOTTOM_AND_RIGHT`=3

| Styleable part (theme item) | Kind | Default (`default_theme.cpp` line: value) | Bound at `scroll_container.cpp` |
|---|---|---|---|
| `scroll_hint_horizontal_color` | color | 670: `Color(0, 0, 0)` = `Color(0, 0, 0, 1)` | 949 |
| `scroll_hint_vertical_color` | color | 669: `Color(0, 0, 0)` = `Color(0, 0, 0, 1)` | 948 |
| `scrollbar_h_separation` | constant | not set in default theme; built-in fallback `0` | 939 |
| `scrollbar_v_separation` | constant | not set in default theme; built-in fallback `0` | 940 |
| `scroll_hint_horizontal` | icon | 668: `icons["scroll_hint_horizontal"]` | 946 |
| `scroll_hint_vertical` | icon | 667: `icons["scroll_hint_vertical"]` | 945 |
| `focus` | stylebox | 665: `focus_style` | 943 |
| `panel` | stylebox | 657: `empty` | 942 |

Operations (Godot methods, 3): `ensure_control_visible(control)`, `get_h_scroll_bar()`, `get_v_scroll_bar()`.

Incidental vs required: Godot implements the bars as real `HScrollBar`/`VScrollBar` children, the focus ring as a `PanelContainer` and the hints as two `TextureRect`s, all `INTERNAL_MODE_BACK` children (`:974-1011`); the scrollbars are reachable via `get_h_scroll_bar()`/`get_v_scroll_bar()` and the code tolerates them being re-parented away (`_is_h_scroll_visible` checks `get_parent() == this`, `:137-144`). The requirement: two scroll ranges (value/max/page/step, the ScrollBar behaviour from the Range section), drawn and hit-tested over the content, a focus ring drawn *above* the scrolled content (the reason for the panel, `:1002-1005`), and edge hints.

#### 3.9.1 Scrollbars and modes
- Internal bars: `_h_scroll`, `_v_scroll`, `focus_mode = NONE`, `use_parent_material`; their `value_changed` -> `_scroll_moved` -> `queue_sort()` (the content is moved in the next sort, not immediately) (`:988-1000`, `:715-717`).
- Mode semantics (`_update_scrollbars`, `:639-660`; `_reposition_children` `:394-406`): with `largest` = per-axis max of content children's `bound_min`, and the inner size = size minus panel margins:

| Mode | Bar visible | Space reserved for bar | User/programmatic scrolling |
|---|---|---|---|
| `DISABLED` (0) | never | no | wheel/drag ignored on that axis; content min size propagates (the container's min size grows to the content, `:64-68`, `:77-81`) |
| `AUTO` (1, default) | if `largest > inner` | when visible | yes |
| `SHOW_ALWAYS` (2) | always | yes | yes |
| `SHOW_NEVER` (3) | never | no | yes (wheel, drag, `ensure_control_visible`) |
| `RESERVE` (4) | if `largest > inner` | always | yes |
| `MAXIMIZE_FIRST` (5) | like AUTO | when visible | yes; min size on that axis = `min(largest, combined max)` so the container grows up to its max size before scrolling (`:69-75`, `:82-88`) |

- Ranges: `h.max = largest.x`, `h.page = inner.x - (v visible ? v.bound_min.x : 0)`; `v.max = largest.y`, `v.page = inner.y - (h visible ? h.bound_min.y : 0)` (`:651-655`). Bar rects are set *deferred* (`_update_scrollbar_position`, `:327-351`, guarded by `_updating_scrollbars`): H bar along the bottom inside the margins, leaving room for the V bar on the right (on the left in RTL, margins swapped); V bar on the right edge (left in RTL, via anchors).
- **Minimum size** (`_get_minimum_size`, `:43-94`): only axes in `DISABLED` or `MAXIMIZE_FIRST` contribute content size (+ the other bar's min width + separation when that bar would show); other axes contribute 0; plus panel/focus margins. Also caches `largest_child_min_size`, which `_update_scrollbars` relies on (computed in the min-size pass).
- Inner max size (for children): own max minus panel min size minus visible/reserved bars (`:104-119`), but `propagate_maximum_size` is off by default.

#### 3.9.2 Content placement (`_reposition_children`, `scene/gui/scroll_container.cpp:384-443`)
Area = size minus margins (`_get_margins`: panel margins, each raised to the focus style's margin when `draw_focus_border`, `:146-172`), minus `h.min.y + scrollbar_v_separation` if the H bar is visible or RESERVE, minus `v.min.x + scrollbar_h_separation` if the V bar is visible or RESERVE (in RTL the origin also moves right by that width). For every content child (all sortable children except the internal ones): `r = Rect2(-(h_scroll, v_scroll), combined_min)`; on an axis with `EXPAND`, `r.size = max(area, min)` capped by the child's max; `r.position += margin origin`, `floor()`; `fit_child_in_rect`. Not EXPAND -> the child keeps its min size (there is no FILL-to-area without EXPAND). Then the focus panel covers the whole container, `update_maximum_size()`, redraw. Several content children are all placed at the same scroll origin (a configuration warning is issued unless there is exactly one, `:833-852`).
Re-sort triggers: `SORT_CHILDREN`, `READY` (also connects `viewport.gui_focus_changed`), scroll value changes; `THEME_CHANGED` / `LAYOUT_DIRECTION_CHANGED` / `TRANSLATION_CHANGED` call `_reposition_children` (or only the bar positions before ready) deferred (`:502-526`).

#### 3.9.3 Methods
- `set_h_scroll(px)` / `set_v_scroll(px)`: `bar.set_value(px)` (clamped by the Range to `[0, max - page]`), then `_cancel_drag()` (ends any touch drag/inertia, may emit `scroll_ended`) (`:719-735`). Getters return `int(bar.value)`. Properties `scroll_horizontal`/`scroll_vertical`.
- Custom steps forward to the bars (`:737-751`); `set_horizontal/vertical_scroll_mode`: if changed, `update_minimum_size()` + `queue_sort()` (`:753-775`). `set_deadzone`, `set_follow_focus`, `set_scroll_horizontal_by_default`, C++ `set_scroll_on_drag_hover` just store. `set_scroll_hint_mode` -> `_update_scroll_hints()`; `set_tile_scroll_hint` switches hint textures between `STRETCH_TILE` and `STRETCH_SCALE` (`:797-819`). `set_draw_focus_border`: if changed and ready, `_reposition_children()` (margins change) (`:954-962`).
- `ensure_control_visible(c)` (`:365-382`): `c` must be a descendant (error otherwise). Takes `c`'s rect in this container's local space (rotation of the container removed); `side = v bar visible ? v.width : 0`, `bottom = h bar visible ? h.height : 0`; `dx = max(min(x - (rtl ? side : 0), 0), x + w - W + (rtl ? 0 : side))`, `dy = max(min(y, 0), y + h - H + bottom)`; then `set_h_scroll(h + dx)`, `set_v_scroll(v + dy)`. Minimal scroll to reveal; when the control is larger than the view and overflows on both sides, `max(...)` reveals its **end** (right/bottom) edge. Panel margins are not considered.
- `follow_focus`: on `viewport.gui_focus_changed(c)`, if `c` is a descendant, `ensure_control_visible(c)` (`:353-363`). Note `ensure_control_visible` uses the child's *current* position, so it is exact only after the content was sorted.

#### 3.9.4 Input (`gui_input`, `scene/gui/scroll_container.cpp:174-325`)
- **Wheel** (press events only): `swap = scroll_horizontal_by_default XOR shift`. `WHEEL_UP/DOWN` scroll H instead of V when (`h enabled && swap`) or the V bar is hidden while V mode is not `SHOW_NEVER`; else V. `WHEEL_LEFT/RIGHT` mirror that. Amount = `±page / 8 * factor` (`ScrollBar::PAGE_DIVISOR = 8`, `scene/gui/scroll_bar.h:116`) via `ScrollBar::scroll` (`scroll_to(value + delta)`, which emits the bar's `scrolling` signal when the value changes, `scene/gui/scroll_bar.cpp:554-564`). The event is accepted only if a value actually changed, so nested scroll containers pass the wheel up at their limits (`:231-234`).
- **Pan gesture**: `bar.scroll(page * delta / 8)` on each enabled axis; accepted if changed (`:311-324`).
- **Touch drag scrolling** (only when `DisplayServer::is_touchscreen_available()`; LMB events, which include emulated touch) (`:237-309`):

| Step | Behaviour |
|---|---|
| LMB press | cancel a running drag; `drag_from = (h, v)`, reset accumulators and speed, `drag_touching = true`, enable internal process (`:246-260`) |
| Motion while touching | `drag_accum -= relative`; once `|accum| > deadzone` on an enabled axis: first time -> `propagate_notification(NOTIFICATION_SCROLL_BEGIN)` **then** emit `scroll_started`, `accum = -motion` (restart from this motion); each time -> `scroll_to(drag_from + accum)` on enabled axes (`:276-302`). Event accepted if a value changed |
| Internal process while touching | every frame where `time_since_motion == 0` or `> 0.1 s`: `drag_speed = (accum - last_accum)/delta`; `time_since_motion += delta` (`:625-633`) |
| LMB release | `speed == 0` -> `_cancel_drag()`; else switch to inertia (`:262-270`) |
| Inertia (process) | `pos += speed*delta`, clamped to `[0, max - page]` (an axis that hits a bound stops); speed magnitude decays by `1000 px/s` per second; when both axes stopped -> `_cancel_drag()` (`:570-624`) |
| `_cancel_drag()` | stop processing, reset state; if past the deadzone: emit `scroll_ended` **then** `propagate_notification(NOTIFICATION_SCROLL_END)` (`:121-135`) |

  `NOTIFICATION_SCROLL_BEGIN` reaches every descendant; e.g. `BaseButton` drops a pending press on it (`scene/gui/base_button.cpp:180-186`), which is how touch-scrolling a list of buttons does not click them. Note the asymmetric order (notification before `scroll_started`, `scroll_ended` before notification). `scroll_started`/`scroll_ended` fire **only** for touch-drag scrolling, never for wheel, scrollbar dragging or programmatic changes; `set_h_scroll`/`set_v_scroll` during a drag end it with `scroll_ended`.
- **Drag-and-drop hover scrolling** (`scroll_on_drag_hover`, C++ only, used by editors): during a GUI drag, while the mouse is within `scroll_border` of an edge (rect grown by `scroll_border`), the view scrolls by `(distance into the border) * scroll_speed * delta` per frame (`:534-568`).
- No keyboard handling of its own; keyboard navigation moves focus and `follow_focus` scrolls. Accessibility: role `SCROLL_VIEW` (or `REGION`), actions scroll up/down/left/right (item unit = page/8, otherwise a full page) and set-offset (`:445-500`).

#### 3.9.5 Drawing
`NOTIFICATION_DRAW`: `panel` stylebox over the whole rect; `focus_border_is_drawn = draw_focus_border && (has_focus(true) || a descendant has focus)` toggles the focus panel's visibility (`:528-531`); focus changes anywhere in the viewport re-evaluate and redraw (`:357-362`). The focus panel is an internal child after the content, so the ring is drawn over the content.
**Scroll hints** (`_update_scroll_hints`, `:662-713`, run on every reposition and theme change): vertical hints are used when `v > 1` or `v < largest.y - inner.y - 1`; then the top hint (vertical texture, full width, texture height, at the top) shows when `v > 1` and mode is ALL or TOP_AND_LEFT, the bottom hint (same texture flipped vertically, at the bottom) when below max and mode ALL or BOTTOM_AND_RIGHT — but both only when there is **no** horizontal hint need. Otherwise horizontal hints (texture width, full height; right one flipped horizontally; in RTL the TOP_AND_LEFT/BOTTOM_AND_RIGHT meaning swaps sides). Consequence: when both axes are scrolled, no hint is shown at all. Hints ignore the mouse and are modulated with the hint colours.

#### 3.9.6 Oracles — `tests/scene/test_scroll_container.cpp`
- `:38-91` defaults: both modes AUTO, hint mode DISABLED, tile off, follow_focus off, horizontal-by-default off, focus border off, `clip_contents` on, scroll 0/0, both bars exist and are hidden for a 20x20 child in 100x100.
- `:93-218` modes with a 100x100 child: AUTO at 50x50 both bars visible, at 150x150 hidden; DISABLED: hidden at both sizes and `ensure_control_visible` on an out-of-view grandchild does not scroll; SHOW_ALWAYS: visible at both sizes; SHOW_NEVER: hidden, but `ensure_control_visible` still scrolls (> 0); RESERVE: visible at 50x50, hidden at 150x150.
- `:220-280` setters: scroll (25,35) round-trip with a 300x300 child in 100x100; custom steps 7/9; deadzone 13; flags round-trip.
- `:282-357` `ensure_control_visible` of a 20x20 target at (260,250) inside 300x300 content in 100x100: both scrolls > 0 and the target lies fully inside `[scroll, scroll + size - bar size]`; same via `follow_focus` + `grab_focus()`.
- `:359-473` configuration warnings: 1 with no content child, 0 with one, 1 with two.
- No tests for wheel, touch drag/inertia, `scroll_started`/`scroll_ended`, hints, focus border.

### 3.10 FoldableContainer and FoldableGroup

`FoldableContainer : Container` (`scene/gui/foldable_container.h:38`): a collapsible panel with a clickable title bar. `FoldableGroup : Resource` (`scene/gui/foldable_container.h:153`, `resource_local_to_scene = true` in its constructor, `scene/gui/foldable_container.cpp:689-691`) makes a set of containers behave like an accordion. Constructor `FoldableContainer(title = "")`: shapes the title, `focus_mode = FOCUS_ALL`, `mouse_filter = STOP` (`:627-632`). Default theme (`scene/theme/default_theme.cpp:1325-1357`): `title_panel` flat pressed-colour box with square bottom corners; `title_hover_panel` hover colour, square bottom; `title_collapsed_panel` / `title_collapsed_hover_panel` fully rounded pressed / hover boxes; `panel` normal colour, content margin `default_margin`, square top corners; `focus` 2 px outline; font null (theme default) at `default_font_size`; colours `font_color`, `hover_font_color`, `collapsed_font_color`, outline white; arrows `arrow_down` (expanded), `arrow_up` (expanded, bottom title), `arrow_right` (folded), `arrow_left` (folded, RTL); `outline_size` 0; `h_separation` `round(2*scale)`.

**Coverage reference — Godot `FoldableContainer`** (declared `scene/gui/foldable_container.h:38` (`: Container`); binds `scene/gui/foldable_container.cpp:565`; reference `doc/classes/FoldableContainer.xml`). A container that can be expanded/collapsed.

| Configurable aspect (Godot property) | Type | Default | Bound at `foldable_container.cpp` |
|---|---|---|---|
| `foldable_group` | FoldableGroup | — | 594 |
| `folded` | bool | `false` | 589 |
| `language` | String | `""` | 598 |
| `title` | String | `""` | 590 |
| `title_alignment` | HorizontalAlignment | `0` | 591 |
| `title_position` | FoldableContainer.TitlePosition | `0` | 592 |
| `title_text_direction` | Control.TextDirection | `0` | 597 |
| `title_text_overrun_behavior` | TextServer.OverrunBehavior | `0` | 593 |

Overridden inherited defaults: `focus_mode` = `2`, `mouse_filter` = `0`.

Events (Godot signals; see the prose for firing rules): `folding_changed(is_folded: bool)` (foldable_container.cpp:587).

Enumerated options:
- `TitlePosition`: `POSITION_TOP`=0, `POSITION_BOTTOM`=1

| Styleable part (theme item) | Kind | Default (`default_theme.cpp` line: value) | Bound at `foldable_container.cpp` |
|---|---|---|---|
| `collapsed_font_color` | color | 1348: `control_font_pressed_color` = `Color(1, 1, 1, 1)` | 616 |
| `font_color` | color | 1346: `control_font_color` = `Color(0.875, 0.875, 0.875, 1)` | 614 |
| `font_outline_color` | color | 1349: `Color(1, 1, 1)` = `Color(1, 1, 1, 1)` | 617 |
| `hover_font_color` | color | 1347: `control_font_hover_color` = `Color(0.95, 0.95, 0.95, 1)` | 615 |
| `h_separation` | constant | 1357: `Math::round(2 * scale)` = `2` | 624 |
| `outline_size` | constant | 1356: `0` = `0` | 612 |
| `font` | font | 1343: `Ref<Font>()` | 610 |
| `font_size` | font_size | 1344: `default_font_size` | 611 |
| `expanded_arrow` | icon | 1351: `icons["arrow_down"]` | 619 |
| `expanded_arrow_mirrored` | icon | 1352: `icons["arrow_up"]` | 620 |
| `folded_arrow` | icon | 1353: `icons["arrow_right"]` | 621 |
| `folded_arrow_mirrored` | icon | 1354: `icons["arrow_left"]` | 622 |
| `focus` | stylebox | 1341: `foldable_focus_style` | 607 |
| `panel` | stylebox | 1339: `foldable_container_panel` | 608 |
| `title_collapsed_hover_panel` | stylebox | 1334: `make_flat_stylebox(style_hover_color)` | 606 |
| `title_collapsed_panel` | stylebox | 1333: `make_flat_stylebox(style_pressed_color)` | 605 |
| `title_hover_panel` | stylebox | 1332: `foldable_container_hover` | 604 |
| `title_panel` | stylebox | 1328: `foldable_container_title` | 603 |

Operations (Godot methods, 4): `add_title_bar_control(control)`, `expand()`, `fold()`, `remove_title_bar_control(control)`.

**Coverage reference — Godot `FoldableGroup`** (declared `scene/gui/foldable_container.h:153` (`: Resource`); binds `scene/gui/foldable_container.cpp:678`; reference `doc/classes/FoldableGroup.xml`). A group of foldable containers that doesn't allow more than one container to be expanded at a time.

| Configurable aspect (Godot property) | Type | Default | Bound at `foldable_container.cpp` |
|---|---|---|---|
| `allow_folding_all` | bool | `false` | 684 |

Overridden inherited defaults: `resource_local_to_scene` = `true`.

Events (Godot signals; see the prose for firing rules): `expanded(container: FoldableContainer)` (foldable_container.cpp:686).

Operations (Godot methods, 2): `get_containers() const`, `get_expanded_container() const`.

Incidental vs required: title-bar controls are realised as `INTERNAL_MODE_FRONT` children of the container; folding is realised by toggling the *content children's* `visible` property. Both are observable in Godot (scripts see `visible` change), so luna must at least reproduce "content children are hidden while folded" as state, even if the mechanism differs.

#### 3.10.1 Title metrics (`_update_title_min_size`, `scene/gui/foldable_container.cpp:472-510`)
`ts` = `title_collapsed_panel` when folded else `title_panel` (the *hover* variants never affect metrics); `icon` per `_get_title_icon()` (`:459-466`: expanded -> `expanded_arrow` (top) / `expanded_arrow_mirrored` (bottom); folded -> `folded_arrow`, or `folded_arrow_mirrored` in RTL); `sep = max(h_separation, 0)` (`scene/gui/foldable_container.h:93`).
- `w = ts.min.w + icon.w`; with a title: `w += sep`, `h = ts.min.h + max(text.h, icon.h)`, and `w += text.w` only when `title_text_overrun_behavior == NO_TRIMMING`; without a title `h = ts.min.h + icon.h`.
- Visible title-bar controls: `w += sum(bound_min.w) + sep * count`; `h = max(h, ts.min.h + max control height)`.

#### 3.10.2 Minimum size and layout
- Min size (`:37-55`): folded -> the title size only; else `(max(content.w + panel.min.w, title.w), content.h + panel.min.h + title.h)` where content = per-axis max `bound_min` of `VISIBLE_IN_TREE` sortable children. Desired size analogous (`:57-75`). Inner max = own max minus panel min size (`:77-85`).
- Sort (`:360-418`): title controls are placed in a row at the title's vertical centre (`v = title.h/2 + (ts.top - ts.bottom)/2`; bottom title: `size.h - title.h/2 + (ts.bottom - ts.top)/2`), each at its `bound_min` size, starting at `size.w - ts.right - controls_width` (LTR) or `ts.left` iterating in reverse (RTL), spaced by `sep`; hidden controls are skipped. Content rect: `x = rtl ? panel.right : panel.left`, `w = size.w - panel.left - panel.right`, `y = panel.top (+ title.h if title at top)`, `h = size.h - panel.top - panel.bottom - title.h`. **Every** non-internal Control child (visibility ignored) gets `set_visible(!folded)`, and when expanded is fitted into that rect. Consequence: a content child hidden by user code becomes visible again on the next sort of an expanded container.
- Re-shaping and min-size update on `LAYOUT_DIRECTION_CHANGED`, `TRANSLATION_CHANGED`, `THEME_CHANGED` (`:427-433`). `set_title`, `set_language`, `set_title_text_overrun_behavior` reshape + `update_minimum_size()` + redraw; `set_title_text_direction` reshape + redraw (invalid index -> error); `set_title_alignment` (index 0..2 checked) reshapes only if the effective alignment changed; `set_title_position` (checked against `POSITION_MAX`) redraw + `queue_sort()` (`:144-226`).
- Shaping (`_shape`, `:512-531`): skipped if the font is null or size 0; one `TextLine`, direction from `title_text_direction` (INHERITED -> the control's layout direction), alignment LEFT/RIGHT swapped in RTL (`_get_actual_alignment`, `:533-542`), overrun behaviour, translated title (`atr`), `language` or the locale.

#### 3.10.3 Folding state and events
| Call / input | State change | Events |
|---|---|---|
| `set_folded(b)` / property `folded` | applies group rules (below); on change: `update_minimum_size()`, `queue_sort()`, redraw (`:97-113`) | **none** from the container; expanding a grouped container emits the group's `expanded(container)` *before* `folded` is updated (`:100-102`) |
| `fold()` / `expand()` | `set_folded(true/false)` | `folding_changed(is_folded)` **always**, with the resulting state, even when nothing changed or the group refused (`:87-95`) |
| LMB press inside the title rect | `set_folded(!folded)`; accept | `folding_changed(folded)` always (`:272-279`) |
| `ui_accept` (pressed, no echo, exact modifiers) while focused | toggle; accept | `folding_changed(folded)` always (`:265-270`) |
| mouse motion | hover flag = pointer in title rect; redraw on change (`:251-263`); `MOUSE_EXIT` clears it (`:420-425`) | — |

**Group rules** (`set_folded`, `scene/gui/foldable_container.cpp:97-113`; `set_foldable_group` `:119-138`; `FoldableGroup` `:640-687`):
- Expanding a grouped container folds every other container of the group first (`_update_group`, via `set_folded(true)` with `updating_group` set so the "keep one open" rule is bypassed; these fold silently — no `folding_changed`), then emits `expanded(this)`, then changes state.
- Folding the group's expanded container is refused (silent no-op) unless `allow_folding_all` (or while the group itself is updating).
- Joining a group (`set_foldable_group`): leaves the old group; if this container is folded and the group has no expanded container and `!allow_folding_all` -> it expands; if it is expanded and the group already has one -> it folds (`changing_group` suppresses group side-effects and `expanded`).
- `get_expanded_container()` returns the first non-folded member in set iteration order, or null. `get_containers()` returns all members. `set_allow_folding_all(false)` with nothing expanded expands the first member (`:650-657`). Members are removed on group change and in the destructor (`:634-638`).

#### 3.10.4 Hit-testing, tooltip, focus, drawing
- `has_point`: folded -> only the title rect (the area below/above passes through); else the whole rect (`:289-294`). Tooltip only over the title strip (`:282-287`).
- Focus: `FOCUS_ALL`, keyboard toggle with `ui_accept`; the focus box surrounds the whole control (expanded) or the title rect (folded).
- Draw order (`:298-358`): title stylebox (hover/collapsed variant) in the title rect; arrow icon at `ts.left` (RTL: `size.w - ts.right - icon.w`), vertically centred; title text after icon + `sep` (RTL: text starts after the title controls), available width `size.w - ts.min.w - icon.w - sep - controls_width(+sep)`, drawn only if `> 0`, outline first when `outline_size > 0` and outline alpha > 0; colour: hover > collapsed > normal; then (expanded only) `panel` in the content area; then `focus` if `has_focus(true)`.
- `title_position = BOTTOM`: title rect at the bottom; every stylebox is drawn vertically flipped (`_draw_flippable_stylebox`, `:554-563`) so the square-cornered edge faces the content.

#### 3.10.5 Oracles — `tests/scene/test_foldable_container.cpp`
- `:42-89` defaults: expanded, empty title, alignment LEFT, position TOP, text direction AUTO, overrun NO_TRIMMING, empty language, `FOCUS_ALL`, `MOUSE_FILTER_STOP`, no group.
- `:91-150` "Section" with a 120x80 child: child visible; `fold()` -> folded, child hidden, min height smaller; `expand()` -> child visible; `set_folded(true/false)` round-trip.
- `:152-195` title-bar control 30x20 with 40x40 content in 200x140: control re-parented to the container; switching to `POSITION_BOTTOM` moves the control down and the content up; `remove_title_bar_control` detaches it (parent null).
- `:197-268` group: A and B folded, then joined -> A auto-expands, B stays folded, `get_expanded_container() == A`; expanding B folds A; folding B is refused; with `allow_folding_all` folding B works and `get_expanded_container()` is null.
- Not covered: `folding_changed` emission (incl. the "always emits" quirk), `expanded` signal order, mouse/keyboard toggling, drawing.

### 3.11 SubViewportContainer

`SubViewportContainer : Container` (`scene/gui/subviewport_container.h:35`): displays the texture of its `SubViewport` children and forwards input into them. Defaults `stretch = false`, `stretch_shrink = 1`, `mouse_target = false` (`scene/gui/subviewport_container.h:38-40`); constructor enables unhandled-input processing and sets `focus_mode = FOCUS_CLICK` (`scene/gui/subviewport_container.cpp:308-311`). No theme items. It does not position children (SubViewports are not Controls); the only "layout" is the viewport size.

**Coverage reference — Godot `SubViewportContainer`** (declared `scene/gui/subviewport_container.h:35` (`: Container`); binds `scene/gui/subviewport_container.cpp:291`; reference `doc/classes/SubViewportContainer.xml`). A container used for displaying the contents of a .

| Configurable aspect (Godot property) | Type | Default | Bound at `subviewport_container.cpp` |
|---|---|---|---|
| `mouse_target` | bool | `false` | 303 |
| `stretch` | bool | `false` | 301 |
| `stretch_shrink` | int | `1` | 302 |

Overridden inherited defaults: `focus_mode` = `1`.

Operations (Godot methods, 1): `_propagate_input_event(event) virtual const`.

Incidental vs required: the requirement is "embed an independent render target + input root inside a UI rect, with optional scaling"; the specific node pairing (container + child SubViewport node, `push_input`) is Godot structure. Its coupling to `Viewport` (input routing, mouse-over, section root, drag-and-drop targets) is the hard part and belongs with the Viewport/Window section.

- **Size** (`:37-97`): min size = `(0,0)` when `stretch`, else per-axis max of child SubViewports' `size`. With `stretch`, on `RESIZED` and on `set_stretch`/`set_stretch_shrink`, each child SubViewport gets `set_size_force(get_size() / shrink)` (integer `Size2i` conversion truncates), and manual `SubViewport.size` changes are refused with a warning (`scene/main/viewport.cpp:5616-5632`). `set_stretch` (if changed): recalc, `update_minimum_size()`, `queue_sort()`, redraw. `set_stretch_shrink(n)`: `n < 1` -> error; recalc + redraw only. Allowed size flags: none (`:103-109`).
- **Update mode**: on `ENTER_TREE` and `VISIBILITY_CHANGED` every child SubViewport gets `UPDATE_ALWAYS` if the container is visible in tree, else `UPDATE_DISABLED`, and `handle_input_locally = false` (`:117-133`).
- **Drawing** (`:135-148`): for each child SubViewport, its texture drawn at `(0,0)` with size = container size (stretch) or the viewport's own size (no stretch; the texture is not clipped or scaled to the container). Child add/remove redraws (`:258-268`).
- **Input forwarding**: positional events (`InputEventMouse*`, `ScreenDrag`, `ScreenTouch`, `Gesture`) arrive through `gui_input` (already in container-local coordinates), are scaled by `1/shrink` when `stretch && shrink > 1`, and are `push_input` into every child SubViewport not `input_disabled` (`:203-248`). Non-positional events (keys, joypad, actions) are forwarded from `input()` while the container has focus (`FOCUS_ENTER` enables `input`, disables `unhandled_input`) or from `unhandled_input()` otherwise (`FOCUS_EXIT`), so a focused container sees keys *before* the GUI of its own viewport, an unfocused one only after nobody handled them (`:150-201`). Optional script hook `_propagate_input_event(event) -> bool` vetoes forwarding per event (`:194-198`, `:214-219`). Nothing is forwarded in the editor (`:185-187`, `:206-208`).
- **Mouse-over / `mouse_target`**: when the mouse hovers the container, the parent viewport computes the position in each child SubViewport (`global_transform_with_canvas⁻¹`, `/ shrink`) and updates their mouse-over state (`scene/main/viewport.cpp:3402-3422`). `mouse_target = false` (default): Controls inside the SubViewport are the targets for drag-and-drop drop detection and cursor shape; `true`: the container itself is (`scene/main/viewport.cpp:3424-3429`, `doc/classes/SubViewportContainer.xml:24-28`). A container with `mouse_filter = IGNORE` also disables passive physics-picking hover in its SubViewports (`scene/main/viewport.cpp:822-829`). The container's own `default_cursor_shape` has no effect (configuration warning, `:284-286`).
- Coordinate mapping for popups/screen transforms inside the SubViewport multiplies by `shrink` when stretched (`scene/main/viewport.cpp:5714-5742`).
- Configuration warnings: no SubViewport child; non-arrow default cursor (`:270-289`).
- **Oracles**: no `tests/scene/test_subviewport_container.cpp`. Two cases in `tests/scene/test_viewport.cpp`: `:1402` drag-and-drop from the root into a 100x100 SubViewport shown by a container at (200,50) and into an embedded Window (positions map 1:1, e.g. screen (215,65) hits the SubViewport's control at (10,10)); `:1521-1550` cursor shape over a Control inside the SubViewport (`CURSOR_FORBIDDEN`) wins over the container's own `CURSOR_ARROW`. No tests for `stretch`/`stretch_shrink` sizing, input scaling, focus-dependent key forwarding or `mouse_target`.

## 4. Display controls and buttons

### 4.1 Label

Role: `Label : Control` — non-interactive plain-text display with shaping, wrapping, trimming and partial reveal (`scene/gui/label.h:36`). Creates no child nodes; owns one TextServer shaped-text buffer per paragraph plus one shaped-line buffer per visual line (`scene/gui/label.h:53-61`). Constructor: connects `maximum_size_changed` to `_maximum_size_changed`, sets `mouse_filter = MOUSE_FILTER_IGNORE`, `size_flags_vertical = SIZE_SHRINK_CENTER` (`scene/gui/label.cpp:1526-1532`).

Events: none (Label emits no signals). Incidental vs required: the per-paragraph/per-line RID cache and its four dirty flags are a Godot caching strategy; the requirement is the observable output — line breaks, line count, visible lines, minimum/desired size, character bounds and the layered glyph drawing below. `visible_characters`/`visible_ratio` are the hook typewriter effects use, so their exact rounding (`int(total * ratio)`) is observable.

**Coverage reference — Godot `Label`** (declared `scene/gui/label.h:36` (`: Control`); binds `scene/gui/label.cpp:1429`; reference `doc/classes/Label.xml`). A control for displaying plain text.

| Configurable aspect (Godot property) | Type | Default | Bound at `label.cpp` |
|---|---|---|---|
| `autowrap_mode` | TextServer.AutowrapMode | `0` | 1485 |
| `autowrap_trim_flags` | TextServer.LineBreakFlag (flags) | `192` | 1486 |
| `clip_text` | bool | `false` | 1490 |
| `ellipsis_char` | String | `"…"` | 1492 |
| `horizontal_alignment` | HorizontalAlignment | `0` | 1483 |
| `justification_flags` | TextServer.JustificationFlag (flags) | `163` | 1487 |
| `label_settings` | LabelSettings | — | 1482 |
| `language` | String | `""` | 1506 |
| `lines_skipped` | int | `0` | 1497 |
| `max_lines_visible` | int | `-1` | 1498 |
| `paragraph_separator` | String | `"\\n"` | 1488 |
| `structured_text_bidi_override` | TextServer.StructuredTextParser | `0` | 1507 |
| `structured_text_bidi_override_options` | Array | `[]` | 1508 |
| `tab_stops` | PackedFloat32Array | `PackedFloat32Array()` | 1494 |
| `text` | String | `""` | 1481 |
| `text_direction` | Control.TextDirection | `0` | 1505 |
| `text_overrun_behavior` | TextServer.OverrunBehavior | `0` | 1491 |
| `uppercase` | bool | `false` | 1493 |
| `vertical_alignment` | VerticalAlignment | `0` | 1484 |
| `visible_characters` | int | `-1` | 1500 |
| `visible_characters_behavior` | TextServer.VisibleCharactersBehavior | `0` | 1501 |
| `visible_ratio` | float | `1.0` | 1502 |

Overridden inherited defaults: `mouse_filter` = `2`, `size_flags_vertical` = `4`.

| Styleable part (theme item) | Kind | Default (`default_theme.cpp` line: value) | Bound at `label.cpp` |
|---|---|---|---|
| `font_color` | color | 384: `Color(1, 1, 1)` = `Color(1, 1, 1, 1)` | 1517 |
| `font_outline_color` | color | 386: `Color(0, 0, 0)` = `Color(0, 0, 0, 1)` | 1521 |
| `font_shadow_color` | color | 385: `Color(0, 0, 0, 0)` = `Color(0, 0, 0, 0)` | 1518 |
| `line_spacing` | constant | 392: `Math::round(3 * scale)` = `3` | 1512 |
| `outline_size` | constant | 390: `0` = `0` | 1522 |
| `paragraph_spacing` | constant | not set in default theme; built-in fallback `0` | 1513 |
| `shadow_offset_x` | constant | 388: `Math::round(1 * scale)` = `1` | — |
| `shadow_offset_y` | constant | 389: `Math::round(1 * scale)` = `1` | — |
| `shadow_outline_size` | constant | 391: `Math::round(1 * scale)` = `1` | 1523 |
| `font` | font | 381: `Ref<Font>()` | 1515 |
| `font_size` | font_size | 382: `-1` | 1516 |
| `focus` | stylebox | 380: `focus` | 1511 |
| `normal` | stylebox | 379: `memnew(StyleBoxEmpty)` | 1510 |

Default-theme type variations based on this type: `HeaderSmall` (`default_theme.cpp:394`), `HeaderMedium` (`default_theme.cpp:397`), `HeaderLarge` (`default_theme.cpp:400`), `GraphNodeTitleLabel` (`default_theme.cpp:834`), `GraphFrameTitleLabel` (`default_theme.cpp:865`), `TooltipLabel` (`default_theme.cpp:1193`).

Operations (Godot methods, 5): `get_character_bounds(pos) const`, `get_line_count() const`, `get_line_height(line) const`, `get_total_character_count() const`, `get_visible_line_count() const`.

#### 4.1.1 Shaping model (paragraph + line buffers)

Three dirty levels (`scene/gui/label.h:54-64`): `text_dirty` (re-split into paragraphs), per-paragraph `dirty` (reshape the paragraph string), `font_dirty` (update fonts of every span, keep text), per-paragraph `lines_dirty` (re-break lines and redo justification/overrun). `_ensure_shaped()` runs `_shape()` if any flag is set (`scene/gui/label.cpp:440-451`); it is called lazily from `NOTIFICATION_DRAW`, `get_minimum_size`, `get_desired_size`, `get_line_count`, `get_character_bounds`, `get_configuration_warnings`.

`_shape()` (`scene/gui/label.cpp:144-364`):
1. Wrap width = `size.width - normal.get_minimum_size().width` (`:148`). If `autowrap_mode != OFF` and the combined maximum width is `> 0`, wrap width is `max_width - normal.min_size.width` (minimum 1) instead (`:149-158`).
2. On `text_dirty`: free all RIDs, take `xl_text` (translated), apply `TS->string_to_upper(xl_text, lang)` if `uppercase` (`:170`); if `visible_characters >= 0` and behaviour is `VC_CHARS_BEFORE_SHAPING`, truncate to `substr(0, visible_chars)` before splitting (`:171-173`). Split by `paragraph_separator.c_unescape()` (default `"\\n"` → newline) (`:174-175`). Each paragraph text gets a trailing U+200B (zero-width space) appended (`:180`); `para.start` = character offset of the paragraph in the full text, advancing by `str.length() + separator.length()` (`:181-182`).
3. Per paragraph, if `dirty`/`font_dirty`: direction = layout RTL/LTR when `text_direction == INHERITED`, else the enum cast directly (`:194-198`); font = `label_settings.font` if set, else theme `font`; size = `label_settings.font_size` whenever settings exist (even if settings font is null), else theme `font_size` (`:199-200`). Null font → error, abort (`:201`). Full reshape adds the string with font OpenType features and language (`:204`); font-only update calls `shaped_set_span_update_font` per span (`:206-209`). Structured-text BiDi override applied (`:211`); tab stops applied with `shaped_text_tab_align` when non-empty (`:212-214`).
4. If `lines_dirty`: break flags = `BREAK_MANDATORY` plus `WORD_BOUND|ADAPTIVE` (WORD_SMART), `WORD_BOUND` (WORD), `GRAPHEME_BOUND` (ARBITRARY), OR'd with `autowrap_trim_flags` (`:225-239`); `shaped_text_get_line_breaks(width)` → one `shaped_text_substr` per line, tab-aligned again (`:241-248`).
5. Empty `xl_text`: `minsize = (1, get_line_height())` and return early (`:255-258`).
6. Width part of `minsize`: AUTOWRAP_OFF → widest line (`:268-273`); wrapping with max width → widest unwrapped paragraph, finally clamped to `maximum_width` (`:274-276`, `:355-357`). When wrapping without max width the previous `minsize.width` is kept (not reset) (`:264-266`).
7. Justification / overrun per line, applied only when `lines_dirty` (`:278-352`):
   - Overrun flags from `TextServer::get_overrun_flags_from_behavior` (`servers/text/text_server.cpp:2412-2446`): TRIM_CHAR → TRIM; TRIM_WORD → TRIM|WORD_ONLY; TRIM_ELLIPSIS → TRIM|ADD_ELLIPSIS; TRIM_WORD_ELLIPSIS → +WORD_ONLY; *_FORCE variants add SHORT_STRING_ELLIPSIS.
   - `tab_stops` non-empty adds `JUSTIFICATION_AFTER_LAST_TAB` (`scene/gui/label.cpp:284-286`).
   - Lines justified = all lines, except: if `SKIP_LAST_LINE` the last line is skipped; if `SKIP_LAST_LINE_WITH_VISIBLE_CHARS` the last line containing visible chars and everything after it is skipped; a single-line paragraph with `DO_NOT_SKIP_SINGLE_LINE` is always justified (`:292-307`, `:322-337`).
   - Wrapping on: if some lines are hidden (`0 < visible_line_count < total_line_count`) `OVERRUN_ENFORCE_ELLIPSIS` is set (`:288-290`); with FILL alignment justified lines get `shaped_text_fit_to_width(width)`, and the last visible line gets custom ellipsis + `overrun_trim_to_width` (`:291-315`); otherwise only the last visible line is trimmed when lines are hidden (`:316-319`).
   - Wrapping off: every line gets ellipsis char + `overrun_trim_to_width`; FILL lines do fit → trim with `OVERRUN_JUSTIFICATION_AWARE` → fit again with `JUSTIFICATION_CONSTRAIN_ELLIPSIS` (`:338-349`).
   - Ellipsis char = first char of `ellipsis_char`, or U+2026 if empty (`:312`).
8. `_update_visible()` recomputes `minsize.height` (`:359`); `update_minimum_size()` is requested unless wrapping+clip+overrun are all active (`:361-363`).

Line height rule (used everywhere): a line's height is `ascent + descent`, but if that is smaller than `font.get_height(font_size)` the difference is split half to ascent and the rest to descent (`scene/gui/label.cpp:393-399`, `:502-507`, `:823-829`).

`_update_visible()` (`scene/gui/label.cpp:366-410`): `lines_visible = min(total_line_count, max_lines_visible if >= 0)`; sums line heights + `line_spacing` for lines in `[lines_skipped, lines_skipped + lines_visible)`, adds `paragraph_spacing` after each touched paragraph, then subtracts one `line_spacing + paragraph_spacing` if the sum is positive. This is `minsize.height`. `line_spacing`/`paragraph_spacing` come from LabelSettings when set, else theme constants (`:367-368`).

#### 4.1.2 Property change effects

| Setter | Effect | Cite |
|---|---|---|
| `text` | no-op if equal; `xl_text = atr(text)`; `text_dirty`; if `visible_ratio < 1` recompute `visible_chars = total_chars * ratio`; redraw, `update_minimum_size`, `update_desired_size`, config warnings | `label.cpp:1131-1146` |
| `autowrap_mode`, `autowrap_trim_flags` | all `lines_dirty`; redraw; warnings; `update_minimum_size` only if `clip` or overrun != NO_TRIMMING; `update_desired_size`. Trim flags masked with `BREAK_TRIM_MASK` | `label.cpp:41-79` |
| `justification_flags` | `lines_dirty`, redraw | `label.cpp:85-95` |
| `uppercase`, `paragraph_separator` | `text_dirty`, redraw | `label.cpp:101-111`, `:1245-1252` |
| `horizontal_alignment` | `ERR_FAIL_INDEX(.., 4)`; `lines_dirty` only when switching to/from FILL; redraw | `label.cpp:1096-1110` |
| `vertical_alignment` | `ERR_FAIL_INDEX(.., 4)`; redraw only | `label.cpp:1116-1125` |
| `text_direction` | `ERR_FAIL_COND(<-1 or >3)`; all paragraphs `dirty` | `label.cpp:1186-1195` |
| `language`, `structured_text_bidi_override[_options]`, `tab_stops` | all paragraphs `dirty`, redraw | `label.cpp:1197-1239`, `:1273-1281` |
| `clip_text` | redraw, min size, desired size | `label.cpp:1258-1267` |
| `text_overrun_behavior` | `lines_dirty`, redraw, min size if clip/overrun, desired size | `label.cpp:1287-1301` |
| `ellipsis_char` | longer than 1 char → warning, truncated to first char; then like overrun | `label.cpp:1307-1325` |
| `label_settings` | disconnect old / connect new `changed` → `_invalidate` (sets `font_dirty`, redraw, warnings) | `label.cpp:1148-1152`, `:1168-1180` |
| `lines_skipped` | `ERR_FAIL_COND(< 0)`; `_update_visible()`, redraw (no `update_minimum_size` call) | `label.cpp:1395-1405` |
| `max_lines_visible` | `_update_visible()`, redraw (no `update_minimum_size` call) | `label.cpp:1411-1419` |
| theme changed | `font_dirty`, redraw, desired size, warnings | `label.cpp:912-917` |
| resized | all `lines_dirty` | `label.cpp:919-923` |
| `maximum_size_changed` signal | ignored if wrap OFF and overrun NO_TRIMMING; else `lines_dirty`, redraw, min/desired size, warnings | `label.cpp:1154-1166` |
| translation changed | `xl_text = atr(text)`; ratio→chars if ratio < 1; `text_dirty` always (language can change glyph forms) | `label.cpp:730-743` |

#### 4.1.3 visible_characters / visible_ratio

- `set_visible_characters(n)`: `visible_ratio = 1.0` if `n == -1` or total is 0, else `n / total`; `text_dirty` only for `VC_CHARS_BEFORE_SHAPING` (`scene/gui/label.cpp:1335-1349`). No clamping of `n`.
- `set_visible_ratio(r)`: `r >= 1` → chars `-1`, ratio `1`; `r < 0` → chars `0`, ratio `0`; else `chars = int(total * r)` (`scene/gui/label.cpp:1355-1374`).
- `get_total_character_count()` = `xl_text.length()` (translated, before uppercase) (`scene/gui/label.cpp:1425-1427`).
- Changing `visible_characters_behavior` to/from BEFORE_SHAPING sets `text_dirty` (`scene/gui/label.cpp:1384-1393`).
- Behaviours at draw time (`scene/gui/label.cpp:795-797`): BEFORE_SHAPING = text truncated before shaping (layout changes); AFTER_SHAPING (`trim_chars`) = skip glyphs whose `end + para.start > visible_chars`; GLYPHS_LTR = draw only the first `visible_glyphs = int(total_glyphs * visible_ratio)` glyphs in visual order; GLYPHS_RTL = draw only the last `visible_glyphs`; GLYPHS_AUTO = LTR or RTL per `is_layout_rtl()` (`:804`). Glyph counting includes ellipsis glyphs (`:606`) and runs across lines in draw order (`:803`, `:903`).
- The glyph-skip test is identical for ellipsis and main glyphs (`scene/gui/label.h:205`, `:227`, `:238`).

#### 4.1.4 Layout data, alignment and visible lines

`get_layout_data(r_offset, r_last_line, r_line_spacing)` (`scene/gui/label.cpp:538-641`):
- Lines fitting the height: starting at `lines_skipped`, accumulate `line_h + line_spacing`; stop when the sum exceeds `ceil(size.height - normal.min_size.height + line_spacing)`; `paragraph_spacing` added after each paragraph (`:553-576`). Clamp to `max_lines_visible` if `>= 0` (`:578-580`). `r_last_line = min(total, visible + skipped)` (`:582`).
- Real height of the visible block + `normal` top/bottom margins (`:584-612`). Vertical alignment (only if `lines_visible > 0`): TOP → 0; CENTER → `(size.y - (total_h - line_spacing - paragraph_spacing)) / 2`; BOTTOM → `size.y - (...)`; FILL → extra `vsep = (size.y - (...)) / (lines_visible - 1)` added to each line gap (0 for one line) (`:613-636`). `r_offset.y = normal.offset.y + vbegin` (`:637`).
- `get_visible_line_count()` repeats the fit loop independently of `r_last_line` (`scene/gui/label.cpp:1054-1094`).

Horizontal per-line offset `_get_line_rect` (`scene/gui/label.cpp:488-536`): `rtl` = paragraph inferred direction; `rtl_layout = is_layout_rtl()`.

| alignment | LTR layout | RTL layout |
|---|---|---|
| LEFT | `normal.offset.x` | `int(size.w - normal.margin_right - line_w)` |
| CENTER | `int(size.w - line_w) / 2` (no margins) | same |
| RIGHT | `int(size.w - normal.margin_right - line_w)` | `normal.offset.x` |
| FILL | `normal.offset.x`; but if the paragraph is RTL and wrapping is on, right-aligned like RIGHT | same |

#### 4.1.5 Minimum and desired size

`get_minimum_size()` (`scene/gui/label.cpp:991-1016`): start from `minsize`; height at least `font.get_height(font_size)`.
- Wrapping on: if `!clip && overrun != NO_TRIMMING && max_lines_visible > 0` → `height = min(height, (font_h + line_spacing) * max_lines_visible)`; else if `clip || overrun != NO_TRIMMING` → `height = 1`. Width is always `1`. Return `(1, height) + normal.min_size` (`:1002-1009`).
- Wrapping off: width `= 1` if `clip` or overrun != NO_TRIMMING, else the widest line; return `minsize + normal.min_size` (`:1010-1015`).

`get_desired_size()` (`scene/gui/label.cpp:1018-1030`): `Size2()` when combined maximum width `< 0` (no max); else `minsize + normal.min_size` with width clamped to `int(max.width)`. Control grows to the desired size bounded by min and max (`scene/gui/control.cpp:2023-2060`) — so a wrapping/clipping Label with a custom maximum width grows up to that width.

`get_line_height(line)` (`scene/gui/label.cpp:117-142`): valid index → that line's adjusted height; `-1`/out of range with lines → `max(font_h, max line size.y)`; no lines → `font_h`. `get_line_count()` returns `1` when not inside the tree (`:1045-1052`).

`get_character_bounds(pos)` (`scene/gui/label.cpp:927-989`): position in full-text char index (paragraph offsets added); only for visible lines; rect `x = line offset + sum of advances before`, width = sum of advances of the grapheme cluster (`count` glyphs), height = line height; `Rect2()` if not found.

#### 4.1.6 Drawing (`NOTIFICATION_DRAW`, `scene/gui/label.cpp:749-910`)

1. `clip_text` → `canvas_item_set_clip(true)` (`:750-752`).
2. Externally invalidated shaped buffers (`shaped_text_is_ready == false`, e.g. font reload) mark paragraphs dirty (`:755-766`).
3. Background: `focus` stylebox if `has_focus(true)` else `normal`, over the full rect (`:789-793`) — note the focus box replaces, not overlays, `normal`.
4. Per visible line, baseline at `ofs.y += ascent` (`:840`); layer order, each a full pass over the line's glyphs, never merged to avoid overlaps (`:842-901`):
   1. shadow outline (`font_shadow_color.a != 0 && shadow_outline_size > 0`; drawn with `font_draw_glyph_outline` at `shadow_ofs`) (`:846-848`)
   2. shadow fill (`font_shadow_color.a > 0`) (`:851-853`)
   3. stacked shadows, from last index to first; each optional outline then fill at its own offset (`:856-867`)
   4. stacked outlines, from last to first, with cumulative size: the outermost draws at `outline_size + sum(sizes>0)`, decreasing by each entry's size (`:870-891`)
   5. main outline (`outline_size > 0 && outline_color.a != 0`) (`:894-896`)
   6. glyph fill; glyphs without font RID that are not virtual/embedded draw a hex-code box (`:412-418`, `:899-901`).
5. Ellipsis glyphs are drawn before the main run for RTL lines, after it for LTR; main glyphs past `trim_pos` are skipped (`scene/gui/label.h:202-246`).
6. Sources: with LabelSettings all colours/sizes come from it (incl. `shadow_size` as shadow outline size), otherwise theme `font_color`, `font_shadow_color`, `shadow_offset_x/y`, `font_outline_color`, `outline_size`, `shadow_outline_size` (`scene/gui/label.cpp:778-786`, `:1517-1523`).

Configuration warnings (`scene/gui/label.cpp:643-717`): wrapping with no positive custom min or max width; missing glyphs; MSDF pixel range too small for `max(outline + stacked outlines, stacked shadow outline)`.

Focus: Label keeps Control's default focus mode (none); it only draws `focus` when it has focus (`scene/gui/label.cpp:789`). Accessibility role `ROLE_STATIC_TEXT`, value `xl_text` (`:721-728`). Deprecated `align`/`valign` property names map to the new setters (`:1033-1042`).

#### 4.1.7 LabelSettings (resource)

`LabelSettings : Resource` (`scene/resources/label_settings.h:39`). Every setter is a no-op if unchanged and otherwise calls `emit_changed()`; Label reacts via `_invalidate` (font_dirty + redraw) (`scene/resources/label_settings.cpp:134-248`). Setting `font` also forwards the font's own `changed` (`:156-167`, `:36-38`).

| Property | Type | Default | Cite |
|---|---|---|---|
| `line_spacing` | float | `3` | `label_settings.h:54`, bound `label_settings.cpp:95` |
| `paragraph_spacing` | float | `0` | `label_settings.h:55`, `label_settings.cpp:96` |
| `font` | Font | null (falls back to theme font) | `label_settings.h:57`, `label_settings.cpp:99` |
| `font_size` | int | `16` (`Font::DEFAULT_FONT_SIZE`, `scene/resources/font.h:120`); always used when settings exist | `label_settings.h:58`, `label_settings.cpp:100` |
| `font_color` | Color | `Color(1,1,1)` | `label_settings.h:59`, `label_settings.cpp:101` |
| `outline_size` | int | `0` | `label_settings.h:61`, `label_settings.cpp:104` |
| `outline_color` | Color | `Color(1,1,1)` | `label_settings.h:62`, `label_settings.cpp:105` |
| `shadow_size` | int | `1` (shadow outline size) | `label_settings.h:64`, `label_settings.cpp:108` |
| `shadow_color` | Color | `Color(0,0,0,0)` | `label_settings.h:65`, `label_settings.cpp:109` |
| `shadow_offset` | Vector2 | `(1,1)` | `label_settings.h:66`, `label_settings.cpp:110` |
| `stacked_outline_count` | int (array) | `0`; elements `stacked_outline_<i>/size` (int, default 0), `/color` (Color, default `Color()` = opaque black) | `label_settings.h:43-46`, `label_settings.cpp:113`, `:116-122` |
| `stacked_shadow_count` | int (array) | `0`; elements `stacked_shadow_<i>/offset` (default `(1,1)`), `/color` (default `Color()`), `/outline_size` (default 0) | `label_settings.h:47-51`, `label_settings.cpp:114`, `:124-131` |

Array methods (both families identical): `set_*_count(n)` (`ERR_FAIL_COND(n < 0)`, resize) (`label_settings.cpp:258-265`); `add_*(index = -1)` (`-1` → append; `ERR_FAIL_INDEX(index, size+1)`; inserts a default entry) (`:267-275`); `move_*(from, to_position)` inserts a copy at `to_position` then removes the original (adjusted by one if moving up) (`:277-284`); `remove_*(index)` (`:286-291`); indexed getters return `0`/`Color()`/`Vector2()` on bad index (`:301-317`, `:370-398`). Structural changes also call `notify_property_list_changed()`.

#### 4.1.8 Oracles

`tests/scene/test_label.cpp` (compiled only with a text server module, `:37`):
- `:45-134` "Custom minimum size": custom min width 50 and a long text. AUTOWRAP_OFF → `size.width > 50` (text width wins). Each of ARBITRARY/WORD/WORD_SMART, `clip_text` (wrap off), and every overrun behaviour (TRIM_CHAR … TRIM_WORD_ELLIPSIS_FORCE) → `size.width == 50` (min width collapses to 1, no max width so no desired growth).
- `:136-259` "Sizing": custom max `(50, -1)`, min `(25, 0)`. For AUTOWRAP_OFF, every wrap mode, clip, and every overrun behaviour: `25 < size.width <= 50` (desired size grows to the max width; set_size clamps to max, `scene/gui/control.cpp:1537-1543`).
No tests for LabelSettings, visible_characters, alignment, or drawing; port these by golden checks on line counts / `get_character_bounds`.

### 4.2 Panel

Role: `Panel : Control` — draws the `panel` stylebox over its full rect, nothing else (`scene/gui/panel.cpp:45-48`). Constructor sets `mouse_filter = MOUSE_FILTER_STOP` ("has visible stylebox") (`scene/gui/panel.cpp:56-59`). No `get_minimum_size` override (contrast PanelContainer, which adds stylebox padding to children). No events, no focus handling. Accessibility role `ROLE_PANEL` (`scene/gui/panel.cpp:42`). Default theme `panel` = flat stylebox in `style_normal_color` with zero content margins (`scene/theme/default_theme.cpp:134`).

**Coverage reference — Godot `Panel`** (declared `scene/gui/panel.h:35` (`: Control`); binds `scene/gui/panel.cpp:52`; reference `doc/classes/Panel.xml`). A GUI control that displays a .

| Styleable part (theme item) | Kind | Default (`default_theme.cpp` line: value) | Bound at `panel.cpp` |
|---|---|---|---|
| `panel` | stylebox | 134: `make_flat_stylebox(style_normal_color, 0, 0, 0, 0)` | 53 |

Oracles: none (`tests/scene/test_panel_container.cpp` covers PanelContainer only).

### 4.3 ColorRect

Role: `ColorRect : Control` — one filled `draw_rect(Rect2(0, size), color)` (`scene/gui/color_rect.cpp:58-60`). `set_color` is a no-op if equal, else redraw + accessibility update (`scene/gui/color_rect.cpp:36-43`). Default `Color(1,1,1)` (`scene/gui/color_rect.h:38`). No constructor override → Control defaults (mouse filter STOP, focus none). Minimum size 0. Accessibility exposes the colour value (`scene/gui/color_rect.cpp:55`). No events.

**Coverage reference — Godot `ColorRect`** (declared `scene/gui/color_rect.h:35` (`: Control`); binds `scene/gui/color_rect.cpp:64`; reference `doc/classes/ColorRect.xml`). A control that displays a solid color rectangle.

| Configurable aspect (Godot property) | Type | Default | Bound at `color_rect.cpp` |
|---|---|---|---|
| `color` | Color | `Color(1, 1, 1, 1)` | 68 |

Oracles: none.

### 4.4 TextureRect

Role: `TextureRect : Control` — draws one `Texture2D` with an expand rule (minimum size) and a stretch rule (drawing). Constructor: `mouse_filter = MOUSE_FILTER_PASS` (`scene/gui/texture_rect.cpp:299-301`). No events.

**Coverage reference — Godot `TextureRect`** (declared `scene/gui/texture_rect.h:35` (`: Control`); binds `scene/gui/texture_rect.cpp:173`; reference `doc/classes/TextureRect.xml`). A control that displays a texture.

| Configurable aspect (Godot property) | Type | Default | Bound at `texture_rect.cpp` |
|---|---|---|---|
| `expand_mode` | TextureRect.ExpandMode | `0` | 186 |
| `flip_h` | bool | `false` | 188 |
| `flip_v` | bool | `false` | 189 |
| `stretch_mode` | TextureRect.StretchMode | `0` | 187 |
| `texture` | Texture2D | — | 185 |

Overridden inherited defaults: `mouse_filter` = `1`.

Enumerated options:
- `ExpandMode`: `EXPAND_KEEP_SIZE`=0, `EXPAND_IGNORE_SIZE`=1, `EXPAND_FIT_WIDTH`=2, `EXPAND_FIT_WIDTH_PROPORTIONAL`=3, `EXPAND_FIT_HEIGHT`=4, `EXPAND_FIT_HEIGHT_PROPORTIONAL`=5
- `StretchMode`: `STRETCH_SCALE`=0, `STRETCH_TILE`=1, `STRETCH_KEEP`=2, `STRETCH_KEEP_CENTERED`=3, `STRETCH_KEEP_ASPECT`=4, `STRETCH_KEEP_ASPECT_CENTERED`=5, `STRETCH_KEEP_ASPECT_COVERED`=6

Minimum size (`scene/gui/texture_rect.cpp:128-154`); `(0,0)` without a texture:

| expand_mode | minimum size |
|---|---|
| KEEP_SIZE | `texture.get_size()` |
| IGNORE_SIZE | `(0, 0)` |
| FIT_WIDTH | `(size.y, 0)` (square: width follows the current height) |
| FIT_WIDTH_PROPORTIONAL | `(size.y * tex_w / tex_h, 0)` |
| FIT_HEIGHT | `(0, size.x)` |
| FIT_HEIGHT_PROPORTIONAL | `(0, size.x * tex_h / tex_w)` |

The FIT_* modes depend on the current size, so `NOTIFICATION_RESIZED` calls `update_minimum_size()` (`scene/gui/texture_rect.cpp:122-124`) — a size → min-size feedback that the layout pass must tolerate (it converges because only the cross axis is constrained).

Drawing (`scene/gui/texture_rect.cpp:38-121`), nothing if the texture is null:

| stretch_mode | dest rect | notes |
|---|---|---|
| SCALE | `(0,0,size)` | |
| TILE | `(0,0,size)`, tiled | AtlasTexture tiling goes through a nine-patch with zero margins and TILE axes (`:105-116`); config warning if an atlas in the chain has a non-zero margin (`:156-171`) |
| KEEP | `(0,0,tex_size)` | |
| KEEP_CENTERED | `((size - tex)/2, tex_size)` | |
| KEEP_ASPECT | fit inside: `w = int(tex_w * size.h / tex_h)`, `h = size.h`; if `w > size.w`: `w = size.w`, `h = int(tex_h * w / tex_w)`; at origin | integer truncation (`:65-83`) |
| KEEP_ASPECT_CENTERED | same, offset `(size - (w,h)) / 2` | |
| KEEP_ASPECT_COVERED | dest = full rect; source region `pos = abs((tex*scale - size)/scale)/2`, `size = size/scale`, `scale = max(size.w/tex.w, size.h/tex.h)` | `draw_texture_rect_region` (`:84-94`, `:100-101`) |

Flip: `flip_h`/`flip_v` negate the dest size (`scene/gui/texture_rect.cpp:97-98`); the renderer turns a negative size into a flip flag and keeps the rect position (`servers/rendering/renderer_canvas_cull.cpp:1585-1592`) — the image mirrors in place. Setters: `texture` (re)connects the texture's `changed` → redraw + min size + warnings (`scene/gui/texture_rect.cpp:217-239`); `expand_mode` → redraw + min size (`:245-253`); `stretch_mode` → redraw + warnings (`:259-267`); flips → redraw (`:273-293`). Deprecated `expand`/`ignore_texture_size = true` map to `EXPAND_IGNORE_SIZE` (`:208-214`).

Oracles `tests/scene/test_texture_rect.cpp`:
- `:44-59` defaults: null texture, KEEP_SIZE, SCALE, no flips, `mouse_filter == PASS`, min size `(0,0)`.
- `:61-74` set/get texture; `:76-98` expand-mode round trip; `:100-125` stretch-mode round trip; `:127-155` flips independent.
- `:157-191` min size with a 64x32 texture: KEEP_SIZE → `(64,32)`; IGNORE_SIZE → `(0,0)`; clearing the texture → `(0,0)`.
- `:193-220` warnings: none by default; none for TILE + plain texture; exactly 1 for TILE + AtlasTexture with margin `(1,0,0,0)`.

### 4.5 NinePatchRect

Role: `NinePatchRect : Control` — draws a texture region as a 9-slice (`scene/gui/nine_patch_rect.cpp:37-53`). Constructor `mouse_filter = MOUSE_FILTER_IGNORE` (`scene/gui/nine_patch_rect.cpp:192-194`).

**Coverage reference — Godot `NinePatchRect`** (declared `scene/gui/nine_patch_rect.h:35` (`: Control`); binds `scene/gui/nine_patch_rect.cpp:59`; reference `doc/classes/NinePatchRect.xml`). A control that displays a texture by keeping its corners intact, but tiling its edges and center.

| Configurable aspect (Godot property) | Type | Default | Bound at `nine_patch_rect.cpp` |
|---|---|---|---|
| `axis_stretch_horizontal` | NinePatchRect.AxisStretchMode | `0` | 85 |
| `axis_stretch_vertical` | NinePatchRect.AxisStretchMode | `0` | 86 |
| `draw_center` | bool | `true` | 76 |
| `patch_margin_bottom` | int | `0` | 83 |
| `patch_margin_left` | int | `0` | 80 |
| `patch_margin_right` | int | `0` | 82 |
| `patch_margin_top` | int | `0` | 81 |
| `region_rect` | Rect2 | `Rect2(0, 0, 0, 0)` | 77 |
| `texture` | Texture2D | — | 75 |

Overridden inherited defaults: `mouse_filter` = `2`.

Events (Godot signals; see the prose for firing rules): `texture_changed()` (nine_patch_rect.cpp:73).

Enumerated options:
- `AxisStretchMode`: `AXIS_STRETCH_MODE_STRETCH`=0, `AXIS_STRETCH_MODE_TILE`=1, `AXIS_STRETCH_MODE_TILE_FIT`=2

Operations (Godot methods, 2): `get_patch_margin(margin) const`, `set_patch_margin(margin, value)`.

- Minimum size = `(left + right, top + bottom)` patch margins (`scene/gui/nine_patch_rect.cpp:55-57`), independent of the texture.
- `set_patch_margin(side, value)`: `ERR_FAIL_INDEX(side, 4)`; value not clamped (inspector hint 0..16384 only, `:80-83`); redraw + min size (`:122-132`). `get_patch_margin` returns `0` on a bad index (`:134-137`).
- `region_rect`: zero rect means "whole texture" — the renderer substitutes the full UV rect when the source is empty (`drivers/gles3/rasterizer_canvas_gles3.cpp:1047-1054`). Setter calls `item_rect_changed()` (redraw) (`scene/gui/nine_patch_rect.cpp:139-147`). AtlasTexture regions resolve through `Texture2D::get_rect_region` (`scene/gui/nine_patch_rect.cpp:47`; identity in the base class, `scene/resources/texture.cpp:110-114`).
- Draw: one `canvas_item_add_nine_patch(rect=(0,size), src=region, margins, axis_h, axis_v, draw_center)` (`scene/gui/nine_patch_rect.cpp:50`). Per-pixel axis mapping (`servers/rendering/renderer_rd/shaders/canvas.glsl:435-470`): inside a margin → 1:1 texels from that edge; middle STRETCH → linear map of the source middle span; TILE → repeat of the source middle span at 1:1; TILE_FIT → repeat count `max(1, round(dst_mid / src_mid))`, each copy scaled to fit exactly. `draw_center = false` makes a pixel transparent only where both axes are in the middle span (edges still drawn) (`canvas.glsl:443`, `:584-592`).
- Event `texture_changed()`: emitted synchronously from `set_texture` when the reference changes, including to null; NOT emitted when the current texture resource emits `changed` (that path only redraws and updates min size) (`scene/gui/nine_patch_rect.cpp:93-116`). Programmatic only (no user path).

Oracles `tests/scene/test_nine_patch_rect.cpp`:
- `:43-65` defaults: margins 0, region `Rect2(0,0,0,0)`, draw_center true, both axes STRETCH, `mouse_filter == IGNORE`, min size `(0,0)`.
- `:82-124` `texture_changed`: emitted on new texture; not re-emitted for the same texture; emitted on replace; emitted on clear.
- `:126-154` margins independent; `:156-175` margins 10/20/30/40 → min `(40,60)`, right → 0 → `(10,60)`.
- `:177-197` side index 4: setter ignored, getter returns 0, other sides unchanged.
- `:199-217` region / draw_center round trip; `:219-253` axis modes round trip, independent.

### 4.6 ReferenceRect

Role: `ReferenceRect : Control` — outline rectangle for layout design. Draws `draw_rect(Rect2(0,size), border_color, filled=false, border_width)` only when inside the tree and (editor hint or `!editor_only`) (`scene/gui/reference_rect.cpp:36-47`) — at runtime with the default `editor_only = true` it draws nothing. `set_border_width` clamps to `>= 0` (`scene/gui/reference_rect.cpp:62-70`). Defaults red, width 1, editor_only true (`scene/gui/reference_rect.h:38`). Mouse filter STOP (Control default). Min size 0. No events.

**Coverage reference — Godot `ReferenceRect`** (declared `scene/gui/reference_rect.h:35` (`: Control`); binds `scene/gui/reference_rect.cpp:89`; reference `doc/classes/ReferenceRect.xml`). A rectangular box for designing UIs.

| Configurable aspect (Godot property) | Type | Default | Bound at `reference_rect.cpp` |
|---|---|---|---|
| `border_color` | Color | `Color(1, 0, 0, 1)` | 99 |
| `border_width` | float | `1.0` | 100 |
| `editor_only` | bool | `true` | 101 |

Oracles `tests/scene/test_reference_rect.cpp`: `:41-53` defaults (`Color(1,0,0,1)`, 1.0, editor_only, STOP, min `(0,0)`); `:55-63` colour round trip; `:65-84` width 3.5 stored, −2 → 0, 12 stored (above hint); `:86-109` editor_only toggles, min size stays `(0,0)`; `:111-124` in tree, min size `(0,0)`.

### 4.7 Separator, HSeparator, VSeparator

Role: `Separator : Control` (abstract); `HSeparator` / `VSeparator` only set `orientation` (`scene/gui/separator.cpp:71-77`). The class split is incidental: one separator with an orientation covers it.

**Coverage reference — Godot `Separator`** (declared `scene/gui/separator.h:34` (`: Control`); binds `scene/gui/separator.cpp:60`; reference `doc/classes/Separator.xml`). Abstract base class for separators.

| Styleable part (theme item) | Kind | Default (`default_theme.cpp` line: value) | Bound at `separator.cpp` |
|---|---|---|---|
| `separation` | constant | not set in default theme; built-in fallback `0` | 61 |
| `separator` | stylebox | set per subclass: HSeparator @1084: `separator_horizontal`, VSeparator @1085: `separator_vertical` | 62 |

**Coverage reference — Godot `HSeparator`** (declared `scene/gui/separator.h:62` (`: Separator`); reference `doc/classes/HSeparator.xml`). A horizontal line used for separating other controls.

**Coverage reference — Godot `VSeparator`** (declared `scene/gui/separator.h:55` (`: Separator`); reference `doc/classes/VSeparator.xml`). A vertical line used for separating other controls.

- Minimum size `(3, 3)` with the cross axis replaced by theme `separation`: H → `(3, separation)`, V → `(separation, 3)` (`scene/gui/separator.cpp:35-43`). Default `separation = round(4*scale)` for both (`scene/theme/default_theme.cpp:1089-1090`) → `(3,4)` / `(4,3)`.
- Draw: `separator` stylebox in a centred strip as thick as the stylebox minimum size on the cross axis: H → `Rect2(0, (h - ss.y)/2, w, ss.y)`, V → `Rect2((w - ss.x)/2, 0, ss.x, h)`, integer math (`scene/gui/separator.cpp:47-55`). Default styleboxes are `StyleBoxLine` thickness `round(scale)`, colour `(0.5,0.5,0.5)`, content margins 4 along the line axis and 0 across (vertical variant for V) (`scene/theme/default_theme.cpp:752-758`, `:1084-1085`) — a 0-px strip with the line centred on it.
- Mouse filter STOP (Control default). No events.

Oracles: none.

### 4.8 VideoStreamPlayer

Role: `VideoStreamPlayer : Control` — presents the current frame texture of a `VideoStreamPlayback` and mixes its audio into an AudioServer bus. Hard dependency: decoding lives entirely in `VideoStream`/`VideoStreamPlayback` (`scene/resources/video_stream.h:47-107`: `_play`, `_stop`, `_update(delta)` (required), `_get_texture`, `_seek`, `_get_channels`, `_get_mix_rate`, …); the only built-in decoder is Theora (`modules/theora`). The Control is a thin presenter; luna needs a decoder backend, a per-frame texture upload path and an audio-mixer hook. Audio path: the player registers an AudioServer mix callback on enter tree (`scene/gui/video_stream_player.cpp:141-147`); playback pushes PCM through `_audio_mix_callback` into a resampler (`:62-79`); the audio thread mixes it with `volume` into bus `bus_index`, copying the stereo frame to every channel pair (`:87-130`); up to `wait_resampler_limit = 2` mix calls are skipped while the resampler underruns (`scene/gui/video_stream_player.h:53`, `scene/gui/video_stream_player.cpp:52-58`).

**Coverage reference — Godot `VideoStreamPlayer`** (declared `scene/gui/video_stream_player.h:37` (`: Control`); binds `scene/gui/video_stream_player.cpp:528`; reference `doc/classes/VideoStreamPlayer.xml`). A control used for video playback.

| Configurable aspect (Godot property) | Type | Default | Bound at `video_stream_player.cpp` |
|---|---|---|---|
| `audio_track` | int | `0` | 577 |
| `autoplay` | bool | `false` | 582 |
| `buffering_msec` | int | `500` | 586 |
| `bus` | StringName | `&"Master"` | 589 |
| `expand` | bool | `false` | 584 |
| `loop` | bool | `false` | 585 |
| `paused` | bool | `false` | 583 |
| `speed_scale` | float | `1.0` | 581 |
| `stream` | VideoStream | — | 578 |
| `stream_position` | float | — | 587 |
| `volume` | float | — | 580 |
| `volume_db` | float | `0.0` | 579 |

Events (Godot signals; see the prose for firing rules): `finished()` (video_stream_player.cpp:575).

Operations (Godot methods, 6): `get_stream_length() const`, `get_stream_name() const`, `get_video_texture() const`, `is_playing() const`, `play()`, `stop()`.

Display:
- Nothing drawn if no texture or texture width 0; else `draw_texture_rect(texture, Rect2(0, expand ? size : texture_size))` (`scene/gui/video_stream_player.cpp:178-188`). No aspect fitting, no centring.
- Minimum size = `texture_size` when `!expand` and a texture exists, else `(0,0)` (`:236-242`). Frame texture `changed` with a new size → redraw, and min-size update if `!expand` (`:220-234`).

Playback API and state:
- `set_stream(s)` (`:266-329`): `stop()`; disconnect the old stream's `changed`; under the AudioServer lock resize the mix buffer, apply `audio_track`, `instantiate_playback()`; connect the new stream's `changed` back to `set_stream(stream)` (a resource change re-instantiates the playback, stopped); apply `paused`; take the playback texture; set up the resampler from `channels`/`mix_rate`/`buffering_msec` (cleared if 0 channels); redraw; min size if `!expand`.
- `play()`: `ERR_FAIL_COND(!is_inside_tree())`; no-op without playback; `playback.play()`, enable internal process, `first_frame = true`; if the node cannot process (tree paused) it handles `NOTIFICATION_PAUSED` immediately (`:335-347`). `stop()`: no-op outside the tree or without playback; `playback.stop()`, flush resampler, disable internal process (`:349-360`). `is_playing()` = `playback.is_playing()` (`:362-368`).
- `paused` (`:370-388`): setting false while the node cannot process only records `paused_from_tree`; setting true while `paused_from_tree` clears it; otherwise forwards to the playback and toggles internal processing. Tree pause/suspend (`NOTIFICATION_PAUSED/SUSPENDED`) pauses the playback if playing and not user-paused and sets `paused_from_tree`; `UNPAUSED` (and `UNSUSPENDED` when the tree is not paused) resumes it (`:190-216`).
- Each internal-process frame (`:154-176`): refresh bus index; skip if no stream, paused, no playback or not playing; `delta = 0` on the first frame after play/seek, else process delta; resampler speed = `Engine time_scale * speed_scale`; `playback.update(delta * speed_scale)`; when the playback stops: flush; `loop` → `play()` (no `finished`), else emit `finished`.
- `stream_position` get → `playback.get_playback_position()` (0 without playback); set → flush resampler, `seek`, `first_frame = true` (`:463-476`). `get_stream_length()` → 0 without playback (`:456-461`). `get_stream_name()` → `"<No Stream>"` without a stream (`:449-454`). `get_video_texture()` → playback texture or null (`:478-484`).
- `volume_db` setter: `< -79` → linear 0, else `db_to_linear`; getter returns `-80` for 0 (`:424-438`). `speed_scale`: `ERR_FAIL_COND(< 0)` (`:440-443`). `get_bus()` returns `"Master"` when the stored bus no longer exists (`:501-508`). `audio_track` forwarded to stream and playback (`:402-410`). `loop`, `autoplay`, `buffering_msec`, `volume` are plain stores (buffering applies at the next `set_stream`).
- Enter tree with `autoplay` and a stream (not in the editor) → `play()` (`:144-146`). Exit tree → `stop()`, remove mix callback (`:149-152`).

Event `finished()`: emitted from internal process in the frame whose `update` ended playback, only on natural end with `loop == false`; never on `stop()`, stream change or seek (`scene/gui/video_stream_player.cpp:168-175`).

Oracles: none (no test references VideoStreamPlayer).

### 4.9 BaseButton and ButtonGroup

Role: `BaseButton : Control` — abstract press/toggle state machine shared by every button-like control (Button, LinkButton, TextureButton, and outside this section MenuButton, OptionButton, ColorPickerButton). Constructor: `focus_mode = FOCUS_ALL` (`scene/gui/base_button.cpp:639-641`). Creates one internal child lazily: a one-shot `Timer` for shortcut feedback (`:493-500`). Incidental: the inheritance chain and the Timer node. Required: the state machine, event order and draw-mode mapping below — in luna a reusable "pressable" component.

**Coverage reference — Godot `BaseButton`** (declared `scene/gui/base_button.h:39` (`: Control`); binds `scene/gui/base_button.cpp:579`; reference `doc/classes/BaseButton.xml`). Abstract base class for GUI buttons.

| Configurable aspect (Godot property) | Type | Default | Bound at `base_button.cpp` |
|---|---|---|---|
| `action_mode` | BaseButton.ActionMode | `1` | 617 |
| `button_group` | ButtonGroup | — | 620 |
| `button_mask` | MouseButtonMask (flags) | `1` | 618 |
| `button_pressed` | bool | `false` | 616 |
| `disabled` | bool | `false` | 614 |
| `keep_pressed_outside` | bool | `false` | 619 |
| `shortcut` | Shortcut | — | 623 |
| `shortcut_feedback` | bool | `true` | 624 |
| `shortcut_in_tooltip` | bool | `true` | 625 |
| `toggle_mode` | bool | `false` | 615 |

Overridden inherited defaults: `focus_mode` = `2`.

Events (Godot signals; see the prose for firing rules): `button_down()` (base_button.cpp:611); `button_up()` (base_button.cpp:610); `pressed()` (base_button.cpp:609); `toggled(toggled_on: bool)` (base_button.cpp:612).

Enumerated options:
- `DrawMode`: `DRAW_NORMAL`=0, `DRAW_PRESSED`=1, `DRAW_HOVER`=2, `DRAW_DISABLED`=3, `DRAW_HOVER_PRESSED`=4
- `ActionMode`: `ACTION_MODE_BUTTON_PRESS`=0, `ACTION_MODE_BUTTON_RELEASE`=1

Operations (Godot methods, 5): `_pressed() virtual`, `_toggled(toggled_on) virtual`, `get_draw_mode() const`, `is_hovered() const`, `set_pressed_no_signal(pressed)`.

**Coverage reference — Godot `ButtonGroup`** (declared `scene/gui/base_button.h:152` (`: Resource`); binds `scene/gui/base_button.cpp:681`; reference `doc/classes/ButtonGroup.xml`). A group of buttons that doesn't allow more than one button to be pressed at a time.

| Configurable aspect (Godot property) | Type | Default | Bound at `base_button.cpp` |
|---|---|---|---|
| `allow_unpress` | bool | `false` | 687 |

Overridden inherited defaults: `resource_local_to_scene` = `true`.

Events (Godot signals; see the prose for firing rules): `pressed(button: BaseButton)` (base_button.cpp:689).

Operations (Godot methods, 2): `get_buttons()`, `get_pressed_button()`.

#### 4.9.1 State and draw mode

`status` (`scene/gui/base_button.h:59-67`): `pressed` (toggle state), `hovering`, `press_attempt` (a press is in progress), `pressing_inside` (pointer inside while pressing), `pressed_down_with_focus` (a `button_down` awaits its `button_up`; set regardless of focus), `disabled`, `touch_index` (−1 = none); plus `in_shortcut_feedback` (`:78`).

- `is_pressed()` (getter of property `button_pressed`) = `toggle_mode ? pressed : press_attempt` (`scene/gui/base_button.cpp:353-355`) — a non-toggle button reads true while held.
- `is_pressing()` = `press_attempt` (`:349-351`, not bound). `is_hovered()` = `hovering` (`:357-359`).

`get_draw_mode()` (`scene/gui/base_button.cpp:361-394`), first matching row wins:

| condition | result |
|---|---|
| `disabled` | DRAW_DISABLED |
| `in_shortcut_feedback` | DRAW_HOVER_PRESSED |
| `!press_attempt && hovering` | `pressed` ? DRAW_HOVER_PRESSED : DRAW_HOVER |
| `press_attempt` | `p = pressing_inside \|\| keep_pressed_outside`; if `pressed`: `p = !p`; `p` ? DRAW_PRESSED : DRAW_NORMAL |
| otherwise | `pressed` ? DRAW_PRESSED : DRAW_NORMAL |

Holding a toggled-on button inside it draws NORMAL (preview of the release). `keep_pressed_outside` only changes drawing; a release outside never triggers.

#### 4.9.2 Input (`gui_input`, `scene/gui/base_button.cpp:59-115`)

- Disabled → all input ignored (`:62-64`).
- Touch (events not marked `DEVICE_ID_EMULATION`): the first touch press captures `touch_index`, sets `press_attempt`, `pressing_inside = has_point(pos)`, runs `on_action_event`; release of that index clears `touch_index` and runs `on_action_event`; other indices are ignored. Screen drag of the captured index updates `pressing_inside`, redraw on change (`:66-93`).
- Mouse button whose bit is in `button_mask` (default LEFT, `scene/gui/base_button.h:49`), or `ui_accept` (exact match, echo ignored; default Enter, KP Enter, Space, `core/input/input_map.cpp:458-462`) → `on_action_event`; `_was_pressed_by_mouse()` is true during that call for mouse events (`scene/gui/base_button.cpp:95-102`, `:565-567`). `ui_accept` reaches the button only through focused-control key routing.
- Mouse motion during a press attempt updates `pressing_inside` via `has_point` (overridable: TextureButton click mask), redraw on change (`:104-113`).

`on_action_event` (`scene/gui/base_button.cpp:236-286`):
1. Press event and (key/accept event, or `hovering`, or touch press inside) → `press_attempt = pressing_inside = true`; emit `button_down` unless one is pending (`:243-250`). A mouse press counts only if `NOTIFICATION_MOUSE_ENTER` set `hovering` earlier.
2. If `press_attempt && pressing_inside` and the phase matches `action_mode` (PRESS mode on press, RELEASE mode on release) (`:252-274`): toggle mode — PRESS mode also clears `press_attempt`/`pressing_inside`/`touch_index`; `pressed = !pressed`; `_unpress_group()`; group `pressed(this)`; `_toggled(pressed)`; `_pressed()`. Non-toggle — `_pressed()`.
3. Release event → clear `press_attempt`, `pressing_inside`; emit pending `button_up` (`:276-283`).
4. `queue_redraw()`.

`_pressed()` = script `_pressed()` → C++ hook `pressed()` (LinkButton opens its URI; MenuButton/OptionButton show popups) → signal `pressed` (`scene/gui/base_button.cpp:224-228`). `_toggled(b)` = script `_toggled(b)` → C++ `toggled(b)` → signal `toggled(b)` (`:230-234`).

#### 4.9.3 Events: exact semantics and order

- `button_down()`: user input only (mouse/touch/`ui_accept` press accepted by step 1); at most once per press.
- `button_up()`: pairs every `button_down`: release (inside or outside), focus loss mid-press, or `set_disabled(true)` mid-press.
- `pressed()`: activation by user input, shortcut or accessibility click; never from `set_pressed`.
- `toggled(toggled_on)`: toggle mode; from user input, shortcut, accessibility click AND programmatic `set_pressed` / `button_pressed` / `set_toggle_mode(false)`; not from `set_pressed_no_signal`.
- ButtonGroup `pressed(button)`: see 4.9.5.

All emissions are immediate (`emit_signal`), from inside input dispatch; handlers run re-entrantly with the button mid-update (in RELEASE mode `press_attempt` is still true during `toggled`/`pressed`, and `button_up` follows them). A handler that frees the button synchronously leaves the remaining steps (`button_up`, `queue_redraw`) running on a dead object; Godot code relies on `queue_free` (deferred deletion).

| scenario | emitted sequence |
|---|---|
| click, non-toggle, RELEASE (default) | press: `button_down` · release: `pressed`, `button_up` |
| click, non-toggle, PRESS | press: `button_down`, `pressed` · release: `button_up` |
| click, toggle, RELEASE | press: `button_down` · release: [each other group member `toggled(false)`] → group `pressed(self)` → `toggled(new)` → `pressed` → `button_up` |
| click, toggle, PRESS | press: `button_down`, [group…], `toggled(new)`, `pressed` · release: `button_up` |
| press, move out, release | `button_down` … `button_up` only |
| `ui_accept` | as mouse; key press/release are the two phases |
| shortcut | [group…], `toggled(new)`, `pressed` (toggle) or `pressed`; no `button_down`/`button_up` |
| `set_pressed(b)` | toggle mode and value changes only: if `b`: [others `toggled(false)`] → group `pressed(self)`; then `toggled(b)` (`scene/gui/base_button.cpp:320-335`) |
| `set_pressed_no_signal(b)` | nothing; toggle mode only; redraw (`:337-347`) |
| `set_toggle_mode(false)` while on | `toggled(false)` via `set_pressed(false)` before the flag flips (`:396-405`) |
| `set_disabled(true)` mid-press | pending `button_up`; non-toggle `pressed` cleared; also updates min size (`:294-314`) |
| focus lost mid-press | press cancelled; pending `button_up` (`:193-206`) |
| accessibility click | toggle: flip; when turning on, group unpress + group `pressed`; `toggled`; `pressed`. Else `pressed` (`:117-135`) |

Group rule (`_unpress_group`, `scene/gui/base_button.cpp:40-57`): a toggle member of a group without `allow_unpress` has `pressed` forced back to `true` before the others are unpressed — clicking the already-pressed member keeps it on yet still emits group `pressed(self)`, `toggled(true)` and `pressed`. With `allow_unpress` it toggles off normally. Others are unpressed with `set_pressed(false)` (they emit `toggled(false)`, never `pressed`). The member set is iterated while emitting; changing group membership from a `toggled` handler mutates the set under iteration.

Other resets: `NOTIFICATION_VISIBILITY_CHANGED` (to hidden) and `EXIT_TREE` clear hover/press/touch and, for non-toggle, `pressed`, without emitting `button_up` and without clearing `pressed_down_with_focus` (`scene/gui/base_button.cpp:208-220`) — a button hidden while held without focus never emits `button_up`, and its next press skips `button_down`. Incidental Godot quirk; luna should decide deliberately. `NOTIFICATION_DRAG_BEGIN` / `SCROLL_BEGIN` (drag-and-drop start, ScrollContainer drag-scroll) cancel the press attempt silently (`:180-187`). Mouse enter/exit set `hovering` and redraw (`:168-178`); focus enter redraws (`:189-191`).

#### 4.9.4 Shortcut

- `set_shortcut` enables `shortcut_input` processing iff a shortcut is set (`scene/gui/base_button.cpp:454-460`).
- `shortcut_input` (`:471-506`): requires not disabled, pressed, not echo, visible in tree, `shortcut.matches_event`. Performs the toggle/press per the table, `accept_event()`. If `shortcut_feedback` and in tree: (re)start a one-shot, time-scale-independent timer of `gui/timers/button_shortcut_feedback_highlight_time` (default `0.2` s, `:636`); until it fires the draw mode is HOVER_PRESSED (`:366-368`, `:466-469`).
- Tooltip `make_custom_tooltip` (`:508-543`): a user custom tooltip wins; else if `shortcut_in_tooltip` and the shortcut has events or a name: text = `atr(name)` + `" (" + as_text + ")"` when it has events, + `"\n" + atr(tooltip)` if the tooltip differs case-insensitively from the name; shown in a `Label` with type variation `TooltipLabel`, auto-translate disabled.

#### 4.9.5 ButtonGroup

`ButtonGroup : Resource`, `resource_local_to_scene = true` (`scene/gui/base_button.cpp:692-694`). Membership is maintained by `BaseButton::set_button_group` (remove from old, insert into new, redraw — CheckBox switches to radio icons — config warning if not toggle mode) (`:545-559`, `:569-577`) and by the button destructor (`:643-647`). Storage is a `HashSet`: iteration (`get_buttons()`, `get_pressed_button()`, unpress order) follows insertion order, except that erasing a member moves the last member into its slot (`core/templates/hash_set.h:290-296`).
- `get_pressed_button()`: first member with `is_pressed()`, else null (`scene/gui/base_button.cpp:664-672`) — for a non-toggle member that means "currently held".
- `allow_unpress` default false (`scene/gui/base_button.h:156`).
- Event `pressed(button)`: emitted on behalf of the member that turned on, after the others were unpressed and before that member's `toggled`; from user input, shortcut, accessibility click and programmatic `set_pressed(true)` (`scene/gui/base_button.cpp:261-264`, `:328-333`, `:478-481`).

#### 4.9.6 Oracles

`tests/scene/test_button.cpp:42-65` "is_hovered()": Button size 50x50 at (10,10); motion to (25,25) → `is_hovered() == true`; motion to (150,150) → false. No Godot tests cover signals, toggle mode, action modes, ButtonGroup or shortcuts; luna should add one test per row of the event table.

### 4.10 Button

Role: `Button : BaseButton` — themed button with a text paragraph (`TextParagraph text_buf`, `scene/gui/button.h:43`) and an optional icon. Constructor: create `text_buf` with break flags `MANDATORY | autowrap_trim_flags`, `mouse_filter = STOP`, `set_text` (`scene/gui/button.cpp:878-884`). Subclasses reserve horizontal space via `_internal_margin[side]` (`scene/gui/button.h:57`, `scene/gui/button.cpp:48-50`) — CheckBox/CheckButton use it for their indicator. No events of its own.

**Coverage reference — Godot `Button`** (declared `scene/gui/button.h:36` (`: BaseButton`); binds `scene/gui/button.cpp:790`; reference `doc/classes/Button.xml`). A themed button that can contain text and an icon.

| Configurable aspect (Godot property) | Type | Default | Bound at `button.cpp` |
|---|---|---|---|
| `alignment` | HorizontalAlignment | `1` | 823 |
| `autowrap_mode` | TextServer.AutowrapMode | `0` | 825 |
| `autowrap_trim_flags` | TextServer.LineBreakFlag (flags) | `128` | 826 |
| `clip_text` | bool | `false` | 827 |
| `expand_icon` | bool | `false` | 832 |
| `flat` | bool | `false` | 820 |
| `icon` | Texture2D | — | 819 |
| `icon_alignment` | HorizontalAlignment | `0` | 830 |
| `language` | String | `""` | 836 |
| `text` | String | `""` | 818 |
| `text_direction` | Control.TextDirection | `0` | 835 |
| `text_overrun_behavior` | TextServer.OverrunBehavior | `0` | 824 |
| `vertical_icon_alignment` | VerticalAlignment | `1` | 831 |

| Styleable part (theme item) | Kind | Default (`default_theme.cpp` line: value) | Bound at `button.cpp` |
|---|---|---|---|
| `font_color` | color | 156: `control_font_color` = `Color(0.875, 0.875, 0.875, 1)` | 850 |
| `font_disabled_color` | color | 161: `control_font_disabled_color` = `Color(0.875, 0.875, 0.875, 0.5)` | 855 |
| `font_focus_color` | color | 159: `control_font_focus_color` = `Color(0.95, 0.95, 0.95, 1)` | 851 |
| `font_hover_color` | color | 158: `control_font_hover_color` = `Color(0.95, 0.95, 0.95, 1)` | 853 |
| `font_hover_pressed_color` | color | 160: `control_font_pressed_color` = `Color(1, 1, 1, 1)` | 854 |
| `font_outline_color` | color | 162: `Color(0, 0, 0)` = `Color(0, 0, 0, 1)` | 860 |
| `font_pressed_color` | color | 157: `control_font_pressed_color` = `Color(1, 1, 1, 1)` | 852 |
| `icon_disabled_color` | color | 169: `Color(1, 1, 1, 0.4)` = `Color(1, 1, 1, 0.4)` | 867 |
| `icon_focus_color` | color | 168: `Color(1, 1, 1, 1)` = `Color(1, 1, 1, 1)` | 863 |
| `icon_hover_color` | color | 166: `Color(1, 1, 1, 1)` = `Color(1, 1, 1, 1)` | 865 |
| `icon_hover_pressed_color` | color | 167: `Color(1, 1, 1, 1)` = `Color(1, 1, 1, 1)` | 866 |
| `icon_normal_color` | color | 164: `Color(1, 1, 1, 1)` = `Color(1, 1, 1, 1)` | 862 |
| `icon_pressed_color` | color | 165: `Color(1, 1, 1, 1)` = `Color(1, 1, 1, 1)` | 864 |
| `align_to_largest_stylebox` | constant | 174: `0` = `0` | 874 |
| `h_separation` | constant | 171: `Math::round(4 * scale)` = `4` | 871 |
| `icon_max_width` | constant | 172: `0` = `0` | 872 |
| `line_spacing` | constant | not set in default theme; built-in fallback `0` | 875 |
| `outline_size` | constant | 154: `0` = `0` | 859 |
| `font` | font | 152: `Ref<Font>()` | 857 |
| `font_size` | font_size | 153: `-1` | 858 |
| `icon` | icon | not set (empty / theme fallback) | 869 |
| `disabled` | stylebox | 149: `button_disabled` | 846 |
| `disabled_mirrored` | stylebox | set per subclass: OptionButton @233: `sb_optbutton_disabled_mirrored` | 847 |
| `focus` | stylebox | 150: `focus` | 848 |
| `hover` | stylebox | 147: `button_hover` | 842 |
| `hover_mirrored` | stylebox | set per subclass: OptionButton @231: `sb_optbutton_hover_mirrored` | 843 |
| `hover_pressed` | stylebox | set per subclass: CheckBox @285: `cbx_empty`, CheckButton @324: `cb_empty` | 844 |
| `hover_pressed_mirrored` | stylebox | not set (empty / theme fallback) | 845 |
| `normal` | stylebox | 146: `button_normal` | 838 |
| `normal_mirrored` | stylebox | set per subclass: OptionButton @230: `sb_optbutton_normal_mirrored` | 839 |
| `pressed` | stylebox | 148: `button_pressed` | 840 |
| `pressed_mirrored` | stylebox | set per subclass: OptionButton @232: `sb_optbutton_pressed_mirrored` | 841 |

Default-theme type variations based on this type: `FlatButton` (`default_theme.cpp:357`).

#### 4.10.1 Stylebox selection and RTL mirroring

`_get_current_stylebox()` (`scene/gui/button.cpp:103-154`): NORMAL→`normal`, HOVER→`hover`, PRESSED→`pressed`, DISABLED→`disabled`, HOVER_PRESSED→`hover_pressed` if the theme defines it, else `pressed`. In RTL layout each `X` is replaced by `X_mirrored` when the theme has it. Default Button theme defines only `normal/hover/pressed/disabled/focus` (`scene/theme/default_theme.cpp:146-150`); `*_mirrored` exist for OptionButton (`:230-233`), `hover_pressed` for CheckBox/CheckButton (`:284`, `:323`).

`_update_theme_item_cache()` (`scene/gui/button.cpp:59-97`) precomputes over normal, hover_pressed (if defined), pressed, hover, disabled (mirrored variants in RTL): per-side maximum margins and the max stylebox minimum size (`:696-702`). With theme constant `align_to_largest_stylebox != 0` these replace the current stylebox margins for layout and min size, so content does not shift between states (`:241-244`, `:533`).

#### 4.10.2 Minimum size

`get_minimum_size()` = `get_minimum_size_for_text_and_icon("", icon or theme icon)` (`scene/gui/button.cpp:39-46`). `get_minimum_size_for_text_and_icon(text, icon)` (also used by OptionButton/MenuButton to size for their widest item) (`:489-534`):
1. `minsize = paragraph.get_size()` (current `text_buf`, or a temporary paragraph shaped from `text`).
2. `clip_text || overrun != NO_TRIMMING || autowrap != OFF` → `minsize.width = 0`.
3. Icon present and `!expand_icon`: icon size after `_fit_icon_size` (scale down to theme `icon_max_width` if `> 0`, keeping aspect, `:477-487`); height: max with icon (vertical CENTER) or added (TOP/BOTTOM); width: icon left/right → `+ icon_w`, plus `max(0, h_separation)` if there is text; icon CENTER → max with icon width.
4. With text: height = max(font height, height) (CENTER) or `+ font height` (TOP/BOTTOM).
5. Add the largest stylebox size if `align_to_largest_stylebox`, else the current stylebox minimum size. Internal margins are not included (subclasses add them).
Default theme Button styleboxes have content margins 4 per side (`scene/theme/default_theme.cpp:57-60`, `:139-142`) → empty Button min size `(8,8)`. Because the current stylebox follows draw mode, `set_disabled` calls `update_minimum_size` (`scene/gui/base_button.cpp:313`). With autowrap the height depends on the width set on `text_buf` during the previous draw; draw calls `update_minimum_size()` when that width changes (`scene/gui/button.cpp:436-440`) — wrapped buttons settle one frame later.

#### 4.10.3 Drawing (`scene/gui/button.cpp:211-473`)

1. Reshape + min-size update if the text buffer was invalidated externally (e.g. font oversampling) (`:213-217`).
2. Current stylebox over the full rect unless `flat` (`:222-226`); `focus` stylebox over it when `has_focus(true)`, also when flat (`:228-230`). Default `focus` = unfilled flat box, 2 px border, expand margin 2 (`scene/theme/default_theme.cpp:143-145`).
3. Stop if no text and no icon (`:237-239`).
4. Content box = size − style margins (current or largest) − internal margins; a non-zero internal margin also takes `h_separation` (`:241-268`).
5. RTL swaps LEFT↔RIGHT for both `alignment` and `icon_alignment` (`:270-284`).
6. Colours by draw mode (`:286-338`): NORMAL → `font_focus_color`/`icon_focus_color` if focused, else `font_color`/`icon_normal_color`; HOVER_PRESSED → `font_hover_pressed_color`/`icon_hover_pressed_color`; PRESSED → `font_pressed_color` (fallback `font_color`)/`icon_pressed_color`; HOVER → `font_hover_color`/`icon_hover_color`; DISABLED → `font_disabled_color`/`icon_disabled_color` (fallback alpha 0.4). Icon colours apply only if the theme defines them, else white.
7. Icon (`:344-430`): natural size; with `expand_icon` fitted (aspect kept) into the content box minus text width + separation (only when not clipped, icon not centred, text non-empty) and minus text height (vertical not centred); then `_fit_icon_size`, rounded. x: CENTER `(content_w − icon_w)/2 + margin_left + left_internal`; LEFT/FILL `margin_left + left_internal`; RIGHT `size.x − margin_right − right_internal − icon_w`. y: CENTER `(content_h − icon_h)/2 + margin_top`; TOP `margin_top`; BOTTOM `size.y − margin_bottom − icon_h`. Floored; drawn with the icon modulate. Text box then shrinks by `icon_w + h_separation` (unless icon centred) and by `icon_h` (unless vertical centre).
8. Text (`:433-472`): `text_buf.set_alignment(align)`; width = `ceil(max(1, remaining_w))`; x = style left + left internal (+ `(remaining − width)/2` for CENTER; + icon space when the icon is LEFT); y = `(remaining_h − text_h)/2 + margin_top` (+ icon height when the icon is TOP). Outline first if `outline_size > 0` and outline alpha > 0, then fill.
9. `clip_text` only removes the text width from the minimum size; Button sets no canvas clip (no clip call in `scene/gui/button.cpp`) — overflow is drawn unless an overrun behaviour trims it.

Shaping `_shape()` (`scene/gui/button.cpp:536-580`): skipped if font null or size 0; break flags from `autowrap_mode` (same mapping as Label) | trim flags; theme `line_spacing`; direction from `text_direction` (INHERITED → layout direction); language or locale; overrun behaviour. Reshape triggers: text, overrun, autowrap, trim flags, direction, language, theme change, translation change, resize when autowrap is on (`:181-209`, `:582-666`). `set_text` is a no-op only if both text and translation are unchanged (`:600-613`). `alignment` and `flat` only redraw; `icon_alignment` / `vertical_icon_alignment` also update min size (`:721-780`). `icon` (re)connects the texture's `changed` → redraw + min size (`:672-694`). Accessibility name = text, `"<name>: <text>"`, or tooltip fallback (`:156-167`); the OK button of an `AcceptDialog` parent gets `ROLE_DEFAULT_BUTTON` (`:175-178`).

Oracles: `tests/scene/test_button.cpp:42-65` (hover only). No layout/min-size tests; add golden tests for min size with/without icon per alignment and for the colour/stylebox per draw mode.

### 4.11 CheckBox

Role: `CheckBox : Button` — toggle with a box indicator on the leading side; a radio indicator when it belongs to a ButtonGroup (`is_radio()` = group set, `scene/gui/check_box.cpp:149-151`). Constructor: `toggle_mode = true`, `alignment = LEFT`, leading internal margin = indicator width (`scene/gui/check_box.cpp:171-182`), recomputed on theme / layout-direction / translation change (LTR left, RTL right) (`:96-106`). The radio look is a presentation of "toggle in an exclusive group"; the class is incidental.

**Coverage reference — Godot `CheckBox`** (declared `scene/gui/check_box.h:35` (`: Button`); binds `scene/gui/check_box.cpp:153`; reference `doc/classes/CheckBox.xml`). A button that represents a binary choice.

Overridden inherited defaults: `alignment` = `0`, `toggle_mode` = `true`.

| Styleable part (theme item) | Kind | Default (`default_theme.cpp` line: value) | Bound at `check_box.cpp` |
|---|---|---|---|
| `checkbox_checked_color` | color | 312: `Color(1, 1, 1)` = `Color(1, 1, 1, 1)` | 167 |
| `checkbox_unchecked_color` | color | 313: `Color(1, 1, 1)` = `Color(1, 1, 1, 1)` | 168 |
| `check_v_offset` | constant | 309: `0` = `0` | 155 |
| `checked` | icon | 288: `icons["checked"]` | 158 |
| `checked_disabled` | icon | 289: `icons["checked_disabled"]` | 162 |
| `radio_checked` | icon | 292: `icons["radio_checked"]` | 160 |
| `radio_checked_disabled` | icon | 293: `icons["radio_checked_disabled"]` | 164 |
| `radio_unchecked` | icon | 294: `icons["radio_unchecked"]` | 161 |
| `radio_unchecked_disabled` | icon | 295: `icons["radio_unchecked_disabled"]` | 165 |
| `unchecked` | icon | 290: `icons["unchecked"]` | 159 |
| `unchecked_disabled` | icon | 291: `icons["unchecked_disabled"]` | 163 |

- Indicator size `get_icon_size()` = component-wise max over all 8 icons (checked/unchecked/radio × normal/disabled), then `_fit_icon_size` (`scene/gui/check_box.cpp:36-63`) — layout does not jump when switching to radio or disabled.
- Min size (`:65-81`): Button min size; if the indicator is non-zero: content = min − largest stylebox size; `+ max(0, h_separation)` if content width > 0; `+ indicator width`; height = max(content, indicator); re-add the padding. It subtracts/adds the *largest* stylebox size even though Button added the current one.
- Draw, after Button's own draw (base-class notification runs first) (`:108-145`): radio → `radio_checked[_disabled]` / `radio_unchecked[_disabled]`, else `checked[_disabled]` / `unchecked[_disabled]` (disabled variants when `is_disabled()`); x = `normal.margin_left` (LTR) or `width − normal.margin_right − indicator_w` (RTL) — always the `normal` stylebox; y = `int((height − indicator_h)/2) + check_v_offset`; on-texture with `checkbox_checked_color` if `is_pressed()`, else off-texture with `checkbox_unchecked_color`, each at its own fitted size.
- Default theme: every state stylebox incl. `hover_pressed` is one `StyleBoxEmpty` with margins 4 (`scene/theme/default_theme.cpp:275-285`).
- Accessibility role radio button vs check box (`scene/gui/check_box.cpp:89-93`). Events: BaseButton's.

Oracles: none.

### 4.12 CheckButton

Role: `CheckButton : Button` — toggle with a switch indicator on the trailing side. Constructor: `toggle_mode = true`, `alignment = LEFT`, trailing internal margin (`scene/gui/check_button.cpp:170-181`), recomputed on theme / direction / translation change (`:96-106`). No radio mode.

**Coverage reference — Godot `CheckButton`** (declared `scene/gui/check_button.h:35` (`: Button`); binds `scene/gui/check_button.cpp:152`; reference `doc/classes/CheckButton.xml`). A button that represents a binary choice.

Overridden inherited defaults: `alignment` = `0`, `toggle_mode` = `true`.

| Styleable part (theme item) | Kind | Default (`default_theme.cpp` line: value) | Bound at `check_button.cpp` |
|---|---|---|---|
| `button_checked_color` | color | 352: `Color(1, 1, 1)` = `Color(1, 1, 1, 1)` | 166 |
| `button_unchecked_color` | color | 353: `Color(1, 1, 1)` = `Color(1, 1, 1, 1)` | 167 |
| `check_v_offset` | constant | 349: `0` = `0` | 154 |
| `checked` | icon | 327: `icons["toggle_on"]` | 157 |
| `checked_disabled` | icon | 328: `icons["toggle_on_disabled"]` | 159 |
| `checked_disabled_mirrored` | icon | 333: `icons["toggle_on_disabled_mirrored"]` | 163 |
| `checked_mirrored` | icon | 332: `icons["toggle_on_mirrored"]` | 161 |
| `unchecked` | icon | 329: `icons["toggle_off"]` | 158 |
| `unchecked_disabled` | icon | 330: `icons["toggle_off_disabled"]` | 160 |
| `unchecked_disabled_mirrored` | icon | 335: `icons["toggle_off_disabled_mirrored"]` | 164 |
| `unchecked_mirrored` | icon | 334: `icons["toggle_off_mirrored"]` | 162 |

- Icon set (`scene/gui/check_button.cpp:36-67`, `:110-131`): RTL → `checked_mirrored` / `unchecked_mirrored` (or `*_disabled_mirrored`); LTR → `checked` / `unchecked` (or `*_disabled`). Indicator size = max(on, off) of the current set, fitted.
- Min size: same formula as CheckBox (`:69-85`).
- Draw: x = `width − (indicator_w + normal.margin_right)` (LTR) or `normal.margin_left` (RTL); y = `(height − indicator_h)/2 + check_v_offset` (no `int()` truncation, unlike CheckBox) (`:133-141`); on-texture with `button_checked_color` if pressed, else off-texture with `button_unchecked_color` (`:143-147`).
- Default theme: `StyleBoxEmpty` margins (6,4,6,4) for every state incl. `hover_pressed` (`scene/theme/default_theme.cpp:316-325`); icons `toggle_on/off[_disabled][_mirrored]` (`:327-335`). Events: BaseButton's.

Oracles: none.

### 4.13 LinkButton

Role: `LinkButton : BaseButton` — single-line text (`TextLine text_buf`, `scene/gui/link_button.h:49`) drawn as a hyperlink; activation opens `uri`. Constructor: `focus_mode = FOCUS_ACCESSIBILITY`, default cursor `CURSOR_POINTING_HAND` (`scene/gui/link_button.cpp:386-392`); cursor is ARROW while disabled (`:206-208`). Events: BaseButton's; none added.

**Coverage reference — Godot `LinkButton`** (declared `scene/gui/link_button.h:36` (`: BaseButton`); binds `scene/gui/link_button.cpp:331`; reference `doc/classes/LinkButton.xml`). A button that represents a link.

| Configurable aspect (Godot property) | Type | Default | Bound at `link_button.cpp` |
|---|---|---|---|
| `ellipsis_char` | String | `"…"` | 361 |
| `language` | String | `""` | 365 |
| `structured_text_bidi_override` | TextServer.StructuredTextParser | `0` | 366 |
| `structured_text_bidi_override_options` | Array | `[]` | 367 |
| `text` | String | `""` | 355 |
| `text_direction` | Control.TextDirection | `0` | 364 |
| `text_overrun_behavior` | TextServer.OverrunBehavior | `0` | 360 |
| `underline` | LinkButton.UnderlineMode | `0` | 356 |
| `uri` | String | `""` | 357 |

Overridden inherited defaults: `focus_mode` = `3`, `mouse_default_cursor_shape` = `2`.

Enumerated options:
- `UnderlineMode`: `UNDERLINE_MODE_ALWAYS`=0, `UNDERLINE_MODE_ON_HOVER`=1, `UNDERLINE_MODE_NEVER`=2

| Styleable part (theme item) | Kind | Default (`default_theme.cpp` line: value) | Bound at `link_button.cpp` |
|---|---|---|---|
| `font_color` | color | 203: `control_font_color` = `Color(0.875, 0.875, 0.875, 1)` | 371 |
| `font_disabled_color` | color | not set in default theme; built-in fallback `Color(0, 0, 0, 1)` | 376 |
| `font_focus_color` | color | 206: `control_font_focus_color` = `Color(0.95, 0.95, 0.95, 1)` | 372 |
| `font_hover_color` | color | 205: `control_font_hover_color` = `Color(0.95, 0.95, 0.95, 1)` | 374 |
| `font_hover_pressed_color` | color | not set in default theme; built-in fallback `Color(0, 0, 0, 1)` | 375 |
| `font_outline_color` | color | 207: `Color(0, 0, 0)` = `Color(0, 0, 0, 1)` | 381 |
| `font_pressed_color` | color | 204: `control_font_pressed_color` = `Color(1, 1, 1, 1)` | 373 |
| `outline_size` | constant | 209: `0` = `0` | 380 |
| `underline_spacing` | constant | 210: `Math::round(2 * scale)` = `2` | 383 |
| `font` | font | 200: `Ref<Font>()` | 378 |
| `font_size` | font_size | 201: `-1` | 379 |
| `focus` | stylebox | 198: `focus` | 369 |

- `pressed()` hook: if `uri` non-empty → `OS::shell_open(uri)` (`scene/gui/link_button.cpp:189-195`); runs before the `pressed` signal. luna needs a platform "open URI" service.
- `_shape()` (`:38-56`): clear, width −1 (unbounded), direction, structured-text BiDi override, language/locale, overrun, ellipsis char. Reshaped on text, overrun, BiDi parser/options, direction, language, theme change and every resize (`:246-251`). `set_ellipsis_char` truncates to one char with a warning and reshapes only if overrun is active (`:95-112`).
- Min size = text line size; width 0 if overrun != NO_TRIMMING (`:197-204`). No stylebox padding.
- Draw (`:253-327`): colour by draw mode — NORMAL `font_focus_color` if focused else `font_color`; PRESSED/HOVER_PRESSED `font_pressed_color` (fallback `font_color`); HOVER `font_hover_color`; DISABLED `font_disabled_color` (absent from the default theme, `scene/theme/default_theme.cpp:198-210`). `focus` stylebox drawn under the text when focused. With overrun, line width = `max(1, size.w)`. Text at `(0,0)`, or `(size.w − line_w, 0)` in RTL; outline first if enabled.
- Underline (`scene/gui/link_button.cpp:267-326`): ALWAYS → every state; ON_HOVER → HOVER, PRESSED, HOVER_PRESSED; NEVER → none. Line at `y = ascent + underline_spacing + font underline position`, thickness `max(1, font underline thickness)`, spanning the text width (right-aligned in RTL), in the state colour.

Oracles: none.

### 4.14 TextureButton

Role: `TextureButton : BaseButton` — button drawn from per-state textures, with an optional pixel-exact hit mask. No theme items. Mouse filter STOP, focus ALL (inherited). Events: BaseButton's.

**Coverage reference — Godot `TextureButton`** (declared `scene/gui/texture_button.h:35` (`: BaseButton`); binds `scene/gui/texture_button.cpp:248`; reference `doc/classes/TextureButton.xml`). Texture-based button. Supports Pressed, Hover, Disabled and Focused states.

| Configurable aspect (Godot property) | Type | Default | Bound at `texture_button.cpp` |
|---|---|---|---|
| `flip_h` | bool | `false` | 280 |
| `flip_v` | bool | `false` | 281 |
| `ignore_texture_size` | bool | `false` | 278 |
| `stretch_mode` | TextureButton.StretchMode | `2` | 279 |
| `texture_click_mask` | BitMap | — | 277 |
| `texture_disabled` | Texture2D | — | 275 |
| `texture_focused` | Texture2D | — | 276 |
| `texture_hover` | Texture2D | — | 274 |
| `texture_normal` | Texture2D | — | 272 |
| `texture_pressed` | Texture2D | — | 273 |

Enumerated options:
- `StretchMode`: `STRETCH_SCALE`=0, `STRETCH_TILE`=1, `STRETCH_KEEP`=2, `STRETCH_KEEP_CENTERED`=3, `STRETCH_KEEP_ASPECT`=4, `STRETCH_KEEP_ASPECT_CENTERED`=5, `STRETCH_KEEP_ASPECT_COVERED`=6

- Texture per draw mode (`scene/gui/texture_button.cpp:119-164`): NORMAL → normal; PRESSED/HOVER_PRESSED → pressed, else hover, else normal; HOVER → hover, else pressed (if `is_pressed()` and set), else normal; DISABLED → disabled, else normal. If focused and `texture_focused` is set: when the state texture is null the focused texture only supplies the rect; the focused texture is drawn over the state texture with the same rect and flips (`:166-174`, `:228-243`).
- Rect per `stretch_mode` (default KEEP, `scene/gui/texture_button.h:57`) (`scene/gui/texture_button.cpp:176-226`): TextureRect formulas in float (no int truncation); COVERED stores a source region. With no texture but a click mask, the mask size is used. `_position_rect`, `_texture_region`, `_tile` are recorded during draw (`:180`, `:223`) for hit testing.
- Min size (`:37-62`): `ignore_texture_size` → Control base min size (0); else first of normal, pressed, hover, click mask size, else 0; `abs()` applied.
- `has_point` (`:64-114`): no mask → Control rect. With mask: no draw rect yet → test at 1:1; TILE → wrap into one mask cell (`col = int(x / mask_w) % cols`); otherwise map `(p − pos) * mask_size / rect_size` (COVERED: uniform `min` scale and region offset), reject outside region/mask bounds, then `mask.get_bit(int(point))`. Hit testing depends on the last draw — luna should compute this geometry in layout, keeping the observable hit result.
- Setters: each texture slot and the click mask → redraw + min size; texture `changed` connected reference-counted (same texture in two slots) (`:292-364`); `ignore_texture_size` → min size + redraw; stretch / flips → redraw (`:366-413`).

Oracles `tests/scene/test_texture_button.cpp`:
- `:49-69` defaults: textures/mask null, ignore false, STRETCH_KEEP, no flips, `mouse_filter == STOP`, min `(0,0)`.
- `:71-120` slots independent; `:122-136` click mask round trip.
- `:138-178` min-size priority: normal 16x8 → `(16,8)`; pressed 10x20 → `(10,20)`; hover 4x4 → `(4,4)`; mask 7x5 only → `(7,5)`.
- `:180-193` ignore_texture_size with a 32x16 normal → `(0,0)`.
- `:195-220` stretch modes round trip; `:222-247` flips.
- `:249-258` no mask, size 20x15: `(10,7)` in, `(25,7)` out.
- `:260-280` 4x4 mask with only bit (2,2), KEEP, size 4x4, after a draw notification: `(0.5,0.5)` false, `(2.5,2.5)` true.
- `:282-302` 10x10 full mask, SCALE, size 40x40: `(20,20)` true.
- `:304-328` 4x4 mask bit (2,2), TILE, size 12x12: `(1,1)` false, `(2.5,2.5)` true, `(6.5,2.5)` true.
- `:330-350` 10x10 full mask, KEEP_ASPECT_COVERED, size 20x20: `(10,10)` true.

## 5. Range family, joystick and view panning

Registration: `Range` is a virtual class (instantiable from scripts only through subclasses), `ScrollBar` and `Slider`
are abstract; `HScrollBar`, `VScrollBar`, `ProgressBar`, `HSlider`, `VSlider`, `TextureProgressBar`, `SpinBox`,
`VirtualJoystick` are concrete (`scene/register_scene_types.cpp:477-484`, `:521`, `:547`, `:567`). `TextureProgress`
is a compatibility alias of `TextureProgressBar` (`scene/register_scene_types.cpp:1182`). `ViewPanner` and
`SpinBoxLineEdit` are not registered (GDCLASS only; `scene/gui/view_panner.h:39-40`, `scene/gui/spin_box.h:37-38`).

Capability framing for luna. The required behaviour is: (a) a numeric value model (value/min/max/step/page, snapping,
clamping, ratio mapping, optional sharing between widgets) with two events, "value changed" and "configuration
changed"; (b) four presentations of it: a draggable slider, a scrollbar, two progress displays (stylebox-based and
texture-based), and a numeric text field with step buttons; (c) two input interpreters that are not value widgets: a
touch joystick that drives input actions and a pan/zoom gesture interpreter. Incidental in Godot: the class tree
(`Range` as a Control base class, H/V subclasses that differ only in an orientation flag and size-flag defaults), the
heap `Shared` record with an owner set, SpinBox being a Range that owns a child `LineEdit` node and a child `Timer`
node, and ViewPanner being a RefCounted object with Callables. luna can model (a) as a POD value component shared by
entity reference, the field+buttons as one widget whose text editing reuses the line-edit capability, and timers as
per-widget timestamps. Each class subsection below ends with an **Events** table (when it fires, arguments, order,
programmatic vs user) and an **Incidental vs required** list.

### 5.1 Range

Role: `Range : Control`, abstract numeric model (value/min/max/step/page) shared by every class in this section
(`scene/gui/range.h:35`). Creates no children. Default `focus_mode` stays Control's default (none). The
`size_flags_vertical = 0` override listed for Range (`doc/classes/Range.xml:65`) is not set by the Range constructor
(`scene/gui/range.cpp:476-479`); it is set by the HSlider, HScrollBar and ProgressBar constructors
(`scene/gui/slider.h:121`, `scene/gui/scroll_bar.h:144`, `scene/gui/progress_bar.cpp:293`).

**Coverage reference — Godot `Range`** (declared `scene/gui/range.h:35` (`: Control`); binds `scene/gui/range.cpp:389`; reference `doc/classes/Range.xml`). Abstract base class for controls that represent a number within a range.

| Configurable aspect (Godot property) | Type | Default | Bound at `range.cpp` |
|---|---|---|---|
| `allow_greater` | bool | `false` | 426 |
| `allow_lesser` | bool | `false` | 427 |
| `exp_edit` | bool | `false` | 424 |
| `max_value` | float | `100.0` | 419 |
| `min_value` | float | `0.0` | 418 |
| `page` | float | `0.0` | 421 |
| `ratio` | float | — | 423 |
| `rounded` | bool | `false` | 425 |
| `step` | float | `0.01` | 420 |
| `value` | float | `0.0` | 422 |

Overridden inherited defaults: `size_flags_vertical` = `0`.

Events (Godot signals; see the prose for firing rules): `changed()` (range.cpp:416); `value_changed(value: float)` (range.cpp:415).

Operations (Godot methods, 4): `_value_changed(new_value) virtual`, `set_value_no_signal(value)`, `share(with)`, `unshare()`.

Default-value caveat: the C++ `Shared` struct initialises `step = 1.0` (`scene/gui/range.h:42`); the doc's `0.01`
(`doc/classes/Range.xml:66`) does not match the C++ member. Effective defaults per subclass: ProgressBar sets `0.01`
(`scene/gui/progress_bar.cpp:294`), ScrollBar sets `0` (`scene/gui/scroll_bar.cpp:712`), Slider/SpinBox/
TextureProgressBar keep `1.0` (no `set_step` in their constructors; `scene/gui/slider.cpp:494-497`,
`scene/gui/spin_box.cpp:735-753`, `scene/gui/texture_progress_bar.cpp:731-733`).

#### 5.1.1 Shared state

- All model fields live in a heap `Shared` record: `val, min, max, step, page, exp_ratio, allow_greater, allow_lesser`
  plus an `owners` set (`scene/gui/range.h:38-51`). `rounded` is **not** shared; it is a per-instance member
  `_rounded_values` (`scene/gui/range.h:77`, `scene/gui/range.cpp:438-444`).
- `a.share(b)`: `b` drops its own record (deleting it if `b` was its last owner) and joins `a`'s record; then `b` emits
  `changed` and `value_changed` **directly on itself** (no in-tree check) (`scene/gui/range.cpp:346-352`,
  `:369-387`). Script binding takes a `Node` and errors if it is not a Range (`scene/gui/range.cpp:340-344`).
- `unshare()`: copies all eight shared fields into a fresh record and leaves the group; emits nothing
  (`scene/gui/range.cpp:354-367`).
- Fan-out: `Shared::emit_value_changed`, `emit_changed`, `redraw_owners` iterate all owners and **skip owners that are
  not inside the tree** (`scene/gui/range.cpp:134-170`). Consequence: `set_value()` on a Range that is not in the tree
  changes the value but emits no `value_changed` and does not call `_value_changed`.
- Destruction unrefs; the last owner frees the record (`scene/gui/range.cpp:481-483`).

#### 5.1.2 Value computation (`_calc_value`, `scene/gui/range.cpp:186-213`)

Order, applied to every `set_value` / `set_value_no_signal`:

| # | Step | Rule |
|---|---|---|
| 0 | NaN | returned unchanged (no clamping) (`:187-189`) |
| 1 | snap | if `step > 0`: if `abs(min) > step*1e14` snap absolute value; else snap `(v - min)` and add `min` back, so min=0.1, step=0.2 gives 0.1, 0.3, ... (`:191-199`) |
| 2 | rounded | `Math::round(v)` if `rounded` (`:201-203`) |
| 3 | upper clamp | if `!allow_greater && v > max - page` then `v = max - page` (`:205-207`) |
| 4 | lower clamp | if `!allow_lesser && v < min` then `v = min` (`:209-211`) |

- The upper clamp is to `max - page`, not `max`, and happens **after** snapping, so a clamped value need not lie on
  the step grid (e.g. min 0, max 10, step 3, set 10 → snap 9 → stays 9; set 11 → snap 12 → clamp 10).
- Snapping uses a decimal-exact `_snapped_r128`: `floor(v/step + 0.5) * step` evaluated in 128-bit fixed point after
  rescaling by `10^min(18, 14 - floor(log10(max(|v|, step))))` and round-tripping both operands through decimal
  strings; falls back to `Math::snapped` when `|v| > 1e18*step`; `step == 0` returns `v` (`scene/gui/range.cpp:39-74`).
  A Rust port needs a decimal (not binary) round-half-up snap to reproduce values like 0.1+0.2 → 0.3.
- `set_value(v)` (`scene/gui/range.cpp:172-180`): computes, then emits `value_changed(val)` to every in-tree owner iff
  the new value differs from the previous one (two NaNs count as equal). Per owner, `_value_changed_notify` runs:
  virtual `_value_changed(val)` (C++ override then GDScript `_value_changed`) → signal `value_changed(val)` →
  accessibility update → `queue_redraw()` (`scene/gui/range.cpp:90-95`).
- `set_value_no_signal(v)` (`scene/gui/range.cpp:215-222`): if changed (plain `!=`, so NaN→NaN counts as a change),
  calls `redraw_owners`: per in-tree owner `_value_changed(val)` (virtual, so SpinBox still refreshes its button
  state), accessibility update, `queue_redraw()` — **no** `value_changed` signal (`scene/gui/range.cpp:159-170`).

#### 5.1.3 Setters and the `changed` signal

| Setter | Early-out | Effect, in order | Signals |
|---|---|---|---|
| `set_min(m)` (`:224-239`) | `m == min` | `min=m`; `max=max(max,min)`; `page=clamp(page,0,max-min)`; `set_value(val)`; config warnings refresh | `value_changed` (if value moved) **then** `changed` |
| `set_max(m)` (`:241-254`) | validated `max(m,min) == max` | `max=max(m,min)`; page clamp; `set_value(val)` | `value_changed` then `changed` |
| `set_step(s)` (`:256-265`) | equal | `step=s`; value **not** re-snapped | `changed` |
| `set_page(p)` (`:267-279`) | validated equal | `page=clamp(p,0,max-min)`; `set_value(val)` | `value_changed` then `changed` |
| `set_exp_ratio(b)` (`:446-454`) | equal | config warnings only | none |
| `set_allow_greater/lesser` (`:460-470`) | — | flag only, value not re-clamped | none |
| `set_use_rounded_values` (`:438-440`) | — | flag only, value not re-rounded | none |

- `changed` per owner: signal then `queue_redraw()` (`scene/gui/range.cpp:144-147`).
- Configuration warning when `exp_edit && min < 0` (`scene/gui/range.cpp:76-84`).
- Linked properties for the inspector: min→value/max/page, max→value/page (`scene/gui/range.cpp:431-435`).

#### 5.1.4 Ratio

- `get_as_ratio()` (`scene/gui/range.cpp:321-338`): returns `1.0` when `is_equal_approx(max, min)`. Linear:
  `clamp((clamp(val,min,max)-min)/(max-min), 0, 1)`. Exp (only when `exp_edit && min >= 0`): log2 interpolation with
  `exp_min = 0` when `min == 0` (i.e. min 0 is treated like log2(1)); result clamped to [0,1].
- `set_as_ratio(r)` (`scene/gui/range.cpp:301-319`): exp: `v = 2^(exp_min + (exp_max-exp_min)*r)`; linear: `v =
  round((max-min)*r/step)*step + min` (no rounding when `step <= 0`); then `v = clamp(v, min, max)` and `set_value(v)`
  (which re-applies the `max - page` clamp). `ratio` property is `PROPERTY_USAGE_NONE` (`scene/gui/range.cpp:423`).

#### 5.1.5 Accessibility

Role `SPIN_BUTTON`, numeric value/range, step (`step` or 1 when `step <= 0`); actions increment/decrement by that step
and set-value (`scene/gui/range.cpp:97-131`). Subclasses override the role.

#### 5.1.6 Events, ordering and re-entrancy

| Event | Fires when | Args | Programmatic? | Order |
|---|---|---|---|---|
| `value_changed` | stored value differs after `_calc_value` (NaN→NaN does not count) (`scene/gui/range.cpp:172-180`) | new value | yes: any `set_value`, `set_as_ratio`, `value` property, and the `set_value` inside `set_min/max/page`; not `set_value_no_signal` | per owner: virtual `_value_changed` hook first, then the signal, then redraw (`:90-95`); emitted synchronously inside the setter |
| `changed` | min, max, step or page actually change (`:224-279`) | none | yes (programmatic only; no user input changes these) | after the `value_changed` caused by the same setter (`:232-234`, `:249-251`, `:274-276`) |
| both, on `share()` | the joining Range adopts the group (`:346-352`) | value | yes | `changed` then `value_changed`, only on the joining Range, emitted even if it is not in the tree and even if nothing differs |

- Silence rules: owners outside the tree receive nothing (`:137-139`, `:152-154`, `:162-164`); value-only flag
  setters (`allow_*`, `rounded`, `exp_edit`) emit nothing and do not re-clamp.
- Re-entrancy: the fan-out loops iterate the live `owners` HashSet (`scene/gui/range.cpp:135-141`). A handler that
  calls `set_value` re-enters `emit_value_changed` and notifies every owner with the newer value; when the outer loop
  resumes, each remaining owner is notified again, reading `shared->val` at that moment (`:91-92`), so sharers can see
  duplicate events carrying the final value. A handler that calls `share()`/`unshare()` mutates the set being
  iterated (undefined in Godot). Notification order among sharers is HashSet order, i.e. unspecified. luna should
  define: one event per actual change, delivered after the value settles, no mutation of the share group during
  delivery (queue it).
- Nothing in Range is deferred; all events are synchronous inside the setter call.

#### 5.1.7 Incidental vs required

- Required: snapping order (step relative to min → round → clamp to `max - page` → clamp to min), decimal-exact
  snapping, ratio mapping incl. exp mode and the `min == max → 1.0` rule, page semantics, allow_greater/lesser, the two
  events and their order, `set_value_no_signal` refreshing presentation without the event.
- Incidental: `Range` being a Control base class; the shared heap record and owner set (luna: one value component
  referenced by several widgets); `rounded` being per-widget while everything else is shared (keep the observable
  effect: rounding applies only when the widget that sets the value has it on); GDScript `_value_changed` virtual
  (luna: an event subscription).

#### 5.1.8 Oracles

No dedicated `test_range.cpp`. Range behaviour is exercised through SpinBox:
- `tests/scene/test_spin_box.cpp:44` "Line edit and range defaults": value 0, min 0, max 100, step 1, both allow flags
  false.
- `tests/scene/test_spin_box.cpp:59` "Range clamping and allow flags": max 10, set 20 → 10; allow_greater, set 20 →
  20; min 0, set −5 → 0; allow_lesser, set −3 → −3.
- Snapping helpers: `tests/core/math/test_math_funcs.cpp:480` "[Math] snapped" (0.5 step 0.04 → 0.52, −0.5 → −0.48,
  step 0 → identity, negative step), `:315` step_decimals, `:332` range_step_decimals (0 or negative → 16).
Missing coverage to write ourselves: share/unshare fan-out, signal order of `set_min`, `max - page` clamp, out-of-tree
silence, `set_value_no_signal`, exp ratio, r128 decimal snapping.

### 5.2 Slider, HSlider, VSlider

Role: `Slider : Range`, abstract draggable value with a grabber icon (`scene/gui/slider.h:35`). `HSlider`
(`scene/gui/slider.h:116-122`) passes `HORIZONTAL` and sets `size_flags_vertical = 0`; `VSlider`
(`scene/gui/slider.h:124-130`) passes `VERTICAL` and sets `size_flags_horizontal = 0`. Constructor sets
`focus_mode = FOCUS_ALL` (`scene/gui/slider.cpp:494-497`). No child nodes.

**Coverage reference — Godot `Slider`** (declared `scene/gui/slider.h:35` (`: Range`); binds `scene/gui/slider.cpp:451`; reference `doc/classes/Slider.xml`). Abstract base class for sliders.

| Configurable aspect (Godot property) | Type | Default | Bound at `slider.cpp` |
|---|---|---|---|
| `editable` | bool | `true` | 469 |
| `scrollable` | bool | `true` | 470 |
| `tick_count` | int | `0` | 471 |
| `ticks_on_borders` | bool | `false` | 472 |
| `ticks_position` | Slider.TickPosition | `0` | 473 |

Overridden inherited defaults: `focus_mode` = `2`, `step` = `1.0`.

Events (Godot signals; see the prose for firing rules): `drag_ended(value_changed: bool)` (slider.cpp:467); `drag_started()` (slider.cpp:466).

Enumerated options:
- `TickPosition`: `TICK_POSITION_BOTTOM_RIGHT`=0, `TICK_POSITION_TOP_LEFT`=1, `TICK_POSITION_BOTH`=2, `TICK_POSITION_CENTER`=3

| Styleable part (theme item) | Kind | Default (`default_theme.cpp` line: value) | Bound at `slider.cpp` |
|---|---|---|---|
| `center_grabber` | constant | not set in default theme; built-in fallback `0` | 489 |
| `grabber_offset` | constant | not set in default theme; built-in fallback `0` | 490 |
| `tick_offset` | constant | not set in default theme; built-in fallback `0` | 491 |
| `grabber` | icon | set per subclass: HSlider @589: `icons["slider_grabber"]`, VSlider @604: `icons["slider_grabber"]` | 484 |
| `grabber_disabled` | icon | set per subclass: HSlider @591: `icons["slider_grabber_disabled"]`, VSlider @606: `icons["slider_grabber_disabled"]` | 486 |
| `grabber_highlight` | icon | set per subclass: HSlider @590: `icons["slider_grabber_hl"]`, VSlider @605: `icons["slider_grabber_hl"]` | 485 |
| `tick` | icon | set per subclass: HSlider @592: `icons["hslider_tick"]`, VSlider @607: `icons["vslider_tick"]` | 487 |
| `grabber_area` | stylebox | set per subclass: HSlider @586: `style_slider_grabber`, VSlider @601: `style_slider_grabber` | 481 |
| `grabber_area_highlight` | stylebox | set per subclass: HSlider @587: `style_slider_grabber_highlight`, VSlider @602: `style_slider_grabber_highlight` | 482 |
| `slider` | stylebox | set per subclass: HSlider @585: `style_slider`, VSlider @600: `style_slider` | 480 |

**Coverage reference — Godot `HSlider`** (declared `scene/gui/slider.h:116` (`: Slider`); reference `doc/classes/HSlider.xml`). A horizontal slider that goes from left (min) to right (max).

**Coverage reference — Godot `VSlider`** (declared `scene/gui/slider.h:124` (`: Slider`); reference `doc/classes/VSlider.xml`). A vertical slider that goes from bottom (min) to top (max).

Overridden inherited defaults: `size_flags_horizontal` = `0`, `size_flags_vertical` = `1`.

Note: `set_custom_step/get_custom_step` exist in C++ (`scene/gui/slider.cpp:382-388`) but are not bound, so
`custom_step` is not a script property; default `-1` means "use `step`" (`scene/gui/slider.h:59`).

#### 5.2.1 Minimum size (`scene/gui/slider.cpp:39-48`)

Horizontal: `(slider_style.min.w, max(slider_style.min.h, grabber.h))`; vertical:
`(max(slider_style.min.w, grabber.w), slider_style.min.h)`. Default theme: `slider` stylebox content margins 4/4/4/4
(`scene/theme/default_theme.cpp:579`), grabber icon 16×16 (`scene/theme/icons/slider_grabber.svg`) → HSlider
min (8, 16), VSlider min (16, 8). Theme change → `update_minimum_size` + redraw (`scene/gui/slider.cpp:253-256`).

#### 5.2.2 Input (`scene/gui/slider.cpp:50-202`)

Everything is ignored when `editable == false` (`:53-55`).

Mouse:
- LMB press (`:60-87`): records `grab.pos` (x or y), `value_before_dragging = get_as_ratio()`, emits `drag_started`,
  then jumps the value to the click: with `gw/gh` = grabber size (0 when theme constant `center_grabber != 0`; icon is
  `grabber_highlight` if hovered/focused else `grabber`), horizontal ratio `(x - gw/2)/(width - gw)` mirrored to
  `1 - r` under RTL; vertical ratio `1 - (y - gh/2)/(height - gh)`. The jump runs with `set_block_signals(true)`, then
  `_notify_shared_value_changed()` emits `value_changed` to all in-tree sharers **unconditionally** (even if the value
  did not move). `grab.active = true`, `grab.uvalue = ratio`.
- LMB release (`:88-93`): `grab.active = false`; emits `drag_ended(!is_equal_approx(value_before_dragging, ratio))`.
- Motion while `grab.active` (`:111-130`): ratio = `uvalue + motion/areasize`, motion inverted for vertical and for RTL
  horizontal, `areasize = size - grabber_highlight size` (0 when `center_grabber`); returns if `areasize <= 0`.
- Wheel (only if `scrollable`) (`:94-106`): WHEEL_UP → `value + step`, WHEEL_DOWN → `value - step` (uses `step`,
  not custom_step, ignores `factor`); grabs focus first if `_is_focusable()`. Event not accepted.

Keyboard / gamepad (only when event is neither mouse button nor motion) (`:137-201`):

| Action (echo allowed) | Orientation | Effect | Accept |
|---|---|---|---|
| `ui_left` | H only (V returns) | `value -= cs` (RTL: `+=`) | yes |
| `ui_right` | H only | `value += cs` (RTL: `-=`) | yes |
| `ui_up` | V only | `value += cs` | yes |
| `ui_down` | V only | `value -= cs` | yes |
| `ui_home` pressed | both | `value = min` | yes |
| `ui_end` pressed | both | `value = max` | yes |

`cs = custom_step >= 0 ? custom_step : step`. Joypad events only act on `is_action_just_pressed_by_event` and then
enable internal processing: after an initial 0.5 s delay the held direction repeats every 1/20 s until any of the four
actions is released, which resets the delay (`scene/gui/slider.cpp:206-244`, constants `scene/gui/slider.h:63-65`;
the `_MS` suffix is misleading, the values are seconds).

State resets: mouse enter/exit toggle `mouse_inside` + redraw; visibility change or exit tree clears `mouse_inside`
and `grab.active` (`scene/gui/slider.cpp:258-272`). `set_editable` clears `grab.active` and redraws
(`scene/gui/slider.cpp:429-437`). `set_ticks`, `set_ticks_on_borders`, `set_ticks_position` redraw on change
(`:390-427`); `set_scrollable` does nothing else (`:443-445`).

#### 5.2.3 Drawing (`scene/gui/slider.cpp:274-369`)

- `ratio = get_as_ratio()` (NaN → 0). `highlighted = editable && (mouse_inside || has_focus(true))`. Grabber icon:
  `grabber_disabled` if not editable, else `grabber_highlight` if highlighted, else `grabber`. Filled area stylebox:
  `grabber_area_highlight` if highlighted else `grabber_area`.
- Horizontal (`:331-368`): track `slider` drawn at `(0, (h - wh)/2)` size `(w, wh)` with `wh = slider.min.h`;
  `areasize = w - grabber.w` (or `w` if centered), `shift = centered ? -grabber.w/2 : 0`; filled width
  `p = areasize*r + grabber.w/2 + shift` (r mirrored in RTL), filled rect `[0,p]` or `[p,w]` in RTL; grabber at
  `(r*areasize + shift, h/2 - grabber.h/2 + grabber_offset)`.
- Vertical (`:301-330`): mirror on the y axis, value grows upward; filled area from bottom.
- Ticks (only if `tick_count > 1`, `:308-329`, `:345-366`): tick `i` at `i*areasize/(ticks-1) + (grabber/2 - tick/2)
  ± shift`; first/last skipped unless `ticks_on_borders`. Positions: BOTTOM_RIGHT below/right of the track by
  `tick_offset`, TOP_LEFT above/left drawn with a negative-size rect (i.e. flipped), BOTH draws both, CENTER centred on
  the track. Draw order: track → filled area → ticks → grabber.
- Editor-only: ticks_position enum hint "Right,Left,Both,Center" for vertical, "Bottom,Top,Both,Center" for horizontal
  (`scene/gui/slider.cpp:373-380`).

Accessibility role `SLIDER` (`scene/gui/slider.cpp:246-251`).

#### 5.2.4 Events

| Event | Fires when | Args | Programmatic? |
|---|---|---|---|
| `drag_started` | LMB press anywhere on an editable slider, **before** the value jumps (`scene/gui/slider.cpp:70-71`) | none | user only |
| `value_changed` (Range) | on LMB press: always, even if the jump left the value unchanged (`:76-87`); on drag motion, keys, wheel, gamepad repeat: only when the value changes | value | also programmatic (Range rules) |
| `drag_ended` | any LMB release delivered to the slider (`:88-93`), even without a preceding press on it | `value_changed`: `!is_equal_approx(ratio at press, ratio now)` | user only |

User sequence: `drag_started` → `value_changed` (press jump) → `value_changed`* (motion) → `drag_ended(bool)`.
Ordering detail: the press jump runs under `set_block_signals(true)` on this slider only, so other in-tree sharers of
the same value already receive `value_changed` from the inner `set_value`, and then all owners (including them) receive
it again from `_notify_shared_value_changed()` (`scene/gui/slider.cpp:76-87`, `scene/gui/range.h:68`). luna: emit
exactly one "value changed" for the press jump. No deferred emission.

Incidental vs required: H/V subclasses (an orientation flag), the unbound C++ `custom_step` (luna can expose it),
the misnamed gamepad delay constants. Required: click-to-jump with grabber-size compensation, drag by relative motion,
RTL mirroring of horizontal sliders, the key table, gamepad initial delay 0.5 s / repeat 0.05 s, ticks layout,
highlight = hover or visible focus, disabled grabber when not editable.

Oracles: none (no `test_slider.cpp`). Write: min size from theme, click-to-jump ratio incl. RTL and center_grabber,
drag_started/drag_ended(bool) order, unconditional value_changed on press, key table above, wheel step.

### 5.3 ScrollBar, HScrollBar, VScrollBar

Role: `ScrollBar : Range`, scrollbar with optional increment/decrement buttons, page clicks, grabber drag, smooth
scrolling and kinetic touch drag on a foreign "drag node" (`scene/gui/scroll_bar.h:35`). `HScrollBar` sets
`size_flags_vertical = 0`, `VScrollBar` sets `size_flags_horizontal = 0` (`scene/gui/scroll_bar.h:143-155`).
Constructor: `focus_mode = FOCUS_ALL` if the static `focus_by_default` is true, else `FOCUS_ACCESSIBILITY` (3), and
`step = 0` (`scene/gui/scroll_bar.cpp:704-713`); `focus_by_default` defaults false (`scene/gui/scroll_bar.cpp:40`) and
nothing in `scene/` or `editor/` calls `set_can_focus_by_default`. No child nodes.

**Coverage reference — Godot `ScrollBar`** (declared `scene/gui/scroll_bar.h:35` (`: Range`); binds `scene/gui/scroll_bar.cpp:682`; reference `doc/classes/ScrollBar.xml`). Abstract base class for scrollbars.

| Configurable aspect (Godot property) | Type | Default | Bound at `scroll_bar.cpp` |
|---|---|---|---|
| `custom_step` | float | `-1.0` | 688 |

Overridden inherited defaults: `focus_mode` = `3`, `step` = `0.0`.

Events (Godot signals; see the prose for firing rules): `scrolling()` (scroll_bar.cpp:686).

| Styleable part (theme item) | Kind | Default (`default_theme.cpp` line: value) | Bound at `scroll_bar.cpp` |
|---|---|---|---|
| `decrement` | icon | set per subclass: HScrollBar @560: `empty_icon`, VScrollBar @575: `empty_icon` | 699 |
| `decrement_highlight` | icon | set per subclass: HScrollBar @561: `empty_icon`, VScrollBar @576: `empty_icon` | 700 |
| `decrement_pressed` | icon | set per subclass: HScrollBar @562: `empty_icon`, VScrollBar @577: `empty_icon` | 701 |
| `increment` | icon | set per subclass: HScrollBar @557: `empty_icon`, VScrollBar @572: `empty_icon` | 696 |
| `increment_highlight` | icon | set per subclass: HScrollBar @558: `empty_icon`, VScrollBar @573: `empty_icon` | 697 |
| `increment_pressed` | icon | set per subclass: HScrollBar @559: `empty_icon`, VScrollBar @574: `empty_icon` | 698 |
| `grabber` | stylebox | set per subclass: HScrollBar @553: `style_scrollbar_grabber`, VScrollBar @568: `style_scrollbar_grabber` | 692 |
| `grabber_highlight` | stylebox | set per subclass: HScrollBar @554: `style_scrollbar_grabber_highlight`, VScrollBar @569: `style_scrollbar_grabber_highlight` | 693 |
| `grabber_pressed` | stylebox | set per subclass: HScrollBar @555: `style_scrollbar_grabber_pressed`, VScrollBar @570: `style_scrollbar_grabber_pressed` | 694 |
| `scroll` | stylebox | set per subclass: HScrollBar @551: `style_h_scrollbar`, VScrollBar @566: `style_v_scrollbar` | 690 |
| `scroll_focus` | stylebox | set per subclass: HScrollBar @552: `focus`, VScrollBar @567: `focus` | 691 |

**Coverage reference — Godot `HScrollBar`** (declared `scene/gui/scroll_bar.h:136` (`: ScrollBar`); binds `scene/gui/scroll_bar.cpp:723`; reference `doc/classes/HScrollBar.xml`). A horizontal scrollbar that goes from left (min) to right (max).

| Styleable part (theme item) | Kind | Default (`default_theme.cpp` line: value) | Bound at `scroll_bar.cpp` |
|---|---|---|---|
| `padding_bottom` | constant | not set in default theme; built-in fallback `0` | 725 |
| `padding_top` | constant | not set in default theme; built-in fallback `0` | 724 |

**Coverage reference — Godot `VScrollBar`** (declared `scene/gui/scroll_bar.h:147` (`: ScrollBar`); binds `scene/gui/scroll_bar.cpp:718`; reference `doc/classes/VScrollBar.xml`). A vertical scrollbar that goes from top (min) to bottom (max).

Overridden inherited defaults: `size_flags_horizontal` = `0`, `size_flags_vertical` = `1`.

| Styleable part (theme item) | Kind | Default (`default_theme.cpp` line: value) | Bound at `scroll_bar.cpp` |
|---|---|---|---|
| `padding_left` | constant | not set in default theme; built-in fallback `0` | 719 |
| `padding_right` | constant | not set in default theme; built-in fallback `0` | 720 |

Not script-bound (C++ API used by containers): `scroll(amount)`, `scroll_to(pos)`, `set_drag_node(path)`,
`set_drag_node_enabled`, `set_smooth_scroll_enabled`, `PAGE_DIVISOR = 8` (`scene/gui/scroll_bar.h:116-129`). Users:
ScrollContainer forwards `custom_step` and uses `page/PAGE_DIVISOR` for its own wheel/keys
(`scene/gui/scroll_container.cpp:193-226`, `:738-746`), TextEdit forwards smooth scrolling
(`scene/gui/text_edit.cpp:6470-6471`), Tree sets `custom_step = font_height` (`scene/gui/tree.cpp:5213`),
RichTextLabel sets drag node `".."` (`scene/gui/rich_text_label.cpp:8488`).

#### 5.3.1 Geometry (`scene/gui/scroll_bar.cpp:477-552`)

Along the scroll axis (`len` = width for H, height for V):
- `grabber_min = grabber stylebox min size` along the axis (`:477-481`).
- `area = len - scroll.min_size - increment.len - decrement.len - grabber_min` (`:495-517`).
- `grabber_size = (max-min <= 0) ? 0 : page/(max-min)*area + grabber_min` (`:483-493`; note: returns 0, not
  `grabber_min`, for an empty range).
- `grabber_offset = area * get_as_ratio()` (`:519-521`), measured from `decrement.len + scroll.margin(left|top)`.
- Minimum size (V; H is symmetric): `w = max(increment.w, scroll.min.w) + max(padding_left,0) + max(padding_right,0)`,
  `h = increment.h + decrement.h + scroll.min.h + grabber_min` (`:523-552`). Defaults: `scroll` H margins 0/4/0/4,
  V 4/0/4/0, grabber margins 4/4/4/4, empty 0×0 button icons (`scene/theme/default_theme.cpp:541-577`) → both
  bars min (8, 8).

#### 5.3.2 Input (`scene/gui/scroll_bar.cpp:46-258`)

All mouse buttons, motion and pan gestures are accepted (`accept_event`) unconditionally.

| Input | Effect |
|---|---|
| Pan gesture (`:55-82`) | H: uses `delta.x` if non-zero else `delta.y`; V: `delta.y`; scroll by `sign * max(|d|, step)` |
| WHEEL_DOWN / WHEEL_UP press (`:87-97`) | `scroll(±max((page != 0 ? page/8 : (max-min)/16) * factor, step))`; down = positive |
| LMB press on decrement button (`ofs < decrement.len`) (`:114-119`) | `decr_active`, `scroll(-cs)` once |
| LMB press on increment button (`ofs > len - increment.len`) (`:121-126`) | `incr_active`, `scroll(+cs)` once |
| LMB press before grabber (`:128-145`) | page up: target = `clamp(value - (page != 0 ? page : (max-min)/16), min, max-page)`; if already smooth-scrolling, relative to the pending target and always by `page` |
| LMB press on grabber (`:147-153`) | `drag.active`, remember `pos_at_click` (axis offset) and `value_at_click = ratio` |
| LMB press after grabber (`:154-168`) | page down, mirror of page up |
| LMB release (`:170-175`) | clear `incr_active`, `decr_active`, `drag.active`; redraw |
| Motion, dragging (`:181-196`) | `set_as_ratio(value_at_click + (ofs - pos_at_click)/area)`; emit `scrolling` if value changed |
| Motion, not dragging (`:197-222`) | hover zone DECR / INCR / RANGE; redraw on change |
| Mouse exit (`:470-473`) | highlight NONE + redraw |

`cs = custom_step >= 0 ? custom_step : step`. There is **no auto-repeat** for held increment/decrement buttons and no
timer at all: one press = one step. Page clicks with `smooth_scroll_enabled` set `scrolling = true` and enable internal
process; otherwise `scroll_to(target)` immediately. Smooth scrolling moves `500 * delta` units per frame toward the
target and snaps when the remaining distance is smaller (`scene/gui/scroll_bar.cpp:372-389`).

Keyboard (`:225-257`, any pressed event incl. echo, events **not** accepted): `ui_left`/`ui_right` (H only) and
`ui_up`/`ui_down` (V only) scroll by `∓cs` / `±cs`; `ui_home` → `scroll_to(min)`, `ui_end` → `scroll_to(max)`.
Wrong-orientation arrows return early.

`scroll(a)` = `scroll_to(value + a)`; `scroll_to(p)` calls `set_value(p)` and emits `scrolling` iff the value changed
(`is_equal_approx`) (`scene/gui/scroll_bar.cpp:554-564`). So the order per user scroll is `value_changed` →
`scrolling`.

Visibility hidden clears all active flags (`scene/gui/scroll_bar.cpp:462-468`).

#### 5.3.3 Drag node (kinetic touch scrolling) (`scene/gui/scroll_bar.cpp:351-370`, `:574-664`, `:391-459`)

- On enter tree (or `set_drag_node` while in tree) resolves the path to a Control and connects its `gui_input` and a
  one-shot `tree_exiting`.
- LMB press on the drag node: reset speed/accumulators, `drag_node_from = value`, touching only if
  `DisplayServer::is_touchscreen_available()`; then internal process on.
- Motion while touching: `accum -= relative`, `scroll_to(from + accum)` on the bar's axis.
- While touching, internal process samples speed `= (accum - last_accum)/delta` when `time_since_motion` is 0 or
  > 0.1 s. Release with non-zero speed starts deceleration: position advanced by `speed*delta`, speed magnitude
  reduced by `1000*delta` per frame; stops when speed < 0 or position leaves `[0, max - page]` (lower bound is literal
  0, not `min`).
- `set_drag_node_enabled(false)` ignores all drag-node input.

#### 5.3.4 Drawing (`scene/gui/scroll_bar.cpp:269-349`)

Icon state: pressed (`*_active`) > highlight (hover zone) > normal, separately for increment/decrement. Grabber
stylebox: `grabber_pressed` while dragging, `grabber_highlight` when hover zone is RANGE (anywhere between the buttons,
not only over the grabber), else `grabber`. Draw order: decrement icon at (0,0) → `scroll_focus` (if
`has_focus(true)`) **instead of** `scroll` over the area between buttons → increment icon after the area → grabber rect.
Grabber cross-axis: full size minus `max(padding_*, 0)`; along axis: `grabber_offset + decrement.len +
scroll.margin(left|top)`, length `grabber_size`.

Accessibility role `SCROLL_BAR` (`scene/gui/scroll_bar.cpp:262-267`).

#### 5.3.5 Events

| Event | Fires when | Args | Programmatic? |
|---|---|---|---|
| `value_changed` (Range) | any value change | value | yes |
| `scrolling` | after `scroll()`/`scroll_to()` changed the value (`is_equal_approx`) (`scene/gui/scroll_bar.cpp:558-564`), and on grabber drag motion that changed it (`:190-196`) | none | not on `set_value`/`value` property; yes on the C++ `scroll`/`scroll_to` calls, which containers (ScrollContainer wheel/keys, smooth scrolling, kinetic drag node) use |

Order: `value_changed` (inside `set_value`) then `scrolling`. Smooth scrolling and kinetic deceleration emit one pair
per frame from internal process (`:372-459`). Nothing is deferred.

Incidental vs required: H/V subclasses; increment/decrement "buttons" being icons with zero default size (default
theme has no buttons); the drag-node mechanism (signal connection to another node's `gui_input`; luna: the scroll
container owns the kinetic drag); the static `focus_by_default`. Required: geometry formulas (grabber length from page,
min grabber size), hover zones, page click and wheel amounts, smooth-scroll speed, `scrolling` vs `value_changed`
distinction, focus-styled track.

Oracles: no `test_scroll_bar.cpp`. Indirect: `tests/scene/test_scroll_container.cpp:42` (default h/v scroll 0, bars
exist and hidden), `:114` (scroll modes and bar visibility), `:289` (scroll values/setters), `:357`
(`ensure_control_visible`, follow focus). Write own tests for grabber geometry, wheel amount, page clicks, `scrolling`
signal, smooth-scroll convergence.

### 5.4 ProgressBar

Role: `ProgressBar : Range`, stylebox bar with optional centred percentage text and an indeterminate animation
(`scene/gui/progress_bar.h:35`). Constructor: `size_flags_vertical = 0`, `step = 0.01`
(`scene/gui/progress_bar.cpp:292-295`). No children; text is shaped on the fly with a temporary `TextLine`.

**Coverage reference — Godot `ProgressBar`** (declared `scene/gui/progress_bar.h:35` (`: Range`); binds `scene/gui/progress_bar.cpp:261`; reference `doc/classes/ProgressBar.xml`). A control used for visual representation of a percentage.

| Configurable aspect (Godot property) | Type | Default | Bound at `progress_bar.cpp` |
|---|---|---|---|
| `editor_preview_indeterminate` | bool | — | 275 |
| `fill_mode` | int | `0` | 271 |
| `indeterminate` | bool | `false` | 273 |
| `show_percentage` | bool | `true` | 272 |

Enumerated options:
- `FillMode`: `FILL_BEGIN_TO_END`=0, `FILL_END_TO_BEGIN`=1, `FILL_TOP_TO_BOTTOM`=2, `FILL_BOTTOM_TO_TOP`=3

| Styleable part (theme item) | Kind | Default (`default_theme.cpp` line: value) | Bound at `progress_bar.cpp` |
|---|---|---|---|
| `font_color` | color | 446: `control_font_hover_color` = `Color(0.95, 0.95, 0.95, 1)` | 287 |
| `font_outline_color` | color | 447: `Color(0, 0, 0)` = `Color(0, 0, 0, 1)` | 289 |
| `outline_size` | constant | 449: `0` = `0` | 288 |
| `font` | font | 443: `Ref<Font>()` | 285 |
| `font_size` | font_size | 444: `-1` | 286 |
| `background` | stylebox | 440: `make_flat_stylebox(style_disabled_color, 2, 2, 2, 2, 6)` | 282 |
| `fill` | stylebox | 441: `make_flat_stylebox(style_progress_color, 2, 2, 2, 2, 6)` | 283 |

#### 5.4.1 Minimum size (`scene/gui/progress_bar.cpp:40-51`)

`ms = max(background.min, fill.min)`; if `show_percentage`: `ms.h = max(ms.h, background.min.h + TextLine("100%",
font, font_size).height)`; else `ms = max(ms, 1)` per axis. Indeterminate does not change the formula.
Default styleboxes have 2 px content margins (`scene/theme/default_theme.cpp:440-441`).

#### 5.4.2 Determinate drawing (`scene/gui/progress_bar.cpp:69-189`)

1. `background` over the full rect.
2. `r = get_as_ratio()`. Horizontal modes: `mp = fill.min.w`, `p = round(r*(w - mp))`; if `p > 0` draw `fill` of width
   `p + mp`, anchored left, or right at `x = round((1-r)*(w - mp))`. `right_to_left = mode == (rtl ? BEGIN_TO_END :
   END_TO_BEGIN)`, i.e. BEGIN_TO_END follows layout direction. Vertical modes: same with height; TOP_TO_BOTTOM anchored at
   top, BOTTOM_TO_TOP at `round((1-r)*(h - mp))`. Nothing is drawn at `p == 0`.
3. Percentage (if `show_percentage`): ratio = 1 when `max ≈ min`; exp branch when `exp_edit && min >= 0 && value >= 0`
   (log2, value 0 → 0); else linear. The ratio is clamped to [0,1] unless allow_lesser/greater, so text can read e.g.
   "150%". Text `itos(round(ratio*100))` + "%", or locale-formatted number + locale percent sign when
   `is_localizing_numeral_system()`. Position `round(((w,h) - text_size)/2)`; outline first if `outline_size > 0 &&
   font_outline_color.a > 0`, then text in `font_color`.

#### 5.4.3 Indeterminate mode

- `set_indeterminate(b)` (`scene/gui/progress_bar.cpp:225-238`): resets progress, internal processing on iff
  `indeterminate && (!is_part_of_edited_scene() || editor_preview_indeterminate)`, property list refresh,
  min-size update, redraw.
- Process (`:55-60`): when visible in tree, `progress += delta * max(200, max(w,h)/2)` px, redraw.
- Draw (`:72-113`): `fill_size = min(w,h)*2`; in the edited scene without preview the bar is frozen centred
  (`progress = max(w,h)/2 + fill_size/2`). Horizontal: wraps when `progress > w + fill_size` to `0` (LTR) or
  `-fill_size` (RTL); rect `x = progress - fill_size` (LTR) or `w - progress` (RTL), width `fill_size`, full height.
  TOP_TO_BOTTOM: `y = progress - fill_size`, wrap to 0; BOTTOM_TO_TOP: `y = h - progress`, wrap to `-fill_size`.
  The rect is intersected with the control rect. No percentage text is drawn (early return).
- `set_fill_mode` errors on out-of-range, resets progress, redraws (`:201-206`). `set_editor_preview_indeterminate`
  only acts inside the edited scene (`:244-255`). `_validate_property`: show_percentage read-only in editor while
  indeterminate; `editor_preview_indeterminate` hidden when not indeterminate (`:193-199`).
- `set_show_percentage` updates min size + redraw (`:212-219`).

Accessibility role `PROGRESS_INDICATOR` (`:62-67`).

Events: none of its own; only Range `value_changed`/`changed`, all programmatic (no input handling; no `gui_input`
override in `scene/gui/progress_bar.cpp`). Incidental: the indeterminate animation driven by Godot's internal process
notification and the editor-preview flag (luna: an animation time in the component; editor preview only matters for
an editor). Required: fill geometry incl. RTL, percentage text, min size rule, indeterminate motion speed/wrap.

Oracles: none. Write: min size with/without percentage, fill
width at r = 0/0.5/1 incl. RTL, percentage text incl. allow_greater, indeterminate wrap positions after N frames.

### 5.5 TextureProgressBar

Role: `TextureProgressBar : Range`, draws under/progress/over textures with linear, bilinear or radial fill and
optional nine-patch stretching (`scene/gui/texture_progress_bar.h:35`). Constructor: `mouse_filter = PASS`
(`scene/gui/texture_progress_bar.cpp:731-733`). Step stays 1.0. No children.

**Coverage reference — Godot `TextureProgressBar`** (declared `scene/gui/texture_progress_bar.h:35` (`: Range`); binds `scene/gui/texture_progress_bar.cpp:655`; reference `doc/classes/TextureProgressBar.xml`). Texture-based progress bar. Useful for loading screens and life or stamina bars.

| Configurable aspect (Godot property) | Type | Default | Bound at `texture_progress_bar.cpp` |
|---|---|---|---|
| `fill_mode` | int | `0` | 695 |
| `nine_patch_stretch` | bool | `false` | 702 |
| `radial_center_offset` | Vector2 | `Vector2(0, 0)` | 699 |
| `radial_fill_degrees` | float | `360.0` | 698 |
| `radial_initial_angle` | float | `0.0` | 697 |
| `stretch_margin_bottom` | int | `0` | 707 |
| `stretch_margin_left` | int | `0` | 704 |
| `stretch_margin_right` | int | `0` | 706 |
| `stretch_margin_top` | int | `0` | 705 |
| `texture_over` | Texture2D | — | 711 |
| `texture_progress` | Texture2D | — | 712 |
| `texture_progress_offset` | Vector2 | `Vector2(0, 0)` | 713 |
| `texture_under` | Texture2D | — | 710 |
| `tint_over` | Color | `Color(1, 1, 1, 1)` | 717 |
| `tint_progress` | Color | `Color(1, 1, 1, 1)` | 718 |
| `tint_under` | Color | `Color(1, 1, 1, 1)` | 716 |

Overridden inherited defaults: `mouse_filter` = `1`, `size_flags_vertical` = `1`, `step` = `1.0`.

Enumerated options:
- `FillMode`: `FILL_LEFT_TO_RIGHT`=0, `FILL_RIGHT_TO_LEFT`=1, `FILL_TOP_TO_BOTTOM`=2, `FILL_BOTTOM_TO_TOP`=3, `FILL_CLOCKWISE`=4, `FILL_COUNTER_CLOCKWISE`=5, `FILL_BILINEAR_LEFT_AND_RIGHT`=6, `FILL_BILINEAR_TOP_AND_BOTTOM`=7, `FILL_CLOCKWISE_AND_COUNTER_CLOCKWISE`=8

Operations (Godot methods, 2): `get_stretch_margin(margin) const`, `set_stretch_margin(margin, value)`.

#### 5.5.1 Properties and invalidation

- Texture setters disconnect the old texture's `changed`, connect the new one (reference-counted connection so one
  texture can sit in several slots), then `update_minimum_size` + redraw (`scene/gui/texture_progress_bar.cpp:165-185`).
- `set_stretch_margin(side, px)`: index-checked, redraw + min size (`:55-65`); `set_nine_patch_stretch`: redraw, min
  size, property-list refresh (`:72-81`).
- `set_radial_initial_angle(a)`: non-finite → error, unchanged; outside [0, 360] → `fposmodp(a, 360)`; exactly 360 is
  kept (`:597-610`). `set_fill_degrees(a)`: clamped to [0, 360] (`:616-625`). Tints, progress offset, center offset:
  redraw on change (`:113-163`, `:631-638`). `set_fill_mode`: index-checked, redraw + property-list refresh
  (`:581-591`).
- Editor: `stretch_margin_*` hidden unless nine-patch; `radial_*` hidden unless a radial mode (`:644-653`).

#### 5.5.2 Minimum size (`scene/gui/texture_progress_bar.cpp:87-103`)

Nine-patch: `(margin_left + margin_right, margin_top + margin_bottom)` (textures ignored). Otherwise
`max((1,1), under.size, progress.size, over.size)`.

#### 5.5.3 Drawing (`scene/gui/texture_progress_bar.cpp:445-577`)

Order: `under` (tint_under) → `progress` (tint_progress) → editor reference cross for radial modes → `over`
(tint_over). Without nine-patch `under`/`over` are drawn at (0,0) at native size; with nine-patch they fill the control
via `draw_nine_patch_stretched(tex, mode, 1.0, tint)`. Fill never mirrors for RTL. `r = get_as_ratio()`, `s =
progress.size`, offset `o = texture_progress_offset` (applied to progress only).

| Mode | Destination region (source region identical without `o`) |
|---|---|
| LEFT_TO_RIGHT | `(o, (s.x*r, s.y))` |
| RIGHT_TO_LEFT | `(o + (s.x - s.x*r, 0), (s.x*r, s.y))` |
| TOP_TO_BOTTOM | `(o, (s.x, s.y*r))` |
| BOTTOM_TO_TOP | `(o + (0, s.y - s.y*r), (s.x, s.y*r))` |
| BILINEAR_LEFT_AND_RIGHT | centred horizontally: `x = s.x/2 - s.x*r/2`, width `s.x*r` |
| BILINEAR_TOP_AND_BOTTOM | centred vertically |
| CLOCKWISE / COUNTER_CLOCKWISE / CLOCKWISE_AND_COUNTER_CLOCKWISE | radial polygon, below |

Radial (`:482-536`): `s` becomes `get_size()` under nine-patch (radial modes never use the nine-patch path, `:455-457`).
`val = r * fill_degrees/360`. `val == 1` → full texture rect. `val == 0` → nothing. Otherwise: `start =
initial_angle/360` (CW_AND_CCW: `start - val/2`), `end = start ± val` (CCW: minus); points at `from`, every
`floor(from*4+0.5)*0.25 + 0.125 + k*0.25 < to` (the square's corners), and `to`; each turned into a UV by
`unit_val_to_uv` (angle `val*TAU - PI/2`, i.e. 0 = up and increasing clockwise on screen, ray from the relative center
clipped to the unit square, `:187-249`); duplicate UVs dropped; if ≥ 2 points remain, the center point is appended and
one `draw_polygon(points, [tint_progress], uvs, progress)` fan is emitted. Relative center =
`(s/2 + radial_center_offset)/s` clamped to [0,1] (`:251-261`). Editor cross: 2 px lines ±8 px, `Color(0.9, 0.5,
0.5)` at the center (`:551-567`).

Nine-patch partial fill (`draw_nine_patch_stretched`, `:263-434`): along the fill axis the texture is split into
first/middle/last sections from the stretch margins; for ratio < 1 the filled destination length is `total*r`, the
first section shrinks to `min(first, filled)`, the last section shrinks by `total - filled`, and the middle section's
source length scales with the filled middle; RIGHT_TO_LEFT/BOTTOM_TO_TOP swap first/last and anchor at the far end;
bilinear modes shrink both ends by `(total - filled)/2` and recentre the source window. Result is one
`canvas_item_add_nine_patch` with `NINE_PATCH_STRETCH` on both axes, `draw_center = true`, modulate = tint; the
progress texture is offset by `texture_progress_offset` (`:427-433`).

Accessibility role `PROGRESS_INDICATOR` (`:438-443`).

Events: none of its own (no input handling; `mouse_filter = PASS` so clicks reach the parent). Incidental: textures
re-shaping via resource `changed` connections (luna: asset change notifications), the editor reference cross.
Required: all nine fill modes, radial geometry, nine-patch partial fill, tints, offsets, min size.

#### 5.5.4 Oracles

`tests/scene/test_texture_progress_bar.cpp:39` "[SceneTree][TextureProgressBar]":
- SUBCASE `:42` wrap of `set_radial_initial_angle`: 0 → 0, 360 → 360, 30.5 → 30.5, −30.5 → 329.5, 36030.5 → 30.5,
  −36030.5 → 329.5.
- SUBCASE `:62` non-finite rejected: after 30.5, setting +INF, −INF, NaN, −NaN leaves 30.5 (with error printed).
No drawing tests; write geometry tests for each fill mode and the radial point list.

### 5.6 SpinBox and SpinBoxLineEdit

Role: `SpinBox : Range`, numeric field = internal `SpinBoxLineEdit` + self-drawn up/down buttons + repeat `Timer`
(`scene/gui/spin_box.h:49`). `size_flags_vertical = 1` default per doc, `step = 1.0`.

**Coverage reference — Godot `SpinBox`** (declared `scene/gui/spin_box.h:49` (`: Range`); binds `scene/gui/spin_box.cpp:665`; reference `doc/classes/SpinBox.xml`). An input field for numbers.

| Configurable aspect (Godot property) | Type | Default | Bound at `spin_box.cpp` |
|---|---|---|---|
| `alignment` | HorizontalAlignment | `0` | 685 |
| `custom_arrow_round` | bool | `false` | 691 |
| `custom_arrow_step` | float | `0.0` | 690 |
| `editable` | bool | `true` | 686 |
| `prefix` | String | `""` | 688 |
| `select_all_on_focus` | bool | `false` | 692 |
| `suffix` | String | `""` | 689 |
| `update_on_text_changed` | bool | `false` | 687 |

Overridden inherited defaults: `size_flags_vertical` = `1`, `step` = `1.0`.

| Styleable part (theme item) | Kind | Default (`default_theme.cpp` line: value) | Bound at `spin_box.cpp` |
|---|---|---|---|
| `down_disabled_icon_modulate` | color | 641: `control_font_disabled_color` = `Color(0.875, 0.875, 0.875, 0.5)` | 727 |
| `down_hover_icon_modulate` | color | 639: `control_font_hover_color` = `Color(0.95, 0.95, 0.95, 1)` | 725 |
| `down_icon_modulate` | color | 638: `control_font_color` = `Color(0.875, 0.875, 0.875, 1)` | 724 |
| `down_pressed_icon_modulate` | color | 640: `control_font_hover_color` = `Color(0.95, 0.95, 0.95, 1)` | 726 |
| `up_disabled_icon_modulate` | color | 637: `control_font_disabled_color` = `Color(0.875, 0.875, 0.875, 0.5)` | 723 |
| `up_hover_icon_modulate` | color | 635: `control_font_hover_color` = `Color(0.95, 0.95, 0.95, 1)` | 721 |
| `up_icon_modulate` | color | 634: `control_font_color` = `Color(0.875, 0.875, 0.875, 1)` | 720 |
| `up_pressed_icon_modulate` | color | 636: `control_font_hover_color` = `Color(0.95, 0.95, 0.95, 1)` | 722 |
| `buttons_vertical_separation` | constant | 646: `0` = `0` | 694 |
| `buttons_width` | constant | 648: `16` = `16` | 696 |
| `field_and_buttons_separation` | constant | 647: `2` = `2` | 695 |
| `set_min_buttons_width_from_icons` | constant | 650: `1` = `1` | 698 |
| `down` | icon | 620: `icons["value_down"]` | 706 |
| `down_disabled` | icon | 623: `icons["value_down"]` | 709 |
| `down_hover` | icon | 621: `icons["value_down"]` | 707 |
| `down_pressed` | icon | 622: `icons["value_down"]` | 708 |
| `up` | icon | 616: `icons["value_up"]` | 702 |
| `up_disabled` | icon | 619: `icons["value_up"]` | 705 |
| `up_hover` | icon | 617: `icons["value_up"]` | 703 |
| `up_pressed` | icon | 618: `icons["value_up"]` | 704 |
| `updown` | icon | 615: `empty_icon` | 700 |
| `down_background` | stylebox | 629: `make_empty_stylebox()` | 715 |
| `down_background_disabled` | stylebox | 632: `make_empty_stylebox()` | 718 |
| `down_background_hovered` | stylebox | 630: `button_hover` | 716 |
| `down_background_pressed` | stylebox | 631: `button_pressed` | 717 |
| `field_and_buttons_separator` | stylebox | 643: `make_empty_stylebox()` | 729 |
| `up_background` | stylebox | 625: `make_empty_stylebox()` | 711 |
| `up_background_disabled` | stylebox | 628: `make_empty_stylebox()` | 714 |
| `up_background_hovered` | stylebox | 626: `button_hover` | 712 |
| `up_background_pressed` | stylebox | 627: `button_pressed` | 713 |
| `up_down_buttons_separator` | stylebox | 644: `make_empty_stylebox()` | 730 |

Operations (Godot methods, 2): `apply()`, `get_line_edit()`.

#### 5.6.1 Internal children (`scene/gui/spin_box.cpp:735-753`)

- `SpinBoxLineEdit` (`LineEdit` subclass, `scene/gui/spin_box.h:37-47`) added with `INTERNAL_MODE_FRONT`; emoji menu
  off, `use_parent_material`, theme type variation `"SpinBoxInnerLineEdit"` (not defined in the default theme, so it
  resolves to `LineEdit` items), full-rect anchors, `mouse_filter = PASS`, left alignment. Its right offset is set to
  `-buttons_block_width` by `_compute_sizes` (`:404-408`); in RTL the Control layout mirrors the rect so the field sits
  right of the buttons (`scene/gui/control.cpp:2201-2202`).
- Connections: `text_submitted` → `_text_submitted` (deferred), `editing_toggled` → `_line_edit_editing_toggled`
  (deferred), `gui_input` → `_line_edit_input` (swallows events while drag-adjusting, `:198-202`).
- `SpinBoxLineEdit` adds accessibility: role SPIN_BUTTON with the parent's value/range/step, increment/decrement
  actions (step or 1), and takes its accessible name from the SpinBox (`scene/gui/spin_box.cpp:41-91`).
- `Timer` child (INTERNAL_MODE_FRONT) → `_range_click_timeout`.
- `get_line_edit()` returns the inner field (`:194-196`). Focus lives on the LineEdit; SpinBox itself keeps Control's
  default focus mode.

Delegated properties: `alignment` → LineEdit horizontal alignment, `editable` → LineEdit editable (+ redraw),
`select_all_on_focus` → LineEdit (`scene/gui/spin_box.cpp:553-620`). `exp_edit` is hidden (`:659-663`).

#### 5.6.2 Layout and minimum size

`_compute_sizes` (`scene/gui/spin_box.cpp:393-422`), run on ENTER_TREE and every DRAW:
- `wanted = buttons_width + field_and_buttons_separation`; `icon_enforced = widest of the 9 button icons (incl.
  deprecated updown) + field_and_buttons_separation`; `w = (set_min_buttons_width_from_icons || buttons_width < 0) ?
  max(icon_enforced, wanted) : wanted`. Default: 16 + 2 = 18, icons 16 wide → 18
  (`scene/theme/default_theme.cpp:646-650`, `scene/theme/icons/value_up.svg` 16×8).
- `buttons_width = w - separation`; `vsep = clamp(buttons_vertical_separation, 0, h)`; `buttons_left = rtl ? 0 : W -
  buttons_width`; `up_h = (h - vsep)/2` (integer), `down_h = h - up_h - vsep`, `second_top = h - down_h`; separator
  between buttons at `y = up_h`; field/buttons separator at `rtl ? buttons_width : W - w`, width = separation.
- `get_minimum_size() = line_edit.get_bound_minimum_size() + (buttons_block_width, 0)` (`:93-97`); the cached block
  width is only refreshed by `_compute_sizes`. Theme change defers `update_minimum_size` on SpinBox and LineEdit
  (`:539-545`).

#### 5.6.3 Text formatting (`_update_text`, `scene/gui/spin_box.cpp:99-125`)

`String::num(value, range_step_decimals(step))` (step 1 → 0 decimals, step 0 → up to 16; `core/math/math_funcs.cpp:87-92`),
locale-formatted if numeral localisation is on. With `only_if_value_changed` it returns when the formatted number equals
the last one. When the LineEdit is **not** editing: `prefix + " " + value` and `value + " " + suffix` (each only when
non-empty). Special case: while typing with `update_on_text_changed` and the current text has no `.`/`,`, the text is
`String::num(value, 0)`. Written with `set_text_with_selection` (keeps caret/selection). Called on ENTER_TREE, every
DRAW (`only_if_value_changed`), prefix/suffix change, after submit.

#### 5.6.4 Submitting typed text (`_text_submitted`, `scene/gui/spin_box.cpp:127-178`)

1. Empty string → ignore.
2. If `update_on_text_changed`: `,` → `.`; a trailing `.` (without leading `.`) → wait (return); a leading `.` → text
   becomes `"0."` with caret at end, return.
3. `;` → `,`; `TranslationServer::parse_number(text, locale)`; strip `prefix + " "` and `" " + suffix`.
4. `Expression::parse`; on error retry with the original string (commas may be argument separators); second failure →
   `_update_text()` (revert) and return.
5. `execute(Array(), nullptr, show_error=false, const_calls_only=true)`; non-NIL result → `set_value(result)` (normal
   Range snapping/clamping); then `_update_text()`.
`apply()` = `_text_submitted(line_edit.text)` (`:622-624`).

`update_on_text_changed = true` connects LineEdit `text_changed` (deferred) to `_text_changed`, which sets
`accepted = false`, submits, and restores the caret column (`:180-192`, `:587-599`).

Editing toggled (`:370-391`): on enter, re-format without prefix/suffix and restore the caret; re-select all if
`select_all_on_focus` and LMB is not held. On exit: `accepted = true`; if `ui_cancel` is pressed or the text is empty →
revert; else strip a trailing `.`/`,`, `_update_text(true)`, then submit.

#### 5.6.5 Mouse interaction (`SpinBox::gui_input`, `scene/gui/spin_box.cpp:262-368`)

Ignored entirely when not editable. Button rects: up `(buttons_left, 0, buttons_width, up_h)`, down `(buttons_left,
second_top, buttons_width, down_h)`. SpinBox receives mouse events that the LineEdit passes through (PASS filter) or
that land outside the field (the button column).

| Event | Effect |
|---|---|
| LMB press | `accepted = true`; LineEdit `grab_focus(true)` (hidden focus); if on a button `_arrow_clicked(up)`; set pressed state; start timer 0.6 s one-shot; `drag.allowed = true`, capture position |
| Timer timeout (`:204-227`) | if LMB still held and not dragging: click the button under the mouse (if any); first timeout switches the timer to 0.075 s repeating; LMB up → stop |
| RMB press | LineEdit `grab_focus(true)`; on up button → `value = max`, on down → `value = min` |
| Wheel up/down | only while the LineEdit is editing: `value ± step * factor`, accepted |
| LMB release | clear pressed state, stop timer, leave drag mode (mouse warped back to capture point, hidden→visible), `drag.allowed = false`, LineEdit `clear_pending_select_all_on_focus()` |
| Motion | update hover flags, redraw on change |
| Motion with LMB, drag allowed, moved > 2 px | mouse mode CAPTURED, `drag.enabled`, `base = value`, `diff_y = 0` |
| Motion while drag.enabled | `diff_y += relative.y`; `value = clamp(base + step * (-0.01 * |diff_y|^1.8 * sign(diff_y)), min, max)` (moving up increases) |

`_arrow_clicked(up)` (`:238-252`): `arrow_step = custom_arrow_step != 0 ? custom_arrow_step : step`. Without
`custom_arrow_round`: `value ± arrow_step`. With it: `arrow_step = snapped(arrow_step, step)`; first snap the current
value to the arrow grid (`_calc_value(value, arrow_step)`); if that does not move in the requested direction, snap
`value ± arrow_step` instead.

Keyboard: SpinBox adds no key bindings; `ui_up`/`ui_down` inside the LineEdit move the caret to start/end
(`scene/gui/line_edit.cpp:1033-1043`). Enter submits via LineEdit `text_submitted`; Escape (`ui_cancel`) reverts on
editing exit.

Resets: mouse exit clears hover (`:254-260`); visibility change clears `drag.allowed` and, like exit tree, leaves drag
mode (`:528-533`).

#### 5.6.6 Button states and drawing (`scene/gui/spin_box.cpp:440-512`, `:642-657`)

- Disabled per button: up when `value == max && !allow_greater`, down when `value == min && !allow_lesser` (compares to
  `max`, not `max - page`). Recomputed in the `_value_changed` override (before the signal), on `changed` (connected at
  READY), on ENTER_TREE (`:518-526`, `:642-657`).
- Per button state priority: disabled (button disabled or SpinBox not editable) > pressed (not while drag-adjusting) >
  hovered (not while drag-adjusting) > normal; each state selects icon, background stylebox and icon modulate
  (`up`/`up_hover`/`up_pressed`/`up_disabled`, `up_background[_hovered|_pressed|_disabled]`,
  `up_[hover_|pressed_|disabled_]icon_modulate`, same for down).
- Draw order: `_update_text(true)` → `_compute_sizes()` → `up_down_buttons_separator` (between buttons, height `vsep`)
  → `field_and_buttons_separator` → up background → down background → icons centred in each button rect. Legacy: if the
  deprecated `updown` icon has non-zero size, it is drawn centred over the whole button column and the arrows are
  skipped (`:499-507`, assigned flag set on theme change `:541`).
- Translation change / layout direction change → redraw (`:535-549`).

#### 5.6.7 Events, deferral and re-entrancy

SpinBox has no signals of its own; observers use Range `value_changed`/`changed` and the inner LineEdit's signals.

| Path | When `value_changed` fires | Timing |
|---|---|---|
| `set_value` / property | immediately | synchronous |
| Arrow click (press, timer repeat), RMB min/max, wheel, drag-adjust | immediately in `gui_input` / timer timeout | synchronous with the input event (timer: first repeat 0.6 s after press, then every 0.075 s) |
| Enter in the field | LineEdit `text_submitted` → `_text_submitted` is connected **deferred** (`scene/gui/spin_box.cpp:746`) | at the end of the frame (message-queue flush), not inside the key event |
| Focus loss / editing end | `editing_toggled(false)` is connected **deferred** (`:747`) | end of frame; the handler checks `Input.is_action_pressed("ui_cancel")` at that later time to decide revert vs commit (`:383`) |
| Typing with `update_on_text_changed` | `text_changed` connected **deferred** (`:595`) | end of frame per keystroke |
| `apply()` | synchronous | immediate |

- Before the signal, the `_value_changed` override refreshes the button disabled states (`:642-645`), so a
  `value_changed` handler already sees the correct button state.
- The text is not rewritten inside `set_value`; it is rewritten on the next draw by `_update_text(true)` (`:443`), or
  explicitly after submit. A handler reading `get_line_edit().text` during `value_changed` may see the old text.
- Re-entrancy: `_text_submitted` calls `set_value` then `_update_text` (`:173-177`); a `value_changed` handler that
  calls `set_value` again is fine (text is rewritten from the final value). `_text_changed` resubmits the text and
  then restores the caret (`:180-192`), so during typing value and text are kept in lock-step one frame late.
- luna should treat the deferral as incidental (it exists because Godot's LineEdit emits during its own input
  handling) but keep the observable rule: committing text updates the value once, after the editing event, and
  Escape reverts.

#### 5.6.8 Incidental vs required

- Incidental: SpinBox as a Range subclass owning a child `LineEdit` subclass and a child `Timer` node; the
  `SpinBoxInnerLineEdit` theme variation; deferred signal plumbing; the deprecated `updown` icon path; the
  `SpinBoxLineEdit` accessibility proxy (luna: one accessibility node for the composite widget).
- Required: text format (step decimals, prefix/suffix with single spaces, hidden while editing), expression
  evaluation with locale number parsing and the comma/semicolon rules, arrow click and hold-repeat timings, custom
  arrow step and arrow rounding, RMB to min/max, wheel only while editing, vertical drag-adjust curve with pointer
  capture and warp-back, per-button four-state styling, button disabled at the limits, layout of the button column
  incl. RTL, min size = field min + button column.

#### 5.6.9 Oracles (`tests/scene/test_spin_box.cpp`)

| Test | Line | Checks |
|---|---|---|
| Line edit and range defaults | 44 | inner LineEdit exists; value 0, min 0, max 100, step 1; allow flags false |
| Range clamping and allow flags | 59 | 20 → 10 at max 10; allow_greater keeps 20; −5 → 0; allow_lesser keeps −3 |
| Prefix and suffix in line edit text | 81 | prefix "px", suffix "deg", value 42, in tree after `process(0)`: text contains both (expected exact text "px 42 deg") |
| Delegation to inner line edit | 101 | alignment RIGHT round-trips; editable false/true; select_all_on_focus |
| update_on_text_changed toggle | 118 | default false; set true/false round-trips |
| apply parses expression | 131 | max 1000, text "10+5", `apply()` → 15; invalid text leaves value unchanged |
| Custom arrow step and round getters | 148 | 2.5 round-trips; rounding flag round-trips |
| Combined minimum size in tree | 162 | combined min size width > 0 and height > 0 |

Missing: arrow click/timer repeat, drag-adjust curve, button disabled states, RTL button placement.

### 5.7 VirtualJoystick

Role: `VirtualJoystick : Control`, on-screen touch stick that feeds four input actions (`scene/gui/virtual_joystick.h:35`).
No constructor overrides (focus none, mouse filter STOP). No children.

**Coverage reference — Godot `VirtualJoystick`** (declared `scene/gui/virtual_joystick.h:35` (`: Control`); binds `scene/gui/virtual_joystick.cpp:196`; reference `doc/classes/VirtualJoystick.xml`). A virtual joystick control for touchscreen devices.

| Configurable aspect (Godot property) | Type | Default | Bound at `virtual_joystick.cpp` |
|---|---|---|---|
| `action_down` | StringName | `&"ui_down"` | 241 |
| `action_left` | StringName | `&"ui_left"` | 238 |
| `action_right` | StringName | `&"ui_right"` | 239 |
| `action_up` | StringName | `&"ui_up"` | 240 |
| `clampzone_ratio` | float | `1.0` | 235 |
| `deadzone_ratio` | float | `0.0` | 234 |
| `initial_offset_ratio` | Vector2 | `Vector2(0.5, 0.5)` | 236 |
| `joystick_mode` | VirtualJoystick.JoystickMode | `0` | 230 |
| `joystick_size` | float | `100.0` | 232 |
| `tip_size` | float | `50.0` | 233 |
| `visibility_mode` | VirtualJoystick.VisibilityMode | `0` | 243 |

Events (Godot signals; see the prose for firing rules): `flick_canceled()` (virtual_joystick.cpp:249); `flicked(input_vector: Vector2)` (virtual_joystick.cpp:248); `pressed()` (virtual_joystick.cpp:245); `released(input_vector: Vector2)` (virtual_joystick.cpp:247); `tapped()` (virtual_joystick.cpp:246).

Enumerated options:
- `JoystickMode`: `JOYSTICK_FIXED`=0, `JOYSTICK_DYNAMIC`=1, `JOYSTICK_FOLLOWING`=2
- `VisibilityMode`: `VISIBILITY_ALWAYS`=0, `VISIBILITY_WHEN_TOUCHED`=1

| Styleable part (theme item) | Kind | Default (`default_theme.cpp` line: value) | Bound at `virtual_joystick.cpp` |
|---|---|---|---|
| `normal_joystick` | stylebox | 679: `style_joystick` | 257 |
| `normal_tip` | stylebox | 680: `style_joystick_tip` | 258 |
| `pressed_joystick` | stylebox | 681: `style_joystick` | 259 |
| `pressed_tip` | stylebox | 682: `style_joystick_tip` | 260 |

#### 5.7.1 State and geometry

- `joystick_pos` (base centre) and `tip_pos`; both reset to `size * initial_offset_ratio` on ENTER_TREE and on `_reset`
  (`scene/gui/virtual_joystick.cpp:90-93`, `:170-194`). RESIZED → `_reset` (`:95-97`). `set_joystick_size`,
  `set_tip_size`, `set_initial_offset_ratio` → `_reset` on change (`:267-319`); `set_deadzone_ratio` and
  `set_clampzone_ratio` only redraw in the editor (`:291-307`); mode/action/visibility setters store only
  (`:325-367`; changing `visibility_mode` does not redraw).
- `get_joystick_position()` returns the base centre (`:263-265`).

#### 5.7.2 Input (`scene/gui/virtual_joystick.cpp:38-74`) — touch only

Only `InputEventScreenTouch` / `InputEventScreenDrag` are handled (mouse works only through touch emulation).

| Event | Condition | Effect / signals |
|---|---|---|
| Touch press | no active touch, point inside control; FIXED additionally requires the point inside the base rect (`joystick_pos ± size/2`) | DYNAMIC/FOLLOWING move the base to the touch; emit `pressed`; remember `touch_index`; `_update_joystick(pos)` |
| Drag with the tracked index | — | `has_moved = true`; `_update_joystick(pos)` |
| Touch release with the tracked index | — | emit `released(input_vector)`; then `tapped` if not flick-canceled and never moved, else `flicked(input_vector)` if `has_input && has_moved`; `_reset()` |

`_update_joystick(p)` (`:101-140`): `clamp_r = joystick_size * 0.5 * clampzone_ratio`; FOLLOWING drags the base so
the tip stays on the clamp circle when `|offset| > clamp_r` and `p` is inside the control; offset clamped to `clamp_r`;
`tip_pos = base + offset`; if `|offset| > deadzone_ratio*clamp_r`: `input_vector = dir * inverse_lerp(dead_r, clamp_r,
len)`, else zero. Entering the deadzone after having input emits `flick_canceled` once (re-armed when input returns).
Then `_handle_input_actions` and redraw.

`_handle_input_actions` (`:142-168`): releases an action whose direction no longer applies, then
`Input::action_press(action_left, -x)` / `action_right, x` / `action_up, -y` / `action_down, y` with strength =
component magnitude. `_reset` releases all four pressed actions unless in the editor (`:181-191`).

#### 5.7.3 Drawing (`scene/gui/virtual_joystick.cpp:78-88`)

Skipped at runtime when `visibility_mode == WHEN_TOUCHED` and not pressed (always drawn in editor). Base stylebox
(`pressed_joystick` / `normal_joystick`) in a square of `joystick_size` centred at `joystick_pos`, then tip stylebox
(`pressed_tip` / `normal_tip`) in a square of `tip_size` centred at `tip_pos`. Default styles: round flat boxes, the
base drawn as a 4 px border only (`draw_center = false`), tip filled (`scene/theme/default_theme.cpp:674-682`).

#### 5.7.4 Events

All user-only (touch); none fire on property changes. All synchronous inside `gui_input`.

| Event | When | Args | Order |
|---|---|---|---|
| `pressed` | accepted touch press (FIXED: inside base circle's square; others: anywhere in the control) | none | before the first `_update_joystick`, so before any action press and before a possible `flick_canceled` |
| `flick_canceled` | stick re-enters the deadzone after having had input during this touch; once per entry | none | during a drag update, before the action state for that update is applied |
| `released` | release of the tracked touch | `input_vector` (last value, deadzone-scaled) | first on release |
| `tapped` | after `released` when the touch never moved and is not flick-canceled | none | second |
| `flicked` | after `released` when it moved and the stick is outside the deadzone | `input_vector` | second (exclusive with `tapped`) |

Side effects that observers see as input: `Input.action_press/action_release` on the four actions with analog
strength during every update, and release of all four on `_reset` (release, resize, size/offset property changes)
(`scene/gui/virtual_joystick.cpp:142-194`). Note the release order: `released`/`tapped`/`flicked` fire **before**
`_reset` releases the actions (`:57-65`), so handlers still see the actions pressed.

Incidental vs required: being a Control node; using the global `Input` singleton to inject actions (luna: write to its
action-state resource). Required: three modes, deadzone/clamp maths, single tracked touch index, event sequence,
analog action strengths, visibility-when-touched.

Oracles: none. Write: deadzone/clamp maths, FIXED hit test, FOLLOWING base drag, signal sequences (tap, flick, flick
canceled), action strengths.

### 5.8 ViewPanner (RefCounted helper, no api file)

Role: `ViewPanner : RefCounted`, shared pan/zoom input interpreter that a Control feeds from `gui_input`; results go
to two callbacks (`scene/gui/view_panner.h:39-112`). Used by `GraphEdit` (`scene/gui/graph_edit.cpp:1986`, `:3184-3193`),
the runtime node selector (`scene/debugger/runtime_node_select.cpp:97-106`, `:334`) and many 2D editors
(`editor/scene/canvas_item_editor_plugin.cpp` etc.).

API (C++ only, not script-bound):

| Member | Default | Meaning |
|---|---|---|
| `set_callbacks(pan(Vector2 delta, Ref<InputEvent>), zoom(float factor, Vector2 origin, Ref<InputEvent>))` | — | `scene/gui/view_panner.cpp:201-204` |
| `control_scheme` | `SCROLL_ZOOMS` (0); `SCROLL_PANS` = 1 | wheel zooms or pans (`view_panner.h:43-46`, `:88`) |
| `pan_axis` | `PAN_AXIS_BOTH` | `HORIZONTAL`/`VERTICAL` fold both wheel axes onto one |
| `scroll_speed` | 32 | pan px per wheel notch; `<= 0` rejected (`view_panner.cpp:223-226`) |
| `scroll_zoom_factor` | 1.1 | `<= 1.0` rejected (`view_panner.cpp:228-231`); GraphEdit forwards `zoom_step` (`graph_edit.cpp:2477`) |
| `zoom_style` | `ZOOM_VERTICAL` | axis used by Ctrl+MMB drag zoom |
| `enable_rmb` | false | RMB drag pans |
| `simple_panning_enabled` | false | pan shortcut alone starts panning (no LMB needed) |
| `force_drag` | false | LMB drag always pans |
| `pan_view_shortcut` | Space (`view_panner.cpp:259-263`) | hold-to-pan key |
| `setup(scheme, shortcut, simple)` | — | sets the three (`view_panner.cpp:241-245`) |
| `setup_warped_panning(owner, allowed)` | none | when set, drag-pan deltas pass through `Viewport::wrap_mouse_in_rect` (`view_panner.cpp:123-128`) |
| `is_panning()` | — | `drag_type == PAN || pan_key_pressed` (`view_panner.cpp:251-253`) |
| `release_pan_key()` | — | clears key + PAN drag; GraphEdit calls it on focus exit (`graph_edit.cpp:3193`) |
| `gui_input(ev, canvas_rect)` → bool | — | true = consumed; caller should stop processing (`graph_edit.cpp:1986-1988`) |

`gui_input` rules (`scene/gui/view_panner.cpp:38-192`):

| Input | SCROLL_ZOOMS | SCROLL_PANS |
|---|---|---|
| Wheel up/down (pressed only) | no modifier: zoom `×1.1` (up) / `÷1.1` (down) at mouse pos; Ctrl: pan; Shift alone: falls through (not consumed by zoom) | Ctrl: zoom; else pan |
| Wheel left/right | Ctrl: pan; otherwise falls through | pan |
| Pan delta | `-(scroll_vec * factor) * scroll_speed`, with Shift swapping x/y when axis BOTH | same |

- Note: a `zoom_factor` derived from the event `factor` is computed but unused; zoom is always exactly
  `scroll_zoom_factor` per event (`:49-52`, `:81-84`).
- After wheel handling: Alt held → return false (`:90-93`). Any other mouse button event resets `drag_type = NONE`
  (`:95`). Ctrl+MMB press → `DRAG_TYPE_ZOOM` at the press position, consumed (`:97-105`). Drag-pan buttons: MMB, RMB if
  `enable_rmb`, LMB while `is_panning()` unless `simple_panning`, LMB if `force_drag`; press → `DRAG_TYPE_PAN`;
  consumed except LMB release (`:107-117`).
- Motion: PAN → `pan(relative)` (or warped); ZOOM → `zoom(1 + d * scroll_zoom_factor * -0.01, drag_zoom_position)`
  with `d = relative.y` (vertical) or `-relative.x` (horizontal) (`:120-141`).
- Magnify gesture → `zoom(factor, position)` (`:143-148`). Pan gesture: Ctrl → zoom `1.02` or `1/1.02` by sign of
  `delta.x - delta.y` (0 → consumed, no call); else `pan(-delta * scroll_speed)` but **returns false** (falls through)
  (`:150-164`).
- Screen drag → `pan(relative)` unless touch/mouse emulation is active (then mouse events do it); not consumed
  (`:166-174`).
- Key matching the pan shortcut: `pan_key_pressed = pressed`; if simple panning or LMB held: press → PAN, release →
  NONE; consumed (`:176-189`).

Events: ViewPanner emits no signals; it calls the pan and zoom callbacks synchronously from `gui_input` and reports
consumption through the return value. Callbacks fire only on user input. The owner must stop its own handling when
`true` is returned (`scene/gui/graph_edit.cpp:1986-1988`); pan-gesture and screen-drag pans return `false`, so the owner
also sees those events.

Incidental vs required: being a RefCounted object with Callables, the Space `Shortcut` object, warped panning via the
Viewport. Required: the scheme table, modifier rules, drag-pan buttons, drag-zoom maths, gesture handling, hold-key
panning, and "consumed" reporting. In luna this is a pure function `(state, event) -> (state, [Pan|Zoom], consumed)`
reused by GraphEdit and editor views.

Oracles: none in `tests/`. Write table-driven tests of the rules above with a recording callback pair.

## 6. Windows, popups, menus, dialogs and DisplayServer UI services

Framing. In Godot every window, popup, menu, dialog and tooltip is a node (`Window : Viewport`) that may either become an OS window or be *embedded* (composited as a textured quad inside an ancestor viewport). That node-per-popup design, the internal helper children (PanelContainer/ScrollContainer/LineEdit inside PopupMenu, HBoxContainer of Buttons inside AcceptDialog, the whole FileDialog widget tree) and the class hierarchy are **incidental**. The **required** behaviour is: stacking/focus rules of overlay surfaces, modality (exclusive) and blocking, auto-close on outside click / Escape / app focus loss, placement and clamping algorithms, content scaling, the menu item model with keyboard/mouse/gamepad navigation and submenu timing, dialog button semantics, file-dialog selection rules, and the platform-service contracts (IME, clipboard, cursor, virtual keyboard, native dialogs/menus). Each subsection marks which is which. Events are listed with when they fire, arguments, order, and whether programmatic changes trigger them.

Default runtime mode: the root window embeds subwindows when `--single-window`, or when the project setting `display/window/subwindows/embed_subwindows` is on (non-editor), or when the display server lacks `FEATURE_SUBWINDOWS` (`main/main.cpp:4488-4491`). The unit-test harness forces embedding because the mock server has no `FEATURE_SUBWINDOWS` (`tests/test_main.cpp:233-234`, `tests/display_server_mock.cpp:64-75`). **For luna (self-rendered UI), the embedded path is the one to reproduce in full; the native path is an optional backend.**

### 6.1 Window

Role: `Window : Viewport` — a top-level surface with its own canvas, input routing, focus state, theme scope and content scaling (`scene/main/window.h:42`). Created children: none (a `ThemeOwner` helper object, `scene/main/window.cpp:3713`). Constructor sets `max_size` to the renderer's maximum viewport size and disables viewport updates until shown (`scene/main/window.cpp:3706-3715`); default `size` is 100×100, `visible = true` (`scene/main/window.h:125`, `:131`).

**Coverage reference — Godot `Window`** (declared `scene/main/window.h:42` (`: Viewport`); binds `scene/main/window.cpp:3363`; reference `doc/classes/Window.xml`). Base class for all windows, dialogs, and popups.

| Configurable aspect (Godot property) | Type | Default | Bound at `window.cpp` |
|---|---|---|---|
| `accessibility_description` | String | `""` | 3609 |
| `accessibility_name` | String | `""` | 3608 |
| `always_on_top` | bool | `false` | 3575 |
| `auto_translate` | bool | — | 3604 |
| `borderless` | bool | `false` | 3574 |
| `content_scale_aspect` | Window.ContentScaleAspect | `0` | 3596 |
| `content_scale_factor` | float | `1.0` | 3598 |
| `content_scale_mode` | Window.ContentScaleMode | `0` | 3595 |
| `content_scale_size` | Vector2i | `Vector2i(0, 0)` | 3594 |
| `content_scale_stretch` | Window.ContentScaleStretch | `0` | 3597 |
| `current_screen` | int | — | 3562 |
| `exclude_from_capture` | bool | `false` | 3582 |
| `exclusive` | bool | `false` | 3572 |
| `extend_to_title` | bool | `false` | 3579 |
| `force_native` | bool | `false` | 3586 |
| `hdr_output_requested` | bool | `false` | 3601 |
| `initial_position` | Window.WindowInitialPosition | `0` | 3559 |
| `keep_title_visible` | bool | `false` | 3591 |
| `max_size` | Vector2i | `Vector2i(0, 0)` | 3590 |
| `maximize_disabled` | bool | `false` | 3585 |
| `min_size` | Vector2i | `Vector2i(0, 0)` | 3589 |
| `minimize_disabled` | bool | `false` | 3584 |
| `mode` | Window.Mode | `0` | 3554 |
| `mouse_passthrough` | bool | `false` | 3580 |
| `mouse_passthrough_polygon` | PackedVector2Array | `PackedVector2Array()` | 3565 |
| `nonclient_area` | Rect2i | `Rect2i(0, 0, 0, 0)` | 3563 |
| `popup_window` | bool | `false` | 3578 |
| `popup_wm_hint` | bool | `false` | 3583 |
| `position` | Vector2i | `Vector2i(0, 0)` | 3560 |
| `sharp_corners` | bool | `false` | 3581 |
| `size` | Vector2i | `Vector2i(100, 100)` | 3561 |
| `theme` | Theme | — | 3612 |
| `theme_type_variation` | StringName | `&""` | 3613 |
| `title` | String | `""` | 3556 |
| `transient` | bool | `false` | 3570 |
| `transient_to_focused` | bool | `false` | 3571 |
| `transparent` | bool | `false` | 3576 |
| `unfocusable` | bool | `false` | 3577 |
| `unresizable` | bool | `false` | 3573 |
| `visible` | bool | `true` | 3568 |
| `wrap_controls` | bool | `false` | 3569 |

Events (Godot signals; see the prose for firing rules): `about_to_popup()` (window.cpp:3625); `close_requested()` (window.cpp:3622); `dpi_changed()` (window.cpp:3627); `files_dropped(files: PackedStringArray)` (window.cpp:3617); `focus_entered()` (window.cpp:3620); `focus_exited()` (window.cpp:3621); `go_back_requested()` (window.cpp:3623); `mouse_entered()` (window.cpp:3618); `mouse_exited()` (window.cpp:3619); `nonclient_window_input(event: InputEvent)` (window.cpp:3616); `output_max_linear_value_changed(output_max_linear_value: float)` (window.cpp:3630); `theme_changed()` (window.cpp:3626); `title_changed()` (window.cpp:3629); `titlebar_changed()` (window.cpp:3628); `visibility_changed()` (window.cpp:3624); `window_input(event: InputEvent)` (window.cpp:3615).

Enumerated options:
- `(constants)`: `NOTIFICATION_VISIBILITY_CHANGED`=30, `NOTIFICATION_THEME_CHANGED`=32
- `Mode`: `MODE_WINDOWED`=0, `MODE_MINIMIZED`=1, `MODE_MAXIMIZED`=2, `MODE_FULLSCREEN`=3, `MODE_EXCLUSIVE_FULLSCREEN`=4
- `Flags`: `FLAG_RESIZE_DISABLED`=0, `FLAG_BORDERLESS`=1, `FLAG_ALWAYS_ON_TOP`=2, `FLAG_TRANSPARENT`=3, `FLAG_NO_FOCUS`=4, `FLAG_POPUP`=5, `FLAG_EXTEND_TO_TITLE`=6, `FLAG_MOUSE_PASSTHROUGH`=7, `FLAG_SHARP_CORNERS`=8, `FLAG_EXCLUDE_FROM_CAPTURE`=9, `FLAG_POPUP_WM_HINT`=10, `FLAG_MINIMIZE_DISABLED`=11, `FLAG_MAXIMIZE_DISABLED`=12, `FLAG_MAX`=13
- `ContentScaleMode`: `CONTENT_SCALE_MODE_DISABLED`=0, `CONTENT_SCALE_MODE_CANVAS_ITEMS`=1, `CONTENT_SCALE_MODE_VIEWPORT`=2
- `ContentScaleAspect`: `CONTENT_SCALE_ASPECT_IGNORE`=0, `CONTENT_SCALE_ASPECT_KEEP`=1, `CONTENT_SCALE_ASPECT_KEEP_WIDTH`=2, `CONTENT_SCALE_ASPECT_KEEP_HEIGHT`=3, `CONTENT_SCALE_ASPECT_EXPAND`=4
- `ContentScaleStretch`: `CONTENT_SCALE_STRETCH_FRACTIONAL`=0, `CONTENT_SCALE_STRETCH_INTEGER`=1
- `LayoutDirection`: `LAYOUT_DIRECTION_INHERITED`=0, `LAYOUT_DIRECTION_APPLICATION_LOCALE`=1, `LAYOUT_DIRECTION_LTR`=2, `LAYOUT_DIRECTION_RTL`=3, `LAYOUT_DIRECTION_SYSTEM_LOCALE`=4, `LAYOUT_DIRECTION_MAX`=5, `LAYOUT_DIRECTION_LOCALE`=1
- `WindowInitialPosition`: `WINDOW_INITIAL_POSITION_ABSOLUTE`=0, `WINDOW_INITIAL_POSITION_CENTER_PRIMARY_SCREEN`=1, `WINDOW_INITIAL_POSITION_CENTER_MAIN_WINDOW_SCREEN`=2, `WINDOW_INITIAL_POSITION_CENTER_OTHER_SCREEN`=3, `WINDOW_INITIAL_POSITION_CENTER_SCREEN_WITH_MOUSE_FOCUS`=4, `WINDOW_INITIAL_POSITION_CENTER_SCREEN_WITH_KEYBOARD_FOCUS`=5

| Styleable part (theme item) | Kind | Default (`default_theme.cpp` line: value) | Bound at `window.cpp` |
|---|---|---|---|
| `title_color` | color | 691: `control_font_color` = `Color(0.875, 0.875, 0.875, 1)` | 3693 |
| `title_outline_modulate` | color | 692: `Color(0, 0, 0)` = `Color(0, 0, 0, 1)` | 3695 |
| `close_h_offset` | constant | 699: `18 * scale` = `18` | 3700 |
| `close_v_offset` | constant | 700: `24 * scale` = `24` | 3701 |
| `resize_margin` | constant | 695: `Math::round(4 * scale)` = `4` | 3703 |
| `title_height` | constant | 694: `36 * scale` = `36` | 3694 |
| `title_outline_size` | constant | 693: `0` = `0` | 3696 |
| `title_font` | font | 689: `Ref<Font>()` | 3691 |
| `title_font_size` | font_size | 690: `-1` | 3692 |
| `close` | icon | 697: `icons["close"]` | 3698 |
| `close_pressed` | icon | 698: `icons["close_hl"]` | 3699 |
| `embedded_border` | stylebox | 686: `sb_expand(make_flat_stylebox(style_popup_color, 10, 28, 10, 8), 8, 32, 8, 6)` | 3688 |
| `embedded_unfocused_border` | stylebox | 687: `sb_expand(make_flat_stylebox(style_popup_hover_color, 10, 28, 10, 8), 8, 32, 8, 6)` | 3689 |

Operations (Godot methods, 78): `_get_contents_minimum_size() virtual const`, `add_theme_color_override(name, color)`, `add_theme_constant_override(name, constant)`, `add_theme_font_override(name, font)`, `add_theme_font_size_override(name, font_size)`, `add_theme_icon_override(name, texture)`, `add_theme_stylebox_override(name, stylebox)`, `begin_bulk_theme_override()`, `can_draw() const`, `child_controls_changed()`, `end_bulk_theme_override()`, `get_contents_minimum_size() const`, `get_flag(flag) const`, `get_focused_window() static`, `get_layout_direction() const`, `get_output_max_linear_value() const`, `get_position_with_decorations() const`, `get_size_with_decorations() const`, `get_theme_color(name, theme_type) const`, `get_theme_constant(name, theme_type) const`, `get_theme_default_base_scale() const`, `get_theme_default_font() const`, `get_theme_default_font_size() const`, `get_theme_font(name, theme_type) const`, `get_theme_font_size(name, theme_type) const`, `get_theme_icon(name, theme_type) const`, `get_theme_stylebox(name, theme_type) const`, `get_window_id() const`, `grab_focus()`, `has_focus() const`, `has_theme_color(name, theme_type) const`, `has_theme_color_override(name) const`, `has_theme_constant(name, theme_type) const`, `has_theme_constant_override(name) const`, `has_theme_font(name, theme_type) const`, `has_theme_font_override(name) const`, `has_theme_font_size(name, theme_type) const`, `has_theme_font_size_override(name) const`, `has_theme_icon(name, theme_type) const`, `has_theme_icon_override(name) const`, `has_theme_stylebox(name, theme_type) const`, `has_theme_stylebox_override(name) const`, `hide()`, `is_embedded() const`, `is_layout_rtl() const`, `is_maximize_allowed() const`, `is_using_font_oversampling() const`, `move_to_center()`, `move_to_foreground()`, `popup(rect)`, `popup_centered(minsize)`, `popup_centered_clamped(minsize, fallback_ratio)`, `popup_centered_ratio(ratio)`, `popup_exclusive(from_node, rect)`, `popup_exclusive_centered(from_node, minsize)`, `popup_exclusive_centered_clamped(from_node, minsize, fallback_ratio)`, `popup_exclusive_centered_ratio(from_node, ratio)`, `popup_exclusive_on_parent(from_node, parent_rect)`, `popup_on_parent(parent_rect)`, `remove_theme_color_override(name)`, `remove_theme_constant_override(name)`, `remove_theme_font_override(name)`, `remove_theme_font_size_override(name)`, `remove_theme_icon_override(name)`, `remove_theme_stylebox_override(name)`, `request_attention()`, `reset_size()`, `set_flag(flag, enabled)`, `set_ime_active(active)`, `set_ime_position(position)`, `set_layout_direction(direction)`, `set_taskbar_progress_state(state)`, `set_taskbar_progress_value(value)`, `set_unparent_when_invisible(unparent)`, `set_use_font_oversampling(enable)`, `show()`, `start_drag()`, `start_resize(edge)`.

#### 6.1.1 Native vs embedded resolution

- `get_embedder()`: returns `nullptr` if `force_native` and the server has `FEATURE_SUBWINDOWS`; otherwise walks up parent viewports and returns the first one with `gui_embed_subwindows == true` (`scene/main/window.cpp:1477-1497`). `is_embedded()` = embedder non-null (`:682-685`).
- On `NOTIFICATION_ENTER_TREE`, a non-root window whose root embeds calls `set_embedding_subwindows(force_native)` on itself — i.e. a window forced native embeds its own children (`scene/main/window.cpp:1647-1649`). `set_force_native` while visible is an error (`:1457-1471`).
- `Viewport::set_embedding_subwindows` refuses to change while any child window is displayed (embedded in this viewport, embedded in an ancestor, or native) and warns (`scene/main/viewport.cpp:4281-4333`).
- `get_window_id()` of an embedded window is the embedder's window id (`scene/main/window.cpp:1908-1919`); all `DisplayServer` calls that need an OS window (IME, title) are skipped or redirected when embedded.

#### 6.1.2 Visibility lifecycle and event order

`set_visible(v)` (`scene/main/window.cpp:1006-1097`):
1. No-op if unchanged; outside the tree only stores the flag. Main window cannot be hidden (`ERR_FAIL_NULL_MSG(get_parent())`).
2. Cancels any pending deferred child-control resize (`:1021`).
3. Native: hide → `_clear_window()` (deletes OS window, returns focus to transient parent if this had focus, `:760-800`); show → `_make_window()` (`:696-750`).
   Embedded: show → set embedder, centre if `initial_position != ABSOLUTE` (`(embedder visible size - size)/2`), `embedder->_sub_window_register(this)` (which also focuses it, §6.2), inherit HDR; hide → `_sub_window_remove(this)` (`:1038-1063`). Then `_update_window_size()`.
4. On hide: `focused = false` (`:1080-1083`).
5. `NOTIFICATION_VISIBILITY_CHANGED` then signal `visibility_changed` (`:1088-1089`) — fires for programmatic show/hide too. Subclasses act inside the notification (Popup emits `popup_hide` there, §6.3) so **`popup_hide` precedes `visibility_changed`**.
6. Viewport active flag, then exclusive-child bookkeeping on the transient parent (`:1091-1096`).

Enter tree (`scene/main/window.cpp:1640-1741`): root window adopts the OS main window; embedded+visible windows register with the embedder; native+visible windows create the OS window; `transient && !transient_to_focused` → `_make_transient()`; if visible, `NOTIFICATION_VISIBILITY_CHANGED` + `visibility_changed` fire at enter-tree as well (`:1728-1729`); finally the theme context is assigned (emits `NOTIFICATION_THEME_CHANGED`) (`:1740`). Exit tree clears transient link and removes/destroys the surface (`:1768-1820`).

`set_unparent_when_invisible(true)`: on becoming invisible the window removes itself from its parent (`scene/main/window.cpp:1762-1768`) — used for fire-and-forget popups.

#### 6.1.3 Size, limits and `wrap_controls`

- `_clamp_limit_size`: min/max are clamped to `[0, renderer max viewport size]` (`scene/main/window.cpp:473-481`). `max_size_used` = `max_size` if it is non-zero on some axis and `>= min_size` on both axes, else renderer max (`:483-487`).
- `get_clamped_minimum_size()` = `min_size` when `wrap_controls` is off, else `max(min_size, contents_minimum_size * content_scale_factor)` (`:2369-2376`).
- `get_contents_minimum_size()` = script override `_get_contents_minimum_size` if implemented, else the max over direct `Control` children of `position + bound_minimum_size` (`:1954-1968`, `:2360-2367`). Subclasses override (PopupPanel, PopupMenu, AcceptDialog).
- `_update_window_size()` (`:1253-1300`): `size = max(size, clamped_min)` (plus native title width when `keep_title_visible`), then `min(size, max_size_used)`; embedded windows also `size = max(size, 1)` (`:1279`) and repaint decorations; native windows push min/max/size to the OS. Ends with `_update_viewport_size()`.
- `reset_size()` = `set_size(0,0)` → shrinks to the clamped minimum (`:432-435`).
- Child control changes: with `wrap_controls`, adding/removing children (`:2498-2508`) or any child minimum-size change calls `child_controls_changed()`, which defers one `_update_child_controls` → `_update_window_size` (`:1970-1998`). Re-entrancy: coalesced by `updating_child_controls`; `NOTIFICATION_READY` flushes immediately (`:1743-1748`); `set_visible` cancels a pending flush (`:1021`).
- Embedded windows are refitted into the embedder whenever the embedder resizes, for every subwindow, via `fit_rect_in_parent` (`scene/main/viewport.cpp:1189-1197`). `fit_rect_in_parent`: shift left/up to fit right/bottom edge, then clamp `x >= 0` and `y >= title_height` (0 if borderless) (`scene/main/window.cpp:2337-2358`). Note it never shrinks.

#### 6.1.4 Content scale → 2D transform

`_update_viewport_size()` (`scene/main/window.cpp:1302-1447`) — **required** algorithm (this is how project stretch modes work):

1. `content_scale_stretch == INTEGER`: `content_scale_factor = max(1, floor(factor))` (`:1316-1325`).
2. If mode DISABLED or `content_scale_size` has a zero axis: viewport pixel size = window size, 2D override size = `size / factor` (`:1327-1329`).
3. Else, with `desired = content_scale_size`, `video = size`: if aspect IGNORE or aspects equal → viewport=desired, screen=video. If desired aspect < video aspect: KEEP_HEIGHT/EXPAND widen the viewport (`viewport.x = desired.y * video_aspect`), otherwise letterbox (`screen.x = video.y * desired_aspect`). Symmetric for the other case with KEEP_WIDTH/EXPAND (`:1340-1374`). Floor both (`:1377-1378`).
4. INTEGER stretch: `screen = viewport * max(1, min(floor(screen/viewport)))` (`:1380-1389`).
5. Bars: `margin = round((video - screen)/2)` per axis; `offset` computed but unused by the transform (`:1391-1402`).
6. CANVAS_ITEMS: render target = screen size, 2D override = `viewport / factor`, attach rect `(margin, screen)`, `window_transform = translate(margin)` (`:1407-1413`). VIEWPORT: render target = `floor(viewport/factor)`, transform = translate(margin) × scale(screen/target) (`:1414-1423`).
7. `Viewport::_set_size` turns the 2D override into `stretch_transform = scale(size / override)` and sets font oversampling to `max(scale)` (`scene/main/viewport.cpp:1133-1151`); `get_visible_rect()` returns the override size when set (`:1238-1253`).
8. Always emits `NOTIFICATION_WM_SIZE_CHANGED` (`scene/main/window.cpp:1437`). Embedded: oversampling = min embedder stretch scale; the window's canvas transform is multiplied by `scale * content_scale_factor` (`:1439-1446`).

`get_final_transform() = window_transform * stretch_transform * global_canvas_transform` (`:3233-3236`). Input arriving at the window is mapped through its inverse; the oracle checks that black-bar regions do not hit controls (§6.1.10).

Setters `content_scale_size` (rejects negative), `_mode`, `_aspect`, `_stretch`, `_factor` (rejects `<= 0`) each rerun this (`:1829-1897`).

#### 6.1.5 Flags

`set_flag` stores the flag; `FLAG_TRANSPARENT` also sets the viewport's transparent background; embedded → repaint decorations; native → forwarded to the OS (`scene/main/window.cpp:555-571`). `get_flag` reads back from the OS for native windows (`:573-582`).

| Flag (value) | Embedded behaviour (required for luna) | Cite |
|---|---|---|
| `RESIZE_DISABLED` 0 (`unresizable`) | no edge-resize hit zones; `start_resize` ignored | `viewport.cpp:2874-2877`, `window.cpp:2412-2415` |
| `BORDERLESS` 1 | no frame/title/close drawn; no title-bar drag; `fit_rect_in_parent` uses title height 0 | `viewport.cpp:372`, `:3074`, `window.cpp:2351` |
| `ALWAYS_ON_TOP` 2 | kept above normal subwindows; an exclusive child of an always-on-top parent also kept on top | `viewport.cpp:292-304` |
| `TRANSPARENT` 3 | viewport clears to transparent | `window.cpp:559-561` |
| `NO_FOCUS` 4 (`unfocusable`) | registering does not take focus, only raises; never becomes `subwindow_focused`; receives mouse events only when no window is focused and the mouse is over it | `viewport.cpp:343-345`, `:442-456`, `:3176-3197` |
| `POPUP` 5 (`popup_window`) | enables auto-close behaviour in Popup/PopupMenu/AcceptDialog; native: popup windows send a deferred FOCUS_OUT to all viewports when opened | `popup.cpp:45`, `window.cpp:2230-2236` |
| `EXTEND_TO_TITLE` 6 | native only | — |
| `MOUSE_PASSTHROUGH` 7 | skipped for unfocused hover delivery; `is_popup()` true | `viewport.cpp:3182`, `window.cpp:584-586` |
| `SHARP_CORNERS` 8, `EXCLUDE_FROM_CAPTURE` 9, `POPUP_WM_HINT` 10, `MINIMIZE_DISABLED` 11, `MAXIMIZE_DISABLED` 12 | native-only hints | — |

`is_popup()` = (POPUP && NO_FOCUS) || MOUSE_PASSTHROUGH (`scene/main/window.cpp:584-586`); `get_non_popup_window()` walks parents past such windows (`:2050-2056`).

#### 6.1.6 Transient, transient_to_focused, exclusive

- Transient parent = nearest ancestor `Window` (walking parent viewports), or, when `transient_to_focused` and native, the OS-focused window (`scene/main/window.cpp:1112-1153`). Made at enter-tree (`:1734-1736`) or when `transient` is set in tree; with `transient_to_focused` the link is made at OS window creation and cleared at destruction (`:699-701`, `:797-799`).
- `exclusive`: while visible and in the tree, the window registers as `transient_parent->exclusive_child`; a second exclusive child prints an error but replaces the first (`:1155-1169`). Cleared on hide (`:1094-1096`).
- **Parent blocking (required):** a window with an `exclusive_child`:
  - ignores `WINDOW_EVENT_CLOSE_REQUEST` (`:906-909`);
  - drops input: `_window_input` returns early unless it embeds subwindows (then the embedder forwards to the focused child) (`:2004-2018`); `_can_consume_input_events()` is false so `push_input` stops before `_input`/GUI/unhandled (`:2000-2002`, `scene/main/viewport.cpp:3531-3533`). Mouse events inside `nonclient_area` are still emitted as `nonclient_window_input` (`scene/main/window.cpp:2006-2011`).
  - In embedded stacking the exclusive child is always moved above its parent (`scene/main/viewport.cpp:307-319`).
  - With accessibility on, focusing a blocked window forwards focus to the deepest exclusive child (`scene/main/window.cpp:885-895`).
- `Node::get_last_exclusive_window()` follows `exclusive_child` from a node's window to the deepest one (`scene/main/node.cpp:2142-2149`); `popup_exclusive*` reparent the (unparented) window under it before popping (`scene/main/window.cpp:2295-2335`).

#### 6.1.7 The popup_* family

All fail if not in the tree or if called on the main window. Sequence common to all: compute rect → emit **`about_to_popup`** → `set_size` → virtual `_pre_popup()` (subclass may resize) → recompute position from the possibly new size → `_popup_base(rect)` (`scene/main/window.cpp:2076-2225`).

| Method | Rect | Cite |
|---|---|---|
| `popup(rect = empty)` | rect as given (screen coords for native, embedder coords for embedded); empty → current pos/size | `window.cpp:2212-2225` |
| `popup_on_parent(rect)` | native: offset by parent visible window position; embedded: as given | `:2076-2092` |
| `popup_centered(minsize = 0)` | size = clamp(minsize or current size); centered in embedder visible rect, or in the parent window's screen | `:2136-2173` |
| `popup_centered_ratio(r = 0.8)` | `r` must be in (0,1]; size = parent size × r, clamped | `:2175-2210` |
| `popup_centered_clamped(size = 0, fallback = 0.75)` | size = `min(parent * fallback, size or current)` then clamped | `:2094-2134` |
| `popup_exclusive*(from_node, …)` | as above after reparenting to `from_node.get_last_exclusive_window()` | `:2307-2335` |

`_popup_base(rect)` (`scene/main/window.cpp:2227-2293`): native POPUP windows broadcast a deferred focus-out; `_update_window_size()`; if rect given set position, and size `= min(rect.size, usable screen size)` when this side must fit (embedded or no `FEATURE_SELF_FITTING_WINDOWS`); apply `_popup_adjust_rect()` (Popup overrides it to keep inside the parent rect, §6.3); pick `current_screen`; **`set_transient(true)`; `set_visible(true)`**; if the result does not intersect the parent rect, error and re-center; if `clamp_to_embedder` and embedded, `fit_rect_in_parent`; virtual `_post_popup()`; `NOTIFICATION_POST_POPUP`.

Event order for a popup call: `about_to_popup` → (`_pre_popup`) → `NOTIFICATION_VISIBILITY_CHANGED` + `visibility_changed` (and embedded: `focus_entered` from registration happens inside `set_visible` before the visibility notification) → `_post_popup` → `NOTIFICATION_POST_POPUP`.

#### 6.1.8 Focus and input routing

- Focus state: native windows query the OS; embedded windows track `focused`, set by `_event_callback(FOCUS_IN/OUT)` that the embedder sends (`scene/main/window.cpp:881-903`, `:2387-2393`). `grab_focus()`: embedded → `embedder->_sub_window_grab_focus(this)`; native → `window_move_to_foreground` (`:2378-2385`). `Window.get_focused_window()` static returns the last focused window.
- Input path: OS/embedder → `_window_input(ev)` → virtual `_input_from_window(ev)` (subclasses: Popup/PopupMenu/PopupPanel/AcceptDialog use it for Escape / outside-click / navigation) → signal `window_input(ev)` **only for non-internal device events** → `push_input` (embedded-subwindow forwarding first, then `_input`, GUI, unhandled) (`:2004-2031`, `scene/main/viewport.cpp:3489-3554`). Note `_input_from_window` runs *before* any Control sees the event.
- Text input (IME commit / OS text) arrives via `_window_input_text` → `_push_text_input` (`scene/main/window.cpp:2033-2035`).
- `start_drag()` / `start_resize(edge)`: native → OS; embedded → embedder drag state machine (§6.2) (`:2403-2449`).

#### 6.1.9 Events (signals)

| Event | Fires when | Programmatic? | Cite |
|---|---|---|---|
| `visibility_changed()` | after every effective show/hide, and at enter-tree if visible | yes | `window.cpp:1089`, `:1729` |
| `about_to_popup()` | at the start of every `popup*` call, before size/position applied and before showing; **not** on `show()` | yes (popup calls) | `:2117`, `:2160`, `:2197`, `:2214` |
| `close_requested()` | OS close button, or embedded close-icon release inside its rect; suppressed while an exclusive child exists; preceded by `NOTIFICATION_WM_CLOSE_REQUEST` propagated to the subtree. Does **not** hide the window by itself (Popup/AcceptDialog hide in the notification) | no | `:905-911`, `viewport.cpp:2944-2949` |
| `focus_entered()` / `focus_exited()` | after `NOTIFICATION_WM_WINDOW_FOCUS_IN/OUT` propagation; for embedded windows emitted by the embedder on focus transfer (old window's `focus_exited` before new window's `focus_entered`) | via `grab_focus()`/show | `window.cpp:881-903`, `viewport.cpp:466-476` |
| `mouse_entered()` / `mouse_exited()` | `NOTIFICATION_VP_MOUSE_ENTER/EXIT` (mouse over the visible rect) | no | `window.cpp:1822-1828`, `:3294-3324` |
| `window_input(event)` | every non-internal input event delivered to the window, before GUI processing | no | `:2024-2026` |
| `nonclient_window_input(event)` | mouse events in `nonclient_area` while blocked by an exclusive child | no | `:2006-2011` |
| `files_dropped(files)` | OS drag-and-drop | no | `:2037-2039` |
| `title_changed()` | every `set_title`, even with an unchanged value | yes | `:314-321` |
| `titlebar_changed()` | OS titlebar layout change (macOS extend-to-title) | no | `:920-922` |
| `dpi_changed()` | OS DPI change; after viewport resize and `NOTIFICATION_WM_DPI_CHANGE` | no | `:915-919` |
| `go_back_requested()` | Android back | no | `:911-914` |
| `theme_changed()` | on `NOTIFICATION_THEME_CHANGED`, before theme caches refresh | yes | `:1750-1754` |
| `output_max_linear_value_changed(v)` | HDR output headroom change | no | `:928-931` |

`WINDOW_EVENT_FORCE_CLOSE` hides the window directly (`:925-927`).

#### 6.1.10 Theme, translation, layout direction

- A Window is a theme scope like a Control: own `theme`, `theme_type_variation`, per-item overrides with the same lookup (override map when the type is empty/own class/variation → per-type cache → ThemeOwner dependency walk) (`scene/main/window.cpp:2532-2562`, `:2630-2652`). Theme items are read into `theme_cache` (embedded decorations use it). After a theme change, embedded decorations repaint one frame later (deferred `_update_embedded_window`), or, with `wrap_controls`, a deferred size update runs (`:2590-2613`).
- Auto-translate: displayed title = `atr(title)` (+ `" (DEBUG)"` on the main window in debug builds) re-evaluated on `NOTIFICATION_TRANSLATION_CHANGED` (`:1756-1760`, `:3326-3361`). Deprecated `auto_translate` bool maps to `auto_translate_mode` ALWAYS/DISABLED (`:3222-3230`).
- `is_layout_rtl()`: INHERITED → nearest Control/Window ancestor in the same translation domain, else the root setting (`internationalization/rendering/root_node_layout_direction`) / locale; `force_right_to_left_layout_direction` overrides (`:3144-3212`). Changing `layout_direction` propagates `NOTIFICATION_LAYOUT_DIRECTION_CHANGED` (`:3131-3137`).
- Accessibility (role WINDOW, modal flag = exclusive, title-bar sub-element) — see §14 (`:1583-1622`).

#### 6.1.11 Oracles

- `tests/scene/test_window.cpp:63-95` `[SceneTree][Window]`, SUBCASE `:66` "Control-mouse-over within Window-black bars should not happen": embedded Window size 400×200 at (0,0), `content_scale_size` 200×200, CANVAS_ITEMS + KEEP → 100 px bars left/right. Control at (-50,-50) size 100×100. Letterbox: screen 200×200, margin.x = 100, so content = mouse − (100,0). Mouse at (110,10) → content (10,10), inside the control → MOUSE_ENTER; at (90,10) → content (−10,10), geometrically still inside the control but in the black bar → MOUSE_EXIT expected. Verifies the inverse of `window_transform` and that bar regions are not hit-tested.
- No tests for popup_* placement, transient/exclusive, flags or signals.

### 6.2 Embedded subwindow manager (Viewport side)

Required behaviour; in Godot it lives in `Viewport` (`gui.sub_windows`, `scene/main/viewport.cpp`). Each registered window owns one canvas item on a dedicated canvas at layer `SUBWINDOW_CANVAS_LAYER = 1024` (`scene/main/viewport.h:225`, `scene/main/viewport.cpp:325-357`), i.e. above every CanvasLayer of the embedder.

#### 6.2.1 Stacking order

`_sub_window_update_order()` (`scene/main/viewport.cpp:287-323`), run after every raise/register: (1) stable-partition always-on-top windows (and exclusive children of always-on-top parents) to the end; (2) for each window whose visible exclusive child sits below it, move the child just above it; (3) assign draw index = list position. Raise = move to end of list (`:477-485`). Registration of a window while another subwindow is being dragged keeps the dragged window on top (`:348-354`).

#### 6.2.2 Focus transfer

`_sub_window_grab_focus(w)` (`scene/main/viewport.cpp:421-493`):
- `w == null`: send FOCUS_OUT to the focused subwindow, cancel drag, then FOCUS_IN to the embedder window itself.
- `w` NO_FOCUS: unfocus current, raise only.
- otherwise: FOCUS_OUT to the previous focused subwindow (or to the embedder window if none), set focused, FOCUS_IN to `w`, raise, repaint old and new decorations (focused/unfocused border).
`_sub_window_remove(w)` (`:495-546`): if it was focused → FOCUS_OUT, then focus goes to `w`'s nearest visible parent window (or the embedder window) with FOCUS_IN. Events are synchronous; handlers may hide windows during emission, hence the code re-finds indices after each callback (`:436-437`).

#### 6.2.3 Decorations drawing

`_sub_window_update(w)` (`scene/main/viewport.cpp:359-419`), rect `r = (position, size)` in embedder coordinates; nothing drawn when BORDERLESS:
1. Stylebox `embedded_border` if focused else `embedded_unfocused_border`, drawn on `r` (the default styleboxes use expand margins 8/32/8/6 to grow outside `r`, `scene/theme/default_theme.cpp:686-687`).
2. Title: `TextLine(displayed_title, title_font, title_font_size)`, width = `r.w - border.min_size.x - close_h_offset` (skipped if ≤ 0), direction from `is_layout_rtl()`, centred: `x = (r.w - text.w)/2`, `y = (-title_height - text.h)/2` (above the content), outline if `title_outline_size > 0`, colour `title_color`.
3. Close icon `close` (or `close_pressed` while a close-drag is inside the button) at `r.pos + (r.w - close_h_offset, -close_v_offset)`.
4. Content: window texture drawn into `xform(visible_rect) + position`; if that is not exactly `r`, a transparent rect fill of `r` precedes it.
`get_position_with_decorations()` / `get_size_with_decorations()` subtract/add the max of both border styleboxes' offset/min size when embedded and not borderless (`scene/main/window.cpp:437-471`).

#### 6.2.4 Mouse/drag/resize state machine

States `DISABLED, MOVE, CLOSE, RESIZE` (`_sub_windows_forward_input`, `scene/main/viewport.cpp:2938-3208`):

| State | Event | Action |
|---|---|---|
| DISABLED | LMB press | scan windows top→bottom: in title bar (`[x, y-title_height, w, title_height]`): refocus if needed; on close icon rect → CLOSE (inside=true), else → MOVE; record drag origin (`:3070-3110`). Else in resize margin (outside rect incl. title, within `resize_margin` px) → refocus, RESIZE with edge (`:3111-3122`). Else inside client rect → refocus. Nothing hit → `_sub_window_grab_focus(null)` (`:3143-3146`) |
| DISABLED | mouse motion over a resize margin of the *focused* window | set cursor (TL/BR=FDIAGSIZE, T/B=VSIZE, TR/BL=BDIAGSIZE, L/R=HSIZE) and swallow the event (`:3149-3171`) |
| MOVE | motion | new rect = drag_pos + delta, `fit_rect_in_parent` if clamped, `_rect_changed_callback`, cursor MOVE (`:2957-2971`) |
| CLOSE | motion | `inside = close_rect.has_point(pos)`; icon toggles (`:2972-2974`) |
| RESIZE | motion | per-edge delta limited so size ≥ `max(clamped_min,1)`, then capped at `max_size` if valid (`:2975-3058`) |
| any drag | LMB release | CLOSE and inside → `WINDOW_EVENT_CLOSE_REQUEST`; → DISABLED, repaint (`:2941-2955`) |

All events during a drag are swallowed (`:3060`, `:3173-3175`). With no drag: events go to the focused subwindow translated by `-position` (`:3200-3207`); if none focused, mouse events over a NO_FOCUS non-passthrough window go to it (`:3176-3197`); otherwise the embedder handles them. `_sub_window_get_resize_margin` returns DISABLED for borderless/unresizable windows and for points inside the window+title rect (`:2874-2936`).
Hover: the subwindow under the mouse (rect grown by title + resize margin) blocks hover of embedder controls; only the client rect forwards hover into the window (`:3279-3328`).

#### 6.2.5 Popup safe rect

`subwindow_set_popup_safe_rect(w, rect)` / `subwindow_get_popup_safe_rect(w)`: per-registered-window rect; get returns empty for unregistered windows (`scene/main/viewport.cpp:4359-4376`). Used by PopupMenu so clicks on the parent menu don't close a submenu (§6.5.6).

#### 6.2.6 Oracles

- `tests/scene/test_viewport.cpp:1963-1976` `[SceneTree][Viewport] Embedded Windows` / SUBCASE `:1967` "Safe-rect of embedded Window": set (10,10,10,10) → get returns it; after `remove_child` → `Rect2i()`.
- `tests/scene/test_viewport.cpp:1129-1144` "Window Mouse Enter/Exit signals": root `mouse_exited` when the mouse moves outside all controls' area, `mouse_entered` when back.
- `tests/scene/test_viewport.cpp:1425-1438` setup + `:1470-1482` "Drag to embedded Window" and `:1484-1496` "Drag from embedded Window": embedded Window at (50,200) size 100×100 (default title bar), DragStart at window-local (10,10) → screen (65,215); drag across the embedder boundary works both ways, cursor `CURSOR_CAN_DROP` over the target, drop delivered.
- No tests for stacking, focus transfer, drag/resize/close state machine.

### 6.A Coverage reference blocks

**Coverage reference — Godot `SubViewport`** (declared `scene/main/viewport.h:900` (`: Viewport`); binds `scene/main/viewport.cpp:5774`; reference `doc/classes/SubViewport.xml`). An interface to a game world that doesn't create a window or draw to the screen directly.

| Configurable aspect (Godot property) | Type | Default | Bound at `viewport.cpp` |
|---|---|---|---|
| `render_target_clear_mode` | SubViewport.ClearMode | `0` | 5798 |
| `render_target_update_mode` | SubViewport.UpdateMode | `2` | 5799 |
| `size` | Vector2i | `Vector2i(512, 512)` | 5793 |
| `size_2d_override` | Vector2i | `Vector2i(0, 0)` | 5794 |
| `size_2d_override_stretch` | bool | `false` | 5795 |
| `view_count` | int | `1` | 5796 |

Enumerated options:
- `ClearMode`: `CLEAR_MODE_ALWAYS`=0, `CLEAR_MODE_NEVER`=1, `CLEAR_MODE_ONCE`=2
- `UpdateMode`: `UPDATE_DISABLED`=0, `UPDATE_ONCE`=1, `UPDATE_WHEN_VISIBLE`=2, `UPDATE_WHEN_PARENT_VISIBLE`=3, `UPDATE_ALWAYS`=4

**Coverage reference — Godot `Popup`** (declared `scene/gui/popup.h:38` (`: Window`); binds `scene/gui/popup.cpp:216`; reference `doc/classes/Popup.xml`). Base class for contextual windows and panels with fixed position.

Overridden inherited defaults: `borderless` = `true`, `maximize_disabled` = `true`, `minimize_disabled` = `true`, `popup_window` = `true`, `popup_wm_hint` = `true`, `transient` = `true`, `unresizable` = `true`, `visible` = `false`, `wrap_controls` = `true`.

Events (Godot signals; see the prose for firing rules): `popup_hide()` (popup.cpp:217).

**Coverage reference — Godot `PopupPanel`** (declared `scene/gui/popup.h:77` (`: Popup`); binds `scene/gui/popup.cpp:431`; reference `doc/classes/PopupPanel.xml`). A popup with a panel background.

Overridden inherited defaults: `canvas_item_default_texture_filter` = `4`, `canvas_item_default_texture_repeat` = `3`, `transparent` = `true`, `transparent_bg` = `true`.

| Styleable part (theme item) | Kind | Default (`default_theme.cpp` line: value) | Bound at `popup.cpp` |
|---|---|---|---|
| `panel` | stylebox | 744: `make_flat_stylebox(style_normal_color)` | 432 |

Default-theme type variations based on this type: `TooltipPanel` (`default_theme.cpp:1189`).

**Coverage reference — Godot `PopupMenu`** (declared `scene/gui/popup_menu.h:46` (`: Popup`); binds `scene/gui/popup_menu.cpp:3399`; reference `doc/classes/PopupMenu.xml`). A modal window used to display a list of options.

| Configurable aspect (Godot property) | Type | Default | Bound at `popup_menu.cpp` |
|---|---|---|---|
| `allow_search` | bool | `true` | 3529 |
| `hide_on_checkable_item_selection` | bool | `true` | 3526 |
| `hide_on_item_selection` | bool | `true` | 3525 |
| `hide_on_state_item_selection` | bool | `false` | 3527 |
| `item_count` | int | `0` | — |
| `item_{index}/checkable` | int | `0` | — |
| `item_{index}/checked` | bool | `false` | — |
| `item_{index}/disabled` | bool | `false` | — |
| `item_{index}/icon` | Texture2D | — | — |
| `item_{index}/id` | int | `0` | — |
| `item_{index}/separator` | bool | `false` | — |
| `item_{index}/text` | String | `""` | — |
| `prefer_native_menu` | bool | `false` | 3531 |
| `search_bar_enabled` | bool | `false` | 3536 |
| `search_bar_fuzzy_search_enabled` | bool | `true` | 3538 |
| `search_bar_fuzzy_search_max_misses` | int | `2` | 3539 |
| `search_bar_min_item_count` | int | `0` | 3537 |
| `shrink_height` | bool | `true` | 3532 |
| `shrink_width` | bool | `true` | 3533 |
| `submenu_popup_delay` | float | `0.2` | 3528 |
| `system_menu_id` | NativeMenu.SystemMenus | `0` | 3530 |

Overridden inherited defaults: `canvas_item_default_texture_filter` = `4`, `canvas_item_default_texture_repeat` = `3`, `transparent` = `true`, `transparent_bg` = `true`.

Events (Godot signals; see the prose for firing rules): `id_focused(id: int)` (popup_menu.cpp:3544); `id_pressed(id: int)` (popup_menu.cpp:3543); `index_pressed(index: int)` (popup_menu.cpp:3545); `menu_changed()` (popup_menu.cpp:3546).

| Styleable part (theme item) | Kind | Default (`default_theme.cpp` line: value) | Bound at `popup_menu.cpp` |
|---|---|---|---|
| `font_accelerator_color` | color | 789: `Color(0.7, 0.7, 0.7, 0.8)` = `Color(0.7, 0.7, 0.7, 0.8)` | 3585 |
| `font_color` | color | 788: `control_font_color` = `Color(0.875, 0.875, 0.875, 1)` | 3582 |
| `font_disabled_color` | color | 790: `Color(0.4, 0.4, 0.4, 0.8)` = `Color(0.4, 0.4, 0.4, 0.8)` | 3584 |
| `font_hover_color` | color | 791: `control_font_color` = `Color(0.875, 0.875, 0.875, 1)` | 3583 |
| `font_outline_color` | color | 793: `Color(0, 0, 0)` = `Color(0, 0, 0, 1)` | 3587 |
| `font_separator_color` | color | 792: `control_font_color` = `Color(0.875, 0.875, 0.875, 1)` | 3589 |
| `font_separator_outline_color` | color | 794: `Color(0, 0, 0)` = `Color(0, 0, 0, 1)` | 3591 |
| `gutter_compact` | constant | 805: `1` = `1` | 3562 |
| `h_separation` | constant | 797: `Math::round(4 * scale)` = `4` | 3556 |
| `icon_max_width` | constant | 804: `0` = `0` | 3561 |
| `indent` | constant | 796: `Math::round(10 * scale)` = `10` | 3558 |
| `item_end_padding` | constant | 803: `Math::round(2 * scale)` = `2` | 3560 |
| `item_start_padding` | constant | 802: `Math::round(2 * scale)` = `2` | 3559 |
| `outline_size` | constant | 800: `0` = `0` | 3586 |
| `search_bar_separation` | constant | 799: `Math::round(4 * scale)` = `4` | 3557 |
| `separator_outline_size` | constant | 801: `0` = `0` | 3590 |
| `v_separation` | constant | 798: `Math::round(4 * scale)` = `4` | 3555 |
| `font` | font | 783: `Ref<Font>()` | 3577 |
| `font_separator` | font | 784: `Ref<Font>()` | 3579 |
| `font_separator_size` | font_size | 786: `-1` | 3580 |
| `font_size` | font_size | 785: `-1` | 3578 |
| `checked` | icon | 771: `icons["checked"]` | 3564 |
| `checked_disabled` | icon | 772: `icons["checked_disabled"]` | 3565 |
| `radio_checked` | icon | 775: `icons["radio_checked"]` | 3568 |
| `radio_checked_disabled` | icon | 776: `icons["radio_checked_disabled"]` | 3569 |
| `radio_unchecked` | icon | 777: `icons["radio_unchecked"]` | 3570 |
| `radio_unchecked_disabled` | icon | 778: `icons["radio_unchecked_disabled"]` | 3571 |
| `search` | icon | 781: `icons["search"]` | 3573 |
| `submenu` | icon | 779: `icons["popup_menu_arrow_right"]` | 3574 |
| `submenu_mirrored` | icon | 780: `icons["popup_menu_arrow_left"]` | 3575 |
| `unchecked` | icon | 773: `icons["unchecked"]` | 3566 |
| `unchecked_disabled` | icon | 774: `icons["unchecked_disabled"]` | 3567 |
| `hover` | stylebox | 766: `make_flat_stylebox(style_popup_hover_color)` | 3549 |
| `labeled_separator_left` | stylebox | 768: `separator_horizontal` | 3552 |
| `labeled_separator_right` | stylebox | 769: `separator_horizontal` | 3553 |
| `panel` | stylebox | 765: `style_popup_panel` | 3548 |
| `separator` | stylebox | 767: `separator_horizontal` | 3551 |

Operations (Godot methods, 74): `activate_item_by_event(event, for_global_only)`, `add_check_item(label, id, accel)`, `add_check_shortcut(shortcut, id, global)`, `add_icon_check_item(texture, label, id, accel)`, `add_icon_check_shortcut(texture, shortcut, id, global)`, `add_icon_item(texture, label, id, accel)`, `add_icon_radio_check_item(texture, label, id, accel)`, `add_icon_radio_check_shortcut(texture, shortcut, id, global)`, `add_icon_shortcut(texture, shortcut, id, global, allow_echo)`, `add_item(label, id, accel)`, `add_multistate_item(label, max_states, default_state, id, accel)`, `add_radio_check_item(label, id, accel)`, `add_radio_check_shortcut(shortcut, id, global)`, `add_separator(label, id)`, `add_shortcut(shortcut, id, global, allow_echo)`, `add_submenu_item(label, submenu, id)`, `add_submenu_node_item(label, submenu, id)`, `clear(free_submenus)`, `get_focused_item() const`, `get_item_accelerator(index) const`, `get_item_auto_translate_mode(index) const`, `get_item_icon(index) const`, `get_item_icon_max_width(index) const`, `get_item_icon_modulate(index) const`, `get_item_id(index) const`, `get_item_indent(index) const`, `get_item_index(id) const`, `get_item_language(index) const`, `get_item_metadata(index) const`, `get_item_multistate(index) const`, `get_item_multistate_max(index) const`, `get_item_shortcut(index) const`, `get_item_submenu(index) const`, `get_item_submenu_node(index) const`, `get_item_text(index) const`, `get_item_text_direction(index) const`, `get_item_tooltip(index) const`, `is_item_checkable(index) const`, `is_item_checked(index) const`, `is_item_disabled(index) const`, `is_item_radio_checkable(index) const`, `is_item_separator(index) const`, `is_item_shortcut_disabled(index) const`, `is_native_menu() const`, `is_system_menu() const`, `remove_item(index)`, `scroll_to_item(index)`, `set_focused_item(index)`, `set_item_accelerator(index, accel)`, `set_item_as_checkable(index, enable)`, `set_item_as_radio_checkable(index, enable)`, `set_item_as_separator(index, enable)`, `set_item_auto_translate_mode(index, mode)`, `set_item_checked(index, checked)`, `set_item_disabled(index, disabled)`, `set_item_icon(index, icon)`, `set_item_icon_max_width(index, width)`, `set_item_icon_modulate(index, modulate)`, `set_item_id(index, id)`, `set_item_indent(index, indent)`, `set_item_index(index, target_index)`, `set_item_language(index, language)`, `set_item_metadata(index, metadata)`, `set_item_multistate(index, state)`, `set_item_multistate_max(index, max_states)`, `set_item_shortcut(index, shortcut, global)`, `set_item_shortcut_disabled(index, disabled)`, `set_item_submenu(index, submenu)`, `set_item_submenu_node(index, submenu)`, `set_item_text(index, text)`, `set_item_text_direction(index, direction)`, `set_item_tooltip(index, tooltip)`, `toggle_item_checked(index)`, `toggle_item_multistate(index)`.

**Coverage reference — Godot `MenuBar`** (declared `scene/gui/menu_bar.h:35` (`: Control`); binds `scene/gui/menu_bar.cpp:721`; reference `doc/classes/MenuBar.xml`). A horizontal menu bar that creates a menu for each  child.

| Configurable aspect (Godot property) | Type | Default | Bound at `menu_bar.cpp` |
|---|---|---|---|
| `flat` | bool | `false` | 755 |
| `language` | String | `""` | 762 |
| `prefer_global_menu` | bool | `true` | 758 |
| `start_index` | int | `-1` | 756 |
| `switch_on_hover` | bool | `true` | 757 |
| `text_direction` | Control.TextDirection | `0` | 761 |

Overridden inherited defaults: `focus_mode` = `3`.

| Styleable part (theme item) | Kind | Default (`default_theme.cpp` line: value) | Bound at `menu_bar.cpp` |
|---|---|---|---|
| `font_color` | color | 186: `control_font_color` = `Color(0.875, 0.875, 0.875, 1)` | 780 |
| `font_disabled_color` | color | 191: `control_font_disabled_color` = `Color(0.875, 0.875, 0.875, 0.5)` | 781 |
| `font_focus_color` | color | 189: `control_font_focus_color` = `Color(0.95, 0.95, 0.95, 1)` | 785 |
| `font_hover_color` | color | 188: `control_font_hover_color` = `Color(0.95, 0.95, 0.95, 1)` | 783 |
| `font_hover_pressed_color` | color | 190: `control_font_pressed_color` = `Color(1, 1, 1, 1)` | 784 |
| `font_outline_color` | color | 192: `Color(0, 0, 0)` = `Color(0, 0, 0, 1)` | 778 |
| `font_pressed_color` | color | 187: `control_font_pressed_color` = `Color(1, 1, 1, 1)` | 782 |
| `h_separation` | constant | 194: `Math::round(4 * scale)` = `4` | 787 |
| `outline_size` | constant | 184: `0` = `0` | 777 |
| `font` | font | 182: `Ref<Font>()` | 775 |
| `font_size` | font_size | 183: `-1` | 776 |
| `disabled` | stylebox | 180: `button_disabled` | 766 |
| `disabled_mirrored` | stylebox | not set (empty / theme fallback) | 767 |
| `hover` | stylebox | 178: `button_hover` | 770 |
| `hover_mirrored` | stylebox | not set (empty / theme fallback) | 771 |
| `hover_pressed` | stylebox | not set (empty / theme fallback) | 772 |
| `hover_pressed_mirrored` | stylebox | not set (empty / theme fallback) | 773 |
| `normal` | stylebox | 177: `button_normal` | 764 |
| `normal_mirrored` | stylebox | not set (empty / theme fallback) | 765 |
| `pressed` | stylebox | 179: `button_pressed` | 768 |
| `pressed_mirrored` | stylebox | not set (empty / theme fallback) | 769 |

Operations (Godot methods, 12): `get_menu_count() const`, `get_menu_popup(menu) const`, `get_menu_title(menu) const`, `get_menu_tooltip(menu) const`, `is_menu_disabled(menu) const`, `is_menu_hidden(menu) const`, `is_native_menu() const`, `set_disable_shortcuts(disabled)`, `set_menu_disabled(menu, disabled)`, `set_menu_hidden(menu, hidden)`, `set_menu_title(menu, title)`, `set_menu_tooltip(menu, tooltip)`.

**Coverage reference — Godot `MenuButton`** (declared `scene/gui/menu_button.h:37` (`: Button`); binds `scene/gui/menu_button.cpp:199`; reference `doc/classes/MenuButton.xml`). A button that brings up a  when clicked.

| Configurable aspect (Godot property) | Type | Default | Bound at `menu_button.cpp` |
|---|---|---|---|
| `item_count` | int | `0` | — |
| `popup/item_{index}/checkable` | int | `0` | — |
| `popup/item_{index}/checked` | bool | `false` | — |
| `popup/item_{index}/disabled` | bool | `false` | — |
| `popup/item_{index}/icon` | Texture2D | — | — |
| `popup/item_{index}/id` | int | `0` | — |
| `popup/item_{index}/separator` | bool | `false` | — |
| `popup/item_{index}/text` | String | `""` | — |
| `switch_on_hover` | bool | `false` | 209 |

Overridden inherited defaults: `action_mode` = `0`, `flat` = `true`, `focus_mode` = `3`, `toggle_mode` = `true`.

Events (Godot signals; see the prose for firing rules): `about_to_popup()` (menu_button.cpp:212).

Default-theme type variations based on this type: `FlatMenuButton` (`default_theme.cpp:358`).

Operations (Godot methods, 3): `get_popup() const`, `set_disable_shortcuts(disabled)`, `show_popup()`.

**Coverage reference — Godot `OptionButton`** (declared `scene/gui/option_button.h:37` (`: Button`); binds `scene/gui/option_button.cpp:600`; reference `doc/classes/OptionButton.xml`). A button that brings up a dropdown with selectable options when pressed.

| Configurable aspect (Godot property) | Type | Default | Bound at `option_button.cpp` |
|---|---|---|---|
| `allow_reselect` | bool | `false` | 651 |
| `fit_to_longest_item` | bool | `true` | 650 |
| `item_count` | int | `0` | — |
| `popup/item_{index}/disabled` | bool | `false` | — |
| `popup/item_{index}/icon` | Texture2D | — | — |
| `popup/item_{index}/id` | int | `0` | — |
| `popup/item_{index}/separator` | bool | `false` | — |
| `popup/item_{index}/text` | String | `""` | — |
| `search_bar_enabled` | bool | `false` | 654 |
| `search_bar_fuzzy_search_enabled` | bool | `true` | 656 |
| `search_bar_fuzzy_search_max_misses` | int | `2` | 657 |
| `search_bar_min_item_count` | int | `0` | 655 |
| `selected` | int | `-1` | 649 |

Overridden inherited defaults: `action_mode` = `0`, `alignment` = `0`, `toggle_mode` = `true`.

Events (Godot signals; see the prose for firing rules): `item_focused(index: int)` (option_button.cpp:662); `item_selected(index: int)` (option_button.cpp:661).

| Styleable part (theme item) | Kind | Default (`default_theme.cpp` line: value) | Bound at `option_button.cpp` |
|---|---|---|---|
| `arrow_margin` | constant | 249: `Math::round(4 * scale)` = `4` | 676 |
| `modulate_arrow` | constant | 251: `false` = `0` | 677 |
| `arrow` | icon | 235: `icons["option_button_arrow"]` | 675 |

Operations (Godot methods, 29): `add_icon_item(texture, label, id)`, `add_item(label, id)`, `add_separator(text)`, `clear()`, `get_item_auto_translate_mode(idx) const`, `get_item_icon(idx) const`, `get_item_id(idx) const`, `get_item_index(id) const`, `get_item_metadata(idx) const`, `get_item_text(idx) const`, `get_item_tooltip(idx) const`, `get_popup() const`, `get_selectable_item(from_last) const`, `get_selected_id() const`, `get_selected_metadata() const`, `has_selectable_items() const`, `is_item_disabled(idx) const`, `is_item_separator(idx) const`, `remove_item(idx)`, `select(idx)`, `set_disable_shortcuts(disabled)`, `set_item_auto_translate_mode(idx, mode)`, `set_item_disabled(idx, disabled)`, `set_item_icon(idx, texture)`, `set_item_id(idx, id)`, `set_item_metadata(idx, metadata)`, `set_item_text(idx, text)`, `set_item_tooltip(idx, tooltip)`, `show_popup()`.

**Coverage reference — Godot `AcceptDialog`** (declared `scene/gui/dialogs.h:42` (`: Window`); binds `scene/gui/dialogs.cpp:416`; reference `doc/classes/AcceptDialog.xml`). A base dialog used for user notification.

| Configurable aspect (Godot property) | Type | Default | Bound at `dialogs.cpp` |
|---|---|---|---|
| `dialog_autowrap` | bool | `false` | 444 |
| `dialog_close_on_escape` | bool | `true` | 443 |
| `dialog_hide_on_ok` | bool | `true` | 442 |
| `dialog_text` | String | `""` | 441 |
| `ok_button_text` | String | `""` | 438 |

Overridden inherited defaults: `exclusive` = `true`, `keep_title_visible` = `true`, `maximize_disabled` = `true`, `minimize_disabled` = `true`, `title` = `"Alert!"`, `transient` = `true`, `visible` = `false`, `wrap_controls` = `true`.

Events (Godot signals; see the prose for firing rules): `canceled()` (dialogs.cpp:435); `confirmed()` (dialogs.cpp:434); `custom_action(action: StringName)` (dialogs.cpp:436).

| Styleable part (theme item) | Kind | Default (`default_theme.cpp` line: value) | Bound at `dialogs.cpp` |
|---|---|---|---|
| `buttons_min_height` | constant | not set in default theme; built-in fallback `0` | 449 |
| `buttons_min_width` | constant | not set in default theme; built-in fallback `0` | 448 |
| `buttons_separation` | constant | 706: `Math::round(10 * scale)` = `10` | 447 |
| `panel` | stylebox | 705: `make_flat_stylebox(style_popup_color, Math::round(8 * scale), Math::round(8 * scale), Math::round(8 * scale), Math::round(8 * scale), 0)` | 446 |

Operations (Godot methods, 6): `add_button(text, right, action)`, `add_cancel_button(name)`, `get_label()`, `get_ok_button()`, `register_text_enter(line_edit)`, `remove_button(button)`.

**Coverage reference — Godot `ConfirmationDialog`** (declared `scene/gui/dialogs.h:132` (`: AcceptDialog`); binds `scene/gui/dialogs.cpp:519`; reference `doc/classes/ConfirmationDialog.xml`). A dialog used for confirmation of actions.

| Configurable aspect (Godot property) | Type | Default | Bound at `dialogs.cpp` |
|---|---|---|---|
| `cancel_button_text` | String | `"Cancel"` | 524 |

Overridden inherited defaults: `min_size` = `Vector2i(200, 70)`, `size` = `Vector2i(200, 100)`, `title` = `"Please Confirm..."`.

Operations (Godot methods, 1): `get_cancel_button()`.

**Coverage reference — Godot `FileDialog`** (declared `scene/gui/file_dialog.h:48` (`: ConfirmationDialog`); binds `scene/gui/file_dialog.cpp:2110`; reference `doc/classes/FileDialog.xml`). A dialog for selecting files or directories in the filesystem.

| Configurable aspect (Godot property) | Type | Default | Bound at `file_dialog.cpp` |
|---|---|---|---|
| `access` | FileDialog.Access | `0` | 2169 |
| `current_dir` | String | — | 2189 |
| `current_file` | String | — | 2190 |
| `current_path` | String | — | 2191 |
| `deleting_enabled` | bool | `true` | 2187 |
| `display_mode` | FileDialog.DisplayMode | `0` | 2168 |
| `favorites_enabled` | bool | `true` | 2183 |
| `file_filter_toggle_enabled` | bool | `true` | 2180 |
| `file_mode` | FileDialog.FileMode | `4` | 2167 |
| `file_sort_options_enabled` | bool | `true` | 2181 |
| `filename_filter` | String | `""` | 2172 |
| `filters` | PackedStringArray | `PackedStringArray()` | 2171 |
| `folder_creation_enabled` | bool | `true` | 2182 |
| `hidden_files_toggle_enabled` | bool | `true` | 2179 |
| `layout_toggle_enabled` | bool | `true` | 2185 |
| `mode_overrides_title` | bool | `true` | 2166 |
| `option_count` | int | `0` | — |
| `option_{index}/default` | int | `0` | — |
| `option_{index}/name` | String | `""` | — |
| `option_{index}/values` | PackedStringArray | `PackedStringArray()` | — |
| `overwrite_warning_enabled` | bool | `true` | 2186 |
| `recent_list_enabled` | bool | `true` | 2184 |
| `root_subfolder` | String | `""` | 2170 |
| `show_hidden_files` | bool | `false` | 2173 |
| `use_native_dialog` | bool | `false` | 2174 |

Overridden inherited defaults: `dialog_hide_on_ok` = `false`, `size` = `Vector2i(640, 360)`, `title` = `"Save a File"`.

Events (Godot signals; see the prose for firing rules): `dir_selected(dir: String)` (file_dialog.cpp:2195); `file_selected(path: String)` (file_dialog.cpp:2193); `filename_filter_changed(filter: String)` (file_dialog.cpp:2196); `files_selected(paths: PackedStringArray)` (file_dialog.cpp:2194).

Enumerated options:
- `FileMode`: `FILE_MODE_OPEN_FILE`=0, `FILE_MODE_OPEN_FILES`=1, `FILE_MODE_OPEN_DIR`=2, `FILE_MODE_OPEN_ANY`=3, `FILE_MODE_SAVE_FILE`=4
- `Access`: `ACCESS_RESOURCES`=0, `ACCESS_USERDATA`=1, `ACCESS_FILESYSTEM`=2
- `DisplayMode`: `DISPLAY_THUMBNAILS`=0, `DISPLAY_LIST`=1
- `Customization`: `CUSTOMIZATION_HIDDEN_FILES`=0, `CUSTOMIZATION_CREATE_FOLDER`=1, `CUSTOMIZATION_FILE_FILTER`=2, `CUSTOMIZATION_FILE_SORT`=3, `CUSTOMIZATION_FAVORITES`=4, `CUSTOMIZATION_RECENT`=5, `CUSTOMIZATION_LAYOUT`=6, `CUSTOMIZATION_OVERWRITE_WARNING`=7, `CUSTOMIZATION_DELETE`=8

| Styleable part (theme item) | Kind | Default (`default_theme.cpp` line: value) | Bound at `file_dialog.cpp` |
|---|---|---|---|
| `file_disabled_color` | color | 740: `Color(1, 1, 1, 0.25)` = `Color(1, 1, 1, 0.25)` | 2249 |
| `file_icon_color` | color | 739: `Color(1, 1, 1)` = `Color(1, 1, 1, 1)` | 2248 |
| `folder_icon_color` | color | 738: `Color(1, 1, 1)` = `Color(1, 1, 1, 1)` | 2247 |
| `thumbnail_size` | constant | 710: `64` = `64` | 2221 |
| `back_folder` | icon | 715: `icons["arrow_left"]` | 2224 |
| `create_folder` | icon | 725: `icons["folder_create"]` | 2231 |
| `favorite` | icon | 718: `icons["favorite"]` | 2226 |
| `favorite_down` | icon | 728: `icons["move_down"]` | 2234 |
| `favorite_up` | icon | 727: `icons["move_up"]` | 2233 |
| `file` | icon | 722: `icons["file"]` | 2230 |
| `file_thumbnail` | icon | 730: `icons["file_thumbnail"]` | 2237 |
| `folder` | icon | 721: `icons["folder"]` | 2228 |
| `folder_thumbnail` | icon | 731: `icons["folder_thumbnail"]` | 2238 |
| `forward_folder` | icon | 716: `icons["arrow_right"]` | 2223 |
| `list_mode` | icon | 724: `icons["file_mode_list"]` | 2236 |
| `menu_copy_path` | icon | 732: `empty_icon` | 2240 |
| `menu_delete` | icon | 733: `empty_icon` | 2241 |
| `menu_new_folder` | icon | 734: `empty_icon` | 2243 |
| `menu_open_bundle` | icon | 737: `empty_icon` | 2245 |
| `menu_refresh` | icon | 735: `empty_icon` | 2242 |
| `menu_show_in_file_manager` | icon | 736: `empty_icon` | 2244 |
| `parent_folder` | icon | 714: `icons["folder_up"]` | 2222 |
| `reload` | icon | 717: `icons["reload"]` | 2225 |
| `sort` | icon | 726: `icons["sort"]` | 2232 |
| `thumbnail_mode` | icon | 723: `icons["file_mode_thumbnail"]` | 2235 |
| `toggle_filename_filter` | icon | 720: `icons["toggle_filename_filter"]` | 2229 |
| `toggle_hidden` | icon | 719: `icons["visibility_visible"]` | 2227 |

Operations (Godot methods, 24): `add_filter(filter, description, mime_type)`, `add_option(name, values, default_value_index)`, `clear_filename_filter()`, `clear_filters()`, `deselect_all()`, `get_favorite_list() static`, `get_line_edit()`, `get_option_default(option) const`, `get_option_name(option) const`, `get_option_values(option) const`, `get_recent_list() static`, `get_selected_options() const`, `get_vbox()`, `invalidate()`, `is_customization_flag_enabled(flag) const`, `popup_file_dialog()`, `set_customization_flag_enabled(flag, enabled)`, `set_favorite_list(favorites) static`, `set_get_icon_callback(callback) static`, `set_get_thumbnail_callback(callback) static`, `set_option_default(option, default_value_index)`, `set_option_name(option, name)`, `set_option_values(option, values)`, `set_recent_list(recents) static`.

## 7. LineEdit and TextEdit

Both are direct `Control` subclasses that shape their own text through `TextServer` (no Label/RichTextLabel inside), own
a lazily-created `PopupMenu` context menu with two sub-menus, and route editing through the `ui_text_*` input actions.
All paths below are relative to the Godot root.

Framing for luna: the observable requirements are the editing model (text buffer, caret(s), selection, undo grouping),
the key/mouse bindings, the event semantics and the drawing contract. Incidental Godot design (not required): the
class split LineEdit/TextEdit/CodeEdit, the context menu being a node-based `PopupMenu` child, TextEdit's `HScrollBar`/
`VScrollBar`/`Timer` children, the `Label` used as drag preview, `call_deferred` as the mechanism for coalescing
events (luna needs "at most once per frame, after the edit batch" semantics, not a message queue), and
`GDVIRTUAL` override hooks (luna can expose the same override points as callbacks/strategy components).

### 7.1 LineEdit

Role: single-line text input. `class LineEdit : public Control` (`scene/gui/line_edit.h:36`). Constructor
(`scene/gui/line_edit.cpp:3568-3583`): creates one shaped-text RID (`text_rid`), pushes an initial undo state, sets
`focus_mode = FOCUS_ALL`, cursor `CURSOR_IBEAM`, `mouse_filter = STOP`, enables `unhandled_key_input`, and calls
`set_editable(true)` (the member starts `false`, `line_edit.h:98`, so the setter's early-out is passed). Optional
constructor arg is the placeholder (`line_edit.h:465`).

Child nodes: none until needed. The context menu (`menu`, plus `menu_dir` and `menu_ctl` sub-menus) is created by
`_generate_context_menu()` on first right-click / `ui_menu` / `get_menu()` and added with
`add_child(menu, false, INTERNAL_MODE_FRONT)` (`line_edit.cpp:3215-3271`, `:2875-2880`). Drag preview is a fresh `Label`
with auto-translate disabled (`line_edit.cpp:1098-1106`).

**Coverage reference — Godot `LineEdit`** (declared `scene/gui/line_edit.h:36` (`: Control`); binds `scene/gui/line_edit.cpp:3339`; reference `doc/classes/LineEdit.xml`). An input field for single-line text.

| Configurable aspect (Godot property) | Type | Default | Bound at `line_edit.cpp` |
|---|---|---|---|
| `alignment` | HorizontalAlignment | `0` | 3500 |
| `backspace_deletes_composite_character_enabled` | bool | `false` | 3507 |
| `caret_blink` | bool | `false` | 3524 |
| `caret_blink_interval` | float | `0.65` | 3525 |
| `caret_column` | int | `0` | 3526 |
| `caret_force_displayed` | bool | `false` | 3527 |
| `caret_mid_grapheme` | bool | `false` | 3528 |
| `clear_button_enabled` | bool | `false` | 3508 |
| `context_menu_enabled` | bool | `true` | 3505 |
| `deselect_on_focus_loss_enabled` | bool | `true` | 3512 |
| `drag_and_drop_selection_enabled` | bool | `true` | 3513 |
| `draw_control_chars` | bool | `false` | 3515 |
| `editable` | bool | `true` | 3502 |
| `emoji_menu_enabled` | bool | `true` | 3506 |
| `expand_to_text_length` | bool | `false` | 3504 |
| `flat` | bool | `false` | 3514 |
| `icon_expand_mode` | LineEdit.ExpandMode | `0` | 3542 |
| `keep_editing_on_text_submit` | bool | `false` | 3503 |
| `language` | String | `""` | 3536 |
| `max_length` | int | `0` | 3501 |
| `middle_mouse_paste_enabled` | bool | `true` | 3510 |
| `placeholder_text` | String | `""` | 3499 |
| `right_icon` | Texture2D | — | 3541 |
| `right_icon_scale` | float | `1.0` | 3543 |
| `secret` | bool | `false` | 3531 |
| `secret_character` | String | `"•"` | 3532 |
| `select_all_on_focus` | bool | `false` | 3516 |
| `selecting_enabled` | bool | `true` | 3511 |
| `shortcut_keys_enabled` | bool | `true` | 3509 |
| `structured_text_bidi_override` | TextServer.StructuredTextParser | `0` | 3537 |
| `structured_text_bidi_override_options` | Array | `[]` | 3538 |
| `text` | String | `""` | 3498 |
| `text_direction` | Control.TextDirection | `0` | 3535 |
| `virtual_keyboard_enabled` | bool | `true` | 3519 |
| `virtual_keyboard_show_on_focus` | bool | `true` | 3520 |
| `virtual_keyboard_type` | LineEdit.VirtualKeyboardType | `0` | 3521 |

Overridden inherited defaults: `focus_mode` = `2`, `mouse_default_cursor_shape` = `1`.

Events (Godot signals; see the prose for firing rules): `editing_toggled(toggled_on: bool)` (line_edit.cpp:3450); `text_change_rejected(rejected_substring: String)` (line_edit.cpp:3448); `text_changed(new_text: String)` (line_edit.cpp:3447); `text_submitted(new_text: String)` (line_edit.cpp:3449).

Enumerated options:
- `MenuItems`: `MENU_CUT`=0, `MENU_COPY`=1, `MENU_PASTE`=2, `MENU_CLEAR`=3, `MENU_SELECT_ALL`=4, `MENU_UNDO`=5, `MENU_REDO`=6, `MENU_SUBMENU_TEXT_DIR`=7, `MENU_DIR_INHERITED`=8, `MENU_DIR_AUTO`=9, `MENU_DIR_LTR`=10, `MENU_DIR_RTL`=11, `MENU_DISPLAY_UCC`=12, `MENU_SUBMENU_INSERT_UCC`=13, `MENU_INSERT_LRM`=14, `MENU_INSERT_RLM`=15, `MENU_INSERT_LRE`=16, `MENU_INSERT_RLE`=17, `MENU_INSERT_LRO`=18, `MENU_INSERT_RLO`=19, `MENU_INSERT_PDF`=20, `MENU_INSERT_ALM`=21, `MENU_INSERT_LRI`=22, `MENU_INSERT_RLI`=23, `MENU_INSERT_FSI`=24, `MENU_INSERT_PDI`=25, `MENU_INSERT_ZWJ`=26, `MENU_INSERT_ZWNJ`=27, `MENU_INSERT_WJ`=28, `MENU_INSERT_SHY`=29, `MENU_EMOJI_AND_SYMBOL`=30, `MENU_MAX`=31
- `VirtualKeyboardType`: `KEYBOARD_TYPE_DEFAULT`=0, `KEYBOARD_TYPE_MULTILINE`=1, `KEYBOARD_TYPE_NUMBER`=2, `KEYBOARD_TYPE_NUMBER_DECIMAL`=3, `KEYBOARD_TYPE_PHONE`=4, `KEYBOARD_TYPE_EMAIL_ADDRESS`=5, `KEYBOARD_TYPE_PASSWORD`=6, `KEYBOARD_TYPE_URL`=7
- `ExpandMode`: `EXPAND_MODE_ORIGINAL_SIZE`=0, `EXPAND_MODE_FIT_TO_TEXT`=1, `EXPAND_MODE_FIT_TO_LINE_EDIT`=2

| Styleable part (theme item) | Kind | Default (`default_theme.cpp` line: value) | Bound at `line_edit.cpp` |
|---|---|---|---|
| `caret_color` | color | 427: `control_font_hover_color` = `Color(0.95, 0.95, 0.95, 1)` | 3558 |
| `clear_button_color` | color | 429: `control_font_color` = `Color(0.875, 0.875, 0.875, 1)` | 3563 |
| `clear_button_color_pressed` | color | 430: `control_font_pressed_color` = `Color(1, 1, 1, 1)` | 3564 |
| `font_color` | color | 422: `control_font_color` = `Color(0.875, 0.875, 0.875, 1)` | 3551 |
| `font_outline_color` | color | 426: `Color(0, 0, 0)` = `Color(0, 0, 0, 1)` | 3555 |
| `font_placeholder_color` | color | 425: `control_font_placeholder_color` = `Color(0.875, 0.875, 0.875, 0.6)` | 3556 |
| `font_selected_color` | color | 423: `control_font_pressed_color` = `Color(1, 1, 1, 1)` | 3553 |
| `font_uneditable_color` | color | 424: `control_font_disabled_color` = `Color(0.875, 0.875, 0.875, 0.5)` | 3552 |
| `selection_color` | color | 428: `control_selection_color` = `Color(0.5, 0.5, 0.5, 1)` | 3560 |
| `caret_width` | constant | 434: `1` = `1` | 3557 |
| `minimum_character_width` | constant | 432: `4` = `4` | 3559 |
| `outline_size` | constant | 433: `0` = `0` | 3554 |
| `font` | font | 419: `Ref<Font>()` | 3549 |
| `font_size` | font_size | 420: `-1` | 3550 |
| `clear` | icon | 436: `icons["line_edit_clear"]` | 3562 |
| `focus` | stylebox | 411: `focus` | 3547 |
| `normal` | stylebox | 409: `style_line_edit` | 3545 |
| `read_only` | stylebox | 417: `style_line_edit_read_only` | 3546 |

Operations (Godot methods, 25): `apply_ime()`, `cancel_ime()`, `clear()`, `delete_char_at_caret()`, `delete_text(from_column, to_column)`, `deselect()`, `edit(hide_focus)`, `get_menu() const`, `get_next_composite_character_column(column) const`, `get_previous_composite_character_column(column) const`, `get_scroll_offset() const`, `get_selected_text()`, `get_selection_from_column() const`, `get_selection_to_column() const`, `has_ime_text() const`, `has_redo() const`, `has_selection() const`, `has_undo() const`, `insert_text_at_caret(text)`, `is_editing() const`, `is_menu_visible() const`, `menu_option(option)`, `select(from, to)`, `select_all()`, `unedit()`.

#### 7.1.1 State model

| Field | Meaning | Source |
|---|---|---|
| `text` | committed text (UTF-32 String) | `line_edit.h:116` |
| `ime_text`, `ime_selection` | uncommitted IME/Alt-code composition, spliced into the shaped string at the caret | `line_edit.h:120-121`, `line_edit.cpp:3112-3114` |
| `caret_column` | 0..`text.length()`, clamped in `set_caret_column` | `line_edit.cpp:2287-2296` |
| `scroll_offset` | float, always `<= 0` (text shifted left) | `line_edit.cpp:2384` |
| `selection {begin,end,start_column,enabled,creating,double_click,drag_attempt}` | `begin<end` always; `start_column` is the anchor | `line_edit.h:171-179` |
| `editing` | edit mode (caret drawn, keys accepted); distinct from focus | `line_edit.h:96` |
| `undo_stack` (`List<TextOperation{caret_column, scroll_offset, text}>`), `undo_stack_pos` (`nullptr` = at top) | snapshot-based undo | `line_edit.h:181-187` |
| `text_changed_dirty` | a deferred `_text_changed` is already queued | `line_edit.h:100` |
| `input_direction` | LTR/RTL caret preference for split carets; updated from inserted text | `line_edit.h:146`, `line_edit.cpp:2436-2439` |

Shaping (`_shape`, `line_edit.cpp:3095-3144`): returns early if no font. Displayed string is: placeholder (translated)
when `text` and `ime_text` are both empty; else `secret_character.left(1)` (or `U"•"` if empty) repeated
`text.length()+ime_text.length()` when `secret`; else `text[0..caret] + ime_text + text[caret..]`. Direction:
`TEXT_DIRECTION_INHERITED` maps to layout RTL/LTR, others pass through. Sets `preserve_control = draw_control_chars`,
language = `language` or the control locale, applies `structured_text_parser(st_parser, st_args, t)` as BiDi override.
Stores `full_width`, calls `_fit_to_width()` (only for `HORIZONTAL_ALIGNMENT_FILL`: `shaped_text_fit_to_width(max(inner
width - icon width, full_width))`, `:3146-3159`), and calls `update_minimum_size()` when height changed or (with
`expand_to_text_length`) width changed (`:3134-3136`).

Re-shape triggers: alignment (`:1077-1086`), text direction (`:2169-2186`), language (`:2192-2198`), draw_control_chars
(`:2204-2213`), structured BiDi parser/options (`:2219-2235`), placeholder (`:2271-2281`), secret / secret_character
(`:2608-2636`), theme or layout-direction change (`:1345-1349`), translation change (`:1351-1355`), IME update
(`:1712`), every text mutation.

#### 7.1.2 Edit mode (`edit()` / `unedit()`) and focus

- `edit(hide_focus=false)` -> `_edit(true, hide_focus)` (`line_edit.cpp:56-58`). `_edit`: no-op outside tree; if not
  focused it only calls `grab_focus(hide_focus)` and returns, because FOCUS_ENTER re-enters `_edit` (`:60-68`); no-op if
  `!editable || editing`; applies `select_all_on_focus` (deferred to mouse-up via `pending_select_all_on_focus` when the
  left button is held, `:74-81`); sets `editing = true`, revalidates caret drawing, shows the virtual keyboard unless a
  select-all is pending (`:83-89`).
- `unedit()` (`:92-110`): `editing=false`, `apply_ime()` (commits composition), re-runs `set_caret_column` to refresh
  scroll, hides the virtual keyboard, deselects if `deselect_on_focus_loss_enabled && !drag_attempt`.
- `editing_toggled(bool)` is emitted by the caller sites, not by `edit/unedit` themselves:
  FOCUS_ENTER (`:1677-1683`), FOCUS_EXIT (`:1685-1692`), right-click (`:459-462`), middle-click (`:476-479`), left-click
  (`:579-583`), `ui_text_submit` when not editing (`:668-673`), submit (`:925-938`), `ui_cancel` (`:940-948`),
  `set_editable` (`:2587-2595`).
- FOCUS_ENTER starts editing only if none of `ui_up/ui_down/ui_left/ui_right` is pressed, i.e. keyboard focus
  navigation lands on the field without entering edit mode (`:1678-1682`); the user then presses Enter
  (`ui_text_submit`) to start editing (`:668-673`). It passes `virtual_keyboard_show_on_focus` as the keyboard flag.
- FOCUS_EXIT: `unedit()` + `editing_toggled(false)` if editing, else plain deselect rule (`:1685-1692`).
- Submit (`ui_text_submit`, Enter/KP_Enter): emits `text_submitted(text)` first, then, unless
  `keep_editing_on_text_submit`, `unedit()` + `editing_toggled(false)` and hide virtual keyboard (`:925-938`). Focus is
  kept.
- `ui_cancel` (Escape) while editing: `unedit()` + `editing_toggled(false)`; the event is always accepted (`:940-948`).
- `unhandled_key_input` returns immediately when not editing (`:413-417`), so "just focused, not editing" swallows no
  typing. Printable characters with modifiers (`unicode >= 32`) arrive here after shortcuts were not matched and are
  inserted, emitting `text_changed` synchronously (`:426-435`).
- `set_editable(false)` while editing exits edit mode; `set_editable(true)` while focused enters it (`:2580-2602`);
  also `update_minimum_size()` (read_only stylebox may differ).

Caret visibility: `caret_can_draw = (caret_force_displayed && !is_part_of_edited_scene()) || (editing && (window_has_focus
|| menu has focus) && has_focus())` (`line_edit.cpp:2085-2091`). Window focus in/out toggles `window_has_focus`
(`:1357-1367`). Context-menu focus enter/exit revalidate (`:3269-3270`).

#### 7.1.3 Caret, blink, mid-grapheme

- `set_caret_column(c)` clamps to `[0, text.length()]`, then (in tree) recomputes `scroll_offset` (`:2287-2388`):
  computes `x_ofs` per alignment (see 7.1.8) and `ofs_max = width - style.margin_right - icon_width(LTR only)`;
  caret pixel pair from `get_caret_pixel_pos()` (start/end of IME range); if `min <= x_ofs` scroll right by the
  difference, else if `max >= ofs_max` scroll left; then "show as much text as possible": if
  `text_width + scroll + x_ofs < ofs_max` set `scroll = ofs_max - x_ofs - text_width`; finally `scroll = min(0, scroll)`.
  Outside the tree it just sets `scroll_offset = 0` (`:2302-2305`). `NOTIFICATION_RESIZED` resets scroll to 0 and
  re-applies the caret (`:1339-1343`).
- Caret left/right step: grapheme-wise via `shaped_text_prev/next_character_pos`, or by 1 code point when
  `caret_mid_grapheme` (`:222-226`, `:260-264`). Clicks snap via `shaped_text_closest_character_pos` unless mid-grapheme
  (`:1915-1922`). `get_next/previous_composite_character_column(c)` error with `-1` when `c` outside `[0, len]` and
  return `c` itself at the ends (`:2394-2410`).
- Blink: `set_caret_blink_enabled` toggles internal processing; `draw_caret = !blink` (`:2027-2042`).
  INTERNAL_PROCESS accumulates delta and toggles `draw_caret` every `caret_blink_interval` (default 0.65 s) while
  `caret_can_draw` (`:1369-1378`). Interval must be `> 0` (`:2064`). `_reset_caret_blink_timer` (on every caret move,
  key, left click while editing) forces the caret visible and restarts the timer (`:2068-2076`).
- `caret_force_displayed`: caret drawn even without focus/editing (not in the edited scene in the editor) (`:2048-2057`,
  `:2090`).
- Split / BiDi caret: `shaped_text_get_carets` returns leading (`l_caret`) and trailing (`t_caret`) rects;
  `get_caret_pixel_pos` picks the one whose direction matches `input_direction` (`:1990-1994`). Draw: if `l_dir == AUTO`
  a 6*w-wide marker on top; if both exist with different directions, two 3*w direction flags (`:1602-1618`).

#### 7.1.4 Selection

| Gesture | Effect | Source |
|---|---|---|
| Left press | `apply_ime`; clear-button hit -> press_attempt and return; move caret to pixel; deselect, `start_column = caret`, `creating = true` | `line_edit.cpp:503-576` |
| Left press inside existing selection (not double-click, not secret, `drag_and_drop_selection_enabled`) | keep selection, `drag_attempt = true` (drag-out candidate) | `:566-571` |
| Shift+left press | `shift_selection_check_pre(true)` then `selection_fill_at_caret()`, `creating = true` | `:514-522` |
| Double-click | select the word (pair from `shaped_text_get_word_breaks`) containing the caret, caret at word end, `double_click=creating=true`, record time/pos; copy to primary clipboard (not when secret) | `:542-563` |
| Triple-click (non-double press within 600 ms and < 5 px of last double-click) | select all, caret to 0, primary clipboard = text | `:526-541` |
| Drag (left held) while `creating` | caret to pixel, `selection_fill_at_caret`; after a double-click, extend to whole-word boundaries, caret at begin or end depending on side of `start_column` | `:632-657` |
| Left release | primary clipboard = selection; clear-button release over button -> `clear()`; if `!creating && !double_click` deselect; clear `creating`, `double_click`, `drag_attempt` (unless dragging); pending select-all applied; show virtual keyboard if editable | `:585-615` |
| Shift + caret action | anchor at `start_column` (`shift_selection_check_pre`), caret moves, `selection_fill_at_caret` (`begin=min, end=max, enabled = begin != end`) | `:1844-1857`, `:2545-2561` |
| Caret left/right without shift while a selection exists | caret jumps to selection begin/end and deselects (no movement) | `:196-200`, `:234-238` |

- All selection paths are gated by `selecting_enabled` in `selection_fill_at_caret`, `select_all`, `select`
  (`:2546`, `:2564`, `:2643`); disabling deselects (`:2956-2966`). Double/triple click additionally require non-empty
  text (`:525`).
- `select(from=0, to=-1)`: `(0,0)` deselects; `from` clamped to `[0,len]`; `to < 0 || to > len` -> `len`;
  `from >= to` is a no-op (`:2642-2674`). `select_all()` on empty text just sets caret 0 (`:2563-2578`).
- `get_selection_from_column/to_column` return `-1` with an error when there is no selection (`:2517-2525`).
- `deselect_on_focus_loss_enabled`: focus exit/unedit deselect; enabling it while unfocused with a selection deselects
  immediately (`:2972-2981`).
- `select_all_on_focus`: applied by `_edit` (`:74-81`); `clear_pending_select_all_on_focus()` cancels a pending one
  (`:3073-3075`).

#### 7.1.5 Editing operations and key bindings

Dispatch order in `gui_input` (`line_edit.cpp:439-1075`): mouse buttons -> mouse motion -> `ui_text_submit` when not
editing -> `ui_menu` (context menu) -> shortcut group A (copy, select_all, cut; work even when not editing) ->
**return if not editing** -> Alt/Unicode composition -> release events dropped -> submit -> cancel -> shortcut group B
(paste/undo/redo) -> backspace family -> delete family -> caret movement (matched with Shift stripped, Shift drives
selection, `:1007-1010`) -> swap input direction -> plain character insert. Each matched action calls `accept_event()`.
Shortcut groups need `shortcut_keys_enabled` (`:690`, `:950`). Matching uses `is_action(name, exact=true)`.

| Action (default keys, `core/input/input_map.cpp`) | LineEdit behaviour | Source |
|---|---|---|
| `ui_copy` (Ctrl/Cmd+C, Ctrl/Cmd+Insert; `:540-543`) | `copy_text()`: clipboard = selection if any and not secret | `line_edit.cpp:691-695`, `:1748-1752` |
| `ui_text_select_all` (Ctrl/Cmd+A; `:774-775`) | `select()` with defaults = select all | `:697-701` |
| `ui_cut` (Ctrl/Cmd+X, Shift+Delete; `:535-538`) | `cut_text()` if editable (copy + `selection_delete`), else copy | `:703-711`, `:1754-1759` |
| `ui_menu` (Menu key; `:802-803`) | open context menu at caret x, vertically centred, grab menu focus | `:676-688` |
| `ui_text_submit` (Enter, KP Enter; `:805-808`) | not editing: start editing; editing: submit (7.1.2) | `:668-673`, `:925-938` |
| `ui_cancel` (Escape; `:469-471`) | leave edit mode; cancels pending Unicode entry first | `:908-918`, `:940-948` |
| `ui_paste` (Ctrl/Cmd+V, Shift+Insert; `:549-552`) | `paste_text()`: clipboard with escapes stripped (`strip_escapes`), replaces selection, deferred `text_changed` | `:951-955`, `:1761-1783` |
| `ui_undo` (Ctrl/Cmd+Z; `:554-556`) / `ui_redo` (Ctrl/Cmd+Shift+Z, Ctrl/Cmd+Y; `:558-561`) | `undo()` / `redo()` | `:958-968` |
| `ui_text_backspace_all_to_left` (none; macOS Cmd+Backspace; `:621-626`) | delete `text[0..caret]`, caret 0 | `:972-976`, `:297-303` |
| `ui_text_backspace_word` (Ctrl+Backspace; macOS Alt+Backspace; `:613-619`) | delete back to previous word start (`word_breaks` start < caret; 0 if none) | `:977-981`, `:305-323` |
| `ui_text_backspace` (Backspace, Shift+Backspace; `:608-611`) | `delete_char()`: 1 code point, or whole composite char when `backspace_deletes_composite_character_enabled` and not mid-grapheme | `:982-986`, `:2093-2107` |
| `ui_text_delete_all_to_right` (none; macOS Cmd+Delete; `:640-645`) | truncate at caret | `:989-993`, `:343-348` |
| `ui_text_delete_word` (Ctrl+Delete; macOS Alt+Delete; `:632-638`) | delete to next word end (`word_breaks` end > caret; len if none) | `:994-998`, `:350-366` |
| `ui_text_delete` (Delete; `:628-630`) | delete next grapheme (or 1 code point if mid-grapheme) | `:999-1003`, `:367-376` |
| `ui_text_caret_word_left` (Ctrl+Left; macOS Alt+Left; `:653-659`) | previous word start; 0 if none | `:1012-1016`, `:204-220` |
| `ui_text_caret_left` (Left; `:649-651`) | previous grapheme | `:1017-1021` |
| `ui_text_caret_word_right` (Ctrl+Right; macOS Alt+Right; `:665-671`) | next word end; len if none | `:1022-1026`, `:242-258` |
| `ui_text_caret_right` (Right; `:661-663`) | next grapheme | `:1027-1031` |
| `ui_text_caret_up` (Up), `ui_text_caret_line_start` (Home; macOS Ctrl+A, Cmd+Left, Home), `ui_text_caret_page_up` (PageUp) | caret to 0 | `:1034-1038` |
| `ui_text_caret_down` (Down), `ui_text_caret_line_end` (End; macOS Ctrl+E, Cmd+Right, End), `ui_text_caret_page_down` (PageDown) | caret to len | `:1039-1043` |
| `ui_swap_input_direction` (Ctrl/Cmd+`; `input_map.cpp:873-875`) | toggle `input_direction` LTR/RTL and refresh caret | `:1046-1050`, `:186-193` |
| `ui_unicode_start` (Ctrl+Shift+U; `:811-812`) | start hex code-point entry (`ime_text = "u"`) | `:741-754` |
| any key with `unicode >= 32`, no Ctrl/Alt/Meta | delete selection, insert char, deferred `text_changed` | `:1056-1074` |

Word boundaries come only from `TS->shaped_text_get_word_breaks(text_rid)` (flat array of `[start,end]` pairs), so
punctuation/space handling is the TextServer's word-break rule, not LineEdit's (`:207`, `:245`). Backspace/delete with a
selection just delete the selection (`:288-291`, `:334-337`). All edit ops are no-ops when `!editable`
(`:284-286`, `:330-332`, `:1762`, `:1797`, `:1823`).

Alt-code composition (editing only; `line_edit.cpp:724-918`): Alt+KP_Add starts hold-mode Unicode hex (`"u"`), Alt+KP1..9
starts OEM decimal (`"o<n>"`, maps 1-255 through `alt_code_oem437`), Alt+KP0 starts Windows decimal (`"w"`, maps through
`alt_code_cp1252`); digits/hex letters append (`<<4` hex, `*10` decimal), Backspace removes a digit, value capped at
0x10FFFF; releasing Alt (hold mode) or `ui_text_submit`/`ui_accept` (press mode) commits a code point if it is in
`(0x31, 0xD800) ∪ (0xDFFF, ..]`; `ui_cancel` aborts press mode. The partial code is shown as IME text.

`max_length` (0 = unlimited): `insert_text_at_caret` truncates the inserted string to `max_length - text.length()` and
emits `text_change_rejected(rejected_substring)` with the cut tail (`line_edit.cpp:2423-2431`). `set_max_length` errors
on negative and re-applies via `set_text(text)` (truncating existing text, `:2535-2539`).

Insert path: `insert_text_at_caret` splices at caret, reshapes, updates `input_direction` from the dominant direction of
the inserted range, advances caret by inserted length (`:2423-2445`). It does **not** emit `text_changed`; callers
do (directly or deferred).

`delete_text(from, to)` errors unless `0 <= from <= to <= len`; caret shifts left by the overlap
(`caret - clamp(caret - from, 0, to - from)`), deferred `text_changed` (`:2109-2124`).

#### 7.1.6 Events (signals) and text_changed timing

| Event | Args | Fires when | Programmatic? | Timing / order |
|---|---|---|---|---|
| `text_changed` | `new_text: String` | text content changed by user editing, paste, drop, middle-click paste, alt-code commit, control-char insert, `delete_text`, `delete_char`, `undo`, `redo`, `clear` (if was non-empty) | `set_text`, `set_text_with_selection`, `set_max_length`, `insert_text_at_caret` do **not** fire it; `delete_text`, `delete_char`, `clear`, `undo`, `redo` do | **deferred & coalesced** (once per frame, flag `text_changed_dirty`) for the gui typing, paste, drop, Delete and delete-word paths (all via `delete_text`/`insert_text_at_caret`) (`line_edit.cpp:1065-1071`, `:1776-1781`, `:1158-1163`, `:2118-2123`); **immediate** for `delete_char` (plain Backspace), backspace-all-to-left, delete-all-to-right, unhandled-key typing, undo/redo/clear (`:2106`, `:301`, `:346`, `:432`, `:1819`, `:1841`, `:2246`). An immediate emission resets the dirty flag, so a pending deferred call later emits again with the same text. `_text_changed` also commits an undo snapshot after emitting (`:3077-3080`). |
| `text_change_rejected` | `rejected_substring` | an insertion exceeded `max_length`; arg is the truncated tail | yes (any `insert_text_at_caret`, incl. `set_text` via `set_max_length`) | immediate, **before** the (truncated) text is inserted, hence before `text_changed` (`:2424-2431`) |
| `text_submitted` | `new_text` | `ui_text_submit` (Enter/KP Enter) pressed while editing | user only | immediate; precedes `editing_toggled(false)` (`:925-938`) |
| `editing_toggled` | `toggled_on: bool` | edit mode entered/left (focus enter/exit, click, Enter, Escape, `set_editable`) | `edit()`/`unedit()` do **not** emit it; the call sites do (7.1.2) | immediate, emitted after the state change |

Re-entrancy note: handlers of `text_changed` run either during input processing (immediate paths) or at the end of the
frame (deferred paths); `text_change_rejected` handlers run while the LineEdit is mid-insert (caret/selection not yet
updated). luna should specify a single rule (e.g. emit after the edit is fully applied, coalesced per frame) and
document the Godot ordering as the reference for tests.

Details:

- `set_text(t)` = `_set_text(t, emit=false)`: `clear_internal()` (deselect, **clear undo stack**, caret 0, scroll 0),
  insert, push undo state if changed, caret forced back to 0 and scroll 0 (`:2126-2146`). No `text_changed` unless the
  scripting-only `_set_text(text, true)` is used (`line_edit.h:348`, `line_edit.cpp:3341`).
- `set_text_with_selection(t)` keeps the selection, clamped to the new length, no signal (`:2148-2167`).
- Typing (gui_input path), paste, drop, delete_text, middle-click paste, control-char insertion, alt-code commit emit
  `text_changed` **deferred** once per frame (coalesced by `text_changed_dirty`, `:1065-1071`, `:1776-1781`,
  `:2118-2123`, `:2831-2837`). `delete_char`, backspace-all, delete-all and the unhandled-key path emit synchronously
  through `_text_changed()` (`:2106`, `:301`, `:346`, `:432`).
- `_text_changed()` = emit `text_changed(text)` then `_clear_redo()` (which pushes the new undo snapshot)
  (`:3077-3085`). `undo`/`redo`/`clear` emit via `_emit_text_change()` without touching the stack (`:1819`, `:1841`,
  `:2246`).
- `clear()`: `clear_internal`, `_clear_redo`, `text_changed` only if it was non-empty; re-shows the virtual keyboard if
  editing (`:2241-2253`).
- Order on Enter: `text_submitted` -> `editing_toggled(false)` (`:926-930`).

#### 7.1.7 Undo/redo

Snapshot stack of full text + caret + scroll (`line_edit.h:181-187`). Initial snapshot in constructor (`:3570`).
`has_undo`: with `pos == nullptr` (top) needs `size > 1`, else `pos != front` (`:1785-1790`). `has_redo`: `pos != null
&& pos != back` (`:1792-1794`). `undo()`: requires editable; if at top moves `pos` to back; then steps to `prev`,
restores text/scroll, caret, emits `text_changed` (`:1796-1820`). `redo()` mirror (`:1822-1842`). `_clear_redo` pushes
a snapshot, drops everything after `pos`, pushes again (`:3161-3174`); `_clear_undo_stack` resets to one snapshot
(`:3176-3180`). Each deferred `_text_changed` therefore creates one undo step per frame of typing.

#### 7.1.8 Layout, alignment, scrolling, minimum size

- Min size (`line_edit.cpp:2458-2492`): width = `minimum_character_width (4) * font.get_char_size('W').x`; with
  `expand_to_text_length`, `max(that, full_width + caret_width)`; height = `max(shaped height, font height)`; right icon
  and (if enabled) clear icon add their width (the larger of the two) and raise height; plus
  `max(normal.min_size, read_only.min_size)`.
- Text x offset `x_ofs` (identical code in draw `:1409-1434`, `set_caret_at_pixel_pos` `:1865-1890`,
  `get_caret_pixel_pos` `:1931-1956`, `set_caret_column` `:2312-2337`): LEFT/FILL -> `margin_left` (RTL:
  `max(margin_left, width - ceil(margin_right + text_width))`); CENTER -> centred in the inner width while
  `scroll_offset == 0`, else `margin_left`; RIGHT -> mirror of LEFT. When a right icon or clear button is shown, icon
  width is subtracted (centre recomputed including icon width; RTL adds icon width on the left) (`:1457-1496`).
  Vertical: `y_ofs = style.offset.y + (height - style.min_height - text_height)/2` (`:1438-1439`).
- Text is drawn at `x_ofs + scroll_offset`; glyphs are culled to `[x_ofs, ofs_max]` (`:1529`, `:1544`) and selection
  rects clipped to the same band (`:1500-1516`) — there is no scissor/clip rect.
- `HORIZONTAL_ALIGNMENT_FILL` justifies the shaped text to the inner width (`_fit_to_width`, `:3146-3159`).
- `expand_to_text_length`: setter calls `update_minimum_size()` + `set_caret_column` (`:2892-2896`).

#### 7.1.9 Drawing (`NOTIFICATION_DRAW`, `line_edit.cpp:1380-1675`)

Order: (1) stylebox `normal` (or `read_only` when not editable), skipped when `flat` (`:1390-1398`); (2) `focus` stylebox
when focused (pointer-focus visibility per `gui/common/show_focus_state_on_pointer_event`, `:1400-1402`); (3) right icon
or clear icon at the right edge (left edge in RTL), vertically centred; modulate `(1,1,1,0.9)` (0.45 when read-only);
clear icon uses `clear_button_color` / `clear_button_color_pressed` while pressed-inside (`:1456-1474`);
(4) selection rects in `selection_color` (`:1500-1516`); (5) glyph outlines if `outline_size > 0` and outline alpha > 0
(`:1525-1540`); (6) glyphs: `font_selected_color` for glyphs fully inside the selection, else `font_color` /
`font_uneditable_color` / `font_placeholder_color` (placeholder wins); missing glyphs draw hex boxes (`:1541-1556`);
(7) caret(s) in `caret_color`, width `caret_width * max(1, base_scale)`; with empty text/placeholder a font-height caret
is placed per alignment (`:1558-1629`); (8) IME: underline of the composition range (height `caret_width`) and a
thicker (3x) bar under the IME selection (`:1630-1669`); (9) while editing, IME window position updated (`:1672-1674`).
`clear` button is shown only when text is non-empty and editable (`display_clear_icon`, `:1456`). Cursor shape is arrow
over the clear button or when read-only and nothing selectable (`:1169-1174`). Clear hit-test: RTL `x < margin_left +
icon_w`, else `x > width - icon_w - margin_right` (`:1176-1182`).

`right_icon` sizing (`_get_right_icon_size`, `:379-411`): ORIGINAL_SIZE = texture size; FIT_TO_TEXT = square of font
height; FIT_TO_LINE_EDIT = scale to control height (capped by width) times `right_icon_scale`. Icon `changed` re-fits and
updates min size (`:2995-3019`).

#### 7.1.10 Context menu

Built once (`line_edit.cpp:3215-3271`). Items in order: [`Emoji & Symbols`, separator — only with
`FEATURE_EMOJI_AND_SYMBOL_PICKER`] `Cut`, `Copy`, `Paste`, sep, `Select All`, `Clear`, sep, `Undo`, `Redo`, sep, submenu
`Text Writing Direction` (`menu_dir`: radio items Inherited/Auto/LTR/RTL), sep, check `Display Control Characters`,
submenu `Insert Control Character` (`menu_ctl`: LRM U+200E, RLM U+200F, LRE U+202A, RLE U+202B, LRO U+202D, RLO U+202E,
PDF U+202C, sep, ALM U+061C, LRI U+2066, RLI U+2067, FSI U+2068, PDI U+2069, sep, ZWJ U+200D, ZWNJ U+200C, WJ U+2060,
SHY U+00AD; codes at `:2730-2825`). All three menus' `id_pressed` -> `menu_option(id)` (`:3265-3267`).
Before each popup `_update_context_menu` (`:3273-3326`) sets accelerators from the first event of `ui_cut`, `ui_copy`,
`ui_paste`, `ui_text_select_all`, `ui_undo`, `ui_redo` (none when shortcuts disabled; `_get_menu_action_accelerator`
`:3190-3213`) and disables: Emoji when `!editable || !emoji_menu_enabled`; Cut/Paste/Clear/Insert-UCC when
`!editable`; Select All when `!selecting_enabled`; Undo/Redo when `!editable || !has_undo/redo`; refreshes radio/check
states. Right-click: `apply_ime`, if editable and no selection move caret to click; popup at mouse; enter edit mode
(`:445-466`). `menu_option(MENU_EMOJI_AND_SYMBOL)` calls `DisplayServer::show_emoji_and_symbol_picker()` (`:2826-2828`,
`:2848-2851`).

#### 7.1.11 IME, virtual keyboard, clipboard, drag and drop

- IME: `NOTIFICATION_OS_IME_UPDATE` while editing copies `DisplayServer::ime_get_text/selection`, ignores identical
  updates and non-empty text while the window lacks focus, deletes the selection when composition starts, reshapes and
  refreshes scroll (`line_edit.cpp:1694-1715`). `apply_ime()` commits (inserting `ime_text`, or the alt code)
  (`:166-184`); `cancel_ime()` drops it (`:153-164`). IME window placed at caret x, vertically centred, transformed by
  embedder and screen transform (`:133-147`). Every mouse press first calls `apply_ime()` (`:446`, `:469`, `:504`).
- Virtual keyboard: `show_virtual_keyboard()` passes text, global rect, `virtual_keyboard_type`, `max_length`, and the
  selection or caret (`:2255-2265`); shown on edit (if `virtual_keyboard_show_on_focus` via focus), on left release
  when editable (`:612-614`), hidden on unedit/submit (`:103-105`, `:931-933`).
- Middle-click paste (`middle_mouse_paste_enabled`, editable, `FEATURE_CLIPBOARD_PRIMARY`): `apply_ime`, read primary
  clipboard with escapes stripped, deselect, caret to click, enter edit mode, insert, deferred `text_changed`
  (`:468-493`). Primary clipboard is set on selection by double/triple click and on left release (`:538-540`,
  `:560-562`, `:586-588`); never in secret mode.
- Drag out: `get_drag_data` returns the selected string with a Label preview only when `drag_attempt && selection`
  (`:1092-1109`). Drag over: while a drag is active and droppable, the caret follows the mouse and is force-drawn
  (`:660-663`); `MOUSE_EXIT` stops that (`:1739-1744`). `can_drop_data`: editable and data is a String (`:1111-1118`).
  `drop_data` (`:1120-1167`): self-drop outside own selection moves the text (copy if Ctrl/Cmd held), inside own
  selection does nothing; external drop onto a selection replaces it; then selects the inserted range, grabs focus
  (hidden focus), deferred `text_changed`. A drop point of `(INF, INF)` keeps the caret (keyboard drag-and-drop).
  `DRAG_END` successful self-drag deletes the source selection unless Ctrl/Cmd (`:1721-1737`).

#### 7.1.12 Accessibility, editor hooks

Role `ROLE_TEXT_FIELD`, placeholder, read-only flag, actions set-selection / replace-selected / set-value /
show-context-menu; text sub-elements created from `text_rid` with the same x/y offset logic (`line_edit.cpp:1245-1337`).
Accessible name falls back to the translated placeholder (`:1217-1224`). In the editor, caret blink settings follow
`text_editor/appearance/caret/*` (`:1229-1238`, `:2882-2890`); luna can skip this.

#### 7.1.13 Oracles

There is no `tests/scene/test_line_edit.cpp` in 4.7.2; `grep -rl LineEdit tests/` finds only `tests/scene/test_spin_box.cpp`,
which uses LineEdit indirectly:

| Test | Checks |
|---|---|
| `tests/scene/test_spin_box.cpp:43` "Line edit and range defaults" | `SpinBox::get_line_edit()` non-null |
| `tests/scene/test_spin_box.cpp:82` "Prefix and suffix in line edit text" | after one `process(0)` the inner LineEdit text contains prefix `"px"` and suffix `"deg"` around value 42 |
| `tests/scene/test_spin_box.cpp:101` "Delegation to inner line edit" | `horizontal_alignment`, `editable`, `select_all_on_focus` forward to the LineEdit |
| `tests/scene/test_spin_box.cpp:131` "apply parses expression" | `le->set_text("10+5"); apply()` -> value 15; garbage text leaves value unchanged |

LineEdit behaviour must therefore be specified from the source above; recommended self-written oracles (mirroring the
TextEdit test style): `set_text` resets caret to 0 and clears undo; `max_length=3` + insert "abcde" -> text "abc",
`text_change_rejected("de")`; `select(2,-1)` on "hello" -> 2..5; `select(3,3)` no-op; Enter emits `text_submitted`
then `editing_toggled(false)`; typed chars emit one deferred `text_changed` per frame; undo after typing restores
previous snapshot.

### 7.A Coverage reference blocks

**Coverage reference — Godot `TextEdit`** (declared `scene/gui/text_edit.h:40` (`: Control`); binds `scene/gui/text_edit.cpp:7161`; reference `doc/classes/TextEdit.xml`). A multiline text editor.

| Configurable aspect (Godot property) | Type | Default | Bound at `text_edit.cpp` |
|---|---|---|---|
| `autowrap_mode` | TextServer.AutowrapMode | `3` | 7625 |
| `backspace_deletes_composite_character_enabled` | bool | `false` | 7617 |
| `caret_blink` | bool | `false` | 7648 |
| `caret_blink_interval` | float | `0.65` | 7649 |
| `caret_draw_when_editable_disabled` | bool | `false` | 7650 |
| `caret_mid_grapheme` | bool | `false` | 7652 |
| `caret_move_on_right_click` | bool | `true` | 7651 |
| `caret_multiple` | bool | `true` | 7653 |
| `caret_type` | TextEdit.CaretType | `0` | 7647 |
| `context_menu_enabled` | bool | `true` | 7615 |
| `custom_word_separators` | String | `""` | 7658 |
| `deselect_on_focus_loss_enabled` | bool | `true` | 7620 |
| `drag_and_drop_selection_enabled` | bool | `true` | 7621 |
| `draw_control_chars` | bool | `false` | 7666 |
| `draw_spaces` | bool | `false` | 7668 |
| `draw_tabs` | bool | `false` | 7667 |
| `editable` | bool | `true` | 7614 |
| `emoji_menu_enabled` | bool | `true` | 7616 |
| `empty_selection_clipboard_enabled` | bool | `true` | 7623 |
| `highlight_all_occurrences` | bool | `false` | 7662 |
| `highlight_current_line` | bool | `false` | 7663 |
| `indent_wrapped_lines` | bool | `false` | 7626 |
| `language` | String | `""` | 7672 |
| `middle_mouse_paste_enabled` | bool | `true` | 7622 |
| `minimap_draw` | bool | `false` | 7643 |
| `minimap_width` | int | `80` | 7644 |
| `placeholder_text` | String | `""` | 7612 |
| `scroll_fit_content_height` | bool | `false` | 7639 |
| `scroll_fit_content_width` | bool | `false` | 7640 |
| `scroll_horizontal` | int | `0` | 7638 |
| `scroll_past_end_of_file` | bool | `false` | 7636 |
| `scroll_smooth` | bool | `false` | 7634 |
| `scroll_v_scroll_speed` | float | `80.0` | 7635 |
| `scroll_vertical` | float | `0.0` | 7637 |
| `selecting_enabled` | bool | `true` | 7619 |
| `shortcut_keys_enabled` | bool | `true` | 7618 |
| `structured_text_bidi_override` | TextServer.StructuredTextParser | `0` | 7673 |
| `structured_text_bidi_override_options` | Array | `[]` | 7674 |
| `syntax_highlighter` | SyntaxHighlighter | — | 7661 |
| `tab_input_mode` | bool | `true` | 7627 |
| `text` | String | `""` | 7611 |
| `text_direction` | Control.TextDirection | `0` | 7671 |
| `use_custom_word_separators` | bool | `false` | 7657 |
| `use_default_word_separators` | bool | `true` | 7656 |
| `virtual_keyboard_enabled` | bool | `true` | 7630 |
| `virtual_keyboard_show_on_focus` | bool | `true` | 7631 |
| `wrap_mode` | TextEdit.LineWrappingMode | `0` | 7624 |

Overridden inherited defaults: `focus_mode` = `2`, `mouse_default_cursor_shape` = `1`.

Events (Godot signals; see the prose for firing rules): `caret_changed()` (text_edit.cpp:7683); `gutter_added()` (text_edit.cpp:7687); `gutter_clicked(line: int, gutter: int)` (text_edit.cpp:7686); `gutter_removed()` (text_edit.cpp:7688); `lines_edited_from(from_line: int, to_line: int)` (text_edit.cpp:7680); `text_changed()` (text_edit.cpp:7679); `text_set()` (text_edit.cpp:7678).

Enumerated options:
- `MenuItems`: `MENU_CUT`=0, `MENU_COPY`=1, `MENU_PASTE`=2, `MENU_CLEAR`=3, `MENU_SELECT_ALL`=4, `MENU_UNDO`=5, `MENU_REDO`=6, `MENU_SUBMENU_TEXT_DIR`=7, `MENU_DIR_INHERITED`=8, `MENU_DIR_AUTO`=9, `MENU_DIR_LTR`=10, `MENU_DIR_RTL`=11, `MENU_DISPLAY_UCC`=12, `MENU_SUBMENU_INSERT_UCC`=13, `MENU_INSERT_LRM`=14, `MENU_INSERT_RLM`=15, `MENU_INSERT_LRE`=16, `MENU_INSERT_RLE`=17, `MENU_INSERT_LRO`=18, `MENU_INSERT_RLO`=19, `MENU_INSERT_PDF`=20, `MENU_INSERT_ALM`=21, `MENU_INSERT_LRI`=22, `MENU_INSERT_RLI`=23, `MENU_INSERT_FSI`=24, `MENU_INSERT_PDI`=25, `MENU_INSERT_ZWJ`=26, `MENU_INSERT_ZWNJ`=27, `MENU_INSERT_WJ`=28, `MENU_INSERT_SHY`=29, `MENU_EMOJI_AND_SYMBOL`=30, `MENU_MAX`=31
- `EditAction`: `ACTION_NONE`=0, `ACTION_TYPING`=1, `ACTION_BACKSPACE`=2, `ACTION_DELETE`=3
- `SearchFlags`: `SEARCH_MATCH_CASE`=1, `SEARCH_WHOLE_WORDS`=2, `SEARCH_BACKWARDS`=4
- `CaretType`: `CARET_TYPE_LINE`=0, `CARET_TYPE_BLOCK`=1
- `SelectionMode`: `SELECTION_MODE_NONE`=0, `SELECTION_MODE_SHIFT`=1, `SELECTION_MODE_POINTER`=2, `SELECTION_MODE_WORD`=3, `SELECTION_MODE_LINE`=4
- `LineWrappingMode`: `LINE_WRAPPING_NONE`=0, `LINE_WRAPPING_BOUNDARY`=1
- `GutterType`: `GUTTER_TYPE_STRING`=0, `GUTTER_TYPE_ICON`=1, `GUTTER_TYPE_CUSTOM`=2

| Styleable part (theme item) | Kind | Default (`default_theme.cpp` line: value) | Bound at `text_edit.cpp` |
|---|---|---|---|
| `background_color` | color | 464: `Color(0, 0, 0, 0)` = `Color(0, 0, 0, 0)` | 7725 |
| `caret_background_color` | color | 474: `Color(0, 0, 0)` = `Color(0, 0, 0, 1)` | 7698 |
| `caret_color` | color | 473: `control_font_color` = `Color(0.875, 0.875, 0.875, 1)` | 7697 |
| `current_line_color` | color | 472: `Color(0.25, 0.25, 0.26, 0.8)` = `Color(0.25, 0.25, 0.26, 0.8)` | 7728 |
| `font_color` | color | 466: `control_font_color` = `Color(0.875, 0.875, 0.875, 1)` | 7714 |
| `font_outline_color` | color | 470: `Color(0, 0, 0)` = `Color(0, 0, 0, 1)` | 7719 |
| `font_placeholder_color` | color | 469: `control_font_placeholder_color` = `Color(0.875, 0.875, 0.875, 0.6)` | 7716 |
| `font_readonly_color` | color | 468: `control_font_disabled_color` = `Color(0.875, 0.875, 0.875, 0.5)` | 7715 |
| `font_selected_color` | color | 467: `Color(0, 0, 0, 0)` = `Color(0, 0, 0, 0)` | 7701 |
| `search_result_border_color` | color | 477: `Color(0.3, 0.3, 0.3, 0.4)` = `Color(0.3, 0.3, 0.3, 0.4)` | 7693 |
| `search_result_color` | color | 476: `Color(0.3, 0.3, 0.3)` = `Color(0.3, 0.3, 0.3, 1)` | 7692 |
| `selection_color` | color | 471: `control_selection_color` = `Color(0.5, 0.5, 0.5, 1)` | 7702 |
| `word_highlighted_color` | color | 475: `Color(0.5, 0.5, 0.5, 0.25)` = `Color(0.5, 0.5, 0.5, 0.25)` | 7729 |
| `caret_width` | constant | 481: `1` = `1` | 7696 |
| `line_spacing` | constant | 479: `Math::round(4 * scale)` = `4` | 7721 |
| `outline_size` | constant | 480: `0` = `0` | 7718 |
| `wrap_offset` | constant | 482: `10` = `10` | 7722 |
| `font` | font | 460: `Ref<Font>()` | 7712 |
| `font_size` | font_size | 461: `-1` | 7713 |
| `space` | icon | 458: `icons["text_edit_space"]` | 7710 |
| `tab` | icon | 457: `icons["text_edit_tab"]` | 7709 |
| `focus` | stylebox | 454: `focus` | 7706 |
| `normal` | stylebox | 453: `style_line_edit` | 7705 |
| `read_only` | stylebox | 455: `style_line_edit_read_only` | 7707 |

Operations (Godot methods, 161): `_backspace(caret_index) virtual`, `_copy(caret_index) virtual`, `_cut(caret_index) virtual`, `_handle_unicode_input(unicode_char, caret_index) virtual`, `_paste(caret_index) virtual`, `_paste_primary_clipboard(caret_index) virtual`, `add_caret(line, column)`, `add_caret_at_carets(below)`, `add_gutter(at)`, `add_selection_for_next_occurrence()`, `adjust_carets_after_edit(caret, from_line, from_col, to_line, to_col)`, `adjust_viewport_to_caret(caret_index)`, `apply_ime()`, `backspace(caret_index)`, `begin_complex_operation()`, `begin_multicaret_edit()`, `cancel_ime()`, `center_viewport_to_caret(caret_index)`, `clear()`, `clear_undo_history()`, `collapse_carets(from_line, from_column, to_line, to_column, inclusive)`, `copy(caret_index)`, `cut(caret_index)`, `delete_selection(caret_index)`, `deselect(caret_index)`, `end_action()`, `end_complex_operation()`, `end_multicaret_edit()`, `get_caret_column(caret_index) const`, `get_caret_count() const`, `get_caret_draw_pos(caret_index) const`, `get_caret_index_edit_order()`, `get_caret_line(caret_index) const`, `get_caret_wrap_index(caret_index) const`, `get_first_non_whitespace_column(line) const`, `get_first_visible_line() const`, `get_gutter_count() const`, `get_gutter_name(gutter) const`, `get_gutter_type(gutter) const`, `get_gutter_width(gutter) const`, `get_h_scroll_bar() const`, `get_indent_level(line) const`, `get_last_full_visible_line() const`, `get_last_full_visible_line_wrap_index() const`, `get_last_unhidden_line() const`, `get_line(line) const`, `get_line_background_color(line) const`, `get_line_column_at_pos(position, clamp_line, clamp_column) const`, `get_line_count() const`, `get_line_gutter_icon(line, gutter) const`, `get_line_gutter_item_color(line, gutter) const`, `get_line_gutter_metadata(line, gutter) const`, `get_line_gutter_text(line, gutter) const`, `get_line_height() const`, `get_line_ranges_from_carets(only_selections, merge_adjacent) const`, `get_line_width(line, wrap_index) const`, `get_line_with_ime(line) const`, `get_line_wrap_count(line) const`, `get_line_wrap_index_at_column(line, column) const`, `get_line_wrapped_text(line) const`, `get_local_mouse_pos() const`, `get_menu() const`, `get_minimap_line_at_pos(position) const`, `get_minimap_visible_lines() const`, `get_next_composite_character_column(line, column) const`, `get_next_visible_line_index_offset_from(line, wrap_index, visible_amount) const`, `get_next_visible_line_offset_from(line, visible_amount) const`, `get_pos_at_line_column(line, column) const`, `get_previous_composite_character_column(line, column) const`, `get_rect_at_line_column(line, column) const`, `get_saved_version() const`, `get_scroll_pos_for_line(line, wrap_index) const`, `get_selected_text(caret_index)`, `get_selection_at_line_column(line, column, include_edges, only_selections) const`, `get_selection_column(caret_index) const`, `get_selection_from_column(caret_index) const`, `get_selection_from_line(caret_index) const`, `get_selection_line(caret_index) const`, `get_selection_mode() const`, `get_selection_origin_column(caret_index) const`, `get_selection_origin_line(caret_index) const`, `get_selection_to_column(caret_index) const`, `get_selection_to_line(caret_index) const`, `get_sorted_carets(include_ignored_carets) const`, `get_tab_size() const`, `get_total_gutter_width() const`, `get_total_visible_line_count() const`, `get_v_scroll_bar() const`, `get_version() const`, `get_visible_line_count() const`, `get_visible_line_count_in_range(from_line, to_line) const`, `get_word_at_pos(position) const`, `get_word_under_caret(caret_index) const`, `has_ime_text() const`, `has_redo() const`, `has_selection(caret_index) const`, `has_undo() const`, `insert_line_at(line, text)`, `insert_text(text, line, column, before_selection_begin, before_selection_end)`, `insert_text_at_caret(text, caret_index)`, `is_caret_after_selection_origin(caret_index) const`, `is_caret_visible(caret_index) const`, `is_dragging_cursor() const`, `is_gutter_clickable(gutter) const`, `is_gutter_drawn(gutter) const`, `is_gutter_overwritable(gutter) const`, `is_in_mulitcaret_edit() const`, `is_line_gutter_clickable(line, gutter) const`, `is_line_in_viewport(line) const`, `is_line_wrapped(line) const`, `is_menu_visible() const`, `is_mouse_over_selection(edges, caret_index) const`, `is_overtype_mode_enabled() const`, `menu_option(option)`, `merge_gutters(from_line, to_line)`, `merge_overlapping_carets()`, `multicaret_edit_ignore_caret(caret_index) const`, `paste(caret_index)`, `paste_primary_clipboard(caret_index)`, `redo()`, `remove_caret(caret)`, `remove_gutter(gutter)`, `remove_line_at(line, move_carets_down)`, `remove_secondary_carets()`, `remove_text(from_line, from_column, to_line, to_column)`, `search(text, flags, from_line, from_column) const`, `select(origin_line, origin_column, caret_line, caret_column, caret_index)`, `select_all()`, `select_word_under_caret(caret_index)`, `set_caret_column(column, adjust_viewport, caret_index)`, `set_caret_line(line, adjust_viewport, can_be_hidden, wrap_index, caret_index)`, `set_gutter_clickable(gutter, clickable)`, `set_gutter_custom_draw(column, draw_callback)`, `set_gutter_draw(gutter, draw)`, `set_gutter_name(gutter, name)`, `set_gutter_overwritable(gutter, overwritable)`, `set_gutter_type(gutter, type)`, `set_gutter_width(gutter, width)`, `set_line(line, new_text)`, `set_line_as_center_visible(line, wrap_index)`, `set_line_as_first_visible(line, wrap_index)`, `set_line_as_last_visible(line, wrap_index)`, `set_line_background_color(line, color)`, `set_line_gutter_clickable(line, gutter, clickable)`, `set_line_gutter_icon(line, gutter, icon)`, `set_line_gutter_item_color(line, gutter, color)`, `set_line_gutter_metadata(line, gutter, metadata)`, `set_line_gutter_text(line, gutter, text)`, `set_overtype_mode_enabled(enabled)`, `set_search_flags(flags)`, `set_search_text(search_text)`, `set_selection_mode(mode)`, `set_selection_origin_column(column, caret_index)`, `set_selection_origin_line(line, can_be_hidden, wrap_index, caret_index)`, `set_tab_size(size)`, `set_tooltip_request_func(callback)`, `skip_selection_for_next_occurrence()`, `start_action(action)`, `swap_lines(from_line, to_line)`, `tag_saved_version()`, `undo()`.

## 8. CodeEdit and syntax highlighting

All paths relative to the Godot root. `CodeEdit` only adds to `TextEdit` (section on TextEdit covers caret, selection,
gutter API, line hiding storage, wrapping, scrolling, drawing of text). Character classes used everywhere below:
`is_symbol(c)` = `c != '_'` and `c` in `!`..`/`, `:`..`@`, `[`..`` ` ``, `{`..`~`, or tab/space
(`core/string/char_utils.h:127-129`). Note that digits and letters (incl. all non-ASCII) are *not* symbols.

### 8.1 CodeEdit

Role: `TextEdit` specialised for source code (`scene/gui/code_edit.h:36`). Adds three custom gutters, delimiter
(string/comment) tracking, line folding and code regions, indentation helpers, auto brace completion, a self-drawn
code-completion popup, a code hint (call-tip) box, symbol lookup / hover, line length guidelines and line-editing
commands.

**Coverage reference — Godot `CodeEdit`** (declared `scene/gui/code_edit.h:36` (`: TextEdit`); binds `scene/gui/code_edit.cpp:2977`; reference `doc/classes/CodeEdit.xml`). A multiline text editor designed for editing code.

| Configurable aspect (Godot property) | Type | Default | Bound at `code_edit.cpp` |
|---|---|---|---|
| `auto_brace_completion_enabled` | bool | `false` | 3214 |
| `auto_brace_completion_highlight_matching` | bool | `false` | 3215 |
| `auto_brace_completion_pairs` | Dictionary | `{ "\"": "\"", "'": "'", "(": ")", "[": "]", "{": "}" }` | 3216 |
| `code_completion_enabled` | bool | `false` | 3204 |
| `code_completion_prefixes` | String[] | `[]` | 3205 |
| `delimiter_comments` | String[] | `[]` | 3201 |
| `delimiter_strings` | String[] | `["' '", "\" \""]` | 3200 |
| `gutters_draw_bookmarks` | bool | `false` | 3189 |
| `gutters_draw_breakpoints_gutter` | bool | `false` | 3187 |
| `gutters_draw_executing_lines` | bool | `false` | 3191 |
| `gutters_draw_fold_gutter` | bool | `false` | 3197 |
| `gutters_draw_line_numbers` | bool | `false` | 3193 |
| `gutters_line_numbers_min_digits` | int | `3` | 3195 |
| `gutters_zero_pad_line_numbers` | bool | `false` | 3194 |
| `indent_automatic` | bool | `false` | 3210 |
| `indent_automatic_prefixes` | String[] | `[":", "{", "[", "("]` | 3211 |
| `indent_size` | int | `4` | 3208 |
| `indent_use_spaces` | bool | `false` | 3209 |
| `line_folding` | bool | `false` | 3182 |
| `line_length_guidelines` | int[] | `[]` | 3184 |
| `symbol_lookup_on_click` | bool | `false` | 3180 |
| `symbol_tooltip_on_hover` | bool | `false` | 3181 |

Overridden inherited defaults: `layout_direction` = `2`, `text_direction` = `1`.

Events (Godot signals; see the prose for firing rules): `breakpoint_toggled(line: int)` (code_edit.cpp:3220); `code_completion_requested()` (code_edit.cpp:3223); `symbol_hovered(symbol: String, line: int, column: int)` (code_edit.cpp:3230); `symbol_lookup(symbol: String, line: int, column: int)` (code_edit.cpp:3226); `symbol_validate(symbol: String)` (code_edit.cpp:3227).

Enumerated options:
- `CodeCompletionKind`: `KIND_CLASS`=0, `KIND_FUNCTION`=1, `KIND_SIGNAL`=2, `KIND_VARIABLE`=3, `KIND_MEMBER`=4, `KIND_ENUM`=5, `KIND_CONSTANT`=6, `KIND_NODE_PATH`=7, `KIND_FILE_PATH`=8, `KIND_PLAIN_TEXT`=9, `KIND_KEYWORD`=10
- `CodeCompletionLocation`: `LOCATION_LOCAL`=0, `LOCATION_PARENT_MASK`=256, `LOCATION_OTHER_USER_CODE`=512, `LOCATION_OTHER`=1024

| Styleable part (theme item) | Kind | Default (`default_theme.cpp` line: value) | Bound at `code_edit.cpp` |
|---|---|---|---|
| `bookmark_color` | color | 520: `Color(0.5, 0.64, 1, 0.8)` = `Color(0.5, 0.64, 1, 0.8)` | 3246 |
| `brace_mismatch_color` | color | 528: `Color(1, 0.2, 0.2)` = `Color(1, 0.2, 0.2, 1)` | 3278 |
| `breakpoint_color` | color | 521: `Color(0.9, 0.29, 0.3)` = `Color(0.9, 0.29, 0.3, 1)` | 3243 |
| `code_folding_color` | color | 524: `Color(0.8, 0.8, 0.8, 0.8)` = `Color(0.8, 0.8, 0.8, 0.8)` | 3234 |
| `completion_background_color` | color | 509: `Color(0.17, 0.16, 0.2)` = `Color(0.17, 0.16, 0.2, 1)` | 3263 |
| `completion_existing_color` | color | 511: `Color(0.87, 0.87, 0.87, 0.13)` = `Color(0.87, 0.87, 0.87, 0.13)` | 3265 |
| `completion_scroll_color` | color | 512: `control_font_pressed_color * Color(1, 1, 1, 0.29)` = `Color(1, 1, 1, 0.29)` | 3261 |
| `completion_scroll_hovered_color` | color | 513: `control_font_pressed_color * Color(1, 1, 1, 0.4)` = `Color(1, 1, 1, 0.4)` | 3262 |
| `completion_selected_color` | color | 510: `Color(0.26, 0.26, 0.27)` = `Color(0.26, 0.26, 0.27, 1)` | 3264 |
| `executing_line_color` | color | 522: `Color(0.98, 0.89, 0.27)` = `Color(0.98, 0.89, 0.27, 1)` | 3249 |
| `folded_code_region_color` | color | 525: `Color(0.68, 0.46, 0.77, 0.2)` = `Color(0.68, 0.46, 0.77, 0.2)` | 3235 |
| `line_length_guideline_color` | color | 531: `Color(0.3, 0.5, 0.8, 0.1)` = `Color(0.3, 0.5, 0.8, 0.1)` | 3272 |
| `line_number_color` | color | 529: `Color(0.67, 0.67, 0.67, 0.4)` = `Color(0.67, 0.67, 0.67, 0.4)` | 3252 |
| `completion_lines` | constant | 535: `7` = `7` | 3259 |
| `completion_max_width` | constant | 536: `50` = `50` | 3258 |
| `completion_scroll_width` | constant | 537: `6` = `6` | 3260 |
| `bookmark` | icon | 494: `icons["bookmark"]` | 3247 |
| `breakpoint` | icon | 493: `icons["breakpoint"]` | 3244 |
| `can_fold` | icon | 496: `icons["arrow_down"]` | 3236 |
| `can_fold_code_region` | icon | 498: `icons["region_unfolded"]` | 3238 |
| `completion_color_bg` | icon | 501: `icons["mini_checkerboard"]` | 3241 |
| `executing_line` | icon | 495: `icons["arrow_right"]` | 3250 |
| `folded` | icon | 497: `icons["arrow_right"]` | 3237 |
| `folded_code_region` | icon | 499: `icons["region_folded"]` | 3239 |
| `folded_eol_icon` | icon | 500: `icons["text_edit_ellipsis"]` | 3240 |
| `completion` | stylebox | 489: `make_flat_stylebox(style_normal_color, 0, 0, 0, 0)` | 3255 |

Operations (Godot methods, 73): `_confirm_code_completion(replace) virtual`, `_filter_code_completion_candidates(candidates) virtual const`, `_request_code_completion(force) virtual`, `add_auto_brace_completion_pair(start_key, end_key)`, `add_code_completion_option(type, display_text, insert_text, text_color, icon, value, location)`, `add_comment_delimiter(start_key, end_key, line_only)`, `add_string_delimiter(start_key, end_key, line_only)`, `can_fold_line(line) const`, `cancel_code_completion()`, `clear_bookmarked_lines()`, `clear_breakpointed_lines()`, `clear_comment_delimiters()`, `clear_executing_lines()`, `clear_string_delimiters()`, `confirm_code_completion(replace)`, `convert_indent(from_line, to_line)`, `create_code_region()`, `delete_lines()`, `do_indent()`, `duplicate_lines()`, `duplicate_selection()`, `fold_all_lines()`, `fold_line(line)`, `get_auto_brace_completion_close_key(open_key) const`, `get_bookmarked_lines() const`, `get_breakpointed_lines() const`, `get_code_completion_option(index) const`, `get_code_completion_options() const`, `get_code_completion_selected_index() const`, `get_code_region_end_tag() const`, `get_code_region_start_tag() const`, `get_delimiter_end_key(delimiter_index) const`, `get_delimiter_end_position(line, column) const`, `get_delimiter_start_key(delimiter_index) const`, `get_delimiter_start_position(line, column) const`, `get_executing_lines() const`, `get_folded_lines() const`, `get_text_for_code_completion() const`, `get_text_for_symbol_lookup() const`, `get_text_with_cursor_char(line, column) const`, `has_auto_brace_completion_close_key(close_key) const`, `has_auto_brace_completion_open_key(open_key) const`, `has_comment_delimiter(start_key) const`, `has_string_delimiter(start_key) const`, `indent_lines()`, `is_in_comment(line, column) const`, `is_in_string(line, column) const`, `is_line_bookmarked(line) const`, `is_line_breakpointed(line) const`, `is_line_code_region_end(line) const`, `is_line_code_region_start(line) const`, `is_line_executing(line) const`, `is_line_folded(line) const`, `join_lines(line_ending)`, `move_lines_down()`, `move_lines_up()`, `remove_comment_delimiter(start_key)`, `remove_string_delimiter(start_key)`, `request_code_completion(force)`, `set_code_completion_selected_index(index)`, `set_code_hint(code_hint)`, `set_code_hint_draw_below(draw_below)`, `set_code_region_tags(start, end)`, `set_line_as_bookmarked(line, bookmarked)`, `set_line_as_breakpoint(line, breakpointed)`, `set_line_as_executing(line, executing)`, `set_symbol_lookup_word_as_valid(valid)`, `toggle_foldable_line(line)`, `toggle_foldable_lines_at_carets()`, `unfold_all_lines()`, `unfold_line(line)`, `unindent_lines()`, `update_code_completion_options(force)`.

Extra theme items not in the table (read from other types): `code_completion_icon_separation` = `ItemList`
`h_separation` (`scene/gui/code_edit.cpp:3256`); code hint box = `TooltipPanel` `panel`, text colour =
`TooltipLabel` `font_color` (`:3268-3269`); `normal`, `read_only` styleboxes, `font`, `font_size`, `line_spacing`
re-read for CodeEdit (`:3275-3283`). Theme cache fallbacks `code_completion_max_lines = 7`, `font_size = 16`,
`line_spacing = 1` (`scene/gui/code_edit.h:281,303,304`).

#### 8.1.1 Construction and internal children

Constructor (`scene/gui/code_edit.cpp:4126-4194`), in order:
- auto-indent prefixes `:` `{` `[` `(` (`:4128-4131`);
- brace pairs `(`→`)`, `{`→`}`, `[`→`]`, `"`→`"`, `'`→`'` (`:4134-4138`);
- string delimiters `" "` and `' '`, not line-only (`:4141-4142`);
- forces `layout_direction = LTR` and `text_direction = LTR` (`:4145-4146`) — these are the overridden defaults in
  the API table (code is LTR even in an RTL UI unless the user changes it);
- three gutters added through the TextEdit gutter API, all `GUTTER_TYPE_CUSTOM`, all initially not drawn:
  index 0 `"main_gutter"` (overwritable, custom draw `_main_gutter_draw_callback`), index 1 `"line_numbers"`
  (`_line_number_draw_callback`), index 2 `"fold_gutter"` (`_fold_gutter_draw_callback`) (`:4149-4174`);
- a one-shot internal `Timer` (front internal child) for symbol tooltips, wait 0.5 s, replaced on READY by project
  setting `gui/timers/tooltip_delay_sec` (`:4177-4181`, `:48-50`, `:65-66`);
- user signal `_fold_line_updated` (private; emitted after folding changes) (`:4184`);
- connects own signals: `lines_edited_from` → delimiter cache update, `text_set`, `text_changed`, `gutter_clicked`,
  `gutter_added`/`gutter_removed` → `_update_gutter_indexes` which re-finds the three gutters **by name**
  (`:4186-4193`, `:3371-3388`). User gutters may be added/removed; the code always looks gutters up by name.

Notifications (`:63-439`):
- `THEME_CHANGED`: main gutter width = `get_line_height()`; line-number gutter width recomputed; fold gutter width =
  `get_line_height() / 1.2`; clear line-number shaped-text cache (`:74-79`).
- `TRANSLATION_CHANGED`, `LAYOUT_DIRECTION_CHANGED`, `VISIBILITY_CHANGED`: clear line-number cache (`:81-88`).
- `DRAW`: draws code hint then completion popup, only when caret is visible (`:225-429`).
- `DRAG_BEGIN`: `cancel_code_completion()` (`:431-433`). `MOUSE_EXIT`: stop symbol tooltip timer (`:435-437`).
- Accessibility: completion list exposed as a MENU sub-element with MENU_ITEM children (`:89-223`); the focused
  accessibility element is the selected completion item while the popup is shown (`:52-61`).

#### 8.1.2 Main gutter: breakpoints, bookmarks, executing lines

State is a per-line bitmask stored as the main gutter's *line metadata*: `BREAKPOINT=1`, `BOOKMARK=2`,
`EXECUTING=4` (`scene/gui/code_edit.h:92-96`). Because it lives in TextEdit line gutter metadata, it moves with
lines on insert/remove and is merged on backspace (`merge_gutters`, `scene/gui/code_edit.cpp:1013`).
- The gutter is drawn iff any of `draw_breakpoints || draw_bookmarks || draw_executing_lines`
  (`:1495-1497`). Only `set_draw_breakpoints_gutter` makes the gutter clickable (`:1499-1503`).
- `set_line_as_breakpoint(line, b)`: `ERR_FAIL_INDEX` on line; updates mask and the `breakpointed_lines` map;
  **always** emits `breakpoint_toggled(line)` (even if unchanged) and redraws (`:1579-1591`).
  `set_line_as_bookmarked` / `set_line_as_executing`: mask only, no signal; out-of-range lines are rejected by TextEdit's gutter-metadata setter (`:1616-1620`,
  `:1645-1649`). `is_line_*` read the mask (`:1593-1595`, `:1622-1624`, `:1651-1653`). `clear_*` iterate all lines
  and unset (clear_breakpointed emits one signal per breakpointed line) (`:1597-1603`). `get_*_lines()` return
  ascending `PackedInt32Array` (`:1605-1613`).
- Breakpoint bookkeeping on edit (`_text_changed`, `:4088-4124`): after an edit, every previously breakpointed line
  `>= lines_edited_from` whose mask bit is gone is erased and `breakpoint_toggled(old_line)` emitted; if
  `old_line + lines_edited_changed` is breakpointed, `breakpoint_toggled(new_line)` is emitted too. So moving a
  breakpoint by inserting lines emits two signals (old, new). `set_text` uses `lines_edited_from = 0, to = 9999`
  (`:4082-4086`). Line metadata survives `set_text` for lines that still exist (`set_text("")` keeps a breakpoint
  on line 0) but `clear()` removes it; undo does not restore a removed breakpoint (`tests/scene/test_code_edit.cpp:102`, `:135`, `:369`). `lines_edited_changed` accumulates `to - from` of every `lines_edited_from` signal (`:4070-4080`).
- Click (`_gutter_clicked`, `:3338-3348`): Shift not held and breakpoints drawn → toggle breakpoint; Shift held and
  bookmarks drawn → toggle bookmark. (Shift state is polled from `Input`, not from the event.)
- Drawing (`_main_gutter_draw_callback`, `:1527-1576`), into the text canvas item, in order:
  1. breakpoint icon if line breakpointed, or hovering (not dragging, Shift not held): region inset by
     `size.x/6` on all sides; colour `breakpoint_color`, when hovered without Shift `lightened(0.3)` if set else
     `darkened(0.5)` (hover preview).
  2. bookmark icon if bookmarked, or hovering with Shift held: x inset `size.x/2` on the left, size reduced by
     `(size.x/2*1.1, size.y/4)`; colour `bookmark_color`, hovered-with-Shift lightened 0.3 / darkened 0.5.
  3. executing-line icon if drawn and line executing: inset `size.x/10`, `size.y/4`; colour `executing_line_color`.
  Icons are drawn with `draw_rect(region, tile=false, modulate)`.

#### 8.1.3 Line numbers gutter

- `gutters_draw_line_numbers` toggles gutter drawing (`:1674-1680`).
- Digit count `line_number_digits = max(line_numbers_min_digits, floor(log10(line_count)) + 1)` recomputed in
  `_text_changed` and in `set_line_numbers_min_digits` (`:4094`, `:1703`). Property hint range 1..5
  (`:3195`); default 3.
- Gutter width = `(line_number_digits + 1) * font.get_char_size('0', font_size).width` (`:1766-1768`).
- Text = `String::num_int64(line + 1).lpad(line_number_digits, padding)` where padding is `"0"` when
  `gutters_zero_pad_line_numbers` else `" "`; localized via `TranslationServer::format_number` when
  `localize_numeral_system` is on (`:1729-1732`). Shaped once per line and cached in `line_number_text_cache`
  (`:1723-1739`); cache cleared when digits change, padding changes, theme/translation/layout/visibility change
  (`:1689`, `:4095-4097`, `:78-87`).
- Placement: vertically centred in the region (`center - size/2`, plus ascent); x = region left in LTR, or
  `region.end.x - text_width` in RTL (`:1741-1749`). Not drawn when the region is outside the control (`:1718`).
- Colour: the line's gutter item colour, unless it is exactly `Color(1,1,1)` (the default), then `line_number_color`
  (`:1751-1754`).
- Click (`:3350-3358`): removes secondary carets, sets `SELECTION_MODE_LINE`, selects the whole line
  (`(line,0)`→`(line+1,0)`, or `(line,0)`→`(line,INT_MAX)` on the last line).

#### 8.1.4 Fold gutter

- `gutters_draw_fold_gutter` toggles drawing (`:1771-1773`); width `line_height / 1.2` (`:77`).
- Draw callback (`:1779-1810`): if the line can neither fold nor is folded → set that line's gutter cell
  non-clickable and draw nothing. Else clickable; region inset `size.x/10`, `size.y/6`. Code-region start lines draw
  `can_fold_code_region` (foldable) or `folded_code_region` (folded) tinted `folded_code_region_color` with alpha
  forced `>= 0.4`; other lines draw `can_fold` or `folded` tinted `code_folding_color`.
- Click (`:3361-3367`): folded → `unfold_line`, else if `can_fold_line` → `fold_line`.

#### 8.1.5 Delimiters (strings and comments) and the delimiter cache

Model (`scene/gui/code_edit.h:141-151`): an ordered list of `{type: STRING|COMMENT, start_key, end_key,
line_only}`. Keys must be all symbols (`is_symbol`), start key non-empty, start keys unique across *both* types
(`scene/gui/code_edit.cpp:3621-3645`; in the editor `"null"` is accepted as a start key, `:3623`).
`line_only = p_line_only || end_key.is_empty()` (`:3651`). Insertion keeps the list sorted by **descending start key
length** (longer keys checked first; insert position is the count of strictly longer keys before the first not
longer) (`:3637-3645`).
- Property form (`delimiter_strings`, `delimiter_comments`): array of `"start end"` strings, split on the first
  space; missing end → line-only (`:3693-3711`); getter rebuilds `"start"` or `"start end"` (`:3728-3737`). Default
  `delimiter_strings = ["' '", "\" \""]` (order as in API table), `delimiter_comments = []`.
- `remove_*_delimiter(start)` removes only if the found key has the same type (`:3662-3682`); `has_*` returns
  `type == requested` for the first key match (`:3684-3691`); `clear_*` removes all of that type (`:3713-3726`).
  Any change rebuilds the whole cache (`delimiter_cache.clear(); _update_delimiter_cache()`), and comment changes
  recompute code-region strings (`:3653-3659`).

Cache (`scene/gui/code_edit.h:154-189`): per line an ordered map `column+1 → delimiter index`, with `-1` meaning
"region ends here". Keys are **1-based** (start key stored at `from + 1`; a line-only region gets an end marker at
`line_length + 1`). A line whose last entry is a non-`-1` value carries the region into the next line. Empty lines
inside a region get `{0: region}`.

`_update_delimiter_cache(from, to)` (`scene/gui/code_edit.cpp:3413-3561`), triggered by `lines_edited_from`
(`:4070-4071`): inserts/removes cache rows to match the line delta, then rescans lines `from..to`, **extending
`end_line` by one** while the region state at the end of the last rescanned line differs from what was cached
(propagation of an opened/closed multiline region down the file) (`:3452-3455`, `:3556-3559`). Scan rules:
- Backslash skips the next character both before a start key and while searching for an end key (`:3462-3466`,
  `:3530-3533`).
- Entering: first delimiter (in sorted order) whose start key matches at `from`; if end key empty, line_only, or
  there is not room for the end key on this line, the region runs to end of line: line-only gets `[len+1] = -1`;
  otherwise the region continues to the next line (`:3471-3513`).
- End key search only considers symbol characters; on match, `[end_index + end_len] = -1`; if no match on a
  same-line start, no end marker is stored and the region continues (`:3516-3553`).

`is_in_string(line, col = -1)` / `is_in_comment(line, col = -1)` → delimiter index or `-1`
(`:2200-2202`, `:2229-2231`, impl `_is_in_delimiter` `:3563-3619`):
- With a column: walks the line's keys `<= column` (remember keys are col+1, so the opening quote's own column is
  *not* inside; the column right after the start key is), starting from the carried-in region of the previous
  line, and returns the region type-matched index.
- With `col == -1`: returns the index only if the **whole line, excluding leading/trailing whitespace**, is one
  region of that type (or the line is entirely inside a carried multiline region); `-1` otherwise.
- Returns `-1` when there are no delimiters or the line is beyond the cache.

`get_delimiter_start_position(line, col)` / `get_delimiter_end_position(line, col)` → `Vector2(column, line)` of the
region containing `(line, col)`; `(-1,-1)` when not in a region or no delimiters; errors on out-of-range line or
`col - 1 > line.size()` (`:2243-2343`). The returned x values are the cache keys (column after the start key /
column after the end key, i.e. 1-based positions), searching backwards/forwards across lines for multiline
regions. `get_delimiter_start_key(i)` / `get_delimiter_end_key(i)` index into the combined sorted list
(`:2233-2241`).

#### 8.1.6 Code regions

- Tags default `"region"` / `"endregion"` (`scene/gui/code_edit.h:134-135`); `set_code_region_tags(start, end)`
  rejects equal or empty tags (`scene/gui/code_edit.cpp:2141-2148`).
- Effective markers = `<comment start key><tag>` built from the **last** (i.e. shortest) comment delimiter that has
  no end key and is line-only (`:3391-3410`). No such delimiter → regions disabled (`is_line_code_region_*` false,
  `create_code_region` warns once and returns) (`:2104-2107`, `:2152-2154`).
- `is_line_code_region_start(line)` / `_end`: false inside a string (whole-line check); otherwise first
  whitespace-separated token of the stripped line equals the marker exactly (`#region Name` yes, `#regionName` no,
  `  #region` yes) (`:2150-2172`).
- `create_code_region()` (`:2098-2131`): needs a selection; per caret line-range (`get_line_ranges_from_carets(true,
  false)`) inserts `"\n" + end_marker` after the last line and a line `start_marker + " " + tr("New Code Region")`
  before the first, folds it; then removes secondary carets and selects the region name on the first region.

#### 8.1.7 Line folding

Folding is TextEdit line *hiding*: `line_folding = true` calls `_set_hiding_enabled(true)` (`:1813-1816`);
disabling unhides all lines (`scene/gui/text_edit.cpp:7744-7756`). A line is **folded** iff it is not hidden and
the next line is hidden (`scene/gui/code_edit.cpp:2072-2075`).

`can_fold_line(line)` (`:1822-1893`), evaluated in order:
1. `ERR_FAIL_INDEX`; false if folding disabled, line is last line, line is blank (strip_edges empty), line hidden, or
   already folded.
2. Region end line → false. Region start line → true iff a matching end exists (nested starts increase level)
   (`:1837-1855`).
3. Whole line in a comment or string (`is_in_comment(line)`/`is_in_string(line)` whole-line form): false unless the
   region starts on this line; if the region never ends → true; if it ends on this same line (a block of
   single-line comments/strings) → true only if the previous line is not part of the same block and the next line
   is (region-tag comment lines break comment blocks); else true iff the end line is also whole-line in the region
   (`:1857-1882`).
4. Otherwise: true iff the first following line that is non-blank and not whole-line string/comment has greater
   `get_indent_level` than this line (`:1884-1892`).

`_fold_line(line)` (`:1895-1966`) hides lines `line+1 .. end_line`:
- region start: up to the matching end-region line (inclusive) and sets the header line background to
  `folded_code_region_color`;
- comment/string block: to the delimiter end line, or for single-line blocks to the last consecutive line of the same
  kind (stopping before a region tag line for comments);
- indentation: every following line with indent > start (blank lines inside are skipped, trailing blank/comment
  lines with lower indent end it; a lower-indented line that is a comment/string does *not* end the scan).
Then collapses all carets inside the hidden range to the end of the header line (`collapse_carets`, `:1963`).

`_unfold_line(line)` (`:1968-1992`): works on a folded header *or* any hidden line: walks up to the header, unhides
following lines until the first non-hidden, and clears region header background. `fold_line`, `unfold_line`,
`fold_all_lines`, `unfold_all_lines` emit `_fold_line_updated` once if anything changed (`:1994-2032`).
`toggle_foldable_line(line)` (`:2034-2041`); `toggle_foldable_lines_at_carets()` toggles each distinct caret line
once, in sorted caret order (`:2043-2058`). `get_folded_line_header(line)` = nearest non-hidden line at or above
(`:2060-2070`). `get_folded_lines()` ascending (`:2087-2095`).

Auto-unfold: `_unhide_carets` override unfolds any caret / selection-origin line that became hidden (TextEdit calls
it after caret moves) (`:886-896`). Backspace at column 0 unfolds the previous line if hidden (`:999-1001`).
New-line on a folded line unfolds it (`:1345-1347`). Cut, move/delete/duplicate/join lines unfold the lines they touch.

Folded-line drawing (in TextEdit, using CodeEdit overrides `_get_folded_eol_icon` and `_get_code_folding_color`,
`scene/gui/code_edit.cpp:2969-2975`): after the last wrap row of a line whose next line is hidden, draw
`folded_eol_icon` at `x = end_of_text + icon_width/2`, vertically centred, colour `code_folding_color` with alpha 1
(`scene/gui/text_edit.cpp:1773-1782`). Clicking that icon (LMB press, x in `(left_margin, left_margin + icon_w + 3]`
where `left_margin = total_gutter_width + icon_w + line_width - h_scroll`) unfolds the line and shows a
pointing-hand cursor (`scene/gui/code_edit.cpp:589-600`, `:872-881`).

#### 8.1.8 Indentation

- `indent_size` (> 0, else error) also sets TextEdit `tab_size`; `indent_text` = `"\t"` or `indent_size` spaces
  (`:1068-1094`).
- `_calculate_spaces_till_next_right_indent(col) = indent_size - col % indent_size`;
  `_..._left_indent(col) = col % indent_size`, or `indent_size` when that is 0 (`:1285-1295`).
- `do_indent()` (action `ui_text_indent` = Tab): not editable → nothing; selection → `indent_lines()`; tabs →
  insert `"\t"` at carets; spaces → insert spaces up to the next tab stop at each caret (`:1124-1152`).
- `indent_lines()`: for every line of every caret line range, skip empty lines, insert `"\t"` or spaces to the next
  stop measured from the first non-whitespace column, at column 0 (`:1154-1182`).
- `unindent_lines()` (action `ui_text_dedent` = Shift+Tab): per line, remove one leading `\t`, or the spaces back
  to the previous stop from the first non-whitespace column (`:1184-1209`).
- `convert_indent(from=-1, to=-1)`: range defaults to whole text; errors on bad range; skips lines that are
  whole-line strings; converts only leading whitespace: to spaces replaces each `\t` by `indent_size` spaces; to
  tabs replaces each run of exactly `indent_size` spaces by `\t` (mixed runs reset the count); uses `set_line` to keep
  caret positions; one undo action (`:1211-1283`).
- Space-indent backspace: if the caret is within leading whitespace, backspace removes back to the previous indent
  stop (`:1026-1032`).
- `_new_line(split=true, above=false)` (`:1297-1406`), used by `ui_text_newline` (Enter), `ui_text_newline_blank`
  (Ctrl+Enter: split=false), `ui_text_newline_above` (Ctrl+Shift+Enter: split=false, above=true) (`:813-828`):
  copies the current line's leading indentation (re-expressed in `indent_text`: each tab or each full group of
  `indent_size` spaces becomes one `indent_text`; partial space groups are dropped). With `indent_automatic`, not
  above, caret column > 0 and the line not a whole-line comment: if the last non-whitespace char before the caret
  (ignoring trailing comments) is one of `indent_automatic_prefixes` (not inside a comment), add one extra
  `indent_text`; if the text right at the caret starts with that prefix's auto-brace close key (e.g. caret between
  `{` and `}`), also push the closer to its own line at the original indentation and leave the caret on the
  inner indented line. Split=false variants insert at line end (or line start when above) and place the caret at end
  of the new line.
- `indent_automatic_prefixes` stores only the first character of each string (`:1108-1114`).

#### 8.1.9 Auto brace completion and brace highlighting

Pairs are kept sorted by descending open-key length; open and close keys must be non-empty all-symbol strings;
duplicate open key errors (`:1426-1449`). Setting the dictionary property clears and re-adds (`:1451-1457`).
Lookups `has_auto_brace_completion_open_key`, `has_..._close_key`, `get_auto_brace_completion_close_key` (empty
string if none) (`:1467-1492`). `_get_auto_brace_pair_open_at_pos(line, col)` = first pair whose open key ends
exactly at `col`; `_close_at_pos` = first pair whose close key starts at `col` (`:3287-3335`).

Typing (`_handle_unicode_input_internal`, `:901-970`), when enabled, per caret:
- with a selection: delete it, insert the char, and if the char is an open key, re-insert the selected text plus the
  close key and put the caret before the close key (wraps the selection: `(sel)`).
- without selection (first rule that applies; caret finally moved to `cc + offset`, offset 1 unless skipping):
  1. char is a string delimiter and previous char is not a symbol and no close pair follows → plain insert
     (`don't` does not auto-close).
  2. next char exists and is not a symbol → plain insert (no auto-close before identifiers).
  3. a close key follows and its first char equals the typed char → **overtype**: no insertion, caret skips the whole
     close key.
  4. inside a comment, or inside a string while typing a string delimiter → plain insert.
  5. otherwise insert the char and, if the text now ends with an open key (multi-char keys allowed), insert its
     close key after the caret.
- Overtype mode removes the char under the caret first (`:919-925`).

Backspace (`_backspace_internal`, `:972-1042`): if the text before the caret ends with an open key, delete the
whole open key, and if the matching close key immediately follows, delete it too (`(|)` → `|`).

Confirming a completion also balances braces/quotes (see 8.1.10).

`auto_brace_completion_highlight_matching` sets TextEdit's `highlight_matching_braces_enabled` and redraws
(`:1417-1420`). Matching is done in TextEdit draw (`scene/gui/text_edit.cpp:976-1110`): for each caret, the char at
the caret if it is `[ { (` searches forward, the char before the caret if `] } )` searches backward, with a nesting
stack, skipping `"`/`'` quoted runs (handles backslash escapes). Both the brace and its match get an underline rect
(underline position/thickness of the font, at least 1 px × base_scale) in the glyph colour; an unmatched brace's
glyph colour becomes `brace_mismatch_color` (`scene/gui/text_edit.cpp:1709-1730`). The brace set is hard-coded,
independent of `auto_brace_completion_pairs`.

#### 8.1.10 Code completion

State machine: `inactive` → (request) → host fills options → `update_code_completion_options()` → filter →
`active` (popup drawn) or cancelled; `active` → confirm/cancel → `inactive`.

- `request_code_completion(force=false)` (`:2412-2454`): if script virtual `_request_code_completion` is
  implemented, call it and stop. If already active and all current options share one kind that is FILE_PATH,
  NODE_PATH or SIGNAL, do nothing (`:2417-2438`). `force` → emit `code_completion_requested`. Otherwise emit only
  if caret column > 0 and (caret in a string, or previous char not a symbol, or previous char is a completion
  prefix) or (previous char is a space and the one before it is a prefix).
- Trigger sources inside CodeEdit: `ui_text_completion_query` (Ctrl+Space, `core/input/input_map.cpp:565-566`)
  calls `request_code_completion(true)` when `code_completion_enabled` (`scene/gui/code_edit.cpp:712-716`); after a
  confirm whose last inserted char is a prefix, `request_code_completion()` (`:2645-2647`). Typing does **not**
  auto-request in CodeEdit itself (the script editor does that); typing only re-filters an active popup.
- `code_completion_prefixes` stores the first char of each non-empty string (`:2372-2380`).
- `add_code_completion_option(kind, display, insert, color = WHITE, icon = null, value = null, location =
  LOCATION_OTHER)` appends to a *submitted* list (`:2456-2466`). `update_code_completion_options(forced)` moves the
  submitted list to *sources*, clears submitted, and filters (`:2468-2473`). `value` of type `Color` draws a colour
  swatch; `location` ranks (lower = closer, `LOCAL=0`, `PARENT_MASK=256`, `OTHER_USER_CODE=512`, `OTHER=1024`,
  `scene/gui/code_edit.h:57-62`). Kinds are an index only (`CodeCompletionKind`); CodeEdit draws whatever `icon`
  and `font_color` the caller passed — it has no built-in per-kind icons or colours.
- `get_code_completion_options()` / `get_code_completion_option(i)` → dictionaries with keys `kind`,
  `display_text`, `insert_text`, `font_color`, `icon`, `location`, `default_value`; empty when inactive
  (`:2475-2511`). `get_code_completion_selected_index()` → `-1` when inactive (`:2513-2515`);
  `set_code_completion_selected_index(i)` ignored when inactive, errors on bad index (`:2517-2527`).
- `get_text_for_code_completion()`: full text with `U+FFFF` inserted at the (main) caret (`:2390-2410`).

Filtering (`_filter_code_completion_candidates_impl`, `:3749-4051`):
- If script virtual `_filter_code_completion_candidates(sources) -> Array[Dictionary]` exists: its result becomes
  the option list unsorted; base = `""`; empty → cancel (`:3752-3825`).
- Builtin: cancel if the char before the caret is `(` and not forced (`:3832-3835`). Determine the base string:
  at the char right after a closing quote → cancel; inside a string started on this line → base = text from the
  opening quote (including the start key) to the caret; char before caret is a space → base empty, remember whether
  the previous non-space is a word char; else base = word before the caret, where word chars are `> 32` and either
  `/` or non-symbol (`:3837-3875`). Cancel if base empty and the previous char (or previous char across one space) is
  not a prefix and the previous token is not a word (`:3879-3889`). Cancel if the base is numeric (`:3899-3902`).
- Per option: inside a string, options are re-quoted with the string's quote style (`'` when the string used `'`),
  preserving a 1-char literal prefix such as `&"..."` (`:3910-3927`); options with empty display are dropped.
  Empty base → keep all. Else keep only options whose lower-cased display contains the lower-cased base as a
  **subsequence**; among all possible subsequence alignments keep the best by the comparator below; matched
  segments `(start, len)` are stored for highlighting (`:3943-4017`). For displays longer than 50 chars a greedy
  single-alignment search is used (`:3944`, `:3959-3961`, `:3978-3980`).
- Cancel if nothing matched, or exactly one option matched and it equals the base exactly (`:4020-4030`).
- Sort with `CodeCompletionOptionCompare` (`:4032`, `:4201-4219`): compare the characteristics vector
  lexicographically (`core/object/script_language.cpp:626-657`): base empty → `[location]`; else
  `[number_of_segments, first_segment_starts_at_0 ? 0 : 1, case_mismatch_count, location, first_segment_start]`;
  ties → segment-by-segment earlier start first, then longer segment first; then natural case-insensitive
  display compare.
- Selection retention (`_should_reset_selected_option_for_new_options`, `:4054-4068`): selected index reset to 0
  if it is now out of range or any option at index `<= selected` changed display; otherwise kept.
- `code_completion_longest_line = min(max display width (+ line_height if colour swatch), completion_max_width *
  font_size)` (`:4046`); activates and redraws.

Confirm (`confirm_code_completion(replace=false)`, `:2529-2648`): no-op if not editable or inactive; script virtual
`_confirm_code_completion` overrides. Per caret, with the selected option:
- replace (`ui_text_completion_replace` = Shift+Tab/Shift+Enter): remove from `caret - base.length` to the end of
  the current word (first symbol), or inside a string to the end of the string, then insert `insert_text`.
- accept (`ui_text_completion_accept` = Tab/Enter/KP Enter, `core/input/input_map.cpp:568-578`): keep text after the
  caret that already matches the continuation of `insert_text` (skips it), remove the base, insert the remainder.
- then brace/quote merging: if the last inserted char is a string delimiter and the next char closes a pair and
  matches, delete the duplicate; else if an open pair ends at the caret and the next char matches the completion's
  last char, delete the duplicate; else if auto brace completion is on and an open key ends at the caret, insert its
  close key and keep the caret between (`func(` → `func(|)`); plus collapsing of an empty doubled pair
  (`:2600-2638`).
- finally `cancel_code_completion()`; if the main caret's last completion char is a prefix, re-request.
`cancel_code_completion()` resets forced/active/drag state and redraws (`:2650-2659`).

Keyboard while active (`gui_input`, `:718-788`; each matched with `is_action(..., exact=true)`):

| Action | Effect |
|---|---|
| `ui_up` / `ui_down` | selection −1 / +1 with **wrap-around** (`:719-744`) |
| `ui_page_up` / `ui_page_down` | ± `completion_lines`, clamped, no wrap (`:745-762`) |
| `ui_text_caret_line_start` / `_end` | cancel completion, then the key is processed normally (`:763-765`) |
| `ui_text_completion_replace` / `ui_text_completion_accept` | confirm (replace flag from the former) (`:766-770`) |
| `ui_cancel` | cancel (`:771-775`) |
| `ui_text_backspace` | `backspace()` then re-filter (`:776-781`) |
| `ui_left` / `ui_right`, or printable char (unicode ≥ 32, no Ctrl/Alt/Meta) | handled by TextEdit, then re-filter (`:783-787`, `:845-847`) |

Mouse while active (`:492-574`, `:648-666`): wheel up/down over the list moves the selection by 1 (no wrap);
LMB press selects `line_ofs + (y - rect.y) / line_height`, double click confirms; press on the scroll bar strip
starts scroll-drag mapping `y` to `percent * (count - 1)`; while dragging, motion updates; hovering the strip
switches its colour; clicks over the popup are consumed; any other mouse button event cancels completion and clears
the code hint. Pan gesture over the list moves the selection by one per accumulated delta of 1 (`:469-490`). Cursor
over popup/strip is arrow (`:860-866`).

Popup geometry and drawing (`NOTIFICATION_DRAW`, `:292-427`; identical layout duplicated for accessibility
`:107-214`):
- `lines = min(count, completion_lines)`; row height = `get_line_height()`; icon area = row×row square.
- `rect.width = longest_line + icon_separation + row_height + 2`, `rect.height = lines * row_height`.
- Vertical: below the caret (`y = caret_draw_pos.y + line_spacing/2`) if `caret.y + row + total_h (+hint if below)
  <= control height`; else above (`y = caret.y - total_h - row + line_spacing`) if it fits; if neither fits, the
  larger side wins and `lines` is reduced to fit (at least 1). A code hint pushes the popup further away on its side.
- Horizontal: `x = caret.x - width(base)` (aligns with the start of the typed word), shifted left to stay inside
  the control when it would overflow (including the scroll strip).
- Scroll strip width = `completion_scroll_width` only when `count > completion_lines`.
- First visible = `clamp((force_center if >= 0 else selected) - lines/2, 0, count - lines)` (selection kept
  centred).
- Draw order: `completion` stylebox around `rect` (offset by the stylebox offset, plus scroll width) → optional
  `completion_background_color` rect (if alpha > 0.01) → `completion_selected_color` rect on the selected row → per
  row: icon at 70 % of the icon area, centred; colour swatch (`default_value` is Color): in LTR a row-height square
  at the right end, with `completion_color_bg` checkerboard under translucent colours; in RTL at the left without
  checkerboard; `completion_existing_color` rects behind each matched segment; the display text as a `TextLine`
  (locale-shaped, left aligned or right aligned in RTL) in the option's `font_color` → scroll thumb
  `rect(x+width, y + ofs/count*h, scroll_width, h*completion_lines/count)` in `completion_scroll_color` or the
  hovered colour.

#### 8.1.11 Code hint

`set_code_hint(text)` (no-op if equal) resets the hint x anchor and redraws; `set_code_hint_draw_below(bool)`
(default true) (`:2346-2361`, `scene/gui/code_edit.h:205`). Drawing (`scene/gui/code_edit.cpp:236-289`):
- Text may contain `\n` (multiple lines) and `U+FFFF` markers: the first marker in the first line fixes the box x
  so the marker sits under the caret (`xpos = caret.x - width(prefix)`, computed once per hint); in each line, the
  span between the first and last `U+FFFF` is the current parameter: drawn with a 2 px underline and a translucent
  (`alpha × 0.2`) highlight rect in `TooltipLabel.font_color`; markers are removed before drawing.
- Box size = `TooltipPanel.panel` min size + `(max line width, lines*font_height + line_spacing*lines - 1)`. Below:
  `y = caret.y + line_spacing/2`; above: `y = caret.y - (box_h + row_height) + line_spacing`.
- Cleared by: `ui_cancel` (consumed), typing `)`, caret up/down/line start/end/page up/down actions (matched with
  Shift stripped), any mouse button outside the completion popup (`:576-577`, `:791-798`, `:830-841`).

#### 8.1.12 Symbol lookup and symbol tooltip

- `symbol_lookup_on_click` (`:2672-2675`). With Ctrl (Meta on macOS, `OS::prefer_meta_over_ctrl`) held and no mouse
  button pressed, mouse motion computes the word under the mouse (`get_lookup_word`: inside a single-line string the
  string contents, else `get_word`) and emits `symbol_validate(word)` when it differs from the current one
  (`:630-640`, `:2716-2733`). Pressing the modifier key does the same at the current mouse position; releasing it
  clears (`:686-700`). The host answers with `set_symbol_lookup_word_as_valid(bool)`: valid → the word becomes the
  lookup word, TextEdit underlines every whole-word case-sensitive occurrence in visible lines (only identifiers or
  words starting with `.`) in `font_color`/`font_readonly_color` and the cursor becomes a pointing hand
  (`:2735-2741`, `:851-854`, `scene/gui/text_edit.cpp:1618-1645`).
- LMB **release** with Ctrl/Cmd and a non-empty lookup word emits `symbol_lookup(word, line, column)` at the mouse
  position; the event still reaches TextEdit (`scene/gui/code_edit.cpp:603-618`).
- `get_text_for_symbol_lookup()` = full text with `U+FFFF` at the mouse position; `get_text_with_cursor_char(line,
  col)` same at an arbitrary position (marker omitted when col out of range) (`:2681-2714`).
- `symbol_tooltip_on_hover`: each mouse motion records the word under the mouse and restarts the one-shot timer;
  on timeout, if position valid, word non-empty and `Input.is_anything_pressed()` false → emit
  `symbol_hovered(word, line, column)` (`:642-646`, `:2755-2761`). Disabling stops the timer; mouse exit stops it.
- In RTL layout mouse x is mirrored (`size.x - x`) before hit testing (`:581-583`, `:625-628`).

#### 8.1.13 Line length guidelines

`line_length_guidelines: PackedInt32Array` (`:2662-2669`). Drawn from TextEdit's `_draw_guidelines()` hook before
text (`scene/gui/text_edit.cpp:1336`), implemented at `scene/gui/code_edit.cpp:441-466`: x = left stylebox margin +
total gutter width + width of `"0" * column` in the font − h_scroll; drawn only if strictly inside the text area
(excluding minimap) as a full-height 1 px line; the first guideline uses `line_length_guideline_color`, the others
that colour with alpha × 0.6; RTL mirrors x.

#### 8.1.14 Line editing commands

All wrap in one complex operation (single undo step) and multicaret edit. None is bound to a default `ui_*` action
in CodeEdit (the script editor binds them); they are public methods.
- `move_lines_up()` / `move_lines_down()` (`:2764-2839`): for each caret line range (moving down processes ranges in
  reverse), swap lines with the neighbour; ranges at the top/bottom are skipped; touched lines are unfolded; a
  selection ending at column 0 of the line after the range is adjusted so it keeps covering the same lines;
  viewport follows the caret.
- `delete_lines()` (`:2841-2862`): remove every line of every caret range, then deselect.
- `join_lines(line_ending = " ")` (`:2864-2900`): error if ending contains `\n`; for each line in each range (except
  the last line of the file), trim trailing whitespace of the line and leading whitespace of the next, join with
  `line_ending` (no separator if either side is empty).
- `duplicate_selection()` (`:2902-2938`): carets without selection duplicate their line (inserted above, so the
  caret ends on the second copy); selections are duplicated in place before the selection.
- `duplicate_lines()` (`:2940-2962`): duplicate each caret line range above itself.
- Cut override (`:1044-1065`): with no selection and `empty_selection_clipboard_enabled`, cut removes the caret
  lines (via `delete_lines`), unfolding first.
- Toggle comment is **not** a CodeEdit feature in 4.7 (no such method under `scene/`); it lives in the editor.

#### 8.1.15 Other input details

- IME composition active → mouse buttons go straight to TextEdit (`:494-498`).
- Alt-input (TextEdit `alt_input`) is checked before CodeEdit's key handling (`:670-673`).
- Non-key events go to TextEdit except mouse motion during a completion drag (`:676-683`).
- Bare modifier key presses (and all key releases other than the lookup modifier) are ignored (`:702-705`).

#### 8.1.16 Events (signals) — exact semantics

All are emitted synchronously with `emit_signal` from the call site named, unless stated. "Programmatic" = fires
from API calls too; "user" = only from input handling.

| Event (args) | Fires when | Programmatic? | Ordering / re-entrancy notes |
|---|---|---|---|
| `breakpoint_toggled(line)` | (a) every `set_line_as_breakpoint(line, b)` call, even if the state did not change (`scene/gui/code_edit.cpp:1589`); (b) gutter click toggles (`:3343`); (c) `clear_breakpointed_lines` once per breakpointed line, ascending (`:1597-1603`); (d) after edits that moved/removed breakpointed lines: `(old_line)` then, if it moved, `(new_line)` (`:4105-4119`) | yes (a, c, d) | (d) runs from CodeEdit's handler of TextEdit `text_changed`, which TextEdit emits **deferred** and coalesced (one emission per frame for any number of edits, only when inside the tree; `scene/gui/text_edit.cpp:9143-9161`); `lines_edited_changed` accumulates the line delta of all `lines_edited_from` signals since the last flush (`scene/gui/code_edit.cpp:4070-4080`). `set_text` instead goes through `text_set` (immediate) → `_text_set` → same logic with range 0..9999 (`:4082-4086`). Within (a) the mask is updated before emission, so handlers see the new state. |
| `code_completion_requested()` | `request_code_completion(force)` decides completion is wanted (rules in 8.1.10) (`:2441`, `:2449`, `:2451`) | yes | Handler is expected to call `add_code_completion_option(...)` then `update_code_completion_options(forced)` synchronously or later; nothing is shown until `update_code_completion_options`. Suppressed entirely if a script overrides `_request_code_completion`. User triggers: Ctrl+Space (`:712-716`) and re-request after confirm when the last char is a prefix (`:2645-2647`) — this re-request happens after the popup was cancelled. |
| `symbol_validate(symbol)` | Ctrl/Cmd held and the word under the mouse changed — on mouse motion with no buttons (`:631-636`) or on pressing the modifier (`:689-694`) | no (user only) | Host must answer with `set_symbol_lookup_word_as_valid(bool)`; may answer synchronously inside the handler (the pending word `symbol_lookup_new_word` is set before emission). Emitted with an empty string when moving off any word. |
| `symbol_lookup(symbol, line, column)` | LMB **release** with Ctrl/Cmd while a validated lookup word exists, at a valid mouse line (`:603-618`) | no | Emitted before TextEdit processes the same release; the lookup word is not cleared by the emission. |
| `symbol_hovered(symbol, line, column)` | symbol-tooltip timer timeout (`tooltip_delay_sec` after the last mouse motion) with a valid word and nothing pressed (`:2755-2761`) | no | Timer is a one-shot child; restarted by every motion; stopped on mouse exit and when disabled. Emitted from the timer's `timeout` (process frame), not from the input event. |
| `_fold_line_updated()` (private user signal) | after `fold_line`/`unfold_line`/`fold_all_lines`/`unfold_all_lines` changed anything (`:2001-2031`) | yes | Internal (editor uses it); once per call, not per line. |

Inherited TextEdit events also fire for CodeEdit edits (`text_changed`, `lines_edited_from`, `caret_changed`,
`gutter_clicked`, ...). Every CodeEdit editing command is one complex operation, so one undo step and one deferred
`text_changed`.

#### 8.1.17 Incidental vs required

- Incidental: CodeEdit being a TextEdit subclass; gutters implemented as named TextEdit custom gutters found by
  name; per-line gutter *metadata* as the store for breakpoint/bookmark/executing bits; the internal `Timer` child;
  the private `_fold_line_updated` user signal; the per-line `RBMap` delimiter cache layout and its 1-based keys
  (observable only through `get_delimiter_*_position` return values, which *are* API and tested); the completion
  popup being drawn inside the CodeEdit canvas rather than as a popup window; ScriptLanguage option struct reuse.
- Required (observable): gutter click semantics (Shift = bookmark), line-number text and gutter width formula,
  breakpoint signals following line moves, fold rules of `can_fold_line`, fold/unfold carets behaviour,
  `is_in_string`/`is_in_comment` return values incl. whole-line form, delimiter sort order (longest first),
  auto-brace typing/backspace results, completion filter/sort order and selection retention, confirm text results,
  popup placement rules (above/below, clamped to control), key bindings, line-command text results, CodeHighlighter
  colour map output.
- The completion popup is clipped to the CodeEdit's rect (it cannot extend past the control); a reimplementation
  as an overlay must keep the same placement rules if parity with tests that check `get_code_completion_*` and
  drawing is desired, but placement itself is not unit-tested.

#### 8.1.18 Oracles

See 8.4 (`tests/scene/test_code_edit.cpp`).

### 8.2 SyntaxHighlighter

Role: `Resource` base class that maps a TextEdit line to a colour map (`scene/resources/syntax_highlighter.h:39`).

**Coverage reference — Godot `SyntaxHighlighter`** (declared `scene/resources/syntax_highlighter.h:39` (`: Resource`); binds `scene/resources/syntax_highlighter.cpp:107`; reference `doc/classes/SyntaxHighlighter.xml`). Base class for syntax highlighters. Provides syntax highlighting data to a .

Operations (Godot methods, 7): `_clear_highlighting_cache() virtual`, `_get_line_syntax_highlighting(line) virtual const`, `_update_cache() virtual`, `clear_highlighting_cache()`, `get_line_syntax_highlighting(line)`, `get_text_edit() const`, `update_cache()`.

- Contract: `get_line_syntax_highlighting(line) -> Dictionary` of `{column(int): {"color": Color}}`. Keys are the
  column where a colour starts; the colour applies until the next key (`scene/gui/text_edit.cpp:1683-1694`).
- Caching (`scene/resources/syntax_highlighter.cpp:37-53`): results are cached per line in an ordered map. The
  script virtual `_get_line_syntax_highlighting` takes precedence over the native `_get_line_syntax_highlighting_impl`.
  Returns an empty dictionary when not attached to a TextEdit.
- Invalidation: on the TextEdit's `lines_edited_from(from, to)` all cached lines from `min(from,to) - 1` to the
  highest cached line are dropped (`:55-66`) — edits invalidate everything below (needed for multiline regions).
  `clear_highlighting_cache()` clears the map then calls `_clear_highlighting_cache` (script virtual overrides
  native) (`:68-75`). `update_cache()` = clear + `_update_cache` virtual, only when attached (`:77-87`).
- Attachment: `set_text_edit(te)` disconnects the old TextEdit (if still alive, checked by instance id), connects
  `lines_edited_from`, and calls `update_cache()` (`:89-101`). TextEdit calls it from `set_syntax_highlighter`
  (connecting the resource's `changed` signal) and again on every theme/cache update and on draw if the highlighter
  is bound to another TextEdit (`scene/gui/text_edit.cpp:7027-7042`, `:3435-3439`, `:935-937`). One highlighter
  instance can therefore serve one TextEdit at a time; the TextEdit property is `PROPERTY_USAGE_ALWAYS_DUPLICATE`
  (`scene/gui/text_edit.cpp:7661`).
- TextEdit's own second cache (`scene/gui/text_edit.cpp:9084-9119`): converts the dictionary into an ordered vector
  of `(column, Color)` (dictionary iteration order, i.e. insertion order — highlighters must insert keys in
  ascending column order); a missing `"color"` falls back to `font_color` / `font_readonly_color`. Returns empty while
  `setting_text`. Cleared on every text change, on `_update_caches` (theme), on IME change and when the highlighter
  emits `changed` (`:9144`, `:3439`, `:3489`, `:9116-9119`). When drawing, a colour whose alpha exceeds
  `font_readonly_color.a` is clamped to it in read-only mode (`:1687-1689`). The minimap uses the same map
  (`:1201`, `:1266`).

Oracles: none (no test under `tests/` references SyntaxHighlighter or CodeHighlighter; checked with grep).

### 8.3 CodeHighlighter

Role: generic data-driven highlighter for code (`scene/resources/syntax_highlighter.h:73`), used by TextEdit/CodeEdit
for non-GDScript text.

**Coverage reference — Godot `CodeHighlighter`** (declared `scene/resources/syntax_highlighter.h:73` (`: SyntaxHighlighter`); binds `scene/resources/syntax_highlighter.cpp:567`; reference `doc/classes/CodeHighlighter.xml`). A syntax highlighter intended for code.

| Configurable aspect (Godot property) | Type | Default | Bound at `syntax_highlighter.cpp` |
|---|---|---|---|
| `color_regions` | Dictionary | `{}` | 613 |
| `function_color` | Color | `Color(0, 0, 0, 1)` | 608 |
| `keyword_colors` | Dictionary | `{}` | 611 |
| `member_keyword_colors` | Dictionary | `{}` | 612 |
| `member_variable_color` | Color | `Color(0, 0, 0, 1)` | 609 |
| `number_color` | Color | `Color(0, 0, 0, 1)` | 606 |
| `symbol_color` | Color | `Color(0, 0, 0, 1)` | 607 |

Operations (Godot methods, 14): `add_color_region(start_key, end_key, color, line_only)`, `add_keyword_color(keyword, color)`, `add_member_keyword_color(member_keyword, color)`, `clear_color_regions()`, `clear_keyword_colors()`, `clear_member_keyword_colors()`, `get_keyword_color(keyword) const`, `get_member_keyword_color(member_keyword) const`, `has_color_region(start_key) const`, `has_keyword_color(keyword) const`, `has_member_keyword_color(member_keyword) const`, `remove_color_region(start_key)`, `remove_keyword_color(keyword)`, `remove_member_keyword_color(member_keyword)`.

Configuration:
- `keyword_colors` / `member_keyword_colors`: `{String: Color}`; `add_*`/`remove_*`/`set_*`/`clear_*` all call
  `clear_highlighting_cache()`; `get_*_color` of a missing key errors and returns `Color()`
  (`scene/resources/syntax_highlighter.cpp:426-490`).
- `color_regions`: `{"start end": Color}` (end optional → line-only) (`:539-565`). `add_color_region(start, end,
  color, line_only=false)`: keys must be all symbols, duplicate start errors; sorted by descending start length
  (insert position = number of strictly longer keys, no early break — differs slightly from CodeEdit's delimiter
  insertion) (`:492-518`). `line_only = line_only || end.is_empty()`.
- `number_color`, `symbol_color`, `function_color`, `member_variable_color` (setters clear the cache)
  (`:620-654`); `font_color` is taken from the TextEdit's `font_color` in `_update_cache` (`:422-424`). Hidden
  native-only `set_uint_suffix_enabled` allows `u` as a number suffix (`:616-618`).
- Note: setters clear only the highlighter's own cache; they do not emit `changed`, so the TextEdit's converted
  cache is refreshed on the next text/theme change, not immediately.

Algorithm `_get_line_syntax_highlighting_impl(line)` (`:120-416`), per line, using `text_edit->get_line_with_ime`:
1. Region carry-in: `color_region_cache[line]` stores the region open at end of line (`-1` none). For line > 0 it
   first computes all uncached lines between the last cached one and `line - 1` (recursive fill), then
   `in_region = cache[line-1]` (`:133-147`). An empty line inside a region carries it on (`:153-155`).
2. For each column `j`; default colour `font_color`:
   - If the char is a symbol or a region is open: skip backslash-escaped chars before a start key; try each region
     (sorted order) for a start key match. If end key empty / line-only / no room for end key: colour the rest of the
     line with the region colour (unless it is a `"` or `'` region with a backslash later in the line, which then
     continues normally to colour escapes); non-line-only regions mark the line as open (`:164-228`).
   - Inside a region: emit `{j: region_color}`, scan for the end key (symbols only); in `"`/`'` regions each
     backslash gets `symbol_color` and the char after the escaped char returns to the region colour; no end found →
     region stays open into the next line; resume after the end key (`:230-295`).
3. Numbers: digits; after a digit, `. x X _ f e E` (and `u` if enabled) continue the number when not in a word;
   `0x` enables hex digits (`:299-315`). Words start with ASCII letter or `_` and disable number colouring
   (`:317-327`).
4. Keywords: at the start of a word (non-symbol run) look up the whole run in `keyword_colors`, else
   `member_keyword_colors` — the latter only if the previous non-whitespace char is not `.` (`:333-359`).
5. Function names: a word followed (after optional spaces/tabs) by `(` → `function_color` (`:361-375`).
   Member variables: a word preceded by `.` → `member_variable_color` (`:377-386`). Symbols reset both.
6. Priority: keyword > member variable > function > symbol > number > default (`:393-403`).
7. A key is written only when the colour differs from the previous one (`:408-412`), so output keys are ascending.

Oracles: none in `tests/` (see 8.2).

### 8.4 Oracles: `tests/scene/test_code_edit.cpp`

Every TEST_CASE creates a `CodeEdit`, adds it to the scene root and grabs focus. `SEND_GUI_ACTION(name)` sends the
action's default key event through `gui_input`; `MessageQueue::flush()` is called where the deferred `text_changed`
must have run before checking `breakpoint_toggled`. File path prefix `tests/scene/test_code_edit.cpp` omitted below.

#### 8.4.1 TEST_CASE "line gutters" (`:45-840`)

- `:50` breakpoints (with `SIGNAL_WATCH("breakpoint_toggled")`):
  - `:53` draw breakpoints gutter: setter/getter round-trip.
  - `:61` set line as breakpoint: lines `-1` and `1` (only 1 line) error, stay false, **no signal**; `(0,true)` →
    true, `get_breakpointed_lines()[0]==0`, signal `[0]`; `(0,false)` → false, signal `[0]`.
  - `:87` clear breakpointed lines: clear with none → no signal; one at 0 then clear → signal `[0]`.
  - `:102` breakpoints and set text: text `"test\nline"`, bp 0; `set_text("")` + flush → line 0 **still**
    breakpointed, no signal. bp at 1, `set_text("")` + flush → removed, signal `[1]`.
  - `:135` breakpoints and clear: `clear()` (unlike `set_text("")`) removes bp on line 0, signal `[0]`; bp at 1 → also
    removed, signal `[1]`.
  - `:168` new lines, no text: bp 0 on empty line; `ui_text_newline` → 2 lines, bp moves to 1, signals `[0],[1]`;
    `ui_text_newline_blank` → 3 lines, bp 1→2, signals `[1],[2]`; `ui_text_newline_above` → 4 lines, bp 2→3.
  - `:202` new lines with text: line `"text"`, bp 0, caret at end; newline / newline_blank keep bp on 0, no signal;
    `ui_text_newline_above` with caret on 0 moves bp to 1, signals `[0],[1]`.
  - `:237` backspace: text `"\n\n"`, bp 1, caret line 2: backspace (joins line 2 into 1) keeps bp 1, no signal;
    second backspace (joins 1 into 0) removes it, signal `[1]`. Text `"\n\n"`, bp 2, caret line 1, backspace → bp
    at 1, signals `[2],[1]`.
  - `:279` delete: `"\n\n"`, bp 1, caret line 1, `ui_text_delete` → 2 lines, bp kept; caret line 0, delete → 1
    line, bp removed, signal `[1]`. bp 2, caret 0, delete → bp moves to 1, signals `[2],[1]`.
  - `:322` delete selection: `"\n\n"`, bp 1, `select(0,0,2,0)`, `delete_selection()` + flush → none, signal `[1]`.
    Text of 10 lines, bp 9, select (0,0)-(6,0), `ui_text_newline` → bp at 4, signals `[9],[4]`; then insert 5
    newlines (bp back at 9), select (0,0)-(6,0), insert 11 newlines → bp at 14, signals `[9],[14]`.
  - `:369` undo: after deleting the bp line, `undo()` does **not** restore the breakpoint, no signal.
- `:392` bookmarks (`:393-597`): same scenarios as breakpoints without signals: out-of-range `-1`/`1` ignored;
  `set_text("")` keeps bookmark on 0; `clear()` removes; newline on empty line moves it down; with text only
  newline_above moves it; backspace/delete merging the line removes it; delete selection removes; undo doesn't
  restore.
- `:598` executing lines (`:599-803`): identical to bookmarks with `set_line_as_executing`.
- `:804-827` line numbers: `set_draw_line_numbers` and `set_line_numbers_zero_padded` round-trips, independent of
  each other.
- `:829-838` fold gutter: `set_draw_fold_gutter` round-trip.

#### 8.4.2 TEST_CASE "delimiters" (`:842-1743`)

Setup: string and comment delimiters cleared; `OUTSIDE_DELIMITER = Point2(-1,-1)` (`:848-850`).
- `:853` add/remove string delimiters: add `" "` ok; duplicate start `"` rejected (size stays 1); duplicate end key
  allowed (`' "`); non-symbol start/end (`f`, `@ f`, `f f`) rejected; empty start rejected; empty end allowed
  (`#`, size 3); remove `#` → 2; `set_string_delimiters(["^^ ^^"])` replaces all (size 1, has `^^`); clear → 0.
- `:918` add/remove comment delimiters: same vectors for comments.
- `:983` mixed: a string cannot reuse a comment start key and vice versa; `remove_comment_delimiter('"')` does not
  remove the string `"`; `remove_string_delimiter("#")` does not remove the comment; `clear_comment_delimiters`
  leaves strings and vice versa.
- `:1033` single-line string delimiters (`#` with empty end → line-only): text `" \n#\n "`:
  `is_in_string(0,1)==-1`; `(1,0)` outside; `(1,1)` inside, start `(1,1)`, end `(2,1)`; `(2,1)` outside;
  `get_delimiter_start_key(idx)=="#"`, end key `""`. Text `" \n#  # \n "`: `(1,1)` and `(1,5)` → start `(1,1)`,
  end `(6,1)` (second `#` is inside the first region). Whole-line form: `" \n  #  # \n "` → `is_in_string(1)!=-1`;
  `" \n  text #  # \n "` → `-1`. Removing/adding/clearing the delimiter immediately updates `is_in_string(1)`.
- `:1124` single-line comment delimiters: identical vectors to `:1033` with `add_comment_delimiter("#","")` and
  `is_in_comment`.
- `:1215` single-line mixed: string `&` (line-only) and comment `#`; text `" \n#  & \n "`: `(1,5)` is in comment
  (start `(1,1)`, end `(6,1)`) and **not** in string; after removing the comment delimiter, `(1,1)` not in comment
  and `(1,5)` in string with start `(4,1)`, end `(6,1)`.
- `:1274` multiline string delimiters (`# #`, not line-only): `" \n #  # \n "`: `(1,2)` in, start `(2,1)`, end
  `(5,1)`, `(1,6)` out. `" \n # \n\n # \n "` (blank middle) and `" \n # \n \n # \n "`: `(1,2)`, `(2,0)`, `(3,0)` in
  with start `(2,1)` end `(2,3)`; `(3,3)` and `(4,1)` out. Nested with `^ ^` added: `" \n # ^\n \n^ # \n "` → end
  `(3,3)` (inner `^` ignored). No end key: `" \n # \n "` → start `(2,1)`, end `(-1,-1)`. Whole-line form:
  `" \n # \n\n #\n "` lines 1,2,3 all `!= -1`; `" \n test # \n\n # test \n "` → `-1, !=-1, -1`. Cache updates while
  typing: text `"\n\n"`, type `#` at (0,0) → lines 0 and 1 in string; type second `#` → line 0 in, line 1 out.
- `:1479` multiline comment delimiters: same vectors as `:1274` for comments.
- `:1681` multiline mixed: comment `# #` with string `^ ^` nested inside: positions as above, and whole-line
  `is_in_comment(1..3) != -1` (inner string is not counted).

#### 8.4.3 TEST_CASE "indent" (`:1745-2896`)

- `:1750` settings: `set_indent_size(10)` → `get_tab_size()==10`; auto-indent and use-spaces round-trips;
  `set_auto_indent_prefixes(["::","s","1"])` → getter has `":"`, `"s"`, `"1"` (first char only).
- `:1777` indent tabs (size 4): not editable → `do_indent`/`indent_lines` do nothing. `do_indent` on empty →
  `"\t"`; `ui_text_indent` → `"\t\t"`; `"test"` caret end → `"test\t"`. Multi-caret `"test text"` carets at 5, 7, 2
  → `"te\tst \tte\txt"`, caret columns 7, 10, 3. `indent_lines()` without selection on `"test"` → `"\ttest"`, caret
  col 5. `select_all` + `do_indent` → `"\ttest"`, selection kept, origin (0,0), caret (0,5); reversed selection
  origin col 5, caret 0. Two lines all selected → both indented. Selection `(0,0)-(1,0)` → only line 0 indented
  (a selection ending at column 0 excludes that line); `(0,4)-(1,0)` → line 0 indented. Selection `(0,1)-(0,2)` →
  becomes `(0,2)-(0,3)`. Two selections on one line → line indented once.
- `:1928` indent spaces (size 4): `do_indent` → `"    "`, twice → 8 spaces; `"test"` → `"test    "`; multi-caret
  `"test text"` at 5,7,2 → `"te  st    te  xt"`; `" test"` + indent selection → `"    test"` (only needed
  spaces); other vectors as tabs.
- `:2090` unindent tabs: not editable no-op; `"\t"` → `""`; backspace after `"\t"` → `""`; `"\ttest"` →
  `"test"`; `"\t\ttest"` with two carets → `"\ttest"` (once per line); `ui_text_dedent` works; selection `(0,0)-(1,0)`
  on `"\ttest\n\ttext"` → only line 0; `(0,5)-(1,1)` → both; selecting only the tab `(0,0)-(0,1)` then unindent
  deselects.
- `:2261` unindent spaces: `"    "` → `""`; backspace after typing 4 spaces → `""`; `"        test"` → 4 spaces;
  `"       test"` (7 spaces) → `"    test"` (only as far as needed); other vectors as tabs.
- `:2442` auto indent tabs (comment `#` added where needed): `"test:"` + Enter → line 1 `"\t"`, caret (1,1);
  `ui_text_newline_blank` same; `ui_text_newline_above` → `""` above, caret (0,0), no extra indent. `"test:  "`
  (trailing spaces) and `"test: # comment"` → indent; with `#` as a *string* delimiter `"test: # string"` → no
  indent; `"test := 0 # comment"` and `"test := 0"` → no indent. `"\ttest"` caret 3, Enter → `"\tte"` / `"\tst"`,
  caret (1,1); blank → line 1 `"\t"`; above → line 0 `"\t"`, caret (0,1). `"\ttest:"` Enter → `"\t\t"`, caret
  (1,2). `"test{}"` caret 5 (between braces) Enter → `"test{"`, `"\t"`, `"}"`, caret (1,1); above →
  `""`/`"test{}"`; blank → `"test{}"`/`""` caret (1,0). `"test:test#:"` (prefix inside comment) → no indent.
- `:2602` auto indent spaces: same vectors with 4 spaces (`"    "`, caret col 4/8).
- `:2776` convert indent to tabs: `"        test"` select (0,9)-(0,8) → `"\t\ttest"`, origin col 3, caret col 2
  (columns shift with the text); first/middle/end line variants; `convert_indent(1,1)` only touches line 1;
  `"'''\n    test\n        test\n'''"` → lines inside the multiline string are untouched.
- `:2837` convert indent to spaces: `"\t\ttest"` → 8 spaces + `test`, selection (0,3)-(0,2) → origin 9, caret 8;
  out-of-range calls `(0,4)`, `(4,5)`, `(4,1)` error and change nothing.

#### 8.4.4 TEST_CASE "folding" (`:2898-3457`)

Setup: `set_line_folding_enabled(true)`. Visibility is checked with TextEdit
`get_next_visible_line_offset_from(1, 1)` (number of lines from line 1 to the next visible one; 1 = nothing hidden).
- `:2904` settings round-trip.
- `:2912` folding (rule-defining):
  - `"line1\nline2\nline3"` and `"\tline1\n\tline2\n\tline3"`: no line foldable; `fold_line` is a no-op.
  - `"line1\n\tline2\nline3"`: only line 0 foldable; fold 0 → offset 2.
  - `"line1\n\tline2\n\n\nline3"`: fold 0 → offset 2 (trailing blank lines stay visible).
  - nested `"line1\n\tline2\n\t\tline3\nline4"`: 0 and 1 foldable, 2 not; fold 1 → `offset(2,1)==2`; fold 0 →
    `is_line_folded(1)` false (hidden), offset 3; `get_folded_lines()==[0]` (and the bind variant).
  - `unfold_line(1)` (a hidden line) unfolds the enclosing fold (offset 1); `fold_all_lines()` → only 0 folded,
    offset 3; `unfold_all_lines()`; `toggle_foldable_line(0)` folds.
  - blank lines `"line1\n\tline2\n\n\n\ttest\n\nline3"` → fold 0 → offset 5 (hides up to `\ttest`, keeps the last
    blank).
  - end of file `"line1\n\tline2"`: line 0 foldable, last line not; fold 0 → offset 1 (nothing below line 1).
  - single-line comment block (`#` line-only): `"#line1\n#\tline2"` → 0 foldable, 1 not, fold 0 → folded;
    `"test #line1\n#\tline2"` / `"#line1\ntest #\tline2"` → no fold (must be whole-line comments). Same for string
    `^` line-only.
  - multiline comment `& &`: `"&line1\n\tline2&\nline3"` and `"&line1\nline2&\ntest"` → fold 0, offset 2; not
    whole-line variants → no fold. Multiline string `$ $`: `"$line1\n\tline2$"` → folds.
  - comments/strings among indented code: `"test\n\tline1\n#line1\n#line2\n\ttest"` → fold 0 hides through
    `\ttest` (offset 4); `"line1\n\tline2\n#test"` → offset 2 (trailing comment not hidden);
    `"line1\n#test\n\tline2\nline3"` → offset 3; `"\tline1\n#test\n\t\tline2\nline3"` → line 2 not foldable, fold 0
    offset 3; multiline `&`/`$` inside indented code → offset 4.
- `:3282` comments adjacent to code regions (`#` line-only): `"#line0\n#region a\nnothing\n#line3\n#endregion"`
  → lines 0 and 3 not foldable (a one-line comment block adjacent to a tag). `"#line0\n#line1\n#region a\n#line3\n
  #line4\nnothing\n#endregion"` → line 3 foldable; fold 0 hides only line 1 (`get_visible_line_count_in_range(0,1)
  ==1`, line 2 visible). Same below an end tag. With `/* */`: `"/*\nnothing\n#region a\n*/\n#endregion"` → fold 0
  hides lines 1-3, line 4 visible.
- `:3323` folding carets: text `"test\n\tline1\n\t\tline 2\n"`, carets at (1,0), (1,3), (2,8), selection (2,0)-(2,1);
  fold 0 → one caret, no selection, at (0,4). Duplicate selection then fold then `undo()` restores text/selection
  and unfolds line 0; `redo()` does not refold.
- `:3379` actions unfold: `add_selection_for_next_occurrence()` from a selection `test` on folded line 0 adds a
  caret selecting `test` on line 1 (cols 7-11) and unfolds 0; `skip_selection_for_next_occurrence()` likewise.
- `:3418` toggle folding carets: `"test\n\tline1\ntest2\n\tline2"`, caret (0,1) → toggles fold 0; add caret (2,0)
  → 0 unfolded, 2 folded, carets unchanged; carets (0,1), (0,4), (1,2) → fold 0, the caret inside the fold is
  removed (2 carets left at (0,1), (0,4)).

#### 8.4.5 TEST_CASE "region folding" (`:3459-3729`)

- `:3464` region tags: comment `#` → `"#region region_name"` start, `"#endregion"` end;
  `set_code_region_tags("open","close")` → `#open name` / `#close` detected; `("same_tag","same_tag")` errors and
  keeps `region`/`endregion`.
- `:3503` create code region: `"line1\nline2\nline3"`, select (1,0)-(1,4) → text
  `"line1\n#region New Code Region\nline2\n#endregion\nline3"`, one caret, selection `"New Code Region"` = (1,8)-(1,23),
  line 1 folded. `undo()` → original text, selection (1,0)-(1,4), unfolded; `redo()` → region text and selection,
  **not** folded. No selection → no change. Two selections on lines 0 and 2 → two regions
  (`"#region New Code Region\nline1\n#endregion\nline2\n#region New Code Region\nline3\n#endregion"`), first name
  selected at (0,8)-(0,23). Mixed selection + plain caret → plain caret ignored. Two selections touching the same
  line → one region spanning both. `//` delimiter → `//region`/`//endregion`. No line comment delimiter (none, or only
  `/* */`) → no change.
- `:3610` region comment delimiters: with `/* */` and `//` → `//region` used; with `//` and `#` → `#` (shorter
  wins); removing `#` switches to `//`.
- `:3647` fold region: `"#region region_name\nline2\nline3\n#endregion\nvisible line"` → only 0 foldable, fold → offset
  4 (end tag hidden). Missing end tag → not foldable. `"#region without end\n#region region2\nline3\n#endregion\n
  #no_end"` → 0 not, 1 foldable. Nested regions: fold 1 → `offset(2,1)==3`, then fold 0 → offset 4. `unfold_line(1)`
  inside a folded region unfolds it. Tags inside a `" "` multiline string are ignored:
  `"#region region_name1\nline2\n\"\n#region region_name2\n#endregion\n\"\n#endregion\nvisible"` → start 0, end 6,
  only 0 (and 2, the string start) foldable; fold 0 → offset 7.

#### 8.4.6 TEST_CASE "completion" (`:3731-4516`)

- `:3736` auto brace completion: `set_auto_brace_completion_pairs({"[":"]", "'":"'", ";":"'", "'''":"'''"})` →
  size 4; duplicate `[`, empty keys, non-symbol keys (`a`) rejected; `has_..._open_key`, `has_..._close_key`,
  `get_..._close_key("(")` empty. Typing (key events): `[` → `"[]"`; `'` → `"''"`; caret right then `'` →
  `"''''''"` (now matches the 3-char `'''` key and inserts `'''`); backspace → `""` (removes whole pair); `[` then
  `]` → `"[]"` (overtype skip); `A` then `'` → `"A'"`; with comment `#`: `#` then `'` → `"#'"`; `'` then `"` →
  `"'\"'"` (no completion of a string delimiter inside a string); selection `abc` + `[` → `"[abc]"`; multi-line
  `"abc\nabc"` selected + `[` → `"[abc\nabc]"`; selection + `1` → `"1"`; `"''abc"` select (0,2)-(0,5) + `'` →
  `"'''abc'"` (wraps with the single-char pair); after removing the `'` pair → `"'''"` (multi-char key alone does not
  wrap or complete).
- `:3897` autocomplete with brace completion: line `"(te)"`, caret 3. Option `test()` confirm → `"(test())"`;
  option `test(` → `"(test())"` (closing pair added); with auto-brace disabled `test(` → `"(test()"`. String
  `"\"\""` caret 1: option `"test"` (with quotes) → `"\"test\""`; option `"test` → `"\"\"test\""` (both with and
  without auto-brace).
- `:3980` autocomplete settings: prefixes `["", ".", ".", ",,"]` → error for empty, result `{".", ","}` (size 2);
  `get_text_for_code_completion()` on `"test\ntest"` caret (0,0) → `U+FFFF + "test\ntest"`.
- `:3999` request (`SIGNAL_WATCH("code_completion_requested")`): `request_code_completion()` on empty text → no
  signal; `request_code_completion(true)` → signal; `ui_text_completion_query` → signal; prefix `.` typed then
  request → signal; `". "` (space after prefix) → signal; text `t`, option `test.` confirmed → line `"test."` and
  signal (re-request because last char is a prefix).
- `:4040` autocomplete completion (only with a dynamic-font text server): inactive → selected index `-1`,
  `get_code_completion_option(0)` empty, options empty, `set_code_completion_selected_index(1)` ignored; added but not
  updated options are invisible; after typing `i` and update, only previously submitted options appear (size 1,
  setting index 1 errors, index stays 0; option dictionary has 7 keys); `ui_cancel` → `-1`; update → 3 options,
  index 0, set 1 → 1; option 0 dictionary: kind CLASS, `display_text "item_0."`, `insert_text "item_0"`, font color
  red, icon null, default_value red. Size set to 100×100. `ui_text_caret_line_start` cancels and caret col 0;
  `ui_text_caret_line_end` cancels. With 3 options: `ui_page_down` → 2, `ui_page_up` → 0, `ui_up` → 2 (wrap), `ui_down`
  → 0 (wrap), typing `T`, `ui_left`, `ui_right`, backspace keep 0. Mouse at caret y + line_height: wheel down → 1,
  wheel up → 0; one line lower LMB click → 1; double click → confirms, inactive, line `"item_1"`. Read-only:
  confirm does nothing (`"i"`). Replace/accept vectors (base `it`, caret col 2):

  | text before | option (display/insert) | action | result | caret |
  |---|---|---|---|---|
  | `item_1 test` | `item_0.`/`item_0` | replace | `item_0 test` | |
  | `"item_1 test"` | same | replace | `"item_0"` | |
  | `"item_1 test` (unclosed) | same | replace | `"item_0" test` | |
  | `item_1 test` | same | accept | `item_01 test` | |
  | `"item_1 test"` | same | accept | `"item_0"1 test"` | |
  | `item_1 test` | `item_0(` | replace | `item_0( test` | 7 |
  | `item_1( test` | `item_0` | replace | `item_0( test` | 6 |
  | `item_1( test` | `item_0(` | replace | `item_0( test` | 7 |
  | `item_1 test` | `item_0()` | replace | `item_0() test` | 8 |
  | `item_1() test` | `item_0` | replace | `item_0() test` | 6 |
  | `item_1() test` | `item_0()` | replace | `item_0() test` | 8 |
  | with auto-brace on: `item_1 test` | `item_0(` | replace | `item_0() test` | 7 |
  | auto-brace: `item_1( test` | `item_0` / `item_0(` | replace | `item_0( test` | 6 / 7 |
  | auto-brace: `item_1 test`, `item_1() test` | `item_0()`, `item_0` | replace | `item_0() test` | 8 / 6 / 8 |
- `:4362` suggestion order (base `te`, the first option after sorting is confirmed): `test` > `tset` (fewer
  segments); `test` > `stest` (match at start); `stest` > `tset` (fewer segments beats start); `test` > `Test`
  (case); `Test` > `stest_bis` (start beats case); `test_bis` (LOCAL) > `test` (OTHER) (location); `test` > `Test`
  (LOCAL) (case beats location); `stest` > `sstest` (earlier match); `sstest` (LOCAL) > `stest` (location beats
  position).
- `:4454` currently selected option: base `te`, options `te1, te3` → index 0; re-update with `te4` appended → 0;
  set 2, append `te5, te6` → stays 2; remove/change options after the selected one → stays 2; change an option
  before it (`te1`→`te2`) → reset 0; remove an earlier option → reset 0.

#### 8.4.7 TEST_CASE "symbol lookup" (`:4518-4553`) and "line length guidelines" (`:4555-4574`)

- Symbol lookup (dynamic font only): size 100×100, text `"this is some text"`, mouse motion to caret draw pos +
  60 px → `get_text_for_symbol_lookup() == "this is s" + U+FFFF + "ome text"`; pressing Ctrl (Meta on macOS) emits
  `symbol_validate("some")`. `symbol_lookup`, `symbol_hovered` and the underline are not tested.
- Guidelines: empty array round-trip; `[80, 120]` order preserved. Drawing not tested.

#### 8.4.8 TEST_CASE "text manipulation" (`:4576-5711`)

- `:4581` backspace: selection (0,0)-(0,5) or reversed on `"test backspace"` → `"backspace"`, caret (0,0); caret
  (1,0) on `"line 1\nline 2"` → `"line 1line 2"`, caret (0,6); carets (1,2), (1,0), (1,5) → `"line 1lne2"`, carets
  (0,7), (0,6), (0,9); carets (1,2), (1,1) → `"line 1\nne 2"`, carets merge to one at (1,0); select all → `""`;
  caret (0,0) → no change; with folding: caret (2,0) under folded line 0 → backspace unfolds 0; caret (2,4) → stays
  folded.
- `:4674` cut (DisplayServerMock clipboard; folding on): no selection, caret (0,6) on `"this is\nsome\n"` → clipboard
  `"this is\n"`, text `"some\n"`, caret col 3 (same x); undo/redo restore/repeat; cut on a folded line unfolds it;
  selection (0,5)-(0,7) via `ui_cut` → clipboard `"is"`, text `"this \nsome\n"`, input handled; not editable →
  clipboard set, text unchanged; carets (0,3), (0,2), (0,4), (2,0) → clipboard `"this is\n\n"`, text `"some"`, 3
  carets on line 0 at cols 2, 3, 4; single remaining line `"some"` → `""` (1 line); cutting the empty line →
  clipboard `"\n"`; carets on lines 2, 3, 0 of `"this is\nsome\ntext to\nbe\n\ncut"` → clipboard
  `"this is\ntext to\nbe\n"` (document order), text `"some\n\ncut"`; multiple selections, plain carets ignored →
  clipboard `"s \nso\nbe\n"`, text `"thiis\nme\ntext to\n\ncut"`.
- `:4822` cut with `empty_selection_clipboard_enabled = false` and no selection: nothing copied or removed, no
  `caret_changed`/`text_changed`/`lines_edited_from` signals.
- `:4847` new line: `"test new line"` caret 13 → `""` second line; caret 5 → `"test "` / `"new line"`; selection
  (0,0)-(0,5) + newline → `""` / `"new line"`; `ui_text_newline_blank` with selection → no split, new empty line
  below; `ui_text_newline_above` → empty line above; carets 5 and 8 → `"test "`, `"new"`, `" line"`, carets (1,0),
  (2,0); blank with two carets on one line → two empty lines below, carets (2,0) and (1,0); above → two empty lines
  above, carets (0,0), (1,0).
- `:4945` move lines up on `"test\nlines\nto\n\nmove\naround"`: caret line 2 → `"test\nto\nlines\n\nmove\naround"`,
  undo/redo; line 0 → unchanged (also selection (0,0)-(1,0)); empty line 3 → `"test\nlines\n\nto\nmove\naround"`;
  selection (4,0)-(5,1) → `"test\nlines\nto\nmove\naround\n"`; selection (4,0)-(5,0) moves only line 4 →
  `"test\nlines\nto\nmove\n\naround"`; several carets on one line move it once; two selections → 
  `"lines\nto\ntest\n\naround\nmove"`; adjacent selections ending at column 0 → `"lines\nto\ntest\n\nmove\naround"`;
  moving a line up into a folded block (`"test\n\tline1 test\n\t\tline 2\ntest2"`, caret line 3) → 
  `"test\n\tline1 test\ntest2\n\t\tline 2"`, fold removed. Selection/caret positions after each move are also
  checked (they follow the moved text).
- `:5109` move lines down: mirror vectors: caret line 1 → `"test\nto\nlines\n\nmove\naround"`; last line /
  selection (4,0)-(5,0) → unchanged; selection (1,0)-(2,1) → `"test\n\nlines\nto\nmove\naround"`; (1,0)-(2,0) →
  `"test\nto\nlines\n\nmove\naround"`; carets on lines 0 and 1 → `"to\ntest\nlines\n\nmove\naround"`; separate
  selections → `"to\ntest\nlines\n\naround\nmove"`; disconnected adjacent selections ending at column 0 →
  `"lines\ntest\n\nto\nmove\naround"`; moving into a folded line (`"test\ntest2\n\tline1 test\n\t\tline 2\ntest2"`,
  line 1 folded, caret line 0) → `"test2\ntest\n\tline1 test\n\t\tline 2\ntest2"`, unfolded, 1 caret.
- `:5293` delete lines on `"test\nlines\nto\n\ndelete"`: caret line 1 → `"test\nto\n\ndelete"`, undo/redo; empty
  line → `"test\nto\ndelete"`; three carets on line 0 → one line removed (`"to\ndelete"`), 3 carets kept on the next
  line with clamped columns; selection (0,1)-(2,1) → `"\ndelete"`; (0,1)-(1,0) → only line 0; carets on lines 0, 1, 4
  → `"to\n"`, 2 carets; single line `"test"` → `""`.
- `:5399` duplicate selection on `"test\nlines\nto\n\nduplicate"`: selection (0,1)-(1,2) →
  `"test\nliest\nlines\nto\n\nduplicate"` (inserted before the selection; selection stays on the second copy);
  reversed (1,1)-(0,2) → `"test\nlst\nlines\nto\n\nduplicate"`; no selection on line 1 → line duplicated; carets on
  lines 1, 5, 0 → `"test\ntest\nlines\nlines\nto\n\nduplicate\nduplicate"`; four separate selections →
  `"ttestst\nlines\ntto\n\ndupl\nduplicate"`; adjacent selections on one line → `"test\nllineines\nto\n\nduplicate"`;
  mixed selections and plain carets on `"test duplicate"` → lines duplicated first, then selections:
  `"test duplicate\ntestst duplicatee"`.
- `:5549` duplicate lines on a 10-line GDScript sample (`:5550-5560`): caret line 0 → lines 0 and 1 both
  `"extends Node"`, caret moves to line 1; selection (4,8)-(6,15) and reversed duplicate lines 4-6 below
  themselves (selection moves with the copy); carets on lines 3, 5, 5, 4 duplicate each line once (4 carets kept);
  four selections → per-range duplication with exact selection positions checked (`:5690-5711`).
- Not covered by any test: `join_lines`, code hint, symbol_lookup / symbol_hovered signals, gutter clicks,
  line-number text/width, brace highlighting draw, completion popup drawing/placement, line-length guideline
  drawing, `_filter_code_completion_candidates` / `_confirm_code_completion` / `_request_code_completion` script
  overrides, SyntaxHighlighter / CodeHighlighter (no tests at all).

## 9. RichTextLabel, BBCode and text effects

All paths are relative to the Godot root. `rtl.cpp` = `scene/gui/rich_text_label.cpp`, `rtl.h` = `scene/gui/rich_text_label.h`, `fx.cpp`/`fx.h` = `scene/gui/rich_text_effect.cpp`/`.h`.

### 9.1 RichTextLabel: role, structure, internal children

`RichTextLabel : Control` (`rtl.h:50`). Displays a document built as a tree of *items* (text, images, tables, formatting spans), either through the `push_*`/`pop`/`add_*` API or through the BBCode parser (`append_text`). Each paragraph is shaped with its own `TextParagraph` (`rtl.h:178-179`), drawn glyph by glyph so that per-glyph effects, colours and boxes can be applied.

Internal children, all added with `INTERNAL_MODE_FRONT` in the constructor (`rtl.cpp:8473-8511`):

| Child | Setup | Notes |
|---|---|---|
| `VScrollBar vscroll` | `set_drag_node("..")`, `step = 1`, anchored top/bottom/right to the parent, `use_parent_material`, `value_changed -> _scroll_changed`, hidden (`rtl.cpp:8485-8496`) | Shown/hidden by layout (`_update_scroll_exceeds`, 9.5). Left anchor set to `ANCHOR_END, -scroll_w` by `_prepare_scroll_anchor` (`rtl.cpp:2564-2567`), `scroll_w = vscroll->get_bound_minimum_size().width`. |
| `Timer click_select_held` | `wait_time = 0.05`, `timeout -> _update_selection` (`rtl.cpp:8507-8510`) | Drives drag-selection at 20 Hz (9.11). |
| `PopupMenu menu` | created lazily by `_generate_context_menu` (`rtl.cpp:8329-8336`) on first `get_menu()` or right click | Items `Copy` (`MENU_COPY`), `Select All` (`MENU_SELECT_ALL`), `id_pressed -> menu_option`. |

Constructor state: `main` is an `ItemFrame` with one empty `Line` (`rtl.cpp:8476-8484`); `set_focus_mode(FOCUS_ACCESSIBILITY)` (`rtl.cpp:8498`); `set_clip_contents(true)` (`rtl.cpp:8505`); `maximum_size_changed -> _maximum_size_changed` (`rtl.cpp:8474`). The api checklist's overridden defaults `clip_contents = true`, `focus_mode = 3` come from these lines.

Theme items not listed in the api table but bound: `progress_bg_style` = ProgressBar `background` and `progress_fg_style` = ProgressBar `fill` (`rtl.cpp:8087-8088`), used for the threaded-loading progress bar (9.5). `use_selected_font_color` is derived: true iff `font_selected_color != Color(0,0,0,0)` (`rtl.cpp:2224`); `base_scale = get_theme_default_base_scale()` (`rtl.cpp:2223`). Default theme (`scene/theme/default_theme.cpp:1207-1254`): `normal` is an empty stylebox with 0 margins, `horizontal_rule` is a 2x2 white `ImageTexture` (`default_theme.cpp:1210-1214`), `normal_font`/`mono_font` are null `Ref<Font>` (fall back to the theme default font), all `*_font_size` are `-1` (fall back to the theme default size).

Incidental vs required: the scrollbar node, the selection `Timer` node, the `PopupMenu` node, the `RID_PtrOwner` item registry, `WorkerThreadPool` usage and the `List<Item*>` linked tree are Godot implementation choices. What luna must reproduce is the observable behaviour: a vertical scroll range with the same max/page/value semantics, drag-selection that updates ~every 50 ms and auto-scrolls, a Copy/Select All context menu, the document model semantics (nesting, paragraph boundaries, character offsets) and the exact layout/draw results. The item tree maps naturally onto a flat span/run table (paragraph list + span stack) in an ECS-friendly POD representation, as long as the "nearest enclosing tag wins" and "paragraph properties come from the paragraph's first item" rules (9.2.2) are kept.

**Coverage reference — Godot `RichTextLabel`** (declared `scene/gui/rich_text_label.h:50` (`: Control`); binds `scene/gui/rich_text_label.cpp:7826`; reference `doc/classes/RichTextLabel.xml`). A control for displaying text that can contain different font styles, images, and basic formatting.

| Configurable aspect (Godot property) | Type | Default | Bound at `rich_text_label.cpp` |
|---|---|---|---|
| `autowrap_mode` | TextServer.AutowrapMode | `3` | 8016 |
| `autowrap_trim_flags` | TextServer.LineBreakFlag (flags) | `192` | 8017 |
| `bbcode_enabled` | bool | `false` | 8009 |
| `context_menu_enabled` | bool | `false` | 8019 |
| `custom_effects` | Array | `[]` | 8028 |
| `deselect_on_focus_loss_enabled` | bool | `true` | 8038 |
| `drag_and_drop_selection_enabled` | bool | `true` | 8039 |
| `fit_content` | bool | `false` | 8012 |
| `hint_underlined` | bool | `true` | 8030 |
| `horizontal_alignment` | HorizontalAlignment | `0` | 8022 |
| `justification_flags` | TextServer.JustificationFlag (flags) | `163` | 8024 |
| `language` | String | `""` | 8049 |
| `meta_underlined` | bool | `true` | 8029 |
| `progress_bar_delay` | int | `1000` | 8034 |
| `scroll_active` | bool | `true` | 8013 |
| `scroll_following` | bool | `false` | 8014 |
| `scroll_following_visible_characters` | bool | `false` | 8015 |
| `selection_enabled` | bool | `false` | 8037 |
| `shortcut_keys_enabled` | bool | `true` | 8020 |
| `structured_text_bidi_override` | TextServer.StructuredTextParser | `0` | 8050 |
| `structured_text_bidi_override_options` | Array | `[]` | 8051 |
| `tab_size` | int | `4` | 8018 |
| `tab_stops` | PackedFloat32Array | `PackedFloat32Array()` | 8025 |
| `text` | String | `""` | 8010 |
| `text_direction` | Control.TextDirection | `0` | 8048 |
| `threaded` | bool | `false` | 8033 |
| `vertical_alignment` | VerticalAlignment | `0` | 8023 |
| `visible_characters` | int | `-1` | 8043 |
| `visible_characters_behavior` | TextServer.VisibleCharactersBehavior | `0` | 8044 |
| `visible_ratio` | float | `1.0` | 8045 |

Overridden inherited defaults: `clip_contents` = `true`, `focus_mode` = `3`.

Events (Godot signals; see the prose for firing rules): `finished()` (rich_text_label.cpp:8057); `meta_clicked(meta: Variant)` (rich_text_label.cpp:8053); `meta_hover_ended(meta: Variant)` (rich_text_label.cpp:8055); `meta_hover_started(meta: Variant)` (rich_text_label.cpp:8054).

Enumerated options:
- `ListType`: `LIST_NUMBERS`=0, `LIST_LETTERS`=1, `LIST_ROMAN`=2, `LIST_DOTS`=3
- `MenuItems`: `MENU_COPY`=0, `MENU_SELECT_ALL`=1, `MENU_MAX`=2
- `MetaUnderline`: `META_UNDERLINE_NEVER`=0, `META_UNDERLINE_ALWAYS`=1, `META_UNDERLINE_ON_HOVER`=2
- `ImageUpdateMask` (bitfield): `UPDATE_TEXTURE`=1, `UPDATE_SIZE`=2, `UPDATE_COLOR`=4, `UPDATE_ALIGNMENT`=8, `UPDATE_REGION`=16, `UPDATE_PAD`=32, `UPDATE_TOOLTIP`=64, `UPDATE_WIDTH_UNIT`=128
- `ImageUnit`: `IMAGE_UNIT_PIXEL`=0, `IMAGE_UNIT_PERCENT`=1, `IMAGE_UNIT_EM`=2

| Styleable part (theme item) | Kind | Default (`default_theme.cpp` line: value) | Bound at `rich_text_label.cpp` |
|---|---|---|---|
| `default_color` | color | 1227: `Color(1, 1, 1)` = `Color(1, 1, 1, 1)` | 8098 |
| `font_outline_color` | color | 1233: `Color(0, 0, 0)` = `Color(0, 0, 0, 1)` | 8101 |
| `font_selected_color` | color | 1228: `Color(0, 0, 0, 0)` = `Color(0, 0, 0, 0)` | 8099 |
| `font_shadow_color` | color | 1231: `Color(0, 0, 0, 0)` = `Color(0, 0, 0, 0)` | 8102 |
| `selection_color` | color | 1229: `Color(0.1, 0.1, 1, 0.8)` = `Color(0.1, 0.1, 1, 0.8)` | 8100 |
| `table_border` | color | 1248: `Color(0, 0, 0, 0)` = `Color(0, 0, 0, 0)` | 8127 |
| `table_even_row_bg` | color | 1247: `Color(0, 0, 0, 0)` = `Color(0, 0, 0, 0)` | 8126 |
| `table_odd_row_bg` | color | 1246: `Color(0, 0, 0, 0)` = `Color(0, 0, 0, 0)` | 8125 |
| `line_separation` | constant | 1239: `0` = `0` | 8092 |
| `outline_size` | constant | 1244: `0` = `0` | 8106 |
| `paragraph_separation` | constant | 1240: `0` = `0` | 8093 |
| `shadow_offset_x` | constant | 1235: `Math::round(1 * scale)` = `1` | 8104 |
| `shadow_offset_y` | constant | 1236: `Math::round(1 * scale)` = `1` | 8105 |
| `shadow_outline_size` | constant | 1237: `Math::round(1 * scale)` = `1` | 8103 |
| `strikethrough_alpha` | constant | 1254: `50` = `50` | 8121 |
| `table_h_separation` | constant | 1241: `Math::round(3 * scale)` = `3` | 8123 |
| `table_v_separation` | constant | 1242: `Math::round(3 * scale)` = `3` | 8124 |
| `text_highlight_h_padding` | constant | 1250: `Math::round(3 * scale)` = `3` | 8117 |
| `text_highlight_v_padding` | constant | 1251: `Math::round(3 * scale)` = `3` | 8118 |
| `underline_alpha` | constant | 1253: `50` = `50` | 8120 |
| `bold_font` | font | 1217: `bold_font` | 8108 |
| `bold_italics_font` | font | 1219: `bold_italics_font` | 8110 |
| `italics_font` | font | 1218: `italics_font` | 8112 |
| `mono_font` | font | 1220: `Ref<Font>()` | 8114 |
| `normal_font` | font | 1216: `Ref<Font>()` | 8095 |
| `bold_font_size` | font_size | 1222: `-1` | 8109 |
| `bold_italics_font_size` | font_size | 1224: `-1` | 8111 |
| `italics_font_size` | font_size | 1223: `-1` | 8113 |
| `mono_font_size` | font_size | 1225: `-1` | 8115 |
| `normal_font_size` | font_size | 1221: `-1` | 8096 |
| `horizontal_rule` | icon | 1214: `solid_icon` | 8090 |
| `focus` | stylebox | 1207: `focus` | 8086 |
| `normal` | stylebox | 1208: `make_empty_stylebox(0, 0, 0, 0)` | 8085 |

Operations (Godot methods, 78): `add_hr(width, height, color, alignment, width_in_percent, height_in_percent)`, `add_image(image, width, height, color, inline_align, region, key, pad, tooltip, width_unit, height_unit, alt_text)`, `add_text(text)`, `append_text(bbcode)`, `clear()`, `deselect()`, `get_character_line(character)`, `get_character_paragraph(character)`, `get_content_height() const`, `get_content_width() const`, `get_line_count() const`, `get_line_height(line) const`, `get_line_offset(line)`, `get_line_range(line)`, `get_line_width(line) const`, `get_menu() const`, `get_paragraph_count() const`, `get_paragraph_offset(paragraph)`, `get_parsed_text() const`, `get_selected_text() const`, `get_selection_from() const`, `get_selection_line_offset() const`, `get_selection_to() const`, `get_total_character_count() const`, `get_v_scroll_bar()`, `get_visible_content_rect() const`, `get_visible_line_count() const`, `get_visible_paragraph_count() const`, `install_effect(effect)`, `invalidate_paragraph(paragraph)`, `is_finished() const`, `is_menu_visible() const`, `is_ready() const`, `menu_option(option)`, `newline()`, `parse_bbcode(bbcode)`, `parse_expressions_for_values(expressions)`, `pop()`, `pop_all()`, `pop_context()`, `push_bgcolor(bgcolor)`, `push_bold()`, `push_bold_italics()`, `push_cell()`, `push_color(color)`, `push_context()`, `push_customfx(effect, env)`, `push_dropcap(string, font, size, dropcap_margins, color, outline_size, outline_color)`, `push_fgcolor(fgcolor)`, `push_font(font, font_size)`, `push_font_size(font_size)`, `push_hint(description)`, `push_indent(level)`, `push_italics()`, `push_language(language)`, `push_list(level, type, capitalize, bullet)`, `push_meta(data, underline_mode, tooltip)`, `push_mono()`, `push_normal()`, `push_outline_color(color)`, `push_outline_size(outline_size)`, `push_paragraph(alignment, base_direction, language, st_parser, justification_flags, tab_stops)`, `push_strikethrough(color)`, `push_table(columns, inline_align, align_to_row, name)`, `push_underline(color)`, `reload_effects()`, `remove_paragraph(paragraph, no_invalidate)`, `scroll_to_line(line)`, `scroll_to_paragraph(paragraph)`, `scroll_to_selection()`, `select_all()`, `set_cell_border_color(color)`, `set_cell_padding(padding)`, `set_cell_row_background_color(odd_row_bg, even_row_bg)`, `set_cell_size_override(min_size, max_size)`, `set_table_column_expand(column, expand, ratio, shrink)`, `set_table_column_name(column, name)`, `update_image(key, mask, image, width, height, color, inline_align, region, pad, tooltip, width_unit, height_unit)`.

Script-visible default quirks (bound defaults differ from the C++ header defaults):
- `add_hr` alignment: header default `HORIZONTAL_ALIGNMENT_LEFT` (`rtl.h:823`), bound default `HORIZONTAL_ALIGNMENT_CENTER` (`rtl.cpp:7830`). The BBCode `[hr]` default is also CENTER (`rtl.cpp:6166`).
- `push_paragraph` direction: header default `TEXT_DIRECTION_INHERITED` (`rtl.h:845`), bound default `TextServer::DIRECTION_AUTO` (= 0 = `TEXT_DIRECTION_AUTO`) (`rtl.cpp:7846`).
- `push_shake`/`push_wave`/`push_tornado` have C++-only defaults `(10, 24.0, true)`, `(1.0, 10.0, true)`, `(1.0, 10.0, true)` (`rtl.cpp:5065,5077,5089`); they are not bound for scripts at all (no `ClassDB::bind_method` for them in `rtl.cpp:7826-8133`), nor are `push_fade`, `push_rainbow`, `push_pulse`. Scripts reach those effects only through BBCode.
- `newline()` is the bound name of `add_newline()` (`rtl.cpp:7833`). `is_ready()` is a deprecated alias of `is_finished()` (`rtl.cpp:7953`).
- `set_selection_modifier(Callable)` is C++-only (`rtl.h:941-943`); when valid it post-processes `get_selected_text()` (`rtl.cpp:7264-7266`).
- Deprecated property `bbcode_text` (3.x) maps to `set_text` when non-empty (`rtl.cpp:7804-7810`).

### 9.2 Item tree model

#### 9.2.1 Item types

`enum ItemType` (`rtl.h:77-108`), each with a struct (`rtl.h:204-494`):

| Type | Struct fields (defaults) | Enters (becomes `current`)? | Created by |
|---|---|---|---|
| `ITEM_FRAME` | `cell`, `lines: LocalVector<Line>`, atomic `first_invalid_line`, `first_invalid_font_line`, `first_resized_line`, `parent_frame`, `odd_row_bg`/`even_row_bg`/`border` = `Color(0,0,0,0)`, `min_size_over`/`max_size_over` = `(-1,-1)`, `padding: Rect2` (`rtl.h:232-255`) | yes | `main` (ctor), `push_cell` |
| `ITEM_TEXT` | `text` (`rtl.h:257-260`) | no | `add_text` |
| `ITEM_IMAGE` | `image`, `alt_text`, `inline_align = CENTER`, `pad = false`, `width_unit`/`height_unit = PIXEL`, `region`, `size` (resolved), `rq_size` (requested), `color`, `key`, `tooltip` (`rtl.h:275-291`) | no | `add_image`, `add_hr` |
| `ITEM_NEWLINE` | — (`rtl.h:375-377`) | no | `add_text` on `\n`, `add_newline` |
| `ITEM_FONT` | `def_font = RTL_CUSTOM_FONT`, `font`, `variation`, `def_size`, `font_size = 0` (`rtl.h:293-302`) | yes | `push_font`, `push_normal/bold/italics/bold_italics/mono`, `[font]`, `[otf]` |
| `ITEM_FONT_SIZE` | `font_size = 16` (`rtl.h:304-307`) | yes | `push_font_size` |
| `ITEM_FONT_FEATURES` | (enum value only; no struct, never created) (`rtl.h:84`) | — | — |
| `ITEM_COLOR` | `color` | yes | `push_color` |
| `ITEM_OUTLINE_SIZE` | `outline_size = 0` | yes | `push_outline_size` |
| `ITEM_OUTLINE_COLOR` | `color` | yes | `push_outline_color` |
| `ITEM_UNDERLINE` / `ITEM_STRIKETHROUGH` | `color` (alpha 0 = derive from text colour) (`rtl.h:324-332`) | yes | `push_underline`, `push_strikethrough` |
| `ITEM_PARAGRAPH` | `alignment = LEFT`, `language`, `direction = AUTO`, `st_parser = DEFAULT`, `jst_flags = WORD_BOUND|KASHIDA|SKIP_LAST_LINE|DO_NOT_SKIP_SINGLE_LINE` (= 163), `tab_stops` (`rtl.h:351-359`) | yes, ensure-newline | `push_paragraph`, `add_hr` |
| `ITEM_INDENT` | `level = 0` | yes, ensure-newline | `push_indent` |
| `ITEM_LIST` | `list_type = LIST_DOTS`, `capitalize`, `level`, `bullet = "•"`, `max_width` (prefix column width cache) (`rtl.h:366-373`) | yes, ensure-newline | `push_list` |
| `ITEM_TABLE` | `columns: {name, expand=false, shrink=true, expand_ratio=0, min_width, max_width, width}`, `rows`, `rows_baseline`, `name`, `align_to_row = -1`, `total_width`, `total_height`, `char_count`, `inline_align = TOP` (`rtl.h:379-401`) | yes (no newline) | `push_table` |
| `ITEM_FADE` | `starting_index`, `length` (`rtl.h:403-408`) | yes | `push_fade`, `[fade]` |
| `ITEM_SHAKE` | `ItemFX{elapsed_time, connected=true}` + `strength`, `rate`, `_current_rng`, `_previous_rng`, `prev_off` (`rtl.h:410-438`) | yes | `push_shake` |
| `ITEM_WAVE` | `frequency = 1`, `amplitude = 1`, `prev_off` (`rtl.h:440-446`) | yes | `push_wave` |
| `ITEM_TORNADO` | `radius = 1`, `frequency = 1`, `prev_off` (`rtl.h:448-454`) | yes | `push_tornado` |
| `ITEM_RAINBOW` | `saturation = 0.9`, `value = 1`, `frequency = 1`, `speed = 1` (`rtl.h:456-463`) | yes | `push_rainbow` |
| `ITEM_PULSE` | `color = (1,1,1,0.25)`, `frequency = 1`, `ease = -2` (`rtl.h:465-471`) | yes | `push_pulse` |
| `ITEM_BGCOLOR` / `ITEM_FGCOLOR` | `color` (`rtl.h:473-481`) | yes | `push_bgcolor`, `push_fgcolor` |
| `ITEM_META` | `meta: Variant`, `underline = META_UNDERLINE_ALWAYS`, `tooltip` (`rtl.h:334-339`) | yes | `push_meta`, `[url]` |
| `ITEM_HINT` | `description` (`rtl.h:341-344`) | yes | `push_hint`, `[hint]` |
| `ITEM_DROPCAP` | `text`, `font`, `font_size`, `color`, `ol_size`, `ol_color`, `dropcap_margins` (`rtl.h:262-273`) | **no** (`rtl.cpp:4809`) | `push_dropcap` |
| `ITEM_CUSTOMFX` | `ItemFX` + `char_fx_transform` (one `CharFXTransform` per item, instantiated in ctor `rtl.cpp:91-94`), `custom_effect` (`rtl.h:483-490`) | yes | `push_customfx` |
| `ITEM_CONTEXT` | — (`rtl.h:492-494`) | yes | `push_context` |
| `ITEM_LANGUAGE` | `language` (`rtl.h:346-349`) | yes | `push_language`, `[lang]` |

Common `Item` fields (`rtl.h:204-230`): `index` (monotonic `current_idx++`, starts 1), `char_ofs` (document character offset at insertion), `parent` (**the enclosing tag, not a layout parent** — comment `rtl.h:207`), `subitems: List<Item*>`, `E` (own list node in parent), `line` (paragraph index inside the enclosing frame), `rid` (only for TEXT, IMAGE, NEWLINE, TABLE; an `RID_PtrOwner<Item>` handle used as shaping-span meta and inline-object key, `rtl.h:590`, `rtl.cpp:4313,4321,4441,5040`).

`formatting_items` (`rtl.h:495-517`) is the set of item types that affect glyph appearance; used to style list prefixes (9.7.1).

#### 9.2.2 Lines (paragraphs) and frames

A `Line` is a paragraph (`rtl.h:170-202`): `from` (first item of the paragraph), `text_prefix: TextLine` (list bullet/number) with `prefix_color`/`prefix_outline_size = -1`/`prefix_outline_color`/`prefix_width`, `text_buf` (shaped paragraph), `text_buf_disp` (truncated copy for `VC_CHARS_BEFORE_SHAPING`), dropcap cache (`dc_item`, `dc_color`, `dc_ol_size`, `dc_ol_color`), `offset` (x = indent, y = top of paragraph inside its frame), `indent`, `char_offset` (first document char), `char_count`.

`Line::get_height(line_sep, para_sep) = offset.y + text_buf.size.y + text_buf.line_count * line_sep + para_sep` (`rtl.h:199-201`) — this is the y of the next paragraph, and is what `_calculate_line_vertical_offset` returns (`rtl.cpp:2216-2218`).

Invariant: **all paragraph-level properties are resolved from `Line.from` by walking `parent`**: alignment (`_find_alignment`, `rtl.cpp:3757-3770`), justification flags (`rtl.cpp:3727-3740`), tab stops (`rtl.cpp:3742-3755`), direction (`rtl.cpp:3772-3791`), structured-text parser (`rtl.cpp:3793-3806`), margin (`_find_margin`, `rtl.cpp:3651-3725`), list membership (`_find_list`, `rtl.cpp:3611-3649`). Fallbacks are the control-level defaults (`default_alignment`, `default_jst_flags`, `default_tab_stops`, `text_direction`/`is_layout_rtl()`, `st_parser`). Span-level properties (font, size, colour, language, meta, fx, …) are resolved per item with the `_find_*` walkers (`rtl.cpp:3471-3975`); the **nearest** enclosing item of the type wins.

Direction fallback: a paragraph with `direction == TEXT_DIRECTION_INHERITED` is skipped; if none found, `text_direction == INHERITED` resolves to `is_layout_rtl()`, else `text_direction` (`rtl.cpp:3778-3790`). Language: nearest `ITEM_LANGUAGE` **or** `ITEM_PARAGRAPH` (whichever is nearer, even an empty paragraph language), then `language` property, then `_get_locale()` if still empty (`rtl.cpp:3808-3823`).

Font resolution `_find_font` (`rtl.cpp:3471-3553`): the nearest `ITEM_FONT`; for `def_font != RTL_CUSTOM_FONT` it re-binds the item to the current theme font (or rebases its `FontVariation` when `variation`), and when `def_size` also re-reads the theme size — so `[b]` etc. follow theme changes. Size precedence when shaping text: base `normal_font_size` → `ItemFont.font_size` if > 0 → nearest `ITEM_FONT_SIZE.font_size` if > 0 (`rtl.cpp:757-772`).

#### 9.2.3 Tree traversal

- `_get_next_item(it, p_free=false)` (`rtl.cpp:119-163`): pre-order walk that does **not** descend into `ITEM_TABLE` children and stops at an `ITEM_FRAME` boundary — i.e. iterates the items of one frame. `p_free=true` walks the whole tree including table cells. `_get_prev_item` is the mirror (`rtl.cpp:165-203`).
- Paragraph `i` covers items from `lines[i].from` up to (excluding) `lines[i+1].from`.
- Character offsets: TEXT counts `text.length()`, IMAGE counts 1, NEWLINE counts 1 (`rtl.cpp:4349-4356`); table cells contribute their own text. Dropcaps count 0. `get_total_character_count` (`rtl.cpp:8258-8274`) sums TEXT/NEWLINE/IMAGE over the whole tree.

#### 9.2.4 Insertion: `_add_item` and `add_text`

`_add_item(item, p_enter, p_ensure_newline)` (`rtl.cpp:4336-4383`):
1. If not called during internal edits, marks `stack_externally_modified = true` (`rtl.cpp:4337-4339`) — afterwards property setters invalidate lines instead of re-parsing `text` (9.5.5).
2. If `p_enter`, not parsing BBCode and the tag stack is non-empty, pushes `"?"` onto `tag_stack` so mixed API/BBCode closers stay balanced (`rtl.cpp:4341-4343`); `pop()` pops it (`rtl.cpp:5271-5273`).
3. Appends to `current->subitems`, assigns `index`, `char_ofs`, advances `current_char_ofs`.
4. `p_enter` → `current = item`.
5. `p_ensure_newline` → if the current last line already contains layout content (`_find_layout_subitem`: any item other than FONT/COLOR/UNDERLINE/STRIKETHROUGH/INDENT, `rtl.cpp:3977-3993`) a new `Line` is started. So `push_paragraph`/`push_indent`/`push_list`/`add_hr` begin a new paragraph only if the current one is non-empty.
6. A line with `from == nullptr` adopts the item; `item->line` = last line index; current line invalidated; `update_minimum_size()` if `fit_content`; redraw.

`add_text(text)` (`rtl.cpp:4275-4334`): no-op if `current` is a table (text must go into a cell). Normalises `\r\n` → `\n`, splits on `\n`; each non-empty piece is appended to the last subitem of `current` if that is an `ITEM_TEXT` (coalescing), else a new `ITEM_TEXT`; each `\n` adds an `ITEM_NEWLINE` and **starts a new Line** in `current_frame`. Note `\r` is not split: it stays inside the text and acts as an in-paragraph line break (used by `[br]`, `rtl.cpp:5953-5954`).

Closing a paragraph item (`pop()`) does **not** start a new Line; subsequent text continues in the same paragraph (and the paragraph's properties still come from its `from` item).

### 9.3 Building API (push / pop / add)

All mutating calls first `_stop_thread()` and lock `data_mutex`. Unless noted, `push_*` fails (`ERR_FAIL_COND`) when `current` is a table.

| Method | Semantics | Cite |
|---|---|---|
| `add_text(text)` | see 9.2.4 | `rtl.cpp:4275` |
| `add_newline()` / `newline()` | adds NEWLINE, new Line; ignored inside a table | `rtl.cpp:4605-4619` |
| `add_image(image, width=0, height=0, color=WHITE, inline_align=CENTER, region=Rect2(), key=null, pad=false, tooltip="", width_unit=PIXEL, height_unit=PIXEL, alt_text="")` | errors on null image, zero-sized texture, negative width/height. With a region with area the texture is wrapped in an `AtlasTexture` (`rtl.cpp:4483-4490`). `size = _get_image_size(...)` (9.7.4). Connects `changed` to `_texture_changed` (re-measures; on size change sets `first_invalid_line = 0`, `rtl.cpp:4262-4273`). Updates configuration warnings (empty alt text warns, `rtl.cpp:2227-2242`). | `rtl.cpp:4465-4507` |
| `update_image(key, mask, image, width, height, color, inline_align, region, pad, tooltip, width_unit, height_unit)` | updates **every** image whose `key == key` according to `ImageUpdateMask` bits. `UPDATE_SIZE`: only values > 0 replace `rq_size`. `UPDATE_WIDTH_UNIT` sets both units. `UPDATE_REGION` without `UPDATE_TEXTURE` edits the existing AtlasTexture region. Reshape (`first_invalid_line = 0`) only if alignment, units, or resolved size changed. | `rtl.cpp:4509-4603` |
| `add_hr(width=90, height=2, color=WHITE, alignment=CENTER, width_in_percent=true, height_in_percent=false)` | ignored in a table; errors on negative sizes. Pushes an `ITEM_PARAGRAPH(alignment)` with ensure-newline, adds an `ITEM_IMAGE` with the theme `horizontal_rule` texture, centre inline alignment, `rq_size=(w,h)`, units percent/pixel, registers it in `hr_list` (texture swapped on theme change, `rtl.cpp:2686-2700`), then pops the paragraph. No newline after it. | `rtl.cpp:4424-4463` |
| `push_font(font, font_size=0)` | errors on null font; `font_size` 0 = inherit | `rtl.cpp:4841-4854` |
| `push_normal/bold/italics/bold_italics/mono()` | errors if the corresponding theme font is null; push a "default font" item (`def_size = true`). `push_bold` inside an italics font item pushes BOLD_ITALICS; `push_italics` inside bold pushes BOLD_ITALICS. | `rtl.cpp:4864-4894` |
| `push_font_size(size)`, `push_outline_size(size)`, `push_color(c)`, `push_outline_color(c)` | plain span items | `rtl.cpp:4896-4934` |
| `push_underline(color=(0,0,0,0))`, `push_strikethrough(color=(0,0,0,0))` | alpha-0 colour = text colour × `underline_alpha`/`strikethrough_alpha` % | `rtl.cpp:4936-4956` |
| `push_paragraph(alignment, base_direction, language="", st_parser=DEFAULT, justification_flags=163, tab_stops=[])` | ensure-newline | `rtl.cpp:4958-4972` |
| `push_indent(level)` | errors on level < 0; ensure-newline | `rtl.cpp:4974-4984` |
| `push_list(level, type, capitalize, bullet="•")` | errors on level < 0; ensure-newline | `rtl.cpp:4986-4999` |
| `push_meta(data, underline_mode=ALWAYS, tooltip="")` | | `rtl.cpp:5001-5011` |
| `push_hint(description)`, `push_language(language)` | | `rtl.cpp:5013-5031` |
| `push_table(columns, inline_align=TOP, align_to_row=-1, name="")` | errors on columns < 1; all columns `expand=false, shrink=true, expand_ratio=1`. `name` is the accessibility name. | `rtl.cpp:5033-5052` |
| `set_table_column_expand(column, expand, ratio=1, shrink=true)` | requires `current` to be the table; index-checked | `rtl.cpp:5167-5178` |
| `set_table_column_name(column, name)` | accessibility column name | `rtl.cpp:5180-5189` |
| `push_cell()` | requires `current` to be a table; pushes a new `ItemFrame{cell=true}` with one Line and makes it `current_frame` | `rtl.cpp:5237-5252` |
| `set_cell_row_background_color(odd, even)`, `set_cell_border_color(c)`, `set_cell_size_override(min, max)`, `set_cell_padding(Rect2)` | require `current` to be a cell frame (call right after `push_cell`). Padding is `Rect2(left, top, right, bottom)` (position = left/top, size = right/bottom). | `rtl.cpp:5191-5235` |
| `get_current_table_column()` | `table.subitems.size() % columns`; -1 (error) if `current` is not a table | `rtl.cpp:5254-5259` |
| `push_dropcap(string, font, size, margins=Rect2(), color=WHITE, outline_size=0, outline_color=(0,0,0,0))` | errors on table, empty string, null font, size <= 0; **non-entering** item (no `pop` needed) | `rtl.cpp:4789-4810`, `rtl.cpp:7855` |
| `push_fade/shake/wave/tornado/rainbow/pulse` | effect items; **do not** enable internal processing — only the BBCode parser does (`rtl.cpp:6630,6653,6676,6705,6728`); `push_pulse` lacks the table check | `rtl.cpp:5054-5123` |
| `push_bgcolor(c)`, `push_fgcolor(c)` | | `rtl.cpp:5125-5143` |
| `push_customfx(effect, env)` | stores `env` into the item's `CharFXTransform.environment`; enables internal processing | `rtl.cpp:5145-5156` |
| `push_context()` / `pop_context()` | `pop_context` pops items (restoring `current_frame` across frames) up to and including the nearest `ITEM_CONTEXT`; stops at `main` | `rtl.cpp:5158-5165`, `rtl.cpp:5276-5297` |
| `pop()` | errors when `current` is `main`; leaving a frame restores `current_frame = parent_frame` | `rtl.cpp:5261-5274` |
| `pop_all()` | `current = current_frame = main` (tag stack untouched) | `rtl.cpp:5299-5305` |
| `clear()` | stops processing, clears tag stack and all items, one empty Line, `first_invalid_line = 0`, resets keyboard focus item, clears selection (`deselect`), `current_idx = 1`, `current_char_ofs = 0`, re-arms `scroll_following` when `scroll_follow`, `update_minimum_size` if `fit_content`, `stack_externally_modified = false` | `rtl.cpp:5307-5342` |
| `remove_paragraph(paragraph, no_invalidate=false)` | false if out of range. Only paragraph → clear all. Otherwise erases the paragraph's items, re-parents survivors whose parent was erased, shifts char offsets and line indices, removes the Line, clears the selection, disables processing if no fx items remain. `no_invalidate` only recomputes following y offsets and scrollbar max and decrements the watermarks; otherwise invalidates from `paragraph` | `rtl.cpp:4662-4764` |
| `invalidate_paragraph(paragraph)` | false if out of range; lowers all three watermarks to `paragraph` | `rtl.cpp:4766-4787` |
| `set_text(text)` | if non-empty and equal → no-op; empty → `clear()`; else `_apply_translation()` (`atr(text)` then `parse_bbcode` if `bbcode_enabled`, else `clear()+add_text`). Resets `stack_externally_modified`. | `rtl.cpp:7384-7416` |
| `parse_bbcode(bbcode)` | `clear()` + `append_text` | `rtl.cpp:5454-5457` |
| `append_text(bbcode)` | parses and appends; open tags remain open across calls (tag stack persists) | `rtl.cpp:5527-6769` |
| `get_parsed_text()` | concatenation over the whole tree: TEXT, dropcap text, `\n` per NEWLINE, `" "` per IMAGE, `"\t"` per INDENT/LIST item | `rtl.cpp:7438-7458` |
| `install_effect(effect)` | errors if not a `RichTextEffect`; appends to `custom_effects`, `reload_effects()` | `rtl.cpp:7716-7723` |
| `reload_effects()` / `set_effects` | re-parses `atr(text)` only if `bbcode_enabled` and the stack was not externally modified | `rtl.cpp:7707-7731` |
| `parse_expressions_for_values(expressions)` | see 9.10.3 | `rtl.cpp:8416-8471` |

### 9.4 BBCode parser (`append_text`)

#### 9.4.1 Tokenising

`append_text` (`rtl.cpp:5527-6769`) stops the shaping thread, locks data, sets `parsing_bbcode = true` (API pushes then do not touch `tag_stack`), normalises `\r\n` → `\n` (`rtl.cpp:5540`) and loops:

1. Text up to the next `[` is collected as `txt` (`rtl.cpp:5543-5549`). If no `[` remains, `txt` is added and parsing ends (`rtl.cpp:5556-5566`).
2. The tag ends at the next `]` **outside quotes** (`_find_unquoted` tracks `'…'` and `"…"`, `rtl.cpp:5463-5497`). No closing `]` → `[` and everything after it is added as literal text (`rtl.cpp:5568-5575`).
3. `tag` = text between brackets. It is split on unquoted spaces (`_split_unquoted`, empty pieces dropped, `rtl.cpp:5499-5525`). Token 0 is `bbcode_name[=bbcode_value]` (split at the first `=`, `rtl.cpp:5597-5603`); each further token containing `=` becomes `bbcode_options[key] = value.unquote()` (`rtl.cpp:5584-5592`). Tokens without `=` are ignored.
4. Many branches match on the **raw `tag` string** (`tag == "u"`, `tag.begins_with("u ")`, `tag.begins_with("color=")`), others on `bbcode_name` (effects). Order of the `if` chain matters (`font_size=` and `opentype_features=` are tested before `font`, `rtl.cpp:6382-6432`).
5. Values: `_get_tag_value(tag)` = substring after the first `=` of the whole tag (`rtl.cpp:5459-5461`). Comma lists use `_split_unquoted(…, ',')` + `unquote()` per element (`_normalize_subtags`, `rtl.cpp:3902-3906`). Integers use `String::to_int`, which **skips non-digit characters and concatenates the digits**, stops at the first `.`, and treats a `-` before any digit as sign (`core/string/ustring.cpp:2265-2291,2300-2307`); e.g. `connected=true` parses as 0. Colours use `Color::from_string(str, fallback)`.

Closing tags (`rtl.cpp:5605-5654`): `[/x]` is accepted only if `x` equals the **top** of `tag_stack` exactly. A mismatched closer is emitted as literal text `"[/x"` and parsing resumes at the `]` (which is then literal too), so the whole `[/x]` appears verbatim. `[/b]`/`[/i]` reset the bold/italics flags. Accepted closers call `pop()`, except `[/img]` and `[/dropcap]` (their items are non-entering). A `/` tag with an empty stack falls through to the unknown-tag path.

Unknown tag (`rtl.cpp:6745-6765`): `[name key=v …]` is looked up as a custom effect (9.10); if none matches, a literal `[` is added and parsing continues right after it, so the tag text appears literally.

List newline handling (`rtl.cpp:5551-5566,5624-5642,5656-5667`): after `[ol]`/`[ul]` open or close tags the first `\n` of the following text is trimmed; an empty list (`[ul][/ul]`) gets one `\n` so it has one item; text before `[/ul]`/`[/ol]` is forced to end with `\n`; consecutive closers add one `\n` only for the innermost list.

Bold/italic composition uses flags `in_bold`/`in_italics` local to one `append_text` call (`rtl.cpp:5535-5536,5669-5688`), unlike `push_bold`/`push_italics`, which inspect the current font item (`rtl.cpp:4870-4888`).

#### 9.4.2 Tag table

"Stack name" is what the closing tag must be; "—" = self-closing.

| Tag / form | Options (aliases) and defaults | Effect | Stack name | Cite |
|---|---|---|---|---|
| `[b]` | — | default font BOLD (BOLD_ITALICS inside `[i]` of the same call) | `b` | `rtl.cpp:5669-5678` |
| `[i]` | — | ITALICS (BOLD_ITALICS inside `[b]`) | `i` | `rtl.cpp:5679-5688` |
| `[code]` | — | MONO default font | `code` | `rtl.cpp:5689-5693` |
| `[table=cols]`, `[table=cols,valign]`, `[table=cols,img_pt,text_pt]`, `[table=cols,img_pt,text_pt,row]` | cols < 1 → 1. 2 values: `top/t`, `center/c`, `bottom/b` → TOP/CENTER/BOTTOM preset. 3+ values: image point `top/t`→TOP_TO, `center/c`→CENTER_TO, `baseline/l`→BASELINE_TO, `bottom/b`→BOTTOM_TO; text point `top/t`, `center/c`, `baseline/l`, `bottom/b` → TO_*. Default INLINE_ALIGNMENT_TOP. 4th value = `align_to_row` (default −1). Option `name=` = accessibility name. Plain `[table]` is not recognised (literal). | `push_table` | `table` | `rtl.cpp:5694-5745` |
| `[cell]` | — | `push_cell` | `cell` | `rtl.cpp:5746-5749` |
| `[cell=ratio]` | ratio < 1 → 1; `set_table_column_expand(current column, true, ratio)` (shrink true), then `push_cell` | cell | `cell` | `rtl.cpp:5750-5760` |
| `[cell …]` | before `push_cell`: `expand=ratio` (< 1 → 1) with `shrink=` (default true; anything but `"true"` = false). After `push_cell`: `border=color` (fallback transparent), `bg=c` (both parities) or `bg=odd,even`, `padding=l,t,r,b` (exactly 4 floats) | cell | `cell` | `rtl.cpp:5761-5811` |
| `[u]`, `[u color=c]` | colour default `(0,0,0,0)` = derive | underline | `u` | `rtl.cpp:5812-5825` |
| `[s]`, `[s color=c]` | same | strikethrough | `s` | `rtl.cpp:5826-5839` |
| `[char=HEX]` | hex code point | adds `chr(HEX)` | — | `rtl.cpp:5840-5843` |
| `[lb]`, `[rb]` | — | adds `[` / `]` | — | `rtl.cpp:5844-5849` |
| `[lrm]` U+200E, `[rlm]` U+200F, `[lre]` U+202A, `[rle]` U+202B, `[lro]` U+202D, `[rlo]` U+202E, `[pdf]` U+202C, `[alm]` U+061C, `[lri]` U+2066, `[rli]` **U+2027** (sic; not U+2067), `[fsi]` U+2068, `[pdi]` U+2069, `[zwj]` U+200D, `[zwnj]` U+200C, `[wj]` U+2060, `[shy]` U+00AD | — | adds the character | — | `rtl.cpp:5850-5897` |
| `[center]`, `[fill]`, `[left]`, `[right]` | uses the control's `text_direction`, `language`, `st_parser`, `default_jst_flags`, `default_tab_stops` | paragraph with that alignment | as tag | `rtl.cpp:5898-5913` |
| `[ul]`, `[ul bullet=X]` | bullet = raw text after `=` (**not unquoted**), default `•` | `push_list(1, LIST_DOTS, false, bullet)` | `ul` | `rtl.cpp:5914-5922` |
| `[ol]` = `[ol type=1]`, `[ol type=a]`, `[ol type=A]`, `[ol type=i]`, `[ol type=I]` | exact string match only | `push_list(1, NUMBERS/LETTERS/ROMAN, capitalize)` | `ol` | `rtl.cpp:5923-5942` |
| `[indent]` | — | `push_indent(1)` | `indent` | `rtl.cpp:5943-5946` |
| `[lang=xx]` | unquoted | `push_language` | `lang` | `rtl.cpp:5947-5951` |
| `[br]` | — | adds `\r` (break inside the paragraph) | — | `rtl.cpp:5952-5955` |
| `[p]` | — | `push_paragraph(LEFT)` with C++ defaults (direction INHERITED, language "", jst 163, no tab stops); ignores the `horizontal_alignment` property | `p` | `rtl.cpp:5956-5959` |
| `[p …]` | `align` = `l/left`, `c/center`, `r/right`, `f/fill` (default LEFT); `direction` (`dir`) = `a/auto`, `l/ltr`, `r/rtl` (default INHERITED); `language` (`lang`) (default control `language`); `bidi_override` (`st`) = `d/default`, `u/uri`, `f/file`, `e/email`, `l/list`, `n/gdscript`, `c/custom` (default DEFAULT); `justification_flags` (`jst`) = comma list of `kashida/k`, `word/w`, `trim/tr`, `after_last_tab/lt`, `skip_last/sl`, `skip_last_with_chars/sv`, `do_not_skip_single/ns` (replaces the default `default_jst_flags`); `tab_stops` = floats split on `,` or `;` (default `default_tab_stops`) | paragraph | `p` | `rtl.cpp:5960-6056` |
| `[url]text[/url]` | meta = raw text up to next `[`, unquoted | `push_meta(url, ALWAYS)` | `url` | `rtl.cpp:6057-6066` |
| `[url=target]` | unquoted | `push_meta(target, ALWAYS)` | `url` | `rtl.cpp:6096-6100` |
| `[url href=… underline=never/always/hover tooltip=…]` | href default `""`; underline default always | `push_meta(href, mode, tooltip)` | `url` | `rtl.cpp:6068-6095` |
| `[hint=text]` | unquoted | `push_hint` | `hint` | `rtl.cpp:6101-6105` |
| `[dropcap …]X[/dropcap]` | `font` (`f`) = resource path (load failure keeps default), default theme `normal_font`; `font_size` default `normal_font_size*3`; `margins=l,t,r,b`; `outline_size` default theme `outline_size`; `color` default theme `default_color`; `outline_color` default theme `font_outline_color`. Dropcap string = raw text up to the next `[` | `push_dropcap` (non-entering) | `dropcap` | `rtl.cpp:6106-6164` |
| `[hr …]` | `align` = `l/left`, `c/center`, `r/right` (default CENTER); `color` default theme `default_color`; `width` default 90 percent, a value ending in `%` = percent, else pixels; `height` default 2 px, `%` = percent | `add_hr` | — | `rtl.cpp:6165-6200` |
| `[img]path[/img]` and forms | 9.4.3 | `add_image` | `img` (closer does not pop) | `rtl.cpp:6202-6367` |
| `[color=c]` | fallback theme `default_color` | `push_color` | `color` | `rtl.cpp:6368-6373` |
| `[outline_color=c]` | fallback `default_color` | `push_outline_color` | `outline_color` | `rtl.cpp:6375-6380` |
| `[font_size=n]` | | `push_font_size` | `font_size` | `rtl.cpp:6382-6386` |
| `[opentype_features=…]`, `[otf=…]` | comma list `tag=int` or `tag` (= 1); tag names via `TS->name_to_tag` | new `FontVariation` over the current font (theme `normal_font` if none); keeps the default-font kind if the current font is a default font | as spelled | `rtl.cpp:6388-6430` |
| `[font=path …]`, `[font …]` | `name` (`n`) = path; `size` (`s`) int; `glyph_spacing` (`gl`), `space_spacing` (`sp`), `top_spacing` (`top`), `bottom_spacing` (`bt`) ints; `embolden` (`emb`) float; `face_index` (`fi`) int; `slant` (`sln`) float → variation transform `(1, slant, 0, 1, 0, 0)`; `opentype_variation` (`otv`) = `tag=float,…`; `opentype_features` (`otf`) = `tag=float` or `tag` (= 1). Always wraps the loaded or current font in a new `FontVariation`; a successfully loaded font makes it a custom font | `push_font(fv, size)` or default-font variation | `font` | `rtl.cpp:6432-6584` |
| `[outline_size=n]` | `MAX(0, n)` | `push_outline_size` | `outline_size` | `rtl.cpp:6586-6590` |
| `[fade start=0 length=10]` | ints | `push_fade` | `fade` | `rtl.cpp:6592-6607` |
| `[shake level=5 rate=20 connected=1]` | `level` int, `rate` float, `connected` via `to_int` | `push_shake` + enable internal process | `shake` | `rtl.cpp:6608-6630` |
| `[wave amp=20 freq=5 connected=1]` | floats | `push_wave(freq, amp, connected)` + process | `wave` | `rtl.cpp:6631-6653` |
| `[tornado radius=10 freq=1 connected=1]` | floats | `push_tornado(freq, radius, connected)` + process | `tornado` | `rtl.cpp:6654-6676` |
| `[rainbow sat=0.8 val=0.8 freq=1 speed=1]` | floats | `push_rainbow` + process | `rainbow` | `rtl.cpp:6677-6705` |
| `[pulse color=(1,1,1,0.25) freq=1 ease=-2]` | | `push_pulse` + process | `pulse` | `rtl.cpp:6706-6728` |
| `[bgcolor=c]`, `[fgcolor=c]` | fallback `default_color` | `push_bgcolor` / `push_fgcolor` | `bgcolor` / `fgcolor` | `rtl.cpp:6729-6743` |
| `[name k=v …]` | custom effect, 9.10.3 | `push_customfx(effect, env)` | `name` | `rtl.cpp:6745-6765` |

The BBCode effect defaults differ from both the item struct defaults and the C++ `push_*` defaults (shake 5/20 vs 10/24; wave amp 20, freq 5 vs 10/1; rainbow sat 0.8 vs 0.9).

#### 9.4.3 `[img]` forms

`[img]res://a.png[/img]`, `[img=WxH]…`, `[img=W]…`, `[img=valign]…`, `[img=img_pt,text_pt]…`, `[img width=… height=… align=… region=x,y,w,h color=c pad=true tooltip=… alt=…]…` (`rtl.cpp:6202-6367`):
- Path = raw text from `]` to the next `[`, loaded as `Texture2D`; on load failure **nothing is added** but the path is still consumed (`rtl.cpp:6239-6248,6366`).
- The main value of `img=…` is parsed twice: as alignment (1 value `top/t`, `center/c`, `bottom/b` → preset; 2 values = image point `top/center/bottom` (no baseline) + text point `top/center/baseline(l)/bottom`), and as size `W` or `WxH` (non-numeric → 0 = auto). In `WxH`, a `%` suffix on **either** part sets `width_unit` to percent; `height_unit` is never set in this form (`rtl.cpp:6286-6293`).
- Named options `width`, `height` (`%` → percent, `em` → em), `align`, `tooltip`, `pad` (`== "true"`) are read **only without a main value**; `region` (exactly 4 floats), `color` (default white) and `alt` are always read.
- Default alignment CENTER; key `Variant()` (BBCode images cannot be addressed by `update_image`).

### 9.5 Layout pipeline

#### 9.5.1 Invalidation watermarks

Every frame (main and cells) has three atomic watermarks (`rtl.h:236-238`); lines at or after the mark need work:

| Watermark | Work | Lowered by |
|---|---|---|
| `first_invalid_line` | full reshape (`_shape_line`) | content edits (`_invalidate_current_line`, `rtl.cpp:4255-4260`), `ENTER_TREE`, autowrap mode/trim flags, visible-characters behaviour (`rtl.cpp:8139-8149`), direction/alignment/jst/tab-stops/language/st-parser when the stack is externally modified (`rtl.cpp:7460-7604`), image size change (`rtl.cpp:4262-4273,4599-4601`) |
| `first_invalid_font_line` | re-font spans in place (`_update_line_font`, `rtl.cpp:436-522`) then resize | `THEME_CHANGED` (`rtl.cpp:2683-2704`), any pushed font's `changed` (`_invalidate_fonts`, `rtl.cpp:4856-4862`) |
| `first_resized_line` | re-wrap at the new width without reshaping (`_resize_line`, `rtl.cpp:524-625`) | `RESIZED` (`rtl.cpp:2675-2681`), `tab_size` (`rtl.cpp:5344-5356`), maximum size change with `fit_content` and wrapping (`rtl.cpp:7813-7824`), scrollbar appearing/disappearing |

`_validate_line_caches()` (`rtl.cpp:4102-4176`) is called lazily from `DRAW`, accessibility update and every query (`get_line_count`, `get_content_height`, `is_finished`, …). If all lines are shaped it updates fonts and resizes synchronously (even in threaded mode); otherwise it shapes from `first_invalid_line`, synchronously or on a worker (9.5.4). After layout, `update_minimum_size()` when `fit_content` (`rtl.cpp:4146-4148,4249-4251`).

Text rect: `Rect2(normal.offset, size - normal.minimum_size)` (`rtl.cpp:205-207`). Wrap width = text rect width, or `min(that, combined_maximum_width - normal.min_width)` (≥ 1) when autowrap is on and a maximum width is set (`rtl.cpp:209-221`). Main-frame lines are laid out at `wrap_width - scroll_w` (`rtl.cpp:4139,4230`).

#### 9.5.2 Shaping one paragraph (`_shape_line`, `rtl.cpp:662-914`)

1. Break flags from `autowrap_mode`: WORD_SMART → `WORD_BOUND|ADAPTIVE|MANDATORY`; WORD → `WORD_BOUND|MANDATORY`; ARBITRARY → `GRAPHEME_BOUND|MANDATORY`; OFF → `MANDATORY`; OR `autowrap_trim_flags` (stored masked with `BREAK_TRIM_MASK`, `rtl.cpp:7627-7637`) (`rtl.cpp:670-684`).
2. Clear buffer; set justification flags; `char_offset` from the running counter; list prefixes (9.7.1); `indent = _find_margin + prefix_width`; `offset.x = indent`; width `p_width - indent`; alignment; direction (`rtl.cpp:686-703`).
3. Tabs: paragraph/default tab stops if non-empty, else a single stop of `max(1, tab_size * (space advance + SPACING_SPACE))` of the base font (`rtl.cpp:705-712`).
4. Items of the paragraph: DROPCAP → `set_dropcap` (last wins); NEWLINE → U+200B span with the resolved font, counts 1 char; TEXT → span with resolved font/size/language and the item `rid` as span meta; IMAGE → inline object (1 char; percent/em sizes resolved); TABLE → shape cells (9.6), inline object `(total_width, total_height)` with baseline `rows_baseline[align_to_row]` (row −1 = last row), counts the cells' chars (`rtl.cpp:720-879`).
5. If the paragraph did not end with a NEWLINE, a U+200B with the last item's font is appended so lines keep uniform height (`rtl.cpp:881-901`).
6. BiDi override from the paragraph's structured-text parser and `structured_text_bidi_override_options` (`rtl.cpp:903-908`).
7. `offset.y` = running height; returns `get_height(...)` (`rtl.cpp:912-913`).

`_resize_line` redoes steps 2–3, re-resolves percent/em image sizes and re-lays tables without reshaping (`rtl.cpp:524-625`). Note its display buffer uses a tab stop without `MAX(1, …)` and without space spacing (`rtl.cpp:549-553`).

#### 9.5.3 Scrollbar and content size

After each laid-out line `_update_scroll_exceeds` (`rtl.cpp:4066-4100`): `exceeds = scroll_active && total_height > control height (get_size().height, not the text rect) && wrap_width > scrollbar min width`. If visibility changes: show and anchor (or hide, `scroll_w = 0`) the scrollbar and re-resize all lines so far at the new width. Then `max = total_height`, `page = text_rect.height`, value = `total_height` when `scroll_follow && scroll_following`, else the previous value. `updating_scroll` suppresses `_scroll_changed` meanwhile. The bar is hidden at the end of validation when not needed (`rtl.cpp:4127-4129,4150-4152`).

`get_content_height()` (`rtl.cpp:7733-7748`) = last paragraph `offset.y + size.y + line_count*line_separation + paragraph_separation`; with negative `line_separation`: `offset.y + size.y + (line_count-1)*line_separation`, no paragraph separation. `get_content_width()` = max over paragraphs of `offset.x + size.x` (`rtl.cpp:7754-7764`).

#### 9.5.4 Threaded layout and the `finished` event

- `threaded = true`: `_validate_line_caches` sets `updating`, adds a `WorkerThreadPool` task running `_process_line_caches`, enables internal *physics* processing (only `queue_redraw()` while visible, `rtl.cpp:2745-2749`), stamps `loading_started`, returns false (`rtl.cpp:4156-4165`). Every mutator calls `_stop_thread()` first: sets `stop_thread` and waits for the task (`rtl.cpp:4012-4017,4039-4044`); the worker checks `stop_thread` after each line and returns early (`rtl.cpp:4204-4241`).
- Progress `loaded = i / line_count` after each shaped line (`rtl.cpp:4241`).
- While unfinished, `DRAW` shows a progress bar once `progress_bar_delay` ms (default 1000; ≤ 0 disables) have elapsed: at `x = normal.offset.x`, `y = size.h - normal.offset.y - sb_w`, width `size.w - (normal.offset.x + sb_w)*2`, height `sb_w` (scrollbar min width); ProgressBar `background` stylebox, then `fill` of width `round(loaded*(w - fill_min_w)) + fill_min_w`, right-aligned for RTL layout (`rtl.cpp:2766-2784`). Already shaped lines are drawn.
- Completion: `_thread_end` via `call_deferred` on the main thread disables physics processing, hides an unneeded scrollbar, redraws (`rtl.cpp:3995-4010`).
- `is_finished()` validates and is true only when not updating and all three watermarks are at the end (`rtl.cpp:4026-4033`); `is_updating()` = updating or validating (`rtl.cpp:4035-4037`); `get_pending_paragraphs()` = lines − first_invalid_line (`rtl.cpp:4019-4024`). `set_threaded` stops a running task and redraws (`rtl.cpp:4046-4052`).
- Effects do not advance while unfinished (`rtl.cpp:2883-2891`).

**Event `finished()`** — emitted at the end of `_process_line_caches` (`rtl.cpp:4252`), i.e. whenever a full shaping pass from `first_invalid_line` completes. Fires synchronously inside whatever triggered validation (draw, a query, `set_autowrap_mode`, `set_text_direction`, …) when not threaded, and **immediately on the worker thread** (not deferred) when threaded. Not emitted for font-only or resize-only passes, for aborted passes, or outside the tree (`rtl.cpp:4180-4183`). It reflects programmatic content/layout changes, never user input directly. Re-entrancy: a handler that mutates the label calls `_stop_thread()`/locks `data_mutex` while the pass is ending; in threaded mode the handler runs off the main thread.

#### 9.5.5 Property changes, `text`, auto-translate

- `_apply_translation()` (`rtl.cpp:7400-7416`): `atr(text)` then reparse (BBCode) or `clear()+add_text`. Runs on `set_text`, `set_use_bbcode` (`rtl.cpp:7422-7432`), `NOTIFICATION_TRANSLATION_CHANGED`/`LAYOUT_DIRECTION_CHANGED` (`rtl.cpp:2736-2743`), `set_scroll_active` (`rtl.cpp:5410`), and the paragraph-default setters (`text_direction`, `horizontal_alignment`, `justification_flags`, `tab_stops`, `structured_text_bidi_override`, `language`) — but only while `!stack_externally_modified`. Once content was built through the API, those setters instead invalidate all lines and validate (`rtl.cpp:7464-7473,7485-7494,7519-7528,7538-7547,7559-7566,7595-7602`). Reparsing discards API-built content.
- `ENTER_TREE` calls `set_text(text)` (no-op when unchanged) and invalidates all lines (`rtl.cpp:2706-2716`).
- Setters validate ranges: alignments 0..3 (`rtl.cpp:7482,7502`), text direction −1..3 (`rtl.cpp:7461`). `vertical_alignment` only redraws (applied at draw/hit time).
- `set_autowrap_mode`/`set_autowrap_trim_flags`: invalidate, validate, redraw, `update_minimum_size` (`rtl.cpp:7610-7637`). `set_fit_content`: `update_minimum_size` (`rtl.cpp:5362-5369`). `set_meta_underline`, `set_hint_underline`: redraw only (`rtl.cpp:5375-5395`). `set_structured_text_bidi_override_options` always invalidates (`rtl.cpp:7574-7584`).

#### 9.5.6 Minimum size (`get_minimum_size`, `rtl.cpp:8295-8327`)

With `sb = normal.minimum_size`, `wrap_max = autowrap != OFF && combined_maximum_size.x > 0`:
- `fit_content`: `min.y = get_content_height()`; `min.x = get_content_width()` unless `wrap_max`.
- `wrap_max`: validates; `natural = max ceil(offset.x + non_wrapped_width)` over shaped paragraphs; `min.x = min(natural, max(1, max.x - sb.x))`.
- Result: autowrap on → `sb + (wrap_max ? max(1, min.x) : 1, min.y)`; autowrap off → `sb + min`. Without `fit_content`: `sb + (1, 0)` when wrapping, `sb` when not.

### 9.A Coverage reference blocks

**Coverage reference — Godot `RichTextEffect`** (declared `scene/gui/rich_text_effect.h:100` (`: Resource`); reference `doc/classes/RichTextEffect.xml`). A custom effect for a .

Operations (Godot methods, 1): `_process_custom_fx(char_fx) virtual const`.

**Coverage reference — Godot `CharFXTransform`** (declared `scene/gui/rich_text_effect.h:36` (`: RefCounted`); binds `scene/gui/rich_text_effect.cpp:67`; reference `doc/classes/CharFXTransform.xml`). Controls how an individual character will be displayed in a .

| Configurable aspect (Godot property) | Type | Default | Bound at `rich_text_effect.cpp` |
|---|---|---|---|
| `color` | Color | `Color(0, 0, 0, 1)` | 113 |
| `elapsed_time` | float | `0.0` | 109 |
| `env` | Dictionary | `{}` | 114 |
| `font` | RID | `RID()` | 119 |
| `glyph_count` | int | `0` | 116 |
| `glyph_flags` | int | `0` | 117 |
| `glyph_index` | int | `0` | 115 |
| `offset` | Vector2 | `Vector2(0, 0)` | 112 |
| `outline` | bool | `false` | 111 |
| `range` | Vector2i | `Vector2i(0, 0)` | 108 |
| `relative_index` | int | `0` | 118 |
| `transform` | Transform2D | `Transform2D(1, 0, 0, 1, 0, 0)` | 107 |
| `visible` | bool | `true` | 110 |

## 10. ItemList, Tree, TabBar and TabContainer

### 10.1 ItemList

`ItemList : Control` (`scene/gui/item_list.h:38`): a flat, scrollable list of items laid out in one or more
columns (a grid when `max_columns != 1`), with single / multi / toggle selection.

**Coverage reference — Godot `ItemList`** (declared `scene/gui/item_list.h:38` (`: Control`); binds `scene/gui/item_list.cpp:2305`; reference `doc/classes/ItemList.xml`). A vertical list of selectable items with one or multiple columns.

| Configurable aspect (Godot property) | Type | Default | Bound at `item_list.cpp` |
|---|---|---|---|
| `allow_reselect` | bool | `false` | 2436 |
| `allow_rmb_select` | bool | `false` | 2437 |
| `allow_search` | bool | `true` | 2438 |
| `auto_height` | bool | `false` | 2441 |
| `auto_width` | bool | `false` | 2440 |
| `fixed_column_width` | int | `0` | 2450 |
| `fixed_icon_size` | Vector2i | `Vector2i(0, 0)` | 2454 |
| `icon_mode` | ItemList.IconMode | `1` | 2452 |
| `icon_scale` | float | `1.0` | 2453 |
| `item_count` | int | `0` | — |
| `item_{index}/disabled` | bool | `false` | — |
| `item_{index}/icon` | Texture2D | — | — |
| `item_{index}/selectable` | bool | `true` | — |
| `item_{index}/text` | String | `""` | — |
| `max_columns` | int | `1` | 2448 |
| `max_text_lines` | int | `1` | 2439 |
| `same_column_width` | bool | `false` | 2449 |
| `scroll_hint_mode` | ItemList.ScrollHintMode | `0` | 2444 |
| `select_mode` | ItemList.SelectMode | `0` | 2435 |
| `text_overrun_behavior` | TextServer.OverrunBehavior | `3` | 2442 |
| `tile_scroll_hint` | bool | `false` | 2445 |
| `wraparound_items` | bool | `true` | 2443 |

Overridden inherited defaults: `clip_contents` = `true`, `focus_mode` = `2`.

Events (Godot signals; see the prose for firing rules): `empty_clicked(at_position: Vector2, mouse_button_index: int)` (item_list.cpp:2469); `item_activated(index: int)` (item_list.cpp:2472); `item_clicked(index: int, at_position: Vector2, mouse_button_index: int)` (item_list.cpp:2470); `item_selected(index: int)` (item_list.cpp:2468); `multi_selected(index: int, selected: bool)` (item_list.cpp:2471).

Enumerated options:
- `IconMode`: `ICON_MODE_TOP`=0, `ICON_MODE_LEFT`=1
- `SelectMode`: `SELECT_SINGLE`=0, `SELECT_MULTI`=1, `SELECT_TOGGLE`=2
- `ScrollHintMode`: `SCROLL_HINT_MODE_DISABLED`=0, `SCROLL_HINT_MODE_BOTH`=1, `SCROLL_HINT_MODE_TOP`=2, `SCROLL_HINT_MODE_BOTTOM`=3

| Styleable part (theme item) | Kind | Default (`default_theme.cpp` line: value) | Bound at `item_list.cpp` |
|---|---|---|---|
| `font_color` | color | 975: `control_font_lower_color` = `Color(0.65, 0.65, 0.65, 1)` | 2482 |
| `font_hovered_color` | color | 976: `control_font_hover_color` = `Color(0.95, 0.95, 0.95, 1)` | 2483 |
| `font_hovered_selected_color` | color | 977: `control_font_pressed_color` = `Color(1, 1, 1, 1)` | 2484 |
| `font_outline_color` | color | 979: `Color(0, 0, 0)` = `Color(0, 0, 0, 1)` | 2487 |
| `font_selected_color` | color | 978: `control_font_pressed_color` = `Color(1, 1, 1, 1)` | 2485 |
| `guide_color` | color | 980: `Color(0.7, 0.7, 0.7, 0.25)` = `Color(0.7, 0.7, 0.7, 0.25)` | 2500 |
| `scroll_hint_color` | color | 981: `Color(0, 0, 0)` = `Color(0, 0, 0, 1)` | 2489 |
| `h_separation` | constant | 967: `Math::round(4 * scale)` = `4` | 2474 |
| `icon_margin` | constant | 969: `Math::round(4 * scale)` = `4` | 2492 |
| `line_separation` | constant | 970: `Math::round(2 * scale)` = `2` | 2491 |
| `outline_size` | constant | 991: `0` = `0` | 2486 |
| `v_separation` | constant | 968: `Math::round(4 * scale)` = `4` | 2475 |
| `font` | font | 972: `Ref<Font>()` | 2480 |
| `font_size` | font_size | 973: `-1` | 2481 |
| `scroll_hint` | icon | 989: `icons["scroll_hint_vertical"]` | 2488 |
| `cursor` | stylebox | 987: `focus` | 2499 |
| `cursor_unfocused` | stylebox | 988: `focus` | 2498 |
| `focus` | stylebox | 966: `focus` | 2478 |
| `hovered` | stylebox | 982: `make_flat_stylebox(Color(1, 1, 1, 0.07))` | 2493 |
| `hovered_selected` | stylebox | 983: `make_flat_stylebox(style_hover_selected_color)` | 2494 |
| `hovered_selected_focus` | stylebox | 984: `make_flat_stylebox(style_hover_selected_color)` | 2495 |
| `panel` | stylebox | 965: `make_flat_stylebox(style_normal_color)` | 2477 |
| `selected` | stylebox | 985: `make_flat_stylebox(style_selected_color)` | 2496 |
| `selected_focus` | stylebox | 986: `make_flat_stylebox(style_selected_color)` | 2497 |

Operations (Godot methods, 49): `add_icon_item(icon, selectable)`, `add_item(text, icon, selectable)`, `center_on_current(center_verically, center_horizontally)`, `clear()`, `deselect(idx)`, `deselect_all()`, `ensure_current_is_visible()`, `force_update_list_size()`, `get_h_scroll_bar()`, `get_item_at_position(position, exact) const`, `get_item_auto_translate_mode(idx) const`, `get_item_custom_bg_color(idx) const`, `get_item_custom_fg_color(idx) const`, `get_item_icon(idx) const`, `get_item_icon_modulate(idx) const`, `get_item_icon_region(idx) const`, `get_item_language(idx) const`, `get_item_metadata(idx) const`, `get_item_rect(idx, expand) const`, `get_item_text(idx) const`, `get_item_text_direction(idx) const`, `get_item_tooltip(idx) const`, `get_selected_items()`, `get_v_scroll_bar()`, `is_anything_selected()`, `is_item_disabled(idx) const`, `is_item_icon_transposed(idx) const`, `is_item_selectable(idx) const`, `is_item_tooltip_enabled(idx) const`, `is_selected(idx) const`, `move_item(from_idx, to_idx)`, `remove_item(idx)`, `select(idx, single)`, `set_item_auto_translate_mode(idx, mode)`, `set_item_custom_bg_color(idx, custom_bg_color)`, `set_item_custom_fg_color(idx, custom_fg_color)`, `set_item_disabled(idx, disabled)`, `set_item_icon(idx, icon)`, `set_item_icon_modulate(idx, modulate)`, `set_item_icon_region(idx, rect)`, `set_item_icon_transposed(idx, transposed)`, `set_item_language(idx, language)`, `set_item_metadata(idx, metadata)`, `set_item_selectable(idx, selectable)`, `set_item_text(idx, text)`, `set_item_text_direction(idx, direction)`, `set_item_tooltip(idx, tooltip)`, `set_item_tooltip_enabled(idx, enable)`, `sort_items_by_text()`.

#### 10.1.1 Internal structure

- Constructor creates two internal children, `VScrollBar` then `HScrollBar`, both `INTERNAL_MODE_FRONT`,
  `use_parent_material = true`, each `value_changed -> _scroll_changed -> queue_redraw()`
  (`scene/gui/item_list.cpp:2513-2522`, `:1948-1950`). It connects its own `mouse_exited` to `_mouse_exited`
  (`:2524`), sets `focus_mode = FOCUS_ALL` and `clip_contents = true` (`:2526-2527`).
- Scroll bars are positioned on every `NOTIFICATION_DRAW` with anchors/offsets inside the `panel` style
  margins (v bar at the end side, h bar at the bottom, h bar shortened by the v bar width); in RTL the left and
  right panel margins are swapped but the v bar still sits at `ANCHOR_END` (`:1404-1418`).
- Per-item record `Item` (`scene/gui/item_list.h:63-100`): `icon`, `icon_transposed`, `icon_region` (Rect2i),
  `icon_modulate` (white), `tag_icon`, `text`, `xl_text` (translated), `text_buf` (`TextParagraph`),
  `language`, `text_direction` (default `TEXT_DIRECTION_AUTO`), `auto_translate_mode` (INHERIT),
  `selectable` (true), `selected`, `disabled`, `tooltip_enabled` (true), `metadata`, `tooltip`, `custom_fg`
  (default `Color()` = transparent black, meaning "unset"), `custom_bg` (`Color(0,0,0,0)`), `column`,
  `rect_cache`, `min_rect_cache`. Items sort by `text` (`operator<`, `:97`).
- Controller state (`scene/gui/item_list.h:107-163`): `current = -1`, `hovered = -1`, `shift_anchor = -1`,
  `shape_changed = true` (dirty flag for layout), `ensure_selected_visible`, `separators` (row y positions),
  `current_columns = 1`, `search_string`/`search_time_msec`, `defer_select_single = -1`,
  `fixed_tag_icon_size`, `do_autoscroll_to_bottom`.
- Inspector exposure: dynamic array properties `item_count` + `item_{i}/text|icon|selectable|disabled` via
  `PropertyListHelper` with prefix `item_` (`scene/gui/item_list.cpp:2504-2510`). Deprecated `items`
  property (flat array of `[text, icon, disabled]` triples) is still accepted by `_set` (`:2284-2301`).
- Not bound to scripts (C++ only, used by the editor): `set_item_tag_icon` / `set_fixed_tag_icon_size`
  (`scene/gui/item_list.h:252,310`), `set_current`/`get_current` (`:278-279`), `find_metadata` (`:325`),
  `is_pos_at_end_of_items` (`:330`), `set_autoscroll_to_bottom` (`:346`).

#### 10.1.2 Item API semantics

| Rule | Detail | Cite |
|---|---|---|
| Negative index in setters | Every `set_item_*` maps `idx < 0` to `idx + item_count` before `ERR_FAIL_INDEX`; getters do NOT (negative index fails). | `scene/gui/item_list.cpp:93-97`, `:111-113` |
| `add_item(text, icon=null, selectable=true)` | Appends, translates (`_atr`), shapes, sets `shape_changed`, `notify_property_list_changed()`; returns new index. | `:61-77` |
| `add_icon_item(icon, selectable=true)` | Same without text (no shaping). | `:79-91` |
| No-op on equal value | `set_item_text`, `tooltip`, `icon`, `icon_transposed`, `icon_region`, `icon_modulate`, `custom_bg/fg`, `disabled`, `metadata`, `tag_icon` return early if unchanged. `set_item_selectable` always writes. | `:99-101`, `:372-381` |
| Re-layout triggers | `shape_changed = true` + redraw: text, tooltip, icon, icon_transposed, icon_region, tag_icon, metadata, add/remove/move/clear/count, fixed_column_width, same_column_width, max_text_lines, max_columns, icon_mode, fixed_icon_size, icon_scale, auto_width/height, text_overrun_behavior, wraparound_items, RESIZED, THEME/LAYOUT_DIRECTION/TRANSLATION changed. Redraw only: icon_modulate, custom_bg/fg, disabled, select_mode, scroll_hint_mode, tile_scroll_hint. | `:93-736`, `:1377-1399`, `:2139-2247` |
| Icon change | `set_item_icon` disconnects `changed` from the old texture and connects it to `queue_redraw` on the new one. | `:221-228` |
| Icon size | `icon_region` size if both axes non-zero (abs), else texture size; swapped when transposed; zero size if no icon. | `:709-726` |
| `set_item_text_direction` | Error if outside `-1..3`. `TEXT_DIRECTION_INHERITED` uses `is_layout_rtl()`. | `:121`, `:45-49` |
| Translation | `_atr`: INHERIT -> `atr()`, ALWAYS -> `tr()`, DISABLED -> raw text. Item language falls back to the control locale. | `:1986-2001`, `:50` |
| `set_max_text_lines(n)` | Error if `n < 1`. | `:623` |
| `set_max_columns(n)` | Error if `n < 0`; `0` means unlimited. | `:645`, `:1838-1841` |
| `set_fixed_column_width(w)` | Error if `w < 0`; `0` = auto. | `:593` |
| `set_icon_mode` | Error if not 0/1. | `:676` |
| `set_icon_scale` | Error if non-finite. | `:2140` |
| `get_item_rect(idx, expand=true)` | `rect_cache` offset by panel `get_offset()`; with `expand` and idx in the last column, width extends to the control width minus panel minimum width minus v-bar width (if visible). | `:342-355` |
| `remove_item(idx)` | If `current == idx`, `current = -1` (otherwise `current` is NOT shifted). Cancels pending deferred selection. | `:557-573` |
| `clear()` | `current = -1`, cancels `ensure_selected_visible` and deferred selection. | `:575-590` |
| `move_item(from, to)` | If the first selected item is `from`, `current = to`; otherwise `current` is unchanged. | `:512-528` |
| `set_item_count(n)` | Error if `n < 0`; resizes with default items. | `:530-551` |
| `sort_items_by_text()` | Sorts by `String <`; in SINGLE mode re-`select()`s the selected item so `current` follows it. | `:2089-2103` |
| `get_tooltip(pos)` | Item under `pos` (exact): `""` if `tooltip_enabled == false`, else `tooltip`, else `text`, else `Control::get_tooltip`. Auto-translate mode of the tooltip = the item's. | `:2063-2087` |

#### 10.1.3 Selection semantics

| Method | SINGLE (or `single=true`) | MULTI / TOGGLE with `single=false` | Cite |
|---|---|---|---|
| `select(idx, single=true)` | Ignored if item not selectable or disabled; selects only `idx`, `current = idx`, cancels pending ensure-visible. | Adds `idx` if selectable and enabled; `current` unchanged. | `scene/gui/item_list.cpp:429-454` |
| `deselect(idx)` | Clears it and sets `current = -1`. | Clears it only. | `:456-468` |
| `deselect_all()` | Clears all, `current = -1` (no-op on empty list). | same | `:470-484` |
| `get_selected_items()` | Stops at the first selected item. | All selected. | `:2155-2166` |
| `set_current(i)` (C++) | Calls `select(i, true)`. | Moves the cursor only. | `:492-506` |

Programmatic `select`/`deselect` never emit signals; only input does.

#### 10.1.4 Mouse input (`gui_input`, `scene/gui/item_list.cpp:738-1183`)

Hit test: `get_item_at_position(pos, exact=false)` subtracts the panel offset, adds scroll values, mirrors X in
RTL, extends the last item of each row to the right edge of the control, skips items with negative width,
returns the first rect that contains the point, or (non-exact only) the nearest by `Rect2::distance_to`; `-1`
if none (`:2003-2044`). Input always uses `exact = true` (`:770`, `:782`).

Mouse motion: updates `hovered` and redraws when it changes (`:769-777`); `mouse_exited` resets `hovered = -1`
(`:1952-1959`). Any mouse motion cancels a pending deferred single selection (`:749-752`).

Mouse button press (any press clears `search_string`, `:780`). Let `i` = exact item under cursor.

| Condition (checked in order) | Action and signals (in order) | Cite |
|---|---|---|
| `i != -1`, button LEFT (or RIGHT with `allow_rmb_select`), item disabled | Nothing, return. | `:787-790` |
| MULTI, item selected, Ctrl/Cmd held | `deselect(i)`; `multi_selected(i,false)`; `item_clicked(i, local_mouse, button)`. | `:792-795` |
| MULTI, Shift held, `0 <= current < count`, `current != i` | For each `j` in `[min, max]` that is selectable and enabled: `select(j,false)`, `multi_selected(j,true)` only if it was not selected; then `item_clicked`. `current` is NOT moved. | `:797-816` |
| MULTI, LEFT, no double-click, no Ctrl, item selectable and already selected | Defer: `defer_select_single = i`, return. On the matching LEFT release: `select(i, true)` then `multi_selected(i, true)` (single-select of the pressed item, so a drag can start from a multi-selection). | `:819-827`, `:761-767` |
| TOGGLE | If selectable: toggle; `current = i`; `multi_selected(i, new_state)`. | `:829-840` |
| SINGLE/MULTI, selectable, and (not selected or `allow_reselect`) | `select(i, SINGLE or !Ctrl)`; SINGLE -> `item_selected(i)`, MULTI -> `multi_selected(i, true)`. | `:841-849` |
| (then, for the two rows above) | `item_clicked(i, local_mouse, button)`; then if LEFT and double-click: `item_activated(i)`. | `:851-855` |
| `i != -1`, other button (e.g. RMB without `allow_rmb_select`, MMB) | `item_clicked(i, ...)` unless disabled. No selection. | `:859-862` |
| `i == -1` (any button, including wheel) | `empty_clicked(local_mouse, button)`. | `:863-866` |

Note: `item_clicked` / `empty_clicked` carry `get_local_mouse_position()`, not the event position
(`:795`, `:865`). Wheel presses on empty space also emit `empty_clicked` because the check precedes wheel
handling.

Wheel (copied from ScrollContainer, `:868-912`): WHEEL_UP/DOWN scroll the v bar by `page / 8 * factor`; with
Shift, or when the v bar is hidden, they scroll the h bar instead. WHEEL_LEFT/RIGHT scroll the h bar; with
Shift or h bar hidden, the v bar. Pan gesture: `value += page * delta / 8` on each axis (`:1171-1175`). The
event is accepted only if a wheel changed a scroll value (`:1177-1179`).

#### 10.1.5 Keyboard input

Only when the event is pressed and the list is non-empty (`scene/gui/item_list.cpp:914`). Releasing SHIFT
resets `shift_anchor = -1` (`:757-759`). `CAN_SELECT(i)` = selectable and not disabled (`:741`). Arrow/page
navigation in SINGLE mode moves selection (`set_current` -> `select`) and emits `item_selected(current)`; in
MULTI/TOGGLE it only moves the cursor. Every move calls `ensure_current_is_visible()`.

| Action (allow echo?) | Behaviour | Cite |
|---|---|---|
| `ui_menu` (echo) | If `current != -1` and `allow_rmb_select` and current enabled: `item_clicked(current, get_item_rect(current).position, MOUSE_BUTTON_RIGHT)`, accept. | `:915-929` |
| Shift+`ui_up` (MULTI, no echo) | `_shift_range_select(current, max(current - max_columns, 0))`. | `:931-935` |
| `ui_up` (echo) | If a type-ahead string is active and less than `2 * incremental_search_max_interval_msec` has passed since the last typed char: jump to the previous item (backwards from `current - 1`) that `begins_with(search_string)` (case-sensitive) and is selectable; accept; return. Else, if `current >= current_columns`: step up one row, skipping non-selectable items by whole rows; accept even if nothing found. | `:937-975` |
| Shift+`ui_down` (MULTI) | `_shift_range_select(current, min(current + max_columns, count - 1))`. | `:978-982` |
| `ui_down` (echo) | Mirror of `ui_up` (search forward / step down one row while `current < count - current_columns`). | `:984-1020` |
| `ui_page_up` / `ui_page_down` (echo) | Clear search; try `current -/+ current_columns * k` for k = 4,3,2,1 and take the first in range and selectable (jump up to 4 rows). | `:1021-1052` |
| Shift+`ui_left` / `ui_right` (MULTI) | `_shift_range_select(current, current -/+ 1)` clamped to `[0, count-1]`. | `:1055-1059`, `:1084-1088` |
| `ui_left` / `ui_right` (echo) | Clear search; move to previous/next selectable item only if it stays in the same row; accept. | `:1061-1081`, `:1090-1109` |
| `ui_cancel` | Clears `search_string` (not accepted). | `:1110-1111` |
| `ui_select` (MULTI or TOGGLE) | Toggle `current`: select + `multi_selected(current,true)` if selectable and not selected; else if selected, deselect + `multi_selected(current,false)`. | `:1112-1121` |
| `ui_accept` | Clear search; `item_activated(current)` if valid and enabled. | `:1122-1127` |
| Printable key (`allow_search`, unicode != 0) | Type-ahead: if more than `incremental_search_max_interval_msec` (project setting, default 2000 ms, `core/config/project_settings.cpp:1812`) since last char, reset string; append the char unless the string already equals that single char (so repeating one letter cycles); search from `current + 1`, wrapping to 0 (no wrap if `current` is 0 or -1), stopping at `current`; match is case-insensitive prefix (`findn == 0`); on match `set_current`, ensure visible, SINGLE -> `item_selected`. | `:1128-1167` |

Notes: the shift-range helpers use `max_columns`, not `current_columns` (`:932`, `:979`). Type-ahead does not
skip non-selectable items (`:1158`), arrow keys do. Type-ahead and arrows ignore `wraparound_items`; that
property only affects layout.

`_shift_range_select(from, to)` (`:1961-1984`): first call sets `shift_anchor = from`; then every item inside
`[min(anchor,to), max(anchor,to)]` is selected (emitting `multi_selected(i,true)` if newly selected) and every
selected item outside is deselected (`multi_selected(i,false)`), in index order; `current = to`.

#### 10.1.6 Layout algorithm (`force_update_list_size`, `scene/gui/item_list.cpp:1767-1946`)

Runs only when `shape_changed`; called at the start of every `NOTIFICATION_DRAW` (`:1402`), on accessibility
update (`:1326`) and on demand (bound `force_update_list_size`). Steps:

1. Per item minimum size (`:1777-1830`):
   - icon: `fixed_icon_size * icon_scale` if both fixed axes > 0, else `icon_size * icon_scale`; plus
     `icon_margin` on y (TOP) or x (LEFT) only if the item also has text;
   - text (non-empty): `text_buf.width = fixed_column_width` or `-1`; TOP: `w = max(w, text_w)`,
     `h += text_h + line_separation * max_text_lines`; LEFT: `h = max(h, text_h)`, `w += text_w`;
   - `fixed_column_width > 0` forces `w = fixed_column_width`; track `max_column_width`;
   - add `max(v_separation,0)` to h and `max(h_separation,0)` to w.
   Text shaping (`_shape_text`, `:41-59`): TOP mode with `max_text_lines > 0` uses break flags
   MANDATORY|WORD_BOUND|GRAPHEME_BOUND|TRIM_START/END_EDGE_SPACES; LEFT mode uses BREAK_NONE (single line);
   overrun behaviour and `max_lines_visible = max_text_lines` always set.
2. `fit_size = width - panel.min_width` (+ h scroll range when `!wraparound_items`) (`:1832-1835`).
3. `current_columns = max_columns` or `INT_MAX` when `max_columns == 0` (`:1838-1841`). Loop (`:1844-1942`):
   place items left to right; if `current_columns > 1`, the next item would exceed `fit_size`, `auto_width` is
   off and `wraparound_items` is on, set `current_columns = max(col, 1)` and restart. `same_column_width`
   forces every rect width to `max_column_width + h_separation`. When a row completes, all its items get the
   row's max height and a separator y is recorded (except after the last item).
4. After a pass: `v_page = max(0, h - panel.min_h)`, `v_max = max(v_page, content_h)`; `h_page` likewise;
   `h_max = 0` when wrapping, else `max(h_page, max_w)` (`:1888-1894`). If no v scroll is needed (or RTL),
   `fit_size -= v_bar_min_width` (`:1896-1898`, applies to a later retry). On success: last row heights
   equalised; `auto_height_value = content_h + panel.min_h`; `auto_width_value = max_w + panel.min_w`
   (+ v bar width if shown; + h bar height to auto height if shown); v bar hidden and reset to 0 when content
   fits; `autoscroll_to_bottom` sets v value to max; in RTL without wraparound the h bar range is
   `[-(h_max - h_page), h_page]` (`:1900-1939`).
5. `update_minimum_size()`; `shape_changed = false` (`:1944-1945`).

Minimum size (`:2178-2188`): `(auto_width ? auto_width_value : 0, auto_height ? auto_height_value : 0)`.
Because the values are refreshed during draw, the minimum size settles one frame later.

`wraparound_items = false` turns the list into a single (or `max_columns`-wide) horizontal strip with an
h scroll bar; with `true` items wrap into as many columns as fit (when `max_columns` allows) and there is no
horizontal scrolling.

#### 10.1.7 Drawing (`NOTIFICATION_DRAW`, `scene/gui/item_list.cpp:1401-1763`)

Order:

1. `panel` stylebox over the full rect (`:1426`).
2. Choose `selected_focus` + `cursor` when `has_focus(true)`, else `selected` + `cursor_unfocused` (`:1431-1437`).
   (The theme cache names are swapped relative to the theme item names: `cursor` is the focused one.)
3. Apply pending `ensure_current_is_visible` (minimal scroll so `current`'s rect is inside the page on both
   axes), then clear the flag (`:1440-1461`).
4. `base_ofs = panel.offset - scroll` (RTL adds h scroll) (`:1463-1469`).
5. Row separators with `guide_color`, only in ICON_MODE_LEFT, from the first visible separator (binary search)
   (`:1477-1494`).
6. Items from the first visible (binary search on `rect_cache`, then back to column 0) while inside the clip
   (`:1496-1530`). Single-column lists stretch each rect to full width (`:1534-1536`). Backgrounds:
   `selected` if selected and not hovered; `hovered_selected_focus` / `hovered_selected` if selected and
   hovered; `hovered` if hovered and not selected; then `custom_bg` rect if alpha > 0.001 (drawn on top) (`:1538-1567`).
   RTL mirrors X.
7. Icon (`:1569-1620`): offset by half separation; TOP centres horizontally, LEFT centres vertically; with a
   fixed icon size the texture is aspect-fitted and centred inside it (`_adjust_to_max_size`, `:1220-1234`);
   modulate = `icon_modulate`, alpha halved when disabled; transposed draws with swapped size.
8. Tag icon at the item's top-left (+half separations), size `fixed_tag_icon_size` or texture size (`:1622-1638`).
9. Text (`:1640-1725`): colour priority `custom_fg` (if not `Color()`), hovered+selected, selected, hovered,
   normal; alpha halved when disabled. TOP: centred, width = rect width minus 2 * text x offset (clamped to
   visible width when wrapping). LEFT: vertically centred, left aligned (right aligned in RTL). Outline drawn
   first when `outline_size > 0` and outline colour alpha > 0.
10. Cursor stylebox around `current` only in MULTI/TOGGLE mode, drawn last so it is not overdrawn (`:1727-1740`).
11. Scroll hints (`scroll_hint` texture, `scroll_hint_color`, optionally tiled): top hint if v value > 1,
    bottom hint (flipped via negative height) if not at the end (`:1742-1755`).
12. Focus stylebox over the whole control with clip ignore when `has_focus(true)` (`:1757-1762`).

#### 10.1.8 Focus and other rules

- `focus_mode = FOCUS_ALL` (`scene/gui/item_list.cpp:2526`); no internal focus targets; arrows are consumed
  only when a move happens or is blocked (`accept_event` at row edges, `:964-966`), so `ui_up` at the first
  row with `current < current_columns` is NOT accepted and focus navigation can proceed (`:959`).
- `ensure_current_is_visible()` only sets a flag and redraws; the scroll happens in the next draw
  (`:1185-1188`). `center_on_current(v=true, h=true)` scrolls immediately using cached rects; error if both
  false; no-op when `current` is invalid (`:1190-1218`).
- `NOTIFICATION_THEME_CHANGED` / `LAYOUT_DIRECTION_CHANGED` reshape every item (`:1382-1390`);
  `TRANSLATION_CHANGED` re-translates then reshapes (`:1391-1399`).

#### 10.1.9 Oracles

No Godot unit test covers ItemList (`grep -rl ItemList tests/` finds nothing). Tests must be derived from the
source rules above; suggested cases: signal order for each row of the mouse table, deferred multi-select on
release, type-ahead cycling with one repeated letter, `max_columns = 0` column fitting, `auto_height` value
= rows * (text_h + v_sep) + panel min height.

### 10.A Coverage reference blocks

**Coverage reference — Godot `Tree`** (declared `scene/gui/tree.h:464` (`: Control`); binds `scene/gui/tree.cpp:7213`; reference `doc/classes/Tree.xml`). A control used to show a set of internal s in a hierarchical structure.

| Configurable aspect (Godot property) | Type | Default | Bound at `tree.cpp` |
|---|---|---|---|
| `allow_reselect` | bool | `false` | 7315 |
| `allow_rmb_select` | bool | `false` | 7316 |
| `allow_search` | bool | `true` | 7317 |
| `auto_tooltip` | bool | `true` | 7324 |
| `column_titles_visible` | bool | `false` | 7314 |
| `columns` | int | `1` | 7313 |
| `drop_mode_flags` | int | `0` | 7322 |
| `enable_drag_unfolding` | bool | `true` | 7320 |
| `enable_recursive_folding` | bool | `true` | 7319 |
| `hide_folding` | bool | `false` | 7318 |
| `hide_root` | bool | `false` | 7321 |
| `scroll_hint_mode` | Tree.ScrollHintMode | `0` | 7328 |
| `scroll_horizontal_enabled` | bool | `true` | 7326 |
| `scroll_vertical_enabled` | bool | `true` | 7327 |
| `select_mode` | Tree.SelectMode | `0` | 7323 |
| `tile_scroll_hint` | bool | `false` | 7329 |

Overridden inherited defaults: `clip_contents` = `true`, `focus_mode` = `2`.

Events (Godot signals; see the prose for firing rules): `button_clicked(item: TreeItem, column: int, id: int, mouse_button_index: int)` (tree.cpp:7341); `cell_selected()` (tree.cpp:7332); `check_propagated_to_item(item: TreeItem, column: int)` (tree.cpp:7340); `column_title_clicked(column: int, mouse_button_index: int)` (tree.cpp:7344); `custom_item_clicked(mouse_button_index: int)` (tree.cpp:7337); `custom_popup_edited(arrow_clicked: bool)` (tree.cpp:7342); `empty_clicked(click_position: Vector2, mouse_button_index: int)` (tree.cpp:7335); `item_activated()` (tree.cpp:7343); `item_collapsed(item: TreeItem)` (tree.cpp:7339); `item_edited()` (tree.cpp:7336); `item_icon_double_clicked()` (tree.cpp:7338); `item_mouse_selected(mouse_position: Vector2, mouse_button_index: int)` (tree.cpp:7334); `item_selected()` (tree.cpp:7331); `multi_selected(item: TreeItem, column: int, selected: bool)` (tree.cpp:7333); `nothing_selected()` (tree.cpp:7345).

Enumerated options:
- `SelectMode`: `SELECT_SINGLE`=0, `SELECT_ROW`=1, `SELECT_MULTI`=2
- `DropModeFlags`: `DROP_MODE_DISABLED`=0, `DROP_MODE_ON_ITEM`=1, `DROP_MODE_INBETWEEN`=2
- `ScrollHintMode`: `SCROLL_HINT_MODE_DISABLED`=0, `SCROLL_HINT_MODE_BOTH`=1, `SCROLL_HINT_MODE_TOP`=2, `SCROLL_HINT_MODE_BOTTOM`=3

| Styleable part (theme item) | Kind | Default (`default_theme.cpp` line: value) | Bound at `tree.cpp` |
|---|---|---|---|
| `children_hl_line_color` | color | 931: `Color(0.27, 0.27, 0.27)` = `Color(0.27, 0.27, 0.27, 1)` | 7430 |
| `custom_button_font_highlight` | color | 932: `control_font_hover_color` = `Color(0.95, 0.95, 0.95, 1)` | 7396 |
| `drop_on_item_color` | color | 927: `Color(1, 1, 1)` = `Color(1, 1, 1, 1)` | 7404 |
| `drop_position_color` | color | 928: `Color(1, 1, 1)` = `Color(1, 1, 1, 1)` | 7405 |
| `font_color` | color | 919: `control_font_low_color` = `Color(0.7, 0.7, 0.7, 1)` | 7398 |
| `font_disabled_color` | color | 924: `control_font_disabled_color` = `Color(0.875, 0.875, 0.875, 0.5)` | 7403 |
| `font_hovered_color` | color | 920: `control_font_hover_color` = `Color(0.95, 0.95, 0.95, 1)` | 7399 |
| `font_hovered_dimmed_color` | color | 921: `control_font_color` = `Color(0.875, 0.875, 0.875, 1)` | 7400 |
| `font_hovered_selected_color` | color | 922: `control_font_pressed_color` = `Color(1, 1, 1, 1)` | 7401 |
| `font_outline_color` | color | 925: `Color(0, 0, 0)` = `Color(0, 0, 0, 1)` | 7418 |
| `font_selected_color` | color | 923: `control_font_pressed_color` = `Color(1, 1, 1, 1)` | 7402 |
| `guide_color` | color | 926: `Color(0.7, 0.7, 0.7, 0.25)` = `Color(0.7, 0.7, 0.7, 0.25)` | 7422 |
| `parent_hl_line_color` | color | 930: `Color(0.27, 0.27, 0.27)` = `Color(0.27, 0.27, 0.27, 1)` | 7429 |
| `relationship_line_color` | color | 929: `Color(0.27, 0.27, 0.27)` = `Color(0.27, 0.27, 0.27, 1)` | 7428 |
| `scroll_hint_color` | color | 933: `Color(0, 0, 0)` = `Color(0, 0, 0, 1)` | 7391 |
| `title_button_color` | color | 918: `control_font_color` = `Color(0.875, 0.875, 0.875, 1)` | 7447 |
| `button_margin` | constant | 944: `Math::round(4 * scale)` = `4` | 7415 |
| `check_h_separation` | constant | 942: `Math::round(4 * scale)` = `4` | 7413 |
| `children_hl_line_width` | constant | 948: `1` = `1` | 7426 |
| `dragging_unfold_wait_msec` | constant | 951: `500` = `500` | 7432 |
| `draw_guides` | constant | 950: `1` = `1` | 7421 |
| `draw_relationship_lines` | constant | 945: `0` = `0` | 7423 |
| `h_separation` | constant | 935: `Math::round(4 * scale)` = `4` | 7406 |
| `icon_h_separation` | constant | 943: `Math::round(4 * scale)` = `4` | 7414 |
| `icon_max_width` | constant | 955: `0` = `0` | 7416 |
| `inner_item_margin_bottom` | constant | 938: `0` = `0` | 7408 |
| `inner_item_margin_left` | constant | 939: `0` = `0` | 7409 |
| `inner_item_margin_right` | constant | 940: `0` = `0` | 7410 |
| `inner_item_margin_top` | constant | 941: `0` = `0` | 7411 |
| `item_margin` | constant | 937: `Math::round(16 * scale)` = `16` | 7412 |
| `outline_size` | constant | 954: `0` = `0` | 7419 |
| `parent_hl_line_margin` | constant | 949: `0` = `0` | 7427 |
| `parent_hl_line_width` | constant | 947: `1` = `1` | 7425 |
| `relationship_line_width` | constant | 946: `1` = `1` | 7424 |
| `scroll_border` | constant | 952: `Math::round(4 * scale)` = `4` | 7434 |
| `scroll_speed` | constant | 953: `12` = `12` | 7435 |
| `scrollbar_h_separation` | constant | 960: `Math::round(4 * scale)` = `4` | 7441 |
| `scrollbar_margin_bottom` | constant | 959: `-1` = `-1` | 7439 |
| `scrollbar_margin_left` | constant | 956: `-1` = `-1` | 7440 |
| `scrollbar_margin_right` | constant | 958: `-1` = `-1` | 7438 |
| `scrollbar_margin_top` | constant | 957: `-1` = `-1` | 7437 |
| `scrollbar_v_separation` | constant | 961: `Math::round(4 * scale)` = `4` | 7442 |
| `v_separation` | constant | 936: `Math::round(4 * scale)` = `4` | 7407 |
| `font` | font | 914: `Ref<Font>()` | 7363 |
| `title_button_font` | font | 913: `Ref<Font>()` | 7365 |
| `font_size` | font_size | 915: `-1` | 7364 |
| `title_button_font_size` | font_size | 916: `-1` | 7366 |
| `arrow` | icon | 908: `icons["arrow_down"]` | 7385 |
| `arrow_collapsed` | icon | 909: `icons["arrow_right"]` | 7386 |
| `arrow_collapsed_mirrored` | icon | 910: `icons["arrow_left"]` | 7387 |
| `checked` | icon | 900: `icons["checked"]` | 7379 |
| `checked_disabled` | icon | 901: `icons["checked_disabled"]` | 7381 |
| `indeterminate` | icon | 904: `icons["indeterminate"]` | 7383 |
| `indeterminate_disabled` | icon | 905: `icons["indeterminate_disabled"]` | 7384 |
| `scroll_hint` | icon | 911: `icons["scroll_hint_vertical"]` | 7390 |
| `select_arrow` | icon | 907: `icons["option_button_arrow"]` | 7388 |
| `unchecked` | icon | 902: `icons["unchecked"]` | 7380 |
| `unchecked_disabled` | icon | 903: `icons["unchecked_disabled"]` | 7382 |
| `updown` | icon | 906: `icons["updown"]` | 7389 |
| `button_hover` | stylebox | 892: `button_hover` | 7376 |
| `button_pressed` | stylebox | 891: `button_pressed` | 7377 |
| `cursor` | stylebox | 888: `focus` | 7374 |
| `cursor_unfocused` | stylebox | 889: `focus` | 7375 |
| `custom_button` | stylebox | 896: `button_normal` | 7393 |
| `custom_button_hover` | stylebox | 898: `button_hover` | 7394 |
| `custom_button_pressed` | stylebox | 897: `button_pressed` | 7395 |
| `focus` | stylebox | 881: `focus` | 7361 |
| `hovered` | stylebox | 882: `make_flat_stylebox(Color(1, 1, 1, 0.07))` | 7368 |
| `hovered_dimmed` | stylebox | 883: `make_flat_stylebox(Color(1, 1, 1, 0.03))` | 7369 |
| `hovered_selected` | stylebox | 884: `make_flat_stylebox(style_hover_selected_color)` | 7370 |
| `hovered_selected_focus` | stylebox | 885: `make_flat_stylebox(style_hover_selected_color)` | 7371 |
| `panel` | stylebox | 880: `make_flat_stylebox(style_normal_color, 4, 4, 4, 5)` | 7360 |
| `selected` | stylebox | 886: `make_flat_stylebox(style_selected_color)` | 7372 |
| `selected_focus` | stylebox | 887: `make_flat_stylebox(style_selected_color)` | 7373 |
| `title_button_hover` | stylebox | 895: `make_flat_stylebox(style_normal_color, 4, 4, 4, 4)` | 7446 |
| `title_button_normal` | stylebox | 893: `make_flat_stylebox(style_pressed_color, 4, 4, 4, 4)` | 7444 |
| `title_button_pressed` | stylebox | 894: `make_flat_stylebox(style_hover_color, 4, 4, 4, 4)` | 7445 |

Operations (Godot methods, 40): `clear()`, `create_item(parent, index)`, `deselect_all()`, `edit_selected(force_edit)`, `ensure_cursor_is_visible()`, `get_button_id_at_position(position) const`, `get_column_at_position(position) const`, `get_column_expand_ratio(column) const`, `get_column_title(column) const`, `get_column_title_alignment(column) const`, `get_column_title_direction(column) const`, `get_column_title_language(column) const`, `get_column_title_tooltip_text(column) const`, `get_column_width(column) const`, `get_custom_drawing_canvas_item() const`, `get_custom_popup_rect() const`, `get_drop_section_at_position(position) const`, `get_edited() const`, `get_edited_column() const`, `get_item_area_rect(item, column, button_index) const`, `get_item_at_position(position) const`, `get_next_selected(from)`, `get_pressed_button() const`, `get_root() const`, `get_scroll() const`, `get_selected() const`, `get_selected_column() const`, `is_column_clipping_content(column) const`, `is_column_expanding(column) const`, `scroll_to_item(item, center_on_item)`, `set_column_clip_content(column, enable)`, `set_column_custom_minimum_width(column, min_width)`, `set_column_expand(column, expand)`, `set_column_expand_ratio(column, ratio)`, `set_column_title(column, title)`, `set_column_title_alignment(column, title_alignment)`, `set_column_title_direction(column, direction)`, `set_column_title_language(column, language)`, `set_column_title_tooltip_text(column, tooltip_text)`, `set_selected(item, column)`.

**Coverage reference — Godot `TreeItem`** (declared `scene/gui/tree.h:48` (`: Object`); binds `scene/gui/tree.cpp:1832`; reference `doc/classes/TreeItem.xml`). An internal control for a single item inside .

| Configurable aspect (Godot property) | Type | Default | Bound at `tree.cpp` |
|---|---|---|---|
| `collapsed` | bool | — | 2016 |
| `custom_minimum_height` | int | — | 2019 |
| `disable_folding` | bool | — | 2018 |
| `visible` | bool | — | 2017 |

Enumerated options:
- `TreeCellMode`: `CELL_MODE_STRING`=0, `CELL_MODE_CHECK`=1, `CELL_MODE_RANGE`=2, `CELL_MODE_ICON`=3, `CELL_MODE_CUSTOM`=4

Operations (Godot methods, 117): `add_button(column, button, id, disabled, tooltip_text, description)`, `add_child(child)`, `call_recursive(method) vararg`, `clear_buttons()`, `clear_custom_bg_color(column)`, `clear_custom_color(column)`, `create_child(index)`, `deselect(column)`, `erase_button(column, button_index)`, `get_auto_translate_mode(column) const`, `get_autowrap_mode(column) const`, `get_autowrap_trim_flags(column) const`, `get_button(column, button_index) const`, `get_button_by_id(column, id) const`, `get_button_color(column, id) const`, `get_button_count(column) const`, `get_button_id(column, button_index) const`, `get_button_tooltip_text(column, button_index) const`, `get_cell_mode(column) const`, `get_child(index)`, `get_child_count()`, `get_children()`, `get_custom_bg_color(column) const`, `get_custom_color(column) const`, `get_custom_draw_callback(column) const`, `get_custom_font(column) const`, `get_custom_font_size(column) const`, `get_custom_stylebox(column) const`, `get_description(column) const`, `get_expand_right(column) const`, `get_first_child() const`, `get_icon(column) const`, `get_icon_max_width(column) const`, `get_icon_modulate(column) const`, `get_icon_overlay(column) const`, `get_icon_region(column) const`, `get_index()`, `get_language(column) const`, `get_metadata(column) const`, `get_next() const`, `get_next_in_tree(wrap)`, `get_next_visible(wrap)`, `get_parent() const`, `get_prev()`, `get_prev_in_tree(wrap)`, `get_prev_visible(wrap)`, `get_range(column) const`, `get_range_config(column)`, `get_structured_text_bidi_override(column) const`, `get_structured_text_bidi_override_options(column) const`, `get_suffix(column) const`, `get_text(column) const`, `get_text_alignment(column) const`, `get_text_direction(column) const`, `get_text_overrun_behavior(column) const`, `get_tooltip_text(column) const`, `get_tree() const`, `is_accepting_children() const`, `is_any_collapsed(only_visible)`, `is_button_disabled(column, button_index) const`, `is_checked(column) const`, `is_custom_set_as_button(column) const`, `is_edit_multiline(column) const`, `is_editable(column)`, `is_indeterminate(column) const`, `is_selectable(column) const`, `is_selected(column)`, `is_visible_in_tree() const`, `move_after(item)`, `move_before(item)`, `propagate_check(column, emit_signal)`, `remove_child(child)`, `select(column, set_as_cursor)`, `set_accept_children(allowed)`, `set_auto_translate_mode(column, mode)`, `set_autowrap_mode(column, autowrap_mode)`, `set_autowrap_trim_flags(column, flags)`, `set_button(column, button_index, button)`, `set_button_color(column, button_index, color)`, `set_button_description(column, button_index, description)`, `set_button_disabled(column, button_index, disabled)`, `set_button_tooltip_text(column, button_index, tooltip)`, `set_cell_mode(column, mode)`, `set_checked(column, checked)`, `set_collapsed_recursive(enable)`, `set_custom_as_button(column, enable)`, `set_custom_bg_color(column, color, just_outline)`, `set_custom_color(column, color)`, `set_custom_draw(column, object, callback)`, `set_custom_draw_callback(column, callback)`, `set_custom_font(column, font)`, `set_custom_font_size(column, font_size)`, `set_custom_stylebox(column, stylebox)`, `set_description(column, description)`, `set_edit_multiline(column, multiline)`, `set_editable(column, enabled)`, `set_expand_right(column, enable)`, `set_icon(column, texture)`, `set_icon_max_width(column, width)`, `set_icon_modulate(column, modulate)`, `set_icon_overlay(column, texture)`, `set_icon_region(column, region)`, `set_indeterminate(column, indeterminate)`, `set_language(column, language)`, `set_metadata(column, meta)`, `set_range(column, value)`, `set_range_config(column, min, max, step, expr)`, `set_selectable(column, selectable)`, `set_structured_text_bidi_override(column, parser)`, `set_structured_text_bidi_override_options(column, args)`, `set_suffix(column, text)`, `set_text(column, text)`, `set_text_alignment(column, text_alignment)`, `set_text_direction(column, direction)`, `set_text_overrun_behavior(column, overrun_behavior)`, `set_tooltip_text(column, tooltip)`, `uncollapse_tree()`.

**Coverage reference — Godot `TabBar`** (declared `scene/gui/tab_bar.h:39` (`: Control`); binds `scene/gui/tab_bar.cpp:2158`; reference `doc/classes/TabBar.xml`). A control that provides a horizontal bar with tabs.

| Configurable aspect (Godot property) | Type | Default | Bound at `tab_bar.cpp` |
|---|---|---|---|
| `clip_tabs` | bool | `true` | 2231 |
| `close_with_middle_mouse` | bool | `true` | 2232 |
| `current_tab` | int | `-1` | 2229 |
| `deselect_enabled` | bool | `false` | 2241 |
| `drag_to_rearrange_enabled` | bool | `false` | 2236 |
| `max_tab_width` | int | `0` | 2234 |
| `scroll_to_selected` | bool | `true` | 2239 |
| `scrolling_enabled` | bool | `true` | 2235 |
| `select_with_rmb` | bool | `false` | 2240 |
| `switch_on_drag_hover` | bool | `true` | 2237 |
| `tab_alignment` | TabBar.AlignmentMode | `0` | 2230 |
| `tab_close_display_policy` | TabBar.CloseButtonDisplayPolicy | `0` | 2233 |
| `tab_count` | int | `0` | — |
| `tab_{index}/disabled` | bool | `false` | — |
| `tab_{index}/icon` | Texture2D | — | — |
| `tab_{index}/title` | String | `""` | — |
| `tab_{index}/tooltip` | String | `""` | — |
| `tabs_rearrange_group` | int | `-1` | 2238 |

Overridden inherited defaults: `focus_mode` = `2`.

Events (Godot signals; see the prose for firing rules): `active_tab_rearranged(idx_to: int)` (tab_bar.cpp:2227); `tab_button_pressed(tab: int)` (tab_bar.cpp:2225); `tab_changed(tab: int)` (tab_bar.cpp:2221); `tab_clicked(tab: int)` (tab_bar.cpp:2222); `tab_close_pressed(tab: int)` (tab_bar.cpp:2224); `tab_hovered(tab: int)` (tab_bar.cpp:2226); `tab_rmb_clicked(tab: int)` (tab_bar.cpp:2223); `tab_selected(tab: int)` (tab_bar.cpp:2220).

Enumerated options:
- `AlignmentMode`: `ALIGNMENT_LEFT`=0, `ALIGNMENT_CENTER`=1, `ALIGNMENT_RIGHT`=2, `ALIGNMENT_MAX`=3
- `CloseButtonDisplayPolicy`: `CLOSE_BUTTON_SHOW_NEVER`=0, `CLOSE_BUTTON_SHOW_ACTIVE_ONLY`=1, `CLOSE_BUTTON_SHOW_ALWAYS`=2, `CLOSE_BUTTON_MAX`=3

| Styleable part (theme item) | Kind | Default (`default_theme.cpp` line: value) | Bound at `tab_bar.cpp` |
|---|---|---|---|
| `drop_mark_color` | color | 1070: `Color(1, 1, 1)` = `Color(1, 1, 1, 1)` | 2271 |
| `font_disabled_color` | color | 1068: `control_font_disabled_color` = `Color(0.875, 0.875, 0.875, 0.5)` | 2276 |
| `font_hovered_color` | color | 1066: `control_font_hover_color` = `Color(0.95, 0.95, 0.95, 1)` | 2274 |
| `font_outline_color` | color | 1069: `Color(0, 0, 0)` = `Color(0, 0, 0, 1)` | 2277 |
| `font_selected_color` | color | 1065: `control_font_hover_color` = `Color(0.95, 0.95, 0.95, 1)` | 2273 |
| `font_unselected_color` | color | 1067: `control_font_low_color` = `Color(0.7, 0.7, 0.7, 1)` | 2275 |
| `icon_disabled_color` | color | 1075: `Color(1, 1, 1, 1)` = `Color(1, 1, 1, 1)` | 2282 |
| `icon_hovered_color` | color | 1073: `Color(1, 1, 1, 1)` = `Color(1, 1, 1, 1)` | 2280 |
| `icon_selected_color` | color | 1072: `Color(1, 1, 1, 1)` = `Color(1, 1, 1, 1)` | 2279 |
| `icon_unselected_color` | color | 1074: `Color(1, 1, 1, 1)` = `Color(1, 1, 1, 1)` | 2281 |
| `h_separation` | constant | 1077: `Math::round(4 * scale)` = `4` | 2255 |
| `hover_switch_wait_msec` | constant | 1080: `500` = `500` | 2258 |
| `icon_max_width` | constant | 1078: `0` = `0` | 2257 |
| `outline_size` | constant | 1079: `0` = `0` | 2286 |
| `tab_separation` | constant | not set in default theme; built-in fallback `0` | 2256 |
| `font` | font | 1062: `Ref<Font>()` | 2284 |
| `font_size` | font_size | 1063: `-1` | 2285 |
| `close` | icon | 1060: `icons["close"]` | 2288 |
| `decrement` | icon | 1057: `icons["scroll_button_left"]` | 2268 |
| `decrement_highlight` | icon | 1058: `icons["scroll_button_left_hl"]` | 2269 |
| `drop_mark` | icon | 1059: `icons["tabs_drop_mark"]` | 2270 |
| `increment` | icon | 1055: `icons["scroll_button_right"]` | 2266 |
| `increment_highlight` | icon | 1056: `icons["scroll_button_right_hl"]` | 2267 |
| `button_highlight` | stylebox | 1053: `button_normal` | 2290 |
| `button_pressed` | stylebox | 1052: `button_pressed` | 2289 |
| `tab_disabled` | stylebox | 1050: `style_tab_disabled` | 2263 |
| `tab_focus` | stylebox | 1051: `style_tab_focus` | 2264 |
| `tab_hovered` | stylebox | 1048: `style_tab_hovered` | 2261 |
| `tab_selected` | stylebox | 1047: `style_tab_selected` | 2262 |
| `tab_unselected` | stylebox | 1049: `style_tab_unselected` | 2260 |

Operations (Godot methods, 32): `add_tab(title, icon)`, `clear_tabs()`, `ensure_tab_visible(idx)`, `get_offset_buttons_visible() const`, `get_previous_tab() const`, `get_tab_button_icon(tab_idx) const`, `get_tab_icon(tab_idx) const`, `get_tab_icon_max_width(tab_idx) const`, `get_tab_idx_at_point(point) const`, `get_tab_language(tab_idx) const`, `get_tab_metadata(tab_idx) const`, `get_tab_offset() const`, `get_tab_rect(tab_idx) const`, `get_tab_text_direction(tab_idx) const`, `get_tab_title(tab_idx) const`, `get_tab_tooltip(tab_idx) const`, `is_tab_disabled(tab_idx) const`, `is_tab_hidden(tab_idx) const`, `move_tab(from, to)`, `remove_tab(tab_idx)`, `select_next_available()`, `select_previous_available()`, `set_tab_button_icon(tab_idx, icon)`, `set_tab_disabled(tab_idx, disabled)`, `set_tab_hidden(tab_idx, hidden)`, `set_tab_icon(tab_idx, icon)`, `set_tab_icon_max_width(tab_idx, width)`, `set_tab_language(tab_idx, language)`, `set_tab_metadata(tab_idx, metadata)`, `set_tab_text_direction(tab_idx, direction)`, `set_tab_title(tab_idx, title)`, `set_tab_tooltip(tab_idx, tooltip)`.

**Coverage reference — Godot `TabContainer`** (declared `scene/gui/tab_container.h:41` (`: Container`); binds `scene/gui/tab_container.cpp:1186`; reference `doc/classes/TabContainer.xml`). A container that creates a tab for each child control, displaying only the active tab's control.

| Configurable aspect (Godot property) | Type | Default | Bound at `tab_container.cpp` |
|---|---|---|---|
| `all_tabs_in_front` | bool | — | 1257 |
| `clip_tabs` | bool | `true` | 1254 |
| `current_tab` | int | `-1` | 1252 |
| `deselect_enabled` | bool | `false` | 1264 |
| `drag_to_rearrange_enabled` | bool | `false` | 1260 |
| `switch_on_drag_hover` | bool | `true` | 1259 |
| `tab_alignment` | TabBar.AlignmentMode | `0` | 1251 |
| `tab_focus_mode` | Control.FocusMode | `2` | 1263 |
| `tab_{index}/disabled` | bool | `false` | — |
| `tab_{index}/hidden` | bool | `false` | — |
| `tab_{index}/icon` | Texture2D | — | — |
| `tab_{index}/title` | String | `""` | — |
| `tabs_position` | TabContainer.TabPosition | `0` | 1253 |
| `tabs_rearrange_group` | int | `-1` | 1261 |
| `tabs_visible` | bool | `true` | 1255 |
| `use_hidden_tabs_for_min_size` | bool | `false` | 1262 |

Events (Godot signals; see the prose for firing rules): `active_tab_rearranged(idx_to: int)` (tab_container.cpp:1243); `pre_popup_pressed()` (tab_container.cpp:1249); `tab_button_pressed(tab: int)` (tab_container.cpp:1248); `tab_changed(tab: int)` (tab_container.cpp:1244); `tab_clicked(tab: int)` (tab_container.cpp:1245); `tab_hovered(tab: int)` (tab_container.cpp:1246); `tab_selected(tab: int)` (tab_container.cpp:1247).

Enumerated options:
- `TabPosition`: `POSITION_TOP`=0, `POSITION_BOTTOM`=1, `POSITION_MAX`=2

| Styleable part (theme item) | Kind | Default (`default_theme.cpp` line: value) | Bound at `tab_container.cpp` |
|---|---|---|---|
| `drop_mark_color` | color | 1033: `Color(1, 1, 1)` = `Color(1, 1, 1, 1)` | 1297 |
| `font_disabled_color` | color | 1031: `control_font_disabled_color` = `Color(0.875, 0.875, 0.875, 0.5)` | 1302 |
| `font_hovered_color` | color | 1029: `control_font_hover_color` = `Color(0.95, 0.95, 0.95, 1)` | 1300 |
| `font_outline_color` | color | 1032: `Color(0, 0, 0)` = `Color(0, 0, 0, 1)` | 1303 |
| `font_selected_color` | color | 1028: `control_font_hover_color` = `Color(0.95, 0.95, 0.95, 1)` | 1299 |
| `font_unselected_color` | color | 1030: `control_font_low_color` = `Color(0.7, 0.7, 0.7, 1)` | 1301 |
| `icon_disabled_color` | color | 1038: `Color(1, 1, 1, 1)` = `Color(1, 1, 1, 1)` | 1308 |
| `icon_hovered_color` | color | 1036: `Color(1, 1, 1, 1)` = `Color(1, 1, 1, 1)` | 1306 |
| `icon_selected_color` | color | 1035: `Color(1, 1, 1, 1)` = `Color(1, 1, 1, 1)` | 1305 |
| `icon_unselected_color` | color | 1037: `Color(1, 1, 1, 1)` = `Color(1, 1, 1, 1)` | 1307 |
| `icon_max_width` | constant | 1042: `0` = `0` | 1284 |
| `icon_separation` | constant | 1041: `Math::round(4 * scale)` = `4` | 1283 |
| `outline_size` | constant | 1043: `0` = `0` | 1312 |
| `side_margin` | constant | 1040: `Math::round(8 * scale)` = `8` | 1273 |
| `tab_separation` | constant | not set in default theme; built-in fallback `0` | 1274 |
| `font` | font | 1025: `Ref<Font>()` | 1310 |
| `font_size` | font_size | 1026: `-1` | 1311 |
| `decrement` | icon | 1019: `icons["scroll_button_left"]` | 1294 |
| `decrement_highlight` | icon | 1020: `icons["scroll_button_left_hl"]` | 1295 |
| `drop_mark` | icon | 1021: `icons["tabs_drop_mark"]` | 1296 |
| `increment` | icon | 1017: `icons["scroll_button_right"]` | 1292 |
| `increment_highlight` | icon | 1018: `icons["scroll_button_right_hl"]` | 1293 |
| `menu` | icon | 1022: `icons["tabs_menu"]` | 1279 |
| `menu_highlight` | icon | 1023: `icons["tabs_menu_hl"]` | 1280 |
| `panel` | stylebox | 1014: `make_flat_stylebox(style_normal_color, 0, 0, 0, 0)` | 1276 |
| `tab_disabled` | stylebox | 1012: `style_tab_disabled` | 1289 |
| `tab_focus` | stylebox | 1013: `style_tab_focus` | 1290 |
| `tab_hovered` | stylebox | 1010: `style_tab_hovered` | 1287 |
| `tab_selected` | stylebox | 1009: `style_tab_selected` | 1288 |
| `tab_unselected` | stylebox | 1011: `style_tab_unselected` | 1286 |
| `tabbar_background` | stylebox | 1015: `make_empty_stylebox(0, 0, 0, 0)` | 1277 |

Operations (Godot methods, 27): `get_current_tab_control() const`, `get_popup() const`, `get_previous_tab() const`, `get_tab_bar() const`, `get_tab_button_icon(tab_idx) const`, `get_tab_control(tab_idx) const`, `get_tab_count() const`, `get_tab_icon(tab_idx) const`, `get_tab_icon_max_width(tab_idx) const`, `get_tab_idx_at_point(point) const`, `get_tab_idx_from_control(control) const`, `get_tab_metadata(tab_idx) const`, `get_tab_title(tab_idx) const`, `get_tab_tooltip(tab_idx) const`, `is_tab_disabled(tab_idx) const`, `is_tab_hidden(tab_idx) const`, `select_next_available()`, `select_previous_available()`, `set_popup(popup)`, `set_tab_button_icon(tab_idx, icon)`, `set_tab_disabled(tab_idx, disabled)`, `set_tab_hidden(tab_idx, hidden)`, `set_tab_icon(tab_idx, icon)`, `set_tab_icon_max_width(tab_idx, width)`, `set_tab_metadata(tab_idx, metadata)`, `set_tab_title(tab_idx, title)`, `set_tab_tooltip(tab_idx, tooltip)`.

## 11. ColorPicker and the GraphEdit family

Paths are relative to the Godot root. `cp.cpp` below always means `scene/gui/color_picker.cpp`, `cps.cpp` means
`scene/gui/color_picker_shape.cpp`, `cm.cpp`/`cm.h` mean `scene/gui/color_mode.cpp`/`.h` (abbreviations are used
only inside tables; prose uses full paths).

### 11.1 ColorPicker

Role: `ColorPicker : VBoxContainer` (`scene/gui/color_picker.h:82`), a composite widget built from ordinary
Controls (sliders, spin boxes, line edit, buttons, popups) plus pluggable "shape" controllers and "mode" controllers.
Almost all of its behaviour is wiring between child Controls; a self-rendered implementation needs working
HSlider/SpinBox/LineEdit/MenuButton/PopupMenu/GridContainer/ButtonGroup first.

**Coverage reference — Godot `ColorPicker`** (declared `scene/gui/color_picker.h:82` (`: VBoxContainer`); binds `scene/gui/color_picker.cpp:1983`; reference `doc/classes/ColorPicker.xml`). A widget that provides an interface for selecting or modifying a color.

| Configurable aspect (Godot property) | Type | Default | Bound at `color_picker.cpp` |
|---|---|---|---|
| `can_add_swatches` | bool | `true` | 2021 |
| `color` | Color | `Color(1, 1, 1, 1)` | 2015 |
| `color_mode` | ColorPicker.ColorModeType | `0` | 2018 |
| `color_modes_visible` | bool | `true` | 2024 |
| `deferred_mode` | bool | `false` | 2019 |
| `edit_alpha` | bool | `true` | 2016 |
| `edit_intensity` | bool | `true` | 2017 |
| `hex_visible` | bool | `true` | 2026 |
| `picker_shape` | ColorPicker.PickerShapeType | `0` | 2020 |
| `presets_visible` | bool | `true` | 2027 |
| `sampler_visible` | bool | `true` | 2023 |
| `sliders_visible` | bool | `true` | 2025 |

Events (Godot signals; see the prose for firing rules): `color_changed(color: Color)` (color_picker.cpp:2029); `preset_added(color: Color)` (color_picker.cpp:2030); `preset_removed(color: Color)` (color_picker.cpp:2031).

Enumerated options:
- `ColorModeType`: `MODE_RGB`=0, `MODE_HSV`=1, `MODE_RAW`=2, `MODE_LINEAR`=2, `MODE_OKHSL`=3
- `PickerShapeType`: `SHAPE_HSV_RECTANGLE`=0, `SHAPE_HSV_WHEEL`=1, `SHAPE_VHS_CIRCLE`=2, `SHAPE_OKHSL_CIRCLE`=3, `SHAPE_NONE`=4, `SHAPE_OK_HS_RECTANGLE`=5, `SHAPE_OK_HL_RECTANGLE`=6

| Styleable part (theme item) | Kind | Default (`default_theme.cpp` line: value) | Bound at `color_picker.cpp` |
|---|---|---|---|
| `focused_not_editing_cursor_color` | color | 1107: `Color(1, 1, 1, 0.275f)` = `Color(1, 1, 1, 0.275)` | 2060 |
| `center_slider_grabbers` | constant | 1102: `1` = `1` | 2056 |
| `h_width` | constant | 1100: `Math::round(30 * scale)` = `30` | 2054 |
| `label_width` | constant | 1101: `Math::round(10 * scale)` = `10` | 2050 |
| `margin` | constant | 1097: `Math::round(4 * scale)` = `4` | 2049 |
| `sv_height` | constant | 1099: `Math::round(256 * scale)` = `256` | 2053 |
| `sv_width` | constant | 1098: `Math::round(256 * scale)` = `256` | 2052 |
| `add_preset` | icon | 1116: `icons["add"]` | 2066 |
| `bar_arrow` | icon | 1120: `icons["color_picker_bar_arrow"]` | 2072 |
| `color_copy` | icon | 1124: `icons["action_copy"]` | 2081 |
| `color_hue` | icon | 1150: `hue_texture` | 2078 |
| `color_script` | icon | 1123: `icons["script"]` | 2080 |
| `expanded_arrow` | icon | 1111: `icons["arrow_down"]` | 2064 |
| `folded_arrow` | icon | 1110: `icons["arrow_right"]` | 2065 |
| `menu_option` | icon | 1109: `icons["tabs_menu_hl"]` | 2062 |
| `overbright_indicator` | icon | 1119: `icons["color_picker_overbright"]` | 2075 |
| `picker_cursor` | icon | 1121: `icons["color_picker_cursor"]` | 2076 |
| `picker_cursor_bg` | icon | 1122: `icons["color_picker_cursor_bg"]` | 2077 |
| `sample_bg` | icon | 1117: `icons["mini_checkerboard"]` | 2073 |
| `sample_revert` | icon | 1118: `icons["reload"]` | 2074 |
| `screen_picker` | icon | 1112: `icons["color_picker_pipette"]` | 2063 |
| `shape_circle` | icon | 1113: `icons["picker_shape_circle"]` | 2070 |
| `shape_rect` | icon | 1114: `icons["picker_shape_rectangle"]` | 2068 |
| `shape_rect_wheel` | icon | 1115: `icons["picker_shape_rectangle_wheel"]` | 2069 |
| `picker_focus_circle` | stylebox | 1106: `focus_circle` | 2059 |
| `picker_focus_rectangle` | stylebox | 1105: `focus` | 2058 |
| `sample_focus` | stylebox | 1104: `focus` | 2057 |

Operations (Godot methods, 6): `add_preset(color)`, `add_recent_preset(color)`, `erase_preset(color)`, `erase_recent_preset(color)`, `get_presets() const`, `get_recent_presets() const`.

#### 11.1.1 Internal tree (constructor `scene/gui/color_picker.cpp:2093-2337`)

All children are added with `INTERNAL_MODE_FRONT` under one `MarginContainer` (`scene/gui/color_picker.cpp:2094-2095`).

| Order | Node | Notes |
|---|---|---|
| `internal_margin` (MarginContainer) → `real_vbox` (VBox) | | margins all = theme `margin` (`scene/gui/color_picker.cpp:174-179`) |
| 1 | `shape_container` HBox, alignment center | holds the active shape's controls (`scene/gui/color_picker.cpp:2100-2102`) |
| 2 | `sample_hbc` HBox: `btn_pick` (Button, eyedropper), `sample` (TextureRect, EXPAND_FILL, custom draw), `btn_shape` (MenuButton, variation `FlatMenuButton`, toggle, FOCUS_ALL) | `scene/gui/color_picker.cpp:2104-2125` |
| 3 | `mode_hbc` HBox: 3 toggle Buttons (RGB, HSV, Linear) in a ButtonGroup, EXPAND_FILL, FOCUS_ALL; then `btn_mode` MenuButton (FlatMenuButton) | `scene/gui/color_picker.cpp:2152-2177` |
| 4 | `slider_gc` GridContainer, 3 columns, EXPAND_FILL: for each of 5 rows (3 mode sliders, intensity, alpha): Label, HSlider, SpinBox | `scene/gui/color_picker.cpp:2195-2203`, `create_slider` `:460-508` |
| 5 | `hex_hbc` HBox: `hex_label` Label "Hex", `text_type` Button "#", `c_text` LineEdit (EXPAND_FILL, select-all-on-focus, placeholder "Hex code or named color"), `text_copy` Button | `scene/gui/color_picker.cpp:2214-2254` |
| 6 | `swatches_vbc` VBox: `palette_box` HBox(`btn_preset` flat toggle "Swatches", left-aligned, EXPAND_FILL; `menu_btn` MenuButton options), `palette_name` Label (hidden), `preset_container` GridContainer (9 columns, hidden, child 0 = `btn_add_preset`), `btn_recent_preset` flat toggle "Recent Colors", `recent_preset_hbc` HBox (hidden) | `scene/gui/color_picker.cpp:2259-2325`; `PRESET_COLUMN_COUNT = 9` `scene/gui/color_picker.h:269` |
| 7 | `perm_hb` (macOS screen-recording permission LinkButton), hidden | `scene/gui/color_picker.cpp:2327-2336` |

Shapes created in this order (index = position in `shapes`): Rectangle, Wheel, VHSCircle, OKHSLCircle, OKHSRectangle,
OKHLRectangle (`scene/gui/color_picker.cpp:2127-2132`). Modes: RGB, HSV, Linear, OKHSL (`scene/gui/color_picker.cpp:2147-2150`).
The shape popup gets one radio item per shape with id = `index_to_shape(i)` (`scene/gui/color_picker.cpp:2134-2143`);
the mode popup gets radio items 0..3, a separator, and a check item "Colorized Sliders" with id `MODE_MAX` (= 4),
which is item index `MODE_MAX + 1` (5) because of the separator (`scene/gui/color_picker.cpp:2179-2190`).

Enum to shape index mapping (`SHAPE_NONE` = 4 is not a real shape): `shape_to_index` returns -1 for NONE, `p-1` for
values > NONE, else `p` (`scene/gui/color_picker.h:132-140`); `index_to_shape` is the inverse (`scene/gui/color_picker.h:142-150`).
So indices 0..5 map to `HSV_RECTANGLE, HSV_WHEEL, VHS_CIRCLE, OKHSL_CIRCLE, OK_HS_RECTANGLE, OK_HL_RECTANGLE`.
Property hint order is "HSV Rectangle,HSV Rectangle Wheel,VHS Circle,OKHSL Circle,OK HS Rectangle:5,OK HL Rectangle,None:4"
(`scene/gui/color_picker.cpp:2020`).

Shape controls are created lazily: `_update_controls` calls `initialize_controls()` only on the active shape the first
time it is active and toggles `visible` of every control of every initialised shape (`scene/gui/color_picker.cpp:318-336`);
`btn_shape` hidden when shape is NONE (`:336`).

Slider construction (`scene/gui/color_picker.cpp:460-508`): Label (SHRINK_CENTER, auto-translate disabled); HSlider
(SHRINK_CENTER, focus mode `FOCUS_ACCESSIBILITY` i.e. not keyboard-focusable, EXPAND_FILL); SpinBox shares the slider's
Range (`slider->share(val)`), select-all-on-focus, its LineEdit right-aligned. Signals: `drag_started` →
`_slider_drag_started`, `value_changed` → `_slider_value_changed`, `drag_ended` → `_slider_drag_ended`, `draw` →
mode's slider gradient (rows 0-2) or alpha gradient (row 4); `gui_input` of slider and spinbox → `_slider_or_spin_input`.
Intensity slider: min -10, max 10, step 0.001, spinbox allow_greater, arrow step 1, arrow round (`scene/gui/color_picker.cpp:2206-2212`).

#### 11.1.2 Color state model

Three representations are kept and must stay consistent:

| Field | Meaning |
|---|---|
| `color` | the public colour (may be overbright, r/g/b > 1) — `get_pick_color()` (`scene/gui/color_picker.cpp:864-866`) |
| `color_normalized` | `color` with intensity divided out (all channels ≤ 1); what sliders/shapes edit |
| `intensity` | exposure in stops: `color = linear_to_srgb(srgb_to_linear(color_normalized) * 2^intensity)`, alpha untouched; identity when 0 (`scene/gui/color_picker.cpp:590-602`) |
| `h,s,v` and `ok_hsl_h,s,l` | cached HSV/OKHSL of `color_normalized`; recomputed unless the `*_cached` flag is set by the last editor, flags cleared afterwards (`scene/gui/color_picker.cpp:567-580`) |

Decomposition `color → (color_normalized, intensity)`: linearise, `multiplier = max(1, max(r,g,b))`, divide, back to
sRGB; `intensity = log2(multiplier)` (`scene/gui/color_picker.cpp:608-617`). So a non-overbright colour always gets
intensity 0. Note `color_normalized.a = linear_color.a` (alpha is not gamma-converted by Godot's `srgb_to_linear`).

The cache flags exist so hue survives when saturation/value hit 0 (HSV of grey is undefined): shapes set
`h/s/v` directly and `apply_color` sets both flags before `_set_pick_color` (`scene/gui/color_picker_shape.cpp:187-197`).
`_copy_hsv_okhsl_to_normalized` builds `color_normalized` from OKHSL if the current shape `is_ok_hsl()` else from HSV,
keeping alpha (`scene/gui/color_picker.cpp:582-588`).

`_set_pick_color(c, update_sliders, calc_intensity)` (`scene/gui/color_picker.cpp:339-356`):
1. if `text_changed` (user typed in any text field since last commit) → `add_recent_preset(old color)`, clear flag;
2. `color = c`; if `calc_intensity` decompose; refresh HSV/OKHSL caches;
3. if not inside tree, stop; else `_update_color(update_sliders)`.

`set_pick_color(c)` = `_set_pick_color(c, true, true)` (`scene/gui/color_picker.cpp:358-360`). It emits **no** signal.

`_update_color(update_sliders)` (`scene/gui/color_picker.cpp:729-765`) sets `updating = true` (suppresses
`_slider_value_changed` and `_html_submitted` re-entry), and if `update_sliders`: for each active mode slider sets
`max`, `step`, `value` from the mode, spinbox arrow step and `allow_greater`; alpha slider max/step/value; intensity
slider value; intensity prefix `"+"` when ≥ 0 else `""`. Then updates the text field, queues redraw of the shape
controls, sample, sliders, alpha slider; `updating = false`.

#### 11.1.3 Colour modes (`scene/gui/color_mode.h`, `scene/gui/color_mode.cpp`)

`ColorMode` base defaults: 3 sliders, spinbox arrow step = slider step, `allow_greater` false, alpha max 255, alpha
value `color.a * 255` (`scene/gui/color_mode.h:41-52`).

| Mode (enum) | Name / labels | Slider max | Step (arrow) | allow_greater | Slider value from `color_normalized` | `get_color()` from slider values `v[0..3]` (v[3] = alpha slider) |
|---|---|---|---|---|---|---|
| `MODE_RGB` 0 | "RGB"; R,G,B (`cm.h:91,94`) | 255 each (`cm.h:98`) | 1 (`cm.h:96`) | true (`cm.h:99`) | `c[i]*255` (`cm.cpp:46-49`) | `v[i]/255` for all 4 (`cm.cpp:51-58`) |
| `MODE_HSV` 1 | "HSV"; H,S,V (`cm.h:67,72`) | 359,100,100 (`cm.h:68`) | 1 (`cm.h:74`) | false | H=`h*360` if s>0 else cached hue; S=`s*100` if v>0 else cached sat; V=`v*100` (`cm.cpp:151-172`) | `from_hsv(v0/360, v1/100, v2/100, v3/255)` (`cm.cpp:174-178`) |
| `MODE_LINEAR` 2 (`MODE_RAW` deprecated alias) | "Linear" (translated); R,G,B (`cm.h:114,118`) | 1,1,1 (`cm.h:115`) | 0.001 (0.01) (`cm.h:120-121`) | true (`cm.h:124`) | `srgb_to_linear(c)[i]` (`cm.cpp:234-238`) | `Color(v0..v3).linear_to_srgb()`; alpha slider max 1, value `color.a` (`cm.cpp:240-255`) |
| `MODE_OKHSL` 3 | "OKHSL"; H,S,L (`cm.h:142,148`) | 359,100,100 (`cm.h:143`) | 1 (`cm.h:150`) | false | as HSV but with OKHSL h/s/l; hue cached when s==0, sat cached when l==0 (`cm.cpp:349-370`) | `from_ok_hsl(v0/360, v1/100, v2/100, v3/255)` (`cm.cpp:372-376`) |

Only RGB, HSV, Linear have toggle buttons (`MODE_BUTTON_COUNT = 3`, `scene/gui/color_picker.h:184`); OKHSL is
reachable only through `btn_mode`'s popup. `set_color_mode` (`scene/gui/color_picker.cpp:1261-1291`): `ERR_FAIL_INDEX`
on `MODE_MAX`; no-op if same; updates popup radio checks; presses the mode button if `p_mode < 3`, otherwise
un-presses the current one; stores; if in tree `_update_controls` + `_update_color`.

Hue/saturation caches (`ColorModeHSV::_value_changed`, `scene/gui/color_mode.cpp:123-139`): cached hue updates when
S>0 or the hue slider moved; cached saturation when V>0 or the S slider moved; then writes `picker.h/s/v` from the raw
slider values and sets `hsv_cached`. OKHSL identical with ok_hsl fields (`scene/gui/color_mode.cpp:321-337`).

Over-range input (RGB > 255 or Linear > 1 typed in the spin box, allowed by `allow_greater`): when `edit_intensity`
and the mode's colour is overbright, `_greater_value_inputted` folds the excess into intensity: RGB takes
the slider values > 255 as new channel values, linearises, divides by `max(1, max channel)`, writes the
normalised sRGB*255 back with `set_value_no_signal`, `intensity = log2(multiplier)` (`scene/gui/color_mode.cpp:60-77`);
Linear does the same in linear space with threshold `1 + CMP_EPSILON` (`scene/gui/color_mode.cpp:257-275`).

`_slider_value_changed` (`scene/gui/color_picker.cpp:423-443`), ignored while `updating`:
`intensity = intensity_spin.value`; `color_normalized = mode.get_color()`; overbright fold as above; recompute
`color`; update intensity prefix; `mode._value_changed()`; `_set_pick_color(color, false, false)` (sliders not
rewritten); emit `color_changed(color)` unless (`deferred_mode` and a slider drag is in progress).
`_slider_drag_ended` emits `color_changed` if deferred mode (`scene/gui/color_picker.cpp:445-450`).

Slider gradient drawing (only when `colorize_sliders`, `scene/gui/color_picker.cpp:1436-1440`), all into the top
band `Rect2(0, 0, width, 16*base_scale)` of the HSlider:

| Mode / slider | Drawing |
|---|---|
| RGB R/G/B | `GradientTexture2D` 400x6, 2 stops, sRGB interpolation, left = colour with that channel 0, right = channel 1 (`cm.cpp:79-121`) |
| Linear R/G/B | same but `GRADIENT_COLOR_SPACE_LINEAR_SRGB` interpolation (`cm.cpp:277-319`) |
| HSV H | quad filled with grey `(v,v,v)`, then theme `color_hue` texture modulated with `Color(v,v,v, alpha = s)` (`cm.cpp:192-221`) |
| HSV S | quad left `hsv(h,0,v)` → right `hsv(h or cached hue,1,v)` (`cm.cpp:196-206`) |
| HSV V | quad left black → right `hsv(h,s,1)` |
| OKHSL H | 400x6 gradient, 7 stops at i/6, OKLab interpolation, colours `from_ok_hsl(i/6, sat, l)` (`cm.cpp:428-458`) |
| OKHSL S | quad `okhsl(hue,0,l)` → `okhsl(hue,1,l)` (`cm.cpp:412-427`) |
| OKHSL L | 6-vertex polygon black → `okhsl(hue,sat,0.5)` at mid → `okhsl(hue,sat,1)` (`cm.cpp:392-411`) |
| Alpha | `sample_bg` checkerboard tiled in the band, then quad `color_normalized` with a=0 → a=1 (`cp.cpp:1442-1471`) |

OKHSL uses cached hue when s≈0 and cached sat when l≈0 or l≈1 (`scene/gui/color_mode.cpp:389-390`).
Theme `color_hue` is a 800x6 `GradientTexture2D` with 7 HSV stops (`scene/theme/default_theme.cpp:1126-1150`).

Slider theme overrides (`_reset_sliders_theme`, `scene/gui/color_picker.cpp:644-668`): grabber and grabber_highlight
= `bar_arrow`, `grabber_offset` = `8*base_scale`; `center_grabber` = theme `center_slider_grabbers`
(`scene/gui/color_picker.cpp:157-162`). `set_colorize_sliders(true)` overrides slider style with `StyleBoxEmpty`;
false uses a `StyleBoxFlat` with top content margin `16*base_scale`, bg `Color(0.2,0.23,0.31).lerp(black,0.3)`
(`scene/gui/color_picker.cpp:1297-1324`). Toggled via mode popup id `MODE_MAX` (`scene/gui/color_picker.cpp:1051-1059`).

#### 11.1.4 Picker shapes (`scene/gui/color_picker_shape.h`, `scene/gui/color_picker_shape.cpp`)

`ColorPickerShape : Object` controller; owns `controls` (Controls it inserts into `shape_container`), `is_initialized`,
`cursor_editing`, `echo_multiplier` (`scene/gui/color_picker_shape.h:71-90`). Five canvas shaders are compiled once
at scene-type registration (`scene/register_scene_types.cpp:1311`, code `scene/gui/color_picker_shape.cpp:41-142`).

| Shape (enum, index) | Name / icon | Controls & min size | Axis mapping (mouse) | Drawing |
|---|---|---|---|---|
| `SHAPE_HSV_RECTANGLE` 0 / 0 | "HSV Rectangle", `shape_rect` (`h:107-108`) | `sv_square` (EXPAND_FILL, min `sv_width x sv_height`), `hue_slider` (min width `h_width`) (`cps.cpp:440-471`) | square: `s = x/w`, `v = 1 - y/h`, clamped 0..1 (`cps.cpp:399-412`); hue bar: `h = y/h` (top = 0) (`cps.cpp:414-423`) | square: polygon white(top)→black(bottom), then polygon hue colour with alpha 0 (left) → 1 (right), top `hsv(h,1,1)`, bottom `hsv(h,1,0)` (`cps.cpp:235-261`); cursor at `(s, 1-v)` clamped (`:263-270`). Hue bar: `color_hue` drawn transposed into `Rect2(0,0,-h,w)` (`cps.cpp:429-431`), focus rect, horizontal line at `y = h*height` in inverted `hsv(h,1,1)` (`:433-437`) |
| `SHAPE_HSV_WHEEL` 1 / 1 | "HSV Wheel", `shape_rect_wheel` (`h:195-196`) | `wheel` (material wheel shader, min `sv_width x sv_height`), child `wheel_uv` full rect (`cps.cpp:813-853`) | ring: angle → `h = atan2 / TAU` wrapped to [0,1); inner square side `size*sqrt(1/2)*0.42*2` centred: `s = x`, `v = 1-y` (`cps.cpp:716-788`) | wheel shader: ring between r=0.42 and 0.5 of UV, 4-tap AA alpha, hue from angle (`cps.cpp:43-66`); `wheel_uv` draws SV square in the inner rect (`cps.cpp:794-800`), ring cursor at radius `(0.84 + 0.16*0.5)` of half-size without cursor_bg (`:805-810`) |
| `SHAPE_VHS_CIRCLE` 2 / 2 | "VHS Circle", `shape_circle` (`h:250,227`) | `circle` (material circle shader, min `sv_width x sv_height`), child `circle_overlay`, `value_slider` (min width `h_width`) (`cps.cpp:879-911`) | circle: `h = angle/TAU`, `s = clamp(dist/center.x,0,1)`; also copies h,s into ok_hsl_h/s; click outside circle cancels (`cps.cpp:917-942`); slider: `v = 1 - y/h` (`:944-953`) | shader: inside r<0.5, `mix(white, hue(angle), 2*dist) * v` (`cps.cpp:69-91`), uniform `v` set each draw (`:955-959`); overlay: focus circle + cursor at `center + center*(cos,sin)(h*TAU)*s` (`cps.cpp:281-288, 961-964`); slider: quad `hsv(h,s,1)` top → black bottom, line at `(1-v)*h` (`cps.cpp:966-990`) |
| `SHAPE_OKHSL_CIRCLE` 3 / 3 | "OKHSL Circle", `shape_circle`, `is_ok_hsl` (`h:271-272`) | as VHS circle | circle: same as VHS (sets h,s and ok_hsl_h,s) (`cps.cpp:1002-1027`); slider: `ok_hsl_l = 1 - y/h` (`:1029-1038`) | shader: `okhsl_to_srgb(atan/2π, 2*dist, ok_hsl_l)` (`cps.cpp:93-115`); overlay cursor from ok_hsl_h/s (`:1046-1049`); slider 6-vertex `okhsl(h,s,1)` → `(…,0.5)` → `(…,0)` top→bottom, line inverted `okhsl(h,1,l)` (`cps.cpp:1051-1083`) |
| `SHAPE_NONE` 4 / -1 | — | none; `btn_shape` hidden | — | — |
| `SHAPE_OK_HS_RECTANGLE` 5 / 4 | "OK HS Rectangle", `shape_rect`, `is_ok_hsl` (`h:137-139`) | `rectangle_margin` MarginContainer (EXPAND_FILL, min `sv_width x sv_height`) containing `square` (shader) and `square_overlay` (full rect, input+focus), `value_slider` (min width `h_width`) (`cps.cpp:477-514`) | overlay: `ok_hsl_h = x`, `ok_hsl_s = 1 - y` (`cps.cpp:535-548`); slider: `ok_hsl_l = 1 - y/h` (`:561-570`) | shader `okhsl_to_srgb(UV.x, 1-UV.y, ok_hsl_l)` (`cps.cpp:117-128`); overlay cursor at `(h, 1-s)` (`:550-559`); slider 6-vertex l=1→0.5→0 (`:572-604`) |
| `SHAPE_OK_HL_RECTANGLE` 6 / 5 | "OK HL Rectangle", `shape_rect` (`h:162-164`) | subclass of OKHS rectangle (`h:147`) | overlay: `ok_hsl_h = x`, `ok_hsl_l = 1 - y` (`cps.cpp:615-628`); slider: `ok_hsl_s = 1 - y/h` (`:647-656`) | shader `okhsl_to_srgb(UV.x, ok_hsl_s, 1-UV.y)` (`cps.cpp:130-141`); slider s=1→0.5→0 (`:658-690`) |

Cursor (`draw_cursor`, `scene/gui/color_picker_shape.cpp:273-279`): `picker_cursor_bg` tinted with the opaque current
colour, then `picker_cursor`, both centred on the point. Focus (`draw_focus_rect` / `draw_focus_circle`,
`scene/gui/color_picker_shape.cpp:203-233`): only when the control has visible focus; if not `cursor_editing`, first fill
the rect/circle with `focused_not_editing_cursor_color`; then draw `picker_focus_rectangle` / `picker_focus_circle`.

Mouse handling (`can_handle`, `scene/gui/color_picker_shape.cpp:156-185`): only the left button; press starts
`is_dragging` and handles the position; release emits `color_changed(color)` unconditionally (also in deferred mode)
and `add_recent_preset(color)`, stops dragging; motion handled only while dragging. Each handled position runs
`apply_color()`: rebuild normalised from h/s/v or OKHSL, re-apply intensity, set both cache flags,
`_set_pick_color(color, true, false)`, emit `color_changed` unless deferred (`scene/gui/color_picker_shape.cpp:187-197`).
So in non-deferred mode a click emits `color_changed` twice (press + release).

Wheel specifics (`scene/gui/color_picker_shape.cpp:716-788`): a press with distance in `[0.84*center.x, center.x]`
starts `spinning` (hue drag continues until release regardless of position); `> center.x` cancels; inside the ring but
outside the inner square cancels. `wheel_focused` selects ring vs square for keyboard; `ui_up` moves keyboard focus from
ring to square, `ui_down` back (only when not cursor_editing) (`:717-731`).

Keyboard/gamepad (`handle_cursor_editing`, `scene/gui/color_picker_shape.cpp:307-342`): shape controls are
`FOCUS_ALL` (`:290-294`). Focus entering by mouse/Tab (not with a ui_arrow held) sets `cursor_editing = true`
(`:296-301`); focus exit clears it (`:303-305`), as does ColorPicker focus enter/exit (`scene/gui/color_picker.cpp:201-206`).
`ui_accept` toggles `cursor_editing`; `ui_cancel` leaves it. While editing, `ui_left/right/up/down` (echo allowed)
build a vector `(right-left, down-up)` from `Input` action state and call `update_cursor`. Joypad events start
internal processing instead: ColorPicker's `NOTIFICATION_INTERNAL_PROCESS` repeats with an initial delay
`DEFAULT_GAMEPAD_EVENT_DELAY_MS = 0.5` s and rate `GAMEPAD_EVENT_REPEAT_RATE_MS = 1/30` s (names say ms, values are
seconds compared against `get_process_delta_time()`) and stops when any ui arrow is released
(`scene/gui/color_picker.h:180-182`, `scene/gui/color_picker.cpp:208-240`).
`update_cursor` (`scene/gui/color_picker_shape.cpp:385-393`): zero vector resets `echo_multiplier = 1`; otherwise
`echo_multiplier = echo ? clamp(echo_multiplier*1.1, 1, 25) : 1`, `_update_cursor(vector * echo_multiplier)`, `apply_color()`.

| Shape | Focused control | Key step (vector already multiplied by echo_multiplier) |
|---|---|---|
| Rectangle | sv_square | `s += x/100`, `v -= y/100`, clamped (`cps.cpp:458-465`) |
| Rectangle | hue_slider | `h += y*echo_multiplier/360` (multiplier applied twice), clamped 0..1 (no wrap) |
| OKHS rect | overlay / slider | `ok_h += x/100`, `ok_s -= y/100`; slider `ok_l += y*em/360` (`cps.cpp:520-527`) |
| OKHL rect | overlay / slider | `ok_h += x/100`, `ok_l -= y/100`; slider `ok_s += y*em/360` (`cps.cpp:606-613`) |
| Wheel | ring | hue steps 1/360 per unit along the ring direction implied by the arrow and the current quadrant (`get_edge_h_change`, `cps.cpp:344-359`), wraps; crossing a quadrant boundary toggles `rotate_next_echo_event` so held keys keep going round (`cps.cpp:692-710, 836-843`) |
| Wheel | square | `s += x/100`, `v -= y/100` (`cps.cpp:844-847`) |
| VHS/OKHSL circle | overlay | moves an integer pixel cursor `circle_keyboard_joypad_picker_cursor_position` by the vector; h/s from its angle/distance; at the rim (s == 1 and moving outward) instead walks hue along the edge, snapping to 0/0.25/0.5/0.75 at quadrant crossings (`cps.cpp:859-877, 361-377, 992-1000, 1085-1095`) |
| VHS circle | value slider | `v -= y*em/100` (`cps.cpp:997-999`) |
| OKHSL circle | value slider | `ok_l -= y*em/100` (`cps.cpp:1092-1094`) |

`grab_focus()` targets: Rectangle → hue_slider; OKHS/OKHL → square_overlay; Wheel → wheel_uv; circles → circle_overlay
(`scene/gui/color_picker_shape.cpp:473-475, 516-518, 855-857, 913-915`). `set_focus_on_picker_shape` calls it
(`scene/gui/color_picker.cpp:278-280`).

`set_picker_shape` (`scene/gui/color_picker.cpp:872-896`): `ERR_FAIL_INDEX(p_shape, SHAPE_MAX)`; no-op if same;
unchecks old popup item, checks new and copies its icon to `btn_shape`; refresh HSV/OKHSL caches; `_update_controls`;
`_update_color`. Theme change re-runs `update_theme()` on initialised shapes and resets popup icons
(`scene/gui/color_picker.cpp:139-155`).

#### 11.1.5 Sample (old/new colour swatch)

`_sample_draw` (`scene/gui/color_picker.cpp:1381-1434`): the drawn area is 95% of the sample height. With
`display_old_color` (set by ColorPickerButton) the left half shows `old_color` (checkerboard `sample_bg` tiled first if
alpha < 1), and when `old_color != color` (approx) a `sample_revert` icon centred in that half, tinted white if
`lerp(0.75, old.luminance, old.a) < 0.455` else near-black, and the sample becomes `FOCUS_ALL` (else `FOCUS_NONE`).
Right half (or full width without old colour) shows `color` over checkerboard when alpha < 1. Focus: `sample_focus`
stylebox around the old half. Overbright colours draw `overbright_indicator` at the top-left of their half.
`_sample_input` (`scene/gui/color_picker.cpp:1358-1379`): only with `display_old_color`; LMB press in the old half or
`ui_accept` → `set_pick_color(old_color)` and emit `color_changed`.

#### 11.1.6 Hex / expression text field

Display (`_update_text_value`, `scene/gui/color_picker.cpp:1338-1356`): when not in expression mode and the colour is a
valid hex colour (all channels in [0,1], `scene/gui/color_picker.cpp:69-75`): `text_type` shows "#", label "Hex",
text `color.to_html(edit_alpha && a < 1)` (no `#`, alpha only when editable and < 1). Otherwise (expression mode or
overbright/negative): label "Expr", `text_type` shows `color_script` icon (disabled when the colour is not hex-valid),
text `"Color(" r, g, b[, a] ")"` with 3 decimals (`scene/gui/color_picker.cpp:77-88, 1340`).

Expression toggle via `text_type` exists only in the editor (`scene/gui/color_picker.cpp:2225-2236, 840-857`); at
runtime `text_type` is flat and inert.

Submit (`_html_submitted`, `scene/gui/color_picker.cpp:670-727`), fired by `text_submitted` and by `focus_exited`
when visible and the context menu is not open (`scene/gui/color_picker.cpp:1890-1900`):
- expression mode or non-hex colour: parse with `Expression`; result Color → used; String → `Color::from_string(s, color)`;
  int → `Color::hex(i)`; parse errors keep the colour;
- hex mode: `Color::from_string(trimmed, color)` (accepts named colours), then if the text without `#` is a hex number of
  length 1 → repeated 6 times, 2 → repeated 3 times, 5 → first 4, 7 → first 6, and parsed again.
- if `!edit_alpha` keep old alpha; if unchanged return; else `set_pick_color` and emit `color_changed`.
`text_copy` copies the field text to the clipboard (`scene/gui/color_picker.cpp:860-862`).

#### 11.1.7 Presets (swatches) and recent presets

State: per-instance `presets`, `recent_presets` (`scene/gui/color_picker.h:272-273`) plus **static, process-wide**
`preset_cache` / `recent_preset_cache` (`scene/gui/color_picker.h:171-172`). `_update_presets` rebuilds the swatch
buttons from `preset_cache` when presets were just loaded, the local list is empty, or in the editor
(`scene/gui/color_picker.cpp:801-812`), so every new ColorPicker shows the presets added in any other picker.
Editor persistence uses project metadata section `color_picker` keys `presets`, `recent_presets`, `palette_name`,
`palette_path`, `palette_edited`, `picker_shape`, `color_mode` (`scene/gui/color_picker.cpp:510-541, 889, 1281`).

Swatch size: `(min_width - h_sep*(9-1)) / 9` (`scene/gui/color_picker.cpp:902-904`); `btn_add_preset` is square of
that size (`:769`). Presets are only refreshed deferred after theme change and when ColorPickerButton opens its popup.

| Method | Semantics |
|---|---|
| `add_preset(c)` (`cp.cpp:1116-1155`) | if present: move to back of list and move its button to the end, press it; else append and create a `ColorPresetButton` (toggle, in `preset_group`, pressed). Same in static cache. Marks palette name with `*`. No signal (only the add button emits `preset_added`, `cp.cpp:1539-1542`) |
| `erase_preset(c)` (`cp.cpp:1178-1215`) | if present: remove from list+cache, free its button and focus the previous child (the add button for the first swatch); mark palette edited; if empty clear palette name/path. No signal |
| `add_recent_preset(c)` (`cp.cpp:1157-1176`) | if a recent button with that colour exists, press it; else if 9 recent buttons exist drop the oldest (front of list, child index 8), append, add button at child 0 (newest first). Then select the matching swatch (`_select_from_preset_container`) |
| `erase_recent_preset(c)` (`cp.cpp:1217-1239`) | remove from list+cache, free the button — loop starts at child 1, so the newest recent button (child 0) is never freed |
| `get_presets()` / `get_recent_presets()` (`cp.cpp:1241-1259`) | list order (insertion/most-recent-last) |

Swatch input (`_preset_input`, `scene/gui/color_picker.cpp:1491-1513`): LMB press or `ui_accept` → `set_pick_color`,
`add_recent_preset`, emit `color_changed(preset)`; RMB press or `ui_colorpicker_delete_preset` (Delete key / joypad X,
`core/input/input_map.cpp:877-881`) when `can_add_swatches` → `erase_preset`, emit `preset_removed`.
Recent button toggled on (`scene/gui/color_picker.cpp:1515-1533`): set colour if different, move to back of lists and to
child 0, emit `color_changed`. Swatches are drag-reorderable: drag data `{type:"color_preset", color_preset:index}`
with a ColorPresetButton preview; drop moves the child to the hovered index (`scene/gui/color_picker.cpp:1061-1101`).
Releasing LMB on a slider or spinbox commits `add_recent_preset(color)` (`scene/gui/color_picker.cpp:1473-1482`).

`can_add_swatches=false` disables `btn_add_preset` and sets it `FOCUS_NONE` (`scene/gui/color_picker.cpp:1902-1914`).
Visibility setters toggle one container each (`scene/gui/color_picker.cpp:1920-1981`): `presets_visible` →
`swatches_vbc`, `color_modes_visible` → `mode_hbc`, `sampler_visible` → `sample_hbc`, `sliders_visible` → `slider_gc`,
`hex_visible` → `hex_hbc`. The "Swatches"/"Recent Colors" toggles show/hide their container and swap
`expanded_arrow`/`folded_arrow` icons (`scene/gui/color_picker.cpp:1029-1049`).

Palette menu (`menu_btn`, rebuilt on `about_to_popup`, `scene/gui/color_picker.cpp:1666-1691`): Save (disabled if no
presets), Save As (disabled if no palette path), Load, Quick Load (editor only), Clear (disabled if no presets).
Save/Load use a lazily created `FileDialog` rooted at `user://` (or `res://` in editor) with `ColorPalette` resource
extensions (`scene/gui/color_picker.cpp:1103-1114, 924-958, 973-1027`). Clear erases every preset.
While any of the three popups is open the viewport input is disabled unless subwindows are embedded
(`scene/gui/color_picker.cpp:1743-1753`).

`ColorPresetButton : BaseButton` (`scene/gui/color_picker.h:54`): toggle, custom min size square (`scene/gui/color_picker.cpp:2675-2682`).
Draw (`scene/gui/color_picker.cpp:2596-2647`): duplicates theme `preset_fg`; StyleBoxFlat → bottom border width 2, border
white when pressed/hover-pressed else black; if alpha < 1 draws the flat box white, then `preset_bg` checkerboard in the
content rect; then the box with `bg_color = preset_color`. StyleBoxTexture → optional checkerboard, modulate = colour.
Then `preset_focus` when focused, `overbright_indicator` top-left when overbright. Theme items: `preset_fg` (flat white,
margins 2, radius 2, no AA), `preset_focus`, `preset_bg`, `overbright_indicator` (`scene/theme/default_theme.cpp:1175-1185`;
binds `scene/gui/color_picker.cpp:2668-2673`). Tooltip "Color: %s\nLMB: Apply color[\nRMB: Remove preset]"
(`scene/gui/color_picker.cpp:2660-2666`).

#### 11.1.8 Screen picker (eyedropper)

Strategy chosen at `NOTIFICATION_READY` (`scene/gui/color_picker.cpp:112-125`): native OS picker if
`FEATURE_NATIVE_COLOR_PICKER`; else screen capture if `FEATURE_SCREEN_CAPTURE` and the root does not embed subwindows;
else legacy in-app capture.
- Native (`scene/gui/color_picker.cpp:1544-1562`): `DisplayServer::color_picker(callback)`; on success `set_pick_color`
  and emit unless deferred; falls back if the call returns false.
- Screen capture (`scene/gui/color_picker.cpp:1564-1616`): sets `is_picking_color`, remembers `pre_picking_color`, opens
  a small `Popup` (28x28, or 55x72 with a 17x17 zoom when `FEATURE_SCREEN_EXCLUDE_FROM_CAPTURE`) and enables internal
  process. Each frame (`scene/gui/color_picker.cpp:241-263`): `screen_get_pixel(mouse)`, preview colour, border
  white/black by luminance < 0.5, popup follows the cursor (+8 offset flipped to -36 near screen edges), and
  `set_pick_color(c)` live (no signal). Popup input (`scene/gui/color_picker.cpp:1618-1649`): LMB press → hide and
  finish; RMB → restore `pre_picking_color`, stop; other buttons are forwarded to the window under the mouse.
  `_pick_finished` (on popup hide, `scene/gui/color_picker.cpp:1651-1664`): `ui_cancel` just pressed → restore,
  else emit `color_changed`.
- Legacy (`scene/gui/color_picker.cpp:1755-1888`): full-window Popup showing a screenshot of the embedder viewport (or
  all windows blitted together), cross cursor, preview panel with 17x17 nearest-filtered zoom; mouse motion samples the
  image; LMB release applies and emits `color_changed`.
Close request hides the picker window (`scene/gui/color_picker.cpp:195-199`).

#### 11.1.9 Signals and edge cases

| Trigger | Emission |
|---|---|
| `set_pick_color` / `color` property | none |
| Slider/spinbox value change | `color_changed` each change; in deferred mode only on slider `drag_ended` (spinbox typing still emits immediately because no drag is active) (`cp.cpp:440-449`) |
| Shape press/motion | `color_changed` per event unless deferred; release always emits once more (`cps.cpp:172, 194-196`) |
| Text submit / focus exit | `color_changed` if colour changed (`cp.cpp:716-726`) |
| Swatch click / recent click / sample revert | `color_changed` (`cp.cpp:1498, 1532, 1371`) |
| Add button | `preset_added(color)` after `add_preset` (`cp.cpp:1539-1542`) |
| Swatch RMB / delete action | `preset_removed(color)` after `erase_preset` (`cp.cpp:1500-1501`) |

`set_edit_alpha` (`scene/gui/color_picker.cpp:374-387`): shows/hides alpha row, updates colour and sample. It does not
reset alpha. `set_edit_intensity(false)` bakes intensity into `color_normalized` and sets `intensity = 0`; `true`
re-decomposes the colour (`scene/gui/color_picker.cpp:393-413`). `get_slider(idx)` fails beyond `MODE_MAX`
(`scene/gui/color_picker.cpp:553-556`). Most setters early-return when not in tree and rely on
`NOTIFICATION_ENTER_TREE → _update_color()` (`scene/gui/color_picker.cpp:100-102`). Accessibility role
`ROLE_COLOR_PICKER` with colour value (`scene/gui/color_picker.cpp:92-98`). Theme-change sets fixed widths:
`btn_pick`, `btn_shape`, `btn_mode`, `text_type`, `text_copy` min width `28*base_scale`, `hex_label` `38*base_scale`,
labels `label_width` (`scene/gui/color_picker.cpp:135-187`). Mode buttons use TabContainer's `tab_unselected` /
`tab_selected` styleboxes via `BIND_THEME_ITEM_EXT` (`scene/gui/color_picker.cpp:2083-2086`).

#### 11.1.10 Oracles

- `tests/scene/test_color_picker.cpp:43-60` `TEST_CASE("[SceneTree][ColorPicker]")`, SUBCASE
  `"[COLOR_PICKER] Mouse movement after Slider release"` (`:48-59`): default ColorPicker added to the root of the
  mock display; press LMB at (50,340) (left part of the R slider) → `r < 0.5`; drag to (200,340) → `r > 0.5`; release
  and move back to (50,340) without buttons → `r` stays `> 0.5` (motion after release must not keep dragging the slider).
  Reusable as a layout oracle: with default theme the red slider row is at y≈340 and spans x 50..200.
- No other tests (no tests for modes, shapes, presets, hex parsing, ColorPickerButton).

### 11.2 ColorPickerButton

Role: `ColorPickerButton : Button` (`scene/gui/color_picker.h:510`), toggle-mode button (`scene/gui/color_picker.cpp:2579-2582`)
showing a colour swatch and opening a `ColorPickerPopupPanel` (`PopupPanel` subclass) with a ColorPicker.

**Coverage reference — Godot `ColorPickerButton`** (declared `scene/gui/color_picker.h:510` (`: Button`); binds `scene/gui/color_picker.cpp:2556`; reference `doc/classes/ColorPickerButton.xml`). A button that brings up a  when pressed.

| Configurable aspect (Godot property) | Type | Default | Bound at `color_picker.cpp` |
|---|---|---|---|
| `color` | Color | `Color(0, 0, 0, 1)` | 2570 |
| `edit_alpha` | bool | `true` | 2571 |
| `edit_intensity` | bool | `true` | 2572 |

Overridden inherited defaults: `toggle_mode` = `true`.

Events (Godot signals; see the prose for firing rules): `color_changed(color: Color)` (color_picker.cpp:2567); `picker_created()` (color_picker.cpp:2569); `popup_closed()` (color_picker.cpp:2568).

| Styleable part (theme item) | Kind | Default (`default_theme.cpp` line: value) | Bound at `color_picker.cpp` |
|---|---|---|---|
| `bg` | icon | 1155: `icons["mini_checkerboard"]` | 2575 |

Operations (Godot methods, 2): `get_picker()`, `get_popup()`.

Lazy creation (`_update_picker`, `scene/gui/color_picker.cpp:2535-2554`), on first press, `get_picker()` or
`get_popup()`: popup with `wrap_controls`, picker full-rect, popup added as internal child; connections
`picker.color_changed → _color_changed`, `popup.about_to_popup → _about_to_popup`, `popup.popup_hide` and
`popup.tree_exiting → _modal_closed`, `picker.minimum_size_changed → popup.reset_size`; picker gets
`color`, `edit_alpha`, `edit_intensity`, `display_old_color = true`; then emits `picker_created`.

Press (`pressed()`, `scene/gui/color_picker.cpp:2396-2430`): if the popup was visible at the moment of the press
(`popup_was_open`, captured in `gui_input` on LMB press or non-echo `ui_accept`, `:2432-2443`) the press only closes
(the popup closes itself on outside click) and returns. Otherwise: reset popup size, refresh presets/recent presets,
position horizontally centred under the button; above it when it does not fit below and the button is in the bottom
half (`global_y + h + popup_h > viewport_h && 2*global_y + h > viewport_h`); `popup()`. Focus then goes to the shape
(if hex hidden and shape != NONE, deferred) or to the hex LineEdit if a hardware keyboard exists.
`_about_to_popup` (`:2365-2373`): disables viewport input when not embedding subwindows, `set_pressed(true)`,
`picker.old_color = color`. `_modal_closed` (`:2382-2394`): if `ui_cancel` was just pressed, revert to old colour and
emit `color_changed`; emit `popup_closed`; `set_pressed(false)`; re-enable input.
`ColorPickerPopupPanel::_input_from_window`: `ui_accept` closes the popup (`scene/gui/color_picker.cpp:2356-2361`).

`_color_changed` (`:2375-2380`) stores, redraws, re-emits `color_changed(color)`. `set_pick_color` (`:2481-2491`):
no-op if equal; forwards to the picker if it exists; redraw; no signal. `set_edit_alpha` / `set_edit_intensity`
forward when the picker exists (`:2497-2519`). Hidden → popup hidden; close request → popup hidden (`:2467-2477`).

Draw (`:2456-2465`), on top of normal Button drawing: `r = Rect2(normal.offset, size - normal.minimum_size)`
(the content rect of the `normal` stylebox regardless of current state); tile `bg` checkerboard, fill with `color`
(alpha-blended), `overbright_indicator` (from ColorPicker type) at the stylebox offset when any channel > 1.
Theme items bound: `normal`, `bg`, `overbright_indicator` (`:2574-2576`); defaults reuse Button styleboxes
(`scene/theme/default_theme.cpp:1152-1170`). Accessibility role button with popup type dialog (`:2447-2454`).

Oracles: none.

### 11.A Coverage reference blocks

**Coverage reference — Godot `GraphEdit`** (declared `scene/gui/graph_edit.h:113` (`: Control`); binds `scene/gui/graph_edit.cpp:2964`; reference `doc/classes/GraphEdit.xml`). An editor for graph-like structures, using s.

| Configurable aspect (Godot property) | Type | Default | Bound at `graph_edit.cpp` |
|---|---|---|---|
| `connection_lines_antialiased` | bool | `true` | 3087 |
| `connection_lines_curvature` | float | `0.5` | 3085 |
| `connection_lines_thickness` | float | `4.0` | 3086 |
| `connections` | Dictionary[] | `[]` | 3088 |
| `grid_pattern` | GraphEdit.GridPattern | `0` | 3076 |
| `minimap_enabled` | bool | `true` | 3097 |
| `minimap_opacity` | float | `0.65` | 3099 |
| `minimap_size` | Vector2 | `Vector2(240, 160)` | 3098 |
| `panning_scheme` | GraphEdit.PanningScheme | `0` | 3079 |
| `right_disconnects` | bool | `false` | 3080 |
| `scroll_offset` | Vector2 | `Vector2(0, 0)` | 3074 |
| `show_arrange_button` | bool | `true` | 3107 |
| `show_grid` | bool | `true` | 3075 |
| `show_grid_buttons` | bool | `true` | 3105 |
| `show_menu` | bool | `true` | 3102 |
| `show_minimap_button` | bool | `true` | 3106 |
| `show_zoom_buttons` | bool | `true` | 3104 |
| `show_zoom_label` | bool | `false` | 3103 |
| `snapping_distance` | int | `20` | 3078 |
| `snapping_enabled` | bool | `true` | 3077 |
| `type_names` | Dictionary | `{}` | 3082 |
| `zoom` | float | `1.0` | 3091 |
| `zoom_max` | float | `2.0736003` | 3093 |
| `zoom_min` | float | `0.23256795` | 3092 |
| `zoom_step` | float | `1.2` | 3094 |

Overridden inherited defaults: `clip_contents` = `true`, `focus_mode` = `2`.

Events (Godot signals; see the prose for firing rules): `begin_node_move()` (graph_edit.cpp:3128); `connection_drag_ended()` (graph_edit.cpp:3114); `connection_drag_started(from_node: StringName, from_port: int, is_output: bool)` (graph_edit.cpp:3113); `connection_from_empty(to_node: StringName, to_port: int, release_position: Vector2)` (graph_edit.cpp:3112); `connection_request(from_node: StringName, from_port: int, to_node: StringName, to_port: int)` (graph_edit.cpp:3109); `connection_to_empty(from_node: StringName, from_port: int, release_position: Vector2)` (graph_edit.cpp:3111); `copy_nodes_request()` (graph_edit.cpp:3116); `cut_nodes_request()` (graph_edit.cpp:3117); `delete_nodes_request(nodes: StringName[])` (graph_edit.cpp:3120); `disconnection_request(from_node: StringName, from_port: int, to_node: StringName, to_port: int)` (graph_edit.cpp:3110); `duplicate_nodes_request()` (graph_edit.cpp:3119); `end_node_move()` (graph_edit.cpp:3129); `frame_rect_changed(frame: GraphFrame, new_rect: Rect2)` (graph_edit.cpp:3124); `graph_elements_linked_to_frame_request(elements: Array, frame: StringName)` (graph_edit.cpp:3130); `node_deselected(node: Node)` (graph_edit.cpp:3123); `node_selected(node: Node)` (graph_edit.cpp:3122); `paste_nodes_request()` (graph_edit.cpp:3118); `popup_request(at_position: Vector2)` (graph_edit.cpp:3126); `scroll_offset_changed(offset: Vector2)` (graph_edit.cpp:3131).

Enumerated options:
- `PanningScheme`: `SCROLL_ZOOMS`=0, `SCROLL_PANS`=1
- `GridPattern`: `GRID_PATTERN_LINES`=0, `GRID_PATTERN_DOTS`=1

| Styleable part (theme item) | Kind | Default (`default_theme.cpp` line: value) | Bound at `graph_edit.cpp` |
|---|---|---|---|
| `activity` | color | 1319: `Color(1, 1, 1)` = `Color(1, 1, 1, 1)` | 3144 |
| `connection_hover_tint_color` | color | 1320: `Color(0, 0, 0, 0.3)` = `Color(0, 0, 0, 0.3)` | 3145 |
| `connection_rim_color` | color | 1323: `style_normal_color` = `Color(0.1, 0.1, 0.1, 0.6)` | 3148 |
| `connection_valid_target_tint_color` | color | 1322: `Color(1, 1, 1, 0.4)` = `Color(1, 1, 1, 0.4)` | 3147 |
| `grid_major` | color | 1316: `Color(1, 1, 1, 0.2)` = `Color(1, 1, 1, 0.2)` | 3141 |
| `grid_minor` | color | 1315: `Color(1, 1, 1, 0.05)` = `Color(1, 1, 1, 0.05)` | 3142 |
| `selection_fill` | color | 1317: `Color(1, 1, 1, 0.3)` = `Color(1, 1, 1, 0.3)` | 3149 |
| `selection_stroke` | color | 1318: `Color(1, 1, 1, 0.8)` = `Color(1, 1, 1, 0.8)` | 3150 |
| `connection_hover_thickness` | constant | 1321: `0` = `0` | 3146 |
| `port_hotzone_inner_extent` | constant | 1361: `22 * scale` = `22` | 3163 |
| `port_hotzone_outer_extent` | constant | 1362: `26 * scale` = `26` | 3164 |
| `grid_toggle` | icon | 1304: `icons["grid_toggle"]` | 3159 |
| `layout` | icon | 1307: `icons["grid_layout"]` | 3161 |
| `minimap_toggle` | icon | 1305: `icons["grid_minimap"]` | 3160 |
| `snapping_toggle` | icon | 1306: `icons["grid_snap"]` | 3158 |
| `zoom_in` | icon | 1302: `icons["zoom_more"]` | 3154 |
| `zoom_out` | icon | 1301: `icons["zoom_less"]` | 3155 |
| `zoom_reset` | icon | 1303: `icons["zoom_reset"]` | 3156 |
| `menu_panel` | stylebox | 1313: `graph_toolbar_style` | 3152 |
| `panel` | stylebox | 1309: `make_flat_stylebox(style_normal_color, 4, 4, 4, 5)` | 3139 |
| `panel_focus` | stylebox | 1310: `focus` | 3140 |

Operations (Godot methods, 29): `_get_connection_line(from_position, to_position) virtual const`, `_is_in_input_hotzone(in_node, in_port, mouse_position) virtual`, `_is_in_output_hotzone(in_node, in_port, mouse_position) virtual`, `_is_node_hover_valid(from_node, from_port, to_node, to_port) virtual`, `add_valid_connection_type(from_type, to_type)`, `add_valid_left_disconnect_type(type)`, `add_valid_right_disconnect_type(type)`, `arrange_nodes()`, `attach_graph_element_to_frame(element, frame)`, `clear_connections()`, `connect_node(from_node, from_port, to_node, to_port, keep_alive)`, `detach_graph_element_from_frame(element)`, `disconnect_node(from_node, from_port, to_node, to_port)`, `force_connection_drag_end()`, `get_attached_nodes_of_frame(frame)`, `get_closest_connection_at_point(point, max_distance) const`, `get_connection_count(from_node, from_port)`, `get_connection_line(from_node, to_node) const`, `get_connection_list_from_node(node) const`, `get_connections_intersecting_with_rect(rect) const`, `get_element_frame(element)`, `get_menu_hbox()`, `is_node_connected(from_node, from_port, to_node, to_port)`, `is_valid_connection_type(from_type, to_type) const`, `remove_valid_connection_type(from_type, to_type)`, `remove_valid_left_disconnect_type(type)`, `remove_valid_right_disconnect_type(type)`, `set_connection_activity(from_node, from_port, to_node, to_port, amount)`, `set_selected(node)`.

**Coverage reference — Godot `GraphElement`** (declared `scene/gui/graph_element.h:35` (`: Container`); binds `scene/gui/graph_element.cpp:226`; reference `doc/classes/GraphElement.xml`). A container that represents a basic element that can be placed inside a  control.

| Configurable aspect (Godot property) | Type | Default | Bound at `graph_element.cpp` |
|---|---|---|---|
| `draggable` | bool | `true` | 247 |
| `position_offset` | Vector2 | `Vector2(0, 0)` | 245 |
| `resizable` | bool | `false` | 246 |
| `scaling_menus` | bool | `false` | 250 |
| `selectable` | bool | `true` | 248 |
| `selected` | bool | `false` | 249 |

Events (Godot signals; see the prose for firing rules): `delete_request()` (graph_element.cpp:256); `dragged(from: Vector2, to: Vector2)` (graph_element.cpp:260); `node_deselected()` (graph_element.cpp:253); `node_selected()` (graph_element.cpp:252); `position_offset_changed()` (graph_element.cpp:261); `raise_request()` (graph_element.cpp:255); `resize_end(new_size: Vector2)` (graph_element.cpp:258); `resize_request(new_size: Vector2)` (graph_element.cpp:257).

| Styleable part (theme item) | Kind | Default (`default_theme.cpp` line: value) | Bound at `graph_element.cpp` |
|---|---|---|---|
| `resizer` | icon | set per subclass: GraphNode @827: `icons["resizer_se"]`, GraphFrame @860: `icons["resizer_se"]` | 263 |

**Coverage reference — Godot `GraphNode`** (declared `scene/gui/graph_node.h:37` (`: GraphElement`); binds `scene/gui/graph_node.cpp:1267`; reference `doc/classes/GraphNode.xml`). A container with connection ports, representing a node in a .

| Configurable aspect (Godot property) | Type | Default | Bound at `graph_node.cpp` |
|---|---|---|---|
| `ignore_invalid_connection_type` | bool | `false` | 1331 |
| `slots_focus_mode` | Control.FocusMode | `3` | 1332 |
| `title` | String | `""` | 1330 |

Overridden inherited defaults: `focus_mode` = `3`, `mouse_filter` = `0`.

Events (Godot signals; see the prose for firing rules): `slot_sizes_changed()` (graph_node.cpp:1335); `slot_updated(slot_index: int)` (graph_node.cpp:1334).

| Styleable part (theme item) | Kind | Default (`default_theme.cpp` line: value) | Bound at `graph_node.cpp` |
|---|---|---|---|
| `resizer_color` | color | 828: `control_font_color` = `Color(0.875, 0.875, 0.875, 1)` | 1350 |
| `port_h_offset` | constant | 830: `0` = `0` | 1346 |
| `separation` | constant | 829: `Math::round(2 * scale)` = `2` | 1345 |
| `port` | icon | 826: `icons["graph_port"]` | 1348 |
| `panel` | stylebox | 819: `graphnode_normal` | 1337 |
| `panel_focus` | stylebox | 821: `focus` | 1339 |
| `panel_selected` | stylebox | 820: `graphnode_selected` | 1338 |
| `slot` | stylebox | 824: `graphnode_slot` | 1342 |
| `slot_selected` | stylebox | 825: `focus` | 1343 |
| `titlebar` | stylebox | 822: `graphn_sb_titlebar` | 1340 |
| `titlebar_selected` | stylebox | 823: `graphn_sb_titlebar_selected` | 1341 |

Operations (Godot methods, 37): `_draw_port(slot_index, position, left, color) virtual`, `clear_all_slots()`, `clear_slot(slot_index)`, `get_input_port_color(port_idx)`, `get_input_port_count()`, `get_input_port_position(port_idx)`, `get_input_port_slot(port_idx)`, `get_input_port_type(port_idx)`, `get_output_port_color(port_idx)`, `get_output_port_count()`, `get_output_port_position(port_idx)`, `get_output_port_slot(port_idx)`, `get_output_port_type(port_idx)`, `get_slot_color_left(slot_index) const`, `get_slot_color_right(slot_index) const`, `get_slot_custom_icon_left(slot_index) const`, `get_slot_custom_icon_right(slot_index) const`, `get_slot_metadata_left(slot_index) const`, `get_slot_metadata_right(slot_index) const`, `get_slot_type_left(slot_index) const`, `get_slot_type_right(slot_index) const`, `get_titlebar_hbox()`, `is_slot_draw_stylebox(slot_index) const`, `is_slot_enabled_left(slot_index) const`, `is_slot_enabled_right(slot_index) const`, `set_slot(slot_index, enable_left_port, type_left, color_left, enable_right_port, type_right, color_right, custom_icon_left, custom_icon_right, draw_stylebox)`, `set_slot_color_left(slot_index, color)`, `set_slot_color_right(slot_index, color)`, `set_slot_custom_icon_left(slot_index, custom_icon)`, `set_slot_custom_icon_right(slot_index, custom_icon)`, `set_slot_draw_stylebox(slot_index, enable)`, `set_slot_enabled_left(slot_index, enable)`, `set_slot_enabled_right(slot_index, enable)`, `set_slot_metadata_left(slot_index, value)`, `set_slot_metadata_right(slot_index, value)`, `set_slot_type_left(slot_index, type)`, `set_slot_type_right(slot_index, type)`.

**Coverage reference — Godot `GraphFrame`** (declared `scene/gui/graph_frame.h:37` (`: GraphElement`); binds `scene/gui/graph_frame.cpp:173`; reference `doc/classes/GraphFrame.xml`). GraphFrame is a special  that can be used to organize other s inside a .

| Configurable aspect (Godot property) | Type | Default | Bound at `graph_frame.cpp` |
|---|---|---|---|
| `autoshrink_enabled` | bool | `true` | 195 |
| `autoshrink_margin` | int | `40` | 196 |
| `drag_margin` | int | `16` | 197 |
| `tint_color` | Color | `Color(0.3, 0.3, 0.3, 0.75)` | 200 |
| `tint_color_enabled` | bool | `false` | 199 |
| `title` | String | `""` | 194 |

Overridden inherited defaults: `mouse_filter` = `0`.

Events (Godot signals; see the prose for firing rules): `autoshrink_changed()` (graph_frame.cpp:202).

| Styleable part (theme item) | Kind | Default (`default_theme.cpp` line: value) | Bound at `graph_frame.cpp` |
|---|---|---|---|
| `resizer_color` | color | 861: `control_font_color` = `Color(0.875, 0.875, 0.875, 1)` | 210 |
| `panel` | stylebox | 856: `graphframe_sb` | 204 |
| `panel_selected` | stylebox | 857: `graphframe_sb_selected` | 205 |
| `titlebar` | stylebox | 858: `make_empty_stylebox(4, 4, 4, 4)` | 206 |
| `titlebar_selected` | stylebox | 859: `make_empty_stylebox(4, 4, 4, 4)` | 207 |

Operations (Godot methods, 1): `get_titlebar_hbox()`.

## 12. Theme, ThemeDB, the default theme and StyleBoxes

Paths are relative to the Godot root. "Behaviour" marks observable rules an implementation must reproduce;
"Incidental" marks Godot implementation choices (class layout, caches, macros) that luna may replace.

(12.1-12.3 in progress)

### 12.4 StyleBox (base)

Role: `StyleBox : Resource`, an abstract "box painter" with content margins; every Control background/frame
theme item of data type `stylebox` is one (`scene/resources/style_box.h:38-73`). Saved with extension
`.stylebox` (`scene/resources/style_box.h:40`). Creates nothing. Script subclasses override four virtuals:
`_draw(to_canvas_item, rect)` (required), `_get_draw_rect(rect)`, `_get_minimum_size()`, `_test_mask(point, rect)`
(`scene/resources/style_box.h:49-52`, bound `scene/resources/style_box.cpp:136-139`).

**Coverage reference — Godot `StyleBox`** (declared `scene/resources/style_box.h:38` (`: Resource`); binds `scene/resources/style_box.cpp:115`; reference `doc/classes/StyleBox.xml`). Abstract base class for defining stylized boxes for UI elements.

| Configurable aspect (Godot property) | Type | Default | Bound at `style_box.cpp` |
|---|---|---|---|
| `content_margin_bottom` | float | `-1.0` | 134 |
| `content_margin_left` | float | `-1.0` | 131 |
| `content_margin_right` | float | `-1.0` | 133 |
| `content_margin_top` | float | `-1.0` | 132 |

Operations (Godot methods, 13): `_draw(to_canvas_item, rect) virtual required const`, `_get_draw_rect(rect) virtual const`, `_get_minimum_size() virtual const`, `_test_mask(point, rect) virtual const`, `draw(canvas_item, rect) const`, `get_content_margin(margin) const`, `get_current_item_drawn() const`, `get_margin(margin) const`, `get_minimum_size() const`, `get_offset() const`, `set_content_margin(margin, offset)`, `set_content_margin_all(offset)`, `test_mask(point, rect) const`.

Model: four `content_margin[side]` floats, default `-1` meaning "unset" (`scene/resources/style_box.cpp:142-146`).
Each concrete subclass supplies a "style margin" per side via the protected virtual `get_style_margin(side)`
(base returns 0; `scene/resources/style_box.h:47`).

| Operation | Exact semantics | Cite |
|---|---|---|
| `get_margin(side)` | `content_margin[side] < 0` ? `get_style_margin(side)` : `content_margin[side]`. Bad side -> error, returns 0. | `scene/resources/style_box.cpp:79-87` |
| `get_minimum_size()` | `(margin_L + margin_R, margin_T + margin_B)`, then each axis is maxed with the script `_get_minimum_size()` result (default `(0,0)`). | `scene/resources/style_box.cpp:36-49` |
| `get_offset()` | `(margin_L, margin_T)` -- where content starts inside the box. | `scene/resources/style_box.cpp:89-91` |
| `set_content_margin(side, v)` / `_all(v)` / `_individual(l,t,r,b)` | store, no clamping, no equality check; always emit `changed`. Bad side -> error, no change. | `scene/resources/style_box.cpp:51-71` |
| `draw(canvas_item, rect)` | base calls script `_draw`; subclasses override in C++. | `scene/resources/style_box.cpp:93-95` |
| `get_draw_rect(rect)` | script `_get_draw_rect` result if implemented, else `rect` unchanged. The rect actually painted (includes expand margins / shadow), used by callers that need the visual extent, e.g. flipped tab drawing. | `scene/resources/style_box.cpp:97-103`, `scene/gui/tab_bar.cpp:674`, `scene/gui/foldable_container.cpp:557` |
| `test_mask(point, rect)` | script `_test_mask` result, default `true`. No C++ subclass overrides it and nothing in `scene/` calls it. | `scene/resources/style_box.cpp:109-113` |
| `get_current_item_drawn()` | the CanvasItem currently inside its draw callback, else null (test: null on a fresh box). | `scene/resources/style_box.cpp:105-107`, `tests/scene/test_style_box_empty.cpp:39-44` |

Events: only the inherited Resource `changed`. Every setter of every StyleBox subclass emits it synchronously
(some skip when the value is equal, noted per class). A Theme holding the box re-emits it as its own `changed`
(see 12.1), which is how a restyled box repaints every Control using it.

Inspector hints (configurable range): content margins `-1..2048` px (`scene/resources/style_box.cpp:131-134`).

Incidental: the "style margin" virtual and the `-1` sentinel are the mechanism; the behaviour is "explicit content
margin overrides the box's intrinsic margin (border width / texture margin / half line thickness / 0)".

### 12.5 StyleBoxEmpty

Role: `StyleBoxEmpty : StyleBox`; draws nothing, intrinsic margins are 0 (`scene/resources/style_box.h:75-81`).
Used as the "no background" value (e.g. focus boxes of many controls, see 12.3). Behaviour is entirely the base
content-margin model.

**Coverage reference — Godot `StyleBoxEmpty`** (declared `scene/resources/style_box.h:75` (`: StyleBox`); reference `doc/classes/StyleBoxEmpty.xml`). An empty  (does not display anything).

Oracle `tests/scene/test_style_box_empty.cpp`:
- `:39-44` constructor: `get_offset() == (0,0)`, `get_current_item_drawn() == null`.
- `:46-98` content margins: set L,T,R,B = 2,3,4,5 reads back (`:49-59`); `set_content_margin_all(10)` (`:61-68`);
  `get_margin` with L=-1, R=-2 returns 0 (negative = unset -> style margin 0), T=3, B=4 return as set (`:70-84`);
  `set_content_margin_individual(-1,2,5,15)` -> `get_minimum_size() == (5,17)` (`:86-90`);
  `set_content_margin_individual(-3,5,1,2)` -> `get_offset() == (0,5)` (`:92-97`).

### 12.6 StyleBoxFlat

Role: `StyleBoxFlat : StyleBox`, a procedurally generated rounded rectangle with per-side borders, per-corner
radii, skew, drop shadow and analytic anti-aliasing, emitted as ONE coloured triangle list (no texture)
(`scene/resources/style_box_flat.h:35-112`, `scene/resources/style_box_flat.cpp:459-647`). This is the
workhorse of the default theme (every default panel/button/field box, 12.3).

**Coverage reference — Godot `StyleBoxFlat`** (declared `scene/resources/style_box_flat.h:35` (`: StyleBox`); binds `scene/resources/style_box_flat.cpp:649`; reference `doc/classes/StyleBoxFlat.xml`). A customizable  that doesn't use a texture.

| Configurable aspect (Godot property) | Type | Default | Bound at `style_box_flat.cpp` |
|---|---|---|---|
| `anti_aliasing` | bool | `true` | 734 |
| `anti_aliasing_size` | float | `1.0` | 735 |
| `bg_color` | Color | `Color(0.6, 0.6, 0.6, 1)` | 698 |
| `border_blend` | bool | `false` | 712 |
| `border_color` | Color | `Color(0.8, 0.8, 0.8, 1)` | 710 |
| `border_width_bottom` | int | `0` | 707 |
| `border_width_left` | int | `0` | 704 |
| `border_width_right` | int | `0` | 706 |
| `border_width_top` | int | `0` | 705 |
| `corner_detail` | int | `8` | 720 |
| `corner_radius_bottom_left` | int | `0` | 718 |
| `corner_radius_bottom_right` | int | `0` | 717 |
| `corner_radius_top_left` | int | `0` | 715 |
| `corner_radius_top_right` | int | `0` | 716 |
| `draw_center` | bool | `true` | 700 |
| `expand_margin_bottom` | float | `0.0` | 726 |
| `expand_margin_left` | float | `0.0` | 723 |
| `expand_margin_right` | float | `0.0` | 725 |
| `expand_margin_top` | float | `0.0` | 724 |
| `shadow_color` | Color | `Color(0, 0, 0, 0.6)` | 729 |
| `shadow_offset` | Vector2 | `Vector2(0, 0)` | 731 |
| `shadow_size` | int | `0` | 730 |
| `skew` | Vector2 | `Vector2(0, 0)` | 701 |

Operations (Godot methods, 10): `get_border_width(margin) const`, `get_border_width_min() const`, `get_corner_radius(corner) const`, `get_expand_margin(margin) const`, `set_border_width(margin, width)`, `set_border_width_all(width)`, `set_corner_radius(corner, radius)`, `set_corner_radius_all(radius)`, `set_expand_margin(margin, size)`, `set_expand_margin_all(size)`.

#### 12.6.1 State, setters, margins

- Fields: `bg_color (0.6,0.6,0.6,1)`, `shadow_color (0,0,0,0.6)`, `border_color (0.8,0.8,0.8,1)`,
  `border_width[4]`, `expand_margin[4]`, `corner_radius[4]` all 0, `draw_center=true`, `border_blend=false`,
  `skew=(0,0)`, `anti_aliasing=true`, `corner_detail=8`, `shadow_size=0`, `shadow_offset=(0,0)`,
  `anti_aliasing_size=1` (`scene/resources/style_box_flat.h:38-54`).
- Index order: sides `LEFT=0, TOP=1, RIGHT=2, BOTTOM=3`; corners `TOP_LEFT=0, TOP_RIGHT=1, BOTTOM_RIGHT=2,
  BOTTOM_LEFT=3` (`set_corner_radius_individual(tl,tr,br,bl)`, `scene/resources/style_box_flat.cpp:118-125`).
- All setters store and emit `changed` with no equality check (`scene/resources/style_box_flat.cpp:54-229`).
  Clamping: `corner_detail` to `[1,20]` (`:133`), `anti_aliasing_size` to `[0.01,10]` (`:223`). Border widths,
  corner radii, shadow size are `int` (truncated); no lower clamp in code (inspector hint `0..100, or_greater`,
  `:704-730`). `set_anti_aliased` also notifies property-list change (editor hides `anti_aliasing_size` when off,
  `:45-52`, `:212-216`).
- `get_border_width_min()` = min of the 4 widths (`:80-82`).
- Intrinsic margin = `border_width[side]` (`:40-43`), so with unset content margins the minimum size is
  `(bw_L + bw_R, bw_T + bw_B)` and content is inset by the borders.
- `get_draw_rect(rect)`: `rect` grown by the four expand margins; if `shadow_size > 0`, merged with that rect grown
  by `shadow_size` and moved by `shadow_offset` (`:447-457`). The AA feather (up to `aa/2` outside) is not
  included.
- No `test_mask` override: hit testing ignores rounded corners (`scene/resources/style_box.cpp:109-113`).

#### 12.6.2 Draw algorithm (`draw`, `scene/resources/style_box_flat.cpp:459-647`)

Notation: `aa = anti_aliasing_size`, `D = corner_detail`, rect helpers: `grow_individual(l,t,r,b)` moves each
edge outward by the given amount; `grow_side(s, d)` one edge.

1. `draw_border = any border_width > 0`; `draw_shadow = shadow_size > 0`. If none of border, `draw_center`,
   shadow: draw nothing (`:460-464`).
2. `style_rect = rect.grow_individual(expand L,T,R,B)`; if its width or height is approximately zero: draw
   nothing (`:466-469`).
3. `aa_on = (any corner_radius > 0 || skew not ~zero) && anti_aliasing` (`:471-474`) -- sharp, unskewed boxes are
   never anti-aliased (pixel-exact edges). `blend_on = border_blend && draw_border` (`:476`).
4. Colours (`:478-480`): `border_alpha = border_color with a=0`; `border_blend_col = draw_center ? bg_color :
   border_alpha`; `border_inner = blend_on ? border_blend_col : border_color`.
5. Border clamping (`:483-487`), with `adapt(a, b, out, values, total, max_a, max_b)`:
   `factor = min(1, total/(v_a+v_b))`; `out[a] = min(v_a*factor, max_a, out[a])`; same for b (`:439-445`); `out`
   starts at `1e6`. Borders: `adapt(TOP,BOTTOM, total=h, max=h,h)`, `adapt(LEFT,RIGHT, total=w, max=w,w)` with
   `w,h = max(style_rect.size, 0)`. Opposite borders that do not fit are scaled down proportionally.
6. Radius clamping (`:490-494`), each corner ends as the min over its two adaptations:
   `adapt(TR,BR, h, h-bB, h-bT)`, `adapt(TL,BL, h, h-bB, h-bT)`, `adapt(TL,TR, w, w-bR, w-bL)`,
   `adapt(BL,BR, w, w-bR, w-bL)` (b* = adapted borders). Adjacent radii are scaled down proportionally so they
   never exceed the side length.
7. `infill_rect = style_rect` shrunk by adapted borders (`:496`). `border_style_rect = style_rect`.
8. AA width (`:500-512`): `aa_s = aa / oversampling` of the item being drawn (0 treated as 1) when `aa_on`, else
   `1`. Purpose: keep the feather one *physical* pixel wide under 2D scaling. If `aa_on`, every side with
   `border_width > 0` moves `border_style_rect` inward by `aa_s` (`:514-520`).
9. Geometry is appended in this order into one vertex/colour/index list (later geometry drawn over earlier):

| # | Condition | Primitive (`draw_rounded_rectangle` args: radius-ref rect, ring/outer rect, inner rect, inner colour, outer colour, filled?) | Cite |
|---|---|---|---|
| a | shadow | ring: ref=`S`, outer=`style_rect.grow(shadow_size)+offset`, inner=`S`, `shadow_color` -> `shadow_color` with a=0 (`S = style_rect + shadow_offset`) | `:528-538` |
| b | shadow && draw_center | filled: ref=`S`, rect=`S`, `shadow_color` | `:540-543` |
| c | border && !aa_on | ring: ref=`border_style_rect`, outer=`border_style_rect`, inner=`infill_rect`, `border_inner` -> `border_color` | `:547-550` |
| d | draw_center && (!aa_on \|\| blend_on) | filled: ref=`border_style_rect`, rect=`infill_rect`, `bg_color` | `:553-556` |
| e | aa_on && draw_center && !blend_on | filled: rect=`fill_col`, `bg_color` | `:594-598` |
| f | aa_on && draw_center && (!blend_on \|\| !border) | ring: outer=`fill_tr`, inner=`fill_col`, `bg_color` -> `bg_color` a=0 | `:599-604` |
| g | aa_on && border | ring: outer=`out_col`, inner=`blend_on ? infill_rect : in_col`, `border_inner` -> `border_color` | `:621-623` |
| h | aa_on && border && !blend_on | ring: outer=`in_col`, inner=`in_tr`, `border_blend_col` (inner) -> `border_color` (outer) | `:624-628` |
| i | aa_on && border | ring: outer=`out_tr`, inner=`out_col`, `border_color` -> `border_color` a=0 | `:629-631` |

   AA rects (`:559-619`), per side: if `draw_border`, a side with `border_width>0` gets `bw=aa_s, fw=0`, a side
   without border gets `bw=0, fw=aa_s`; if no border at all, every side `fw=aa_s`. Then
   `fill_tr = infill_rect.grow(fw/2)`, `fill_col = fill_tr.grow(-fw)` (= infill shrunk by fw/2);
   `in_col = infill_rect.grow(bw/2)`, `in_tr = in_col.grow(-bw)`; `out_tr = style_rect.grow(bw/2)`,
   `out_col = border_style_rect.grow(bw/2)` (all per side). All AA primitives (e..i) use `border_style_rect` as
   the radius reference rect. Net effect: each edge gets a feather of width `aa_s` centred on the geometric edge,
   colour fading to the same RGB with alpha 0.
10. UVs (`:636-642`): `uv_rect = style_rect.grow(aa_on ? aa_s : 0)`, `uv = (v - uv_rect.pos)/uv_rect.size` for
    every vertex (only matters for custom canvas shaders).
11. One `canvas_item_add_triangle_array(indices, verts, colors, uvs)` call, no texture (`:645-646`).

#### 12.6.3 Rounded-rectangle primitive (`draw_rounded_rectangle`, `scene/resources/style_box_flat.cpp:316-437`)

Inputs: `ref` (style rect used to derive radii), `radius[4]` (the clamped radii from step 6), `ring_rect` (outer
contour), `inner_rect` (inner contour), colours, `D`, `skew`, `is_filled`.

1. `Dc = (any radius > 0) ? D : 1` (`:319`). A ring emits `(Dc+1)*8` vertices, a filled shape `(Dc+1)*4`
   (`:359`).
2. Contour radii (`set_inner_corner_radius`, `:231-241`): with `l = c.x - ref.x`, `t = c.y - ref.y`,
   `r = ref.w - c.w - l`, `b = ref.h - c.h - t` for contour `c`:
   `rTL = max(radius0 - min(t,l), 0)`, `rTR = max(radius1 - min(t,r), 0)`, `rBR = max(radius2 - min(b,r), 0)`,
   `rBL = max(radius3 - min(b,l), 0)`. A contour larger than `ref` (negative l/t/r/b, e.g. shadow or AA outer
   ring) therefore gets *larger* radii (concentric arcs).
3. Corner scale (`set_corner_scale`, `:243-314`) keeps an inner contour's arcs from overlapping when borders are
   thick. Per contour, with l,t,r,b as above and its radii `r_i`:
   - `overflow[LEFT] = max(0, (r_TL + r_BL) - c.h)`, `overflow[TOP] = max(0, (r_TL + r_TR) - c.w)`,
     `overflow[RIGHT] = max(0, (r_TR + r_BR) - c.h)`, `overflow[BOTTOM] = max(0, (r_BL + r_BR) - c.w)`.
   - `ratio[LEFT] = l/(l+r)`, `ratio[RIGHT] = r/(l+r)`, `ratio[TOP] = t/(t+b)`, `ratio[BOTTOM] = b/(t+b)` (0 when
     the sum is 0).
   - reduction (x,y): `TL = (ovTOP*ratioL, ovLEFT*ratioT)`, `TR = (ovTOP*ratioR, ovRIGHT*ratioT)`,
     `BR = (ovBOTTOM*ratioR, ovRIGHT*ratioB)`, `BL = (ovBOTTOM*ratioL, ovLEFT*ratioB)`.
   - `p_i = (r_i, r_i)`; `left_i = max(0, red_i - p_i)` (per component);
     `dist_i = max(0, p_i - red_i - left_{i-1} - left_{i+1})` (indices mod 4);
     `unshr_i = max(0, left_{i+1} + left_{i-1} - dist_i)`; `scale_i = dist_i / max(p_i - unshr_i, FLT_EPSILON)`.
   The arc of corner i is an ellipse with semi-axes `r_i*scale_i.x`, `r_i*scale_i.y`.
4. Arc centres (`:330-348`): `TL = c.pos + r0*s0`, `TR = (c.right - r1*s1.x, c.top + r1*s1.y)`,
   `BR = c.end - r2*s2`, `BL = (c.left + r3*s3.x, c.bottom - r3*s3.y)`.
5. Vertex generation (`:366-395`): for corner `k = 0..3` (TL, TR, BR, BL) and `d = 0..Dc`:
   angle `= (k + d/Dc) * pi/2 + pi` (TL sweeps from its left point to its top point, i.e. clockwise in y-down
   space). Point `= centre_k + (r_k*cos*scale_k.x, r_k*sin*scale_k.y)`. Skew is applied per vertex with the
   unskewed coords: `x' = x - skew.x*(y - ref_centre.y)`, `y' = y - skew.y*(x - ref_centre.x)` (centre of the `ref`
   rect). Index `n = (Dc+1)*k + d`; for a ring the inner point goes to `2n` (inner colour) and the outer point to
   `2n+1` (outer colour); for a filled shape the (inner-contour) point goes to `n` with the inner colour.
6. Indices: ring of `N` vertices -> `N` triangles `(i, i+2, i+1) mod N` (`:401-411`). Filled -> `N/2 - 1` vertical
   stripes, each `(i, last-i-1, i+1)` and `(i, last-i, last-i-1)` with `last = N-1` (`:414-435`).

Consequences worth testing: with all radii 0 a ring is 8 vertices / 8 triangles, a fill 4 vertices / 2 triangles;
`corner_detail` only matters if some radius > 0; a shadow is a gradient ring from `shadow_color` at the box edge
to transparent at `shadow_size` outside (no blur kernel), plus a solid interior only when `draw_center`.

Oracles: no unit test covers StyleBoxFlat drawing or setters; `tests/scene/test_theme.cpp:53` only instantiates
one as a theme value. Vertex-exact reproduction must be validated against this algorithm directly (golden
vertex lists generated from the formulas above).

### 12.7 StyleBoxTexture

Role: `StyleBoxTexture : StyleBox`, a nine-patch (9-slice) of a texture region
(`scene/resources/style_box_texture.h:36-91`).

**Coverage reference — Godot `StyleBoxTexture`** (declared `scene/resources/style_box_texture.h:36` (`: StyleBox`); binds `scene/resources/style_box_texture.cpp:187`; reference `doc/classes/StyleBoxTexture.xml`). A texture-based nine-patch .

| Configurable aspect (Godot property) | Type | Default | Bound at `style_box_texture.cpp` |
|---|---|---|---|
| `axis_stretch_horizontal` | StyleBoxTexture.AxisStretchMode | `0` | 229 |
| `axis_stretch_vertical` | StyleBoxTexture.AxisStretchMode | `0` | 230 |
| `draw_center` | bool | `true` | 237 |
| `expand_margin_bottom` | float | `0.0` | 226 |
| `expand_margin_left` | float | `0.0` | 223 |
| `expand_margin_right` | float | `0.0` | 225 |
| `expand_margin_top` | float | `0.0` | 224 |
| `modulate_color` | Color | `Color(1, 1, 1, 1)` | 236 |
| `region_rect` | Rect2 | `Rect2(0, 0, 0, 0)` | 233 |
| `texture` | Texture2D | — | 214 |
| `texture_margin_bottom` | float | `0.0` | 220 |
| `texture_margin_left` | float | `0.0` | 217 |
| `texture_margin_right` | float | `0.0` | 219 |
| `texture_margin_top` | float | `0.0` | 218 |

Enumerated options:
- `AxisStretchMode`: `AXIS_STRETCH_MODE_STRETCH`=0, `AXIS_STRETCH_MODE_TILE`=1, `AXIS_STRETCH_MODE_TILE_FIT`=2

Operations (Godot methods, 6): `get_expand_margin(margin) const`, `get_texture_margin(margin) const`, `set_expand_margin(margin, size)`, `set_expand_margin_all(size)`, `set_texture_margin(margin, size)`, `set_texture_margin_all(size)`.

- Intrinsic margin = `texture_margin[side]` (`scene/resources/style_box_texture.cpp:36-40`): unset content margins
  fall back to the slice margins, so content sits inside the frame.
- Setters emit `changed`; `set_texture`, `set_region_rect`, `set_modulate` return early when the value is equal
  (`:42-48`, `:108-115`, `:150-156`); margin/draw_center/stretch setters always emit. Stretch mode out of
  `[0,2]` -> error, unchanged (`:130-144`). The box does not listen to its texture's own `changed`.
- `get_draw_rect(rect)` = rect grown by expand margins (`:162-164`).
- `draw(ci, rect)` (`:166-185`): nothing if no texture. `(rect, src) = texture.get_rect_region(rect, region_rect)`
  (identity for plain textures, `scene/resources/texture.cpp:110-114`; AtlasTexture remaps into its atlas,
  `scene/resources/atlas_texture.cpp:196-` -- the return value is ignored). Rect grown by expand margins
  (`:176-179`). Emits one nine-patch command: dest rect, source rect, texture, top-left margins `(tm_L, tm_T)`,
  bottom-right `(tm_R, tm_B)`, the two axis modes, `draw_center`, `modulate_color` (`:181-184`;
  `servers/rendering/renderer_canvas_cull.cpp:1708-1727`).

Nine-patch mapping (what a self-rendered implementation must produce; GPU path
`servers/rendering/renderer_rd/shaders/canvas.glsl:435-470`, `:583-596`):
- Source rect `Rect2()` (all zero) means the whole texture (`servers/rendering/renderer_rd/renderer_canvas_render_rd.cpp:2567-2576`).
- Per axis, for destination offset `p` in `[0, Ddst)`, source size `T` (pixels), margins `mb`, `me` (source pixels,
  drawn 1:1, never scaled): `p < mb` -> `src = p`; else `p >= Ddst - me` -> `src = T - (Ddst - p)`; else centre band:
  - STRETCH (0): `src = mb + (p - mb)/(Ddst - mb - me) * (T - mb - me)`.
  - TILE (1): `src = mb + mod(p - mb, T - mb - me)` (tiles start at the begin margin; last tile clipped).
  - TILE_FIT (2): `n = max(1, floor((Ddst-mb-me)/max(T-mb-me, 1e-7) + 0.5))`;
    `src = mb + mod((p-mb)/(Ddst-mb-me) * n, 1) * (T - mb - me)` (whole number of tiles, each stretched).
- If the destination is smaller than `mb + me`, the begin rule wins for `p < mb` (corners overlap/crop).
- `draw_center = false` hides only pixels in the centre band of *both* axes (edges still drawn)
  (`canvas.glsl:443`, `:585-592`).
- Final colour = texel * `modulate_color` * item modulate (`renderer_canvas_render_rd.cpp:2578`).

Oracle `tests/scene/test_style_box_texture.cpp`: defaults (`:39-59`: stretch/stretch, draw_center true, expand 0,
modulate `(1,1,1,1)`, region `Rect2(0,0,0,0)`, null texture, texture margins 0); texture get/set (`:61-67`);
texture margins single/all/individual `(3,4,5,6)` (`:69-101`); expand margins same pattern (`:103-135`); region
`(1,1,1,1)` (`:137-142`); draw_center (`:144-149`); stretch modes round-trip (`:151-175`); modulate (`:177-182`);
`set_expand_margin_all(5)` -> `get_draw_rect(Rect2(0,0,1,1)) == Rect2(-5,-5,11,11)` (`:184-189`). No drawing test.

### 12.8 StyleBoxLine

Role: `StyleBoxLine : StyleBox`, a solid axis-aligned bar used for separators and some highlights
(`scene/resources/style_box_line.h:35-64`).

**Coverage reference — Godot `StyleBoxLine`** (declared `scene/resources/style_box_line.h:35` (`: StyleBox`); binds `scene/resources/style_box_line.cpp:112`; reference `doc/classes/StyleBoxLine.xml`). A  that displays a single line of a given color and thickness.

| Configurable aspect (Godot property) | Type | Default | Bound at `style_box_line.cpp` |
|---|---|---|---|
| `color` | Color | `Color(0, 0, 0, 1)` | 124 |
| `grow_begin` | float | `1.0` | 125 |
| `grow_end` | float | `1.0` | 126 |
| `thickness` | int | `1` | 127 |
| `vertical` | bool | `false` | 128 |

- Intrinsic margin: horizontal -> top/bottom = `thickness/2` (float), left/right 0; vertical -> left/right =
  `thickness/2`, top/bottom 0 (`scene/resources/style_box_line.cpp:36-48`). Minimum size of a default line is
  `(0, 1)`.
- Setters always emit `changed`, no clamping (`:50-93`); hints: thickness `0..100`, grow `-300..300` (`:125-127`).
  Default `color = Color()` = opaque black (`tests/scene/test_style_box_line.cpp:42`).
- `draw(ci, rect)` (`:95-110`): `r = Rect2i(rect)` -- position and size each truncated toward zero
  (`core/math/rect2.cpp:293-295`, `core/math/vector2.cpp:223-225`). Horizontal: `r.x -= grow_begin`,
  `r.w += grow_begin + grow_end`, `r.h = thickness`; vertical: same on y/h and `r.w = thickness` (int
  compound-assignment truncates the result). One solid rect `canvas_item_add_rect(r, color)`.
  **The bar sits at the top (horizontal) or left (vertical) edge of the given rect, not centred**; callers
  (separators) position the rect themselves. `grow_*` extend the bar beyond the rect ends (default 1 px each).

Oracle `tests/scene/test_style_box_line.cpp`: defaults colour `(0,0,0,1)`, thickness 1, horizontal, grow 1/1
(`:39-47`); colour (`:49-55`); thickness 5 (`:57-62`); vertical (`:64-69`, duplicated `:71-76`); grow 3.5
(`:78-91`). No drawing test.

### 12.A Coverage reference blocks

**Coverage reference — Godot `Theme`** (declared `scene/resources/theme.h:38` (`: Resource`); binds `scene/resources/theme.cpp:1833`; reference `doc/classes/Theme.xml`). A resource used for styling/skinning s and s.

| Configurable aspect (Godot property) | Type | Default | Bound at `theme.cpp` |
|---|---|---|---|
| `default_base_scale` | float | `0.0` | 1916 |
| `default_font` | Font | — | 1917 |
| `default_font_size` | int | `-1` | 1918 |

Enumerated options:
- `DataType`: `DATA_TYPE_COLOR`=0, `DATA_TYPE_CONSTANT`=1, `DATA_TYPE_FONT`=2, `DATA_TYPE_FONT_SIZE`=3, `DATA_TYPE_ICON`=4, `DATA_TYPE_STYLEBOX`=5, `DATA_TYPE_MAX`=6

Operations (Godot methods, 63): `add_type(theme_type)`, `clear()`, `clear_color(name, theme_type)`, `clear_constant(name, theme_type)`, `clear_font(name, theme_type)`, `clear_font_size(name, theme_type)`, `clear_icon(name, theme_type)`, `clear_stylebox(name, theme_type)`, `clear_theme_item(data_type, name, theme_type)`, `clear_type_variation(theme_type)`, `get_color(name, theme_type) const`, `get_color_list(theme_type) const`, `get_color_type_list() const`, `get_constant(name, theme_type) const`, `get_constant_list(theme_type) const`, `get_constant_type_list() const`, `get_font(name, theme_type) const`, `get_font_list(theme_type) const`, `get_font_size(name, theme_type) const`, `get_font_size_list(theme_type) const`, `get_font_size_type_list() const`, `get_font_type_list() const`, `get_icon(name, theme_type) const`, `get_icon_list(theme_type) const`, `get_icon_type_list() const`, `get_stylebox(name, theme_type) const`, `get_stylebox_list(theme_type) const`, `get_stylebox_type_list() const`, `get_theme_item(data_type, name, theme_type) const`, `get_theme_item_list(data_type, theme_type) const`, `get_theme_item_type_list(data_type) const`, `get_type_list() const`, `get_type_variation_base(theme_type) const`, `get_type_variation_list(base_type) const`, `has_color(name, theme_type) const`, `has_constant(name, theme_type) const`, `has_default_base_scale() const`, `has_default_font() const`, `has_default_font_size() const`, `has_font(name, theme_type) const`, `has_font_size(name, theme_type) const`, `has_icon(name, theme_type) const`, `has_stylebox(name, theme_type) const`, `has_theme_item(data_type, name, theme_type) const`, `is_type_variation(theme_type, base_type) const`, `merge_with(other)`, `remove_type(theme_type)`, `rename_color(old_name, name, theme_type)`, `rename_constant(old_name, name, theme_type)`, `rename_font(old_name, name, theme_type)`, `rename_font_size(old_name, name, theme_type)`, `rename_icon(old_name, name, theme_type)`, `rename_stylebox(old_name, name, theme_type)`, `rename_theme_item(data_type, old_name, name, theme_type)`, `rename_type(old_theme_type, theme_type)`, `set_color(name, theme_type, color)`, `set_constant(name, theme_type, constant)`, `set_font(name, theme_type, font)`, `set_font_size(name, theme_type, font_size)`, `set_icon(name, theme_type, texture)`, `set_stylebox(name, theme_type, texture)`, `set_theme_item(data_type, name, theme_type, value)`, `set_type_variation(theme_type, base_type)`.

**Coverage reference — Godot `ThemeDB`** (declared `scene/theme/theme_db.h:71` (`: Object`); binds `scene/theme/theme_db.cpp:419`; reference `doc/classes/ThemeDB.xml`). A singleton that provides access to static information about  resources used by the engine and by your project.

| Configurable aspect (Godot property) | Type | Default | Bound at `theme_db.cpp` |
|---|---|---|---|
| `fallback_base_scale` | float | `1.0` | 435 |
| `fallback_font` | Font | — | 436 |
| `fallback_font_size` | int | `16` | 437 |
| `fallback_icon` | Texture2D | — | 438 |
| `fallback_stylebox` | StyleBox | — | 439 |

Events (Godot signals; see the prose for firing rules): `fallback_changed()` (theme_db.cpp:441).

Operations (Godot methods, 2): `get_default_theme()`, `get_project_theme()`.

## 13. Fonts, text layout and the TextServer

Paths are relative to the Godot root. `adv` = `modules/text_server_adv/text_server_adv.cpp`, `fb` =
`modules/text_server_fb/text_server_fb.cpp`, `ts` = `servers/text/text_server.cpp`, `tsh` = `servers/text/text_server.h`.

**Framing.** Everything in this section is a *service* the UI consumes; none of it is a Control. What luna must
reproduce is the observable text behaviour: which glyphs come out for a string + font stack + size, where lines
break, where carets/selection rectangles sit, how justification/ellipsis behave, and the pixel output of glyph
drawing. Incidental Godot design: the RID-handle server API (`TextServer` as a swappable `RefCounted` with
~244 virtuals), `TextServerManager` hot-swapping, `Font` as a `Resource` subclass tree, LRU caches of
`TextLine`/`TextParagraph` objects inside `Font`, and the editor import pipeline. luna can collapse this into
plain Rust structs (font stack → shaper → line layout) as long as the outputs below match.

Events in this area are few: `Resource::changed` emitted by every `Font` when its RID set is invalidated
(`scene/resources/font.cpp:132-140`), and `TextServerManager.interface_added/removed` (`ts:58-59`). There is no
user input here; all "events" are programmatic.

### 13.1 TextServer, TextServerManager and capability flags

**Coverage reference — Godot `TextServerManager`** (declared `servers/text/text_server.h:668` (`: Object`); binds `servers/text/text_server.cpp:47`; reference `doc/classes/TextServerManager.xml`). A singleton for managing  implementations.

Events (Godot signals; see the prose for firing rules): `interface_added(interface_name: StringName)` (text_server.cpp:58); `interface_removed(interface_name: StringName)` (text_server.cpp:59).

Operations (Godot methods, 8): `add_interface(interface)`, `find_interface(name) const`, `get_interface(idx) const`, `get_interface_count() const`, `get_interfaces() const`, `get_primary_interface() const`, `remove_interface(interface)`, `set_primary_interface(index)`.

**Coverage reference — Godot `TextServer`** (declared `servers/text/text_server.h:47` (`: RefCounted`); binds `servers/text/text_server.cpp:200`; reference `doc/classes/TextServer.xml`). A server interface for font management and text rendering.

Enumerated options:
- `FontAntialiasing`: `FONT_ANTIALIASING_NONE`=0, `FONT_ANTIALIASING_GRAY`=1, `FONT_ANTIALIASING_LCD`=2
- `FontLCDSubpixelLayout`: `FONT_LCD_SUBPIXEL_LAYOUT_NONE`=0, `FONT_LCD_SUBPIXEL_LAYOUT_HRGB`=1, `FONT_LCD_SUBPIXEL_LAYOUT_HBGR`=2, `FONT_LCD_SUBPIXEL_LAYOUT_VRGB`=3, `FONT_LCD_SUBPIXEL_LAYOUT_VBGR`=4, `FONT_LCD_SUBPIXEL_LAYOUT_MAX`=5
- `Direction`: `DIRECTION_AUTO`=0, `DIRECTION_LTR`=1, `DIRECTION_RTL`=2, `DIRECTION_INHERITED`=3
- `Orientation`: `ORIENTATION_HORIZONTAL`=0, `ORIENTATION_VERTICAL`=1
- `JustificationFlag` (bitfield): `JUSTIFICATION_NONE`=0, `JUSTIFICATION_KASHIDA`=1, `JUSTIFICATION_WORD_BOUND`=2, `JUSTIFICATION_TRIM_EDGE_SPACES`=4, `JUSTIFICATION_AFTER_LAST_TAB`=8, `JUSTIFICATION_CONSTRAIN_ELLIPSIS`=16, `JUSTIFICATION_SKIP_LAST_LINE`=32, `JUSTIFICATION_SKIP_LAST_LINE_WITH_VISIBLE_CHARS`=64, `JUSTIFICATION_DO_NOT_SKIP_SINGLE_LINE`=128
- `AutowrapMode`: `AUTOWRAP_OFF`=0, `AUTOWRAP_ARBITRARY`=1, `AUTOWRAP_WORD`=2, `AUTOWRAP_WORD_SMART`=3
- `LineBreakFlag` (bitfield): `BREAK_NONE`=0, `BREAK_MANDATORY`=1, `BREAK_WORD_BOUND`=2, `BREAK_GRAPHEME_BOUND`=4, `BREAK_ADAPTIVE`=8, `BREAK_TRIM_EDGE_SPACES`=16, `BREAK_TRIM_INDENT`=32, `BREAK_TRIM_START_EDGE_SPACES`=64, `BREAK_TRIM_END_EDGE_SPACES`=128
- `VisibleCharactersBehavior`: `VC_CHARS_BEFORE_SHAPING`=0, `VC_CHARS_AFTER_SHAPING`=1, `VC_GLYPHS_AUTO`=2, `VC_GLYPHS_LTR`=3, `VC_GLYPHS_RTL`=4
- `OverrunBehavior`: `OVERRUN_NO_TRIMMING`=0, `OVERRUN_TRIM_CHAR`=1, `OVERRUN_TRIM_WORD`=2, `OVERRUN_TRIM_ELLIPSIS`=3, `OVERRUN_TRIM_WORD_ELLIPSIS`=4, `OVERRUN_TRIM_ELLIPSIS_FORCE`=5, `OVERRUN_TRIM_WORD_ELLIPSIS_FORCE`=6
- `TextOverrunFlag` (bitfield): `OVERRUN_NO_TRIM`=0, `OVERRUN_TRIM`=1, `OVERRUN_TRIM_WORD_ONLY`=2, `OVERRUN_ADD_ELLIPSIS`=4, `OVERRUN_ENFORCE_ELLIPSIS`=8, `OVERRUN_JUSTIFICATION_AWARE`=16, `OVERRUN_SHORT_STRING_ELLIPSIS`=32
- `GraphemeFlag` (bitfield): `GRAPHEME_IS_VALID`=1, `GRAPHEME_IS_RTL`=2, `GRAPHEME_IS_VIRTUAL`=4, `GRAPHEME_IS_SPACE`=8, `GRAPHEME_IS_BREAK_HARD`=16, `GRAPHEME_IS_BREAK_SOFT`=32, `GRAPHEME_IS_TAB`=64, `GRAPHEME_IS_ELONGATION`=128, `GRAPHEME_IS_PUNCTUATION`=256, `GRAPHEME_IS_UNDERSCORE`=512, `GRAPHEME_IS_CONNECTED`=1024, `GRAPHEME_IS_SAFE_TO_INSERT_TATWEEL`=2048, `GRAPHEME_IS_EMBEDDED_OBJECT`=4096, `GRAPHEME_IS_SOFT_HYPHEN`=8192
- `Hinting`: `HINTING_NONE`=0, `HINTING_LIGHT`=1, `HINTING_NORMAL`=2
- `SubpixelPositioning`: `SUBPIXEL_POSITIONING_DISABLED`=0, `SUBPIXEL_POSITIONING_AUTO`=1, `SUBPIXEL_POSITIONING_ONE_HALF`=2, `SUBPIXEL_POSITIONING_ONE_QUARTER`=3, `SUBPIXEL_POSITIONING_ONE_HALF_MAX_SIZE`=20, `SUBPIXEL_POSITIONING_ONE_QUARTER_MAX_SIZE`=16
- `Feature`: `FEATURE_SIMPLE_LAYOUT`=1, `FEATURE_BIDI_LAYOUT`=2, `FEATURE_VERTICAL_LAYOUT`=4, `FEATURE_SHAPING`=8, `FEATURE_KASHIDA_JUSTIFICATION`=16, `FEATURE_BREAK_ITERATORS`=32, `FEATURE_FONT_BITMAP`=64, `FEATURE_FONT_DYNAMIC`=128, `FEATURE_FONT_MSDF`=256, `FEATURE_FONT_SYSTEM`=512, `FEATURE_FONT_VARIABLE`=1024, `FEATURE_CONTEXT_SENSITIVE_CASE_CONVERSION`=2048, `FEATURE_USE_SUPPORT_DATA`=4096, `FEATURE_UNICODE_IDENTIFIERS`=8192, `FEATURE_UNICODE_SECURITY`=16384
- `ContourPointTag`: `CONTOUR_CURVE_TAG_ON`=1, `CONTOUR_CURVE_TAG_OFF_CONIC`=0, `CONTOUR_CURVE_TAG_OFF_CUBIC`=2
- `SpacingType`: `SPACING_GLYPH`=0, `SPACING_SPACE`=1, `SPACING_TOP`=2, `SPACING_BOTTOM`=3, `SPACING_MAX`=4
- `FontStyle` (bitfield): `FONT_BOLD`=1, `FONT_ITALIC`=2, `FONT_FIXED_WIDTH`=4
- `StructuredTextParser`: `STRUCTURED_TEXT_DEFAULT`=0, `STRUCTURED_TEXT_URI`=1, `STRUCTURED_TEXT_FILE`=2, `STRUCTURED_TEXT_EMAIL`=3, `STRUCTURED_TEXT_LIST`=4, `STRUCTURED_TEXT_GDSCRIPT`=5, `STRUCTURED_TEXT_CUSTOM`=6
- `FixedSizeScaleMode`: `FIXED_SIZE_SCALE_DISABLE`=0, `FIXED_SIZE_SCALE_INTEGER_ONLY`=1, `FIXED_SIZE_SCALE_ENABLED`=2

Operations (Godot methods, 244): `create_font()`, `create_font_linked_variation(font_rid)`, `create_shaped_text(direction, orientation)`, `draw_hex_code_box(canvas, size, pos, index, color) const`, `font_clear_glyphs(font_rid, size)`, `font_clear_kerning_map(font_rid, size)`, `font_clear_size_cache(font_rid)`, `font_clear_system_fallback_cache()`, `font_clear_textures(font_rid, size)`, `font_draw_glyph(font_rid, canvas, size, pos, index, color, oversampling) const`, `font_draw_glyph_outline(font_rid, canvas, size, outline_size, pos, index, color, oversampling) const`, `font_get_antialiasing(font_rid) const`, `font_get_ascent(font_rid, size) const`, `font_get_baseline_offset(font_rid) const`, `font_get_char_from_glyph_index(font_rid, size, glyph_index) const`, `font_get_descent(font_rid, size) const`, `font_get_disable_embedded_bitmaps(font_rid) const`, `font_get_embolden(font_rid) const`, `font_get_face_count(font_rid) const`, `font_get_face_index(font_rid) const`, `font_get_fixed_size(font_rid) const`, `font_get_fixed_size_scale_mode(font_rid) const`, `font_get_generate_mipmaps(font_rid) const`, `font_get_global_oversampling() const`, `font_get_glyph_advance(font_rid, size, glyph) const`, `font_get_glyph_contours(font, size, index) const`, `font_get_glyph_index(font_rid, size, char, variation_selector) const`, `font_get_glyph_list(font_rid, size) const`, `font_get_glyph_offset(font_rid, size, glyph) const`, `font_get_glyph_size(font_rid, size, glyph) const`, `font_get_glyph_texture_idx(font_rid, size, glyph) const`, `font_get_glyph_texture_rid(font_rid, size, glyph) const`, `font_get_glyph_texture_size(font_rid, size, glyph) const`, `font_get_glyph_uv_rect(font_rid, size, glyph) const`, `font_get_hinting(font_rid) const`, `font_get_keep_rounding_remainders(font_rid) const`, `font_get_kerning(font_rid, size, glyph_pair) const`, `font_get_kerning_list(font_rid, size) const`, `font_get_language_support_override(font_rid, language)`, `font_get_language_support_overrides(font_rid)`, `font_get_msdf_pixel_range(font_rid) const`, `font_get_msdf_size(font_rid) const`, `font_get_name(font_rid) const`, `font_get_opentype_feature_overrides(font_rid) const`, `font_get_ot_name_strings(font_rid) const`, `font_get_oversampling(font_rid) const`, `font_get_palette_colors(font_rid, index) const`, `font_get_palette_count(font_rid) const`, `font_get_palette_custom_colors(font_rid) const`, `font_get_palette_name(font_rid, index) const`, `font_get_scale(font_rid, size) const`, `font_get_script_support_override(font_rid, script)`, `font_get_script_support_overrides(font_rid)`, `font_get_size_cache_info(font_rid) const`, `font_get_size_cache_list(font_rid) const`, `font_get_spacing(font_rid, spacing) const`, `font_get_stretch(font_rid) const`, `font_get_style(font_rid) const`, `font_get_style_name(font_rid) const`, `font_get_subpixel_positioning(font_rid) const`, `font_get_supported_chars(font_rid) const`, `font_get_supported_glyphs(font_rid) const`, `font_get_texture_count(font_rid, size) const`, `font_get_texture_image(font_rid, size, texture_index) const`, `font_get_texture_offsets(font_rid, size, texture_index) const`, `font_get_transform(font_rid) const`, `font_get_underline_position(font_rid, size) const`, `font_get_underline_thickness(font_rid, size) const`, `font_get_used_palette(font_rid) const`, `font_get_variation_coordinates(font_rid) const`, `font_get_weight(font_rid) const`, `font_has_char(font_rid, char) const`, `font_is_allow_system_fallback(font_rid) const`, `font_is_force_autohinter(font_rid) const`, `font_is_language_supported(font_rid, language) const`, `font_is_modulate_color_glyphs(font_rid) const`, `font_is_multichannel_signed_distance_field(font_rid) const`, `font_is_script_supported(font_rid, script) const`, `font_remove_glyph(font_rid, size, glyph)`, `font_remove_kerning(font_rid, size, glyph_pair)`, `font_remove_language_support_override(font_rid, language)`, `font_remove_script_support_override(font_rid, script)`, `font_remove_size_cache(font_rid, size)`, `font_remove_texture(font_rid, size, texture_index)`, `font_render_glyph(font_rid, size, index)`, `font_render_range(font_rid, size, start, end)`, `font_set_allow_system_fallback(font_rid, allow_system_fallback)`, `font_set_antialiasing(font_rid, antialiasing)`, `font_set_ascent(font_rid, size, ascent)`, `font_set_baseline_offset(font_rid, baseline_offset)`, `font_set_data(font_rid, data)`, `font_set_descent(font_rid, size, descent)`, `font_set_disable_embedded_bitmaps(font_rid, disable_embedded_bitmaps)`, `font_set_embolden(font_rid, strength)`, `font_set_face_index(font_rid, face_index)`, `font_set_fixed_size(font_rid, fixed_size)`, `font_set_fixed_size_scale_mode(font_rid, fixed_size_scale_mode)`, `font_set_force_autohinter(font_rid, force_autohinter)`, `font_set_generate_mipmaps(font_rid, generate_mipmaps)`, `font_set_global_oversampling(oversampling)`, `font_set_glyph_advance(font_rid, size, glyph, advance)`, `font_set_glyph_offset(font_rid, size, glyph, offset)`, `font_set_glyph_size(font_rid, size, glyph, gl_size)`, `font_set_glyph_texture_idx(font_rid, size, glyph, texture_idx)`, `font_set_glyph_uv_rect(font_rid, size, glyph, uv_rect)`, `font_set_hinting(font_rid, hinting)`, `font_set_keep_rounding_remainders(font_rid, keep_rounding_remainders)`, `font_set_kerning(font_rid, size, glyph_pair, kerning)`, `font_set_language_support_override(font_rid, language, supported)`, `font_set_modulate_color_glyphs(font_rid, modulate)`, `font_set_msdf_pixel_range(font_rid, msdf_pixel_range)`, `font_set_msdf_size(font_rid, msdf_size)`, `font_set_multichannel_signed_distance_field(font_rid, msdf)`, `font_set_name(font_rid, name)`, `font_set_opentype_feature_overrides(font_rid, overrides)`, `font_set_oversampling(font_rid, oversampling)`, `font_set_palette_custom_colors(font_rid, colors)`, `font_set_scale(font_rid, size, scale)`, `font_set_script_support_override(font_rid, script, supported)`, `font_set_spacing(font_rid, spacing, value)`, `font_set_stretch(font_rid, weight)`, `font_set_style(font_rid, style)`, `font_set_style_name(font_rid, name)`, `font_set_subpixel_positioning(font_rid, subpixel_positioning)`, `font_set_texture_image(font_rid, size, texture_index, image)`, `font_set_texture_offsets(font_rid, size, texture_index, offset)`, `font_set_transform(font_rid, transform)`, `font_set_underline_position(font_rid, size, underline_position)`, `font_set_underline_thickness(font_rid, size, underline_thickness)`, `font_set_used_palette(font_rid, index)`, `font_set_variation_coordinates(font_rid, variation_coordinates)`, `font_set_weight(font_rid, weight)`, `font_supported_feature_list(font_rid) const`, `font_supported_variation_list(font_rid) const`, `format_number(number, language) const`, `free_rid(rid)`, `get_features() const`, `get_hex_code_box_size(size, index) const`, `get_name() const`, `get_support_data() const`, `get_support_data_filename() const`, `get_support_data_info() const`, `has(rid)`, `has_feature(feature) const`, `is_confusable(string, dict) const`, `is_locale_right_to_left(locale) const`, `is_locale_using_support_data(locale) const`, `is_valid_identifier(string) const`, `is_valid_letter(unicode) const`, `load_support_data(filename)`, `name_to_tag(name) const`, `parse_number(number, language) const`, `parse_structured_text(parser_type, args, text) const`, `percent_sign(language) const`, `save_support_data(filename) const`, `shaped_get_run_count(shaped) const`, `shaped_get_run_direction(shaped, index) const`, `shaped_get_run_font_rid(shaped, index) const`, `shaped_get_run_font_size(shaped, index) const`, `shaped_get_run_glyph_range(shaped, index) const`, `shaped_get_run_language(shaped, index) const`, `shaped_get_run_object(shaped, index) const`, `shaped_get_run_range(shaped, index) const`, `shaped_get_run_text(shaped, index) const`, `shaped_get_span_count(shaped) const`, `shaped_get_span_embedded_object(shaped, index) const`, `shaped_get_span_meta(shaped, index) const`, `shaped_get_span_object(shaped, index) const`, `shaped_get_span_text(shaped, index) const`, `shaped_get_text(shaped) const`, `shaped_set_span_update_font(shaped, index, fonts, size, opentype_features)`, `shaped_text_add_object(shaped, key, size, inline_align, length, baseline)`, `shaped_text_add_string(shaped, text, fonts, size, opentype_features, language, meta)`, `shaped_text_clear(rid)`, `shaped_text_closest_character_pos(shaped, pos) const`, `shaped_text_draw(shaped, canvas, pos, clip_l, clip_r, color, oversampling) const`, `shaped_text_draw_outline(shaped, canvas, pos, clip_l, clip_r, outline_size, color, oversampling) const`, `shaped_text_duplicate(rid)`, `shaped_text_fit_to_width(shaped, width, justification_flags)`, `shaped_text_get_ascent(shaped) const`, `shaped_text_get_carets(shaped, position) const`, `shaped_text_get_character_breaks(shaped) const`, `shaped_text_get_custom_ellipsis(shaped) const`, `shaped_text_get_custom_punctuation(shaped) const`, `shaped_text_get_descent(shaped) const`, `shaped_text_get_direction(shaped) const`, `shaped_text_get_dominant_direction_in_range(shaped, start, end) const`, `shaped_text_get_ellipsis_glyph_count(shaped) const`, `shaped_text_get_ellipsis_glyphs(shaped) const`, `shaped_text_get_ellipsis_pos(shaped) const`, `shaped_text_get_glyph_count(shaped) const`, `shaped_text_get_glyphs(shaped) const`, `shaped_text_get_grapheme_bounds(shaped, pos) const`, `shaped_text_get_inferred_direction(shaped) const`, `shaped_text_get_line_breaks(shaped, width, start, break_flags) const`, `shaped_text_get_line_breaks_adv(shaped, width, start, once, break_flags) const`, `shaped_text_get_object_glyph(shaped, key) const`, `shaped_text_get_object_range(shaped, key) const`, `shaped_text_get_object_rect(shaped, key) const`, `shaped_text_get_objects(shaped) const`, `shaped_text_get_orientation(shaped) const`, `shaped_text_get_parent(shaped) const`, `shaped_text_get_preserve_control(shaped) const`, `shaped_text_get_preserve_invalid(shaped) const`, `shaped_text_get_range(shaped) const`, `shaped_text_get_selection(shaped, start, end) const`, `shaped_text_get_size(shaped) const`, `shaped_text_get_spacing(shaped, spacing) const`, `shaped_text_get_trim_pos(shaped) const`, `shaped_text_get_underline_position(shaped) const`, `shaped_text_get_underline_thickness(shaped) const`, `shaped_text_get_width(shaped) const`, `shaped_text_get_word_breaks(shaped, grapheme_flags, skip_grapheme_flags) const`, `shaped_text_has_object(shaped, key) const`, `shaped_text_has_visible_chars(shaped) const`, `shaped_text_hit_test_grapheme(shaped, coords) const`, `shaped_text_hit_test_position(shaped, coords) const`, `shaped_text_is_ready(shaped) const`, `shaped_text_next_character_pos(shaped, pos) const`, `shaped_text_next_grapheme_pos(shaped, pos) const`, `shaped_text_overrun_trim_to_width(shaped, width, overrun_trim_flags)`, `shaped_text_prev_character_pos(shaped, pos) const`, `shaped_text_prev_grapheme_pos(shaped, pos) const`, `shaped_text_resize_object(shaped, key, size, inline_align, baseline)`, `shaped_text_set_bidi_override(shaped, override)`, `shaped_text_set_custom_ellipsis(shaped, char)`, `shaped_text_set_custom_punctuation(shaped, punct)`, `shaped_text_set_direction(shaped, direction)`, `shaped_text_set_orientation(shaped, orientation)`, `shaped_text_set_preserve_control(shaped, enabled)`, `shaped_text_set_preserve_invalid(shaped, enabled)`, `shaped_text_set_spacing(shaped, spacing, value)`, `shaped_text_shape(shaped)`, `shaped_text_sort_logical(shaped)`, `shaped_text_substr(shaped, start, length) const`, `shaped_text_tab_align(shaped, tab_stops)`, `spoof_check(string) const`, `string_get_character_breaks(string, language) const`, `string_get_word_breaks(string, language, chars_per_line) const`, `string_to_lower(string, language) const`, `string_to_title(string, language) const`, `string_to_upper(string, language) const`, `strip_diacritics(string) const`, `tag_to_name(tag) const`.

**TextServerManager** (`tsh:668`) holds a list of interfaces and one *primary* interface; the global `TS` macro
used everywhere is the primary.
- `add_interface(i)`: error if null or already present (`ts:62-75`); appends, then emits
  `interface_added(name)` synchronously.
- `remove_interface(i)`: refuses to remove the primary (`ts:79`); emits `interface_removed(name)` *before*
  removing it from the list (`ts:89-91`).
- `get_interface(idx)` errors and returns null out of range (`ts:99-102`); `find_interface(name)` errors and
  returns null if not found (`ts:104-115`); `get_interfaces()` returns `[{id, name}]` (`ts:117-130`).
- `set_primary_interface(null)` clears; otherwise sets and sends `MainLoop::NOTIFICATION_TEXT_SERVER_CHANGED`
  to the main loop (`ts:132-145`) – controls re-shape all text on that notification. Incidental for luna: a
  single built-in shaper is enough, but "text backend changed → re-shape everything" is the hook to keep.

**Two built-in implementations.** `TextServerAdvanced` (name `"ICU / HarfBuzz / Graphite (Built-in)"`,
`adv:365-367`) and `TextServerFallback` (`"Fallback (Built-in)"`, `fb:88-90`). Feature support:

| Feature (`tsh:176`) | adv `has_feature` (`adv:338-363`) | fb (`fb:71-86`) | Library in adv | Rust candidate |
|---|---|---|---|---|
| SIMPLE_LAYOUT 1 | yes | yes | – | own code |
| BIDI_LAYOUT 2 | yes | no | ICU `ubidi_*` (`adv:7491-7590`) | `unicode-bidi` (UAX#9) |
| VERTICAL_LAYOUT 4 | yes | no | HarfBuzz TTB/BTT (`adv:7598-7606`) | rustybuzz/harfrust TTB |
| SHAPING 8 | yes | no | HarfBuzz `hb_shape` (+Graphite2 if built, `modules/text_server_adv/config.py:10`) | rustybuzz / harfrust (no Graphite) |
| KASHIDA_JUSTIFICATION 16 | yes | no | own kashida rules (`adv:6740-6810`) + ICU word iterator | port the rules |
| BREAK_ITERATORS 32 | yes | no | ICU `ubrk` LINE/WORD/CHARACTER with dictionary data (Thai/Lao/Khmer/Burmese/CJK) | `icu_segmenter` (icu4x; dictionary + LSTM models) |
| FONT_BITMAP 64 | yes | yes | own BMFont + HarfBuzz custom font funcs (`adv:92-240`) | own code |
| FONT_DYNAMIC 128 | if freetype module | if freetype | FreeType (TTF/OTF/WOFF; WOFF2 via brotli, `modules/freetype/SCsub:62-63`) | skrifa/read-fonts + swash or ttf-parser + own rasteriser; `woff2` decoder |
| FONT_MSDF 256 | if msdfgen module | if msdfgen | msdfgen (`adv:983-1088`) | `fdsm`/`msdfgen` port |
| FONT_SYSTEM 512 | not reported by either | – | (system fonts are via `OS::get_system_font_path*`, `core/os/os.h:212-213`) | `fontdb` / `font-kit` |
| FONT_VARIABLE 1024 | yes | no | FreeType MM + HarfBuzz variations | skrifa / rustybuzz variations |
| CONTEXT_SENSITIVE_CASE_CONVERSION 2048 | yes | no | ICU `u_strToUpper/Lower/Title` (`adv:7968-8049`) | `icu_casemap` |
| USE_SUPPORT_DATA 4096 | yes | no | `icudt_godot.dat` (`adv:421-458`) | icu4x baked/blob data |
| UNICODE_IDENTIFIERS 8192 | yes (`has_feature`), **not** in `get_features()` bitmask (`adv:369-379`) | no | ICU UAX#31 (`adv:8201`) | `unicode-ident` + UAX#31 ZWJ/ZWNJ rules |
| UNICODE_SECURITY 16384 | yes (`has_feature`), not in `get_features()` | no | ICU `uspoof` (`adv:7858-7928`) | `unicode-security` (skeleton/confusables) |

Quirk: `get_features()` and `has_feature()` disagree for the last two bits in adv (`adv:340-358` vs `adv:369-379`).

No automatic hyphenation exists anywhere: only U+00AD SOFT HYPHEN is a break opportunity (`GRAPHEME_IS_SOFT_HYPHEN`,
`adv:6614-6616`, `fb:4423-4425`). Line-break strictness comes from project setting
`internationalization/locale/line_breaking_strictness` (Auto/Loose/Normal/Strict, `ts:2404`) and is appended to the
ICU locale as `@lb=loose|normal|strict` (`adv:7048-7058`).

Support data: adv loads `res://icudt_godot.dat` when ICU data is not static (`adv:430-455`);
`is_locale_using_support_data` is true for `my, zh, ja, ko, km, lo, th` (`adv:504-511`) – exactly the
dictionary-segmented languages. `is_locale_right_to_left` is true for `ar, dv, he, fa, ff, ku, ur` (`adv:513-520`);
fb always false (`fb:168-170`). Without ICU data, string functions degrade to the base-class versions (e.g.
`adv:7930-7935`, `adv:7969-7973`).

Project settings registered by the TextServer constructor (`ts:2392-2407`): `gui/theme/default_font_antialiasing`
(default 1 = gray), `default_font_hinting` (Light), `default_font_subpixel_positioning` (Auto),
`default_font_multichannel_signed_distance_field` (false), `default_font_generate_mipmaps` (false),
`gui/theme/lcd_subpixel_layout` (1 = HRGB), `internationalization/locale/include_text_server_data` (false).

### 13.2 Data model: glyphs, graphemes, carets

**Glyph** (`tsh:634-657`), the unit every layout/draw/hit-test function iterates over, in *visual* order:

| Field | Meaning |
|---|---|
| `start`, `end` | source string range (UTF-32 offsets) of the grapheme cluster |
| `count` | number of glyphs in the cluster; set only on the first glyph of a cluster (0 on the rest) |
| `repeat` | draw N times in a row (kashida elongation); advance is per repeat |
| `flags` | `GraphemeFlag` bits, on the first glyph only |
| `x_off`, `y_off` | offset from pen position on the baseline |
| `advance` | pen advance along the baseline (x horizontal, y vertical) |
| `font_rid`, `font_size` | font actually used; `font_rid == RID()` means "no font" → hex box, `index` = codepoint |
| `index` | glyph id; bits 24-26 = LCD layout, 27-28 = subpixel x shift (added at draw time, `adv:4283-4300`) |
| `span_index` | which `add_string`/`add_object` span produced it |

Equality compares `index, font_rid, font_size, start` (`ts:150-156`). Logical sort order: by `start`, then by
`count` descending, virtual glyphs after real ones (`ts:158-184`).

**GraphemeFlag** semantics (`tsh:143-158`): VALID (font had glyphs), RTL, VIRTUAL (inserted by breaking /
justification / ellipsis; never a caret stop), SPACE, BREAK_HARD (mandatory), BREAK_SOFT (optional),
TAB, ELONGATION (kashida), PUNCTUATION (not `_`), UNDERSCORE, CONNECTED (HarfBuzz unsafe-to-break),
SAFE_TO_INSERT_TATWEEL, EMBEDDED_OBJECT, SOFT_HYPHEN.

**CaretInfo** (`tsh:659-664`): `l_caret`/`t_caret` rects and their directions (leading/trailing);
script-visible as dictionary `{leading_rect, leading_direction, trailing_rect, trailing_direction}` (`ts:1412-1423`).

**Shaped-text buffer state** (adv `ShapedTextDataAdvanced`, `modules/text_server_adv/text_server_adv.h:480-580`):
text (UTF-32 and a UTF-16 copy for ICU), spans (text or object, each with font list, size, OT features,
language, meta), direction/orientation, `bidi_override` ranges, embedded objects (rect, inline_align, baseline),
glyphs (visual) + lazily built `glyphs_logical`, ascent/descent/width/underline pos+thickness, extra spacing[4],
trim/ellipsis data, and four lazily validated stages:

| Stage flag | Built by | Invalidated by |
|---|---|---|
| `valid` | `shaped_text_shape` | any add/set that changes text, fonts, direction, orientation, bidi override, preserve flags, spacing (adv `invalidate`, `adv:4719`) |
| `line_breaks_valid` | `shaped_text_update_breaks` | reshape |
| `justification_ops_valid` | `shaped_text_update_justification_ops` | reshape |
| `sort_valid` | `shaped_text_sort_logical` | break/justification passes (`adv:6603-6604`, `adv:6870-6871`) |

Substrings (`shaped_text_substr`, `adv:5531-5565`) keep a `parent` RID and copy already-shaped glyphs for the
range without reshaping (re-running BiDi per line with `ubidi_setLine`, `adv:5624-5630`); a substring of a
substring re-targets the root parent (`adv:5537-5539`). `shaped_text_is_ready` is how `TextLine`/`TextParagraph`
detect external invalidation (`scene/resources/text_line.cpp:117-121`).

### 13.3 Font resources

#### Font (abstract base)

**Coverage reference — Godot `Font`** (declared `scene/resources/font.h:45` (`: Resource`); binds `scene/resources/font.cpp:51`; reference `doc/classes/Font.xml`). Abstract base class for fonts and font variations.

| Configurable aspect (Godot property) | Type | Default | Bound at `font.cpp` |
|---|---|---|---|
| `fallbacks` | Font[] | `[]` | 108 |

Operations (Godot methods, 35): `draw_char(canvas_item, pos, char, font_size, modulate, oversampling) const`, `draw_char_outline(canvas_item, pos, char, font_size, size, modulate, oversampling) const`, `draw_multiline_string(canvas_item, pos, text, alignment, width, font_size, max_lines, modulate, brk_flags, justification_flags, direction, orientation, oversampling) const`, `draw_multiline_string_outline(canvas_item, pos, text, alignment, width, font_size, max_lines, size, modulate, brk_flags, justification_flags, direction, orientation, oversampling) const`, `draw_string(canvas_item, pos, text, alignment, width, font_size, modulate, justification_flags, direction, orientation, oversampling) const`, `draw_string_outline(canvas_item, pos, text, alignment, width, font_size, size, modulate, justification_flags, direction, orientation, oversampling) const`, `find_variation(variation_coordinates, face_index, strength, transform, spacing_top, spacing_bottom, spacing_space, spacing_glyph, baseline_offset, palette_index, custom_colors) const`, `get_ascent(font_size) const`, `get_char_size(char, font_size) const`, `get_descent(font_size) const`, `get_face_count() const`, `get_font_name() const`, `get_font_stretch() const`, `get_font_style() const`, `get_font_style_name() const`, `get_font_weight() const`, `get_height(font_size) const`, `get_multiline_string_size(text, alignment, width, font_size, max_lines, brk_flags, justification_flags, direction, orientation) const`, `get_opentype_features() const`, `get_ot_name_strings() const`, `get_palette_colors(index) const`, `get_palette_count() const`, `get_palette_name(index) const`, `get_rids() const`, `get_spacing(spacing) const`, `get_string_size(text, alignment, width, font_size, justification_flags, direction, orientation) const`, `get_supported_chars() const`, `get_supported_feature_list() const`, `get_supported_variation_list() const`, `get_underline_position(font_size) const`, `get_underline_thickness(font_size) const`, `has_char(char) const`, `is_language_supported(language) const`, `is_script_supported(script) const`, `set_cache_capacity(single_line, multi_line)`.

Role: a *font stack*. Every concrete font contributes RIDs; `get_rids()` flattens self + fallbacks depth-first
(`scene/resources/font.cpp:111-130`), recursion capped at `MAX_FALLBACK_DEPTH = 64` (`scene/resources/font.h:93`,
error on exceed `font.cpp:112`). The ordered RID list is what is passed to the shaper as the span's font list.

- `set_fallbacks(arr)`: rejects the whole array if any entry would create a cycle (`font.cpp:183-188`,
  `_is_cyclic` at `font.cpp:142-157`); reconnects `changed` of each fallback to `_invalidate_rids`
  (`font.cpp:189-201`). `_invalidate_rids` clears the RID list and both string caches and emits `changed`
  (`font.cpp:132-140`). So any change in any font in the stack propagates up as `changed` (the event Controls
  react to by re-shaping).
- Metrics over the whole stack, by max: `get_height = max(ascent+descent) + spacing_top + spacing_bottom`
  (`font.cpp:217-227`); `get_ascent = max(ascent) + spacing_top` (`font.cpp:229-238`); `get_descent = max + spacing_bottom`
  (`font.cpp:240-249`); `get_underline_position = max + spacing_top` (quirk: adds TOP spacing, `font.cpp:251-260`);
  `get_underline_thickness = max` (`font.cpp:262-271`). Name/style/weight/stretch/palettes/OT names/face count
  query only the first RID (`_get_rid()`, `font.cpp:273-307`, `font.cpp:581-583`).
- `get_char_size(c, size)`: first font in stack that has `c` → `(advance.x, get_height(size))`; `Size2()` if
  none (`font.cpp:495-506`). `draw_char`/`draw_char_outline` draw that glyph at `pos` (pos is the **baseline**
  origin, no ascent shift) and return advance.x, or 0 (`font.cpp:508-535`). `has_char` any in stack
  (`font.cpp:537-547`); `get_supported_chars` union without duplicates (`font.cpp:549-563`).
- `get_string_size` / `draw_string(_outline)`: single line through a cached `TextLine`
  (`font.cpp:319-342`, `font.cpp:368-398`, `font.cpp:431-461`). Cache key `ShapedTextKey{text, font_size,
  width, jst_flags, brk_flags, direction, orientation}` (`font.h:48-70`), but width and jst_flags only enter the
  key when alignment is FILL (`font.cpp:320-321`). New buffers get `OVERRUN_TRIM_CHAR` (so `width > 0` clips by
  character, no ellipsis). `draw_string` `pos` is the **baseline-left**: it subtracts the line ascent
  (`font.cpp:385-390`). `width = -1` means unbounded; alignment only applies when width > 0.
- `get_multiline_string_size` / `draw_multiline_string(_outline)`: through a cached `TextParagraph` keyed by the
  full key (`font.cpp:344-366`, `font.cpp:400-429`); `pos` is baseline of the first line (`font.cpp:418-422`);
  `max_lines` = `max_lines_visible` (-1 = all). Default break flags `MANDATORY|WORD_BOUND`, default justification
  `KASHIDA|WORD_BOUND` (`font.h:145-150`). `DEFAULT_FONT_SIZE = 16` (`font.h:120`).
- `set_cache_capacity(single, multi)`; defaults 64 / 16 entries (`font.cpp:314-317`, `font.cpp:586-587`).
  Incidental (performance); luna needs *some* cache because Controls call these every frame.
- `find_variation(...)` returns RID() on the base class (`font.h:128`).

#### FontFile

**Coverage reference — Godot `FontFile`** (declared `scene/resources/font.h:188` (`: Font`); binds `scene/resources/font.cpp:917`; reference `doc/classes/FontFile.xml`). Holds font source data and prerendered glyph cache, imported from a dynamic or a bitmap font.

| Configurable aspect (Godot property) | Type | Default | Bound at `font.cpp` |
|---|---|---|---|
| `allow_system_fallback` | bool | `true` | 1086 |
| `antialiasing` | TextServer.FontAntialiasing | `1` | 1074 |
| `data` | PackedByteArray | `PackedByteArray()` | 1071 |
| `disable_embedded_bitmaps` | bool | `true` | 1073 |
| `fixed_size` | int | `0` | 1090 |
| `fixed_size_scale_mode` | TextServer.FixedSizeScaleMode | `0` | 1091 |
| `font_name` | String | `""` | 1075 |
| `font_stretch` | int | `100` | 1079 |
| `font_style` | TextServer.FontStyle (flags) | `0` | 1077 |
| `font_weight` | int | `400` | 1078 |
| `force_autohinter` | bool | `false` | 1087 |
| `generate_mipmaps` | bool | `false` | 1072 |
| `hinting` | TextServer.Hinting | `1` | 1089 |
| `keep_rounding_remainders` | bool | `true` | 1082 |
| `modulate_color_glyphs` | bool | `false` | 1088 |
| `msdf_pixel_range` | int | `16` | 1084 |
| `msdf_size` | int | `48` | 1085 |
| `multichannel_signed_distance_field` | bool | `false` | 1083 |
| `opentype_feature_overrides` | Dictionary | `{}` | 1092 |
| `oversampling` | float | `0.0` | 1093 |
| `style_name` | String | `""` | 1076 |
| `subpixel_positioning` | TextServer.SubpixelPositioning | `1` | 1081 |

Operations (Godot methods, 67): `clear_cache()`, `clear_glyphs(cache_index, size)`, `clear_kerning_map(cache_index, size)`, `clear_size_cache(cache_index)`, `clear_textures(cache_index, size)`, `get_cache_ascent(cache_index, size) const`, `get_cache_count() const`, `get_cache_descent(cache_index, size) const`, `get_cache_scale(cache_index, size) const`, `get_cache_underline_position(cache_index, size) const`, `get_cache_underline_thickness(cache_index, size) const`, `get_char_from_glyph_index(size, glyph_index) const`, `get_embolden(cache_index) const`, `get_extra_baseline_offset(cache_index) const`, `get_extra_spacing(cache_index, spacing) const`, `get_face_index(cache_index) const`, `get_glyph_advance(cache_index, size, glyph) const`, `get_glyph_index(size, char, variation_selector) const`, `get_glyph_list(cache_index, size) const`, `get_glyph_offset(cache_index, size, glyph) const`, `get_glyph_size(cache_index, size, glyph) const`, `get_glyph_texture_idx(cache_index, size, glyph) const`, `get_glyph_uv_rect(cache_index, size, glyph) const`, `get_kerning(cache_index, size, glyph_pair) const`, `get_kerning_list(cache_index, size) const`, `get_language_support_override(language) const`, `get_language_support_overrides() const`, `get_script_support_override(script) const`, `get_script_support_overrides() const`, `get_size_cache_list(cache_index) const`, `get_texture_count(cache_index, size) const`, `get_texture_image(cache_index, size, texture_index) const`, `get_texture_offsets(cache_index, size, texture_index) const`, `get_transform(cache_index) const`, `get_variation_coordinates(cache_index) const`, `load_bitmap_font(path)`, `load_dynamic_font(path)`, `remove_cache(cache_index)`, `remove_glyph(cache_index, size, glyph)`, `remove_kerning(cache_index, size, glyph_pair)`, `remove_language_support_override(language)`, `remove_script_support_override(script)`, `remove_size_cache(cache_index, size)`, `remove_texture(cache_index, size, texture_index)`, `render_glyph(cache_index, size, index)`, `render_range(cache_index, size, start, end)`, `set_cache_ascent(cache_index, size, ascent)`, `set_cache_descent(cache_index, size, descent)`, `set_cache_scale(cache_index, size, scale)`, `set_cache_underline_position(cache_index, size, underline_position)`, `set_cache_underline_thickness(cache_index, size, underline_thickness)`, `set_embolden(cache_index, strength)`, `set_extra_baseline_offset(cache_index, baseline_offset)`, `set_extra_spacing(cache_index, spacing, value)`, `set_face_index(cache_index, face_index)`, `set_glyph_advance(cache_index, size, glyph, advance)`, `set_glyph_offset(cache_index, size, glyph, offset)`, `set_glyph_size(cache_index, size, glyph, gl_size)`, `set_glyph_texture_idx(cache_index, size, glyph, texture_idx)`, `set_glyph_uv_rect(cache_index, size, glyph, uv_rect)`, `set_kerning(cache_index, size, glyph_pair, kerning)`, `set_language_support_override(language, supported)`, `set_script_support_override(script, supported)`, `set_texture_image(cache_index, size, texture_index, image)`, `set_texture_offsets(cache_index, size, texture_index, offset)`, `set_transform(cache_index, transform)`, `set_variation_coordinates(cache_index, variation_coordinates)`.

Role: owns font bytes (or bitmap glyph tables) and a vector of TextServer font RIDs, one per *variation cache
index* (`font.h:221-222`). Cache index 0 is the default face (`_get_rid` → `_ensure_rid(0)`, `font.cpp:2467-2470`).

- `_ensure_rid(i, linked_from)` (`font.cpp:606-640`) creates the RID and pushes every FontFile property into it.
  If `linked_from` is given it creates a *linked variation* (shares glyph caches, differs only in spacing/baseline,
  adv `FontAdvancedLinkedVariation`, `text_server_adv.h:283-287`).
- `find_variation(coords, face, embolden, transform, spacing×4, baseline_offset, palette, custom_colors)`
  (`font.cpp:2385-2465`): scans caches; *match* = same face, embolden, transform, palette, custom colors and
  every supported axis value equal after clamping to the axis range (coords may be keyed by tag int or by
  `custom_xxxx`/name); *match_linked* additionally needs equal spacing + baseline. Full match → reuse; match
  only → new linked cache; else new full cache. Pattern luna should keep: variations share rasterised glyphs
  whenever only spacing differs.
- Every rendering setter (antialiasing, mipmaps, msdf, msdf_pixel_range, msdf_size, fixed_size,
  fixed_size_scale_mode, force_autohinter, modulate_color_glyphs, allow_system_fallback, hinting,
  subpixel_positioning, keep_rounding_remainders, oversampling) applies the value to all existing caches and
  emits `changed` only when the value changed (pattern `font.cpp:2160-2169`).
- `load_dynamic_font(path)`: `reset_state()` then reads bytes; **returns OK even for a missing/empty file**
  (data stays empty) (`font.cpp:2094-2101`; asserted by `tests/scene/test_fontfile.cpp:95-101`). Format
  detection (TTF/OTF/TTC/WOFF/WOFF2) is FreeType's job.
- `reset_state()` resets to values that differ from the property defaults: `subpixel_positioning = DISABLED`,
  `msdf_pixel_range = 14`, `msdf_size = 128` (`font.cpp:1452-1456`) vs declared defaults Auto/16/48
  (`font.h:201-209`). Quirk luna must decide on; script-visible defaults are the header ones.
- `load_bitmap_font(path)` (`font.cpp:1478-2092`): BMFont text and binary (`BMF` v3 only, `font.cpp:1512-1514`);
  sets AA none, hinting none (`font.cpp:1485-1493`); packed / channel layouts converted into LA8/RGBA8 pages,
  outline pages stored under size `Vector2i(base, 1)` (`font.cpp:1630-1661`, converters `font.cpp:642-915`);
  OEM code pages mapped via `_oem_to_unicode` tables (`font.cpp:1465-1476`); bold flag → weight 700
  (`font.cpp:2083-2087`); ascent/descent stored at `(0, base_size)` (`font.cpp:2088-2089`). Image fonts
  (`editor/import/resource_importer_imagefont.cpp`) are an editor importer producing the same bitmap tables.
- Glyph cache API (`get/set_glyph_*`, `*_texture_*`, `*_kerning*`, `render_range/glyph`) addresses
  `(cache_index, Vector2i(size, outline_size))` and is persisted as `cache/<i>/<size>/<outline>/...` properties
  (`font.cpp:1377-1435`). Size key semantics in adv: `_get_size` = `(size*64, 0)` 26.6 fixed point, MSDF uses
  `(msdf_size*64, 0)`, fixed-size fonts use `(fixed_size*64, ...)` (`text_server_adv.h:389-406`). Ascent/advance
  /kerning are per `size` (outline 0 only); offsets/uv/texture per `(size, outline)`.
- Language/script support overrides: map `lang → bool`, `"*"` wildcard; with no override language support is
  **always true** (`adv:4525-4538`); script support defaults to "script tag present in GSUB/GPOS script list or
  implied by OS/2 unicode-range bits" (`adv:4576-4598`, `adv:1760-1790`).

#### FontVariation

**Coverage reference — Godot `FontVariation`** (declared `scene/resources/font.h:417` (`: Font`); binds `scene/resources/font.cpp:2907`; reference `doc/classes/FontVariation.xml`). A variation of a font with additional settings.

| Configurable aspect (Godot property) | Type | Default | Bound at `font.cpp` |
|---|---|---|---|
| `base_font` | Font | — | 2936 |
| `baseline_offset` | float | `0.0` | 2954 |
| `opentype_features` | Dictionary | `{}` | 2945 |
| `palette_custom_colors` | PackedColorArray | `PackedColorArray()` | 2958 |
| `palette_index` | int | `0` | 2957 |
| `spacing_bottom` | int | `0` | 2951 |
| `spacing_glyph` | int | `0` | 2948 |
| `spacing_space` | int | `0` | 2949 |
| `spacing_top` | int | `0` | 2950 |
| `variation_embolden` | float | `0.0` | 2941 |
| `variation_face_index` | int | `0` | 2940 |
| `variation_opentype` | Dictionary | `{}` | 2939 |
| `variation_transform` | Transform2D | `Transform2D(1, 0, 0, 1, 0, 0)` | 2942 |

Operations (Godot methods, 1): `set_spacing(spacing, value)`.

Role: a parameter overlay over `base_font`: variable axes (`variation_opentype`), face index, embolden
(-2..2), 2D transform (slant/condense), OT features, extra spacing, baseline offset (-2..2, fraction of height),
palette (`font.cpp:2936-2958`). Its RID is `base->find_variation(...)` with its parameters
(`font.cpp:3223-3229`).
- If `base_font` is null it resolves the theme default: project/default theme contexts' `font` item for its
  type, else fallback theme font, skipping cyclic candidates (`font.cpp:3060-3112`); connects to that font's
  `changed`. Incidental (ThemeDB lookup), but the observable rule "an unset base means the current default UI
  font" is required.
- RID list: if the variation has no own fallbacks, it uses its RID + the *base font's* fallbacks
  (`font.cpp:2997-3016`); otherwise its own.
- Every setter compares (dictionaries with `recursive_equal`) and calls `_invalidate_rids` → `changed`
  (`font.cpp:3114-3213`). `set_spacing` errors on index ≥ 4 (`font.cpp:3169-3175`).
- Baseline offset is applied in shaping as `y_off += baseline_offset * (ascent + descent)` (`adv:7346-7355`).
- Spacing: SPACING_GLYPH added to every glyph advance, SPACING_SPACE to whitespace instead, both skipped for
  zero-width glyphs and for the last non-zero-width glyph of the string (`adv:7358-7365`); TOP/BOTTOM enlarge
  ascent/descent (`adv:7437-7438`).

#### SystemFont

**Coverage reference — Godot `SystemFont`** (declared `scene/resources/font.h:490` (`: Font`); binds `scene/resources/font.cpp:3244`; reference `doc/classes/SystemFont.xml`). A font loaded from a system font. Falls back to a default theme font if not implemented on the host OS.

| Configurable aspect (Godot property) | Type | Default | Bound at `font.cpp` |
|---|---|---|---|
| `allow_system_fallback` | bool | `true` | 3299 |
| `antialiasing` | TextServer.FontAntialiasing | `1` | 3296 |
| `disable_embedded_bitmaps` | bool | `true` | 3298 |
| `font_italic` | bool | `false` | 3293 |
| `font_names` | PackedStringArray | `PackedStringArray()` | 3292 |
| `font_stretch` | int | `100` | 3295 |
| `font_weight` | int | `400` | 3294 |
| `force_autohinter` | bool | `false` | 3300 |
| `generate_mipmaps` | bool | `false` | 3297 |
| `hinting` | TextServer.Hinting | `1` | 3302 |
| `keep_rounding_remainders` | bool | `true` | 3304 |
| `modulate_color_glyphs` | bool | `false` | 3301 |
| `msdf_pixel_range` | int | `16` | 3306 |
| `msdf_size` | int | `48` | 3307 |
| `multichannel_signed_distance_field` | bool | `false` | 3305 |
| `oversampling` | float | `0.0` | 3308 |
| `subpixel_positioning` | TextServer.SubpixelPositioning | `1` | 3303 |

Role: resolves `font_names` against the OS. `_update_base_font` (`font.cpp:3332-3427`) runs on every change of
names/italic/weight/stretch: for each non-empty name, `OS::get_system_font_path(name, weight, stretch, italic)`;
first path that loads wins. For collections, every face is scored: +80 name match (case-insensitive),
`+20 - |w-weight|/50`, `+20 - |s-stretch|/10`, +30 italic match; best-score faces kept in `face_indices`
(`font.cpp:3358-3383`). If best ≠ 150 and the font is variable, `wght`/`wdth`/`ital` axes are set to the request
(`font.cpp:3386-3398`). Rendering properties are copied to the inner FontFile (`font.cpp:3400-3413`).
- `font_weight` clamps to 100..999, `font_stretch` to 50..200 (`font.cpp:3716-3732`).
- If nothing resolves, falls back to the theme default font exactly like FontVariation (`font.cpp:3463-3510`).
- `get_face_count()` = number of matched faces (`font.cpp:3792-3794`); `find_variation` clamps face index into
  them (`font.cpp:3746-3768`).
- Rust: `fontdb` (fontconfig/CoreText/DirectWrite-like query) reproduces `get_system_font_path`.

### 13.4 Shaping pipeline (adv)

`shaped_text_shape` (`adv:7459-7674`):
1. Paragraph direction: LTR/RTL forced; AUTO/INHERITED → ICU `ubidi_getBaseDirection` (first strong char);
   if neutral, RTL-ness of the first span's language (or tool locale) (`adv:7491-7516`).
2. BiDi ranges: `bidi_override` (from `parse_structured_text`) or one range with INHERITED (`adv:7518-7523`);
   each range gets its own `UBiDi` paragraph with LTR/RTL/base/auto level (`adv:7527-7563`). Runs are visited in
   visual order (`ubidi_getVisualRun`, `adv:7582-7590`).
3. Script itemization (`modules/text_server_adv/script_iterator.cpp`), iterated reversed inside RTL runs
   (`adv:7612-7614`), then spans (also reversed for RTL, `adv:7623-7625`).
4. Embedded object spans become one glyph with `EMBEDDED_OBJECT` flag and object width as advance
   (`adv:7631-7651`).
5. Language for a text run: span language unless it does not support the script → project locale → OS locale;
   `"force"` in the language string disables this (`adv:7654-7662`).
6. `FontPriorityList` (`text_server_adv.h:692-768`) orders the span's fonts lazily: the first font always
   first; then fonts with priority 0 (script AND language supported, or colour font when the run is emoji
   script Zsye), then 1 (script only), then 2 (others).
7. `_shape_run` (`adv:7072-7458`): HarfBuzz shape with BOT/EOT flags, `PRESERVE_DEFAULT_IGNORABLES` iff
   `preserve_control`, OT features = font overrides then span features (`adv:7202-7226`). Clusters whose glyphs
   are all valid are emitted; contiguous invalid sub-ranges are re-shaped with the next font
   (`adv:7396-7432`). When the list is exhausted and the OS supports system fonts and the *first* font allows
   it, `_find_sys_font_for_text` (`adv:6011-6195`) asks `OS::get_system_font_path_for_text` (emoji → "Apple Color
   Emoji"/"Segoe UI Emoji"/"Noto Color Emoji") and scores faces like SystemFont (max 70). If no font at all:
   per-character lookup in all fonts + previous font, else a **hex code box** glyph (`font_rid = RID()`,
   `index = codepoint`, advance from `get_hex_code_box_size`, ascent 0.85·h, descent 0.15·h) (`adv:7100-7175`).
   Zero-width chars (U+200B..200D, 2060, FEFF; only 200B/FEFF when preserving control) get index 0, advance 0
   (`adv:7168-7172`, `adv:7310-7314`). Emoji script with a non-colour font skips to the next font
   (`adv:7187-7191`).
8. Positions: HarfBuzz 26.6 units / (64/scale). Subpixel positioning is on when scale ≠ 1, mode is 1/2 or 1/4, or
   AUTO and size ≤ 20 (`adv:7196`). Without subpixel, advances are rounded and the rounding remainder carried to
   the next glyph if `keep_rounding_remainders`, reset at blanks/tabs/linebreaks (`adv:7315-7344`).
9. `_realign` positions embedded objects by `InlineAlignment` text/image masks and grows ascent/descent
   (`adv:5456-5529`).

Size-related metrics come from FreeType size metrics; FontFile oracle values (Noto Sans Hebrew woff2): size 10 →
height 14, ascent 11, descent 3, underline pos 1.25, thickness 0.5; size 100 → 137 / 107 / 30 / 12.5 / 5
(`tests/scene/test_fontfile.cpp:76-85`).

**Fallback server** shapes one glyph per character via cmap, no BiDi, no ligatures; per-character font fallback
through the font list (see `fb:4880`).

### 13.5 Break analysis and line breaking

`shaped_text_update_breaks` (adv `adv:6520-6702`): for each run of spans with the same language, an ICU line
break iterator (cloned from a per-locale blueprint, `adv:7044-7070`) marks positions hard (rule status
LINE_HARD) or soft. Without ICU data: break after every whitespace (soft) and linebreak (hard; CR of CRLF skipped)
(`adv:6567-6581`). Then each grapheme gets flags: TAB (U+0009/000B), SOFT_HYPHEN, SPACE (`is_whitespace`,
`core/string/char_utils.h:135-137`), PUNCTUATION (`u_ispunct` except `_`, or membership in `custom_punctuation`),
UNDERSCORE; at a break position BREAK_HARD if the char is a linebreak, BREAK_SOFT if whitespace/SHY, otherwise a
**virtual zero-width glyph** `BREAK_SOFT|VIRTUAL|SPACE` is inserted after (before for RTL) the grapheme, unless at
text end, next to an existing space, or adjacent to an object (`adv:6627-6685`). This is how Thai/CJK get break
opportunities without spaces. fb has no ICU: flags straight from characters (`fb:4381-4443`), non-breaking spaces
(A0, 202F, 2060, 2007) are SPACE but not BREAK_SOFT (`fb:4411-4415`).

`shaped_text_get_line_breaks(width, start, flags)` (`ts:1034-1219`) returns flat `[start0, end0, start1, end1, …]`
over **logical** glyphs (`shaped_text_sort_logical`). Algorithm: accumulate advances; remember `last_safe_break`
at BREAK_SOFT graphemes (WORD_BOUND; SHY counts only if its hyphen glyph would still fit), or at every grapheme
(GRAPHEME_BOUND), or at the current grapheme while no word has been seen on this line (ADAPTIVE under
WORD_BOUND); when width would overflow and a safe break exists, emit the line; BREAK_HARD always emits when
MANDATORY. TRIM_START/END_EDGE_SPACES move line starts/ends past spaces/breaks (never past a SHY).
TRIM_INDENT: leading spaces/tabs of the paragraph (capped 0.6·width) are subtracted from the width of the
following lines. Empty text → `[0, 0]`. Deprecated `BREAK_TRIM_EDGE_SPACES` = both trims (`ts:1047-1051`).
`shaped_text_get_line_breaks_adv(widths[], start, once, flags)` (`ts:840-1032`) cycles through per-line widths
(`once` stops after the last width / first hard break) – note GRAPHEME_BOUND there is only used while
`word_count == 0`, unlike the non-adv variant (`ts:976-978` vs `ts:1205-1207`).

`shaped_text_get_word_breaks(grapheme_flags = SPACE|PUNCTUATION, skip = VIRTUAL)` (`ts:1221-1252`): ranges between
graphemes having any of the flags. `string_get_word_breaks(str, lang, chars_per_line)` (adv `adv:8051-8177`,
fb `fb:5264`): ICU WORD boundaries ∪ whitespace ∪ punctuation; with `chars_per_line > 0` returns fixed-width
wrapped line ranges instead. `string_get_character_breaks` = grapheme cluster ends (ICU CHARACTER; base class and
fb: every code point, `ts:1739-1748`, `fb:5232-5250`).

### 13.6 Justification, tab stops, overrun

`shaped_text_update_justification_ops` (`adv:6812-6963`): ICU WORD iterator marks word ends; kashida candidates per
word by priority (tatweel > seen/sad > teh marbuta/dal/heh-final > alef/lam/tah/kaf/gaf-final > beh+reh/yeh > waw/
ain/qaf/feh-final > reh, `adv:6740-6810`); a virtual tatweel glyph (`ELONGATION|VIRTUAL`, `repeat = 0`) is inserted
where HarfBuzz says it is safe; inside words without spaces at word boundaries a virtual `SPACE` glyph is inserted
(for non-space scripts) (`adv:6915-6956`). Existing U+0640 graphemes get `ELONGATION`.

`shaped_text_fit_to_width(width, flags)` (`adv:5798-5953`): range = all glyphs, or after the last tab
(AFTER_LAST_TAB), or up to the trim position (CONSTRAIN_ELLIPSIS, uses trimmed width; returns ceil(width) if not
trimmed). TRIM_EDGE_SPACES zeroes leading/trailing space advances. KASHIDA: `(width - current)/elongation_count`
distributed as `repeat` counts (clamped 0..255) once per elongation sequence. WORD_BOUND: delta per non-punctuation
non-SHY space; real spaces never shrink below `0.1·font_size`, virtual ones to 0. Sets
`fit_width_minimum_reached` when `floor(width) < floor(result)` (used by OVERRUN_JUSTIFICATION_AWARE). Returns
`ceil(new_width)`; buffer width updated unless CONSTRAIN_ELLIPSIS. Quirk: the remainder-distribution variable is
always 0 (`adv:5929-5930`), so no ±1 px dithering happens. fb: same word-bound logic, no kashida (`fb:4216`,
`fb:4445-4459`).

`shaped_text_tab_align(stops)` (`adv:5955-6009`): any stop ≤ 0 aborts; walking glyphs in paragraph order, each TAB
advance becomes `next_stop - pen` where the pen resets to 0 after every tab and stops cycle (index persists).

`shaped_text_overrun_trim_to_width(width, flags)` (`adv:6197-6416`): no-op unless TRIM set, width > 0 and text
wider (or ENFORCE). Ellipsis glyph = custom ellipsis char from last glyph's font, else other span fonts, else
system font, else 3×'.' (`adv:6247-6292`); its width + glyph spacing (+ a space if TRIM_WORD_ONLY). Walks from the
logical end; ellipsis only allowed after ≥ 6 characters (`ell_min_characters`) unless ENFORCE/SHORT_STRING;
TRIM_WORD_ONLY cuts only at BREAK_SOFT. Results: `trim_pos` (glyph index where drawing stops), `ellipsis_pos`,
ellipsis glyph buffer (VIRTUAL; repeat 3 for dots). `OverrunBehavior → TextOverrunFlag` mapping
(`ts:2412-2446`):

| Behaviour | Flags |
|---|---|
| NO_TRIMMING | none |
| TRIM_CHAR | TRIM |
| TRIM_WORD | TRIM, TRIM_WORD_ONLY |
| TRIM_ELLIPSIS | TRIM, ADD_ELLIPSIS |
| TRIM_WORD_ELLIPSIS | TRIM, TRIM_WORD_ONLY, ADD_ELLIPSIS |
| TRIM_ELLIPSIS_FORCE | TRIM, ADD_ELLIPSIS, SHORT_STRING_ELLIPSIS |
| TRIM_WORD_ELLIPSIS_FORCE | TRIM, TRIM_WORD_ONLY, ADD_ELLIPSIS, SHORT_STRING_ELLIPSIS |

ENFORCE_ELLIPSIS is added by TextParagraph when lines are hidden by `max_lines_visible`; JUSTIFICATION_AWARE when
FILL alignment is active.

### 13.7 Carets, selection, hit testing (base-class algorithms, `ts`)

All operate on one shaped line in visual order, x measured from the line origin.
- `shaped_text_get_carets(pos)` (`ts:1254-1410`): for each non-virtual grapheme: caret *before* it (`pos == start`)
  → trailing caret; *after* (`pos == end`) → leading caret; *inside* a ligature → both, interpolated by
  `advance / char_count`. Rect height = (ascent+descent)/2, full height at text start/end; leading caret at
  lower half, trailing at upper half (split caret for BiDi boundaries). Width is ±1 char-advance with sign giving
  direction (RTL negative). Inline objects (start==end) shift the leading caret (`ts:1355`).
- `shaped_text_get_selection(start, end)` (`ts:1467-1539`): list of `Vector2(x0, x1)` ranges; adjacent ranges
  merged (`_push_range`, `ts:1459-1465`); partial ligatures interpolated; empty if start == end.
- `shaped_text_hit_test_position(x)` (`ts:1559-1651`): x ≤ 0 → leftmost caret (start or end for RTL);
  x ≥ width → rightmost; virtual grapheme → its start/end; ligature → per sub-character halves; otherwise left/right
  half of the grapheme decides; `-1` if nothing matched. `hit_test_grapheme(x)` returns glyph index or -1
  (`ts:1541-1557`).
- `get_grapheme_bounds(pos)` → `(x0, x1)` of the grapheme containing pos, `Vector2()` if none (`ts:1653-1672`);
  `next/prev_grapheme_pos` (`ts:1674-1695`); `next/prev/closest_character_pos` via character breaks
  (`ts:1697-1737`).
- `shaped_text_get_dominant_direction_in_range` majority of grapheme RTL flags, AUTO on tie (`ts:1425-1457`).

### 13.8 Drawing path

`shaped_text_draw(rid, canvas, pos, clip_l, clip_r, color, oversampling)` (`ts:1750-1845`): `pos` is the baseline
origin. RTL buffers draw the ellipsis first (reversed) then glyphs from `trim_pos`; LTR draws glyphs up to
`trim_pos` then the ellipsis. Clip: stop when `pen + advance > clip_r` (clip_r > 0); skip glyphs whose pen
`< clip_l`. Glyphs with no font draw `draw_hex_code_box` if preserve_control or preserve_invalid (and not virtual /
object). Quirk: fill uses `get_direction()==RTL`, outline uses `get_inferred_direction()` (`ts:1754` vs `ts:1850`),
and outline never draws hex boxes.

Hex box (`ts:747-823`): `w` = 1/2/3 digit pairs for ≤FF/≤FFFF/more; scale `sz = max(1, round(size/15))`; box size
`(4 + 3w + (w-1), 15)·sz` (measured +1 wide); placed at `pos.y - 0.85·h`; a 1-sz frame and 7-segment hex digits
drawn as filled rects (`ts:755-779`). Must be reproduced pixel-exactly by a self-rendered UI.

`font_draw_glyph` (adv `adv:4243-4384`), the per-glyph render:
- Oversampling: explicit arg > font `oversampling` override > *current canvas item oversampling* > 1
  (`adv:4253-4265`); quantised to 1/64, clamped 0.1..100 (`adv:4269-4272`); ignored for MSDF and fixed-size fonts.
  The current oversampling is a static set around each CanvasItem draw: viewport oversampling (= max stretch scale
  when `use_font_oversampling`, `scene/main/viewport.cpp:1138-1149`) or per-item override
  (`scene/main/canvas_item.cpp:155-176`). Oversampling *levels* are refcounted; when a level's refcount reaches 0
  all size caches created for it are freed (`adv:2171-2202`). luna equivalent: rasterise at
  `font_size × effective_scale` and draw at logical size.
- Glyph key = `(size·64·oversampling, outline)` and `index | lcd_layout<<24 | subpixel_shift<<27` (`adv:4283-4300`).
  Subpixel: 1/4 px when mode ONE_QUARTER or AUTO and size ≤ 16; 1/2 px when ONE_HALF or AUTO and size ≤ 20
  (`tsh:166-174`); outline translated by shift·16 or ·32 (26.6) before rasterisation (`adv:1349-1355`).
- Rasterisation (`_ensure_glyph`, `adv:1279-1542`): FreeType load flags by hinting (NONE→NO_HINTING, LIGHT→TARGET_LIGHT,
  NORMAL→TARGET_NORMAL; FORCE_AUTOHINT; NO_BITMAP when embedded bitmaps disabled; COLOR) (`adv:1314-1334`);
  embolden `strength = embolden·size/16` (26.6) (`adv:1358-1360`); transform as FT matrix (`adv:1363-1365`); AA
  none→MONO, gray→NORMAL, LCD→LCD/LCD_V by layout (`adv:1368-1398`); MSDF via msdfgen with `msdf_pixel_range`
  (`adv:1409-1411`); COLRv1/colour glyphs via HarfBuzz raster paint with palette and custom colours
  (`adv:1418-1460`); SVG-in-OT via ThorVG hooks (`adv:1591`, `modules/text_server_adv/thorvg_svg_in_ot.cpp`).
- Atlas: shelf-packed textures per size; new page `next_pow2(max(size·64·0.125, 256))` capped 1024 (2048 MSDF),
  grown for oversize glyphs; formats LA8 (gray), RGBA8 (colour/MSDF/LCD) (`adv:824-902`). Pages re-uploaded
  lazily when dirty; mipmaps on request; SVG glyph pages get `fix_alpha_edges` (`adv:4313-4330`).
- Emit: MSDF → `draw_msdf_rect_region(rect·size/msdf_size, pixel_range, scale)` (`adv:4331-4335`); LCD →
  `draw_lcd_rect_region`; else `draw_rect_region` with rect/oversampling, position floored when scale == 1
  (`adv:4336-4377`). Fixed-size fonts scale glyph quads by `size/fixed_size` (ENABLED) or its rounded value
  (INTEGER_ONLY) (`adv:4351-4362`). Colour glyphs ignore the modulate RGB unless `modulate_color_glyphs`
  (`adv:4307-4311`).

Rust: swash or a FreeType-free rasteriser (skrifa outlines + `zeno`/`tiny-skia`) gives hinting-less output; FreeType
light-hinting parity needs `freetype-rs` or accepting visual (not pixel) parity. Requirement is the *behaviour*
(sizes, positions, subpixel, AA modes); exact antialiasing bytes are incidental.

### 13.9 TextLine and TextParagraph

#### TextLine

**Coverage reference — Godot `TextLine`** (declared `scene/resources/text_line.h:38` (`: RefCounted`); binds `scene/resources/text_line.cpp:36`; reference `doc/classes/TextLine.xml`). Holds a line of text.

| Configurable aspect (Godot property) | Type | Default | Bound at `text_line.cpp` |
|---|---|---|---|
| `alignment` | HorizontalAlignment | `0` | 80 |
| `direction` | TextServer.Direction | `0` | 44 |
| `ellipsis_char` | String | `"…"` | 96 |
| `flags` | TextServer.JustificationFlag (flags) | `3` | 87 |
| `orientation` | TextServer.Orientation | `0` | 53 |
| `preserve_control` | bool | `false` | 63 |
| `preserve_invalid` | bool | `true` | 58 |
| `text_overrun_behavior` | TextServer.OverrunBehavior | `3` | 92 |
| `width` | float | `-1.0` | 75 |

Operations (Godot methods, 21): `add_object(key, size, inline_align, length, baseline)`, `add_string(text, font, font_size, language, meta)`, `clear()`, `draw(canvas, pos, color, oversampling) const`, `draw_outline(canvas, pos, outline_size, color, oversampling) const`, `duplicate() const`, `get_inferred_direction() const`, `get_line_ascent() const`, `get_line_descent() const`, `get_line_underline_position() const`, `get_line_underline_thickness() const`, `get_line_width() const`, `get_object_rect(key) const`, `get_objects() const`, `get_rid() const`, `get_size() const`, `has_object(key) const`, `hit_test(coords) const`, `resize_object(key, size, inline_align, baseline)`, `set_bidi_override(override)`, `tab_align(tab_stops)`.

Role: one shaped line + layout state (`scene/resources/text_line.h:38-50`): `width` (-1), justification `flags`
(KASHIDA|WORD_BOUND), `alignment`, `ellipsis_char` ("…"), overrun **TRIM_ELLIPSIS** by default, tab stops.
- Lazy `_shape()` (`text_line.cpp:117-146`) runs when dirty or the buffer was invalidated externally: tab align,
  then if overrun ≠ NO_TRIMMING: (FILL → fit_to_width + JUSTIFICATION_AWARE) + set ellipsis char (first char, or
  U+2026 if empty) + overrun trim; else FILL → fit_to_width.
- Dirtying rules: `set_width` dirties only if FILL or overrun active (`text_line.cpp:350-358`);
  `set_horizontal_alignment` dirties only when switching to/from FILL (`text_line.cpp:291-300`);
  `set_ellipsis_char` keeps only the first character with a warning (`text_line.cpp:333-344`); add/clear/
  direction/orientation/bidi/preserve setters always dirty.
- `draw(canvas, pos, color, oversampling)` (`text_line.cpp:394-439`): `pos` is the top-left; alignment offset
  only when width > 0: CENTER `floor((width-len)/2)` if it fits else right-aligned for RTL; RIGHT `width-len`;
  then baseline `+ascent`; clips to `[0, width]`.
- `get_size()` = shaped size; `get_object_rect(key)` applies the same alignment + ascent offset
  (`text_line.cpp:246-289`). `hit_test(x)` ignores alignment (`text_line.cpp:488-492`).
- `duplicate()` copies the RID via `shaped_text_duplicate` and settings (`text_line.cpp:156-172`).

#### TextParagraph

**Coverage reference — Godot `TextParagraph`** (declared `scene/resources/text_paragraph.h:40` (`: RefCounted`); binds `scene/resources/text_paragraph.cpp:36`; reference `doc/classes/TextParagraph.xml`). Holds a paragraph of text.

| Configurable aspect (Godot property) | Type | Default | Bound at `text_paragraph.cpp` |
|---|---|---|---|
| `alignment` | HorizontalAlignment | `0` | 83 |
| `break_flags` | TextServer.LineBreakFlag (flags) | `3` | 90 |
| `custom_punctuation` | String | `""` | 53 |
| `direction` | TextServer.Direction | `0` | 44 |
| `ellipsis_char` | String | `"…"` | 104 |
| `justification_flags` | TextServer.JustificationFlag (flags) | `163` | 95 |
| `line_spacing` | float | `0.0` | 130 |
| `max_lines_visible` | int | `-1` | 125 |
| `orientation` | TextServer.Orientation | `0` | 58 |
| `preserve_control` | bool | `false` | 68 |
| `preserve_invalid` | bool | `true` | 63 |
| `text_overrun_behavior` | TextServer.OverrunBehavior | `0` | 100 |
| `width` | float | `-1.0` | 109 |

Operations (Godot methods, 36): `add_object(key, size, inline_align, length, baseline)`, `add_string(text, font, font_size, language, meta)`, `clear()`, `clear_dropcap()`, `draw(canvas, pos, color, dc_color, oversampling) const`, `draw_dropcap(canvas, pos, color, oversampling) const`, `draw_dropcap_outline(canvas, pos, outline_size, color, oversampling) const`, `draw_line(canvas, pos, line, color, oversampling) const`, `draw_line_outline(canvas, pos, line, outline_size, color, oversampling) const`, `draw_outline(canvas, pos, outline_size, color, dc_color, oversampling) const`, `duplicate() const`, `get_dropcap_lines() const`, `get_dropcap_rid() const`, `get_dropcap_size() const`, `get_inferred_direction() const`, `get_line_ascent(line) const`, `get_line_count() const`, `get_line_descent(line) const`, `get_line_object_rect(line, key) const`, `get_line_objects(line) const`, `get_line_range(line) const`, `get_line_rid(line) const`, `get_line_size(line) const`, `get_line_underline_position(line) const`, `get_line_underline_thickness(line) const`, `get_line_width(line) const`, `get_non_wrapped_size() const`, `get_range() const`, `get_rid() const`, `get_size() const`, `has_object(key) const`, `hit_test(coords) const`, `resize_object(key, size, inline_align, baseline)`, `set_bidi_override(override)`, `set_dropcap(text, font, font_size, dropcap_margins, language)`, `tab_align(tab_stops)`.

Role: multi-line layout with optional drop cap; thread-safe (`_THREAD_SAFE_CLASS_`,
`scene/resources/text_paragraph.h:42`). Defaults: break flags MANDATORY|WORD_BOUND; justification
WORD_BOUND|KASHIDA|SKIP_LAST_LINE|DO_NOT_SKIP_SINGLE_LINE (= 163); overrun NO_TRIMMING (`text_paragraph.h:58-61`).

`_shape_lines()` (`text_paragraph.cpp:157-300`), re-run when dirty or any buffer was invalidated:
1. Free line RIDs, tab-align the full buffer.
2. Drop cap: `h_offset = dropcap.width + margins.size.x + margins.position.x`, `v_offset` likewise vertical.
   While the dropcap is taller than the accumulated lines, break with `width - h_offset` (`dropcap_lines` counts
   them).
3. Remaining text broken at `width` from `start`; each line = `shaped_text_substr` + tab align.
4. Autowrap (WORD_BOUND or GRAPHEME_BOUND): `visible = max_lines_visible ≥ 0 ? min(max, n) : n`; if lines are
   hidden add ENFORCE_ELLIPSIS. FILL: justify lines `< jst_to_line` where `jst_to_line` = all if single line and
   DO_NOT_SKIP_SINGLE_LINE, else `visible-1` with SKIP_LAST_LINE, or last line with visible chars with
   SKIP_LAST_LINE_WITH_VISIBLE_CHARS; the last visible line is overrun-trimmed. Non-FILL: only the last visible
   line is trimmed, and only when lines are hidden.
5. No autowrap: every line is (justified + trimmed + re-justified with CONSTRAIN_ELLIPSIS when FILL) or trimmed.
- `get_size()` (`text_paragraph.cpp:588-635`): over visible lines: max width (+h_offset on dropcap lines), sum of
  heights + `line_spacing` between lines; at least the dropcap height. `get_non_wrapped_size()` = whole buffer.
- `draw(canvas, pos, color, dc_color, oversampling)` (`text_paragraph.cpp:841-943`): per visible line,
  `y += ascent`, alignment (FILL right-aligns RTL lines; CENTER/RIGHT as TextLine) against
  `width > 0 ? width : get_size().x`, draw, `y += descent + line_spacing`. Draw-only setters (alignment
  non-FILL) do not re-shape.
- `hit_test(point)` (`text_paragraph.cpp:1048-1076`): finds the line whose vertical band contains y, returns
  `hit_test_position(x)` in it (no alignment offset), else the buffer end.
- Quirks to treat as upstream bugs, not requirements: dropcap lines shift *left* by h_offset in LTR
  (`text_paragraph.cpp:876`, also 706, 979); `draw` positions the dropcap with `margins.position.y / 2` while
  `draw_dropcap` uses `margins.position` (`text_paragraph.cpp:864` vs `1103`); vertical `hit_test` advances the
  wrong axis (`text_paragraph.cpp:1072`).

### 13.10 String utilities and structured text

- `parse_structured_text(parser, args, text)` → `[Vector3i(start, end, direction)]` used as BiDi override
  (`ts:2150-2304`): URI splits at `\ / . : & = @ ? #` (separators LTR, parts AUTO); FILE at `\ / :`; EMAIL keeps
  the local part whole then splits domain at `.`; LIST splits by `args[0]` with INHERITED; GDSCRIPT separates
  identifiers, string literals (quotes LTR) and `#` comments; DEFAULT/CUSTOM → one INHERITED range. Controls
  expose this as `structured_text_bidi_override` and use it so paths/URLs render in LTR segment order inside RTL UI.
- `string_to_upper/lower/title(str, lang)`: ICU locale-aware (Turkish i, Greek final sigma) in adv; plain
  `to_upper/to_lower/capitalize` in fb (`fb:5252-5262`).
- `strip_diacritics`: adv NFKD + drop combining class ≠ 0 (`adv:7930-7966`); base table-driven fallback skips
  U+02B0..036F and maps via a diacritics table (`ts:2119-2132`, table `ts:2011-2117`).
- `is_confusable(str, dict)` → index of the first dictionary word with the same ICU confusable skeleton, or -1
  (`adv:7858-7902`); `spoof_check(str)` → true if ICU spoof checks (recommended+inclusion set, moderately
  restrictive) flag it (`adv:7904-7928`); base class returns -1 / false (`tsh:609-610`).
- `is_valid_identifier`: UAX#31 with ZWJ/ZWNJ contexts in adv (`adv:8201`), else `String::is_valid_unicode_identifier`
  (`ts:2384-2386`); `is_valid_letter` = `is_unicode_letter` (`ts:2388-2390`).
- `format_number`, `parse_number`, `percent_sign` are deprecated forwarders to TranslationServer (`ts:2134-2148`).
- `name_to_tag`/`tag_to_name`: OT tag ↔ readable name; unknown tags as `custom_xxxx` (`ts:727-745`); adv registers
  readable names for all registered OT features/axes (`adv:532-783`).

### 13.11 What luna must implement (capability summary)

Required behaviour: font stack with fallback and cycle rejection; variable-font axes, embolden, transform,
spacing, baseline offset; shaping with ligatures/kerning/marks; UAX#9 BiDi with per-segment overrides; UAX#24 script
itemization; UAX#14 line breaking with dictionary segmentation for th/lo/km/my/CJK; UAX#29 grapheme/word breaks;
kashida + inter-word justification; ellipsis trimming rules; caret/selection/hit-test geometry; hex boxes for
missing glyphs; oversampled rasterisation into atlases with subpixel positioning; MSDF; colour emoji; system font
lookup and per-script fallback. Incidental: RID handles, `TextServerManager`, Fallback server, FontFile's
property-path serialisation, LRU sizes, BMFont OEM tables (only needed if luna imports BMFont).

### 13.12 Oracles

`tests/servers/test_text_server.cpp` (whole suite under `TOOLS_ENABLED`, `:34`; loops over every registered
interface and skips by feature):

| Case | Location | Checks / reusable expected values |
|---|---|---|
| Loading fonts | `:45-59` | `create_font` + `font_set_data_ptr(Inter)` yields valid RID |
| Font fallback | `:61-111` | fonts [Inter, NotoSansThai], system fallback off, text `"คนอ้วน khon uan ראה"`, size 16: glyphs with start < 6 use font 2 (Thai), 6 < start < 16 font 1, start > 16 (Hebrew, unsupported) have `font_rid == RID()` and `index == codepoint`; all `font_size == 16`, ranges within text |
| BiDi | `:113-160` | `"Arabic (اَلْعَرَبِيَّةُ, al-ʿarabiyyah)"` with [Inter, Vazirmatn]: graphemes start < 7 LTR, 8 < start < 23 RTL, start > 26 LTR |
| Line break and align points: substr char breaks | `:162-217` | `"Xtest"+"xs"` size 10: `substr(1,5)` char breaks `[2,3,4,5,6]`; full `[1..7]`; `string_get_character_breaks("Xtestxs") = [1..7]` |
| — emoji ZWJ sequence | `:219-254` | (break iterators) `"X❤️‍🔥"+"xs"`: substr(1,5) `[5,6]`; full `[1,5,6,7]`; string `[1,5,6,7]` |
| — flags, Latin | `:256-286` | `"Test test long text long text\n"`: 30 glyphs; glyphs 4,9,14,19,24 SOFT+SPACE only; 29 HARD+SPACE (no SOFT); others no flags |
| — flags, Arabic with tatweel | `:288-328` | `"الحمـد"`: 6 glyphs, no flags; after justification ops (kashida) glyph 1 has ELONGATION only |
| — Arabic without tatweel | `:330-371` | `"الحمد"`: 5 glyphs; after kashida ops 6 glyphs, glyph 1 VIRTUAL+ELONGATION |
| — Arabic sentence | `:373-425` | `"الحمـد الرياضي العربي"`: 21 glyphs, 6 and 14 SOFT+SPACE; after kashida 23 glyphs: 7,16 SOFT+SPACE; 3,9 VIRTUAL+ELONGATION; 18 ELONGATION |
| — Thai with spaces | `:427-453` | `"เป็น ภาษา ราชการ และ ภาษา"`: 25 glyphs, 4,9,16,20 SOFT+SPACE |
| — Thai dictionary breaks | `:455-481` | `"เป็นภาษาราชการและภาษา"`: 25 glyphs, 4,9,16,20 SOFT+SPACE+VIRTUAL (inserted break glyphs) |
| — break line @90px | `:483-516` | `get_line_breaks(90)` and `_adv({90},0,false)` both equal: `"            เมาส์ตัวนี้"`→`[0,17,17,23]`; `"              กู้ไฟล์"`→`[0,17,17,21]`; `"             ไม่มีคำ"`→`[0,18,18,20]`; `"             ไม่มีคำพูด"`→`[0,18,18,23]`; `"            ไม่มีคำ"`→`[0,17,17,19]`; `"         มีอุปกรณ์\nนี้"`→`[0,11,11,19,19,22]`; `"الحمدا لحمدا لحمـــد"`→`[0,13,13,20]`; `"         الحمد test"`→`[0,15,15,19]`; `"الحمـد الرياضي العربي"`→`[0,7,7,15,15,21]`; `"test \rtest"`→`[0,6,6,10]`; `"test\r test"`→`[0,5,5,10]`; `"test\r test \r test"`→`[0,5,5,12,12,17]` |
| — trim flags @90px | `:518-551` | MANDATORY|WORD_BOUND plus: `"test \rtest"` S+E→`[0,4,6,10]`, S→`[0,6,6,10]`; `"test\r test"` S+E→`[0,4,6,10]`, E→`[0,4,5,10]`; `"test\r test \r test"` S+E→`[0,4,6,10,13,17]`, S→`[0,5,6,12,13,17]`, E→`[0,4,5,10,12,17]`, none→`[0,5,5,12,12,17]` (S = TRIM_START_EDGE_SPACES, E = TRIM_END) |
| Line breaking | `:557-666` | `"test test test"` width 1 → `[0,5,5,10,10,14]`; width 35 with trims → `[0,4,5,9,10,14]`; `"Word Wrap"` width 43 → `[0,5,5,9]`; with trims `[0,4,5,9]`; +ADAPTIVE with trims `[0,4,5,9]`; ADAPTIVE without trims `[0,4,4,5,5,9]` |
| Justification | `:668-735` | width 100 WORD_BOUND: `"الحمد"` unchanged width without KASHIDA, grows (≤100) with KASHIDA; `"الحمد test"` and `"test test"` grow to ≤100 |
| Unicode identifiers | `:737-756` | `-30,100,10.1,10,1,1e2,1e-2,1e2e3,0xAB` false; `AB,Test1` true; `1Test,Test*1` false; `test_testeT` true; `test_tes teT` false; Arabic, Arabic+Latin, Cyrillic, `_test`, accented Latin true; with UNICODE_IDENTIFIERS: Persian ZWNJ, Malayalam ZWNJ, Sinhala ZWJ identifiers valid |
| Unicode letters | `:758-847` | first non-letter index: `-30`→0, `a.1`→1, `a,1`→1, `1e-2`→0, `«`→0, `AB`→none, `Test1`→4, `Te*st`→2, `test_teste`→4, `test test`→4; Arabic/Cyrillic/CJK/accented → none |
| Strip diacritics | `:849-870` | Arabic harakat removed (shaping servers); Latin/Greek/Cyrillic tables, e.g. `"pêches épinards…"`→`"peches epinards…"`, `ǢǼ`→`ÆÆ`, `ẖ ẗẘẙẛ`→`h twys` |
| Word break | `:872-977` | `"linguistically similar and effectively form"` en → `[0,14,15,22,23,26,27,38,39,43]`; Thai `"เป็นภาษาราชการและภาษาประจำชาติของประเทศไทย"` th → `[0,4,4,8,8,14,14,17,17,21,21,26,26,30,30,33,33,42]`; character breaks of `"U+2764 U+FE0F U+200D U+1F525 ; 13.1 # ❤️‍🔥"` = 1..38 then 42 (39 entries) |
| Buffer invalidation | `:979-1015` | add "T" → 1 glyph; add object → 2; add "B" → 3 (adding after shaping re-shapes) |

`tests/scene/test_fontfile.cpp`: `:41-87` dynamic font getters (Noto Sans Hebrew: name, style "Regular", weight
400, stretch 100, empty OT features, full `ot_name_strings["en"]` dictionary, metrics at size 10/100 listed in
13.4); `:89-126` invalid paths load OK with empty data; Inter woff2 size 111268 bytes, name "Inter"; glyph index ≠ 0
for `a b ă Ψ Ж &`, = 0 for U+4416, U+5555, U+2901.

No unit tests exist for `TextLine`, `TextParagraph`, `FontVariation`, `SystemFont` or `TextServerManager`
(grep of `tests/` finds none); they are covered indirectly by `tests/scene/test_label.cpp`,
`test_rich_text_label.cpp`, `test_text_edit.cpp` (see their sections). luna should add its own tests for
TextParagraph line metrics, max_lines_visible + ellipsis, FILL justification skip rules, and FontVariation
invalidation → `changed`.

## 14. Accessibility (AccessKit integration)

Godot 4.5+ exposes the scene's UI to screen readers through an `AccessibilityServer`
(`servers/display/accessibility_server.h:37`) whose production implementation is
`AccessibilityServerAccessKit` (`drivers/accesskit/accessibility_server_accesskit.cpp`). The server is a
retained tree of *elements* (RIDs) mirrored into AccessKit nodes; scene nodes fill their element when they get
`NOTIFICATION_ACCESSIBILITY_UPDATE`. There are no Godot unit tests for accessibility: the only hit for
`accessibility` under `tests/` is an include in `tests/test_main.cpp:44`. Everything below must be verified with
scenario tests written for luna (build tree → assert roles/names/actions).

### 14.1 Enablement, modes and platforms

| Item | Source | Behaviour |
|---|---|---|
| Project setting `accessibility/general/accessibility_support` | `core/config/project_settings.cpp:1711` | enum `Auto (When Screen Reader is Running)`=0, `Always Active`=1, `Disabled`=2; read in `main/main.cpp:3314` into `AccessibilityServer::set_mode`. Maps to `AccessibilityMode` `ACCESSIBILITY_AUTO/ALWAYS/DISABLED` (`servers/display/accessibility_server_enums.h:35-39`). |
| `accessibility/general/updates_per_second` | `core/config/project_settings.cpp:1712` | default 60 (range 1-100); throttles tree pushes (`scene/main/scene_tree.cpp:2059`, `:304-317`). |
| `accessibility/general/accessibility_driver` | `core/config/project_settings.cpp:1713` | `accesskit` (default) or `dummy`; selected in `main/main.cpp:3319`. |
| `SceneTree::is_accessibility_supported()` | `scene/main/scene_tree.cpp:226-236` | false if the DisplayServer lacks `FEATURE_ACCESSIBILITY_SCREEN_READER` (`servers/display/display_server_enums.h:80`) or mode is Disabled. Gates element creation on enter/exit tree (`scene/main/node.cpp:111-118`, `:196-206`). |
| `SceneTree::is_accessibility_enabled()` | `scene/main/scene_tree.cpp:213-224` | additionally requires, in Auto mode, `DisplayServer::accessibility_screen_reader_active() == 1` (`servers/display/display_server.h:554`, default -1 = unknown). |
| Platforms | `platform/windows/display_server_windows.cpp:200`, `platform/macos/display_server_macos.mm:858`, `platform/linuxbsd/x11/display_server_x11.cpp:234`, `platform/linuxbsd/wayland/display_server_wayland.cpp:330` | Only desktop display servers report the feature; AccessKit is linked from `platform/{windows,macos,linuxbsd}/detect.py`. **The web platform has no accessibility support** (no `FEATURE_ACCESSIBILITY_SCREEN_READER` in `platform/web`). |
| Adapters | `drivers/accesskit/accessibility_server_accesskit.cpp:33-39` | Windows: `accesskit_windows_subclassing_adapter_new(HWND)`; macOS: `accesskit_macos_subclassing_adapter_for_window`; Linux/BSD: `accesskit_unix_adapter_new` (AT-SPI) with an extra deactivation callback. |
| OS preference queries | `servers/display/display_server.h:551-553` | `accessibility_should_increase_contrast/reduce_animation/reduce_transparency` (-1 unknown, 0/1) — exposed but not consumed by `scene/gui`. |

The DisplayServer keeps thin forwarding wrappers with the old `accessibility_*` names
(`servers/display/display_server.h:547-575`) for compatibility; new code calls `AccessibilityServer` directly.

### 14.2 Element lifecycle and update model

- **Lazy creation**: `Node::get_accessibility_element()` creates a `ROLE_CONTAINER` element in the node's
  window on first use (`scene/main/node.cpp:3742-3752`). Controls change the role in their update
  notification. Sub-elements (items, tabs, text runs, title bars) are created with
  `create_sub_element(parent, role, insert_pos)` (`servers/display/accessibility_server.h:73`) and owned by the
  control, which frees them on invalidation.
- **Invalidation**: `NOTIFICATION_ACCESSIBILITY_INVALIDATE` frees the element (`scene/main/node.cpp:70-75`);
  exiting the tree frees it and removes the node from the change queue (`scene/main/node.cpp:196-206`).
- **Change queue**: `queue_accessibility_update()` (`scene/main/node.cpp:3736-3740`) inserts the node's
  ObjectID into `SceneTree::accessibility_change_queue` (`scene/main/scene_tree.cpp:242-250`). Entering the
  tree also queues the parent (or the window for a root) and forces an immediate flush
  (`scene/main/node.cpp:111-118`). Every property setter that affects what a reader sees calls
  `queue_accessibility_update()` (e.g. `Control::set_accessibility_name`, `scene/gui/control.cpp:2804-2811`).
- **Flush**: once per frame `SceneTree::_flush_accessibility_changes()` (`scene/main/scene_tree.cpp:304-317`,
  called at `:737`) checks `is_accessibility_enabled()`, throttles to `1000 / updates_per_second` ms unless a
  force flag is set, then calls `AccessibilityServer::update_if_active(callback)`. AccessKit calls back per
  native window only if a reader is attached (`drivers/accesskit/accessibility_server_accesskit.cpp:678-699`),
  and the callback `_process_accessibility_changes(window_id)` (`scene/main/scene_tree.cpp:252-302`) sends
  `NOTIFICATION_ACCESSIBILITY_UPDATE` to every queued node of that native window (nodes in invisible windows
  are dropped), then resolves the focused element: focused embedded subwindow → active popup (popups have no
  native focus) → `gui_get_focus_owner()->get_focused_accessibility_element()` or the window's own, and calls
  `update_set_focus` (`:282-298`).
- **Base node update**: `Node` sets name = node name and adds every child element as a child, skipping
  windows that are not visible embedded/popup windows and editor-owned nodes, unless
  `accessibility_override_tree_hierarchy()` is true (`scene/main/node.cpp:77-97`).
- **Focused sub-element**: controls with item-level focus override `get_focused_accessibility_element()`
  (`scene/gui/item_list.cpp:1236`, `tab_bar.cpp:394`, `tree.cpp:4863`, `popup_menu.cpp:1369`,
  `rich_text_label.cpp:2547`, `code_edit.cpp:52`) so the reader focus lands on the current item, not the list.
- **Actions**: `update_add_action(element, action, callable)` stores the callable per element. The AccessKit
  action callback (`drivers/accesskit/accessibility_server_accesskit.cpp:125-215`) converts action data to a
  Variant (custom action id, string value, numeric value, scroll hint, scroll unit, Point2 for scroll-to-point
  / set-scroll-offset, Dictionary for text selection) and invokes the callable with `call_deferred`
  (`:211`) — actions always run on the main thread, a frame later. A `SCROLL_INTO_VIEW` on a text run without
  its own action is redirected to the parent text field with the run range as data (`:133-138`).
- **Text runs**: `create_sub_text_edit_elements(parent, shaped_text, min_height, insert_pos, is_last_line)`
  (`servers/display/accessibility_server.h:74`; impl `drivers/accesskit/accessibility_server_accesskit.cpp:317`)
  creates one `TEXT_RUN` element per TextServer run of a shaped line, split into sub-runs shorter than 254
  characters at word boundaries (AccessKit limit, `:372-407`), ordered visually for RTL runs (`:410-418`), with
  UTF-8 character lengths, word starts, and per-character positions/widths derived from grapheme advances
  (`:436-470`). This is why the TextServer must expose runs (`shaped_get_run_range`, `shaped_get_run_glyph_range`,
  `shaped_get_run_text`, `shaped_get_run_direction`) — luna's text layer needs the same.
- **Window**: role `WINDOW`, name from title, `FLAG_MODAL` = exclusive, `ACTION_FOCUS`, `FLAG_HIDDEN` when
  invisible (`scene/main/window.cpp:1583-1592`). Embedded windows and popups also get transform/bounds in
  the embedder and a `TITLE_BAR` sub-element sized by theme constant `title_height` (`:1594-1605`); native
  windows get bounds from the window size and a `STATIC_TEXT` sub-element used for live announcements:
  `Window::accessibility_announcement(text)` sets its name and `LIVE_ASSERTIVE`, otherwise `LIVE_OFF`
  (`:1606-1620`).

### 14.3 Enums (`servers/display/accessibility_server_enums.h`)

| Enum | Values (in order, starting at 0) | Line |
|---|---|---|
| `AccessibilityMode` | AUTO, ALWAYS, DISABLED | 35 |
| `AccessibilityRole` | UNKNOWN, DEFAULT_BUTTON, AUDIO, VIDEO, STATIC_TEXT, CONTAINER, PANEL, BUTTON, LINK, CHECK_BOX, RADIO_BUTTON, CHECK_BUTTON, SCROLL_BAR, SCROLL_VIEW, SPLITTER, SLIDER, SPIN_BUTTON, PROGRESS_INDICATOR, TEXT_FIELD, MULTILINE_TEXT_FIELD, COLOR_PICKER, TABLE, CELL, ROW, ROW_GROUP, ROW_HEADER, COLUMN_HEADER, TREE, TREE_ITEM, LIST, LIST_ITEM, LIST_BOX, LIST_BOX_OPTION, TAB_BAR, TAB, TAB_PANEL, MENU_BAR, MENU, MENU_ITEM, MENU_ITEM_CHECK_BOX, MENU_ITEM_RADIO, IMAGE, WINDOW, TITLE_BAR, DIALOG, TOOLTIP, REGION, TEXT_RUN | 41 |
| `AccessibilityPopupType` | MENU, LIST, TREE, DIALOG | 91 |
| `AccessibilityFlags` | HIDDEN, MULTISELECTABLE, REQUIRED, VISITED, BUSY, MODAL, TOUCH_PASSTHROUGH, READONLY, DISABLED, CLIPS_CHILDREN | 98 |
| `AccessibilityAction` | CLICK, FOCUS, BLUR, COLLAPSE, EXPAND, DECREMENT, INCREMENT, HIDE_TOOLTIP, SHOW_TOOLTIP, SET_TEXT_SELECTION, REPLACE_SELECTED_TEXT, SCROLL_BACKWARD, SCROLL_DOWN, SCROLL_FORWARD, SCROLL_LEFT, SCROLL_RIGHT, SCROLL_UP, SCROLL_INTO_VIEW, SCROLL_TO_POINT, SET_SCROLL_OFFSET, SET_VALUE, SHOW_CONTEXT_MENU, CUSTOM | 111 |
| `AccessibilityLiveMode` | OFF, POLITE, ASSERTIVE | 136 |
| `AccessibilityScrollUnit` | ITEM, PAGE | 142 |
| `AccessibilityScrollHint` | TOP_LEFT, BOTTOM_RIGHT, TOP_EDGE, BOTTOM_EDGE, LEFT_EDGE, RIGHT_EDGE | 147 |

The AccessKit driver maps roles and actions through `role_map`/`action_map`; unmapped roles become
`ACCESSKIT_ROLE_UNKNOWN`, unmapped actions `ACCESSKIT_ACTION_CLICK`
(`drivers/accesskit/accessibility_server_accesskit.cpp:37-50`).

### 14.4 Server API surface (`servers/display/accessibility_server.h`)

Lifecycle: `window_create/destroy` (`:70-71`), `create_element(window, role)` (`:72`), `create_sub_element`
(`:73`), `create_sub_text_edit_elements` (`:74`), `has_element`, `free_element`, `element_set/get_meta`
(`:75-79`), `update_if_active(callable)` (`:81`), `get_window_root`, `update_set_focus` (`:83-84`), window
rect/focus/activation callbacks (`:86-90`).

Per-element setters (`:92-162`): role, name, braille label, braille role description, extra info, description,
value, tooltip, bounds (local Rect2), transform (Transform2D relative to parent element), add child; relations
`add_related_controls/details/described_by/flow_to/labeled_by/radio_group`, `set_active_descendant`,
`set_next_on_line/previous_on_line`, `set_member_of`, `set_in_page_link_target`, `set_error_message`; live
mode; `add_action(action, callable)`, `add_custom_action(id, description)`; table row/column count and index,
cell position and span; list item count/index/level/selected/expanded; popup type; checked; numeric value,
range, step, jump; scroll x/y and ranges; text decorations (underline, strikethrough, overline, colour),
text align, text selection (start element + char, end element + char); flags; class name; placeholder;
language; text/list orientation; keyboard shortcut text; URL; role/state description; colour value;
background/foreground colour.

### 14.5 Control-side API

- Properties on `Control` (see §2 API table): `accessibility_name`, `accessibility_description`,
  `accessibility_live`, `accessibility_controls_nodes`, `accessibility_described_by_nodes`,
  `accessibility_labeled_by_nodes`, `accessibility_flow_to_nodes`. Setters queue an update and refresh
  configuration warnings (`scene/gui/control.cpp:2804-2822`). `get_accessibility_name()` returns the
  translated name (`:2813-2815`).
- Effective name: `_get_accessibility_name()` = own name + " " + `parent->get_accessibility_container_name(this)`
  when the parent provides one (`scene/gui/control.cpp:266-273`); the container name walks up parents and can
  be scripted via `_get_accessibility_container_name` (`:2795-2802`). `GraphNode` supplies slot information
  this way (`scene/gui/graph_node.cpp:1183`). Overrides add content fallbacks: Button = name / text /
  "name: text" / tooltip (`scene/gui/button.cpp:156-166`); LineEdit = placeholder when unnamed
  (`scene/gui/line_edit.cpp:1217-1224`); also `link_button.cpp:210`, `popup_menu.cpp:1378`,
  `spin_box.cpp:57` (SpinBoxLineEdit), `split_container.cpp:325` (dragger), `text_edit.cpp:745`,
  `graph_node.cpp:561`, `scene/main/window.cpp:1521`.
- Configuration warnings check that the name is non-empty, does not contain the class name, and has no
  control characters (`scene/gui/control.cpp:275-292`).
- Base update for every Control (`scene/gui/control.cpp:4422-4489`): name, description, live, transform
  (`get_transform()`), bounds `(0,0,size)`, tooltip text, `FLAG_CLIPS_CHILDREN` = `clip_contents`,
  `FLAG_TOUCH_PASSTHROUGH` = `mouse_filter == PASS`; actions FOCUS/BLUR when focusable, SHOW/HIDE_TOOLTIP and
  SCROLL_INTO_VIEW always (scroll-into-view calls `ensure_control_visible` when the direct parent is a
  ScrollContainer, `:4403-4407`); during a drag, extra info announcing whether the drag data can be dropped here; relation
  lists resolved from NodePaths. `CanvasItem` sets `FLAG_HIDDEN` from visibility (`scene/main/canvas_item.cpp:377`).
- Keyboard drag and drop: action `ui_accessibility_drag_and_drop` (no default binding,
  `core/input/input_map.cpp:435`, `:531`). Viewport handles it on the focused control
  (`scene/main/viewport.cpp:2354-2358`, `:2392-2396`): first press calls `Control::accessibility_drag()`
  (forces a drag start with data from `get_drag_data(INF,INF)` and announces "%s grabbed…",
  `scene/gui/control.cpp:2765-2783`), the second calls `accessibility_drop()` → `gui_perform_drop_at(INF, this)`
  (`:2785-2793`). Position `(INF, INF)` is the convention for "keyboard, no pointer position".
- `VBoxContainer::add_margin_child(label, control)` names the control after the label
  (`scene/gui/box_container.cpp:446-460`); ColorPicker names all its internal widgets
  (`scene/gui/color_picker.cpp:299-308`, `:2109-2253`).

### 14.6 Per-control roles, sub-elements and actions

Every `scene/gui/*.cpp` file that touches the accessibility server (exhaustive grep of `update_set_role`,
`create_sub_element`, `create_sub_text_edit_elements`, `update_add_action` and other `update_*` calls). Files
not listed (e.g. most containers other than those below, TextureRect, NinePatchRect, Separator, ReferenceRect,
GraphEdit, FileDialog, VirtualJoystick) only inherit the Control/Container defaults.

| File | Role(s) | Sub-elements | Actions | Other state set |
|---|---|---|---|---|
| `container.cpp` | REGION when its `accessibility_region` flag is set, else CONTAINER (`:218-222`) | — | — | — |
| `panel.cpp` | PANEL (`:42`) | — | — | — |
| `color_rect.cpp` | (container default) | — | — | colour value (`:55`) |
| `label.cpp` | STATIC_TEXT (`:725`) | — | — | value = displayed text, text align (`:726-727`) |
| `base_button.cpp` | BUTTON (`:143`) | — | CLICK (`:145`) | DISABLED flag, checked when toggle_mode, radio-group relations to every ButtonGroup member, tooltip with shortcut text (`:146-165`) |
| `button.cpp` | DEFAULT_BUTTON for the dialog's default button (`:177`) | — | — | name fallback (`:156`) |
| `check_box.cpp` | RADIO_BUTTON when in a ButtonGroup, else CHECK_BOX (`:90-92`) | — | — | — |
| `check_button.cpp` | CHECK_BUTTON (`:93`) | — | — | — |
| `link_button.cpp` | LINK (`:229`) | — | — | URL (`:231`) |
| `menu_button.cpp` | BUTTON (`:149`) | — | — | popup type MENU (`:150`) |
| `option_button.cpp` | BUTTON (`:88`) | — | — | popup type (`:89`) |
| `range.cpp` | SPIN_BUTTON (`:119`) | — | DECREMENT, INCREMENT, SET_VALUE (`:127-129`) | num value, range, step (1 when step ≤ 0) (`:120-125`) |
| `slider.cpp` | SLIDER (`:250`) | — | (Range's) | — |
| `scroll_bar.cpp` | SCROLL_BAR (`:266`) | — | (Range's) | — |
| `progress_bar.cpp` | PROGRESS_INDICATOR (`:66`) | — | (Range's) | — |
| `texture_progress_bar.cpp` | PROGRESS_INDICATOR (`:442`) | — | (Range's) | — |
| `spin_box.cpp` | SPIN_BUTTON (`:75`) | — | DECREMENT, INCREMENT (`:86-87`) | description, live, num value/range/step/jump (`:76-85`) |
| `split_container.cpp` (dragger) | SPLITTER (`:338`) | — | DECREMENT, INCREMENT, SET_VALUE (`:347-349`) | num value = split offset (`:345`) |
| `scroll_container.cpp` | REGION when `accessibility_region` is set, else SCROLL_VIEW (`:490-492`) | — | SCROLL_DOWN/LEFT/RIGHT/UP, SET_SCROLL_OFFSET (`:495-499`) | — |
| `line_edit.cpp` | TEXT_FIELD (`:1249`) | text runs of the shaped line (`:1326`) | SET_TEXT_SELECTION, REPLACE_SELECTED_TEXT, SET_VALUE, SHOW_CONTEXT_MENU (`:1256-1259`) | placeholder, READONLY flag, language, text selection (`:1252-1333`) |
| `text_edit.cpp` | MULTILINE_TEXT_FIELD (`:764`) | text runs per wrapped line (`:255`) | SET_TEXT_SELECTION, REPLACE_SELECTED_TEXT, SET_VALUE, SHOW_CONTEXT_MENU, SCROLL_DOWN/LEFT/RIGHT/UP, SET_SCROLL_OFFSET (`:770-779`); SCROLL_INTO_VIEW on runs (`:820`) | placeholder, READONLY, text selection across runs (`:766-833`) |
| `code_edit.cpp` | completion popup: MENU (`:100`) with CONTAINER (`:104`) and MENU_ITEM options (`:204-208`) | — | — | list item count/index/level/selected, bounds, names (`:193-211`) |
| `rich_text_label.cpp` | CONTAINER root (`:2591`), TABLE for tables (`:2400`) | paragraph CONTAINER (`:2253`), STATIC_TEXT runs (`:2298`), IMAGE (`:2370`), TABLE (`:2394`), ROW (`:2414`), CELL (`:2433`), CONTAINER (`:2606`) | per text/image/table: FOCUS, BLUR, SCROLL_INTO_VIEW (`:2304-2409`); root: SHOW_CONTEXT_MENU, SCROLL_DOWN/UP, SET_SCROLL_OFFSET (`:2593-2596`) | value, names (image alt), table row/column counts, cell positions (`:2299-2445`) |
| `item_list.cpp` | LIST_BOX (`:1328`) | CONTAINER (`:1338`), LIST_BOX_OPTION per item (`:1350`) | list: SCROLL_DOWN/UP/LEFT/RIGHT, SET_SCROLL_OFFSET (`:1331-1335`); items: SCROLL_INTO_VIEW, FOCUS, BLUR (`:1354-1356`) | item count, MULTISELECTABLE flag, item index/level/selected/name/tooltip (`:1329-1364`) |
| `tree.cpp` | TREE (`:5044`) | TREE_ITEM rows (`:4900`), CELL per column (`:4929`), BUTTON per cell button (`:4988`), COLUMN_HEADER (`:5062`), CONTAINER (`:5081`) | rows: COLLAPSE, EXPAND (`:4908-4909`); cells: SCROLL_INTO_VIEW, FOCUS, BLUR, COLLAPSE, EXPAND, SET_VALUE (string), CLICK (check), DECREMENT/INCREMENT/SET_VALUE (range), CLICK (custom) (`:4934-4977`); buttons: CLICK (`:4991`); tree: scroll actions (`:5046-5050`) | row index, level, expanded, selected, cell position, text align, tooltip, value, checked, num value/range/step, custom bg/fg colours, column/row counts (`:4904-5095`) |
| `tab_bar.cpp` | TAB_BAR (`:454`) | TAB per tab (`:388`, `:461`) | tabs: SCROLL_INTO_VIEW, FOCUS (`:466-467`) | tab count, index, name, selected, DISABLED/HIDDEN flags, tooltip, bounds (`:455-476`) |
| `tab_container.cpp` | — | TAB_PANEL per child (`:123`) | — | panel added as child, `controls`/`labeled_by` relations between tab and panel, HIDDEN flag (`:120-130`) |
| `menu_bar.cpp` | MENU_BAR (`:298`) | — | — | — |
| `popup_menu.cpp` | MENU (`:1406`) | CONTAINER (`:1417`), item per entry (`:1434`) with role MENU_ITEM / MENU_ITEM_CHECK_BOX / MENU_ITEM_RADIO (`:1451-1458`) | items: CLICK (`:1463`) | item count, checked, index, level, selected, name, DISABLED, tooltip (`:1414-1470`) |
| `dialogs.cpp` | DIALOG (`:62`) | — | — | — |
| `color_picker.cpp` | COLOR_PICKER (`:96`); preset swatches and ColorPickerButton: BUTTON (`:2451`, `:2592`) | — | — | colour value (`:97`), popup type DIALOG on the button (`:2452`) |
| `graph_node.cpp` | LIST (`:631`) | — | CUSTOM actions per slot (`:632-636`) for keyboard connection | container names for slots (`:1183`) |
| `video_stream_player.cpp` | VIDEO (`:138`) | — | — | — |

### 14.7 What luna needs

Behaviour (required): every widget kind exposes the role, name, value/state and actions listed in §14.6,
item-level focus follows keyboard focus, text fields expose per-character geometry and selection, live
announcements reach the reader, and keyboard drag and drop works without a pointer. Incidental: the
RID-element API shape, the change-queue implementation, and the choice of AccessKit's C binding.

- A retained accessibility tree keyed by stable ids per UI node and per sub-item, filled by a per-node
  "describe" pass that only runs for dirty nodes and only when a reader is attached — mirroring the
  change-queue + throttle design (`scene/main/scene_tree.cpp:242-317`). In ECS terms this is a system over a
  dirty-marker component, cheap enough to leave enabled in Auto mode.
- Actions arrive asynchronously from the platform adapter and must be marshalled back to the main loop
  (`call_deferred`, `drivers/accesskit/accessibility_server_accesskit.cpp:211`).
- Text controls must expose per-run character geometry from the shaping engine
  (`drivers/accesskit/accessibility_server_accesskit.cpp:360-470`); design luna's text layout API with run
  ranges, run direction and grapheme advances from day one.
- The Rust `accesskit` crate (the C API Godot uses is a binding of it) gives adapters for Windows, macOS
  and Unix; for the browser target luna must decide separately (Godot ships nothing for web).
