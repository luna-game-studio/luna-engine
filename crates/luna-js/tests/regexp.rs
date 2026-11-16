//! Matching: what a compiled regular expression finds in a string, from where, with which
//! captures, and what it may use while it looks.

use luna_js::heap::Heap;
use luna_js::regexp::{Budget, Flags, Input, Program, Stop};
use luna_js::string::JsString;

fn units(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

/// More than any test here needs.
const AMPLE: Budget = Budget {
    fuel: 1 << 32,
    memory: 1 << 30,
};

fn compile(pattern: &str, flags: &str) -> Program {
    let parsed = Flags::parse(&units(flags)).and_then(|flags| {
        Program::compile(&units(pattern), flags, &mut AMPLE.clone()).expect("the budget is ample")
    });
    parsed.unwrap_or_else(|error| panic!("/{pattern}/{flags}: {error}"))
}

/// The index of the match and the code units of each capture, searching `input` from
/// `start`. An input of one byte a code unit is matched in both storages, which must agree.
fn exec_units(
    program: &Program,
    input: &[u16],
    start: usize,
) -> Option<(usize, Vec<Option<Vec<u16>>>)> {
    let wide = program
        .exec(Input::Utf16(input), start, &mut AMPLE.clone())
        .expect("the budget is ample");
    if let Ok(bytes) = input
        .iter()
        .map(|unit| u8::try_from(*unit))
        .collect::<Result<Vec<u8>, _>>()
    {
        let narrow = program
            .exec(Input::Latin1(&bytes), start, &mut AMPLE.clone())
            .expect("the budget is ample");
        assert_eq!(narrow, wide, "the two storages of {input:04X?}");
    }
    let found = wide?;
    let text = |capture: &Option<std::ops::Range<usize>>| {
        capture.clone().map(|range| input[range].to_vec())
    };
    Some((
        found.captures[0].as_ref().expect("the whole match").start,
        found.captures.iter().map(text).collect(),
    ))
}

/// The captures of the first match of `pattern` in `input`, as text.
fn exec(pattern: &str, flags: &str, input: &str) -> Option<Vec<Option<String>>> {
    let (_, captures) = exec_units(&compile(pattern, flags), &units(input), 0)?;
    let text = |capture: Option<Vec<u16>>| capture.map(|units| String::from_utf16_lossy(&units));
    Some(captures.into_iter().map(text).collect())
}

/// The index of the first match of `pattern` in `input` from `start`.
fn index(pattern: &str, flags: &str, input: &str, start: usize) -> Option<usize> {
    exec_units(&compile(pattern, flags), &units(input), start).map(|(index, _)| index)
}

/// The captures a case expects: text, or `-` for a group that did not take part.
macro_rules! captures {
    ($($capture:tt),*) => { Some(&[$(captures!(@one $capture)),*][..]) };
    (@one -) => { None };
    (@one $text:literal) => { Some($text) };
}

type Case = (
    &'static str,
    &'static str,
    &'static str,
    Option<&'static [Option<&'static str>]>,
);

fn check(cases: &[Case]) {
    let mut wrong = Vec::new();
    for (pattern, flags, input, expected) in cases {
        let found = exec(pattern, flags, input);
        let expected = expected.map(|captures| {
            captures
                .iter()
                .map(|capture| capture.map(String::from))
                .collect()
        });
        if found != expected {
            wrong.push(format!(
                "/{pattern}/{flags} on {input:?}: {found:?}, not {expected:?}"
            ));
        }
    }
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}

#[test]
fn alternatives_quantifiers_and_groups_match_as_ecmascript_orders_them() {
    check(&[
        ("abc", "", "xabcx", captures!["abc"]),
        ("", "", "abc", captures![""]),
        ("a|ab", "", "abc", captures!["a"]),
        ("a||b", "", "b", captures![""]),
        (
            "((a)|(ab))((c)|(bc))",
            "",
            "abc",
            captures!["abc", "a", "a", -, "bc", -, "bc"],
        ),
        ("a[a-z]{2,4}", "", "abcdefghi", captures!["abcde"]),
        ("a[a-z]{2,4}?", "", "abcdefghi", captures!["abc"]),
        ("(aa|aabaac|ba|b|c)*", "", "aabaac", captures!["aaba", "ba"]),
        (
            "(z)((a+)?(b+)?(c))*",
            "",
            "zaacbbbcac",
            captures!["zaacbbbcac", "z", "ac", "a", -, "c"],
        ),
        ("(a*)*", "", "b", captures!["", -]),
        ("(a*)+", "", "b", captures!["", ""]),
        ("(a*)b\\1+", "", "baaaac", captures!["b", ""]),
        (
            "(a|ab)(c|bcd)(d*)",
            "",
            "abcd",
            captures!["abcd", "a", "bcd", ""],
        ),
        ("(a+)(a+)", "", "aaaa", captures!["aaaa", "aaa", "a"]),
        ("(a+?)(a+)", "", "aaaa", captures!["aaaa", "a", "aaa"]),
        ("(a+)(a+?)b", "", "aaaab", captures!["aaaab", "aaa", "a"]),
        // Counted loops, and loops in loops.
        ("a{2}", "", "aaa", captures!["aa"]),
        ("a{2,}", "", "a", None),
        ("a{2,3}?", "", "aaaa", captures!["aa"]),
        ("(?:ab){2,3}", "", "abababab", captures!["ababab"]),
        ("x{0}y", "", "xy", captures!["y"]),
        ("(a){0}b", "", "ab", captures!["b", -]),
        ("(a){2}", "", "aa", captures!["aa", "a"]),
        ("(?:a{2}){2}", "", "aaaaa", captures!["aaaa"]),
        ("(?:a{1,2}){2}", "", "aaaaa", captures!["aaaa"]),
        (
            "((a{1,2}){1,2}b)",
            "",
            "aaab",
            captures!["aaab", "aaab", "a"],
        ),
        ("(?:a{0,2}){3}b", "", "aaab", captures!["aaab"]),
        ("a{3,5}b", "", "aab aaaaaab", captures!["aaaaab"]),
        // An iteration that is not owed and matches nothing is not taken.
        ("(a?)*", "", "aa", captures!["aa", "a"]),
        ("(a{0,1}){2,}", "", "a", captures!["a", ""]),
        ("(|a)+", "", "aa", captures!["aa", "a"]),
        ("(a*?)*?b", "", "aab", captures!["aab", "a"]),
        ("(?:a?)*?b", "", "ab", captures!["ab"]),
        ("(?:a*)*b", "", "aab", captures!["aab"]),
        ("(?:a*)+?b", "", "aab", captures!["aab"]),
        // A group's capture is undefined again at each iteration around it, and when the
        // way that set it is given up.
        ("(?:(a)|b)*", "", "ab", captures!["ab", -]),
        ("(?:(a)|(b))+", "", "ab", captures!["ab", -, "b"]),
        ("(?:(a)|(b)|(c))+", "", "abc", captures!["abc", -, -, "c"]),
        ("(a)|(b)", "", "b", captures!["b", -, "b"]),
        ("(a)x|(a)y", "", "ay", captures!["ay", -, "a"]),
        ("(?:(a)x)?ay", "", "ay", captures!["ay", -]),
        ("(a)(b)*", "", "a", captures!["a", "a", -]),
    ]);
}

#[test]
fn back_references_match_what_their_group_matched() {
    check(&[
        ("(a)\\1", "", "xaa", captures!["aa", "a"]),
        ("(a)\\1", "", "ab", None),
        ("(a+)b\\1", "", "aaabaa", captures!["aabaa", "aa"]),
        // A group that has not matched yet, or not at all, is the empty string.
        ("\\1(a)", "", "aa", captures!["a", "a"]),
        ("(a)|\\1b", "", "b", captures!["b", -]),
        ("(?:(a)|b)\\1", "", "bx", captures!["b", -]),
        ("(a\\1)", "", "aa", captures!["a", "a"]),
        ("(?<n>a)\\k<n>", "", "xaa", captures!["aa", "a"]),
        ("\\k<n>(?<n>a)", "", "aa", captures!["a", "a"]),
        ("(a)\\1", "i", "aA", captures!["aA", "a"]),
        (
            "(\\u017f)\\1",
            "iu",
            "\u{17F}S",
            captures!["\u{17F}S", "\u{17F}"],
        ),
        ("(\\u017f)\\1", "i", "\u{17F}S", None),
        ("(😀)\\1", "u", "😀😀", captures!["😀😀", "😀"]),
    ]);
}

#[test]
fn duplicate_named_groups_give_the_group_that_participated() {
    let pattern = "(?:(?<y>\\d{4})-\\d{2}|\\d{2}-(?<y>\\d{4}))";
    check(&[
        (pattern, "", "12-1984", captures!["12-1984", -, "1984"]),
        (pattern, "", "1984-12", captures!["1984-12", "1984", -]),
        // A reference by the name is to whichever of them matched.
        (
            "(?:(?<a>x)|(?<a>y))\\k<a>",
            "",
            "xxyy",
            captures!["xx", "x", -],
        ),
        (
            "(?:(?<a>x)|(?<a>y))\\k<a>",
            "",
            "xyyy",
            captures!["yy", -, "y"],
        ),
        (
            "(?:(?:(?<a>x)|(?<a>y))\\k<a>){2}",
            "",
            "xxyy",
            captures!["xxyy", -, "y"],
        ),
        (
            "(?<=\\k<a>(?:(?<a>x)|(?<a>y)))!",
            "",
            "yy!",
            captures!["!", -, "y"],
        ),
    ]);
    let program = compile(pattern, "");
    let names: Vec<Option<&str>> = program
        .group_names()
        .iter()
        .map(|name| name.as_deref())
        .collect();
    assert_eq!(names, [None, Some("y"), Some("y")]);
}

#[test]
fn lookaheads_and_lookbehinds_hold_without_consuming_and_keep_their_captures() {
    check(&[
        ("(?=(a+))", "", "baaabac", captures!["", "aaa"]),
        ("(?=(a+))a*b\\1", "", "baaabac", captures!["aba", "a"]),
        (
            "(.*?)a(?!(a+)b\\2c)\\2(.*)",
            "",
            "baaabaac",
            captures!["baaabaac", "ba", -, "abaac"],
        ),
        ("a(?=b)", "", "acab", captures!["a"]),
        ("a(?!b)", "", "abac", captures!["a"]),
        ("(?!(a))b\\1", "", "b", captures!["b", -]),
        ("(?=(a))?a", "", "a", captures!["a", -]),
        ("(?=(a)){1}a", "", "a", captures!["a", "a"]),
        // A lookbehind matches backwards from where it stands.
        (
            "(?<=\\$)\\d+(\\.\\d*)?",
            "",
            "cost $10.47",
            captures!["10.47", ".47"],
        ),
        ("(?<!\\$)\\d+(?:\\.\\d*)", "", "x10.53", captures!["10.53"]),
        ("(?<=(\\d+)(\\d+))$", "", "1053", captures!["", "1", "053"]),
        ("(?<=\\1(a))b", "", "aab", captures!["b", "a"]),
        ("(?<=(o)d\\1)r", "", "hodor", None),
        ("(?<=\\1d(o))r", "", "hodor", captures!["r", "o"]),
        ("(?<=^abc)def", "", "abcdef", captures!["def"]),
        ("(?<=a|bc)d", "", "bcd", captures!["d"]),
        ("(?<![a-z])\\d", "", "a1 2", captures!["2"]),
        ("(?<=(?<!a)b)c", "", "abc bc", captures!["c"]),
        ("(?<=ab(?=c)\\wd)\\w", "", "abcde", captures!["e"]),
        ("(?<=a{2}b?)c", "", "abc aac", captures!["c"]),
        (
            "(?<=([ab]+)([bc]+))$",
            "",
            "bbbc",
            captures!["", "b", "bbc"],
        ),
    ]);
    assert_eq!(index("(?=(a+))", "", "baaabac", 0), Some(1));
    assert_eq!(index("(?<=(?<!a)b)c", "", "abc bc", 0), Some(5));
    assert_eq!(index("(?<=a{2}b?)c", "", "abc aac", 0), Some(6));
}

#[test]
fn case_insensitive_matching_uses_simple_uppercase_outside_unicode_mode() {
    check(&[
        ("abc", "i", "xABc", captures!["ABc"]),
        ("[a-z]+", "i", "Hello", captures!["Hello"]),
        ("[^a-z]", "i", "K", None),
        ("é", "i", "É", captures!["É"]),
        ("[\\u00e0-\\u00e5]", "i", "Ã", captures!["Ã"]),
        ("ΣΑΣ", "i", "σας", captures!["σας"]),
        // No mapping to several letters, none from outside ASCII into it, and none by
        // folding alone.
        ("ß", "i", "SS", None),
        ("\\u1e9e", "i", "ß", None),
        ("\\u212a", "i", "k", None),
        ("k", "i", "\u{212A}", None),
        ("\\u017f", "i", "s", None),
        ("s", "i", "\u{17F}", None),
        ("i", "i", "\u{131}", None),
        ("\\u0130", "i", "i", None),
        ("\\w", "i", "\u{17F}", None),
        ("\\W", "i", "\u{17F}", captures!["\u{17F}"]),
        ("\\b", "i", "\u{17F}", None),
        // A code unit is the unit: half of a pair has no case.
        ("\\ud801\\udc00", "i", "\u{10428}", None),
        // Modifiers turn it on and off for what they enclose.
        ("(?i:a)b", "", "Ab", captures!["Ab"]),
        ("(?i:a)b", "", "AB", None),
        ("a(?-i:b)", "i", "Ab", captures!["Ab"]),
        ("a(?-i:b)", "i", "AB", None),
        ("(?i:[a-c]+)d", "", "ABcd", captures!["ABcd"]),
        ("(?i:[a-c]+)d", "", "ABcD", None),
        ("(a)(?i:\\1)", "", "aA", captures!["aA", "a"]),
    ]);
}

#[test]
fn case_insensitive_matching_uses_simple_case_folding_in_unicode_mode() {
    check(&[
        ("abc", "iu", "xABc", captures!["ABc"]),
        ("ΣΑΣ", "iu", "σας", captures!["σας"]),
        ("\\u212a", "iu", "k", captures!["k"]),
        ("\\u212a", "iu", "K", captures!["K"]),
        ("k", "iu", "\u{212A}", captures!["\u{212A}"]),
        ("\\u017f", "iu", "S", captures!["S"]),
        ("[a-z]", "iv", "\u{17F}", captures!["\u{17F}"]),
        ("\\u1e9e", "iu", "ß", captures!["ß"]),
        ("ß", "iu", "SS", None),
        ("i", "iu", "\u{131}", None),
        ("\\u0130", "iu", "i", None),
        ("\\u{10400}", "iu", "\u{10428}", captures!["\u{10428}"]),
        (
            "[\\u{10400}-\\u{10410}]",
            "iu",
            "\u{10430}",
            captures!["\u{10430}"],
        ),
        // The two letters that fold to word characters are word characters.
        ("\\w", "iu", "\u{17F}", captures!["\u{17F}"]),
        ("\\W", "iu", "\u{17F}", None),
        ("\\W", "iu", "S", None),
        ("[\\W]", "iu", "S", None),
        ("[^\\W]", "iu", "\u{17F}", captures!["\u{17F}"]),
        ("\\b", "iu", "\u{17F}", captures![""]),
        ("\\B", "iu", "\u{212A}", None),
        // A property's complement is taken before folding with `u` and among the folded
        // characters with `v`.
        ("\\p{Lu}", "iu", "a", captures!["a"]),
        ("\\P{Lu}", "iu", "A", captures!["A"]),
        ("[^\\p{Lu}]", "iu", "a", None),
        ("[^\\P{Lu}]", "iu", "aA", None),
        ("\\P{Lu}", "iv", "aA", None),
        ("\\P{Lu}", "iv", "aA4", captures!["4"]),
        ("[^\\P{Lu}]", "iv", "4aA", captures!["a"]),
        ("[^\\p{Lu}]", "iv", "aA4", captures!["4"]),
    ]);
}

#[test]
fn unicode_mode_matches_code_points_and_the_legacy_mode_code_units() {
    check(&[
        (".", "u", "😀", captures!["😀"]),
        ("^.$", "u", "😀", captures!["😀"]),
        ("^.$", "", "😀", None),
        ("^..$", "", "😀", captures!["😀"]),
        ("[^x]", "u", "😀", captures!["😀"]),
        ("😀+", "u", "😀😀", captures!["😀😀"]),
        ("😀+", "", "😀😀", captures!["😀"]),
        ("\\u{1F600}", "u", "x😀", captures!["😀"]),
        ("[😀-😂]", "u", "😁", captures!["😁"]),
        (
            "[\\ud83d\\ude00-\\ud83d\\ude02]",
            "u",
            "😁",
            captures!["😁"],
        ),
        ("\\ud83d\\ude00", "u", "😀", captures!["😀"]),
        ("\\ud83d", "u", "😀", None),
        ("\\udf06", "u", "\u{1D306}", None),
        ("(?<=^.)a", "u", "😀a", captures!["a"]),
        ("(?<=^.)a", "", "😀a", None),
        ("(?<=^..)a", "", "😀a", captures!["a"]),
        ("\\b.", "u", "😀a", captures!["a"]),
    ]);
    // A lone surrogate is a character of its own in both modes.
    let lone = [0x61, 0xD83D, 0x62, 0xDE00];
    let found = |pattern: &str, flags: &str| exec_units(&compile(pattern, flags), &lone, 0);
    assert_eq!(found("\\ud83d", "u"), Some((1, vec![Some(vec![0xD83D])])));
    assert_eq!(
        found("[\\ud800-\\udfff]b.", "u"),
        Some((1, vec![Some(vec![0xD83D, 0x62, 0xDE00])]))
    );
    assert_eq!(found("\\ude00", ""), Some((3, vec![Some(vec![0xDE00])])));
    assert_eq!(found(".", ""), Some((0, vec![Some(vec![0x61])])));
    assert_eq!(index("\\udf06", "", "\u{1D306}", 0), Some(1));
}

#[test]
fn classes_properties_and_sets_match_their_characters() {
    check(&[
        ("[abc]+", "", "xcabz", captures!["cab"]),
        ("[^abc]+", "", "abxyc", captures!["xy"]),
        ("[]", "", "a", None),
        ("[^]", "", "\n", captures!["\n"]),
        ("[a-c-e]+", "", "b-e d", captures!["b-e"]),
        ("\\d+\\D", "", "ab123c", captures!["123c"]),
        (
            "\\s+",
            "",
            "a \t\n\u{A0}\u{FEFF}\u{2028}b",
            captures![" \t\n\u{A0}\u{FEFF}\u{2028}"],
        ),
        (
            "\\S+",
            "",
            " \u{180E}\u{200B} ",
            captures!["\u{180E}\u{200B}"],
        ),
        ("\\w+", "", "é_aZ09-", captures!["_aZ09"]),
        ("\\W+", "", "ab é!c", captures![" é!"]),
        ("\\p{Lu}+", "u", "abcDEFg", captures!["DEF"]),
        ("\\P{Lu}+", "u", "ABcdE", captures!["cd"]),
        ("\\p{Script=Greek}+", "u", "abc αβγ", captures!["αβγ"]),
        ("\\p{scx=Hira}+", "u", "aあーb", captures!["あー"]),
        ("\\p{sc=Hira}+", "u", "aあーb", captures!["あ"]),
        ("[\\p{L}--\\p{Lu}]+", "v", "ABcdE", captures!["cd"]),
        ("[\\p{L}&&\\p{ASCII}]+", "v", "éabcé", captures!["abc"]),
        ("[[a-z]--[aeiou]]+", "v", "aeixyzo", captures!["xyz"]),
        ("[^[a-z]--[aeiou]]+", "v", "xaeiy", captures!["aei"]),
        ("[\\w--\\d&&[a-f]]", "", "]", None),
        ("[\\d--3]+", "v", "4321", captures!["4"]),
        (
            "[👨\u{200D}👩]+",
            "v",
            "a👩\u{200D}👨b",
            captures!["👩\u{200D}👨"],
        ),
        ("[[😀-😂]--😁]+", "v", "😁😀😂😁", captures!["😀😂"]),
        ("[\\d&&[^3]&&[1-5]]+", "v", "0123456", captures!["12"]),
    ]);
}

#[test]
fn class_string_disjunctions_match_the_longest_string_first() {
    check(&[
        ("[\\q{abc|ab|a}]+", "v", "ababc", captures!["ababc"]),
        ("[\\q{a|ab|abc}]", "v", "abc", captures!["abc"]),
        ("[\\q{ab|a}]b", "v", "ab", captures!["ab"]),
        ("[\\q{ab}c]+", "v", "cabab!", captures!["cabab"]),
        // Single characters come after the strings, and the empty string last.
        ("[\\q{}a]", "v", "a", captures!["a"]),
        ("^[\\q{}]$", "v", "", captures![""]),
        ("[\\q{|ab|c}]x", "v", "abx cx x", captures!["abx"]),
        ("[a\\q{ab}]", "v", "ab", captures!["ab"]),
        // Backwards, a string is read from its end.
        ("(?<=[\\q{abc}])d", "v", "abcd", captures!["d"]),
        ("(?<=[\\q{abc|bc}])d", "v", "xbcd", captures!["d"]),
        ("(?<=^[\\q{bc|abc}])d", "v", "abcd", captures!["d"]),
        // Strings of more than four first characters, read forwards and backwards.
        (
            "(?<=([\\q{ab|xab|cd|ef|gh|ij}]))c",
            "v",
            "xabc",
            captures!["c", "xab"],
        ),
        (
            "[\\q{Ab|cd|ef|gh|ij|k}]+",
            "vi",
            "aBCDk!",
            captures!["aBCDk"],
        ),
        ("[\\q{ab|abc|cd|ef|gh|ij}]", "v", "abcd", captures!["abc"]),
        (
            "(?<=[\\q{ab|abc|cd|ef|gh|ij}x])y",
            "v",
            "zxy",
            captures!["y"],
        ),
    ]);
}

#[test]
fn a_property_of_strings_matches_a_whole_emoji_sequence_before_a_single_code_point() {
    // A family of three, a flag, the flag of England and a thumbs up with a skin tone.
    check(&[
        (
            "^\\p{RGI_Emoji}$",
            "v",
            "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}",
            captures!["\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}"],
        ),
        (
            "\\p{RGI_Emoji}",
            "v",
            "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}x",
            captures!["\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}"],
        ),
        (
            "\\p{RGI_Emoji}",
            "vi",
            "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}x",
            captures!["\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}"],
        ),
        (
            "\\p{RGI_Emoji_ZWJ_Sequence}",
            "v",
            "x\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}",
            captures!["\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}"],
        ),
        (
            "\\p{RGI_Emoji_Flag_Sequence}",
            "v",
            "x\u{1F1EF}\u{1F1F5}x",
            captures!["\u{1F1EF}\u{1F1F5}"],
        ),
        (
            "(?<=\\p{RGI_Emoji_Flag_Sequence})x",
            "v",
            "\u{1F1EF}\u{1F1F5}x",
            captures!["x"],
        ),
        (
            "\\p{Emoji_Keycap_Sequence}",
            "v",
            "1#\u{FE0F}\u{20E3}",
            captures!["#\u{FE0F}\u{20E3}"],
        ),
        (
            "^\\p{RGI_Emoji_Tag_Sequence}$",
            "v",
            "\u{1F3F4}\u{E0067}\u{E0062}\u{E0065}\u{E006E}\u{E0067}\u{E007F}",
            captures!["\u{1F3F4}\u{E0067}\u{E0062}\u{E0065}\u{E006E}\u{E0067}\u{E007F}"],
        ),
        (
            "\\p{Basic_Emoji}",
            "v",
            "\u{A9}\u{FE0F}",
            captures!["\u{A9}\u{FE0F}"],
        ),
        ("\\p{Basic_Emoji}", "v", "a\u{231A}", captures!["\u{231A}"]),
        // A sequence taken out leaves its first code point, an emoji of its own.
        (
            "[\\p{RGI_Emoji}--\\q{\u{1F44D}\u{1F3FD}}]",
            "v",
            "\u{1F44D}\u{1F3FD}",
            captures!["\u{1F44D}"],
        ),
        ("\\p{RGI_Emoji}", "v", "abc", None),
    ]);
}

#[test]
fn intersection_and_subtraction_apply_to_strings_and_code_points_alike() {
    check(&[
        ("[\\q{ab|cd}--\\q{ab}]", "v", "abcd", captures!["cd"]),
        (
            "[\\q{ab|cd|e}&&\\q{cd|e|f}]+",
            "v",
            "abcdef",
            captures!["cde"],
        ),
        ("[\\q{ab|c}--c]+", "v", "cabc", captures!["ab"]),
        ("[[\\q{ab}a-c]--[a\\q{ab}]]+", "v", "abcb", captures!["bcb"]),
        ("[\\q{ab|c}&&[a-c]]+", "v", "abc", captures!["c"]),
        ("[\\q{ab|cd}--\\q{ab|cd}]", "v", "abcd", None),
    ]);
}

#[test]
fn case_insensitive_v_mode_folds_the_strings_of_a_class() {
    check(&[
        (
            "[\\q{KM|ß}]+",
            "vi",
            "km\u{1E9E}Km",
            captures!["km\u{1E9E}Km"],
        ),
        ("[\\q{\\u212Am}]", "vi", "KM", captures!["KM"]),
        ("[\\q{ab}--\\q{AB}]", "vi", "ab", None),
        ("[\\q{ab}&&\\q{Ab}]", "vi", "aB", captures!["aB"]),
        ("[\\q{ab}]", "v", "AB", None),
    ]);
}

#[test]
fn dots_anchors_and_word_boundaries_hold_by_the_flags() {
    check(&[
        (".", "", "\n\r\u{2028}\u{2029}", None),
        (".", "s", "\n", captures!["\n"]),
        (".+", "", "a\u{85}\u{B}\nb", captures!["a\u{85}\u{B}"]),
        ("(?s:.).", "", "\n\n", None),
        ("(?s:.).", "", "\na", captures!["\na"]),
        ("(?-s:.)", "s", "\n", None),
        ("^b", "", "a\nb", None),
        ("^b", "m", "a\nb", captures!["b"]),
        ("^b", "m", "a\rb", captures!["b"]),
        ("^b", "m", "a\u{2028}b", captures!["b"]),
        ("a$", "", "a\nb", None),
        ("a$", "m", "a\nb", captures!["a"]),
        ("(?m:^a)", "", "b\na", captures!["a"]),
        ("(?-m:^a)", "m", "b\na", None),
        ("\\bfoo\\b", "", "afoo foo b", captures!["foo"]),
        ("\\Boo", "", "foo", captures!["oo"]),
        ("\\b", "", "", None),
        ("\\B", "", "", captures![""]),
        ("\\b", "", "é", None),
    ]);
    assert_eq!(index("^$", "m", "a\n\nb", 0), Some(2));
    assert_eq!(index("$", "", "a\n", 0), Some(2));
    assert_eq!(index("$", "m", "a\n", 0), Some(1));
    assert_eq!(index("\\bfoo\\b", "", "afoo foo b", 0), Some(5));
    assert_eq!(index("\\B", "", "ab", 0), Some(1));
}

#[test]
fn the_legacy_syntax_matches_what_browsers_match() {
    check(&[
        ("\\1", "", "\u{1}", captures!["\u{1}"]),
        ("\\0", "", "\0", captures!["\0"]),
        ("\\101", "", "A", captures!["A"]),
        ("\\400", "", " 0", captures![" 0"]),
        ("\\8", "", "8", captures!["8"]),
        ("(a)\\2", "", "a\u{2}", captures!["a\u{2}", "a"]),
        ("[\\b]", "", "\u{8}", captures!["\u{8}"]),
        ("a{", "", "a{", captures!["a{"]),
        ("x{1,2", "", "x{1,2", captures!["x{1,2"]),
        ("\\c", "", "\\c", captures!["\\c"]),
        ("\\c1", "", "\\c1", captures!["\\c1"]),
        ("\\cJ", "", "\n", captures!["\n"]),
        ("[\\c]+", "", "c\\c", captures!["c\\c"]),
        ("[\\c1]", "", "\u{11}", captures!["\u{11}"]),
        ("[\\c_]", "", "\u{1F}", captures!["\u{1F}"]),
        ("\\k", "", "k", captures!["k"]),
        ("\\k<a>", "", "k<a>", captures!["k<a>"]),
        ("\\u{2}", "", "uu", captures!["uu"]),
        ("\\p{L}", "", "p{L}", captures!["p{L}"]),
        ("\\a\\-\\_", "", "a-_", captures!["a-_"]),
        ("[\\d-x]+", "", "x-1y", captures!["x-1"]),
        // A class escape, a hyphen and an atom are those three: the atom starts no range.
        ("[\\d-a-z]+", "", "b", None),
        ("[\\d-a-z]+", "", "z-a1b", captures!["z-a1"]),
        ("[a-\\d-z]+", "", "bz-a1b", captures!["z-a1"]),
        ("[^\\s--z]", "", "a", captures!["a"]),
        ("[\\d-K-k]+", "i", "k-K1a", captures!["k-K1"]),
        ("(?=a)*b", "", "b", captures!["b"]),
        ("(?=a){2}ab", "", "ab", captures!["ab"]),
        ("(?!a)+b", "", "ab", captures!["b"]),
    ]);
}

#[test]
fn a_search_advances_by_code_point_in_unicode_mode_and_by_code_unit_otherwise() {
    // From the middle of a surrogate pair: the legacy mode starts there, and Unicode mode at
    // the pair.
    assert_eq!(index(".", "", "😀", 1), Some(1));
    assert_eq!(index(".", "u", "😀", 1), Some(0));
    assert_eq!(index("", "u", "😀", 1), Some(0));
    assert_eq!(index("a", "u", "😀a", 1), Some(2));
    // A search never tries the middle of a pair in Unicode mode, so half of a character is
    // not found.
    assert_eq!(index("\\ude00", "", "😀😀", 0), Some(1));
    assert_eq!(index("\\ude00", "u", "😀😀", 0), None);
    assert_eq!(index("(?<=\\ud83d)", "", "😀", 0), Some(1));
    assert_eq!(index("(?<=\\ud83d)", "u", "😀", 0), None);
    // Any index up to the length is a place to start; none beyond it.
    assert_eq!(index("", "", "abc", 3), Some(3));
    assert_eq!(index("", "", "abc", 4), None);
    assert_eq!(index("$", "u", "a😀", 1), Some(3));
    assert_eq!(index("a", "g", "aXa", 1), Some(2));
    assert_eq!(index("^a", "", "aa", 1), None);
    assert_eq!(index("^a", "m", "a\na", 1), Some(2));
    assert_eq!(index("(?<=a)a", "", "aa", 1), Some(1));
}

#[test]
fn a_sticky_regexp_matches_only_at_last_index() {
    assert_eq!(index("a", "y", "ba", 0), None);
    assert_eq!(index("a", "y", "ba", 1), Some(1));
    assert_eq!(index("a", "", "ba", 0), Some(1));
    assert_eq!(index("a|^b", "y", "ba", 0), Some(0));
    assert_eq!(index("", "y", "ba", 2), Some(2));
    assert_eq!(index("", "y", "ba", 3), None);
    assert_eq!(index(".", "uy", "😀", 1), Some(0));
    assert_eq!(index("\\ude00", "uy", "😀", 1), None);
    assert_eq!(index("\\ude00", "y", "😀", 1), Some(1));
    assert_eq!(index("(?<=b)a", "y", "ba", 1), Some(1));
}

#[test]
fn a_string_is_matched_as_it_is_stored() {
    let mut heap = Heap::new();
    let narrow = JsString::from_str(&mut heap, "caf\u{E9} \u{FF}!");
    let wide = JsString::from_str(&mut heap, "caf\u{E9} \u{20AC}!");
    assert!(matches!(Input::from(&narrow), Input::Latin1(units) if units.len() == 7));
    assert!(matches!(Input::from(&wide), Input::Utf16(units) if units.len() == 7));
    let program = compile("(\\w+)\\S (.)", "i");
    let found = |string: &JsString| {
        program
            .exec(Input::from(string), 0, &mut AMPLE.clone())
            .unwrap()
            .unwrap()
    };
    assert_eq!(
        found(&narrow).captures,
        [Some(0..6), Some(0..3), Some(5..6)]
    );
    assert_eq!(found(&wide).captures, found(&narrow).captures);
    let empty = JsString::from_str(&mut heap, "");
    assert!(Input::from(&empty).is_empty());
    assert_eq!(
        compile("^$", "").exec(Input::from(&empty), 0, &mut AMPLE.clone()),
        Ok(Some(luna_js::regexp::Match {
            captures: vec![Some(0..0)]
        }))
    );
}

/// Runs `program` on `input` under `budget`: the outcome and what the budget has left.
fn limited(program: &Program, input: &str, mut budget: Budget) -> (Result<bool, Stop>, Budget) {
    let outcome = program.exec(Input::Utf16(&units(input)), 0, &mut budget);
    (outcome.map(|found| found.is_some()), budget)
}

#[test]
fn a_catastrophic_pattern_ends_out_of_fuel_under_a_small_budget() {
    let program = compile("(a+)+$", "");
    let input = format!("{}b", "a".repeat(40));
    let (outcome, left) = limited(
        &program,
        &input,
        Budget {
            fuel: 10_000,
            ..AMPLE
        },
    );
    assert_eq!((outcome, left.fuel), (Err(Stop::Fuel), 0));
    // The same pattern on less of the same input ends by itself, in work that doubles with
    // each `a`.
    let used = |count: usize| {
        let (outcome, left) = limited(&program, &format!("{}b", "a".repeat(count)), AMPLE);
        assert_eq!(outcome, Ok(false));
        AMPLE.fuel - left.fuel
    };
    assert!(
        used(12) > 3 * used(10) && used(12) < 5 * used(10),
        "{} {}",
        used(10),
        used(12)
    );
}

#[test]
fn fuel_is_a_unit_an_instruction_and_a_unit_a_character_or_group_within_one() {
    let used = |pattern: &str, flags: &str, input: &str| {
        let program = compile(pattern, flags);
        let (wide, left) = limited(&program, input, AMPLE);
        let bytes: Vec<u8> = input.bytes().collect();
        let mut narrow = AMPLE;
        if input.is_ascii() {
            // The storage of the input changes nothing.
            assert_eq!(
                program
                    .exec(Input::Latin1(&bytes), 0, &mut narrow)
                    .map(|found| found.is_some()),
                wide
            );
            assert_eq!(narrow, left);
        }
        assert_eq!(left.memory, AMPLE.memory);
        AMPLE.fuel - left.fuel
    };
    // A unit for the whole match, before anything runs; save_start; three times split, char
    // and goto; a split and a char that fails; then char, save_end and match.
    assert_eq!(used("a*b", "", "aaab"), 1 + 15);
    // A failed start costs what ran, and the next start begins again.
    assert_eq!(used("b", "", "aab"), 1 + 2 + 2 + 4);
    assert_eq!(used("b", "y", "aab"), 1 + 2);
    // A back reference costs its instruction and each character it compares: one more
    // than the characters written out.
    assert_eq!(used("(aa)aa", "y", "aaaa"), 2 + 9);
    assert_eq!(used("(aa)\\1", "y", "aaaa"), 2 + 10);
    // A reset costs each group it resets: two here, in ten instructions.
    assert_eq!(used("(?:(a)|(b))*", "y", ""), 3 + 11);
    // Every group costs a unit when an exec starts, whatever the match then reads: here
    // save_start, split, char, goto, save_end and match.
    let many = compile(&format!("a|{}", "()".repeat(2000)), "y");
    assert_eq!(limited(&many, "a", AMPLE).1.fuel, AMPLE.fuel - 2001 - 6);
    assert_eq!(
        limited(
            &many,
            "a",
            Budget {
                fuel: 2000,
                ..AMPLE
            }
        ),
        (Err(Stop::Fuel), Budget { fuel: 0, ..AMPLE })
    );
    let mut past = AMPLE;
    assert_eq!(many.exec(Input::Utf16(&units("a")), 2, &mut past), Ok(None));
    assert_eq!(past.fuel, AMPLE.fuel - 2001);
    // Fuel that is exactly enough is enough, and one unit less is not.
    let program = compile("a*b", "");
    assert_eq!(
        limited(&program, "aaab", Budget { fuel: 16, ..AMPLE }),
        (Ok(true), Budget { fuel: 0, ..AMPLE })
    );
    assert_eq!(
        limited(&program, "aaab", Budget { fuel: 15, ..AMPLE }).0,
        Err(Stop::Fuel)
    );
    assert_eq!(
        limited(&program, "aaab", Budget { fuel: 0, ..AMPLE }).0,
        Err(Stop::Fuel)
    );
}

#[test]
fn a_reference_by_name_costs_a_unit_for_each_group_of_the_name_it_looks_at() {
    let used = |pattern: &str, input: &str| {
        let (outcome, left) = limited(&compile(pattern, "y"), input, AMPLE);
        assert_eq!(outcome, Ok(true), "/{pattern}/ on {input:?}");
        AMPLE.fuel - left.fuel
    };
    let named = "(?:(?<a>x)|(?<a>y)|(?<a>z))\\k<a>";
    let numbered = |group: u32| format!("(?:(?<a>x)|(?<a>y)|(?<a>z))\\{group}");
    // The first group of the name that took part ends the look: one, two or three groups.
    assert_eq!(used(named, "xx"), used(&numbered(1), "xx"));
    assert_eq!(used(named, "yy"), used(&numbered(2), "yy") + 1);
    assert_eq!(used(named, "zz"), used(&numbered(3), "zz") + 2);
    // Three groups; save_start; the reference, which looks at both groups and finds
    // neither; save_end and match.
    assert_eq!(used("(?:(?<a>x)|(?<a>y)){0}\\k<a>", ""), 3 + 1 + 2 + 1 + 1);
    // A name that many groups have is paid for each time it is read.
    let groups = vec!["(?<a>x)"; 2000].join("|");
    let program = compile(&format!("(?:{groups}){{0}}(?:\\k<a>b)*"), "y");
    let input = "b".repeat(1000);
    let budget = Budget {
        fuel: 100_000,
        ..AMPLE
    };
    assert_eq!(limited(&program, &input, budget).0, Err(Stop::Fuel));
    let (outcome, left) = limited(&program, &input, AMPLE);
    assert_eq!(outcome, Ok(true));
    assert!(AMPLE.fuel - left.fuel > 2000 * 1000);
}

#[test]
fn the_matcher_backtracks_a_million_alternatives_without_rust_recursion() {
    let run = || {
        let program = compile("(?:a|b)*c", "y");
        let million = "a".repeat(1_000_000);
        // Each `a` leaves two alternatives: the `b` and the end of the loop. All of them are
        // tried when the `c` is not there.
        let (outcome, left) = limited(&program, &format!("{million}d"), AMPLE);
        assert_eq!(outcome, Ok(false));
        assert!(AMPLE.fuel - left.fuel > 6_000_000);
        assert_eq!(limited(&program, &format!("{million}c"), AMPLE).0, Ok(true));
        // A loop a million deep in nesting of its own making: each iteration inside the
        // lookahead of the one before.
        let nested = compile("(?:(?=(a))a)*b", "y");
        assert_eq!(limited(&nested, &format!("{million}b"), AMPLE).0, Ok(true));
    };
    std::thread::Builder::new()
        .stack_size(256 * 1024)
        .spawn(run)
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn a_stack_past_its_memory_ends_the_match() {
    let program = compile("(?:a|b)*c", "y");
    let input = format!("{}c", "a".repeat(100_000));
    // Eight bytes for each end of the whole match; sixteen for each alternative, two for
    // each `a` and two more where the `c` is; eight for the start of the match, saved.
    let needed = 8 * 2 + 16 * (2 * 100_000 + 2) + 8;
    assert_eq!(
        limited(
            &program,
            &input,
            Budget {
                memory: needed,
                ..AMPLE
            }
        )
        .0,
        Ok(true)
    );
    let (outcome, left) = limited(
        &program,
        &input,
        Budget {
            memory: needed - 1,
            ..AMPLE
        },
    );
    assert_eq!((outcome, left.memory), (Err(Stop::Memory), needed - 1));
    assert_eq!(
        limited(&program, &input, Budget { memory: 0, ..AMPLE }).0,
        Err(Stop::Memory)
    );
    // A counted loop without alternatives holds its counter and nothing more, however long
    // it runs: three slots, each saved once.
    let counted = compile("^a{100000}c$", "");
    assert_eq!(
        limited(
            &counted,
            &input,
            Budget {
                memory: 8 * 3 + 8 * 3,
                ..AMPLE
            }
        )
        .0,
        Ok(true)
    );
    assert_eq!(
        limited(
            &counted,
            &input,
            Budget {
                memory: 8 * 3 + 8 * 3 - 1,
                ..AMPLE
            }
        )
        .0,
        Err(Stop::Memory)
    );
    // Captures set again and again between two alternatives are saved once.
    let captures = compile("(?:(a)(a)(a)(a)){25000}c", "y");
    assert_eq!(
        limited(
            &captures,
            &input,
            Budget {
                memory: 8 * 11 + 8 * 11,
                ..AMPLE
            }
        )
        .0,
        Ok(true)
    );
}

/// What reads the tests of test262: enough of JavaScript's literals to take a pattern, a
/// string and an array of strings from a line.
mod test262 {
    /// A string literal at the start of `source`: its code units and what follows it.
    pub fn string(source: &str) -> Option<(Vec<u16>, &str)> {
        let quote = source
            .chars()
            .next()
            .filter(|quote| *quote == '"' || *quote == '\'')?;
        let mut units = Vec::new();
        let mut rest = source[1..].chars();
        loop {
            let character = rest.next()?;
            if character == quote {
                return Some((units, rest.as_str()));
            }
            let hex = |rest: &mut std::str::Chars<'_>, count: usize| {
                let digits: String = rest.by_ref().take(count).collect();
                u32::from_str_radix(&digits, 16)
                    .ok()
                    .filter(|_| digits.len() == count)
            };
            let code = match character {
                '\\' => match rest.next()? {
                    'n' => 0x0A,
                    't' => 0x09,
                    'r' => 0x0D,
                    'b' => 0x08,
                    'f' => 0x0C,
                    'v' => 0x0B,
                    '0' => 0x00,
                    'x' => hex(&mut rest, 2)?,
                    'u' if rest.as_str().starts_with('{') => {
                        let digits: String = rest
                            .by_ref()
                            .skip(1)
                            .take_while(|digit| *digit != '}')
                            .collect();
                        u32::from_str_radix(&digits, 16).ok()?
                    }
                    'u' => hex(&mut rest, 4)?,
                    other => u32::from(other),
                },
                other => u32::from(other),
            };
            match char::from_u32(code) {
                Some(character) => units.extend(character.encode_utf16(&mut [0; 2]).iter()),
                None => units.push(code as u16),
            }
        }
    }

    /// A regular expression literal at the start of `source`: its pattern, its flags and
    /// what follows.
    pub fn regexp(source: &str) -> Option<(&str, &str, &str)> {
        let body = source.strip_prefix('/')?;
        let (mut in_class, mut escaped) = (false, false);
        let end = body.char_indices().find_map(|(index, character)| {
            match character {
                _ if escaped => escaped = false,
                '\\' => escaped = true,
                '[' => in_class = true,
                ']' => in_class = false,
                '/' if !in_class => return Some(index),
                _ => {}
            }
            None
        })?;
        let after = &body[end + 1..];
        let flags = after
            .find(|flag: char| !flag.is_ascii_lowercase())
            .unwrap_or(after.len());
        (end > 0).then_some((&body[..end], &after[..flags], &after[flags..]))
    }

    /// An array literal of strings and `undefined` at the start of `source`.
    pub fn array(source: &str) -> Option<(Vec<Option<Vec<u16>>>, &str)> {
        let mut rest = source.strip_prefix('[')?.trim_start();
        let mut items = Vec::new();
        loop {
            if let Some(rest) = rest.strip_prefix(']') {
                return Some((items, rest));
            }
            if let Some(after) = rest.strip_prefix("undefined") {
                items.push(None);
                rest = after;
            } else {
                let (item, after) = string(rest)?;
                items.push(Some(item));
                rest = after;
            }
            rest = rest.trim_start();
            rest = rest.strip_prefix(',').unwrap_or(rest).trim_start();
        }
    }

    /// Every file under `directory` of the cached test262, in order.
    pub fn files(directory: &str) -> Vec<std::path::PathBuf> {
        let home = std::env::var_os("HOME").expect("HOME is set");
        let root = std::path::Path::new(&home)
            .join(".cache/luna/test262/test")
            .join(directory);
        let (mut files, mut directories) = (Vec::new(), vec![root]);
        while let Some(directory) = directories.pop() {
            let entries = std::fs::read_dir(&directory)
                .unwrap_or_else(|error| panic!("{}: {error}", directory.display()));
            for path in entries.map(|entry| entry.unwrap().path()) {
                match path.is_dir() {
                    true => directories.push(path),
                    false => files.push(path),
                }
            }
        }
        files.sort();
        files
    }
}

/// A match a test of test262 states: the pattern and flags, the input, and the captures it
/// expects with the index when it gives one, or no match, or only that there is one.
struct Stated<'a> {
    pattern: &'a str,
    flags: &'a str,
    input: Vec<u16>,
    captures: Option<Vec<Option<Vec<u16>>>>,
    index: Option<usize>,
    only_whether: bool,
}

/// The matches the lines of a test state, in the forms the tests are written in.
fn stated(text: &str) -> Vec<Stated<'_>> {
    // `"input".match(/pattern/flags)` or `/pattern/flags.exec("input")`, and what follows.
    fn call(source: &str) -> Option<(&str, &str, Vec<u16>, &str)> {
        if let Some((input, rest)) = test262::string(source) {
            let (pattern, flags, rest) = test262::regexp(rest.strip_prefix(".match(")?)?;
            // With `g`, `match` gives every match and not the captures of the first.
            return (!flags.contains('g')).then_some((
                pattern,
                flags,
                input,
                rest.strip_prefix(')')?,
            ));
        }
        let (pattern, flags, rest) = test262::regexp(source)?;
        let (input, rest) = test262::string(rest.strip_prefix(".exec(")?)?;
        Some((pattern, flags, input, rest.strip_prefix(')')?))
    }
    // `/pattern/flags.test("input")`, and what follows.
    fn test(source: &str) -> Option<(&str, &str, Vec<u16>, &str)> {
        let (pattern, flags, rest) = test262::regexp(source)?;
        let (input, rest) = test262::string(rest.strip_prefix(".test(")?)?;
        Some((pattern, flags, input, rest.strip_prefix(')')?))
    }
    fn whether<'a>(
        (pattern, flags, input, _): (&'a str, &'a str, Vec<u16>, &str),
        matches: bool,
    ) -> Stated<'a> {
        Stated {
            pattern,
            flags,
            input,
            captures: matches.then(Vec::new),
            index: None,
            only_whether: true,
        }
    }
    let mut found = Vec::new();
    let mut executed: Option<(&str, &str, Vec<u16>)> = None;
    let mut expected = None;
    for line in text.lines().map(str::trim) {
        if let Some(rest) = line.strip_prefix("assert.compareArray(") {
            // The call and the array come in either order.
            let call_first = call(rest).and_then(|(pattern, flags, input, rest)| {
                let (captures, _) = test262::array(rest.strip_prefix(',')?.trim_start())?;
                Some(Stated {
                    pattern,
                    flags,
                    input,
                    captures: Some(captures),
                    index: None,
                    only_whether: false,
                })
            });
            let array_first = || {
                let (captures, rest) = test262::array(rest)?;
                let (pattern, flags, input, _) = call(rest.strip_prefix(',')?.trim_start())?;
                Some(Stated {
                    pattern,
                    flags,
                    input,
                    captures: Some(captures),
                    index: None,
                    only_whether: false,
                })
            };
            found.extend(call_first.or_else(array_first));
        } else if let Some(rest) = line.strip_prefix("assert.sameValue(") {
            if let Some((pattern, flags, input, rest)) = call(rest) {
                if rest.trim_start_matches([',', ' ']).starts_with("null") {
                    found.push(Stated {
                        pattern,
                        flags,
                        input,
                        captures: None,
                        index: None,
                        only_whether: false,
                    });
                }
            } else if let Some(tested) = test(rest) {
                let stated = tested.3.trim_start_matches([',', ' ']);
                let matches = [("true", true), ("false", false)]
                    .into_iter()
                    .find(|(text, _)| stated.starts_with(text));
                found.extend(matches.map(|(_, matches)| whether(tested, matches)));
            }
        } else if let Some(rest) = line.strip_prefix("assert(") {
            let negated = rest.strip_prefix('!');
            found.extend(
                test(negated.unwrap_or(rest)).map(|tested| whether(tested, negated.is_none())),
            );
        } else if let Some(rest) = line.strip_prefix("var __executed = ") {
            executed = call(rest)
                .filter(|call| call.3 == ";")
                .map(|(pattern, flags, input, _)| (pattern, flags, input));
        } else if let Some(rest) = line.strip_prefix("var __expected = ") {
            expected = test262::array(rest)
                .filter(|(_, rest)| *rest == ";")
                .map(|(captures, _)| captures);
        } else if let Some(rest) = line.strip_prefix("__expected.index = ") {
            let index = rest.trim_end_matches(';').parse().ok();
            if let (Some((pattern, flags, input)), Some(captures), Some(_)) =
                (executed.take(), expected.take(), index)
            {
                found.push(Stated {
                    pattern,
                    flags,
                    input,
                    captures: Some(captures),
                    index,
                    only_whether: false,
                });
            }
        }
    }
    found
}

#[test]
#[ignore = "reads test262 from ~/.cache/luna/test262"]
fn the_matches_test262_states_are_found() {
    let (mut checked, mut wrong) = (0, Vec::new());
    for path in test262::files("built-ins/RegExp")
        .into_iter()
        .chain(test262::files("built-ins/String/prototype/match"))
    {
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        for case in stated(&text) {
            let name = format!(
                "{}: /{}/{}",
                path.file_name().unwrap().to_string_lossy(),
                case.pattern,
                case.flags
            );
            let flags = Flags::parse(&units(case.flags)).unwrap();
            let compiled = Program::compile(&units(case.pattern), flags, &mut AMPLE.clone());
            let program = match compiled.expect("the budget is ample") {
                Ok(program) => program,
                Err(error) => {
                    wrong.push(format!("{name}: {error}"));
                    continue;
                }
            };
            let found = exec_units(&program, &case.input, 0);
            let index = found.as_ref().map(|found| found.0);
            let captures = found.map(|found| {
                if case.only_whether {
                    Vec::new()
                } else {
                    found.1
                }
            });
            if captures != case.captures || (case.index.is_some() && index != case.index) {
                let input = String::from_utf16_lossy(&case.input);
                wrong.push(format!(
                    "{name} on {input:?}: {captures:04X?} at {index:?}, not {:04X?} at {:?}",
                    case.captures, case.index
                ));
            }
            checked += 1;
        }
    }
    assert!(
        wrong.is_empty(),
        "{} of {checked}:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
    assert!(checked >= 400, "{checked} matches");
}

#[test]
#[ignore = "reads test262 from ~/.cache/luna/test262"]
fn the_classes_of_test262_match_their_strings_and_no_others() {
    let (mut checked, mut wrong) = (0, Vec::new());
    let strings = test262::files("built-ins/RegExp/property-escapes/generated/strings");
    for path in test262::files("built-ins/RegExp/unicodeSets/generated")
        .into_iter()
        .chain(strings)
    {
        let text = std::fs::read_to_string(&path).unwrap();
        let Some(literal) = text.split("regExp: ").nth(1) else {
            continue;
        };
        let (pattern, flags, _) = test262::regexp(literal).expect("a regular expression literal");
        let flags_set = Flags::parse(&units(flags)).unwrap();
        let compiled = Program::compile(&units(pattern), flags_set, &mut AMPLE.clone());
        let program = match compiled.expect("the budget is ample") {
            Ok(program) => program,
            Err(error) => panic!("/{pattern}/{flags}: {error}"),
        };
        // As test262's harness checks them: all the strings joined, and each alone only when
        // the joined ones are not as the list says. Strings that must not match can match
        // one after another: a ZWJ sequence then a skin tone are two emoji.
        for (list, matches) in [("matchStrings: ", true), ("nonMatchStrings: ", false)] {
            let Some(list) = text.split(list).nth(1) else {
                continue;
            };
            let (strings, _) = test262::array(list).expect("an array of strings");
            let strings: Vec<Vec<u16>> = strings.into_iter().flatten().collect();
            checked += strings.len();
            if exec_units(&program, &strings.concat(), 0).is_some() == matches {
                continue;
            }
            for string in strings {
                if exec_units(&program, &string, 0).is_some() != matches {
                    wrong.push(format!(
                        "/{pattern}/{flags} on {:?} should be {matches}",
                        String::from_utf16_lossy(&string)
                    ));
                }
            }
        }
    }
    assert!(
        wrong.is_empty(),
        "{} of {checked}:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
    assert!(checked > 500, "{checked} strings");
}

#[test]
fn a_compile_and_a_match_draw_more_fuel_as_they_need_it_and_use_the_same() {
    let pattern = units("(\\p{Lu}|[a-z])+\\d");
    let flags = Flags::parse(&units("u")).unwrap();
    let input = units(&format!("{}x", "ab".repeat(200)));
    let mut whole = AMPLE;
    let program = Program::compile(&pattern, flags, &mut whole)
        .unwrap()
        .unwrap();
    let compiled = AMPLE.fuel - whole.fuel;
    let found = program.exec(Input::Utf16(&input), 0, &mut whole).unwrap();
    let matched = AMPLE.fuel - compiled - whole.fuel;
    assert_eq!(found, None);
    // Drawn seven units at a time, from nothing: the same work, the same fuel.
    let (mut drawn, mut given) = (0u64, 0u64);
    let mut refill = |wanted: u64| {
        drawn += 1;
        given += wanted.max(7);
        wanted.max(7)
    };
    let mut empty = Budget { fuel: 0, ..AMPLE };
    let again = Program::compile_drawing(&pattern, flags, &mut empty, &mut refill);
    let again = again.unwrap().unwrap();
    let left = empty.fuel;
    let found = again.exec_drawing(Input::Utf16(&input), 0, &mut empty, &mut refill);
    assert_eq!(found, Ok(None));
    let _ = left;
    assert_eq!(given - empty.fuel, compiled + matched);
    assert!(drawn > 1000, "{drawn}");
    // A refill that runs dry ends the match out of fuel, with nothing left.
    let mut dry = Budget { fuel: 0, ..AMPLE };
    let mut some = 100u64;
    let mut limited = |wanted: u64| {
        let given = wanted.min(some);
        some -= given;
        given
    };
    let found = program.exec_drawing(Input::Utf16(&input), 0, &mut dry, &mut limited);
    assert_eq!((found, dry.fuel), (Err(Stop::Fuel), 0));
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
fn a_catastrophic_pattern_ends_with_termination_under_a_small_budget() {
    let mut host = luna_js::testing::Host::new();
    host.run("setup.js", "var input = 'a'.repeat(40) + 'b';")
        .unwrap();
    host.rt.refuel(10_000);
    let thrown = host.run("work.js", "/(a+)+$/.test(input);").unwrap_err();
    assert_eq!(thrown.terminated, Some(luna_js::limits::Terminated::Fuel));
    // Neither a match nor an exception a script sees: a `catch` does not run.
    host.rt.refuel(10_000);
    let source = "try { /(a+)+$/.test(input); } catch (e) { print('caught'); }";
    let thrown = host.run("work.js", source).unwrap_err();
    assert_eq!(thrown.terminated, Some(luna_js::limits::Terminated::Fuel));
    assert_eq!(host.take_output(), "");
}

#[test]
fn last_index_advances_by_code_point_in_unicode_mode_and_by_code_unit_otherwise() {
    // Node 24.
    let source = r#"
        var r = /(?:)/gu, s = '😀x';
        r.exec(s); print(r.lastIndex); r.lastIndex = 0; print(s.replace(r, '-'));
        var b = /(?:)/g; print(s.replace(b, '-').length, escape(s.replace(b, '-')));
        var m = s.match(/(?:)/gu); print(m.length);
        print('aaa'.match(/a*?/g).length, 'abc'.split(/(?:)/u).length, '😀'.split(/(?:)/u).length, '😀'.split(/(?:)/).length);
        var u = /\udf06/u; print(u.exec('𝌆'), /\udf06/.exec('𝌆') !== null);
        var e = /a?/g; e.lastIndex = 1; print(e.exec('xa').index, e.lastIndex);
    "#;
    let expected = r#"0
-😀-x-
7 -%uD83D-%uDE00-x-
3
4 3 1 2
null true
1 2
"#;
    assert_eq!(printed(source), expected);
}

#[test]
fn exec_result_has_index_input_groups_and_with_d_indices() {
    // Node 24.
    let source = r#"
        var r = /(?<year>\d{4})-(?<month>\d{2})|(?<word>x)/d;
        var m = r.exec('on 2024-05!');
        print(m.length, m.index, m.input, m[0], m[1], m[2], m[3]);
        print(Object.keys(m).join(), Object.getPrototypeOf(m.groups), Object.keys(m.groups).join(), m.groups.year, m.groups.word);
        print(m.indices.length, m.indices[0].join(), m.indices[1].join(), m.indices[3], m.indices.groups.month.join(), Object.keys(m.indices).join());
        var plain = /b(c)?/.exec('abd');
        print(plain.groups, plain.indices, plain[1], plain.index, Object.keys(plain).join());
        print(/x/.exec('y'), /x/g.exec('x').length);
        var g = /(?<a>.)/g; g.exec('pq'); print(g.lastIndex, g.exec('pq').groups.a, g.lastIndex, g.exec('pq'), g.lastIndex);
    "#;
    let expected = r#"4 3 on 2024-05! 2024-05 2024 05 undefined
0,1,2,3,index,input,groups,indices null year,month,word 2024 undefined
4 3,10 3,7 undefined 8,10 0,1,2,3,groups
undefined undefined undefined 1 0,1,index,input,groups
null 1
1 q 2 null 0
"#;
    assert_eq!(printed(source), expected);
}

#[test]
fn duplicate_named_groups_fill_groups_with_the_group_that_participated() {
    // Node 24.
    let source = r#"
        var r = /(?:(?<n>a)|(?<n>b))c/;
        var m = r.exec('bc'); print(m.groups.n, m[1], m[2], Object.keys(m.groups).join());
        m = r.exec('ac'); print(m.groups.n, m[1], m[2]);
        print('xbc'.replace(r, '[$<n>]'), /(?:(?<n>a)|(?<n>b))c/d.exec('bc').indices.groups.n.join());
    "#;
    let expected = r#"b undefined b n
a a undefined
x[b] 0,1
"#;
    assert_eq!(printed(source), expected);
}

#[test]
fn replace_substitutes_dollar_forms_and_named_groups_and_calls_a_function_replacer_with_groups() {
    // Node 24.
    let source = r#"
        var s = 'John Smith, Jane Doe';
        print(s.replace(/(\w+)\s(\w+)/, '$2 $1'), s.replace(/(\w+)\s(\w+)/g, '$2, $1'));
        print('abc'.replace(/b/, "[$$|$&|$`|$'|$0|$1|$01|$10|$<x>|$]"));
        print('abc'.replace(/(b)/, '[$1|$01|$10|$11|$2|$00]'));
        print('2024-05'.replace(/(?<y>\d+)-(?<m>\d+)/, '$<m>/$<y> $<none>|$<y'));
        print('x-y'.replace(/(?<a>.)-(?<b>.)/, function (all, a, b, index, input, groups) {
            return [all, a, b, index, input, typeof groups, groups.a, groups.b, arguments.length].join('|');
        }));
        print('a1b2'.replace(/\d/g, function (d, i) { return '<' + d + i + '>'; }), 'aaa'.replace(/a/g, '$&$&'));
        print('abc'.replace('b', '$&$`$\''), 'aXbXc'.replaceAll('X', function (m, i, s) { return i; }), 'aaa'.replaceAll('', '-'));
        print('a.b.c'.replaceAll('.', '$$'), 'xyz'.replace(/y/, function () { return '$&'; }));
        try { 'a'.replaceAll(/a/, 'b'); } catch (e) { print(e.constructor === TypeError); }
        print('aAa'.replaceAll(/a/gi, 'z'), 'abc'.replace(/(?:)/g, '-'));
    "#;
    let expected = r#"Smith John, Jane Doe Smith, John, Doe, Jane
a[$|b|a|c|$0|$1|$01|$10|$<x>|$]c
a[b|b|b0|b1|$2|$00]c
05/2024 |$<y
x-y|x|y|0|x-y|object|x|y|6
a<11>b<23> aaaaaa
abacc a1b3c -a-a-a-
a$b$c x$&z
true
zzz -a-b-c-
"#;
    assert_eq!(printed(source), expected);
}

#[test]
fn split_constructs_its_splitter_through_the_species_constructor() {
    // Node 24.
    let source = r#"
        var seen = [];
        function Splitter(source, flags) { seen.push('construct ' + (source === r) + ' ' + flags); return new RegExp(source, flags); }
        var r = /-/g;
        r.constructor = {};
        r.constructor[Symbol.species] = Splitter;
        print('a-b-c'.split(r).join('|'), seen.join(', '));
        r.constructor = undefined; print('a-b'.split(r).join('|'));
        r.constructor = 1; try { 'a-b'.split(r); } catch (e) { print(e.constructor === TypeError); }
        print('a1b22c'.split(/(\d)\d?/).join('|'), 'abc'.split(/b/, 1).join('|'), ''.split(/x/).length, ''.split(/(?:)/).length);
        print('A<B>bold</B>and<CODE>coded</CODE>'.split(/<(\/)?([^<>]+)>/).join(','));
        print('test'.split(/(?:)/, 2).join(), 'a,b'.split(',', -1).join('|'), 'ab'.split(/(?=b)/y).join('|'));
    "#;
    let expected = r#"a|b|c construct true gy
a|b
true
a|1|b|2|c a 1 0
A,,B,bold,/,B,and,,CODE,coded,/,CODE,
t,e a|b a|b
"#;
    assert_eq!(printed(source), expected);
}

#[test]
fn match_all_throws_for_a_non_global_regexp() {
    // Node 24.
    let source = r#"
        try { 'abc'.matchAll(/b/); } catch (e) { print(e.constructor === TypeError); }
        try { /b/[Symbol.matchAll]('abc').next(); print('symbol is fine'); } catch (e) { print('threw'); }
        var it = 'a1b22'.matchAll(/\d+/g);
        var first = it.next(), second = it.next(), third = it.next();
        print(first.value[0], first.value.index, first.done, second.value[0], second.done, third.value, third.done);
        print(Object.prototype.toString.call(it), typeof it[Symbol.iterator], it[Symbol.iterator]() === it);
        var proto = Object.getPrototypeOf(it); print(Object.getOwnPropertyNames(proto).join(), proto[Symbol.toStringTag]);
        var lone = 'xx'.matchAll('x'); print(lone.next().value.index, lone.next().value.index, lone.next().done);
    "#;
    let expected = r#"true
symbol is fine
1 1 false 22 false undefined true
[object RegExp String Iterator] function true
next RegExp String Iterator
0 1 true
"#;
    assert_eq!(printed(source), expected);
}

#[test]
fn regexp_escape_escapes_a_leading_digit_or_letter_and_every_syntax_character() {
    // Node 24.
    let source = r#"
        print(RegExp.escape('foo'), RegExp.escape('1a'), RegExp.escape('^$\\.*+?()[]{}|/'), RegExp.escape('a-b,c=d'));
        print(RegExp.escape(' \t\n\v\f\r ﻿'), RegExp.escape('\uD800x\uDC00'), RegExp.escape('😀'), RegExp.escape('_x é'));
        try { RegExp.escape(1); } catch (e) { print(e.constructor === TypeError); }
        print(RegExp.escape.length, RegExp.escape.name);
    "#;
    let expected = r#"\x66oo \x31a \^\$\\\.\*\+\?\(\)\[\]\{\}\|\/ \x61\x2db\x2cc\x3dd
\x20\t\n\v\f\r\u2028\ufeff \ud800x\udc00 😀 _x\x20é
true
1 escape
"#;
    assert_eq!(printed(source), expected);
}

#[test]
fn the_flags_getter_reads_each_flag_property_in_order() {
    // Node 24, but for the order the flags are read in, which is ECMA-262's: Node reads `sticky` before `unicodeSets`.
    let source = r#"
        var read = [];
        var fake = {};
        var names = ['hasIndices', 'global', 'ignoreCase', 'multiline', 'dotAll', 'unicode', 'unicodeSets', 'sticky'];
        function getter(name) { return function () { read.push(name); return name !== 'unicode'; }; }
        for (var i = 0; i < names.length; i++) Object.defineProperty(fake, names[i], { get: getter(names[i]) });
        var get = Object.getOwnPropertyDescriptor(RegExp.prototype, 'flags').get;
        print(get.call(fake), read.join(','));
        print(/a/gimsuyd.flags, /a/v.flags, RegExp.prototype.flags, new RegExp('a', 'ymig').flags);
        try { get.call(1); } catch (e) { print(e.constructor === TypeError); }
        print(RegExp.prototype.global, RegExp.prototype.source, String(RegExp.prototype), /a\/b[/]\n/.source, new RegExp('/', 'g').source, new RegExp('\n').source, new RegExp('').source);
        try { Object.getOwnPropertyDescriptor(RegExp.prototype, 'global').get.call({}); } catch (e) { print(e.constructor === TypeError); }
        print(new RegExp('\\\n').source, new RegExp('[]/').source, new RegExp('\u2028').source, new RegExp('\\\u2029').source);
    "#;
    let expected = r#"dgimsvy hasIndices,global,ignoreCase,multiline,dotAll,unicode,unicodeSets,sticky
dgimsuy v  gimy
true
undefined (?:) /(?:)/ a\/b[/]\n \/ \n (?:)
true
\n []\/ \u2028 \u2029
"#;
    assert_eq!(printed(source), expected);
}

#[test]
fn regexp_literals_create_a_new_object_each_evaluation() {
    // Node 24.
    let source = r#"
        function f() { return /a/g; }
        var a = f(), b = f();
        print(a === b, a.lastIndex, Object.getPrototypeOf(a) === RegExp.prototype, a.source, a.flags);
        a.lastIndex = 3; print(b.lastIndex, a.test('a'), a.lastIndex);
        var c = []; for (var i = 0; i < 3; i++) c.push(/x/); print(c[0] === c[1], c[1] === c[2]);
        print(String(/x/y), Object.prototype.toString.call(/x/), /x/ instanceof RegExp, typeof /x/, Object.getOwnPropertyNames(/x/).join());
        var d = Object.getOwnPropertyDescriptor(/x/, 'lastIndex'); print(d.writable, d.enumerable, d.configurable);
    "#;
    let expected = r#"false 0 true a g
0 false 0
false false
/x/y [object RegExp] true object lastIndex
true false false
"#;
    assert_eq!(printed(source), expected);
}

#[test]
fn compile_reinitializes_a_regexp_in_place_and_returns_it() {
    // Node 24.
    let source = r#"
        var r = /a+/g;
        r.lastIndex = 2;
        var same = r.compile('b', 'i');
        print(same === r, r.source, r.flags, r.lastIndex, r.test('B'), r.global);
        print(r.compile(/c/y) === r, r.source, r.flags, r.compile().source, r.compile(undefined, 'g').flags);
        try { r.compile(/c/, 'g'); } catch (e) { print(e.constructor === TypeError, r.source); }
        try { r.compile('(', ''); } catch (e) { print(e.constructor === SyntaxError, r.source); }
        try { RegExp.prototype.compile.call({}, 'a'); } catch (e) { print(e.constructor === TypeError); }
        Object.defineProperty(r, 'lastIndex', { writable: false, value: 5 });
        try { r.compile('d'); } catch (e) { print(e.constructor === TypeError, r.source, r.lastIndex); }
        print(RegExp.prototype.compile.length, RegExp.prototype.compile.name);
    "#;
    let expected = r#"true b i 0 true false
true c y (?:) g
true (?:)
true (?:)
true
true d 5
2 compile
"#;
    assert_eq!(printed(source), expected);
}

/// Whether compiling `source` as a script fails with a `SyntaxError`.
fn early_error(source: &str) -> bool {
    let mut host = luna_js::testing::Host::new();
    let compiled = host
        .rt
        .compile("test.js", source, luna_js::front::Goal::Script);
    compiled.is_err_and(|thrown| host.describe(&thrown).starts_with("SyntaxError"))
}

#[test]
fn a_negated_class_that_may_contain_strings_is_an_early_error() {
    for source in [
        "/[^\\q{ab}]/v",
        "/[^[\\q{a|bc}]]/v",
        "/[^\\q{a|bc}--\\q{a}]/v",
        "/\\P{RGI_Emoji}/v",
        "/[^\\p{RGI_Emoji}]/v",
    ] {
        assert!(early_error(source), "{source}");
    }
    // A class of single characters may be negated, and so may a string disjunction of them.
    for source in ["/[^\\q{a|b}]/v", "/[^[a-z]&&\\q{x}]/v", "/[^ab]/v"] {
        assert!(!early_error(source), "{source}");
    }
}

#[test]
fn a_property_of_strings_without_the_v_flag_is_an_early_error() {
    for source in [
        "/\\p{RGI_Emoji}/u",
        "/\\p{Basic_Emoji}/u",
        "/[\\p{RGI_Emoji_Flag_Sequence}]/u",
    ] {
        assert!(early_error(source), "{source}");
    }
    // Outside Unicode mode `\p` is the letter.
    assert!(!early_error("/\\p{RGI_Emoji}/"));
}

#[test]
fn a_global_match_with_an_empty_match_advances_last_index() {
    // Node 24; sticky matches with it.
    let source = r#"
        var g = /a*/g, s = 'baab', found = [];
        var m; while ((m = g.exec(s)) !== null && found.length < 10) { found.push(m.index + ':' + m[0] + ':' + g.lastIndex); if (m[0] === '') g.lastIndex++; }
        print(found.join(' '));
        print('baab'.match(/a*/g).join('|'), 'baab'.replace(/a*/g, '-'), 'baab'.split(/a*/).join('|'), '😀'.replace(/(?:)/gu, '-').length);
        var y = /a/y; y.lastIndex = 1; print(y.test('ba'), y.lastIndex, y.test('ba'), y.lastIndex);
        y.lastIndex = 0; print(y.exec('ba'), y.lastIndex, 'aab'.replace(/a/gy, 'x'), 'baa'.replace(/a/gy, 'x'), 'a-a'.match(/a/gy).length);
        var big = /a/g; big.lastIndex = 2 ** 53; print(big.exec('a'), big.lastIndex);
    "#;
    let expected = r#"0::0 1:aa:3 3::3 4::4
|aa|| -b--b- b|b 4
true 2 false 0
null 0 xxb baa 1
null 0
"#;
    assert_eq!(printed(source), expected);
}
