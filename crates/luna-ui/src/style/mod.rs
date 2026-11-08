//! Styling: themes (items looked up through the cascade), the default theme and style boxes
//! (shared resource entities that paint a node's backgrounds and frames).

mod cascade;
pub(crate) mod default_theme;
mod icons;
pub mod stylebox;
pub mod theme;

pub(crate) use cascade::SETTINGS;
pub use cascade::{has, resolve};
pub use stylebox::*;
pub use theme::*;

pub(crate) fn register(world: &mut luna_ecs::World) {
    stylebox::register(world);
    theme::register(world);
}
