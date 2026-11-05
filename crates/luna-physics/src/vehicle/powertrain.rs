//! Engine, transmission, differentials and tracks.

use std::ops::{Deref, DerefMut};

use crate::math::PI;
use crate::stream::{StreamIn, StreamOut};
use crate::vehicle::LinearCurve;

/// Rotation rate in rad/s times this is revolutions per minute.
pub const ANGULAR_VELOCITY_TO_RPM: f32 = 60.0 / (2.0 * PI);

#[derive(Clone, Debug, PartialEq)]
pub struct VehicleEngineSettings {
    /// Most torque the engine delivers (N m).
    pub max_torque: f32,
    /// Lowest RPM the engine turns at without stalling.
    pub min_rpm: f32,
    pub max_rpm: f32,
    /// Fraction of `max_torque` (y) by fraction of `max_rpm` (x).
    pub normalized_torque: LinearCurve,
    /// Moment of inertia (kg m²).
    pub inertia: f32,
    /// `dω/dt = -c ω`.
    pub angular_damping: f32,
}

impl Default for VehicleEngineSettings {
    fn default() -> Self {
        Self {
            max_torque: 500.0,
            min_rpm: 1000.0,
            max_rpm: 6000.0,
            normalized_torque: LinearCurve::new(&[(0.0, 0.8), (0.66, 1.0), (1.0, 0.8)]),
            inertia: 0.5,
            angular_damping: 0.2,
        }
    }
}

/// An engine: its settings (through `Deref`) and how fast it turns.
#[derive(Clone, Debug, PartialEq)]
pub struct VehicleEngine {
    settings: VehicleEngineSettings,
    current_rpm: f32,
}

impl Deref for VehicleEngine {
    type Target = VehicleEngineSettings;
    fn deref(&self) -> &VehicleEngineSettings {
        &self.settings
    }
}

impl DerefMut for VehicleEngine {
    fn deref_mut(&mut self) -> &mut VehicleEngineSettings {
        &mut self.settings
    }
}

impl VehicleEngine {
    /// An idling engine.
    pub fn new(settings: VehicleEngineSettings) -> Self {
        debug_assert!(settings.min_rpm >= 0.0 && settings.min_rpm <= settings.max_rpm);
        let current_rpm = settings.min_rpm;
        Self {
            settings,
            current_rpm,
        }
    }

    pub fn settings(&self) -> &VehicleEngineSettings {
        &self.settings
    }

    pub fn current_rpm(&self) -> f32 {
        self.current_rpm
    }

    /// Sets the RPM, clamped to `[min_rpm, max_rpm]`.
    pub fn set_current_rpm(&mut self, rpm: f32) {
        self.current_rpm = rpm;
        self.clamp_rpm();
    }

    fn clamp_rpm(&mut self) {
        self.current_rpm = self.current_rpm.max(self.min_rpm).min(self.max_rpm);
    }

    /// Rotation rate (rad/s).
    pub fn angular_velocity(&self) -> f32 {
        self.current_rpm / ANGULAR_VELOCITY_TO_RPM
    }

    /// Torque (N m) at the current RPM with the gas pedal at `acceleration` in [0, 1].
    pub fn torque(&self, acceleration: f32) -> f32 {
        acceleration
            * self.max_torque
            * self
                .normalized_torque
                .value(self.current_rpm / self.max_rpm)
    }

    /// Spins the engine up with `torque` (N m) for `dt` seconds.
    pub fn apply_torque(&mut self, torque: f32, dt: f32) {
        self.current_rpm += ANGULAR_VELOCITY_TO_RPM * torque * dt / self.inertia;
        self.clamp_rpm();
    }

    /// Slows the engine down by its angular damping for `dt` seconds.
    pub fn apply_damping(&mut self, dt: f32) {
        self.current_rpm *= (1.0 - self.angular_damping * dt).max(0.0);
        self.clamp_rpm();
    }

    /// An idling engine lets the vehicle sleep.
    pub fn allow_sleep(&self) -> bool {
        self.current_rpm <= 1.01 * self.min_rpm
    }

    pub(crate) fn save_state(&self, out: &mut dyn StreamOut) {
        out.write(&self.current_rpm);
    }

    pub(crate) fn restore_state(&mut self, inp: &mut dyn StreamIn) {
        inp.read(&mut self.current_rpm);
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TransmissionMode {
    /// Shifts up and down by RPM.
    #[default]
    Auto,
    /// The gear and clutch come from [`VehicleTransmission::set`].
    Manual,
}

#[derive(Clone, Debug, PartialEq)]
pub struct VehicleTransmissionSettings {
    pub mode: TransmissionMode,
    /// Engine to gear box rotation ratio of 1st, 2nd, ... gear.
    pub gear_ratios: Vec<f32>,
    /// Engine to gear box ratios in reverse (negative).
    pub reverse_gear_ratios: Vec<f32>,
    /// Time to shift (s, auto only).
    pub switch_time: f32,
    /// Time to release the clutch to full friction (s, auto only).
    pub clutch_release_time: f32,
    /// Wait after releasing the clutch before shifting again (s, auto only).
    pub switch_latency: f32,
    /// Shift up above this RPM (auto only).
    pub shift_up_rpm: f32,
    /// Shift down below this RPM (auto only).
    pub shift_down_rpm: f32,
    /// Clutch torque = strength × (engine ω − average wheel ω at the clutch) when engaged.
    pub clutch_strength: f32,
}

impl Default for VehicleTransmissionSettings {
    fn default() -> Self {
        Self {
            mode: TransmissionMode::Auto,
            gear_ratios: vec![2.66, 1.78, 1.3, 1.0, 0.74],
            reverse_gear_ratios: vec![-2.90],
            switch_time: 0.5,
            clutch_release_time: 0.3,
            switch_latency: 0.5,
            shift_up_rpm: 4000.0,
            shift_down_rpm: 2000.0,
            clutch_strength: 10.0,
        }
    }
}

/// A gear box: its settings (through `Deref`), the current gear and the clutch.
#[derive(Clone, Debug, PartialEq)]
pub struct VehicleTransmission {
    settings: VehicleTransmissionSettings,
    current_gear: i32,
    clutch_friction: f32,
    gear_switch_time_left: f32,
    clutch_release_time_left: f32,
    gear_switch_latency_time_left: f32,
}

impl Deref for VehicleTransmission {
    type Target = VehicleTransmissionSettings;
    fn deref(&self) -> &VehicleTransmissionSettings {
        &self.settings
    }
}

impl DerefMut for VehicleTransmission {
    fn deref_mut(&mut self) -> &mut VehicleTransmissionSettings {
        &mut self.settings
    }
}

impl VehicleTransmission {
    /// In neutral with the clutch engaged.
    pub fn new(settings: VehicleTransmissionSettings) -> Self {
        debug_assert!(settings.gear_ratios.iter().all(|&r| r > 0.0));
        debug_assert!(settings.reverse_gear_ratios.iter().all(|&r| r < 0.0));
        debug_assert!(settings.switch_time >= 0.0);
        debug_assert!(settings.shift_down_rpm > 0.0);
        debug_assert!(settings.shift_up_rpm > settings.shift_down_rpm);
        Self {
            settings,
            current_gear: 0,
            clutch_friction: 1.0,
            gear_switch_time_left: 0.0,
            clutch_release_time_left: 0.0,
            gear_switch_latency_time_left: 0.0,
        }
    }

    pub fn settings(&self) -> &VehicleTransmissionSettings {
        &self.settings
    }

    /// Sets the gear (-1 reverse, 0 neutral, 1 first, ...) and clutch friction in [0, 1]
    /// (manual mode).
    pub fn set(&mut self, gear: i32, clutch_friction: f32) {
        self.current_gear = gear;
        self.clutch_friction = clutch_friction;
    }

    /// Picks the gear and clutch friction in auto mode. `forward_input` hints the direction,
    /// `can_shift_up` is false while the wheels slip.
    pub fn update(&mut self, dt: f32, current_rpm: f32, forward_input: f32, can_shift_up: bool) {
        if self.mode != TransmissionMode::Auto {
            return;
        }
        let old_gear = self.current_gear;
        if self.current_gear == 0 || forward_input * (self.current_gear as f32) < 0.0 {
            // Neutral, or changing between forward and reverse.
            self.current_gear = if forward_input > 0.0 {
                1
            } else if forward_input < 0.0 {
                -1
            } else {
                0
            };
        } else if self.gear_switch_latency_time_left == 0.0 {
            if can_shift_up && current_rpm > self.shift_up_rpm {
                if self.current_gear < 0 {
                    if self.current_gear > -(self.reverse_gear_ratios.len() as i32) {
                        self.current_gear -= 1;
                    }
                } else if self.current_gear < self.gear_ratios.len() as i32 {
                    self.current_gear += 1;
                }
            } else if current_rpm < self.shift_down_rpm {
                if self.current_gear < 0 {
                    let max_gear = if forward_input != 0.0 { -1 } else { 0 };
                    if self.current_gear < max_gear {
                        self.current_gear += 1;
                    }
                } else {
                    let min_gear = if forward_input != 0.0 { 1 } else { 0 };
                    if self.current_gear > min_gear {
                        self.current_gear -= 1;
                    }
                }
            }
        }

        if old_gear != self.current_gear {
            self.gear_switch_time_left = if old_gear != 0 { self.switch_time } else { 0.0 };
            self.clutch_release_time_left = self.clutch_release_time;
            self.gear_switch_latency_time_left = self.switch_latency;
            self.clutch_friction = 0.0;
        } else if self.gear_switch_time_left > 0.0 {
            self.gear_switch_time_left = (self.gear_switch_time_left - dt).max(0.0);
            self.clutch_friction = 0.0;
        } else if self.clutch_release_time_left > 0.0 {
            self.clutch_release_time_left = (self.clutch_release_time_left - dt).max(0.0);
            self.clutch_friction = 1.0 - self.clutch_release_time_left / self.clutch_release_time;
        } else {
            self.clutch_friction = 1.0;
            self.gear_switch_latency_time_left = (self.gear_switch_latency_time_left - dt).max(0.0);
        }
    }

    /// -1 reverse, 0 neutral, 1 first, ...
    pub fn current_gear(&self) -> i32 {
        self.current_gear
    }

    /// 0 = no friction, 1 = fully engaged.
    pub fn clutch_friction(&self) -> f32 {
        self.clutch_friction
    }

    pub fn is_switching_gear(&self) -> bool {
        self.gear_switch_time_left > 0.0
    }

    /// Engine to differential ratio of the current gear (0 in neutral).
    pub fn current_ratio(&self) -> f32 {
        match self.current_gear {
            g if g < 0 => self.reverse_gear_ratios[(-g - 1) as usize],
            0 => 0.0,
            g => self.gear_ratios[(g - 1) as usize],
        }
    }

    /// Not shifting, so the vehicle may sleep.
    pub fn allow_sleep(&self) -> bool {
        self.gear_switch_time_left <= 0.0
            && self.clutch_release_time_left <= 0.0
            && self.gear_switch_latency_time_left <= 0.0
    }

    pub(crate) fn save_state(&self, out: &mut dyn StreamOut) {
        out.write(&self.current_gear);
        out.write(&self.clutch_friction);
        out.write(&self.gear_switch_time_left);
        out.write(&self.clutch_release_time_left);
        out.write(&self.gear_switch_latency_time_left);
    }

    pub(crate) fn restore_state(&mut self, inp: &mut dyn StreamIn) {
        inp.read(&mut self.current_gear);
        let gears = -(self.reverse_gear_ratios.len() as i64)..=self.gear_ratios.len() as i64;
        if !gears.contains(&i64::from(self.current_gear)) {
            self.current_gear = 0;
            inp.fail();
        }
        inp.read(&mut self.clutch_friction);
        inp.read(&mut self.gear_switch_time_left);
        inp.read(&mut self.clutch_release_time_left);
        inp.read(&mut self.gear_switch_latency_time_left);
    }
}

/// Splits the torque of the gear box over a left and a right wheel.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VehicleDifferentialSettings {
    /// Index of the left wheel (`None` = no wheel).
    pub left_wheel: Option<usize>,
    pub right_wheel: Option<usize>,
    /// Gear box to wheel rotation ratio.
    pub differential_ratio: f32,
    /// Share of the torque that goes right (0 = all left, 0.5 = even, 1 = all right).
    pub left_right_split: f32,
    /// Max / min wheel speed ratio past which all torque goes to the slower wheel (limited
    /// slip); `f32::MAX` for an open differential. Must be > 1.
    pub limited_slip_ratio: f32,
    /// Share of the engine torque this differential gets; the shares add up to 1.
    pub engine_torque_ratio: f32,
}

impl Default for VehicleDifferentialSettings {
    fn default() -> Self {
        Self {
            left_wheel: None,
            right_wheel: None,
            differential_ratio: 3.42,
            left_right_split: 0.5,
            limited_slip_ratio: 1.4,
            engine_torque_ratio: 1.0,
        }
    }
}

impl VehicleDifferentialSettings {
    /// The (left, right) share of the torque given the wheel speeds (rad/s).
    pub fn calculate_torque_ratio(
        &self,
        left_angular_velocity: f32,
        right_angular_velocity: f32,
    ) -> (f32, f32) {
        let mut left = 1.0 - self.left_right_split;
        let mut right = self.left_right_split;
        if self.limited_slip_ratio < f32::MAX {
            debug_assert!(self.limited_slip_ratio > 1.0);
            // Directions are ignored; a minimum speed avoids dividing by zero.
            let omega_l = left_angular_velocity.abs().max(1.0e-3);
            let omega_r = right_angular_velocity.abs().max(1.0e-3);
            let (omega_min, omega_max) = (omega_l.min(omega_r), omega_l.max(omega_r));
            // 0 at equal speeds, 1 at the limited slip ratio.
            let alpha = ((omega_max / omega_min - 1.0) / (self.limited_slip_ratio - 1.0)).min(1.0);
            let one_min_alpha = 1.0 - alpha;
            if omega_l < omega_r {
                left = left * one_min_alpha + alpha;
                right *= one_min_alpha;
            } else {
                left *= one_min_alpha;
                right = right * one_min_alpha + alpha;
            }
        }
        (left, right)
    }
}

/// Which track.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrackSide {
    Left = 0,
    Right = 1,
}

#[derive(Clone, Debug, PartialEq)]
pub struct VehicleTrackSettings {
    /// The wheel the engine drives.
    pub driven_wheel: usize,
    /// The wheels in this track, the driven wheel included.
    pub wheels: Vec<usize>,
    /// Moment of inertia of the track and its wheels at the driven wheel (kg m²).
    pub inertia: f32,
    /// `dω/dt = -c ω` at the driven wheel.
    pub angular_damping: f32,
    /// Brake torque on the driven wheel (N m).
    pub max_brake_torque: f32,
    /// Gear box to driven wheel rotation ratio.
    pub differential_ratio: f32,
}

impl Default for VehicleTrackSettings {
    fn default() -> Self {
        Self {
            driven_wheel: 0,
            wheels: Vec::new(),
            inertia: 10.0,
            angular_damping: 0.5,
            max_brake_torque: 15000.0,
            differential_ratio: 6.0,
        }
    }
}

/// A track: its settings (through `Deref`) and how fast its driven wheel turns.
#[derive(Clone, Debug, PartialEq)]
pub struct VehicleTrack {
    settings: VehicleTrackSettings,
    /// Rotation rate of the driven wheel, which sets the speed of the whole track (rad/s).
    pub angular_velocity: f32,
}

impl Deref for VehicleTrack {
    type Target = VehicleTrackSettings;
    fn deref(&self) -> &VehicleTrackSettings {
        &self.settings
    }
}

impl DerefMut for VehicleTrack {
    fn deref_mut(&mut self) -> &mut VehicleTrackSettings {
        &mut self.settings
    }
}

impl VehicleTrack {
    pub fn new(settings: VehicleTrackSettings) -> Self {
        debug_assert!(settings.inertia >= 0.0);
        debug_assert!(settings.angular_damping >= 0.0);
        debug_assert!(settings.max_brake_torque >= 0.0);
        debug_assert!(settings.differential_ratio > 0.0);
        Self {
            settings,
            angular_velocity: 0.0,
        }
    }

    pub fn settings(&self) -> &VehicleTrackSettings {
        &self.settings
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auto_transmission_engages_first_gear_then_shifts_up_past_the_shift_rpm() {
        let mut t = VehicleTransmission::new(Default::default());
        t.update(0.1, 1000.0, 1.0, true);
        assert_eq!((t.current_gear(), t.clutch_friction()), (1, 0.0));
        // No switch time from neutral: the clutch releases over 0.3 s.
        t.update(0.15, 1000.0, 1.0, true);
        assert!((t.clutch_friction() - 0.5).abs() < 1.0e-5);
        for _ in 0..3 {
            t.update(0.15, 1000.0, 1.0, true);
        }
        assert_eq!(t.clutch_friction(), 1.0);
        // The switch latency (0.5 s) holds the gear.
        t.update(0.3, 5000.0, 1.0, true);
        assert_eq!(t.current_gear(), 1);
        t.update(0.3, 5000.0, 1.0, true);
        t.update(0.1, 5000.0, 1.0, true);
        assert_eq!(t.current_gear(), 2);
        assert!(t.is_switching_gear());
    }

    #[test]
    fn limited_slip_differential_sends_the_torque_to_the_slower_wheel() {
        let d = VehicleDifferentialSettings::default();
        assert_eq!(d.calculate_torque_ratio(10.0, 10.0), (0.5, 0.5));
        assert_eq!(d.calculate_torque_ratio(10.0, 14.0), (1.0, 0.0));
        let (l, r) = d.calculate_torque_ratio(10.0, 12.0);
        assert!((l - 0.75).abs() < 1.0e-5 && (r - 0.25).abs() < 1.0e-5);
        let open = VehicleDifferentialSettings {
            limited_slip_ratio: f32::MAX,
            ..d
        };
        assert_eq!(open.calculate_torque_ratio(0.0, 100.0), (0.5, 0.5));
    }
}
