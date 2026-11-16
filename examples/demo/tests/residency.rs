//! Residency in a packaged game: scenes A and B share a 2048 × 2048 texture and the demo's
//! 196,608-triangle sphere and each has a material of its own, in a project packaged for Linux
//! and run from its mapped pack with the null renderer. A return within the idle time reads
//! nothing; one after it reloads the shared assets from the pack. And the mark over 120,000
//! and a million rows. The timing gates hold in release builds on the machine the tests run on,
//! with all its threads:
//! `cargo test --release -p luna-demo --test residency -- --include-ignored --test-threads=1 --nocapture`.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use luna::luna_renderer::{
    Backend, Material, MeshInstance, RendererConfig, RendererModule, Target,
};
use luna::luna_resource::{ResourceModule, advance_clock};
use luna::luna_scene::{Asset, AssetId, AssetsModule, SceneModule};
use luna::luna_ui::UiTextureRect;
use luna::{App, Entity, Project};
use serde_json::{Value, json};

const PROJECT: &str = r#"[project]
name = "Scene switch"
modules = ["luna.scene", "luna.assets", "luna.resource", "luna.renderer", "luna.render_import"]
"#;

const PACKAGE: &str = r#"[package]
platform = "linux"
profile = "release"
include = ["@a.scene.toml#q5p7tre7gk", "@b.scene.toml#6x7v05xdyj"]
output = "switch.lpk"
"#;

/// Scene `id` with one sphere painted with material file `material`.
fn scene_file(id: &str, material: &str) -> String {
    format!(
        "[scene]\nid = \"{id}\"\n\n[[entity]]\nname = \"ball\"\n\
         MeshInstance = {{ mesh = \"@sphere.lvgm#kna1gt9a62\", material = \"{material}\" }}\n"
    )
}

/// Material file `id` of linear colour `color` over the shared texture.
fn material_file(id: &str, color: &str) -> String {
    format!(
        "[material]\nid = \"{id}\"\n\
         Material = {{ base_color = {color}, base_color_tex = \"@texture.png#w84e430t70\" }}\n"
    )
}

/// A `size` × `size` RGB PNG of one colour: the pack holds the decoded texels, whatever the
/// file's compression.
fn png(size: u32) -> Vec<u8> {
    let mut file = Vec::new();
    let mut encoder = png::Encoder::new(&mut file, size, size);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().unwrap();
    let pixels: Vec<u8> = (0..size * size).flat_map(|_| [200, 80, 40]).collect();
    writer.write_image_data(&pixels).unwrap();
    writer.finish().unwrap();
    file
}

fn null_renderer() -> RendererConfig {
    RendererConfig {
        target: Target::Offscreen {
            width: 64,
            height: 48,
        },
        backend: Backend::Null,
        ..RendererConfig::default()
    }
}

/// The project's Linux pack, cooked once per test run.
fn pack() -> &'static Path {
    static PACK: OnceLock<PathBuf> = OnceLock::new();
    PACK.get_or_init(|| {
        let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join("residency-switch");
        let _ = std::fs::remove_dir_all(&root);
        let sphere = include_bytes!(concat!(env!("OUT_DIR"), "/sphere.lvgm"));
        let files: [(&str, Vec<u8>); 10] = [
            ("luna.toml", PROJECT.into()),
            ("packages/linux.package.toml", PACKAGE.into()),
            ("texture.png", png(2048)),
            (
                "texture.png.import.toml",
                "[import]\nid = \"w84e430t70\"\nimporter = \"luna.render_import.image\"\n".into(),
            ),
            ("sphere.lvgm", sphere.to_vec()),
            (
                "sphere.lvgm.import.toml",
                include_str!("../assets/sphere.lvgm.import.toml").into(),
            ),
            (
                "mat_a.material.toml",
                material_file("e4k62kd2pa", "[0.69, 0.03, 0.02, 1]").into(),
            ),
            (
                "mat_b.material.toml",
                material_file("34ymbsdj8c", "[0.02, 0.17, 0.69, 1]").into(),
            ),
            (
                "a.scene.toml",
                scene_file("q5p7tre7gk", "@mat_a.material.toml#e4k62kd2pa").into(),
            ),
            (
                "b.scene.toml",
                scene_file("6x7v05xdyj", "@mat_b.material.toml#34ymbsdj8c").into(),
            ),
        ];
        for (path, bytes) in files {
            let file = root.join(path);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, bytes).unwrap();
        }
        let mut app = luna_demo::app_in(null_renderer(), root.to_str().unwrap());
        app.invoke("asset.pack", json!({ "package": "linux" }))
            .unwrap();
        root.join("switch.lpk")
    })
}

/// The packaged game: the project and every asset from the mapped pack, no scene loaded.
fn packaged() -> App {
    let project = Project::open(pack()).unwrap();
    let renderer = |app: &mut App| app.add_module(RendererModule::new(null_renderer()));
    project.app(&[("luna.renderer", &renderer)]).unwrap()
}

/// Moves the clock `ms` ahead and runs a frame, which sweeps once `sweep_ms` (1000) passed.
fn after(app: &mut App, ms: u64) {
    advance_clock(&app.registry, ms);
    app.update();
}

fn stats(app: &mut App) -> Value {
    app.invoke("asset.stats", json!({})).unwrap()
}

/// How much counter `key` grew from `before` to `after`.
fn grew(before: &Value, after: &Value, key: &str) -> u64 {
    after[key].as_u64().unwrap() - before[key].as_u64().unwrap()
}

/// Loads scene file `path` as a new live tree; its root.
fn load_scene(app: &mut App, path: &str) -> Entity {
    let out = app.invoke("scene.load", json!({ "path": path })).unwrap();
    Entity::from_bits(out["root"].as_u64().unwrap()).unwrap()
}

/// The shared texture and mesh, resident.
fn shared_resident(app: &App) -> bool {
    ["texture.png", "sphere.lvgm"].iter().all(|p| {
        let e = luna::luna_scene::find_path(&app.registry, p).unwrap();
        app.registry.get::<Asset>(e).unwrap().state == Asset::READY
    })
}

#[test]
fn returning_to_a_scene_within_the_idle_time_reads_nothing() {
    let mut app = packaged();
    let a = load_scene(&mut app, "a.scene.toml");
    after(&mut app, 1_000);
    let first = stats(&mut app);
    // Each switch leaves a frame between the scenes, so a sweep sees the shared assets warm.
    app.registry.despawn(a);
    after(&mut app, 1_000);
    let b = load_scene(&mut app, "b.scene.toml");
    after(&mut app, 1_000);
    app.registry.despawn(b);
    after(&mut app, 1_000);

    let before = stats(&mut app);
    load_scene(&mut app, "a.scene.toml");
    after(&mut app, 1_000);
    let back = stats(&mut app);
    println!("asset.stats in A: {first:#}");
    println!("before the return to A: {before:#}");
    println!("back in A: {back:#}");
    assert!(shared_resident(&app));
    assert_eq!(grew(&first, &before, "warm_hits"), 2, "on the way to B");
    assert_eq!(grew(&before, &back, "reloads"), 0);
    assert_eq!(grew(&before, &back, "reload_bytes"), 0);
    assert_eq!(
        grew(&before, &back, "warm_hits"),
        2,
        "the texture and the mesh"
    );
    assert_eq!(
        back["reloads"], 0,
        "nothing was read again on the whole trip"
    );
    assert_eq!(back["unloads"], 0);
}

#[test]
#[allow(clippy::disallowed_methods)] // a timing gate reads the wall clock
fn returning_after_the_idle_time_reads_the_pack_within_the_gate() {
    let mut app = packaged();
    let mut at = load_scene(&mut app, "a.scene.toml");
    after(&mut app, 1_000);
    let s = stats(&mut app);
    let shared_bytes = s["resident_bytes"].as_u64().unwrap();
    let mut times = vec![];
    for _ in 0..7 {
        for next in ["b.scene.toml", "a.scene.toml"] {
            app.registry.despawn(at);
            after(&mut app, 11_000);
            assert!(!shared_resident(&app), "unloaded after the idle time");
            let before = stats(&mut app);
            assert_eq!(
                (
                    before["unloaded"].as_u64(),
                    before["resident_bytes"].as_u64()
                ),
                (Some(2), Some(0))
            );
            let start = std::time::Instant::now();
            at = load_scene(&mut app, next);
            let ms = start.elapsed().as_secs_f64() * 1e3;
            let loaded = stats(&mut app);
            assert!(shared_resident(&app));
            assert_eq!(grew(&before, &loaded, "reloads"), 2, "both shared assets");
            assert_eq!(grew(&before, &loaded, "reload_bytes"), shared_bytes);
            if next == "a.scene.toml" {
                times.push(ms);
            }
            after(&mut app, 1_000);
        }
    }
    times.sort_by(f64::total_cmp);
    let median = times[times.len() / 2];
    println!(
        "return to A after the idle time: scene.load median {median:.2} ms (min {:.2}, max {:.2}), \
         reloading {shared_bytes} bytes from the pack",
        times[0],
        times[times.len() - 1]
    );
    if !cfg!(debug_assertions) {
        // About 1.2 ms in release on an Intel Core i5-14490F; twice that is a regression.
        assert!(median <= 2.5, "the return took {median:.2} ms, over 2.5 ms");
    }
}

/// An App holding 1,000 assets made by hand as importers make them (500 meshes, 300 textures,
/// 200 materials naming two textures each), `instances` rows of `MeshInstance` naming a mesh
/// and a material, and `images` rows of `UiTextureRect` naming a texture.
fn marked(instances: u32, images: u32) -> App {
    let mut app = App::new();
    app.add_module(ResourceModule::default()).unwrap();
    app.add_module(SceneModule).unwrap();
    app.add_module(AssetsModule::default()).unwrap();
    let w = &mut app.registry;
    w.register::<MeshInstance>();
    w.register::<Material>();
    w.register::<UiTextureRect>();
    let kind = w.intern("import").0;
    let mut id = 0;
    let mut asset = |w: &mut luna::Registry| {
        id += 1;
        let a = Asset {
            kind,
            state: Asset::READY,
            ..Asset::default()
        };
        w.spawn((AssetId { id }, a))
    };
    let meshes: Vec<Entity> = (0..500).map(|_| asset(w)).collect();
    let textures: Vec<Entity> = (0..300).map(|_| asset(w)).collect();
    let materials: Vec<Entity> = (0..200)
        .map(|i| {
            let m = asset(w);
            let paint = Material {
                base_color_tex: Some(textures[i % 300]),
                normal_tex: Some(textures[(i + 150) % 300]),
                ..Material::default()
            };
            w.insert(m, (paint,));
            m
        })
        .collect();
    for i in 0..instances as usize {
        let mesh = MeshInstance {
            mesh: Some(meshes[i % 500]),
            material: Some(materials[i % 200]),
        };
        w.spawn((mesh,));
    }
    for i in 0..images as usize {
        let image = UiTextureRect {
            texture: Some(textures[i % 300]),
            ..UiTextureRect::default()
        };
        w.spawn((image,));
    }
    app
}

/// The median of 15 marks of `app`'s sweeps, in milliseconds, after one to warm up; checks that
/// each found every asset in use.
fn mark_ms(app: &mut App, rows: u64) -> f64 {
    let mut times = vec![];
    for sweep in 0..16 {
        after(app, 1_000);
        let s = stats(app);
        assert_eq!(s["in_use"], 1000);
        assert!(s["mark_rows"].as_u64().unwrap() >= rows);
        if sweep > 0 {
            times.push(s["mark_ms"].as_f64().unwrap());
        }
    }
    times.sort_by(f64::total_cmp);
    let median = times[times.len() / 2];
    println!(
        "mark of {rows} rows: median {median:.2} ms (min {:.2}, max {:.2}) on {} threads",
        times[0],
        times[times.len() - 1],
        std::thread::available_parallelism().map_or(1, usize::from)
    );
    median
}

#[test]
#[ignore = "timing gate; run in release"]
fn the_mark_of_120000_rows_stays_within_the_gate() {
    let mut app = marked(100_000, 20_000);
    let median = mark_ms(&mut app, 120_000);
    if !cfg!(debug_assertions) {
        // About 0.38 ms in release on the 16 threads of an Intel Core i5-14490F; twice that is a
        // regression.
        assert!(median <= 0.8, "the mark took {median:.2} ms, over 0.8 ms");
    }
}

#[test]
#[ignore = "timing gate; run in release"]
fn the_mark_of_a_million_rows_stays_within_the_gate() {
    let mut app = marked(1_000_000, 20_000);
    let median = mark_ms(&mut app, 1_020_000);
    if !cfg!(debug_assertions) {
        // About 1.4 ms in release on the 16 threads of an Intel Core i5-14490F (5 ms on four);
        // twice that is a regression.
        assert!(median <= 3.0, "the mark took {median:.2} ms, over 3 ms");
    }
}
