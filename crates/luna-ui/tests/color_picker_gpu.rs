//! The colour picker's shapes on real GPUs: one golden per shape (within 2 levels on at most
//! 0.5 % of the pixels) and probes worked out from the colour maths. Runs on wgpu, wgpu with
//! binding arrays and, built with the `vulkan` feature, Vulkan; without an adapter it prints a
//! skip message. Set `LUNA_BLESS=1` to rewrite the goldens; a missing golden is written.
#![cfg(not(target_arch = "wasm32"))]

use std::path::PathBuf;
use std::sync::Mutex;

use luna_app::{App, ModuleError};
use luna_ecs::Entity;
use luna_renderer::{Backend, Image, RendererConfig, RendererModule, Target};
use luna_ui::widgets::color_picker::*;
use luna_ui::*;

const SIZE: [u32; 2] = [304, 268];

fn backends() -> Vec<Backend> {
    let mut b = vec![Backend::WebGpu, Backend::WebGpuExtended];
    if cfg!(feature = "vulkan") {
        b.push(Backend::Vulkan);
    }
    b
}

fn app(backend: Backend) -> Option<App> {
    let mut app = App::new();
    let config = RendererConfig {
        target: Target::Offscreen {
            width: SIZE[0],
            height: SIZE[1],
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
    set_screen_size(&mut app.registry, SIZE.map(|s| s as f32), 1.0);
    Some(app)
}

fn frame(app: &mut App) -> Image {
    app.update();
    let r = luna_renderer::renderer_handle(&app.registry).unwrap();
    r.with(|r| r.read_frame()).unwrap().unwrap()
}

fn golden(name: &str, backend: Backend, image: &Image) {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(format!("tests/goldens/{name}.png"));
    if std::env::var_os("LUNA_BLESS").is_some() || !path.exists() {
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

/// The pixel at `at` (0..1) of node `e`.
fn probe(app: &App, image: &Image, e: Entity, at: [f32; 2]) -> [u8; 3] {
    let g = app.registry.get::<UiGlobal>(e).unwrap().xform;
    let s = app.registry.get::<UiRect>(e).unwrap().size;
    let x = (g[4] + s[0] * at[0]) as usize;
    let y = (g[5] + s[1] * at[1]) as usize;
    let i = (y * image.width as usize + x) * 4;
    [image.rgba[i], image.rgba[i + 1], image.rgba[i + 2]]
}

#[track_caller]
fn near(got: [u8; 3], want: [u8; 3], tolerance: u8, what: &str) {
    let ok = (0..3).all(|i| got[i].abs_diff(want[i]) <= tolerance);
    assert!(ok, "{what}: got {got:?}, want {want:?}");
}

/// A picker showing only `shape` at hue 0, half saturation, full value (or OKHSL's equivalent),
/// drawn on every backend and checked against golden `name`; `check` probes each frame.
fn shape(name: &str, shape: u8, check: impl Fn(&App, &Image, Entity, Option<Entity>)) {
    static GPU: Mutex<()> = Mutex::new(());
    let _gpu = GPU.lock().unwrap_or_else(|e| e.into_inner());
    for backend in backends() {
        let Some(mut app) = app(backend) else {
            continue;
        };
        let root = screen_root(&mut app.registry).unwrap();
        let p = spawn(&mut app.registry, "color_picker", Some(root)).unwrap();
        let cp = app.registry.get_mut::<UiColorPicker>(p).unwrap();
        cp.shape = shape;
        cp.color = [1.0, 0.5, 0.5, 1.0];
        cp.sampler_visible = false;
        cp.color_modes_visible = false;
        cp.sliders_visible = false;
        cp.hex_visible = false;
        cp.presets_visible = false;
        app.update();
        app.update();
        let image = frame(&mut app);
        golden(name, backend, &image);
        let x = *app.registry.get::<UiColorPickerParts>(p).unwrap();
        check(&app, &image, x.main.unwrap(), x.bar);
    }
}

#[test]
fn the_hsv_rectangle_runs_white_to_the_hue_across_and_to_black_down() {
    shape(
        "color_hsv_rectangle",
        SHAPE_HSV_RECTANGLE,
        |app, im, main, bar| {
            near(
                probe(app, im, main, [0.02, 0.02]),
                [250, 250, 250],
                6,
                "top left",
            );
            near(
                probe(app, im, main, [0.98, 0.02]),
                [255, 5, 5],
                8,
                "top right",
            );
            near(probe(app, im, main, [0.5, 0.98]), [0, 0, 0], 6, "bottom");
            let bar = bar.unwrap();
            near(
                probe(app, im, bar, [0.5, 1.0 / 3.0]),
                [0, 255, 0],
                12,
                "hue bar at a third",
            );
        },
    );
}

#[test]
fn the_hsv_wheel_rings_the_hues_around_its_square() {
    shape("color_hsv_wheel", SHAPE_HSV_WHEEL, |app, im, main, bar| {
        assert!(bar.is_none());
        near(
            probe(app, im, main, [0.04, 0.5]),
            [0, 255, 255],
            12,
            "ring at 180°",
        );
        near(
            probe(app, im, main, [0.5, 0.96]),
            [128, 255, 0],
            16,
            "ring at 90°",
        );
    });
}

#[test]
fn the_vhs_circle_fades_from_white_in_the_centre_to_the_hues_at_the_rim() {
    shape(
        "color_vhs_circle",
        SHAPE_VHS_CIRCLE,
        |app, im, main, bar| {
            near(
                probe(app, im, main, [0.97, 0.5]),
                [255, 10, 10],
                16,
                "rim at 0°",
            );
            near(
                probe(app, im, main, [0.52, 0.5]),
                [255, 250, 250],
                8,
                "centre",
            );
            near(
                probe(app, im, bar.unwrap(), [0.5, 0.98]),
                [0, 0, 0],
                6,
                "value bar bottom",
            );
        },
    );
}

#[test]
fn the_okhsl_circle_draws_okhsl_at_the_picked_lightness() {
    shape(
        "color_okhsl_circle",
        SHAPE_OKHSL_CIRCLE,
        |app, im, main, bar| {
            let c = probe(app, im, main, [0.52, 0.5]);
            assert!(
                c[0].abs_diff(c[1]) < 12 && c[1].abs_diff(c[2]) < 12,
                "grey centre {c:?}"
            );
            near(
                probe(app, im, bar.unwrap(), [0.5, 0.01]),
                [255, 255, 255],
                6,
                "bar top",
            );
        },
    );
}

#[test]
fn the_ok_rectangles_draw_hue_across_and_saturation_or_lightness_down() {
    shape(
        "color_ok_hs_rectangle",
        SHAPE_OK_HS_RECTANGLE,
        |app, im, main, _| {
            let c = probe(app, im, main, [0.5, 0.98]);
            assert!(
                c[0].abs_diff(c[1]) < 12 && c[1].abs_diff(c[2]) < 12,
                "grey bottom {c:?}"
            );
        },
    );
    shape(
        "color_ok_hl_rectangle",
        SHAPE_OK_HL_RECTANGLE,
        |app, im, main, _| {
            near(
                probe(app, im, main, [0.5, 0.01]),
                [255, 255, 255],
                16,
                "white top",
            );
            near(
                probe(app, im, main, [0.5, 0.995]),
                [0, 0, 0],
                8,
                "black bottom",
            );
        },
    );
}
