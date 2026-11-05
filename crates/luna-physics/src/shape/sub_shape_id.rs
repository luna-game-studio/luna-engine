/// Path from a root shape to a leaf (and a feature inside the leaf, e.g. a mesh triangle).
///
/// Each level takes as many bits as it needs from the least significant end: a compound with 5
/// children takes 3 bits, the child's own id follows above them. All bits set means empty.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SubShapeId(u32);

impl Default for SubShapeId {
    fn default() -> Self {
        Self::EMPTY
    }
}

impl crate::stream::StreamValue for SubShapeId {
    fn write_to(&self, out: &mut dyn crate::stream::StreamOut) {
        out.write(&self.0);
    }
    fn read_from(&mut self, inp: &mut dyn crate::stream::StreamIn) {
        inp.read(&mut self.0);
    }
}

impl SubShapeId {
    /// The id of a root that has no sub shapes.
    pub const EMPTY: Self = Self(u32::MAX);
    /// Number of bits available for the whole path.
    pub const MAX_BITS: u32 = 32;

    /// Wraps a raw value (for serialization and caches).
    pub const fn from_value(value: u32) -> Self {
        Self(value)
    }

    pub const fn value(self) -> u32 {
        self.0
    }

    /// True when no bits are left. Can be a false positive if a path is all ones; use for asserts.
    pub const fn is_empty(self) -> bool {
        self.0 == u32::MAX
    }

    /// Splits off the next `bits` (parents come first) and returns them plus the remaining path.
    pub fn pop_id(self, bits: u32) -> (u32, SubShapeId) {
        let mask = ((1u64 << bits) - 1) as u32;
        // Shift ones in from the left so an exhausted path becomes empty.
        let fill = ((u32::MAX as u64) << (Self::MAX_BITS - bits)) as u32;
        let remainder = (((self.0 as u64) >> bits) as u32) | fill;
        (self.0 & mask, SubShapeId(remainder))
    }
}

/// Builds a `SubShapeId` while descending a shape hierarchy.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SubShapeIdCreator {
    id: SubShapeId,
    current_bit: u32,
}

impl SubShapeIdCreator {
    pub fn new() -> Self {
        Self::default()
    }

    /// Appends `value` using `bits` bits.
    pub fn push_id(self, value: u32, bits: u32) -> Self {
        debug_assert!((value as u64) < (1u64 << bits));
        debug_assert!(self.current_bit + bits <= SubShapeId::MAX_BITS);
        let mask = (((1u64 << bits) - 1) as u32).wrapping_shl(self.current_bit);
        let shifted = if bits == 0 {
            0
        } else {
            value << self.current_bit
        };
        let mut raw = self.id.0 & !mask;
        raw |= shifted;
        Self {
            id: SubShapeId(raw),
            current_bit: self.current_bit + bits,
        }
    }

    pub fn id(&self) -> SubShapeId {
        self.id
    }

    pub fn num_bits_written(&self) -> u32 {
        self.current_bit
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn push_pop(pairs: &[(u32, u32)]) {
        let mut creator = SubShapeIdCreator::new();
        for &(value, bits) in pairs {
            creator = creator.push_id(value, bits);
        }
        assert_eq!(
            creator.num_bits_written(),
            pairs.iter().map(|p| p.1).sum::<u32>()
        );

        let mut id = creator.id();
        for &(value, bits) in pairs {
            assert!(!id.is_empty());
            let (popped, remainder) = id.pop_id(bits);
            assert_eq!(popped, value);
            id = remainder;
        }
        assert!(id.is_empty());
    }

    #[test]
    fn pushed_ids_pop_out_in_the_same_order() {
        push_pop(&[(0b110101010, 9), (0b0101010101, 10), (0b10110101010, 11)]);
        push_pop(&[(0b001010101, 9), (0b1010101010, 10), (0b01001010101, 11)]);
        push_pop(&[
            (0b10, 2),
            (0b1110101010, 10),
            (0b0101010101, 10),
            (0b1010101010, 10),
        ]);
        push_pop(&[
            (0b0001010101, 10),
            (0b1010101010, 10),
            (0b0101010101, 10),
            (0b01, 2),
        ]);
        push_pop(&[
            (0b10, 2),
            (0b1110101010, 10),
            (0, 0),
            (0b0101010101, 10),
            (0, 0),
            (0b1010101010, 10),
        ]);
        push_pop(&[(0b10101010101010101010101010101010, 32)]);
        push_pop(&[(0b01010101010101010101010101010101, 32)]);
    }
}
