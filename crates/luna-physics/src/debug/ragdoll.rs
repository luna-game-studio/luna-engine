//! Drawing ragdolls.

use super::{BodyDrawSettings, DebugRenderer};
use crate::body::Body;
use crate::ragdoll::Ragdoll;
use crate::world::PhysicsWorld;

impl Ragdoll {
    /// Draws the ragdoll's bodies as `settings` asks and, with `constraints`, its constraints
    /// (and with `limits` their limits).
    pub fn draw(
        &self,
        world: &PhysicsWorld,
        settings: &BodyDrawSettings,
        r: &mut dyn DebugRenderer,
        constraints: bool,
        limits: bool,
    ) {
        let ids = self.body_ids();
        let mine = |b: &Body| ids.contains(&b.id());
        world.draw_bodies(settings, r, Some(&mine));
        for i in 0..self.constraint_count() {
            let c = self.constraint(world, i);
            if constraints {
                world.draw_constraint(r, c);
            }
            if limits {
                world.draw_constraint_limit(r, c);
            }
        }
    }
}
