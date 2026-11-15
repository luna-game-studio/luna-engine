//! The test262 runner: its filter, its known failures, and the runs over the pinned tests.

use std::fs;
use std::path::{Path, PathBuf};
use std::thread::available_parallelism;
use std::time::Instant;

use luna_js::testing::test262::{Counts, Run, metadata, sample, sources_in};

/// A checkout of test262 with an empty harness and the tests given.
fn checkout(name: &str, tests: &[(&str, &str)]) -> PathBuf {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = fs::remove_dir_all(&root);
    for directory in ["harness", "test/annexB", "test/built-ins", "test/language"] {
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
        ("test/intl402/c/unlisted.js", "throw 1;\n"),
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
    assert_eq!(report.counts("").scope(), 4);
    assert_eq!(run.scope().unwrap().len(), 4);
    let failures: Vec<&str> = report
        .failures
        .iter()
        .map(|(path, _)| path.as_str())
        .collect();
    assert_eq!(
        failures,
        [
            "test/built-ins/b/not-negative.js",
            "test/language/a/throws.js"
        ]
    );
    assert!(
        report.failures[1].1.starts_with("strict: 1"),
        "{:?}",
        report.failures[1]
    );
    assert!(
        report.json().contains(
            "\"language/a\": {\"passed\": 1, \"failed\": 1, \"known\": 0, \"skipped\": 1}"
        )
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

/// The sample: 500 tests in scope, evenly spaced through the sorted list of them at the pin.
#[test]
fn the_sample_runs() {
    let mut run = Run::at_the_pin().unwrap();
    let scope = run.scope().unwrap();
    run.only = Some(sample(&scope, 500));
    let report = run.run(threads()).unwrap();
    show("the sample", report.counts(""));
    for directory in ["language", "built-ins", "annexB"] {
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

/// Every test in scope: the counts per directory go to `target/test262/report.json`.
#[test]
#[ignore = "the whole of test262 in scope: minutes"]
fn the_full_run() {
    let run = Run::at_the_pin().unwrap();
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
    for directory in ["language", "built-ins", "annexB"] {
        show(directory, report.counts(directory));
    }
}
