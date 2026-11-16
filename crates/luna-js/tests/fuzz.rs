//! Generated programs, compared with official QuickJS.

mod quickjs;

use std::collections::BTreeSet;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use luna_js::fuzz::{EDGES, OPERATORS, check, generate, operands, reduce};
use luna_js::testing::oracle::{Ended, MODULE_MARK, Outcome, program, run};
use quickjs::quickjs;

/// The seeds of the bounded run.
const BOUNDED: u64 = 2000;

#[test]
fn a_bounded_run_of_generated_programs_matches_the_oracle() {
    for seed in 0..BOUNDED {
        if let Some(found) = check(seed, &mut quickjs) {
            panic!("{found}");
        }
    }
}

/// Runs seeds from `LUNA_JS_FUZZ_START` (0 when unset) for `LUNA_JS_FUZZ_SECONDS` (an hour
/// when unset) on `LUNA_JS_FUZZ_THREADS` threads (half of the machine's when unset), and
/// prints the seeds it ran.
#[test]
#[ignore = "runs for an hour"]
fn a_long_run_matches_the_oracle() {
    let setting = |name: &str, unset: u64| match std::env::var(name) {
        Ok(set) => set.parse().unwrap_or_else(|_| panic!("{name} is a number")),
        Err(_) => unset,
    };
    let cores = std::thread::available_parallelism().map_or(2, usize::from) as u64;
    let start = setting("LUNA_JS_FUZZ_START", 0);
    let seconds = setting("LUNA_JS_FUZZ_SECONDS", 3600);
    let threads = setting("LUNA_JS_FUZZ_THREADS", (cores / 2).max(1));
    let (next, started) = (AtomicU64::new(start), Instant::now());
    let found = std::thread::scope(|scope| {
        let runs: Vec<_> = (0..threads)
            .map(|_| {
                scope.spawn(|| {
                    while started.elapsed() < Duration::from_secs(seconds) {
                        let seed = next.fetch_add(1, Ordering::Relaxed);
                        if let Some(found) = check(seed, &mut quickjs) {
                            return Some(found.to_string());
                        }
                    }
                    None
                })
            })
            .collect();
        let found = runs
            .into_iter()
            .filter_map(|run| run.join().expect("a run ends"));
        found.collect::<Vec<_>>()
    });
    let end = next.load(Ordering::Relaxed);
    println!(
        "seeds {start} to {} ({} programs) in {:?} on {threads} threads: {} differ",
        end - 1,
        end - start,
        started.elapsed(),
        found.len()
    );
    assert!(found.is_empty(), "{}", found.join("\n\n"));
}

#[test]
fn a_difference_is_reported_with_its_seed_and_a_reduced_program() {
    // An oracle that is luna-js itself, but prints `not a number` for NaN.
    let mut oracle = |program: &str| {
        let mut ran = run(program)?;
        ran.printed = ran.printed.replace("NaN", "not a number");
        Ok(ran)
    };
    let seed = 9;
    let found = check(seed, &mut oracle).expect("the program of the seed prints a NaN");
    let whole = generate(seed).statements;
    assert_eq!(found.seed, seed);
    assert_eq!(found.statements, whole.len());
    assert!(found.reduced.len() < whole.len() / 4, "{found}");
    assert!(found.reduced.iter().all(|kept| whole.contains(kept)));

    // The reduced program differs, and no statement of it can go.
    let differs = |source: &str| {
        let ran = run(&program(source)).expect("the program ends");
        ran.printed.contains("NaN")
    };
    assert!(differs(&found.reduced.join("\n")));
    for without in 0..found.reduced.len() {
        let mut rest = found.reduced.clone();
        rest.remove(without);
        assert!(
            !differs(&rest.join("\n")),
            "statement {without} can go:\n{found}"
        );
    }

    let report = found.to_string();
    let mut lines = report.lines();
    let first = lines.next().unwrap_or_default();
    assert!(
        first.starts_with("seed 9: printed line ") && first.ends_with(" differs"),
        "{report}"
    );
    let kept = found.reduced.len();
    let reduced = format!("seed 9, reduced to {kept} of {} statements:", whole.len());
    assert!(report.contains(&reduced), "{report}");
    assert!(report.ends_with(&found.reduced.join("\n")), "{report}");

    // Reducing keeps what the difference needs, whatever else there is.
    let statements = ["a", "b", "c", "d", "e", "f", "g"]
        .map(String::from)
        .to_vec();
    let mut needed = |source: &str| source.contains('b') && source.contains('f');
    assert_eq!(reduce(statements, &mut needed), ["b", "f"]);
}

#[test]
fn generated_programs_reach_every_operator_with_every_edge_value() {
    let mut reached = BTreeSet::new();
    for seed in 0..BOUNDED {
        let generated = generate(seed);
        // What a program reaches is in its text: the operator between the two values.
        assert!(
            generated
                .reached
                .iter()
                .all(|(_, edge, _)| { generated.source().contains(EDGES[*edge]) })
        );
        reached.extend(generated.reached);
    }
    let mut missing = Vec::new();
    for (operator, name) in OPERATORS.iter().enumerate() {
        for (edge, value) in EDGES.iter().enumerate() {
            for operand in 0..operands(operator) {
                if !reached.contains(&(operator, edge, operand)) {
                    missing.push(format!("{name} {value} {operand}"));
                }
            }
        }
    }
    assert!(missing.is_empty(), "never reached: {}", missing.join(", "));
    // The values the comparison is made over are all there.
    for edge in [
        "NaN",
        "0",
        "-0",
        "Infinity",
        "-Infinity",
        "2147483647",
        "2147483649",
        "4294967296",
        "9007199254740991",
        "9007199254740993",
        "-9007199254740992",
        "\"\"",
        "\"\\uD800\"",
        "null",
        "undefined",
    ] {
        assert!(EDGES.contains(&edge), "{edge}");
    }
    let hooks = |name: &str| EDGES.iter().any(|edge| edge.contains(name));
    assert!(hooks("valueOf: function") && hooks("toString: function"));
}

#[test]
fn generated_programs_call_no_math_function_whose_result_is_the_math_library_s() {
    // `Math.pow` is one: official QuickJS's math library and the correctly rounded square
    // of a large base can differ in the last bit.
    for seed in 0..BOUNDED * 10 {
        let source = generate(seed).source();
        assert!(!source.contains("Math.pow("), "seed {seed} calls Math.pow");
    }
}

#[test]
fn generated_programs_compile() {
    // A regular expression literal whose pattern is wrong, or a prefix operator before a
    // power, would make the whole program an early error.
    let mut host = luna_js::testing::Host::new();
    for seed in 0..BOUNDED * 5 {
        let source = program(&generate(seed).source());
        // The script before the modules, which are compiled when they are run.
        let source = source.split(MODULE_MARK).next().unwrap_or_default();
        let compiled = host
            .rt
            .compile("program.js", &source, luna_js::front::Goal::Script);
        if let Err(thrown) = &compiled {
            panic!("seed {seed} does not compile: {}", host.describe(thrown));
        }
    }
}

#[test]
fn a_copy_of_an_array_pushed_into_it_again_and_again_ends_on_both_engines() {
    // This seed's program pushes into an array, call after call, an object that JSON's
    // round trip made with a copy of the array: the array doubled each time.
    let source = program(&generate(4_116_952).source());
    assert!(run(&source).is_ok(), "luna-js");
    assert!(quickjs(&source).is_ok(), "official QuickJS");
}

#[test]
fn a_loop_over_an_array_its_body_pushes_to_ends() {
    // This seed's program iterates an array that a function its loop calls pushes to.
    assert!(run(&program(&generate(3_123_592).source())).is_ok());
}

/// An oracle that prints what `luna-js` does, but for its lines `edit` changes, and says
/// it met a limit after the line `limit` returns; a program that prints nothing, as a
/// reduced one may, it leaves as it is.
fn edited(
    edit: fn(&mut Vec<String>),
    limit: fn(&[String]) -> Option<usize>,
) -> impl FnMut(&str) -> Result<Outcome, String> {
    move |program: &str| {
        let ran = run(program)?;
        let mut lines: Vec<String> = ran.printed.lines().map(String::from).collect();
        if lines.is_empty() {
            return Ok(ran);
        }
        let limit = limit(&lines);
        edit(&mut lines);
        let printed = lines.iter().map(|line| format!("{line}\n")).collect();
        Ok(Outcome {
            printed,
            limit,
            ..ran
        })
    }
}

/// The lines but the last: a limit met before it.
fn before_the_last(lines: &[String]) -> Option<usize> {
    Some(lines.len() - 1)
}

#[test]
fn the_lines_before_the_oracle_meets_a_limit_are_compared_and_none_after() {
    // What comes after the limit is not compared.
    let after = |lines: &mut Vec<String>| {
        *lines.last_mut().unwrap() = "not compared".to_string();
        lines.push("nor this".to_string());
    };
    assert!(check(7, &mut edited(after, before_the_last)).is_none());

    // A line before the limit differs.
    let earlier = |lines: &mut Vec<String>| lines[0].push_str(" differs");
    let found = check(7, &mut edited(earlier, before_the_last)).expect("the first line differs");
    assert!(found.difference.contains("differs"), "{found}");

    // Without a limit, every line is compared.
    let last = |lines: &mut Vec<String>| lines.last_mut().unwrap().push_str(" differs");
    assert!(check(7, &mut edited(last, |_| None)).is_some());
}

#[test]
fn a_program_a_limit_ended_is_compared_up_to_the_limit() {
    let threw = |program: &str| {
        let ran = run(program)?;
        let constructor = "InternalError".to_string();
        let limit = Some(ran.printed.lines().count());
        Ok(Outcome {
            ended: Ended::Threw { constructor },
            limit,
            ..ran
        })
    };
    assert!(check(7, &mut { threw }).is_none());

    // A difference before the limit ended it is one.
    let differs = |program: &str| {
        let ran = run(program)?;
        let lines = ran.printed.lines().count();
        let constructor = "InternalError".to_string();
        let printed = ran.printed.replacen('\n', " differs\n", 1);
        Ok(Outcome {
            printed,
            ended: Ended::Threw { constructor },
            limit: Some(lines),
            job_errors: 0,
        })
    };
    assert!(check(7, &mut { differs }).is_some());
}

#[test]
fn a_logging_proxy_over_an_object_of_a_long_length_is_not_walked() {
    // The program of this seed sets an object's `length` to an edge value and joins it
    // through a proxy that logs each trap: QuickJS met its memory limit after 8 s, and
    // luna-js its fuel after a minute.
    assert!(check(7_439_001, &mut quickjs).is_none());
    let source = generate(7_439_001).source();
    assert!(source.contains(".length > 64 ? [] : p"), "{source}");
}
