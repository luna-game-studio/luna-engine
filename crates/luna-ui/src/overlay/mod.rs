//! Overlays: embedded windows, popups and tooltips are window roots (`UiRoot` of kind
//! `ROOT_WINDOW` with `UiWindow`) drawn above the screen in stacking order.
//!
//! - **Stacking**: shown windows take the layers `WINDOW_LAYER` up, raised when shown or
//!   focused, always-on-top windows above the others, an exclusive child just above its parent.
//! - **Window focus** (`UiOverlays` on the `luna.ui` singleton): one window, or the screen,
//!   takes key input; changes emit `window_focus_exited` then `window_focus_entered`.
//! - **Modality**: a window (or the screen) with a shown exclusive child ignores input and
//!   close requests.
//! - **Popups** close when a parent window takes the focus (an outside click), on `ui_cancel`
//!   and on a close request; the hide is applied at the end of the frame, emitting
//!   `popup_hidden` then `visibility_changed`.
//! - **Placement**: the popup family resolves its rect after layout, from the content's
//!   minimum (`wrap_controls`), so a popup is placed in the frame it opens.
//! - **Native windows**: a window can be its own OS window where the platform opens them;
//!   see `native`.

mod api;
mod decor;
mod native;
mod popup;
mod stacking;
mod window;

use luna_ecs::Registry;

pub(crate) use api::provide;
pub use api::{PopupCentered, PopupRect, WindowDone, WindowNode, window_api};
pub(crate) use decor::decor_of;
pub use native::is_native;
pub(crate) use native::{OsSizes, draw_origin, to_screen};
pub use popup::*;
pub use stacking::*;
pub use window::*;

/// Registers the overlay components.
pub(crate) fn register(registry: &mut Registry) {
    registry.register::<UiWindow>();
    registry.register::<UiContentScale>();
    registry.register::<UiPopup>();
    registry.register::<UiWindowState>();
    registry.register::<UiOverlays>();
}

/// `luna.ui.overlay` (`PostUpdate`, after layout): applies the frame's deferred hides, sizes
/// and places shown windows and paints their decorations. Returns whether a window's rect or
/// visibility changed, so layout runs again.
pub(crate) fn after_layout(registry: &mut Registry) -> bool {
    let changed = popup::place(registry);
    crate::widgets::menu::track(registry);
    native::sync(registry);
    decor::paint(registry);
    changed
}
