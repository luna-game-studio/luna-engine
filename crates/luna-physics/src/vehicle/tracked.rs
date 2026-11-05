//! A vehicle with two tracks (a tank), steered by turning the tracks at different rates.

use std::sync::Arc;

use crate::constraints::{ConstraintBody, OtherBodies};
use crate::math::PI;
use crate::stream::{StreamIn, StreamOut};
use crate::vehicle::powertrain::ANGULAR_VELOCITY_TO_RPM;
use crate::vehicle::wheeled::{assert_wheel_kinds, sign, wheel_kinds_match};
use crate::vehicle::{
    TrackSide, TransmissionMode, VehicleConstraint, VehicleController, VehicleControllerSettings,
    VehicleEngine, VehicleEngineSettings, VehicleTrack, VehicleTrackSettings, VehicleTransmission,
    VehicleTransmissionSettings, Wheel, WheelSettingsKind,
};
use crate::world::PhysicsWorld;

/// Defaults loosely after an M1 Abrams with a tenth of its mass (so torques are a tenth too):
/// very heavy bodies against light ones do not simulate well.
#[derive(Clone, Debug, PartialEq)]
pub struct TrackedVehicleControllerSettings {
    pub engine: VehicleEngineSettings,
    pub transmission: VehicleTransmissionSettings,
    /// Left, right.
    pub tracks: [VehicleTrackSettings; 2],
}

impl Default for TrackedVehicleControllerSettings {
    fn default() -> Self {
        Self {
            engine: VehicleEngineSettings {
                min_rpm: 500.0,
                max_rpm: 4000.0,
                max_torque: 500.0,
                ..Default::default()
            },
            transmission: VehicleTransmissionSettings {
                shift_down_rpm: 1000.0,
                shift_up_rpm: 3500.0,
                gear_ratios: vec![4.0, 3.0, 2.0, 1.0],
                reverse_gear_ratios: vec![-4.0, -3.0],
                ..Default::default()
            },
            tracks: Default::default(),
        }
    }
}

impl VehicleControllerSettings for TrackedVehicleControllerSettings {
    fn construct_controller(&self, wheels: &[WheelSettingsKind]) -> Box<dyn VehicleController> {
        assert_wheel_kinds(wheels, false);
        Box::new(TrackedVehicleController::new(self))
    }

    fn save_binary_state(&self, out: &mut dyn crate::stream::StreamOut) {
        out.write(self);
    }

    fn can_drive(&self, wheels: &[WheelSettingsKind]) -> bool {
        wheel_kinds_match(wheels, false)
            && self.tracks.iter().all(|t| {
                t.driven_wheel < wheels.len() && t.wheels.iter().all(|&w| w < wheels.len())
            })
    }
}

/// Drives a vehicle with tracks ([`WheelSettingsTv`](crate::vehicle::WheelSettingsTv)).
#[derive(Debug)]
pub struct TrackedVehicleController {
    forward_input: f32,
    left_ratio: f32,
    right_ratio: f32,
    brake_input: f32,
    engine: VehicleEngine,
    transmission: VehicleTransmission,
    tracks: [VehicleTrack; 2],
    /// Where (body space) and how big the RPM meter is drawn.
    rpm_meter: (crate::math::Vec3A, f32),
}

impl TrackedVehicleController {
    pub fn new(settings: &TrackedVehicleControllerSettings) -> Self {
        debug_assert!(
            settings.transmission.mode != TransmissionMode::Auto
                || settings.transmission.shift_up_rpm < settings.engine.max_rpm
        );
        Self {
            forward_input: 0.0,
            left_ratio: 1.0,
            right_ratio: 1.0,
            brake_input: 0.0,
            engine: VehicleEngine::new(settings.engine.clone()),
            transmission: VehicleTransmission::new(settings.transmission.clone()),
            tracks: settings.tracks.clone().map(VehicleTrack::new),
            rpm_meter: (crate::math::Vec3A::Y, 0.5),
        }
    }

    /// `forward` in [-1, 1] (auto transmission; [0, 1] gas with a manual one); `left_ratio` and
    /// `right_ratio` in [-1, 1], not 0, multiply the rotation rate of each track (steering;
    /// opposite signs turn on the spot); `brake` in [0, 1].
    pub fn set_driver_input(
        &mut self,
        forward: f32,
        left_ratio: f32,
        right_ratio: f32,
        brake: f32,
    ) {
        debug_assert!(left_ratio != 0.0 && right_ratio != 0.0);
        self.forward_input = forward;
        self.left_ratio = left_ratio;
        self.right_ratio = right_ratio;
        self.brake_input = brake;
    }

    pub fn set_forward_input(&mut self, forward: f32) {
        self.forward_input = forward;
    }

    pub fn forward_input(&self) -> f32 {
        self.forward_input
    }

    pub fn set_left_ratio(&mut self, ratio: f32) {
        debug_assert!(ratio != 0.0);
        self.left_ratio = ratio;
    }

    pub fn left_ratio(&self) -> f32 {
        self.left_ratio
    }

    pub fn set_right_ratio(&mut self, ratio: f32) {
        debug_assert!(ratio != 0.0);
        self.right_ratio = ratio;
    }

    pub fn right_ratio(&self) -> f32 {
        self.right_ratio
    }

    pub fn set_brake_input(&mut self, brake: f32) {
        self.brake_input = brake;
    }

    pub fn brake_input(&self) -> f32 {
        self.brake_input
    }

    pub fn engine(&self) -> &VehicleEngine {
        &self.engine
    }

    pub fn engine_mut(&mut self) -> &mut VehicleEngine {
        &mut self.engine
    }

    pub fn transmission(&self) -> &VehicleTransmission {
        &self.transmission
    }

    pub fn transmission_mut(&mut self) -> &mut VehicleTransmission {
        &mut self.transmission
    }

    pub fn tracks(&self) -> &[VehicleTrack; 2] {
        &self.tracks
    }

    pub fn tracks_mut(&mut self) -> &mut [VehicleTrack; 2] {
        &mut self.tracks
    }

    pub fn track(&self, side: TrackSide) -> &VehicleTrack {
        &self.tracks[side as usize]
    }

    /// Keeps the left / right speed ratio, exchanging momentum by the track inertias.
    fn sync_left_right_tracks(&mut self) {
        let (l, r) = (self.left_ratio, self.right_ratio);
        let [tl, tr] = &mut self.tracks;
        if l * r > 0.0 {
            // (wl + dl) / (wr + dr) = l / r with dl Ir = -dr Il.
            let impulse = (l * tr.angular_velocity - r * tl.angular_velocity)
                / (l * tr.inertia + r * tl.inertia);
            tl.angular_velocity += impulse * tl.inertia;
            tr.angular_velocity -= impulse * tr.inertia;
        } else {
            // (wl + dl) / (wr + dr) = l / r with dl Ir = dr Il.
            let impulse = (l * tr.angular_velocity - r * tl.angular_velocity)
                / (r * tl.inertia - l * tr.inertia);
            tl.angular_velocity += impulse * tl.inertia;
            tr.angular_velocity += impulse * tr.inertia;
        }
    }

    /// A wheel turns with its track, scaled by the radius of the driven wheel.
    fn wheel_angular_velocity(&self, wheels: &[Wheel], wheel: &Wheel) -> f32 {
        let track = &self.tracks[wheel.track_index.expect("wheel is in a track")];
        track.angular_velocity * wheels[track.driven_wheel].settings().radius
            / wheel.settings().radius
    }

    fn update_wheel_angular_velocities(&self, vehicle: &mut VehicleConstraint) {
        let speeds: Vec<f32> = vehicle
            .wheels()
            .iter()
            .map(|w| self.wheel_angular_velocity(vehicle.wheels(), w))
            .collect();
        for (w, speed) in vehicle.wheels_mut().iter_mut().zip(speeds) {
            w.set_angular_velocity(speed);
        }
    }
}

impl VehicleController for TrackedVehicleController {
    fn settings(&self) -> Arc<dyn VehicleControllerSettings> {
        Arc::new(TrackedVehicleControllerSettings {
            engine: self.engine.settings().clone(),
            transmission: self.transmission.settings().clone(),
            tracks: [
                self.tracks[0].settings().clone(),
                self.tracks[1].settings().clone(),
            ],
        })
    }

    fn allow_sleep(&self) -> bool {
        self.forward_input == 0.0 && self.transmission.allow_sleep() && self.engine.allow_sleep()
    }

    fn pre_collide(&mut self, vehicle: &mut VehicleConstraint, _world: &PhysicsWorld, dt: f32) {
        for (t, track) in self.tracks.iter().enumerate() {
            for &w in &track.wheels {
                vehicle.wheel_mut(w).track_index = Some(t);
            }
        }
        for t in &mut self.tracks {
            t.angular_velocity *= (1.0 - t.angular_damping * dt).max(0.0);
        }
    }

    fn post_collide(&mut self, vehicle: &mut VehicleConstraint, world: &PhysicsWorld, dt: f32) {
        // Turn the wheels before the engine torque is applied (friction slows them down again).
        self.update_wheel_angular_velocities(vehicle);
        let combine = vehicle.combine_friction().clone();
        for (i, w) in vehicle.wheels_mut().iter_mut().enumerate() {
            w.set_rotation_angle((w.rotation_angle() + w.angular_velocity() * dt) % (2.0 * PI));
            w.brake_impulse = 0.0;
            if w.has_contact() {
                let s = w.settings_tv();
                let (mut long, mut lat) = (s.longitudinal_friction, s.lateral_friction);
                let ground = world
                    .body(w.contact_body_id())
                    .expect("contact body exists");
                combine(i, &mut long, &mut lat, ground, w.contact_sub_shape_id());
                w.combined_longitudinal_friction = long;
                w.combined_lateral_friction = lat;
            } else {
                w.combined_longitudinal_friction = 0.0;
                w.combined_lateral_friction = 0.0;
            }
        }

        // The engine turns with the fastest track while a gear is engaged.
        let wheels = vehicle.wheels();
        let mut can_engine_apply_torque = false;
        if self.transmission.current_gear() != 0 && self.transmission.clutch_friction() > 1.0e-3 {
            let forward = self.transmission.current_ratio() >= 0.0;
            let mut fastest = if forward { -f32::MAX } else { f32::MAX };
            for t in &self.tracks {
                let speed = t.angular_velocity * t.differential_ratio;
                fastest = if forward {
                    fastest.max(speed)
                } else {
                    fastest.min(speed)
                };
                can_engine_apply_torque |= t.wheels.iter().any(|&w| wheels[w].has_contact());
            }
            if fastest > -f32::MAX && fastest < f32::MAX {
                self.engine.set_current_rpm(
                    fastest * self.transmission.current_ratio() * ANGULAR_VELOCITY_TO_RPM,
                );
            }
        } else {
            // Not connected: the engine spins freely (in auto mode it does not speed up).
            self.engine.apply_damping(dt);
            let forward_input = if self.transmission.mode == TransmissionMode::Manual {
                self.forward_input.abs()
            } else {
                0.0
            };
            self.engine
                .apply_torque(self.engine.torque(forward_input), dt);
        }

        // Shifting up only while both tracks roll the same way.
        self.transmission.update(
            dt,
            self.engine.current_rpm(),
            self.forward_input,
            self.left_ratio * self.right_ratio > 0.0 && can_engine_apply_torque,
        );

        let transmission_ratio = self.transmission.current_ratio();
        let transmission_torque = self.transmission.clutch_friction()
            * transmission_ratio
            * self.engine.torque(self.forward_input.abs());
        if transmission_torque != 0.0 {
            for (i, t) in self.tracks.iter_mut().enumerate() {
                let ratio = if i == 0 {
                    self.left_ratio
                } else {
                    self.right_ratio
                };
                // The fastest the driven wheel can turn at this RPM (plus 0.1% slop).
                let track_max_angular_velocity = self.engine.current_rpm()
                    / (transmission_ratio * t.differential_ratio * ratio * ANGULAR_VELOCITY_TO_RPM)
                    * 1.001;
                let differential_torque = t.differential_ratio * ratio * transmission_torque;
                if t.angular_velocity * track_max_angular_velocity < 0.0
                    || t.angular_velocity.abs() < track_max_angular_velocity.abs()
                {
                    t.angular_velocity += differential_torque * dt / t.inertia;
                }
            }
        }

        self.sync_left_right_tracks();

        // Brakes: what is left after stopping the track is spread over the wheels on the ground.
        for t in &mut self.tracks {
            let mut brake_torque = self.brake_input * t.max_brake_torque;
            if brake_torque > 0.0 {
                let lock_torque = t.angular_velocity.abs() * t.inertia / dt;
                if brake_torque > lock_torque {
                    t.angular_velocity = 0.0;
                    brake_torque -= lock_torque;
                } else {
                    t.angular_velocity -= sign(t.angular_velocity) * brake_torque * dt / t.inertia;
                }
            }
            if brake_torque > 0.0 {
                let total_radius: f32 = t
                    .wheels
                    .iter()
                    .map(|&w| vehicle.wheel(w))
                    .filter(|w| w.has_contact())
                    .map(|w| w.settings().radius)
                    .sum();
                if total_radius > 0.0 {
                    // p = torque dt / summed radius on every wheel on the ground.
                    let impulse = brake_torque / total_radius * dt;
                    for &w in &t.wheels {
                        let w = vehicle.wheel_mut(w);
                        if w.has_contact() {
                            w.brake_impulse = impulse;
                        }
                    }
                }
            }
        }

        self.update_wheel_angular_velocities(vehicle);
    }

    fn solve_longitudinal_and_lateral_constraints(
        &mut self,
        vehicle: &mut VehicleConstraint,
        body: &mut ConstraintBody,
        others: &mut OtherBodies,
        _dt: f32,
    ) -> bool {
        let mut impulse = false;
        for i in 0..vehicle.wheels().len() {
            let w = vehicle.wheel_mut(i);
            if !w.has_contact() {
                continue;
            }
            let radius = w.settings().radius;
            let track_index = w.track_index.expect("wheel is in a track");
            let max_longitudinal = w.combined_longitudinal_friction * w.suspension_lambda();
            let relative_velocity =
                body.point_velocity(w.contact_position()) - w.contact_point_velocity();
            let relative_longitudinal = relative_velocity.dot(w.contact_longitudinal());
            if w.brake_impulse != 0.0 {
                // Brakes never accelerate the vehicle; locked tracks stay locked.
                let brake_impulse = w.brake_impulse.min(max_longitudinal);
                let (min, max) = if relative_longitudinal >= 0.0 {
                    (-brake_impulse, 0.0)
                } else {
                    (0.0, brake_impulse)
                };
                impulse |= w.solve_longitudinal_constraint_part(body, others, min, max);
            } else {
                // The impulse that makes the track roll with the ground within one step.
                let track = &self.tracks[track_index];
                let desired_angular_velocity = relative_longitudinal / radius;
                let linear_impulse =
                    (track.angular_velocity - desired_angular_velocity) * track.inertia / radius;
                let prev_lambda = w.longitudinal_lambda();
                let target = (prev_lambda + linear_impulse)
                    .max(-max_longitudinal)
                    .min(max_longitudinal);
                impulse |= w.solve_longitudinal_constraint_part(body, others, target, target);
                let delta = w.longitudinal_lambda() - prev_lambda;
                let track = &mut self.tracks[track_index];
                track.angular_velocity -= delta * radius / track.inertia;
                self.sync_left_right_tracks();
            }
        }
        for i in 0..vehicle.wheels().len() {
            if !vehicle.wheel(i).has_contact() {
                continue;
            }
            let speed = self.wheel_angular_velocity(vehicle.wheels(), vehicle.wheel(i));
            let w = vehicle.wheel_mut(i);
            w.set_angular_velocity(speed);
            let max = w.combined_lateral_friction * w.suspension_lambda();
            impulse |= w.solve_lateral_constraint_part(body, others, -max, max);
        }
        impulse
    }

    fn save_state(&self, out: &mut dyn StreamOut) {
        out.write(&self.forward_input);
        out.write(&self.left_ratio);
        out.write(&self.right_ratio);
        out.write(&self.brake_input);
        self.engine.save_state(out);
        self.transmission.save_state(out);
        for t in &self.tracks {
            out.write(&t.angular_velocity);
        }
    }

    fn restore_state(&mut self, inp: &mut dyn StreamIn) {
        inp.read(&mut self.forward_input);
        inp.read(&mut self.left_ratio);
        inp.read(&mut self.right_ratio);
        inp.read(&mut self.brake_input);
        self.engine.restore_state(inp);
        self.transmission.restore_state(inp);
        for t in &mut self.tracks {
            inp.read(&mut t.angular_velocity);
        }
    }
}

impl TrackedVehicleController {
    /// Places the RPM meter debug drawing shows at `position` (body space), `size` across.
    pub fn set_rpm_meter(&mut self, position: crate::math::Vec3A, size: f32) {
        self.rpm_meter = (position, size);
    }

    /// Position (body space) and size of the drawn RPM meter.
    pub fn rpm_meter(&self) -> (crate::math::Vec3A, f32) {
        self.rpm_meter
    }
}
