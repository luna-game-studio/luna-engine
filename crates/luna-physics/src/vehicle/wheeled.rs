//! A vehicle with wheels driven by an engine through a transmission and differentials.

use std::fmt;
use std::sync::Arc;

use crate::body::Body;
use crate::constraints::{ConstraintBody, OtherBodies};
use crate::math::{PI, acos};
use crate::stream::{StreamIn, StreamOut};
use crate::vehicle::constraint::CombineFriction;
use crate::vehicle::powertrain::ANGULAR_VELOCITY_TO_RPM;
use crate::vehicle::{
    TransmissionMode, VehicleConstraint, VehicleController, VehicleControllerSettings,
    VehicleDifferentialSettings, VehicleEngine, VehicleEngineSettings, VehicleTransmission,
    VehicleTransmissionSettings, Wheel, WheelSettingsKind,
};
use crate::world::PhysicsWorld;

/// `-1` for negative `x`, else `1`.
pub(crate) fn sign(x: f32) -> f32 {
    if x < 0.0 { -1.0 } else { 1.0 }
}

#[derive(Clone, Debug, PartialEq)]
pub struct WheeledVehicleControllerSettings {
    pub engine: VehicleEngineSettings,
    pub transmission: VehicleTransmissionSettings,
    pub differentials: Vec<VehicleDifferentialSettings>,
    /// Max / min average wheel speed of the differentials (at the clutch) past which all
    /// torque goes to the slowest differential (limited slip between differentials);
    /// `f32::MAX` for open. Must be > 1.
    pub differential_limited_slip_ratio: f32,
}

impl Default for WheeledVehicleControllerSettings {
    fn default() -> Self {
        Self {
            engine: VehicleEngineSettings::default(),
            transmission: VehicleTransmissionSettings::default(),
            differentials: Vec::new(),
            differential_limited_slip_ratio: 1.4,
        }
    }
}

pub(crate) fn wheel_kinds_match(wheels: &[WheelSettingsKind], wheeled: bool) -> bool {
    wheels.iter().all(|w| match w {
        WheelSettingsKind::Wheeled(_) => wheeled,
        WheelSettingsKind::Tracked(_) => !wheeled,
        WheelSettingsKind::Base(_) => false,
    })
}

pub(crate) fn assert_wheel_kinds(wheels: &[WheelSettingsKind], wheeled: bool) {
    assert!(
        wheel_kinds_match(wheels, wheeled),
        "the wheel settings do not match the controller"
    );
}

impl VehicleControllerSettings for WheeledVehicleControllerSettings {
    fn construct_controller(&self, wheels: &[WheelSettingsKind]) -> Box<dyn VehicleController> {
        assert_wheel_kinds(wheels, true);
        Box::new(WheeledVehicleController::new(self))
    }

    fn save_binary_state(&self, out: &mut dyn crate::stream::StreamOut) {
        out.write(self);
    }

    fn can_drive(&self, wheels: &[WheelSettingsKind]) -> bool {
        wheel_kinds_match(wheels, true)
            && self.differentials.iter().all(|d| {
                [d.left_wheel, d.right_wheel]
                    .iter()
                    .flatten()
                    .all(|&w| w < wheels.len())
            })
    }
}

/// The largest impulses (longitudinal, lateral) a tire can apply to the ground, from the
/// wheel index, the suspension impulse, the combined longitudinal and lateral friction, the
/// longitudinal and lateral slip and the time step.
pub type TireMaxImpulseCallback =
    Arc<dyn Fn(usize, f32, f32, f32, f32, f32, f32) -> (f32, f32) + Send + Sync>;

/// Friction times the suspension impulse.
pub fn default_tire_max_impulse() -> TireMaxImpulseCallback {
    Arc::new(|_, suspension, longitudinal, lateral, _, _, _| {
        (longitudinal * suspension, lateral * suspension)
    })
}

/// Drives a vehicle with wheels ([`WheelSettingsWv`](crate::vehicle::WheelSettingsWv)).
pub struct WheeledVehicleController {
    pub(crate) forward_input: f32,
    pub(crate) right_input: f32,
    pub(crate) brake_input: f32,
    pub(crate) hand_brake_input: f32,
    engine: VehicleEngine,
    transmission: VehicleTransmission,
    differentials: Vec<VehicleDifferentialSettings>,
    differential_limited_slip_ratio: f32,
    previous_delta_time: f32,
    tire_max_impulse: TireMaxImpulseCallback,
    /// Where (body space) and how big the RPM meter is drawn.
    rpm_meter: (crate::math::Vec3A, f32),
}

impl fmt::Debug for WheeledVehicleController {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WheeledVehicleController")
            .field("forward_input", &self.forward_input)
            .field("right_input", &self.right_input)
            .field("brake_input", &self.brake_input)
            .field("hand_brake_input", &self.hand_brake_input)
            .field("engine", &self.engine)
            .field("transmission", &self.transmission)
            .finish_non_exhaustive()
    }
}

impl WheeledVehicleController {
    pub fn new(settings: &WheeledVehicleControllerSettings) -> Self {
        debug_assert!(
            settings.transmission.mode != TransmissionMode::Auto
                || settings.transmission.shift_up_rpm < settings.engine.max_rpm
        );
        debug_assert!(settings.transmission.clutch_strength > 0.0);
        for d in &settings.differentials {
            debug_assert!(d.differential_ratio > 0.0);
            debug_assert!((0.0..=1.0).contains(&d.left_right_split));
            debug_assert!(d.engine_torque_ratio >= 0.0);
            debug_assert!(d.limited_slip_ratio > 1.0);
        }
        debug_assert!(settings.differential_limited_slip_ratio > 1.0);
        Self {
            forward_input: 0.0,
            right_input: 0.0,
            brake_input: 0.0,
            hand_brake_input: 0.0,
            engine: VehicleEngine::new(settings.engine.clone()),
            transmission: VehicleTransmission::new(settings.transmission.clone()),
            differentials: settings.differentials.clone(),
            differential_limited_slip_ratio: settings.differential_limited_slip_ratio,
            previous_delta_time: 0.0,
            tire_max_impulse: default_tire_max_impulse(),
            rpm_meter: (crate::math::Vec3A::Y, 0.5),
        }
    }

    /// `forward` in [-1, 1] (auto transmission; [0, 1] gas with a manual one), `right` in
    /// [-1, 1] steering (1 = right), `brake` and `hand_brake` in [0, 1].
    pub fn set_driver_input(&mut self, forward: f32, right: f32, brake: f32, hand_brake: f32) {
        self.forward_input = forward;
        self.right_input = right;
        self.brake_input = brake;
        self.hand_brake_input = hand_brake;
    }

    pub fn set_forward_input(&mut self, forward: f32) {
        self.forward_input = forward;
    }

    pub fn forward_input(&self) -> f32 {
        self.forward_input
    }

    pub fn set_right_input(&mut self, right: f32) {
        self.right_input = right;
    }

    pub fn right_input(&self) -> f32 {
        self.right_input
    }

    pub fn set_brake_input(&mut self, brake: f32) {
        self.brake_input = brake;
    }

    pub fn brake_input(&self) -> f32 {
        self.brake_input
    }

    pub fn set_hand_brake_input(&mut self, hand_brake: f32) {
        self.hand_brake_input = hand_brake;
    }

    pub fn hand_brake_input(&self) -> f32 {
        self.hand_brake_input
    }

    pub fn engine(&self) -> &VehicleEngine {
        &self.engine
    }

    /// Changes take effect in the next step.
    pub fn engine_mut(&mut self) -> &mut VehicleEngine {
        &mut self.engine
    }

    pub fn transmission(&self) -> &VehicleTransmission {
        &self.transmission
    }

    pub fn transmission_mut(&mut self) -> &mut VehicleTransmission {
        &mut self.transmission
    }

    pub fn differentials(&self) -> &[VehicleDifferentialSettings] {
        &self.differentials
    }

    pub fn differentials_mut(&mut self) -> &mut Vec<VehicleDifferentialSettings> {
        &mut self.differentials
    }

    pub fn differential_limited_slip_ratio(&self) -> f32 {
        self.differential_limited_slip_ratio
    }

    pub fn set_differential_limited_slip_ratio(&mut self, ratio: f32) {
        self.differential_limited_slip_ratio = ratio;
    }

    pub fn tire_max_impulse_callback(&self) -> &TireMaxImpulseCallback {
        &self.tire_max_impulse
    }

    /// Replaces the tire model (the default is friction times the suspension impulse).
    pub fn set_tire_max_impulse_callback(&mut self, callback: TireMaxImpulseCallback) {
        self.tire_max_impulse = callback;
    }

    /// Average speed of the driven wheels at the clutch (RPM).
    pub fn wheel_speed_at_clutch(&self, vehicle: &VehicleConstraint) -> f32 {
        let (mut speed, mut count) = (0.0, 0);
        for d in &self.differentials {
            for w in [d.left_wheel, d.right_wheel].into_iter().flatten() {
                speed += vehicle.wheel(w).angular_velocity() * d.differential_ratio;
                count += 1;
            }
        }
        speed / count as f32 * ANGULAR_VELOCITY_TO_RPM * self.transmission.current_ratio()
    }

    pub(crate) fn to_settings(&self) -> WheeledVehicleControllerSettings {
        WheeledVehicleControllerSettings {
            engine: self.engine.settings().clone(),
            transmission: self.transmission.settings().clone(),
            differentials: self.differentials.clone(),
            differential_limited_slip_ratio: self.differential_limited_slip_ratio,
        }
    }

    pub(crate) fn steer(&self, vehicle: &mut VehicleConstraint) {
        for w in vehicle.wheels_mut() {
            let angle = -self.right_input * w.settings_wv().max_steer_angle;
            w.set_steer_angle(angle);
        }
    }

    pub(crate) fn drive(&mut self, vehicle: &mut VehicleConstraint, world: &PhysicsWorld, dt: f32) {
        let old_engine_rpm = self.engine.current_rpm();

        // Turn the wheels before the engine torque is applied (friction slows them down again).
        let body = world
            .body(vehicle.vehicle_body())
            .expect("vehicle body exists");
        let combine = vehicle.combine_friction().clone();
        for (i, w) in vehicle.wheels_mut().iter_mut().enumerate() {
            update_wheel(w, i, dt, body, world, &combine);
        }

        // In auto mode the engine does not speed up while shifting.
        let mut forward_input = self.forward_input.abs();
        if self.transmission.mode == TransmissionMode::Auto {
            forward_input *= self.transmission.clutch_friction();
        }
        self.engine.apply_damping(dt);
        let engine_torque = self.engine.torque(forward_input);

        // Differentials with wheels: (index, average speed, share of the clutch torque).
        let wheels = vehicle.wheels();
        let mut driven: Vec<(usize, f32, f32)> = Vec::with_capacity(self.differentials.len());
        let (mut omega_min, mut omega_max) = (f32::MAX, 0.0f32);
        for (i, d) in self.differentials.iter().enumerate() {
            let (mut avg, mut n) = (0.0, 0);
            for w in [d.left_wheel, d.right_wheel].into_iter().flatten() {
                avg += wheels[w].angular_velocity();
                n += 1;
            }
            if n > 0 {
                // Ignores that the differentials may turn in different directions.
                let avg = (avg * d.differential_ratio / n as f32).abs();
                driven.push((i, avg, d.engine_torque_ratio));
                omega_min = omega_min.min(avg);
                omega_max = omega_max.max(avg);
            }
        }
        if self.differential_limited_slip_ratio < f32::MAX && omega_max > omega_min {
            // The fastest differential gets factor 0, the slowest 1, normalized.
            let factors: Vec<f32> = driven
                .iter()
                .map(|&(_, avg, _)| (omega_max - avg) / (omega_max - omega_min))
                .collect();
            let sum: f32 = factors.iter().sum();
            let (min, max) = (omega_min.max(1.0e-3), omega_max.max(1.0e-3));
            // 0 at equal speeds, 1 at the limited slip ratio.
            let alpha = ((max / min - 1.0) / (self.differential_limited_slip_ratio - 1.0)).min(1.0);
            for (d, f) in driven.iter_mut().zip(factors) {
                d.2 = (1.0 - alpha) * d.2 + alpha * f / sum;
            }
        }
        debug_assert!(
            driven.is_empty() || (driven.iter().map(|d| d.2).sum::<f32>() - 1.0).abs() < 1.0e-5,
            "engine torque ratios add up to 1"
        );

        // Driven wheels: (index, clutch to wheel ratio, share of the clutch torque).
        let transmission_ratio = self.transmission.current_ratio();
        let mut driven_wheels: Vec<(usize, f32, f32)> = Vec::with_capacity(wheels.len());
        for &(i, _, torque_ratio) in &driven {
            let d = &self.differentials[i];
            let clutch_to_wheel = transmission_ratio * d.differential_ratio;
            match (d.left_wheel, d.right_wheel) {
                (Some(l), Some(r)) => {
                    let (ratio_l, ratio_r) = d.calculate_torque_ratio(
                        wheels[l].angular_velocity(),
                        wheels[r].angular_velocity(),
                    );
                    driven_wheels.push((l, clutch_to_wheel, torque_ratio * ratio_l));
                    driven_wheels.push((r, clutch_to_wheel, torque_ratio * ratio_r));
                }
                (Some(w), None) | (None, Some(w)) => {
                    driven_wheels.push((w, clutch_to_wheel, torque_ratio))
                }
                (None, None) => {}
            }
        }

        let solved = !driven_wheels.is_empty()
            && self.solve_engine_and_wheels(
                vehicle,
                &driven_wheels,
                engine_torque,
                transmission_ratio,
                dt,
            );
        if !solved {
            // Not connected to the wheels: all torque spins up the engine.
            self.engine.apply_torque(engine_torque, dt);
        }

        // No shifting up while slipping, or while the RPM drops (landing after a jump).
        let wheels = vehicle.wheels();
        let slipping = driven_wheels.iter().any(|&(w, _, torque_ratio)| {
            torque_ratio > 0.0 && (!wheels[w].has_contact() || wheels[w].longitudinal_slip > 0.1)
        });
        let can_shift_up = !slipping && self.engine.current_rpm() >= old_engine_rpm;
        self.transmission.update(
            dt,
            self.engine.current_rpm(),
            self.forward_input,
            can_shift_up,
        );

        // Brakes.
        for w in vehicle.wheels_mut() {
            let s = w.settings_wv();
            let (inertia, radius) = (s.inertia, s.base.radius);
            let brake_torque = self.brake_input * s.max_brake_torque
                + self.hand_brake_input * s.max_hand_brake_torque;
            w.brake_impulse = 0.0;
            if brake_torque > 0.0 {
                // Torque that stops the wheel within this step.
                let lock_torque = w.angular_velocity().abs() * inertia / dt;
                if brake_torque > lock_torque {
                    w.set_angular_velocity(0.0);
                    w.brake_impulse = (brake_torque - lock_torque) * dt / radius;
                } else {
                    w.apply_torque(-sign(w.angular_velocity()) * brake_torque, dt);
                }
            }
        }

        self.previous_delta_time = dt;
    }

    /// The clutch couples engine and driven wheels stiffly, so their speeds are integrated with
    /// implicit Euler: one linear system of the wheel speeds and the engine speed. The torque
    /// of the ground on a wheel is estimated from the impulse of the last step.
    fn solve_engine_and_wheels(
        &mut self,
        vehicle: &mut VehicleConstraint,
        driven: &[(usize, f32, f32)],
        engine_torque: f32,
        transmission_ratio: f32,
        dt: f32,
    ) -> bool {
        let n = driven.len() + 1;
        let engine = n - 1;
        let mut a = vec![0.0f32; n * n];
        let mut b = vec![0.0f32; n];
        let num_driven = driven.len() as f32;
        let clutch_strength = if transmission_ratio != 0.0 {
            self.transmission.clutch_friction() * self.transmission.clutch_strength
        } else {
            0.0
        };
        let dt_div_ie = dt / self.engine.inertia;
        let impulse_scale = if self.previous_delta_time > 0.0 {
            dt / self.previous_delta_time
        } else {
            0.0
        };
        let mut estimated = vec![0.0f32; driven.len()];
        for (i, &(wi, clutch_to_wheel, torque_ratio)) in driven.iter().enumerate() {
            let w = vehicle.wheel(wi);
            let s = w.settings_wv();
            let s_r = clutch_strength * clutch_to_wheel;
            let dt_s_r_f_div_iw = dt * s_r * torque_ratio / s.inertia;
            for (j, &(_, clutch_to_wheel_j, _)) in driven.iter().enumerate() {
                a[i * n + j] = dt_s_r_f_div_iw * clutch_to_wheel_j / num_driven;
            }
            a[i * n + i] += 1.0;
            a[i * n + engine] = -dt_s_r_f_div_iw;

            // Angular impulse on the wheel from outside the engine: brakes plus ground.
            let mut dt_tw = 0.0;
            let brake_torque = self.brake_input * s.max_brake_torque
                + self.hand_brake_input * s.max_hand_brake_torque;
            if brake_torque > 0.0 {
                // A locked wheel brakes against the direction of the gear.
                let direction = if w.angular_velocity() != 0.0 {
                    sign(w.angular_velocity())
                } else {
                    sign(transmission_ratio)
                };
                dt_tw = direction * dt * brake_torque;
            }
            if w.has_contact() {
                dt_tw += impulse_scale * w.longitudinal_lambda() * s.base.radius;
            }
            estimated[i] = dt_tw;
            b[i] = w.angular_velocity() - dt_tw / s.inertia;
            a[engine * n + i] = -dt_div_ie * s_r / num_driven;
        }
        a[engine * n + engine] = 1.0 + dt_div_ie * clutch_strength;
        b[engine] = self.engine.angular_velocity() + dt_div_ie * engine_torque;

        if !gaussian_elimination(&mut a, &mut b, n) {
            debug_assert!(false, "the engine and wheel speeds could not be solved");
            return false;
        }
        for (i, &(wi, _, _)) in driven.iter().enumerate() {
            let w = vehicle.wheel_mut(wi);
            // The estimated outside torque is applied by the brakes and the ground contact later.
            let inertia = w.settings_wv().inertia;
            w.set_angular_velocity(b[i] + estimated[i] / inertia);
        }
        self.engine
            .set_current_rpm(b[engine] * ANGULAR_VELOCITY_TO_RPM);
        true
    }

    /// Tire impulses: braking or rolling along the ground, then sideways friction.
    pub(crate) fn solve_tires(
        &self,
        vehicle: &mut VehicleConstraint,
        body: &mut ConstraintBody,
        others: &mut OtherBodies,
        dt: f32,
    ) -> bool {
        let mut impulse = false;
        let mut max_lateral = vec![0.0f32; vehicle.wheels().len()];
        for (i, w) in vehicle.wheels_mut().iter_mut().enumerate() {
            if !w.has_contact() {
                continue;
            }
            let s = w.settings_wv();
            let (inertia, radius) = (s.inertia, s.base.radius);
            let (max_longitudinal, lateral) = (self.tire_max_impulse)(
                i,
                w.suspension_lambda(),
                w.combined_longitudinal_friction,
                w.combined_lateral_friction,
                w.longitudinal_slip,
                w.lateral_slip,
                dt,
            );
            max_lateral[i] = lateral;
            let relative_velocity =
                body.point_velocity(w.contact_position()) - w.contact_point_velocity();
            let relative_longitudinal = relative_velocity.dot(w.contact_longitudinal());
            if w.brake_impulse != 0.0 {
                // Brakes never accelerate the vehicle; locked wheels stay locked.
                let brake_impulse = w.brake_impulse.min(max_longitudinal);
                let (min, max) = if relative_longitudinal >= 0.0 {
                    (-brake_impulse, 0.0)
                } else {
                    (0.0, brake_impulse)
                };
                impulse |= w.solve_longitudinal_constraint_part(body, others, min, max);
            } else {
                // The impulse that makes the wheel roll with the ground within one step.
                let desired_angular_velocity = relative_longitudinal / radius;
                let linear_impulse =
                    (w.angular_velocity() - desired_angular_velocity) * inertia / radius;
                let prev_lambda = w.longitudinal_lambda();
                let target = (prev_lambda + linear_impulse)
                    .max(-max_longitudinal)
                    .min(max_longitudinal);
                impulse |= w.solve_longitudinal_constraint_part(body, others, target, target);
                // The ground's impulse turns the wheel.
                let delta = w.longitudinal_lambda() - prev_lambda;
                w.set_angular_velocity(w.angular_velocity() - delta * radius / inertia);
            }
        }
        for (i, w) in vehicle.wheels_mut().iter_mut().enumerate() {
            if w.has_contact() {
                let max = max_lateral[i];
                impulse |= w.solve_lateral_constraint_part(body, others, -max, max);
            }
        }
        impulse
    }

    pub(crate) fn save(&self, out: &mut dyn StreamOut) {
        out.write(&self.forward_input);
        out.write(&self.right_input);
        out.write(&self.brake_input);
        out.write(&self.hand_brake_input);
        out.write(&self.previous_delta_time);
        self.engine.save_state(out);
        self.transmission.save_state(out);
    }

    pub(crate) fn restore(&mut self, inp: &mut dyn StreamIn) {
        inp.read(&mut self.forward_input);
        inp.read(&mut self.right_input);
        inp.read(&mut self.brake_input);
        inp.read(&mut self.hand_brake_input);
        inp.read(&mut self.previous_delta_time);
        self.engine.restore_state(inp);
        self.transmission.restore_state(inp);
    }
}

/// Damps and turns a wheel and works out its slip and friction against the ground.
fn update_wheel(
    w: &mut Wheel,
    index: usize,
    dt: f32,
    body: &Body,
    world: &PhysicsWorld,
    combine: &CombineFriction,
) {
    let s = w.settings_wv();
    let angular_velocity = w.angular_velocity() * (1.0 - s.angular_damping * dt).max(0.0);
    w.set_angular_velocity(angular_velocity);
    w.set_rotation_angle((w.rotation_angle() + angular_velocity * dt) % (2.0 * PI));

    if !w.has_contact() {
        w.longitudinal_slip = 0.0;
        w.lateral_slip = 0.0;
        w.combined_longitudinal_friction = 0.0;
        w.combined_lateral_friction = 0.0;
        return;
    }
    let s = w.settings_wv();
    let normal = w.contact_normal();
    // Velocity of the wheel relative to the ground, in the ground plane.
    let mut relative_velocity =
        body.point_velocity(w.contact_position()) - w.contact_point_velocity();
    relative_velocity -= normal.dot(relative_velocity) * normal;
    let relative_longitudinal = relative_velocity.dot(w.contact_longitudinal());
    // Slip ratio: rolling speed against ground speed (never dividing by zero).
    let denom = sign(relative_longitudinal) * relative_longitudinal.abs().max(1.0e-3);
    let longitudinal_slip =
        ((angular_velocity * s.base.radius - relative_longitudinal) / denom).abs();
    let longitudinal_friction = s.longitudinal_friction.value(longitudinal_slip);
    // Slip angle.
    let len = relative_velocity.length();
    let lateral_slip = if len < 1.0e-3 {
        0.0
    } else {
        acos(relative_longitudinal.abs() / len)
    };
    let lateral_friction = s.lateral_friction.value(lateral_slip.to_degrees());

    let (mut long, mut lat) = (longitudinal_friction, lateral_friction);
    let ground = world
        .body(w.contact_body_id())
        .expect("contact body exists");
    combine(index, &mut long, &mut lat, ground, w.contact_sub_shape_id());
    w.longitudinal_slip = longitudinal_slip;
    w.lateral_slip = lateral_slip;
    w.combined_longitudinal_friction = long;
    w.combined_lateral_friction = lat;
}

/// Solves `a x = b` for an `n` x `n` row major `a` with full pivoting; `b` becomes `x` and `a`
/// is destroyed. False when `a` is singular.
pub(crate) fn gaussian_elimination(a: &mut [f32], b: &mut [f32], n: usize) -> bool {
    const TOLERANCE: f32 = 1.0e-16;
    let mut ipiv = vec![0u32; n];
    for _ in 0..n {
        let (mut pivot_row, mut pivot_col) = (0, 0);
        let mut largest = 0.0;
        for j in 0..n {
            if ipiv[j] != 1 {
                for k in 0..n {
                    match ipiv[k] {
                        0 => {
                            let element = a[j * n + k].abs();
                            if element >= largest {
                                largest = element;
                                pivot_row = j;
                                pivot_col = k;
                            }
                        }
                        1 => {}
                        _ => return false,
                    }
                }
            }
        }
        ipiv[pivot_col] += 1;
        // Move the pivot onto the diagonal.
        if pivot_row != pivot_col {
            for j in 0..n {
                a.swap(pivot_row * n + j, pivot_col * n + j);
            }
            b.swap(pivot_row, pivot_col);
        }
        let diagonal = a[pivot_col * n + pivot_col];
        if diagonal.abs() < TOLERANCE {
            return false;
        }
        for j in 0..n {
            a[pivot_col * n + j] /= diagonal;
        }
        b[pivot_col] /= diagonal;
        a[pivot_col * n + pivot_col] = 1.0;
        // Clear the pivot column in the other rows.
        for j in 0..n {
            if j != pivot_col {
                let element = a[j * n + pivot_col];
                for k in 0..n {
                    a[j * n + k] -= a[pivot_col * n + k] * element;
                }
                b[j] -= b[pivot_col] * element;
                a[j * n + pivot_col] = 0.0;
            }
        }
    }
    true
}

impl VehicleController for WheeledVehicleController {
    fn settings(&self) -> Arc<dyn VehicleControllerSettings> {
        Arc::new(self.to_settings())
    }

    fn allow_sleep(&self) -> bool {
        self.forward_input == 0.0 && self.transmission.allow_sleep() && self.engine.allow_sleep()
    }

    fn pre_collide(&mut self, vehicle: &mut VehicleConstraint, _world: &PhysicsWorld, _dt: f32) {
        self.steer(vehicle);
    }

    fn post_collide(&mut self, vehicle: &mut VehicleConstraint, world: &PhysicsWorld, dt: f32) {
        self.drive(vehicle, world, dt);
    }

    fn solve_longitudinal_and_lateral_constraints(
        &mut self,
        vehicle: &mut VehicleConstraint,
        body: &mut ConstraintBody,
        others: &mut OtherBodies,
        dt: f32,
    ) -> bool {
        self.solve_tires(vehicle, body, others, dt)
    }

    fn save_state(&self, out: &mut dyn StreamOut) {
        self.save(out);
    }

    fn restore_state(&mut self, inp: &mut dyn StreamIn) {
        self.restore(inp);
    }
}

impl WheeledVehicleController {
    /// Places the RPM meter debug drawing shows at `position` (body space), `size` across.
    pub fn set_rpm_meter(&mut self, position: crate::math::Vec3A, size: f32) {
        self.rpm_meter = (position, size);
    }

    /// Position (body space) and size of the drawn RPM meter.
    pub fn rpm_meter(&self) -> (crate::math::Vec3A, f32) {
        self.rpm_meter
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gaussian_elimination_solves_a_system_that_needs_pivoting() {
        // 2y = 4, x + y = 3  =>  x = 1, y = 2.
        let mut a = [0.0, 2.0, 1.0, 1.0];
        let mut b = [4.0, 3.0];
        assert!(gaussian_elimination(&mut a, &mut b, 2));
        assert_eq!(b, [1.0, 2.0]);
        let mut singular = [1.0, 2.0, 2.0, 4.0];
        assert!(!gaussian_elimination(&mut singular, &mut [1.0, 2.0], 2));
    }
}
