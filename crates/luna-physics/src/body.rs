//! Body identity. Storage and the body interface arrive with the broadphase.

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
