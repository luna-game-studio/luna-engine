//! A two wheeled vehicle that a spring keeps balanced and leans into turns.

use std::ops::{Deref, DerefMut};
use std::sync::Arc;

use crate::constraints::{ConstraintBody, OtherBodies};
use crate::math::{Quat, Vec3A, acos, asin, tan};
use crate::stream::{StreamIn, StreamOut};
use crate::vehicle::constraint::normalized_or;
use crate::vehicle::wheeled::{assert_wheel_kinds, sign};
use crate::vehicle::{
    VehicleConstraint, VehicleController, VehicleControllerSettings, WheelSettingsKind,
    WheeledVehicleController, WheeledVehicleControllerSettings,
};
use crate::world::PhysicsWorld;

#[derive(Clone, Debug, PartialEq)]
pub struct MotorcycleControllerSettings {
    pub wheeled: WheeledVehicleControllerSettings,
    /// How far the bike may lean into a turn (rad).
    pub max_lean_angle: f32,
    pub lean_spring_constant: f32,
    pub lean_spring_damping: f32,
    /// Adds this coefficient times the integral of the lean error (a PID controller).
    pub lean_spring_integration_coefficient: f32,
    /// Decay of that integral while a wheel is off the ground: `e^(-decay t)`.
    pub lean_spring_integration_coefficient_decay: f32,
    /// 0 = no smoothing of the lean target, 1 = it never changes (per step, so frame rate
    /// dependent).
    pub lean_smoothing_factor: f32,
}

impl Default for MotorcycleControllerSettings {
    fn default() -> Self {
        Self {
            wheeled: WheeledVehicleControllerSettings::default(),
            max_lean_angle: 45.0f32.to_radians(),
            lean_spring_constant: 5000.0,
            lean_spring_damping: 1000.0,
            lean_spring_integration_coefficient: 0.0,
            lean_spring_integration_coefficient_decay: 4.0,
            lean_smoothing_factor: 0.8,
        }
    }
}

impl VehicleControllerSettings for MotorcycleControllerSettings {
    fn construct_controller(&self, wheels: &[WheelSettingsKind]) -> Box<dyn VehicleController> {
        assert_wheel_kinds(wheels, true);
        Box::new(MotorcycleController::new(self))
    }

    fn save_binary_state(&self, out: &mut dyn crate::stream::StreamOut) {
        out.write(self);
    }

    fn can_drive(&self, wheels: &[WheelSettingsKind]) -> bool {
        let lean = [
            self.max_lean_angle,
            self.lean_spring_constant,
            self.lean_spring_damping,
            self.lean_spring_integration_coefficient,
            self.lean_spring_integration_coefficient_decay,
            self.lean_smoothing_factor,
        ];
        lean.iter().all(|f| f.is_finite()) && self.wheeled.can_drive(wheels)
    }
}

/// A [`WheeledVehicleController`] (through `Deref`) whose lean spring keeps the bike upright,
/// leaning in the direction of the ground's push on the wheels, and which limits steering by
/// speed so the bike does not tip over.
#[derive(Debug)]
pub struct MotorcycleController {
    wheeled: WheeledVehicleController,
    enable_lean_controller: bool,
    enable_lean_steering_limit: bool,
    max_lean_angle: f32,
    lean_spring_constant: f32,
    lean_spring_damping: f32,
    lean_spring_integration_coefficient: f32,
    lean_spring_integration_coefficient_decay: f32,
    lean_smoothing_factor: f32,
    target_lean: Vec3A,
    lean_spring_integrated_delta_angle: f32,
    applied_impulse: f32,
}

impl Deref for MotorcycleController {
    type Target = WheeledVehicleController;
    fn deref(&self) -> &WheeledVehicleController {
        &self.wheeled
    }
}

impl DerefMut for MotorcycleController {
    fn deref_mut(&mut self) -> &mut WheeledVehicleController {
        &mut self.wheeled
    }
}

impl MotorcycleController {
    pub fn new(settings: &MotorcycleControllerSettings) -> Self {
        Self {
            wheeled: WheeledVehicleController::new(&settings.wheeled),
            enable_lean_controller: true,
            enable_lean_steering_limit: true,
            max_lean_angle: settings.max_lean_angle,
            lean_spring_constant: settings.lean_spring_constant,
            lean_spring_damping: settings.lean_spring_damping,
            lean_spring_integration_coefficient: settings.lean_spring_integration_coefficient,
            lean_spring_integration_coefficient_decay: settings
                .lean_spring_integration_coefficient_decay,
            lean_smoothing_factor: settings.lean_smoothing_factor,
            target_lean: Vec3A::ZERO,
            lean_spring_integrated_delta_angle: 0.0,
            applied_impulse: 0.0,
        }
    }

    /// Distance between the front and back wheels along the forward axis.
    pub fn wheel_base(&self, vehicle: &VehicleConstraint) -> f32 {
        let (mut low, mut high) = (f32::MAX, -f32::MAX);
        for w in vehicle.wheels() {
            let s = w.settings();
            // The fully extended suspension, or the force point when it is used.
            let point = if s.enable_suspension_force_point {
                s.suspension_force_point
            } else {
                s.position + s.suspension_direction * s.suspension_max_length
            };
            let value = point.dot(vehicle.local_forward());
            low = low.min(value);
            high = high.max(value);
        }
        high - low
    }

    /// Off lets the bike fall over.
    pub fn enable_lean_controller(&mut self, enable: bool) {
        self.enable_lean_controller = enable;
    }

    pub fn is_lean_controller_enabled(&self) -> bool {
        self.enable_lean_controller
    }

    /// Limits steering by speed so turning does not tip the bike over (on by default).
    pub fn enable_lean_steering_limit(&mut self, enable: bool) {
        self.enable_lean_steering_limit = enable;
    }

    pub fn is_lean_steering_limit_enabled(&self) -> bool {
        self.enable_lean_steering_limit
    }

    pub fn set_lean_spring_constant(&mut self, k: f32) {
        self.lean_spring_constant = k;
    }

    pub fn lean_spring_constant(&self) -> f32 {
        self.lean_spring_constant
    }

    pub fn set_lean_spring_damping(&mut self, c: f32) {
        self.lean_spring_damping = c;
    }

    pub fn lean_spring_damping(&self) -> f32 {
        self.lean_spring_damping
    }

    pub fn set_lean_spring_integration_coefficient(&mut self, c: f32) {
        self.lean_spring_integration_coefficient = c;
    }

    pub fn lean_spring_integration_coefficient(&self) -> f32 {
        self.lean_spring_integration_coefficient
    }

    pub fn set_lean_spring_integration_coefficient_decay(&mut self, decay: f32) {
        self.lean_spring_integration_coefficient_decay = decay;
    }

    pub fn lean_spring_integration_coefficient_decay(&self) -> f32 {
        self.lean_spring_integration_coefficient_decay
    }

    pub fn set_lean_smoothing_factor(&mut self, factor: f32) {
        self.lean_smoothing_factor = factor;
    }

    pub fn lean_smoothing_factor(&self) -> f32 {
        self.lean_smoothing_factor
    }

    /// The direction the bike leans towards (world space).
    pub fn target_lean(&self) -> Vec3A {
        self.target_lean
    }
}

/// Signed angle from `from` to `to` around `axis`.
fn signed_angle(from: Vec3A, to: Vec3A, axis: Vec3A) -> f32 {
    -sign(from.cross(to).dot(axis)) * acos(from.dot(to))
}

impl VehicleController for MotorcycleController {
    fn settings(&self) -> Arc<dyn VehicleControllerSettings> {
        Arc::new(MotorcycleControllerSettings {
            wheeled: self.wheeled.to_settings(),
            max_lean_angle: self.max_lean_angle,
            lean_spring_constant: self.lean_spring_constant,
            lean_spring_damping: self.lean_spring_damping,
            lean_spring_integration_coefficient: self.lean_spring_integration_coefficient,
            lean_spring_integration_coefficient_decay: self
                .lean_spring_integration_coefficient_decay,
            lean_smoothing_factor: self.lean_smoothing_factor,
        })
    }

    fn allow_sleep(&self) -> bool {
        self.wheeled.allow_sleep()
    }

    fn pre_collide(&mut self, vehicle: &mut VehicleConstraint, world: &PhysicsWorld, dt: f32) {
        self.wheeled.steer(vehicle);

        let body = world
            .body(vehicle.vehicle_body())
            .expect("vehicle body exists");
        let forward = body.rotation() * vehicle.local_forward();
        let wheel_base = self.wheel_base(vehicle);
        let world_up = vehicle.world_up();

        if self.enable_lean_controller {
            // Lean in the direction of the total push of the ground on the wheels, smoothed.
            let mut target = Vec3A::ZERO;
            for w in vehicle.wheels().iter().filter(|w| w.has_contact()) {
                target += w.contact_normal() * w.suspension_lambda()
                    + w.contact_lateral() * w.lateral_lambda();
            }
            let target = normalized_or(target, world_up);
            self.target_lean = self.lean_smoothing_factor * self.target_lean
                + (1.0 - self.lean_smoothing_factor) * target;
            // Sideways only.
            self.target_lean -= forward * self.target_lean.dot(forward);
            self.target_lean = normalized_or(self.target_lean, world_up);

            // At most the max lean angle.
            let adjusted_world_up =
                normalized_or(world_up - forward * world_up.dot(forward), world_up);
            let w_angle = signed_angle(self.target_lean, adjusted_world_up, forward);
            if w_angle.abs() > self.max_lean_angle {
                self.target_lean =
                    Quat::from_axis_angle(forward.into(), sign(w_angle) * self.max_lean_angle)
                        * adjusted_world_up;
            }

            let up = body.rotation() * vehicle.local_up();
            self.lean_spring_integrated_delta_angle +=
                signed_angle(self.target_lean, up, forward) * dt;
        } else {
            self.target_lean = world_up;
            self.lean_spring_integrated_delta_angle = 0.0;
        }

        // Lean angle = atan(v² / (g R)) and turn radius R = wheel base / (sin(steer) cos(caster))
        // give the steer angle for the max lean: asin(wheel base tan(lean) g / (v² cos(caster))).
        let gravity = if vehicle.is_gravity_overridden() {
            vehicle.gravity_override()
        } else {
            world.gravity()
        };
        let max_steer_angle_factor = wheel_base * tan(self.max_lean_angle) * gravity.length();
        let velocity = body.linear_velocity().dot(forward);
        let velocity_sq = velocity * velocity;
        let steer_strength = self.wheeled.right_input.abs();
        let steer_sign = -sign(self.wheeled.right_input);
        let local_up = vehicle.local_up();
        for w in vehicle.wheels_mut() {
            let s = w.settings_wv();
            if s.max_steer_angle == 0.0 {
                continue;
            }
            let cos_caster_angle = s.base.steering_axis.dot(local_up);
            let mut steer_angle = steer_strength * s.max_steer_angle;
            if self.enable_lean_steering_limit && velocity_sq > 1.0e-6 && cos_caster_angle > 1.0e-6
            {
                let max = asin(max_steer_angle_factor / (velocity_sq * cos_caster_angle));
                steer_angle = steer_angle.min(max);
            }
            w.set_steer_angle(steer_sign * steer_angle);
        }

        self.applied_impulse = 0.0;
    }

    fn post_collide(&mut self, vehicle: &mut VehicleConstraint, world: &PhysicsWorld, dt: f32) {
        self.wheeled.drive(vehicle, world, dt);
    }

    fn solve_longitudinal_and_lateral_constraints(
        &mut self,
        vehicle: &mut VehicleConstraint,
        body: &mut ConstraintBody,
        others: &mut OtherBodies,
        dt: f32,
    ) -> bool {
        let mut impulse = self.wheeled.solve_tires(vehicle, body, others, dt);
        if !self.enable_lean_controller {
            return impulse;
        }
        // Leaning with a wheel off the ground spins the bike out.
        let all_in_contact = vehicle
            .wheels()
            .iter()
            .all(|w| w.has_contact() && w.suspension_lambda() > 0.0);
        if !all_in_contact {
            self.lean_spring_integrated_delta_angle *=
                (1.0 - self.lean_spring_integration_coefficient_decay * dt).max(0.0);
            return impulse;
        }
        let ConstraintBody::Dynamic(body) = body else {
            return impulse;
        };
        let forward = body.rotation() * vehicle.local_forward();
        let up = body.rotation() * vehicle.local_up();
        let d_angle = signed_angle(self.target_lean, up, forward);
        let ddt_angle = body.angular_velocity().dot(forward);
        let total_impulse = (self.lean_spring_constant * d_angle
            - self.lean_spring_damping * ddt_angle
            + self.lean_spring_integration_coefficient * self.lean_spring_integrated_delta_angle)
            * dt;
        // Only the part not applied in earlier iterations.
        let old_w = body.angular_velocity();
        let delta_impulse = total_impulse - self.applied_impulse;
        body.add_angular_impulse(delta_impulse * forward);
        self.applied_impulse = total_impulse;

        // Cancel the average velocity change of the contact points (weighed by their load).
        let dw = body.angular_velocity() - old_w;
        let (mut linear_acceleration, mut total_lambda) = (Vec3A::ZERO, 0.0);
        for w in vehicle.wheels() {
            let lambda = w.suspension_lambda();
            total_lambda += lambda;
            let r = crate::math::to_vec3a(w.contact_position() - body.center_of_mass_position());
            linear_acceleration += lambda * dw.cross(r);
        }
        let inv_mass = body.motion_properties().unwrap().inverse_mass();
        body.add_impulse(-linear_acceleration / (total_lambda * inv_mass));
        impulse |= delta_impulse != 0.0;
        impulse
    }

    fn save_state(&self, out: &mut dyn StreamOut) {
        self.wheeled.save(out);
        out.write(&self.target_lean);
    }

    fn restore_state(&mut self, inp: &mut dyn StreamIn) {
        self.wheeled.restore(inp);
        inp.read(&mut self.target_lean);
    }
}
