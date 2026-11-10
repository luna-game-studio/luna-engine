//! Widget kinds are Registry data: a `UiKindDef` entity names a kind, and its other components are
//! the values a new node of the kind starts with. Any module adds a kind by spawning one.

use luna_ecs::{
    ChangeFeed, ChangeLogKey, Component, ComponentId, Entity, Hierarchy, Poll, Registry, component,
};

use crate::*;

component! {
    /// A widget kind named `name` (a symbol). The entity's other components are the kind's
    /// defaults: a new node gets a copy of each, then `UiBase` for what is still missing.
    pub struct UiKindDef { pub name: u32 }
}

/// The built-in kinds: name, theme type (Godot class), and the defaults beyond `UiBase`.
fn builtin(registry: &mut Registry) {
    // Containers pass the mouse (Godot's panel container stops it) and propagate their maximum.
    let container = |filter| {
        let place = UiPlace {
            propagate_max: true,
            ..UiPlace::default()
        };
        (
            place,
            UiMouse {
                filter,
                ..UiMouse::default()
            },
        )
    };
    let vertical = UiBox {
        vertical: true,
        ..UiBox::default()
    };
    define(registry, "control", "Control");
    for (name, class, b) in [
        ("box", "BoxContainer", UiBox::default()),
        ("hbox", "HBoxContainer", UiBox::default()),
        ("vbox", "VBoxContainer", vertical),
    ] {
        if let Some(e) = define(registry, name, class) {
            registry.insert(e, (b,));
            registry.insert(e, container(MOUSE_PASS));
        }
    }
    if let Some(e) = define(registry, "center", "CenterContainer") {
        registry.insert(e, (UiCenter::default(),));
        registry.insert(e, container(MOUSE_PASS));
    }
    if let Some(e) = define(registry, "panel_container", "PanelContainer") {
        registry.insert(e, (UiPanelBox {},));
        registry.insert(e, container(MOUSE_STOP));
    }
    if let Some(e) = define(registry, "margin", "MarginContainer") {
        registry.insert(e, (UiMargin {},));
        registry.insert(e, container(MOUSE_PASS));
    }
    if let Some(e) = define(registry, "aspect", "AspectRatioContainer") {
        registry.insert(e, (UiAspect::default(),));
        registry.insert(e, container(MOUSE_PASS));
    }
    if let Some(e) = define(registry, "grid", "GridContainer") {
        registry.insert(e, (UiGrid::default(),));
        registry.insert(e, container(MOUSE_PASS));
    }
    let vertical = UiFlow {
        vertical: true,
        ..UiFlow::default()
    };
    for (name, class, f) in [
        ("flow", "FlowContainer", UiFlow::default()),
        ("hflow", "HFlowContainer", UiFlow::default()),
        ("vflow", "VFlowContainer", vertical),
    ] {
        if let Some(e) = define(registry, name, class) {
            registry.insert(e, (f,));
            registry.insert(e, container(MOUSE_PASS));
        }
    }
    if let Some(e) = define(registry, "label", "Label") {
        // Godot's label ignores the mouse and shrinks to its text in containers.
        let mouse = UiMouse {
            filter: MOUSE_IGNORE,
            ..UiMouse::default()
        };
        let place = UiPlace {
            size_flags: [SIZE_FILL, SIZE_SHRINK_CENTER],
            ..UiPlace::default()
        };
        registry.insert(e, (text::UiLabel::default(), mouse, place));
    }
    widgets::visuals::define_kinds(registry);
    widgets::split::define_kinds(registry);
    widgets::joystick::define_kinds(registry);
    widgets::subviewport::define_kinds(registry);
    widgets::video::define_kinds(registry);
    widgets::range::define_kinds(registry);
    widgets::button::define_kinds(registry);
    widgets::foldable::define_kinds(registry);
    widgets::dialog::define_kinds(registry);
    widgets::file_dialog::define_kinds(registry);
    widgets::line_edit::define_kinds(registry);
    widgets::spin_box::define_kinds(registry);
    widgets::tabs::define_kinds(registry);
    widgets::menu::define_kinds(registry);
    widgets::menu_button::define_kinds(registry);
    widgets::scroll::define_kinds(registry);
    widgets::item_list::define_kinds(registry);
    widgets::rich_text::define_kinds(registry);
    widgets::tree::define_kinds(registry);
    widgets::text_edit::define_kinds(registry);
    widgets::graph::define_kinds(registry);
    widgets::color_picker::define_kinds(registry);
    overlay::define_kinds(registry);
}

/// Spawns the definition of kind `name` with theme type `class`, unless the kind is defined.
pub(crate) fn define(registry: &mut Registry, name: &str, class: &str) -> Option<Entity> {
    let name = registry.intern(name).0;
    if find(registry, name).is_some() {
        return None;
    }
    let style = UiStyle {
        type_name: registry.intern(class).0,
        ..UiStyle::default()
    };
    Some(registry.spawn((UiKindDef { name }, style)))
}

/// Spawns the built-in kind definitions that are missing.
pub(crate) fn init(registry: &mut Registry) {
    registry.register::<UiKindDef>();
    builtin(registry);
}

/// The kind definitions by name, looked up again when one changes.
pub(crate) static DEFS: luna_app::Slot<Defs> = luna_app::Slot::new();

pub(crate) struct Defs {
    log: ChangeFeed,
    by_name: std::collections::HashMap<u32, Entity>,
}

/// The definition of kind `name` (a symbol).
pub fn find(registry: &mut Registry, name: u32) -> Option<Entity> {
    let mut defs = DEFS.take(registry);
    let mut fresh = false;
    if let Some(d) = defs.as_mut() {
        fresh = matches!(
            d.log.poll(registry, |w| {
                vec![ChangeLogKey::Component(w.register::<UiKindDef>())]
            }),
            Poll::Nothing
        );
    }
    let fresh = fresh && {
        let d = defs.as_ref().expect("a definition list");
        // A definition that was despawned is not logged.
        let alive = |e: &Entity| {
            registry
                .get::<UiKindDef>(*e)
                .is_some_and(|k| k.name == name)
        };
        d.by_name.get(&name).is_none_or(alive)
    };
    let defs = match defs {
        Some(d) if fresh => d,
        kept => {
            let log = kept.map(|d| d.log).unwrap_or_default();
            let mut by_name = std::collections::HashMap::new();
            for (e, d) in all::<UiKindDef>(registry) {
                by_name.entry(d.name).or_insert(e);
            }
            Defs { log, by_name }
        }
    };
    let found = defs.by_name.get(&name).copied();
    DEFS.put(registry, defs);
    found
}

/// The names of every defined kind.
pub fn names(registry: &mut Registry) -> Vec<String> {
    let defs = all::<UiKindDef>(registry);
    let names = defs
        .iter()
        .map(|(_, d)| registry.symbol_name(luna_ecs::Symbol(d.name)));
    names.map(|n| n.unwrap_or("").to_string()).collect()
}

/// The theme items a node reads, by the component whose systems read them: its resolved style
/// (data type, item name).
pub(crate) fn theme_items(registry: &Registry, e: Entity) -> &'static [(u8, &'static str)] {
    use crate::style::*;
    if let Some(items) = widgets::menu::theme_items(registry, e) {
        items
    } else if let Some(items) = widgets::item_list::theme_items(registry, e) {
        items
    } else if let Some(items) = widgets::rich_text::theme_items(registry, e) {
        items
    } else if let Some(items) = widgets::tree::theme_items(registry, e) {
        items
    } else if let Some(items) = widgets::graph::theme_items(registry, e) {
        items
    } else if let Some(items) = widgets::button::theme_items(registry, e) {
        items
    } else if registry.get::<UiBox>(e).is_some() {
        &[(DATA_CONSTANT, "separation")]
    } else if registry.get::<text::UiLabel>(e).is_some() {
        &[
            (DATA_FONT, "font"),
            (DATA_FONT_SIZE, "font_size"),
            (DATA_COLOR, "font_color"),
            (DATA_CONSTANT, "line_spacing"),
            (DATA_CONSTANT, "paragraph_spacing"),
            (DATA_STYLEBOX, "normal"),
            (DATA_COLOR, "font_outline_color"),
            (DATA_COLOR, "font_shadow_color"),
            (DATA_CONSTANT, "outline_size"),
            (DATA_CONSTANT, "shadow_offset_x"),
            (DATA_CONSTANT, "shadow_offset_y"),
            (DATA_CONSTANT, "shadow_outline_size"),
        ]
    } else if registry.get::<UiPanelBox>(e).is_some() {
        &[(DATA_STYLEBOX, "panel")]
    } else if let Some(items) = widgets::visuals::theme_items(registry, e) {
        items
    } else if let Some(items) = widgets::split::theme_items(registry, e) {
        items
    } else if let Some(items) = widgets::joystick::theme_items(registry, e) {
        items
    } else if let Some(items) = widgets::range::theme_items(registry, e) {
        items
    } else if let Some(items) = widgets::foldable::theme_items(registry, e) {
        items
    } else if let Some(items) = widgets::dialog::theme_items(registry, e) {
        items
    } else if let Some(items) = widgets::line_edit::theme_items(registry, e) {
        items
    } else if let Some(items) = widgets::spin_box::theme_items(registry, e) {
        items
    } else if let Some(items) = widgets::tabs::theme_items(registry, e) {
        items
    } else if let Some(items) = widgets::scroll::theme_items(registry, e) {
        items
    } else if registry.get::<UiMargin>(e).is_some() {
        &[
            (DATA_CONSTANT, "margin_left"),
            (DATA_CONSTANT, "margin_top"),
            (DATA_CONSTANT, "margin_right"),
            (DATA_CONSTANT, "margin_bottom"),
        ]
    } else if registry.get::<UiGrid>(e).is_some() || registry.get::<UiFlow>(e).is_some() {
        &[
            (DATA_CONSTANT, "h_separation"),
            (DATA_CONSTANT, "v_separation"),
        ]
    } else {
        &[]
    }
}

/// Godot's UI classes and their parents: a theme lookup for a class tries the class, then its
/// parents.
const CLASS_PARENTS: &[(&str, &str)] = &[
    ("Control", ""),
    ("Container", "Control"),
    ("BoxContainer", "Container"),
    ("HBoxContainer", "BoxContainer"),
    ("VBoxContainer", "BoxContainer"),
    ("ColorPicker", "VBoxContainer"),
    ("CenterContainer", "Container"),
    ("MarginContainer", "Container"),
    ("PanelContainer", "Container"),
    ("ScrollContainer", "Container"),
    ("SplitContainer", "Container"),
    ("HSplitContainer", "SplitContainer"),
    ("VSplitContainer", "SplitContainer"),
    ("FlowContainer", "Container"),
    ("HFlowContainer", "FlowContainer"),
    ("VFlowContainer", "FlowContainer"),
    ("GridContainer", "Container"),
    ("AspectRatioContainer", "Container"),
    ("TabContainer", "Container"),
    ("SubViewportContainer", "Container"),
    ("FoldableContainer", "Container"),
    ("GraphElement", "Container"),
    ("GraphNode", "GraphElement"),
    ("GraphFrame", "GraphElement"),
    ("BaseButton", "Control"),
    ("Button", "BaseButton"),
    ("CheckBox", "Button"),
    ("CheckButton", "Button"),
    ("MenuButton", "Button"),
    ("OptionButton", "Button"),
    ("ColorPickerButton", "Button"),
    ("LinkButton", "BaseButton"),
    ("TextureButton", "BaseButton"),
    ("ColorPresetButton", "BaseButton"),
    ("Label", "Control"),
    ("RichTextLabel", "Control"),
    ("LineEdit", "Control"),
    ("TextEdit", "Control"),
    ("CodeEdit", "TextEdit"),
    ("Range", "Control"),
    ("ScrollBar", "Range"),
    ("HScrollBar", "ScrollBar"),
    ("VScrollBar", "ScrollBar"),
    ("Slider", "Range"),
    ("HSlider", "Slider"),
    ("VSlider", "Slider"),
    ("ProgressBar", "Range"),
    ("TextureProgressBar", "Range"),
    ("SpinBox", "Range"),
    ("Separator", "Control"),
    ("HSeparator", "Separator"),
    ("VSeparator", "Separator"),
    ("Panel", "Control"),
    ("ColorRect", "Control"),
    ("TextureRect", "Control"),
    ("NinePatchRect", "Control"),
    ("ReferenceRect", "Control"),
    ("ItemList", "Control"),
    ("Tree", "Control"),
    ("TabBar", "Control"),
    ("MenuBar", "Control"),
    ("GraphEdit", "Control"),
    ("GraphEditMinimap", "Control"),
    ("VideoStreamPlayer", "Control"),
    ("VirtualJoystick", "Control"),
    ("Window", ""),
    ("AcceptDialog", "Window"),
    ("ConfirmationDialog", "AcceptDialog"),
    ("FileDialog", "ConfirmationDialog"),
    ("Popup", "Window"),
    ("PopupMenu", "Popup"),
    ("PopupPanel", "Popup"),
];

/// Whether `name` is a widget class.
pub(crate) fn is_class(name: &str) -> bool {
    CLASS_PARENTS.iter().any(|c| c.0 == name)
}

/// `ty` and its parent classes, or just `ty` when it is not a class.
pub(crate) fn class_chain(ty: &str) -> Vec<&str> {
    let mut out = vec![ty];
    let mut at = ty;
    while let Some(&(_, parent)) = CLASS_PARENTS.iter().find(|c| c.0 == at) {
        if parent.is_empty() {
            break;
        }
        out.push(parent);
        at = parent;
    }
    out
}

/// Spawns a node of `kind` under each of `parents`, attached last, as [`spawn`] does one: the
/// kind's defaults are copied once for all of them.
pub fn spawn_batch(
    registry: &mut Registry,
    kind: &str,
    parents: &[Entity],
) -> Result<Vec<Entity>, String> {
    spawn_batch_with(registry, kind, parents, vec![])
}

/// [`spawn_batch`] with `extra` components on top of the kind's defaults.
pub(crate) fn spawn_batch_with(
    registry: &mut Registry,
    kind: &str,
    parents: &[Entity],
    extra: Vec<(ComponentId, Vec<u8>)>,
) -> Result<Vec<Entity>, String> {
    let def = def_of(registry, kind)?;
    for &p in parents {
        tree::node(registry, p)?;
    }
    let mut copies = extra;
    copies.extend(defaults(registry, None, def));
    let mut seen = vec![];
    copies.retain(|(id, _)| {
        !seen.contains(id) && {
            seen.push(*id);
            true
        }
    });
    let parts: Vec<(ComponentId, &[u8])> = copies.iter().map(|(id, b)| (*id, &b[..])).collect();
    (registry.spawn_raw_under(&parts, parents)).map_err(|err| err.to_string())
}

/// The bytes of component `c`, to spawn with.
pub(crate) fn bytes_of<C: Component>(registry: &mut Registry, c: C) -> (ComponentId, Vec<u8>) {
    let id = registry.register::<C>();
    // SAFETY: `c` is a live value of `size_of::<C>()` bytes, the size `C` is registered with.
    let bytes =
        unsafe { std::slice::from_raw_parts((&c as *const C).cast::<u8>(), size_of::<C>()) };
    (id, bytes.to_vec())
}

/// Spawns a node of `kind` with the kind's defaults, attached last under `parent`.
pub fn spawn(
    registry: &mut Registry,
    kind: &str,
    parent: Option<Entity>,
) -> Result<Entity, String> {
    let def = def_of(registry, kind)?;
    if let Some(p) = parent {
        tree::node(registry, p)?;
    }
    let e = registry.spawn_empty();
    complete(registry, e, def);
    if let Some(p) = parent {
        registry.attach(e, p, None).map_err(|err| err.to_string())?;
    }
    Ok(e)
}

fn def_of(registry: &mut Registry, kind: &str) -> Result<Entity, String> {
    let def = registry.symbol(kind).and_then(|k| find(registry, k.0));
    def.ok_or_else(|| {
        let known = names(registry).join(", ");
        format!("unknown UI kind `{kind}` (kinds: {known})")
    })
}

/// Makes `e` a node of the kind `def` defines: `UiKind`, a copy of each of the kind's defaults
/// `e` lacks, then `UiBase` and the outputs for what is still missing. What `e` has stays.
fn complete(registry: &mut Registry, e: Entity, def: Entity) {
    let copies = defaults(registry, Some(e), def);
    // One insert moves the entity once.
    let parts: Vec<(ComponentId, &[u8])> = copies.iter().map(|(id, b)| (*id, &b[..])).collect();
    registry
        .insert_raw(e, &parts)
        .expect("copied with their own sizes");
}

/// What makes an entity a node of the kind `def` defines: `UiKind`, a copy of each of the
/// kind's defaults, then `UiBase` and the outputs, leaving out what `e` has.
fn defaults(
    registry: &mut Registry,
    e: Option<Entity>,
    def: Entity,
) -> Vec<(ComponentId, Vec<u8>)> {
    let skip = [
        registry.register::<UiKindDef>(),
        registry.register::<Hierarchy>(),
    ];
    let mut copies: Vec<(ComponentId, Vec<u8>)> = Vec::new();
    for &id in registry.component_ids(def) {
        if skip.contains(&id) || e.is_some_and(|e| registry.has(e, id)) {
            continue;
        }
        let size = registry.component_desc(id).unwrap().size as usize;
        let p = registry.get_raw(def, id).unwrap();
        // SAFETY: `p` points at the definition's `size` bytes of this component.
        copies.push((id, unsafe { std::slice::from_raw_parts(p, size) }.to_vec()));
    }
    let name = registry.get::<UiKindDef>(def).unwrap().name;
    fill(registry, e, &mut copies, UiKind { kind: name });
    fill(registry, e, &mut copies, UiNode::default());
    fill(registry, e, &mut copies, UiPlace::default());
    fill(registry, e, &mut copies, UiCanvas::default());
    fill(registry, e, &mut copies, UiMouse::default());
    fill(registry, e, &mut copies, UiFocus::default());
    fill(registry, e, &mut copies, UiStyle::default());
    fill(registry, e, &mut copies, UiMeasure::default());
    fill(registry, e, &mut copies, UiRect::default());
    fill(registry, e, &mut copies, UiGlobal::default());
    fill(registry, e, &mut copies, UiState { flags: 0 });
    copies
}

/// Adds `c` to `copies` unless `e` has it or `copies` holds it already.
fn fill<C: Component>(
    registry: &mut Registry,
    e: Option<Entity>,
    copies: &mut Vec<(ComponentId, Vec<u8>)>,
    c: C,
) {
    let id = registry.register::<C>();
    if e.is_some_and(|e| registry.has(e, id)) || copies.iter().any(|(k, _)| *k == id) {
        return;
    }
    copies.push(bytes_of(registry, c));
}

/// Makes the entities that were given a `UiKind` but are no nodes yet nodes of that kind, from
/// the `UiKind` change log (all of them when `cursor` is new or fell behind). An entity whose
/// kind is not defined is left as it is.
pub(crate) fn complete_requested(registry: &mut Registry, feed: &mut ChangeFeed) {
    let candidates = match feed.poll(registry, |w| {
        vec![ChangeLogKey::Component(w.register::<UiKind>())]
    }) {
        Poll::Changed(changed) => changed,
        Poll::Nothing => return,
        Poll::Missed => all::<UiKind>(registry)
            .into_iter()
            .map(|(e, _)| e)
            .collect(),
    };
    for e in candidates {
        let Some(kind) = registry.get::<UiKind>(e).copied() else {
            continue;
        };
        if registry.get::<UiNode>(e).is_some() {
            continue;
        }
        match find(registry, kind.kind) {
            Some(def) => complete(registry, e, def),
            None => log::warn!(
                "entity {} asks for UI kind `{}`, which is not defined",
                e.to_bits(),
                registry
                    .symbol_name(luna_ecs::Symbol(kind.kind))
                    .unwrap_or("?")
            ),
        }
    }
}

/// Spawns a root of `kind` (`ROOT_*`) with a logical `size`.
pub fn spawn_root(registry: &mut Registry, kind: u8, size: [f32; 2]) -> Entity {
    let e = registry.spawn_empty();
    make_root(registry, e, kind, size);
    e
}

/// Makes `e` a root of `kind` (`ROOT_*`) with a logical `size`.
pub(crate) fn make_root(registry: &mut Registry, e: Entity, kind: u8, size: [f32; 2]) {
    let def = def_of(registry, "control").expect("the control kind is built in");
    complete(registry, e, def);
    registry.insert(
        e,
        (UiRoot {
            kind,
            size,
            ..UiRoot::default()
        },),
    );
}
