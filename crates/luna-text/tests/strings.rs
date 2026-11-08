//! String utilities with Godot's text-server oracles: word and character breaks, identifiers,
//! letters, diacritics.

use luna_text::{
    character_breaks, is_valid_identifier, is_valid_letter, strip_diacritics, to_lower, to_title,
    to_upper, word_breaks,
};
use wasm_bindgen_test::wasm_bindgen_test;

#[wasm_bindgen_test(unsupported = test)]
fn unicode_identifiers() {
    let cases = [
        ("-30", false),
        ("100", false),
        ("10.1", false),
        ("10,1", false),
        ("1e2", false),
        ("1e-2", false),
        ("1e2e3", false),
        ("0xAB", false),
        ("AB", true),
        ("Test1", true),
        ("1Test", false),
        ("Test*1", false),
        ("test_testeT", true),
        ("test_tes teT", false),
        ("عَلَيْكُمْ", true),
        ("عَلَيْكُمْTest", true),
        ("ӒӖӚӜ", true),
        ("_test", true),
        ("ÂÃÄÅĀĂĄÇĆĈĊ", true),
    ];
    for (text, valid) in cases {
        assert_eq!(is_valid_identifier(text), valid, "{text}");
    }
    assert!(!is_valid_identifier(""));
}

#[wasm_bindgen_test(unsupported = test)]
fn identifiers_allow_joiners_only_where_their_scripts_use_them() {
    // Persian ZWNJ between a dual-joining and a right-joining letter.
    assert!(is_valid_identifier(
        "\u{0646}\u{0627}\u{0645}\u{0647}\u{200C}\u{0627}\u{06CC}"
    ));
    // Malayalam ZWNJ after a virama.
    assert!(is_valid_identifier(
        "\u{0D26}\u{0D43}\u{0D15}\u{0D4D}\u{200C}\u{0D38}\u{0D3E}\u{0D15}\u{0D4D}\u{0D37}\u{0D3F}"
    ));
    // Sinhala ZWJ after a virama.
    assert!(is_valid_identifier(
        "\u{0DC1}\u{0DCA}\u{200D}\u{0DBB}\u{0DD3}"
    ));
    // A joiner anywhere else is not part of an identifier.
    assert!(!is_valid_identifier("ab\u{200C}c"));
    assert!(!is_valid_identifier("ab\u{200D}c"));
}

#[wasm_bindgen_test(unsupported = test)]
fn unicode_letters() {
    // Each case: the text and the index of its first non-letter (None: all letters).
    let cases: [(&[u32], Option<usize>); 14] = [
        (&[0x2D, 0x33, 0x30], Some(0)),
        (&[0x61, 0x2E, 0x31], Some(1)),
        (&[0x61, 0x2C, 0x31], Some(1)),
        (&[0x31, 0x65, 0x2D, 0x32], Some(0)),
        (&[0xAB], Some(0)),
        (&[0x41, 0x42], None),
        (&[0x54, 0x65, 0x73, 0x74, 0x31], Some(4)),
        (&[0x54, 0x65, 0x2A, 0x73, 0x74], Some(2)),
        (
            &[0x74, 0x65, 0x73, 0x74, 0x5F, 0x74, 0x65, 0x73, 0x74, 0x65],
            Some(4),
        ),
        (
            &[0x74, 0x65, 0x73, 0x74, 0x20, 0x74, 0x65, 0x73, 0x74],
            Some(4),
        ),
        (&[0x643, 0x402, 0x716, 0xB05], None),
        (
            &[
                0x643, 0x402, 0x716, 0xB05, 0x54, 0x65, 0x73, 0x74, 0x30AA, 0x4E21,
            ],
            None,
        ),
        (&[0x4D2, 0x4D6, 0x4DA, 0x4DC], None),
        (
            &[
                0xC2, 0xC3, 0xC4, 0xC5, 0x100, 0x102, 0x104, 0xC7, 0x106, 0x108,
            ],
            None,
        ),
    ];
    for (i, (text, first_non_letter)) in cases.iter().enumerate() {
        let found = text
            .iter()
            .position(|&c| !is_valid_letter(char::from_u32(c).unwrap()));
        assert_eq!(found, *first_non_letter, "case {i}");
    }
}

#[wasm_bindgen_test(unsupported = test)]
fn strip_diacritics_keeps_base_letters() {
    let cases = [
        ("ٱلسَّلَامُ عَلَيْكُمْ", "ٱلسلام عليكم"),
        (
            "pêches épinards tomates fraises",
            "peches epinards tomates fraises",
        ),
        ("ΆΈΉΊΌΎΏΪΫϓϔ", "ΑΕΗΙΟΥΩΙΥΥΥ"),
        ("άέήίΐϊΰϋόύώ", "αεηιιιυυουω"),
        (
            "ЀЁЃ ЇЌЍӢӤЙ ЎӮӰӲ ӐӒӖӚӜӞ ӦӪ Ӭ Ӵ Ӹ",
            "ЕЕГ ІКИИИИ УУУУ ААЕӘЖЗ ОӨ Э Ч Ы",
        ),
        (
            "ѐёѓ їќѝӣӥй ўӯӱӳ ӑӓӗӛӝӟ ӧӫ ӭ ӵ ӹ",
            "еег ікииии уууу ааеәжз оө э ч ы",
        ),
        (
            "ÀÁÂÃÄÅĀĂĄÇĆĈĊČĎÈÉÊËĒĔĖĘĚĜĞĠĢĤÌÍÎÏĨĪĬĮİĴĶĹĻĽÑŃŅŇŊÒÓÔÕÖØŌŎŐƠŔŖŘŚŜŞŠŢŤÙÚÛÜŨŪŬŮŰŲƯŴÝŶŹŻŽ",
            "AAAAAAAAACCCCCDEEEEEEEEEGGGGHIIIIIIIIIJKLLLNNNNŊOOOOOØOOOORRRSSSSTTUUUUUUUUUUUWYYZZZ",
        ),
        (
            "àáâãäåāăąçćĉċčďèéêëēĕėęěĝğġģĥìíîïĩīĭįĵķĺļľñńņňŋòóôõöøōŏőơŕŗřśŝşšţťùúûüũūŭůűųưŵýÿŷźżž",
            "aaaaaaaaacccccdeeeeeeeeegggghiiiiiiiijklllnnnnŋoooooøoooorrrssssttuuuuuuuuuuuwyyyzzz",
        ),
        (
            "ǍǏȈǑǪǬȌȎȪȬȮȰǓǕǗǙǛȔȖǞǠǺȀȂȦǢǼǦǴǨǸȆȐȒȘȚȞȨ Ḁ ḂḄḆ Ḉ ḊḌḎḐḒ ḔḖḘḚḜ Ḟ Ḡ ḢḤḦḨḪ ḬḮ ḰḲḴ ḶḸḺḼ ḾṀṂ ṄṆṈṊ ṌṎṐṒ ṔṖ ṘṚṜṞ ṠṢṤṦṨ ṪṬṮṰ ṲṴṶṸṺ",
            "AIIOOOOOOOOOUUUUUUUAAAAAAÆÆGGKNERRSTHE A BBB C DDDDD EEEEE F G HHHHH II KKK LLLL MMM NNNN OOOO PP RRRR SSSSS TTTT UUUUU",
        ),
        (
            "ǎǐȉȋǒǫǭȍȏȫȭȯȱǔǖǘǚǜȕȗǟǡǻȁȃȧǣǽǧǵǩǹȇȑȓșțȟȩ ḁ ḃḅḇ ḉ ḋḍḏḑḓ ḟ ḡ ḭḯ ḱḳḵ ḷḹḻḽ ḿṁṃ ṅṇṉṋ ṍṏṑṓ ṗṕ ṙṛṝṟ ṡṣṥṧṩ ṫṭṯṱ ṳṵṷṹṻ",
            "aiiiooooooooouuuuuuuaaaaaaææggknerrsthe a bbb c ddddd f g ii kkk llll mmm nnnn oooo pp rrrr sssss tttt uuuuu",
        ),
        ("ṼṾ ẀẂẄẆẈ ẊẌ Ẏ ẐẒẔ", "VV WWWWW XX Y ZZZ"),
        ("ṽṿ ẁẃẅẇẉ ẋẍ ẏ ẑẓẕ ẖ ẗẘẙẛ", "vv wwwww xx y zzz h twys"),
    ];
    for (text, stripped) in cases {
        assert_eq!(strip_diacritics(text), stripped);
    }
}

#[wasm_bindgen_test(unsupported = test)]
fn english_word_breaks() {
    let words = word_breaks("linguistically similar and effectively form");
    assert_eq!(words, vec![0..14, 15..22, 23..26, 27..38, 39..43]);
}

#[cfg(feature = "icu-dictionary")]
#[wasm_bindgen_test(unsupported = test)]
fn thai_word_breaks_use_the_dictionary() {
    let words = word_breaks("เป็นภาษาราชการและภาษาประจำชาติของประเทศไทย");
    assert_eq!(
        words,
        vec![
            0..4,
            4..8,
            8..14,
            14..17,
            17..21,
            21..26,
            26..30,
            30..33,
            33..42
        ]
    );
}

#[wasm_bindgen_test(unsupported = test)]
fn character_breaks_keep_an_emoji_sequence_whole() {
    let breaks = character_breaks("U+2764 U+FE0F U+200D U+1F525 ; 13.1 # ❤️‍🔥");
    let mut expected: Vec<u32> = (1..=38).collect();
    expected.push(42);
    assert_eq!(breaks, expected);
}

#[wasm_bindgen_test(unsupported = test)]
fn case_mapping_follows_the_language() {
    assert_eq!(to_upper("istanbul", None), "ISTANBUL");
    assert_eq!(to_upper("istanbul", Some("tr")), "İSTANBUL");
    assert_eq!(to_lower("ISPARTA", Some("tr")), "ısparta");
    assert_eq!(to_lower("ISPARTA", Some("en")), "isparta");
    // Full mappings: one character can become two.
    assert_eq!(to_upper("straße", None), "STRASSE");
    // Greek uppercase drops the tonos.
    assert_eq!(to_upper("όσο", Some("el")), "ΟΣΟ");
    // A tag that does not parse maps as the root language.
    assert_eq!(to_upper("istanbul", Some("not a tag")), "ISTANBUL");
}

#[wasm_bindgen_test(unsupported = test)]
fn title_case_capitalizes_every_word() {
    assert_eq!(
        to_title("hello wORLD, it's me", None),
        "Hello World, It's Me"
    );
    assert_eq!(to_title("istanbul izmir", Some("tr")), "İstanbul İzmir");
    assert_eq!(to_title("ijssel", Some("nl")), "IJssel");
}
