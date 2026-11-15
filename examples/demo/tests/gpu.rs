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

/// The panel's rectangle: `WIDTH`'s right 348 pixels, the panel and its margin.
fn panel(image: &Image) -> Vec<[u8; 4]> {
    let x0 = image.width - 348;
    (0..image.height)
        .flat_map(|y| (x0..image.width).map(move |x| (x, y)))
        .map(|(x, y)| image.pixel(x, y))
        .collect()
}

#[test]
fn the_panel_draws_in_english_chinese_and_en_xa() {
    if !has_device() {
        return;
    }
    luna::luna_i18n::testing::set_system_languages(&["en-US"]);
    let mut app = luna_demo::app(config());
    set_screen_size(&mut app.registry, [WIDTH as f32, HEIGHT as f32], 1.0);
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"));
    let mut panels = Vec::new();
    for language in ["en", "zh-CN", "en-XA"] {
        luna::luna_i18n::set_language(&mut app.registry, language).unwrap();
        // The switch, the layout in the new language and the glyphs it rasterizes.
        let mut image = frame(&mut app);
        for _ in 0..5 {
            image = frame(&mut app);
        }
        assert_eq!((image.width, image.height), (WIDTH, HEIGHT));
        let path = dir.join(format!("demo-panel-{language}.png"));
        write_png(&image, &path);
        println!("{language}: {}", path.display());
        panels.push(panel(&image));
    }
    // Each language draws other text on the panel.
    let differ = |a: &[[u8; 4]], b: &[[u8; 4]]| a.iter().zip(b).filter(|(p, q)| p != q).count();
    assert!(differ(&panels[0], &panels[1]) > 1000, "English and Chinese");
    assert!(differ(&panels[0], &panels[2]) > 1000, "English and en-XA");
}
