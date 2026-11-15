//! Arrays keep dense elements out of their shape, and their `length` follows their indices.

use std::time::{Duration, Instant};

use luna_js::Runtime;
use luna_js::atom::{Atom, Name};
use luna_js::heap::Value;
use luna_js::object::{Descriptor, Flags, Object};

fn runtime() -> Runtime {
    let mut rt = Runtime::new();
    rt.new_realm();
    rt
}

fn ints(rt: &mut Runtime, values: &[i32]) -> Object {
    let elements = values.iter().map(|value| Value::int32(*value)).collect();
    rt.new_array(elements)
}

fn is_fast(rt: &Runtime, array: &Object) -> bool {
    rt.heap.get(array).fast_elements().is_some()
}

fn index(rt: &mut Runtime, index: f64) -> Name {
    rt.name(&format!("{index}"))
}

fn get(rt: &mut Runtime, array: &Object, at: f64) -> Option<i32> {
    let key = index(rt, at);
    let receiver = Value::from(array.clone());
    rt.get(array, key.atom(), &receiver).unwrap().as_int32()
}

fn set(rt: &mut Runtime, array: &Object, at: f64, value: i32) -> bool {
    let key = index(rt, at);
    let receiver = Value::from(array.clone());
    rt.set(array, &key, Value::int32(value), &receiver).unwrap()
}

fn set_length(rt: &mut Runtime, array: &Object, length: f64) -> bool {
    let receiver = Value::from(array.clone());
    let length = Value::number(length);
    rt.set(array, &Name::fixed(Atom::LENGTH), length, &receiver)
        .unwrap()
}

fn keys(rt: &mut Runtime, array: &Object) -> Vec<String> {
    let names = rt.own_property_keys(array).unwrap();
    names.iter().map(|name| rt.describe(name.atom())).collect()
}

#[test]
fn a_dense_array_stays_fast_and_a_hole_converts_it_to_ordinary_properties() {
    let mut rt = runtime();
    let array = ints(&mut rt, &[10, 11, 12]);
    let shape = rt.shape(&array);
    assert!(is_fast(&rt, &array));
    assert_eq!(rt.array_length(&array), 3);
    assert_eq!(keys(&mut rt, &array), ["0", "1", "2", "length"]);

    // Writing an element, appending one and shortening the array keep it dense.
    assert!(set(&mut rt, &array, 1.0, 21));
    assert!(set(&mut rt, &array, 3.0, 13));
    assert_eq!(rt.array_length(&array), 4);
    assert!(set_length(&mut rt, &array, 2.0));
    assert_eq!(
        (get(&mut rt, &array, 1.0), get(&mut rt, &array, 2.0)),
        (Some(21), None)
    );
    assert!(is_fast(&rt, &array));
    assert!(
        luna_js::heap::Ref::ptr_eq(&rt.shape(&array), &shape),
        "the elements are not in the shape"
    );
    let zero = index(&mut rt, 0.0);
    let own = rt.get_own_property(&array, zero.atom()).unwrap().unwrap();
    assert_eq!(
        (
            own.value.unwrap().as_int32(),
            own.writable,
            own.enumerable,
            own.configurable
        ),
        (Some(10), Some(true), Some(true), Some(true))
    );

    // An element past the end leaves a hole: the elements become ordinary properties.
    assert!(set(&mut rt, &array, 5.0, 15));
    assert!(!is_fast(&rt, &array));
    assert_eq!(rt.array_length(&array), 6);
    assert_eq!(keys(&mut rt, &array), ["0", "1", "5", "length"]);
    assert_eq!(
        (get(&mut rt, &array, 1.0), get(&mut rt, &array, 3.0)),
        (Some(21), None)
    );
    assert_eq!(get(&mut rt, &array, 5.0), Some(15));

    // So do a deleted element, which leaves the length as it was, and a longer length.
    let array = ints(&mut rt, &[1, 2, 3]);
    let two = index(&mut rt, 2.0);
    assert!(rt.delete(&array, two.atom()).unwrap());
    assert!(!is_fast(&rt, &array));
    assert_eq!(rt.array_length(&array), 3);
    assert_eq!(keys(&mut rt, &array), ["0", "1", "length"]);
    let array = ints(&mut rt, &[1]);
    assert!(set_length(&mut rt, &array, 4.0));
    assert!(!is_fast(&rt, &array));
    assert_eq!(keys(&mut rt, &array), ["0", "length"]);

    // An array that is no longer extensible is ordinary too, and takes no new element.
    let array = ints(&mut rt, &[1]);
    assert!(rt.prevent_extensions(&array).unwrap());
    assert!(!is_fast(&rt, &array));
    assert!(!set(&mut rt, &array, 1.0, 2));
    assert_eq!(rt.array_length(&array), 1);
}

#[test]
fn setting_length_shorter_deletes_elements_and_stops_at_a_non_configurable_one() {
    let mut rt = runtime();
    let array = ints(&mut rt, &[0, 1, 2, 3, 4, 5]);
    let fixed = Descriptor {
        configurable: Some(false),
        ..Descriptor::default()
    };
    let two = index(&mut rt, 2.0);
    assert!(rt.define_own_property(&array, &two, &fixed).unwrap());

    assert!(!set_length(&mut rt, &array, 1.0), "element 2 cannot go");
    assert_eq!(rt.array_length(&array), 3);
    assert_eq!(keys(&mut rt, &array), ["0", "1", "2", "length"]);
    assert_eq!(get(&mut rt, &array, 2.0), Some(2));

    // A length that is not an integer below 2^32 is refused with a RangeError.
    for length in [-1.0, 1.5, 4_294_967_296.0, f64::NAN] {
        let descriptor = Descriptor {
            value: Some(Value::number(length)),
            ..Descriptor::default()
        };
        let thrown = rt.define_own_property(&array, &Name::fixed(Atom::LENGTH), &descriptor);
        let thrown = thrown.unwrap_err().value.to_ref().unwrap();
        let proto = rt.get_prototype_of(&thrown).unwrap().to_ref().unwrap();
        let name = rt.get(&proto, Atom::NAME, &thrown.clone().into()).unwrap();
        assert_eq!(
            format!(
                "{:?}",
                luna_js::string::JsString::from_value(&name).unwrap()
            ),
            "\"RangeError\""
        );
    }
    assert_eq!(rt.array_length(&array), 3);

    // A sparse array deletes what it has above the new length, however long it was.
    let sparse = ints(&mut rt, &[7]);
    assert!(set(&mut rt, &sparse, 4_000_000_000.0, 8));
    assert_eq!(rt.array_length(&sparse), 4_000_000_001);
    assert!(set_length(&mut rt, &sparse, 1.0));
    assert_eq!(keys(&mut rt, &sparse), ["0", "length"]);

    // A length made read-only while it is set shorter is both.
    let array = ints(&mut rt, &[0, 1, 2]);
    let short_and_fixed = Descriptor {
        value: Some(Value::int32(1)),
        writable: Some(false),
        ..Descriptor::default()
    };
    let length = Name::fixed(Atom::LENGTH);
    assert!(
        rt.define_own_property(&array, &length, &short_and_fixed)
            .unwrap()
    );
    assert_eq!(keys(&mut rt, &array), ["0", "length"]);
    assert!(!set_length(&mut rt, &array, 0.0));
    assert!(
        !set(&mut rt, &array, 1.0, 1),
        "no element past a read-only length"
    );
    assert!(
        set(&mut rt, &array, 0.0, 9),
        "but the ones below it are written"
    );
    assert_eq!(rt.array_length(&array), 1);
}

#[test]
fn an_accessor_or_a_non_writable_element_converts_a_fast_array() {
    let mut rt = runtime();
    let zero = index(&mut rt, 0.0);

    let array = ints(&mut rt, &[1, 2]);
    let accessor = Descriptor {
        get: Some(Value::UNDEFINED),
        ..Descriptor::default()
    };
    assert!(rt.define_own_property(&array, &zero, &accessor).unwrap());
    assert!(!is_fast(&rt, &array));
    assert_eq!(
        (get(&mut rt, &array, 0.0), get(&mut rt, &array, 1.0)),
        (None, Some(2))
    );
    assert_eq!(rt.array_length(&array), 2);

    let array = ints(&mut rt, &[1, 2]);
    let read_only = Descriptor {
        writable: Some(false),
        ..Descriptor::default()
    };
    assert!(rt.define_own_property(&array, &zero, &read_only).unwrap());
    assert!(!is_fast(&rt, &array));
    assert!(!set(&mut rt, &array, 0.0, 5));
    assert_eq!(get(&mut rt, &array, 0.0), Some(1));

    // An element appended with other attributes than an assignment gives converts it too.
    let array = ints(&mut rt, &[1]);
    let hidden = Descriptor::data(Value::int32(2), Flags::WRITABLE.with(Flags::CONFIGURABLE));
    let one = index(&mut rt, 1.0);
    assert!(rt.define_own_property(&array, &one, &hidden).unwrap());
    assert!(!is_fast(&rt, &array));
    assert_eq!(rt.array_length(&array), 2);

    // Redefining an element as it is leaves the array fast.
    let array = ints(&mut rt, &[1]);
    let same = Descriptor::data(Value::int32(3), Flags::ALL);
    assert!(rt.define_own_property(&array, &zero, &same).unwrap());
    assert!(is_fast(&rt, &array));
    assert_eq!(get(&mut rt, &array, 0.0), Some(3));
}

#[test]
fn array_indices_are_integer_atoms_below_2_32_minus_1() {
    let mut rt = runtime();
    let array = ints(&mut rt, &[]);

    // Below 2^31 an index is its own atom; up to 2^32 - 2 it is still an index.
    assert_eq!(
        index(&mut rt, 2_147_483_647.0).atom().index(),
        Some(2_147_483_647)
    );
    assert_eq!(index(&mut rt, 2_147_483_648.0).atom().index(), None);
    assert!(set(&mut rt, &array, 2_147_483_647.0, 1));
    assert_eq!(rt.array_length(&array), 2_147_483_648);
    assert!(set(&mut rt, &array, 2_147_483_648.0, 2));
    assert_eq!(rt.array_length(&array), 2_147_483_649);
    assert!(set(&mut rt, &array, 4_294_967_294.0, 3));
    assert_eq!(rt.array_length(&array), 4_294_967_295);

    // 2^32 - 1 and what is not an integer's text are plain keys: the length stays.
    assert!(set(&mut rt, &array, 4_294_967_295.0, 4));
    let plain = [rt.name("01"), rt.name("-0"), rt.name("1.5")];
    for key in &plain {
        let receiver = Value::from(array.clone());
        assert!(rt.set(&array, key, Value::int32(5), &receiver).unwrap());
    }
    assert_eq!(rt.array_length(&array), 4_294_967_295);
    assert_eq!(
        keys(&mut rt, &array),
        [
            "2147483647",
            "2147483648",
            "4294967294",
            "length",
            "4294967295",
            "01",
            "-0",
            "1.5"
        ]
    );
    assert_eq!(get(&mut rt, &array, 4_294_967_294.0), Some(3));

    // Shortening the array takes the indices and leaves the plain keys.
    assert!(set_length(&mut rt, &array, 0.0));
    assert_eq!(
        keys(&mut rt, &array),
        ["length", "4294967295", "01", "-0", "1.5"]
    );
}

#[test]
fn setting_length_shorter_takes_time_in_proportion_to_the_elements_that_go() {
    // How long an array of `count` elements kept as ordinary properties takes to empty.
    let empty = |count: i32| {
        let mut rt = runtime();
        let array = ints(&mut rt, &(0..count).collect::<Vec<_>>());
        let hidden = Descriptor {
            enumerable: Some(false),
            ..Descriptor::default()
        };
        let first = index(&mut rt, 0.0);
        assert!(rt.define_own_property(&array, &first, &hidden).unwrap());
        assert!(!is_fast(&rt, &array));
        let started = Instant::now();
        assert!(set_length(&mut rt, &array, 0.0));
        let taken = started.elapsed();
        assert_eq!(keys(&mut rt, &array), ["length"]);
        taken
    };
    // Four times the elements take about four times as long when they go in one pass, and
    // sixteen times when each one moves all that are left.
    let elements = if cfg!(miri) { 250 } else { 12_500 };
    let (few, many) = (empty(elements), empty(4 * elements));
    let bound = 10 * few.max(Duration::from_millis(5));
    assert!(
        many < bound,
        "{elements} in {few:?}, four times as many in {many:?}"
    );

    // Above an element that cannot be deleted, the others still go, in one pass or not.
    let mut rt = runtime();
    let array = ints(&mut rt, &(0..1000).collect::<Vec<_>>());
    let fixed = Descriptor {
        configurable: Some(false),
        ..Descriptor::default()
    };
    let (kept, lower) = (index(&mut rt, 500.0), index(&mut rt, 20.0));
    assert!(rt.define_own_property(&array, &kept, &fixed).unwrap());
    assert!(rt.define_own_property(&array, &lower, &fixed).unwrap());
    assert!(!set_length(&mut rt, &array, 10.0));
    assert_eq!(rt.array_length(&array), 501);
    assert_eq!(keys(&mut rt, &array).len(), 502);
    assert_eq!(
        (get(&mut rt, &array, 500.0), get(&mut rt, &array, 499.0)),
        (Some(500), Some(499))
    );
    assert_eq!(get(&mut rt, &array, 501.0), None);
}
