//! Bodies: identity, creation settings, per-body state and the storage that hands out ids.

mod buoyancy;
mod creation_settings;
mod filter;
mod manager;
mod motion;
mod rigid;
pub(crate) mod serialize;

pub use creation_settings::{
    AllowedDofs, BodyCreationSettings, MotionQuality, MotionType, OverrideMassProperties,
};
pub use filter::{BodyFilter, IgnoreMultipleBodiesFilter, IgnoreSingleBodyFilter};
pub use manager::{BodyActivationListener, BodyManager};
pub use motion::MotionProperties;
pub(crate) use motion::angular_velocity_of;
pub use rigid::Body;

/// Generational body handle: low 32 bits index, high 32 bits generation (starting at 1, so 0 is invalid).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct BodyId(u64);

impl BodyId {
    pub const INVALID: Self = Self(0);

    pub const fn new(index: u32, generation: u32) -> Self {
        Self(((generation as u64) << 32) | index as u64)
    }

    pub const fn index(self) -> u32 {
        self.0 as u32
    }

    pub const fn generation(self) -> u32 {
        (self.0 >> 32) as u32
    }

    pub const fn is_valid(self) -> bool {
        self.generation() != 0
    }

    pub const fn to_bits(self) -> u64 {
        self.0
    }
}

impl crate::stream::StreamValue for BodyId {
    fn write_to(&self, out: &mut dyn crate::stream::StreamOut) {
        out.write(&self.0);
    }
    fn read_from(&mut self, inp: &mut dyn crate::stream::StreamIn) {
        inp.read(&mut self.0);
    }
}

/// Whether an operation that may wake a body should do so.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Activation {
    Activate,
    #[default]
    DontActivate,
}

/// Two bodies whose bounds overlap, as reported by pair finding (`body_a` is the active one).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct BodyPair {
    pub body_a: BodyId,
    pub body_b: BodyId,
}

impl crate::collision::CollisionResult for BodyPair {
    const INITIAL_EARLY_OUT_FRACTION: f32 = f32::MAX;
    const SHOULD_EARLY_OUT_FRACTION: f32 = -f32::MAX;
    fn early_out_fraction(&self) -> f32 {
        0.0
    }
}

/// Body ids reported by overlap queries.
impl crate::collision::CollisionResult for BodyId {
    const INITIAL_EARLY_OUT_FRACTION: f32 = f32::MAX;
    const SHOULD_EARLY_OUT_FRACTION: f32 = -f32::MAX;
    fn early_out_fraction(&self) -> f32 {
        0.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn id_packs_index_and_generation() {
        let id = BodyId::new(0x7f_ffff, 0xffff_ffff);
        assert_eq!(id.index(), 0x7f_ffff);
        assert_eq!(id.generation(), 0xffff_ffff);
        assert!(id.is_valid());
        assert_eq!(BodyId::new(0, 0), BodyId::INVALID);
        assert!(!BodyId::INVALID.is_valid());
    }
}
