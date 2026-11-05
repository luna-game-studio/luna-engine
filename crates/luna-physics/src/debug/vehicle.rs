//! Drawing vehicles: wheels, suspension and controller state.

use super::DebugRenderer;
use crate::vehicle::VehicleConstraint;
use crate::world::PhysicsWorld;

/// Draws a vehicle constraint (called by `PhysicsWorld::draw_constraints`).
pub(crate) fn draw_vehicle_constraint(
    _r: &mut dyn DebugRenderer,
    _vehicle: &VehicleConstraint,
    _world: &PhysicsWorld,
) {
}
