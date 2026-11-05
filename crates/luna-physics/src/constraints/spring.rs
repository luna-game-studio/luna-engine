//! Spring and motor settings shared by the joints.

/// How a spring is specified.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SpringMode {
    /// `frequency_or_stiffness` is the oscillation frequency (Hz), `damping` the damping ratio
    /// (0 = none, 1 = critical).
    #[default]
    FrequencyAndDamping,
    /// `frequency_or_stiffness` is the stiffness k and `damping` the damping c of
    /// `F = -k x - c v` (N/m and N s/m, or N m/rad and N m s/rad for angular springs).
    StiffnessAndDamping,
    /// As `StiffnessAndDamping`, but both are multiplied by the effective mass of the
    /// constraint, so the spring behaves the same whatever the masses (1/s² and 1/s).
    MassNormalizedStiffnessAndDamping,
}

/// A linear or angular spring. With a frequency (or stiffness) of 0 or less the constraint is
/// hard. Damping 0 still loses some energy: the integration is implicit.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SpringSettings {
    pub mode: SpringMode,
    /// Frequency in Hz, or stiffness, depending on `mode`.
    pub frequency_or_stiffness: f32,
    pub damping: f32,
}

impl SpringSettings {
    pub const fn new(mode: SpringMode, frequency_or_stiffness: f32, damping: f32) -> Self {
        Self {
            mode,
            frequency_or_stiffness,
            damping,
        }
    }

    /// The spring pulls towards its rest position (otherwise the constraint is hard).
    pub fn has_stiffness(&self) -> bool {
        self.frequency_or_stiffness > 0.0
    }

    /// The spring pulls or damps, so the constraint is soft.
    pub fn has_stiffness_or_damping(&self) -> bool {
        self.frequency_or_stiffness > 0.0
            || (self.mode != SpringMode::FrequencyAndDamping && self.damping > 0.0)
    }
}

/// What a motor drives.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MotorState {
    #[default]
    Off,
    /// Drives to the target velocity, limited only by the force or torque limits.
    Velocity,
    /// Drives to the target position with `force = k (target - x) - c v`.
    Position,
    /// Drives to both: `force = k (target - x) + c (target_velocity - v)`.
    PositionAndVelocity,
}

impl MotorState {
    pub fn is_velocity(self) -> bool {
        matches!(self, Self::Velocity | Self::PositionAndVelocity)
    }

    pub fn is_position(self) -> bool {
        matches!(self, Self::Position | Self::PositionAndVelocity)
    }
}

/// A constraint motor: the spring that drives position targets plus force and torque limits.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MotorSettings {
    /// Drives position targets (not used by velocity motors).
    pub spring_settings: SpringSettings,
    /// Force limits of a linear motor (N).
    pub min_force_limit: f32,
    pub max_force_limit: f32,
    /// Torque limits of an angular motor (N m).
    pub min_torque_limit: f32,
    pub max_torque_limit: f32,
}

impl Default for MotorSettings {
    fn default() -> Self {
        Self {
            spring_settings: SpringSettings::new(SpringMode::FrequencyAndDamping, 2.0, 1.0),
            min_force_limit: -f32::MAX,
            max_force_limit: f32::MAX,
            min_torque_limit: -f32::MAX,
            max_torque_limit: f32::MAX,
        }
    }
}

impl MotorSettings {
    /// A frequency-and-damping motor with symmetric force and torque limits.
    pub fn new(frequency: f32, damping: f32, force_limit: f32, torque_limit: f32) -> Self {
        let m = Self {
            spring_settings: SpringSettings::new(
                SpringMode::FrequencyAndDamping,
                frequency,
                damping,
            ),
            min_force_limit: -force_limit,
            max_force_limit: force_limit,
            min_torque_limit: -torque_limit,
            max_torque_limit: torque_limit,
        };
        debug_assert!(m.is_valid());
        m
    }

    pub fn set_force_limits(&mut self, min: f32, max: f32) {
        debug_assert!(min <= max);
        self.min_force_limit = min;
        self.max_force_limit = max;
    }

    pub fn set_torque_limits(&mut self, min: f32, max: f32) {
        debug_assert!(min <= max);
        self.min_torque_limit = min;
        self.max_torque_limit = max;
    }

    pub fn set_force_limit(&mut self, limit: f32) {
        self.set_force_limits(-limit, limit);
    }

    pub fn set_torque_limit(&mut self, limit: f32) {
        self.set_torque_limits(-limit, limit);
    }

    pub fn is_valid(&self) -> bool {
        self.spring_settings.frequency_or_stiffness >= 0.0
            && self.spring_settings.damping >= 0.0
            && self.min_force_limit <= self.max_force_limit
            && self.min_torque_limit <= self.max_torque_limit
    }
}

macro_rules! enum_u8 {
    ($t:ty, [$($v:ident),*]) => {
        impl crate::stream::StreamValue for $t {
            fn write_to(&self, out: &mut dyn crate::stream::StreamOut) {
                out.write(&(*self as u8));
            }
            fn read_from(&mut self, inp: &mut dyn crate::stream::StreamIn) {
                let mut v = *self as u8;
                inp.read(&mut v);
                const ALL: &[$t] = &[$(<$t>::$v),*];
                // An out of range value keeps the current one.
                if let Some(&e) = ALL.get(v as usize) {
                    *self = e;
                }
            }
        }
    };
}

enum_u8!(
    SpringMode,
    [
        FrequencyAndDamping,
        StiffnessAndDamping,
        MassNormalizedStiffnessAndDamping
    ]
);
enum_u8!(MotorState, [Off, Velocity, Position, PositionAndVelocity]);

impl crate::stream::StreamValue for SpringSettings {
    fn write_to(&self, out: &mut dyn crate::stream::StreamOut) {
        out.write(&self.mode);
        out.write(&self.frequency_or_stiffness);
        out.write(&self.damping);
    }
    fn read_from(&mut self, inp: &mut dyn crate::stream::StreamIn) {
        inp.read(&mut self.mode);
        inp.read(&mut self.frequency_or_stiffness);
        inp.read(&mut self.damping);
    }
}

impl crate::stream::StreamValue for MotorSettings {
    fn write_to(&self, out: &mut dyn crate::stream::StreamOut) {
        out.write(&self.spring_settings);
        out.write(&self.min_force_limit);
        out.write(&self.max_force_limit);
        out.write(&self.min_torque_limit);
        out.write(&self.max_torque_limit);
    }
    fn read_from(&mut self, inp: &mut dyn crate::stream::StreamIn) {
        inp.read(&mut self.spring_settings);
        inp.read(&mut self.min_force_limit);
        inp.read(&mut self.max_force_limit);
        inp.read(&mut self.min_torque_limit);
        inp.read(&mut self.max_torque_limit);
    }
}
