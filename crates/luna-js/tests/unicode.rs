//! Unicode: the generated tables and what reads them (categories, scripts, binary
//! properties, the classes of white space and identifiers), case conversion and
//! normalization.

use luna_js::unicode::{self, CharSet};

#[allow(dead_code)]
#[path = "../examples/unicode_gen.rs"]
mod unicode_gen;

fn utf16(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

#[test]
fn the_generated_tables_record_their_unicode_version_and_input_hashes() {
    let recorded = include_str!("../src/unicode/tables.toml");
    assert_eq!(unicode::UNICODE_VERSION, unicode_gen::VERSION);
    assert!(recorded.contains(&format!("unicode = \"{}\"", unicode::UNICODE_VERSION)));
    for name in unicode_gen::INPUTS.iter().chain(&unicode_gen::TEST_INPUTS) {
        let line = recorded
            .lines()
            .find(|line| line.starts_with(&format!("\"{name}\" = ")));
        let line = line.unwrap_or_else(|| panic!("{name} has no recorded hash"));
        let hash = line
            .split('"')
            .nth(3)
            .and_then(|value| value.strip_prefix("sha256:"));
        let hash = hash.unwrap_or_else(|| panic!("{name}'s hash is not a SHA-256"));
        assert!(
            hash.len() == 64 && hash.bytes().all(|byte| byte.is_ascii_hexdigit()),
            "{name}"
        );
    }
}

#[test]
#[ignore = "reads the Unicode Character Database from ~/.cache/luna/unicode"]
fn regenerating_the_tables_from_the_recorded_inputs_changes_no_byte() {
    let output = unicode_gen::generate(&unicode_gen::default_dir());
    assert!(
        output.tables_toml == include_str!("../src/unicode/tables.toml"),
        "tables.toml"
    );
    assert!(
        output.tables_rs == include_str!("../src/unicode/tables.rs"),
        "tables.rs"
    );
}

#[test]
#[ignore = "reads the emoji sequence files from ~/.cache/luna/unicode"]
fn the_sequence_property_tables_match_the_emoji_sequence_files() {
    use std::collections::{BTreeMap, BTreeSet};
    type Property = (BTreeSet<u32>, BTreeSet<Vec<u32>>);
    let dir = unicode_gen::default_dir();
    let mut expected: BTreeMap<String, Property> = BTreeMap::new();
    for file in ["emoji-sequences.txt", "emoji-zwj-sequences.txt"] {
        let text = std::fs::read_to_string(dir.join(file)).expect(file);
        for line in text.lines() {
            let line = line.split('#').next().unwrap();
            let fields: Vec<&str> = line.split(';').map(str::trim).collect();
            if fields.len() < 2 {
                continue;
            }
            let hex = |text: &str| u32::from_str_radix(text, 16).unwrap();
            for name in [fields[1], "RGI_Emoji"] {
                let (codes, strings) = expected.entry(name.to_string()).or_default();
                match fields[0].split_once("..") {
                    Some((first, last)) => codes.extend(hex(first)..=hex(last)),
                    None => {
                        let string: Vec<u32> = fields[0].split_whitespace().map(hex).collect();
                        match string[..] {
                            [code] => drop(codes.insert(code)),
                            _ => drop(strings.insert(string)),
                        }
                    }
                }
            }
        }
    }
    assert_eq!(expected.len(), 7, "{:?}", expected.keys());
    for (name, (codes, strings)) in &expected {
        let (set, found) = unicode::property_of_strings(name).expect(name);
        let found_codes: BTreeSet<u32> = set
            .ranges()
            .iter()
            .flat_map(|&(first, last)| first..=last)
            .collect();
        assert_eq!(&found_codes, codes, "{name}");
        assert_eq!(
            &found.into_iter().collect::<BTreeSet<_>>(),
            strings,
            "{name}"
        );
    }
    for name in ["Emoji", "rgi_emoji", "RGI_Emoji_Sequence", ""] {
        assert!(unicode::property_of_strings(name).is_none(), "{name}");
    }
}

#[test]
fn categories_scripts_and_binary_properties_are_found_by_every_name_they_have() {
    let category = |name: &str| unicode::general_category(name).expect(name);
    for name in [
        "Lu",
        "Uppercase_Letter",
        "L",
        "Letter",
        "LC",
        "Cased_Letter",
    ] {
        assert!(category(name).contains(u32::from('A')), "{name}");
        assert!(!category(name).contains(u32::from('1')), "{name}");
    }
    for name in ["Nd", "Decimal_Number", "digit", "N", "Number"] {
        assert!(category(name).contains(0x0660), "{name}");
    }
    // Unassigned code points are a category too, and a private-use plane is one long run.
    assert!(category("Cn").contains(0x0378) && category("Unassigned").contains(0x10FFFF));
    assert_eq!(
        category("Co").ranges(),
        [(0xE000, 0xF8FF), (0xF0000, 0xFFFFD), (0x100000, 0x10FFFD)]
    );
    assert_eq!(category("Cs").ranges(), [(0xD800, 0xDFFF)]);

    let script = |name: &str| unicode::script(name).expect(name);
    let extensions = |name: &str| unicode::script_extensions(name).expect(name);
    for name in ["Hiragana", "Hira"] {
        assert!(
            script(name).contains(0x3042) && !script(name).contains(0x30A2),
            "{name}"
        );
    }
    assert!(script("Inherited").contains(0x0300) && script("Qaai").contains(0x0300));
    assert!(script("Unknown").contains(0x0378) && script("Zzzz").contains(0x10FFFF));
    // U+30FC, the prolonged sound mark, is Common by script and Hiragana and Katakana by
    // extension, so it is not Common by extension.
    assert!(script("Common").contains(0x30FC) && !script("Hiragana").contains(0x30FC));
    assert!(extensions("Hiragana").contains(0x30FC) && extensions("Kana").contains(0x30FC));
    assert!(!extensions("Common").contains(0x30FC) && extensions("Common").contains(0x20));
    assert!(extensions("Hira").contains(0x3042));

    let property = |name: &str| unicode::binary_property(name).expect(name);
    for name in [
        "Alphabetic",
        "Alpha",
        "ID_Start",
        "IDS",
        "Any",
        "ASCII",
        "Assigned",
    ] {
        assert!(property(name).contains(u32::from('a')), "{name}");
    }
    assert!(property("Emoji").contains(0x1F600) && !property("Emoji").contains(u32::from('a')));
    assert!(property("White_Space").contains(0x2003) && property("space").contains(0x20));
    assert_eq!(property("Any").ranges(), [(0, 0x10FFFF)]);
    assert_eq!(property("ASCII").ranges(), [(0, 0x7F)]);
    assert!(!property("Assigned").contains(0x0378) && property("Assigned").contains(0xE000));
    assert_eq!(
        property("Regional_Indicator").ranges(),
        [(0x1F1E6, 0x1F1FF)]
    );

    // Names are exact: no other case, no loose matching, no property under a value's place.
    for name in ["lu", "Lowercase_letter", "Latin", "Alphabetic", ""] {
        assert_eq!(unicode::general_category(name), None, "{name}");
    }
    for name in ["latin", "Lu", "Any", ""] {
        assert_eq!(unicode::script(name), None, "{name}");
        assert_eq!(unicode::script_extensions(name), None, "{name}");
    }
    for name in [
        "alphabetic",
        "Latin",
        "Lu",
        "Hyphen",
        "Other_Alphabetic",
        "",
    ] {
        assert_eq!(unicode::binary_property(name), None, "{name}");
    }
}

#[test]
fn a_set_of_code_points_unites_intersects_subtracts_and_inverts() {
    let mut set = CharSet::from_ranges([(0x61, 0x7A), (0x30, 0x39), (0x35, 0x41), (0x42, 0x42)]);
    assert_eq!(set.ranges(), [(0x30, 0x42), (0x61, 0x7A)]);
    assert!(set.contains(0x42) && !set.contains(0x43) && !set.contains(0x2F));

    set.add(0x43, 0x45);
    set.add(0x20, 0x20);
    assert_eq!(set.ranges(), [(0x20, 0x20), (0x30, 0x45), (0x61, 0x7A)]);

    let mut inverse = set.clone();
    inverse.invert();
    assert_eq!(
        inverse.ranges(),
        [(0, 0x1F), (0x21, 0x2F), (0x46, 0x60), (0x7B, 0x10FFFF)]
    );
    inverse.invert();
    assert_eq!(inverse, set);

    let other = CharSet::from_ranges([(0x10, 0x32), (0x44, 0x62), (0x7A, 0x80)]);
    let mut both = set.clone();
    both.intersect(&other);
    assert_eq!(
        both.ranges(),
        [
            (0x20, 0x20),
            (0x30, 0x32),
            (0x44, 0x45),
            (0x61, 0x62),
            (0x7A, 0x7A)
        ]
    );
    let mut less = set.clone();
    less.subtract(&other);
    assert_eq!(less.ranges(), [(0x33, 0x43), (0x63, 0x79)]);
    let mut either = set.clone();
    either.union(&other);
    assert_eq!(either.ranges(), [(0x10, 0x80)]);

    // What is added at the end of the last range, inside it or after it keeps the order.
    let mut grown = set.clone();
    grown.add(0x7B, 0x80);
    grown.add(0x70, 0x90);
    grown.add(0x65, 0x66);
    grown.add(0xA0, 0xA1);
    grown.add(0xA2, 0xA2);
    assert_eq!(
        grown.ranges(),
        [(0x20, 0x20), (0x30, 0x45), (0x61, 0x90), (0xA0, 0xA2)]
    );

    let mut all = CharSet::new();
    assert!(all.is_empty());
    all.invert();
    assert_eq!(all.ranges(), [(0, 0x10FFFF)]);
}

#[test]
fn trim_removes_every_white_space_and_line_terminator_code_point() {
    // ECMAScript's WhiteSpace and LineTerminator: four controls, the byte order mark, the
    // four line terminators and every space separator.
    let mut expected = CharSet::from_ranges([
        (0x09, 0x09),
        (0x0B, 0x0C),
        (0xFEFF, 0xFEFF),
        (0x0A, 0x0A),
        (0x0D, 0x0D),
        (0x2028, 0x2029),
    ]);
    expected.union(&unicode::general_category("Zs").unwrap());
    for code in 0..=0x10FFFF {
        assert_eq!(
            unicode::is_white_space(code),
            expected.contains(code),
            "U+{code:04X}"
        );
    }
    // U+180E was a space separator once and U+200B never was.
    assert!(!unicode::is_white_space(0x180E) && !unicode::is_white_space(0x200B));

    let text = utf16("\u{FEFF}\t\u{3000}\n a\u{2003}b \u{2029}\r\u{A0}");
    let inner = utf16("a\u{2003}b");
    assert_eq!(unicode::trim(&text, true, true), inner);
    assert_eq!(unicode::trim(&text, true, false), &text[5..]);
    assert_eq!(unicode::trim(&text, false, true), &text[..8]);
    assert_eq!(unicode::trim(&utf16(" \n\t"), true, true), []);
    assert_eq!(unicode::trim(&[], true, true), []);
}

#[test]
fn identifier_start_and_continue_follow_the_unicode_properties() {
    for code in ['a', 'Z', 'é', 'π', '中', '\u{2118}', '\u{10400}'].map(u32::from) {
        assert!(
            unicode::is_id_start(code) && unicode::is_id_continue(code),
            "U+{code:04X}"
        );
    }
    // The joiners have continued an identifier since Unicode 15.1.
    for code in [
        '0', '9', '_', '\u{0300}', '\u{00B7}', '\u{200C}', '\u{200D}',
    ]
    .map(u32::from)
    {
        assert!(
            !unicode::is_id_start(code) && unicode::is_id_continue(code),
            "U+{code:04X}"
        );
    }
    for code in [' ', '-', '$', '\u{2028}', '\u{1F600}'].map(u32::from) {
        assert!(
            !unicode::is_id_start(code) && !unicode::is_id_continue(code),
            "U+{code:04X}"
        );
    }
}

fn lower(text: &str) -> String {
    String::from_utf16(&unicode::to_lower_case(&utf16(text))).unwrap()
}

fn upper(text: &str) -> String {
    String::from_utf16(&unicode::to_upper_case(&utf16(text))).unwrap()
}

#[test]
fn final_sigma_lowers_to_the_final_form_only_at_the_end_of_a_word() {
    // A sigma alone, or with nothing cased before it, is not final.
    assert_eq!(lower("\u{3A3}"), "\u{3C3}");
    assert_eq!(lower(".\u{3A3}"), ".\u{3C3}");
    assert_eq!(lower("\u{345}\u{3A3}"), "\u{345}\u{3C3}");
    // After a cased letter, with any case-ignorable characters between, it is.
    assert_eq!(lower("A\u{3A3}"), "a\u{3C2}");
    assert_eq!(lower("\u{1D4A2}\u{3A3}"), "\u{1D4A2}\u{3C2}");
    assert_eq!(lower("A.\u{3A3}"), "a.\u{3C2}");
    assert_eq!(lower("A\u{AD}\u{3A3}"), "a\u{AD}\u{3C2}");
    assert_eq!(lower("A\u{1D242}\u{3A3}"), "a\u{1D242}\u{3C2}");
    assert_eq!(lower("\u{391}\u{345}\u{3A3}"), "\u{3B1}\u{345}\u{3C2}");
    // Unless a cased letter follows, again with case-ignorable characters between.
    assert_eq!(lower("A\u{3A3}B"), "a\u{3C3}b");
    assert_eq!(lower("A\u{3A3}\u{1D4A2}"), "a\u{3C3}\u{1D4A2}");
    assert_eq!(lower("A\u{3A3}.b"), "a\u{3C3}.b");
    assert_eq!(lower("A\u{3A3}\u{AD}B"), "a\u{3C3}\u{AD}b");
    assert_eq!(lower("A\u{3A3}\u{1D242}B"), "a\u{3C3}\u{1D242}b");
    assert_eq!(lower("A\u{3A3}\u{345}"), "a\u{3C2}\u{345}");
    assert_eq!(lower("A\u{3A3}\u{345}\u{391}"), "a\u{3C3}\u{345}\u{3B1}");
    assert_eq!(lower("ΟΔΟΣ ΟΔΟΣ. ΣΟΦΟΣ"), "οδος οδος. σοφος");
}

#[test]
fn upper_case_of_sharp_s_is_two_letters_and_of_the_ligature_ffi_three() {
    assert_eq!(upper("ß"), "SS");
    assert_eq!(upper("\u{FB03}"), "FFI");
    assert_eq!(upper("\u{149}"), "\u{2BC}N");
    assert_eq!(upper("\u{390}"), "\u{399}\u{308}\u{301}");
    assert_eq!(upper("\u{1F80}"), "\u{1F08}\u{399}");
    assert_eq!(upper("\u{1F88}"), "\u{1F08}\u{399}");
    assert_eq!(upper("straße ﬁn"), "STRASSE FIN");
    // The lower case of each is itself: only the upper case is several letters.
    assert_eq!(lower("ß\u{FB03}\u{149}"), "ß\u{FB03}\u{149}");
}

#[test]
fn lower_case_of_dotted_capital_i_keeps_the_combining_dot() {
    assert_eq!(lower("İ"), "i\u{307}");
    assert_eq!(lower("İSTANBUL"), "i\u{307}stanbul");
    // No language's rules apply: a dotless i and a plain capital I map as everywhere.
    assert_eq!(upper("ı"), "I");
    assert_eq!(lower("I"), "i");
    assert_eq!(upper("i"), "I");
}

#[test]
fn case_conversion_maps_every_cased_letter_and_leaves_the_rest() {
    assert_eq!(lower("Hello, WORLD 123"), "hello, world 123");
    assert_eq!(upper("Hello, world 123"), "HELLO, WORLD 123");
    assert_eq!(upper("àéîõü ÿ µ ſ"), "ÀÉÎÕÜ \u{178} \u{39C} S");
    assert_eq!(lower("ÀÉÎÕÜ \u{178} \u{1E9E} \u{212A}"), "àéîõü ÿ ß k");
    // Pairs a code point apart, the three forms of a digraph, and letters with no pair.
    assert_eq!(upper("āăą ǆ ǅ ΐ"), "ĀĂĄ Ǆ Ǆ \u{399}\u{308}\u{301}");
    assert_eq!(lower("ĀĂĄ Ǆ ǅ"), "āăą ǆ ǆ");
    assert_eq!(upper("привет κόσμος"), "ПРИВЕТ ΚΌΣΜΟΣ");
    // Georgian: Mkhedruli has upper case, Mtavruli, and no title case.
    assert_eq!(upper("\u{10D0}"), "\u{1C90}");
    assert_eq!(lower("\u{1C90}\u{10A0}"), "\u{10D0}\u{2D00}");
    // Outside the basic plane: Deseret and Adlam.
    assert_eq!(lower("\u{10400}\u{1E900}"), "\u{10428}\u{1E922}");
    assert_eq!(upper("\u{10428}\u{1E922}"), "\u{10400}\u{1E900}");
    assert_eq!(upper("中文 😀 \u{5D0}"), "中文 😀 \u{5D0}");
    assert_eq!(unicode::to_upper_case(&[]), []);
}

#[test]
fn a_lone_surrogate_is_left_alone_by_case_conversion_and_reported_by_is_well_formed() {
    let lone = [0x61, 0xD83D, 0x62, 0xDE00, 0xD83D, 0xDE00, 0xDC00];
    assert_eq!(
        unicode::to_upper_case(&lone),
        [0x41, 0xD83D, 0x42, 0xDE00, 0xD83D, 0xDE00, 0xDC00]
    );
    assert_eq!(unicode::to_lower_case(&[0x41, 0xD801]), [0x61, 0xD801]);
    assert_eq!(
        unicode::to_lower_case(&[0xDC00, 0x3A3, 0xD800]),
        [0xDC00, 0x3C3, 0xD800]
    );

    assert!(!unicode::is_well_formed(&lone));
    assert!(unicode::is_well_formed(&[0x61, 0xD83D, 0xDE00]) && unicode::is_well_formed(&[]));
    assert!(!unicode::is_well_formed(&[0xDE00, 0xD83D]));
    let well_formed = [0x61, 0xFFFD, 0x62, 0xFFFD, 0xD83D, 0xDE00, 0xFFFD];
    assert_eq!(unicode::to_well_formed(&lone), well_formed);
    assert_eq!(unicode::to_well_formed(&well_formed), well_formed);
}

#[test]
fn case_insensitive_matching_canonicalizes_by_upper_case_or_by_simple_folding() {
    let upper = |code: char| unicode::canonicalize(u32::from(code), false);
    let fold = |code: char| unicode::canonicalize(u32::from(code), true);
    // Outside Unicode mode: the upper case, when it is one code unit and does not turn a
    // character outside ASCII into one inside.
    assert_eq!(upper('a'), u32::from('A'));
    assert_eq!(upper('A'), u32::from('A'));
    assert_eq!(upper('é'), u32::from('É'));
    assert_eq!(upper('ß'), u32::from('ß'));
    assert_eq!(upper('\u{17F}'), 0x17F);
    assert_eq!(upper('\u{131}'), 0x131);
    assert_eq!(upper('\u{212A}'), 0x212A);
    assert_eq!(upper('\u{3C2}'), 0x3A3);
    assert_eq!(upper('\u{1F80}'), 0x1F80);
    assert_eq!(upper('\u{1E9E}'), 0x1E9E);
    assert_eq!(upper('1'), u32::from('1'));
    // In Unicode mode: simple case folding.
    assert_eq!(fold('A'), u32::from('a'));
    assert_eq!(fold('a'), u32::from('a'));
    assert_eq!(fold('\u{17F}'), u32::from('s'));
    assert_eq!(fold('\u{212A}'), u32::from('k'));
    assert_eq!(fold('ß'), u32::from('ß'));
    assert_eq!(fold('\u{1E9E}'), u32::from('ß'));
    assert_eq!(fold('\u{3A3}'), 0x3C3);
    assert_eq!(fold('\u{3C2}'), 0x3C3);
    assert_eq!(fold('\u{130}'), 0x130);
    assert_eq!(fold('\u{1F88}'), 0x1F80);
    assert_eq!(fold('\u{10400}'), 0x10428);
    assert_eq!(fold('\u{AB70}'), 0x13A0);
    assert_eq!(unicode::canonicalize(0xD800, true), 0xD800);
    assert_eq!(unicode::canonicalize(0xDFFF, false), 0xDFFF);

    // A set is canonicalized code point by code point.
    let canonical = |ranges: &[(u32, u32)], unicode: bool| {
        let mut set = CharSet::from_ranges(ranges.iter().copied());
        set.canonicalize(unicode);
        set
    };
    assert_eq!(canonical(&[(0x61, 0x7A)], false).ranges(), [(0x41, 0x5A)]);
    assert_eq!(
        canonical(&[(0x41, 0x5A), (0x61, 0x7A)], true).ranges(),
        [(0x61, 0x7A)]
    );
    assert_eq!(canonical(&[(0x17F, 0x17F)], true).ranges(), [(0x73, 0x73)]);
    assert_eq!(
        canonical(&[(0x17F, 0x17F)], false).ranges(),
        [(0x17F, 0x17F)]
    );
    assert_eq!(
        canonical(&[(0x6B, 0x6B), (0x212A, 0x212A)], true).ranges(),
        [(0x6B, 0x6B)]
    );
    assert_eq!(
        canonical(&[(0x30, 0x39), (0x5F, 0x61)], false).ranges(),
        [(0x30, 0x39), (0x41, 0x41), (0x5F, 0x60)]
    );
    // Ranges that fall anywhere among the tables' runs, and how many code points were
    // replaced.
    for unicode_mode in [false, true] {
        let ranges = (0..0x2_0000).step_by(7).map(|first| (first, first + 3));
        let mut set = CharSet::from_ranges(ranges.clone());
        let members: Vec<u32> = ranges.flat_map(|(first, last)| first..=last).collect();
        let image = |code: &u32| unicode::canonicalize(*code, unicode_mode);
        let images = CharSet::from_ranges(members.iter().map(|code| (image(code), image(code))));
        let replaced = members.iter().filter(|code| image(code) != **code).count();
        assert!(replaced > 500);
        assert_eq!(set.canonicalize(unicode_mode), replaced);
        assert_eq!(set, images);
    }
    for unicode_mode in [false, true] {
        let everything = canonical(&[(0, 0x10FFFF)], unicode_mode);
        for code in [
            0x41, 0x61, 0xDF, 0x17F, 0x3A3, 0x3C2, 0x3C3, 0x10400, 0x10428, 0x4E2D,
        ] {
            let kept = unicode::canonicalize(code, unicode_mode) == code;
            assert_eq!(
                everything.contains(code),
                kept,
                "U+{code:04X} {unicode_mode}"
            );
        }
    }
}

fn normal(units: &[u16], form: unicode::Form) -> Vec<u16> {
    unicode::normalize(units, form)
}

#[test]
fn normalize_composes_and_decomposes_hangul_syllables_algorithmically() {
    use unicode::Form::{Nfc, Nfd, Nfkc, Nfkd};
    // U+D55C is the leading consonant U+1112, the vowel U+1161 and the trailing U+11AB.
    assert_eq!(normal(&[0xD55C], Nfd), [0x1112, 0x1161, 0x11AB]);
    assert_eq!(normal(&[0x1112, 0x1161, 0x11AB], Nfc), [0xD55C]);
    assert_eq!(normal(&[0xD55C], Nfkd), [0x1112, 0x1161, 0x11AB]);
    assert_eq!(normal(&[0x1112, 0x1161, 0x11AB], Nfkc), [0xD55C]);
    // A syllable without a trailing consonant, and one that gets it afterwards.
    assert_eq!(normal(&[0xAC00], Nfd), [0x1100, 0x1161]);
    assert_eq!(normal(&[0xAC00, 0x11A8], Nfc), [0xAC01]);
    assert_eq!(normal(&[0xAC01, 0x11A8], Nfc), [0xAC01, 0x11A8]);
    // The first and last syllables, and what is not a syllable's part.
    assert_eq!(normal(&[0xD7A3], Nfd), [0x1112, 0x1175, 0x11C2]);
    assert_eq!(normal(&[0x1112, 0x1175, 0x11C2], Nfc), [0xD7A3]);
    assert_eq!(normal(&[0xAC00, 0x11A7], Nfc), [0xAC00, 0x11A7]);
    assert_eq!(normal(&[0x1100, 0x1176], Nfc), [0x1100, 0x1176]);
    assert_eq!(normal(&[0x1113, 0x1161], Nfc), [0x1113, 0x1161]);
}

#[test]
fn normalize_decomposes_reorders_and_composes_by_the_form() {
    use unicode::Form::{Nfc, Nfd, Nfkc, Nfkd};
    let forms = |text: &str| {
        let units = utf16(text);
        [Nfc, Nfd, Nfkc, Nfkd].map(|form| String::from_utf16(&normal(&units, form)).unwrap())
    };
    assert_eq!(forms("é"), ["é", "e\u{301}", "é", "e\u{301}"]);
    assert_eq!(forms("e\u{301}"), ["é", "e\u{301}", "é", "e\u{301}"]);
    // The angstrom sign is a singleton: it never comes back.
    assert_eq!(forms("\u{212B}"), ["Å", "A\u{30A}", "Å", "A\u{30A}"]);
    assert_eq!(forms("ﬁ ²"), ["ﬁ ²", "ﬁ ²", "fi 2", "fi 2"]);
    // Long s with dot above, then a dot below: the marks reorder, and only the
    // compatibility forms turn the long s into an s.
    assert_eq!(
        forms("\u{1E9B}\u{323}"),
        [
            "\u{1E9B}\u{323}",
            "\u{17F}\u{323}\u{307}",
            "\u{1E69}",
            "s\u{323}\u{307}"
        ]
    );
    // Marks of different classes reorder; marks of the same class keep their order and the
    // second is blocked from the letter.
    assert_eq!(forms("q\u{307}\u{323}")[0], "q\u{323}\u{307}");
    assert_eq!(forms("a\u{301}\u{300}")[0], "á\u{300}");
    assert_eq!(forms("a\u{323}\u{302}\u{301}")[0], "\u{1EAD}\u{301}");
    assert_eq!(forms("\u{1EA5}")[1], "a\u{302}\u{301}");
    // A composition exclusion stays decomposed.
    assert_eq!(forms("\u{958}"), ["\u{915}\u{93C}"; 4]);
    assert_eq!(forms("\u{FB1D}")[0], "\u{5D9}\u{5B4}");
    // Outside the basic plane, and a mapping of eighteen characters.
    assert_eq!(forms("\u{1109A}")[1], "\u{11099}\u{110BA}");
    assert_eq!(forms("\u{11099}\u{110BA}")[0], "\u{1109A}");
    assert_eq!(forms("\u{FDFA}")[2], "صلى الله عليه وسلم");
    assert_eq!(forms("\u{2126}\u{1D15E}"), ["Ω\u{1D157}\u{1D165}"; 4]);
    // Text of one byte a character is already composed.
    assert_eq!(forms("déjà vu ½")[0], "déjà vu ½");
    assert_eq!(forms(""), [""; 4]);
    // A surrogate without its other half stays where it is.
    assert_eq!(
        normal(&[0xD800, 0x65, 0x301, 0xDC00], Nfc),
        [0xD800, 0xE9, 0xDC00]
    );
    assert_eq!(
        normal(&[0xDC00, 0xE9, 0xD800], Nfd),
        [0xDC00, 0x65, 0x301, 0xD800]
    );
}

#[test]
fn a_normalization_form_is_named_exactly() {
    use unicode::Form;
    assert_eq!(Form::from_name("NFC"), Some(Form::Nfc));
    assert_eq!(Form::from_name("NFD"), Some(Form::Nfd));
    assert_eq!(Form::from_name("NFKC"), Some(Form::Nfkc));
    assert_eq!(Form::from_name("NFKD"), Some(Form::Nfkd));
    for name in ["nfc", "NFC ", "NFKX", "", "undefined"] {
        assert_eq!(Form::from_name(name), None, "{name}");
    }
}

#[test]
#[ignore = "reads NormalizationTest.txt from ~/.cache/luna/unicode"]
fn normalize_of_each_form_matches_the_normalization_test_file() {
    use unicode::Form::{Nfc, Nfd, Nfkc, Nfkd};
    let path = unicode_gen::default_dir().join("NormalizationTest.txt");
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    let mut listed = CharSet::new();
    let mut in_part_one = false;
    let mut checked = 0;
    for line in text.lines() {
        if let Some(part) = line.strip_prefix("@Part") {
            in_part_one = part.starts_with('1');
            continue;
        }
        let line = line.split('#').next().unwrap_or("");
        let columns: Vec<Vec<u16>> = line
            .split(';')
            .take(5)
            .map(|column| {
                let codes = column
                    .split_whitespace()
                    .map(|code| u32::from_str_radix(code, 16).unwrap());
                codes
                    .flat_map(|code| {
                        char::from_u32(code)
                            .unwrap()
                            .encode_utf16(&mut [0; 2])
                            .to_vec()
                    })
                    .collect()
            })
            .collect();
        let [source, nfc, nfd, nfkc, nfkd] = &columns[..] else {
            continue;
        };
        for (form, expected, of) in [
            (Nfc, nfc, [source, nfc, nfd]),
            (Nfd, nfd, [source, nfc, nfd]),
            (Nfkc, nfkc, [source, nfc, nfd]),
            (Nfkd, nfkd, [source, nfc, nfd]),
            (Nfc, nfkc, [nfkc, nfkd, nfkc]),
            (Nfd, nfkd, [nfkc, nfkd, nfkd]),
            (Nfkc, nfkc, [nfkc, nfkd, nfkc]),
            (Nfkd, nfkd, [nfkc, nfkd, nfkd]),
        ] {
            for units in of {
                assert_eq!(
                    &normal(units, form),
                    expected,
                    "{form:?} of {units:04X?} ({line})"
                );
            }
        }
        if in_part_one {
            let code = char::decode_utf16(source.iter().copied())
                .next()
                .unwrap()
                .unwrap();
            listed.add(u32::from(code), u32::from(code));
        }
        checked += 1;
    }
    assert!(checked > 19_000, "{checked} lines");
    // A character the first part does not list is unchanged by every form.
    for code in (0..=0x10FFFF).filter(|code| !listed.contains(*code)) {
        let Some(code) = char::from_u32(code) else {
            continue;
        };
        let units = code.encode_utf16(&mut [0; 2]).to_vec();
        for form in [Nfc, Nfd, Nfkc, Nfkd] {
            assert_eq!(
                normal(&units, form),
                units,
                "{form:?} of U+{:04X}",
                u32::from(code)
            );
        }
    }
}

/// The code points that are in one set and not in the other.
fn difference(mine: &CharSet, theirs: &CharSet) -> CharSet {
    let (mut only_mine, mut only_theirs) = (mine.clone(), theirs.clone());
    only_mine.subtract(theirs);
    only_theirs.subtract(mine);
    only_mine.union(&only_theirs);
    only_mine
}

/// What ICU4X's data, which is of a later version of Unicode, says otherwise about
/// characters this version has: the property and the code points that differ.
const CHANGED_LATER: [(&str, &[(u32, u32)]); 8] = [
    ("Script_Extensions=Deva", &[(0x1CF5, 0x1CF6)]),
    ("Script_Extensions=Knda", &[(0xB83, 0xB83)]),
    ("Script_Extensions=Mlym", &[(0xB83, 0xB83)]),
    ("Script_Extensions=Telu", &[(0xB83, 0xB83)]),
    (
        "Changes_When_Casemapped",
        &[(0x277, 0x277), (0x27C, 0x27C), (0xAB4B, 0xAB4C)],
    ),
    (
        "Changes_When_Titlecased",
        &[(0x277, 0x277), (0x27C, 0x27C), (0xAB4B, 0xAB4C)],
    ),
    (
        "Changes_When_Uppercased",
        &[(0x277, 0x277), (0x27C, 0x27C), (0xAB4B, 0xAB4C)],
    ),
    (
        "Diacritic",
        &[(0x656, 0x656), (0x6E2, 0x6E2), (0x8D3, 0x8D3)],
    ),
];

/// Compares one property's code points with ICU4X's, over the code points this version of
/// Unicode assigns.
fn agrees_with_icu(
    property: &str,
    mine: Option<CharSet>,
    theirs: impl Iterator<Item = std::ops::RangeInclusive<u32>>,
) {
    let assigned = unicode::binary_property("Assigned").unwrap();
    let mut theirs = CharSet::from_ranges(theirs.map(|range| (*range.start(), *range.end())));
    theirs.intersect(&assigned);
    // A script of the later version has no character among those this version assigns.
    let Some(mut mine) = mine.or_else(|| theirs.is_empty().then(CharSet::new)) else {
        panic!("{property} is unknown");
    };
    mine.intersect(&assigned);
    let known = CHANGED_LATER.iter().find(|changed| changed.0 == property);
    let known = CharSet::from_ranges(known.map_or(&[][..], |changed| changed.1).iter().copied());
    let differs = difference(&mine, &theirs);
    if let Some(code) = difference(&differs, &known)
        .ranges()
        .first()
        .map(|range| range.0)
    {
        let (mine, theirs) = (mine.contains(code), theirs.contains(code));
        panic!("{property} of U+{code:04X}: {mine} here, {theirs} in icu_properties");
    }
}

#[test]
fn unicode_tables_agree_with_icu_properties_on_every_code_point_they_assign() {
    use icu_properties::props::*;
    use icu_properties::script::ScriptWithExtensions;
    use icu_properties::{CodePointMapData, CodePointSetData, PropertyNamesShort};

    let categories = CodePointMapData::<GeneralCategory>::new();
    let names = PropertyNamesShort::<GeneralCategory>::new();
    for category in (0..30).filter_map(|value: u8| GeneralCategory::try_from(value).ok()) {
        let name = names.get(category).expect("a category has a name");
        let theirs = categories.iter_ranges_for_value(category);
        agrees_with_icu(
            &format!("General_Category={name}"),
            unicode::general_category(name),
            theirs,
        );
    }

    let scripts = CodePointMapData::<Script>::new();
    let names = PropertyNamesShort::<Script>::new();
    let with_extensions = ScriptWithExtensions::new();
    let mut compared = 0;
    let mut seen = Vec::new();
    for script in scripts.iter_ranges().map(|range| range.value) {
        if seen.contains(&script) {
            continue;
        }
        seen.push(script);
        let name = names.get(script).expect("a script has a name");
        compared += 1;
        let theirs = scripts.iter_ranges_for_value(script);
        agrees_with_icu(&format!("Script={name}"), unicode::script(name), theirs);
        let theirs = with_extensions.get_script_extensions_ranges(script);
        agrees_with_icu(
            &format!("Script_Extensions={name}"),
            unicode::script_extensions(name),
            theirs,
        );
    }
    assert!(compared >= 175, "{compared} scripts");

    fn binary<P: BinaryProperty>() {
        let name = std::str::from_utf8(P::NAME).expect("a property's name is ASCII");
        let theirs = CodePointSetData::new::<P>();
        agrees_with_icu(name, unicode::binary_property(name), theirs.iter_ranges());
    }
    binary::<AsciiHexDigit>();
    binary::<Alphabetic>();
    binary::<BidiControl>();
    binary::<BidiMirrored>();
    binary::<CaseIgnorable>();
    binary::<Cased>();
    binary::<ChangesWhenCasefolded>();
    binary::<ChangesWhenCasemapped>();
    binary::<ChangesWhenLowercased>();
    binary::<ChangesWhenNfkcCasefolded>();
    binary::<ChangesWhenTitlecased>();
    binary::<ChangesWhenUppercased>();
    binary::<Dash>();
    binary::<DefaultIgnorableCodePoint>();
    binary::<Deprecated>();
    binary::<Diacritic>();
    binary::<Emoji>();
    binary::<EmojiComponent>();
    binary::<EmojiModifier>();
    binary::<EmojiModifierBase>();
    binary::<EmojiPresentation>();
    binary::<ExtendedPictographic>();
    binary::<Extender>();
    binary::<GraphemeBase>();
    binary::<GraphemeExtend>();
    binary::<HexDigit>();
    binary::<IdsBinaryOperator>();
    binary::<IdsTrinaryOperator>();
    binary::<IdContinue>();
    binary::<IdStart>();
    binary::<Ideographic>();
    binary::<JoinControl>();
    binary::<LogicalOrderException>();
    binary::<Lowercase>();
    binary::<Math>();
    binary::<NoncharacterCodePoint>();
    binary::<PatternSyntax>();
    binary::<PatternWhiteSpace>();
    binary::<QuotationMark>();
    binary::<Radical>();
    binary::<RegionalIndicator>();
    binary::<SentenceTerminal>();
    binary::<SoftDotted>();
    binary::<TerminalPunctuation>();
    binary::<UnifiedIdeograph>();
    binary::<Uppercase>();
    binary::<VariationSelector>();
    binary::<WhiteSpace>();
    binary::<XidContinue>();
    binary::<XidStart>();
}

#[test]
#[ignore = "reads test262 from ~/.cache/luna/test262"]
fn property_escapes_stand_for_the_code_points_test262_lists_for_them() {
    let home = std::env::var_os("HOME").expect("HOME is set");
    let directory = std::path::Path::new(&home)
        .join(".cache/luna/test262/test/built-ins/RegExp/property-escapes/generated");
    let mut files = 0;
    for entry in std::fs::read_dir(&directory)
        .unwrap_or_else(|error| panic!("{}: {error}", directory.display()))
    {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|extension| extension != "js") {
            continue;
        }
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(
            text.contains(&format!("Unicode v{}", unicode::UNICODE_VERSION)),
            "{}",
            path.display()
        );
        // The first list in a file is of the code points its escapes match: single code
        // points, then pairs of a range's ends.
        let list = text
            .split("buildString({")
            .nth(1)
            .and_then(|rest| rest.split("});").next());
        let (single, pairs) = list
            .and_then(|list| list.split_once("ranges:"))
            .expect("a list of code points");
        let codes = |text: &str| -> Vec<u32> {
            let numbers = text
                .split("0x")
                .skip(1)
                .map(|number| u32::from_str_radix(&number[..6], 16).unwrap());
            numbers.collect()
        };
        let pairs = codes(pairs);
        let ranges = pairs.chunks(2).map(|pair| (pair[0], pair[1]));
        let expected =
            CharSet::from_ranges(ranges.chain(codes(single).into_iter().map(|code| (code, code))));
        let mut escapes = 0;
        for escape in text.split("/^\\p{").skip(1) {
            let escape = escape.split('}').next().unwrap();
            let (name, value) = match escape.split_once('=') {
                Some((name, value)) => (name, Some(value)),
                None => (escape, None),
            };
            let (set, _) = unicode::property(name, value)
                .unwrap_or_else(|| panic!("\\p{{{escape}}} is unknown"));
            if let Some(code) = difference(&set, &expected)
                .ranges()
                .first()
                .map(|range| range.0)
            {
                panic!(
                    "\\p{{{escape}}} of U+{code:04X}: {} here",
                    set.contains(code)
                );
            }
            escapes += 1;
        }
        assert!(escapes > 0, "{}", path.display());
        files += 1;
    }
    assert_eq!(files, 441);
}

/// What `source` prints; fails on an exception.
fn printed(source: &str) -> String {
    let mut host = luna_js::testing::Host::new();
    if let Err(thrown) = host.run("test.js", source) {
        panic!("{}", host.describe(&thrown));
    }
    host.take_output()
}

#[test]
fn normalize_with_an_unknown_form_throws_a_range_error() {
    // Node 24.
    let source = r#"
        var s = 'ẛ̣';
        print(s.normalize() === s.normalize('NFC'), s.normalize(undefined) === s.normalize('NFC'));
        print(escape(s.normalize('NFD')), escape(s.normalize('NFKC')), escape(s.normalize('NFKD')));
        var forms = ['nfc', 'NFC ', '', null];
        for (var i = 0; i < forms.length; i++) {
            try { s.normalize(forms[i]); print('no error'); } catch (e) { print(e.constructor === RangeError); }
        }
        try { String.prototype.normalize.call(null); } catch (e) { print(e.constructor === TypeError); }
        print(String.prototype.normalize.length, String.prototype.normalize.name);
    "#;
    let expected = "true true
%u017F%u0323%u0307 %u1E69 s%u0323%u0307
true
true
true
true
true
0 normalize
";
    assert_eq!(printed(source), expected);
}

#[test]
fn string_case_methods_map_by_unicode_s_full_mappings() {
    // Node 24.
    let source = r#"
        print(escape('straße ﬃ İ'.toUpperCase()), escape('İ ΣΣ AΣ.'.toLowerCase()));
        print('Abc'.toLocaleUpperCase(), 'Abc'.toLocaleLowerCase(), escape('𐐀\uD800'.toLowerCase()));
        print(String.prototype.toUpperCase.call(12), String.prototype.toLowerCase.length, String.prototype.toLocaleUpperCase.length);
        try { String.prototype.toLowerCase.call(undefined); } catch (e) { print(e.constructor === TypeError); }
    "#;
    let expected = "STRASSE%20FFI%20%u0130 i%u0307%20%u03C3%u03C2%20a%u03C2.
ABC abc %uD801%uDC28%uD800
12 0 0
true
";
    assert_eq!(printed(source), expected);
}
