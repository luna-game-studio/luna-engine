//! Vehicles, modeled on Jolt Physics: a [`VehicleConstraint`] on a dynamic body with wheels,
//! suspension and tires, a [`VehicleCollisionTester`] that finds the ground under the wheels,
//! and a [`VehicleController`] that drives it: [`WheeledVehicleController`] (engine,
//! transmission, differentials), [`MotorcycleController`] (plus a lean spring) or
//! [`TrackedVehicleController`] (two tracks).
//!
//! ```ignore
//! let mut vehicle = VehicleConstraint::new(world.body(car).unwrap(), &settings);
//! vehicle.set_vehicle_collision_tester(Arc::new(VehicleCollisionTesterRay::with_layer(MOVING)));
//! let (id, _listener) = world.add_vehicle_constraint(vehicle);
//! world
//!     .constraint_as_mut::<VehicleConstraint>(id)
//!     .unwrap()
//!     .controller_as_mut::<WheeledVehicleController>()
//!     .unwrap()
//!     .set_driver_input(1.0, 0.0, 0.0, 0.0);
//! ```

mod constraint;
mod controller;
mod curve;
mod motorcycle;
mod powertrain;
pub(crate) mod serialize;
mod tester;
mod tracked;
mod wheel;
mod wheeled;

#[cfg(test)]
pub(crate) mod tests;

pub use constraint::{
    CombineFriction, VehicleAntiRollBar, VehicleConstraint, VehicleConstraintSettings,
    VehicleStepCallback, VehicleStepListener, default_combine_friction,
};
pub use controller::{VehicleController, VehicleControllerSettings};
pub use curve::{CurvePoint, LinearCurve};
pub use motorcycle::{MotorcycleController, MotorcycleControllerSettings};
pub use powertrain::{
    ANGULAR_VELOCITY_TO_RPM, TrackSide, TransmissionMode, VehicleDifferentialSettings,
    VehicleEngine, VehicleEngineSettings, VehicleTrack, VehicleTrackSettings, VehicleTransmission,
    VehicleTransmissionSettings,
};
pub use tester::{
    VehicleCollisionFilters, VehicleCollisionTester, VehicleCollisionTesterCastCylinder,
    VehicleCollisionTesterCastSphere, VehicleCollisionTesterRay, WheelContact,
};
pub use tracked::{TrackedVehicleController, TrackedVehicleControllerSettings};
pub use wheel::{Wheel, WheelSettings, WheelSettingsKind, WheelSettingsTv, WheelSettingsWv};
pub use wheeled::{
    TireMaxImpulseCallback, WheeledVehicleController, WheeledVehicleControllerSettings,
    default_tire_max_impulse,
};
