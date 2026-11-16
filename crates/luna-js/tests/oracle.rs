//! The corpus: programs whose behaviour ECMA-262 leaves to the implementation, where
//! `luna-js` does what official QuickJS does.

mod quickjs;

use std::path::{Path, PathBuf};

use luna_js::testing::oracle::{Ended, Outcome, difference, program, run};
use quickjs::quickjs;

/// What differs between `luna-js` and official QuickJS in what `source`, called `name`,
/// does after the printer.
fn compare(name: &str, source: &str) -> Option<String> {
    let program = program(source);
    match (run(&program), quickjs(&program)) {
        (Ok(luna), Ok(oracle)) => difference(name, &luna, &oracle),
        (Err(failed), _) | (_, Err(failed)) => Some(format!("{name}: {failed}")),
    }
}

/// Where the corpus is.
fn corpus() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/oracle")
}

#[test]
fn every_corpus_program_gives_the_oracles_values_and_exception_kinds() {
    let mut files: Vec<_> = std::fs::read_dir(corpus())
        .expect("the corpus")
        .map(|file| file.expect("a corpus file").path())
        .collect();
    files.sort();
    assert!(files.len() >= 4, "the corpus has its files");
    let mut differences = Vec::new();
    for file in files {
        let name = file.file_name().expect("a file name").to_string_lossy();
        let source = std::fs::read_to_string(&file).expect("a corpus file is text");
        assert!(source.starts_with("//"), "{name} says what it covers");
        // A program that reaches Intl runs only when luna-js has it, as official QuickJS does.
        if !cfg!(feature = "intl") && source.contains("Intl") {
            continue;
        }
        differences.extend(compare(&name, &source));
    }
    assert!(differences.is_empty(), "{}", differences.join("\n"));
}

#[test]
fn a_difference_names_the_corpus_file_and_the_first_differing_line() {
    // An error of luna-js has an own `stack`; one of official QuickJS inherits an accessor.
    let source = "out('same'); out(Object.getOwnPropertyNames(new Error('m'))); out('later')";
    let found = compare("stack.js", source).expect("the keys differ");
    let mut lines = found.lines();
    assert_eq!(lines.next(), Some("stack.js: printed line 2 differs"));
    assert!(
        lines
            .next()
            .is_some_and(|line| line.starts_with("  luna-js: "))
    );
    assert!(
        lines
            .next()
            .is_some_and(|line| line.starts_with("  oracle:  "))
    );

    assert_eq!(compare("same.js", "out(1, 'a', [null, {}])"), None);

    let outcome = |printed: &str, ended| Outcome {
        printed: printed.to_string(),
        ended,
        limit: None,
        job_errors: 0,
    };
    let constructor = "TypeError".to_string();
    let (ours, theirs) = (
        outcome("1\n", Ended::Threw { constructor }),
        outcome("1\n", Ended::Normal),
    );
    let ended = difference("ends.js", &ours, &theirs).expect("the endings differ");
    assert!(
        ended.starts_with("ends.js: the program ended differently"),
        "{ended}"
    );
    let missing =
        difference("less.js", &outcome("", Ended::Normal), &theirs).expect("a line is missing");
    assert!(
        missing.contains("printed line 1 differs") && missing.contains("luna-js: nothing"),
        "{missing}"
    );
}

#[test]
#[cfg(feature = "intl")]
fn a_name_the_corpus_leaves_for_later_is_one_luna_js_does_not_have() {
    let file = corpus().join("intrinsic_property_order.js");
    let source = std::fs::read_to_string(file).expect("a corpus file is text");
    let listed = format!("{source}\nprint(built.join(' '));");
    let ran = run(&program(&listed)).expect("the program ends");
    let built = ran.printed.lines().last();
    assert_eq!(built, Some(""), "take these out of their `later` lists");
}

#[test]
fn a_number_written_in_fewer_digits_that_read_back_alike_is_no_difference() {
    // The departure on powers of two: luna-js writes the fewest digits, QuickJS one more.
    let outcome = |printed: &str| Outcome {
        printed: printed.to_string(),
        ended: Ended::Normal,
        limit: None,
        job_errors: 0,
    };
    let (ours, theirs) = (
        outcome("[5.960464477539063e-8, \"x\"] -5.960464477539063e-8\n"),
        outcome("[5.9604644775390625e-8, \"x\"] -5.9604644775390625e-8\n"),
    );
    assert_eq!(difference("power.js", &ours, &theirs), None);
    // A digit more on luna-js's side, another Number, or other text is a difference.
    for (ours, theirs) in [
        ("5.9604644775390625e-8\n", "5.960464477539063e-8\n"),
        ("5.960464477539062e-8\n", "5.9604644775390625e-8\n"),
        (
            "[5.960464477539063e-8, \"y\"]\n",
            "[5.9604644775390625e-8, \"x\"]\n",
        ),
        ("1.5 2\n", "1.5\n"),
        // Text that reads as the same Number but is not how QuickJS writes one.
        ("1.0\n", "1.00\n"),
        ("1e21\n", "1e+21\n"),
        ("7\n", "007\n"),
        ("1.5\n", "1.50\n"),
        ("Thu, 1 Jan 1970\n", "Thu, 01 Jan 1970\n"),
        ("1970-01-01T1:05:00\n", "1970-01-01T01:05:00\n"),
        // The same Number rounded at other counts of digits than QuickJS's 17.
        ("0.1\n", "0.100000000000000006\n"),
        ("0.1\n", "0.10000000000000000555\n"),
        ("0.3\n", "0.299999999999999988898\n"),
    ] {
        let differs = difference("power.js", &outcome(ours), &outcome(theirs)).is_some();
        assert!(differs, "{ours:?} and {theirs:?}");
    }
}

#[test]
fn large_bigints_and_their_text_end_as_quickjs_s_do_within_the_oracle_s_fuel() {
    for source in [
        "print(String(2n ** 1000000n).length);",
        "print(1n == '1'.repeat(400000), 1n < '1'.repeat(400000));",
        "BigInt('1'.repeat(400000));",
        "BigInt('0'.repeat(400000) + '7');",
        "print(BigInt('9'.repeat(315000)) % 1000n);",
        "print((2n ** 1000000n).toString(3).length, (2n ** 1000000n).toString(36).length);",
        // Around the count of digits official QuickJS refuses, in radix 10 and 16.
        "var ns = [310000, 315000, 315653];
         for (var i = 0; i < 3; i++) {
             try { BigInt('9'.repeat(ns[i])); print(ns[i]); } catch (e) { print(ns[i], e.name); }
         }",
        "var ns = [262139, 262143, 262144];
         for (var i = 0; i < 3; i++) {
             try { BigInt('0x' + 'f'.repeat(ns[i])); print(ns[i]); } catch (e) { print(ns[i], e.name); }
         }",
    ] {
        assert_eq!(compare("bigint.js", source), None, "{source}");
    }
    // A literal of those digits.
    for digits in [310000, 315000] {
        let source = format!("print({}n % 1000n);", "9".repeat(digits));
        assert_eq!(compare("literal.js", &source), None, "{digits} digits");
    }
}

#[test]
fn long_numeric_texts_read_as_quickjs_reads_them() {
    let source = "
        var n = 1 << 20, ones = '1'.repeat(n), zeros = '0'.repeat(n);
        var texts = [ones, '0.' + zeros + '123', ones + 'e-' + n, '1' + zeros + 'e-' + n,
            zeros + '17', '\\u2000'.repeat(n) + '7', ones + 'x', '0x' + 'f'.repeat(n),
            '-' + ones.slice(0, 400) + '.5e-380', ' '.repeat(n) + '-0'];
        for (var i = 0; i < texts.length; i++) {
            var t = texts[i];
            print(i, Number(t), parseFloat(t), parseInt(t), parseInt(t, 16), 1n == t, 1n < t);
            try { print(JSON.parse(t)); } catch (e) { print(e.name); }
            try { print(BigInt(t) % 1000n); } catch (e) { print(e.name); }
        }";
    assert_eq!(compare("long_numbers.js", source), None);
}

#[test]
fn the_jobs_that_throw_are_counted_on_both_engines_and_compared() {
    // Two cleanup callbacks that throw, after the program ended; a third that does not.
    let source =
        "var f = new FinalizationRegistry(function (held) { out(held); if (held) throw held; });
        (function () { var t = {}; t.self = t; f.register(t, 1); })();
        (function () { var t = {}; t.self = t; f.register(t, 2); })();
        (function () { var t = {}; t.self = t; f.register(t, 0); })();
        gc(); gc();";
    let program = program(source);
    let (ours, theirs) = (run(&program).unwrap(), quickjs(&program).unwrap());
    assert_eq!((ours.job_errors, theirs.job_errors), (2, 2));
    assert_eq!(difference("jobs.js", &ours, &theirs), None);
    let fewer = Outcome {
        job_errors: 1,
        ..ours.clone()
    };
    let found = difference("jobs.js", &fewer, &theirs).expect("the counts differ");
    assert!(
        found.starts_with("jobs.js: jobs threw differently"),
        "{found}"
    );
}

