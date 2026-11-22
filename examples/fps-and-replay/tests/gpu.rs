//! The demo's panel drawn on a real GPU in each language, read back and written as PNG files
//! beside the test's other output (`CARGO_TARGET_TMPDIR/demo-panel-<language>.png`), for a
//! person to look at. Without an adapter the test prints a skip message.
#![cfg(not(target_arch = "wasm32"))]

use luna::App;
use luna::luna_renderer::{Backend, Image, RendererConfig, RendererModule, Target};
use luna::luna_ui::set_screen_size;

const WIDTH: u32 = 1280;
const HEIGHT: u32 = 720;

fn config() -> RendererConfig {
    RendererConfig {
        target: Target::Offscreen {
            width: WIDTH,
            height: HEIGHT,
        },
        backend: if cfg!(feature = "vulkan") {
            Backend::Vulkan
        } else {
            Backend::WebGpu
        },
        ..RendererConfig::default()
    }
}

/// Whether the renderer finds a device here.
fn has_device() -> bool {
    match App::new().add_module(RendererModule::new(config())) {
        Ok(()) => true,
        Err(e) if e.to_string().contains("adapter") => {
            println!("skipping: {e}");
            false
        }
        Err(e) => panic!("{e}"),
    }
}

fn frame(app: &mut App) -> Image {
    let time = luna::Time::new(luna::luna_platform::Instant::now());
    luna::step(
        app,
        luna::PlatformFrame {
            events: vec![],
            time,
        },
    );
    let r = luna::luna_renderer::renderer_handle(&app.registry).unwrap();
    r.with(|r| r.read_frame()).unwrap().unwrap()
}

fn write_png(image: &Image, path: &std::path::Path) {
    let file = std::fs::File::create(path).unwrap();
    let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), image.width, image.height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().unwrap();
    writer.write_image_data(&image.rgba).unwrap();
}

/// The pixels of `image` in columns `x` and rows `y`.
fn crop(image: &Image, x: std::ops::Range<u32>, y: std::ops::Range<u32>) -> Vec<[u8; 4]> {
    y.flat_map(|y| x.clone().map(move |x| (x, y)))
        .map(|(x, y)| image.pixel(x, y))
        .collect()
}

/// The panel's rectangle: the right 348 pixels, the panel and its margin.
fn panel(image: &Image) -> Vec<[u8; 4]> {
    crop(image, image.width - 348..image.width, 0..image.height)
}

/// The panel's heading and language row: static text, whatever the scene and the progress
/// bars do meanwhile.
fn heading(image: &Image) -> Vec<[u8; 4]> {
    crop(image, image.width - 348..image.width - 8, 8..70)
}

/// The frame after a switch to `language`, the layout in it and the glyphs it rasterizes.
fn draw(app: &mut App, language: &str) -> Image {
    luna::luna_i18n::set_language(&mut app.registry, language).unwrap();
    let mut image = frame(app);
    for _ in 0..5 {
        image = frame(app);
    }
    assert_eq!((image.width, image.height), (WIDTH, HEIGHT));
    image
}

fn differ(a: &[[u8; 4]], b: &[[u8; 4]]) -> usize {
    a.iter().zip(b).filter(|(p, q)| p != q).count()
}

/// The demo's project without its Chinese font, in a copy under `dir`.
fn without_chinese_font(dir: &std::path::Path) -> String {
    fn copy(from: &std::path::Path, to: &std::path::Path) {
        std::fs::create_dir_all(to).unwrap();
        for item in std::fs::read_dir(from).unwrap().flatten() {
            let target = to.join(item.file_name());
            if item.file_name() == ".luna-cache" {
                continue;
            } else if item.file_type().unwrap().is_dir() {
                copy(&item.path(), &target);
            } else {
                std::fs::copy(item.path(), target).unwrap();
            }
        }
    }
    let root = dir.join("demo-without-chinese-font");
    let _ = std::fs::remove_dir_all(&root);
    copy(
        &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("assets"),
        &root,
    );
    let project = std::fs::read_to_string(root.join("luna.project")).unwrap();
    let project = project.replace("[fonts]\nzh-CN = [", "# [");
    std::fs::write(root.join("luna.project"), project).unwrap();
    root.to_str().unwrap().to_string()
}

#[test]
fn the_panel_draws_in_english_chinese_and_en_xa() {
    if !has_device() {
        return;
    }
    luna::luna_i18n::testing::set_system_languages(&["en-US"]);
    let mut app = fps_and_replay::app(config());
    set_screen_size(&mut app.registry, [WIDTH as f32, HEIGHT as f32], 1.0);
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"));
    let mut images = Vec::new();
    for language in ["en", "zh-CN", "en-XA"] {
        let image = draw(&mut app, language);
        let path = dir.join(format!("demo-panel-{language}.png"));
        write_png(&image, &path);
        println!("{language}: {}", path.display());
        images.push(image);
    }
    drop(app);
    // Each language draws other text on the panel.
    let panels: Vec<_> = images.iter().map(panel).collect();
    assert!(differ(&panels[0], &panels[1]) > 1000, "English and Chinese");
    assert!(differ(&panels[0], &panels[2]) > 1000, "English and en-XA");

    // Without its Chinese face the demo's fonts have no hanzi, so the heading's Chinese is drawn
    // as missing glyphs; with it, the glyphs differ from those.
    let mut missing = fps_and_replay::app_in(config(), &without_chinese_font(dir));
    set_screen_size(&mut missing.registry, [WIDTH as f32, HEIGHT as f32], 1.0);
    let boxes = draw(&mut missing, "zh-CN");
    let path = dir.join("demo-panel-zh-CN-without-its-font.png");
    write_png(&boxes, &path);
    println!("zh-CN without its font: {}", path.display());
    let drawn = differ(&heading(&images[1]), &heading(&boxes));
    assert!(
        drawn > 300,
        "the Chinese heading differs from missing glyphs in {drawn} pixels"
    );
}

#[test]
fn relay_draws_the_station_and_the_killcam() {
    if !has_device() {
        return;
    }
    let mut app = fps_and_replay::relay_app(config()).unwrap();
    set_screen_size(&mut app.registry, [WIDTH as f32, HEIGHT as f32], 1.0);
    let ready = frame(&mut app);
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"));
    write_png(&ready, &dir.join("relay-deploy.png"));

    for code in ["F1", "Escape"] {
        app.invoke(
            "platform.input.simulate",
            serde_json::json!({"events": [{"type": "key", "code": code, "key": code}]}),
        )
        .unwrap();
        frame(&mut app);
        if code == "F1" {
            app.run_fixed(90);
            let mut systems = frame(&mut app);
            for _ in 0..4 {
                systems = frame(&mut app);
            }
            write_png(&systems, &dir.join("relay-systems.png"));
            let stats = app.invoke("render.stats", serde_json::json!({})).unwrap();
            assert!(
                stats["dynamic_meshes"].as_u64().unwrap_or(0) >= 4,
                "{stats}"
            );
            assert!(stats["strand_draws"].as_u64().unwrap_or(0) > 0, "{stats}");
        }
    }

    app.invoke(
        "platform.input.simulate",
        serde_json::json!({
            "events": [{"type": "key", "code": "Enter", "key": "Enter"}]
        }),
    )
    .unwrap();
    frame(&mut app);
    app.run_fixed(20);
    let live = frame(&mut app);
    write_png(&live, &dir.join("relay-play.png"));

    let relay = app.registry.find_singleton("relay").unwrap();
    for _ in 0..6 {
        app.run_fixed(360);
        frame(&mut app);
        if app
            .registry
            .get::<fps_and_replay::RelayStatus>(relay)
            .unwrap()
            .mode
            == fps_and_replay::RelayStatus::REVIEW
        {
            break;
        }
    }
    let review = frame(&mut app);
    write_png(&review, &dir.join("relay-killcam.png"));
    assert_eq!(
        app.registry
            .get::<fps_and_replay::RelayStatus>(relay)
            .unwrap()
            .mode,
        fps_and_replay::RelayStatus::REVIEW,
    );
    assert!(differ(&panel(&ready), &panel(&live)) > 10000);
    assert!(differ(&panel(&live), &panel(&review)) > 10000);
    let stats = app.invoke("render.stats", serde_json::json!({})).unwrap();
    assert!(stats["error"].is_null(), "{stats}");
}
