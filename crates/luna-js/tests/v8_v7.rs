//! The V8 Benchmark Suite, version 7, on `luna-js` and on official QuickJS in the same run:
//! the suite's `base.js` and its eight programs one after the other, as its harness runs
//! them, scored by the harness. The suite is fetched by `tools/fetch-js-sources.sh`.
//!
//! The gate runs in release, pinned and with no other test running:
//! `taskset -c 0-11 cargo test --release -p luna-js --test v8_v7 -- --ignored --nocapture`.

use luna_js::testing::Host;

/// The wall clock, which the harness's `Date` reads.
struct Clock;

impl luna_js::embed::Host for Clock {
    fn now_ms(&mut self) -> Option<f64> {
        let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
        Some(since.unwrap().as_secs_f64() * 1e3)
    }
}

const PROGRAMS: [&str; 8] = [
    "richards",
    "deltablue",
    "crypto",
    "raytrace",
    "earley-boyer",
    "regexp",
    "splay",
    "navier-stokes",
];

/// Runs every suite and prints each program's score, then the suite's.
const RUNNER: &str = "
var scores = [];
BenchmarkSuite.RunSuites({
  NotifyResult: function (name, result) { scores.push(name + ' ' + result); },
  NotifyError: function (name, error) { scores.push(name + ' failed: ' + error); },
  NotifyScore: function (score) { print(scores.join(', ')); print('Score ' + score); }
});
";

/// The suite and the runner as one script.
fn suite() -> String {
    let root = match std::env::var_os("LUNA_JS_SOURCES") {
        Some(root) => std::path::PathBuf::from(root),
        None => std::path::PathBuf::from(std::env::var_os("HOME").unwrap()).join(".cache/luna"),
    };
    let directory = root.join("v8-v7");
    let read = |name: &str| {
        std::fs::read_to_string(directory.join(name)).unwrap_or_else(|_| {
            panic!(
                "{name} is not in {}: run tools/fetch-js-sources.sh",
                directory.display()
            )
        })
    };
    let mut text = read("base.js");
    for program in PROGRAMS {
        text.push_str(&read(&format!("{program}.js")));
    }
    text.push_str(RUNNER);
    text
}

/// Each program's score and the suite's, from what the runner printed.
fn scores(engine: &str, printed: &str) -> f64 {
    let mut lines = printed.lines();
    let programs = lines.next().unwrap_or_default();
    let total = lines.next().and_then(|line| line.strip_prefix("Score "));
    println!("{engine}: {programs}; score {}", total.unwrap_or("none"));
    assert!(!programs.contains("failed"), "{engine}: {programs}");
    total
        .and_then(|score| score.parse().ok())
        .unwrap_or_else(|| panic!("{engine}: {printed}"))
}

/// The score of each program and of the suite on both engines is printed. Measured on an Intel
/// Core i5-14490F: `luna-js` 439 against official QuickJS's 2,119 in the same run.
#[test]
#[ignore = "timing gate: release build, pinned"]
fn luna_js_scores_at_least_official_quickjs_on_v8_v7() {
    let text = suite();
    let official = luna_js_oracle::run_unstopped(&text).unwrap();
    let official = scores("official QuickJS", &official.printed);
    let mut host = Host::new();
    host.rt.set_host(Box::new(Clock));
    host.run("v8-v7.js", &text).unwrap();
    let luna = scores("luna-js", &host.take_output());
    // Intel Core i5-14490F.
    assert!(
        luna >= official,
        "luna-js {luna}, official QuickJS {official}"
    );
}
