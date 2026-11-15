//! UI frames on real GPUs, read back and compared with golden images (within 2 levels on at
//! most 0.5 % of the pixels) and with probes worked out by hand. Each test runs on wgpu, wgpu with
//! binding arrays and, built with the `vulkan` feature, on Vulkan; without an adapter it prints a
//! skip message. Error logs (Vulkan validation) fail the test that caused them. Set
//! `LUNA_BLESS=1` to rewrite the goldens; a missing golden is written.
#![cfg(not(target_arch = "wasm32"))]

use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard};

use luna_app::{App, ModuleError};
use luna_ecs::Entity;
use luna_renderer::{Backend, Image, RendererConfig, RendererModule, Target};
use luna_ui::draw::*;
use luna_ui::*;

const SIZE: u32 = 64;

static ERRORS: Mutex<Vec<String>> = Mutex::new(Vec::new());

struct ErrorLog;

impl log::Log for ErrorLog {
    fn enabled(&self, metadata: &log::Metadata) -> bool {
        metadata.level() <= log::Level::Error
    }
    fn log(&self, record: &log::Record) {
        if self.enabled(record.metadata()) {
            eprintln!("{}: {}", record.level(), record.args());
            ERRORS.lock().unwrap().push(record.args().to_string());
        }
    }
    fn flush(&self) {}
}

static LOGGER: ErrorLog = ErrorLog;

/// Held by each test: one device at a time, and a passing test that logged errors fails.
struct OneAtATime(#[allow(dead_code)] MutexGuard<'static, ()>);

impl Drop for OneAtATime {
    fn drop(&mut self) {
        let errors = std::mem::take(&mut *ERRORS.lock().unwrap());
        if !std::thread::panicking() {
            assert!(errors.is_empty(), "errors were logged: {errors:#?}");
        }
    }
}

fn one_at_a_time() -> OneAtATime {
    static GPU: Mutex<()> = Mutex::new(());
    let _ = log::set_logger(&LOGGER).map(|()| log::set_max_level(log::LevelFilter::Error));
    let guard = GPU.lock().unwrap_or_else(|e| e.into_inner());
    ERRORS.lock().unwrap().clear();
    OneAtATime(guard)
}

fn backends() -> Vec<Backend> {
    let mut b = vec![Backend::WebGpu, Backend::WebGpuExtended];
    if cfg!(feature = "vulkan") {
        b.push(Backend::Vulkan);
    }
    b
}

/// The renderer drawing `SIZE`² offscreen and the UI module; `None` without a device.
fn app(backend: Backend) -> Option<App> {
    let mut app = App::new();
    let config = RendererConfig {
        target: Target::Offscreen {
            width: SIZE,
            height: SIZE,
        },
        backend,
        ..RendererConfig::default()
    };
    match app.add_module(RendererModule::new(config)) {
        Ok(()) => {}
        Err(ModuleError::Failed(e)) if e.contains("adapter") => {
            println!("skipping {backend:?}: {e}");
            return None;
        }
        Err(e) => panic!("{backend:?}: {e}"),
    }
    // At exposure 0 the frame under the UI is the sky the goldens were drawn over.
    let renderer = app.registry.singleton(luna_renderer::RENDERER);
    app.registry
        .get_mut::<luna_renderer::ExposureSettings>(renderer)
        .unwrap()
        .exposure = 0.0;
    app.add_module(UiModule::default()).unwrap();
    set_screen_size(&mut app.registry, [SIZE as f32; 2], 1.0);
    Some(app)
}

/// A node covering the screen root, drawing `list`.
fn canvas(app: &mut App, list: &DrawList) -> Entity {
    let root = screen_root(&mut app.registry).unwrap();
    let e = spawn(&mut app.registry, "control", Some(root)).unwrap();
    app.registry.get_mut::<UiPlace>(e).unwrap().anchors = [0.0, 0.0, 1.0, 1.0];
    assert!(set_draw(&mut app.registry, e, list));
    e
}

fn frame(app: &mut App) -> Image {
    app.update();
    let r = luna_renderer::renderer_handle(&app.registry).unwrap();
    r.with(|r| r.read_frame()).unwrap().unwrap()
}

/// Draws the list `setup` returns on one node covering the screen, on every backend; each frame
/// is checked against golden `name` and returned for probes.
fn render(name: &str, setup: impl Fn(&mut App) -> DrawList) -> Vec<(Backend, Image)> {
    scene(name, |app| {
        let list = setup(app);
        canvas(app, &list);
    })
}

/// As `render` for a scene `setup` builds itself.
fn scene(name: &str, setup: impl Fn(&mut App)) -> Vec<(Backend, Image)> {
    let _gpu = one_at_a_time();
    let mut frames = vec![];
    for backend in backends() {
        let Some(mut app) = app(backend) else {
            continue;
        };
        setup(&mut app);
        let image = frame(&mut app);
        golden(name, backend, &image);
        frames.push((backend, image));
    }
    frames
}

/// Each channel within `tolerance` levels of `want`.
#[track_caller]
fn near(got: [u8; 4], want: [u8; 3], tolerance: u8, what: &str) {
    assert!(
        got.iter()
            .zip(want)
            .all(|(g, w)| g.abs_diff(w) <= tolerance),
        "{what}: got {got:?}, want {want:?}"
    );
}

fn pixels(width: u32, height: u32, f: impl Fn(u32, u32) -> [u8; 4]) -> Vec<u8> {
    (0..width * height)
        .flat_map(|i| f(i % width, i / width))
        .collect()
}

fn golden_path(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(format!("tests/goldens/{name}.png"))
}

fn golden(name: &str, backend: Backend, image: &Image) {
    let path = golden_path(name);
    if std::env::var_os("LUNA_BLESS").is_some() || !path.exists() {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        image.write_png(&path).unwrap();
        println!("wrote golden {}", path.display());
        return;
    }
    let decoder = png::Decoder::new(std::io::BufReader::new(std::fs::File::open(&path).unwrap()));
    let mut reader = decoder.read_info().unwrap();
    let mut buf = vec![0; reader.output_buffer_size().unwrap()];
    let info = reader.next_frame(&mut buf).unwrap();
    assert_eq!(
        (info.width, info.height),
        (image.width, image.height),
        "{name}"
    );
    let off = buf[..info.buffer_size()]
        .chunks(4)
        .zip(image.rgba.chunks(4))
        .filter(|(a, b)| a.iter().zip(*b).any(|(x, y)| x.abs_diff(*y) > 2))
        .count();
    let allowed = (image.width * image.height) as usize / 200;
    if off > allowed {
        let failed = path.with_extension(format!("{backend:?}.failed.png"));
        image.write_png(&failed).unwrap();
        panic!(
            "{name} on {backend:?}: {off} pixels differ from the golden by more than 2 levels \
             (at most {allowed} may); the frame is in {}",
            failed.display()
        );
    }
}

const RED: [f32; 4] = [1.0, 0.0, 0.0, 1.0];
const GREEN: [f32; 4] = [0.0, 1.0, 0.0, 1.0];
const BLUE: [f32; 4] = [0.0, 0.0, 1.0, 1.0];

#[test]
fn a_filled_rect_covers_exactly_its_pixels() {
    for (backend, image) in render("rect", |_| {
        let mut l = DrawList::new();
        l.rect([8.0, 8.0, 16.0, 24.0], RED, true, -1.0, false);
        l
    }) {
        let sky = image.pixel(0, 0);
        assert_ne!(sky, [255, 0, 0, 255], "{backend:?}");
        assert_eq!(image.pixel(8, 8), [255, 0, 0, 255], "{backend:?}");
        assert_eq!(image.pixel(23, 31), [255, 0, 0, 255], "{backend:?}");
        assert_eq!(image.pixel(24, 31), sky, "{backend:?}: right of the rect");
        assert_eq!(image.pixel(23, 32), sky, "{backend:?}: below the rect");
        assert_eq!(image.pixel(7, 8), sky, "{backend:?}: left of the rect");
    }
}

#[test]
fn ui_over_a_frame_the_temporal_resolve_scaled_up_is_drawn_at_the_targets_size() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // A rect, a hairline and a line of text over the sky, the frame under them drawn at
        // `render_scale` and resolved over time.
        let shot = |render_scale: f32| -> Option<Image> {
            let mut app = app(backend)?;
            let renderer = app.registry.singleton(luna_renderer::RENDERER);
            app.registry
                .get_mut::<luna_renderer::RenderSettings>(renderer)
                .unwrap()
                .render_scale = render_scale;
            app.registry
                .get_mut::<luna_renderer::AntialiasingSettings>(renderer)
                .unwrap()
                .antialiasing = 2;
            let mut l = DrawList::new();
            l.rect([8.0, 32.0, 16.0, 8.0], RED, true, -1.0, false);
            l.line([4.0, 58.5], [60.0, 58.5], BLUE, -1.0, false);
            canvas(&mut app, &l);
            text_label(&mut app, "luna", None, 16.0);
            for _ in 0..4 {
                app.update();
            }
            Some(frame(&mut app))
        };
        let (Some(full), Some(half)) = (shot(1.0), shot(0.5)) else {
            continue;
        };
        assert_eq!((half.width, half.height), (SIZE, SIZE), "{backend:?}");
        let sky = half.pixel(63, 0);
        // The rect ends on its own pixel and the hairline is one row.
        assert_eq!(half.pixel(23, 39), [255, 0, 0, 255], "{backend:?}");
        assert_eq!(half.pixel(24, 39), sky, "{backend:?}: right of the rect");
        assert_eq!(half.pixel(30, 58), [0, 0, 255, 255], "{backend:?}");
        assert_eq!(half.pixel(30, 57), sky, "{backend:?}: above the hairline");
        assert_eq!(half.pixel(30, 59), sky, "{backend:?}: below the hairline");
        assert!(ink(&half, 0, 64) > 200, "{backend:?}: the text is there");
        // A scaled-up frame is under the UI and nothing of the UI was scaled with it.
        let differing = (0..SIZE * SIZE)
            .filter(|i| half.pixel(i % SIZE, i / SIZE) != full.pixel(i % SIZE, i / SIZE))
            .count();
        assert_eq!(
            differing, 0,
            "{backend:?}: the UI is pixel for pixel what it is over a full-size frame"
        );
    }
}

#[test]
fn boxes_round_their_corners_draw_borders_and_circles_are_exact() {
    for (b, image) in render("box", |_| {
        let mut l = DrawList::new();
        // A 28 x 20 box, radius 8, 3-pixel borders, anti-aliased.
        l.rounded_box(
            [2.0, 2.0, 28.0, 20.0],
            [8.0; 4],
            [3.0; 4],
            GREEN,
            BLUE,
            true,
            true,
        );
        l.circle([48.0, 14.0], 10.0, RED, true, -1.0, true);
        l.rect([4.0, 30.0, 20.0, 12.0], RED, false, 2.0, false);
        l.rect([30.0, 30.0, 12.0, 12.0], BLUE, false, -1.0, false);
        l.circle([16.0, 54.0], 7.0, GREEN, false, 2.0, true);
        l.rounded_box(
            [40.0, 44.0, 20.0, 16.0],
            [0.0, 6.0, 0.0, 6.0],
            [0.0; 4],
            BLUE,
            [0.0; 4],
            true,
            false,
        );
        l
    }) {
        let sky = image.pixel(63, 0);
        let what = format!("{b:?}");
        near(
            image.pixel(16, 12),
            [0, 255, 0],
            0,
            &format!("{what}: fill"),
        );
        near(
            image.pixel(16, 3),
            [0, 0, 255],
            0,
            &format!("{what}: top border"),
        );
        assert_eq!(image.pixel(2, 2), sky, "{what}: outside the rounded corner");
        near(
            image.pixel(48, 14),
            [255, 0, 0],
            0,
            &format!("{what}: circle centre"),
        );
        assert_eq!(
            image.pixel(40, 6),
            sky,
            "{what}: outside the circle's box corner"
        );
        // The 2-pixel outline straddles the rect's edge: x 3..5 at the left.
        near(
            image.pixel(3, 36),
            [255, 0, 0],
            0,
            &format!("{what}: outline"),
        );
        near(
            image.pixel(4, 36),
            [255, 0, 0],
            0,
            &format!("{what}: outline"),
        );
        assert_eq!(image.pixel(6, 36), sky, "{what}: inside the outline");
        near(
            image.pixel(30, 36),
            [0, 0, 255],
            0,
            &format!("{what}: one-pixel outline"),
        );
        assert_eq!(
            image.pixel(31, 36),
            sky,
            "{what}: inside the one-pixel outline"
        );
        assert_eq!(image.pixel(16, 54), sky, "{what}: the ring's hole");
        near(
            image.pixel(16, 47),
            [0, 255, 0],
            0,
            &format!("{what}: the ring"),
        );
        assert_eq!(image.pixel(59, 44), sky, "{what}: the cut top-right corner");
        near(
            image.pixel(40, 44),
            [0, 0, 255],
            0,
            &format!("{what}: the square top-left corner"),
        );
    }
}

#[test]
fn a_shadow_fades_from_its_colour_to_nothing_over_its_size() {
    for (b, image) in render("shadow", |_| {
        let mut l = DrawList::new();
        l.shadow(
            [16.0, 16.0, 32.0, 32.0],
            [4.0; 4],
            [0.0, 0.0, 0.0, 1.0],
            8.0,
        );
        l.rect([16.0, 16.0, 32.0, 32.0], [1.0; 4], true, -1.0, false);
        l
    }) {
        let sky = image.pixel(0, 0);
        let what = format!("{b:?}");
        near(image.pixel(32, 32), [255, 255, 255], 0, &what);
        // Pixel centre 3.5 below the box: the black shadow at 1 - 3.5 / 8 over the sky.
        let want = [0, 1, 2].map(|c| (f32::from(sky[c]) * 3.5 / 8.0).round() as u8);
        near(image.pixel(32, 51), want, 2, &format!("{what}: fading"));
        assert_eq!(image.pixel(32, 58), sky, "{what}: past the shadow");
    }
}

#[test]
fn lines_have_their_width_dashes_gaps_and_thin_lines_one_pixel() {
    for (b, image) in render("line", |_| {
        let mut l = DrawList::new();
        l.line([4.0, 8.0], [60.0, 8.0], RED, 4.0, false);
        l.line([4.0, 20.0], [60.0, 50.0], GREEN, 3.0, true);
        l.line([4.0, 58.5], [60.0, 58.5], BLUE, -1.0, false);
        l.dashed_line([4.0, 30.0], [40.0, 30.0], RED, 2.0, 4.0, false, false);
        l
    }) {
        let sky = image.pixel(63, 0);
        let what = format!("{b:?}");
        for y in 6..10 {
            near(
                image.pixel(30, y),
                [255, 0, 0],
                0,
                &format!("{what}: row {y}"),
            );
        }
        assert_eq!(image.pixel(30, 5), sky, "{what}");
        assert_eq!(image.pixel(30, 10), sky, "{what}");
        assert_eq!(image.pixel(3, 8), sky, "{what}: butt cap");
        near(
            image.pixel(30, 58),
            [0, 0, 255],
            0,
            &format!("{what}: thin line"),
        );
        assert_eq!(image.pixel(30, 57), sky, "{what}: thin line is one pixel");
        assert_eq!(image.pixel(30, 59), sky, "{what}: thin line is one pixel");
        // Dashes of 4 from x = 4: 4..8 drawn, 8..12 gap, 12..16 drawn.
        near(image.pixel(6, 30), [255, 0, 0], 0, &format!("{what}: dash"));
        assert_eq!(image.pixel(10, 30), sky, "{what}: gap");
        near(
            image.pixel(14, 30),
            [255, 0, 0],
            0,
            &format!("{what}: dash"),
        );
    }
}

#[test]
fn polylines_arcs_and_polygons_are_tessellated_triangles() {
    for (b, image) in render("triangles", |_| {
        let mut l = DrawList::new();
        l.polyline(
            &[[4.0, 4.0], [20.0, 20.0], [36.0, 4.0], [52.0, 20.0]],
            &[RED],
            4.0,
            true,
        );
        l.arc(
            [16.0, 44.0],
            12.0,
            0.0,
            std::f32::consts::PI,
            16,
            GREEN,
            3.0,
            false,
        );
        // An L, and a triangle with a colour per corner.
        l.polygon(
            &[
                [36.0, 28.0],
                [60.0, 28.0],
                [60.0, 34.0],
                [42.0, 34.0],
                [42.0, 60.0],
                [36.0, 60.0],
            ],
            &[BLUE],
            &[],
            None,
        );
        l.polygon(
            &[[48.0, 40.0], [62.0, 62.0], [48.0, 62.0]],
            &[RED, GREEN, BLUE],
            &[],
            None,
        );
        l
    }) {
        let sky = image.pixel(63, 0);
        let what = format!("{b:?}");
        near(
            image.pixel(20, 18),
            [255, 0, 0],
            0,
            &format!("{what}: polyline joint"),
        );
        near(
            image.pixel(16, 56),
            [0, 255, 0],
            0,
            &format!("{what}: bottom of the arc"),
        );
        assert_eq!(image.pixel(16, 44), sky, "{what}: the arc's centre");
        near(
            image.pixel(50, 30),
            [0, 0, 255],
            0,
            &format!("{what}: the L's arm"),
        );
        near(
            image.pixel(38, 50),
            [0, 0, 255],
            0,
            &format!("{what}: the L's leg"),
        );
        assert_eq!(image.pixel(45, 38), sky, "{what}: inside the L's corner");
        let corner = image.pixel(49, 60);
        assert!(
            corner[2] > corner[0] && corner[2] > corner[1],
            "{what}: {corner:?}"
        );
    }
}

/// A 4 x 4 image of four 2 x 2 quadrants: red, green / blue, white.
fn quadrants(app: &mut App) -> Entity {
    let rgba = pixels(4, 4, |x, y| match (x / 2, y / 2) {
        (0, 0) => [255, 0, 0, 255],
        (1, 0) => [0, 255, 0, 255],
        (0, 1) => [0, 0, 255, 255],
        _ => [255, 255, 255, 255],
    });
    spawn_texture(&mut app.registry, 4, 4, rgba)
}

#[test]
fn images_scale_tile_and_flip_with_nearest_filtering() {
    for (b, image) in scene("image", |app| {
        let t = quadrants(app);
        let mut l = DrawList::new();
        l.texture_rect(t, [0.0, 0.0, 16.0, 16.0], false, [1.0; 4], false);
        l.texture_rect(t, [16.0, 0.0, 16.0, 16.0], true, [1.0; 4], false);
        l.texture_rect(t, [48.0, 0.0, -16.0, 16.0], false, [1.0; 4], false);
        l.texture_rect_region(
            t,
            [0.0, 20.0, 16.0, 16.0],
            [2.0, 2.0, 2.0, 2.0],
            [1.0; 4],
            false,
            false,
        );
        l.texture(t, [20.0, 20.0], [1.0, 1.0, 1.0, 0.5]);
        l.texture_rect(t, [32.0, 20.0, 16.0, 16.0], false, [1.0; 4], true);
        let e = canvas(app, &l);
        app.registry.get_mut::<UiCanvas>(e).unwrap().texture_filter = FILTER_NEAREST;
        // Linear filtering blends the quadrants across the middle.
        let mut l = DrawList::new();
        l.texture_rect(t, [0.0, 40.0, 24.0, 24.0], false, [1.0; 4], false);
        canvas(app, &l);
    }) {
        let what = format!("{b:?}");
        near(
            image.pixel(3, 3),
            [255, 0, 0],
            0,
            &format!("{what}: scaled"),
        );
        near(
            image.pixel(12, 3),
            [0, 255, 0],
            0,
            &format!("{what}: scaled"),
        );
        near(
            image.pixel(12, 12),
            [255, 255, 255],
            0,
            &format!("{what}: scaled"),
        );
        // Tiled at texel size: a 4-pixel repeat.
        near(
            image.pixel(16 + 1, 1),
            [255, 0, 0],
            0,
            &format!("{what}: tile"),
        );
        near(
            image.pixel(16 + 5, 1),
            [255, 0, 0],
            0,
            &format!("{what}: tile repeats"),
        );
        near(
            image.pixel(16 + 3, 1),
            [0, 255, 0],
            0,
            &format!("{what}: tile"),
        );
        near(
            image.pixel(35, 3),
            [0, 255, 0],
            0,
            &format!("{what}: flipped"),
        );
        near(
            image.pixel(5, 25),
            [255, 255, 255],
            0,
            &format!("{what}: region"),
        );
        let faint = image.pixel(20, 20);
        assert!(
            faint[0] > 100 && faint[0] < 220,
            "{what}: half alpha red {faint:?}"
        );
        near(
            image.pixel(44, 22),
            [0, 0, 255],
            0,
            &format!("{what}: transposed"),
        );
        let middle = image.pixel(11, 51);
        assert!(
            middle[0] > 40 && middle[1] > 40,
            "{what}: filtered {middle:?}"
        );
    }
}

#[test]
fn an_image_that_is_a_material_texture_is_drawn_from_the_renderers_texels() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        let Some(mut app) = app(backend) else {
            continue;
        };
        // The quadrants as a material texture that is a UI texture too, with no pixels of the
        // UI's own: the bindless path samples the renderer's copy, the portable path a copy of
        // its texels.
        let rgba = pixels(4, 4, |x, y| match (x / 2, y / 2) {
            (0, 0) => [255, 0, 0, 255],
            (1, 0) => [0, 255, 0, 255],
            (0, 1) => [0, 0, 255, 255],
            _ => [255, 255, 255, 255],
        });
        let t = luna_renderer::spawn_texture(&mut app.registry, 4, 4, rgba);
        app.registry.insert(
            t,
            (UiTexture {
                width: 4,
                height: 4,
            },),
        );
        let mut l = DrawList::new();
        l.texture_rect(t, [0.0, 0.0, 16.0, 16.0], false, [1.0; 4], false);
        let e = canvas(&mut app, &l);
        app.registry.get_mut::<UiCanvas>(e).unwrap().texture_filter = FILTER_NEAREST;
        let image = frame(&mut app);
        let what = format!("{backend:?}");
        near(image.pixel(3, 3), [255, 0, 0], 0, &what);
        near(image.pixel(12, 3), [0, 255, 0], 0, &what);
        near(image.pixel(3, 12), [0, 0, 255], 0, &what);
        near(image.pixel(12, 12), [255, 255, 255], 0, &what);
        let stats = app.invoke("render.stats", serde_json::json!({})).unwrap();
        let shared = backend != Backend::WebGpu;
        assert_eq!(stats["texture_uploads"], shared as u64, "{what}: {stats}");
    }
}

#[test]
fn a_rich_text_image_is_drawn_from_the_imported_textures_texels() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        let Some(mut app) = app(backend) else {
            continue;
        };
        let what = format!("{backend:?}");
        let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("gpu-rich-{what}"));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        // A 16 x 16 opaque green PNG.
        let mut file = Vec::new();
        let mut encoder = png::Encoder::new(&mut file, 16, 16);
        encoder.set_color(png::ColorType::Rgb);
        let mut writer = encoder.write_header().unwrap();
        writer.write_image_data(&[0, 255, 0].repeat(256)).unwrap();
        writer.finish().unwrap();
        std::fs::write(root.join("green.png"), file).unwrap();
        app.add_module(luna_scene::SceneModule).unwrap();
        let assets = luna_scene::AssetsModule::new(root.to_str().unwrap());
        app.add_module(assets).unwrap();
        app.add_module(luna_renderer::RenderImportModule).unwrap();
        let path = serde_json::json!({ "path": "green.png" });
        app.invoke("asset.import", path).unwrap();

        let screen = screen_root(&mut app.registry).unwrap();
        let label = spawn(&mut app.registry, "rich_text_label", Some(screen)).unwrap();
        app.registry.get_mut::<UiRichText>(label).unwrap().bbcode = true;
        set_size(&mut app.registry, label, [SIZE as f32; 2], false).unwrap();
        text::set_text(&mut app.registry, label, "[img]green.png[/img]");
        app.update();
        let image = frame(&mut app);
        let d = luna_renderer::UiDrawData::read(&app.registry, screen);
        let image_kind = luna_renderer::PrimKind::Image as u32;
        let drawn: Vec<_> = (d.prims.iter())
            .filter(|p| p.kind_flags & 0xff == image_kind)
            .collect();
        assert_eq!(drawn.len(), 1, "{what}");
        let [x, y, w, h] = drawn[0].rect;
        assert_eq!([w, h], [16.0, 16.0], "{what}");
        let centre = ((x + w / 2.0) as u32, (y + h / 2.0) as u32);
        near(image.pixel(centre.0, centre.1), [0, 255, 0], 0, &what);
        // The bindless paths sample the renderer's copy; the portable path uploads the UI's own
        // from the texture's texels.
        let stats = app.invoke("render.stats", serde_json::json!({})).unwrap();
        let shared = backend != Backend::WebGpu;
        assert_eq!(stats["texture_uploads"], shared as u64, "{what}: {stats}");
    }
}

#[test]
fn nine_patches_keep_their_margins_and_can_leave_the_centre_out() {
    for (b, image) in scene("nine_patch", |app| {
        // 6 x 6: 2-texel red margins around a green centre.
        let rgba = pixels(6, 6, |x, y| {
            if (2..4).contains(&x) && (2..4).contains(&y) {
                [0, 255, 0, 255]
            } else {
                [255, 0, 0, 255]
            }
        });
        let t = spawn_texture(&mut app.registry, 6, 6, rgba);
        let mut l = DrawList::new();
        let axis = [AxisMode::Stretch; 2];
        l.nine_patch(
            t,
            [4.0, 4.0, 40.0, 24.0],
            [0.0, 0.0, 6.0, 6.0],
            [2.0; 4],
            [1.0; 4],
            axis,
            true,
        );
        l.nine_patch(
            t,
            [4.0, 34.0, 40.0, 24.0],
            [0.0, 0.0, 6.0, 6.0],
            [2.0; 4],
            [1.0; 4],
            axis,
            false,
        );
        let e = canvas(app, &l);
        app.registry.get_mut::<UiCanvas>(e).unwrap().texture_filter = FILTER_NEAREST;
    }) {
        let sky = image.pixel(63, 63);
        let what = format!("{b:?}");
        near(
            image.pixel(4, 4),
            [255, 0, 0],
            0,
            &format!("{what}: corner"),
        );
        near(
            image.pixel(5, 16),
            [255, 0, 0],
            0,
            &format!("{what}: left margin"),
        );
        near(
            image.pixel(6, 16),
            [0, 255, 0],
            0,
            &format!("{what}: stretched centre"),
        );
        near(
            image.pixel(41, 16),
            [0, 255, 0],
            0,
            &format!("{what}: stretched centre"),
        );
        near(
            image.pixel(42, 16),
            [255, 0, 0],
            0,
            &format!("{what}: right margin"),
        );
        assert_eq!(image.pixel(24, 46), sky, "{what}: no centre");
        near(
            image.pixel(24, 34),
            [255, 0, 0],
            0,
            &format!("{what}: top margin kept"),
        );
    }
}

#[test]
fn glyphs_draw_grey_coverage_tinted_msdf_edges_and_subpixel_coverage() {
    for (b, image) in scene("glyphs", |app| {
        // Grey: a 2-pixel cross of full coverage on a transparent 8 x 8 tile.
        let gray = pixels(8, 8, |x, y| {
            let on = (3..5).contains(&x) || (3..5).contains(&y);
            [255, 255, 255, if on { 255 } else { 0 }]
        });
        let gray = spawn_texture(&mut app.registry, 8, 8, gray);
        // MSDF of a disc of radius 12 texels at the centre of 32 x 32, range 4.
        let msdf = pixels(32, 32, |x, y| {
            let (dx, dy) = (x as f32 + 0.5 - 16.0, y as f32 + 0.5 - 16.0);
            let d = 12.0 - (dx * dx + dy * dy).sqrt();
            let v = ((0.5 + d / 4.0).clamp(0.0, 1.0) * 255.0).round() as u8;
            [v, v, v, v]
        });
        let msdf = spawn_texture(&mut app.registry, 32, 32, msdf);
        // Subpixel: full coverage on the left half, red-only coverage in column 4.
        let lcd = pixels(8, 8, |x, _| match x {
            0..4 => [255, 255, 255, 255],
            4 => [255, 0, 0, 255],
            _ => [0, 0, 0, 0],
        });
        let lcd = spawn_texture(&mut app.registry, 8, 8, lcd);
        let mut l = DrawList::new();
        let src8 = [0.0, 0.0, 8.0, 8.0];
        l.glyph(gray, [0.0, 0.0, 16.0, 16.0], src8, GREEN);
        let src32 = [0.0, 0.0, 32.0, 32.0];
        l.msdf_texture_rect_region(msdf, [20.0, 0.0, 32.0, 32.0], src32, RED, 0.0, 4.0, 1.0);
        l.lcd_texture_rect_region(lcd, [0.0, 40.0, 8.0, 8.0], src8, BLUE);
        let e = canvas(app, &l);
        app.registry.get_mut::<UiCanvas>(e).unwrap().texture_filter = FILTER_NEAREST;
    }) {
        let sky = image.pixel(63, 63);
        let what = format!("{b:?}");
        near(
            image.pixel(7, 2),
            [0, 255, 0],
            0,
            &format!("{what}: glyph stem"),
        );
        assert_eq!(image.pixel(2, 2), sky, "{what}: outside the glyph");
        near(
            image.pixel(36, 16),
            [255, 0, 0],
            0,
            &format!("{what}: msdf inside"),
        );
        assert_eq!(image.pixel(21, 1), sky, "{what}: msdf outside");
        let blended = (0..32)
            .flat_map(|y| (20..52).map(move |x| (x, y)))
            .filter(|&(x, y)| ![sky, [255, 0, 0, 255]].contains(&image.pixel(x, y)))
            .count();
        assert!(
            (20..200).contains(&blended),
            "{what}: msdf edge pixels {blended}"
        );
        near(
            image.pixel(1, 41),
            [0, 0, 255],
            0,
            &format!("{what}: lcd full coverage"),
        );
        assert_eq!(image.pixel(6, 41), sky, "{what}: lcd outside");
        // Red-only coverage: red takes the text colour's 0, green and blue keep the sky.
        near(
            image.pixel(4, 41),
            [0, sky[1], sky[2]],
            0,
            &format!("{what}: subpixel"),
        );
    }
}

#[test]
fn gradients_run_linear_radial_and_around_a_centre() {
    for (b, image) in render("gradient", |_| {
        let (white, black) = ([1.0; 4], [0.0, 0.0, 0.0, 1.0]);
        let mut l = DrawList::new();
        l.gradient(
            Gradient::Linear,
            [0.0, 0.0, 64.0, 16.0],
            [0.0, 0.0, 64.0, 0.0],
            RED,
            BLUE,
        );
        l.gradient(
            Gradient::Radial,
            [0.0, 20.0, 32.0, 32.0],
            [16.0, 36.0, 16.0, 0.0],
            white,
            black,
        );
        l.gradient(
            Gradient::Conic,
            [32.0, 20.0, 32.0, 32.0],
            [48.0, 36.0, 0.0, 0.0],
            RED,
            GREEN,
        );
        l
    }) {
        let what = format!("{b:?}");
        near(
            image.pixel(0, 8),
            [254, 0, 2],
            3,
            &format!("{what}: linear start"),
        );
        near(
            image.pixel(63, 8),
            [2, 0, 254],
            3,
            &format!("{what}: linear end"),
        );
        near(
            image.pixel(31, 8),
            [129, 0, 126],
            3,
            &format!("{what}: linear middle"),
        );
        // The pixel centre is 0.71 from the centre: t = 0.044.
        near(
            image.pixel(16, 36),
            [244, 244, 244],
            3,
            &format!("{what}: radial centre"),
        );
        near(
            image.pixel(0, 36),
            [0, 0, 0],
            12,
            &format!("{what}: radial rim"),
        );
        let right = image.pixel(62, 36);
        assert!(right[0] > 240, "{what}: conic starts at angle 0 {right:?}");
        let above = image.pixel(48, 22);
        assert!(
            above[1] > above[0],
            "{what}: three quarters round {above:?}"
        );
    }
}

#[test]
fn a_rotated_clip_clips_exactly_not_to_its_bounding_box() {
    for (b, image) in scene("clip", |app| {
        let root = screen_root(&mut app.registry).unwrap();
        let clip = spawn(&mut app.registry, "control", Some(root)).unwrap();
        app.registry.get_mut::<UiPlace>(clip).unwrap().offsets = [22.0, 22.0, 42.0, 42.0];
        app.registry
            .get_mut::<UiCanvas>(clip)
            .unwrap()
            .clip_contents = true;
        app.registry.insert(
            clip,
            (UiTransform {
                rotation: std::f32::consts::FRAC_PI_4,
                pivot_ratio: [0.5; 2],
                ..UiTransform::default()
            },),
        );
        let child = spawn(&mut app.registry, "control", Some(clip)).unwrap();
        let mut l = DrawList::new();
        l.rect([-40.0, -40.0, 100.0, 100.0], RED, true, -1.0, false);
        set_draw(&mut app.registry, child, &l);
    }) {
        let sky = image.pixel(0, 0);
        let what = format!("{b:?}");
        near(
            image.pixel(32, 32),
            [255, 0, 0],
            0,
            &format!("{what}: centre"),
        );
        near(
            image.pixel(44, 31),
            [255, 0, 0],
            0,
            &format!("{what}: inside the diamond's tip"),
        );
        assert_eq!(
            image.pixel(41, 23),
            sky,
            "{what}: in the bounding box, outside the diamond"
        );
        assert_eq!(image.pixel(48, 32), sky, "{what}: past the tip");
    }
}

#[test]
fn blend_modes_combine_with_what_is_below_in_encoded_space() {
    let modes = [
        BLEND_MIX,
        BLEND_ADD,
        BLEND_SUB,
        BLEND_MUL,
        BLEND_DISABLED,
        BLEND_PREMULT_ALPHA,
    ];
    for (b, image) in scene("blend", |app| {
        let mut l = DrawList::new();
        l.rect(
            [0.0, 0.0, 64.0, 64.0],
            [0.5, 0.5, 0.5, 1.0],
            true,
            -1.0,
            false,
        );
        canvas(app, &l);
        // Premultiplied (1, 0.25, 0) at half alpha.
        let pma = spawn_texture(&mut app.registry, 1, 1, vec![128, 32, 0, 128]);
        for (i, mode) in modes.into_iter().enumerate() {
            let material = app.registry.spawn((UiMaterial { blend: mode },));
            let mut l = DrawList::new();
            let rect = [i as f32 * 10.0, 0.0, 10.0, 64.0];
            if mode == BLEND_PREMULT_ALPHA {
                l.texture_rect(pma, rect, false, [1.0; 4], false);
            } else {
                l.rect(rect, [1.0, 0.25, 0.0, 0.5], true, -1.0, false);
            }
            let e = canvas(app, &l);
            app.registry.get_mut::<UiCanvas>(e).unwrap().material = Some(material);
        }
    }) {
        let what = format!("{b:?}");
        let at = |i: u32| image.pixel(i * 10 + 5, 32);
        near(at(0), [191, 96, 64], 1, &format!("{what}: mix"));
        near(at(1), [255, 159, 128], 1, &format!("{what}: add"));
        near(at(2), [0, 96, 128], 1, &format!("{what}: subtract"));
        near(at(3), [128, 80, 64], 1, &format!("{what}: multiply"));
        near(at(4), [255, 64, 0], 1, &format!("{what}: disabled"));
        near(
            at(5),
            [191, 96, 64],
            1,
            &format!("{what}: premultiplied texture"),
        );
    }
}

#[test]
fn custom_materials_recolour_their_nodes_and_one_that_does_not_compile_draws_the_default() {
    let columns = [
        (
            BLEND_MIX,
            "return vec4f(f.uv.x, f.uv.y, 0.0, 1.0) * f.color.a;",
        ),
        (BLEND_MIX, "return f.colour;"),
        (
            BLEND_ADD,
            "return vec4f(0.2 * f.color.a, 0.0, 0.0, f.color.a);",
        ),
    ];
    for (b, image) in scene("material", |app| {
        let mut l = DrawList::new();
        l.rect(
            [0.0, 0.0, 64.0, 64.0],
            [0.5, 0.5, 0.5, 1.0],
            true,
            -1.0,
            false,
        );
        canvas(app, &l);
        for (i, (blend, body)) in columns.into_iter().enumerate() {
            let material = app.registry.spawn((UiMaterial { blend },));
            assert!(set_wgsl(&mut app.registry, material, body));
            let mut l = DrawList::new();
            let rect = [i as f32 * 20.0, 0.0, 20.0, 64.0];
            l.rect(rect, [0.2, 0.4, 0.6, 1.0], true, -1.0, false);
            let e = canvas(app, &l);
            app.registry.get_mut::<UiCanvas>(e).unwrap().material = Some(material);
        }
    }) {
        let what = format!("{b:?}");
        // uv (5.5 / 20, 16.5 / 64)
        near(image.pixel(5, 16), [70, 66, 0], 1, &format!("{what}: uv"));
        near(
            image.pixel(25, 16),
            [51, 102, 153],
            1,
            &format!("{what}: default"),
        );
        near(
            image.pixel(45, 16),
            [179, 128, 128],
            1,
            &format!("{what}: added"),
        );
    }
}

#[test]
fn custom_transforms_and_node_transforms_move_the_drawing() {
    for (b, image) in scene("transform", |app| {
        let mut l = DrawList::new();
        l.set_transform_parts([32.0, 32.0], std::f32::consts::FRAC_PI_4, [1.0, 1.0]);
        l.rect([-8.0, -8.0, 16.0, 16.0], RED, true, -1.0, true);
        l.set_transform([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);
        l.rect([0.0, 0.0, 8.0, 8.0], GREEN, true, -1.0, false);
        canvas(app, &l);
        let root = screen_root(&mut app.registry).unwrap();
        let e = spawn(&mut app.registry, "control", Some(root)).unwrap();
        app.registry.get_mut::<UiPlace>(e).unwrap().offsets = [48.0, 48.0, 56.0, 56.0];
        app.registry.insert(
            e,
            (UiTransform {
                scale: [2.0, 2.0],
                ..UiTransform::default()
            },),
        );
        let mut l = DrawList::new();
        l.rect([0.0, 0.0, 8.0, 8.0], BLUE, true, -1.0, false);
        set_draw(&mut app.registry, e, &l);
    }) {
        let sky = image.pixel(63, 0);
        let what = format!("{b:?}");
        near(
            image.pixel(32, 23),
            [255, 0, 0],
            0,
            &format!("{what}: rotated corner up"),
        );
        assert_eq!(
            image.pixel(24, 24),
            sky,
            "{what}: the unrotated corner is empty"
        );
        near(
            image.pixel(2, 2),
            [0, 255, 0],
            0,
            &format!("{what}: back in the node's space"),
        );
        near(
            image.pixel(62, 62),
            [0, 0, 255],
            0,
            &format!("{what}: scaled node"),
        );
    }
}

// ---- style boxes ----

#[path = "support/godot_flat.rs"]
mod godot_flat;

use luna_ui::style::*;

/// Draws style box `b` over `rect` on one node covering the screen.
fn style_scene(name: &str, b: impl luna_ecs::Component, rect: [f32; 4]) -> Vec<(Backend, Image)> {
    scene(name, |app| {
        let e = app.registry.spawn((b,));
        let mut l = DrawList::new();
        l.style_box(e, rect);
        canvas(app, &l);
    })
}

/// The image at `p` (pixels), interpolating between pixel centres.
fn bilinear(image: &Image, p: [f32; 2], channel: usize) -> f32 {
    let (u, v) = (p[0] - 0.5, p[1] - 0.5);
    let (i, j) = (u.floor(), v.floor());
    let at = |x: f32, y: f32| {
        let x = x.clamp(0.0, image.width as f32 - 1.0) as u32;
        let y = y.clamp(0.0, image.height as f32 - 1.0) as u32;
        f32::from(image.pixel(x, y)[channel])
    };
    let (fx, fy) = (u - i, v - j);
    let top = at(i, j) * (1.0 - fx) + at(i + 1.0, j) * fx;
    let bottom = at(i, j + 1.0) * (1.0 - fx) + at(i + 1.0, j + 1.0) * fx;
    top * (1.0 - fy) + bottom * fy
}

/// Where along `dir` from `p` the image crosses halfway between what it shows `reach` before
/// and `reach` after `p`, in the channel that changes most.
fn crossing(image: &Image, p: [f32; 2], dir: [f32; 2], reach: f32) -> f32 {
    let at = |s: f32, c: usize| bilinear(image, [p[0] + dir[0] * s, p[1] + dir[1] * s], c);
    let c = (0..3)
        .max_by(|&a, &b| {
            let d = |c| (at(reach, c) - at(-reach, c)).abs();
            d(a).total_cmp(&d(b))
        })
        .unwrap();
    let (from, to) = (at(-reach, c), at(reach, c));
    assert!((to - from).abs() > 64.0, "no edge near {p:?}");
    let half = (from + to) / 2.0;
    let steps = (reach * 200.0) as i32;
    let mut last = -reach;
    for k in -steps..=steps {
        let s = k as f32 / 200.0;
        if (at(s, c) - half) * (from - half) <= 0.0 {
            return (last + s) / 2.0;
        }
        last = s;
    }
    f32::INFINITY
}

/// Checks that the frame's edges lie where Godot's rings named in `edges` put them: the middle
/// of each ring (its smoothed edge, or the half-faded line of a shadow) within 0.5 px.
fn edges_match_godot(name: &str, b: UiStyleBoxFlat, rect: [f32; 4], edges: &[(&str, f32)]) {
    let rings = godot_flat::draw(&b, rect, b.aa_size);
    for (backend, image) in style_scene(name, b, rect) {
        for &(ring, reach) in edges {
            let r = rings.iter().find(|r| r.name == ring).unwrap();
            let points = godot_flat::middle(r, 0.5);
            assert!(
                points.len() > 8,
                "{name}: {ring} has {} points",
                points.len()
            );
            let worst = points
                .iter()
                .map(|&(p, n)| (crossing(&image, p, n, reach), p))
                .max_by(|a, b| a.0.abs().total_cmp(&b.0.abs()))
                .unwrap();
            assert!(
                worst.0.abs() <= 0.5,
                "{name} on {backend:?}: {ring} is {} px off at {:?}",
                worst.0,
                worst.1
            );
        }
    }
}

fn flat() -> UiStyleBoxFlat {
    UiStyleBoxFlat {
        bg_color: GREEN,
        border_color: RED,
        ..UiStyleBoxFlat::default()
    }
}

#[test]
fn flat_boxes_round_each_corner_on_godot_s_arcs_inside_and_out() {
    let b = UiStyleBoxFlat {
        corner_radii: [16, 8, 20, 0],
        border_widths: [4; 4],
        expand_margins: [2.0, 1.0, 0.0, 3.0],
        ..flat()
    };
    edges_match_godot(
        "style_flat_round",
        b,
        [10.0, 9.0, 46.0, 38.0],
        &[("border_outer_edge", 2.0), ("border_inner_edge", 2.0)],
    );
}

#[test]
fn flat_boxes_cut_corner_arcs_into_corner_detail_chords() {
    let b = UiStyleBoxFlat {
        corner_radii: [26; 4],
        corner_detail: 2,
        ..flat()
    };
    edges_match_godot(
        "style_flat_detail",
        b,
        [6.0, 6.0, 52.0, 52.0],
        &[("fill_edge", 2.0)],
    );
}

#[test]
fn flat_boxes_squeeze_inner_corners_into_ellipses_under_thick_borders() {
    let b = UiStyleBoxFlat {
        corner_radii: [18; 4],
        border_widths: [4, 14, 4, 4],
        corner_detail: 6,
        ..flat()
    };
    edges_match_godot(
        "style_flat_thick",
        b,
        [6.0, 6.0, 52.0, 44.0],
        &[("border_outer_edge", 2.0), ("border_inner_edge", 2.0)],
    );
}

#[test]
fn flat_boxes_skew_about_their_centre() {
    let b = UiStyleBoxFlat {
        corner_radii: [8; 4],
        border_widths: [4; 4],
        skew: [0.3, 0.1],
        ..flat()
    };
    edges_match_godot(
        "style_flat_skew",
        b,
        [12.0, 10.0, 40.0, 40.0],
        &[("border_outer_edge", 2.0), ("border_inner_edge", 2.0)],
    );
}

#[test]
fn flat_box_shadows_fade_linearly_over_their_size_from_the_offset_box() {
    let b = UiStyleBoxFlat {
        corner_radii: [6, 0, 6, 0],
        shadow_size: 8,
        shadow_offset: [3.0, 4.0],
        shadow_color: BLUE,
        draw_center: false,
        ..flat()
    };
    edges_match_godot(
        "style_flat_shadow",
        b,
        [14.0, 12.0, 30.0, 30.0],
        &[("shadow", 3.0)],
    );
}

#[test]
fn sharp_flat_boxes_cover_exact_pixels_and_blended_borders_shade_inwards() {
    for (backend, image) in scene("style_flat_sharp", |app| {
        let sharp = app.registry.spawn((UiStyleBoxFlat {
            border_widths: [3, 0, 5, 2],
            ..flat()
        },));
        let blended = app.registry.spawn((UiStyleBoxFlat {
            border_widths: [8; 4],
            corner_radii: [6; 4],
            border_blend: true,
            ..flat()
        },));
        let mut l = DrawList::new();
        l.style_box(sharp, [4.0, 4.0, 24.0, 16.0]);
        l.style_box(blended, [30.0, 30.0, 32.0, 32.0]);
        canvas(app, &l);
    }) {
        let sky = image.pixel(0, 0);
        let what = format!("{backend:?}");
        near(
            image.pixel(4, 10),
            [255, 0, 0],
            0,
            &format!("{what}: left border"),
        );
        near(
            image.pixel(7, 10),
            [0, 255, 0],
            0,
            &format!("{what}: centre"),
        );
        near(
            image.pixel(7, 4),
            [0, 255, 0],
            0,
            &format!("{what}: no top border"),
        );
        near(
            image.pixel(23, 10),
            [255, 0, 0],
            0,
            &format!("{what}: right border"),
        );
        near(
            image.pixel(22, 10),
            [0, 255, 0],
            0,
            &format!("{what}: inside the right border"),
        );
        near(
            image.pixel(10, 18),
            [255, 0, 0],
            0,
            &format!("{what}: bottom border"),
        );
        assert_eq!(image.pixel(3, 10), sky, "{what}: left of the box");
        assert_eq!(image.pixel(10, 20), sky, "{what}: below the box");
        // Halfway across the blended border (x 30..38): half the centre's green, half red.
        near(
            image.pixel(34, 46),
            [128, 128, 0],
            12,
            &format!("{what}: blended border"),
        );
        near(
            image.pixel(46, 46),
            [0, 255, 0],
            0,
            &format!("{what}: blended centre"),
        );
    }
}

#[test]
fn line_and_texture_boxes_draw_a_bar_and_a_nine_patch() {
    for (backend, image) in scene("style_line_texture", |app| {
        let line = app.registry.spawn((UiStyleBoxLine {
            color: BLUE,
            thickness: 2,
            ..UiStyleBoxLine::default()
        },));
        // 4 x 4: a red frame one texel wide round a green centre.
        let rgba = pixels(4, 4, |x, y| {
            if (1..3).contains(&x) && (1..3).contains(&y) {
                [0, 255, 0, 255]
            } else {
                [255, 0, 0, 255]
            }
        });
        let tex = spawn_texture(&mut app.registry, 4, 4, rgba);
        let nine = app.registry.spawn((UiStyleBoxTexture {
            texture: Some(tex),
            texture_margins: [1.0; 4],
            expand_margins: [2.0; 4],
            ..UiStyleBoxTexture::default()
        },));
        let mut l = DrawList::new();
        l.style_box(line, [10.0, 8.0, 40.0, 10.0]);
        l.style_box(nine, [12.0, 28.0, 36.0, 24.0]);
        canvas(app, &l);
    }) {
        let sky = image.pixel(0, 0);
        let what = format!("{backend:?}");
        near(
            image.pixel(9, 8),
            [0, 0, 255],
            0,
            &format!("{what}: line grown left"),
        );
        near(
            image.pixel(50, 9),
            [0, 0, 255],
            0,
            &format!("{what}: line grown right"),
        );
        assert_eq!(image.pixel(8, 8), sky, "{what}: past the line's start");
        assert_eq!(image.pixel(30, 10), sky, "{what}: below the line");
        // The nine-patch spans 10..50 x 26..54: its one-texel frame, then the stretched centre.
        near(
            image.pixel(10, 40),
            [255, 0, 0],
            0,
            &format!("{what}: frame"),
        );
        near(
            image.pixel(30, 26),
            [255, 0, 0],
            0,
            &format!("{what}: frame"),
        );
        near(
            image.pixel(30, 40),
            [0, 255, 0],
            0,
            &format!("{what}: centre"),
        );
        assert_eq!(
            image.pixel(9, 40),
            sky,
            "{what}: left of the expanded patch"
        );
    }
}

macro_rules! test_font {
    ($name:literal) => {
        include_bytes!(concat!("../../luna-text/tests/fonts/", $name)).to_vec()
    };
}

/// A white label covering the screen, in `font` (none: the default font) at `size`.
fn text_label(app: &mut App, s: &str, font: Option<Entity>, size: f32) -> Entity {
    use luna_ui::text::*;
    let root = screen_root(&mut app.registry).unwrap();
    let e = spawn(&mut app.registry, "label", Some(root)).unwrap();
    app.registry.get_mut::<UiPlace>(e).unwrap().anchors = [0.0, 0.0, 1.0, 1.0];
    let settings = app.registry.spawn((UiLabelSettings {
        font,
        font_size: size,
        ..UiLabelSettings::default()
    },));
    app.registry.get_mut::<UiLabel>(e).unwrap().settings = Some(settings);
    assert!(set_text(&mut app.registry, e, s));
    e
}

/// A font pack: `bytes` serving `script`.
fn pack(app: &mut App, bytes: Vec<u8>, script: &[u8; 4]) -> Entity {
    let f = luna_ui::text::spawn_font(&mut app.registry, bytes);
    luna_ui::text::set_scripts(&mut app.registry, f, &[*script]);
    f
}

/// Pixels in columns `x0..x1` off the sky's colour by more than 40 levels: text ink.
fn ink(image: &Image, x0: u32, x1: u32) -> usize {
    let sky = image.pixel(63, 63);
    (x0..x1)
        .flat_map(|x| (0..SIZE).map(move |y| (x, y)))
        .filter(|&(x, y)| {
            let p = image.pixel(x, y);
            (0..3).any(|c| p[c].abs_diff(sky[c]) > 40)
        })
        .count()
}

/// Makes `language` the active language from the next frame.
fn speak(app: &mut App, language: &str) {
    app.add_module(luna_i18n::I18nModule::default()).unwrap();
    luna_i18n::set_languages(&mut app.registry, &["en", language]);
    luna_i18n::set_language(&mut app.registry, language).unwrap();
}

#[test]
fn hebrew_in_the_default_font_aligns_right_under_a_right_to_left_language() {
    for (b, image) in scene("text_hebrew", |app| {
        speak(app, "he");
        text_label(app, "שלום", None, 16.0);
    }) {
        assert_eq!(ink(&image, 0, 16), 0, "{b:?}: left edge empty");
        assert!(ink(&image, 32, 64) > 20, "{b:?}: text at the right");
    }
}

#[test]
fn arabic_joins_in_the_default_font_set_on_the_settings() {
    for (b, image) in scene("text_arabic", |app| {
        let f = luna_ui::text::spawn_font(&mut app.registry, test_font!("Vazirmatn_Regular.woff2"));
        let s = settings_entity(&mut app.registry).unwrap();
        app.registry.get_mut::<UiSettings>(s).unwrap().default_font = Some(f);
        speak(app, "ar");
        text_label(app, "مرحبا", None, 16.0);
    }) {
        assert_eq!(ink(&image, 0, 16), 0, "{b:?}: left edge empty");
        assert!(ink(&image, 32, 64) > 20, "{b:?}: text at the right");
    }
}

#[test]
fn thai_from_a_font_pack_draws_its_marks() {
    for (b, image) in scene("text_thai", |app| {
        pack(app, test_font!("NotoSansThai_Regular.woff2"), b"Thai");
        text_label(app, "สวัสดี", None, 16.0);
    }) {
        assert!(ink(&image, 0, 32) > 20, "{b:?}: text at the left");
    }
}

#[test]
fn cjk_from_a_font_pack_draws_ideographs() {
    for (b, image) in scene("text_cjk", |app| {
        pack(app, test_font!("cjk_subset.ttf"), b"Hani");
        text_label(app, "你好世界", None, 14.0);
    }) {
        assert!(ink(&image, 0, 56) > 60, "{b:?}");
    }
}

#[test]
fn emoji_draw_in_colour_next_to_text_from_a_fallback() {
    for (b, image) in scene("text_emoji", |app| {
        let inter = luna_ui::text::spawn_font(&mut app.registry, test_font!("Inter_Regular.woff2"));
        let emoji = luna_ui::text::spawn_font(&mut app.registry, test_font!("emoji_subset.ttf"));
        luna_ui::text::set_fallbacks(&mut app.registry, emoji, &[inter]);
        text_label(app, "Hi\u{1F600}\u{2764}", Some(emoji), 16.0);
    }) {
        let coloured = (0..SIZE * SIZE)
            .map(|i| image.pixel(i % SIZE, i / SIZE))
            .filter(|p| p[0] > 180 && p[2] < 100)
            .count();
        assert!(coloured > 20, "{b:?}: yellow and red emoji pixels");
        assert!(ink(&image, 0, 16) > 10, "{b:?}: the Latin text");
    }
}

#[test]
fn characters_no_font_has_draw_hex_boxes() {
    for (b, image) in scene("text_hex", |app| {
        text_label(app, "\u{E000}\u{10FFFD}", None, 30.0);
    }) {
        // Two boxes of 2-pixel strokes (size 30): the first frame's left stroke is solid.
        assert!(ink(&image, 0, 2) >= 30, "{b:?}");
    }
}

#[test]
fn glyphs_raster_at_the_roots_scale() {
    for (b, image) in scene("text_scale2", |app| {
        set_screen_size(&mut app.registry, [SIZE as f32 / 2.0; 2], 2.0);
        text_label(app, "Ag", None, 12.0);
    }) {
        assert!(ink(&image, 0, 40) > 150, "{b:?}: 24-pixel glyphs");
    }
}

#[test]
fn fonts_draw_grey_subpixel_and_distance_field_glyphs() {
    use luna_ui::text::*;
    for (b, image) in scene("text_modes", |app| {
        for (i, (aa, msdf)) in [(AA_GRAY, false), (AA_LCD, false), (AA_GRAY, true)]
            .into_iter()
            .enumerate()
        {
            let f = spawn_font(&mut app.registry, test_font!("Inter_Regular.woff2"));
            *app.registry.get_mut::<UiFont>(f).unwrap() = UiFont {
                antialiasing: aa,
                msdf,
                ..UiFont::default()
            };
            let e = text_label(app, "Ag", Some(f), 16.0);
            app.registry.get_mut::<UiPlace>(e).unwrap().offsets[1] = 20.0 * i as f32;
        }
    }) {
        assert!(ink(&image, 0, 24) > 60, "{b:?}");
    }
}

/// Pixels of the frame within 60 levels of `want` in every channel.
fn count(image: &Image, want: [u8; 3]) -> usize {
    (0..SIZE * SIZE)
        .map(|i| image.pixel(i % SIZE, i / SIZE))
        .filter(|p| (0..3).all(|c| p[c].abs_diff(want[c]) <= 60))
        .count()
}

#[test]
fn a_label_draws_its_shadow_stacked_outline_and_outline_under_its_text() {
    use luna_ui::text::*;
    for (b, image) in scene("label_layers", |app| {
        let e = text_label(app, "Hi", None, 28.0);
        let s = app.registry.get::<UiLabel>(e).unwrap().settings.unwrap();
        let settings = app.registry.get_mut::<UiLabelSettings>(s).unwrap();
        settings.outline_size = 8.0;
        settings.outline_color = RED;
        settings.shadow_color = BLUE;
        settings.shadow_offset = [6.0, 6.0];
        settings.shadow_size = 0.0;
        let outer = StackedOutline {
            size: 8.0,
            color: GREEN,
        };
        set_stacked_outlines(&mut app.registry, s, &[outer]);
    }) {
        assert!(count(&image, [255, 255, 255]) > 30, "{b:?}: white text");
        assert!(count(&image, [255, 0, 0]) > 30, "{b:?}: red outline");
        assert!(
            count(&image, [0, 255, 0]) > 30,
            "{b:?}: green outline around it"
        );
        assert!(count(&image, [0, 0, 255]) > 10, "{b:?}: blue shadow");
    }
}

#[test]
fn a_bitmap_font_label_draws_its_page_texture_tinted() {
    use luna_ui::text::*;
    for (b, image) in scene("label_bitmap", |app| {
        let page = spawn_texture(&mut app.registry, 64, 64, vec![255; 64 * 64 * 4]);
        let font = spawn_font(
            &mut app.registry,
            include_bytes!("../../luna-text/tests/fonts/bitmap.fnt").to_vec(),
        );
        set_font_pages(&mut app.registry, font, &[page]);
        let e = text_label(app, "AB", Some(font), 16.0);
        let s = app.registry.get::<UiLabel>(e).unwrap().settings.unwrap();
        app.registry
            .get_mut::<UiLabelSettings>(s)
            .unwrap()
            .font_color = RED;
    }) {
        // A: 9 x 12 at (0, 3) from the line top; B starts at 10 - 2 kerning + 1.
        near(image.pixel(4, 8), [255, 0, 0], 0, &format!("{b:?}: A"));
        near(image.pixel(12, 8), [255, 0, 0], 0, &format!("{b:?}: B"));
        assert_eq!(image.pixel(4, 1), image.pixel(63, 63), "{b:?}: above A");
    }
}

#[test]
fn clipped_label_text_stays_inside_the_label() {
    for (b, image) in scene("label_clip", |app| {
        let e = text_label(app, "WWWWWW", None, 20.0);
        app.registry.get_mut::<UiPlace>(e).unwrap().anchors = [0.0; 4];
        app.registry.get_mut::<UiPlace>(e).unwrap().offsets = [0.0, 0.0, 24.0, 30.0];
        let l = app.registry.get_mut::<luna_ui::text::UiLabel>(e).unwrap();
        l.clip_text = true;
    }) {
        assert!(ink(&image, 0, 24) > 60, "{b:?}: text inside");
        assert_eq!(ink(&image, 24, 64), 0, "{b:?}: nothing past the label");
    }
}

/// A node of `kind` at `rect` (x, y, width, height) on the screen root.
fn visual(app: &mut App, kind: &str, rect: [f32; 4]) -> Entity {
    let root = screen_root(&mut app.registry).unwrap();
    let e = spawn(&mut app.registry, kind, Some(root)).unwrap();
    set_position(&mut app.registry, e, [rect[0], rect[1]], false).unwrap();
    set_size(&mut app.registry, e, [rect[2], rect[3]], false).unwrap();
    e
}

#[test]
fn static_visuals_fill_outline_separate_nine_patch_and_place_textures() {
    use luna_ui::widgets::visuals::*;
    for (b, image) in scene("visuals", |app| {
        let root = screen_root(&mut app.registry).unwrap();
        app.registry
            .get_mut::<UiCanvas>(root)
            .unwrap()
            .texture_filter = FILTER_NEAREST;
        let t = quadrants(app);
        let c = visual(app, "color_rect", [0.0, 0.0, 16.0, 16.0]);
        app.registry.get_mut::<UiColorRect>(c).unwrap().color = GREEN;
        visual(app, "panel", [16.0, 0.0, 16.0, 16.0]);
        let r = visual(app, "reference_rect", [33.0, 1.0, 14.0, 14.0]);
        *app.registry.get_mut::<UiReferenceRect>(r).unwrap() = UiReferenceRect {
            border_color: BLUE,
            border_width: 2.0,
            editor_only: false,
        };
        visual(app, "hseparator", [48.0, 0.0, 16.0, 8.0]);
        visual(app, "vseparator", [48.0, 8.0, 16.0, 8.0]);
        let n = visual(app, "nine_patch_rect", [0.0, 16.0, 24.0, 24.0]);
        *app.registry.get_mut::<UiNinePatch>(n).unwrap() = UiNinePatch {
            texture: Some(t),
            patch_margins: [1; 4],
            ..UiNinePatch::default()
        };
        let textured = |app: &mut App, rect, stretch_mode, flip_h| {
            let e = visual(app, "texture_rect", rect);
            *app.registry.get_mut::<UiTextureRect>(e).unwrap() = UiTextureRect {
                texture: Some(t),
                expand_mode: EXPAND_IGNORE_SIZE,
                stretch_mode,
                flip_h,
                flip_v: false,
            };
        };
        textured(app, [24.0, 16.0, 16.0, 16.0], STRETCH_SCALE, true);
        textured(
            app,
            [40.0, 16.0, 24.0, 16.0],
            STRETCH_KEEP_ASPECT_CENTERED,
            false,
        );
        textured(app, [0.0, 40.0, 24.0, 24.0], STRETCH_TILE, false);
    }) {
        // GPUs round 0.5 to 127 or 128.
        let at = |x, y, want, what: &str| {
            near(image.pixel(x, y), want, 1, &format!("{b:?}: {what}"));
        };
        let p = image.pixel(60, 60);
        let clear = [p[0], p[1], p[2]];
        at(8, 8, [0, 255, 0], "colour rect");
        at(33, 8, [0, 0, 255], "reference rect border");
        at(40, 8, clear, "inside the reference rect");
        at(56, 4, [128, 128, 128], "horizontal separator line");
        at(56, 1, clear, "beside the horizontal separator");
        at(56, 12, [128, 128, 128], "vertical separator line");
        at(0, 16, [255, 0, 0], "nine-patch top-left corner");
        at(23, 16, [0, 255, 0], "nine-patch top-right corner");
        at(0, 39, [0, 0, 255], "nine-patch bottom-left corner");
        at(23, 39, [255, 255, 255], "nine-patch bottom-right corner");
        at(27, 19, [0, 255, 0], "flipped: green on the left");
        at(36, 19, [255, 0, 0], "flipped: red on the right");
        at(42, 20, clear, "aspect: left of the centred square");
        at(46, 18, [255, 0, 0], "aspect: centred square");
        at(1, 41, [255, 0, 0], "tile");
        at(5, 41, [255, 0, 0], "tile repeats every 4 pixels");
        at(3, 41, [0, 255, 0], "tile");
    }
}
