# Widgets are bundles of POD components, not a class hierarchy

A UI widget is an entity. Each capability it has (tree links, placement, being pressable, holding a range value, editing text, being focusable) is one POD component, and a widget kind such as "button" is only a named bundle of components plus the systems keyed by those components. Godot's classes (`CheckBox : Button : BaseButton : Control`) become spawn helpers. We chose this because R10.1a asks for luna's own architecture, and because only plain Registry data survives hot-plugging (a disabled `luna.ui` or an unloaded widget module leaves every widget intact), is visible to C, scripts, hot modules and MCP through the existing ECS reflection, and can be processed in row-range parallel queries.

## Considered options

- **A widget tree owned by the UI module (Godot, Masonry style)**: rejected. The tree would die with the module or need serialization, and every C and MCP operation would need its own API.
- **One component per Godot class**: rejected. It re-creates the inheritance chain as fat components and duplicates behaviour; here the press state machine of buttons, menu items, tabs and check boxes is one system over `UiPressable`.

## Consequences

- Items of lists, trees, tabs and menus are child entities, so agents and C query them like any widget.
- Godot's per-class virtual callbacks (`_gui_input`, `_draw`, `get_drag_data`) have no equivalent. Custom widgets use declarative components (mouse filter, drag source, drop target), the input event log and the `draw` blob instead. A consumption decision that depends on a custom widget's state at dispatch time cannot be expressed; built-in widgets decide inside `luna.ui`.
- Godot's theme type names are kept as theme data names, so themes map one to one.
