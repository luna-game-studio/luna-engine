//! Official QuickJS as an oracle: what a program prints on it and how the program ends.

use std::path::Path;

use luna_js_oracle::{COMMIT, Compiled, Ended, Outcome, compile, run, sources_in};

fn ran(source: &str) -> Outcome {
    run(source).expect("official QuickJS runs the program")
}

#[test]
fn the_oracle_prints_what_the_program_prints_and_reports_a_thrown_constructor() {
    let printed = ran("print(1 + 1, 'two'); print(); print([1, 2] + '')");
    assert_eq!(printed.printed, "2 two\n\n1,2\n");
    assert_eq!(printed.ended, Ended::Normal);

    // What is not printable ASCII is written as its UTF-16 code units.
    let escaped = ran(r"print('a\\b\n', 'é', '\u{1F600}', '\uD800')");
    assert_eq!(
        escaped.printed,
        "a\\u005cb\\u000a \\u00e9 \\ud83d\\ude00 \\ud800\n"
    );

    let threw = ran("print('before'); null.x; print('after')");
    assert_eq!(threw.printed, "before\n");
    let constructor = "TypeError".to_string();
    assert_eq!(threw.ended, Ended::Threw { constructor });

    let own = ran("function Mine() {} throw new Mine()");
    let constructor = "Mine".to_string();
    assert_eq!(own.ended, Ended::Threw { constructor });
    // What is not an object, or has no constructor to read, has no name.
    for nameless in ["throw 1", "throw null", "throw Object.create(null)"] {
        let constructor = String::new();
        assert_eq!(ran(nameless).ended, Ended::Threw { constructor });
    }

    // A program that does not parse runs no part of itself; one that throws a
    // SyntaxError of its own ran.
    let unparsed = ran("print('never'); let let = 1");
    assert_eq!(unparsed.printed, "");
    assert_eq!(unparsed.ended, Ended::SyntaxError);
    let constructor = "SyntaxError".to_string();
    let thrown = ran("throw new SyntaxError('mine')");
    assert_eq!(thrown.ended, Ended::Threw { constructor });

    // Each run is a new realm, and a program that never ends is ended.
    assert_eq!(ran("globalThis.kept = 1").ended, Ended::Normal);
    assert_eq!(ran("print(typeof kept)").printed, "undefined\n");
    let endless = run("for (;;) {}").unwrap_err();
    assert!(endless.contains("did not end"), "{endless}");
}

#[test]
fn compiling_without_running_tells_a_program_from_a_syntax_error_and_a_limit() {
    let compiled = |text: &str, module| compile(text.as_bytes(), module).unwrap();
    // Compiled, not run: the throw does not happen.
    assert_eq!(compiled("throw 1; print(2)", false), Compiled::Compiled);
    assert_eq!(compiled("let x; let x;", false), Compiled::SyntaxError);
    assert_eq!(compiled("/(/", false), Compiled::SyntaxError);
    assert_eq!(
        compiled("import x from 'nowhere'; export { x };", true),
        Compiled::Compiled
    );
    assert_eq!(compiled("export { x };", true), Compiled::SyntaxError);
    let deep = format!("{}1{}", "(".repeat(100_000), ")".repeat(100_000));
    assert_eq!(compiled(&deep, false), Compiled::Limit);
}

#[test]
fn a_limit_quickjs_meets_is_recorded_with_the_lines_printed_before_it() {
    // Caught and never printed, it is still recorded.
    let caught =
        ran("print(1); function down() { down(); } try { down(); } catch (e) {} print(2);");
    assert_eq!(caught.printed, "1\n2\n");
    assert_eq!((caught.ended, caught.limit), (Ended::Normal, Some(1)));
    // Nothing catches it.
    let uncaught = ran("print('before'); function down() { down(); } down();");
    let constructor = "InternalError".to_string();
    assert_eq!(uncaught.ended, Ended::Threw { constructor });
    assert_eq!(uncaught.limit, Some(1));
    // Memory, and a regular expression's memory.
    let memory = ran("var s = 'ab'; try { for (;;) s += s; } catch (e) {} print(s.length > 0);");
    assert_eq!((memory.printed.as_str(), memory.limit), ("true\n", Some(0)));
    // An InternalError the program makes is no limit of QuickJS's.
    let own = ran("throw new InternalError('stack overflow')");
    assert_eq!(own.limit, None);
    assert_eq!(ran("print(1)").limit, None);
}

#[test]
fn missing_quickjs_sources_fail_naming_the_fetch_script() {
    let nowhere = Path::new(env!("CARGO_TARGET_TMPDIR")).join("no-sources-here");
    let failed = sources_in(Some(nowhere.clone())).unwrap_err();
    assert!(failed.contains("tools/fetch-js-sources.sh"), "{failed}");
    assert!(
        failed.contains(&nowhere.join("quickjs").display().to_string()),
        "{failed}"
    );
}

#[test]
fn the_oracle_is_the_pinned_commit() {
    let pins = Path::new(env!("CARGO_MANIFEST_DIR")).join("../luna-js/sources.toml");
    let pins = std::fs::read_to_string(pins).expect("the pins are readable");
    let quickjs = pins.split("[quickjs]").nth(1).expect("a pin of QuickJS");
    let pinned = quickjs
        .lines()
        .find_map(|line| line.strip_prefix("commit = "))
        .expect("the pinned commit")
        .trim_matches('"');
    assert_eq!(COMMIT, pinned);
}

#[test]
fn the_oracle_runs_the_jobs_a_program_queues_after_it() {
    let source = "Promise.resolve(1).then(v => { print('job', v); return Promise.reject(2); });
        (async () => { await null; print('awaited'); })();
        print('script');";
    let outcome = ran(source);
    assert_eq!(outcome.printed, "script\njob 1\nawaited\n");
    assert_eq!(outcome.ended, Ended::Normal);
}
