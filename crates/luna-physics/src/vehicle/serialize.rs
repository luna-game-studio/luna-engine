//! Binary save and restore of vehicle settings.

use std::sync::Arc;

use crate::body::serialize::MAX_STEPS_OVERRIDE;
use crate::serialize::{
    RestoreError, at_least, check, enum_from, restore_vehicle_controller, save_vehicle_controller,
};
use crate::stream::{StreamIn, StreamOut, StreamValue};
use crate::vehicle::{
    CurvePoint, LinearCurve, MotorcycleControllerSettings, TrackedVehicleControllerSettings,
    TransmissionMode, VehicleAntiRollBar, VehicleConstraintSettings, VehicleControllerSettings,
    VehicleDifferentialSettings, VehicleEngineSettings, VehicleTrackSettings,
    VehicleTransmissionSettings, WheelSettings, WheelSettingsKind, WheelSettingsTv,
    WheelSettingsWv, WheeledVehicleControllerSettings,
};

/// Implements `StreamValue` as the listed fields in order.
macro_rules! stream_fields {
    ($t:ty { $($field:ident),* $(,)? }) => {
        impl StreamValue for $t {
            fn write_to(&self, out: &mut dyn StreamOut) {
                $(out.write(&self.$field);)*
            }
            fn read_from(&mut self, inp: &mut dyn StreamIn) {
                $(inp.read(&mut self.$field);)*
            }
        }
    };
}

stream_fields!(CurvePoint { x, y });
stream_fields!(crate::vehicle::LinearCurve { points });
stream_fields!(WheelSettings {
    position,
    suspension_force_point,
    suspension_direction,
    steering_axis,
    wheel_up,
    wheel_forward,
    suspension_min_length,
    suspension_max_length,
    suspension_preload_length,
    suspension_spring,
    radius,
    width,
    enable_suspension_force_point,
});
stream_fields!(WheelSettingsWv {
    base,
    inertia,
    angular_damping,
    max_steer_angle,
    longitudinal_friction,
    lateral_friction,
    max_brake_torque,
    max_hand_brake_torque,
});
stream_fields!(WheelSettingsTv {
    base,
    longitudinal_friction,
    lateral_friction,
});
stream_fields!(VehicleEngineSettings {
    max_torque,
    min_rpm,
    max_rpm,
    normalized_torque,
    inertia,
    angular_damping,
});
stream_fields!(VehicleTransmissionSettings {
    mode,
    gear_ratios,
    reverse_gear_ratios,
    switch_time,
    clutch_release_time,
    switch_latency,
    shift_up_rpm,
    shift_down_rpm,
    clutch_strength,
});
stream_fields!(WheeledVehicleControllerSettings {
    engine,
    transmission,
    differentials,
    differential_limited_slip_ratio,
});
stream_fields!(MotorcycleControllerSettings {
    wheeled,
    max_lean_angle,
    lean_spring_constant,
    lean_spring_damping,
    lean_spring_integration_coefficient,
    lean_spring_integration_coefficient_decay,
    lean_smoothing_factor,
});
stream_fields!(TrackedVehicleControllerSettings {
    engine,
    transmission,
    tracks,
});

impl StreamValue for TransmissionMode {
    fn write_to(&self, out: &mut dyn StreamOut) {
        out.write(&(*self as u8));
    }
    fn read_from(&mut self, inp: &mut dyn StreamIn) {
        // An out of range value keeps the current mode.
        *self = match inp.read_value::<u8>() {
            0 => TransmissionMode::Auto,
            1 => TransmissionMode::Manual,
            _ => *self,
        };
    }
}

/// A wheel index as `u32`.
fn write_index(v: usize, out: &mut dyn StreamOut) {
    out.write(&(v as u32));
}

fn read_index(inp: &mut dyn StreamIn) -> usize {
    inp.read_value::<u32>() as usize
}

/// A missing wheel is written as -1.
fn write_wheel(v: Option<usize>, out: &mut dyn StreamOut) {
    out.write(&v.map_or(-1, |v| v as i32));
}

fn read_wheel(inp: &mut dyn StreamIn) -> Option<usize> {
    usize::try_from(inp.read_value::<i32>()).ok()
}

impl StreamValue for VehicleDifferentialSettings {
    fn write_to(&self, out: &mut dyn StreamOut) {
        write_wheel(self.left_wheel, out);
        write_wheel(self.right_wheel, out);
        out.write(&self.differential_ratio);
        out.write(&self.left_right_split);
        out.write(&self.limited_slip_ratio);
        out.write(&self.engine_torque_ratio);
    }
    fn read_from(&mut self, inp: &mut dyn StreamIn) {
        self.left_wheel = read_wheel(inp);
        self.right_wheel = read_wheel(inp);
        inp.read(&mut self.differential_ratio);
        inp.read(&mut self.left_right_split);
        inp.read(&mut self.limited_slip_ratio);
        inp.read(&mut self.engine_torque_ratio);
    }
}

impl StreamValue for VehicleTrackSettings {
    fn write_to(&self, out: &mut dyn StreamOut) {
        write_index(self.driven_wheel, out);
        let wheels: Vec<u32> = self.wheels.iter().map(|&w| w as u32).collect();
        out.write(&wheels);
        out.write(&self.inertia);
        out.write(&self.angular_damping);
        out.write(&self.max_brake_torque);
        out.write(&self.differential_ratio);
    }
    fn read_from(&mut self, inp: &mut dyn StreamIn) {
        self.driven_wheel = read_index(inp);
        let wheels: Vec<u32> = inp.read_value();
        self.wheels = wheels.into_iter().map(|w| w as usize).collect();
        inp.read(&mut self.inertia);
        inp.read(&mut self.angular_damping);
        inp.read(&mut self.max_brake_torque);
        inp.read(&mut self.differential_ratio);
    }
}

impl StreamValue for VehicleAntiRollBar {
    fn write_to(&self, out: &mut dyn StreamOut) {
        write_index(self.left_wheel, out);
        write_index(self.right_wheel, out);
        out.write(&self.stiffness);
    }
    fn read_from(&mut self, inp: &mut dyn StreamIn) {
        self.left_wheel = read_index(inp);
        self.right_wheel = read_index(inp);
        inp.read(&mut self.stiffness);
    }
}

/// Reads controller settings of type `T` written by its `save_binary_state`.
pub(crate) fn restore_controller<T: VehicleControllerSettings + StreamValue + Default>(
    inp: &mut dyn StreamIn,
) -> Result<Arc<dyn VehicleControllerSettings>, RestoreError> {
    Ok(Arc::new(inp.read_value::<T>()))
}

impl VehicleConstraintSettings {
    /// Writes the shared constraint settings, up, forward, the pitch/roll limit, the anti-roll
    /// bars, every wheel with its kind, and the controller settings with their type name.
    pub fn save_binary_state(&self, out: &mut dyn StreamOut) {
        out.write(&self.common);
        out.write(&self.up);
        out.write(&self.forward);
        out.write(&self.max_pitch_roll_angle);
        out.write(&self.anti_roll_bars);
        out.write(&(self.wheels.len() as u32));
        for w in &self.wheels {
            match w {
                WheelSettingsKind::Base(s) => {
                    out.write(&0u8);
                    out.write(s);
                }
                WheelSettingsKind::Wheeled(s) => {
                    out.write(&1u8);
                    out.write(s);
                }
                WheelSettingsKind::Tracked(s) => {
                    out.write(&2u8);
                    out.write(s);
                }
            }
        }
        save_vehicle_controller(&*self.controller, out);
    }

    /// Reads settings written by [`save_binary_state`](Self::save_binary_state). The
    /// controller type must be built in or registered with
    /// [`register_vehicle_controller_type`](crate::serialize::register_vehicle_controller_type).
    pub fn restore_binary_state(inp: &mut dyn StreamIn) -> Result<Self, RestoreError> {
        let mut s = Self::default();
        inp.read(&mut s.common);
        inp.read(&mut s.up);
        inp.read(&mut s.forward);
        inp.read(&mut s.max_pitch_roll_angle);
        inp.read(&mut s.anti_roll_bars);
        let num_wheels: u32 = inp.read_value();
        for _ in 0..num_wheels {
            let kind: u8 = inp.read_value();
            if inp.is_failed() {
                break;
            }
            let wheel = match enum_from(kind, &[0, 1, 2], "wheel kind")? {
                0 => WheelSettingsKind::Base(inp.read_value()),
                1 => WheelSettingsKind::Wheeled(inp.read_value()),
                _ => WheelSettingsKind::Tracked(inp.read_value()),
            };
            s.wheels.push(wheel);
        }
        if inp.is_failed() {
            return Err(RestoreError::new("Failed to restore vehicle settings"));
        }
        s.controller = restore_vehicle_controller(inp)?;
        s.validate()?;
        Ok(s)
    }

    /// Rejects settings a vehicle cannot be made from: no wheels, an up or forward direction
    /// that is not normalized, wheel values out of range, an anti-roll bar wheel index out of
    /// range, or wheels the controller cannot drive.
    pub(crate) fn validate(&self) -> Result<(), RestoreError> {
        let n = self.wheels.len();
        let valid = n > 0
            && self.up.is_normalized()
            && self.forward.is_normalized()
            && self.max_pitch_roll_angle.is_finite()
            && self.common.num_velocity_steps_override <= MAX_STEPS_OVERRIDE
            && self.common.num_position_steps_override <= MAX_STEPS_OVERRIDE
            && self.wheels.iter().all(is_valid_wheel)
            && self
                .anti_roll_bars
                .iter()
                .all(|b| b.left_wheel < n && b.right_wheel < n && at_least(b.stiffness, 0.0))
            && self.controller.can_drive(&self.wheels);
        check(valid, "vehicle settings")
    }
}

/// True when `x` is finite and above `min`.
fn above(x: f32, min: f32) -> bool {
    x.is_finite() && x > min
}

/// Points in ascending x with finite values.
fn is_valid_curve(c: &LinearCurve) -> bool {
    c.points.iter().all(|p| p.x.is_finite() && p.y.is_finite())
        && c.points.windows(2).all(|w| w[0].x < w[1].x)
}

/// The values a wheel asserts: normalized directions, suspension lengths in order, a spring,
/// a positive radius, and for wheeled and tracked wheels their frictions and brakes.
fn is_valid_wheel(w: &WheelSettingsKind) -> bool {
    let s = w.base();
    let base = [
        s.suspension_direction,
        s.steering_axis,
        s.wheel_forward,
        s.wheel_up,
    ]
    .iter()
    .all(|d| d.is_normalized())
        && s.position.is_finite()
        && s.suspension_force_point.is_finite()
        && at_least(s.suspension_min_length, 0.0)
        && at_least(s.suspension_max_length, s.suspension_min_length)
        && at_least(s.suspension_preload_length, 0.0)
        && at_least(s.suspension_spring.frequency_or_stiffness, 1.0e-6)
        && (s.suspension_spring.damping == 0.0 || at_least(s.suspension_spring.damping, 1.0e-6))
        && above(s.radius, 0.0)
        && at_least(s.width, 0.0);
    base && match w {
        WheelSettingsKind::Base(_) => true,
        WheelSettingsKind::Wheeled(w) => {
            above(w.inertia, 0.0)
                && at_least(w.angular_damping, 0.0)
                && (0.0..=std::f32::consts::PI).contains(&w.max_steer_angle)
                && is_valid_curve(&w.longitudinal_friction)
                && is_valid_curve(&w.lateral_friction)
                && at_least(w.max_brake_torque, 0.0)
                && at_least(w.max_hand_brake_torque, 0.0)
        }
        WheelSettingsKind::Tracked(w) => {
            w.longitudinal_friction.is_finite() && w.lateral_friction.is_finite()
        }
    }
}

/// The engine and transmission values the controllers assert.
pub(crate) fn is_valid_powertrain(
    engine: &VehicleEngineSettings,
    transmission: &VehicleTransmissionSettings,
) -> bool {
    let t = transmission;
    at_least(engine.min_rpm, 0.0)
        && at_least(engine.max_rpm, engine.min_rpm)
        && engine.max_torque.is_finite()
        && is_valid_curve(&engine.normalized_torque)
        && above(engine.inertia, 0.0)
        && at_least(engine.angular_damping, 0.0)
        && t.gear_ratios.iter().all(|&r| above(r, 0.0))
        && t.reverse_gear_ratios
            .iter()
            .all(|&r| r.is_finite() && r < 0.0)
        && at_least(t.switch_time, 0.0)
        && at_least(t.clutch_release_time, 0.0)
        && at_least(t.switch_latency, 0.0)
        && above(t.shift_down_rpm, 0.0)
        && above(t.shift_up_rpm, t.shift_down_rpm)
        && (t.mode != TransmissionMode::Auto || t.shift_up_rpm < engine.max_rpm)
        && above(t.clutch_strength, 0.0)
}

/// The differential values the wheeled controller asserts: wheels in range, ratios in range
/// and engine torque ratios of the differentials with wheels adding up to 1.
pub(crate) fn is_valid_wheeled(s: &WheeledVehicleControllerSettings, num_wheels: usize) -> bool {
    let mut driven_ratio = 0.0;
    let mut driven = false;
    let differentials = s.differentials.iter().all(|d| {
        let wheels: Vec<usize> = [d.left_wheel, d.right_wheel]
            .into_iter()
            .flatten()
            .collect();
        if !wheels.is_empty() {
            driven = true;
            driven_ratio += d.engine_torque_ratio;
        }
        wheels.iter().all(|&w| w < num_wheels)
            && above(d.differential_ratio, 0.0)
            && (0.0..=1.0).contains(&d.left_right_split)
            && at_least(d.engine_torque_ratio, 0.0)
            && above(d.limited_slip_ratio, 1.0)
    });
    differentials
        && (!driven || (driven_ratio - 1.0f32).abs() <= 1.0e-5)
        && s.differential_limited_slip_ratio > 1.0
        && is_valid_powertrain(&s.engine, &s.transmission)
}

/// The track values the tracked controller asserts.
pub(crate) fn is_valid_tracked(s: &TrackedVehicleControllerSettings, num_wheels: usize) -> bool {
    // Every wheel turns with a track.
    let in_track = |w: usize| s.tracks.iter().any(|t| t.wheels.contains(&w));
    (0..num_wheels).all(in_track)
        && s.tracks.iter().all(|t| {
            t.driven_wheel < num_wheels
                && t.wheels.iter().all(|&w| w < num_wheels)
                && at_least(t.inertia, 0.0)
                && at_least(t.angular_damping, 0.0)
                && at_least(t.max_brake_torque, 0.0)
                && above(t.differential_ratio, 0.0)
        })
        && is_valid_powertrain(&s.engine, &s.transmission)
}
