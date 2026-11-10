//! The demo's simulation is deterministic: the Registry after 600 fixed steps of the scene and the
//! advanced physics scene is the same byte for byte on 1 and on 8 threads.

use std::hash::{DefaultHasher, Hash, Hasher};

use luna::App;
use luna::luna_renderer::{Backend, RendererConfig, Target};
use serde_json::json;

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

/// Builds `scripts/advanced_scene.ts` with one `script.eval`.
fn build_advanced_scene(app: &mut App) {
    let host = app
        .registry
        .find_singleton(luna::luna_script::MODULE)
        .unwrap();
    let settings = app
        .registry
        .get_mut::<luna::luna_script::ScriptSettings>(host);
    settings.unwrap().eval = 1;
    let code = include_str!("../scripts/advanced_scene.ts");
    let grants = json!({ "registry_write": ["*"], "invoke": ["physics"] });
    app.invoke("script.eval", json!({ "code": code, "grants": grants }))
        .unwrap();
}
/// The Registry's snapshot after `STEPS` fixed steps on a pool of `threads`.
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
        app.registry.snapshot(true)
    })
}

fn hash(bytes: &[u8]) -> u64 {
    let mut h = DefaultHasher::new();
    bytes.hash(&mut h);
    h.finish()
}

#[test]
fn six_hundred_fixed_steps_give_the_same_registry_on_1_and_8_threads() {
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
