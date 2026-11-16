//! A value is 64 bits on every target: a double as itself, or a tag and a payload in the bit
//! patterns no canonical double has.

use luna_js::heap::{Accounted, Heap, Kind, Nothing, Trace, Tracer, Value, layout};

/// Signed zeros, the infinities, the subnormal and normal extremes, and the patterns next to
/// the ones a value keeps for its tags.
const DOUBLES: [u64; 14] = [
    0x0000_0000_0000_0000,
    0x8000_0000_0000_0000,
    0x7FF0_0000_0000_0000,
    0xFFF0_0000_0000_0000,
    0x0000_0000_0000_0001,
    0x8000_0000_0000_0001,
    0x000F_FFFF_FFFF_FFFF,
    0x0010_0000_0000_0000,
    0x7FEF_FFFF_FFFF_FFFF,
    0xFFEF_FFFF_FFFF_FFFF,
    0x3FF0_0000_0000_0000,
    0xBFF8_0000_0000_0000,
    0x4340_0000_0000_0000,
    0xC1E0_0000_0000_0000,
];

/// Quiet and signalling NaNs of both signs, with every payload bit a tag could be mistaken for.
const NANS: [u64; 10] = [
    0x7FF8_0000_0000_0000,
    0xFFF8_0000_0000_0000,
    0x7FF0_0000_0000_0001,
    0xFFF0_0000_0000_0001,
    0x7FFF_FFFF_FFFF_FFFF,
    0xFFFF_FFFF_FFFF_FFFF,
    0xFFF9_0000_0000_0001,
    0xFFFD_0000_1234_5678,
    0xFFFB_0000_0000_0000,
    0x7FF8_DEAD_BEEF_0000,
];

/// A fixed sequence of bit patterns that reaches every exponent and sign.
fn patterns() -> impl Iterator<Item = u64> {
    let count = if cfg!(miri) { 2_000 } else { 200_000 };
    let mut x = 0x0123_4567_89AB_CDEF_u64;
    (0..count).map(move |_| {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        x
    })
}

#[test]
fn every_double_round_trips_through_a_value_and_every_nan_reads_back_as_the_canonical_nan() {
    for bits in DOUBLES.into_iter().chain(NANS).chain(patterns()) {
        let double = f64::from_bits(bits);
        let value = Value::number(double);
        let back = value.as_double().expect("a double stays a double");
        if double.is_nan() {
            assert_eq!(back.to_bits(), 0x7FF8_0000_0000_0000, "NaN {bits:#018x}");
            assert_eq!(value.bits(), layout::NAN, "NaN {bits:#018x}");
        } else {
            assert_eq!(back.to_bits(), bits, "{bits:#018x}");
            assert_eq!(value.bits(), bits, "a double is its own bits: {bits:#018x}");
        }
        assert_eq!(value.as_int32(), None, "{bits:#018x}");
        assert_eq!(value.kind(), None, "{bits:#018x}");
    }
}

#[test]
fn int32_values_keep_their_own_tag_and_compare_equal_to_the_same_double() {
    for int in [0, 1, -1, 7, -7, 255, 65_536, i32::MAX, i32::MIN] {
        let value = Value::int32(int);
        assert_eq!(value.as_int32(), Some(int));
        assert_eq!(value.as_double(), None, "{int} is tagged, not a double");
        assert_eq!(value.bits() >> layout::TAG_SHIFT, layout::INT32, "{int}");
        assert_eq!(
            value.bits() & layout::PAYLOAD,
            u64::from(int as u32),
            "{int}"
        );

        let double = Value::number(f64::from(int));
        assert_eq!(double.as_int32(), None, "a double keeps no int32 tag");
        assert_ne!(double.bits(), value.bits());
        assert_eq!(value.as_number(), double.as_number(), "{int}");
        assert_eq!(value.as_number(), Some(f64::from(int)));
    }
    // -0 is no int32: as a number it equals 0 and keeps its sign.
    let negative_zero = Value::number(-0.0).as_number().unwrap();
    assert_eq!(Some(negative_zero), Value::int32(0).as_number());
    assert!(negative_zero.is_sign_negative());

    // The other values that are not numbers each have a tag of their own.
    let others = [
        (Value::boolean(false), layout::BOOLEAN, 0),
        (Value::boolean(true), layout::BOOLEAN, 1),
        (Value::NULL, layout::NULL, 0),
        (Value::UNDEFINED, layout::UNDEFINED, 0),
        (Value::UNINITIALIZED, layout::UNINITIALIZED, 0),
    ];
    for (value, tag, payload) in &others {
        assert_eq!(value.bits() >> layout::TAG_SHIFT, *tag);
        assert_eq!(value.bits() & layout::PAYLOAD, *payload);
        assert_eq!(value.as_number(), None);
        assert_eq!(value.kind(), None);
    }
    assert_eq!(Value::boolean(true).as_boolean(), Some(true));
    assert_eq!(Value::boolean(false).as_boolean(), Some(false));
    assert_eq!(Value::int32(1).as_boolean(), None);
    assert!(Value::NULL.is_null() && !Value::UNDEFINED.is_null());
    assert!(Value::UNDEFINED.is_undefined() && !Value::NULL.is_undefined());
    assert!(Value::UNINITIALIZED.is_uninitialized() && !Value::UNDEFINED.is_uninitialized());
}

/// A cell that holds a number and no reference.
struct Leaf(u32);

impl Accounted for Leaf {
    const SIZE: u64 = 40;
}

impl Trace for Leaf {
    type Holds = Nothing;
    const KIND: Kind = Kind::Internal;

    fn trace(&self, _: &mut Tracer<'_>) {}
}

/// Another type of cell, to ask a value for the wrong one.
struct Other;

impl Accounted for Other {
    const SIZE: u64 = 32;
}

impl Trace for Other {
    type Holds = Nothing;
    const KIND: Kind = Kind::Internal;

    fn trace(&self, _: &mut Tracer<'_>) {}
}

#[test]
fn a_pointer_value_keeps_its_cell_on_a_32_bit_layout() {
    // 64 bits, aligned as a 64-bit integer, whatever the width of a pointer.
    assert_eq!(size_of::<Value>(), 8);
    assert_eq!(align_of::<Value>(), 8);

    let mut heap = Heap::new();
    let cell = heap.alloc(Leaf(7));
    let other = heap.alloc(Leaf(8));
    let value = Value::from(cell.clone());

    // The tag in the top 16 bits and the cell's address below it: all of the low half
    // where a pointer is 32 bits.
    assert_eq!(value.bits() >> layout::TAG_SHIFT, layout::CELL);
    let address = value.bits() & layout::PAYLOAD;
    assert_ne!(address, 0);
    assert!(address <= usize::MAX as u64);
    assert_eq!(address % align_of::<u64>() as u64, 0);
    assert_eq!(value.as_double(), None);
    assert_eq!(value.as_number(), None);
    assert_eq!(value.kind(), Some(Kind::Internal));

    // Every reference to one cell has the same bits, and another cell has others.
    assert_eq!(value.clone().bits(), value.bits());
    assert_eq!(Value::from(cell.clone()).bits(), value.bits());
    assert_ne!(Value::from(other).bits(), value.bits());

    // The value alone keeps the cell, and gives it back as the type it is and no other.
    drop(cell);
    assert_eq!(heap.accounted(), 40);
    assert!(value.to_ref::<Other>().is_none());
    let back = value
        .to_ref::<Leaf>()
        .expect("the value refers to a `Leaf`");
    assert_eq!(back.0, 7);
    drop(value);
    assert_eq!(back.0, 7);
    drop(back);
    assert_eq!(heap.accounted(), 0);

    assert!(Value::int32(7).to_ref::<Leaf>().is_none());
    assert!(Value::number(7.0).to_ref::<Leaf>().is_none());
    assert!(Value::UNDEFINED.to_ref::<Leaf>().is_none());
}
