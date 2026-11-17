//! test262's parse phase on the parser alone: every file of the ES2025 scope (`language`,
//! `built-ins`, `annexB`) meant to parse parses in every mode it runs in, and every file
//! meant to fail to parse is refused. Needs the cache `tools/fetch-js-sources.sh` fills.

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use luna_js::regexp::{Budget as RegExpBudget, Flags, Program};
use luna_js::syntax::ast::RegExpLiteral;
use luna_js::syntax::visit::Visit;
use luna_js::syntax::{Arena, Context, Error, Goal, Source, Unbounded, parse};
use luna_js::testing::test262::{Run, metadata};

/// The tests in scope, with their texts.
fn in_scope() -> Vec<(String, String)> {
    let run = Run::at_the_pin().unwrap_or_else(|missing| panic!("{missing}"));
    let scope = run.scope().unwrap();
    scope
        .into_iter()
        .filter(|path| !path.starts_with("test/intl402/"))
        .map(|path| {
            let text = fs::read_to_string(run.test262.join(&path)).unwrap();
            (path, text)
        })
        .collect()
}

/// The first regular expression literal whose pattern the engine's compiler refuses: their
/// bodies are the engine's to check, as `luna-js` does when it compiles the code around.
struct Patterns(Option<String>);

impl<'a> Visit<'a> for Patterns {
    fn visit_regexp_literal(&mut self, it: &RegExpLiteral<'a>) {
        if self.0.is_some() {
            return;
        }
        let pattern: Vec<u16> = Source::from_wtf8(it.pattern)
            .unwrap()
            .to_utf16(0, it.pattern.len() as u32);
        let flags: Vec<u16> = it.flags.encode_utf16().collect();
        let flags = match Flags::parse(&flags) {
            Ok(flags) => flags,
            Err(error) => {
                self.0 = Some(error.message.to_string());
                return;
            }
        };
        let mut budget = RegExpBudget {
            fuel: u64::MAX,
            memory: u64::MAX,
        };
        if let Ok(Err(error)) = Program::compile(&pattern, flags, &mut budget) {
            self.0 = Some(format!("invalid regular expression: {}", error.message));
        }
    }
}

/// Whether `text` parses as `goal`, and the error's message when it does not.
fn parses(text: &str, goal: Goal) -> Result<(), String> {
    let source = Source::new(text).map_err(|error| format!("{error:?}"))?;
    let arena = Arena::new();
    let context = Context::default();
    match parse(&arena, &source, goal, &context, &mut Unbounded) {
        Ok(parsed) => {
            let mut patterns = Patterns(None);
            patterns.visit_program(&parsed.program);
            patterns.0.map_or(Ok(()), Err)
        }
        Err(Error::Syntax(error)) => Err(format!("{} at {}", error.message, error.span.start)),
        Err(Error::Exhausted(why)) => Err(format!("{why:?}")),
    }
}

/// How a test ran: `Ok` when the parser did what the test expects, else why not.
fn check(path: &str, text: &str) -> (bool, Result<(), String>) {
    let metadata = metadata(text);
    let flag = |name: &str| metadata.flags.iter().any(|flag| flag == name);
    let goal = if flag("module") {
        Goal::Module
    } else {
        Goal::Script
    };
    let modes: &[bool] = match () {
        () if flag("raw") || flag("module") || flag("noStrict") => &[false],
        () if flag("onlyStrict") => &[true],
        () => &[false, true],
    };
    let negative = matches!(&metadata.negative, Some((phase, _)) if phase == "parse");
    for strict in modes {
        let text = match strict {
            true => format!("\"use strict\";\n{text}"),
            false => text.to_string(),
        };
        // A test may run long or deep: give it room.
        let parsed = std::thread::scope(|scope| {
            std::thread::Builder::new()
                .stack_size(64 << 20)
                .spawn_scoped(scope, || parses(&text, goal))
                .unwrap()
                .join()
                .unwrap_or_else(|_| Err(format!("the parser panicked on {path}")))
        });
        let mode = if *strict { "strict" } else { "sloppy" };
        match (negative, parsed) {
            (true, Ok(())) => return (true, Err(format!("{mode}: parsed"))),
            (false, Err(why)) => return (false, Err(format!("{mode}: {why}"))),
            _ => {}
        }
    }
    (negative, Ok(()))
}

/// Runs every test in scope; the failures of the tests meant to parse and of those meant
/// not to, by path.
fn run_all() -> (Vec<(String, String)>, Vec<(String, String)>, usize) {
    let tests = in_scope();
    let next = AtomicUsize::new(0);
    let failures = Mutex::new((Vec::new(), Vec::new()));
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| {
                loop {
                    let index = next.fetch_add(1, Ordering::Relaxed);
                    let Some((path, text)) = tests.get(index) else {
                        break;
                    };
                    let (negative, result) = check(path, text);
                    if let Err(why) = result {
                        let mut failures = failures.lock().unwrap();
                        let list = if negative {
                            &mut failures.1
                        } else {
                            &mut failures.0
                        };
                        list.push((path.clone(), why));
                    }
                }
            });
        }
    });
    let (mut positive, mut negative) = failures.into_inner().unwrap();
    positive.sort();
    negative.sort();
    (positive, negative, tests.len())
}

fn listed(name: &str) -> BTreeSet<String> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/syntax")
        .join(name);
    let text = fs::read_to_string(&path).unwrap_or_default();
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(str::to_string)
        .collect()
}

fn report(failures: &[(String, String)]) -> String {
    if let Some(path) = std::env::var_os("SYNTAX_TEST262_FAILURES") {
        let all: String = failures
            .iter()
            .map(|(path, why)| format!("{path}\t{why}\n"))
            .collect();
        let _ = fs::write(path, all);
    }
    let mut text = String::new();
    for (path, why) in failures.iter().take(60) {
        text.push_str(&format!("{path}: {why}\n"));
    }
    text
}

/// The run, once for the tests of this file.
fn results() -> &'static (Vec<(String, String)>, Vec<(String, String)>, usize) {
    static RESULTS: std::sync::OnceLock<(Vec<(String, String)>, Vec<(String, String)>, usize)> =
        std::sync::OnceLock::new();
    RESULTS.get_or_init(run_all)
}

#[test]
fn every_file_in_scope_meant_to_parse_parses() {
    let (positive, _, count) = results();
    assert!(*count > 40_000, "{count} tests in scope");
    assert!(
        positive.is_empty(),
        "{} tests meant to parse do not:\n{}",
        positive.len(),
        report(positive)
    );
}

#[test]
fn every_negative_parse_test_whose_error_is_grammatical_is_refused() {
    let (_, negative, _) = results();
    // The negative tests whose errors the analysis finds, listed by name; the list may only
    // shrink.
    let later = listed("negative_for_analysis.txt");
    let failing: BTreeSet<String> = negative.iter().map(|(path, _)| path.clone()).collect();
    let unlisted: Vec<(String, String)> = negative
        .iter()
        .filter(|(path, _)| !later.contains(path))
        .cloned()
        .collect();
    assert!(
        unlisted.is_empty(),
        "{} tests meant to fail to parse parse:\n{}",
        unlisted.len(),
        report(&unlisted)
    );
    let fixed: Vec<&String> = later.difference(&failing).collect();
    assert!(
        fixed.is_empty(),
        "listed but refused now, so no longer listed: {fixed:?}"
    );
}
