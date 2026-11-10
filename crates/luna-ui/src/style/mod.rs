//! Styling: themes (items looked up through the cascade), the default theme and style boxes
//! (shared resource entities that paint a node's backgrounds and frames).

mod cascade;
pub(crate) mod default_theme;
mod icons;
mod resolved;
pub mod stylebox;
pub mod theme;

pub use cascade::{has, resolve};
pub(crate) use resolved::{Item, Styles, item_value, resolve_new, sync};
pub use resolved::{RESOLVED_BLOB, value};
pub use stylebox::*;
pub use theme::*;

pub(crate) fn register(registry: &mut luna_ecs::Registry) {
    stylebox::register(registry);
    theme::register(registry);
    registry.register_blob(RESOLVED_BLOB);
}
