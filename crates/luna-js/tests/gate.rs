//! Timing gates, run in release, pinned and with no other test running:
//! `taskset -c 0-11 cargo test --release -p luna-js --test gate -- --ignored --nocapture --test-threads=1`.
//!
//! The shapes gate runs the kernel, combat and agents shapes of the JIT study
//! (`tests/shapes/`) on `luna-js` and on official QuickJS (`luna-js-oracle`) in the same run:
//! each program times itself with `Date.now()`, a mean over 50 frames after 10, and the
//! fastest of five runs counts.
//!
//! The template gate times a context copied from a template whose prelude is `luna.script`'s:
//! the runtime `luna.js` evaluated as a module over a stand-in for the host's raw functions.
//! The time of a fresh context that builds its realm and evaluates the same prelude is
//! printed beside it. Dropping the runtime after is not timed.

use std::sync::Arc;
use std::time::Instant;

use luna_js::Runtime;
use luna_js::embed::{Context, Error, Template};
use luna_js::limits::Limits;

/// The runtime every script module imports.
const LUNA: &str = include_str!("../../luna-script/src/runtime/luna.js");

/// The prelude: the raw functions' stand-in and the constructor of functions the runtime
/// takes, then the runtime.
fn prelude(cx: &mut Context<'_>) -> Result<(), Error> {
    let raw = "globalThis.__luna_raw = { statuses: { OK: 0, INVALID: -1, NOT_FOUND: -2 } };
               globalThis.__luna_function = Function;";
    cx.eval("raw.js", raw)?;
    cx.run_module("luna", LUNA)?;
    cx.run_jobs()
}

/// The median and the range of `n` runs of `f`, in milliseconds, after three to warm up;
/// what a run gives is dropped after it is timed.
fn times<R>(n: usize, mut f: impl FnMut() -> R) -> (f64, f64, f64) {
    for _ in 0..3 {
        f();
    }
    let mut all: Vec<f64> = (0..n)
        .map(|_| {
            let t = Instant::now();
            let made = f();
            let time = t.elapsed().as_secs_f64() * 1e3;
            drop(made);
            time
        })
        .collect();
    all.sort_by(f64::total_cmp);
    (all[n / 2], all[0], all[n - 1])
}

#[test]
#[ignore = "timing gate: release build, pinned"]
fn a_context_from_the_template_takes_at_most_0_3_ms() {
    let template = Arc::new(Template::build(Limits::default(), prelude).expect("a template"));
    let (copy, low, high) = times(201, || {
        let mut rt = Runtime::new();
        rt.set_template(template.clone());
        drop(rt.context());
        rt
    });
    let (fresh, fresh_low, fresh_high) = times(51, || {
        let mut rt = Runtime::new();
        prelude(&mut rt.context()).expect("the prelude runs");
        rt
    });
    println!(
        "a context from the template: median {copy:.3} ms ({low:.3} to {high:.3}); \
         a fresh one with the prelude: median {fresh:.3} ms ({fresh_low:.3} to {fresh_high:.3})"
    );
    // Intel Core i5-14490F.
    assert!(copy <= 0.3, "a context from the template took {copy:.3} ms");
}

/// The shapes: name, program and size (rows, zones, agents).
const SHAPES: [(&str, &str, u32); 3] = [
    ("kernel", include_str!("shapes/kernel.js"), 100_000),
    ("combat", include_str!("shapes/combat.js"), 1_250),
    ("agents", include_str!("shapes/agents.js"), 10_000),
];

/// `shape` set up at `size`, run 10 frames, then timed over 50: `__shape` holds the mean
/// milliseconds a frame and the checksum after the 60 frames, which it also prints when it
/// can.
fn timed(shape: &str, size: u32) -> String {
    format!(
        "{shape}\nsetup({size});\nfor (let k = 0; k < 10; k++) frame();\n\
         const t0 = Date.now();\nfor (let k = 0; k < 50; k++) frame();\n\
         var __shape = (Date.now() - t0) / 50 + ' ' + checksum();\n\
         if (typeof print === 'function') print(__shape);\n"
    )
}

/// A host with a clock.
struct Clock;

impl luna_js::embed::Host for Clock {
    fn now_ms(&mut self) -> Option<f64> {
        let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
        Some(since.unwrap().as_secs_f64() * 1e3)
    }
}

/// The milliseconds a frame and the checksum `program` gives on `luna-js`.
fn on_luna_js(program: &str) -> (f64, String) {
    let mut rt = Runtime::new();
    rt.set_host(Box::new(Clock));
    let mut cx = rt.context();
    cx.eval("shape.js", program).expect("the shape runs");
    let out = cx.eval("read.js", "__shape").expect("its result");
    split(&cx.text(&out))
}

/// The milliseconds a frame and the checksum `program` prints on official QuickJS.
fn on_quickjs(program: &str) -> (f64, String) {
    let outcome = luna_js_oracle::run(program).expect("official QuickJS runs");
    assert_eq!(
        outcome.ended,
        luna_js_oracle::Ended::Normal,
        "{}",
        outcome.printed
    );
    split(outcome.printed.trim())
}

fn split(line: &str) -> (f64, String) {
    let (ms, checksum) = line.split_once(' ').expect("the time and the checksum");
    (ms.parse().expect("milliseconds"), checksum.to_string())
}

#[test]
#[ignore = "timing gate: release build, pinned"]
fn the_kernel_combat_and_agent_shapes_run_within_1_25x_official_quickjs() {
    let mut slow = Vec::new();
    for (name, shape, size) in SHAPES {
        let program = timed(shape, size);
        let (mut luna, mut quickjs) = (f64::MAX, f64::MAX);
        for _ in 0..5 {
            let (ms, checksum) = on_luna_js(&program);
            let (theirs, expected) = on_quickjs(&program);
            assert_eq!(checksum, expected, "{name}'s checksum");
            if name == "kernel" {
                assert_eq!(
                    checksum, "734657d6",
                    "the kernel's checksum after 60 frames"
                );
            }
            (luna, quickjs) = (luna.min(ms), quickjs.min(theirs));
        }
        let ratio = luna / quickjs;
        println!(
            "{name}: luna-js {luna:.2} ms, official QuickJS {quickjs:.2} ms a frame, {ratio:.2}x"
        );
        // Intel Core i5-14490F.
        if ratio > 1.25 {
            slow.push(format!("{name} {ratio:.2}x"));
        }
    }
    assert!(slow.is_empty(), "past 1.25x official QuickJS: {slow:?}");
}

/// `module` without its custom sections (names, producers): what a release web build ships.
#[cfg(feature = "intl")]
fn stripped(module: &[u8]) -> Vec<u8> {
    let mut out = module[..8].to_vec();
    let mut at = 8;
    while at < module.len() {
        let id = module[at];
        let (mut size, mut shift, mut end) = (0usize, 0, at + 1);
        loop {
            let byte = module[end];
            size |= usize::from(byte & 0x7f) << shift;
            shift += 7;
            end += 1;
            if byte & 0x80 == 0 {
                break;
            }
        }
        if id != 0 {
            out.extend_from_slice(&module[at..end + size]);
        }
        at = end + size;
    }
    out
}

/// The bytes of `data` compressed by `gzip -9`.
#[cfg(feature = "intl")]
fn gzipped(data: &[u8]) -> usize {
    use std::io::Write;
    let mut gzip = std::process::Command::new("gzip")
        .args(["-9", "-c"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .expect("gzip runs");
    let mut stdin = gzip.stdin.take().unwrap();
    let data = data.to_vec();
    let writer = std::thread::spawn(move || stdin.write_all(&data).unwrap());
    let out = gzip.wait_with_output().unwrap();
    writer.join().unwrap();
    out.stdout.len()
}

/// The limits probe built in release for wasm32, with Intl or without, stripped.
#[cfg(feature = "intl")]
fn probe(intl: bool) -> Vec<u8> {
    let target_dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("intl-gate-wasm");
    let target_dir = target_dir.join(if intl { "with" } else { "without" });
    let out = std::process::Command::new(env!("CARGO"))
        .args([
            "build",
            "--release",
            "--example",
            "limits_probe",
            "-p",
            "luna-js",
        ])
        .args(["--target", "wasm32-unknown-unknown", "--target-dir"])
        .arg(&target_dir)
        // As the web build has it: Intl without its exporter, or no Intl.
        .arg("--no-default-features")
        .args(intl.then_some(["--features", "intl"]).into_iter().flatten())
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .expect("cargo runs");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "building the probe failed:\n{stderr}");
    let file = target_dir.join("wasm32-unknown-unknown/release/examples/limits_probe.wasm");
    stripped(&std::fs::read(file).unwrap())
}

/// The web module's growth for Intl's code and compiled data, and the pack's Intl data for
/// `en` and `zh-CN`, all gzipped, at most 1.5 MB together.
#[cfg(feature = "intl-export")]
#[test]
#[ignore = "size gate: two release builds for wasm32"]
fn intl_growth_of_the_web_module_stays_within_its_gate() {
    let (with, without) = (probe(true), probe(false));
    let code = gzipped(&with) - gzipped(&without);
    let en = luna_js::intl::export_blob(&[]).unwrap();
    let both = luna_js::intl::export_blob(&["zh-CN".to_string()]).unwrap();
    let (en_gz, both_gz) = (gzipped(&en), gzipped(&both));
    println!(
        "the web module: {} bytes stripped, {} without Intl (+{}); gzipped +{code}",
        with.len(),
        without.len(),
        with.len() - without.len()
    );
    println!(
        "the pack's Intl data: en {} bytes ({en_gz} gzipped); en and zh-CN {} bytes ({both_gz} \
         gzipped), zh-CN +{} (+{} gzipped)",
        en.len(),
        both.len(),
        both.len() - en.len(),
        both_gz - en_gz
    );
    let total = code + both_gz;
    println!("Intl in a web build of en and zh-CN: {total} bytes gzipped");
    assert!(
        total <= 1_500_000,
        "{total} bytes gzipped, the gate is 1.5 MB"
    );
}
