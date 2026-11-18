//! luna's three shapes of script work (`tests/shapes/`), plain JavaScript run unchanged on
//! `luna-js` and on official QuickJS: the kernel (four `Float32Array` columns), combat
//! (`game.combat`'s `apply_damage`, a fresh record per read) and agents (four classes over one
//! base class, `super` calls, string states, a `Map` memory).
//!
//! The gates run in release, pinned and with no other test running:
//! `taskset -c 0-11 cargo test --release -p luna-js --test shapes -- --ignored --nocapture --test-threads=1`.
//! Each run sets a shape up, runs 10 frames and times 50 more one by one; a run's time is the
//! median of its frames. The two engines take turns, five runs each, in the same process, and
//! each engine's fastest run counts, so a load on the machine slows both alike.

use luna_js::heap::Value;
use luna_js::object::{Call, Completion, Descriptor, Flags};
use luna_js::testing::Host;

const KERNEL: &str = include_str!("shapes/kernel.js");
const COMBAT: &str = include_str!("shapes/combat.js");
const AGENTS: &str = include_str!("shapes/agents.js");

/// `__now()`: a monotonic clock in milliseconds.
fn now(_: &mut Call<'_>, _: Value, _: &[Value]) -> Completion {
    use std::sync::OnceLock;
    use std::time::Instant;
    static START: OnceLock<Instant> = OnceLock::new();
    let start = START.get_or_init(Instant::now);
    Ok(Value::number(start.elapsed().as_secs_f64() * 1e3))
}

/// A test host whose realm also has `__now`.
fn host() -> Host {
    let mut host = Host::new();
    let function = host.rt.native_function("__now", 0, now, Value::UNDEFINED);
    let (global, name) = (host.rt.global(), host.rt.name("__now"));
    let property = Descriptor::data(function.into(), Flags::WRITABLE.with(Flags::CONFIGURABLE));
    host.rt
        .define_own_property(&global, &name, &property)
        .unwrap();
    host
}

/// `shape` set up at `size`.
fn program(shape: &str, size: u32) -> String {
    format!("{shape}\nsetup({size});\n")
}

/// The frames' times and the checksum on `luna-js`.
fn on_luna_js(shape: &str, size: u32, frames: usize) -> (Vec<f64>, String) {
    let mut host = host();
    let text = luna_js_oracle::timed_program(&program(shape, size), frames);
    if let Err(thrown) = host.run("shape.js", &text) {
        panic!("{}", host.describe(&thrown));
    }
    let times = parse(host.take_output().trim_end());
    let checksum = host.run("checksum.js", "checksum()").unwrap();
    (
        times,
        host.rt
            .to_string(&checksum)
            .map(|s| luna_js::testing::text(&s))
            .unwrap(),
    )
}

/// The frames' times on official QuickJS, and its checksum after as many frames, which an
/// untimed run of the same frames gives.
fn on_quickjs(shape: &str, size: u32, frames: usize) -> (Vec<f64>, String) {
    let timed =
        luna_js_oracle::run_timed(&program(shape, size), frames).expect("official QuickJS runs");
    let untimed = format!(
        "{}\nfor (let k = 0; k < {}; k++) frame();\nprint(checksum());",
        program(shape, size),
        frames + 10
    );
    let checksum = luna_js_oracle::run(&untimed).expect("official QuickJS runs");
    (timed.frames, checksum.printed.trim().to_string())
}

fn parse(line: &str) -> Vec<f64> {
    let last = line.rsplit('\n').next().unwrap();
    last.split(' ').map(|time| time.parse().unwrap()).collect()
}

fn median(mut times: Vec<f64>) -> f64 {
    times.sort_by(f64::total_cmp);
    times[times.len() / 2]
}

#[test]
fn each_shape_gives_its_checksum_on_luna_js_and_official_quickjs() {
    for (name, shape, size) in [
        ("kernel", KERNEL, 2_000),
        ("combat", COMBAT, 50),
        ("agents", AGENTS, 400),
    ] {
        let (_, luna) = on_luna_js(shape, size, 5);
        let (_, quickjs) = on_quickjs(shape, size, 5);
        assert_eq!(luna, quickjs, "{name}'s checksum");
    }
}

/// Each engine's fastest median frame of five runs, taken in turn, in milliseconds, after
/// checking each engine's checksum after the 60 frames.
fn race(name: &str, shape: &str, size: u32, checksum: &str) -> (f64, f64) {
    let (mut luna, mut quickjs) = (f64::MAX, f64::MAX);
    for _ in 0..5 {
        let (times, sum) = on_luna_js(shape, size, 50);
        assert_eq!(sum, checksum, "{name}'s checksum on luna-js");
        luna = luna.min(median(times));
        let (times, sum) = on_quickjs(shape, size, 50);
        assert_eq!(sum, checksum, "{name}'s checksum on official QuickJS");
        quickjs = quickjs.min(median(times));
    }
    let ratio = luna / quickjs;
    println!("{name}: luna-js {luna:.3} ms, official QuickJS {quickjs:.3} ms a frame, {ratio:.2}x");
    (luna, quickjs)
}

#[test]
#[ignore = "timing gate: release build, pinned"]
fn the_kernel_shape_takes_at_most_official_quickjs_s_time() {
    let (luna, quickjs) = race("kernel", KERNEL, 100_000, "734657d6");
    // Intel Core i5-14490F.
    assert!(luna <= quickjs, "{:.2}x official QuickJS", luna / quickjs);
}

#[test]
#[ignore = "timing gate: release build, pinned"]
fn the_combat_shape_takes_at_most_three_quarters_of_official_quickjs_s_time() {
    let (luna, quickjs) = race("combat", COMBAT, 1_250, "217101b8/10000");
    // Intel Core i5-14490F.
    assert!(
        luna <= 0.75 * quickjs,
        "{:.2}x official QuickJS",
        luna / quickjs
    );
}

#[test]
#[ignore = "timing gate: release build, pinned"]
fn the_agents_shape_takes_at_most_official_quickjs_s_time() {
    let (luna, quickjs) = race("agents", AGENTS, 10_000, "175a5fd1/1000");
    // Intel Core i5-14490F.
    assert!(luna <= quickjs, "{:.2}x official QuickJS", luna / quickjs);
}
