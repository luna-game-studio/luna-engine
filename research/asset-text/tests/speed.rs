//! Parse time of the demo scene in the text format against today's JSON form, parsed by
//! serde_json into a `Value` (what `luna_scene::from_json` starts from). Both stop before
//! descriptors are applied. Run with
//! `cargo test --release --manifest-path research/asset-text/Cargo.toml -- --ignored --nocapture`.

use std::path::Path;
use std::time::Instant;

fn read(rel: &str) -> String {
    std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join(rel)).unwrap()
}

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

/// The scene `copies` times over: the text's entity sections and the JSON's entities repeated
/// with new names and ids, as a stand-in for a large level.
fn scaled(copies: usize) -> (String, String) {
    let text = read("../../docs/design/assets-examples/scene.luna");
    let (head, body) = text.split_at(text.find("\n[entity ").unwrap());
    let mut t = head.to_string();
    for k in 0..copies {
        t.push_str(
            &body
                .replace("[entity ", &format!("[entity c{k}_"))
                .replace(" &", &format!(" &c{k}_")),
        );
    }
    let json: serde_json::Value =
        serde_json::from_str(&read("../../crates/luna-demo/assets/scene.json")).unwrap();
    let entities = json["entities"].as_array().unwrap();
    let mut all = vec![entities[0].clone()];
    for k in 0..copies {
        for e in &entities[1..] {
            let mut e = e.clone();
            e["id"] = (e["id"].as_u64().unwrap() + 1000 * k as u64).into();
            all.push(e);
        }
    }
    (t, serde_json::json!({ "entities": all }).to_string())
}

#[test]
#[ignore]
fn parse_speed_against_json() {
    for copies in [1, 100] {
        let (text, json) = scaled(copies);
        let iters = if copies == 1 { 2000 } else { 20 };
        let t = time(iters, || {
            std::hint::black_box(asset_text::parse(std::hint::black_box(&text)).unwrap());
        });
        let j = time(iters, || {
            std::hint::black_box(
                serde_json::from_str::<serde_json::Value>(std::hint::black_box(&json)).unwrap(),
            );
        });
        let w = {
            let doc = asset_text::parse(&text).unwrap();
            time(iters, || {
                std::hint::black_box(asset_text::write(std::hint::black_box(&doc)));
            })
        };
        println!(
            "{} entities: text {} B, parse {t:.1} us ({:.0} MB/s), write {w:.1} us; \
             JSON {} B, parse {j:.1} us ({:.0} MB/s)",
            1 + 99 * copies,
            text.len(),
            text.len() as f64 / t,
            json.len(),
            json.len() as f64 / j,
        );
    }
}
