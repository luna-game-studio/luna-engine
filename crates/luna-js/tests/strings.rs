//! Strings are arrays of UTF-16 code units, stored a byte each when every unit fits one, and
//! atoms are 32-bit names for the strings and symbols that are property keys.

use luna_js::atom::{Atom, AtomTable, Key};
use luna_js::heap::{Heap, Kind, Value};
use luna_js::string::{JsString, StringBuilder};

/// A string cell's size in the 64-bit layout, before its code units.
const HEADER: u64 = 64;

fn units(string: &JsString) -> Vec<u16> {
    string.units().collect()
}

#[test]
fn a_string_of_latin_1_code_units_is_stored_one_byte_each_and_a_wider_one_two() {
    let mut heap = Heap::new();
    let latin = JsString::from_str(&mut heap, "héllo ÿ");
    assert!(latin.is_latin1());
    assert_eq!(latin.len(), 7);
    assert_eq!(heap.accounted(), HEADER + 7);
    assert_eq!(units(&latin), [0x68, 0xE9, 0x6C, 0x6C, 0x6F, 0x20, 0xFF]);

    let wide = JsString::from_str(&mut heap, "h€llo");
    assert!(!wide.is_latin1());
    assert_eq!(wide.len(), 5);
    assert_eq!(heap.accounted(), HEADER + 7 + HEADER + 2 * 5);
    assert_eq!(units(&wide), [0x68, 0x20AC, 0x6C, 0x6C, 0x6F]);

    // Any code unit is read by its index, in either storage.
    assert_eq!(
        (latin.unit(1), latin.unit(6), latin.unit(7)),
        (Some(0xE9), Some(0xFF), None)
    );
    assert_eq!(
        (wide.unit(0), wide.unit(1), wide.unit(5)),
        (Some(0x68), Some(0x20AC), None)
    );
    drop((latin, wide));
    assert_eq!(heap.accounted(), 0);

    // The storage follows the units, not where they come from: UTF-16 input whose units all
    // fit a byte is stored a byte each, and one unit above 255 makes the string wide.
    let narrow = JsString::from_utf16(&mut heap, &[0x68, 0xE9, 0xFF]);
    assert!(narrow.is_latin1());
    assert_eq!(heap.accounted(), HEADER + 3);
    assert_eq!(narrow, JsString::from_str(&mut heap, "héÿ"));
    assert!(!JsString::from_utf16(&mut heap, &[0x68, 0x100]).is_latin1());
    // A character outside the basic plane is two units.
    let astral = JsString::from_str(&mut heap, "a😀");
    assert_eq!(units(&astral), [0x61, 0xD83D, 0xDE00]);
    let empty = JsString::from_str(&mut heap, "");
    assert!(empty.is_empty() && empty.is_latin1());

    // A string is a value, of the string kind, and comes back out of it.
    let value = Value::from(astral.clone());
    assert_eq!(value.kind(), Some(Kind::String));
    assert_eq!(JsString::from_value(&value), Some(astral));
    assert_eq!(JsString::from_value(&Value::int32(1)), None);
}

#[test]
fn strings_compare_by_utf16_code_units() {
    let mut heap = Heap::new();
    let mut s = |text: &str| JsString::from_str(&mut heap, text);
    // U+FF5E is above every surrogate, so it sorts after U+1F600 (D83D DE00), which by code
    // point comes later. Storage does not matter: "é" is a byte and "€" two.
    let ordered = ["", "Z", "a", "ab", "b", "é", "ā", "€", "😀", "～"];
    let strings: Vec<JsString> = ordered.iter().map(|text| s(text)).collect();
    for (i, low) in strings.iter().enumerate() {
        for (j, high) in strings.iter().enumerate() {
            assert_eq!(
                low.cmp(high),
                i.cmp(&j),
                "{:?} and {:?}",
                ordered[i],
                ordered[j]
            );
            assert_eq!(low == high, i == j);
        }
    }
    let mut sorted = strings.clone();
    sorted.reverse();
    sorted.sort();
    assert_eq!(sorted, strings);

    // Equal units are equal strings with equal hashes, whatever made them.
    let built = JsString::from_utf16(&mut heap, &[0xD83D, 0xDE00]);
    assert_eq!(built, strings[8]);
    assert_eq!(built.hash(), strings[8].hash());
    assert_ne!(strings[2].hash(), strings[4].hash());
}

#[test]
fn lone_surrogates_are_kept() {
    let mut heap = Heap::new();
    for lone in [
        &[0x61, 0xD800, 0x62][..],
        &[0xDC00],
        &[0xDC00, 0xD800],
        &[0xD83D, 0xD83D, 0xDE00],
    ] {
        let string = JsString::from_utf16(&mut heap, lone);
        assert_eq!(units(&string), lone);
        assert_eq!(string.len(), lone.len());
    }
    // A lone surrogate is itself, not the replacement character.
    let lone = JsString::from_utf16(&mut heap, &[0x61, 0xD800, 0x62]);
    assert_ne!(lone, JsString::from_str(&mut heap, "a\u{FFFD}b"));
    // And two halves that arrive one at a time are the character.
    let mut builder = StringBuilder::new();
    builder.push(0xD83D);
    builder.push(0xDE00);
    assert_eq!(
        builder.finish(&mut heap),
        JsString::from_str(&mut heap, "😀")
    );
}

#[test]
fn a_builder_widens_once_a_unit_above_255_arrives() {
    let mut heap = Heap::new();
    let mut builder = StringBuilder::new();
    builder.push(0x61);
    builder.push(0xFF);
    assert!(builder.is_latin1());
    builder.push(0x100);
    assert!(!builder.is_latin1());
    builder.push(0x62);
    assert!(!builder.is_latin1());
    let string = builder.finish(&mut heap);
    assert_eq!(units(&string), [0x61, 0xFF, 0x100, 0x62]);
    assert!(!string.is_latin1());
    assert_eq!(heap.accounted(), HEADER + 2 * 4);
    drop(string);

    // Text and strings are appended the same way: a builder stays narrow while they are.
    let narrow = JsString::from_str(&mut heap, "più");
    let wide = JsString::from_str(&mut heap, "…");
    let mut builder = StringBuilder::new();
    builder.push_str("né ");
    builder.push_string(&narrow);
    assert!(builder.is_latin1());
    let so_far = builder.len();
    builder.push_string(&wide);
    assert!(!builder.is_latin1());
    builder.push_str(" ok");
    assert_eq!((so_far, builder.len()), (6, 10));
    let string = builder.finish(&mut heap);
    assert_eq!(string, JsString::from_str(&mut heap, "né più… ok"));

    let mut builder = StringBuilder::new();
    builder.push_str("abc");
    let string = builder.finish(&mut heap);
    assert!(string.is_latin1());
    assert_eq!(units(&string), [0x61, 0x62, 0x63]);
}

#[test]
fn integer_keys_below_2_31_are_immediate_atoms_and_others_are_interned_once() {
    let mut heap = Heap::new();
    let mut atoms = AtomTable::new(&mut heap);
    let predefined = heap.accounted();

    // The canonical text of an integer below 2^31 is the integer itself: no entry, no string.
    for (text, index) in [
        ("0", 0),
        ("7", 7),
        ("42", 42),
        ("2147483647", 2_147_483_647),
    ] {
        let atom = atoms.intern(&JsString::from_str(&mut heap, text)).atom();
        assert_eq!(atom.index(), Some(index), "{text}");
        assert_eq!(Atom::from_index(index), Some(atom));
        assert_eq!(
            atom.id(),
            index | 1 << 31,
            "an integer atom has the top bit set"
        );
        assert!(matches!(atoms.key(atom), Key::Index(i) if i == index));
    }
    assert_eq!(Atom::from_index(2_147_483_648), None);
    assert_eq!(heap.accounted(), predefined);

    // Anything else is a name in the table: 2^31 and above, and text that is not how an
    // integer is written.
    let names = [
        "2147483648",
        "4294967295",
        "99999999999",
        "01",
        "-1",
        "+1",
        "1.0",
        "1e3",
        " 1",
        "٣",
        "x",
        "héllo",
        "h€llo",
    ];
    let (mut seen, mut held) = (Vec::new(), Vec::new());
    for text in names {
        let string = JsString::from_str(&mut heap, text);
        let atom = atoms.intern(&string);
        assert_eq!(atom.atom().index(), None, "{text}");
        let atom = atom.atom();
        assert!(atom.id() < 1 << 31);
        assert!(matches!(atoms.key(atom), Key::String(name) if *name == string));
        assert!(!seen.contains(&atom), "{text} has an atom of its own");
        seen.push(atom);
        // What the table gives holds the string, so the atom lives as long as it.
        held.push(string);
    }
    // Interned once: an equal string made anew has the same atom, and adds nothing.
    let interned = heap.accounted();
    for (text, atom) in names.iter().zip(&seen) {
        let again = JsString::from_utf16(&mut heap, &text.encode_utf16().collect::<Vec<_>>());
        assert_eq!(atoms.intern(&again), *atom, "{text}");
    }
    assert_eq!(heap.accounted(), interned);
}

#[test]
fn well_known_atoms_are_predefined_with_fixed_ids() {
    let mut heap = Heap::new();
    let mut atoms = AtomTable::new(&mut heap);
    let names = [
        (Atom::EMPTY, 0, ""),
        (Atom::LENGTH, 1, "length"),
        (Atom::NAME, 2, "name"),
        (Atom::PROTOTYPE, 3, "prototype"),
        (Atom::CONSTRUCTOR, 4, "constructor"),
        (Atom::VALUE, 5, "value"),
        (Atom::WRITABLE, 6, "writable"),
        (Atom::ENUMERABLE, 7, "enumerable"),
        (Atom::CONFIGURABLE, 8, "configurable"),
        (Atom::GET, 9, "get"),
        (Atom::SET, 10, "set"),
        (Atom::TO_STRING, 11, "toString"),
        (Atom::VALUE_OF, 12, "valueOf"),
        (Atom::MESSAGE, 13, "message"),
        (Atom::DEFAULT, 27, "default"),
        (Atom::NUMBER, 28, "number"),
        (Atom::STRING, 29, "string"),
        (Atom::UNDEFINED, 30, "undefined"),
        (Atom::OBJECT, 31, "object"),
        (Atom::FUNCTION, 32, "function"),
        (Atom::BOOLEAN, 33, "boolean"),
        (Atom::SYMBOL, 34, "symbol"),
        (Atom::BIGINT, 35, "bigint"),
        (Atom::NULL, 36, "null"),
        (Atom::TRUE, 37, "true"),
        (Atom::FALSE, 38, "false"),
        (Atom::NAN, 39, "NaN"),
        (Atom::INFINITY, 40, "Infinity"),
        (Atom::ARGUMENTS, 41, "arguments"),
        (Atom::CALLEE, 42, "callee"),
        (Atom::STACK, 43, "stack"),
        (Atom::CAUSE, 44, "cause"),
        (Atom::ERRORS, 45, "errors"),
    ];
    for (atom, id, text) in names {
        assert_eq!(atom.id(), id, "{text}");
        let string = JsString::from_str(&mut heap, text);
        assert!(matches!(atoms.key(atom), Key::String(name) if *name == string));
        assert_eq!(atoms.intern(&string), atom, "{text}");
    }
    let symbols = [
        (Atom::SYMBOL_ASYNC_ITERATOR, 14, "Symbol.asyncIterator"),
        (Atom::SYMBOL_HAS_INSTANCE, 15, "Symbol.hasInstance"),
        (
            Atom::SYMBOL_IS_CONCAT_SPREADABLE,
            16,
            "Symbol.isConcatSpreadable",
        ),
        (Atom::SYMBOL_ITERATOR, 17, "Symbol.iterator"),
        (Atom::SYMBOL_MATCH, 18, "Symbol.match"),
        (Atom::SYMBOL_MATCH_ALL, 19, "Symbol.matchAll"),
        (Atom::SYMBOL_REPLACE, 20, "Symbol.replace"),
        (Atom::SYMBOL_SEARCH, 21, "Symbol.search"),
        (Atom::SYMBOL_SPECIES, 22, "Symbol.species"),
        (Atom::SYMBOL_SPLIT, 23, "Symbol.split"),
        (Atom::SYMBOL_TO_PRIMITIVE, 24, "Symbol.toPrimitive"),
        (Atom::SYMBOL_TO_STRING_TAG, 25, "Symbol.toStringTag"),
        (Atom::SYMBOL_UNSCOPABLES, 26, "Symbol.unscopables"),
    ];
    for (atom, id, text) in symbols {
        assert_eq!(atom.id(), id, "{text}");
        let description = JsString::from_str(&mut heap, text);
        assert!(matches!(atoms.key(atom), Key::Symbol(Some(name)) if *name == description));
    }

    // The first name a table is given takes the id after them, in every table; a string
    // that reads as a symbol's description is a name like any other.
    let first = atoms.intern(&JsString::from_str(&mut heap, "Symbol.iterator"));
    assert_eq!(first.atom().id(), 46);
    assert_ne!(first, Atom::SYMBOL_ITERATOR);
    let mut other = AtomTable::new(&mut heap);
    assert_eq!(
        other
            .intern(&JsString::from_str(&mut heap, "anything"))
            .atom()
            .id(),
        46
    );

    // A symbol is an atom of its own each time, with the description it was given or none.
    let description = JsString::from_str(&mut heap, "mine");
    let (one, two) = (
        atoms.symbol(&mut heap, Some(description.clone())).name(),
        atoms.symbol(&mut heap, Some(description.clone())).name(),
    );
    assert_ne!(one, two);
    assert_ne!(one, atoms.intern(&description));
    assert!(matches!(atoms.key(two.atom()), Key::Symbol(Some(name)) if *name == description));
    let bare = atoms.symbol(&mut heap, None).name();
    assert!(matches!(atoms.key(bare.atom()), Key::Symbol(None)));
}

/// Runs `source` and returns what it printed; fails on an exception.
fn printed(source: &str) -> String {
    let mut host = luna_js::testing::Host::new();
    if let Err(thrown) = host.run("test.js", source) {
        panic!("{}", host.describe(&thrown));
    }
    host.take_output()
}

#[test]
fn a_string_object_has_its_code_units_and_length_as_read_only_own_properties() {
    // Expected output as Node 24 prints it.
    let source = r#"
        print(Object.keys('ab').join(), Object.getOwnPropertyNames('ab').join());
        var a = Object.assign({}, 'ab'); print(Object.keys(a).join(), a[0], a[1]);
        print(Object.values('xy').join());
        var ks = []; for (var k in 'ab') ks.push(k); print(ks.join());
        try { Object.create({}, 'hello'); print('no throw'); } catch (e) { print(e instanceof TypeError); }
        var s = new String('ab'); s[5] = 1; s.x = 2; s[2] = 3;
        print(Object.getOwnPropertyNames(s).join());
        var d = Object.getOwnPropertyDescriptor(s, '0'); print(d.value, d.writable, d.enumerable, d.configurable);
        var l = Object.getOwnPropertyDescriptor(s, 'length'); print(l.value, l.writable, l.enumerable, l.configurable);
        print(delete s[0], delete s[2], s[0], s[2], s.length, 1 in s, '1' in s, 2 in s);
        s[0] = 'z'; print(s[0]);
        function define(o, k, d) { try { Object.defineProperty(o, k, d); return true; } catch (e) { return e.constructor.name; } }
        print(define(s, '0', {value: 'a'}), define(s, '0', {value: 'q'}), define(s, '1', {enumerable: false}));
        print(Object.isFrozen(Object.freeze(new String('xy'))), Object.isSealed(new String('')));
        print(String.prototype.length, String.prototype.hasOwnProperty('length'));
        (function () { 'use strict'; try { s[1] = 'q'; } catch (e) { print(e.constructor.name); } try { 'ab'[0] = 'q'; } catch (e) { print(e.constructor.name); } })();
        print(s.hasOwnProperty('1'), s.hasOwnProperty('2'), s.propertyIsEnumerable('0'), s.propertyIsEnumerable('length'));
        var e = Object('😀'); print(Object.keys(e).length, e[0] === '\ud83d', e[-1], e['01'], e[1.5]);
    "#;
    assert_eq!(
        printed(source),
        "0,1 0,1,length\n0,1 a b\nx,y\n0,1\ntrue\n0,1,2,5,length,x\na false true false\n\
         2 false false false\nfalse true a undefined 2 true true false\na\n\
         true TypeError TypeError\ntrue false\n0 true\nTypeError\nTypeError\n\
         true false true false\n2 true undefined undefined undefined\n"
    );
}
