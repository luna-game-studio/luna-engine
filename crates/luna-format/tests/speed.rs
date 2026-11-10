//! Parse time of the demo scene and of a 10,000-entity scene. A release-build gate, run pinned:
//! `taskset -c 0-11 cargo test --release -p luna-format --test speed -- --ignored --nocapture`.

use std::time::Instant;

/// Best of 20 runs of `iters` calls, in microseconds per call.
fn time(iters: u32, mut f: impl FnMut()) -> f64 {
    (0..20)
        .map(|_| {
            let t = Instant::now();
            for _ in 0..iters {
                f();
            }
            t.elapsed().as_secs_f64() * 1e6 / iters as f64
        })
        .fold(f64::INFINITY, f64::min)
}

/// The demo scene with its entity sections repeated `copies` times under new names.
fn scene(copies: usize) -> String {
    let text = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../docs/design/assets-examples/scene.luna"
    ))
    .unwrap();
    let (head, body) = text.split_at(text.find("\n[entity ").unwrap());
    let mut t = head.to_string();
    for k in 0..copies {
        t.push_str(
            &body
                .replace("[entity ", &format!("[entity c{k}_"))
                .replace(" &", &format!(" &c{k}_")),
        );
    }
    t
}

#[test]
#[ignore]
fn the_demo_scene_parses_in_100_us_and_10k_entities_in_10_ms() {
    for (copies, iters, limit_us) in [(1, 2000, 100.0), (101, 20, 10_000.0)] {
        let text = scene(copies);
        let entities = text.matches("\n[entity ").count() + 1;
        let parse = time(iters, || {
            std::hint::black_box(luna_format::parse(std::hint::black_box(&text)).unwrap());
        });
        let doc = luna_format::parse(&text).unwrap();
        let write = time(iters, || {
            std::hint::black_box(luna_format::write(std::hint::black_box(&doc)));
        });
        println!(
            "{entities} entities, {} B: parse {parse:.1} us, write {write:.1} us",
            text.len()
        );
        assert!(
            parse <= limit_us,
            "{entities} entities parse in {parse:.1} us, over {limit_us} us"
        );
    }
}
