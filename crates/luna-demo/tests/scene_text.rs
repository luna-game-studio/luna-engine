//! The demo scene's text: it is the design's example scene with the demo's asset ids, it reads
//! into the Registry and writes back unchanged, and it reads fast. The speed gate is a release
//! test, run pinned:
//! `taskset -c 0-11 cargo test --release -p luna-demo --test scene_text -- --ignored --nocapture`.

use std::time::Instant;

use luna::luna_renderer::{Backend, RendererConfig, Target};
use luna::luna_scene::{Codecs, read_scene};
use luna::{App, Entity};
use luna_demo::Looks;
use serde_json::json;

const SCENE: &str = include_str!("../assets/scene.luna");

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

fn root(app: &mut App) -> Entity {
    let mut root = None;
    app.registry
        .query::<(Entity, &Looks)>()
        .for_each(&mut app.registry, |(e, _)| root = Some(e));
    root.expect("the scene's root holds Looks")
}

#[test]
fn the_demo_scene_and_its_descriptions_are_the_examples() {
    let examples = "../../docs/design/assets-examples";
    for file in [
        "scene.luna",
        "sphere.lvgm.luna",
        "cube.lvgm.luna",
        "checker.png.luna",
    ] {
        let read = |dir: &str| std::fs::read_to_string(format!("{dir}/{file}")).unwrap();
        assert_eq!(read("assets"), read(examples), "{file}");
    }
}

#[test]
fn the_demo_assets_have_the_ids_of_their_descriptions() {
    let app = demo();
    for (path, id) in [
        ("sphere.lvgm", "kna1gt9a62"),
        ("cube.lvgm", "14xjzccnr6"),
        ("checker.png", "7n6g68cgg2"),
        ("fonts/Inter_Regular.woff2", "dft8zxpkbx"),
    ] {
        let asset = luna::luna_scene::find_path(&app.registry, path).unwrap();
        let held = app
            .registry
            .get::<luna::luna_scene::AssetId>(asset)
            .unwrap();
        assert_eq!(held.to_string(), id, "{path}");
    }
}

#[test]
fn text_to_binary_to_text_gives_the_same_text() {
    let mut app = demo();
    let root = root(&mut app);
    let saved = app
        .invoke("scene.save", json!({ "root": root.to_bits() }))
        .unwrap();
    // A save from the Registry has no comments to keep.
    let uncommented: String = SCENE
        .lines()
        .filter(|l| !l.starts_with("//"))
        .map(|l| format!("{l}\n"))
        .collect();
    assert_eq!(saved.as_str().unwrap(), uncommented);
}

#[test]
#[ignore]
fn the_demo_scene_text_reads_into_a_binary_scene_in_400_us() {
    let app = demo();
    let codecs = Codecs::from([(
        "luna-physics-module::shape".to_string(),
        app.api("luna.physics.codec.v2").unwrap(),
    )]);
    let read = || {
        let doc = luna_format::parse(std::hint::black_box(SCENE)).unwrap();
        std::hint::black_box(read_scene(&app.registry, &doc, &codecs, &|_| None).unwrap());
    };
    let iters = 200;
    let best = (0..20)
        .map(|_| {
            let t = Instant::now();
            for _ in 0..iters {
                read();
            }
            t.elapsed().as_secs_f64() * 1e6 / iters as f64
        })
        .fold(f64::INFINITY, f64::min);
    println!("the demo scene reads in {best:.1} us");
    assert!(
        best <= 400.0,
        "the demo scene reads in {best:.1} us, over 400 us"
    );
}
