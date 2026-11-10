//! Times four ways to write the same systems on luna's script host, at 10k and 1M entities, on
//! QuickJS-NG and (built with `--features v8`) V8:
//!
//! - `hand`: today's chunk callbacks with view accessors, as the engine's gates write them;
//! - `each`: the sketch's per-entity callbacks, desugared by this crate into chunk loops;
//! - `closure`: per-entity callbacks run at run time (`bench/rows.ts`): one call per row, rows
//!   as objects with a getter and a setter per field over the views;
//! - `columns`: the same, with getters and setters indexing the columns directly.
//!
//! All go through luna's own transform (oxc and the accessor inliner) and runtime. Each cell is
//! the median of 3 runs (a fresh App each), each run the median frame after warm-up. After every
//! run, a checksum of every component's bytes must equal the other variants'.
//!
//! `taskset -c 0-11 cargo run --release --features v8 --bin bench [scenario [variants]]`, where
//! `variants` is a comma-separated list run beside `hand`; `dump` instead of a scenario prints
//! what luna's transform makes of each integrate variant and times the desugaring.

use std::time::Instant;

use luna_app::{App, ModuleState};
use luna_ecs::Entity;
use luna_script::ScriptHost;
use luna_script::testing::{Backend, backends, with_backend};

const ROWS: &str = include_str!("../../bench/rows.ts");

struct Scenario {
    name: &'static str,
    module: &'static str,
    variants: [(&'static str, &'static str); 3],
    world: fn(&mut App, u32) -> Vec<Entity>,
    components: &'static [&'static str],
}

const SCENARIOS: [Scenario; 2] = [
    Scenario {
        name: "integrate",
        module: "t.gate",
        variants: [
            ("hand", include_str!("../../bench/integrate.hand.ts")),
            ("each", include_str!("../../bench/integrate.each.ts")),
            ("closure", include_str!("../../bench/integrate.closure.ts")),
        ],
        world: integrate_world,
        components: &["t.gate::P", "t.gate::V"],
    },
    Scenario {
        name: "frame",
        module: "t.frame",
        variants: [
            ("hand", include_str!("../../bench/frame.hand.ts")),
            ("each", include_str!("../../bench/frame.each.ts")),
            ("closure", include_str!("../../bench/frame.closure.ts")),
        ],
        world: frame_world,
        components: &[
            "t.frame::Pos",
            "t.frame::Vel",
            "t.frame::Health",
            "t.frame::Cooldown",
            "t.frame::Flags",
        ],
    },
];

fn id(app: &App, name: &str) -> luna_ecs::ComponentId {
    app.world
        .component_id_by_name(name)
        .unwrap_or_else(|| panic!("no component `{name}`"))
}

fn spawn(app: &mut App, parts: &[(&str, &[u8])]) -> Entity {
    let parts: Vec<_> = parts.iter().map(|(n, b)| (id(app, n), *b)).collect();
    app.world.spawn_raw(&parts).unwrap()
}

fn f32s(v: &[f32]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_ne_bytes()).collect()
}

/// `n` entities with `P` (zero) and `V` (1, 2, 3), as the engine's integrate gate.
fn integrate_world(app: &mut App, n: u32) -> Vec<Entity> {
    let vel = f32s(&[1.0, 2.0, 3.0]);
    (0..n)
        .map(|_| spawn(app, &[("t.gate::P", &[0; 12]), ("t.gate::V", &vel)]))
        .collect()
}

/// The study's frame World, as the engine's frame gate builds it: every entity has `Pos`, `Vel`,
/// `Health`, `Cooldown` and `Flags`, every tenth also a `Target`; the first eight are the
/// flock's anchors.
fn frame_world(app: &mut App, n: u32) -> Vec<Entity> {
    let hash = |i: u32, k: u32| {
        let mut h = i.wrapping_mul(0x9E37_79B9) ^ k.wrapping_mul(0x85EB_CA6B);
        h ^= h >> 15;
        h = h.wrapping_mul(0x2C1B_3C6D);
        (h ^ (h >> 12)) as f32 / u32::MAX as f32
    };
    let mut ids: Vec<Entity> = Vec::with_capacity(n as usize);
    for i in 0..n {
        let r = |k| hash(i, k);
        let mut parts: Vec<(&str, Vec<u8>)> = vec![
            (
                "t.frame::Pos",
                f32s(&[
                    r(0) * 200.0 - 100.0,
                    r(1) * 200.0 - 100.0,
                    r(2) * 200.0 - 100.0,
                ]),
            ),
            (
                "t.frame::Vel",
                f32s(&[r(3) * 2.0 - 1.0, r(4) * 2.0 - 1.0, r(5) * 2.0 - 1.0]),
            ),
            (
                "t.frame::Health",
                f32s(&[r(6) * 100.0, 100.0, r(7) * 4.0 - 1.0]),
            ),
            ("t.frame::Cooldown", f32s(&[r(8), 0.5 + r(9)])),
            ("t.frame::Flags", vec![0; 8]),
        ];
        if i % 10 == 0 && i > 0 {
            let target = ids[(r(10) * i as f32) as usize % ids.len()];
            parts.push(("t.frame::Target", target.to_bits().to_ne_bytes().to_vec()));
        }
        let parts: Vec<(&str, &[u8])> = parts.iter().map(|(c, b)| (*c, &b[..])).collect();
        ids.push(spawn(app, &parts));
    }
    let anchors: Vec<u8> = ids[..8]
        .iter()
        .flat_map(|e| e.to_bits().to_ne_bytes())
        .collect();
    let e = app.world.find_singleton("t.frame").unwrap();
    let c = id(app, "t.frame::Anchors");
    app.world.insert_raw(e, &[(c, &anchors)]).unwrap();
    ids
}

/// FNV-1a over the bytes of `components` of every entity.
fn checksum(app: &App, entities: &[Entity], components: &[&str]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for c in components {
        let c = id(app, c);
        let size = app.world.component_desc(c).unwrap().size as usize;
        for &e in entities {
            let Some(p) = app.world.get_raw(e, c) else {
                continue;
            };
            // SAFETY: the row holds `size` bytes of the component.
            for b in unsafe { std::slice::from_raw_parts(p, size) } {
                h = (h ^ u64::from(*b)).wrapping_mul(0x100_0000_01b3);
            }
        }
    }
    h
}

/// One run: a fresh App with the variant's module and `n` entities; the median frame in ms
/// after warm-up, and the checksum after all frames.
fn run(s: &Scenario, source: &str, desugared: bool, backend: Backend, n: u32) -> (f64, u64) {
    let mut app = App::new();
    app.add_module(ScriptHost).unwrap();
    let code = if desugared {
        script_authoring::desugar(source).unwrap_or_else(|e| panic!("{e:?}"))
    } else {
        source.to_string()
    };
    let manifest = format!("[module {}]\nversion = \"0.1.0\"\n", s.module);
    with_backend(backend, || {
        luna_script::load_files(
            &mut app,
            &manifest,
            "main.ts",
            [("main.ts", code.as_str()), ("rows.ts", ROWS)],
        )
    })
    .unwrap_or_else(|e| panic!("{}: {e}", s.name));
    let entities = (s.world)(&mut app, n);
    let small = n <= 10_000;
    let (warm, frames) = match backend {
        Backend::QuickJs if small => (2, 20),
        Backend::QuickJs => (1, 3),
        _ if small => (50, 200),
        _ => (5, 20),
    };
    for _ in 0..warm {
        app.update();
    }
    let mut times: Vec<f64> = (0..frames)
        .map(|_| {
            let t = Instant::now();
            app.update();
            t.elapsed().as_secs_f64() * 1e3
        })
        .collect();
    assert_eq!(app.module_state(s.module), Some(ModuleState::Enabled));
    times.sort_by(f64::total_cmp);
    (
        times[times.len() / 2],
        checksum(&app, &entities, s.components),
    )
}

fn main() {
    let only = std::env::args().nth(1);
    if only.as_deref() == Some("dump") {
        // What luna's transform runs for each variant of the integrate system.
        for (variant, source) in SCENARIOS[0].variants {
            let code = match variant {
                "each" => script_authoring::desugar(source).unwrap(),
                _ => source.to_string(),
            };
            let js = luna_script::transform("main.ts", &code).unwrap().code;
            println!(
                "// ---- {variant}: desugared ----\n{code}\n// ---- {variant}: run ----\n{js}"
            );
        }
        // The desugaring's cost beside luna's transform, on the eight-system frame.
        let source = SCENARIOS[1].variants[1].1;
        let median = |f: &dyn Fn()| {
            let mut t: Vec<f64> = (0..200)
                .map(|_| {
                    let s = Instant::now();
                    f();
                    s.elapsed().as_secs_f64() * 1e3
                })
                .collect();
            t.sort_by(f64::total_cmp);
            t[100]
        };
        let code = script_authoring::desugar(source).unwrap();
        let desugar = median(&|| drop(script_authoring::desugar(source).unwrap()));
        let transform = median(&|| drop(luna_script::transform("main.ts", &code).unwrap()));
        println!("frame.each.ts: desugar {desugar:.3} ms, then luna's transform {transform:.3} ms");
        return;
    }
    let only = only.filter(|o| o != "all");
    let picked = std::env::args().nth(2);
    let wanted = |v: &str| {
        v == "hand"
            || picked
                .as_deref()
                .is_none_or(|p| p.split(',').any(|x| x == v))
    };
    println!(
        "| scenario | backend | entities | variant | ms per frame (range of 3 runs) | vs hand |"
    );
    println!("|---|---|---|---|---|---|");
    for s in SCENARIOS
        .iter()
        .filter(|s| only.as_deref().is_none_or(|o| o == s.name))
    {
        // `columns`: the closure variant with rows over the columns.
        let columns = s.variants[2].1.replace(
            "import { each } from",
            "import { eachColumns as each } from",
        );
        let variants = s
            .variants
            .iter()
            .copied()
            .chain([("columns", columns.as_str())]);
        let variants: Vec<_> = variants.filter(|(v, _)| wanted(v)).collect();
        for backend in backends() {
            for n in [10_000, 1_000_000] {
                let mut hand = 0.0;
                let mut sums = Vec::new();
                for &(variant, source) in &variants {
                    let mut runs: Vec<(f64, u64)> = (0..3)
                        .map(|_| run(s, source, variant == "each", backend, n))
                        .collect();
                    runs.sort_by(|a, b| a.0.total_cmp(&b.0));
                    let median = runs[1].0;
                    if variant == "hand" {
                        hand = median;
                    }
                    sums.extend(runs.iter().map(|r| r.1));
                    println!(
                        "| {} | {backend:?} | {n} | {variant} | {median:.3} ({:.3}–{:.3}) | {:.2}× |",
                        s.name,
                        runs[0].0,
                        runs[2].0,
                        median / hand
                    );
                }
                let same = sums.windows(2).all(|w| w[0] == w[1]);
                assert!(
                    same,
                    "{} on {backend:?} at {n}: the variants' Worlds differ: {sums:x?}",
                    s.name
                );
            }
        }
    }
    println!("\nEvery run of a scenario, backend and size ended with the same World bytes.");
}
