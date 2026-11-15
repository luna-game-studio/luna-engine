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

#[test]
fn index_methods_read_code_units_and_code_points_at_surrogate_edges() {
    // Expected output as Node 24 prints it.
    let source = r#"
        var s = 'a😀b\ud800c\udc00';
        function codes(f) { var out = []; for (var i = -2; i <= s.length + 1; i++) out.push(f(i)); return out.join(); }
        print(s.length);
        print(codes(function (i) { var c = s.at(i); return c === undefined ? 'u' : c.charCodeAt(0).toString(16); }));
        print(codes(function (i) { var c = s.charAt(i); return c === '' ? 'e' : c.charCodeAt(0).toString(16); }));
        print(codes(function (i) { return s.charCodeAt(i); }));
        print(codes(function (i) { var c = s.codePointAt(i); return c === undefined ? 'u' : c.toString(16); }));
        print(s.at(), s.at(NaN), s.at(-0), s.at(1.9).charCodeAt(0), s.at(-1.5).charCodeAt(0), s.at(Infinity), s.at(-Infinity));
        print(s.charAt(), s.charAt(-0.5), s.charAt(Infinity) === '', s.charCodeAt(), s.charCodeAt(1.5), s.charCodeAt(-1));
        print(s.codePointAt(), s.codePointAt('1'), s.codePointAt(2), s.codePointAt(5), s.codePointAt(6), s.codePointAt(-1));
        print('\ud83d'.codePointAt(0), '\ude00\ud83d'.codePointAt(0), ''.at(0), ''.charAt(0) === '', ''.charCodeAt(0));
    "#;
    let expected = r#"7
63,dc00,61,d83d,de00,62,d800,63,dc00,u,u
e,e,61,d83d,de00,62,d800,63,dc00,e,e
NaN,NaN,97,55357,56832,98,55296,99,56320,NaN,NaN
u,u,61,1f600,de00,62,d800,63,dc00,u,u
a a a 55357 56320 undefined undefined
a a true 97 55357 NaN
97 128512 56832 99 56320 undefined
55357 56832 undefined true NaN
"#;
    assert_eq!(printed(source), expected);
}

#[test]
fn is_well_formed_and_to_well_formed_replace_lone_surrogates_only() {
    // Expected output as Node 24 prints it.
    let source = r#"
        var cases = ['', 'abc', 'a😀', '\ud800', '\udc00', 'a\ud800b', '\udc00\ud800', '\ud800𐀀', 'x\udfff', '😀\ud83d'];
        for (var i = 0; i < cases.length; i++) {
          var w = cases[i].toWellFormed(), out = [];
          for (var j = 0; j < w.length; j++) out.push(w.charCodeAt(j).toString(16));
          print(i, cases[i].isWellFormed(), w.isWellFormed(), w.length === cases[i].length, out.join(' '));
        }
        print(String.prototype.isWellFormed.call(12), String.prototype.toWellFormed.call(true));
    "#;
    let expected = r#"0 true true true 
1 true true true 61 62 63
2 true true true 61 d83d de00
3 false true true fffd
4 false true true fffd
5 false true true 61 fffd 62
6 false true true fffd fffd
7 false true true fffd d800 dc00
8 false true true 78 fffd
9 false true true d83d de00 fffd
true true
"#;
    assert_eq!(printed(source), expected);
}

#[test]
fn from_char_code_and_from_code_point_build_every_plane() {
    // Expected output as Node 24 prints it.
    let source = r#"
        function hex(s) { var out = []; for (var j = 0; j < s.length; j++) out.push(s.charCodeAt(j).toString(16)); return out.join(' '); }
        print(String.fromCharCode(), String.fromCharCode.length, String.fromCodePoint.length);
        print(hex(String.fromCharCode(65, 0x10041, -1, 65.9, '66', 0xd83d, 0xde00, NaN, Infinity, 0x1ffff)));
        print(hex(String.fromCodePoint(0, 65, 0xff, 0x100, 0xffff, 0x10000, 0x1f600, 0x10ffff, 0xd800, '0x41')));
        var planes = []; for (var p = 0; p <= 16; p++) { var t = String.fromCodePoint(p * 0x10000 + 0x1234); planes.push(t.length + ':' + t.codePointAt(0).toString(16)); } print(planes.join());
        var bad = [0x110000, -1, 1.5, NaN, Infinity, '1e10', undefined];
        var r = []; for (var b = 0; b < bad.length; b++) { try { String.fromCodePoint(bad[b]); r.push('ok'); } catch (e) { r.push(e.constructor.name); } } print(r.join());
        try { String.fromCodePoint(Symbol()); } catch (e) { print(e.constructor.name); }
        print(String.fromCharCode(0x68, 0xe9) === 'hé', String.fromCodePoint() === '');
    "#;
    let expected = r#" 1 1
41 41 ffff 41 42 d83d de00 0 0 ffff
0 41 ff 100 ffff d800 dc00 d83d de00 dbff dfff d800 41
1:1234,2:11234,2:21234,2:31234,2:41234,2:51234,2:61234,2:71234,2:81234,2:91234,2:a1234,2:b1234,2:c1234,2:d1234,2:e1234,2:f1234,2:101234
RangeError,RangeError,RangeError,RangeError,RangeError,RangeError,RangeError
TypeError
true true
"#;
    assert_eq!(printed(source), expected);
}

#[test]
fn string_raw_reads_the_template_s_raw_strings() {
    // Expected output as Node 24 prints it.
    let source = r#"
        print(String.raw({ raw: ['a', 'b', 'c'] }, 1, 2, 3, 4), String.raw({ raw: 'xyz' }, '-', '+'));
        print(String.raw({ raw: { length: 2, 0: 'p', 1: 'q' } }, 9), String.raw({ raw: { length: 0 } }, 1) === '', String.raw({ raw: { length: -5 } }) === '');
        print(String.raw({ raw: [] }) === '', String.raw({ raw: ['only'] }, 1, 2), String.raw.length);
        try { String.raw({}); } catch (e) { print(e.constructor.name); }
        try { String.raw(); } catch (e) { print(e.constructor.name); }
    "#;
    let expected = r#"a1b2c x-y+z
p9q true true
true only 1
TypeError
TypeError
"#;
    assert_eq!(printed(source), expected);
}

#[test]
fn repeat_and_pad_reject_lengths_past_the_maximum_string_length_with_range_error() {
    // Expected output as Node 24 prints it.
    let source = r#"
        function t(f) { try { var r = f(); return typeof r === 'string' ? r.length + ':' + r.slice(0, 12) : r; } catch (e) { return e.constructor.name; } }
        print(t(function () { return 'ab'.repeat(3); }), t(function () { return 'ab'.repeat(0); }), t(function () { return ''.repeat(1e9); }), t(function () { return 'x'.repeat(2.9); }));
        print(t(function () { return 'ab'.repeat(-1); }), t(function () { return 'ab'.repeat(Infinity); }), t(function () { return ''.repeat(Infinity); }), t(function () { return 'ab'.repeat(NaN); }));
        print(t(function () { return 'ab'.repeat(2 ** 29); }), t(function () { return 'a'.repeat(2 ** 30); }), t(function () { return 'abcd'.repeat(2 ** 28); }));
        print(t(function () { return 'ab'.padStart(7, 'xyz'); }), t(function () { return 'ab'.padEnd(7, 'xyz'); }), t(function () { return 'ab'.padStart(1); }), t(function () { return 'ab'.padEnd(5); }) + '|');
        print(t(function () { return 'ab'.padStart(10, ''); }), t(function () { return 'ab'.padEnd(-3, 'x'); }), t(function () { return 'ab'.padStart(5, 7); }), t(function () { return 'é'.padEnd(4, '€'); }));
        print(t(function () { return 'ab'.padStart(2 ** 30, 'x'); }), t(function () { return 'ab'.padEnd(Infinity, 'x'); }), t(function () { return 'ab'.padEnd(Infinity, ''); }));
    "#;
    let expected = r#"6:ababab 0: 0: 2:xx
RangeError RangeError RangeError 0:
RangeError RangeError RangeError
7:xyzxyab 7:abxyzxy 2:ab 5:ab   |
2:ab 2:ab 5:777ab 4:é€€€
RangeError RangeError 2:ab
"#;
    assert_eq!(printed(source), expected);
}

#[test]
fn trim_removes_every_white_space_and_line_terminator_ecma_262_lists() {
    // Expected output as Node 24 prints it.
    let source = r#"
        var ws = '\u0009\u000a\u000b\u000c\u000d \u00a0\u1680\u2000\u2001\u2002\u2003\u2004\u2005\u2006\u2007\u2008\u2009\u200a\u2028\u2029\u202f\u205f\u3000\ufeff';
        var s = ws + 'a b' + ws;
        print(s.trim(), s.trim().length, s.trimStart().length, s.trimEnd().length, ws.trim() === '', ws.length);
        var not = '\u180e\u200b\u0085\u200c\ufffe'; print(not.trim().length, ('x' + not).trimStart().length);
        print(String.prototype.trimLeft === String.prototype.trimStart, String.prototype.trimRight === String.prototype.trimEnd, String.prototype.trimLeft.name, String.prototype.trimRight.name);
        print(String.prototype.trim.call(12), '[' + ' \n '.trimEnd() + ']');
    "#;
    let expected = r#"a b 3 28 28 true 25
5 6
true true trimStart trimEnd
12 []
"#;
    assert_eq!(printed(source), expected);
}

#[test]
fn encode_and_decode_uri_follow_the_reserved_sets_and_throw_uri_error_on_bad_sequences() {
    // Expected output as Node 24 prints it.
    let source = r#"
        var all = ''; for (var c = 0; c < 128; c++) all += String.fromCharCode(c);
        print(encodeURI(all));
        print(encodeURIComponent(all));
        print(encodeURI('é€😀߿ࠀ￿'), encodeURIComponent('😀'));
        print(decodeURI('%3B%2F%3F%3A%40%26%3D%2B%24%2C%23%41%62'), decodeURIComponent('%3B%2F%3F%3A%40%26%3D%2B%24%2C%23%41%62'));
        print(decodeURI('%C3%A9%E2%82%AC%F0%9F%98%80') === 'é€😀', decodeURIComponent('%c3%a9') === 'é', decodeURI('plain'), decodeURI('%25'));
        function t(f, x) { try { f(x); return 'ok'; } catch (e) { return e.constructor.name; } }
        var bad = ['%', '%a', '%zz', '%C3', '%C3%28', '%80', '%C0%80', '%E0%80%80', '%ED%A0%80', '%F4%90%80%80', '%F8%80%80%80%80', '%FF', '%C3%A'];
        var r = []; for (var i = 0; i < bad.length; i++) r.push(t(decodeURIComponent, bad[i])); print(r.join());
        print(t(encodeURI, '\ud800'), t(encodeURIComponent, '\udc00'), t(encodeURI, '\ud800x'), t(encodeURI, 'a😀'));
        print(encodeURI.length, decodeURIComponent.length, encodeURI.name);
        print(decodeURI(12), encodeURIComponent(undefined), encodeURI(null));
    "#;
    let expected = r#"%00%01%02%03%04%05%06%07%08%09%0A%0B%0C%0D%0E%0F%10%11%12%13%14%15%16%17%18%19%1A%1B%1C%1D%1E%1F%20!%22#$%25&'()*+,-./0123456789:;%3C=%3E?@ABCDEFGHIJKLMNOPQRSTUVWXYZ%5B%5C%5D%5E_%60abcdefghijklmnopqrstuvwxyz%7B%7C%7D~%7F
%00%01%02%03%04%05%06%07%08%09%0A%0B%0C%0D%0E%0F%10%11%12%13%14%15%16%17%18%19%1A%1B%1C%1D%1E%1F%20!%22%23%24%25%26'()*%2B%2C-.%2F0123456789%3A%3B%3C%3D%3E%3F%40ABCDEFGHIJKLMNOPQRSTUVWXYZ%5B%5C%5D%5E_%60abcdefghijklmnopqrstuvwxyz%7B%7C%7D~%7F
%C3%A9%E2%82%AC%F0%9F%98%80%DF%BF%E0%A0%80%EF%BF%BF %F0%9F%98%80
%3B%2F%3F%3A%40%26%3D%2B%24%2C%23Ab ;/?:@&=+$,#Ab
true true plain %
URIError,URIError,URIError,URIError,URIError,URIError,URIError,URIError,URIError,URIError,URIError,URIError,URIError
URIError URIError URIError ok
1 1 encodeURI
12 undefined null
"#;
    assert_eq!(printed(source), expected);
}

#[test]
fn escape_and_unescape_round_trip_latin1_and_percent_u_forms() {
    // Expected output as Node 24 prints it.
    let source = r#"
        var all = ''; for (var c = 0; c < 256; c++) all += String.fromCharCode(c);
        var e = escape(all); print(e);
        print(unescape(e) === all, escape('€😀Ā'), unescape('%u20AC%uD83D%uDE00%41%4a') === '€😀AJ');
        print(unescape('%'), unescape('%4'), unescape('%u12'), unescape('%u12G4'), unescape('%zz%u'), unescape('%%41'), unescape('%u0041%U0041'));
        print(escape.length, unescape.length, escape(), unescape(12), escape(null));
    "#;
    let expected = r#"%00%01%02%03%04%05%06%07%08%09%0A%0B%0C%0D%0E%0F%10%11%12%13%14%15%16%17%18%19%1A%1B%1C%1D%1E%1F%20%21%22%23%24%25%26%27%28%29*+%2C-./0123456789%3A%3B%3C%3D%3E%3F@ABCDEFGHIJKLMNOPQRSTUVWXYZ%5B%5C%5D%5E_%60abcdefghijklmnopqrstuvwxyz%7B%7C%7D%7E%7F%80%81%82%83%84%85%86%87%88%89%8A%8B%8C%8D%8E%8F%90%91%92%93%94%95%96%97%98%99%9A%9B%9C%9D%9E%9F%A0%A1%A2%A3%A4%A5%A6%A7%A8%A9%AA%AB%AC%AD%AE%AF%B0%B1%B2%B3%B4%B5%B6%B7%B8%B9%BA%BB%BC%BD%BE%BF%C0%C1%C2%C3%C4%C5%C6%C7%C8%C9%CA%CB%CC%CD%CE%CF%D0%D1%D2%D3%D4%D5%D6%D7%D8%D9%DA%DB%DC%DD%DE%DF%E0%E1%E2%E3%E4%E5%E6%E7%E8%E9%EA%EB%EC%ED%EE%EF%F0%F1%F2%F3%F4%F5%F6%F7%F8%F9%FA%FB%FC%FD%FE%FF
true %u20AC%uD83D%uDE00%u0100 true
% %4 %u12 %u12G4 %zz%u %A A%U0041
1 1 undefined 12 null
"#;
    assert_eq!(printed(source), expected);
}

#[test]
fn string_methods_called_on_null_or_undefined_throw_type_error() {
    // Expected output as Node 24 prints it.
    let source = r#"
        var names = ['at', 'charAt', 'charCodeAt', 'codePointAt', 'concat', 'endsWith', 'includes', 'indexOf', 'lastIndexOf', 'isWellFormed', 'toWellFormed', 'padEnd', 'padStart', 'repeat', 'slice', 'startsWith', 'substring', 'substr', 'trim', 'trimEnd', 'trimStart', 'anchor', 'big', 'blink', 'bold', 'fixed', 'fontcolor', 'fontsize', 'italics', 'link', 'small', 'strike', 'sub', 'sup'];
        var out = [];
        for (var i = 0; i < names.length; i++) {
          var f = String.prototype[names[i]], r = [];
          try { f.call(null); r.push('ok'); } catch (e) { r.push(e.constructor.name); }
          try { f.call(undefined); r.push('ok'); } catch (e) { r.push(e.constructor.name); }
          out.push(names[i] + ' ' + r.join());
        }
        print(out.join('; '));
        try { String.prototype[Symbol.iterator].call(null); } catch (e) { print(e.constructor.name); }
        try { String.prototype.toString.call({}); } catch (e) { print(e.constructor.name); }
        try { String.prototype.valueOf.call(1); } catch (e) { print(e.constructor.name); }
        print(String.prototype.indexOf.call(12345, 3), String.prototype.slice.call(true, 1), String.prototype.concat.call(1, 2, 3));
    "#;
    let expected = r#"at TypeError,TypeError; charAt TypeError,TypeError; charCodeAt TypeError,TypeError; codePointAt TypeError,TypeError; concat TypeError,TypeError; endsWith TypeError,TypeError; includes TypeError,TypeError; indexOf TypeError,TypeError; lastIndexOf TypeError,TypeError; isWellFormed TypeError,TypeError; toWellFormed TypeError,TypeError; padEnd TypeError,TypeError; padStart TypeError,TypeError; repeat TypeError,TypeError; slice TypeError,TypeError; startsWith TypeError,TypeError; substring TypeError,TypeError; substr TypeError,TypeError; trim TypeError,TypeError; trimEnd TypeError,TypeError; trimStart TypeError,TypeError; anchor TypeError,TypeError; big TypeError,TypeError; blink TypeError,TypeError; bold TypeError,TypeError; fixed TypeError,TypeError; fontcolor TypeError,TypeError; fontsize TypeError,TypeError; italics TypeError,TypeError; link TypeError,TypeError; small TypeError,TypeError; strike TypeError,TypeError; sub TypeError,TypeError; sup TypeError,TypeError
TypeError
TypeError
TypeError
2 rue 123
"#;
    assert_eq!(printed(source), expected);
}

#[test]
fn latin1_strings_stay_8_bit_until_a_wider_code_unit_is_added() {
    let mut host = luna_js::testing::Host::new();
    let source = "var narrow = 'abé'.repeat(3), padded = 'x'.padStart(5, 'ÿ'), joined = narrow.concat('!'),
        wide = joined + '€', cut = wide.slice(0, 4), part = wide.substring(10, 8), last = wide.at(-1),
        first = '€a'.charAt(1), codes = String.fromCharCode(0x41, 0xff), point = String.fromCodePoint(0x100),
        trimmed = ' \\u3000é '.trim(), formed = 'a\\ud800'.toWellFormed(), sub = '€xy'.substr(1),
        escaped = unescape('%u00e9%41'), decoded = decodeURIComponent('%C3%A9'), wider = unescape('%u0100');";
    host.run("test.js", source).unwrap();
    for (name, latin1, length) in [
        ("narrow", true, 9),
        ("padded", true, 5),
        ("joined", true, 10),
        ("wide", false, 11),
        ("cut", true, 4),
        ("part", true, 2),
        ("last", false, 1),
        ("first", true, 1),
        ("codes", true, 2),
        ("point", false, 1),
        ("trimmed", true, 1),
        ("formed", false, 2),
        ("sub", true, 2),
        ("escaped", true, 2),
        ("decoded", true, 1),
        ("wider", false, 1),
    ] {
        let (global, key) = (host.rt.global(), host.rt.name(name));
        let value = host.rt.get(&global, key.atom(), &global.clone().into());
        let string = JsString::from_value(&value.unwrap()).expect("a string");
        assert_eq!(
            (string.is_latin1(), string.len()),
            (latin1, length),
            "{name}"
        );
    }
}
