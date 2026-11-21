# Customising, writing and assembling widgets

Run these test suites from the workspace to follow the examples. They lay out the widgets in headless Apps, click them through the MCP Bridge, and check the resulting state, events and geometry through MCP and the C interface. The C examples build with `cc`.

```sh
cargo test -p luna-ui --test custom_surface
cargo test -p luna-capi --test custom_widgets
```

## Adapt a basic widget

Give a widget a theme with `UiStyle.theme`, or pick a type or variation with `UiStyle.type_name` or `UiStyle.variation`. For one button, set an item such as `font_color` with `style::set_override`. The theme cascade also looks at the widget's ancestors, project theme and default theme.

Attach additional drawing to a child. This example spans the button with a child that ignores mouse input. The button still receives presses and supplies its own text and pressed appearance. [Rust example](../../crates/luna-capi/tests/custom_widgets.rs).

```rust
fn decorate_button(registry: &mut Registry, button: Entity) {
    let child = spawn(registry, "control", Some(button)).unwrap();
    registry.get_mut::<UiPlace>(child).unwrap().anchors = [0.0, 0.0, 1.0, 1.0];
    registry.get_mut::<UiMouse>(child).unwrap().filter = MOUSE_IGNORE;
    let mut marker = DrawList::new();
    marker.circle([8.0, 8.0], 4.0, [0.2, 0.7, 0.4, 1.0], true, -1.0, true);
    set_draw(registry, child, &marker);
}
```

Script systems and C callbacks attach the same child by entity id. Give it the `control` kind and set `UiMouse.filter` to 2 (`MOUSE_IGNORE`). Put the list in a `UiDrawRequest` payload when sending from a system. An exclusive caller can encode the list from a blob with `luna.ui.api.v1.draw_set`. [Draw-list format](../../crates/luna-ui/docs/channel/UiDrawRequest.md).

## Write a widget kind

Create an entity carrying `UiKindDef` with a kind symbol and the default components new nodes should copy. The badge examples add their own `ClickCount` and a `UiInputLog`. Rust calls `luna_ui::spawn` and C calls `luna_ui_spawn`. The script spawns an entity with `UiKind` and attaches it under the screen root. Layout fills its defaults on the next frame. Add `UiPlace` when the widget has a fixed rect or minimum size. [Rust module](../../crates/luna-capi/tests/custom_widgets.rs) · [Script module](../../crates/luna-capi/tests/fixtures/custom-widgets/main.js) · [C module](../../crates/luna-capi/tests/c/ui_custom.c).

In the Update stage, read `UiEvent` with a cursor. The badge handles `input` from its own node. Argument `i[0]` identifies the platform record, and the payload is that `InputEvent`. The badge increments its counter on mouse release and publishes its own event kind. Match your own source and the input you handle so another widget's event leaves your state alone. Add `UiFocus` for keyboard focus and describe the name, value and actions with `UiA11y` and its blobs. [Input logging](../../crates/luna-ui/docs/component/UiInputLog.md) · [Accessibility](../../crates/luna-ui/docs/component/UiA11y.md).

Use a `UiMeasureDef` to register an API entry that answers a kind's minimum size at runtime. An `UiArrangerDef` registers a symbol and the entries that measure and place children. The node opts in with `UiArranger`. [Measure](../../crates/luna-ui/docs/component/UiMeasureDef.md) · [Arranger](../../crates/luna-ui/docs/component/UiArrangerDef.md).

### Measure and arrange with a C hot module

The badge example declares its callback API in `luna.module`. In `luna_module_load` it calls `provide_api` to register three chunk entries and `use_api` to take a handle to `luna.ui.layout.v1`. Its registration capability spawns `UiMeasureDef` for the badge kind and `UiArrangerDef` for the row. Set `UiKind.kind` on the badge and `UiArranger.arranger` on the parent to those symbols. [C source](../../crates/luna-capi/tests/c/ui_layout.c) · [Manifest](../../crates/luna-capi/tests/fixtures/c-layout/luna.module).

In `luna_module_api_call`, the badge supplies its intrinsic size and the row calls entry 0 of `luna.ui.layout.v1` to read each child's measure. The row sums the minimum widths and assigns consecutive slots. [Child record](../../crates/luna-ui/api/luna.ui.layout.v1.lock.json).

```sh
cargo test -p luna-capi --test custom_widgets a_c_hot_module_measures_and_arranges_existing_nodes
```

The test generates `luna_host.h` from the ABI description, compiles the shared library and loads it beside its manifest. It reads the row and child rects with `luna_ui_rect` before loading the module, while it is enabled and after disabling it. [ABI description](../../crates/luna-abi/abi.json) · [Test](../../crates/luna-capi/tests/custom_widgets.rs).

## Assemble a widget from parts

The counter composition stores `ClickCount` on its root. Its basic button is a child with `UiPart.owner` set to the root and `UiPart.part` set to `activate`. The system reads the button's `pressed` event, looks up the owner through `UiPart`, updates the root's count and emits a kind such as `js.assembled.clicked` from the root. Set the emitted event's `item` to the part when callers need to identify which part fired. The examples preserve the input's cause on the outer event. [Script composition](../../crates/luna-capi/tests/fixtures/custom-widgets/main.js).

A scene can author the same root and part. The `"&root"` entity reference follows the root when the prefab is instantiated. The instance responds to the same script system and emits `prefab.clicked`. [Counter prefab](../../crates/luna-capi/tests/fixtures/custom-widgets/counter.scene).

## Use the optional widget kit

Load `luna.ui_kit` to use its complete widgets. Rust can call the kit's spawn helpers directly. The `luna.ui_kit.widgets.v1` API exposes the same constructors, tab and page operations and dialog opening in exclusive calls from scripts and C. After creating a widget, set its root component or find a named `UiPart` to configure a basic control inside it. [Widget API](../../crates/luna-ui-kit/api/luna.ui_kit.widgets.v1.lock.json) · [Widget examples](../../crates/luna-ui-kit/tests/compositions.rs).

## Use the shared UI operations

| Operation | Static Rust | Script and C |
|---|---|---|
| Replace custom drawing | `draw::set_draw` with a `DrawList` | `UiDrawRequest` or API entry 5, `draw_set` |
| Emit an event and optional payload | `events::emit` | `UiEmitRequest` or entry 6, `event_emit` |
| Coalesce an event by source and kind | `events::queue` | `EventQueue` or entry 7, `event_queue` |
| Resolve a theme item | `style::resolve` | Entry 8, `theme_resolve` |

The entries belong to `luna.ui.api.v1`, minor 2. JavaScript calls them by name using `api.use`. In C, pass the entry index and its records to `luna_api_call`. Native hot modules use the same table through the Host API. [API records](../../crates/luna-ui/api/luna.ui.api.v1.lock.json) · [Module authoring](module-authoring.md) · [Scripting](scripting.md).

The three write entries run in an exclusive call. A declared system can send requests during Update, using `chunk.send` in scripts or `luna_commands_send_event` in C. List the request channels in the system's sends. Add them to `grants.send` in a sandboxed script's manifest. The UI applies them before layout in PostUpdate. Queued events flush in tree order at the end of PostUpdate and keep the first cause. Theme lookup is available in a chunk with the listed reads. [Script manifest](../../crates/luna-capi/tests/fixtures/custom-widgets/luna.module) · [Theme lookup](../../crates/luna-ui/docs/api/luna.ui.api.v1/theme_resolve.md).

## Follow the result

Use `ui.find` to locate the button by text and `ui.layout.explain` to identify its parent. Call `ui.input.click` with the button's entity. After a frame, read `UiEvent` through `script.eval` or use `luna_events_read` in C. The composition's event source is the root and its item is the part. Read the laid-out rect through `luna_ui_rect` in C. [MCP and C test](../../crates/luna-capi/tests/custom_widgets.rs).
