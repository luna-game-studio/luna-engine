//! Window roots: their properties, content scale and size limits.

use luna_ecs::{Entity, Registry, component};

use crate::*;

/// `UiWindow::flags` bits (Godot's `Window.Flags`, each as the bit of its value).
pub const WINDOW_RESIZE_DISABLED: u32 = 1 << 0;
pub const WINDOW_BORDERLESS: u32 = 1 << 1;
pub const WINDOW_ALWAYS_ON_TOP: u32 = 1 << 2;
pub const WINDOW_TRANSPARENT: u32 = 1 << 3;
pub const WINDOW_NO_FOCUS: u32 = 1 << 4;
pub const WINDOW_POPUP: u32 = 1 << 5;
pub const WINDOW_MOUSE_PASSTHROUGH: u32 = 1 << 7;

/// `UiWindow::initial_position` values: where showing a window puts it.
pub const INITIAL_POSITION_ABSOLUTE: u8 = 0;
pub const INITIAL_POSITION_CENTER: u8 = 1;

/// `UiContentScale::mode` values.
pub const CONTENT_SCALE_DISABLED: u8 = 0;
pub const CONTENT_SCALE_CANVAS_ITEMS: u8 = 1;
pub const CONTENT_SCALE_VIEWPORT: u8 = 2;

/// `UiContentScale::aspect` values.
pub const CONTENT_SCALE_ASPECT_IGNORE: u8 = 0;
pub const CONTENT_SCALE_ASPECT_KEEP: u8 = 1;
pub const CONTENT_SCALE_ASPECT_KEEP_WIDTH: u8 = 2;
pub const CONTENT_SCALE_ASPECT_KEEP_HEIGHT: u8 = 3;
pub const CONTENT_SCALE_ASPECT_EXPAND: u8 = 4;

/// `UiContentScale::stretch` values.
pub const CONTENT_SCALE_STRETCH_FRACTIONAL: u8 = 0;
pub const CONTENT_SCALE_STRETCH_INTEGER: u8 = 1;

/// The first `UiRoot::layer` of shown windows: they stack above the screen roots of lower
/// layers, one layer each in stacking order (Godot's sub-window canvas layer).
pub const WINDOW_LAYER: i32 = 1024;

component! {
    /// An embedded window (a root of kind `ROOT_WINDOW`): position and size in the screen's
    /// logical units, limits (0 = none), `WINDOW_*` flags. `owner` is the node it belongs to:
    /// the window holding `owner` is its parent window (none: the screen). A window is shown
    /// while its root's `UiCanvas::visible` is set. `luna.ui` writes `position` and `size` when
    /// it places, fits, moves or resizes the window. `force_native` shows it as its own OS window
    /// where the platform opens them (Godot's `force_native`).
    pub struct UiWindow {
        pub owner: Option<Entity>,
        pub position: [f32; 2],
        pub size: [f32; 2],
        pub min_size: [f32; 2],
        pub max_size: [f32; 2],
        pub flags: u32,
        pub initial_position: u8,
        pub exclusive: bool,
        pub wrap_controls: bool,
        pub clamp_to_embedder: bool,
        pub force_native: bool,
    }
}

component! {
    /// How a root's content is scaled into its size (Godot's content scale: project stretch
    /// settings on a screen root, `content_scale_*` on a window).
    pub struct UiContentScale {
        pub size: [f32; 2],
        pub factor: f32,
        pub mode: u8,
        pub aspect: u8,
        pub stretch: u8,
    }
}

component! {
    /// Tag: the window is a popup (Godot's `Popup`): it closes when one of its parent windows
    /// takes the window focus, on `ui_cancel` and on a close request, and reports `popup_hidden`.
    pub struct UiPopup {}
}

impl Default for UiWindow {
    fn default() -> Self {
        UiWindow {
            owner: None,
            position: [0.0; 2],
            size: [100.0, 100.0],
            min_size: [0.0; 2],
            max_size: [0.0; 2],
            flags: 0,
            initial_position: INITIAL_POSITION_ABSOLUTE,
            exclusive: false,
            wrap_controls: false,
            clamp_to_embedder: false,
            force_native: false,
        }
    }
}

impl Default for UiContentScale {
    fn default() -> Self {
        UiContentScale {
            size: [0.0; 2],
            factor: 1.0,
            mode: CONTENT_SCALE_DISABLED,
            aspect: CONTENT_SCALE_ASPECT_IGNORE,
            stretch: CONTENT_SCALE_STRETCH_FRACTIONAL,
        }
    }
}

/// Defines the kinds `window`, `popup` and `popup_panel`.
pub(crate) fn define_kinds(registry: &mut Registry) {
    let root = UiRoot {
        kind: ROOT_WINDOW,
        layer: WINDOW_LAYER,
        ..UiRoot::default()
    };
    if let Some(e) = kinds::define(registry, "window", "Window") {
        registry.insert(e, (root, UiWindow::default()));
    }
    // Godot's Popup: hidden, borderless, unresizable, auto-closing, sized to its content.
    let popup = UiWindow {
        flags: WINDOW_BORDERLESS | WINDOW_RESIZE_DISABLED | WINDOW_POPUP,
        wrap_controls: true,
        ..UiWindow::default()
    };
    let hidden = UiCanvas {
        visible: false,
        ..UiCanvas::default()
    };
    if let Some(e) = kinds::define(registry, "popup", "Popup") {
        registry.insert(e, (root, popup, hidden, UiPopup {}));
    }
    // Godot's PopupPanel: children laid out inside its `panel` style box.
    if let Some(e) = kinds::define(registry, "popup_panel", "PopupPanel") {
        let window = UiWindow {
            flags: popup.flags | WINDOW_TRANSPARENT,
            ..popup
        };
        registry.insert(e, (root, window, hidden, UiPopup {}, UiPanelBox {}));
    }
}

/// The logical size of a surface `video` big under `cs`, and the transform from that logical
/// space into the surface (Godot's `Window::_update_viewport_size` and the stretch transform).
pub fn content_scale(cs: &UiContentScale, video: [f32; 2]) -> ([f32; 2], [f32; 6]) {
    let mut factor = if cs.factor > 0.0 { cs.factor } else { 1.0 };
    if cs.stretch == CONTENT_SCALE_STRETCH_INTEGER {
        factor = factor.floor().max(1.0);
    }
    if cs.mode == CONTENT_SCALE_DISABLED || cs.size[0] <= 0.0 || cs.size[1] <= 0.0 {
        return (
            video.map(|v| v / factor),
            [factor, 0.0, 0.0, factor, 0.0, 0.0],
        );
    }
    let desired = cs.size;
    let viewport_aspect = desired[0] / desired[1];
    let video_aspect = if video[1] > 0.0 {
        video[0] / video[1]
    } else {
        0.0
    };
    let (mut viewport, mut screen);
    if cs.aspect == CONTENT_SCALE_ASPECT_IGNORE || (viewport_aspect - video_aspect).abs() < 1e-5 {
        (viewport, screen) = (desired, video);
    } else if viewport_aspect < video_aspect {
        if matches!(
            cs.aspect,
            CONTENT_SCALE_ASPECT_KEEP_HEIGHT | CONTENT_SCALE_ASPECT_EXPAND
        ) {
            (viewport, screen) = ([desired[1] * video_aspect, desired[1]], video);
        } else {
            (viewport, screen) = (desired, [video[1] * viewport_aspect, video[1]]);
        }
    } else if matches!(
        cs.aspect,
        CONTENT_SCALE_ASPECT_KEEP_WIDTH | CONTENT_SCALE_ASPECT_EXPAND
    ) {
        (viewport, screen) = ([desired[0], desired[0] / video_aspect], video);
    } else {
        (viewport, screen) = (desired, [video[0], video[0] / viewport_aspect]);
    }
    screen = screen.map(f32::floor);
    viewport = viewport.map(f32::floor);
    if cs.stretch == CONTENT_SCALE_STRETCH_INTEGER {
        let k = (screen[0] / viewport[0])
            .floor()
            .min((screen[1] / viewport[1]).floor())
            .max(1.0);
        screen = viewport.map(|v| v * k);
    }
    let margin: [f32; 2] = std::array::from_fn(|i| {
        if screen[i] < video[i] {
            ((video[i] - screen[i]) / 2.0).round()
        } else {
            0.0
        }
    });
    let (logical, s) = if cs.mode == CONTENT_SCALE_VIEWPORT {
        let target = viewport.map(|v| (v / factor).floor());
        let s: [f32; 2] = std::array::from_fn(|i| {
            if target[i] > 0.0 {
                screen[i] / target[i]
            } else {
                1.0
            }
        });
        (target, s)
    } else {
        let logical: [f32; 2] = viewport.map(|v| v / factor);
        (logical, std::array::from_fn(|i| screen[i] / logical[i]))
    };
    (logical, [s[0], 0.0, 0.0, s[1], margin[0], margin[1]])
}

/// The logical size of root `e` and the transform from its space into the screen's logical
/// units: a window's position and content scale, a screen root's content scale.
pub(crate) fn root_frame(registry: &Registry, e: Entity) -> ([f32; 2], [f32; 6]) {
    let window = registry.get::<UiWindow>(e);
    let video = match window {
        Some(w) => w.size,
        None => registry.get::<UiRoot>(e).map_or([0.0; 2], |r| r.size),
    };
    let (size, mut xform) = match registry.get::<UiContentScale>(e) {
        Some(cs) => content_scale(cs, video),
        None => (video, IDENTITY),
    };
    if let Some(w) = window {
        xform[4] += w.position[0];
        xform[5] += w.position[1];
    }
    (size, xform)
}

/// Whether input reaching root `e` must lie in its content (windows and letterboxed roots).
pub(crate) fn clips_input(registry: &Registry, e: Entity) -> bool {
    registry.get::<UiWindow>(e).is_some() || registry.get::<UiContentScale>(e).is_some()
}
