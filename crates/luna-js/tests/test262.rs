//! The test262 runner: its filter, its known failures, and the runs over the pinned tests.

use std::fs;
use std::path::{Path, PathBuf};
use std::thread::available_parallelism;
use std::time::Instant;

use luna_js::testing::test262::{Counts, Later, Run, at_pin, metadata, pruned, sample, sources_in};

/// A checkout of test262 with an empty harness and the tests given.
fn checkout(name: &str, tests: &[(&str, &str)]) -> PathBuf {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = fs::remove_dir_all(&root);
    for directory in [
        "harness",
        "test/annexB",
        "test/built-ins",
        "test/intl402",
        "test/language",
    ] {
        fs::create_dir_all(root.join(directory)).unwrap();
    }
    for file in ["assert.js", "sta.js", "doneprintHandle.js"] {
        fs::write(root.join("harness").join(file), "").unwrap();
    }
    for (path, source) in tests {
        let path = root.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, source).unwrap();
    }
    root
}

fn run(test262: PathBuf, features: &str, known_failures: &str) -> Run {
    Run {
        test262,
        features: features.to_string(),
        known_failures: known_failures.to_string(),
        only: None,
    }
}

const PASSES: &str = "/*---\nfeatures: [let]\n---*/\nlet a = 1;\nif (a !== 1) throw 1;\n";
const THROWS: &str = "/*---\nfeatures:\n  - let\n  - const\nflags: [onlyStrict]\n---*/\nthrow 1;\n";
const FEATURES: &str = "[features]\n\"let\" = \"in\"\n\"const\" = \"in\"\n\"later\" = \"ES2026\"\n[paths]\n\"test/language/later/\" = \"ES2026\"\n";

#[test]
fn a_tag_features_toml_does_not_classify_fails_the_run_naming_it() {
    let tests = [
        ("test/language/a/passes.js", PASSES),
        (
            "test/language/a/unknown.js",
            "/*---\nfeatures: [let, made-up-tag]\n---*/\n",
        ),
    ];
    let root = checkout("unclassified", &tests);
    let failed = run(root.clone(), FEATURES, "").run(2).unwrap_err();
    assert!(
        failed.contains("'made-up-tag'") && failed.contains("test/language/a/unknown.js"),
        "{failed}"
    );
    assert!(run(root, FEATURES, "").scope().is_err());

    // With every tag classified the run counts: in scope by tag and by path, or skipped.
    let tests = [
        ("test/language/a/passes.js", PASSES),
        ("test/language/a/throws.js", THROWS),
        (
            "test/language/a/out.js",
            "/*---\nfeatures: [let, later]\n---*/\nthrow 1;\n",
        ),
        ("test/language/later/out.js", "throw 1;\n"),
        (
            "test/built-ins/b/negative.js",
            "/*---\nnegative:\n  phase: parse\n  type: SyntaxError\n---*/\nvar = 1;\n",
        ),
        (
            "test/built-ins/b/not-negative.js",
            "/*---\nnegative:\n  phase: parse\n  type: SyntaxError\n---*/\nvar a = 1;\n",
        ),
        ("test/built-ins/b/wrong_FIXTURE.js", "throw 1;\n"),
        ("test/intl402/c/counted.js", "throw 1;\n"),
    ];
    let run = run(checkout("classified", &tests), FEATURES, "");
    let report = run.run(2).unwrap();
    let counts = |passed, failed, skipped| Counts {
        passed,
        failed,
        known: 0,
        skipped,
    };
    assert_eq!(report.directories["language/a"], counts(1, 1, 1));
    assert_eq!(report.directories["language/later"], counts(0, 0, 1));
    assert_eq!(report.directories["built-ins/b"], counts(1, 1, 0));
    assert_eq!(report.directories["intl402/c"], counts(0, 1, 0));
    assert_eq!(report.counts("").scope(), 5);
    assert_eq!(run.scope().unwrap().len(), 5);
    let failures: Vec<&str> = report
        .failures
        .iter()
        .map(|(path, _)| path.as_str())
        .collect();
    assert_eq!(
        failures,
        [
            "test/built-ins/b/not-negative.js",
            "test/intl402/c/counted.js",
            "test/language/a/throws.js"
        ]
    );
    assert!(
        report.failures[2].1.starts_with("strict: 1"),
        "{:?}",
        report.failures[2]
    );
    assert!(
        report.json().contains(
            "\"language/a\": {\"passed\": 1, \"failed\": 1, \"known\": 0, \"skipped\": 1}"
        )
    );
}

#[test]
fn a_negative_test_does_not_pass_on_an_error_for_what_is_not_supported_yet() {
    let negative = |source: &str| {
        format!("/*---\nnegative:\n  phase: parse\n  type: SyntaxError\n---*/\n{source}\n")
    };
    let tests = [
        // No syntax error, but syntax the compiler does not take yet.
        (
            "test/language/a/unsupported.js",
            negative("var a; delete a?.b;"),
        ),
        (
            "test/language/a/unsupported-module.js",
            negative("var a; delete a?.b;").replace("---*/", "flags: [module]\n---*/"),
        ),
        // A syntax error in such syntax is one all the same.
        (
            "test/language/a/real.js",
            negative("class A { constructor() {} constructor() {} }"),
        ),
        ("test/language/a/plain.js", negative("var = 1;")),
    ];
    let tests: Vec<(&str, &str)> = tests
        .iter()
        .map(|(path, source)| (*path, source.as_str()))
        .collect();
    let report = run(checkout("unsupported", &tests), FEATURES, "")
        .run(2)
        .unwrap();
    let counts = Counts {
        passed: 2,
        failed: 2,
        known: 0,
        skipped: 0,
    };
    assert_eq!(report.directories["language/a"], counts);
    let failures: Vec<&str> = report
        .failures
        .iter()
        .map(|(path, _)| path.as_str())
        .collect();
    assert_eq!(
        failures,
        [
            "test/language/a/unsupported-module.js",
            "test/language/a/unsupported.js"
        ]
    );
    assert!(
        report.failures[1]
            .1
            .contains("delete of an optional chain is not supported yet"),
        "{:?}",
        report.failures[1]
    );
}

#[test]
fn a_listed_known_failure_that_passes_fails_the_run() {
    let tests = [
        ("test/language/a/passes.js", PASSES),
        ("test/language/a/throws.js", THROWS),
    ];
    let root = checkout("known", &tests);
    let both = "[\"not there yet\"]\n\"test/language/a/passes.js\" = \"a reason\"\n\"test/language/a/throws.js\" = \"a reason\"\n";
    let failed = run(root.clone(), FEATURES, both).run(1).unwrap_err();
    assert!(
        failed.contains("known failure") && failed.contains("test/language/a/passes.js"),
        "{failed}"
    );
    assert!(!failed.contains("throws.js"), "{failed}");

    // A listed test that fails is counted as known, and is no failure of the run.
    let one = "[\"not there yet\"]\n\"test/language/a/throws.js\" = \"a reason\"\n";
    let report = run(root, FEATURES, one).run(1).unwrap();
    assert_eq!(
        report.directories["language/a"],
        Counts {
            passed: 1,
            failed: 0,
            known: 1,
            skipped: 0
        }
    );
    assert!(report.failures.is_empty());
}

#[test]
fn missing_sources_fail_naming_the_fetch_script() {
    let nowhere = Path::new(env!("CARGO_TARGET_TMPDIR")).join("no-sources-here");
    let failed = sources_in(Some(nowhere.clone())).unwrap_err();
    assert!(failed.contains("tools/fetch-js-sources.sh"), "{failed}");
    assert!(
        failed.contains(&nowhere.join("test262").display().to_string()),
        "{failed}"
    );
}

#[test]
fn a_checkout_at_another_commit_fails_naming_the_pinned_one() {
    let (pinned, other) = ("1".repeat(40), "2".repeat(40));
    let pins = format!(
        "# The pins.\n[test262]\nrepository = \"https://example.invalid/t.git\"\ncommit = \"{pinned}\"\n\n[quickjs]\ncommit = \"{other}\"\n"
    );
    let root = checkout("another-commit", &[]);
    let git = root.join(".git");
    fs::create_dir_all(git.join("refs/heads")).unwrap();

    fs::write(git.join("HEAD"), format!("{other}\n")).unwrap();
    let failed = at_pin(&root, &pins).unwrap_err();
    assert!(
        failed.contains(&pinned) && failed.contains(&other),
        "{failed}"
    );
    assert!(failed.contains("tools/fetch-js-sources.sh"), "{failed}");

    // At the pin: the commit itself checked out, or a branch that is there.
    fs::write(git.join("HEAD"), format!("{pinned}\n")).unwrap();
    assert_eq!(at_pin(&root, &pins), Ok(()));
    fs::write(git.join("HEAD"), "ref: refs/heads/main\n").unwrap();
    fs::write(git.join("refs/heads/main"), format!("{pinned}\n")).unwrap();
    assert_eq!(at_pin(&root, &pins), Ok(()));
    fs::remove_file(git.join("refs/heads/main")).unwrap();
    fs::write(
        git.join("packed-refs"),
        format!("# pack-refs with: peeled\n{other} refs/heads/other\n{pinned} refs/heads/main\n"),
    )
    .unwrap();
    assert_eq!(at_pin(&root, &pins), Ok(()));

    // What is not a checkout of git, or has no pin, fails too.
    fs::remove_dir_all(&git).unwrap();
    assert!(at_pin(&root, &pins).unwrap_err().contains(&pinned));
    assert!(at_pin(&root, "[quickjs]\ncommit = \"1\"\n").is_err());
}

#[test]
fn every_intl402_feature_tag_is_classified() {
    let tests = [
        ("test/intl402/a/known.js", "/*---\nfeatures: [let]\n---*/\n"),
        (
            "test/intl402/a/unknown.js",
            "/*---\nfeatures: [Intl.Made-up]\n---*/\n",
        ),
    ];
    let failed = run(checkout("intl-unclassified", &tests), FEATURES, "")
        .scope()
        .unwrap_err();
    assert!(
        failed.contains("'Intl.Made-up'") && failed.contains("test/intl402/a/unknown.js"),
        "{failed}"
    );
    // At the pin every tag of ECMA-402's tests is classified, and their scope is counted.
    let scope = Run::at_the_pin().unwrap().scope().unwrap();
    let intl = scope
        .iter()
        .filter(|path| path.starts_with("test/intl402/"));
    assert!(intl.count() > 1000);
}

#[test]
fn temporal_dependent_intl_tests_are_out_of_scope() {
    let run = Run::at_the_pin().unwrap();
    let scope = run.scope().unwrap();
    let mentions_temporal = |path: &&String| {
        let source = fs::read_to_string(run.test262.join(path.as_str())).unwrap();
        metadata(&source)
            .features
            .iter()
            .any(|tag| tag == "Temporal")
    };
    let intl: Vec<&String> = scope
        .iter()
        .filter(|path| path.starts_with("test/intl402/"))
        .collect();
    assert!(
        !intl
            .iter()
            .any(|path| path.starts_with("test/intl402/Temporal/"))
    );
    assert!(!intl.iter().any(mentions_temporal));
    // And a later edition's tests that no tag separates are out by their paths.
    for path in [
        "test/intl402/Locale/prototype/variants/name.js",
        "test/intl402/PluralRules/notation.js",
        "test/intl402/Locale/prototype/getWeekInfo/name.js",
    ] {
        assert!(!scope.iter().any(|listed| listed == path), "{path}");
    }
}

#[test]
fn front_matter_is_read_whatever_ends_its_lines() {
    // YAML's line breaks: a test that uses carriage returns as its line terminators ends
    // the lines of its front matter with them too.
    for end in ["\r", "\r\n"] {
        let text = "/*---\nincludes: [a.js]\nflags:\n  - raw\n---*/\n".replace('\n', end);
        let read = metadata(&text);
        assert_eq!(
            (read.includes, read.flags),
            (vec!["a.js".to_string()], vec!["raw".to_string()]),
            "{end:?}"
        );
    }
}

#[test]
fn front_matter_is_read_in_both_list_forms() {
    let read = metadata(
        "/*---\ndescription: |\n  flags: [not, these]\nincludes: [a.js, b.js]\nflags:\n  - onlyStrict\n  - async\nfeatures: [let]\nnegative:\n  phase: runtime\n  type: TypeError\n---*/\n",
    );
    assert_eq!(read.includes, ["a.js", "b.js"]);
    assert_eq!(read.flags, ["onlyStrict", "async"]);
    assert_eq!(read.features, ["let"]);
    assert_eq!(
        read.negative,
        Some(("runtime".to_string(), "TypeError".to_string()))
    );
}

fn threads() -> usize {
    available_parallelism().map_or(1, usize::from)
}

fn show(name: &str, counts: Counts) {
    let Counts {
        passed,
        failed,
        known,
        skipped,
    } = counts;
    let scope = counts.scope();
    let rate = if scope == 0 {
        0.0
    } else {
        100.0 * f64::from(passed) / f64::from(scope)
    };
    println!(
        "{name}: {passed} of {scope} in scope pass ({rate:.2}%), {failed} fail, {known} known, {skipped} skipped by feature"
    );
}

/// The sample: 500 tests of ECMA-262's scope and 100 of ECMA-402's, each evenly spaced
/// through the sorted list of them at the pin.
#[test]
fn the_sample_runs() {
    let mut run = Run::at_the_pin().unwrap();
    run.only = Some(the_sample(&run));
    if std::env::var_os("LUNA_JS_PRUNE_KNOWN").is_some() {
        // Rewrites the list without the tests that pass now, the others under what each
        // waits for. A failing test the list does not have is not added: it fails below.
        let listed = std::mem::take(&mut run.known_failures);
        let mut failing = run.run(threads()).unwrap().failures;
        // The intl402 failures outside the sample are not run here: they stay as listed.
        let sample = run.only.clone().unwrap_or_default();
        let unrun = known_entries(&listed)
            .into_iter()
            .filter(|(path, ..)| !sample.contains(path))
            .map(|(path, ..)| (path, String::new()));
        failing.extend(unrun);
        let later = Later::new(&run.test262).unwrap();
        run.known_failures = pruned(&listed, &failing, &later).unwrap();
        let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("test262/known_failures.toml");
        fs::write(file, &run.known_failures).unwrap();
    }
    let report = run.run(threads()).unwrap();
    show("the sample", report.counts(""));
    show("intl402", report.counts("intl402"));
    for directory in ["language", "built-ins", "annexB", "intl402"] {
        show(directory, report.counts(directory));
    }
    for (path, why) in &report.failures {
        println!("FAILED {path}: {why}");
    }
    assert!(
        report.failures.is_empty(),
        "{} tests fail that known_failures.toml does not list",
        report.failures.len()
    );
}

/// The tests of the sample: 500 of ECMA-262's scope and 100 of ECMA-402's, each evenly
/// spaced through the sorted list of them at the pin.
fn the_sample(run: &Run) -> Vec<String> {
    let scope = run.scope().unwrap();
    let (intl, ecma262): (Vec<String>, Vec<String>) = scope
        .into_iter()
        .partition(|path| path.starts_with("test/intl402/"));
    // Without Intl, intl402 is not run.
    let intl = match cfg!(feature = "intl") {
        true => sample(&intl, 100),
        false => Vec::new(),
    };
    [sample(&ecma262, 500), intl].concat()
}

/// Each entry of `known_failures.toml`: the test, and the reason it is listed under.
fn known_entries(known: &str) -> Vec<(String, String, String)> {
    let mut entries = Vec::new();
    let mut table = String::new();
    for line in known.lines().filter(|line| !line.starts_with('#')) {
        if let Some(name) = line.strip_prefix('[') {
            table = name.trim_end_matches(']').trim_matches('"').to_string();
        } else if let Some((path, slice)) = line.split_once(" = ") {
            let unquoted = |text: &str| text.trim().trim_matches('"').to_string();
            entries.push((unquoted(path), table.clone(), unquoted(slice)));
        }
    }
    entries
}

#[test]
fn every_known_failure_has_a_reason_and_still_fails() {
    let mut run = Run::at_the_pin().unwrap();
    let entries = known_entries(&run.known_failures);
    let sampled = the_sample(&run);
    for (path, table, slice) in &entries {
        assert!(
            !table.is_empty() && !slice.is_empty(),
            "{path} is listed without a reason"
        );
        assert!(
            sampled.contains(path) || path.starts_with("test/intl402/"),
            "{path} is listed but not in the sample"
        );
    }
    run.known_failures = String::new();
    run.only = Some(entries.iter().map(|(path, ..)| path.clone()).collect());
    let report = run.run(threads()).unwrap();
    let failing: Vec<&String> = report.failures.iter().map(|(path, _)| path).collect();
    for (path, ..) in &entries {
        assert!(failing.contains(&path), "{path} is listed but passes");
    }
}

/// The reason of a known `intl402` failure, and the directory of `intl402` it is listed
/// under.
#[test]
fn every_known_intl_failure_has_a_reason_and_a_directory() {
    let run = Run::at_the_pin().unwrap();
    let entries = known_entries(&run.known_failures);
    let intl: Vec<_> = entries
        .iter()
        .filter(|(path, ..)| path.starts_with("test/intl402/"))
        .collect();
    assert!(!intl.is_empty());
    for (path, table, reason) in intl {
        let directory = path.split('/').nth(2).unwrap_or_default();
        assert_eq!(table, &format!("intl402/{directory}"), "{path}'s table");
        let (kind, why) = reason.split_once(": ").unwrap_or_default();
        assert!(
            matches!(kind, "data" | "icu4x") && !why.is_empty(),
            "{path}'s reason: {reason}"
        );
    }
}

/// A known failure for a locale-data difference names the locale, the text the test expects
/// and the text the data gives: `data: <locale>: … expects «…», gives «…»`.
#[test]
fn a_data_failure_names_the_locale_and_the_expected_text() {
    let run = Run::at_the_pin().unwrap();
    let entries = known_entries(&run.known_failures);
    let data: Vec<_> = entries
        .iter()
        .filter_map(|(path, _, reason)| Some((path, reason.strip_prefix("data: ")?)))
        .collect();
    assert!(!data.is_empty());
    for (path, why) in data {
        let (tag, texts) = why.split_once(": ").unwrap_or_default();
        let subtag =
            |part: &str| !part.is_empty() && part.chars().all(|c| c.is_ascii_alphanumeric());
        assert!(tag.split('-').all(subtag), "{path} names no locale: {why}");
        let expects = texts.find("expects «");
        let gives = texts.find("», gives ");
        assert!(
            expects
                .zip(gives)
                .is_some_and(|(expects, gives)| expects < gives),
            "{path} gives no expected and given text: {why}"
        );
    }
}

/// The sample's tests pass and fail in the sample run as they do in the full run: the
/// sample stands for the scope.
#[test]
#[ignore = "the whole of test262 in scope: minutes"]
fn the_sample_run_matches_the_full_runs_counts_for_its_tests() {
    let mut run = Run::at_the_pin().unwrap();
    run.known_failures = String::new();
    let full = run.run(threads()).unwrap();
    run.only = Some(the_sample(&run));
    let sampled = run.run(threads()).unwrap();
    let sample = run.only.clone().unwrap();
    let failing_in = |report: &luna_js::testing::test262::Report| {
        let mut failing: Vec<String> = report
            .failures
            .iter()
            .map(|(path, _)| path.clone())
            .filter(|path| sample.contains(path))
            .collect();
        failing.sort();
        failing
    };
    assert_eq!(failing_in(&sampled), failing_in(&full));
}

/// Every test in scope: the counts per directory go to `target/test262/report.json`.
#[test]
#[ignore = "the whole of test262 in scope: minutes"]
fn the_full_run() {
    let mut run = Run::at_the_pin().unwrap();
    // Only the tests under the paths `LUNA_JS_ONLY` names, with commas between them.
    if let Ok(only) = std::env::var("LUNA_JS_ONLY") {
        let prefixes: Vec<&str> = only.split(',').filter(|p| !p.is_empty()).collect();
        let scope = run.scope().unwrap();
        let within = |path: &String| prefixes.iter().any(|prefix| path.starts_with(prefix));
        run.only = Some(scope.into_iter().filter(within).collect());
    }
    let started = Instant::now();
    let report = match run.run(threads()) {
        Ok(report) => report,
        // The known failures are those of the sample: one that passes fails the sample.
        Err(why) => panic!("{why}"),
    };
    let seconds = started.elapsed().as_secs_f64();
    let directory = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/test262");
    fs::create_dir_all(&directory).unwrap();
    fs::write(directory.join("report.json"), report.json()).unwrap();
    let failures: Vec<String> = report
        .failures
        .iter()
        .map(|(path, why)| format!("{path}: {why}\n"))
        .collect();
    fs::write(directory.join("failures.txt"), failures.concat()).unwrap();
    println!(
        "the ES2025 scope at the pin: {} tests, run in {seconds:.1} s on {} threads",
        report.counts("").scope(),
        threads()
    );
    show("everything", report.counts(""));
    for directory in ["language", "built-ins", "annexB", "intl402"] {
        show(directory, report.counts(directory));
    }
    // Deeper directories, named by `LUNA_JS_COUNT` with commas between them.
    let named = std::env::var("LUNA_JS_COUNT").unwrap_or_default();
    let scope = run.scope().unwrap();
    for directory in named.split(',').filter(|name| !name.is_empty()) {
        let within = |path: &&String| path.starts_with(&format!("test/{directory}/"));
        let in_scope = scope.iter().filter(within).count();
        let failing = report.failures.iter().chain(&report.known);
        let failing = failing.filter(|(path, _)| within(&path)).count();
        let passed = in_scope - failing;
        let rate = 100.0 * passed as f64 / in_scope.max(1) as f64;
        println!("{directory}: {passed} of {in_scope} in scope pass ({rate:.2}%)");
    }
}

/// The directories phase A is measured in: the language, and the built-ins of ECMA-262's
/// clauses 19 and 20.
const PHASE_A: [&str; 13] = [
    "language/",
    "built-ins/Object/",
    "built-ins/Function/",
    "built-ins/Boolean/",
    "built-ins/Symbol/",
    "built-ins/Error/",
    "built-ins/NativeErrors/",
    "built-ins/AggregateError/",
    "built-ins/global/",
    "built-ins/isFinite/",
    "built-ins/isNaN/",
    "built-ins/parseFloat/",
    "built-ins/parseInt/",
];

/// Phase A's target: of the tests of its directories that do not wait for what a later
/// slice brings, 90% pass; and 25% of the whole scope pass. A failing test waits for a
/// later slice when its failure names syntax the compiler refuses as not supported yet, a
/// global of ECMA-262 the realm lacks, or a built-in function the realm lacks.
#[test]
#[ignore = "the whole of test262 in scope: minutes"]
fn phase_a_reaches_its_target() {
    let run = Run::at_the_pin().unwrap();
    let report = run.run(threads()).unwrap();
    let later = Later::new(&run.test262).unwrap();
    let within = |path: &str, directory: &str| path.starts_with(&format!("test/{directory}"));
    let failing = || report.failures.iter().chain(&report.known);
    let (mut passed, mut ours, mut waiting) = (0, 0, 0);
    let mut waits: std::collections::BTreeMap<String, u32> = Default::default();
    for directory in PHASE_A {
        let (mut fail, mut wait) = (0, 0);
        for (_, why) in failing().filter(|(path, _)| within(path, directory)) {
            match later.waits_for(why) {
                Some((what, slice)) => {
                    wait += 1;
                    *waits.entry(format!("{what} ({slice})")).or_default() += 1;
                }
                None => fail += 1,
            }
        }
        let pass = report.counts(directory.trim_end_matches('/')).passed;
        let rate = 100.0 * f64::from(pass) / f64::from((pass + fail).max(1));
        println!(
            "{directory}: {pass} pass, {fail} fail, {wait} wait for a later slice ({rate:.2}%)"
        );
        (passed, ours, waiting) = (passed + pass, ours + fail, waiting + wait);
    }
    let mut waits: Vec<(String, u32)> = waits.into_iter().collect();
    waits.sort_by_key(|(_, count)| std::cmp::Reverse(*count));
    for (what, count) in waits.iter().take(40) {
        println!("  waiting for {what}: {count}");
    }
    let rate = f64::from(passed) / f64::from(passed + ours);
    let everything = report.counts("");
    let whole = f64::from(everything.passed) / f64::from(everything.scope());
    println!(
        "phase A: {passed} pass, {ours} fail, {waiting} wait for a later slice: {:.2}%; the scope: {} of {} pass ({:.2}%)",
        100.0 * rate,
        everything.passed,
        everything.scope(),
        100.0 * whole
    );
    let ours: Vec<String> = failing()
        .filter(|(path, why)| {
            PHASE_A.iter().any(|directory| within(path, directory))
                && later.waits_for(why).is_none()
        })
        .map(|(path, why)| format!("{path}: {why}\n"))
        .collect();
    let directory = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/test262");
    fs::create_dir_all(&directory).unwrap();
    fs::write(directory.join("phase_a_failures.txt"), ours.concat()).unwrap();
    assert!(rate >= 0.90, "{:.2}% of phase A's tests pass", 100.0 * rate);
    assert!(whole >= 0.25, "{:.2}% of the scope pass", 100.0 * whole);
}

/// Phase B's target: of the tests of `language` and of `built-ins/Promise` that do not wait
/// for what a slice after phase B brings (modules, `eval` and `with` among them), 95% and
/// 98% pass; and 50% of the whole scope pass. A test that waits for a slice of phase B
/// counts as failing.
#[test]
#[ignore = "the whole of test262 in scope: minutes"]
fn phase_b_reaches_its_target() {
    let run = Run::at_the_pin().unwrap();
    let report = run.run(threads()).unwrap();
    let later = Later::new(&run.test262).unwrap();
    // A ReferenceError that an assertion swallows does not say what was not defined: a
    // test that calls a global a slice after phase B brings waits for it.
    let unnamed = [
        ("eval(", "eval", "M2"),
        ("(eval)", "eval", "M2"),
        ("Reflect.", "Reflect", "C10"),
        ("new Proxy(", "Proxy", "C10"),
    ];
    let after_b = |path: &str, why: &str| {
        let swallowed =
            why.contains("but got a ReferenceError") || why.contains("AsyncTestFailure");
        let source = fs::read_to_string(run.test262.join(path)).unwrap_or_default();
        let named = unnamed
            .iter()
            .find(|(call, ..)| swallowed && source.contains(call))
            .map(|(_, name, slice)| (format!("{name} in an assertion"), *slice));
        named
            .or_else(|| later.waits_for(why))
            .filter(|(_, slice)| !slice.starts_with('B'))
    };
    let mut ours = Vec::new();
    let mut rates = Vec::new();
    for directory in ["language/", "built-ins/Promise/"] {
        let (mut fail, mut wait) = (0, 0);
        let mut waits: std::collections::BTreeMap<String, u32> = Default::default();
        let failing = report.failures.iter().chain(&report.known);
        for (path, why) in
            failing.filter(|(path, _)| path.starts_with(&format!("test/{directory}")))
        {
            match after_b(path, why) {
                Some((what, slice)) => {
                    wait += 1;
                    *waits.entry(format!("{what} ({slice})")).or_default() += 1;
                }
                None => {
                    fail += 1;
                    ours.push(format!("{path}: {why}\n"));
                }
            }
        }
        let pass = report.counts(directory.trim_end_matches('/')).passed;
        let rate = f64::from(pass) / f64::from((pass + fail).max(1));
        println!(
            "{directory}: {pass} pass, {fail} fail, {wait} wait for a slice after phase B ({:.2}%)",
            100.0 * rate
        );
        let mut waits: Vec<(String, u32)> = waits.into_iter().collect();
        waits.sort_by_key(|(_, count)| std::cmp::Reverse(*count));
        for (what, count) in waits.iter().take(12) {
            println!("  waiting for {what}: {count}");
        }
        rates.push(rate);
    }
    let everything = report.counts("");
    let whole = f64::from(everything.passed) / f64::from(everything.scope());
    println!(
        "the scope: {} of {} pass ({:.2}%)",
        everything.passed,
        everything.scope(),
        100.0 * whole
    );
    let directory = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/test262");
    fs::create_dir_all(&directory).unwrap();
    fs::write(directory.join("phase_b_failures.txt"), ours.concat()).unwrap();
    assert!(
        rates[0] >= 0.95,
        "{:.2}% of phase B's language tests pass",
        100.0 * rates[0]
    );
    assert!(
        rates[1] >= 0.98,
        "{:.2}% of phase B's Promise tests pass",
        100.0 * rates[1]
    );
    assert!(whole >= 0.50, "{:.2}% of the scope pass", 100.0 * whole);
}
