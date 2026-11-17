//! How fast the parser reads: parse and analysis, in MB of text a second over a corpus of
//! test262's harness and its `language` files in scope that parse, the oracle's corpus and
//! the example modules, beside oxc's parse and semantic on the same corpus; how long
//! `luna-js`'s compile of the corpus takes beside official QuickJS's; and how much of
//! `luna-js`'s native library the parser is. Measurements and gates, run on their own in
//! release: `cargo test --release -p luna-js --test syntax_speed -- --ignored
//! --nocapture`. Needs the cache `tools/fetch-js-sources.sh` fills.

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

/// Compiles each file of `corpus` without running it in one runtime: how many compiled.
fn compile_all(corpus: &[(String, bool)]) -> usize {
    use luna_js::front::Goal;
    let mut host = luna_js::testing::Host::new();
    let mut compiled = 0;
    for (index, (text, module)) in corpus.iter().enumerate() {
        let goal = if *module { Goal::Module } else { Goal::Script };
        compiled += usize::from(host.rt.compile("corpus.js", text, goal).is_ok());
        // What the compiles made is garbage, which the runtime's cap would collect.
        if index % 1000 == 999 {
            host.rt.collect();
        }
    }
    compiled
}

#[test]
#[ignore = "a gate: run on its own, in release"]
fn compiling_the_corpus_takes_at_most_1_5_times_official_quickjs_s_compile() {
    let corpus = corpus();
    let ended: Vec<Vec<u8>> = corpus
        .iter()
        .map(|(text, _)| [text.as_bytes(), &[0]].concat())
        .collect();
    let theirs: Vec<(&[u8], bool)> = ended
        .iter()
        .zip(&corpus)
        .map(|(text, (_, module))| (&text[..], *module))
        .collect();
    let quickjs = || luna_js_oracle::compile_all(&theirs).expect("official QuickJS");
    let luna = || compile_all(&corpus);
    // Warm both, then alternate so the machine's state weighs on each alike.
    let (ours_compiled, theirs_compiled) = (luna(), quickjs());
    let (mut ours, mut theirs) = (Vec::new(), Vec::new());
    for _ in 0..5 {
        ours.extend(seconds(1, luna));
        theirs.extend(seconds(1, quickjs));
    }
    let (ours, theirs) = (median(ours), median(theirs));
    println!(
        "{} files: luna-js compiled {ours_compiled} in {ours:.3} s, official QuickJS \
         {theirs_compiled} in {theirs:.3} s: {:.2} times as long",
        corpus.len(),
        ours / theirs
    );
    assert!(ours <= 1.5 * theirs, "{ours:.3} s against {theirs:.3} s");
}

#[test]
#[ignore = "a gate: builds the native library in release"]
fn luna_js_syntax_s_share_of_the_stripped_library_is_at_most_0_5_mb() {
    use std::process::Command;
    let target_dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("syntax-size");
    let built = Command::new(env!("CARGO"))
        .args([
            "build",
            "--release",
            "-p",
            "luna-js",
            "--example",
            "limits_probe",
        ])
        .arg("--target-dir")
        .arg(&target_dir)
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .status()
        .expect("cargo runs");
    assert!(built.success());
    let library = target_dir.join("release/examples/liblimits_probe.so");
    // The bytes of each symbol, code and data: what stripping keeps of them.
    let listed = Command::new("nm")
        .args(["--print-size", "--size-sort", "--demangle"])
        .arg(&library)
        .output()
        .expect("nm runs");
    let listed = String::from_utf8(listed.stdout).unwrap();
    let (mut syntax, mut all) = (0u64, 0u64);
    for line in listed.lines() {
        let mut fields = line.splitn(4, ' ');
        let (Some(_), Some(size), Some(_), Some(name)) =
            (fields.next(), fields.next(), fields.next(), fields.next())
        else {
            continue;
        };
        let size = u64::from_str_radix(size, 16).unwrap();
        all += size;
        if name.contains("luna_js::syntax::") {
            syntax += size;
        }
    }
    let stripped = {
        let copy = target_dir.join("stripped.so");
        let status = Command::new("strip")
            .arg("-o")
            .arg(&copy)
            .arg(&library)
            .status()
            .expect("strip runs");
        assert!(status.success());
        fs::metadata(copy).unwrap().len()
    };
    println!(
        "luna_js::syntax: {syntax} bytes of the symbols' {all}; the stripped library {stripped} bytes"
    );
    assert!(syntax <= 500_000, "{syntax} bytes");
}

#[test]
#[ignore = "a measurement: run on its own"]
fn the_room_a_compile_holds_a_byte_of_the_corpus() {
    use luna_js::syntax::{Budget, Exhausted};
    /// A budget that counts the room taken.
    struct Counted(u64);
    impl Budget for Counted {
        fn take(&mut self, bytes: usize) -> Result<(), Exhausted> {
            self.0 += bytes as u64;
            Ok(())
        }
        fn charge(&mut self, _: u64) -> Result<(), Exhausted> {
            Ok(())
        }
    }
    let mut each = Vec::new();
    let (mut room, mut bytes) = (0u64, 0u64);
    for (text, module) in corpus() {
        let source = Source::new(&text).unwrap();
        let arena = Arena::new();
        let goal = if module { Goal::Module } else { Goal::Script };
        let mut counted = Counted(0);
        if parse(&arena, &source, goal, &Context::default(), &mut counted).is_ok() {
            // Files of a few hundred bytes hold mostly the arena's first step.
            if text.len() >= 4096 {
                each.push(counted.0 as f64 / text.len() as f64);
            }
            (room, bytes) = (room + counted.0, bytes + text.len() as u64);
        }
    }
    each.sort_by(f64::total_cmp);
    println!(
        "{} files of 4 KiB or more: a median of {:.0} bytes of room a byte, at most {:.0}; \
         over the whole corpus {:.0}",
        each.len(),
        each[each.len() / 2],
        each[each.len() - 1],
        room as f64 / bytes as f64
    );
}
