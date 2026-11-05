//! Drawing the broadphase trees.

use super::{Color, DebugRenderer};
use crate::world::PhysicsWorld;

impl PhysicsWorld {
    /// Draws the bounds of every quad tree node below the roots, one color per tree depth, and
    /// with `bodies` the bounds the tree stores for each body (white).
    pub fn draw_broad_phase(&self, r: &mut dyn DebugRenderer, bodies: bool) {
        self.broad_phase()
            .for_each_child_bounds(&mut |_, depth, bounds, is_body| {
                if !is_body {
                    r.draw_wire_box(bounds, Color::distinct(depth));
                } else if bodies {
                    r.draw_wire_box(bounds, Color::WHITE);
                }
            });
    }
}
