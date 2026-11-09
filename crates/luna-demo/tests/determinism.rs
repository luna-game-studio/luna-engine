//! The demo's simulation is deterministic: the World after 600 fixed steps of the scene and the
//! advanced physics scene is the same byte for byte on 1 and on 8 threads.

use std::hash::{DefaultHasher, Hash, Hasher};

use luna::App;
use luna::luna_renderer::{Backend, RendererConfig, Target};
use serde_json::Value;

const STEPS: u64 = 600;

fn demo() -> App {
    luna_demo::app(RendererConfig {
        target: Target::Offscreen {
            width: 64,
            height: 48,
        },
        backend: Backend::Null,
        ..RendererConfig::default()
    })
}

/// Runs the capability calls of `scripts/advanced_scene.json`.
fn build_advanced_scene(app: &mut App) {
    let scene: Value =
        serde_json::from_str(include_str!("../scripts/advanced_scene.json")).unwrap();
    let mut named = Vec::<(String, u64)>::new();
    for step in scene["steps"].as_array().unwrap() {
        let mut args = step["args"].to_string();
        for (name, e) in &named {
            args = args.replace(&format!("\"${name}\""), &e.to_string());
        }
        let call = step["call"].as_str().unwrap();
        let result = app
            .invoke(call, serde_json::from_str(&args).unwrap())
            .unwrap_or_else(|e| panic!("{call}: {e}"));
        if let Some(name) = step["as"].as_str() {
            named.push((name.into(), result["entity"].as_u64().unwrap()));
        }
    }
}

/// The World's snapshot after `STEPS` fixed steps on a pool of `threads`.
fn snapshot_after_steps(threads: usize) -> Vec<u8> {
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(threads)
        .build()
        .unwrap();
    pool.install(|| {
        let mut app = demo();
        app.update();
        build_advanced_scene(&mut app);
        app.run_fixed(STEPS);
        app.world.snapshot(true)
    })
}

fn hash(bytes: &[u8]) -> u64 {
    let mut h = DefaultHasher::new();
    bytes.hash(&mut h);
    h.finish()
}

#[test]
fn six_hundred_fixed_steps_give_the_same_world_on_1_and_8_threads() {
    let one = snapshot_after_steps(1);
    let eight = snapshot_after_steps(8);
    let first_difference = one.iter().zip(&eight).position(|(a, b)| a != b);
    assert_eq!(
        hash(&one),
        hash(&eight),
        "{} and {} bytes, first difference at {first_difference:?}",
        one.len(),
        eight.len()
    );
}
