//! Window decorations: the border box, title bar and close button of windows that are not
//! borderless (Godot's `Viewport::_sub_window_update`), and their hit areas.

use luna_ecs::{Entity, Registry};

use super::stacking::*;
use super::window::*;
use crate::draw::{DRAW_BLOB, DrawList, UiTexture};
use crate::style::{DATA_CONSTANT, DATA_ICON, DATA_STYLEBOX, value};

/// The theme metrics of window `w`'s decorations.
pub(crate) struct Decor {
    pub title_height: f32,
    pub resize_margin: f32,
    /// The close button's rect relative to the window's position.
    pub close: [f32; 4],
}

impl Decor {
    /// The close button's rect for a window at `rect`.
    pub fn close_in(&self, rect: [f32; 4]) -> [f32; 4] {
        let c = self.close;
        [rect[0] + c[0], rect[1] + c[1], c[2], c[3]]
    }
}

pub(crate) fn title_height(registry: &Registry, w: Entity) -> f32 {
    value(registry, w, DATA_CONSTANT, "title_height").int() as f32
}

fn icon_size(registry: &Registry, icon: Option<Entity>) -> [f32; 2] {
    icon.and_then(|t| registry.get::<UiTexture>(t))
        .map_or([0.0; 2], |t| [t.width as f32, t.height as f32])
}

pub(crate) fn decor_of(registry: &Registry, w: Entity) -> Decor {
    let int = |name| value(registry, w, DATA_CONSTANT, name).int() as f32;
    let size = registry.get::<UiWindow>(w).map_or([0.0; 2], |x| x.size);
    let icon = value(registry, w, DATA_ICON, "close").entity();
    let [iw, ih] = icon_size(registry, icon);
    Decor {
        title_height: int("title_height"),
        resize_margin: int("resize_margin"),
        close: [
            size[0] - int("close_h_offset"),
            -int("close_v_offset"),
            iw,
            ih,
        ],
    }
}

/// Paints the decorations of each shown window that has them into its root's `draw` blob, in
/// the window's own units: the `embedded_border` box (`embedded_unfocused_border` while another
/// window or the screen holds the focus) and the `close` icon (`close_pressed` while a press on
/// it is held).
pub(crate) fn paint(registry: &mut Registry) {
    let id = registry.register_blob(DRAW_BLOB);
    let focused = focused_window(registry);
    for w in stack(registry) {
        let win = *registry.get::<UiWindow>(w).unwrap();
        if win.flags & WINDOW_BORDERLESS != 0 {
            continue;
        }
        // The OS decorates a native window.
        if super::is_native(registry, w) {
            if registry.blob(w, id).is_some_and(|b| !b.is_empty()) {
                registry.set_blob(w, id, Vec::new());
            }
            continue;
        }
        let mut l = DrawList::new();
        // The root's space is its content's; decorations use the window's units.
        let (_, x) = root_frame(registry, w);
        let [a, _, _, d, ox, oy] = x;
        let (ox, oy) = (ox - win.position[0], oy - win.position[1]);
        if [a, d, ox, oy] != [1.0, 1.0, 0.0, 0.0] && a != 0.0 && d != 0.0 {
            l.set_transform([1.0 / a, 0.0, 0.0, 1.0 / d, -ox / a, -oy / d]);
        }
        let border = if focused == Some(w) {
            "embedded_border"
        } else {
            "embedded_unfocused_border"
        };
        if let Some(b) = value(registry, w, DATA_STYLEBOX, border).entity() {
            l.style_box(b, [0.0, 0.0, win.size[0], win.size[1]]);
        }
        let pressed = window_state(registry, w).close_pressed;
        let icon = if pressed { "close_pressed" } else { "close" };
        if let Some(t) = value(registry, w, DATA_ICON, icon).entity() {
            let c = decor_of(registry, w).close;
            l.texture(t, [c[0], c[1]], [1.0; 4]);
        }
        let bytes = l.to_bytes();
        if registry.blob(w, id) != Some(&bytes[..]) {
            registry.set_blob(w, id, bytes);
        }
    }
}
