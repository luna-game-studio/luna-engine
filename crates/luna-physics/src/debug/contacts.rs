//! Drawing the contacts of the last step.

use super::{Color, DebugRenderer};
use crate::world::PhysicsWorld;

impl PhysicsWorld {
    /// Draws the contact constraints of the last step: contact points on both bodies (larger
    /// when they carried an impulse), the manifold outline in orange, and the normal and
    /// friction tangents at the first point.
    pub fn draw_contact_manifolds(&self, r: &mut dyn DebugRenderer) {
        self.contacts.draw(&self.bodies, r, Color::ORANGE);
    }
}
