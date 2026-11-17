//! How fast the parser reads: parse and analysis, in MB of text a second over a corpus of
//! test262's harness and its `language` files in scope that parse, the oracle's corpus and
//! the example modules, beside oxc's parse and semantic on the same corpus. A measurement,
//! run on its own in release: `cargo test --release -p luna-js --test syntax_speed --
//! --ignored --nocapture`. Needs the cache `tools/fetch-js-sources.sh` fills.

use std::fs;
use std::path::Path;
use std::time::Instant;

use luna_js::syntax::{Arena, Context, Goal, Source, Unbounded, parse};
use luna_js::testing::test262::{Run, metadata};

/// The corpus: each file's text and whether it is a module.
fn corpus() -> Vec<(String, bool)> {
    let run = Run::at_the_pin().unwrap_or_else(|missing| panic!("{missing}"));
    let mut files = Vec::new();
    for entry in fs::read_dir(run.test262.join("harness")).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_some_and(|extension| extension == "js") {
            files.push((fs::read_to_string(path).unwrap(), false));
        }
    }
    for path in run.scope().unwrap() {
        if !path.starts_with("test/language/") {
            continue;
        }
        let text = fs::read_to_string(run.test262.join(&path)).unwrap();
        let metadata = metadata(&text);
        if metadata.negative.is_some() || metadata.flags.iter().any(|flag| flag == "raw") {
            continue;
        }
        let module = metadata.flags.iter().any(|flag| flag == "module");
        files.push((text, module));
    }
    let crate_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut more = vec![crate_dir.join("tests/oracle")];
    more.push(crate_dir.join("../../examples/demo/src"));
    while let Some(dir) = more.pop() {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                more.push(path);
            } else if path.extension().is_some_and(|extension| extension == "js") {
                files.push((fs::read_to_string(path).unwrap(), true));
            }
        }
    }
    files
}

/// Parses and analyzes each file of `corpus`; the statements of those that parse.
fn parse_all(corpus: &[(String, bool)]) -> usize {
    let mut nodes = 0;
    for (text, module) in corpus {
        let source = Source::new(text).unwrap();
        let arena = Arena::new();
        let goal = if *module { Goal::Module } else { Goal::Script };
        let parsed = parse(&arena, &source, goal, &Context::default(), &mut Unbounded);
        nodes += parsed.map(|parsed| parsed.program.body.len()).unwrap_or(0);
    }
    nodes
}

/// The seconds each of `runs` runs of `parse_all` takes.
fn seconds(runs: usize, mut parse_all: impl FnMut() -> usize) -> Vec<f64> {
    (0..runs)
        .map(|_| {
            let start = Instant::now();
            std::hint::black_box(parse_all());
            start.elapsed().as_secs_f64()
        })
        .collect()
}

/// The median of `rates`.
fn median(mut rates: Vec<f64>) -> f64 {
    rates.sort_by(f64::total_cmp);
    rates[rates.len() / 2]
}

/// The median and the range of `rates`.
fn summary(mut rates: Vec<f64>) -> String {
    rates.sort_by(f64::total_cmp);
    format!(
        "{:.1} MB/s (from {:.1} to {:.1})",
        rates[rates.len() / 2],
        rates[0],
        rates[rates.len() - 1]
    )
}

#[test]
#[ignore = "a measurement: run on its own, in release"]
fn the_parser_s_throughput_beside_oxc_s() {
    let corpus = corpus();
    let bytes: usize = corpus.iter().map(|(text, _)| text.len()).sum();
    let luna = || parse_all(&corpus);
    let oxc = || {
        let mut nodes = 0;
        for (text, module) in &corpus {
            let allocator = oxc_allocator::Allocator::default();
            let source_type = match module {
                true => oxc_span::SourceType::mjs(),
                false => oxc_span::SourceType::script(),
            };
            let options = oxc_parser::ParseOptions {
                parse_regular_expression: false,
                preserve_parens: true,
                ..oxc_parser::ParseOptions::default()
            };
            let parsed = oxc_parser::Parser::new(&allocator, text, source_type)
                .with_options(options)
                .parse();
            let built = oxc_semantic::SemanticBuilder::new()
                .with_check_syntax_error(true)
                .build(&parsed.program);
            nodes += parsed.program.body.len() + built.semantic.scoping().scopes_len();
        }
        nodes
    };
    let rate = |times: Vec<f64>| times.iter().map(|t| bytes as f64 / t / 1e6).collect();
    // Warm both, then alternate so the machine's state weighs on each alike.
    luna();
    oxc();
    let (mut ours, mut theirs) = (Vec::new(), Vec::new());
    for _ in 0..7 {
        ours.extend(seconds(1, luna));
        theirs.extend(seconds(1, oxc));
    }
    println!(
        "{} files, {:.1} MB: luna_js::syntax {}; oxc 0.158 parse and semantic {}",
        corpus.len(),
        bytes as f64 / 1e6,
        summary(rate(ours)),
        summary(rate(theirs)),
    );
}

/// Half the median throughput measured beside oxc on an Intel Core i5-14490F, in MB/s.
const LEAST_MB_A_SECOND: f64 = 74.9;

#[test]
#[ignore = "a gate: run on its own, in release, on an Intel Core i5-14490F"]
fn the_parser_reads_at_least_half_its_measured_throughput() {
    let corpus = corpus();
    let bytes: usize = corpus.iter().map(|(text, _)| text.len()).sum();
    parse_all(&corpus);
    let times = seconds(7, || parse_all(&corpus));
    let rate = median(times.iter().map(|t| bytes as f64 / t / 1e6).collect());
    assert!(
        rate >= LEAST_MB_A_SECOND,
        "{rate:.1} MB/s, below {LEAST_MB_A_SECOND} MB/s"
    );
}
