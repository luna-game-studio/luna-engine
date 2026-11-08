//! Widget kinds: a kind name maps to the bundle a new node of that kind gets.

use luna_ecs::{Entity, World};

use crate::*;

/// Kinds `spawn` knows.
pub const KINDS: &[&str] = &[
    "control",
    "box",
    "hbox",
    "vbox",
    "center",
    "label",
    "panel_container",
];

/// The theme type (Godot class) of each kind.
const KIND_CLASSES: &[(&str, &str)] = &[
    ("control", "Control"),
    ("box", "BoxContainer"),
    ("hbox", "HBoxContainer"),
    ("vbox", "VBoxContainer"),
    ("center", "CenterContainer"),
    ("label", "Label"),
    ("panel_container", "PanelContainer"),
];

/// The theme items a node of each kind reads: its resolved style (data type, item name).
pub(crate) fn theme_items(kind: &str) -> &'static [(u8, &'static str)] {
    use crate::style::*;
    match kind {
        "box" | "hbox" | "vbox" => &[(DATA_CONSTANT, "separation")],
        "label" => &[
            (DATA_FONT, "font"),
            (DATA_FONT_SIZE, "font_size"),
            (DATA_COLOR, "font_color"),
            (DATA_CONSTANT, "line_spacing"),
            (DATA_CONSTANT, "paragraph_spacing"),
        ],
        "panel_container" => &[(DATA_STYLEBOX, "panel")],
        _ => &[],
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

/// The theme type of nodes of `kind`.
pub(crate) fn class_of(kind: &str) -> &'static str {
    KIND_CLASSES
        .iter()
        .find(|k| k.0 == kind)
        .map_or("Control", |k| k.1)
}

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

/// Spawns a node of `kind` with Godot's defaults, attached last under `parent`.
pub fn spawn(world: &mut World, kind: &str, parent: Option<Entity>) -> Result<Entity, String> {
    if !KINDS.contains(&kind) {
        return Err(format!(
            "unknown UI kind `{kind}` (kinds: {})",
            KINDS.join(", ")
        ));
    }
    if let Some(p) = parent {
        tree::node(world, p)?;
    }
    let e = world.spawn_empty();
    insert_kind(world, e, kind)?;
    if let Some(p) = parent {
        world.attach(e, p, None).map_err(|err| err.to_string())?;
    }
    Ok(e)
}

/// Gives `e` the bundle of `kind`, keeping its flags if it already is a node.
pub(crate) fn insert_kind(world: &mut World, e: Entity, kind: &str) -> Result<(), String> {
    if !KINDS.contains(&kind) {
        return Err(format!(
            "unknown UI kind `{kind}` (kinds: {})",
            KINDS.join(", ")
        ));
    }
    let node = world.get::<UiNode>(e).copied().unwrap_or_default();
    let name = kind;
    let kind = UiKind {
        kind: names(world).intern(kind),
    };
    let base = (
        node,
        UiPlace::default(),
        UiCanvas::default(),
        UiMouse::default(),
        UiFocus::default(),
        UiStyle::default(),
        kind,
    );
    let outputs = (
        UiMeasure::default(),
        UiRect::default(),
        UiGlobal::default(),
        UiState { flags: 0 },
    );
    if !world.insert(e, base) {
        return Err(format!("entity {} does not exist", e.to_bits()));
    }
    world.insert(e, outputs);
    let container = match name {
        "box" | "hbox" => world.insert(e, (UiBox::default(),)),
        "vbox" => world.insert(
            e,
            (UiBox {
                vertical: true,
                ..UiBox::default()
            },),
        ),
        "center" => world.insert(e, (UiCenter::default(),)),
        "panel_container" => world.insert(e, (UiPanelBox {},)),
        "label" => {
            // Godot's label ignores the mouse and shrinks to its text in containers.
            world.insert(e, (text::UiLabel::default(),));
            world.get_mut::<UiMouse>(e).unwrap().filter = MOUSE_IGNORE;
            world.get_mut::<UiPlace>(e).unwrap().size_flags = [SIZE_FILL, SIZE_SHRINK_CENTER];
            false
        }
        _ => false,
    };
    if container {
        // Godot's panel container stops the mouse like a plain control.
        if name != "panel_container" {
            world.get_mut::<UiMouse>(e).unwrap().filter = MOUSE_PASS;
        }
        world.get_mut::<UiPlace>(e).unwrap().propagate_max = true;
    }
    Ok(())
}

/// Spawns a root of `kind` (`ROOT_*`) with a logical `size`.
pub fn spawn_root(world: &mut World, kind: u8, size: [f32; 2]) -> Entity {
    let e = world.spawn_empty();
    insert_kind(world, e, "control").unwrap();
    world.insert(
        e,
        (UiRoot {
            kind,
            size,
            ..UiRoot::default()
        },),
    );
    e
}
