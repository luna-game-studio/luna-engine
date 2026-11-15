//! The differential fuzzer: functions generated inside the compiled subset run interpreted
//! (QuickJS-NG with `luna.math`) and compiled, and give the same columns, events, results and
//! faults, bit for bit; no compiled run panics.

mod common;

use std::collections::BTreeSet;
use std::path::Path;
use std::time::{Duration, Instant};

use common::*;
use luna_app::ModuleState;
use luna_tsc::Form;
use luna_tsc::fuzz::{self, Batch, EDGES, OPERATORS};
use luna_tsc::testing::Built;

/// What one run of a batch leaves.
#[derive(Debug, PartialEq)]
struct Run {
    /// Each spawned entity's components, by name.
    rows: Vec<(String, Option<Vec<u8>>)>,
    snapshot: Vec<u8>,
    state: Option<ModuleState>,
    error: String,
    results: Vec<String>,
}

/// Runs `batch` with the rows and calls of the functions `only` admits: interpreted, or with
/// `library` linked.
fn run(batch: &Batch, library: Option<&Path>, only: &dyn Fn(usize) -> bool) -> Run {
    let name = &batch.module;
    let mut app = app(name, &batch.source, library);
    // A function left out has entities without components in its rows' place, so every
    // entity is the same number in every run.
    let mut entities = Vec::new();
    for (k, f) in batch.functions.iter().enumerate() {
        let rows = f
            .rows
            .iter()
            .map(|r| if only(k) { r.as_slice() } else { &[] });
        entities.push(rows.map(|r| spawn(&mut app, r)).collect::<Vec<_>>());
    }
    app.run_fixed(2);
    let mut results = Vec::new();
    for (k, f) in batch.functions.iter().enumerate() {
        let Some(id) = f.key.strip_prefix("main.ts#load/capability[") else {
            continue;
        };
        let id = id.trim_end_matches(']');
        for (args, row) in f.calls.iter().filter(|_| only(k)) {
            if app.module_state(name) != Some(ModuleState::Enabled) {
                break;
            }
            let mut args = args.clone();
            if let Some(r) = row {
                args["e"] = entities[k][*r].to_bits().into();
            }
            results.push(format!("{k}: {}", result(app.invoke(id, args))));
        }
    }
    app.run_fixed(1);
    let (state, error) = fault(&mut app, name);
    let mut rows = Vec::new();
    for (k, (f, es)) in batch.functions.iter().zip(&entities).enumerate() {
        for e in es.iter().filter(|_| only(k)) {
            rows.extend(f.components.iter().map(|c| (c.clone(), read(&app, *e, c))));
        }
    }
    Run {
        rows,
        snapshot: snapshot(&mut app),
        state,
        error,
        results,
    }
}

/// The function a fault names by its line in `main.ts`.
fn faulted(batch: &Batch, error: &str) -> Option<usize> {
    let at = error.find("main.ts:")? + "main.ts:".len();
    let line: usize = error[at..].split(':').next()?.parse().ok()?;
    batch.at_line(line)
}

/// Whether function `k` runs on rows or is invoked: a system or a capability.
fn runs(batch: &Batch, k: usize) -> bool {
    let f = &batch.functions[k];
    !f.rows.is_empty() || !f.calls.is_empty()
}

/// A system or capability whose rows or calls make the compiled run fault: the one the fault
/// names, or, for a fault with no position or one in a function others call, one found by
/// halving the functions left (that call it) until one alone faults.
fn blame(batch: &Batch, lib: &Path, out: &BTreeSet<usize>, error: &str) -> Option<usize> {
    let at = faulted(batch, error);
    if let Some(k) = at.filter(|&k| runs(batch, k)) {
        return Some(k);
    }
    let lines: Vec<&str> = batch.source.lines().collect();
    let text = |k: usize| {
        let (a, b) = batch.functions[k].lines;
        lines[a - 1..b].join("\n")
    };
    // The functions that call the faulting one, directly or through others: their text has
    // its name and `(`.
    let call = |k: usize| {
        let key = &batch.functions[k].key;
        format!("{}(", key.rsplit('#').next().unwrap_or(key))
    };
    let mut calling: BTreeSet<usize> = at.into_iter().collect();
    loop {
        let calls: Vec<String> = calling.iter().map(|&k| call(k)).collect();
        let more: Vec<usize> = (0..batch.functions.len())
            .filter(|&k| !calling.contains(&k) && calls.iter().any(|c| text(k).contains(c)))
            .collect();
        if more.is_empty() {
            break;
        }
        calling.extend(more);
    }
    let left: Vec<usize> = (0..batch.functions.len())
        .filter(|&k| !out.contains(&k) && runs(batch, k))
        .filter(|&k| at.is_none() || calling.contains(&k))
        .collect();
    // The function that faults with this error, else any that faults (every entity is the
    // same number in every run, so the message is the same unless the order of runs changes
    // it).
    let error = first_lines(error);
    let same = |r: &Run| r.state != Some(ModuleState::Enabled) && r.error == error;
    let any = |r: &Run| r.state != Some(ModuleState::Enabled);
    halve(batch, lib, left.clone(), &same).or_else(|| halve(batch, lib, left, &any))
}

/// The one function of `left` whose rows and calls alone make a compiled run `fault`, found by
/// halving.
fn halve(
    batch: &Batch,
    lib: &Path,
    mut left: Vec<usize>,
    fault: &dyn Fn(&Run) -> bool,
) -> Option<usize> {
    let faults = |set: &[usize]| fault(&run(batch, Some(lib), &|k| set.contains(&k)));
    while left.len() > 1 {
        let half = left.split_off(left.len() / 2);
        if faults(&half) {
            left = half;
        } else if !faults(&left) {
            return None;
        }
    }
    left.first().copied().filter(|&k| faults(&[k]))
}

/// What batches did: modules built, functions run, faults.
#[derive(Default)]
struct Tally {
    modules: usize,
    functions: usize,
    faults: usize,
}

/// Checks that every function of `batch` that must compile compiled, and runs it in both forms
/// (only compiled, when not `both`) until no function faults: a faulting function's rows and
/// calls are left out of the next run. A difference names the function and its seed, found by
/// running each function alone. Returns the faults.
fn check(batch: &Batch, built: &Built, both: bool) -> Result<usize, String> {
    for (k, f) in batch.functions.iter().enumerate() {
        let e = built.output.entry(&f.key);
        let form = e.map(|e| (e.form, e.detail.clone()));
        if f.compiles && form.as_ref().map(|f| f.0) != Some(Form::Compiled) {
            return Err(format!("{form:?}: {}", batch.describe(k)));
        }
    }
    let lib = built.library.as_path();
    let mut out: BTreeSet<usize> = BTreeSet::new();
    loop {
        let only = |k: usize| !out.contains(&k);
        let compiled = run(batch, Some(lib), &only);
        // A thrown error faults with `PANIC: <error>`; a Rust panic names the library.
        if compiled.error.contains("panicked in") {
            let k = faulted(batch, &compiled.error);
            let at = k.map_or_else(|| batch.source.clone(), |k| batch.describe(k));
            return Err(format!("a compiled run panicked: {}\n{at}", compiled.error));
        }
        if both {
            let interpreted = run(batch, None, &only);
            if interpreted != compiled {
                return Err(difference(batch, lib, &out, &interpreted, &compiled));
            }
        }
        if compiled.state == Some(ModuleState::Enabled) {
            return Ok(out.len());
        }
        match blame(batch, lib, &out, &compiled.error) {
            Some(k) if out.insert(k) => {}
            _ => {
                return Err(format!(
                    "seed {}: a fault names no function left: {}\n{}",
                    batch.seed, compiled.error, batch.source
                ));
            }
        }
    }
}

/// Generates and builds the modules of `seeds` on another thread while this one checks the
/// last built (two module names taken in turn, so a build never replaces the library being
/// run), until the seeds end or `until` passes.
fn checks(
    name: &str,
    seeds: impl Iterator<Item = u64> + Send,
    both: bool,
    until: Option<Instant>,
) -> Tally {
    let (send, built) = std::sync::mpsc::sync_channel(0);
    std::thread::scope(|s| {
        s.spawn(move || {
            for seed in seeds {
                let module = format!("{name}.{}", ["a", "b"][(seed % 2) as usize]);
                let batch = fuzz::batch(&module, seed, PER_BATCH);
                let library = build(&batch.module, &batch.source);
                if send.send((batch, library)).is_err() {
                    break;
                }
            }
        });
        let mut tally = Tally::default();
        for (batch, library) in built {
            let library =
                library.unwrap_or_else(|e| panic!("seed {}: {e}\n{}", batch.seed, batch.source));
            tally.faults += check(&batch, &library, both).unwrap_or_else(|e| panic!("{e}"));
            tally.modules += 1;
            tally.functions += batch.functions.len();
            if until.is_some_and(|u| Instant::now() >= u) {
                break;
            }
        }
        tally
    })
}

/// The function whose run alone differs between the forms, its source and both runs.
fn difference(
    batch: &Batch,
    lib: &Path,
    out: &BTreeSet<usize>,
    interpreted: &Run,
    compiled: &Run,
) -> String {
    for k in (0..batch.functions.len()).filter(|k| !out.contains(k)) {
        let alone = |j: usize| j == k;
        let (a, b) = (run(batch, None, &alone), run(batch, Some(lib), &alone));
        if a != b {
            return format!(
                "the forms differ: {}\ninterpreted: {:?} {:?} {:?}\n  {:?}\ncompiled:    {:?} {:?} {:?}\n  {:?}",
                batch.describe(k),
                a.state,
                a.error,
                a.results,
                a.rows,
                b.state,
                b.error,
                b.results,
                b.rows,
            );
        }
    }
    format!(
        "seed {}: the forms differ, and no function alone does:\ninterpreted: {:?} {:?} {:?}\ncompiled:    {:?} {:?} {:?}\n{}",
        batch.seed,
        interpreted.state,
        interpreted.error,
        interpreted.results,
        compiled.state,
        compiled.error,
        compiled.results,
        batch.source
    )
}

/// Functions per generated module: each module is one build.
const PER_BATCH: usize = 100;

#[test]
fn generated_functions_give_the_same_bits_interpreted_and_compiled() {
    let tally = checks("t.fz.same", 0..20, true, None);
    assert!(tally.functions >= 2000, "{}", tally.functions);
}

#[test]
fn the_generator_reaches_every_admitted_operator_with_every_edge_value() {
    let mut reached = BTreeSet::new();
    // The seeds of the test above.
    for seed in 0..20 {
        reached.extend(fuzz::batch("t.fz.same", seed, PER_BATCH).reached);
    }
    let missing: Vec<(&str, &str)> = OPERATORS
        .iter()
        .flat_map(|op| (0..EDGES.len()).map(move |k| (*op, k)))
        .filter(|p| !reached.contains(p))
        .map(|(op, k)| (op, EDGES[k]))
        .collect();
    assert!(missing.is_empty(), "{} missing: {missing:?}", missing.len());
}

#[test]
fn the_generator_writes_arrays_maps_shared_records_cells_and_try() {
    // What each construct's statements start with, and how many the twenty seeds must write.
    let wanted = [
        ("_a = [", 200),
        (".splice(", 50),
        (".slice(", 50),
        (".fill(", 50),
        (".indexOf(", 50),
        (".includes(", 50),
        (".pop()", 50),
        (".push(", 50),
        ("_m = new Map<number, number>();", 200),
        ("] of ", 200),
        (" = { ...", 200),
        ("try {", 200),
        ("} catch {", 50),
        ("} finally {", 50),
        ("_e;", 20),
        ("\nlet c", 150),
        ("_ev = chunk.events(", 50),
        ("_a = new Array(", 50),
        // A `try` that always leaves, by a `return` of each of its blocks or by its `finally`.
        ("} catch { return ", 50),
        ("+= 0.5; continue;", 20),
        // A fill value with an effect, behind a length that may be none.
        ("_w.push(1)).length;", 20),
    ];
    let mut counts = [0; 21];
    for seed in 0..20 {
        let source = fuzz::batch("t.fz.same", seed, PER_BATCH).source;
        for (k, (text, _)) in wanted.iter().enumerate() {
            counts[k] += source.matches(text).count();
        }
    }
    for ((text, least), n) in wanted.iter().zip(counts) {
        assert!(n >= *least, "{text:?}: {n} of {least}");
    }
    // The same constructs as tools write them: declared with `var`, and `??` written out.
    let sources: Vec<String> = (0..20)
        .map(|seed| fuzz::batch("t.fz.same", seed, PER_BATCH).source)
        .collect();
    for (first, then) in [
        ("var ", "_a = ["),
        ("var ", "_m = new Map<number, number>()"),
        ("var ", "_o = {"),
        ("(_b = ", "_a.pop()) !== null && _b !== void 0 ? _b : "),
        ("(_b = ", "_a.pop()) != null ? _b : "),
        ("(_b = ", "_m.get("),
    ] {
        let lines = sources.iter().flat_map(|s| s.lines());
        let times = lines
            .filter(|l| l.find(first).is_some_and(|at| l[at..].contains(then)))
            .count();
        assert!(times >= 20, "`{first}…{then}` is written {times} times");
    }
}

#[test]
fn the_generator_writes_what_tools_emit_too() {
    // The seeds of the tests above: a `var`, `void 0`, and `?.` and `??` written out as `tsc`
    // and as esbuild write them, each many times.
    let sources: Vec<String> = (0..20)
        .map(|seed| fuzz::batch("t.fz.same", seed, PER_BATCH).source)
        .collect();
    for form in [
        "var n",
        " void 0)",
        ") === null || _a === void 0 ? void 0 : _a.",
        ") !== null && _b !== void 0 ? _b : ",
        ") == null ? void 0 : _a.",
        ") != null ? _b : ",
    ] {
        let times: usize = sources.iter().map(|s| s.matches(form).count()).sum();
        assert!(times >= 100, "`{form}` is written {times} times");
    }
}

#[test]
fn no_compiled_run_panics() {
    // Every run of the test above checks this too.
    checks("t.fz.panic", 1000..1005, false, None);
}

/// Runs batches from `LUNA_FUZZ_SEED` (or the time) on for `LUNA_FUZZ_SECONDS` (an hour by
/// default); a difference prints the function's source and seed.
#[test]
#[ignore = "the long run, for slices that grow the compiled subset"]
fn a_long_run_finds_no_difference() {
    let seed = std::env::var("LUNA_FUZZ_SEED")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or_else(|| {
            let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
            now.map_or(0, |d| d.as_secs()) << 16
        });
    let seconds = std::env::var("LUNA_FUZZ_SECONDS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(3600);
    let end = Instant::now() + Duration::from_secs(seconds);
    let t = checks("t.fz.long", seed.., true, Some(end));
    println!(
        "seeds {seed}..{}: {} modules, {} functions, {} faults, no difference",
        seed + t.modules as u64,
        t.modules,
        t.functions,
        t.faults
    );
}
