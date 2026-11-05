//! Vehicle tests mirrored from the reference implementation, its samples as scenarios, and a
//! driving scene checked against a build of it.

mod constraint;
mod crosscheck;
mod samples;
pub(crate) mod serialize;
mod wheeled;

use std::sync::Arc;

use crate::body::{Activation, BodyCreationSettings, BodyId, MotionType, OverrideMassProperties};
use crate::constraints::ConstraintId;
use crate::layers::tests::layers;
use crate::math::{Quat, RVec3, Vec3A};
use crate::shape::{BoxShape, OffsetCenterOfMassShape};
use crate::step::tests::Ctx;
use crate::vehicle::{
    VehicleAntiRollBar, VehicleCollisionTesterCastSphere, VehicleCollisionTesterRay,
    VehicleConstraint, VehicleConstraintSettings, VehicleDifferentialSettings, WheelSettingsWv,
    WheeledVehicleController, WheeledVehicleControllerSettings,
};

pub(crate) const FL: usize = 0;
pub(crate) const FR: usize = 1;
pub(crate) const BL: usize = 2;
pub(crate) const BR: usize = 3;

/// The simple car of the reference tests.
#[derive(Clone, Copy, Debug)]
pub(crate) struct CarSettings {
    pub position: RVec3,
    pub use_cast_sphere: bool,
    pub wheel_radius: f32,
    pub wheel_width: f32,
    pub half_vehicle_length: f32,
    pub half_vehicle_width: f32,
    pub half_vehicle_height: f32,
    pub wheel_offset_horizontal: f32,
    pub wheel_offset_vertical: f32,
    pub suspension_min_length: f32,
    pub suspension_max_length: f32,
    pub max_steering_angle: f32,
    pub four_wheel_drive: bool,
    pub front_back_limited_slip_ratio: f32,
    pub left_right_limited_slip_ratio: f32,
    pub anti_rollbar: bool,
}

impl Default for CarSettings {
    fn default() -> Self {
        Self {
            position: RVec3::new(0.0, 2.0, 0.0),
            use_cast_sphere: true,
            wheel_radius: 0.3,
            wheel_width: 0.1,
            half_vehicle_length: 2.0,
            half_vehicle_width: 0.9,
            half_vehicle_height: 0.2,
            wheel_offset_horizontal: 1.4,
            wheel_offset_vertical: 0.18,
            suspension_min_length: 0.3,
            suspension_max_length: 0.5,
            max_steering_angle: 30.0f32.to_radians(),
            four_wheel_drive: false,
            front_back_limited_slip_ratio: 1.4,
            left_right_limited_slip_ratio: 1.4,
            anti_rollbar: true,
        }
    }
}

/// The car body: a box with the center of mass lowered to its bottom, 1500 kg.
pub(crate) fn car_body(c: &mut Ctx, s: &CarSettings, rotation: Quat) -> BodyId {
    let shape = Arc::new(OffsetCenterOfMassShape::new(
        Arc::new(BoxShape::new(
            Vec3A::new(
                s.half_vehicle_width,
                s.half_vehicle_height,
                s.half_vehicle_length,
            ),
            0.05,
        )),
        Vec3A::new(0.0, -s.half_vehicle_height, 0.0),
    ));
    let mut b = BodyCreationSettings::new(
        shape,
        s.position,
        rotation,
        MotionType::Dynamic,
        layers::MOVING,
    );
    b.override_mass_properties = OverrideMassProperties::CalculateInertia;
    b.mass_properties_override.mass = 1500.0;
    c.create_body(&b, Activation::Activate)
}

/// The vehicle settings of the reference tests' car.
pub(crate) fn car_settings(s: &CarSettings) -> VehicleConstraintSettings {
    let wheel = |x: f32, z: f32, steer: f32, hand_brake: f32| {
        let mut w = WheelSettingsWv {
            max_steer_angle: steer,
            max_hand_brake_torque: hand_brake,
            ..Default::default()
        };
        w.base.position = Vec3A::new(x, -s.wheel_offset_vertical, z);
        w.base.radius = s.wheel_radius;
        w.base.width = s.wheel_width;
        w.base.suspension_min_length = s.suspension_min_length;
        w.base.suspension_max_length = s.suspension_max_length;
        w.into()
    };
    let (x, z) = (s.half_vehicle_width, s.wheel_offset_horizontal);
    // Front wheels have no hand brake.
    let wheels = vec![
        wheel(x, z, s.max_steering_angle, 0.0),
        wheel(-x, z, s.max_steering_angle, 0.0),
        wheel(x, -z, 0.0, 4000.0),
        wheel(-x, -z, 0.0, 4000.0),
    ];
    let mut differentials = vec![VehicleDifferentialSettings {
        left_wheel: Some(FL),
        right_wheel: Some(FR),
        limited_slip_ratio: s.left_right_limited_slip_ratio,
        ..Default::default()
    }];
    if s.four_wheel_drive {
        differentials.push(VehicleDifferentialSettings {
            left_wheel: Some(BL),
            right_wheel: Some(BR),
            limited_slip_ratio: s.left_right_limited_slip_ratio,
            ..Default::default()
        });
        for d in &mut differentials {
            d.engine_torque_ratio = 0.5;
        }
    }
    let anti_roll_bars = if s.anti_rollbar {
        vec![
            VehicleAntiRollBar {
                left_wheel: FL,
                right_wheel: FR,
                ..Default::default()
            },
            VehicleAntiRollBar {
                left_wheel: BL,
                right_wheel: BR,
                ..Default::default()
            },
        ]
    } else {
        Vec::new()
    };
    let mut v = VehicleConstraintSettings {
        max_pitch_roll_angle: 60.0f32.to_radians(),
        wheels,
        anti_roll_bars,
        controller: Arc::new(WheeledVehicleControllerSettings {
            differentials,
            differential_limited_slip_ratio: s.front_back_limited_slip_ratio,
            ..Default::default()
        }),
        ..Default::default()
    };
    v.common.draw_constraint_size = 0.1;
    v
}

/// Adds the reference tests' car: (vehicle constraint, body).
pub(crate) fn add_car(c: &mut Ctx, s: &CarSettings) -> (ConstraintId, BodyId) {
    let body = car_body(c, s, Quat::IDENTITY);
    let mut vehicle = VehicleConstraint::new(c.body(body), &car_settings(s));
    if s.use_cast_sphere {
        vehicle.set_vehicle_collision_tester(Arc::new(
            VehicleCollisionTesterCastSphere::with_layer(layers::MOVING, 0.5 * s.wheel_width),
        ));
    } else {
        vehicle.set_vehicle_collision_tester(Arc::new(VehicleCollisionTesterRay::with_layer(
            layers::MOVING,
        )));
    }
    let (id, _) = c.w.add_vehicle_constraint(vehicle);
    (id, body)
}

pub(crate) fn vehicle(c: &mut Ctx, id: ConstraintId) -> &mut VehicleConstraint {
    c.w.constraint_as_mut::<VehicleConstraint>(id).unwrap()
}

pub(crate) fn controller(c: &mut Ctx, id: ConstraintId) -> &mut WheeledVehicleController {
    vehicle(c, id).controller_as_mut().unwrap()
}
