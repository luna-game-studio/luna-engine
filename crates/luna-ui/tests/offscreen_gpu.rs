//! Offscreen roots, world panels, `clip_children` layers and linear roots on real GPUs, read back
//! and compared with golden images (within 2 levels on at most 0.5 % of the pixels) and with
//! probes worked out by hand. Each test runs on wgpu, wgpu with binding arrays and, built with the
//! `vulkan` feature, on Vulkan; without an adapter it prints a skip message. Error logs (Vulkan
//! validation) fail the test that caused them. Set `LUNA_BLESS=1` to rewrite the goldens; a
//! missing golden is written.
#![cfg(not(target_arch = "wasm32"))]

use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard};

use luna_app::{App, ModuleError};
use luna_ecs::Entity;
use luna_renderer::{
    Backend, Camera, DirectionalLight, GpuTexture, Image, Material, MeshInstance, RendererConfig,
    RendererModule, Sky, Target, spawn_mesh,
};
use luna_scene::{SceneModule, Transform};
use luna_ui::draw::*;
use luna_ui::*;
use luna_vgeo::builder::{SourceMesh, build};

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

/// The scene module, the renderer drawing `SIZE`² offscreen and the UI module; `None` without
/// a device.
fn app(backend: Backend) -> Option<App> {
    let mut app = App::new();
    app.add_module(SceneModule).unwrap();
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

/// A node under `parent` covering it (`rect` x, y, width, height when given), drawing `list`.
fn node(app: &mut App, parent: Entity, rect: Option<[f32; 4]>, list: &DrawList) -> Entity {
    let e = spawn(&mut app.registry, "control", Some(parent)).unwrap();
    match rect {
        Some([x, y, w, h]) => {
            set_position(&mut app.registry, e, [x, y], false).unwrap();
            set_size(&mut app.registry, e, [w, h], false).unwrap();
        }
        None => app.registry.get_mut::<UiPlace>(e).unwrap().anchors = [0.0, 0.0, 1.0, 1.0],
    }
    assert!(set_draw(&mut app.registry, e, list));
    e
}

fn frame(app: &mut App) -> Image {
    app.update();
    let r = luna_renderer::renderer_handle(&app.registry).unwrap();
    r.with(|r| r.read_frame()).unwrap().unwrap()
}

/// Builds the scene `setup` makes on every backend; each frame is checked against golden
/// `name` and returned for probes.
fn scene(name: &str, setup: impl Fn(&mut App)) -> Vec<(Backend, Image)> {
    scene_per_path(name, false, setup)
}

/// `scene`; with `per_path` the golden is `<name>_portable` or `<name>_bindless` by the
/// renderer's path (material textures filter differently on the two).
fn scene_per_path(name: &str, per_path: bool, setup: impl Fn(&mut App)) -> Vec<(Backend, Image)> {
    let _gpu = one_at_a_time();
    let mut frames = vec![];
    for backend in backends() {
        let Some(mut app) = app(backend) else {
            continue;
        };
        setup(&mut app);
        let image = frame(&mut app);
        let bindless =
            app.invoke("render.stats", serde_json::json!({})).unwrap()["bindless"] == true;
        let name = match (per_path, bindless) {
            (false, _) => name.to_string(),
            (true, false) => format!("{name}_portable"),
            (true, true) => format!("{name}_bindless"),
        };
        golden(&name, backend, &image);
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

fn golden(name: &str, backend: Backend, image: &Image) {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(format!("tests/goldens/{name}.png"));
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
    assert_eq!((info.width, info.height), (image.width, image.height));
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
const WHITE: [f32; 4] = [1.0; 4];

fn rect(r: [f32; 4], color: [f32; 4]) -> DrawList {
    let mut l = DrawList::new();
    l.rect(r, color, true, -1.0, false);
    l
}

/// A 2 x 2 quad in the local XY plane facing +Z, texture coordinates (0, 0) at its top left.
fn quad() -> luna_vgeo::VgMesh {
    build(&SourceMesh {
        positions: vec![
            [-1.0, 1.0, 0.0],
            [1.0, 1.0, 0.0],
            [1.0, -1.0, 0.0],
            [-1.0, -1.0, 0.0],
        ],
        normals: vec![[0.0, 0.0, 1.0]; 4],
        uvs: vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]],
        indices: vec![0, 3, 2, 0, 2, 1],
        materials: vec![],
    })
}

#[test]
fn a_world_panel_shows_its_offscreen_root_on_a_quad_in_the_scene() {
    for (backend, image) in scene_per_path("world_panel", true, |app| {
        let registry = &mut app.registry;
        registry.spawn((
            Transform::IDENTITY,
            Camera {
                fov_y: 1.2,
                near: 0.1,
                active: 1,
                target: None,
            },
        ));
        registry.spawn((
            Transform::looking_along([0.0, 0.0, -1.0]),
            DirectionalLight {
                color: [1.0; 3],
                illuminance: 3.0,
                ..DirectionalLight::default()
            },
        ));
        // A black sky: the sun alone lights the scene, so a surface shows its own colour.
        registry.spawn((Sky {
            zenith: [0.0; 3],
            horizon: [0.0; 3],
            ..Sky::default()
        },));
        let (root, texture) = spawn_offscreen_root(registry, [32, 32], 1.0);
        let mesh = Some(spawn_mesh(registry, &quad()));
        let material = Some(registry.spawn((Material {
            base_color: [1.0; 4],
            base_color_tex: Some(texture),
            roughness: 1.0,
            ..Material::default()
        },)));
        registry.spawn((
            Transform::from_translation([0.0, 0.0, -2.0]),
            MeshInstance { mesh, material },
            UiWorldPanel {
                root: Some(root),
                size: [2.0, 2.0],
            },
        ));
        node(
            app,
            root,
            Some([0.0, 0.0, 16.0, 32.0]),
            &rect([0.0, 0.0, 16.0, 32.0], RED),
        );
        node(
            app,
            root,
            Some([16.0, 0.0, 16.0, 32.0]),
            &rect([0.0, 0.0, 16.0, 32.0], BLUE),
        );
    }) {
        let (left, right, sky) = (image.pixel(24, 32), image.pixel(40, 32), image.pixel(1, 1));
        let what = format!("{backend:?}: {left:?} {right:?} {sky:?}");
        assert!(left[0] > 100 && left[1] < 30 && left[2] < 30, "{what}");
        assert!(right[2] > 100 && right[0] < 30 && right[1] < 30, "{what}");
        assert_ne!(sky, left, "{what}");
    }
}

#[test]
fn clip_children_shows_the_children_only_inside_the_parents_drawing() {
    for (backend, image) in scene("clip_children_only", |app| {
        let root = screen_root(&mut app.registry).unwrap();
        let mut circle = DrawList::new();
        circle.circle([24.0, 24.0], 24.0, WHITE, true, -1.0, true);
        let parent = node(app, root, Some([8.0, 8.0, 48.0, 48.0]), &circle);
        app.registry
            .get_mut::<UiCanvas>(parent)
            .unwrap()
            .clip_children = CLIP_CHILDREN_ONLY;
        node(app, parent, None, &rect([0.0, 0.0, 24.0, 48.0], RED));
        node(app, parent, None, &rect([24.0, 0.0, 24.0, 48.0], BLUE));
    }) {
        let sky = image.pixel(0, 0);
        let what = format!("{backend:?}");
        near(image.pixel(20, 32), [255, 0, 0], 0, &what);
        near(image.pixel(44, 32), [0, 0, 255], 0, &what);
        assert_eq!(image.pixel(10, 10), sky, "{what}: outside the circle");
        assert_eq!(image.pixel(53, 53), sky, "{what}: outside the circle");
    }
    for (backend, image) in scene("clip_children_and_draw", |app| {
        let root = screen_root(&mut app.registry).unwrap();
        let mut circle = DrawList::new();
        circle.circle([24.0, 24.0], 24.0, WHITE, true, -1.0, true);
        let parent = node(app, root, Some([8.0, 8.0, 48.0, 48.0]), &circle);
        app.registry
            .get_mut::<UiCanvas>(parent)
            .unwrap()
            .clip_children = CLIP_CHILDREN_AND_DRAW;
        node(app, parent, None, &rect([0.0, 0.0, 24.0, 48.0], GREEN));
    }) {
        let sky = image.pixel(0, 0);
        let what = format!("{backend:?}");
        near(image.pixel(20, 32), [0, 255, 0], 0, &what);
        near(image.pixel(44, 32), [255, 255, 255], 0, &what);
        assert_eq!(image.pixel(10, 10), sky, "{what}: outside the circle");
    }
}

#[test]
fn a_linear_root_blends_in_linear_space() {
    // Half green over red: 0.5 encoded blending, 0.5 linear (0.735 encoded) in linear space.
    let half_green = [0.0, 1.0, 0.0, 0.5];
    for (backend, image) in scene("linear_root", |app| {
        let root = screen_root(&mut app.registry).unwrap();
        let linear = spawn_root(&mut app.registry, ROOT_SCREEN, [SIZE as f32; 2]);
        app.registry.get_mut::<UiRoot>(linear).unwrap().flags = ROOT_LINEAR_HDR;
        app.registry.get_mut::<UiRoot>(linear).unwrap().layer = 1;
        for (r, x) in [(root, 0.0), (linear, 32.0)] {
            let mut l = rect([x, 0.0, 32.0, 64.0], RED);
            l.rect([x, 0.0, 32.0, 64.0], half_green, true, -1.0, false);
            node(app, r, None, &l);
        }
    }) {
        let what = format!("{backend:?}");
        near(image.pixel(16, 32), [128, 128, 0], 2, &what);
        near(image.pixel(48, 32), [188, 188, 0], 2, &what);
    }
}

/// A sub-viewport host at (16, 16, 32 × 32) on the screen, stretching `root` over itself.
fn host(app: &mut App, root: Entity) -> Entity {
    let screen = screen_root(&mut app.registry).unwrap();
    let h = spawn(&mut app.registry, "sub_viewport_container", Some(screen)).unwrap();
    set_position(&mut app.registry, h, [16.0, 16.0], false).unwrap();
    let s = app.registry.get_mut::<UiSubViewportHost>(h).unwrap();
    (s.root, s.stretch) = (Some(root), true);
    set_size(&mut app.registry, h, [32.0, 32.0], false).unwrap();
    h
}

#[test]
fn a_sub_viewport_host_shows_its_root_on_the_screen() {
    for (backend, image) in scene("subviewport", |app| {
        let (root, _) = spawn_offscreen_root(&mut app.registry, [8, 8], 1.0);
        host(app, root);
        // Stretched to 32 × 32 by the host.
        node(
            app,
            root,
            Some([0.0, 0.0, 16.0, 32.0]),
            &rect([0.0, 0.0, 16.0, 32.0], RED),
        );
        node(
            app,
            root,
            Some([16.0, 0.0, 16.0, 32.0]),
            &rect([0.0, 0.0, 16.0, 32.0], BLUE),
        );
    }) {
        let what = format!("{backend:?}");
        near(image.pixel(24, 32), [255, 0, 0], 0, &what);
        near(image.pixel(40, 32), [0, 0, 255], 0, &what);
        assert_ne!(
            image.pixel(8, 8),
            image.pixel(24, 32),
            "{what}: outside the host"
        );
    }
}

#[test]
fn a_sub_viewport_host_shows_what_a_camera_renders_into_its_texture() {
    for (backend, image) in scene("subviewport_3d", |app| {
        let registry = &mut app.registry;
        // The main camera looks away from the quad, at the sky.
        let away = glam::Quat::from_rotation_y(std::f32::consts::PI).to_array();
        let turned = Transform {
            rotation: away,
            ..Transform::IDENTITY
        };
        registry.spawn((turned, Camera::default()));
        registry.spawn((
            Transform::looking_along([0.0, 0.0, -1.0]),
            DirectionalLight {
                color: [1.0; 3],
                illuminance: 3.0,
                ..DirectionalLight::default()
            },
        ));
        // A black sky: the sun alone lights the scene, so a surface shows its own colour.
        registry.spawn((Sky {
            zenith: [0.0; 3],
            horizon: [0.0; 3],
            ..Sky::default()
        },));
        let texture = registry.spawn((GpuTexture {
            width: 32,
            height: 32,
            format: GpuTexture::RGBA8,
            usage: GpuTexture::RENDER_TARGET | GpuTexture::SAMPLED,
        },));
        let view = Camera {
            target: Some(texture),
            ..Camera::default()
        };
        registry.spawn((Transform::IDENTITY, view));
        let mesh = Some(spawn_mesh(registry, &quad()));
        let material = Some(registry.spawn((Material {
            base_color: [1.0, 0.0, 0.0, 1.0],
            roughness: 1.0,
            ..Material::default()
        },)));
        registry.spawn((
            Transform::from_translation([0.0, 0.0, -4.0]),
            MeshInstance { mesh, material },
        ));
        host(app, texture);
        app.update();
    }) {
        let (center, sky) = (image.pixel(32, 32), image.pixel(2, 2));
        let what = format!("{backend:?}: {center:?} {sky:?}");
        assert!(
            center[0] > 100 && center[1] < 30 && center[2] < 30,
            "{what}"
        );
        assert_ne!(sky, center, "{what}");
    }
}
