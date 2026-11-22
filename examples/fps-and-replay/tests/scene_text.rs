//! The design's example scene loads into the Registry, saves with asset ids and comments, and
//! reads fast. Run the release speed gates on a pinned core.
//! `taskset -c 2 cargo test --release -p fps-and-replay --test scene_text -- --ignored --nocapture`.

use std::time::Instant;

use fps_and_replay::Looks;
use luna::luna_renderer::{Backend, RendererConfig, Target};
use luna::luna_scene::{Codecs, read_scene};
use luna::{App, Entity};
use serde_json::json;

const SCENE: &str = include_str!("../assets/demo.scene");
const SCENE_ASSETS: [(&str, &str); 3] = [
    ("sphere.lvgm", "kna1gt9a62"),
    ("cube.lvgm", "14xjzccnr6"),
    ("checker.png", "7n6g68cgg2"),
];

fn saved_scene() -> String {
    let mut text = SCENE.to_string();
    for (path, id) in SCENE_ASSETS {
        text = text.replace(&format!("\"@{path}\""), &format!("\"@{path}#{id}\""));
    }
    text
}

fn demo() -> App {
    fps_and_replay::app(RendererConfig {
        target: Target::Offscreen {
            width: 64,
            height: 48,
        },
        backend: Backend::Null,
        ..RendererConfig::default()
    })
}

/// The demo over a copy of its project, for tests that write files.
fn demo_in(test: &str) -> (App, std::path::PathBuf) {
    fn copy(from: &std::path::Path, to: &std::path::Path) {
        std::fs::create_dir_all(to).unwrap();
        for item in std::fs::read_dir(from).unwrap().flatten() {
            let target = to.join(item.file_name());
            if item.file_name() == ".luna-cache" {
                continue;
            }
            if item.file_type().unwrap().is_dir() {
                copy(&item.path(), &target);
            } else {
                std::fs::copy(item.path(), target).unwrap();
            }
        }
    }
    let root = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("scene-text-{test}"));
    let _ = std::fs::remove_dir_all(&root);
    copy(
        &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("assets"),
        &root,
    );
    let config = RendererConfig {
        target: Target::Offscreen {
            width: 64,
            height: 48,
        },
        backend: Backend::Null,
        ..RendererConfig::default()
    };
    (fps_and_replay::app_in(config, root.to_str().unwrap()), root)
}

fn root(app: &mut App) -> Entity {
    let mut root = None;
    app.registry
        .query::<(Entity, &Looks)>()
        .for_each(&mut app.registry, |(e, _)| root = Some(e));
    root.expect("the scene's root holds Looks")
}

fn codecs(app: &App) -> Codecs {
    Codecs::from([(
        "luna-physics-module::shape".to_string(),
        app.api("luna.physics.codec.v3").unwrap(),
    )])
}

#[test]
fn the_demo_scene_and_its_descriptions_are_the_examples() {
    let examples = "../../docs/design/assets-examples";
    for file in [
        "demo.scene",
        "sphere.lvgm.import",
        "cube.lvgm.import",
        "checker.png.import",
    ] {
        let read = |dir: &str| std::fs::read_to_string(format!("{dir}/{file}")).unwrap();
        assert_eq!(read("assets"), read(examples), "{file}");
    }
}

#[test]
fn the_demo_assets_have_the_ids_of_their_descriptions() {
    let app = demo();
    for (path, id) in SCENE_ASSETS
        .into_iter()
        .chain([("fonts/Inter_Regular.woff2", "dft8zxpkbx")])
    {
        let asset = luna::luna_scene::find_path(&app.registry, path).unwrap();
        let held = app
            .registry
            .get::<luna::luna_scene::AssetId>(asset)
            .unwrap();
        assert_eq!(held.to_string(), id, "{path}");
    }
}

#[test]
fn saving_the_demo_scene_adds_ids_and_keeps_its_comments() {
    let (mut app, dir) = demo_in("same");
    let root = root(&mut app);
    let args = json!({ "root": root.to_bits(), "path": "demo.scene" });
    let out = app.invoke("scene.save", args).unwrap();
    assert_eq!(out, json!({ "path": "demo.scene", "id": "4nqfxpn5nv" }));
    let saved = std::fs::read_to_string(dir.join("demo.scene")).unwrap();
    assert_eq!(
        saved,
        saved_scene(),
        "a save adds ids and keeps the rest of the file"
    );
}

/// Best of 20 runs of `iters` calls, in microseconds per call.
#[allow(clippy::disallowed_methods)] // a timing gate reads the wall clock
fn best_us(iters: u32, mut f: impl FnMut()) -> f64 {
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

#[test]
#[ignore]
fn the_demo_scene_text_reads_into_a_binary_scene_in_900_us() {
    let app = demo();
    let codecs = codecs(&app);
    let best = best_us(200, || {
        let file = luna_data::toml::parse(std::hint::black_box(SCENE)).unwrap();
        std::hint::black_box(read_scene(&app.registry, &file, &codecs, &|_| None).unwrap());
    });
    println!("the demo scene reads in {best:.1} us");
    assert!(
        best <= 900.0,
        "the demo scene reads in {best:.1} us, over 900 us"
    );
}

#[test]
#[ignore]
fn a_registry_save_of_the_demo_scene_as_an_edit_stays_within_its_gate() {
    let (mut app, dir) = demo_in("save-gate");
    let root = root(&mut app);
    let args = json!({ "root": root.to_bits(), "path": "demo.scene" });
    let best = best_us(20, || {
        app.invoke("scene.save", args.clone()).unwrap();
    });
    assert_eq!(
        std::fs::read_to_string(dir.join("demo.scene")).unwrap(),
        saved_scene()
    );
    println!("a Registry save of the demo scene as an edit takes {best:.1} us");
    assert!(
        best <= 3_500.0,
        "a Registry save of the demo scene takes {best:.1} us, over 3500 us"
    );
}
