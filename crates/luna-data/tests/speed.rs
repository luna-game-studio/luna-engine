//! Read time of the demo scene, 10,000 entities and their JSON into the model, positions and
//! number text included. Release-build gates, set on an Intel Core i5-14490F and run pinned to
//! one core: `taskset -c 2 cargo test --release -p luna-data --test speed -- --ignored --nocapture`.

use std::time::Instant;

use luna_data::{json, toml};

/// The median of 21 runs of `iters` calls, in microseconds per call.
fn time(iters: u32, mut f: impl FnMut()) -> f64 {
    let mut runs: Vec<f64> = (0..21)
        .map(|_| {
            let t = Instant::now();
            for _ in 0..iters {
                f();
            }
            t.elapsed().as_secs_f64() * 1e6 / iters as f64
        })
        .collect();
    runs.sort_by(f64::total_cmp);
    runs[10]
}

/// The demo scene with its entities repeated `copies` times under new names.
fn scene(copies: usize) -> String {
    let text = include_str!("../../../examples/fps-and-replay/assets/demo.scene");
    let (head, body) = text.split_at(text.find("\n[[entity]]").unwrap());
    let mut t = head.to_string();
    for k in 0..copies {
        t.push_str(
            &body
                .replace("name = \"", &format!("name = \"c{k}_"))
                .replace("\"&", &format!("\"&c{k}_")),
        );
    }
    t
}

#[test]
#[ignore]
fn the_demo_scene_parses_in_400_us_and_10k_entities_in_50_ms() {
    for (copies, iters, limit_us) in [(1, 2000, 400.0), (101, 10, 50_000.0)] {
        let text = scene(copies);
        let entities = text.matches("[[entity]]").count() + 1;
        let parse = time(iters, || {
            std::hint::black_box(toml::parse(std::hint::black_box(&text)).unwrap());
        });
        println!(
            "{entities} entities, {} B: TOML parse {parse:.1} us",
            text.len()
        );
        assert!(
            parse <= limit_us,
            "{entities} entities parse in {parse:.1} us, over {limit_us} us"
        );
    }
}

#[test]
#[ignore]
fn json_of_10k_entities_reads_in_10_ms() {
    let text = json::write(&toml::parse(&scene(101)).unwrap());
    let read = time(10, || {
        std::hint::black_box(json::parse(std::hint::black_box(&text)).unwrap());
    });
    println!(
        "10000 entities, {} B of JSON: read {read:.1} us",
        text.len()
    );
    assert!(
        read <= 10_000.0,
        "10k entities' JSON reads in {read:.1} us, over 10 ms"
    );
}
