//! The syntax of regular expressions: which patterns are patterns under which flags, where
//! the others are wrong, and the programs patterns compile to.

use luna_js::regexp::{Budget, Error, Flags, Program, Stop};
use luna_js::unicode;

fn units(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

/// More than any test here needs.
const AMPLE: Budget = Budget {
    fuel: 1 << 32,
    memory: 1 << 30,
};

fn compile(pattern: &str, flags: &str) -> Result<Program, Error> {
    let flags = Flags::parse(&units(flags))?;
    Program::compile(&units(pattern), flags, &mut AMPLE.clone()).expect("the budget is ample")
}

/// Compiles within `budget`: the program or why there is none, and what the budget has left.
fn limited(
    pattern: &str,
    flags: &str,
    mut budget: Budget,
) -> (Result<Result<Program, Error>, Stop>, Budget) {
    let flags = Flags::parse(&units(flags)).unwrap();
    let outcome = Program::compile(&units(pattern), flags, &mut budget);
    (outcome, budget)
}

/// The fuel compiling a pattern takes.
fn fuel(pattern: &str, flags: &str) -> u64 {
    let (outcome, left) = limited(pattern, flags, AMPLE);
    assert!(matches!(outcome, Ok(Ok(_))), "/{pattern}/{flags}");
    AMPLE.fuel - left.fuel
}

/// Checks that each pattern, with its flags, is a pattern or is not.
fn check(cases: &[(&str, &str, bool)]) {
    let wrong: Vec<String> = cases
        .iter()
        .filter(|(pattern, flags, valid)| compile(pattern, flags).is_ok() != *valid)
        .map(|(pattern, flags, valid)| {
            let outcome = compile(pattern, flags)
                .err()
                .map_or("parsed".into(), |error| error.to_string());
            format!(
                "/{pattern}/{flags} should {}: {outcome}",
                if *valid { "parse" } else { "fail" }
            )
        })
        .collect();
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}

#[test]
fn every_es2025_pattern_form_parses_with_the_flags_that_allow_it() {
    check(&[
        // Alternatives and quantifiers, greedy and lazy.
        ("", "", true),
        ("a|b|", "", true),
        ("a*b+c?d{2}e{2,}f{2,3}", "", true),
        ("a*?b+?c??d{2}?e{2,}?f{2,3}?", "", true),
        ("a{0}b{2147483648}c{99999999999999999999,}", "", true),
        ("a**", "", false),
        ("a{1}{2}", "", false),
        ("a{1}{2}", "u", false),
        ("a{2,1}", "", false),
        ("a{2,1}", "u", false),
        ("*", "", false),
        ("+a", "", false),
        ("?", "", false),
        ("a|*", "", false),
        ("(*)", "", false),
        // Classes and escapes.
        ("[abc][^abc][a-z][][^]", "", true),
        ("[a-a][\\b][-a][a-][--0]", "", true),
        ("\\d\\D\\s\\S\\w\\W[\\d\\D\\s\\S\\w\\W]", "", true),
        ("\\t\\n\\v\\f\\r\\0\\cA\\cz\\x41\\u0041\\/", "", true),
        ("\\t\\n\\v\\f\\r\\0\\cA\\cz\\x41\\u0041\\/", "u", true),
        ("\\$\\^\\.\\*\\+\\?\\(\\)\\[\\]\\{\\}\\|\\/\\\\", "u", true),
        ("\\u{1F600}\\u{0}\\u{10FFFF}\\u{00000041}", "u", true),
        ("\\u{110000}", "u", false),
        ("\\u{}", "u", false),
        ("\\u{1F600", "u", false),
        ("\\ud83d\\ude00[\\ud83d\\ude00-\\ud83d\\ude01]", "u", true),
        ("[\\ud83d\\ude01-\\ud83d\\ude00]", "u", false),
        ("[😀-😁]", "u", true),
        ("[😁-😀]", "u", false),
        ("[b-a]", "", false),
        ("[", "", false),
        ("[a", "", false),
        ("[\\]", "", false),
        ("\\", "", false),
        // Groups and back references, by number and by name, backwards and forwards.
        ("(a)\\1(?:b)", "", true),
        ("\\2(a)(b)", "u", true),
        ("(a)\\2", "u", false),
        ("\\1", "u", false),
        ("(?<name>a)\\k<name>", "", true),
        ("\\k<name>(?<name>a)", "u", true),
        ("(?<π>a)(?<$_>b)(?<a1\\u0062>c)\\k<a1b>", "", true),
        ("(?<\\u{1D4D0}>x)(?<𝓑>y)\\k<𝓐>", "", true),
        ("(?<\\ud835\\udcd0>x)", "", true),
        ("(?<a\\u200d>x)", "u", true),
        ("(?<1a>x)", "", false),
        ("(?<>x)", "", false),
        ("(?<a", "", false),
        ("(?<a-b>x)", "", false),
        ("(?<a\\x62>x)", "", false),
        ("(?<😀>x)", "u", false),
        ("\\k<x>", "u", false),
        ("(?<a>)\\k<b>", "", false),
        ("(", "", false),
        (")", "", false),
        ("(?", "", false),
        ("(?a)", "", false),
        ("(a", "", false),
        ("a)", "", false),
        // Assertions and lookarounds.
        ("^a$\\bword\\B", "", true),
        ("(?=a)(?!b)(?<=c)(?<!d)", "", true),
        ("(?=a)(?!b)(?<=c)(?<!d)", "u", true),
        ("(?<=(?<!a)b(?=c))", "v", true),
        ("^*", "", false),
        ("$?", "", false),
        ("\\b+", "", false),
        ("\\B{2}", "", false),
        ("(?<=a)*", "", false),
        ("(?<!a){2}", "", false),
        // Every flag, and the two Unicode modes.
        ("a.", "dgimsuy", true),
        ("a.", "dgimsvy", true),
        ("\\p{Lu}\\P{Lu}[\\p{Lu}\\P{Ll}]", "u", true),
        ("\\p{Lu}\\P{Lu}[\\p{Lu}\\P{Ll}]", "v", true),
        ("\\p{Script=Greek}\\p{scx=Grek}\\p{gc=L}", "ui", true),
    ]);
}

#[test]
fn unicode_mode_refuses_what_only_the_legacy_syntax_allows() {
    check(&[
        ("\\a", "u", false),
        ("\\_", "u", false),
        ("\\-", "u", false),
        ("[\\-]", "u", true),
        ("{", "u", false),
        ("}", "u", false),
        ("]", "u", false),
        ("a{", "u", false),
        ("a{1", "u", false),
        ("a{1,2", "u", false),
        ("a{,2}", "u", false),
        ("\\c", "u", false),
        ("\\c1", "u", false),
        ("[\\c1]", "u", false),
        ("[\\c]", "u", false),
        ("\\01", "u", false),
        ("\\00", "u", false),
        ("\\8", "u", false),
        ("[\\1]", "u", false),
        ("[\\B]", "u", false),
        ("(?=a)*", "u", false),
        ("(?!a)+", "u", false),
        ("[\\d-a]", "u", false),
        ("[a-\\d]", "u", false),
        ("[\\d-\\w]", "u", false),
        ("\\u12", "u", false),
        ("\\x1", "u", false),
        ("\\k", "u", false),
        ("\\k<a", "u", false),
        ("\\p", "u", false),
        ("a{1}{", "v", false),
    ]);
}

#[test]
fn annex_b_legacy_escapes_and_quantifiable_assertions_parse_outside_unicode_mode_only() {
    check(&[
        // Identity escapes, and escapes that are incomplete.
        ("\\a\\_\\-\\e\\z\\ \\😀", "", true),
        ("\\u12\\u{41}\\x1\\xg", "", true),
        ("\\p{Lu}\\P\\p{Nope}", "", true),
        // A control escape with no letter is a backslash; in a class digits and `_` count.
        ("\\c\\c1\\c_", "", true),
        ("[\\c1][\\c_][\\c][\\c*]", "", true),
        // Octal escapes, and digits that are neither a group nor octal.
        ("\\0\\00\\01\\377\\400\\8\\9", "", true),
        ("[\\0\\1\\377\\8]", "", true),
        ("\\1\\2", "", true),
        ("(a)\\2\\10", "", true),
        // Brackets and braces that open nothing.
        ("{", "", true),
        ("}", "", true),
        ("]", "", true),
        ("a{", "", true),
        ("a{1", "", true),
        ("a{1,2", "", true),
        ("a{,2}", "", true),
        ("a{2,1", "", true),
        ("x{1}{", "", true),
        ("{a}", "", true),
        // But braces that are a quantifier need something to repeat.
        ("{1}", "", false),
        ("{1,}", "", false),
        ("{1,2}", "", false),
        ("a|{1}", "", false),
        // A class escape at an end of a range makes the hyphen a character.
        ("[\\d-a][a-\\d][\\d-\\w][\\s-\\d-z]", "", true),
        // The escape, the hyphen and the atom after it are read together: what follows them
        // starts anew, so the atom is no start of a range.
        ("[\\d-z-a][a-\\d-A][\\d-\\d-0]", "", true),
        ("[\\d-a-c-b]", "", false),
        ("[\\d-a-c-b]", "u", false),
        // `\k` is a letter when no group has a name.
        ("\\k", "", true),
        ("\\k<a>", "", true),
        ("\\k<a", "", true),
        ("[\\k]", "", true),
        ("(?<a>x)\\k", "", false),
        ("(?<a>x)\\k<a", "", false),
        ("(?<a>x)\\k<b>", "", false),
        ("(?<a>x)[\\k]", "", false),
        ("\\k<b>(?<a>x)", "", false),
        // A lookahead takes a quantifier; a lookbehind never does.
        ("(?=a)*(?!a)+(?=a)?(?!a){2}(?=a){2,}?", "", true),
        ("(?<=a)?", "", false),
        ("(?<!a)*", "", false),
    ]);
}

#[test]
fn v_flag_set_operations_parse_and_mixing_union_with_intersection_is_an_error() {
    check(&[
        ("[a&&b]", "v", true),
        ("[\\w&&[^a]]", "v", true),
        ("[\\p{L}--\\p{Lu}--[a-z]]", "v", true),
        ("[[a-z]&&[aeiou]&&\\w]", "v", true),
        ("[a-zA-Z0-9_][[a][b]c][^[a]][][^]", "v", true),
        ("[\\&\\-\\!\\#\\%\\,\\:\\;\\<\\=\\>\\@\\`\\~]", "v", true),
        (
            "[a\\-z][&][a&b][\\b\\n\\cA\\x41\\u{1F600}\\/\\]]",
            "v",
            true,
        ),
        ("[[^a]--b]", "v", true),
        ("[😀][😀-😁][👨\u{200D}👩][\\q{😀}--😀][😀&&😀]", "v", true),
        ("[😁-😀]", "v", false),
        ("[\\q{abc}--\\q{abc}]", "v", true),
        // One operator a class, between operands, not ranges.
        ("[a&&b--c]", "v", false),
        ("[a--b&&c]", "v", false),
        ("[ab&&c]", "v", false),
        ("[a&&bc]", "v", false),
        ("[a--bc]", "v", false),
        ("[a-z&&b]", "v", false),
        ("[a-z--b]", "v", false),
        ("[a&&b-c]", "v", false),
        ("[a--b-c]", "v", false),
        ("[a&&&b]", "v", false),
        ("[&&a]", "v", false),
        ("[a&&]", "v", false),
        ("[a--]", "v", false),
        ("[--a]", "v", false),
        // The characters of the class's syntax, and doubled punctuators, need an escape.
        ("[a-]", "v", false),
        ("[-a]", "v", false),
        ("[(]", "v", false),
        ("[)]", "v", false),
        ("[{]", "v", false),
        ("[}]", "v", false),
        ("[/]", "v", false),
        ("[a|b]", "v", false),
        ("[a!!b]", "v", false),
        ("[##]", "v", false),
        ("[a^^]", "v", false),
        ("[[a]", "v", false),
        ("[\\a]", "v", false),
        ("[\\d-z]", "v", false),
        ("[z-\\d]", "v", false),
        ("[b-a]", "v", false),
        // Without `v` the same text is characters and ranges.
        ("[a&&b][!!][a|b][(){}/]", "u", true),
        ("[+--b]", "u", true),
        ("[[a]&&b]", "", true),
        ("[\\&]", "u", false),
    ]);
}

#[test]
fn class_string_disjunctions_parse_only_with_the_v_flag() {
    check(&[
        ("[\\q{abc|d|}]", "v", true),
        ("[\\q{}]", "v", true),
        ("[\\q{a\\-b|\\u{1F600}x|\\||\\}\\{}]", "v", true),
        ("[\\q{abc}a-z\\d]", "vi", true),
        ("[\\q{a(b}]", "v", false),
        ("[\\q{a\\d}]", "v", false),
        ("[\\q{a[b]}]", "v", false),
        ("[\\q{a&&b}]", "v", false),
        ("[\\q{a]", "v", false),
        ("[\\q]", "v", false),
        ("[\\q{ab}-z]", "v", false),
        ("[a-\\q{z}]", "v", false),
        ("\\q{a}", "v", false),
        ("[\\q{a}]", "u", false),
        ("[\\q{a}]", "", true),
        // A negated class may not hold strings, by its syntax and not by what is left.
        ("[^\\q{a|b}]", "v", true),
        ("[^\\q{ab}]", "v", false),
        ("[^\\q{}]", "v", false),
        ("[^[\\q{ab}]]", "v", false),
        ("[^[\\q{ab}--\\q{ab}]]", "v", false),
        ("[^[\\q{ab}&&a]]", "v", true),
        ("[^[a&&\\q{ab}]]", "v", true),
        ("[^[a--\\q{ab}]]", "v", true),
        ("[^[^\\q{a}]]", "v", true),
        ("[[^a]\\q{ab}]", "v", true),
    ]);
}

#[test]
fn duplicate_group_names_are_allowed_only_in_different_alternatives() {
    check(&[
        ("(?<a>x)|(?<a>y)", "", true),
        ("(?<a>x)|(?<a>y)|(?<a>z)", "u", true),
        ("(?:(?<a>x)|(?<a>y))\\k<a>", "", true),
        ("(?<a>x)|(?:y(?<a>z)|(?<a>w))", "", true),
        ("(?<a>(?<b>x)|(?<b>y))|(?<a>(?<b>z))", "", true),
        ("(?=(?<a>x))|(?<a>y)", "", true),
        ("(?:(?<a>x)|(?<b>y))(?:(?<c>z)|(?<c>w))", "v", true),
        ("(?<a>x)(?<a>y)", "", false),
        ("(?<a>x)(?<a>y)", "u", false),
        ("(?:(?<a>x)|y)(?<a>z)", "", false),
        ("(?<a>x)(?:(?<a>y)|z)", "", false),
        ("(?<a>x(?<a>y))", "", false),
        ("(?<a>x|(?<a>y))", "", false),
        ("(?:(?<a>x)|(?<b>y))(?:(?<a>z)|w)", "", false),
        ("(?<a>x)|(?<a>y)(?<a>z)", "", false),
        ("(?<a>x)(?=(?<a>y))", "", false),
        // Any alternative of any group around both keeps them apart; none does not.
        ("(?:(?<a>x)|(?:y|(?:z|(?<a>w))))", "", true),
        ("(?:(?:(?<a>x)|y)|z)|(?<a>w)", "", true),
        ("(?:(?:(?<a>x)|y)|z)(?<a>w)", "", false),
        ("(?<a>x)(?:y|(?<a>z))", "", false),
        ("(?:(?<a>x)|y)(?:z|(?<a>w))", "", false),
        ("(?:(?<a>x)|(?<a>y))|(?<a>z)", "", true),
        ("(?:(?<a>x)|(?<a>y))(?<a>z)", "", false),
        ("(?:(?<a>x)|(?<a>y)|(?<b>z)(?<a>w))", "", true),
        ("(?:(?<a>x)|(?<b>y)(?:(?<a>z)|(?<a>w)(?<b>v)))", "", false),
        ("(?!(?<a>x))(?!(?<b>y)|(?<a>z))", "", false),
    ]);
    // A name given again far from where it was first given, and deep inside.
    let deep = |last: &str| format!("{}(?<a>x)|y{}{last}", "(?:".repeat(200), ")".repeat(200));
    check(&[(&deep("|(?<a>z)"), "", true), (&deep("(?<a>z)"), "", false)]);
}

#[test]
fn modifiers_accept_only_i_m_and_s_and_no_flag_twice_or_on_both_sides() {
    check(&[
        ("(?i:a)(?m:a)(?s:a)(?ims:a)(?smi:a)", "", true),
        ("(?-i:a)(?-ims:a)(?i-ms:a)(?im-s:a)(?s-:a)", "", true),
        ("(?m:^a$)(?i:a(?-i:b)|c)*", "u", true),
        ("(?i:[\\q{ab}a-z])", "v", true),
        ("(?-:a)", "", false),
        ("(?ii:a)", "", false),
        ("(?imsi:a)", "", false),
        ("(?-ss:a)", "", false),
        ("(?i-i:a)", "", false),
        ("(?ims-m:a)", "", false),
        ("(?i--m:a)", "", false),
        ("(?g:a)", "", false),
        ("(?u:a)", "", false),
        ("(?y-i:a)", "", false),
        ("(?I:a)", "", false),
        ("(?i\\u0073:a)", "", false),
        ("(?i)", "", false),
        ("(?i", "", false),
        ("(?i:", "", false),
        ("(?ia)", "", false),
        ("(?i-:a", "", false),
        ("(?i :a)", "", false),
    ]);
}

#[test]
fn an_unknown_property_name_or_value_is_an_error_in_unicode_mode() {
    check(&[
        (
            "\\p{L}\\p{Letter}\\p{gc=Lu}\\p{General_Category=Uppercase_Letter}",
            "u",
            true,
        ),
        (
            "\\p{sc=Latn}\\p{Script=Latin}\\p{scx=Latn}\\p{Script_Extensions=Latin}",
            "u",
            true,
        ),
        (
            "\\p{Any}\\p{ASCII}\\p{Assigned}\\p{Alpha}\\p{White_Space}\\p{space}",
            "v",
            true,
        ),
        ("[^\\P{Lu}\\p{Ll}]", "ui", true),
        ("\\p{Foo}", "u", false),
        ("\\P{Foo}", "v", false),
        ("\\p{Script=Foo}", "u", false),
        ("\\p{Foo=Latin}", "u", false),
        ("\\p{lu}", "u", false),
        ("\\p{LU}", "u", false),
        ("\\p{ Lu}", "u", false),
        ("\\p{Lu }", "u", false),
        ("\\p{Lu", "u", false),
        ("\\pL", "u", false),
        ("\\p{}", "u", false),
        ("\\p{=Lu}", "u", false),
        ("\\p{Script}", "u", false),
        ("\\p{Script=}", "u", false),
        ("\\p{General_Category}", "u", false),
        ("\\p{Latin}", "u", false),
        ("\\p{Script=Latin=x}", "u", false),
        ("\\p{Block=Basic_Latin}", "u", false),
        ("\\p{InBasic_Latin}", "u", false),
        ("\\p{IsLatin}", "u", false),
        ("\\p{Other_Alphabetic}", "u", false),
        ("\\p{Line_Break=Alphabetic}", "u", false),
        ("\\p{gc=Alphabetic}", "u", false),
        ("\\p{Lowercase=Yes}", "u", false),
        // Outside Unicode mode `\p` is a letter.
        ("\\p{Foo}\\P", "", true),
    ]);
}

#[test]
fn a_property_of_strings_needs_the_v_flag_and_cannot_be_negated() {
    for name in [
        "Basic_Emoji",
        "Emoji_Keycap_Sequence",
        "RGI_Emoji_Modifier_Sequence",
        "RGI_Emoji_Flag_Sequence",
        "RGI_Emoji_Tag_Sequence",
        "RGI_Emoji_ZWJ_Sequence",
        "RGI_Emoji",
    ] {
        assert!(compile(&format!("\\p{{{name}}}"), "v").is_ok(), "{name}");
        for (pattern, flags) in [
            (format!("\\p{{{name}}}"), "u"),
            (format!("\\P{{{name}}}"), "v"),
        ] {
            let error = compile(&pattern, flags).unwrap_err();
            assert_eq!(
                error.message,
                "a property of strings needs the flag v and cannot be negated"
            );
        }
    }
}

#[test]
fn an_invalid_pattern_is_a_syntax_error_at_its_position() {
    let position = |pattern: &str, flags: &str| compile(pattern, flags).unwrap_err().position;
    assert_eq!(position("a(b", ""), 3);
    assert_eq!(position("ab)", ""), 2);
    assert_eq!(position("ab*+", ""), 3);
    assert_eq!(position("[z-a]", ""), 2);
    assert_eq!(position("x[abc", ""), 1);
    assert_eq!(position("a\\", ""), 1);
    assert_eq!(position("x{2,1}", ""), 1);
    assert_eq!(position("(?<n>a)(?<n>b)", ""), 7);
    assert_eq!(position("\\k<m>(?<n>a)", ""), 0);
    assert_eq!(position("(?<n>a)\\k<n>\\k<z>\\k<m>\\k<z>", ""), 12);
    assert_eq!(position("ab\\3", "u"), 2);
    assert_eq!(position("\\p{Nope}", "u"), 2);
    assert_eq!(position("a(?i-i:b)", ""), 1);
    assert_eq!(position("😀\\q", "u"), 2);
    assert_eq!(position("[a&&b--c]", "v"), 5);
    let error = compile("a(b", "").unwrap_err();
    assert_eq!(error.to_string(), "unterminated group at 3");
}

#[test]
fn a_quantifiers_bounds_are_compared_as_they_are_written_however_large() {
    let huge = "99999999999999999999999";
    check(&[
        (&format!("a{{{huge}8,{huge}9}}"), "", true),
        (&format!("a{{{huge}9,{huge}9}}"), "u", true),
        (&format!("a{{{huge}9,}}"), "", true),
        (&format!("a{{{huge}9,{huge}8}}"), "", false),
        (&format!("a{{{huge}9,{huge}8}}"), "v", false),
        (&format!("a{{1{huge},{huge}}}"), "", false),
        // Zeros before a number do not count.
        ("a{0002,1}", "", false),
        ("a{2,0003}", "", true),
        (&format!("a{{{huge},000{huge}}}"), "", true),
        ("a{0,00}", "", true),
    ]);
    let error = compile(&format!("ab{{{huge}9,{huge}8}}"), "").unwrap_err();
    assert_eq!(
        (error.message, error.position),
        ("numbers out of order in a quantifier", 2)
    );
}

#[test]
fn compiling_costs_a_unit_of_fuel_for_each_code_unit_of_the_pattern() {
    assert_eq!(fuel("", ""), 0);
    assert_eq!(fuel("a*b", ""), 3);
    assert_eq!(fuel("(?<a>x)|\\k<a>{2,3}?(?=.)$", "u"), 25);
    // A character outside the basic plane is two code units.
    assert_eq!(fuel("😀", "u"), 2);
    // Fuel that is exactly enough is enough, and a unit less is not; nothing is left.
    let enough = Budget { fuel: 3, ..AMPLE };
    let (outcome, left) = limited("a*b", "", enough);
    assert!(outcome.is_ok_and(|program| program.is_ok()));
    assert_eq!(left, Budget { fuel: 0, ..AMPLE });
    let short = Budget { fuel: 2, ..AMPLE };
    assert_eq!(
        limited("a*b", "", short),
        (Err(Stop::Fuel), Budget { fuel: 0, ..AMPLE })
    );
    assert_eq!(
        limited("a*b", "", Budget { fuel: 0, ..AMPLE }).0,
        Err(Stop::Fuel)
    );
    // A pattern that is wrong costs the same, and says what is wrong when the fuel lasts.
    let (outcome, left) = limited("a(b", "", enough);
    assert_eq!(
        outcome.unwrap().unwrap_err().to_string(),
        "unterminated group at 3"
    );
    assert_eq!(left.fuel, 0);
    assert_eq!(limited("a(b", "", short).0, Err(Stop::Fuel));
}

#[test]
fn compiling_costs_a_unit_of_fuel_for_each_range_a_set_gains() {
    // Beyond the pattern's code units, which `fuel` takes off here.
    let gains = |pattern: &str, flags: &str| fuel(pattern, flags) - units(pattern).len() as u64;
    // A character or a range written in a class is one range.
    assert_eq!(gains("[a]", ""), 1);
    assert_eq!(gains("[a-c]", ""), 1);
    assert_eq!(gains("[abc]", ""), 3);
    assert_eq!(gains("[^a-cx]", "u"), 2);
    // A class escape is the ranges it stands for, in a class or alone.
    for (escape, ranges) in [("d", 1), ("D", 2), ("w", 4), ("W", 5), ("s", 10), ("S", 11)] {
        assert_eq!(gains(&format!("\\{escape}"), ""), ranges, "{escape}");
        assert_eq!(gains(&format!("[\\{escape}]"), "u"), ranges, "{escape}");
        assert_eq!(
            gains(&format!("[x\\{escape}]"), "v"),
            1 + ranges,
            "{escape}"
        );
    }
    assert_eq!(gains("[\\d-a]", ""), 1 + 1 + 1);
    // Under `i` each character that its canonical form replaces is one more: the upper case
    // outside Unicode mode, the folded case inside.
    assert_eq!(gains("[k]", "i"), 1 + 1);
    assert_eq!(gains("[K]", "i"), 1);
    assert_eq!(gains("[k]", "iu"), 1);
    assert_eq!(gains("[K]", "iu"), 1 + 1);
    assert_eq!(gains("[a-z]", "i"), 1 + 26);
    assert_eq!(gains("[A-Z_a-z]", "i"), 1 + 1 + 1 + 26);
    assert_eq!(gains("(?i:[k])[k]", ""), 1 + 1 + 1);
    // A character outside a class is no set.
    assert_eq!(gains("k", "i"), 0);
    // A property is the bytes of the table of general categories or of scripts read for
    // it, and its ranges.
    let (categories, scripts, extensions) = (8378, 3525, 1278);
    let ranges = |set: Option<unicode::CharSet>| set.unwrap().ranges().len() as u64;
    assert_eq!(gains("\\p{Zl}", "u"), categories + 1);
    assert_eq!(gains("\\P{Zl}", "u"), categories + 2);
    assert_eq!(gains("[\\p{gc=Zl}]", "v"), categories + 1);
    let letters = ranges(unicode::general_category("L"));
    assert_eq!(gains("\\p{L}", "u"), categories + letters);
    assert_eq!(gains("\\p{L}\\p{L}", "u"), 2 * (categories + letters));
    let greek = ranges(unicode::script("Greek"));
    assert_eq!(gains("\\p{sc=Greek}", "u"), scripts + greek);
    let greek = ranges(unicode::script_extensions("Greek"));
    assert_eq!(gains("\\p{scx=Greek}", "u"), scripts + extensions + greek);
    // A binary property is read from a table of its own, a range at a time.
    assert_eq!(gains("\\p{ASCII}", "u"), 1);
    assert_eq!(gains("\\p{Any}", "v"), 1);
    assert_eq!(
        gains("\\p{Assigned}", "u"),
        categories + ranges(unicode::binary_property("Assigned"))
    );
    let hex = ranges(unicode::binary_property("ASCII_Hex_Digit"));
    assert_eq!(hex, 3);
    assert_eq!(gains("\\p{AHex}", "u"), hex);
    // Under `i` the characters of a property that their folded case replaces: here the
    // six capital letters.
    assert_eq!(gains("\\p{AHex}", "iu"), 2 + 6);
    assert_eq!(gains("\\P{AHex}", "iv"), 3 + 6);
    // With `v` a class used as an operand is the ranges and the strings it holds, a string
    // of one character is a range, and the result of each `&&` and `--` is what it holds.
    // The class a pattern matches by costs each character of its strings as well.
    assert_eq!(gains("[a[b]]", "v"), 1 + 1 + 1);
    assert_eq!(gains("[a[bd][^e]]", "v"), 1 + 2 + 2 + 1 + 2);
    assert_eq!(gains("[\\q{a|bc|d|}]", "v"), 2 + 2);
    assert_eq!(gains("[x[\\q{a|bc|d|}]]", "v"), 1 + 2 + (2 + 2) + 2);
    assert_eq!(gains("[[a-z]--m]", "v"), (1 + 1) + 1 + 2);
    assert_eq!(gains("[[a-z]--m--q]", "v"), (1 + 1) + 1 + 2 + 1 + 3);
    assert_eq!(gains("[[ab]&&[bc]]", "v"), (2 + 1) + (2 + 1) + 1);
    assert_eq!(gains("[\\q{ab|cd|e}--\\q{ab}]", "v"), 1 + (1 + 1) + 2);
    // A group's name costs nothing while it is ASCII. Its first character outside ASCII
    // costs the ranges of the characters that may start a name, and the first after that
    // the ranges of those that may follow; they are searched from then on.
    let (starts, continues) = (
        ranges(unicode::binary_property("ID_Start")),
        ranges(unicode::binary_property("ID_Continue")),
    );
    assert_eq!(gains("(?<a1_$>x)\\k<a1_$>", ""), 0);
    assert_eq!(gains("(?<é>x)", ""), starts);
    assert_eq!(gains("(?<aé>x)", "u"), continues);
    assert_eq!(
        gains("(?<éa>x)|(?<aéé>y)|(?<é\\u00e9>z)\\k<éa>", ""),
        starts + continues
    );
    // The count is exact: a unit less ends the compile with nothing left.
    let short = Budget {
        fuel: 5 + 1 + 26 - 1,
        ..AMPLE
    };
    assert_eq!(
        limited("[a-z]", "i", short),
        (Err(Stop::Fuel), Budget { fuel: 0, ..AMPLE })
    );
    // A compile that ends for memory has taken no fuel for the sets after the one that
    // did not fit.
    let one = Budget {
        memory: 16 + 24,
        ..AMPLE
    };
    let (outcome, left) = limited(&"[a][b][c][d]".repeat(1000), "", one);
    assert_eq!(outcome, Err(Stop::Memory));
    assert_eq!(AMPLE.fuel - left.fuel, 12_000 + 2);
}

/// The nanoseconds compiling takes for each unit of fuel it costs: the least of three runs.
fn nanoseconds_a_unit(pattern: &str, flags: &str) -> f64 {
    let pattern = units(pattern);
    let flags = Flags::parse(&units(flags)).unwrap();
    let run = |_| {
        let mut budget = AMPLE;
        let start = std::time::Instant::now();
        let outcome = Program::compile(&pattern, flags, &mut budget);
        let elapsed = start.elapsed();
        assert!(matches!(outcome, Ok(Ok(_))));
        elapsed.as_nanos() as f64 / (AMPLE.fuel - budget.fuel) as f64
    };
    (0..3).map(run).fold(f64::INFINITY, f64::min)
}

#[test]
fn no_pattern_takes_ten_times_the_time_of_a_plain_one_for_a_unit_of_fuel() {
    let plain = nanoseconds_a_unit(&"a".repeat(1_000_000), "");
    let astral = |count: u32| -> String {
        let character = |index| char::from_u32(0x10000 + 2 * index).unwrap();
        (0..count).map(character).collect()
    };
    let names =
        |count: u32| -> String { (0..count).map(|index| format!("(?<a{index}>)")).collect() };
    let rows = [
        (
            "a class of characters apart",
            format!("[{}]", astral(200_000)),
            "u",
        ),
        ("the same with v", format!("[{}]", astral(200_000)), "v"),
        (
            "the same in strings",
            format!("[\\q{{{}}}]", astral(100_000).replace("", "|")),
            "v",
        ),
        ("white space", "\\s".repeat(100_000), ""),
        ("a general category", "\\p{L}".repeat(4000), "u"),
        ("a small general category", "\\p{Zl}".repeat(4000), "u"),
        ("a script's extensions", "\\p{scx=Latin}".repeat(4000), "u"),
        ("a category ignoring case", "\\P{Lu}".repeat(4000), "iu"),
        (
            "a character ignoring case",
            format!("[{}]", "a".repeat(200_000)),
            "i",
        ),
        ("classes ignoring case", "[a]".repeat(100_000), "iu"),
        (
            "a wide class ignoring case",
            "[\\0-\\uffff]".repeat(2000),
            "i",
        ),
        (
            "a category less characters",
            format!("[\\p{{L}}{}]", "--a".repeat(50_000)),
            "v",
        ),
        (
            "nested classes",
            format!("{}\\p{{L}}{}", "[a".repeat(250), "]".repeat(250)).repeat(40),
            "v",
        ),
        (
            "references by name",
            format!("(?<a>){}{}", "()".repeat(65_000), "\\k<a>".repeat(10_000)),
            "",
        ),
        (
            "names inside many groups",
            format!("{}{}{}", "(?:".repeat(250), names(20_000), ")".repeat(250)),
            "",
        ),
        (
            "a name of many groups",
            format!(
                "{}{}",
                vec!["(?<a>x)"; 20_000].join("|"),
                "\\k<a>".repeat(5000)
            ),
            "",
        ),
        (
            "a name of characters far into the tables",
            format!("(?<{}>)", "\u{30000}".repeat(50_000)),
            "",
        ),
    ];
    for (name, pattern, flags) in &rows {
        let found = nanoseconds_a_unit(pattern, flags);
        assert!(
            found < 10.0 * plain,
            "{name}: {found:.0} ns a unit, a plain pattern {plain:.0}"
        );
    }
    // Repeats around a pattern cost what the pattern costs, however many they are.
    let alternatives = vec!["a"; 200_000].join("|");
    let once = nanoseconds_a_unit(&format!("(?:{alternatives})+"), "");
    let inside = format!("{}{alternatives}{}", "(?:".repeat(250), ")+".repeat(250));
    let often = nanoseconds_a_unit(&inside, "");
    assert!(
        often < 3.0 * once,
        "{often:.0} ns a unit, {once:.0} in one repeat"
    );
}

#[test]
fn equal_sets_of_a_pattern_are_one_set_of_its_program() {
    let letters = unicode::general_category("L").unwrap().ranges().len() as u64;
    // The whole match's name; save_start, set, save_end and match; the set.
    let once = compile("\\p{L}", "u").unwrap().accounted_size();
    assert_eq!(once, 16 + 16 * 4 + (16 + 8 * letters));
    let many = compile(&"\\p{L}".repeat(4000), "u").unwrap();
    assert_eq!(many.accounted_size(), once + 16 * 3999);
    // A set is the characters it holds, however they were written.
    let same = compile("[a-c][cba][^\\0-`d-\\u{10FFFF}](?i:[A-C])", "u").unwrap();
    assert_eq!(same.accounted_size(), 16 + 16 * 7 + (16 + 8));
    assert_eq!(
        same.to_string().lines().skip(2).take(4).collect::<Vec<_>>(),
        [
            "   1: set 'a'-'c'",
            "   2: set 'a'-'c'",
            "   3: set 'a'-'c'",
            "   4: set_i 'a'-'c'"
        ]
    );
}

#[test]
fn references_to_one_name_share_the_list_of_its_groups() {
    let groups = vec!["(?<a>x)"; 1000].join("|");
    let size = |references: usize| {
        let pattern = format!("{groups}{}", "\\k<a>".repeat(references));
        compile(&pattern, "").unwrap().accounted_size()
    };
    // Each reference more is an instruction more.
    assert_eq!(size(500) - size(1), 16 * 499);
    // The list of a name is not the list of a number, and each number has its own.
    assert_eq!(size(0) + 16 + (16 + 4 * 1000), size(1));
    let numbered = compile("(?<a>x)\\1\\k<a>\\1", "").unwrap();
    assert_eq!(numbered.accounted_size(), 16 + 17 + 16 * 9 + 3 * 20);
}

#[test]
fn a_program_that_would_pass_the_memory_bound_ends_the_compile() {
    let more = [
        ("", ""),
        ("(?<year>\\d+)-(\\d+)|(?<year>x)\\k<year>\\2\\k<year>", ""),
        ("[a-c]+\\p{L}[\\q{ab|c}][\\p{L}--[a-z]]", "v"),
        ("(?<=a{2,3}?)\\w{0,}(?!\\W)", "i"),
    ];
    let corpus = CORPUS.iter().map(|(_, pattern, flags)| (*pattern, *flags));
    for (pattern, flags) in corpus.chain(more) {
        let size = compile(pattern, flags).unwrap().accounted_size();
        // The bound is not spent: the program is the caller's to count.
        let (outcome, left) = limited(
            pattern,
            flags,
            Budget {
                memory: size,
                ..AMPLE
            },
        );
        assert!(matches!(outcome, Ok(Ok(_))), "/{pattern}/{flags}");
        assert_eq!(left.memory, size);
        let (outcome, left) = limited(
            pattern,
            flags,
            Budget {
                memory: size - 1,
                ..AMPLE
            },
        );
        assert_eq!(outcome, Err(Stop::Memory), "/{pattern}/{flags}");
        assert_eq!(left.memory, size - 1);
        let none = Budget { memory: 0, ..AMPLE };
        assert_eq!(limited(pattern, flags, none).0, Err(Stop::Memory));
    }
    // A pattern that is wrong is reported as wrong when what was made of it fits: here the
    // names of three groups and a set.
    let made = 16 + 17 + 16 + 24;
    let (outcome, _) = limited(
        "(?<a>b)[c](",
        "",
        Budget {
            memory: made,
            ..AMPLE
        },
    );
    assert_eq!(outcome.unwrap().unwrap_err().message, "unterminated group");
    let (outcome, _) = limited(
        "(?<a>b)[c](",
        "",
        Budget {
            memory: made - 1,
            ..AMPLE
        },
    );
    assert_eq!(outcome, Err(Stop::Memory));
}

#[test]
fn an_unknown_or_repeated_flag_is_a_syntax_error() {
    let flags = |text: &str| Flags::parse(&text.encode_utf16().collect::<Vec<u16>>());
    for text in [
        "", "d", "g", "i", "m", "s", "u", "v", "y", "dgimsuy", "ysmigd", "vd",
    ] {
        let parsed = flags(text).unwrap_or_else(|error| panic!("{text}: {error}"));
        // The flags print in one order, whatever order they were given in.
        let mut sorted: Vec<char> = text.chars().collect();
        sorted.sort_unstable();
        assert_eq!(parsed.to_string(), sorted.into_iter().collect::<String>());
    }
    for (text, position) in [
        ("gg", 1),
        ("gig", 2),
        ("x", 0),
        ("gG", 1),
        ("g ", 1),
        ("uv", 1),
        ("vgu", 2),
        ("é", 0),
    ] {
        assert_eq!(flags(text).unwrap_err().position, position, "{text}");
    }
    let all = flags("dgimsvy").unwrap();
    assert!(all.contains(Flags::GLOBAL | Flags::STICKY) && !all.contains(Flags::UNICODE));
    assert!(all.contains(Flags::HAS_INDICES) && all.contains(Flags::UNICODE_SETS));
    assert_eq!(
        compile("a", "gi").unwrap().flags(),
        Flags::GLOBAL | Flags::IGNORE_CASE
    );
}

#[test]
fn a_program_names_its_groups_in_order() {
    let program = compile("(?<year>\\d+)-(\\d+)|(?<year>x)(?<día>y)", "").unwrap();
    assert_eq!(program.capture_count(), 5);
    let names: Vec<Option<&str>> = program
        .group_names()
        .iter()
        .map(|name| name.as_deref())
        .collect();
    assert_eq!(names, [None, Some("year"), None, Some("year"), Some("día")]);
    assert_eq!(compile("", "").unwrap().capture_count(), 1);
}

#[test]
fn lookbehind_compiles_its_body_to_match_backwards() {
    // The terms of a lookbehind run last to first, each character between two steps back,
    // and a group records its end before its start.
    let listing = compile("(?<=a(b))c", "").unwrap().to_string();
    let expected = "\
flags \"\", captures 2, registers 0
   0: save_start 0
   1: lookahead 11
   2: save_end 1
   3: prev
   4: char 'b'
   5: prev
   6: save_start 1
   7: prev
   8: char 'a'
   9: prev
  10: lookahead_match
  11: char 'c'
  12: save_end 0
  13: match
";
    assert_eq!(listing, expected);
    // A lookahead inside it runs forwards again, and a back reference backwards.
    let listing = compile("(a)(?<!\\1(?=b))", "").unwrap().to_string();
    assert!(
        listing.contains("   4: negative_lookahead 10\n"),
        "{listing}"
    );
    assert!(
        listing.contains("   5: lookahead 8\n   6: char 'b'\n   7: lookahead_match\n"),
        "{listing}"
    );
    assert!(
        listing.contains("   8: backward_back_reference 1\n"),
        "{listing}"
    );
}

/// The patterns whose programs are recorded, each under the name of its file.
const CORPUS: [(&str, &str, &str); 30] = [
    ("literal", "abc", ""),
    ("literal_ignore_case", "aBc\\u017F", "i"),
    ("literal_unicode_ignore_case", "aBc\\u017F😀", "iu"),
    ("alternation", "a|bc|", ""),
    ("star_greedy_and_lazy", "a*b*?", ""),
    ("plus_greedy_and_lazy", "a+b+?", ""),
    ("optional_greedy_and_lazy", "a?b??", ""),
    ("counted_exact", "a{3}", ""),
    ("counted_range", "a{2,5}b{2,5}?", ""),
    ("counted_at_least", "a{2,}", ""),
    ("counted_at_most", "a{0,3}b{0,0}", ""),
    ("star_of_empty_match", "(?:a*)*", ""),
    ("plus_of_empty_match", "(?:a?)+?", ""),
    ("counted_of_empty_match", "(?:a*){2,4}", ""),
    ("groups_in_a_loop", "(?:(a)|(b))*", ""),
    ("groups_set_every_iteration", "(a)(b)*", ""),
    ("back_references", "(a)\\1(?<n>b)\\k<n>", "i"),
    ("duplicate_names", "(?:(?<n>a)|(?<n>b))\\k<n>", ""),
    ("class_ranges", "[a-cx-z_][^a-c]\\d\\W", ""),
    ("class_ignore_case", "[a-c\\u212A][^k]", "iu"),
    ("class_strings", "[\\q{abc|de|f|}x-z]", "v"),
    (
        "class_set_operations",
        "[\\w--[a-z]--\\d]|[[a-z]&&[^aeiou]]",
        "v",
    ),
    ("dot_and_anchors", "^.$", ""),
    ("dot_all_multiline", "^.$", "ms"),
    ("word_boundaries", "\\b\\B", "iu"),
    ("lookahead", "a(?=b)(?!c)", ""),
    ("lookbehind", "(?<=a|bc)(?<!d*)e", ""),
    ("quantified_lookahead", "(?=a)*(?!b){2}", ""),
    ("modifiers", "a(?i:b(?-i:c)|(?s:.)(?m-s:^.))", ""),
    ("property", "\\p{ASCII_Hex_Digit}\\P{Any}", "u"),
];

#[test]
fn each_corpus_pattern_compiles_to_its_recorded_program() {
    let directory = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/regexp_programs");
    let bless = std::env::var_os("LUNA_BLESS").is_some();
    let mut stale = Vec::new();
    for (name, pattern, flags) in CORPUS {
        let program =
            compile(pattern, flags).unwrap_or_else(|error| panic!("/{pattern}/{flags}: {error}"));
        let listing = format!("/{pattern}/{flags}\n{program}");
        let path = directory.join(format!("{name}.txt"));
        if bless {
            std::fs::write(&path, &listing).unwrap();
        } else if std::fs::read_to_string(&path).ok().as_deref() != Some(&listing) {
            stale.push(format!("{name}.txt should be:\n{listing}"));
        }
    }
    let recorded = std::fs::read_dir(&directory).map_or(0, |entries| entries.count());
    assert!(
        stale.is_empty(),
        "rerun with LUNA_BLESS=1 after reviewing:\n{}",
        stale.join("\n")
    );
    assert_eq!(
        recorded,
        CORPUS.len(),
        "tests/regexp_programs holds a file no pattern of the corpus has"
    );
}

#[test]
fn a_pattern_nested_beyond_the_parsers_depth_is_a_syntax_error_not_a_stack_overflow() {
    let nested = |open: &str, depth: usize, close: &str| {
        format!("{}a{}", open.repeat(depth), close.repeat(depth))
    };
    let run = move || {
        // Groups take a unit each, classes two, of 1,024 with the pattern's own disjunction.
        for (open, close, flags, most) in [
            ("(", ")", "", 1023),
            ("(?:", ")", "u", 1023),
            ("(?=", ")", "", 1023),
            ("(?<!", ")", "", 1023),
            ("[", "]", "v", 511),
        ] {
            // As deep as the parser goes, the pattern compiles and its tree is released.
            let deepest = compile(&nested(open, most, close), flags);
            assert!(deepest.is_ok(), "{open}: {:?}", deepest.err());
            for depth in [most + 1, 4000, 100_000] {
                let error = compile(&nested(open, depth, close), flags).unwrap_err();
                assert_eq!(
                    error.message, "regular expression nested too deeply",
                    "{open} {depth}"
                );
            }
        }
        // Width is not depth.
        assert!(compile(&"(a)|[b]|".repeat(5000), "").is_ok());
    };
    // The stack the deepest compile of a source takes, which a pattern nests in.
    std::thread::Builder::new()
        .stack_size(luna_js::front::DEEPEST_COMPILE_STACK)
        .spawn(run)
        .unwrap()
        .join()
        .unwrap();
}

#[test]
#[ignore = "reads test262 from ~/.cache/luna/test262"]
fn the_patterns_test262_expects_a_syntax_error_for_are_syntax_errors() {
    let home = std::env::var_os("HOME").expect("HOME is set");
    let test262 = std::path::Path::new(&home).join(".cache/luna/test262/test");
    let mut files = Vec::new();
    let mut directories = vec![
        test262.join("language/literals/regexp"),
        test262.join("annexB/language/literals/regexp"),
    ];
    while let Some(directory) = directories.pop() {
        for entry in std::fs::read_dir(&directory)
            .unwrap_or_else(|error| panic!("{}: {error}", directory.display()))
        {
            let path = entry.unwrap().path();
            match path.is_dir() {
                true => directories.push(path),
                false => files.push(path),
            }
        }
    }
    files.sort();
    let (mut checked, mut accepted) = (0, Vec::new());
    for path in files {
        let text = std::fs::read_to_string(&path).unwrap();
        if !text.contains("phase: parse") {
            continue;
        }
        // The literal follows the line that keeps the test from running.
        let source = text
            .split("$DONOTEVALUATE();")
            .nth(1)
            .expect("a negative test")
            .trim();
        let Some(body) = source.strip_prefix('/') else {
            continue;
        };
        // Its pattern ends at the first slash outside a class and not escaped.
        let (mut end, mut in_class, mut escaped) = (None, false, false);
        for (index, character) in body.char_indices() {
            match character {
                _ if escaped => escaped = false,
                '\\' => escaped = true,
                '[' => in_class = true,
                ']' => in_class = false,
                '/' if !in_class => {
                    end = Some(index);
                    break;
                }
                _ => {}
            }
        }
        // A literal that is empty, does not end or holds a line terminator is the lexer's
        // error, and so is what follows the flags when it is not the statement's end.
        let lines = ['\n', '\r', '\u{2028}', '\u{2029}'];
        let Some(end) = end.filter(|end| *end > 0 && !body[..*end].contains(lines)) else {
            continue;
        };
        let flags: String = body[end + 1..]
            .chars()
            .take_while(|flag| flag.is_alphanumeric())
            .collect();
        let rest = body[end + 1 + flags.len()..].trim_start();
        if !(rest.is_empty() || rest.starts_with(';') || rest.starts_with("/*")) {
            continue;
        }
        checked += 1;
        if compile(&body[..end], &flags).is_ok() {
            accepted.push(format!(
                "{}: /{}/{flags}",
                path.strip_prefix(&test262).unwrap().display(),
                &body[..end]
            ));
        }
    }
    assert!(
        accepted.is_empty(),
        "{} of {checked} parsed:\n{}",
        accepted.len(),
        accepted.join("\n")
    );
    assert_eq!(checked, 170);
}

/// The `SyntaxError` compiling `source` as a script gives: its message's start, line and
/// column, or nothing when it compiles.
fn script_error(source: &str) -> Option<(String, u32, u32)> {
    let mut host = luna_js::testing::Host::new();
    let thrown = host
        .rt
        .compile("test.js", source, luna_js::front::Goal::Script)
        .err()?;
    let message = host.describe(&thrown);
    let at = thrown.at.expect("a SyntaxError has a position");
    Some((message, at.line, at.column))
}

#[test]
fn a_literal_with_an_invalid_pattern_is_an_early_syntax_error_at_its_position() {
    for (source, line, column) in [
        ("var x = 1;\nvar r = /a(b/;", 2, 13),
        ("var r = /[z-a]/;", 1, 12),
        ("function never() { return 'é' + /ab)/g; }", 1, 36),
        ("var r = /😀\\q/u;", 1, 12),
        ("var r = /(?<n>a)(?<n>b)/;", 1, 17),
        ("var r = /\\p{Nope}/u;", 1, 12),
    ] {
        let (message, at_line, at_column) =
            script_error(source).unwrap_or_else(|| panic!("{source} compiles"));
        assert!(message.starts_with("SyntaxError"), "{source}: {message}");
        assert_eq!((at_line, at_column), (line, column), "{source}: {message}");
    }
    // Annex B's syntax outside Unicode mode, and what only Unicode mode refuses.
    for source in [
        "/a{/;",
        "/]/;",
        "/\\8/;",
        "/(?=a)*/;",
        "/\\p{Nope}/;",
        "/[\\d-a]/;",
    ] {
        assert_eq!(script_error(source), None, "{source}");
    }
    // An early error: nothing before it runs.
    let mut host = luna_js::testing::Host::new();
    assert!(host.run("test.js", "print(1); /(/;").is_err());
    assert_eq!(host.take_output(), "");
}

#[test]
fn a_literal_with_an_unknown_or_repeated_flag_is_an_early_syntax_error() {
    // The parser of the source reads the flags: a letter that is no flag or is repeated is
    // an error at the flags; flags that cannot go together, at the one that cannot follow.
    for (source, column) in [
        ("var r = /a/gg;", 12),
        ("var r = /a/x;", 12),
        ("var r = /a/uv;", 13),
        ("var r = /a/gimsuyd;", 0),
        ("var r = /a/dgimsvy;", 0),
    ] {
        match (script_error(source), column) {
            (None, 0) => {}
            (Some((message, line, at)), column) if column != 0 => {
                assert!(message.starts_with("SyntaxError"), "{source}: {message}");
                assert_eq!((line, at), (1, column), "{source}: {message}");
            }
            (found, _) => panic!("{source}: {found:?}"),
        }
    }
}
