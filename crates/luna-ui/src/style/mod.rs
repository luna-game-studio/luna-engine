//! Styling: style boxes (shared resource entities that paint a node's backgrounds and frames).

pub mod stylebox;

pub use stylebox::*;

pub(crate) fn register(world: &mut luna_ecs::World) {
    stylebox::register(world);
}
