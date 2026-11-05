//! The interface between a vehicle and what drives it.

use std::any::Any;
use std::fmt::Debug;
use std::sync::Arc;

use crate::constraints::{ConstraintBody, OtherBodies};
use crate::stream::{StreamIn, StreamOut};
use crate::vehicle::{VehicleConstraint, WheelSettingsKind};
use crate::world::PhysicsWorld;

/// Creates the controller of a vehicle.
pub trait VehicleControllerSettings: Any + Debug + Send + Sync {
    /// The controller for a vehicle with these wheels (which must be of the controller's kind).
    fn construct_controller(&self, wheels: &[WheelSettingsKind]) -> Box<dyn VehicleController>;

    /// Name the restore function is registered under (see `serialize`).
    fn type_name(&self) -> &'static str {
        std::any::type_name::<Self>()
    }

    /// Writes the data the registered restore function reads back. Nothing by default.
    fn save_binary_state(&self, _out: &mut dyn StreamOut) {}

    /// True when these settings can drive these wheels: the wheels are of the controller's
    /// kind, every wheel index they hold is in range and their values are what the controller
    /// requires. Restored vehicle settings that fail it are rejected. True by default.
    fn can_drive(&self, _wheels: &[WheelSettingsKind]) -> bool {
        true
    }
}

/// Accelerates, brakes and steers a vehicle. The vehicle calls it from its step (with the
/// vehicle body and its wheel contacts as of that moment) and from the velocity solve.
pub trait VehicleController: Any + Debug + Send + Sync {
    /// Settings that create a controller like this one.
    fn settings(&self) -> Arc<dyn VehicleControllerSettings>;

    /// The vehicle may sleep (no input, not shifting, engine idling).
    fn allow_sleep(&self) -> bool;

    /// Before the wheels test for the ground (steering).
    fn pre_collide(&mut self, vehicle: &mut VehicleConstraint, world: &PhysicsWorld, dt: f32);

    /// After the wheels found the ground (engine, transmission, brakes).
    fn post_collide(&mut self, vehicle: &mut VehicleConstraint, world: &PhysicsWorld, dt: f32);

    /// One velocity iteration of the tire impulses along and across the ground; `body` is the
    /// vehicle body, `others` the ground under the wheels. True if an impulse was applied.
    fn solve_longitudinal_and_lateral_constraints(
        &mut self,
        vehicle: &mut VehicleConstraint,
        body: &mut ConstraintBody,
        others: &mut OtherBodies,
        dt: f32,
    ) -> bool;

    /// Appends the state carried from step to step (rollback).
    fn save_state(&self, out: &mut dyn StreamOut);

    /// Reads what `save_state` wrote.
    fn restore_state(&mut self, inp: &mut dyn StreamIn);
}

impl dyn VehicleController {
    pub fn downcast_ref<T: VehicleController>(&self) -> Option<&T> {
        (self as &dyn Any).downcast_ref()
    }

    pub fn downcast_mut<T: VehicleController>(&mut self) -> Option<&mut T> {
        (self as &mut dyn Any).downcast_mut()
    }
}
