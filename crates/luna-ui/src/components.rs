//! Core UI components. Entity fields are `Option<Entity>` (0 = none). A component an entity
//! lacks means its defaults (`UiTransform` absent = identity).

use luna_ecs::{Entity, component};

/// `UiNode::flags`: placed against the root and not moved by its parent's transform.
pub const NODE_TOP_LEVEL: u32 = 1;
/// `UiNode::flags`: an internal part of its owner (`UiPart`).
pub const NODE_PART: u32 = 2;

/// `UiPlace::grow` values.
pub const GROW_BEGIN: u8 = 0;
pub const GROW_END: u8 = 1;
pub const GROW_BOTH: u8 = 2;

/// `UiPlace::size_flags` bits; 0 is shrink-begin.
pub const SIZE_FILL: u8 = 1;
pub const SIZE_EXPAND: u8 = 2;
pub const SIZE_SHRINK_CENTER: u8 = 4;
pub const SIZE_SHRINK_END: u8 = 8;

/// `UiPlace::layout_dir` and `UiSettings::root_layout_direction` values.
pub const DIR_INHERITED: u8 = 0;
pub const DIR_LOCALE: u8 = 1;
pub const DIR_LTR: u8 = 2;
pub const DIR_RTL: u8 = 3;

/// `UiRoot::kind` values.
pub const ROOT_SCREEN: u8 = 0;
pub const ROOT_WINDOW: u8 = 1;
pub const ROOT_OFFSCREEN: u8 = 2;
pub const ROOT_WORLD_PANEL: u8 = 3;

/// `UiRoot::flags` bits.
pub const ROOT_LINEAR_HDR: u32 = 1;
pub const ROOT_TRANSPARENT: u32 = 2;
pub const ROOT_DISABLE_INPUT: u32 = 4;

/// `UiGlobal::flags` bits.
pub const GLOBAL_VISIBLE_IN_TREE: u32 = 1;
pub const GLOBAL_RTL: u32 = 2;
pub const GLOBAL_DISABLED: u32 = 4;

/// `UiState::flags` bits.
pub const STATE_HOVERED: u32 = 1;
pub const STATE_HOVERED_SELF: u32 = 2;
pub const STATE_PRESSED: u32 = 4;
pub const STATE_FOCUSED: u32 = 8;
pub const STATE_FOCUS_VISIBLE: u32 = 16;
pub const STATE_DRAG_OVER: u32 = 32;

component! {
    /// Tree links of a UI node; edit them through `luna_ui::tree` or the request components.
    pub struct UiNode {
        pub parent: Option<Entity>,
        pub first_child: Option<Entity>,
        pub last_child: Option<Entity>,
        pub next_sibling: Option<Entity>,
        pub prev_sibling: Option<Entity>,
        pub flags: u32,
    }
}

component! {
    /// An internal part of `owner` (a scroll bar of a scroll container), named `part`.
    pub struct UiPart { pub owner: Option<Entity>, pub part: u32 }
}

component! {
    /// A tree root: the screen, an embedded window, an offscreen target or a world panel.
    /// `size` is logical; `luna.ui` writes it for the screen.
    pub struct UiRoot {
        pub target: Option<Entity>,
        pub size: [f32; 2],
        pub scale: f32,
        pub layer: i32,
        pub flags: u32,
        pub kind: u8,
    }
}

component! {
    /// Placement inside the parent rect: anchors and offsets per side (left, top, right,
    /// bottom), grow direction per axis, size flags, custom minimum and maximum (-1 = none).
    pub struct UiPlace {
        pub anchors: [f32; 4],
        pub offsets: [f32; 4],
        pub min_size: [f32; 2],
        pub max_size: [f32; 2],
        pub stretch_ratio: f32,
        pub grow: [u8; 2],
        pub size_flags: [u8; 2],
        pub propagate_max: bool,
        pub layout_dir: u8,
    }
}

component! {
    /// Rotation (radians), scale and pivot applied after layout; never changes the rect.
    pub struct UiTransform {
        pub rotation: f32,
        pub scale: [f32; 2],
        pub pivot: [f32; 2],
        pub pivot_ratio: [f32; 2],
    }
}

component! {
    /// An extra transform around a pivot; `visual_only` keeps it out of hit testing.
    pub struct UiOffsetTransform {
        pub position: [f32; 2],
        pub position_ratio: [f32; 2],
        pub scale: [f32; 2],
        pub pivot: [f32; 2],
        pub pivot_ratio: [f32; 2],
        pub rotation: f32,
        pub visual_only: bool,
    }
}

component! {
    /// Drawing flags.
    pub struct UiCanvas {
        pub material: Option<Entity>,
        pub z_index: i32,
        pub visible: bool,
        pub clip_contents: bool,
        pub clip_children: u8,
        pub show_behind_parent: bool,
        pub z_relative: bool,
        pub texture_filter: u8,
        pub texture_repeat: u8,
    }
}

component! {
    /// `color` multiplies the node and its children, `self_color` only the node.
    pub struct UiModulate { pub color: [f32; 4], pub self_color: [f32; 4] }
}

component! {
    /// Mouse filter (0 stop, 1 pass, 2 ignore) and cursor shape.
    pub struct UiMouse {
        pub filter: u8,
        pub force_pass_scroll: bool,
        pub behavior_recursive: u8,
        pub cursor: u8,
    }
}

component! {
    /// Focus mode (0 none, 1 click, 2 all, 3 accessibility) and focus neighbours.
    pub struct UiFocus {
        pub next: Option<Entity>,
        pub prev: Option<Entity>,
        pub neighbors: [Option<Entity>; 4],
        pub shortcut_context: Option<Entity>,
        pub mode: u8,
        pub behavior_recursive: u8,
    }
}

component! {
    /// Theme type and variation (interned names) and the node's own theme.
    pub struct UiStyle { pub theme: Option<Entity>, pub type_name: u32, pub variation: u32 }
}

component! {
    /// The widget kind (an interned name).
    pub struct UiKind { pub kind: u32 }
}

component! {
    /// Accessibility overrides; 0 role is the kind's default.
    pub struct UiA11y { pub role: u32, pub live: u8 }
}

component! {
    /// Written by `luna.ui`: combined minimum, desired and maximum size (-1 = none).
    pub struct UiMeasure { pub min: [f32; 2], pub desired: [f32; 2], pub max: [f32; 2] }
}

component! {
    /// Written by `luna.ui`: the rect in the parent's space (before the node's transform).
    pub struct UiRect { pub position: [f32; 2], pub size: [f32; 2] }
}

component! {
    /// Written by `luna.ui`: root-space affine `xform` (x axis, y axis, origin), accumulated
    /// modulate, z and `GLOBAL_*` flags.
    pub struct UiGlobal {
        pub xform: [f32; 6],
        pub modulate: [f32; 4],
        pub z: i32,
        pub clip: u32,
        pub flags: u32,
    }
}

component! {
    /// Written by `luna.ui`: `STATE_*` flags.
    pub struct UiState { pub flags: u32 }
}

component! {
    /// UI settings, on one entity spawned by `luna.ui`. `locale` is an interned name.
    pub struct UiSettings {
        pub project_theme: Option<Entity>,
        pub default_font: Option<Entity>,
        pub tooltip_offset: [f32; 2],
        pub tooltip_delay: f32,
        pub drag_threshold: f32,
        pub theme_scale: f32,
        pub locale: u32,
        pub snap_controls_to_pixels: bool,
        pub show_focus_on_pointer: u8,
        pub root_layout_direction: u8,
        pub emulate_mouse_from_touch: bool,
        pub emulate_touch_from_mouse: bool,
    }
}

component! {
    /// Request: attach the entity under `parent` before `before` (none = last); no parent detaches.
    pub struct UiAttach { pub parent: Option<Entity>, pub before: Option<Entity> }
}

component! {
    /// Request: detach the entity from its parent.
    pub struct UiDetach {}
}

component! {
    /// Request: despawn the entity and its subtree.
    pub struct UiDespawn {}
}

component! {
    /// Request: give the entity the bundle of `kind` (an interned name) and attach it.
    pub struct UiSpawnKind { pub parent: Option<Entity>, pub before: Option<Entity>, pub kind: u32 }
}

pub const IDENTITY: [f32; 6] = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];

impl Default for UiNode {
    fn default() -> Self {
        UiNode {
            parent: None,
            first_child: None,
            last_child: None,
            next_sibling: None,
            prev_sibling: None,
            flags: 0,
        }
    }
}

impl Default for UiPlace {
    fn default() -> Self {
        UiPlace {
            anchors: [0.0; 4],
            offsets: [0.0; 4],
            min_size: [0.0; 2],
            max_size: [-1.0; 2],
            stretch_ratio: 1.0,
            grow: [GROW_END; 2],
            size_flags: [SIZE_FILL; 2],
            propagate_max: false,
            layout_dir: DIR_INHERITED,
        }
    }
}

impl Default for UiTransform {
    fn default() -> Self {
        UiTransform {
            rotation: 0.0,
            scale: [1.0; 2],
            pivot: [0.0; 2],
            pivot_ratio: [0.0; 2],
        }
    }
}

impl Default for UiOffsetTransform {
    fn default() -> Self {
        UiOffsetTransform {
            position: [0.0; 2],
            position_ratio: [0.0; 2],
            scale: [1.0; 2],
            pivot: [0.0; 2],
            pivot_ratio: [0.5; 2],
            rotation: 0.0,
            visual_only: true,
        }
    }
}

impl Default for UiCanvas {
    fn default() -> Self {
        UiCanvas {
            material: None,
            z_index: 0,
            visible: true,
            clip_contents: false,
            clip_children: 0,
            show_behind_parent: false,
            z_relative: true,
            texture_filter: 0,
            texture_repeat: 0,
        }
    }
}

impl Default for UiModulate {
    fn default() -> Self {
        UiModulate {
            color: [1.0; 4],
            self_color: [1.0; 4],
        }
    }
}

impl Default for UiMouse {
    fn default() -> Self {
        UiMouse {
            filter: 0,
            force_pass_scroll: false,
            behavior_recursive: 0,
            cursor: 0,
        }
    }
}

impl Default for UiFocus {
    fn default() -> Self {
        UiFocus {
            next: None,
            prev: None,
            neighbors: [None; 4],
            shortcut_context: None,
            mode: 0,
            behavior_recursive: 0,
        }
    }
}

impl Default for UiStyle {
    fn default() -> Self {
        UiStyle {
            theme: None,
            type_name: 0,
            variation: 0,
        }
    }
}

impl Default for UiA11y {
    fn default() -> Self {
        UiA11y { role: 0, live: 0 }
    }
}

impl Default for UiMeasure {
    fn default() -> Self {
        UiMeasure {
            min: [0.0; 2],
            desired: [0.0; 2],
            max: [-1.0; 2],
        }
    }
}

impl Default for UiRect {
    fn default() -> Self {
        UiRect {
            position: [0.0; 2],
            size: [0.0; 2],
        }
    }
}

impl Default for UiGlobal {
    fn default() -> Self {
        UiGlobal {
            xform: IDENTITY,
            modulate: [1.0; 4],
            z: 0,
            clip: 0,
            flags: GLOBAL_VISIBLE_IN_TREE,
        }
    }
}

impl Default for UiRoot {
    fn default() -> Self {
        UiRoot {
            target: None,
            size: [0.0; 2],
            scale: 1.0,
            layer: 0,
            flags: 0,
            kind: ROOT_SCREEN,
        }
    }
}
