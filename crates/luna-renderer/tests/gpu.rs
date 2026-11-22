//! Offscreen frames on real GPUs, read back and checked. Each test runs on wgpu, wgpu with binding
//! arrays and, when built with the `vulkan` feature, on the Vulkan backend; without an adapter it
//! prints a skip message. Vulkan validation errors (when the layer is installed) fail the test
//! that caused them.
#![cfg(not(target_arch = "wasm32"))]

use std::sync::{Mutex, MutexGuard};

use glam::Vec3;
use luna_app::{App, ModuleError};
use luna_platform::log;
use luna_renderer::*;
use luna_rhi::Command;
use luna_scene::{SceneModule, Transform};
use luna_vgeo::{VgMesh, builder, select_cut};
use serde_json::json;

fn set(app: &mut App, f: impl FnOnce(&mut RenderSettings)) {
    let singleton = app.registry.singleton(RENDERER);
    f(app.registry.get_mut::<RenderSettings>(singleton).unwrap());
}

/// Changes every `C` the Registry holds.
fn each<C: luna_ecs::Component>(app: &mut App, f: impl Fn(&mut C)) {
    let mut found = vec![];
    app.registry
        .query::<(luna_ecs::Entity, &C)>()
        .for_each(&mut app.registry, |(e, _)| found.push(e));
    for e in found {
        f(app.registry.get_mut::<C>(e).unwrap());
    }
}

/// How dark the shadow of every light that casts one is, 0 for none. A shadow's settings are its
/// light's own, so the lights have to be there already.
fn set_shadow_strength(app: &mut App, strength: f32) {
    each::<DirectionalLight>(app, |l| l.shadow_strength = strength);
    each::<SpotLight>(app, |l| l.shadow_strength = strength);
}

/// How far from the eye every directional light's shadow reaches.
fn set_shadow_distance(app: &mut App, distance: f32) {
    each::<DirectionalLight>(app, |l| l.shadow_distance = distance);
}

/// The share of a cascade's range that fades into the next one, for every directional light.
fn set_shadow_blend(app: &mut App, blend: f32) {
    each::<DirectionalLight>(app, |l| l.shadow_blend = blend);
}

/// The inner angle of a spot whose light falls off over the quarter of its cosine range nearest
/// the edge of the cone.
fn soft_edge(outer_angle: f32) -> f32 {
    (0.75 * outer_angle.cos() + 0.25).acos()
}

const SIZE: u32 = 96;
const FOV: f32 = 1.6;
const NEAR: f32 = 0.05;

static ERRORS: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// Collects error-level log records: the Vulkan backend reports validation errors through them.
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

/// Held by each test: serializes them (devices created and dropped on parallel threads crash
/// inside the Vulkan loader when wgpu names objects) and fails a passing test that logged errors.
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

/// Plain wgpu (the portable path), wgpu with binding arrays and Vulkan (the bindless path where
/// the adapter has them).
fn backends() -> Vec<Backend> {
    let mut b = vec![Backend::WebGpu, Backend::WebGpuExtended];
    if cfg!(feature = "vulkan") {
        b.push(Backend::Vulkan);
    }
    b
}

fn sphere_mesh() -> VgMesh {
    builder::build(&builder::cube_sphere(32))
}

/// A unit sphere at the origin, a camera on +Z at `distance` looking at it, and a directional
/// light travelling along `light`. `None` when the backend has no device here.
fn scene(backend: Backend, distance: f32, light: [f32; 3]) -> Option<App> {
    scene_with(
        backend,
        SIZE,
        sphere_mesh(),
        Transform::IDENTITY,
        distance,
        light,
    )
}

/// An empty App with the renderer drawing `size`² offscreen; `None` without a device.
fn new_app(backend: Backend, size: u32) -> Option<App> {
    new_app_with(backend, size, true)
}

/// `new_app`, on the bindless path only when `bindless` and the device has binding arrays.
fn new_app_with(backend: Backend, size: u32, bindless: bool) -> Option<App> {
    new_app_configured(backend, size, |c| c.bindless = bindless)
}

/// `new_app`, with `configure` given the renderer's configuration before the renderer starts.
fn new_app_configured(
    backend: Backend,
    size: u32,
    configure: impl FnOnce(&mut RendererConfig),
) -> Option<App> {
    let mut app = App::new();
    app.add_module(SceneModule).unwrap();
    let mut config = RendererConfig {
        target: Target::Offscreen {
            width: size,
            height: size,
        },
        backend,
        ..RendererConfig::default()
    };
    configure(&mut config);
    match app.add_module(RendererModule::new(config)) {
        Ok(()) => Some(app),
        Err(ModuleError::Failed(e)) if e.contains("adapter") => {
            println!("skipping {backend:?}: {e}");
            None
        }
        Err(e) => panic!("{backend:?}: {e}"),
    }
}

fn scene_with(
    backend: Backend,
    size: u32,
    mesh: VgMesh,
    instance: Transform,
    distance: f32,
    light: [f32; 3],
) -> Option<App> {
    let material = Material {
        base_color: [0.9, 0.2, 0.2, 1.0],
        roughness: 0.6,
        ..Material::default()
    };
    let app = new_app(backend, size)?;
    Some(scene_in(app, mesh, material, instance, distance, light))
}

/// `scene_with` in `app`, drawing the instance with `material`.
fn scene_in(
    mut app: App,
    mesh: VgMesh,
    material: Material,
    instance: Transform,
    distance: f32,
    light: [f32; 3],
) -> App {
    let mesh = Some(spawn_mesh(&mut app.registry, &mesh));
    let material = Some(app.registry.spawn((material,)));
    app.registry.spawn((
        Transform::from_translation([0.0, 0.0, distance]),
        Camera {
            fov_y: FOV,
            near: NEAR,
            active: 1,
            target: None,
        },
    ));
    app.registry
        .spawn((instance, MeshInstance { mesh, material }));
    app.registry.spawn((
        Transform::looking_along(light),
        DirectionalLight {
            color: [1.0; 3],
            illuminance: 3.0,
            ..DirectionalLight::default()
        },
    ));
    app.update();
    app
}

/// Runs `f` on the App's renderer.
/// Draws `material` where the camera of `scene_in` looks, on a small sphere the unit sphere at
/// the origin hides: no pixel shows it, and its textures are resident like those of any
/// instance in view.
fn draw_hidden(app: &mut App, material: luna_ecs::Entity) {
    let mut mesh = None;
    app.registry
        .query::<(luna_ecs::Entity, &Mesh)>()
        .for_each(&mut app.registry, |(e, _)| mesh = Some(e));
    let mesh = mesh.unwrap_or_else(|| spawn_mesh(&mut app.registry, &sphere_mesh()));
    app.registry.spawn((
        Transform {
            scale: [0.4; 3],
            ..Transform::from_translation([0.0, 0.0, -2.0])
        },
        MeshInstance {
            mesh: Some(mesh),
            material: Some(material),
        },
    ));
}

fn renderer<R>(app: &App, f: impl FnOnce(&mut Renderer) -> R) -> R {
    let handle = luna_renderer::renderer_handle(&app.registry).unwrap();
    handle.with(f).unwrap()
}

fn frame(app: &mut App) -> Image {
    renderer(app, |r| r.read_frame()).unwrap()
}

fn center(image: &Image) -> [u8; 4] {
    image.pixel(SIZE / 2, SIZE / 2)
}

fn luminance(p: [u8; 4]) -> u32 {
    p[0] as u32 + p[1] as u32 + p[2] as u32
}

/// `render.stats`, with the cull counts of the last frame itself read back blocking: the
/// capability reports those of a recent frame without waiting for the GPU.
fn stats(app: &mut App) -> serde_json::Value {
    let mut stats = app.invoke("render.stats", json!({})).unwrap();
    assert_eq!(stats["error"], json!(null), "{stats}");
    let c = renderer(app, |r| r.counters()).unwrap();
    for (key, n) in [
        ("visible_instances", c.visible_instances),
        ("visible_clusters", c.visible_clusters),
        ("visible_triangles", c.visible_triangles),
        ("dropped_clusters", c.dropped_clusters),
        ("dropped_triangles", c.dropped_triangles),
        ("tested_clusters", c.tested_clusters),
        ("occluded_clusters", c.occluded_clusters),
        ("occluded_nodes", c.occluded_nodes),
        ("occluded_instances", c.occluded_instances),
        ("backfacing_clusters", c.backfacing_clusters),
        ("blended_clusters", c.blended_clusters),
        (
            "dropped_transparent_triangles",
            c.dropped_transparent_triangles,
        ),
    ] {
        stats[key] = json!(n);
    }
    let c = renderer(app, |r| r.shadow_counters()).unwrap();
    for (key, n) in [
        ("shadow_visible_clusters", c.visible_clusters),
        ("shadow_visible_triangles", c.visible_triangles),
        ("shadow_dropped_clusters", c.dropped_clusters),
        ("shadow_dropped_triangles", c.dropped_triangles),
    ] {
        stats[key] = json!(n);
    }
    stats
}

#[test]
fn a_pick_returns_the_visible_entity_and_world_hit_on_the_next_frame() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        let Some(mut app) = scene(backend, 3.0, [0.0, 0.0, -1.0]) else {
            continue;
        };
        let mut instance = None;
        app.registry
            .query::<(luna_ecs::Entity, &MeshInstance)>()
            .for_each(&mut app.registry, |(entity, _)| instance = Some(entity));
        let center = SIZE as f32 / 2.0 + 0.5;
        let request = app.registry.spawn((RenderPick {
            point: [center; 2],
            camera: None,
        },));
        let background = app.registry.spawn((RenderPick {
            point: [0.5, 0.5],
            camera: None,
        },));
        assert!(app.registry.get::<RenderPickResult>(request).is_none());
        app.update();
        let hit = app.registry.get::<RenderPickResult>(request).unwrap();
        assert_eq!(hit.entity, instance, "{backend:?}");
        assert!(hit.depth > 0.0 && hit.depth <= 1.0, "{backend:?}");
        let [x, y, z] = hit.position;
        assert!(
            x.abs() < 0.1 && y.abs() < 0.1 && (0.9..=1.1).contains(&z),
            "{backend:?}: {hit:?}"
        );
        assert!(
            app.registry
                .get::<RenderPickResult>(background)
                .unwrap()
                .entity
                .is_none(),
            "{backend:?}"
        );
    }
}

#[test]
fn picking_returns_the_front_dynamic_mesh() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        let Some(mut app) = scene(backend, 3.0, [0.0, 0.0, -1.0]) else {
            continue;
        };
        let (mesh, material) = dynamic_quad(1.5, 0.5, false);
        let material = Some(app.registry.spawn((material,)));
        let dynamic = app.registry.spawn((DynamicMesh { material },));
        set_dynamic_mesh(&mut app.registry, dynamic, &mesh.0, &mesh.1);
        let point = [SIZE as f32 / 2.0 + 0.5; 2];
        let request = app.registry.spawn((RenderPick {
            point,
            camera: None,
        },));
        app.update();
        let hit = app.registry.get::<RenderPickResult>(request).unwrap();
        assert_eq!(hit.entity, Some(dynamic), "{backend:?}");
        assert!((hit.position[2] - 1.5).abs() < 0.01, "{backend:?}: {hit:?}");
        let image = frame(&mut app);
        let colored = |pixel: &[u8; 4]| pixel[0] > 170 && pixel[1] < 105 && pixel[2] > 150;
        assert!(!image.rgba.as_chunks::<4>().0.iter().any(colored));
        app.registry.insert(
            dynamic,
            (Highlight {
                color: [1.0, 0.0, 1.0, 1.0],
            },),
        );
        app.update();
        let image = frame(&mut app);
        assert!(
            image.rgba.as_chunks::<4>().0.iter().any(colored),
            "{backend:?}"
        );
        assert!(!colored(&image.pixel(SIZE / 2, SIZE / 2)), "{backend:?}");
    }
}

#[test]
fn highlight_draws_a_colored_outline_without_painting_the_object_interior() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        let Some(mut app) = scene(backend, 3.0, [0.0, 0.0, -1.0]) else {
            continue;
        };
        let mut instance = None;
        app.registry
            .query::<(luna_ecs::Entity, &MeshInstance)>()
            .for_each(&mut app.registry, |(entity, _)| instance = Some(entity));
        let instance = instance.unwrap();
        let colored = |pixel: &[u8; 4]| pixel[0] > 170 && pixel[1] < 105 && pixel[2] > 150;
        let count = |img: &Image| {
            img.rgba
                .as_chunks::<4>()
                .0
                .iter()
                .filter(|pixel| colored(pixel))
                .count()
        };
        let before = count(&frame(&mut app));
        app.registry.insert(
            instance,
            (Highlight {
                color: [1.0, 0.0, 1.0, 1.0],
            },),
        );
        app.update();
        let drawn = frame(&mut app);
        assert!(count(&drawn) > before + 8, "{backend:?}");
        assert!(!colored(&drawn.pixel(SIZE / 2, SIZE / 2)), "{backend:?}");
        app.registry.remove::<Highlight>(instance);
        app.update();
        assert!(count(&frame(&mut app)) <= before + 1, "{backend:?}");
    }
}

#[test]
fn render_stats_report_the_cull_counts_of_a_recent_frame_without_waiting_for_the_gpu() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        let Some(mut app) = scene(backend, 3.0, [0.0, 0.0, -1.0]) else {
            continue;
        };
        // Every frame of a still scene without occlusion culling counts the same.
        set(&mut app, |s| s.occlusion = false);
        app.update();
        let exact = stats(&mut app)["visible_triangles"].clone();
        assert!(exact.as_u64().unwrap() > 0, "{backend:?}");
        let mut reported = json!(null);
        for _ in 0..100 {
            app.update();
            reported = app.invoke("render.stats", json!({})).unwrap()["visible_triangles"].clone();
            if reported == exact {
                break;
            }
        }
        assert_eq!(reported, exact, "{backend:?}");
    }
}

#[test]
fn a_lit_sphere_is_bright_in_the_center_and_the_corner_shows_the_sky() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        let Some(mut front) = scene(backend, 3.0, [0.0, 0.0, -1.0]) else {
            continue;
        };
        let Some(mut back) = scene(backend, 3.0, [0.0, 0.0, 1.0]) else {
            continue;
        };
        let (lit, unlit) = (frame(&mut front), frame(&mut back));
        let (c_lit, c_unlit) = (center(&lit), center(&unlit));
        println!("{backend:?}: center lit {c_lit:?}, lit from behind {c_unlit:?}");
        assert!(
            c_lit[0] > c_lit[1] + 40,
            "{backend:?}: red material {c_lit:?}"
        );
        assert!(
            luminance(c_lit) > luminance(c_unlit) + 100,
            "{backend:?}: {c_lit:?} vs {c_unlit:?}"
        );

        // Move the sphere out of view: every pixel is sky.
        let mut instance = vec![];
        let mut query = front.registry.query::<(luna_ecs::Entity, &MeshInstance)>();
        query.for_each(&mut front.registry, |(e, _)| instance.push(e));
        front
            .registry
            .get_mut::<Transform>(instance[0])
            .unwrap()
            .translation = [100.0, 0.0, 0.0];
        front.update();
        let sky = frame(&mut front);
        let corner = lit.pixel(0, 0);
        assert_eq!(corner, sky.pixel(0, 0), "{backend:?}");
        assert_eq!(center(&sky), corner, "{backend:?}");
        assert!(
            corner[2] > corner[0] && corner[3] == 255,
            "{backend:?}: {corner:?}"
        );
        assert_eq!(stats(&mut front)["visible_instances"], 0);
    }
}

#[test]
fn gpu_cluster_cut_matches_the_cpu_select_cut_oracle() {
    let _gpu = one_at_a_time();
    const ORACLE_SIZE: u32 = 512;
    let mesh = builder::build(&builder::cube_sphere(64));
    let instance = Transform {
        translation: [0.2, -0.1, 0.0],
        rotation: glam::Quat::from_rotation_y(0.7).to_array(),
        scale: [0.8, 0.8, 0.8],
    };
    for backend in backends() {
        for threshold in [1.0, 0.25] {
            for distance in [1.4, 2.5, 5.0, 12.0, 40.0] {
                let Some(mut app) = scene_with(
                    backend,
                    ORACLE_SIZE,
                    mesh.clone(),
                    instance,
                    distance,
                    [0.0, 0.0, -1.0],
                ) else {
                    return;
                };
                set(&mut app, |s| s.lod_threshold_px = threshold);
                // The oracle knows nothing of occlusion, which would also hide the sphere's back.
                set(&mut app, |s| s.occlusion = false);
                app.update();
                let s = stats(&mut app);
                let gpu = count(&s, "visible_clusters") as usize;
                let eye = Vec3::new(0.0, 0.0, distance);
                let lod = LodProjection::new(eye, FOV, ORACLE_SIZE, NEAR, threshold);
                let cut = select_cut(&mesh, |sphere, error| {
                    lod.imperceptible(
                        &instance.world_from_local(),
                        instance.max_scale(),
                        sphere,
                        error,
                    )
                });
                // Clusters whose normal cone faces away from the eye (seen in mesh space) are
                // culled too.
                let local_eye = instance.world_from_local().inverse().transform_point3(eye);
                let front = cut
                    .iter()
                    .filter(|&&c| !mesh.clusters[c as usize].faces_away_from(local_eye.to_array()))
                    .count();
                println!(
                    "{backend:?} threshold {threshold} px, distance {distance}: GPU {gpu} clusters, CPU {front} of a cut of {}",
                    cut.len()
                );
                assert_eq!(
                    gpu, front,
                    "{backend:?}, {threshold} px, distance {distance}"
                );
                assert_eq!(
                    count(&s, "backfacing_clusters") as usize,
                    cut.len() - front,
                    "{backend:?}, {threshold} px, distance {distance}"
                );
            }
        }
    }
}

#[test]
fn a_screenshot_keeps_the_camera_that_drew_its_pixels() {
    let _gpu = one_at_a_time();
    let path = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("screenshot-camera.png");
    for backend in backends() {
        let Some(mut app) = scene(backend, 3.0, [0.0, 0.0, -1.0]) else {
            continue;
        };
        let first = camera_of(&mut app);
        let position = [0.4, -0.5, -0.6];
        let projection = view_api::project(
            &app.api(VIEW).unwrap(),
            &app.registry,
            &CameraProjectionInput {
                camera: None,
                position,
            },
        )
        .unwrap();
        frame(&mut app)
            .crop(16, 16, 64, 64)
            .write_png(&path)
            .unwrap();
        let pixels = std::fs::read(&path).unwrap();

        let camera = app.registry.get_mut::<Camera>(first).unwrap();
        camera.active = 0;
        camera.fov_y = 0.5;
        let second = app.registry.spawn((
            Transform::from_translation([5.0, 0.0, 3.0]),
            Camera::default(),
        ));
        let capture = |app: &mut App| {
            app.invoke(
                "render.screenshot",
                json!({
                    "path": path,
                    "region": { "x": 16, "y": 16, "width": 64, "height": 64 },
                }),
            )
            .unwrap()
        };
        let shot = capture(&mut app);
        assert_eq!(std::fs::read(&path).unwrap(), pixels, "{backend:?}");
        let camera = &shot["camera"];
        assert_eq!(camera["entity"], first.to_bits(), "{backend:?}");
        assert_eq!(camera["pose"]["translation"], json!([0.0, 0.0, 3.0]));
        assert_eq!(camera["pose"]["z_axis"], json!([0.0, 0.0, 1.0]));
        assert_eq!(camera["settings"]["active"], 1);
        assert_eq!(camera["settings"]["fov_y"], json!(FOV));
        assert_eq!(camera["settings"]["near"], json!(NEAR));
        assert_eq!(camera["size"], json!([SIZE, SIZE]));
        let matrix = serde_json::from_value(camera["clip_from_world"].clone()).unwrap();
        let clip = glam::Mat4::from_cols_array(&matrix) * Vec3::from_array(position).extend(1.0);
        assert_eq!(
            [
                (1.0 + clip.x / clip.w) * 0.5 * SIZE as f32,
                (1.0 - clip.y / clip.w) * 0.5 * SIZE as f32,
            ],
            projection.point,
        );

        app.update();
        let shot = capture(&mut app);
        assert_eq!(shot["camera"]["entity"], second.to_bits(), "{backend:?}");
        assert_ne!(std::fs::read(&path).unwrap(), pixels, "{backend:?}");

        app.registry.despawn(second);
        app.update();
        assert_eq!(
            capture(&mut app).get("camera"),
            Some(&serde_json::Value::Null)
        );
        std::fs::remove_file(&path).unwrap();
    }
}

#[test]
fn a_far_camera_draws_fewer_triangles_than_a_near_one() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        let Some(mut near) = scene(backend, 1.6, [0.0, 0.0, -1.0]) else {
            continue;
        };
        let Some(mut far) = scene(backend, 40.0, [0.0, 0.0, -1.0]) else {
            continue;
        };
        let near = stats(&mut near)["visible_triangles"].as_u64().unwrap();
        let far = stats(&mut far)["visible_triangles"].as_u64().unwrap();
        println!("{backend:?}: near {near} triangles, far {far} triangles");
        assert!(far > 0 && far < near, "{backend:?}: near {near}, far {far}");
    }
}

#[test]
fn switching_the_debug_view_changes_the_image() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        let Some(mut app) = scene(backend, 3.0, [0.0, 0.0, -1.0]) else {
            continue;
        };
        let lit = center(&frame(&mut app));
        let mut seen = vec![lit];
        for view in ["normal", "clusters", "albedo"] {
            set(&mut app, |s| {
                s.debug_view = DebugView::from_name(view).unwrap() as u32
            });
            app.update();
            let pixel = center(&frame(&mut app));
            assert!(
                !seen.contains(&pixel),
                "{backend:?} {view}: {pixel:?} in {seen:?}"
            );
            seen.push(pixel);
        }
        // The normal at the center faces the camera: +Z maps to blue.
        assert!(
            seen[1][2] > 200 && seen[1][0] < 220,
            "{backend:?}: {:?}",
            seen[1]
        );
    }
}

#[test]
fn a_coarser_lod_threshold_draws_fewer_triangles() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        let Some(mut app) = scene(backend, 6.0, [0.0, 0.0, -1.0]) else {
            continue;
        };
        let fine = stats(&mut app)["visible_triangles"].as_u64().unwrap();
        set(&mut app, |s| s.lod_threshold_px = 8.0);
        app.update();
        let coarse = stats(&mut app)["visible_triangles"].as_u64().unwrap();
        assert!(coarse < fine, "{backend:?}: 1 px {fine}, 8 px {coarse}");
    }
}

const WALL_SIZE: u32 = 256;

/// A low-poly wall (a flattened sphere, `wall_radius` wide) at z = 0, a 10 x 10 grid of balls behind it
/// and a camera on +Z. Returns the app and the entities of the camera and of one ball.
fn walled_scene(
    backend: Backend,
    wall_radius: f32,
    occlusion: bool,
) -> Option<(App, luna_ecs::Entity, luna_ecs::Entity)> {
    let mut app = new_app(backend, WALL_SIZE)?;
    set(&mut app, |s| s.occlusion = occlusion);
    let mesh = Some(spawn_mesh(&mut app.registry, &sphere_mesh()));
    let wall_mesh = builder::build(&builder::cube_sphere(2));
    let wall_mesh = Some(spawn_mesh(&mut app.registry, &wall_mesh));
    let wall_material = Some(app.registry.spawn((Material::default(),)));
    let ball_material = Some(app.registry.spawn((Material {
        base_color: [0.2, 0.7, 0.3, 1.0],
        ..Material::default()
    },)));
    let camera = app.registry.spawn((
        Transform::from_translation([0.0, 0.0, 6.0]),
        Camera {
            fov_y: FOV,
            near: NEAR,
            active: 1,
            target: None,
        },
    ));
    app.registry.spawn((
        Transform {
            scale: [wall_radius, wall_radius, 0.3],
            ..Transform::IDENTITY
        },
        MeshInstance {
            mesh: wall_mesh,
            material: wall_material,
        },
    ));
    let mut ball = None;
    for i in 0..100 {
        let (x, y) = ((i % 10) as f32 * 1.5 - 6.75, (i / 10) as f32 * 1.5 - 6.75);
        let e = app.registry.spawn((
            Transform {
                translation: [x, y, -3.0],
                scale: [0.6; 3],
                ..Transform::IDENTITY
            },
            MeshInstance {
                mesh,
                material: ball_material,
            },
        ));
        ball.get_or_insert(e);
    }
    app.registry.spawn((
        Transform::looking_along([0.3, -0.5, -1.0]),
        DirectionalLight {
            color: [1.0; 3],
            illuminance: 3.0,
            ..DirectionalLight::default()
        },
    ));
    Some((app, camera, ball.unwrap()))
}

/// Instances, BVH nodes and clusters occlusion culling dropped.
fn occluded(stats: &serde_json::Value) -> u64 {
    ["occluded_instances", "occluded_nodes", "occluded_clusters"]
        .map(|k| count(stats, k))
        .iter()
        .sum()
}

fn count(stats: &serde_json::Value, key: &str) -> u64 {
    stats[key]
        .as_u64()
        .unwrap_or_else(|| panic!("{key} in {stats}"))
}

#[test]
fn occlusion_culling_skips_the_clusters_hidden_behind_a_wall() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        let Some((mut app, _, _)) = walled_scene(backend, 12.0, false) else {
            continue;
        };
        app.update();
        app.update();
        let off = stats(&mut app);
        assert_eq!(occluded(&off), 0, "{backend:?}: {off}");

        set(&mut app, |s| s.occlusion = true);
        // The first frame has no previous depth to test against; the second one has.
        app.update();
        app.update();
        let on = stats(&mut app);
        println!(
            "{backend:?}: occlusion off {} clusters / {} triangles, on {} clusters / {} triangles, {} instances / {} nodes / {} clusters occluded",
            count(&off, "visible_clusters"),
            count(&off, "visible_triangles"),
            count(&on, "visible_clusters"),
            count(&on, "visible_triangles"),
            count(&on, "occluded_instances"),
            count(&on, "occluded_nodes"),
            count(&on, "occluded_clusters"),
        );
        assert!(
            count(&on, "visible_clusters") * 4 < count(&off, "visible_clusters"),
            "{backend:?}: off {off}, on {on}"
        );
        assert!(
            count(&on, "visible_triangles") * 4 < count(&off, "visible_triangles"),
            "{backend:?}: off {off}, on {on}"
        );
        assert!(occluded(&on) > 0, "{backend:?}: {on}");
    }
}

#[test]
fn occlusion_culling_never_changes_the_image_while_the_camera_and_a_ball_move() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        let Some((mut on, camera_on, ball_on)) = walled_scene(backend, 3.0, true) else {
            continue;
        };
        let Some((mut off, camera_off, ball_off)) = walled_scene(backend, 3.0, false) else {
            continue;
        };
        let mut hidden = 0;
        for step in 0..10 {
            let t = step as f32 / 9.0;
            for (app, camera, ball) in [
                (&mut on, camera_on, ball_on),
                (&mut off, camera_off, ball_off),
            ] {
                app.registry
                    .get_mut::<Transform>(camera)
                    .unwrap()
                    .translation = [-4.0 + 8.0 * t, 1.0 - 2.0 * t, 6.0];
                app.registry.get_mut::<Transform>(ball).unwrap().translation =
                    [-6.75 + 9.0 * t, -6.75 + 6.0 * t, -3.0];
                app.update();
            }
            hidden += occluded(&stats(&mut on));
            let (a, b) = (frame(&mut on), frame(&mut off));
            let differing = a
                .rgba
                .chunks(4)
                .zip(b.rgba.chunks(4))
                .filter(|(p, q)| p.iter().zip(q.iter()).any(|(x, y)| x.abs_diff(*y) > 2))
                .count();
            assert_eq!(differing, 0, "{backend:?}: step {step}");
        }
        println!("{backend:?}: {hidden} instances, nodes and clusters occluded over 10 frames");
        assert!(hidden > 0, "{backend:?}: the wall hides some balls");
    }
}

#[test]
fn bvh_traversal_tests_far_fewer_clusters_than_a_distant_dense_mesh_has() {
    let _gpu = one_at_a_time();
    let mesh = builder::build(&builder::cube_sphere(64));
    let total = mesh.clusters.len() as u64;
    for backend in backends() {
        let mut tested = vec![];
        for distance in [1.4, 40.0] {
            let Some(mut app) = scene_with(
                backend,
                512,
                mesh.clone(),
                Transform::IDENTITY,
                distance,
                [0.0, 0.0, -1.0],
            ) else {
                return;
            };
            let s = stats(&mut app);
            let (t, visible) = (count(&s, "tested_clusters"), count(&s, "visible_clusters"));
            println!(
                "{backend:?} distance {distance}: {t} of {total} clusters tested, {visible} visible"
            );
            assert!(visible > 0 && t >= visible, "{backend:?}: {s}");
            tested.push(t);
        }
        assert!(
            tested[1] * 10 < total,
            "{backend:?}: {} of {total} clusters tested from far away",
            tested[1]
        );
        assert!(tested[1] < tested[0], "{backend:?}: {tested:?}");
    }
}

#[test]
fn a_despawned_instance_is_no_longer_drawn() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        let Some(mut app) = scene(backend, 3.0, [0.0, 0.0, -1.0]) else {
            continue;
        };
        let sky = frame(&mut app).pixel(0, 0);
        let mut instance = vec![];
        app.registry
            .query::<(luna_ecs::Entity, &MeshInstance)>()
            .for_each(&mut app.registry, |(e, _)| instance.push(e));
        app.registry.despawn(instance[0]);
        app.update();
        assert_eq!(center(&frame(&mut app)), sky, "{backend:?}");
        let s = stats(&mut app);
        assert_eq!(
            (s["instances"].clone(), s["visible_instances"].clone()),
            (json!(0), json!(0))
        );
    }
}

#[test]
fn occlusion_culling_skips_the_back_of_a_sphere_without_changing_the_image() {
    let _gpu = one_at_a_time();
    let mesh = builder::build(&builder::cube_sphere(64));
    for backend in backends() {
        let run = |occlusion: bool| {
            let mut app = scene_with(
                backend,
                512,
                mesh.clone(),
                Transform::IDENTITY,
                1.6,
                [0.0, 0.0, -1.0],
            )?;
            set(&mut app, |s| s.occlusion = occlusion);
            // Back-face culling would drop the sphere's back before the HZB sees it.
            set(&mut app, |s| s.backface_culling = false);
            app.update();
            app.update();
            Some((stats(&mut app), frame(&mut app)))
        };
        let (Some((on, image_on)), Some((off, image_off))) = (run(true), run(false)) else {
            continue;
        };
        println!(
            "{backend:?}: {} clusters with occlusion, {} without; {} nodes and {} clusters occluded",
            count(&on, "visible_clusters"),
            count(&off, "visible_clusters"),
            count(&on, "occluded_nodes"),
            count(&on, "occluded_clusters"),
        );
        assert_eq!(count(&on, "occluded_instances"), 0, "{backend:?}");
        assert!(
            count(&on, "occluded_nodes") + count(&on, "occluded_clusters") > 0,
            "{backend:?}: {on}"
        );
        assert!(
            count(&on, "visible_clusters") < count(&off, "visible_clusters"),
            "{backend:?}"
        );
        assert!(image_on == image_off, "{backend:?}");
    }
}

/// The bindless backends and whether their device has binding arrays here.
fn bindless_backends() -> Vec<Backend> {
    backends()
        .into_iter()
        .filter(|&b| b != Backend::WebGpu)
        .collect()
}

/// The lit sphere of `scene`, on the bindless path or not. `None` without a device, or when the
/// bindless path was asked for and the device has no binding arrays.
fn lit_sphere(backend: Backend, bindless: bool) -> Option<App> {
    let material = Material {
        base_color: [0.9, 0.2, 0.2, 1.0],
        roughness: 0.6,
        ..Material::default()
    };
    let app = new_app_with(backend, SIZE, bindless)?;
    let mut app = scene_in(
        app,
        sphere_mesh(),
        material,
        Transform::IDENTITY,
        3.0,
        [0.0, 0.0, -1.0],
    );
    if stats(&mut app)["bindless"] != json!(bindless) {
        println!("skipping {backend:?}: no binding arrays");
        return None;
    }
    Some(app)
}

#[test]
fn the_bindless_path_renders_the_lit_sphere_like_the_portable_path() {
    let _gpu = one_at_a_time();
    for backend in bindless_backends() {
        let (Some(mut bindless), Some(mut portable)) =
            (lit_sphere(backend, true), lit_sphere(backend, false))
        else {
            continue;
        };
        let (a, b) = (frame(&mut bindless), frame(&mut portable));
        let diffs: Vec<u8> = a
            .rgba
            .iter()
            .zip(&b.rgba)
            .map(|(x, y)| x.abs_diff(*y))
            .collect();
        let differing = diffs.chunks(4).filter(|p| p.iter().any(|&d| d > 0)).count();
        let max = diffs.iter().copied().max().unwrap();
        println!(
            "{backend:?}: {differing} of {} pixels differ, by at most {max}",
            SIZE * SIZE
        );
        assert!(max <= 1, "{backend:?}: max channel difference {max}");
        assert!(differing <= 4, "{backend:?}: {differing} pixels differ");
    }
}

/// The commands between each pass's begin and end.
fn passes(commands: &[Command]) -> Vec<&[Command]> {
    let mut passes = vec![];
    let mut start = None;
    for (i, c) in commands.iter().enumerate() {
        match c {
            Command::BeginRenderPass(_) | Command::BeginComputePass(_) => start = Some(i),
            Command::EndRenderPass | Command::EndComputePass => {
                passes.push(&commands[start.take().unwrap()..i]);
            }
            _ => {}
        }
    }
    passes
}

#[test]
fn on_the_bindless_path_each_pass_binds_group_0_once_and_vulkan_binds_one_global_group() {
    let _gpu = one_at_a_time();
    for backend in bindless_backends() {
        let Some(mut app) = lit_sphere(backend, true) else {
            continue;
        };
        app.update();
        let commands = renderer(&app, |r| r.last_commands().to_vec());
        let commands = &commands[..];
        let mut groups = vec![];
        for pass in passes(commands) {
            let sets: Vec<_> = pass
                .iter()
                .filter_map(|c| match c {
                    Command::SetBindGroup { index, group, .. } => Some((*index, *group)),
                    _ => None,
                })
                .collect();
            // Group 0 (the arrays) then group 1 (the pass's slots), once per dispatch: a pass that
            // dispatches several times, one per subresource, rebinds for each.
            let order: Vec<_> = sets.iter().map(|s| s.0).collect();
            assert!(
                !order.is_empty() && order.len() % 2 == 0,
                "{backend:?}: two groups per dispatch, {order:?}"
            );
            assert!(
                order.chunks(2).all(|pair| pair == [0, 1]),
                "{backend:?}: group 0 (the arrays), then group 1 (the pass's slots), {order:?}"
            );
            groups.push(sets[0].1);
        }
        groups.dedup();
        println!(
            "{backend:?}: {} passes, {} distinct group 0 bind groups",
            passes(commands).len(),
            groups.len()
        );
        if backend == Backend::Vulkan {
            assert_eq!(groups.len(), 1, "one global group for every pass");
        }
    }
}

#[test]
fn a_settled_frame_on_the_bindless_path_creates_no_bind_group() {
    let _gpu = one_at_a_time();
    for backend in bindless_backends() {
        let Some(mut app) = lit_sphere(backend, true) else {
            continue;
        };
        app.update();
        app.update();
        let s = stats(&mut app);
        assert_eq!(s["bind_groups"], 0, "{backend:?}: {s}");
    }
}

#[test]
fn every_path_records_the_same_frame_for_one_and_for_a_hundred_instances() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        for bindless in [false, true] {
            let Some(mut app) = lit_sphere(backend, bindless) else {
                continue;
            };
            // A still frame, as the frame with a hundred is when it is read: a frame that draws
            // the sun's cascades records their passes and one that finds them drawn does not.
            app.update();
            app.update();
            let one = stats(&mut app)["commands"].clone();
            let mut first = None;
            app.registry
                .query::<&MeshInstance>()
                .for_each(&mut app.registry, |m| first = Some(*m));
            for i in 1..100 {
                let (x, y) = ((i % 10) as f32 - 5.0, (i / 10) as f32 - 5.0);
                app.registry.spawn((
                    Transform::from_translation([x * 2.0, y * 2.0, -4.0]),
                    first.unwrap(),
                ));
            }
            app.update();
            app.update();
            let many = stats(&mut app);
            assert_eq!(many["instances"], 100);
            assert_eq!(one, many["commands"], "{backend:?}, bindless {bindless}");
        }
    }
}

/// Where the point of the unit sphere with texture coordinates `uv` on its +Z cube face shows,
/// seen from `scene`'s camera at distance 3.
fn pixel_of(u: f32, v: f32) -> (u32, u32) {
    let p = Vec3::new(2.0 * u - 1.0, 2.0 * v - 1.0, 1.0).normalize();
    let scale = 1.0 / (FOV / 2.0).tan();
    let ndc = (p.x / (3.0 - p.z) * scale, p.y / (3.0 - p.z) * scale);
    let x = (ndc.0 * 0.5 + 0.5) * SIZE as f32;
    let y = (0.5 - ndc.1 * 0.5) * SIZE as f32;
    (x as u32, y as u32)
}

#[test]
fn a_checker_textured_sphere_shows_both_checker_colors_on_every_path() {
    let _gpu = one_at_a_time();
    let (red, blue) = ([230, 40, 40, 255], [40, 60, 230, 255]);
    let mut paths = vec![(Backend::WebGpu, false), (Backend::WebGpuExtended, true)];
    if cfg!(feature = "vulkan") {
        paths.extend([(Backend::Vulkan, true), (Backend::Vulkan, false)]);
    }
    for (backend, bindless) in paths {
        let Some(mut app) = new_app_with(backend, SIZE, bindless) else {
            continue;
        };
        // 4 x 4 cells over each cube face of the sphere.
        let texture = spawn_texture(&mut app.registry, 64, 64, checker(64, 4, [red, blue]));
        let material = Material {
            base_color: [1.0; 4],
            base_color_tex: Some(texture),
            ..Material::default()
        };
        let mut app = scene_in(
            app,
            sphere_mesh(),
            material,
            Transform::IDENTITY,
            3.0,
            [0.0, 0.0, -1.0],
        );
        if stats(&mut app)["bindless"] != json!(bindless) {
            println!("skipping {backend:?}: no binding arrays");
            continue;
        }
        set(&mut app, |s| s.debug_view = DebugView::Albedo as u32);
        app.update();
        let image = frame(&mut app);
        // Cell (1, 2) is the second color, cell (2, 2) the first.
        let (bx, by) = pixel_of(0.375, 0.625);
        let (rx, ry) = pixel_of(0.625, 0.625);
        let (b, r) = (image.pixel(bx, by), image.pixel(rx, ry));
        println!("{backend:?}, bindless {bindless}: {b:?} at ({bx}, {by}), {r:?} at ({rx}, {ry})");
        let close = |p: [u8; 4], q: [u8; 4]| p.iter().zip(q).all(|(a, b)| a.abs_diff(b) <= 12);
        assert!(close(b, blue), "{backend:?}, bindless {bindless}: {b:?}");
        assert!(close(r, red), "{backend:?}, bindless {bindless}: {r:?}");
    }
}

#[test]
fn frames_draw_after_a_material_texture_is_evicted_named_again_and_despawned() {
    let _gpu = one_at_a_time();
    let (red, blue) = ([230, 40, 40, 255], [40, 60, 230, 255]);
    for backend in backends() {
        let Some(mut app) = new_app(backend, SIZE) else {
            continue;
        };
        app.add_module(luna_resource::ResourceModule::default())
            .unwrap();
        let policy = app.registry.singleton(luna_resource::RESOURCE);
        app.registry
            .get_mut::<luna_resource::ResourceSettings>(policy)
            .unwrap()
            .idle_ms = 1;
        // The sphere's checker takes texture index 0; a second texture, drawn behind the
        // sphere, stays resident the whole time.
        let checker_tex = spawn_texture(&mut app.registry, 64, 64, checker(64, 4, [red, blue]));
        let kept = spawn_texture(&mut app.registry, 64, 64, checker(64, 4, [blue, red]));
        let kept = app.registry.spawn((Material {
            base_color_tex: Some(kept),
            ..Material::default()
        },));
        draw_hidden(&mut app, kept);
        let material = Material {
            base_color: [1.0; 4],
            base_color_tex: Some(checker_tex),
            ..Material::default()
        };
        let mut app = scene_in(
            app,
            sphere_mesh(),
            material,
            Transform::IDENTITY,
            3.0,
            [0.0, 0.0, -1.0],
        );
        set(&mut app, |s| s.debug_view = DebugView::Albedo as u32);
        let sphere = {
            let mut found = None;
            app.registry
                .query::<(luna_ecs::Entity, &MeshInstance)>()
                .for_each(&mut app.registry, |(_, i)| {
                    if i.material != Some(kept) {
                        found = i.material
                    }
                });
            found.unwrap()
        };
        // Cell (1, 2) is the second color, cell (2, 2) the first.
        let (bx, by) = pixel_of(0.375, 0.625);
        let (rx, ry) = pixel_of(0.625, 0.625);
        let close = |p: [u8; 4], q: [u8; 4]| p.iter().zip(q).all(|(a, b)| a.abs_diff(b) <= 12);
        let cells = |app: &mut App, what: &str| {
            app.update();
            let s = stats(app);
            let image = frame(app);
            let (b, r) = (image.pixel(bx, by), image.pixel(rx, ry));
            println!("{backend:?}, {what}: {b:?} and {r:?}");
            (b, r, s)
        };
        let (b, r, s) = cells(&mut app, "named");
        assert!(close(b, blue) && close(r, red), "{backend:?}: {b:?} {r:?}");
        assert_eq!(s["texture_uploads"], 2, "{backend:?}");

        // Nothing names the checker: the next frame lets it go and the sweep after evicts it.
        app.registry
            .get_mut::<Material>(sphere)
            .unwrap()
            .base_color_tex = None;
        for _ in 0..2 {
            luna_resource::advance_clock(&app.registry, 150);
            app.update();
        }
        let (b, r, s) = cells(&mut app, "evicted");
        assert_eq!(s["texture_evicted"], 1, "{backend:?}: {s}");
        assert!(
            close(b, [255; 4]) && close(r, [255; 4]),
            "{backend:?}: {b:?} {r:?}"
        );

        // Named again, it is uploaded into the index it left.
        app.registry
            .get_mut::<Material>(sphere)
            .unwrap()
            .base_color_tex = Some(checker_tex);
        let (b, r, s) = cells(&mut app, "named again");
        assert_eq!(s["texture_uploads"], 3, "{backend:?}: {s}");
        assert!(close(b, blue) && close(r, red), "{backend:?}: {b:?} {r:?}");

        // Its entity goes while the material still names it.
        app.registry.despawn(checker_tex);
        let (b, r, _) = cells(&mut app, "despawned");
        assert!(
            close(b, [255; 4]) && close(r, [255; 4]),
            "{backend:?}: {b:?} {r:?}"
        );
    }
}

#[test]
fn a_texture_evicted_while_nothing_drew_it_is_drawn_again_by_the_frame_its_instance_returns_in() {
    let _gpu = one_at_a_time();
    let (red, blue) = ([230, 40, 40, 255], [40, 60, 230, 255]);
    let mut paths = vec![(Backend::WebGpu, false), (Backend::WebGpuExtended, true)];
    if cfg!(feature = "vulkan") {
        paths.extend([(Backend::Vulkan, true), (Backend::Vulkan, false)]);
    }
    for (backend, bindless) in paths {
        let Some(mut app) = new_app_with(backend, SIZE, bindless) else {
            continue;
        };
        app.add_module(luna_resource::ResourceModule::default())
            .unwrap();
        let policy = app.registry.singleton(luna_resource::RESOURCE);
        app.registry
            .get_mut::<luna_resource::ResourceSettings>(policy)
            .unwrap()
            .idle_ms = 1;
        let checker_tex = spawn_texture(&mut app.registry, 64, 64, checker(64, 4, [red, blue]));
        let material = Material {
            base_color: [1.0; 4],
            base_color_tex: Some(checker_tex),
            ..Material::default()
        };
        let mut app = scene_in(
            app,
            sphere_mesh(),
            material,
            Transform::IDENTITY,
            3.0,
            [0.0, 0.0, -1.0],
        );
        if stats(&mut app)["bindless"] != json!(bindless) {
            println!("skipping {backend:?}: no binding arrays");
            continue;
        }
        set(&mut app, |s| s.debug_view = DebugView::Albedo as u32);
        let what = format!("{backend:?}, bindless {bindless}");
        let sphere = {
            let mut found = None;
            app.registry
                .query::<(luna_ecs::Entity, &MeshInstance)>()
                .for_each(&mut app.registry, |(e, _)| found = Some(e));
            found.unwrap()
        };
        // Cell (1, 2) is the second color, cell (2, 2) the first.
        let (bx, by) = pixel_of(0.375, 0.625);
        let (rx, ry) = pixel_of(0.625, 0.625);
        let close = |p: [u8; 4], q: [u8; 4]| p.iter().zip(q).all(|(a, b)| a.abs_diff(b) <= 12);
        let cells = |app: &mut App, step: &str| {
            app.update();
            let s = stats(app);
            let image = frame(app);
            let (b, r) = (image.pixel(bx, by), image.pixel(rx, ry));
            println!("{what}, {step}: {b:?} and {r:?}");
            (b, r, s)
        };
        let (b, r, _) = cells(&mut app, "in view");
        assert!(close(b, blue) && close(r, red), "{what}: {b:?} {r:?}");

        // The sphere stands far to the side: no view draws it, and the idle time later its
        // texture is gone though its material names it.
        let stand = |app: &mut App, x: f32| {
            app.registry
                .get_mut::<Transform>(sphere)
                .unwrap()
                .translation = [x, 0.0, 0.0];
        };
        stand(&mut app, 100.0);
        app.update();
        luna_resource::advance_clock(&app.registry, 150);
        let (b, r, s) = cells(&mut app, "out of view");
        assert_eq!(s["texture_evicted_idle"], 1, "{what}: {s}");
        assert_eq!(s["textures"], 0, "{what}: {s}");
        assert_eq!(s["texture_bytes"], 0, "{what}: {s}");
        assert!(!close(b, blue) && !close(r, red), "{what}: {b:?} {r:?}");

        // Back in view: that frame uploads the texture again and draws with it.
        stand(&mut app, 0.0);
        let (b, r, s) = cells(&mut app, "in view again");
        assert_eq!(s["texture_reloads"], 1, "{what}: {s}");
        assert_eq!(s["texture_uploads_deferred"], 0, "{what}: {s}");
        assert!(close(b, blue) && close(r, red), "{what}: {b:?} {r:?}");
    }
}

#[test]
fn a_surface_whose_evicted_texture_waits_for_its_upload_shows_the_colour_of_its_material() {
    let _gpu = one_at_a_time();
    let (red, blue) = ([230, 40, 40, 255], [40, 60, 230, 255]);
    let yellow = [230, 200, 40, 255];
    let mut paths = vec![(Backend::WebGpu, false), (Backend::WebGpuExtended, true)];
    if cfg!(feature = "vulkan") {
        paths.extend([(Backend::Vulkan, true), (Backend::Vulkan, false)]);
    }
    for (backend, bindless) in paths {
        let Some(mut app) = new_app_with(backend, SIZE, bindless) else {
            continue;
        };
        app.add_module(luna_resource::ResourceModule::default())
            .unwrap();
        let policy = app.registry.singleton(luna_resource::RESOURCE);
        app.registry
            .get_mut::<luna_resource::ResourceSettings>(policy)
            .unwrap()
            .idle_ms = 1;
        // Four textures of 1024 x 1024, 5,592,404 bytes each on the GPU: one frame uploads
        // three of them again. The sphere's checker is the youngest, so it is the one that
        // waits; the three before it are drawn behind the sphere.
        const EDGE: u32 = 1024;
        for _ in 0..3 {
            let texels = yellow.repeat((EDGE * EDGE) as usize);
            let texture = spawn_texture(&mut app.registry, EDGE, EDGE, texels);
            let material = app.registry.spawn((Material {
                base_color_tex: Some(texture),
                ..Material::default()
            },));
            draw_hidden(&mut app, material);
        }
        let checker_tex =
            spawn_texture(&mut app.registry, EDGE, EDGE, checker(EDGE, 4, [red, blue]));
        let material = Material {
            base_color: [1.0; 4],
            base_color_tex: Some(checker_tex),
            ..Material::default()
        };
        let mut app = scene_in(
            app,
            sphere_mesh(),
            material,
            Transform::IDENTITY,
            3.0,
            [0.0, 0.0, -1.0],
        );
        if stats(&mut app)["bindless"] != json!(bindless) {
            println!("skipping {backend:?}: no binding arrays");
            continue;
        }
        set(&mut app, |s| s.debug_view = DebugView::Albedo as u32);
        let what = format!("{backend:?}, bindless {bindless}");
        let camera = {
            let mut found = None;
            app.registry
                .query::<(luna_ecs::Entity, &Camera)>()
                .for_each(&mut app.registry, |(e, _)| found = Some(e));
            found.unwrap()
        };
        // Cell (1, 2) is the second color, cell (2, 2) the first.
        let (bx, by) = pixel_of(0.375, 0.625);
        let (rx, ry) = pixel_of(0.625, 0.625);
        let close = |p: [u8; 4], q: [u8; 4]| p.iter().zip(q).all(|(a, b)| a.abs_diff(b) <= 12);
        let cells = |app: &mut App, step: &str| {
            app.update();
            let s = stats(app);
            let image = frame(app);
            let (b, r) = (image.pixel(bx, by), image.pixel(rx, ry));
            println!("{what}, {step}: {b:?} and {r:?}");
            (b, r, s)
        };
        let (b, r, s) = cells(&mut app, "first drawn");
        assert_eq!(s["texture_uploads"], 4, "all at once: {what}: {s}");
        assert!(close(b, blue) && close(r, red), "{what}: {b:?} {r:?}");

        // The camera turns its back on all of them for longer than the idle time.
        let turn = |app: &mut App, rotation: [f32; 4]| {
            app.registry.get_mut::<Transform>(camera).unwrap().rotation = rotation;
        };
        turn(&mut app, [0.0, 1.0, 0.0, 0.0]);
        app.update();
        luna_resource::advance_clock(&app.registry, 150);
        app.update();
        assert_eq!(stats(&mut app)["texture_evicted"], 4, "{what}");

        // It turns back: three textures return in that frame, and the sphere, whose texture
        // is the fourth, is drawn with its material's white.
        turn(&mut app, [0.0, 0.0, 0.0, 1.0]);
        let (b, r, s) = cells(&mut app, "the frame they return in");
        assert_eq!(s["texture_reloads"], 3, "{what}: {s}");
        assert_eq!(s["texture_uploads_deferred"], 1, "{what}: {s}");
        assert!(
            close(b, [255; 4]) && close(r, [255; 4]),
            "{what}: {b:?} {r:?}"
        );

        let (b, r, s) = cells(&mut app, "the frame after");
        assert_eq!(s["texture_reloads"], 4, "{what}: {s}");
        assert_eq!(s["texture_uploads_deferred"], 0, "{what}: {s}");
        assert!(close(b, blue) && close(r, red), "{what}: {b:?} {r:?}");
    }
}

#[test]
fn materials_sample_their_own_texels_after_the_material_array_shrinks_and_a_layer_is_reused() {
    let _gpu = one_at_a_time();
    let (red, blue) = ([230, 40, 40, 255], [40, 60, 230, 255]);
    let (green, yellow) = ([40, 200, 60, 255], [230, 200, 40, 255]);
    // Long enough that the real time the frames take never counts.
    const IDLE: u64 = 600_000;
    let mut paths = vec![(Backend::WebGpu, false), (Backend::WebGpuExtended, true)];
    if cfg!(feature = "vulkan") {
        paths.extend([(Backend::Vulkan, true), (Backend::Vulkan, false)]);
    }
    // The sphere's checker is the first or the second of four textures. The two that go
    // leave it in its layer of the portable array, or move it down one, into the layer the
    // row of its material does not name yet.
    for ((backend, bindless), checker_at) in paths.into_iter().flat_map(|p| [(p, 0), (p, 1)]) {
        let Some(mut app) = new_app_with(backend, SIZE, bindless) else {
            continue;
        };
        app.add_module(luna_resource::ResourceModule::default())
            .unwrap();
        let policy = app.registry.singleton(luna_resource::RESOURCE);
        app.registry
            .get_mut::<luna_resource::ResourceSettings>(policy)
            .unwrap()
            .idle_ms = IDLE as u32;
        let solid =
            |app: &mut App, c: [u8; 4]| spawn_texture(&mut app.registry, 4, 4, c.repeat(16));
        // Texture indices follow the order the textures were spawned in.
        let mut textures = vec![];
        for i in 0..3 {
            textures.push(match i == checker_at {
                true => spawn_texture(&mut app.registry, 64, 64, checker(64, 4, [red, blue])),
                false => solid(&mut app, yellow),
            });
        }
        let checker_tex = textures.remove(checker_at);
        textures.push(solid(&mut app, green));
        // Each of the others is drawn behind the sphere.
        let others: Vec<luna_ecs::Entity> = textures
            .iter()
            .map(|&t| {
                let material = app.registry.spawn((Material {
                    base_color_tex: Some(t),
                    ..Material::default()
                },));
                draw_hidden(&mut app, material);
                material
            })
            .collect();
        let material = Material {
            base_color: [1.0; 4],
            base_color_tex: Some(checker_tex),
            ..Material::default()
        };
        let mut app = scene_in(
            app,
            sphere_mesh(),
            material,
            Transform::IDENTITY,
            3.0,
            [0.0, 0.0, -1.0],
        );
        if stats(&mut app)["bindless"] != json!(bindless) {
            println!("skipping {backend:?}: no binding arrays");
            continue;
        }
        set(&mut app, |s| s.debug_view = DebugView::Albedo as u32);
        let sphere = {
            let mut found = None;
            app.registry
                .query::<(luna_ecs::Entity, &MeshInstance)>()
                .for_each(&mut app.registry, |(_, i)| {
                    if !others.contains(&i.material.unwrap()) {
                        found = i.material
                    }
                });
            found.unwrap()
        };
        let what = format!("{backend:?}, bindless {bindless}, checker at {checker_at}");
        // Cell (1, 2) is the second color, cell (2, 2) the first.
        let (bx, by) = pixel_of(0.375, 0.625);
        let (rx, ry) = pixel_of(0.625, 0.625);
        let close = |p: [u8; 4], q: [u8; 4]| p.iter().zip(q).all(|(a, b)| a.abs_diff(b) <= 12);
        let cells = |app: &mut App, step: &str| {
            app.update();
            let s = stats(app);
            let image = frame(app);
            let (b, r) = (image.pixel(bx, by), image.pixel(rx, ry));
            println!("{what}, {step}: {b:?} and {r:?}");
            (b, r, s)
        };
        // The array's layers on the portable path; the bindless one has no array.
        let layers = |s: &serde_json::Value, n: u32| match bindless {
            true => assert_eq!(s["texture_array_layers"], 0, "{what}: {s}"),
            false => assert_eq!(s["texture_array_layers"], n, "{what}: {s}"),
        };
        let name = |app: &mut App, material: luna_ecs::Entity, texture| {
            app.registry
                .get_mut::<Material>(material)
                .unwrap()
                .base_color_tex = texture;
        };
        // One sweep lets the textures nothing names go, the next evicts them.
        let evict_unnamed = |app: &mut App| {
            for _ in 0..2 {
                luna_resource::advance_clock(&app.registry, IDLE);
                app.update();
            }
        };
        let (b, r, s) = cells(&mut app, "four textures");
        assert!(close(b, blue) && close(r, red), "{what}: {b:?} {r:?}");
        layers(&s, 4);

        // The two yellow ones go; the idle time later the array has two layers.
        name(&mut app, others[0], None);
        name(&mut app, others[1], None);
        evict_unnamed(&mut app);
        app.update();
        luna_resource::advance_clock(&app.registry, IDLE);
        let (b, r, s) = cells(&mut app, "two textures");
        assert_eq!(s["texture_evicted"], 2, "{what}: {s}");
        assert_eq!(s["textures"], 2, "{what}: {s}");
        layers(&s, 2);
        assert!(close(b, blue) && close(r, red), "{what}: {b:?} {r:?}");

        // The green one moved down too: the sphere shows it once its material names it.
        name(&mut app, sphere, Some(textures[2]));
        let (b, r, _) = cells(&mut app, "the green one");
        assert!(close(b, green) && close(r, green), "{what}: {b:?} {r:?}");

        // Nothing names the checker now: it goes, and a new texture takes the layer it left,
        // written alone beside the green one's.
        evict_unnamed(&mut app);
        let s = stats(&mut app);
        assert_eq!(s["texture_evicted"], 3, "{what}: {s}");
        let fresh = spawn_texture(&mut app.registry, 64, 64, checker(64, 4, [blue, red]));
        let behind = app.registry.spawn((Material {
            base_color_tex: Some(fresh),
            ..Material::default()
        },));
        draw_hidden(&mut app, behind);
        let (b, r, s) = cells(&mut app, "a layer reused");
        assert_eq!(s["textures"], 2, "{what}: {s}");
        layers(&s, 2);
        assert!(close(b, green) && close(r, green), "{what}: {b:?} {r:?}");
        name(&mut app, sphere, Some(fresh));
        let (b, r, _) = cells(&mut app, "the new one");
        assert!(close(b, red) && close(r, blue), "{what}: {b:?} {r:?}");
    }
}

#[test]
fn a_texture_named_in_the_same_frame_as_a_render_target_keeps_its_own_index() {
    let _gpu = one_at_a_time();
    let (red, blue) = ([230, 40, 40, 255], [40, 60, 230, 255]);
    for backend in backends() {
        let Some(mut app) = new_app(backend, SIZE) else {
            continue;
        };
        // The render target is the older entity, so it takes the first texture index and the
        // checker the second; the target's view only exists once its frame has drawn.
        let target = app.registry.spawn((GpuTexture {
            width: SIZE,
            height: SIZE,
            format: GpuTexture::RGBA8,
            usage: GpuTexture::RENDER_TARGET | GpuTexture::SAMPLED,
        },));
        app.registry.spawn((Material {
            base_color_tex: Some(target),
            ..Material::default()
        },));
        let texture = spawn_texture(&mut app.registry, 64, 64, checker(64, 4, [red, blue]));
        let material = Material {
            base_color: [1.0; 4],
            base_color_tex: Some(texture),
            ..Material::default()
        };
        let mut app = scene_in(
            app,
            sphere_mesh(),
            material,
            Transform::IDENTITY,
            3.0,
            [0.0, 0.0, -1.0],
        );
        set(&mut app, |s| s.debug_view = DebugView::Albedo as u32);
        app.update();
        stats(&mut app);
        let image = frame(&mut app);
        let (bx, by) = pixel_of(0.375, 0.625);
        let (rx, ry) = pixel_of(0.625, 0.625);
        let (b, r) = (image.pixel(bx, by), image.pixel(rx, ry));
        println!("{backend:?}: {b:?} and {r:?}");
        let close = |p: [u8; 4], q: [u8; 4]| p.iter().zip(q).all(|(a, b)| a.abs_diff(b) <= 12);
        assert!(close(b, blue) && close(r, red), "{backend:?}: {b:?} {r:?}");
    }
}

#[test]
fn frames_draw_after_a_render_target_a_material_samples_is_despawned() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        let Some(mut app) = scene(backend, 3.0, [0.0, 0.0, -1.0]) else {
            continue;
        };
        let plain = center(&frame(&mut app));
        // A second camera renders the sphere into a texture the sphere's own material samples.
        let target = app.registry.spawn((GpuTexture {
            width: SIZE,
            height: SIZE,
            format: GpuTexture::RGBA8,
            usage: GpuTexture::RENDER_TARGET | GpuTexture::SAMPLED,
        },));
        let camera = app.registry.spawn((
            Transform::from_translation([0.0, 0.0, 3.0]),
            Camera {
                fov_y: FOV,
                near: NEAR,
                active: 1,
                target: Some(target),
            },
        ));
        let mut materials = vec![];
        app.registry
            .query::<(luna_ecs::Entity, &Material)>()
            .for_each(&mut app.registry, |(e, _)| materials.push(e));
        app.registry
            .get_mut::<Material>(materials[0])
            .unwrap()
            .base_color_tex = Some(target);
        app.update();
        app.update();
        assert_eq!(stats(&mut app)["views"], 2, "{backend:?}");

        app.registry.despawn(camera);
        app.registry.despawn(target);
        app.update();
        app.update();
        let s = stats(&mut app);
        assert_eq!(s["views"], 1, "{backend:?}");
        // The material's own colour again.
        let c = center(&frame(&mut app));
        println!("{backend:?}: {plain:?} -> {c:?}");
        assert_eq!(c, plain, "{backend:?}");
    }
}

#[test]
fn frames_draw_after_a_material_names_a_texture_too_wide_to_upload() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        let Some(mut app) = scene(backend, 3.0, [0.0, 0.0, -1.0]) else {
            continue;
        };
        let bindless = stats(&mut app)["bindless"] == json!(true);
        let plain = center(&frame(&mut app));
        // White, and wider than any device's textures.
        const WIDTH: u32 = 65_537;
        let wide = spawn_texture(&mut app.registry, WIDTH, 1, vec![255; 4 * WIDTH as usize]);
        let mut materials = vec![];
        app.registry
            .query::<(luna_ecs::Entity, &Material)>()
            .for_each(&mut app.registry, |(e, _)| materials.push(e));
        app.registry
            .get_mut::<Material>(materials[0])
            .unwrap()
            .base_color_tex = Some(wide);
        app.update();
        let failed = app.invoke("render.stats", json!({})).unwrap()["error"].clone();
        println!("{backend:?}, bindless {bindless}: {failed}");
        if bindless {
            // Its own GPU texture cannot be made: that frame fails and says why.
            let logged = std::mem::take(&mut *ERRORS.lock().unwrap());
            assert!(failed.as_str().unwrap().contains("exceeds"), "{backend:?}");
            assert_eq!(logged.len(), 1, "{backend:?}: {logged:?}");
        } else {
            // The portable path scales every texture into a layer of its array.
            assert_eq!(failed, json!(null), "{backend:?}");
        }

        // The frames after it draw, and the texture that failed holds no index.
        app.update();
        let s = stats(&mut app);
        assert_eq!(s["textures"], if bindless { 0 } else { 1 }, "{backend:?}");
        assert_eq!(center(&frame(&mut app)), plain, "{backend:?}");
    }
}

/// The image with back-face culling (normal cones of clusters, triangle winding) against the one
/// without, for a lit scene of `instance`s of a dense sphere.
fn with_and_without_backface_culling(
    backend: Backend,
    instances: &[Transform],
) -> Option<[(Image, serde_json::Value); 2]> {
    let mesh = builder::build(&builder::cube_sphere(64));
    let mut out = vec![];
    for culling in [true, false] {
        let mut app = new_app(backend, 512)?;
        let mesh = Some(spawn_mesh(&mut app.registry, &mesh));
        let material = Some(app.registry.spawn((Material {
            base_color: [0.9, 0.6, 0.2, 1.0],
            ..Material::default()
        },)));
        app.registry.spawn((
            Transform::from_translation([0.4, 0.3, 3.0]),
            Camera {
                fov_y: FOV,
                near: NEAR,
                active: 1,
                target: None,
            },
        ));
        for &t in instances {
            app.registry.spawn((t, MeshInstance { mesh, material }));
        }
        app.registry.spawn((
            Transform::looking_along([-0.3, -0.5, -1.0]),
            DirectionalLight {
                color: [1.0; 3],
                illuminance: 3.0,
                ..DirectionalLight::default()
            },
        ));
        set(&mut app, |s| s.backface_culling = culling);
        // Fine clusters: their normal cones are narrow.
        set(&mut app, |s| s.lod_threshold_px = 0.25);
        app.update();
        app.update();
        let s = stats(&mut app);
        out.push((frame(&mut app), s));
    }
    out.try_into().ok()
}

#[test]
fn backface_culling_skips_the_back_of_spheres_without_changing_the_image() {
    let _gpu = one_at_a_time();
    let instances = [
        Transform::IDENTITY,
        // Mirrored and squashed: facing must survive negative and non-uniform scale.
        Transform {
            translation: [-1.6, 0.2, -1.0],
            rotation: glam::Quat::from_rotation_y(0.9).to_array(),
            scale: [-0.7, 0.5, 0.9],
        },
        Transform {
            translation: [1.5, -0.4, -0.5],
            scale: [0.6, -0.6, -0.6],
            ..Transform::IDENTITY
        },
    ];
    for backend in backends() {
        let Some([(on, s_on), (off, s_off)]) =
            with_and_without_backface_culling(backend, &instances)
        else {
            continue;
        };
        let differing = on
            .rgba
            .chunks(4)
            .zip(off.rgba.chunks(4))
            .filter(|(p, q)| p != q)
            .count();
        println!(
            "{backend:?}: {} clusters / {} triangles with back-face culling, {} / {} without, {} backfacing clusters culled; {differing} pixels differ",
            count(&s_on, "visible_clusters"),
            count(&s_on, "visible_triangles"),
            count(&s_off, "visible_clusters"),
            count(&s_off, "visible_triangles"),
            count(&s_on, "backfacing_clusters"),
        );
        assert_eq!(count(&s_off, "backfacing_clusters"), 0, "{backend:?}");
        assert!(
            count(&s_on, "visible_clusters") * 10 < count(&s_off, "visible_clusters") * 7,
            "{backend:?}: {s_on} {s_off}"
        );
        assert_eq!(differing, 0, "{backend:?}");
    }
}

/// Where the world-space direction `d` on the unit sphere of `scene` shows from distance 3.
fn pixel_of_direction(d: Vec3) -> (u32, u32) {
    let p = d.normalize();
    let scale = 1.0 / (FOV / 2.0).tan();
    let ndc = (p.x / (3.0 - p.z) * scale, p.y / (3.0 - p.z) * scale);
    let x = (ndc.0 * 0.5 + 0.5) * SIZE as f32;
    let y = (0.5 - ndc.1 * 0.5) * SIZE as f32;
    (x as u32, y as u32)
}

#[test]
fn each_cluster_draws_the_instance_material_its_slot_picks() {
    let _gpu = one_at_a_time();
    let n = 32;
    let mut source = builder::cube_sphere(n);
    // The +Z and -Z cube faces get slot 1.
    let per_face = (2 * n * n) as usize;
    source.materials = (0..6 * per_face)
        .map(|t| u8::from(t / per_face >= 4))
        .collect();
    let mesh = builder::build(&source);
    for backend in backends() {
        for bindless in [false, true] {
            let Some(app) = new_app_with(backend, SIZE, bindless) else {
                continue;
            };
            let red = Material {
                base_color: [0.9, 0.1, 0.1, 1.0],
                ..Material::default()
            };
            // Turned so the +X and +Z cube faces both face the camera.
            let turn = glam::Quat::from_rotation_y(-std::f32::consts::FRAC_PI_4);
            let instance = Transform {
                rotation: turn.to_array(),
                ..Transform::IDENTITY
            };
            let mut app = scene_in(app, mesh.clone(), red, instance, 3.0, [0.0, 0.0, -1.0]);
            let blue = app.registry.spawn((Material {
                base_color: [0.1, 0.2, 0.9, 1.0],
                ..Material::default()
            },));
            let mut red = None;
            app.registry
                .query::<&MeshInstance>()
                .for_each(&mut app.registry, |m| red = m.material);
            let mut materials = [None; MAX_MATERIAL_SLOTS];
            (materials[0], materials[1]) = (red, Some(blue));
            let list = app.registry.spawn((MaterialSlots { materials },));
            app.registry
                .query::<&mut MeshInstance>()
                .for_each(&mut app.registry, |mut m| m.material = Some(list));
            if stats(&mut app)["bindless"] != json!(bindless) {
                continue;
            }
            set(&mut app, |s| s.debug_view = DebugView::Albedo as u32);
            app.update();
            let image = frame(&mut app);
            // The instance draws the red material; slot 1 (the +Z face) is the blue one.
            let (zx, zy) = pixel_of_direction(turn * Vec3::new(0.0, 0.1, 1.0));
            let (xx, xy) = pixel_of_direction(turn * Vec3::new(1.0, 0.1, 0.0));
            let (z, x) = (image.pixel(zx, zy), image.pixel(xx, xy));
            println!("{backend:?}, bindless {bindless}: +Z face {z:?}, +X face {x:?}");
            assert!(
                z[2] > 150 && z[0] < 120,
                "{backend:?}, bindless {bindless}: {z:?}"
            );
            assert!(
                x[0] > 150 && x[2] < 120,
                "{backend:?}, bindless {bindless}: {x:?}"
            );
        }
    }
}

#[test]
fn a_quantized_sphere_covers_its_analytic_silhouette() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        let Some(mut app) = scene(backend, 3.0, [0.0, 0.0, -1.0]) else {
            continue;
        };
        let image = frame(&mut app);
        let sky = image.pixel(0, 0);
        let row = SIZE / 2;
        let covered = (0..SIZE).filter(|&x| image.pixel(x, row) != sky).count() as f32;
        // The unit sphere seen from distance 3 spans asin(1 / 3) either side of the view axis.
        let half = (1.0f32 / 3.0).asin().tan() / (FOV / 2.0).tan() * SIZE as f32 / 2.0;
        println!(
            "{backend:?}: {covered} pixels covered, {} expected",
            2.0 * half
        );
        assert!(
            (covered - 2.0 * half).abs() <= 2.0,
            "{backend:?}: {covered} vs {}",
            2.0 * half
        );
    }
}

/// `scene`'s lit sphere on the bindless path or not, with `draw` adding debug geometry before
/// the frame; `None` without a device.
fn sphere_with_debug(
    backend: Backend,
    bindless: bool,
    draw: impl Fn(&mut DebugDraw),
) -> Option<Image> {
    let material = Material {
        base_color: [0.9, 0.2, 0.2, 1.0],
        roughness: 0.6,
        ..Material::default()
    };
    let app = new_app_with(backend, SIZE, bindless)?;
    let mut app = scene_in(
        app,
        sphere_mesh(),
        material,
        Transform::IDENTITY,
        3.0,
        [0.0, 0.0, -1.0],
    );
    overlay(&mut app, |_, d| draw(d));
    app.update();
    stats(&mut app);
    Some(frame(&mut app))
}

/// Writes what `draw` adds into new line sets.
fn overlay(app: &mut App, draw: impl Fn(&mut luna_ecs::Registry, &mut DebugDraw)) {
    let mut d = DebugDraw::default();
    draw(&mut app.registry, &mut d);
    d.write(&mut app.registry, &mut vec![]);
}

/// A camera at distance 3 on +Z seeing only sky (the scene's sphere is out of view), with
/// `draw` adding debug geometry (and batches to the Registry) before the frame.
fn sky_with(
    backend: Backend,
    draw: impl Fn(&mut luna_ecs::Registry, &mut DebugDraw),
) -> Option<Image> {
    let mut app = scene_with(
        backend,
        SIZE,
        sphere_mesh(),
        Transform::from_translation([100.0, 0.0, 0.0]),
        3.0,
        [0.0, 0.0, -1.0],
    )?;
    overlay(&mut app, draw);
    app.update();
    stats(&mut app);
    Some(frame(&mut app))
}

fn sky_with_debug(backend: Backend, draw: impl Fn(&mut DebugDraw)) -> Option<Image> {
    sky_with(backend, |_, d| draw(d))
}

const RED: [u8; 4] = [255, 0, 0, 255];
const GREEN: [u8; 4] = [0, 255, 0, 255];

/// A quad facing the camera at depth `z`, `half` wide and tall each way.
fn quad(d: &mut DebugDraw, z: f32, half: f32, color: [u8; 4], depth_test: bool) {
    let p = |x: f32, y: f32| Vec3::new(x * half, y * half, z);
    d.triangle(p(-1.0, -1.0), p(1.0, -1.0), p(1.0, 1.0), color, depth_test);
    d.triangle(p(-1.0, -1.0), p(1.0, 1.0), p(-1.0, 1.0), color, depth_test);
}

fn is_green(p: [u8; 4]) -> bool {
    p[1] > 200 && p[0] < 40 && p[2] < 40
}

#[test]
fn debug_triangles_draw_in_front_and_hide_behind_the_scene_only_when_depth_tested() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        for bindless in [false, true] {
            let tag = format!("{backend:?}, bindless {bindless}");
            let Some(plain) = sphere_with_debug(backend, bindless, |_| {}) else {
                continue;
            };
            let front = sphere_with_debug(backend, bindless, |d| {
                let (a, b, c) = (
                    Vec3::new(-0.3, -0.3, 1.5),
                    Vec3::new(0.3, -0.3, 1.5),
                    Vec3::new(0.0, 0.3, 1.5),
                );
                d.triangle(a, b, c, [0, 0, 255, 255], true);
            })
            .unwrap();
            let c = center(&front);
            println!(
                "{tag}: triangle in front {c:?}, sphere {:?}",
                center(&plain)
            );
            assert!(c[2] > 200 && c[0] < 40 && c[1] < 40, "{tag}: {c:?}");

            // A quad behind the sphere: hidden where the sphere is when depth tested.
            let behind =
                sphere_with_debug(backend, bindless, |d| quad(d, -2.0, 3.0, GREEN, true)).unwrap();
            assert_eq!(center(&behind), center(&plain), "{tag}");
            // Beside the sphere's silhouette, inside the quad.
            assert!(is_green(behind.pixel(25, SIZE / 2)), "{tag}");
            assert_eq!(behind.pixel(5, SIZE / 2), plain.pixel(5, SIZE / 2), "{tag}");
            let over =
                sphere_with_debug(backend, bindless, |d| quad(d, -2.0, 3.0, GREEN, false)).unwrap();
            assert!(is_green(center(&over)), "{tag}: {:?}", center(&over));
        }
    }
}

fn not_sky(image: &Image, sky: [u8; 4]) -> usize {
    image.rgba.chunks(4).filter(|p| *p != sky).count()
}

#[test]
fn a_debug_batch_lands_where_its_transform_puts_it_and_wireframe_draws_its_edges() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        let Some(sky) = sky_with_debug(backend, |_| {}) else {
            continue;
        };
        let sky = sky.pixel(0, 0);
        let draw = |wireframe: bool| {
            move |registry: &mut luna_ecs::Registry, d: &mut DebugDraw| {
                let v = |x: f32, y: f32| DebugDrawVertex {
                    position: Vec3::new(x, y, 0.0),
                    color: [255; 4],
                };
                let vertices = [v(-0.5, -0.5), v(0.5, -0.5), v(0.0, 0.5)];
                let batch = spawn_debug_batch(registry, &vertices, &[0, 1, 2]);
                let m = glam::Mat4::from_translation(Vec3::new(1.0, 0.0, 0.0));
                d.draw_batch(batch, m, GREEN, DebugCull::Back, wireframe, true);
            }
        };
        let solid = sky_with(backend, draw(false)).unwrap();
        let wire = sky_with(backend, draw(true)).unwrap();
        // The triangle's centroid (1, -1/6, 0) seen from (0, 0, 3).
        let scale = SIZE as f32 / 2.0 / (3.0 * (FOV / 2.0).tan());
        let (x, y) = (
            (SIZE as f32 / 2.0 + scale) as u32,
            (SIZE as f32 / 2.0 + scale / 6.0) as u32,
        );
        let (n_solid, n_wire) = (not_sky(&solid, sky), not_sky(&wire, sky));
        println!("{backend:?}: solid {n_solid} pixels, wireframe {n_wire}");
        assert!(
            is_green(solid.pixel(x, y)),
            "{backend:?}: {:?}",
            solid.pixel(x, y)
        );
        assert_eq!(wire.pixel(x, y), sky, "{backend:?}");
        assert!(n_wire > 20 && n_wire < n_solid / 2, "{backend:?}");
        // Moved to +X: the left half of the image stays sky.
        for image in [&solid, &wire] {
            for py in 0..SIZE {
                for px in 0..SIZE / 2 {
                    assert_eq!(image.pixel(px, py), sky, "{backend:?} at {px}, {py}");
                }
            }
        }
    }
}

#[test]
fn debug_batches_made_and_destroyed_over_frames_keep_their_own_triangles() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        let Some(mut app) = scene_with(
            backend,
            SIZE,
            sphere_mesh(),
            Transform::from_translation([100.0, 0.0, 0.0]),
            3.0,
            [0.0, 0.0, -1.0],
        ) else {
            continue;
        };
        // A triangle of one vertex color around the origin.
        let make = |app: &mut App, color: [u8; 4]| {
            let v = |x: f32, y: f32| DebugDrawVertex {
                position: Vec3::new(x, y, 0.0),
                color,
            };
            let vertices = [v(-0.5, -0.5), v(0.5, -0.5), v(0.0, 0.5)];
            spawn_debug_batch(&mut app.registry, &vertices, &[0, 1, 2])
        };
        let mut sets = vec![];
        let blue = [0, 0, 255, 255];
        let at = |x: f32| glam::Mat4::from_translation(Vec3::new(x, 0.0, 0.0));
        // Draws `left` at x = -1 and `right` at x = 1 and returns the colors at their centroids.
        let mut draw = |app: &mut App, left, right| {
            let mut d = DebugDraw::default();
            d.draw_batch(left, at(-1.0), [255; 4], DebugCull::None, false, false);
            d.draw_batch(right, at(1.0), [255; 4], DebugCull::None, false, false);
            d.write(&mut app.registry, &mut sets);
            app.update();
            stats(app);
            let image = frame(app);
            let scale = SIZE as f32 / 2.0 / (3.0 * (FOV / 2.0).tan());
            let y = (SIZE as f32 / 2.0 + scale / 6.0) as u32;
            let x = |dx: f32| (SIZE as f32 / 2.0 + dx * scale) as u32;
            // Shading darkens the triangles a little; name the color by its brightest channel.
            let name = |p: [u8; 4]| match p {
                [r, _, _, _] if r > 200 => RED,
                [_, g, _, _] if g > 200 => GREEN,
                [_, _, b, _] if b > 200 => blue,
                other => other,
            };
            (name(image.pixel(x(-1.0), y)), name(image.pixel(x(1.0), y)))
        };
        let (a, b) = (make(&mut app, RED), make(&mut app, blue));
        assert_eq!(draw(&mut app, a, b), (RED, blue), "{backend:?}");
        // Appended after the others.
        let c = make(&mut app, GREEN);
        app.registry.despawn(a);
        assert_eq!(draw(&mut app, b, c), (blue, GREEN), "{backend:?}");
        // Most of the pool is freed batches now: written again without them.
        app.registry.despawn(b);
        let e = make(&mut app, RED);
        assert_eq!(draw(&mut app, c, e), (GREEN, RED), "{backend:?}");
    }
}

#[test]
fn depth_tested_text_behind_the_sphere_is_hidden_and_other_text_shows_over_it() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // 4 glyphs 0.4 m tall at distance 4.5, well inside the sphere's silhouette.
        let at = Vec3::new(-0.7, -0.2, -1.5);
        let Some(hidden) = sphere_with_debug(backend, true, |d| {
            d.text_depth_tested(at, "LUNA", GREEN, 0.4)
        }) else {
            continue;
        };
        let shown = sphere_with_debug(backend, true, |d| d.text(at, "LUNA", GREEN, 0.4)).unwrap();
        let green = |image: &Image| {
            image
                .rgba
                .chunks(4)
                .filter(|p| is_green([p[0], p[1], p[2], p[3]]))
                .count()
        };
        println!(
            "{backend:?}: {} hidden, {} shown",
            green(&hidden),
            green(&shown)
        );
        assert_eq!(green(&hidden), 0, "{backend:?}");
        assert!(green(&shown) > 10, "{backend:?}");
    }
}

/// The sphere lit from +X with `draw` adding debug geometry; the pixel at 10 pixels right of the
/// center (the lit side) and the image.
fn sphere_lit_from_the_side(
    backend: Backend,
    bindless: bool,
    draw: impl Fn(&mut DebugDraw),
) -> Option<([u8; 4], Image)> {
    let material = Material {
        base_color: [0.9, 0.9, 0.9, 1.0],
        roughness: 0.6,
        ..Material::default()
    };
    let app = new_app_with(backend, SIZE, bindless)?;
    let mut app = scene_in(
        app,
        sphere_mesh(),
        material,
        Transform::IDENTITY,
        3.0,
        [-1.0, 0.0, 0.0],
    );
    // Nothing but the sun lights the ball, so its shadow takes all of the light away.
    black_sky(&mut app);
    overlay(&mut app, |_, d| draw(d));
    app.update();
    stats(&mut app);
    let image = frame(&mut app);
    Some((image.pixel(SIZE / 2 + 10, SIZE / 2), image))
}

/// A 3 m square in the plane x = 2.5, between the light and the sphere and beside the view of it.
fn wall(d: &mut DebugDraw, cast_shadow: bool) {
    let p = |y: f32, z: f32| Vec3::new(2.5, y, z);
    let tris = [
        [p(-1.5, -1.5), p(1.5, -1.5), p(1.5, 1.5)],
        [p(-1.5, -1.5), p(1.5, 1.5), p(-1.5, 1.5)],
    ];
    for [a, b, c] in tris {
        if cast_shadow {
            d.triangle_casting_shadow(a, b, c, GREEN, true);
        } else {
            d.triangle(a, b, c, GREEN, true);
        }
    }
}

#[test]
fn a_debug_wall_casting_a_shadow_darkens_the_sphere_behind_it_and_one_that_does_not_leaves_it() {
    let _gpu = one_at_a_time();
    for (backend, bindless) in backends().into_iter().flat_map(|b| [(b, false), (b, true)]) {
        let Some((lit, plain)) = sphere_lit_from_the_side(backend, bindless, |_| {}) else {
            continue;
        };
        let (passing, image) =
            sphere_lit_from_the_side(backend, bindless, |d| wall(d, false)).unwrap();
        let (shadowed, _) = sphere_lit_from_the_side(backend, bindless, |d| wall(d, true)).unwrap();
        println!("{backend:?} bindless {bindless}: lit {lit:?}, shadowed {shadowed:?}");
        // The wall shows only right of the sphere; elsewhere the image is the plain one.
        assert_eq!(passing, lit, "{backend:?} bindless {bindless}");
        let changed = (0..SIZE * SIZE)
            .filter(|i| image.pixel(i % SIZE, i / SIZE) != plain.pixel(i % SIZE, i / SIZE))
            .map(|i| i % SIZE)
            .min();
        assert!(
            changed.is_some_and(|x| x > SIZE * 3 / 4),
            "{backend:?}: {changed:?}"
        );
        // In the shadow no light is left.
        assert!(
            luminance(shadowed) * 4 < luminance(lit),
            "{backend:?} bindless {bindless}: {shadowed:?} against {lit:?}"
        );
    }
}

#[test]
fn debug_lines_and_text_draw_over_the_sky() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        let Some(sky) = sky_with_debug(backend, |_| {}) else {
            continue;
        };
        let sky = sky.pixel(0, 0);
        let line = sky_with_debug(backend, |d| {
            d.line(
                Vec3::new(-1.0, 0.0, 0.0),
                Vec3::new(1.0, 0.0, 0.0),
                RED,
                false,
            )
        })
        .unwrap();
        let text = sky_with_debug(backend, |d| {
            d.text(Vec3::new(-1.0, 0.0, 0.0), "LUNA", RED, 0.4)
        })
        .unwrap();
        let (n_line, n_text) = (not_sky(&line, sky), not_sky(&text, sky));
        println!("{backend:?}: line {n_line} pixels, text {n_text}");
        // The line spans 2 m at distance 3: about 31 pixels in one row.
        assert!((25..=40).contains(&n_line), "{backend:?}: {n_line}");
        // On the boundary of the two middle rows.
        let red = |y| line.pixel(SIZE / 2, y)[0] > 200;
        assert!(red(SIZE / 2 - 1) || red(SIZE / 2), "{backend:?}");
        // 4 glyphs 0.4 m tall, about 6 pixels: some of their 7 x 5 cells lit.
        assert!(n_text > 40, "{backend:?}: {n_text}");
        assert!(
            text.rgba.chunks(4).any(|p| p[0] > 200 && p[2] < 40),
            "{backend:?}"
        );
    }
}

#[test]
fn a_debug_line_sits_in_the_same_place_when_the_frame_is_drawn_at_half_size() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        let shot = |scale: f32| {
            let mut app = scene_with(
                backend,
                SIZE,
                sphere_mesh(),
                Transform::from_translation([100.0, 0.0, 0.0]),
                3.0,
                [0.0, 0.0, -1.0],
            )?;
            set(&mut app, |s| s.render_scale = scale);
            // A level red line above the middle and an upright green one left of it, both tested
            // against the scene's depth.
            overlay(&mut app, |_, d| {
                d.line(
                    Vec3::new(-1.0, 0.5, 0.0),
                    Vec3::new(1.0, 0.5, 0.0),
                    RED,
                    true,
                );
                d.line(
                    Vec3::new(-0.6, -1.0, 0.0),
                    Vec3::new(-0.6, 1.0, 0.0),
                    GREEN,
                    true,
                );
            });
            app.update();
            stats(&mut app);
            Some(frame(&mut app))
        };
        let (Some(full), Some(half)) = (shot(1.0), shot(0.5)) else {
            continue;
        };
        // The row the red line is on and the column the green one is on: the middle of what each
        // adds to the sky, which has more blue than green and more green than red.
        let place = |image: &Image| {
            let (mut red, mut row, mut green, mut column) = (0.0, 0.0, 0.0, 0.0);
            for y in 0..SIZE {
                for x in 0..SIZE {
                    let p = image.pixel(x, y);
                    let r = (p[0] as f32 - p[1] as f32).max(0.0);
                    let g = (p[1] as f32 - p[2] as f32).max(0.0);
                    red += r;
                    row += r * (y as f32 + 0.5);
                    green += g;
                    column += g * (x as f32 + 0.5);
                }
            }
            (row / red, column / green, red, green)
        };
        let (a, b) = (place(&full), place(&half));
        println!(
            "{backend:?}: row, column and how much of each line: {a:?} at full size, {b:?} at half"
        );
        // Three meters off, half a meter up and 0.6 to the left.
        let scale = SIZE as f32 / 2.0 / (3.0 * (FOV / 2.0).tan());
        let (row, column) = (
            SIZE as f32 / 2.0 - 0.5 * scale,
            SIZE as f32 / 2.0 - 0.6 * scale,
        );
        for (size, at) in [("full", a), ("half", b)] {
            // A pixel of the frame drawn at half size is two of the image's.
            assert!(
                (at.0 - row).abs() < 1.0 && (at.1 - column).abs() < 1.0,
                "{backend:?}: at {size} size the lines are at row {} and column {}, not at \
                 {row} and {column}",
                at.0,
                at.1
            );
            assert!(at.2 > 1000.0 && at.3 > 1000.0, "{backend:?}: {at:?}");
        }
    }
}

#[test]
fn an_overlay_pass_reads_the_frames_depth_where_it_draws_when_the_frame_is_drawn_at_half_size() {
    // Paints green wherever the scene's depth holds a surface (reverse-Z: the sky is at 0).
    const MARK: &str = "
@group(0) @binding(0) var depth: texture_depth_2d;
@fragment
fn fs_main(@builtin(position) p: vec4f) -> @location(0) vec4f {
    if textureLoad(depth, vec2i(p.xy), 0) <= 0.0 {
        discard;
    }
    return vec4f(0.0, 1.0, 0.0, 1.0);
}";
    let _gpu = one_at_a_time();
    for backend in backends() {
        let shot = |scale: f32| {
            let mut app = scene(backend, 3.0, [0.0, 0.0, -1.0])?;
            set(&mut app, |s| s.render_scale = scale);
            slot_pass(
                &mut app,
                Slot::Overlay,
                RenderPass::FULLSCREEN,
                MARK,
                &[Binding::Target(FrameTarget::Depth)],
            );
            app.update();
            app.update();
            assert_eq!(stats(&mut app)["slot_passes"], 1, "{backend:?}");
            Some(frame(&mut app))
        };
        let (Some(full), Some(half)) = (shot(1.0), shot(0.5)) else {
            continue;
        };
        // The marked pixels: how many, and their middle.
        let marked = |image: &Image| {
            let (mut n, mut x, mut y) = (0.0, 0.0, 0.0);
            for py in 0..SIZE {
                for px in 0..SIZE {
                    if is_green(image.pixel(px, py)) {
                        n += 1.0;
                        x += px as f32 + 0.5;
                        y += py as f32 + 0.5;
                    }
                }
            }
            (n, x / n, y / n)
        };
        let (a, b) = (marked(&full), marked(&half));
        println!("{backend:?}: the mark is {a:?} at full size and {b:?} at half");
        let middle = SIZE as f32 / 2.0;
        for (size, at) in [("full", a), ("half", b)] {
            assert!(
                (at.1 - middle).abs() < 1.0 && (at.2 - middle).abs() < 1.0,
                "{backend:?}: at {size} size the mark is not on the ball: {at:?}"
            );
        }
        assert!(
            b.0 > a.0 * 0.8 && b.0 < a.0 * 1.25,
            "{backend:?}: the mark is not the ball's size: {a:?} at full size, {b:?} at half"
        );
    }
}

#[test]
fn a_half_transparent_debug_quad_blends_with_the_sky_in_srgb_encoded_values() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        let Some(sky) = sky_with_debug(backend, |_| {}) else {
            continue;
        };
        let sky = center(&sky);
        let veiled = sky_with_debug(backend, |d| quad(d, 0.0, 3.0, [0, 0, 0, 128], false)).unwrap();
        let got = center(&veiled);
        // Each encoded sky channel halved; halving linear values would land tens of levels
        // brighter.
        let want = [0, 1, 2].map(|i| (sky[i] as f32 * 127.0 / 255.0).round() as u8);
        println!("{backend:?}: sky {sky:?}, veiled {got:?}, want {want:?}");
        assert!(
            got[..3].iter().zip(&want).all(|(g, w)| g.abs_diff(*w) <= 1),
            "{backend:?}: {got:?}, want {want:?}"
        );
    }
}

/// The lit sphere of `scene` (on the bindless path when the device has it) with a vertical
/// strand of 8 segments from y = -2 to 2 through the view's center at depth `z`, 0.3 m wide,
/// read from `GpuBuffer` entities.
fn sphere_with_strand(backend: Backend, z: Option<f32>) -> Option<Image> {
    Some(frame(&mut strand_scene(backend, z)?))
}

/// The lit sphere with a vertical ribbon of strands `z` in front of its middle, or none.
fn strand_scene(backend: Backend, z: Option<f32>) -> Option<App> {
    let material = Material {
        base_color: [0.9, 0.2, 0.2, 1.0],
        roughness: 0.6,
        ..Material::default()
    };
    let app = new_app(backend, SIZE)?;
    let mut app = scene_in(
        app,
        sphere_mesh(),
        material,
        Transform::IDENTITY,
        3.0,
        [0.0, 0.0, -1.0],
    );
    if let Some(z) = z {
        let data = app.registry.register_blob(DATA_BLOB);
        let mut buffer = |bytes: &[u8]| {
            let size = bytes.len() as u32;
            let usage = GpuBuffer::STORAGE;
            let e = app.registry.spawn((GpuBuffer { size, usage },));
            app.registry.set_blob(e, data, bytes);
            Some(e)
        };
        let points: Vec<[f32; 3]> = (0..9).map(|i| [0.0, -2.0 + 0.5 * i as f32, 0.0]).collect();
        let positions = buffer(bytemuck::cast_slice(&points));
        let segments = buffer(bytemuck::cast_slice(&(0..8u32).collect::<Vec<_>>()));
        let at = glam::Mat4::from_translation(Vec3::new(0.0, 0.0, z));
        app.registry.spawn((StrandSet {
            positions,
            segments,
            world_from_local: at.to_cols_array(),
            color: [0.6, 0.3, 0.1],
            width: 0.3,
        },));
        app.update();
        assert_eq!(stats(&mut app)["strand_segments"], 8);
    }
    Some(app)
}

#[test]
fn a_spot_light_lights_a_strand_only_inside_its_cone() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // A spot a metre in front of the ribbon, in range of it. Aimed at the ribbon it lights it;
        // aimed off to one side the ribbon is outside the cone and reads as it does with no spot.
        let build = |direction: Option<[f32; 3]>| -> Option<[u8; 4]> {
            let mut app = strand_scene(backend, Some(1.5))?;
            if let Some(direction) = direction {
                app.registry.spawn((
                    Transform {
                        translation: [0.0, 0.0, 2.5],
                        ..Transform::looking_along(direction)
                    },
                    SpotLight {
                        color: [1.0, 1.0, 1.0],
                        intensity: 40.0,
                        range: 12.0,
                        inner_angle: soft_edge(0.35),
                        outer_angle: 0.35,
                        ..SpotLight::default()
                    },
                ));
            }
            app.update();
            app.update();
            Some(center(&frame(&mut app)))
        };
        let (Some(none), Some(away), Some(at)) = (
            build(None),
            build(Some([1.0, 0.0, 0.0])),
            build(Some([0.0, 0.0, -1.0])),
        ) else {
            continue;
        };
        println!(
            "{backend:?}: strand with no spot {none:?}, spot aimed away {away:?}, at it {at:?}"
        );
        assert!(
            luminance(at) > luminance(none) + 30,
            "{backend:?}: a spot aimed at the strand lights it, {at:?} against {none:?}"
        );
        assert_eq!(
            away, none,
            "{backend:?}: a spot aimed away leaves the strand as it was"
        );
    }
}

#[test]
fn strands_draw_lit_ribbons_in_front_of_the_scene_and_hide_behind_it() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        let Some(plain) = sphere_with_strand(backend, None) else {
            continue;
        };
        let front = sphere_with_strand(backend, Some(1.5)).unwrap();
        let behind = sphere_with_strand(backend, Some(-1.5)).unwrap();
        let c = center(&front);
        println!("{backend:?}: strand {c:?}, sphere {:?}", center(&plain));
        // Brown: lit by the light it faces, red over green over blue.
        assert!(
            c[0] > c[1] && c[1] > c[2] && c[0] > 60,
            "{backend:?}: {c:?}"
        );
        assert_ne!(c, center(&plain), "{backend:?}");
        // At 1.5 m from the eye a 0.3 m ribbon spans about 9 of 96 pixels; 4 off center is
        // the sphere again.
        assert_eq!(
            front.pixel(SIZE / 2 + 8, SIZE / 2),
            plain.pixel(SIZE / 2 + 8, SIZE / 2)
        );
        // Behind the sphere it is hidden; above the sphere (16 pixels high) it shows.
        assert_eq!(center(&behind), center(&plain), "{backend:?}");
        let above = SIZE / 2 - 19;
        assert_eq!(
            plain.pixel(SIZE / 2, above),
            plain.pixel(0, 0),
            "{backend:?}"
        );
        assert_ne!(
            behind.pixel(SIZE / 2, above),
            plain.pixel(0, 0),
            "{backend:?}"
        );
    }
}

#[test]
fn a_scene_without_mesh_instances_renders_only_sky() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        for bindless in [false, true] {
            let Some(mut app) = new_app_with(backend, SIZE, bindless) else {
                continue;
            };
            app.registry.spawn((
                Transform::from_translation([0.0, 0.0, 3.0]),
                Camera {
                    fov_y: FOV,
                    near: NEAR,
                    active: 1,
                    target: None,
                },
            ));
            app.registry.spawn((
                Transform::looking_along([0.0, 0.0, -1.0]),
                DirectionalLight {
                    color: [1.0; 3],
                    illuminance: 3.0,
                    ..DirectionalLight::default()
                },
            ));
            app.update();
            app.update();
            let s = stats(&mut app);
            assert_eq!(s["visible_triangles"], json!(0), "{backend:?}: {s}");
            let image = frame(&mut app);
            let sky = image.pixel(0, 0);
            assert_eq!(not_sky(&image, sky), 0, "{backend:?} bindless {bindless}");
            // A mesh asset that no instance draws changes nothing.
            spawn_mesh(&mut app.registry, &sphere_mesh());
            app.update();
            stats(&mut app);
            assert_eq!(not_sky(&frame(&mut app), sky), 0, "{backend:?}");
        }
    }
}

const RED_MATERIAL: Material = Material {
    base_color: [0.9, 0.2, 0.2, 1.0],
    emissive: [0.0; 3],
    metallic: 0.0,
    roughness: 0.6,
    base_color_tex: None,
    normal_tex: None,
    metal_rough_tex: None,
    lightmap_tex: None,
    emissive_tex: None,
    blend: Material::OPAQUE,
    alpha_cutoff: 0.0,
    shading: Material::LIT,
    distortion: 0.0,
};

/// The camera and light of `scene`, with the unit sphere in red as
/// a static instance when `sphere` (at the LOD of its source triangles), then `meshes` drawn as
/// dynamic meshes, each with its material.
fn dynamic_scene(
    backend: Backend,
    bindless: bool,
    sphere: bool,
    light: [f32; 3],
    meshes: Vec<(Dynamic, Material)>,
) -> Option<Image> {
    let mut app = new_app_with(backend, SIZE, bindless)?;
    set(&mut app, |s| s.lod_threshold_px = 0.02);
    let mesh = Some(spawn_mesh(&mut app.registry, &sphere_mesh()));
    let material = Some(app.registry.spawn((RED_MATERIAL,)));
    let n = meshes.len();
    for ((vertices, indices), m) in meshes {
        let material = Some(app.registry.spawn((m,)));
        let e = app.registry.spawn((DynamicMesh { material },));
        set_dynamic_mesh(&mut app.registry, e, &vertices, &indices);
    }
    app.registry.spawn((
        Transform::from_translation([0.0, 0.0, 3.0]),
        Camera {
            fov_y: FOV,
            near: NEAR,
            active: 1,
            target: None,
        },
    ));
    if sphere {
        app.registry
            .spawn((Transform::IDENTITY, MeshInstance { mesh, material }));
    }
    app.registry.spawn((
        Transform::looking_along(light),
        DirectionalLight {
            color: [1.0; 3],
            illuminance: 3.0,
            ..DirectionalLight::default()
        },
    ));
    app.update();
    assert_eq!(stats(&mut app)["dynamic_meshes"], json!(n));
    Some(frame(&mut app))
}

/// A dynamic mesh's vertices and indices.
type Dynamic = (Vec<DynamicVertex>, Vec<u32>);

/// The source triangles of `sphere_mesh` as a red dynamic mesh.
fn dynamic_sphere() -> (Dynamic, Material) {
    let source = builder::cube_sphere(32);
    let vertices = source
        .positions
        .iter()
        .zip(&source.normals)
        .map(|(&position, &normal)| DynamicVertex { position, normal })
        .collect();
    ((vertices, source.indices), RED_MATERIAL)
}

/// A square of `half` size at depth `z` facing +Z in green, its normals and winding facing -Z
/// when `flipped`.
fn dynamic_quad(z: f32, half: f32, flipped: bool) -> (Dynamic, Material) {
    let normal = [0.0, 0.0, if flipped { -1.0 } else { 1.0 }];
    let vertex = |x: f32, y: f32| DynamicVertex {
        position: [x * half, y * half, z],
        normal,
    };
    let indices = if flipped {
        vec![0, 2, 1, 1, 2, 3]
    } else {
        vec![0, 1, 2, 1, 3, 2]
    };
    let vertices = vec![
        vertex(-1.0, -1.0),
        vertex(1.0, -1.0),
        vertex(-1.0, 1.0),
        vertex(1.0, 1.0),
    ];
    let mesh = (vertices, indices);
    let green = Material {
        base_color: [0.1, 0.8, 0.2, 1.0],
        ..RED_MATERIAL
    };
    (mesh, green)
}

fn channel_difference(a: [u8; 4], b: [u8; 4]) -> u8 {
    (0..3).map(|i| a[i].abs_diff(b[i])).max().unwrap()
}

#[test]
fn a_dynamic_mesh_is_lit_like_the_same_static_mesh() {
    let _gpu = one_at_a_time();
    let light = [-0.5, -0.4, -1.0];
    for backend in backends() {
        for bindless in [false, true] {
            let Some(stat) = dynamic_scene(backend, bindless, true, light, vec![]) else {
                continue;
            };
            let dynamic =
                dynamic_scene(backend, bindless, false, light, vec![dynamic_sphere()]).unwrap();
            let sky = stat.pixel(0, 0);
            let covered = stat.rgba.chunks(4).filter(|p| p[..3] != sky[..3]).count();
            let differing = (0..SIZE * SIZE)
                .filter(|i| {
                    let (x, y) = (i % SIZE, i / SIZE);
                    channel_difference(stat.pixel(x, y), dynamic.pixel(x, y)) > 8
                })
                .count();
            println!(
                "{backend:?} bindless {bindless}: center {:?} vs {:?}, {differing} of {covered} \
                 pixels differ",
                center(&stat),
                center(&dynamic)
            );
            assert!(covered > 500, "{backend:?}: {covered}");
            assert!(
                channel_difference(center(&stat), center(&dynamic)) <= 2,
                "{backend:?} bindless {bindless}"
            );
            // At most a few silhouette pixels move (the static mesh is quantized).
            assert!(
                differing * 100 <= covered,
                "{backend:?} bindless {bindless}"
            );
        }
    }
}

#[test]
fn a_dynamic_quad_is_lit_on_both_sides_and_hides_behind_the_scene() {
    let _gpu = one_at_a_time();
    // The light travels away from the eye, so the side the eye sees is lit.
    let light = [0.0, 0.0, -1.0];
    for backend in backends() {
        for bindless in [false, true] {
            let Some(plain) = dynamic_scene(backend, bindless, true, light, vec![]) else {
                continue;
            };
            let scene = |meshes| dynamic_scene(backend, bindless, true, light, meshes).unwrap();
            let front = scene(vec![dynamic_quad(1.5, 0.5, false)]);
            let back = scene(vec![dynamic_quad(1.5, 0.5, true)]);
            let behind = scene(vec![dynamic_quad(-1.5, 3.0, false)]);
            let c = center(&front);
            println!(
                "{backend:?} bindless {bindless}: quad {c:?}, back {:?}",
                center(&back)
            );
            assert!(c[1] > c[0] + 40 && c[1] > c[2] + 40, "{backend:?}: {c:?}");
            assert!(
                channel_difference(c, center(&back)) <= 1,
                "{backend:?} bindless {bindless}: {:?}",
                center(&back)
            );
            // Behind the sphere the quad is hidden; beside it, where the sky was, it shows.
            assert_eq!(center(&behind), center(&plain), "{backend:?}");
            let beside = (SIZE / 2 + 22, SIZE / 2);
            assert_eq!(plain.pixel(beside.0, beside.1), plain.pixel(0, 0));
            let p = behind.pixel(beside.0, beside.1);
            assert!(p[1] > p[0] + 40, "{backend:?} bindless {bindless}: {p:?}");
        }
    }
}

#[test]
fn a_half_transparent_dynamic_quad_lets_the_ball_behind_it_show() {
    let _gpu = one_at_a_time();
    let light = [0.0, 0.0, -1.0];
    for backend in backends() {
        for bindless in [false, true] {
            let Some(plain) = dynamic_scene(backend, bindless, true, light, vec![]) else {
                continue;
            };
            let quad = |alpha: f32| {
                let (mesh, green) = dynamic_quad(1.5, 0.5, false);
                let mut material = Material {
                    blend: Material::BLEND,
                    ..green
                };
                material.base_color[3] = alpha;
                let image = dynamic_scene(backend, bindless, true, light, vec![(mesh, material)]);
                center(&image.unwrap())
            };
            let (opaque, half, ball) = (quad(1.0), quad(0.5), center(&plain));
            println!(
                "{backend:?} bindless {bindless}: ball {ball:?}, quad {opaque:?}, half {half:?}"
            );
            assert!(
                half[0] > opaque[0] + 20 && half[1] > ball[1] + 20,
                "{backend:?} bindless {bindless}: the ball shows through the quad, {half:?}"
            );
        }
    }
}

/// The middle pixel of three unlit see-through squares on the camera's axis, red nearest, then
/// green, then blue, each letting a fifth through: a dynamic mesh where `dynamic` says so and a
/// cluster sheet otherwise, spawned nearest first.
fn see_through_stack(backend: Backend, dynamic: [bool; 3]) -> Option<[u8; 4]> {
    let mut app = new_app(backend, SIZE)?;
    let sheet = Some(spawn_mesh(&mut app.registry, &sheet_mesh()));
    let colours = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    for ((z, [r, g, b]), dynamic) in [1.0, 0.0, -1.0].into_iter().zip(colours).zip(dynamic) {
        let material = Some(app.registry.spawn((Material {
            base_color: [r, g, b, 0.8],
            blend: Material::BLEND,
            shading: Material::UNLIT,
            ..Material::default()
        },)));
        if dynamic {
            let ((vertices, indices), _) = dynamic_quad(z, 1.0, false);
            let e = app.registry.spawn((DynamicMesh { material },));
            set_dynamic_mesh(&mut app.registry, e, &vertices, &indices);
        } else {
            let at = Transform::from_translation([0.0, 0.0, z]);
            let instance = MeshInstance {
                mesh: sheet,
                material,
            };
            app.registry.spawn((at, instance));
        }
    }
    app.registry.spawn((
        Transform::from_translation([0.0, 0.0, 3.0]),
        Camera {
            fov_y: FOV,
            near: NEAR,
            active: 1,
            target: None,
        },
    ));
    black_sky(&mut app);
    set_fx(&mut app, |fx| fx.bloom.bloom_intensity = 0.0);
    app.update();
    app.update();
    Some(center(&frame(&mut app)))
}

#[test]
fn a_see_through_dynamic_mesh_blends_in_depth_order_with_see_through_clusters() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        let Some(clusters) = see_through_stack(backend, [false; 3]) else {
            continue;
        };
        println!("{backend:?}: three clusters {clusters:?}");
        // The nearest lies over the middle one, which lies over the farthest.
        assert!(
            clusters[0] > clusters[1] + 40 && clusters[1] > clusters[2] + 30,
            "{backend:?}: {clusters:?}"
        );
        // A dynamic mesh between two clusters, two around one, and three alone blend as the
        // three clusters do, though the dynamic ones are listed nearest first.
        for dynamic in [[false, true, false], [true, false, true], [true; 3]] {
            let p = see_through_stack(backend, dynamic).unwrap();
            println!("{backend:?}: dynamic {dynamic:?} {p:?}");
            assert!(
                channel_difference(p, clusters) <= 2,
                "{backend:?}: dynamic {dynamic:?}, {p:?} against {clusters:?}"
            );
        }
    }
}

#[test]
fn a_dynamic_quad_is_shaded_like_the_same_sheet_whatever_its_blend_and_shading() {
    let _gpu = one_at_a_time();
    let light = [-0.5, -0.4, -1.0];
    for backend in backends() {
        let shadings = [Material::LIT, Material::UNLIT, Material::TRANSMITTING];
        for (blend, shading) in [Material::OPAQUE, Material::BLEND, Material::ADD]
            .into_iter()
            .flat_map(|b| shadings.map(|s| (b, s)))
        {
            let material = Material {
                base_color: [0.1, 0.8, 0.2, 0.5],
                blend,
                shading,
                ..RED_MATERIAL
            };
            let Some(sheet) = new_app(backend, SIZE) else {
                continue;
            };
            // One frame, as `dynamic_scene` draws.
            let mut sheet = scene_in(
                sheet,
                sheet_mesh(),
                material,
                Transform::IDENTITY,
                3.0,
                light,
            );
            let sheet = center(&frame(&mut sheet));
            let dynamic = dynamic_scene(
                backend,
                true,
                false,
                light,
                vec![(dynamic_quad(0.0, 1.0, false).0, material)],
            );
            let dynamic = center(&dynamic.unwrap());
            let named = format!("{backend:?} blend {blend} shading {shading}");
            println!("{named}: sheet {sheet:?}, dynamic {dynamic:?}");
            assert!(
                channel_difference(sheet, dynamic) <= 2,
                "{named}: {sheet:?} against {dynamic:?}"
            );
        }
    }
}

#[test]
fn a_mesh_added_where_others_were_freed_and_after_the_pools_grew_draws_the_same() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        let Some(mut app) = scene(backend, 3.0, [-0.3, -0.4, -1.0]) else {
            continue;
        };
        let reference = frame(&mut app);
        let mut instance = None;
        app.registry
            .query::<(luna_ecs::Entity, &MeshInstance)>()
            .for_each(&mut app.registry, |(e, m)| instance = Some((e, *m)));
        let (instance, first) = instance.unwrap();
        // A larger mesh grows every pool (a copy on the GPU) ...
        spawn_mesh(
            &mut app.registry,
            &builder::build(&builder::cube_sphere(48)),
        );
        app.update();
        // ... then the sphere is replaced: a small mesh takes the start of its freed ranges,
        // so the new sphere lands after the larger mesh, growing the pools again.
        app.registry.despawn(first.mesh.unwrap());
        spawn_mesh(&mut app.registry, &builder::build(&builder::cube_sphere(2)));
        app.update();
        let sphere = spawn_mesh(&mut app.registry, &sphere_mesh());
        app.registry.get_mut::<MeshInstance>(instance).unwrap().mesh = Some(sphere);
        app.update();
        let s = stats(&mut app);
        assert_eq!((&s["meshes"], &s["instances"]), (&json!(3), &json!(1)));
        let image = frame(&mut app);
        let differing = (0..SIZE * SIZE)
            .filter(|i| image.pixel(i % SIZE, i / SIZE) != reference.pixel(i % SIZE, i / SIZE))
            .count();
        println!("{backend:?}: {differing} pixels differ");
        assert_eq!(differing, 0, "{backend:?}");
    }
}

/// Spawns a pass of `kind` at `slot` running `wgsl` over `bindings`.
fn slot_pass(app: &mut App, slot: Slot, kind: u32, wgsl: &str, bindings: &[Binding]) {
    let registry = &mut app.registry;
    let shader = spawn_shader(registry, wgsl);
    let slot = slot.symbol(registry);
    let pass = registry.spawn((RenderPass {
        slot,
        kind,
        shader: Some(shader),
        ..RenderPass::default()
    },));
    set_pass_bindings(registry, pass, bindings);
}

#[test]
fn a_post_process_pass_changes_the_hdr_image_before_tonemapping() {
    // Drops the red channel of every pixel; tonemapping keeps a zero channel zero.
    const NO_RED: &str = "
@group(0) @binding(0) var hdr: texture_2d<f32>;
@fragment
fn fs_main(@builtin(position) p: vec4f) -> @location(0) vec4f {
    let c = textureLoad(hdr, vec2i(p.xy), 0);
    return vec4f(0.0, c.gba);
}";
    let _gpu = one_at_a_time();
    for backend in backends() {
        let Some(mut app) = scene(backend, 3.0, [-0.3, -0.4, -1.0]) else {
            continue;
        };
        let before = frame(&mut app);
        let hdr = [Binding::Target(FrameTarget::Hdr)];
        slot_pass(
            &mut app,
            Slot::PostProcess,
            RenderPass::FULLSCREEN,
            NO_RED,
            &hdr,
        );
        app.update();
        assert_eq!(stats(&mut app)["slot_passes"], 1, "{backend:?}");
        let after = frame(&mut app);
        let (mut red, mut changed) = (0, 0);
        for i in 0..SIZE * SIZE {
            let (b, a) = (
                before.pixel(i % SIZE, i / SIZE),
                after.pixel(i % SIZE, i / SIZE),
            );
            red += (b[0] > 0) as u32;
            if a[0] != 0 || a[1..] != b[1..] {
                changed += 1;
            }
        }
        assert!(
            red > SIZE * SIZE / 2,
            "{backend:?}: the scene has red to remove"
        );
        assert_eq!(
            changed, 0,
            "{backend:?}: pixels other than red ones changed"
        );
    }
}

#[test]
fn a_compute_pass_in_the_simulate_slot_writes_a_buffer_read_back_frames_later() {
    // Adds 1 to every word each frame.
    const ADD_ONE: &str = "
@group(0) @binding(0) var<storage, read_write> data: array<u32>;
@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id: vec3u) {
    if id.x < arrayLength(&data) { data[id.x] += 1u; }
}";
    let _gpu = one_at_a_time();
    for backend in backends() {
        let Some(mut app) = new_app(backend, 16) else {
            continue;
        };
        let registry = &mut app.registry;
        let data = registry.spawn((GpuBuffer {
            size: 256,
            usage: GpuBuffer::STORAGE,
        },));
        // Starts from the uploaded data blob.
        let blob = registry.register_blob(DATA_BLOB);
        registry.set_blob(data, blob, [7u8, 0, 0, 0].repeat(64));
        let readback = registry.spawn((GpuReadback {
            source: Some(data),
            offset: 0,
            size: 256,
        },));
        let bindings = [Binding::Resource(data)];
        slot_pass(
            &mut app,
            Slot::Simulate,
            RenderPass::COMPUTE,
            ADD_ONE,
            &bindings,
        );
        let blob = app.registry.register_blob(READBACK_BLOB);
        let mut seen = vec![];
        for _ in 0..20 {
            app.update();
            if let Some(bytes) = app.registry.blob(readback, blob) {
                let words: Vec<u32> = bytes
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|w| u32::from_le_bytes(*w))
                    .collect();
                assert_eq!(words.len(), 64, "{backend:?}");
                assert!(
                    words.iter().all(|&w| w == words[0]),
                    "{backend:?}: {words:?}"
                );
                seen.push(words[0]);
            }
        }
        // After n frames every word holds 7 + n.
        assert!(seen.len() > 10, "{backend:?}: {seen:?}");
        assert!(
            seen.iter().all(|&w| (8..=27).contains(&w)),
            "{backend:?}: {seen:?}"
        );
        assert!(
            seen.windows(2).all(|p| p[0] <= p[1]),
            "{backend:?}: {seen:?}"
        );
        assert!(seen.last() > seen.first(), "{backend:?}: {seen:?}");
    }
}

#[test]
fn a_readback_trails_its_frame_by_at_most_the_frames_in_flight_however_slow_the_gpu() {
    // Adds 1 to every word but the last two each frame, after a loop long enough that the GPU
    // takes far longer than the CPU does to record the frame. The loop's length comes from the
    // second-to-last word and its result goes to the last, so the compiler cannot drop it.
    const SLOW_ADD_ONE: &str = "
@group(0) @binding(0) var<storage, read_write> data: array<u32>;
@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id: vec3u) {
    let n = arrayLength(&data) - 2u;
    var x = id.x;
    for (var i = 0u; i < data[n]; i++) { x = x * 1664525u + 1013904223u; }
    if id.x < n { data[id.x] += 1u; }
    if id.x == 0u { data[n + 1u] = x; }
}";
    let _gpu = one_at_a_time();
    for backend in backends() {
        let Some(mut app) = new_app(backend, 16) else {
            continue;
        };
        let registry = &mut app.registry;
        let data = registry.spawn((GpuBuffer {
            size: 256,
            usage: GpuBuffer::STORAGE,
        },));
        let blob = registry.register_blob(DATA_BLOB);
        let mut words = [7u32; 64];
        words[62] = 1 << 20;
        registry.set_blob(
            data,
            blob,
            words
                .iter()
                .flat_map(|w| w.to_le_bytes())
                .collect::<Vec<_>>(),
        );
        let readback = registry.spawn((GpuReadback {
            source: Some(data),
            offset: 0,
            size: 4,
        },));
        let bindings = [Binding::Resource(data)];
        slot_pass(
            &mut app,
            Slot::Simulate,
            RenderPass::COMPUTE,
            SLOW_ADD_ONE,
            &bindings,
        );
        let blob = app.registry.register_blob(READBACK_BLOB);
        for frame in 1..=12u32 {
            app.update();
            let word = app
                .registry
                .blob(readback, blob)
                .map(|b| u32::from_le_bytes(b[..4].try_into().unwrap()));
            // The copy started after frame m holds 7 + m; frame n waited for frame n - 2.
            if frame > 2 {
                let oldest = 7 + frame - luna_rhi::FRAMES_IN_FLIGHT as u32;
                assert!(
                    word.is_some_and(|w| w >= oldest),
                    "{backend:?}: after frame {frame} the readback holds {word:?}"
                );
            }
        }
    }
}

#[test]
fn a_camera_with_a_target_texture_renders_the_scene_into_it() {
    // Shows a texture over the output, texel for pixel.
    const SHOW: &str = "
@group(0) @binding(0) var image: texture_2d<f32>;
@fragment
fn fs_main(@builtin(position) p: vec4f) -> @location(0) vec4f {
    return textureLoad(image, vec2i(p.xy), 0);
}";
    let _gpu = one_at_a_time();
    for backend in backends() {
        let Some(mut app) = scene(backend, 3.0, [-0.3, -0.4, -1.0]) else {
            continue;
        };
        // A view into a texture this small holds cascade maps of 256 texels where the main view
        // holds the setting's. With the setting at that size both views draw the sun's shadow
        // into the same maps, so the two images can be compared pixel for pixel.
        set(&mut app, |s| s.shadow_map_size = 256);
        app.update();
        app.update();
        let expected = frame(&mut app);
        // The main camera turns its back on the sphere; a second camera where it stood renders
        // into a texture that an overlay pass shows.
        let mut main = None;
        app.registry
            .query::<(luna_ecs::Entity, &Camera)>()
            .for_each(&mut app.registry, |(e, _)| main = Some(e));
        let turned = glam::Quat::from_rotation_y(std::f32::consts::PI).to_array();
        app.registry
            .get_mut::<Transform>(main.unwrap())
            .unwrap()
            .rotation = turned;
        app.update();
        let away = frame(&mut app);
        assert_ne!(center(&away), center(&expected), "{backend:?}: sky behind");
        let target = app.registry.spawn((GpuTexture {
            width: SIZE,
            height: SIZE,
            format: GpuTexture::RGBA8,
            usage: GpuTexture::RENDER_TARGET | GpuTexture::SAMPLED,
        },));
        app.registry.spawn((
            Transform::from_translation([0.0, 0.0, 3.0]),
            Camera {
                fov_y: FOV,
                near: NEAR,
                active: 1,
                target: Some(target),
            },
        ));
        let image = [Binding::Resource(target)];
        slot_pass(
            &mut app,
            Slot::Overlay,
            RenderPass::FULLSCREEN,
            SHOW,
            &image,
        );
        app.update();
        app.update();
        assert_eq!(stats(&mut app)["views"], 2, "{backend:?}");
        let shown = frame(&mut app);
        let differing = (0..SIZE * SIZE)
            .filter(|i| {
                let (a, b) = (
                    shown.pixel(i % SIZE, i / SIZE),
                    expected.pixel(i % SIZE, i / SIZE),
                );
                a.iter().zip(b).any(|(x, y)| x.abs_diff(y) > 2)
            })
            .count();
        assert_eq!(differing, 0, "{backend:?}: the target view shows the scene");
    }
}

#[test]
fn a_camera_with_a_target_takes_the_volume_it_stands_in_and_the_main_camera_does_not() {
    // Shows a texture over the output, texel for pixel.
    const SHOW: &str = "
@group(0) @binding(0) var image: texture_2d<f32>;
@fragment
fn fs_main(@builtin(position) p: vec4f) -> @location(0) vec4f {
    return textureLoad(image, vec2i(p.xy), 0);
}";
    let _gpu = one_at_a_time();
    for backend in backends() {
        let shown = |volume: bool| {
            let mut app = scene(backend, 3.0, [0.0, 0.0, -1.0])?;
            // The main camera steps well away and turns its back; a second camera where it stood
            // renders into a texture that an overlay pass shows.
            let mut main = None;
            app.registry
                .query::<(luna_ecs::Entity, &Camera)>()
                .for_each(&mut app.registry, |(e, _)| main = Some(e));
            *app.registry.get_mut::<Transform>(main.unwrap()).unwrap() = Transform {
                translation: [0.0, 0.0, 30.0],
                rotation: glam::Quat::from_rotation_y(std::f32::consts::PI).to_array(),
                ..Transform::IDENTITY
            };
            let target = app.registry.spawn((GpuTexture {
                width: SIZE,
                height: SIZE,
                format: GpuTexture::RGBA8,
                usage: GpuTexture::RENDER_TARGET | GpuTexture::SAMPLED,
            },));
            app.registry.spawn((
                Transform::from_translation([0.0, 0.0, 3.0]),
                Camera {
                    fov_y: FOV,
                    near: NEAR,
                    active: 1,
                    target: Some(target),
                },
            ));
            // A box around the second camera alone, which takes the colour out.
            if volume {
                app.registry.spawn((
                    Transform::from_translation([0.0, 0.0, 3.0]),
                    PostFxVolume {
                        half_extents: [1.0; 3],
                        ..PostFxVolume::default()
                    },
                    ColorGradingSettings {
                        saturation: 0.0,
                        override_saturation: true,
                        ..ColorGradingSettings::NEUTRAL
                    },
                ));
            }
            slot_pass(
                &mut app,
                Slot::Overlay,
                RenderPass::FULLSCREEN,
                SHOW,
                &[Binding::Resource(target)],
            );
            app.update();
            app.update();
            let stats = stats(&mut app);
            assert_eq!(stats["views"], 2, "{backend:?}");
            assert_eq!(
                stats["post_fx_volumes"], 0,
                "{backend:?}: no volume reaches the main camera"
            );
            Some(center(&frame(&mut app)))
        };
        let (Some(plain), Some(inside)) = (shown(false), shown(true)) else {
            continue;
        };
        println!(
            "{backend:?}: the target view shows the ball as {plain:?}, and {inside:?} in the volume"
        );
        assert!(
            plain[0] > plain[1] + 40,
            "{backend:?}: the ball is red: {plain:?}"
        );
        assert!(
            inside[0].abs_diff(inside[1]) <= 2 && inside[1].abs_diff(inside[2]) <= 2,
            "{backend:?}: the volume around the target's camera takes its colour out: {inside:?}"
        );
    }
}

/// The renderer's default post-process settings on its singleton.
fn set_fx(app: &mut App, f: impl FnOnce(&mut PostFx)) {
    let singleton = app.registry.singleton(RENDERER);
    let mut fx = post_fx_defaults(&app.registry);
    f(&mut fx);
    fx.insert(&mut app.registry, singleton);
}

/// The scene's sky, put on an entity of its own the first time.
fn set_sky(app: &mut App, f: impl FnOnce(&mut Sky)) {
    let mut found = None;
    app.registry
        .query::<(luna_ecs::Entity, &Sky)>()
        .for_each(&mut app.registry, |(e, _)| found = Some(e));
    let e = found.unwrap_or_else(|| app.registry.spawn((Sky::default(),)));
    f(app.registry.get_mut::<Sky>(e).unwrap());
}

/// A black sky: no indirect light reaches any surface.
fn black_sky(app: &mut App) {
    set_sky(app, |s| {
        s.zenith = [0.0; 3];
        s.horizon = [0.0; 3];
    });
}

/// A sphere lit from the front, three meters off, with `f` applied to its post-process block.
fn post_fx_scene(backend: Backend, f: impl FnOnce(&mut PostFx)) -> Option<App> {
    let mut app = scene(backend, 3.0, [0.0, 0.0, -1.0])?;
    set_fx(&mut app, f);
    // The image read back is the last frame drawn: draw one with these settings.
    app.update();
    Some(app)
}

/// How many pixels of two same-sized images differ.
fn differing(a: &Image, b: &Image) -> u32 {
    (0..SIZE)
        .flat_map(|y| (0..SIZE).map(move |x| (x, y)))
        .filter(|&(x, y)| a.pixel(x, y) != b.pixel(x, y))
        .count() as u32
}

#[test]
fn bloom_bleeds_light_out_of_the_lit_sphere() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        let Some(mut off) = post_fx_scene(backend, |_| {}) else {
            continue;
        };
        let Some(mut on) = post_fx_scene(backend, |fx| {
            // Threshold 0 blooms everything, so the test measures the chain and not the lit
            // level of this particular scene.
            fx.bloom.bloom_intensity = 2.0;
            fx.bloom.bloom_threshold = 0.0;
            fx.bloom.bloom_base_mix = 1.0;
            fx.bloom.bloom_high_mix = 1.0;
        }) else {
            continue;
        };
        let (without, with) = (frame(&mut off), frame(&mut on));
        let (a, b) = (center(&without), center(&with));
        // A pixel beside the sphere (the sky, which the bloom chain now feeds) and the center.
        let beside = (SIZE / 2 + 34, SIZE / 2);
        let (sa, sb) = (
            without.pixel(beside.0, beside.1),
            with.pixel(beside.0, beside.1),
        );
        println!("{backend:?}: center {a:?} -> {b:?}, beside {sa:?} -> {sb:?}");
        assert!(
            luminance(b) > luminance(a) + 20,
            "{backend:?}: bloom brightens the lit sphere: {a:?} -> {b:?}"
        );
        assert!(
            luminance(sb) > luminance(sa) + 5,
            "{backend:?}: bloom bleeds beside the sphere: {sa:?} -> {sb:?}"
        );
        // 96 px: a 48 x 48 chain halved to 12 has 3 mips, so bright + 2 down + 2 up.
        assert_eq!(
            stats(&mut on)["bloom_passes"],
            5,
            "{backend:?}: 48 px, 3 mips"
        );
    }
}

#[test]
fn bloom_spreads_evenly_around_a_small_light_away_from_the_corner() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // A small glowing ball in the lower right quadrant, the only thing over the threshold: its
        // glow has to come from the coarse mips, which only hold it if each one covers the whole
        // image. Behind it a black wall lit from its back, so the glow is all there is to see
        // around the ball and reads the same on every side.
        let build = |intensity: f32| -> Option<App> {
            let app = new_app(backend, SIZE)?;
            let material = Material {
                emissive: [20.0; 3],
                ..Material::default()
            };
            let ball = Transform {
                translation: [1.2, -1.2, 0.0],
                scale: [0.25; 3],
                ..Transform::IDENTITY
            };
            let mut app = scene_in(app, sphere_mesh(), material, ball, 3.0, [0.0, 0.0, 1.0]);
            let mut glowing = None;
            app.registry
                .query::<&MeshInstance>()
                .for_each(&mut app.registry, |m| glowing = Some(*m));
            let black = app.registry.spawn((Material {
                base_color: [0.0, 0.0, 0.0, 1.0],
                roughness: 1.0,
                ..Material::default()
            },));
            app.registry.spawn((
                Transform {
                    translation: [0.0, 0.0, -4.0],
                    scale: [20.0, 20.0, 0.05],
                    ..Transform::IDENTITY
                },
                MeshInstance {
                    material: Some(black),
                    ..glowing.unwrap()
                },
            ));
            set_fx(&mut app, |fx| {
                fx.bloom.bloom_intensity = intensity;
                fx.bloom.bloom_threshold = 4.0;
                fx.bloom.bloom_threshold_knee = 0.0;
                fx.bloom.bloom_base_mix = 1.0;
                fx.bloom.bloom_high_mix = 1.0;
            });
            black_sky(&mut app);
            app.update();
            Some(app)
        };
        let (Some(mut off), Some(mut on)) = (build(0.0), build(2.0)) else {
            continue;
        };
        let (without, with) = (frame(&mut off), frame(&mut on));
        // The ball's centre on screen, and how much a pixel gained from the glow.
        let centre = SIZE / 2 + (1.2 / (3.0 * (FOV / 2.0).tan()) * SIZE as f32 / 2.0) as u32;
        let gain = |x: u32, y: u32| {
            luminance(with.pixel(x, y)) as i32 - luminance(without.pixel(x, y)) as i32
        };
        // Twelve pixels out is past what the finest mip alone can reach.
        let (left, right) = (gain(centre - 12, centre), gain(centre + 12, centre));
        let (above, below) = (gain(centre, centre - 12), gain(centre, centre + 12));
        println!(
            "{backend:?}: glow left {left}, right {right}, above {above}, below {below}, far {}",
            gain(4, centre)
        );
        for (side, g) in [
            ("left", left),
            ("right", right),
            ("above", above),
            ("below", below),
        ] {
            assert!(
                g > 8,
                "{backend:?}: the glow reaches {side} of the ball, {g}"
            );
        }
        // The glow as a whole sits on the ball. Single pixels at one distance cannot say so: a
        // chain this short is made of visibly square steps.
        let (mut total, mut sum_x, mut sum_y) = (0.0, 0.0, 0.0);
        for y in 0..SIZE {
            for x in 0..SIZE {
                let g = f64::from(gain(x, y));
                total += g;
                sum_x += g * (f64::from(x) + 0.5);
                sum_y += g * (f64::from(y) + 0.5);
            }
        }
        let (mid_x, mid_y) = (sum_x / total, sum_y / total);
        let ball = f64::from(SIZE) / 2.0 * (1.0 + 1.2 / (3.0 * f64::from(FOV / 2.0).tan()));
        println!(
            "{backend:?}: the glow's middle is at {mid_x:.1}, {mid_y:.1}; the ball at {ball:.1}"
        );
        assert!(
            (mid_x - ball).abs() < 1.5 && (mid_y - ball).abs() < 1.5,
            "{backend:?}: the glow is centred on the ball at {ball:.1}: {mid_x:.1}, {mid_y:.1}"
        );
        assert_eq!(
            with.pixel(4, centre),
            without.pixel(4, centre),
            "{backend:?}: and stays around it"
        );
    }
}

#[test]
fn bloom_reaches_a_view_too_small_for_a_second_mip() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        let small = 32;
        let build = |intensity: f32| -> Option<App> {
            let mut app = scene_with(
                backend,
                small,
                sphere_mesh(),
                Transform::IDENTITY,
                3.0,
                [0.0, 0.0, -1.0],
            )?;
            set_fx(&mut app, |fx| {
                fx.bloom.bloom_intensity = intensity;
                fx.bloom.bloom_threshold = 0.0;
            });
            app.update();
            Some(app)
        };
        let (Some(mut off), Some(mut on)) = (build(0.0), build(2.0)) else {
            continue;
        };
        let (a, b) = (
            frame(&mut off).pixel(small / 2, small / 2),
            frame(&mut on).pixel(small / 2, small / 2),
        );
        println!("{backend:?}: centre {a:?} -> {b:?}");
        assert_eq!(stats(&mut on)["bloom_passes"], 1, "{backend:?}: one mip");
        assert!(
            luminance(b) > luminance(a) + 20,
            "{backend:?}: bloom brightens the lit sphere: {a:?} -> {b:?}"
        );
    }
}

#[test]
fn bloom_below_its_threshold_changes_no_pixel() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        let Some(mut off) = post_fx_scene(backend, |_| {}) else {
            continue;
        };
        let Some(mut high) = post_fx_scene(backend, |fx| {
            fx.bloom.bloom_intensity = 2.0;
            fx.bloom.bloom_threshold = 1000.0;
            fx.bloom.bloom_threshold_knee = 0.0;
        }) else {
            continue;
        };
        let (without, thresholded) = (frame(&mut off), frame(&mut high));
        assert_eq!(
            differing(&without, &thresholded),
            0,
            "{backend:?}: nothing reaches the bloom threshold"
        );
        // The chain still runs: the threshold, not a shortcut, keeps the image unchanged.
        assert_eq!(
            stats(&mut high)["bloom_passes"],
            5,
            "{backend:?}: the chain still runs"
        );
    }
}

#[test]
fn exposure_scales_the_whole_image() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        let Some(mut neutral) = post_fx_scene(backend, |_| {}) else {
            continue;
        };
        let Some(mut brighter) = post_fx_scene(backend, |fx| fx.exposure.exposure = 1.0) else {
            continue;
        };
        let Some(mut darker) = post_fx_scene(backend, |fx| fx.exposure.exposure = -1.0) else {
            continue;
        };
        let (n, b, d) = (
            frame(&mut neutral),
            frame(&mut brighter),
            frame(&mut darker),
        );
        let corner = (2, 2);
        let (sky, sky_up, sky_down) = (
            n.pixel(corner.0, corner.1),
            b.pixel(corner.0, corner.1),
            d.pixel(corner.0, corner.1),
        );
        println!("{backend:?}: sky {sky:?}, +1 EV {sky_up:?}, -1 EV {sky_down:?}");
        assert!(
            luminance(sky_up) > luminance(sky) + 20,
            "{backend:?}: one stop up brightens the sky: {sky:?} -> {sky_up:?}"
        );
        assert!(
            luminance(sky_down) + 20 < luminance(sky),
            "{backend:?}: one stop down darkens the sky: {sky:?} -> {sky_down:?}"
        );
    }
}

#[test]
fn zero_saturation_makes_the_scene_gray() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        let Some(mut gray) = post_fx_scene(backend, |fx| fx.grading.saturation = 0.0) else {
            continue;
        };
        let image = frame(&mut gray);
        let (c, s) = (center(&image), image.pixel(2, 2));
        println!("{backend:?}: center {c:?}, sky {s:?}");
        for (name, p) in [("center", c), ("sky", s)] {
            let (r, g, b) = (p[0] as i32, p[1] as i32, p[2] as i32);
            assert!(
                (r - g).abs() <= 2 && (g - b).abs() <= 2,
                "{backend:?}: {name} of a gray image is {p:?}"
            );
        }
    }
}

#[test]
fn a_vignette_darkens_the_corners_and_leaves_the_middle_alone() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        let Some(mut off) = post_fx_scene(backend, |_| {}) else {
            continue;
        };
        let Some(mut on) = post_fx_scene(backend, |fx| {
            fx.artifacts.vignette = 1.0;
            fx.artifacts.vignette_shape = 0.125;
        }) else {
            continue;
        };
        let (off, on) = (frame(&mut off), frame(&mut on));
        let corner = (1, 1);
        let middle = (SIZE / 2, SIZE / 3);
        let (c0, c1) = (off.pixel(corner.0, corner.1), on.pixel(corner.0, corner.1));
        let (m0, m1) = (off.pixel(middle.0, middle.1), on.pixel(middle.0, middle.1));
        println!("{backend:?}: corner {c0:?} -> {c1:?}, top middle {m0:?} -> {m1:?}");
        assert!(
            luminance(c1) + 60 < luminance(c0),
            "{backend:?}: the corner darkens: {c0:?} -> {c1:?}"
        );
        let (drop_corner, drop_middle) =
            (luminance(c0) - luminance(c1), luminance(m0) - luminance(m1));
        println!("{backend:?}: drop corner {drop_corner}, middle {drop_middle}");
        assert!(
            drop_middle * 2 < drop_corner,
            "{backend:?}: the middle keeps most of its light: {drop_middle} vs {drop_corner}"
        );
    }
}

#[test]
fn grading_gain_scales_the_scene_before_tone_mapping() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        let Some(mut off) = post_fx_scene(backend, |_| {}) else {
            continue;
        };
        let Some(mut half) = post_fx_scene(backend, |fx| fx.grading.gain = 0.5) else {
            continue;
        };
        let (off, half) = (frame(&mut off), frame(&mut half));
        let (a, b) = (center(&off), center(&half));
        println!("{backend:?}: center {a:?} -> gain 0.5 {b:?}");
        assert!(
            luminance(b) + 60 < luminance(a),
            "{backend:?}: half the gain darkens the sphere: {a:?} -> {b:?}"
        );
    }
}

/// A colour-grading table of `n` slices of `n` x `n` side by side, each texel `f` of the colour
/// encoded for the screen it stands for.
fn grading_table(n: u32, f: impl Fn([u8; 3]) -> [u8; 3]) -> (u32, u32, Vec<u8>) {
    let level = |i: u32| (i as f32 * 255.0 / (n - 1) as f32).round() as u8;
    let mut texels = Vec::with_capacity((4 * n * n * n) as usize);
    for g in 0..n {
        for b in 0..n {
            for r in 0..n {
                let [r, g, b] = f([level(r), level(g), level(b)]);
                texels.extend([r, g, b, 255]);
            }
        }
    }
    (n * n, n, texels)
}

/// The largest difference of any channel of any pixel between `a` and what `f` makes of `b`.
fn furthest(a: &Image, b: &Image, f: impl Fn([u8; 4]) -> [u8; 4]) -> i32 {
    (0..SIZE)
        .flat_map(|y| (0..SIZE).map(move |x| (x, y)))
        .map(|(x, y)| {
            let (p, q) = (a.pixel(x, y), f(b.pixel(x, y)));
            (0..3)
                .map(|c| (p[c] as i32 - q[c] as i32).abs())
                .max()
                .unwrap()
        })
        .max()
        .unwrap()
}

#[test]
fn an_identity_grading_table_keeps_the_image_and_a_swapping_one_swaps_red_and_blue() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        let Some(mut app) = post_fx_scene(backend, |_| {}) else {
            continue;
        };
        let plain = frame(&mut app);
        let sky = plain.pixel(2, 2);
        assert!(
            sky[2] as i32 > sky[0] as i32 + 40,
            "{backend:?}: the sky is blue, so a swap shows: {sky:?}"
        );
        for n in [16, 32] {
            let (w, h, identity) = grading_table(n, |c| c);
            let table = spawn_texture(&mut app.registry, w, h, identity);
            set_fx(&mut app, |fx| {
                fx.grading.grading_lut = Some(table);
                fx.grading.grading_lut_weight = 1.0;
            });
            app.update();
            let kept = furthest(&frame(&mut app), &plain, |p| p);
            println!("{backend:?}: {n} slices, identity: off by {kept}");
            assert!(kept <= 1, "{backend:?}: {n} slices keep the image: {kept}");
            // The same entity's texels changing is a new table.
            let (_, _, swap) = grading_table(n, |[r, g, b]| [b, g, r]);
            let blob = app.registry.register_blob(PIXELS_BLOB);
            app.registry.set_blob(table, blob, swap);
            app.update();
            let swapped = frame(&mut app);
            let off = furthest(&swapped, &plain, |[r, g, b, a]| [b, g, r, a]);
            println!("{backend:?}: {n} slices, swap: off by {off}");
            assert!(off <= 1, "{backend:?}: {n} slices swap red and blue: {off}");
            assert_eq!(
                stats(&mut app)["texture_bytes"],
                json!(4 * w * h),
                "{backend:?}: the table is counted in the VRAM cache"
            );
            // At weight 0 the table is not applied at all.
            set_fx(&mut app, |fx| fx.grading.grading_lut_weight = 0.0);
            app.update();
            assert_eq!(differing(&frame(&mut app), &plain), 0, "{backend:?}");
            app.registry.despawn(table);
        }
        // An image that is no strip of slices is no table.
        let square = spawn_texture(&mut app.registry, 4, 4, vec![255; 64]);
        set_fx(&mut app, |fx| {
            fx.grading.grading_lut = Some(square);
            fx.grading.grading_lut_weight = 1.0;
        });
        app.update();
        assert_eq!(differing(&frame(&mut app), &plain), 0, "{backend:?}");
    }
}

#[test]
fn a_volume_fades_a_grading_table_in_by_its_weight() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        let Some(mut app) = post_fx_scene(backend, |_| {}) else {
            continue;
        };
        let plain = frame(&mut app);
        let (w, h, swap) = grading_table(32, |[r, g, b]| [b, g, r]);
        let table = spawn_texture(&mut app.registry, w, h, swap);
        // Halfway in: the table replaces the defaults' none, and half its weight blends in.
        app.registry.spawn((
            Transform::from_translation([0.0, 0.0, 3.0]),
            PostFxVolume {
                bounded: false,
                blend_weight: 0.5,
                ..PostFxVolume::default()
            },
            ColorGradingSettings {
                grading_lut: Some(table),
                override_grading_lut: true,
                grading_lut_weight: 1.0,
                override_grading_lut_weight: true,
                ..ColorGradingSettings::NEUTRAL
            },
        ));
        app.update();
        let half = frame(&mut app);
        let off = furthest(&half, &plain, |[r, g, b, a]| {
            let mid = (r as u32 + b as u32).div_ceil(2) as u8;
            [mid, g, mid, a]
        });
        println!("{backend:?}: half a swap: off by {off}");
        assert!(off <= 1, "{backend:?}: red and blue meet halfway: {off}");
    }
}

#[test]
fn a_bounded_volume_changes_the_view_that_stands_in_it() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        let Some(mut app) = post_fx_scene(backend, |_| {}) else {
            continue;
        };
        let neutral = frame(&mut app);
        // The camera sits at z = 3: a box around it turns bloom on for this view only.
        let volume = app.registry.spawn((
            Transform::from_translation([0.0, 0.0, 3.0]),
            PostFxVolume {
                half_extents: [1.0; 3],
                ..PostFxVolume::default()
            },
            BloomSettings {
                bloom_intensity: 2.0,
                override_bloom_intensity: true,
                bloom_threshold: 0.0,
                override_bloom_threshold: true,
                ..BloomSettings::NEUTRAL
            },
        ));
        app.update();
        let inside = frame(&mut app);
        assert_eq!(stats(&mut app)["post_fx_volumes"], 1, "{backend:?}");
        let (a, b) = (center(&neutral), center(&inside));
        println!("{backend:?}: volume in the camera {a:?} -> {b:?}");
        assert!(
            luminance(b) > luminance(a) + 20,
            "{backend:?}: the volume blooms the view it stands in: {a:?} -> {b:?}"
        );
        // The same volume far away leaves the frame as it was.
        app.registry
            .insert(volume, (Transform::from_translation([500.0, 0.0, 0.0]),));
        app.update();
        assert_eq!(stats(&mut app)["post_fx_volumes"], 0, "{backend:?}");
        let outside = frame(&mut app);
        assert_eq!(
            differing(&neutral, &outside),
            0,
            "{backend:?}: a volume out of reach changes nothing"
        );
    }
}

#[test]
fn the_shadows_range_grades_only_the_dark_part_of_the_image() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // Lit from behind: a dark sphere against a bright sky, one pixel of each.
        let Some(mut neutral) = scene(backend, 3.0, [0.0, 0.0, 1.0]) else {
            continue;
        };
        let Some(mut graded) = scene(backend, 3.0, [0.0, 0.0, 1.0]) else {
            continue;
        };
        set_fx(&mut graded, |fx| {
            fx.grading.gain_shadows = 0.2;
            fx.grading.shadows_max = 0.2;
        });
        graded.update();
        let (a, b) = (frame(&mut neutral), frame(&mut graded));
        let (sphere_a, sphere_b) = (center(&a), center(&b));
        let corner = (2, 2);
        let (sky_a, sky_b) = (a.pixel(corner.0, corner.1), b.pixel(corner.0, corner.1));
        println!(
            "{backend:?}: dark sphere {sphere_a:?} -> {sphere_b:?}, sky {sky_a:?} -> {sky_b:?}"
        );
        assert!(
            luminance(sphere_b) < luminance(sphere_a),
            "{backend:?}: gain 0.2 in the shadows darkens the dark sphere"
        );
        assert_eq!(
            sky_a, sky_b,
            "{backend:?}: the bright sky is outside the shadows range"
        );
    }
}

/// A scene whose whole HDR image is `colour`, drawn at exposure 0 with `f` applied to its
/// post-process block.
fn flat_frame(backend: Backend, colour: [f32; 3], f: impl FnOnce(&mut PostFx)) -> Option<Image> {
    let mut app = scene(backend, 3.0, [0.0, 0.0, -1.0])?;
    let [r, g, b] = colour;
    let flat = format!(
        "
@group(0) @binding(0) var hdr: texture_2d<f32>;
@fragment
fn fs_main(@builtin(position) p: vec4f) -> @location(0) vec4f {{
    return vec4f(vec3f({r:?}, {g:?}, {b:?}) + textureLoad(hdr, vec2i(p.xy), 0).rgb * 0.0, 1.0);
}}"
    );
    slot_pass(
        &mut app,
        Slot::PostProcess,
        RenderPass::FULLSCREEN,
        &flat,
        &[Binding::Target(FrameTarget::Hdr)],
    );
    set_fx(&mut app, |fx| {
        fx.exposure.exposure = 0.0;
        f(fx);
    });
    app.update();
    Some(frame(&mut app))
}

/// The linear value an sRGB-encoded byte stands for.
fn linear(byte: u8) -> f32 {
    let c = byte as f32 / 255.0;
    match c <= 0.04045 {
        true => c / 12.92,
        false => ((c + 0.055) / 1.055).powf(2.4),
    }
}

#[test]
fn a_master_gain_scales_the_graded_image_without_moving_the_shadow_range() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // A dim red frame inside the shadow range, which is graded grey: the range takes most of
        // the red out. A master gain of four scales that result; it does not lift the frame out of
        // the range that was grading it.
        let graded = |gain: f32| {
            flat_frame(backend, [0.3, 0.05, 0.05], |fx| {
                fx.tone_mapping.tonemap = 2;
                fx.grading.saturation_shadows = 0.0;
                fx.grading.shadows_max = 0.4;
                fx.grading.gain = gain;
            })
        };
        let (Some(one), Some(four)) = (graded(1.0), graded(4.0)) else {
            continue;
        };
        let (a, b) = (center(&one), center(&four));
        println!("{backend:?}: gain 1 {a:?}, gain 4 {b:?}");
        for c in 0..3 {
            let (dim, bright) = (linear(a[c]), linear(b[c]));
            assert!(
                (bright / dim - 4.0).abs() < 0.3,
                "{backend:?}: gain 4 is four times gain 1 in channel {c}: {a:?} against {b:?}"
            );
        }
    }
}

#[test]
fn the_midtones_and_highlights_ranges_each_grade_their_own_part_of_the_image() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // Three flat grey frames, one in each range (the shadows end at 0.09 and the highlights
        // start at 0.5 and are whole from 1), shown without a tone curve so a pixel is the graded
        // value. An offset in one range moves that range's frame by that much and no other.
        let shown = |level: f32, f: fn(&mut PostFx)| {
            let image = flat_frame(backend, [level; 3], |fx| {
                fx.tone_mapping.tonemap = 2;
                f(fx);
            })?;
            Some(linear(center(&image)[0]))
        };
        let mut graded = vec![];
        for level in [0.0, 0.3, 1.0] {
            let (Some(plain), Some(midtones), Some(highlights)) = (
                shown(level, |_| {}),
                shown(level, |fx| fx.grading.offset_midtones = 0.2),
                shown(level, |fx| fx.grading.offset_highlights = -0.5),
            ) else {
                break;
            };
            graded.push([plain, midtones, highlights]);
        }
        let [dark, middle, bright] = graded[..] else {
            continue;
        };
        println!(
            "{backend:?}: plain, midtones lifted, highlights lowered: dark {dark:?}, middle \
             {middle:?}, bright {bright:?}"
        );
        let near = |a: f32, b: f32| (a - b).abs() < 0.02;
        assert!(
            near(middle[0], 0.3) && near(middle[1], 0.5),
            "{backend:?}: the midtones' offset lifts the middle frame: {middle:?}"
        );
        assert!(
            dark[1] == dark[0] && bright[1] == bright[0],
            "{backend:?}: and no other: dark {dark:?}, bright {bright:?}"
        );
        assert!(
            near(bright[0], 1.0) && near(bright[2], 0.5),
            "{backend:?}: the highlights' offset lowers the bright frame: {bright:?}"
        );
        assert!(
            dark[2] == dark[0] && middle[2] == middle[0],
            "{backend:?}: and no other: dark {dark:?}, middle {middle:?}"
        );
    }
}

#[test]
fn the_neutral_tone_mapping_mode_draws_its_own_curve() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // Hable's curve with the Neutral mode's constants and a white point of 5.3, worked out
        // by hand for three grey levels: middle grey stays where it is, 1.0 lands on the
        // shoulder at 0.631, and the white point is white. ACES puts 1.0 at 232 and no curve at
        // 255, so 208 is this mode's alone.
        let mut bytes = vec![];
        for level in [0.18, 1.0, 5.3] {
            let Some(image) = flat_frame(backend, [level; 3], |fx| fx.tone_mapping.tonemap = 1)
            else {
                break;
            };
            bytes.push(center(&image)[0]);
        }
        let [grey, one, white] = bytes[..] else {
            continue;
        };
        println!("{backend:?}: 0.18, 1.0 and 5.3 draw as {grey}, {one} and {white}");
        for (drawn, wanted) in [(grey, 118u8), (one, 208), (white, 255)] {
            assert!(
                drawn.abs_diff(wanted) <= 2,
                "{backend:?}: {grey}, {one}, {white} against 118, 208, 255"
            );
        }
    }
}

#[test]
fn film_grain_adds_noise_without_moving_the_brightness() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        let Some(mut off) = post_fx_scene(backend, |_| {}) else {
            continue;
        };
        let Some(mut on) = post_fx_scene(backend, |fx| {
            fx.artifacts.grain = 0.15;
            fx.artifacts.grain_size = 1.0 / SIZE as f32;
            fx.artifacts.grain_speed = 1.0;
        }) else {
            continue;
        };
        let (without, with) = (frame(&mut off), frame(&mut on));
        let changed = differing(&without, &with);
        let mean = |i: &Image| {
            let mut sum = 0u64;
            for y in 0..SIZE {
                for x in 0..SIZE {
                    sum += u64::from(luminance(i.pixel(x, y)));
                }
            }
            sum as f64 / f64::from(SIZE * SIZE)
        };
        let (m0, m1) = (mean(&without), mean(&with));
        println!("{backend:?}: {changed} pixels changed, mean {m0:.2} -> {m1:.2}");
        assert!(
            changed > SIZE * SIZE / 4,
            "{backend:?}: grain touches most of the frame, {changed} pixels"
        );
        assert!(
            (m0 - m1).abs() < 6.0,
            "{backend:?}: grain has no bias, {m0:.2} vs {m1:.2}"
        );
    }
}

#[test]
fn film_grain_comes_in_particles_as_big_as_its_size() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // How many pixels of the sky's top rows are the same as their right-hand neighbour: a
        // particle several pixels across makes most of them so, a one-pixel particle few.
        let alike = |size: f32| -> Option<u32> {
            let mut app = post_fx_scene(backend, |fx| {
                fx.artifacts.grain = 0.3;
                fx.artifacts.grain_size = size / SIZE as f32;
            })?;
            let image = frame(&mut app);
            let pairs = (0..12).flat_map(|y| (0..SIZE - 1).map(move |x| (x, y)));
            Some(
                pairs
                    .filter(|&(x, y)| image.pixel(x, y) == image.pixel(x + 1, y))
                    .count() as u32,
            )
        };
        let (Some(fine), Some(coarse)) = (alike(1.0), alike(4.0)) else {
            continue;
        };
        let pairs = 12 * (SIZE - 1);
        println!("{backend:?}: {fine} of {pairs} neighbours alike at size 1, {coarse} at size 4");
        assert!(
            coarse * 2 > pairs && coarse > fine * 2,
            "{backend:?}: bigger particles, {fine} against {coarse} of {pairs}"
        );
    }
}

#[test]
fn a_weak_chromatic_aberration_still_fringes_the_edges() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // Weak enough that no channel moves a whole pixel anywhere in the frame.
        let (Some(mut off), Some(mut on)) = (
            post_fx_scene(backend, |_| {}),
            post_fx_scene(backend, |fx| {
                fx.artifacts.chromatic_aberration = 0.8 / SIZE as f32
            }),
        ) else {
            continue;
        };
        let changed = differing(&frame(&mut off), &frame(&mut on));
        println!("{backend:?}: {changed} pixels show a fringe");
        assert!(
            changed > 20,
            "{backend:?}: the ball's edge fringes, {changed} pixels changed"
        );
    }
}

#[test]
fn chromatic_aberration_shifts_the_colour_channels_apart() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // A checkerboard gives the channels something to disagree about: a flat sky would not.
        let Some(mut off) = new_app(backend, SIZE) else {
            continue;
        };
        let texture = spawn_texture(
            &mut off.registry,
            64,
            64,
            checker(64, 4, [[230, 40, 40, 255], [40, 60, 230, 255]]),
        );
        let material = Material {
            base_color: [1.0; 4],
            base_color_tex: Some(texture),
            ..Material::default()
        };
        let mut off = scene_in(
            off,
            sphere_mesh(),
            material,
            Transform::IDENTITY,
            3.0,
            [0.0, 0.0, -1.0],
        );
        let mut on = new_app(backend, SIZE).unwrap();
        let texture = spawn_texture(
            &mut on.registry,
            64,
            64,
            checker(64, 4, [[230, 40, 40, 255], [40, 60, 230, 255]]),
        );
        let material = Material {
            base_color: [1.0; 4],
            base_color_tex: Some(texture),
            ..Material::default()
        };
        let mut on = scene_in(
            on,
            sphere_mesh(),
            material,
            Transform::IDENTITY,
            3.0,
            [0.0, 0.0, -1.0],
        );
        set_fx(&mut on, |fx| fx.artifacts.chromatic_aberration = 0.25);
        on.update();
        let (without, with) = (frame(&mut off), frame(&mut on));
        let changed = differing(&without, &with);
        println!("{backend:?}: {changed} pixels show a fringe");
        assert!(
            changed > 200,
            "{backend:?}: the checker edges fringe, {changed} pixels changed"
        );
    }
}

#[test]
fn chromatic_aberration_keeps_the_lens_flare_and_the_sharpening_in_red_and_blue() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // `aberration` pixels apart at the frame's edge.
        let shot = |aberration: f32, flare: f32, sharpen: f32| {
            let mut app = scene(backend, 4.0, [0.55, 0.0, 1.0])?;
            set_fx(&mut app, |fx| {
                fx.bloom.bloom_intensity = 0.0;
                fx.artifacts.chromatic_aberration = aberration / SIZE as f32;
                fx.artifacts.lens_flare = flare;
                fx.antialiasing.sharpen = sharpen;
            });
            app.update();
            app.update();
            Some(frame(&mut app))
        };
        let (Some(plain), Some(plain_flare), Some(split), Some(split_flare), Some(split_sharp)) = (
            shot(0.0, 0.0, 0.0),
            shot(0.0, 1.0, 0.0),
            shot(0.8, 0.0, 0.0),
            shot(0.8, 1.0, 0.0),
            shot(0.8, 0.0, 1.0),
        ) else {
            continue;
        };
        // The middle of the second ghost, over flat sky: the aberration has nothing to shift
        // there, so what the flare adds is the same with it and without it.
        // The sun is 0.55 / tan(FOV / 2) of half the frame left of the middle, and that ghost 0.7
        // times as far to the right.
        let x = (SIZE as f32 * (0.5 + 0.7 * 0.5 * 0.55 / (FOV / 2.0).tan())) as u32;
        let y = SIZE / 2;
        let gain = |a: &Image, b: &Image| {
            let (a, b) = (a.pixel(x, y), b.pixel(x, y));
            [0, 1, 2].map(|c| b[c] as i32 - a[c] as i32)
        };
        let (without, with) = (gain(&plain, &plain_flare), gain(&split, &split_flare));
        println!("{backend:?}: the flare adds {without:?}, and {with:?} under aberration");
        assert!(without[0] > 8 && without[2] > 4, "{backend:?}: {without:?}");
        for c in 0..3 {
            assert!(
                (without[c] - with[c]).abs() <= 2,
                "{backend:?}: the aberration changes what the flare adds: {without:?} to {with:?}"
            );
        }
        // Sharpening steepens the ball's edge in every channel, the two the aberration reads
        // apart included.
        let red = (0..SIZE * SIZE)
            .filter(|i| {
                split.pixel(i % SIZE, i / SIZE)[0] != split_sharp.pixel(i % SIZE, i / SIZE)[0]
            })
            .count();
        println!("{backend:?}: sharpening moves the red of {red} pixels under aberration");
        assert!(
            red > 20,
            "{backend:?}: the aberration drops the sharpening's red, {red} pixels"
        );
    }
}

#[test]
fn the_screen_effects_look_the_same_drawn_at_half_the_render_scale() {
    let _gpu = one_at_a_time();
    // Drawing at half the render scale loses detail with or without an effect; an effect whose
    // lengths are shares of the frame adds at most a quarter of what it does to that loss, and the
    // half-scale frame is nearer the effect at its own length than at twice it -- which is what a
    // length counted in the frame's pixels would draw there.
    // The mean difference of every channel between two frames.
    let difference = |a: &Image, b: &Image| -> f64 {
        let pixels = (0..SIZE).flat_map(|y| (0..SIZE).map(move |x| (x, y)));
        let total: u32 = pixels
            .map(|(x, y)| {
                let (p, q) = (a.pixel(x, y), b.pixel(x, y));
                (0..3).map(|c| u32::from(p[c].abs_diff(q[c]))).sum::<u32>()
            })
            .sum();
        f64::from(total) / f64::from(SIZE * SIZE)
    };
    // Each effect at `k` times its length on the screen.
    type Effect = fn(&mut PostFx, f32);
    let effects: [(&str, Effect); 4] = [
        ("depth of field", |fx, k| {
            fx.depth_of_field.dof_focus = 60.0;
            fx.depth_of_field.dof_blur = 0.04 * k;
        }),
        ("motion blur", |fx, k| {
            fx.motion_blur.motion_blur = k / 60.0;
            fx.motion_blur.motion_blur_max = 0.5;
        }),
        ("film grain", |fx, k| {
            fx.artifacts.grain = 0.3;
            fx.artifacts.grain_size = 0.1 * k;
            fx.artifacts.grain_speed = 0.0;
        }),
        ("chromatic aberration", |fx, k| {
            fx.artifacts.chromatic_aberration = 0.1 * k
        }),
    ];
    for backend in backends() {
        for (name, effect) in effects {
            // The checkered ball, sliding a meter to the middle in the last frame.
            let shot = |scale: f32, k: f32| -> Option<Image> {
                let mut app = checker_ball(backend)?;
                set(&mut app, |s| s.render_scale = scale);
                set_fx(&mut app, |fx| {
                    fx.bloom.bloom_intensity = 0.0;
                    if k > 0.0 {
                        effect(fx, k);
                    }
                });
                let mut instances = vec![];
                app.registry
                    .query::<(luna_ecs::Entity, &MeshInstance)>()
                    .for_each(&mut app.registry, |(e, _)| instances.push(e));
                for x in [-1.0, 0.0] {
                    app.registry
                        .get_mut::<Transform>(instances[0])
                        .unwrap()
                        .translation = [x, 0.0, 0.0];
                    app.update();
                }
                Some(frame(&mut app))
            };
            let (Some(off), Some(full), Some(twice), Some(half_off), Some(half)) = (
                shot(1.0, 0.0),
                shot(1.0, 1.0),
                shot(1.0, 2.0),
                shot(0.5, 0.0),
                shot(0.5, 1.0),
            ) else {
                break;
            };
            let effect = difference(&off, &full);
            let scales = difference(&full, &half);
            let plain = difference(&off, &half_off);
            let doubled = difference(&twice, &half);
            println!(
                "{backend:?}: {name} changes the frame by {effect:.2}; half the render scale \
                 differs by {scales:.2} with it, by {plain:.2} without it, and by {doubled:.2} \
                 from the effect twice as long"
            );
            assert!(effect > 5.0, "{backend:?}: {name} shows, {effect:.2}");
            assert!(
                scales <= plain + 0.25 * effect,
                "{backend:?}: {name} at half the render scale differs by {scales:.2}, more than \
                 {plain:.2} and a quarter of {effect:.2}"
            );
            assert!(
                scales < doubled,
                "{backend:?}: {name} at half the render scale looks twice as long, {scales:.2} \
                 from its own length and {doubled:.2} from twice it"
            );
        }
    }
}

#[test]
fn a_screen_fade_takes_the_frame_to_black() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        let Some(mut half) = post_fx_scene(backend, |fx| fx.artifacts.fade = 0.5) else {
            continue;
        };
        let Some(mut black) = post_fx_scene(backend, |fx| fx.artifacts.fade = 1.0) else {
            continue;
        };
        let (neutral, half) = {
            let Some(mut n) = post_fx_scene(backend, |_| {}) else {
                continue;
            };
            (frame(&mut n), frame(&mut half))
        };
        let black = frame(&mut black);
        let (n, h, z) = (center(&neutral), center(&half), center(&black));
        println!("{backend:?}: {n:?} -> half {h:?} -> black {z:?}");
        assert!(
            luminance(h) < luminance(n),
            "{backend:?}: half a fade is darker"
        );
        assert_eq!(z, [0, 0, 0, 255], "{backend:?}: a full fade is black");
    }
}

/// Puts `fog` over the scene, on the one entity that holds it.
fn set_fog(app: &mut App, fog: Fog) {
    let mut held = None;
    app.registry
        .query::<(luna_ecs::Entity, &Fog)>()
        .for_each(&mut app.registry, |(e, _)| held = Some(e));
    match held {
        Some(e) => *app.registry.get_mut::<Fog>(e).unwrap() = fog,
        None => {
            app.registry.spawn((fog,));
        }
    }
}

/// A sphere lit from the front, three meters off, in `fog`.
fn fog_scene(backend: Backend, fog: Fog) -> Option<App> {
    let mut app = scene(backend, 3.0, [0.0, 0.0, -1.0])?;
    set_fog(&mut app, fog);
    app.update();
    Some(app)
}

/// Where point `p` lands in a frame of `scene`'s size, seen from `eye` on the Z axis looking down
/// -Z.
fn pixel_seen_from(eye: f32, p: Vec3) -> (u32, u32) {
    let scale = 1.0 / (FOV / 2.0).tan() / (eye - p.z);
    let x = (p.x * scale * 0.5 + 0.5) * SIZE as f32;
    let y = (0.5 - p.y * scale * 0.5) * SIZE as f32;
    (x as u32, y as u32)
}

#[test]
fn fog_fills_the_distance_with_its_colour() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        let Some(mut off) = scene(backend, 3.0, [0.0, 0.0, -1.0]) else {
            continue;
        };
        let Some(mut on) = fog_scene(
            backend,
            Fog {
                density: 0.35,
                color: [0.9, 0.9, 1.0],
                ..Fog::default()
            },
        ) else {
            continue;
        };
        let (without, with) = (frame(&mut off), frame(&mut on));
        let (s0, s1) = (center(&without), center(&with));
        println!("{backend:?}: sphere {s0:?} -> {s1:?}");
        // The fog is nearly white and the sphere red: its green and blue rise towards the fog's.
        assert!(
            s1[1] > s0[1] + 10 && s1[2] > s0[2] + 10,
            "{backend:?}: fog mixes its colour into the geometry, {s0:?} -> {s1:?}"
        );
    }
}

#[test]
fn the_sky_at_the_horizon_in_dense_fog_reads_the_fogs_radiance() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // Orange fog against the blue sky, so whichever of the two a pixel shows is plain.
        let fog = Fog {
            density: 2.0,
            color: [0.9, 0.6, 0.3],
            ..Fog::default()
        };
        let Some(mut clear) = scene(backend, 3.0, [0.0, 0.0, -1.0]) else {
            continue;
        };
        let Some(mut app) = fog_scene(backend, fog) else {
            continue;
        };
        // A debug view is tone mapped without the artist's exposure, so the lit frame it is
        // compared with is drawn at none either.
        set_fx(&mut app, |fx| fx.exposure.exposure = 0.0);
        app.update();
        // The left edge of the middle row looks level, past the ball, at nothing.
        let horizon = (1, SIZE / 2);
        let sky = frame(&mut clear).pixel(horizon.0, horizon.1);
        let lit = frame(&mut app).pixel(horizon.0, horizon.1);
        set(&mut app, |s| s.debug_view = DebugView::Fog as u32);
        app.update();
        let radiance = frame(&mut app).pixel(horizon.0, horizon.1);
        println!("{backend:?}: the horizon reads {lit:?}, the fog {radiance:?}, the sky {sky:?}");
        assert!(
            (0..3).all(|c| lit[c].abs_diff(radiance[c]) <= 1),
            "{backend:?}: the horizon {lit:?} is not the fog's radiance {radiance:?}"
        );
        assert!(
            lit[0] > sky[0] + 40,
            "{backend:?}: the horizon {lit:?} still shows the sky {sky:?}"
        );
    }
}

#[test]
fn the_sky_straight_up_through_thin_fog_keeps_its_colour() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // The middle pixel looks straight up. Fog that thins with height holds little above the
        // eye, so the zenith keeps its colour; the same fog without the thinning is endless above
        // it too and hides the sky.
        let zenith = |fog: Option<Fog>| -> Option<[u8; 4]> {
            let mut app = scene(backend, 3.0, [0.0, 0.0, -1.0])?;
            let camera = camera_of(&mut app);
            *app.registry.get_mut::<Transform>(camera).unwrap() = Transform {
                translation: [0.0, 0.0, 3.0],
                ..Transform::looking_along([0.0, 1.0, 0.0])
            };
            if let Some(fog) = fog {
                set_fog(&mut app, fog);
            }
            app.update();
            app.update();
            Some(center(&frame(&mut app)))
        };
        let thin = Fog {
            density: 0.01,
            color: [0.9, 0.6, 0.3],
            height_falloff: 0.5,
            ..Fog::default()
        };
        let (Some(sky), Some(through_thin), Some(through_even)) = (
            zenith(None),
            zenith(Some(thin)),
            zenith(Some(Fog {
                height_falloff: 0.0,
                ..thin
            })),
        ) else {
            continue;
        };
        println!(
            "{backend:?}: the zenith reads {sky:?} clear, {through_thin:?} through thin fog, \
             {through_even:?} through even fog"
        );
        assert!(
            (0..3).all(|c| sky[c].abs_diff(through_thin[c]) <= 4),
            "{backend:?}: thin fog hides the zenith, {sky:?} -> {through_thin:?}"
        );
        assert!(
            through_even[0] > sky[0] + 40,
            "{backend:?}: fog that does not thin leaves the zenith clear, {sky:?} -> {through_even:?}"
        );
    }
}

#[test]
fn fog_hides_no_more_than_its_maximum_opacity_and_holds_nothing_past_its_cutoff() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        let fog = Fog {
            density: 0.35,
            color: [0.9, 0.9, 1.0],
            ..Fog::default()
        };
        let read = |fog: Option<Fog>| -> Option<[u8; 4]> {
            let mut app = scene(backend, 3.0, [0.0, 0.0, -1.0])?;
            if let Some(fog) = fog {
                set_fog(&mut app, fog);
            }
            app.update();
            Some(center(&frame(&mut app)))
        };
        let (Some(clear), Some(whole), Some(capped), Some(cut)) = (
            read(None),
            read(Some(fog)),
            read(Some(Fog {
                max_opacity: 0.2,
                ..fog
            })),
            // The ball is two meters off at its nearest: fog that ends half a meter out covers a
            // quarter of the way to it.
            read(Some(Fog {
                cutoff_distance: 0.5,
                ..fog
            })),
        ) else {
            continue;
        };
        println!(
            "{backend:?}: the ball reads {clear:?} clear, {whole:?} in fog, {capped:?} capped, {cut:?} cut off"
        );
        // The ball is red and the fog nearly white: the green says how much of the fog it shows.
        assert!(
            whole[1] > capped[1] + 10,
            "{backend:?}: {whole:?} -> {capped:?}"
        );
        assert!(
            capped[1] > clear[1] + 3,
            "{backend:?}: {clear:?} -> {capped:?}"
        );
        assert!(whole[1] > cut[1] + 10, "{backend:?}: {whole:?} -> {cut:?}");
        assert!(cut[1] > clear[1] + 3, "{backend:?}: {clear:?} -> {cut:?}");
    }
}

#[test]
fn a_fog_raised_to_height_100_fogs_a_scene_built_there() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // The ball and its camera a hundred meters up, in fog that thins fast above its own
        // height: anchored there it fogs them, anchored at the ground it reaches nothing so high.
        let read = |height: Option<f32>| -> Option<[u8; 4]> {
            let mut app = scene(backend, 3.0, [0.0, 0.0, -1.0])?;
            each::<Transform>(&mut app, |t| t.translation[1] += 100.0);
            if let Some(height) = height {
                set_fog(
                    &mut app,
                    Fog {
                        density: 0.35,
                        color: [0.9, 0.9, 1.0],
                        height,
                        height_falloff: 1.0,
                        ..Fog::default()
                    },
                );
            }
            app.update();
            app.update();
            Some(center(&frame(&mut app)))
        };
        let (Some(clear), Some(up_there), Some(on_the_ground)) =
            (read(None), read(Some(100.0)), read(Some(0.0)))
        else {
            continue;
        };
        println!(
            "{backend:?}: the ball reads {clear:?} clear, {up_there:?} in fog at its height, {on_the_ground:?} in fog at the ground"
        );
        assert!(
            up_there[1] > clear[1] + 10 && up_there[2] > clear[2] + 10,
            "{backend:?}: fog at the ball's height does not fog it, {clear:?} -> {up_there:?}"
        );
        assert!(
            (0..3).all(|c| on_the_ground[c].abs_diff(clear[c]) <= 1),
            "{backend:?}: fog at the ground reaches a hundred meters up, {clear:?} -> {on_the_ground:?}"
        );
    }
}

/// In fog lit by nothing, an opaque ball giving off `glow` on the left of the frame, and on the
/// right whatever `add` puts there: what the right reads at `right`, and the ball's middle. The
/// ball is two meters to the side and ten off, so its nearest point is 9.2 meters away, and the fog
/// changes it plainly.
fn beside_an_opaque_ball_in_fog(
    backend: Backend,
    glow: [f32; 3],
    add: impl FnOnce(&mut App, luna_ecs::Entity),
    right: Vec3,
) -> Option<([u8; 4], [u8; 4])> {
    let mut app = new_app(backend, SIZE)?;
    let mesh = spawn_mesh(&mut app.registry, &sphere_mesh());
    let opaque = app.registry.spawn((Material {
        base_color: [0.0, 0.0, 0.0, 1.0],
        emissive: glow,
        ..Material::default()
    },));
    app.registry.spawn((
        Transform::from_translation([0.0, 0.0, 10.0]),
        Camera {
            fov_y: FOV,
            near: NEAR,
            active: 1,
            target: None,
        },
    ));
    app.registry.spawn((
        Transform::from_translation([-2.0, 0.0, 0.0]),
        MeshInstance {
            mesh: Some(mesh),
            material: Some(opaque),
        },
    ));
    add(&mut app, mesh);
    // No sky light either: every surface shows what it gives off and nothing else.
    black_sky(&mut app);
    app.update();
    let (bx, by) = pixel_seen_from(10.0, Vec3::new(-2.0, 0.0, 0.0));
    let clear = frame(&mut app).pixel(bx, by);
    set_fog(
        &mut app,
        Fog {
            density: 0.08,
            color: [0.2, 0.5, 0.9],
            ..Fog::default()
        },
    );
    app.update();
    app.update();
    let image = frame(&mut app);
    let (x, y) = pixel_seen_from(10.0, right);
    let opaque = image.pixel(bx, by);
    assert!(
        opaque[2] > clear[2] + 20,
        "{backend:?}: the fog does not reach the opaque ball, {clear:?} -> {opaque:?}"
    );
    Some((image.pixel(x, y), opaque))
}

#[test]
fn glass_at_a_distance_is_fogged_like_an_opaque_surface_at_that_distance() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // The same ball mirrored to the right, giving off the same light, all but opaque and
        // drawn as glass: fogged as the opaque one is, the two read alike.
        let glow = [1.0, 0.2, 0.1];
        let glass = |app: &mut App, mesh| {
            let material = app.registry.spawn((Material {
                base_color: [0.0, 0.0, 0.0, 0.99],
                blend: Material::BLEND,
                emissive: glow,
                shading: Material::UNLIT,
                ..Material::default()
            },));
            app.registry.spawn((
                Transform::from_translation([2.0, 0.0, 0.0]),
                MeshInstance {
                    mesh: Some(mesh),
                    material: Some(material),
                },
            ));
        };
        let right = Vec3::new(2.0, 0.0, 0.0);
        let Some((glass, opaque)) = beside_an_opaque_ball_in_fog(backend, glow, glass, right)
        else {
            continue;
        };
        println!("{backend:?}: the glass reads {glass:?}, the opaque ball {opaque:?}");
        assert!(
            (0..3).all(|c| glass[c].abs_diff(opaque[c]) <= 3),
            "{backend:?}: glass {glass:?} is not fogged as the opaque ball {opaque:?} is"
        );
    }
}

#[test]
fn a_strand_is_fogged_like_an_opaque_surface_at_its_distance() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // Lit by nothing, under a black sky, a strand is black, and so is the ball. The ribbon is
        // placed as far from the eye as the ball's nearest point.
        let glow = [0.0; 3];
        let ball = (4.0f32 + 100.0).sqrt() - 1.0;
        let z = 10.0 - (ball * ball - 4.0).sqrt();
        let right = Vec3::new(2.0, 0.0, z);
        let strand = |app: &mut App, _| {
            spawn_strand(app, right);
            each::<StrandSet>(app, |s| s.width = 1.0);
        };
        let Some((strand, opaque)) = beside_an_opaque_ball_in_fog(backend, glow, strand, right)
        else {
            continue;
        };
        println!("{backend:?}: the strand reads {strand:?}, the opaque ball {opaque:?}");
        assert!(
            (0..3).all(|c| strand[c].abs_diff(opaque[c]) <= 3),
            "{backend:?}: the strand {strand:?} is not fogged as the opaque ball {opaque:?} is"
        );
    }
}

/// The fog's radiance where the frame looks past a light at the origin, from six meters, through
/// black fog that holds nothing but what the light scatters: at each of `points`, which lie in the
/// plane of the light across the view.
fn glow_around(
    backend: Backend,
    light: impl luna_ecs::Bundle,
    points: &[Vec3],
) -> Option<Vec<u32>> {
    let mut app = new_app(backend, SIZE)?;
    app.registry.spawn((
        Transform::from_translation([0.0, 0.0, 6.0]),
        Camera {
            fov_y: FOV,
            near: NEAR,
            active: 1,
            target: None,
        },
    ));
    app.registry.spawn(light);
    set_fog(
        &mut app,
        Fog {
            density: 0.15,
            color: [0.0; 3],
            ..Fog::default()
        },
    );
    app.update();
    app.update();
    let image = frame(&mut app);
    Some(
        points
            .iter()
            .map(|&p| {
                let (x, y) = pixel_seen_from(6.0, p);
                luminance(image.pixel(x, y))
            })
            .collect(),
    )
}

#[test]
fn a_lamp_in_fog_glows_around_it_up_to_its_range_and_no_further() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // Rays passing a meter from the lamp cross the air it lights; rays passing two and a half
        // meters off cross none of it, its range being two.
        let lamp = (
            Transform::IDENTITY,
            PointLight {
                color: [1.0; 3],
                intensity: 20.0,
                range: 2.0,
                cast_shadows: false,
                ..PointLight::default()
            },
        );
        let points = [Vec3::new(1.0, 0.0, 0.0), Vec3::new(2.6, 0.0, 0.0)];
        let Some(read) = glow_around(backend, lamp, &points) else {
            continue;
        };
        println!("{backend:?}: the fog reads {read:?} a meter and two and a half meters off");
        assert!(
            read[0] > 30,
            "{backend:?}: the lamp does not light the fog, {read:?}"
        );
        assert_eq!(
            read[1], 0,
            "{backend:?}: the glow reaches past the lamp's range"
        );
    }
}

#[test]
fn a_spots_glow_in_fog_keeps_to_its_cone() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // A spot two meters up shining straight down in a narrow cone. Below it the air is in
        // its cone; as far off to its side, level with it, it is out of the cone though well in
        // its range, and a lamp would light it just the same.
        let spot = (
            Transform {
                translation: [0.0, 2.0, 0.0],
                ..Transform::looking_along([0.0, -1.0, 0.0])
            },
            SpotLight {
                intensity: 40.0,
                range: 4.0,
                outer_angle: 0.3,
                inner_angle: 0.2,
                cast_shadows: false,
                ..SpotLight::default()
            },
        );
        let points = [Vec3::new(0.0, 0.5, 0.0), Vec3::new(1.5, 2.0, 0.0)];
        let Some(read) = glow_around(backend, spot, &points) else {
            continue;
        };
        println!("{backend:?}: the fog reads {read:?} in the cone and beside it");
        assert!(
            read[0] > 30,
            "{backend:?}: the spot does not light the fog, {read:?}"
        );
        assert!(
            read[1] * 4 < read[0],
            "{backend:?}: the glow spills out of the cone, {read:?}"
        );
    }
}

#[test]
fn the_suns_disc_is_drawn_in_the_sky_and_lights_nothing() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // A sun to the left of the view, so its disc and the ball are both on screen. The disc is
        // the sun's own light, which reaches the ball as a light: the sky the ball takes its
        // indirect light from has no disc in it, so the ball is the same with one and without.
        let light = Vec3::new(0.8, -0.2, 1.0);
        let shoot = |disc: f32| {
            let mut app = scene(backend, 3.0, light.to_array())?;
            set_sky(&mut app, |s| s.sun_disc = disc);
            app.update();
            app.update();
            Some(frame(&mut app))
        };
        let (Some(without), Some(with)) = (shoot(0.0), shoot(0.08)) else {
            continue;
        };
        // Where the sun is on screen: the camera looks down -Z with a square frame.
        let to_sun = -light.normalize();
        let scale = (FOV / 2.0).tan() * -to_sun.z;
        let (x, y) = (
            ((to_sun.x / scale + 1.0) / 2.0 * SIZE as f32) as u32,
            ((1.0 - to_sun.y / scale) / 2.0 * SIZE as f32) as u32,
        );
        let (sky, sun) = (without.pixel(x, y), with.pixel(x, y));
        println!("{backend:?}: at the sun ({x}, {y}) the sky is {sky:?}, with a disc {sun:?}");
        assert!(
            sky[2] > sky[0] + 20,
            "{backend:?}: without a disc the sky there is blue, {sky:?}"
        );
        assert!(
            sun[..3].iter().all(|&c| c >= 250),
            "{backend:?}: the disc is the brightest thing in the frame, {sun:?}"
        );
        assert_eq!(
            center(&with),
            center(&without),
            "{backend:?}: the disc lights nothing"
        );
        let far = (SIZE - 5, SIZE / 2);
        assert_eq!(
            with.pixel(far.0, far.1),
            without.pixel(far.0, far.1),
            "{backend:?}: and the sky away from it is the same"
        );
    }
}

#[test]
fn eye_adaptation_brightens_a_dark_scene_over_a_few_frames() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // A frame far darker than middle grey. The sky would not do: it fills most of this scene
        // and is brighter than middle grey whatever the sun is set to.
        let Some(mut steady) = grey_frame_adapting(backend, 0.02, 200.0) else {
            continue;
        };
        set_fx(&mut steady, |fx| fx.exposure.auto_exposure = 0.0);
        steady.update();
        let fixed = frame(&mut steady);

        // Fast, so a handful of frames is enough in a test.
        let Some(mut adapting) = grey_frame_adapting(backend, 0.02, 200.0) else {
            continue;
        };
        for _ in 0..40 {
            adapting.update();
        }
        let ev = adapted_ev(&adapting, None).unwrap();
        let adapted = frame(&mut adapting);
        let (a, b) = (center(&fixed), center(&adapted));
        println!("{backend:?}: fixed exposure {a:?}, adapted ({ev:.2} EV) {b:?}");
        assert!(
            ev > 1.0,
            "{backend:?}: a dim scene asks for a positive shift, got {ev}"
        );
        assert!(
            luminance(b) > luminance(a) + 40,
            "{backend:?}: adaptation brightens the dark scene: {a:?} -> {b:?}"
        );
    }
}

/// A scene whose whole HDR image is the grey `level`, adapting to it from an artist's exposure of 0.
fn grey_frame_adapting(backend: Backend, level: f32, speed: f32) -> Option<App> {
    frame_adapting(backend, &format!("vec3f({level:?})"), speed)
}

/// A scene whose HDR image is `colour`, a WGSL expression of the pixel position `p` and the image
/// `hdr`, adapting to it from an artist's exposure of 0 with limits far apart.
fn frame_adapting(backend: Backend, colour: &str, speed: f32) -> Option<App> {
    let mut app = scene(backend, 3.0, [0.0, 0.0, -1.0])?;
    let grey = format!(
        "
@group(0) @binding(0) var hdr: texture_2d<f32>;
@fragment
fn fs_main(@builtin(position) p: vec4f) -> @location(0) vec4f {{
    return vec4f({colour} + textureLoad(hdr, vec2i(p.xy), 0).rgb * 0.0, 1.0);
}}"
    );
    slot_pass(
        &mut app,
        Slot::PostProcess,
        RenderPass::FULLSCREEN,
        &grey,
        &[Binding::Target(FrameTarget::Hdr)],
    );
    set_fx(&mut app, |fx| {
        fx.exposure.exposure = 0.0;
        fx.exposure.auto_exposure = 1.0;
        fx.exposure.adapt_to_bright = speed;
        fx.exposure.adapt_to_dark = speed;
        fx.exposure.exposure_min = -20.0;
        fx.exposure.exposure_max = 20.0;
    });
    Some(app)
}

/// The exposure shift eye adaptation holds for the main view (`None`) or for the view of a camera
/// with a target, in EV; `None` while that view has measured no frame. Read back blocking.
fn adapted_ev(app: &App, camera: Option<luna_ecs::Entity>) -> Option<f32> {
    renderer(app, |r| r.adapted_exposure(camera)).unwrap()
}

#[test]
fn eye_adaptation_puts_middle_grey_on_the_measured_mean() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // Middle grey needs no shift, twice as bright needs one stop less, and a frame bright
        // enough to ask for more than twelve stops less gets them.
        for (level, wanted) in [
            (0.18, 0.0),
            (0.36, -1.0),
            (1000.0, (0.18f32 / 1000.0).log2()),
        ] {
            let Some(mut app) = grey_frame_adapting(backend, level, 200.0) else {
                continue;
            };
            for _ in 0..40 {
                app.update();
            }
            let ev = adapted_ev(&app, None).unwrap();
            println!("{backend:?}: a frame of {level} adapts to {ev:.3} EV");
            assert!(
                (ev - wanted).abs() < 0.25,
                "{backend:?}: a frame of {level} asks for {wanted} EV, got {ev}"
            );
        }
    }
}

#[test]
fn eye_adaptation_starts_at_its_first_measurement() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // Speeds this slow would take minutes to cover a stop: the first measurement is where the
        // adaptation starts, not something it creeps towards from zero.
        let Some(mut app) = grey_frame_adapting(backend, 0.72, 0.001) else {
            continue;
        };
        for _ in 0..40 {
            app.update();
        }
        let ev = adapted_ev(&app, None).unwrap();
        println!("{backend:?}: a frame of 0.72 starts at {ev:.3} EV");
        assert!(
            (ev + 2.0).abs() < 0.25,
            "{backend:?}: four times middle grey starts two stops down, got {ev}"
        );
    }
}

#[test]
fn eye_adaptation_stops_at_its_limits() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // A frame that asks for twelve stops down and one that asks for twelve up, each held
        // short of what it asks.
        for (level, min, max, wanted) in [(1000.0, -10.0, 20.0, -10.0), (4e-5, -20.0, 5.0, 5.0)] {
            let Some(mut app) = grey_frame_adapting(backend, level, 200.0) else {
                continue;
            };
            set_fx(&mut app, |fx| {
                fx.exposure.exposure_min = min;
                fx.exposure.exposure_max = max;
            });
            for _ in 0..40 {
                app.update();
            }
            let ev = adapted_ev(&app, None).unwrap();
            println!(
                "{backend:?}: a frame of {level} between {min} and {max} EV adapts to {ev:.3}"
            );
            assert!(
                (ev - wanted).abs() < 0.01,
                "{backend:?}: a frame of {level} stops at {wanted} EV, got {ev}"
            );
        }
    }
}

#[test]
fn one_very_bright_pixel_barely_moves_the_eye_adaptation() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        let settle = |colour: &str| {
            let mut app = frame_adapting(backend, colour, 200.0)?;
            for _ in 0..40 {
                app.update();
            }
            adapted_ev(&app, None)
        };
        let firefly = "select(vec3f(0.18), vec3f(60000.0), all(vec2i(p.xy) == vec2i(40, 50)))";
        let (Some(plain), Some(bright)) = (settle("vec3f(0.18)"), settle(firefly)) else {
            continue;
        };
        println!("{backend:?}: middle grey adapts to {plain:.4} EV, with one firefly {bright:.4}");
        // The log-average gives the pixel's eighteen stops a share of one in 9216.
        assert!(
            (plain - bright).abs() < 0.005,
            "{backend:?}: one pixel in {SIZE} x {SIZE} moves the exposure from {plain} to {bright}"
        );
    }
}

#[test]
fn a_view_into_a_texture_adapts_to_its_own_frame() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // Two glowing balls far apart under a black sky, each filling the frame of the camera
        // close to it: the main camera's is bright and the target camera's dim.
        let Some(mut app) = new_app(backend, SIZE) else {
            continue;
        };
        black_sky(&mut app);
        let mesh = Some(spawn_mesh(&mut app.registry, &sphere_mesh()));
        let ball = |app: &mut App, x: f32, glow: f32| {
            let material = Some(app.registry.spawn((Material {
                base_color: [0.0, 0.0, 0.0, 1.0],
                emissive: [glow; 3],
                ..Material::default()
            },)));
            app.registry.spawn((
                Transform::from_translation([x, 0.0, 0.0]),
                MeshInstance { mesh, material },
            ));
        };
        ball(&mut app, 0.0, 3.0);
        ball(&mut app, 100.0, 0.03);
        let camera = |target| Camera {
            fov_y: FOV,
            near: NEAR,
            active: 1,
            target,
        };
        app.registry
            .spawn((Transform::from_translation([0.0, 0.0, 1.2]), camera(None)));
        let target = app.registry.spawn((GpuTexture {
            width: SIZE / 2,
            height: SIZE / 2,
            format: GpuTexture::RGBA8,
            usage: GpuTexture::RENDER_TARGET | GpuTexture::SAMPLED,
        },));
        let mirror = app.registry.spawn((
            Transform::from_translation([100.0, 0.0, 1.2]),
            camera(Some(target)),
        ));
        set_fx(&mut app, |fx| {
            fx.exposure.auto_exposure = 1.0;
            fx.exposure.adapt_to_bright = 200.0;
            fx.exposure.adapt_to_dark = 200.0;
            fx.exposure.exposure_min = -20.0;
            fx.exposure.exposure_max = 20.0;
        });
        for _ in 0..40 {
            app.update();
        }
        let (main, dim) = (adapted_ev(&app, None), adapted_ev(&app, Some(mirror)));
        println!("{backend:?}: the main view adapts to {main:?} EV, the target's to {dim:?}");
        // Middle grey is 0.18: the bright ball asks for about four stops down, the dim one for
        // about two and a half up.
        assert!(
            main.is_some_and(|ev| ev < -3.0),
            "{backend:?}: the main view adapts down to its bright ball, got {main:?}"
        );
        assert!(
            dim.is_some_and(|ev| ev > 2.0),
            "{backend:?}: the target's view adapts up to its dim ball, got {dim:?}"
        );
    }
}

#[test]
fn eye_adaptation_off_leaves_the_exposure_to_the_artist() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        let Some(mut app) = scene(backend, 3.0, [0.0, 0.0, -1.0]) else {
            continue;
        };
        let mut lamps = vec![];
        let mut query = app
            .registry
            .query::<(luna_ecs::Entity, &DirectionalLight)>();
        query.for_each(&mut app.registry, |(e, _)| lamps.push(e));
        for e in lamps {
            app.registry
                .get_mut::<DirectionalLight>(e)
                .unwrap()
                .illuminance = 0.05;
        }
        for _ in 0..20 {
            app.update();
        }
        let s = stats(&mut app);
        assert_eq!(s["post_fx"]["auto_exposure"], json!(0.0), "{backend:?}");
        assert_eq!(
            adapted_ev(&app, None),
            None,
            "{backend:?}: nothing measured"
        );
    }
}

/// The lit sphere with every HDR value multiplied by `light`, blooming and adapting to it.
fn adapted_bloom_scene(backend: Backend, light: f32) -> Option<App> {
    let mut app = scene(backend, 3.0, [0.0, 0.0, -1.0])?;
    let scaled = format!(
        "
@group(0) @binding(0) var hdr: texture_2d<f32>;
@fragment
fn fs_main(@builtin(position) p: vec4f) -> @location(0) vec4f {{
    let c = textureLoad(hdr, vec2i(p.xy), 0);
    return vec4f(c.rgb * {light:.1}, c.a);
}}"
    );
    slot_pass(
        &mut app,
        Slot::PostProcess,
        RenderPass::FULLSCREEN,
        &scaled,
        &[Binding::Target(FrameTarget::Hdr)],
    );
    set_fx(&mut app, |fx| {
        fx.exposure.auto_exposure = 1.0;
        fx.exposure.adapt_to_bright = 200.0;
        fx.exposure.adapt_to_dark = 200.0;
        fx.bloom.bloom_intensity = 1.0;
        fx.bloom.bloom_threshold = 0.3;
    });
    Some(app)
}

#[test]
fn a_scene_eight_times_brighter_looks_the_same_once_the_eye_has_adapted() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        let (Some(mut dim), Some(mut bright)) = (
            adapted_bloom_scene(backend, 1.0),
            adapted_bloom_scene(backend, 8.0),
        ) else {
            continue;
        };
        for _ in 0..40 {
            dim.update();
            bright.update();
        }
        let ev = [&dim, &bright].map(|app| adapted_ev(app, None).unwrap());
        assert!(
            (ev[0] - ev[1] - 3.0).abs() < 0.05,
            "{backend:?}: eight times the light is three stops less exposure: {ev:?}"
        );
        assert!(
            stats(&mut dim)["bloom_passes"].as_u64().unwrap() > 0,
            "{backend:?}"
        );
        let (a, b) = (frame(&mut dim), frame(&mut bright));
        let mut worst = (0, 0, 0);
        for y in 0..SIZE {
            for x in 0..SIZE {
                let (p, q) = (a.pixel(x, y), b.pixel(x, y));
                let off = (0..3).map(|c| p[c].abs_diff(q[c])).max().unwrap();
                if off > worst.0 {
                    worst = (off, x, y);
                }
            }
        }
        println!(
            "{backend:?}: {:.2} and {:.2} EV, centre {:?} and {:?}, the worst pixel is {} apart at {}, {}",
            ev[0],
            ev[1],
            center(&a),
            center(&b),
            worst.0,
            worst.1,
            worst.2
        );
        // What is left is the rounding of the half-float images the two frames went through.
        assert!(
            worst.0 <= 3,
            "{backend:?}: the bright scene blooms as the dim one does: pixel {}, {} is {} apart",
            worst.1,
            worst.2,
            worst.0
        );
    }
}

#[test]
fn anti_aliasing_smooths_the_edges_of_a_lit_sphere() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        let build = |antialiasing: u32| -> Option<App> {
            let mut app = new_app(backend, SIZE)?;
            let texture = spawn_texture(
                &mut app.registry,
                64,
                64,
                checker(64, 4, [[230, 40, 40, 255], [40, 60, 230, 255]]),
            );
            let material = Material {
                base_color: [1.0; 4],
                base_color_tex: Some(texture),
                ..Material::default()
            };
            let mut app = scene_in(
                app,
                sphere_mesh(),
                material,
                Transform::IDENTITY,
                3.0,
                [0.0, 0.0, -1.0],
            );
            set_fx(&mut app, |fx| fx.antialiasing.antialiasing = antialiasing);
            // A bright sun under a black sky, so the ball's silhouette is a hard edge.
            each::<DirectionalLight>(&mut app, |l| l.illuminance = 8.0);
            black_sky(&mut app);
            app.update();
            Some(app)
        };
        let Some(mut off) = build(0) else { continue };
        let Some(mut on) = build(1) else { continue };
        let (without, with) = (frame(&mut off), frame(&mut on));
        // Aliasing is the hardest step between neighbours; smoothing trades it for intermediate
        // pixels, so the biggest step falls and the medium ones grow.
        let steps = |image: &Image| {
            let (mut biggest, mut medium) = (0, 0);
            for y in 0..SIZE {
                for x in 1..SIZE {
                    let a = luminance(image.pixel(x - 1, y)) as i32;
                    let b = luminance(image.pixel(x, y)) as i32;
                    let step = (a - b).abs();
                    biggest = biggest.max(step);
                    if (40..=150).contains(&step) {
                        medium += 1;
                    }
                }
            }
            (biggest, medium)
        };
        let ((big0, mid0), (big1, mid1)) = (steps(&without), steps(&with));
        println!("{backend:?}: biggest step {big0} -> {big1}, medium steps {mid0} -> {mid1}");
        assert!(big0 >= 300, "{backend:?}: the frame has hard edges, {big0}");
        assert!(
            big0 * 10 > big1 * 9,
            "{backend:?}: the hardest edge softens, {big0} -> {big1}"
        );
        assert!(
            mid1 > mid0,
            "{backend:?}: and intermediate steps appear, {mid0} -> {mid1}"
        );
        assert_eq!(stats(&mut on)["post_fx"]["antialiasing"], json!(1));
    }
}

/// A unit sphere wearing a red and blue checker at the origin, the camera three meters off on +Z
/// and a light from the front: edges everywhere for a blur or a split of the channels to show on.
fn checker_ball(backend: Backend) -> Option<App> {
    let mut app = new_app(backend, SIZE)?;
    let texture = spawn_texture(
        &mut app.registry,
        64,
        64,
        checker(64, 4, [[230, 40, 40, 255], [40, 60, 230, 255]]),
    );
    let material = Material {
        base_color: [1.0; 4],
        base_color_tex: Some(texture),
        ..Material::default()
    };
    Some(scene_in(
        app,
        sphere_mesh(),
        material,
        Transform::IDENTITY,
        3.0,
        [0.0, 0.0, -1.0],
    ))
}

#[test]
fn depth_of_field_blurs_what_is_out_of_focus() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        let build = |focus: f32, range: f32, blur: f32| -> Option<App> {
            let mut app = new_app(backend, SIZE)?;
            let texture = spawn_texture(
                &mut app.registry,
                64,
                64,
                checker(64, 4, [[230, 40, 40, 255], [40, 60, 230, 255]]),
            );
            let material = Material {
                base_color: [1.0; 4],
                base_color_tex: Some(texture),
                ..Material::default()
            };
            let mut app = scene_in(
                app,
                sphere_mesh(),
                material,
                Transform::IDENTITY,
                3.0,
                [0.0, 0.0, -1.0],
            );
            set_fx(&mut app, |fx| {
                fx.depth_of_field.dof_focus = focus;
                fx.depth_of_field.dof_region = 2.0 * range;
                fx.depth_of_field.dof_near = range;
                fx.depth_of_field.dof_far = range;
                fx.depth_of_field.dof_blur = blur / SIZE as f32;
            });
            app.update();
            Some(app)
        };
        // Sharp everywhere: focus on the sphere, three meters out.
        let Some(mut sharp) = build(3.0, 4.0, 8.0) else {
            continue;
        };
        // Focus far past it: the sphere is out of focus by the whole range.
        let Some(mut blurred) = build(80.0, 1.0, 8.0) else {
            continue;
        };
        let (sharp, blurred) = (frame(&mut sharp), frame(&mut blurred));
        // The sharpest luminance step across the middle band of the image: the checker's edges.
        let step = |image: &Image| {
            let mut biggest = 0;
            for y in SIZE / 2 - 8..SIZE / 2 + 8 {
                for x in 1..SIZE {
                    let a = luminance(image.pixel(x - 1, y)) as i32;
                    let b = luminance(image.pixel(x, y)) as i32;
                    biggest = biggest.max((a - b).abs());
                }
            }
            biggest
        };
        let (s0, s1) = (step(&sharp), step(&blurred));
        println!("{backend:?}: checker edge {s0} -> {s1} out of focus");
        assert!(
            s0 >= 100,
            "{backend:?}: the checker is sharp in focus, {s0}"
        );
        assert!(
            s1 * 2 < s0,
            "{backend:?}: out of focus more than halves the edge, {s0} -> {s1}"
        );
    }
}

#[test]
fn a_near_object_is_fully_blurred_with_the_focus_far_away_whatever_the_far_transition() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // The ball is two to three meters out; the sharp region is two meters around the focus.
        let build = |focus: f32, near: f32, far: f32| -> Option<Image> {
            let mut app = checker_ball(backend)?;
            set_fx(&mut app, |fx| {
                fx.depth_of_field.dof_focus = focus;
                fx.depth_of_field.dof_region = 2.0;
                fx.depth_of_field.dof_near = near;
                fx.depth_of_field.dof_far = far;
                fx.depth_of_field.dof_blur = 6.0 / SIZE as f32;
                fx.bloom.bloom_intensity = 0.0;
            });
            app.update();
            Some(frame(&mut app))
        };
        // In focus; then focused sixty meters out, past a near transition of five, behind the
        // far transition of a few meters and of a thousand.
        let (Some(sharp), Some(short), Some(long)) = (
            build(3.0, 5.0, 5.0),
            build(60.0, 5.0, 3.0),
            build(60.0, 5.0, 1000.0),
        ) else {
            continue;
        };
        // The sharpest luminance step across the middle band of the image: the checker's edges.
        let step = |image: &Image| {
            let mut biggest = 0;
            for y in SIZE / 2 - 8..SIZE / 2 + 8 {
                for x in 1..SIZE {
                    let a = luminance(image.pixel(x - 1, y)) as i32;
                    let b = luminance(image.pixel(x, y)) as i32;
                    biggest = biggest.max((a - b).abs());
                }
            }
            biggest
        };
        let (s0, s1, s2) = (step(&sharp), step(&short), step(&long));
        let apart = differing(&short, &long);
        println!(
            "{backend:?}: checker edge {s0} in focus, {s1} and {s2} out of it with a far \
             transition of 3 and 1000; {apart} pixels differ between those two"
        );
        assert!(
            s1 * 2 < s0,
            "{backend:?}: out of focus more than halves the edge, {s0} -> {s1}"
        );
        assert_eq!(
            apart, 0,
            "{backend:?}: the far transition does not reach a ball before the focus, {s1} and {s2}"
        );
    }
}

#[test]
fn depth_of_field_keeps_the_reflections_added_before_it() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // A mirror ball in focus: depth of field has nothing to blur on it, so what it shows is
        // what the passes before it made, reflections included. Without indirect light it
        // reflects no environment.
        let build = |lit: bool, blur: f32| -> Option<App> {
            let app = new_app(backend, SIZE)?;
            let material = Material {
                base_color: [0.9, 0.9, 0.9, 1.0],
                metallic: 1.0,
                roughness: 0.15,
                ..Material::default()
            };
            let mut app = scene_in(
                app,
                sphere_mesh(),
                material,
                Transform::IDENTITY,
                3.0,
                [0.0, 0.0, -1.0],
            );
            set_fx(&mut app, |fx| {
                fx.reflections.reflections = 1.0;
                fx.reflections.reflection_roughness = 0.4;
                fx.depth_of_field.dof_focus = 3.0;
                fx.depth_of_field.dof_region = 8.0;
                fx.depth_of_field.dof_blur = blur / SIZE as f32;
            });
            if !lit {
                black_sky(&mut app);
            }
            app.update();
            app.update();
            Some(app)
        };
        let (Some(mut plain), Some(mut reflecting), Some(mut focused)) =
            (build(false, 6.0), build(true, 0.0), build(true, 6.0))
        else {
            continue;
        };
        let (plain, reflecting, focused) = (
            frame(&mut plain),
            frame(&mut reflecting),
            frame(&mut focused),
        );
        // The middle of the ball, well inside its silhouette.
        let patch = (SIZE / 2 - 8..SIZE / 2 + 8)
            .flat_map(|y| (SIZE / 2 - 8..SIZE / 2 + 8).map(move |x| (x, y)));
        let (mut reflected, mut lost) = (0, 0);
        for (x, y) in patch {
            let with = luminance(reflecting.pixel(x, y));
            reflected += (with > luminance(plain.pixel(x, y)) + 8) as u32;
            lost += (with.abs_diff(luminance(focused.pixel(x, y))) > 4) as u32;
        }
        println!("{backend:?}: {reflected} pixels gained a reflection, {lost} lost it in focus");
        assert!(
            reflected > 100,
            "{backend:?}: the ball reflects the sky, {reflected} pixels"
        );
        assert_eq!(
            lost, 0,
            "{backend:?}: depth of field shows the reflections, {lost} pixels differ"
        );
    }
}

#[test]
fn a_pair_past_every_split_is_shadowed_by_the_last_cascade_alone() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // The far ball sits five to seven meters out and the range is eight, whose splits fall at
        // 1, 2 and 4 and whose fade starts at 7.2, so the side of it the eye sees is wholly inside
        // the last cascade at full strength: the shadow on it can only come out of that map, drawn
        // with its own transform. With another cascade's transform reaching it, nothing lands
        // where it should.
        let build = |strength: f32| -> Option<App> {
            let app = new_app(backend, SIZE)?;
            let material = Material {
                base_color: [0.85, 0.85, 0.85, 1.0],
                roughness: 0.7,
                ..Material::default()
            };
            let mut app = scene_in(
                app,
                sphere_mesh(),
                material,
                Transform::from_translation([-1.1, 0.0, -0.6]),
                3.0,
                [0.8, 0.0, -1.0],
            );
            let mut first = None;
            app.registry
                .query::<&MeshInstance>()
                .for_each(&mut app.registry, |m| first = Some(*m));
            app.registry.spawn((
                Transform::from_translation([1.1, 0.0, -3.0]),
                first.unwrap(),
            ));
            set_shadow_strength(&mut app, strength);
            set_shadow_distance(&mut app, 8.0);
            app.update();
            app.update();
            Some(app)
        };
        let (Some(mut on), Some(mut off)) = (build(1.0), build(0.0)) else {
            continue;
        };
        let (a, b) = (frame(&mut on), frame(&mut off));
        let darkened = (0..SIZE)
            .flat_map(|y| (0..SIZE).map(move |x| (x, y)))
            .filter(|&(x, y)| luminance(a.pixel(x, y)) + 25 < luminance(b.pixel(x, y)))
            .count();
        println!("{backend:?}: {darkened} pixels shadowed through the far cascade alone");
        // The near transform reaching the far map leaves a stray patch of about eleven pixels here,
        // which is the whole defect: a hundred is what a shadow of this size comes to.
        assert!(
            darkened > 100,
            "{backend:?}: the far cascade carries the shadow past the split, {darkened} pixels"
        );
    }
}

#[test]
fn shadows_fade_out_over_the_last_tenth_of_their_distance_and_end_there() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // The pair of the test above: the near ball's shadow covers the far one, whose nearest
        // point is 5.1 m from the eye. A range of eight shadows that point in full; one of 5.4
        // has it half-way through the last tenth, where the shadow is fading out; one of five
        // ends short of the whole far ball, and nothing past it is shadowed, though the last
        // cascade's map reaches further than the range it was fitted to.
        let build = |strength: f32, distance: f32| -> Option<Image> {
            let app = new_app(backend, SIZE)?;
            let material = Material {
                base_color: [0.85, 0.85, 0.85, 1.0],
                roughness: 0.7,
                ..Material::default()
            };
            let mut app = scene_in(
                app,
                sphere_mesh(),
                material,
                Transform::from_translation([-1.1, 0.0, -0.6]),
                3.0,
                [0.8, 0.0, -1.0],
            );
            let mut first = None;
            app.registry
                .query::<&MeshInstance>()
                .for_each(&mut app.registry, |m| first = Some(*m));
            app.registry.spawn((
                Transform::from_translation([1.1, 0.0, -3.0]),
                first.unwrap(),
            ));
            set_shadow_strength(&mut app, strength);
            set_shadow_distance(&mut app, distance);
            app.update();
            app.update();
            Some(frame(&mut app))
        };
        let (Some(off), Some(full), Some(fading), Some(ended)) = (
            build(0.0, 8.0),
            build(1.0, 8.0),
            build(1.0, 5.4),
            build(1.0, 5.0),
        ) else {
            continue;
        };
        let eye = Vec3::new(0.0, 0.0, 3.0);
        let ball = Vec3::new(1.1, 0.0, -3.0);
        let nearest = ball + (eye - ball).normalize();
        let (x, y) = pixel_from(eye, glam::Quat::IDENTITY, nearest);
        let at = |image: &Image| luminance(image.pixel(x, y));
        let past = (0..SIZE)
            .flat_map(|y| (0..SIZE).map(move |x| (x, y)))
            .filter(|&(x, y)| luminance(ended.pixel(x, y)) + 25 < luminance(off.pixel(x, y)))
            .count();
        println!(
            "{backend:?}: the far ball's nearest point reads {} lit, {} shadowed in full, {} \
             half-way through the fade; {past} pixels shadowed past a range of five",
            at(&off),
            at(&full),
            at(&fading),
        );
        assert!(
            at(&full) + 100 < at(&off),
            "{backend:?}: inside the range the point is shadowed, {} against {}",
            at(&full),
            at(&off)
        );
        assert!(
            at(&full) + 40 < at(&fading) && at(&fading) + 40 < at(&off),
            "{backend:?}: in the last tenth the shadow is part of the way out, {} between {} \
             and {}",
            at(&fading),
            at(&full),
            at(&off)
        );
        assert_eq!(
            past, 0,
            "{backend:?}: nothing past the range is shadowed, {past} pixels"
        );
    }
}

#[test]
fn a_shadow_fades_out_over_the_share_of_its_distance_its_sun_sets() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // The pair and the point of the test above, 5.1 m from the eye under a range of 5.4. With
        // a fade of nothing the shadow ends at the range without a ramp, so the point is in full
        // shadow; with a tenth it is half-way out; with a half, which starts fading 2.7 m out, it
        // is nearly lit.
        let build = |fade: Option<f32>| -> Option<Image> {
            let app = new_app(backend, SIZE)?;
            let material = Material {
                base_color: [0.85, 0.85, 0.85, 1.0],
                roughness: 0.7,
                ..Material::default()
            };
            let mut app = scene_in(
                app,
                sphere_mesh(),
                material,
                Transform::from_translation([-1.1, 0.0, -0.6]),
                3.0,
                [0.8, 0.0, -1.0],
            );
            let mut first = None;
            app.registry
                .query::<&MeshInstance>()
                .for_each(&mut app.registry, |m| first = Some(*m));
            app.registry.spawn((
                Transform::from_translation([1.1, 0.0, -3.0]),
                first.unwrap(),
            ));
            set_shadow_distance(&mut app, 5.4);
            each::<DirectionalLight>(&mut app, |l| match fade {
                Some(fade) => l.shadow_fade = fade,
                None => l.cast_shadows = false,
            });
            app.update();
            app.update();
            Some(frame(&mut app))
        };
        let (Some(off), Some(cut), Some(tenth), Some(half)) = (
            build(None),
            build(Some(0.0)),
            build(Some(0.1)),
            build(Some(0.5)),
        ) else {
            continue;
        };
        let eye = Vec3::new(0.0, 0.0, 3.0);
        let ball = Vec3::new(1.1, 0.0, -3.0);
        let nearest = ball + (eye - ball).normalize();
        let (x, y) = pixel_from(eye, glam::Quat::IDENTITY, nearest);
        let at = |image: &Image| luminance(image.pixel(x, y));
        println!(
            "{backend:?}: the far ball's nearest point reads {} lit, {} with no fade, {} with a \
             tenth, {} with a half",
            at(&off),
            at(&cut),
            at(&tenth),
            at(&half),
        );
        assert!(
            at(&cut) + 100 < at(&off),
            "{backend:?}: with no fade the point is in full shadow, {} against {}",
            at(&cut),
            at(&off)
        );
        assert!(
            at(&cut) + 40 < at(&tenth) && at(&tenth) + 20 < at(&half) && at(&half) <= at(&off),
            "{backend:?}: the wider the fade the further out of its shadow the point is, {} then \
             {} then {}, {} lit",
            at(&cut),
            at(&tenth),
            at(&half),
            at(&off)
        );
    }
}

#[test]
fn a_pair_inside_any_of_the_four_cascades_carries_the_same_shadow() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // A range of 40 splits at 5, 10, 20 and 40; 20 at 2.5, 5, 10; 10 at 1.25, 2.5, 5; 6 at 0.75,
        // 1.5 and 3. The balls sit three to four meters out, so those four ranges put the same pair
        // inside the first, second, third and last cascade in turn. Every one of them has to draw
        // the shadow, each with its own transform over its own slice of the view.
        let build = |distance: f32, strength: f32| -> Option<App> {
            let app = new_app(backend, SIZE)?;
            let material = Material {
                base_color: [0.85, 0.85, 0.85, 1.0],
                roughness: 0.7,
                ..Material::default()
            };
            let mut app = scene_in(
                app,
                sphere_mesh(),
                material,
                Transform::from_translation([-1.1, 0.0, 0.6]),
                3.0,
                [0.8, 0.0, -1.0],
            );
            let mut first = None;
            app.registry
                .query::<&MeshInstance>()
                .for_each(&mut app.registry, |m| first = Some(*m));
            app.registry.spawn((
                Transform::from_translation([1.1, 0.0, -1.8]),
                first.unwrap(),
            ));
            set_shadow_strength(&mut app, strength);
            set_shadow_distance(&mut app, distance);
            app.update();
            app.update();
            Some(app)
        };
        let darkened = |a: &Image, b: &Image| {
            (0..SIZE)
                .flat_map(|y| (0..SIZE).map(move |x| (x, y)))
                .filter(|&(x, y)| luminance(a.pixel(x, y)) + 25 < luminance(b.pixel(x, y)))
                .count()
        };
        for (index, distance) in [40.0, 20.0, 10.0, 6.0].into_iter().enumerate() {
            let (Some(mut on), Some(mut off)) = (build(distance, 1.0), build(distance, 0.0)) else {
                continue;
            };
            let pixels = darkened(&frame(&mut on), &frame(&mut off));
            println!("{backend:?}: {pixels} pixels shadowed inside cascade {index} of four");
            assert!(
                pixels > 200,
                "{backend:?}: cascade {index} of four draws the shadow, {pixels} pixels"
            );
        }
    }
}

#[test]
fn a_pair_carries_its_shadow_however_many_cascades_the_range_is_split_into() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // The pair of the test above under a range of ten, split into one, two, three and four
        // cascades. The far ball is four to five meters out: in the first cascade of one, and of
        // two, which split at five; in the second of three, which split at two and a half and
        // five; and in the third of four. However many there are, the shadow is there, no cascade
        // the settings did not ask for is held, and the cascades view, which is redder the deeper
        // the cascade a pixel is in, shows the cascade the split puts the ball in.
        let build = |cascades: u32, strength: f32, view: DebugView| -> Option<App> {
            let app = new_app(backend, SIZE)?;
            let material = Material {
                base_color: [0.85, 0.85, 0.85, 1.0],
                roughness: 0.7,
                ..Material::default()
            };
            let mut app = scene_in(
                app,
                sphere_mesh(),
                material,
                Transform::from_translation([-1.1, 0.0, 0.6]),
                3.0,
                [0.8, 0.0, -1.0],
            );
            let mut first = None;
            app.registry
                .query::<&MeshInstance>()
                .for_each(&mut app.registry, |m| first = Some(*m));
            app.registry.spawn((
                Transform::from_translation([1.1, 0.0, -1.8]),
                first.unwrap(),
            ));
            set_shadow_strength(&mut app, strength);
            set_shadow_distance(&mut app, 10.0);
            set(&mut app, |s| {
                s.shadow_cascades = cascades;
                s.debug_view = view as u32;
            });
            app.update();
            app.update();
            Some(app)
        };
        let mut reddest = vec![];
        for cascades in 1..=4u32 {
            let (Some(mut on), Some(mut off), Some(mut picked)) = (
                build(cascades, 1.0, DebugView::Lit),
                build(cascades, 0.0, DebugView::Lit),
                build(cascades, 1.0, DebugView::Cascades),
            ) else {
                continue;
            };
            let pixels = shadowed(&frame(&mut off), &frame(&mut on)).len();
            let held = stats(&mut on)["shadow_maps"].as_u64().unwrap();
            let picked = frame(&mut picked);
            let deepest = (0..SIZE)
                .flat_map(|y| (0..SIZE).map(move |x| (x, y)))
                .map(|(x, y)| picked.pixel(x, y)[0])
                .max()
                .unwrap();
            println!(
                "{backend:?}: {pixels} pixels shadowed with {cascades} cascades, {held} maps \
                 held, the deepest cascade drawn reads {deepest}"
            );
            assert!(
                pixels > 200,
                "{backend:?}: {cascades} cascades draw the shadow, {pixels} pixels"
            );
            assert_eq!(held, u64::from(cascades), "{backend:?}: maps held");
            reddest.push(deepest);
        }
        if let [one, two, three, four] = reddest[..] {
            assert!(
                one == two && two < three && three < four,
                "{backend:?}: the far ball is in the first cascade of one and of two, the second \
                 of three and the third of four, {reddest:?}"
            );
        }
    }
}

#[test]
fn the_brightest_directional_light_is_the_sun_and_no_other_casts_in_its_place() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // The pair again, under two suns. One travels along the line from the near ball to the
        // far one, so its shadow of the near ball lands on the far one; the other comes from the
        // other side, where the shadows it casts land on nothing in view. Which of them is the
        // sun decides whether the far ball is shadowed, and the order they were spawned in does
        // not. A sun that casts none leaves the scene unshadowed: no dimmer light casts for it.
        struct Suns {
            /// Whether the light whose shadow reaches the far ball is spawned first.
            reaching_first: bool,
            reaching: f32,
            other: f32,
            other_casts: bool,
        }
        let build = |suns: &Suns, shadows: bool| -> Option<Image> {
            let app = new_app(backend, SIZE)?;
            let material = Material {
                base_color: [0.85, 0.85, 0.85, 1.0],
                roughness: 0.7,
                ..Material::default()
            };
            let (reaching, other) = ([0.8, 0.0, -1.0], [-0.8, 0.0, -1.0]);
            let order = match suns.reaching_first {
                true => [(reaching, suns.reaching, true), (other, suns.other, false)],
                false => [(other, suns.other, false), (reaching, suns.reaching, true)],
            };
            let mut app = scene_in(
                app,
                sphere_mesh(),
                material,
                Transform::from_translation([-1.1, 0.0, 0.6]),
                3.0,
                order[0].0,
            );
            let mut first = None;
            app.registry
                .query::<&MeshInstance>()
                .for_each(&mut app.registry, |m| first = Some(*m));
            app.registry.spawn((
                Transform::from_translation([1.1, 0.0, -1.8]),
                first.unwrap(),
            ));
            let light = |(_, illuminance, is_reaching): ([f32; 3], f32, bool)| DirectionalLight {
                illuminance,
                cast_shadows: shadows && (is_reaching || suns.other_casts),
                shadow_distance: 10.0,
                ..DirectionalLight::default()
            };
            // The scene's own light is the first of the two.
            let own = light(order[0]);
            each::<DirectionalLight>(&mut app, move |l| *l = own);
            app.registry
                .spawn((Transform::looking_along(order[1].0), light(order[1])));
            app.update();
            app.update();
            Some(frame(&mut app))
        };
        for (name, suns, reaches) in [
            (
                "the brighter of two, spawned second",
                Suns {
                    reaching_first: false,
                    reaching: 3.0,
                    other: 2.0,
                    other_casts: true,
                },
                true,
            ),
            (
                "the dimmer of two, spawned first",
                Suns {
                    reaching_first: true,
                    reaching: 2.0,
                    other: 3.0,
                    other_casts: true,
                },
                false,
            ),
            (
                "the dimmer of two, which casts while the brighter casts none",
                Suns {
                    reaching_first: true,
                    reaching: 2.0,
                    other: 3.0,
                    other_casts: false,
                },
                false,
            ),
        ] {
            let (Some(open), Some(cast)) = (build(&suns, false), build(&suns, true)) else {
                continue;
            };
            let pixels = shadowed(&open, &cast).len();
            println!("{backend:?}: {name}: {pixels} pixels of the far ball in its shadow");
            match reaches {
                true => assert!(
                    pixels > 100,
                    "{backend:?}: {name} is the sun and casts the shadow, {pixels} pixels"
                ),
                false => assert!(
                    pixels < 10,
                    "{backend:?}: {name} is not the sun and casts none, {pixels} pixels"
                ),
            }
        }
    }
}

#[test]
fn a_pair_only_the_near_cascade_reaches_is_drawn_as_one_cascade_alone_draws_it() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // Two balls between 3.1 and 5.1 meters from the eye. A range of 48 holds them in its first
        // cascade, which ends at 6 and starts to fade at 5.4, with three more cascades behind it.
        // A range of 6 reaches them with its last cascade alone, which starts at 3 and has nothing
        // to fade into: one map and no other. Both maps are fitted to the view out to 6 m, and at
        // this camera's wide angle that is one and the same sphere, so the cascades behind the near
        // one may not change a pixel of what it draws.
        let build = |distance: f32, strength: f32| -> Option<App> {
            let app = new_app(backend, SIZE)?;
            let material = Material {
                base_color: [0.85, 0.85, 0.85, 1.0],
                roughness: 0.7,
                ..Material::default()
            };
            let mut app = scene_in(
                app,
                sphere_mesh(),
                material,
                Transform::from_translation([-1.1, 0.0, -4.0]),
                0.0,
                [1.6, 0.0, -1.0],
            );
            let mut first = None;
            app.registry
                .query::<&MeshInstance>()
                .for_each(&mut app.registry, |m| first = Some(*m));
            app.registry.spawn((
                Transform::from_translation([1.1, 0.0, -5.0]),
                first.unwrap(),
            ));
            set_shadow_strength(&mut app, strength);
            set_shadow_distance(&mut app, distance);
            app.update();
            app.update();
            Some(app)
        };
        let (Some(mut four), Some(mut one), Some(mut off)) =
            (build(48.0, 1.0), build(6.0, 1.0), build(48.0, 0.0))
        else {
            continue;
        };
        let (four, one, off) = (frame(&mut four), frame(&mut one), frame(&mut off));
        let pixels = || (0..SIZE).flat_map(|y| (0..SIZE).map(move |x| (x, y)));
        let darkened = pixels()
            .filter(|&(x, y)| luminance(four.pixel(x, y)) + 25 < luminance(off.pixel(x, y)))
            .count();
        let differing = pixels()
            .filter(|&(x, y)| four.pixel(x, y) != one.pixel(x, y))
            .count();
        println!(
            "{backend:?}: {darkened} pixels shadowed by the near cascade, {differing} differ from \
             the single cascade's"
        );
        assert!(
            darkened > 100,
            "{backend:?}: the near ball shadows the far one, {darkened} pixels"
        );
        assert_eq!(
            differing, 0,
            "{backend:?}: the near cascade of four draws what one cascade alone draws"
        );
    }
}

#[test]
fn a_shadows_edge_holds_still_while_the_camera_creeps_forward() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // A long lens looks at a wall 22 meters away with a small ball just in front of it, and
        // the sun comes in across the view, so the ball's shadow lies on the wall beside it. That
        // far out a texel of the last cascade is nearly as large as a pixel. The camera then
        // creeps towards the wall four millimeters at a time, less than half a texel: the picture
        // barely changes, since nothing in it is nearer than 21 meters, so whatever moves in it is
        // the shadow's edge being redrawn into other texels.
        let build = |strength: f32| -> Option<App> {
            let mut app = new_app(backend, SIZE)?;
            let mesh = Some(spawn_mesh(&mut app.registry, &sphere_mesh()));
            let material = Some(app.registry.spawn((Material {
                base_color: [0.85, 0.85, 0.85, 1.0],
                roughness: 0.7,
                ..Material::default()
            },)));
            app.registry.spawn((
                Transform::IDENTITY,
                Camera {
                    fov_y: 0.05,
                    near: NEAR,
                    active: 1,
                    target: None,
                },
            ));
            // The wall: a ball flattened until the side facing the camera is level.
            app.registry.spawn((
                Transform {
                    translation: [0.0, 0.0, -22.05],
                    rotation: [0.0, 0.0, 0.0, 1.0],
                    scale: [4.0, 4.0, 0.05],
                },
                MeshInstance { mesh, material },
            ));
            app.registry.spawn((
                Transform {
                    translation: [0.25, 0.0, -21.7],
                    rotation: [0.0, 0.0, 0.0, 1.0],
                    scale: [0.15, 0.15, 0.15],
                },
                MeshInstance { mesh, material },
            ));
            app.registry.spawn((
                Transform::looking_along([-1.0, 0.0, -1.0]),
                DirectionalLight {
                    color: [1.0; 3],
                    illuminance: 3.0,
                    ..DirectionalLight::default()
                },
            ));
            set_shadow_strength(&mut app, strength);
            set_shadow_distance(&mut app, 40.0);
            set_fx(&mut app, |fx| {
                fx.bloom.bloom_intensity = 0.0;
            });
            app.update();
            app.update();
            Some(app)
        };
        let (Some(mut on), Some(mut off)) = (build(1.0), build(0.0)) else {
            continue;
        };
        let (lit, unlit) = (camera_of(&mut on), camera_of(&mut off));
        // How much darker the shadow makes each pixel, at each place the camera stops.
        let mut shadows = vec![];
        let mut redrawn = vec![];
        for step in 0..5 {
            for (app, camera) in [(&mut on, lit), (&mut off, unlit)] {
                app.registry
                    .get_mut::<Transform>(camera)
                    .unwrap()
                    .translation = [0.0, 0.0, -0.004 * step as f32];
                app.update();
            }
            redrawn.push(stats(&mut on)["shadow_passes"].as_u64().unwrap());
            on.update();
            off.update();
            let (with, without) = (frame(&mut on), frame(&mut off));
            let darker = |(x, y): (u32, u32)| {
                luminance(without.pixel(x, y)).saturating_sub(luminance(with.pixel(x, y)))
            };
            shadows.push(
                (0..SIZE)
                    .flat_map(|y| (0..SIZE).map(move |x| (x, y)))
                    .map(darker)
                    .collect::<Vec<u32>>(),
            );
        }
        let shadowed = shadows[0].iter().filter(|&&d| d > 25).count();
        // How far each pixel's shadow swings over the five stops.
        let swing = |i: usize| {
            let seen = shadows.iter().map(|s| s[i]);
            seen.clone().max().unwrap() - seen.min().unwrap()
        };
        let widest = (0..shadows[0].len()).map(swing).max().unwrap();
        let flickering = (0..shadows[0].len()).filter(|&i| swing(i) > 24).count();
        println!(
            "{backend:?}: {shadowed} pixels in shadow; over five stops {flickering} flicker, the \
             widest swing {widest}; cascade passes after each move {redrawn:?}"
        );
        assert!(
            shadowed > 100,
            "{backend:?}: the ball shadows the wall, {shadowed} pixels"
        );
        assert_eq!(
            flickering, 0,
            "{backend:?}: the shadow's edge flickers as the camera creeps, the widest swing \
             {widest}"
        );
    }
}

#[test]
fn a_near_mesh_casts_a_shadow_on_a_far_one() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        let build = |strength: f32, far: bool| -> Option<App> {
            let app = new_app(backend, SIZE)?;
            let material = Material {
                base_color: [0.85, 0.85, 0.85, 1.0],
                roughness: 0.7,
                ..Material::default()
            };
            // A sun from behind the camera and the left, angled enough that the near ball's shadow
            // lands on the far one while both stay in view.
            let mut app = scene_in(
                app,
                sphere_mesh(),
                material,
                Transform::from_translation([-1.1, 0.0, 0.6]),
                3.0,
                [0.8, 0.0, -1.0],
            );
            if far {
                let mut first = None;
                app.registry
                    .query::<&MeshInstance>()
                    .for_each(&mut app.registry, |m| first = Some(*m));
                app.registry.spawn((
                    Transform::from_translation([1.1, 0.0, -1.8]),
                    first.unwrap(),
                ));
            }
            set_shadow_strength(&mut app, strength);
            set_shadow_distance(&mut app, 30.0);
            app.update();
            Some(app)
        };
        let count = |a: &Image, b: &Image| {
            let (mut darker, mut brighter) = (0, 0);
            for y in 0..SIZE {
                for x in 0..SIZE {
                    let (p, q) = (luminance(a.pixel(x, y)), luminance(b.pixel(x, y)));
                    if q + 25 < p {
                        darker += 1;
                    }
                    if q > p + 25 {
                        brighter += 1;
                    }
                }
            }
            (darker, brighter)
        };
        let (Some(mut off), Some(mut on)) = (build(0.0, true), build(1.0, true)) else {
            continue;
        };
        let (without, with) = (frame(&mut off), frame(&mut on));
        let (darker, brighter) = count(&without, &with);
        // The same ball alone has nothing to cast onto: no shadow, and no self-shadow acne.
        let (Some(mut alone), Some(mut lit)) = (build(0.0, false), build(1.0, false)) else {
            continue;
        };
        let (acne, _) = count(&frame(&mut alone), &frame(&mut lit));
        println!(
            "{backend:?}: {darker} pixels in shadow, {brighter} brighter, {acne} changed by the \
             effect alone"
        );
        assert!(
            darker > 100,
            "{backend:?}: the near ball shadows the far one, {darker} pixels darker"
        );
        assert_eq!(
            brighter, 0,
            "{backend:?}: a shadow only ever darkens, {brighter} brighter"
        );
        // With nothing to cast onto, the same ball is not shadowed by itself, up to where its
        // surface turns away from the light.
        assert_eq!(
            acne, 0,
            "{backend:?}: a lone ball casts no shadow on itself, {acne} pixels changed"
        );
        // The sky is behind every caster, so no shadow reaches it; and a shadowed pixel keeps the
        // ambient light of the scene rather than turning into a hole.
        assert_eq!(
            without.pixel(2, 2),
            with.pixel(2, 2),
            "{backend:?}: the sky is not shadowed"
        );
        let darkest = (0..SIZE)
            .flat_map(|y| (0..SIZE).map(move |x| (x, y)))
            .filter(|&(x, y)| luminance(with.pixel(x, y)) + 25 < luminance(without.pixel(x, y)))
            .map(|(x, y)| luminance(with.pixel(x, y)))
            .min()
            .unwrap();
        assert!(
            darkest > 0,
            "{backend:?}: a shadow leaves the surface's ambient light, not a hole"
        );
    }
}

/// A cube two meters across with flat faces: the sphere's own grid, pushed back out onto the cube
/// it was projected from.
fn box_mesh() -> VgMesh {
    const AXES: [[f32; 3]; 6] = [
        [1.0, 0.0, 0.0],
        [-1.0, 0.0, 0.0],
        [0.0, 1.0, 0.0],
        [0.0, -1.0, 0.0],
        [0.0, 0.0, 1.0],
        [0.0, 0.0, -1.0],
    ];
    let mut source = builder::cube_sphere(2);
    let per_face = source.positions.len() / 6;
    let corners = source.positions.iter_mut().zip(&mut source.normals);
    for (i, (p, n)) in corners.enumerate() {
        let longest = p.iter().fold(0.0f32, |m, c| m.max(c.abs()));
        *p = p.map(|c| c / longest);
        *n = AXES[i / per_face];
    }
    builder::build(&source)
}

/// A slab 3 cm thick and 60 cm square lying on a floor, seen from 40 cm straight above the edge at
/// x = 0.3, with whatever light `light` spawns and the shadows at `strength`; every other setting
/// is as the renderer starts. A light travelling along (1, -0.6, 0) puts the slab's shadow on a
/// strip of floor 5 cm wide past that edge: six pixels wide, down the middle of the frame.
fn thin_slab(backend: Backend, strength: f32, light: impl FnOnce(&mut App)) -> Option<Image> {
    let (mut app, _) = thin_slab_of(backend, strength, 1.0, light)?;
    Some(frame(&mut app))
}

/// The scene of `thin_slab` and the slab's own material, whose alpha is `alpha`: at 1 it is the
/// floor's material again, below it the slab is a see-through pane.
fn thin_slab_of(
    backend: Backend,
    strength: f32,
    alpha: f32,
    light: impl FnOnce(&mut App),
) -> Option<(App, luna_ecs::Entity)> {
    let mut app = new_app(backend, SIZE)?;
    let mesh = Some(spawn_mesh(&mut app.registry, &box_mesh()));
    let grey = |alpha: f32| Material {
        base_color: [0.85, 0.85, 0.85, alpha],
        blend: if alpha < 1.0 {
            Material::BLEND
        } else {
            Material::OPAQUE
        },
        roughness: 0.7,
        ..Material::default()
    };
    let floor = app.registry.spawn((grey(1.0),));
    let slab = app.registry.spawn((grey(alpha),));
    let half = std::f32::consts::FRAC_1_SQRT_2;
    app.registry.spawn((
        Transform {
            translation: [0.325, 0.4, 0.0],
            // Looking straight down, with +X to the right of the frame.
            rotation: [-half, 0.0, 0.0, half],
            scale: [1.0; 3],
        },
        Camera {
            fov_y: FOV,
            near: NEAR,
            active: 1,
            target: None,
        },
    ));
    for (translation, scale, material) in [
        ([0.0, -0.5, 0.0], [10.0, 0.5, 10.0], Some(floor)),
        ([0.0, 0.015, 0.0], [0.3, 0.015, 0.3], Some(slab)),
    ] {
        app.registry.spawn((
            Transform {
                translation,
                rotation: [0.0, 0.0, 0.0, 1.0],
                scale,
            },
            MeshInstance { mesh, material },
        ));
    }
    light(&mut app);
    set_shadow_strength(&mut app, strength);
    set_fx(&mut app, |fx| {
        fx.bloom.bloom_intensity = 0.0;
    });
    app.update();
    app.update();
    Some((app, slab))
}

/// Pixels the shadows darken in the thin slab's frame: in the columns its shadow can fall on, and
/// anywhere else.
fn thin_slab_shadow(without: &Image, with: &Image) -> (usize, usize) {
    let strip = SIZE / 2 - 4..SIZE / 2 + 4;
    let (mut inside, mut outside) = (0, 0);
    for y in 0..SIZE {
        for x in 0..SIZE {
            if luminance(with.pixel(x, y)) + 25 < luminance(without.pixel(x, y)) {
                match strip.contains(&x) {
                    true => inside += 1,
                    false => outside += 1,
                }
            }
        }
    }
    (inside, outside)
}

#[test]
fn a_thin_slab_on_a_floor_casts_the_suns_shadow_beside_it_as_the_renderer_starts() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        let build = |strength: f32| {
            thin_slab(backend, strength, |app| {
                app.registry.spawn((
                    Transform::looking_along([1.0, -0.6, 0.0]),
                    DirectionalLight {
                        color: [1.0; 3],
                        illuminance: 3.0,
                        ..DirectionalLight::default()
                    },
                ));
            })
        };
        let (Some(without), Some(with)) = (build(0.0), build(1.0)) else {
            continue;
        };
        let (shadow, stray) = thin_slab_shadow(&without, &with);
        println!(
            "{backend:?}: {shadow} pixels of floor beside the slab in its shadow, {stray} darkened \
             anywhere else"
        );
        assert!(
            shadow > 100,
            "{backend:?}: a slab 3 cm thick shadows the floor beside it, {shadow} pixels"
        );
        assert_eq!(
            stray, 0,
            "{backend:?}: the floor and the slab's top do not shadow themselves"
        );
    }
}

/// A floor seen from two metres straight above, with the light `light` spawns, a caster `cast`
/// spawns half a metre over it, and every shadow at `strength`; every other setting is as the
/// renderer starts. Lights from the left at 45 degrees put the shadow of a caster over the middle
/// of the floor right of what the camera sees of the caster.
fn floor_under(
    backend: Backend,
    strength: f32,
    light: fn(&mut App),
    cast: fn(&mut App),
) -> Option<Image> {
    let mut app = new_app(backend, SIZE)?;
    let mesh = Some(spawn_mesh(&mut app.registry, &box_mesh()));
    let material = Some(app.registry.spawn((Material {
        base_color: [0.85, 0.85, 0.85, 1.0],
        roughness: 0.7,
        ..Material::default()
    },)));
    let half = std::f32::consts::FRAC_1_SQRT_2;
    app.registry.spawn((
        Transform {
            translation: [0.5, 2.0, 0.0],
            // Looking straight down, with +X to the right of the frame.
            rotation: [-half, 0.0, 0.0, half],
            scale: [1.0; 3],
        },
        Camera {
            fov_y: FOV,
            near: NEAR,
            active: 1,
            target: None,
        },
    ));
    app.registry.spawn((
        Transform {
            translation: [0.0, -0.5, 0.0],
            rotation: [0.0, 0.0, 0.0, 1.0],
            scale: [10.0, 0.5, 10.0],
        },
        MeshInstance { mesh, material },
    ));
    light(&mut app);
    cast(&mut app);
    set_shadow_strength(&mut app, strength);
    each::<PointLight>(&mut app, |l| l.shadow_strength = strength);
    set_fx(&mut app, |fx| fx.bloom.bloom_intensity = 0.0);
    app.update();
    app.update();
    Some(frame(&mut app))
}

/// The lights `floor_under` is lit by: a sun and two lamps, each from up and to the left.
fn floor_sun(app: &mut App) {
    app.registry.spawn((
        Transform::looking_along([1.0, -1.0, 0.0]),
        DirectionalLight {
            color: [1.0; 3],
            illuminance: 3.0,
            ..DirectionalLight::default()
        },
    ));
}

fn floor_spot(app: &mut App) {
    app.registry.spawn((
        Transform {
            translation: [-2.0, 2.5, 0.0],
            ..Transform::looking_along([1.0, -1.0, 0.0])
        },
        SpotLight {
            color: [1.0; 3],
            intensity: 40.0,
            range: 20.0,
            inner_angle: soft_edge(0.6),
            outer_angle: 0.6,
            ..SpotLight::default()
        },
    ));
}

fn floor_point(app: &mut App) {
    app.registry.spawn((
        Transform::from_translation([-2.0, 2.5, 0.0]),
        PointLight {
            color: [1.0; 3],
            intensity: 40.0,
            range: 20.0,
            ..PointLight::default()
        },
    ));
}

/// The casters outside the cluster lists `floor_under` puts over the floor: a dynamic mesh and an
/// overlay square 60 cm across, and a strand 30 cm wide lying across the whole view.
fn floor_dynamic(app: &mut App) {
    let vertex = |x: f32, z: f32| DynamicVertex {
        position: [x, 0.5, z],
        normal: [0.0, 1.0, 0.0],
    };
    let corners = [(-0.3, -0.3), (0.3, -0.3), (-0.3, 0.3), (0.3, 0.3)];
    let vertices = corners.map(|(x, z)| vertex(x, z));
    let e = app.registry.spawn((DynamicMesh { material: None },));
    set_dynamic_mesh(&mut app.registry, e, &vertices, &[0, 2, 1, 1, 2, 3]);
}

fn floor_strand(app: &mut App) {
    let lying = glam::Mat4::from_translation(Vec3::new(0.0, 0.5, 0.0))
        * glam::Mat4::from_rotation_x(std::f32::consts::FRAC_PI_2);
    spawn_strand_placed(app, lying);
}

fn floor_overlay(app: &mut App) {
    overlay(app, |_, d| {
        let p = |x: f32, z: f32| Vec3::new(x, 0.5, z);
        let white = [255; 4];
        d.triangle_casting_shadow(p(-0.3, -0.3), p(-0.3, 0.3), p(0.3, -0.3), white, true);
        d.triangle_casting_shadow(p(0.3, -0.3), p(-0.3, 0.3), p(0.3, 0.3), white, true);
    });
}

#[test]
fn a_dynamic_mesh_a_strand_and_an_overlay_caster_each_shadow_the_floor_under_every_light() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        let lights = [
            ("the sun", floor_sun as fn(&mut App)),
            ("a spot", floor_spot),
            ("a point light", floor_point),
        ];
        let casters = [
            ("a dynamic mesh", floor_dynamic as fn(&mut App)),
            ("a strand", floor_strand),
            ("an overlay caster", floor_overlay),
        ];
        for (light_name, light) in lights {
            for (caster_name, cast) in casters {
                let (Some(without), Some(with)) = (
                    floor_under(backend, 0.0, light, cast),
                    floor_under(backend, 1.0, light, cast),
                ) else {
                    continue;
                };
                let shadowed = (0..SIZE * SIZE)
                    .filter(|i| {
                        let (x, y) = (i % SIZE, i / SIZE);
                        luminance(with.pixel(x, y)) + 25 < luminance(without.pixel(x, y))
                    })
                    .count();
                println!("{backend:?}: {caster_name} under {light_name} shadows {shadowed} pixels");
                assert!(
                    shadowed > 60,
                    "{backend:?}: {caster_name} shadows the floor under {light_name}, {shadowed} pixels"
                );
            }
        }
    }
}

/// `floor_dynamic` drawn with a material of blend `blend` and alpha `alpha`, cut off below half.
fn floor_dynamic_of(app: &mut App, blend: u32, alpha: f32) {
    floor_dynamic(app);
    let material = app.registry.spawn((Material {
        base_color: [0.8, 0.8, 0.8, alpha],
        blend,
        alpha_cutoff: 0.5,
        ..Material::default()
    },));
    each::<DynamicMesh>(app, |m| m.material = Some(material));
}

#[test]
fn a_dynamic_mesh_casts_as_much_as_its_material_lets_it_draw() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        for (light_name, light) in [
            ("the sun", floor_sun as fn(&mut App)),
            ("a spot", floor_spot),
        ] {
            let casters = [
                (|_: &mut App| {}) as fn(&mut App),
                |app| floor_dynamic_of(app, Material::CUTOUT, 0.6),
                |app| floor_dynamic_of(app, Material::CUTOUT, 0.4),
                |app| floor_dynamic_of(app, Material::BLEND, 0.0),
            ];
            let images = casters.map(|cast| floor_under(backend, 1.0, light, cast));
            let [Some(none), Some(kept), Some(cut), Some(clear)] = &images else {
                continue;
            };
            let shadowed = (0..SIZE * SIZE)
                .filter(|i| {
                    let (x, y) = (i % SIZE, i / SIZE);
                    luminance(kept.pixel(x, y)) + 25 < luminance(none.pixel(x, y))
                })
                .count();
            println!("{backend:?}: a cutout kept shadows {shadowed} pixels under {light_name}");
            assert!(
                shadowed > 60,
                "{backend:?}: a cutout kept casts under {light_name}"
            );
            // A cutout under its cutoff and a blended mesh with nothing of its own draw nothing and
            // cast nothing: the floor is as it is with no caster at all.
            assert!(
                cut.rgba == none.rgba,
                "{backend:?}: a cutout cut away, {light_name}"
            );
            assert!(
                clear.rgba == none.rgba,
                "{backend:?}: blended, {light_name}"
            );
        }
    }
}

#[test]
fn a_strand_behind_a_wall_reads_darker_than_one_beside_it() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        let Some(mut app) = new_app(backend, SIZE) else {
            continue;
        };
        // A wall two metres tall and wide stands between the sun, coming from +x, and a strand
        // behind it; a second strand stands beside the wall's shadow. The camera looks at both
        // from the side the sun shines towards.
        let mesh = Some(spawn_mesh(&mut app.registry, &box_mesh()));
        app.registry.spawn((
            Transform {
                translation: [1.0, 0.0, 0.0],
                rotation: [0.0, 0.0, 0.0, 1.0],
                scale: [0.1, 2.5, 1.0],
            },
            MeshInstance {
                mesh,
                material: None,
            },
        ));
        let (behind, beside) = (Vec3::ZERO, Vec3::new(0.0, 0.0, 3.0));
        spawn_strand(&mut app, behind);
        spawn_strand(&mut app, beside);
        let eye = Vec3::new(-4.0, 0.0, 1.5);
        let pose = Transform {
            translation: eye.to_array(),
            ..Transform::looking_along([1.0, 0.0, 0.0])
        };
        let turn = glam::Quat::from_array(pose.rotation);
        app.registry.spawn((
            pose,
            Camera {
                fov_y: FOV,
                near: NEAR,
                active: 1,
                target: None,
            },
        ));
        app.registry.spawn((
            Transform::looking_along([-1.0, 0.0, 0.0]),
            DirectionalLight {
                color: [1.0; 3],
                illuminance: 3.0,
                ..DirectionalLight::default()
            },
        ));
        set_fx(&mut app, |fx| fx.bloom.bloom_intensity = 0.0);
        app.update();
        app.update();
        let image = frame(&mut app);
        let at = |p: Vec3| {
            let (x, y) = pixel_from(eye, turn, p + Vec3::new(0.0, 0.5, 0.0));
            image.pixel(x, y)
        };
        let (dark, lit) = (at(behind), at(beside));
        println!("{backend:?}: the strand behind the wall {dark:?}, beside it {lit:?}");
        assert!(
            luminance(dark) + 40 < luminance(lit),
            "{backend:?}: the wall shadows the strand behind it, {dark:?} against {lit:?}"
        );
    }
}

/// The sun of the thin slab's tests, and the spot that stands in for it.
fn slab_sun(app: &mut App) {
    app.registry.spawn((
        Transform::looking_along([1.0, -0.6, 0.0]),
        DirectionalLight {
            color: [1.0; 3],
            illuminance: 3.0,
            ..DirectionalLight::default()
        },
    ));
}

fn slab_spot(app: &mut App) {
    app.registry.spawn((
        Transform {
            translation: [-1.39, 1.03, 0.0],
            ..Transform::looking_along([1.0, -0.6, 0.0])
        },
        SpotLight {
            color: [1.0; 3],
            intensity: 40.0,
            range: 40.0,
            inner_angle: soft_edge(0.35),
            outer_angle: 0.35,
            ..SpotLight::default()
        },
    ));
}

#[test]
fn a_see_through_pane_casts_no_shadow_and_a_slab_made_see_through_stops_casting() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        for (name, light) in [("the sun", slab_sun as fn(&mut App)), ("a spot", slab_spot)] {
            // The slab as a pane that lets 95 percent through: with the shadows off, with them
            // on, and the opaque slab, which casts.
            let (Some((mut open, _)), Some((mut pane, _)), Some((mut solid, material))) = (
                thin_slab_of(backend, 0.0, 0.05, light),
                thin_slab_of(backend, 1.0, 0.05, light),
                thin_slab_of(backend, 1.0, 1.0, light),
            ) else {
                continue;
            };
            let open = frame(&mut open);
            let cast = thin_slab_shadow(&open, &frame(&mut solid));
            let none = thin_slab_shadow(&open, &frame(&mut pane));
            // The opaque slab's own material becomes the pane's, in the App that drew its shadow.
            let m = solid.registry.get_mut::<Material>(material).unwrap();
            m.base_color[3] = 0.05;
            m.blend = Material::BLEND;
            solid.update();
            solid.update();
            let edited = thin_slab_shadow(&open, &frame(&mut solid));
            println!(
                "{backend:?}, {name}: the opaque slab darkens {cast:?} pixels (beside it, \
                 elsewhere), the pane {none:?}, the slab made a pane {edited:?}"
            );
            assert!(
                cast.0 > 100,
                "{backend:?}, {name}: the opaque slab shadows the floor beside it, {cast:?}"
            );
            assert_eq!(
                none,
                (0, 0),
                "{backend:?}, {name}: a pane that lets 95 percent through darkens no pixel"
            );
            assert_eq!(
                edited,
                (0, 0),
                "{backend:?}, {name}: a slab whose material became see-through casts no longer"
            );
        }
    }
}

/// A square half a metre across lying 50 cm over a floor, drawn with a 4 x 4 checker whose dark
/// cells have alpha 1 and whose light ones 0.4, cut out at `cutoff`, with whatever light `light`
/// spawns and the shadows at `strength`. The camera looks straight down from a metre over the
/// floor, 60 cm to the side the light travels to: the square is at the left edge of the frame and
/// its shadow on the floor right of the frame's first fifth.
fn checker_leaf(
    backend: Backend,
    strength: f32,
    cutoff: f32,
    light: impl FnOnce(&mut App),
) -> Option<(App, luna_ecs::Entity)> {
    let mut app = new_app(backend, SIZE)?;
    let pixels: Vec<u8> = (0..64 * 64)
        .flat_map(|i| {
            let solid = (i % 64 / 16 + i / 64 / 16) % 2 == 0;
            [40, 160, 40, if solid { 255 } else { 102 }]
        })
        .collect();
    let texture = spawn_texture(&mut app.registry, 64, 64, pixels);
    let floor = app.registry.spawn((Material {
        base_color: [0.85, 0.85, 0.85, 1.0],
        roughness: 0.7,
        ..Material::default()
    },));
    let leaf = app.registry.spawn((Material {
        base_color: [1.0; 4],
        roughness: 0.7,
        base_color_tex: Some(texture),
        blend: Material::CUTOUT,
        alpha_cutoff: cutoff,
        ..Material::default()
    },));
    let half = std::f32::consts::FRAC_1_SQRT_2;
    // Looking straight down, with +X to the right of the frame.
    let down = [-half, 0.0, 0.0, half];
    app.registry.spawn((
        Transform {
            translation: [0.6, 1.0, 0.0],
            rotation: down,
            scale: [1.0; 3],
        },
        Camera {
            fov_y: FOV,
            near: NEAR,
            active: 1,
            target: None,
        },
    ));
    let floor_mesh = spawn_mesh(&mut app.registry, &box_mesh());
    app.registry.spawn((
        Transform {
            translation: [0.0, -0.5, 0.0],
            rotation: [0.0, 0.0, 0.0, 1.0],
            scale: [10.0, 0.5, 10.0],
        },
        MeshInstance {
            mesh: Some(floor_mesh),
            material: Some(floor),
        },
    ));
    let sheet = spawn_mesh(&mut app.registry, &sheet_mesh());
    app.registry.spawn((
        Transform {
            translation: [0.0, 0.5, 0.0],
            // The sheet's face turned from +Z up to +Y.
            rotation: down,
            scale: [0.25; 3],
        },
        MeshInstance {
            mesh: Some(sheet),
            material: Some(leaf),
        },
    ));
    light(&mut app);
    set_shadow_strength(&mut app, strength);
    set_fx(&mut app, |fx| fx.bloom.bloom_intensity = 0.0);
    app.update();
    app.update();
    Some((app, leaf))
}

/// The sun of the checker square's tests, and a spot standing on the same line through the square.
fn leaf_sun(app: &mut App) {
    app.registry.spawn((
        Transform::looking_along([1.0, -1.0, 0.0]),
        DirectionalLight {
            color: [1.0; 3],
            illuminance: 3.0,
            ..DirectionalLight::default()
        },
    ));
}

fn leaf_spot(app: &mut App) {
    app.registry.spawn((
        Transform {
            translation: [-1.0, 1.5, 0.0],
            ..Transform::looking_along([1.0, -1.0, 0.0])
        },
        SpotLight {
            color: [1.0; 3],
            intensity: 60.0,
            range: 40.0,
            inner_angle: soft_edge(0.6),
            outer_angle: 0.6,
            ..SpotLight::default()
        },
    ));
}

/// Pixels of floor the checker square's shadow darkens: right of the frame's first fifth, where
/// the square itself is not.
fn leaf_shadow(without: &Image, with: &Image) -> usize {
    (0..SIZE)
        .flat_map(|y| (SIZE / 5..SIZE).map(move |x| (x, y)))
        .filter(|&(x, y)| luminance(with.pixel(x, y)) + 25 < luminance(without.pixel(x, y)))
        .count()
}

#[test]
fn a_cutout_square_casts_the_shadow_of_its_image_under_the_sun_and_a_spot() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        for (name, light) in [("the sun", leaf_sun as fn(&mut App)), ("a spot", leaf_spot)] {
            // Cut at 0.3 every cell is kept and the square is whole; cut at 0.5 the light cells
            // are holes, half the square.
            let (Some((mut open, _)), Some((mut whole, _)), Some((mut leaf, _))) = (
                checker_leaf(backend, 0.0, 0.5, light),
                checker_leaf(backend, 1.0, 0.3, light),
                checker_leaf(backend, 1.0, 0.5, light),
            ) else {
                continue;
            };
            let open = frame(&mut open);
            let whole = leaf_shadow(&open, &frame(&mut whole));
            let leaf = leaf_shadow(&open, &frame(&mut leaf));
            println!(
                "{backend:?}, {name}: the whole square shadows {whole} pixels, the checker {leaf}"
            );
            assert!(
                whole > 300,
                "{backend:?}, {name}: the whole square shadows the floor, {whole} pixels"
            );
            let share = leaf as f32 / whole as f32;
            assert!(
                (0.3..0.7).contains(&share),
                "{backend:?}, {name}: the checker's holes let the light through, {leaf} of {whole}"
            );
        }
    }
}

#[test]
fn changing_a_cutoff_changes_its_shadow_in_the_next_frame() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        for (name, light) in [("the sun", leaf_sun as fn(&mut App)), ("a spot", leaf_spot)] {
            let (Some((mut open, _)), Some((mut whole, _)), Some((mut app, leaf))) = (
                checker_leaf(backend, 0.0, 0.5, light),
                checker_leaf(backend, 1.0, 0.3, light),
                checker_leaf(backend, 1.0, 0.5, light),
            ) else {
                continue;
            };
            let open = frame(&mut open);
            let whole = leaf_shadow(&open, &frame(&mut whole));
            let holed = leaf_shadow(&open, &frame(&mut app));
            // Nothing moves: only the material's cutoff, which now keeps every cell.
            app.registry.get_mut::<Material>(leaf).unwrap().alpha_cutoff = 0.3;
            app.update();
            let filled = leaf_shadow(&open, &frame(&mut app));
            println!(
                "{backend:?}, {name}: the checker shadows {holed} pixels, {filled} a frame after \
                 its cutoff keeps every cell, the whole square {whole}"
            );
            assert!(
                holed * 10 < whole * 7,
                "{backend:?}, {name}: cut at 0.5 the shadow has holes, {holed} of {whole}"
            );
            assert!(
                filled.abs_diff(whole) * 20 <= whole,
                "{backend:?}, {name}: the next frame's shadow is the whole square's, {filled} \
                 against {whole}"
            );
        }
    }
}

#[test]
fn a_lights_own_bias_takes_away_the_shadow_of_what_is_thinner_than_it() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        for (name, light) in [("the sun", slab_sun as fn(&mut App)), ("a spot", slab_spot)] {
            let (Some((mut open, _)), Some((mut app, _))) = (
                thin_slab_of(backend, 0.0, 1.0, light),
                thin_slab_of(backend, 1.0, 1.0, light),
            ) else {
                continue;
            };
            let open = frame(&mut open);
            let kept = thin_slab_shadow(&open, &frame(&mut app));
            // The slab is 3 cm thick, so the floor in its shadow lies under 6 cm behind it along
            // the light: 10 cm of bias puts every such receiver in front of its caster.
            each::<DirectionalLight>(&mut app, |l| l.shadow_bias = 0.1);
            each::<SpotLight>(&mut app, |l| l.shadow_bias = 0.1);
            app.update();
            app.update();
            let biased = thin_slab_shadow(&open, &frame(&mut app));
            println!(
                "{backend:?}, {name}: the slab darkens {kept:?} pixels (beside it, elsewhere) \
                 with no bias of the light's own, {biased:?} with 10 cm"
            );
            assert!(
                kept.0 > 100,
                "{backend:?}, {name}: with no bias of its own the slab's shadow is whole, {kept:?}"
            );
            assert_eq!(
                biased,
                (0, 0),
                "{backend:?}, {name}: 10 cm of the light's bias takes the shadow away"
            );
        }
    }
}

#[test]
fn a_tall_caster_far_ahead_shadows_the_ground_at_the_cameras_feet() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // The camera stands a meter over the ground and looks at a pole nine meters ahead, with
        // the sun low in front of it. The top of the pole is far outside the slice of the view the
        // first cascade is fitted to -- nearer the sun than anything in it -- and its shadow lands
        // two and a half meters from the eye, well inside that slice.
        let build = |strength: f32| -> Option<App> {
            let mut app = new_app(backend, SIZE)?;
            let mesh = Some(spawn_mesh(&mut app.registry, &sphere_mesh()));
            let material = Some(app.registry.spawn((Material {
                base_color: [0.85, 0.85, 0.85, 1.0],
                roughness: 0.7,
                ..Material::default()
            },)));
            app.registry.spawn((
                Transform::IDENTITY,
                Camera {
                    fov_y: FOV,
                    near: NEAR,
                    active: 1,
                    target: None,
                },
            ));
            // The ground: a ball flattened until its top is level, a meter below the eye.
            app.registry.spawn((
                Transform {
                    translation: [0.0, -1.05, 0.0],
                    rotation: [0.0, 0.0, 0.0, 1.0],
                    scale: [30.0, 0.05, 30.0],
                },
                MeshInstance { mesh, material },
            ));
            // The pole, from the ground to nine meters up.
            app.registry.spawn((
                Transform {
                    translation: [0.0, 4.0, -9.0],
                    rotation: [0.0, 0.0, 0.0, 1.0],
                    scale: [0.5, 5.0, 0.5],
                },
                MeshInstance { mesh, material },
            ));
            app.registry.spawn((
                Transform::looking_along([0.0, -1.0, 1.0]),
                DirectionalLight {
                    color: [1.0; 3],
                    illuminance: 3.0,
                    ..DirectionalLight::default()
                },
            ));
            set_shadow_strength(&mut app, strength);
            set_shadow_distance(&mut app, 40.0);
            set_fx(&mut app, |fx| {
                fx.bloom.bloom_intensity = 0.0;
            });
            app.update();
            app.update();
            Some(app)
        };
        let (Some(mut off), Some(mut on)) = (build(0.0), build(1.0)) else {
            continue;
        };
        let (without, with) = (frame(&mut off), frame(&mut on));
        // The ground two and a half meters ahead, straight under the line to the pole, and the
        // same ground well to one side of the pole's shadow.
        let (under, beside) = ((SIZE / 2, 67), (SIZE / 2 + 30, 67));
        let read = |image: &Image, (x, y): (u32, u32)| luminance(image.pixel(x, y));
        println!(
            "{backend:?}: the ground under the pole's shadow {} -> {}, beside it {} -> {}",
            read(&without, under),
            read(&with, under),
            read(&without, beside),
            read(&with, beside)
        );
        assert!(
            read(&with, under) + 25 < read(&without, under),
            "{backend:?}: the top of the pole shadows the ground near the eye, {} against {}",
            read(&with, under),
            read(&without, under)
        );
        assert!(
            read(&with, beside) + 25 >= read(&without, beside),
            "{backend:?}: the ground beside the shadow keeps the sun, {} against {}",
            read(&with, beside),
            read(&without, beside)
        );
    }
}

/// A camera at `eye` looking at `at`, `fov` radians tall, with the world's up at the top of the
/// frame.
fn camera_at(eye: Vec3, at: Vec3, fov: f32) -> (Transform, Camera) {
    let view = glam::camera::rh::view::look_to_mat4(eye, at - eye, Vec3::Y);
    let (_, rotation, _) = view.inverse().to_scale_rotation_translation();
    let pose = Transform {
        translation: eye.to_array(),
        rotation: rotation.to_array(),
        scale: [1.0; 3],
    };
    let camera = Camera {
        fov_y: fov,
        near: NEAR,
        active: 1,
        target: None,
    };
    (pose, camera)
}

/// The side of the frames of the tests of what casts the sun's shadow.
const CASTERS_SIZE: u32 = 256;

/// Grey ground with its top at y = 0 and the `casters` on it, under a sun travelling along `sun`
/// whose shadows are `strength` dark and reach 40 m, seen from `camera`; `tweak` runs before the
/// first frame, and two frames are drawn.
fn ground_scene(
    backend: Backend,
    camera: (Transform, Camera),
    sun: [f32; 3],
    casters: Vec<(VgMesh, Transform)>,
    strength: f32,
    tweak: impl FnOnce(&mut App),
) -> Option<App> {
    let mut app = new_app(backend, CASTERS_SIZE)?;
    let material = Some(app.registry.spawn((Material {
        base_color: [0.85, 0.85, 0.85, 1.0],
        roughness: 0.7,
        ..Material::default()
    },)));
    app.registry.spawn(camera);
    let ground = Transform {
        translation: [0.0, -0.5, 0.0],
        rotation: [0.0, 0.0, 0.0, 1.0],
        scale: [30.0, 0.5, 30.0],
    };
    for (mesh, place) in std::iter::once((box_mesh(), ground)).chain(casters) {
        let mesh = Some(spawn_mesh(&mut app.registry, &mesh));
        app.registry.spawn((place, MeshInstance { mesh, material }));
    }
    app.registry.spawn((
        Transform::looking_along(sun),
        DirectionalLight {
            color: [1.0; 3],
            illuminance: 3.0,
            ..DirectionalLight::default()
        },
    ));
    set_shadow_strength(&mut app, strength);
    set_shadow_distance(&mut app, 40.0);
    set_fx(&mut app, |fx| {
        fx.bloom.bloom_intensity = 0.0;
    });
    tweak(&mut app);
    app.update();
    app.update();
    Some(app)
}

/// Pixels `with` shows clearly darker than `without`.
fn darkened_pixels(without: &Image, with: &Image) -> usize {
    (0..with.height)
        .flat_map(|y| (0..with.width).map(move |x| (x, y)))
        .filter(|&(x, y)| luminance(with.pixel(x, y)) + 25 < luminance(without.pixel(x, y)))
        .count()
}

/// Pixels in which two frames differ at all.
fn differing_pixels(a: &Image, b: &Image) -> usize {
    (0..a.height)
        .flat_map(|y| (0..a.width).map(move |x| (x, y)))
        .filter(|&(x, y)| a.pixel(x, y) != b.pixel(x, y))
        .count()
}

/// A ball of radius `radius` resting `height` meters over the ground, its centre at `x`, `z`.
fn ball_at(x: f32, height: f32, z: f32, radius: f32) -> (VgMesh, Transform) {
    let place = Transform {
        translation: [x, height, z],
        rotation: [0.0, 0.0, 0.0, 1.0],
        scale: [radius; 3],
    };
    (sphere_mesh(), place)
}

#[test]
fn a_balls_ground_shadow_is_whole_from_either_side_of_the_shadow_axis() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // A ball lit from the side, its shadow lying along +X, seen from in front of that line
        // and from behind it. The ball is drawn at its finest level of detail, so it is many
        // clusters and the half facing away from the camera is a set of whole ones. However the
        // camera culls what it draws -- clusters facing away from it, clusters the ball's own front
        // hides -- the whole ball casts, so the shadow is the one a camera that culls nothing
        // gets, and the same seen from either side.
        let shadow = |side: f32, culling: bool| -> Option<usize> {
            let camera = camera_at(
                Vec3::new(0.6, 2.5, 4.0 * side),
                Vec3::new(0.6, 0.0, 0.0),
                0.6,
            );
            let build = |strength: f32| -> Option<Image> {
                let ball = vec![ball_at(0.0, 0.6, 0.0, 0.5)];
                let mut app =
                    ground_scene(backend, camera, [1.0, -1.0, 0.0], ball, strength, |app| {
                        set(app, |s| {
                            s.occlusion = culling;
                            s.backface_culling = culling;
                            s.lod_threshold_px = 0.25;
                        })
                    })?;
                Some(frame(&mut app))
            };
            Some(darkened_pixels(&build(0.0)?, &build(1.0)?))
        };
        let Some(front) = shadow(1.0, true) else {
            continue;
        };
        let read = [
            front,
            shadow(1.0, false).unwrap(),
            shadow(-1.0, true).unwrap(),
            shadow(-1.0, false).unwrap(),
        ];
        println!(
            "{backend:?}: shadow pixels (in front culling, in front not, behind culling, behind \
             not) {read:?}"
        );
        assert!(read.iter().all(|&n| n > 150), "{backend:?}: {read:?}");
        // The sun's list does not depend on the camera's culling at all; what is left is the
        // ball's own pixels, a few of them differently rounded from either side.
        let close = |a: usize, b: usize| a.abs_diff(b) <= a.max(b) / 100;
        assert!(
            close(read[0], read[1]) && close(read[2], read[3]),
            "{backend:?}: what the camera culls changes the ball's shadow, {read:?}"
        );
        assert!(
            close(read[0], read[2]),
            "{backend:?}: the shadow differs between the two sides, {read:?}"
        );
    }
}

#[test]
fn a_pillar_hidden_behind_a_wall_casts_its_shadow_past_the_wall() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // A wall four meters tall between the camera and a pillar, with the sun low from the left:
        // the pillar's long shadow reaches out past the wall's end onto ground the camera sees. The
        // pillar stands far from that end, so the depth pyramid's coarse texels around it see
        // nothing but the wall. The
        // pillar is drawn at its finest level of detail, so it is many clusters, which the
        // camera's occlusion test finds hidden one by one. The camera is moved a little after the
        // first frames, so the cascades are drawn again by a frame whose camera already knows the
        // pillar is hidden. The shadow is the one a camera that tests no occlusion gets.
        let eye = Vec3::new(0.0, 3.0, 6.0);
        let at = Vec3::new(1.5, 0.0, -3.0);
        let build = |pillar: bool, strength: f32, occlusion: bool| -> Option<Image> {
            let wall = Transform {
                translation: [-2.0, 2.0, -1.0],
                rotation: [0.0, 0.0, 0.0, 1.0],
                scale: [4.0, 2.0, 0.1],
            };
            let mut casters = vec![(box_mesh(), wall)];
            if pillar {
                let place = Transform {
                    translation: [-2.0, 1.25, -3.0],
                    rotation: [0.0, 0.0, 0.0, 1.0],
                    scale: [0.3, 1.25, 0.6],
                };
                casters.push((sphere_mesh(), place));
            }
            let camera = camera_at(eye, at, 1.0);
            let sun = [1.0, -0.25, 0.0];
            let mut app = ground_scene(backend, camera, sun, casters, strength, |app| {
                set(app, |s| {
                    s.occlusion = occlusion;
                    s.lod_threshold_px = 0.25;
                })
            })?;
            let mut cameras = vec![];
            app.registry
                .query::<(luna_ecs::Entity, &Camera)>()
                .for_each(&mut app.registry, |(e, _)| cameras.push(e));
            app.registry
                .get_mut::<Transform>(cameras[0])
                .unwrap()
                .translation = (eye + Vec3::new(0.05, 0.0, 0.0)).to_array();
            app.update();
            app.update();
            Some(frame(&mut app))
        };
        let Some(without) = build(false, 1.0, true) else {
            continue;
        };
        let hidden = differing_pixels(
            &build(false, 0.0, true).unwrap(),
            &build(true, 0.0, true).unwrap(),
        );
        let shadow = darkened_pixels(&without, &build(true, 1.0, true).unwrap());
        let seen_through = darkened_pixels(
            &build(false, 1.0, false).unwrap(),
            &build(true, 1.0, false).unwrap(),
        );
        println!(
            "{backend:?}: the pillar changes {hidden} pixels unshadowed and shadows {shadow} \
             pixels of ground past the wall, {seen_through} without occlusion culling"
        );
        assert_eq!(hidden, 0, "{backend:?}: the wall hides the pillar");
        assert!(
            seen_through > 60,
            "{backend:?}: the pillar's shadow is out of view, {seen_through} pixels"
        );
        assert!(
            shadow.abs_diff(seen_through) <= seen_through / 20,
            "{backend:?}: the hidden pillar casts {shadow} pixels of shadow, not {seen_through}"
        );
    }
}

#[test]
fn a_ball_behind_the_camera_casts_its_shadow_into_view() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // The camera looks ahead and down; a ball stands behind it, outside its view, and the sun
        // comes in low over the camera's shoulder, so the ball's shadow lands in front of it.
        let camera = camera_at(Vec3::new(0.0, 2.0, 0.0), Vec3::new(0.0, 0.0, -4.0), 0.8);
        let build = |ball: bool, strength: f32| -> Option<App> {
            let casters = match ball {
                true => vec![ball_at(0.0, 2.0, 4.0, 0.6)],
                false => vec![],
            };
            ground_scene(
                backend,
                camera,
                [0.0, -0.3, -1.0],
                casters,
                strength,
                |_| {},
            )
        };
        let Some(mut without) = build(false, 1.0) else {
            continue;
        };
        let mut with = build(true, 1.0).unwrap();
        let unshadowed = differing_pixels(
            &frame(&mut build(false, 0.0).unwrap()),
            &frame(&mut build(true, 0.0).unwrap()),
        );
        let shadow = darkened_pixels(&frame(&mut without), &frame(&mut with));
        println!(
            "{backend:?}: the ball changes {unshadowed} pixels unshadowed and shadows {shadow}"
        );
        assert_eq!(unshadowed, 0, "{backend:?}: the ball is out of view");
        assert!(
            shadow > 100,
            "{backend:?}: the ball behind the camera casts no shadow, {shadow} pixels"
        );
        let listed = |app: &mut App| count(&stats(app), "shadow_visible_clusters");
        let (alone, both) = (listed(&mut without), listed(&mut with));
        assert!(
            both > alone,
            "{backend:?}: the sun lists {alone} clusters without the ball and {both} with it"
        );
    }
}

#[test]
fn the_suns_list_has_a_budget_of_its_own_and_counts_what_it_drops() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // A ball seen from the front, with the sun behind the camera: the camera lists the half
        // facing it, the sun the whole ball. With a camera budget twice what it lists, the sun's
        // quarter of it is half the camera's list, so the sun drops clusters and the camera none.
        let build = |budget: Option<u32>| -> Option<App> {
            let app = new_app_configured(backend, SIZE, |c| {
                if let Some(budget) = budget {
                    c.max_visible_clusters = budget;
                }
            })?;
            let material = Material::default();
            let mut app = scene_in(
                app,
                sphere_mesh(),
                material,
                Transform::IDENTITY,
                3.0,
                [0.0, 0.0, -1.0],
            );
            set(&mut app, |s| s.occlusion = false);
            app.update();
            app.update();
            Some(app)
        };
        let Some(mut free) = build(None) else {
            continue;
        };
        let camera = count(&stats(&mut free), "visible_clusters");
        let mut tight = build(Some(2 * camera as u32)).unwrap();
        let s = stats(&mut tight);
        let read = [
            "visible_clusters",
            "dropped_clusters",
            "shadow_visible_clusters",
            "shadow_dropped_clusters",
        ]
        .map(|key| count(&s, key));
        println!(
            "{backend:?}: the camera lists {camera} clusters; with a budget of twice that \
                  (camera listed, dropped, sun listed, dropped) {read:?}"
        );
        assert_eq!(
            read[..2],
            [camera, 0],
            "{backend:?}: the camera keeps its whole list"
        );
        assert_eq!(
            read[2],
            camera / 2,
            "{backend:?}: the sun lists a quarter of the budget"
        );
        assert!(
            read[3] > 0,
            "{backend:?}: the sun drops what is past its budget"
        );
        // The capability reports the same numbers without waiting, a few frames later.
        let mut reported = json!(null);
        for _ in 0..100 {
            tight.update();
            reported = app_stats(&mut tight)["shadow_dropped_clusters"].clone();
            if reported == json!(read[3]) {
                break;
            }
        }
        assert_eq!(reported, json!(read[3]), "{backend:?}");
    }
}

/// `render.stats` as the capability answers it.
fn app_stats(app: &mut App) -> serde_json::Value {
    app.invoke("render.stats", json!({})).unwrap()
}

#[test]
fn the_sky_lights_the_top_of_a_ball_bluer_than_its_bottom() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // A white ball and no direct light: what is left is the indirect term alone.
        let build = |lit: bool| -> Option<App> {
            let app = new_app(backend, SIZE)?;
            let material = Material {
                base_color: [0.9, 0.9, 0.9, 1.0],
                roughness: 0.8,
                ..Material::default()
            };
            let mut app = scene_in(
                app,
                sphere_mesh(),
                material,
                Transform::IDENTITY,
                3.0,
                [0.0, 0.0, -1.0],
            );
            let mut lights = vec![];
            app.registry
                .query::<(luna_ecs::Entity, &DirectionalLight)>()
                .for_each(&mut app.registry, |(e, _)| lights.push(e));
            for e in lights {
                app.registry
                    .get_mut::<DirectionalLight>(e)
                    .unwrap()
                    .illuminance = 0.0;
            }
            set_fx(&mut app, |fx| fx.bloom.bloom_intensity = 0.0);
            if !lit {
                black_sky(&mut app);
            }
            app.update();
            app.update();
            Some(app)
        };
        let Some(mut lit) = build(true) else { continue };
        let Some(mut dark) = build(false) else {
            continue;
        };
        let (with, without) = (frame(&mut lit), frame(&mut dark));
        let (cx, cy) = pixel_of(0.5, 0.62);
        let (fx, fy) = pixel_of(0.5, 0.38);
        let (crown, foot) = (with.pixel(cx, cy), with.pixel(fx, fy));
        println!("{backend:?}: crown {crown:?}, underside {foot:?}");
        assert!(
            luminance(crown) > luminance(foot) + 6,
            "{backend:?}: the sky lights the crown more than the underside, {crown:?} against \
             {foot:?}"
        );
        assert!(
            crown[2] > crown[0] + 4,
            "{backend:?}: the sky's blue reaches the crown, {crown:?}"
        );
        // With indirect light off, only emissive is left: the ball goes black.
        assert!(
            luminance(without.pixel(cx, cy)) < 12,
            "{backend:?}: a black sky leaves no indirect light, {:?}",
            without.pixel(cx, cy)
        );
    }
}

/// The white ball of `scene_in` with its sun turned down to nothing, so the sky lights it alone.
fn ball_under_the_sky(backend: Backend, f: impl FnOnce(&mut App)) -> Option<App> {
    let material = Material {
        base_color: [0.9, 0.9, 0.9, 1.0],
        roughness: 0.8,
        ..Material::default()
    };
    let mut app = scene_in(
        new_app(backend, SIZE)?,
        sphere_mesh(),
        material,
        Transform::IDENTITY,
        3.0,
        [0.0, 0.0, -1.0],
    );
    each::<DirectionalLight>(&mut app, |l| l.illuminance = 0.0);
    set_fx(&mut app, |fx| fx.bloom.bloom_intensity = 0.0);
    f(&mut app);
    app.update();
    app.update();
    Some(app)
}

#[test]
fn an_undersides_colour_does_not_follow_the_fog_colour_while_fog_is_off() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // The ground below a surface bounces the sky's light, whatever colour a fog that is off
        // would be.
        let underside = |color: [f32; 3]| {
            let mut app = ball_under_the_sky(backend, |app| {
                set_fog(
                    app,
                    Fog {
                        density: 0.0,
                        color,
                        ..Fog::default()
                    },
                );
            })?;
            let (x, y) = pixel_of(0.5, 0.38);
            Some(frame(&mut app).pixel(x, y))
        };
        let (Some(red), Some(blue)) = (underside([1.0, 0.0, 0.0]), underside([0.0, 0.0, 1.0]))
        else {
            continue;
        };
        println!("{backend:?}: underside with a red fog colour {red:?}, with a blue one {blue:?}");
        assert_eq!(red, blue, "{backend:?}: the fog colour tints the underside");
    }
}

#[test]
fn a_scene_sets_a_night_sky_and_an_overcast_one_and_the_ambient_follows() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // The ball takes the sky's light alone, so what the sky is drawn with is what it is lit by:
        // a night sky darkens both, and an overcast one turns both grey.
        let shoot = |f: fn(&mut Sky)| {
            let mut app = ball_under_the_sky(backend, |app| set_sky(app, f))?;
            let image = frame(&mut app);
            Some((image.pixel(4, 4), center(&image)))
        };
        let (Some((day_sky, day_ball)), Some((night_sky, night_ball)), Some((grey_sky, grey_ball))) = (
            shoot(|_| {}),
            shoot(|s| {
                s.zenith = [0.002, 0.003, 0.01];
                s.horizon = [0.004, 0.005, 0.012];
            }),
            shoot(|s| s.cloud_coverage = 1.0),
        ) else {
            continue;
        };
        println!(
            "{backend:?}: day sky {day_sky:?} ball {day_ball:?}, night sky {night_sky:?} ball \
             {night_ball:?}, overcast sky {grey_sky:?} ball {grey_ball:?}"
        );
        assert!(
            luminance(night_sky) * 4 < luminance(day_sky)
                && luminance(night_ball) * 4 < luminance(day_ball),
            "{backend:?}: a night sky darkens the sky and the ball"
        );
        let blueness = |p: [u8; 4]| p[2] as i32 - p[0] as i32;
        assert!(
            blueness(grey_sky) * 4 < blueness(day_sky),
            "{backend:?}: an overcast sky is grey, {grey_sky:?} against {day_sky:?}"
        );
        assert!(
            blueness(grey_ball) < blueness(day_ball) - 10,
            "{backend:?}: and so is the light it gives, {grey_ball:?} against {day_ball:?}"
        );
    }
}

#[test]
fn a_black_sky_darkens_hair_and_glass_as_it_darkens_a_wall() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // A red ball, a ribbon of strands in front of its middle and a glass ball beside it, with
        // the sun turned down to nothing: what lights each of them is the sky alone, so a black sky
        // leaves all three black.
        let shoot = |black: bool| {
            let mut app = strand_scene(backend, Some(1.5))?;
            each::<DirectionalLight>(&mut app, |l| l.illuminance = 0.0);
            let mesh = spawn_mesh(&mut app.registry, &sphere_mesh());
            let glass = app.registry.spawn((Material {
                base_color: [0.9, 0.9, 0.9, 0.7],
                blend: Material::BLEND,
                roughness: 0.8,
                shading: Material::LIT,
                ..Material::default()
            },));
            app.registry.spawn((
                Transform {
                    translation: [1.8, 0.0, 0.0],
                    rotation: [0.0, 0.0, 0.0, 1.0],
                    scale: [0.4, 0.4, 0.4],
                },
                MeshInstance {
                    mesh: Some(mesh),
                    material: Some(glass),
                },
            ));
            set_fx(&mut app, |fx| fx.bloom.bloom_intensity = 0.0);
            if black {
                black_sky(&mut app);
            }
            app.update();
            app.update();
            let image = frame(&mut app);
            // The glass ball's middle is 0.6 of a unit right of the view's middle at 3 meters.
            let glass_x = ((1.8 / 3.0 / (FOV / 2.0).tan() + 1.0) / 2.0 * SIZE as f32) as u32;
            Some((
                image.pixel(SIZE / 2 - 10, SIZE / 2),
                center(&image),
                image.pixel(glass_x, SIZE / 2),
            ))
        };
        let (Some((wall, hair, glass)), Some((dark_wall, dark_hair, dark_glass))) =
            (shoot(false), shoot(true))
        else {
            continue;
        };
        println!(
            "{backend:?}: under the sky wall {wall:?} hair {hair:?} glass {glass:?}; under a \
             black sky wall {dark_wall:?} hair {dark_hair:?} glass {dark_glass:?}"
        );
        for (name, lit, dark) in [
            ("wall", wall, dark_wall),
            ("hair", hair, dark_hair),
            ("glass", glass, dark_glass),
        ] {
            assert!(
                luminance(lit) > 30,
                "{backend:?}: the sky lights the {name}, {lit:?}"
            );
            assert!(
                luminance(dark) <= 3,
                "{backend:?}: a black sky leaves the {name} black, {dark:?}"
            );
        }
    }
}

#[test]
fn a_mirror_under_the_default_sky_shows_the_sky_as_drawn() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // A chrome wall seen head on reflects the view rays back at the sky behind the camera,
        // which is the same flat colour as the sky above the wall: the sky lights at the radiance
        // it is drawn with, so the two read the same.
        let chrome = Material {
            base_color: [1.0, 1.0, 1.0, 1.0],
            metallic: 1.0,
            roughness: 0.0,
            ..Material::default()
        };
        let Some((mirror, sky)) = sunlit_wall(backend, chrome, |_| {}) else {
            continue;
        };
        println!("{backend:?}: the mirror reads {mirror:?}, the sky {sky:?}");
        for c in 0..3 {
            assert!(
                mirror[c].abs_diff(sky[c]) <= 2,
                "{backend:?}: the mirror shows {mirror:?} where the sky is {sky:?}"
            );
        }
    }
}

/// A wall of `material` filling the lower half of the frame, facing the camera, lit at 45 degrees
/// from above by a sun of illuminance 3 under the scene's sky, everything else at its default: the
/// wall in the middle of the lower half, and the sky in the middle of the upper half.
fn sunlit_wall(
    backend: Backend,
    material: Material,
    f: impl FnOnce(&mut App),
) -> Option<([u8; 4], [u8; 4])> {
    let mut app = new_app(backend, SIZE)?;
    let material = app.registry.spawn((material,));
    let vertex = |x: f32, y: f32| DynamicVertex {
        position: [x, y, 0.0],
        normal: [0.0, 0.0, 1.0],
    };
    let vertices = [
        vertex(-8.0, -8.0),
        vertex(8.0, -8.0),
        vertex(-8.0, 0.0),
        vertex(8.0, 0.0),
    ];
    let wall = app.registry.spawn((DynamicMesh {
        material: Some(material),
    },));
    set_dynamic_mesh(&mut app.registry, wall, &vertices, &[0, 1, 2, 1, 3, 2]);
    app.registry.spawn((
        Transform::from_translation([0.0, 0.0, 3.0]),
        Camera {
            fov_y: FOV,
            near: NEAR,
            active: 1,
            target: None,
        },
    ));
    app.registry.spawn((
        Transform::looking_along([0.0, -1.0, -1.0]),
        DirectionalLight {
            color: [1.0; 3],
            illuminance: 3.0,
            ..DirectionalLight::default()
        },
    ));
    f(&mut app);
    app.update();
    app.update();
    let image = frame(&mut app);
    Some((
        image.pixel(SIZE / 2, SIZE * 3 / 4),
        image.pixel(SIZE / 2, SIZE / 4),
    ))
}

#[test]
fn the_default_exposure_keeps_a_sunlit_wall_under_the_default_sky_at_its_tuned_brightness() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        let grey = Material {
            base_color: [0.5, 0.5, 0.5, 1.0],
            roughness: 0.5,
            ..Material::default()
        };
        // The wall read [184, 184, 185] at exposure 0 while indirect light was 6% of the sky's
        // radiance. The sky's light is blue, so the wall is bluer now; its brightness, the three
        // channels' sum, is where it was.
        let Some((wall, sky)) = sunlit_wall(backend, grey, |_| {}) else {
            continue;
        };
        println!("{backend:?}: the wall reads {wall:?}, the sky above it {sky:?}");
        assert!(
            luminance(wall).abs_diff(184 + 184 + 185) <= 6,
            "{backend:?}: the wall reads {wall:?}"
        );
        assert!(
            wall[2] > wall[0],
            "{backend:?}: and takes the sky's blue, {wall:?}"
        );
    }
}

#[test]
fn ambient_occlusion_darkens_where_two_surfaces_meet_and_nowhere_else() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // A ball resting in a big shallow bowl: the crevice around its foot is occluded, its crown
        // is not.
        let build = |strength: f32| -> Option<App> {
            let app = new_app(backend, SIZE)?;
            let material = Material {
                base_color: [0.85, 0.85, 0.85, 1.0],
                roughness: 0.8,
                ..Material::default()
            };
            let mut app = scene_in(
                app,
                sphere_mesh(),
                material,
                Transform::IDENTITY,
                3.0,
                [0.0, 0.0, -1.0],
            );
            let ground = spawn_mesh(&mut app.registry, &sphere_mesh());
            let mut first = None;
            app.registry
                .query::<&MeshInstance>()
                .for_each(&mut app.registry, |m| first = Some(*m));
            let mut ground_instance = first.unwrap();
            ground_instance.mesh = Some(ground);
            app.registry.spawn((
                Transform {
                    translation: [0.0, -1.05, 0.0],
                    rotation: [0.0, 0.0, 0.0, 1.0],
                    scale: [4.0, 0.55, 4.0],
                },
                ground_instance,
            ));
            set_shadow_strength(&mut app, 0.0);
            set_fx(&mut app, |fx| {
                fx.ambient_occlusion.ambient_occlusion = strength;
                fx.ambient_occlusion.ao_radius = 1.2;
                fx.bloom.bloom_intensity = 0.0;
            });
            app.update();
            app.update();
            Some(app)
        };
        let Some(mut off) = build(0.0) else { continue };
        let Some(mut on) = build(1.0) else { continue };
        let (without, with) = (frame(&mut off), frame(&mut on));
        let mut darker = 0;
        let mut brighter = 0;
        for y in 0..SIZE {
            for x in 0..SIZE {
                let (a, b) = (luminance(without.pixel(x, y)), luminance(with.pixel(x, y)));
                if b + 4 < a {
                    darker += 1;
                }
                if b > a + 4 {
                    brighter += 1;
                }
            }
        }
        // The ball's own upper surface, far from anything else, keeps its light.
        let (cx, cy) = pixel_of(0.5, 0.62);
        let crown = (without.pixel(cx, cy), with.pixel(cx, cy));
        println!(
            "{backend:?}: {darker} pixels occluded, {brighter} brighter, crown {crown:?}, foot {:?}",
            (
                without.pixel(pixel_of(0.5, 0.4).0, pixel_of(0.5, 0.4).1),
                with.pixel(pixel_of(0.5, 0.4).0, pixel_of(0.5, 0.4).1)
            )
        );
        assert!(
            darker > 40,
            "{backend:?}: the crevice darkens, {darker} pixels"
        );
        assert_eq!(
            brighter, 0,
            "{backend:?}: occlusion only ever removes light, {brighter} brighter"
        );
        assert!(
            (luminance(crown.0) as i32 - luminance(crown.1) as i32).abs() < 12,
            "{backend:?}: the open crown keeps its light, {crown:?}"
        );
    }
}

/// The camera of `scene`.
fn camera_of(app: &mut App) -> luna_ecs::Entity {
    let mut cameras = vec![];
    app.registry
        .query::<(luna_ecs::Entity, &Camera)>()
        .for_each(&mut app.registry, |(e, _)| cameras.push(e));
    cameras[0]
}

/// A pale unit ball at the origin and a flat slab through `centre` facing along `normal` (an
/// axis, so the slab's normal is exactly that axis), lit mostly by the sky and seen in a `size`²
/// frame by a camera at `eye` turned by `turn`, with ambient occlusion of `strength` within
/// `radius`.
fn ball_and_slab(
    backend: Backend,
    size: u32,
    (centre, normal): (Vec3, Vec3),
    (eye, turn): (Vec3, glam::Quat),
    (strength, radius): (f32, f32),
) -> Option<App> {
    let app = new_app(backend, size)?;
    let material = Material {
        base_color: [0.85, 0.85, 0.85, 1.0],
        roughness: 0.8,
        ..Material::default()
    };
    let mut app = scene_in(
        app,
        sphere_mesh(),
        material,
        Transform::IDENTITY,
        3.0,
        [0.0, -0.5, -1.0],
    );
    let mut ball = None;
    app.registry
        .query::<&MeshInstance>()
        .for_each(&mut app.registry, |m| ball = Some(*m));
    // The two axes across the slab, turning the way its normal faces.
    let u = Vec3::new(normal.z, normal.x, normal.y);
    let v = normal.cross(u);
    let corner = |a: f32, b: f32| DynamicVertex {
        position: (centre + (u * a + v * b) * 8.0).to_array(),
        normal: normal.to_array(),
    };
    let corners = [
        corner(-1.0, -1.0),
        corner(1.0, -1.0),
        corner(-1.0, 1.0),
        corner(1.0, 1.0),
    ];
    let material = ball.unwrap().material;
    let slab = app.registry.spawn((DynamicMesh { material },));
    set_dynamic_mesh(&mut app.registry, slab, &corners, &[0, 1, 2, 1, 3, 2]);
    let camera = camera_of(&mut app);
    *app.registry.get_mut::<Transform>(camera).unwrap() = Transform {
        translation: eye.to_array(),
        rotation: turn.to_array(),
        ..Transform::IDENTITY
    };
    set_fx(&mut app, |fx| {
        fx.ambient_occlusion.ambient_occlusion = strength;
        fx.ambient_occlusion.ao_radius = radius;
    });
    app.update();
    app.update();
    Some(app)
}

/// Where the world point `p` shows for a camera at `eye` turned by `turn`.
fn pixel_from(eye: Vec3, turn: glam::Quat, p: Vec3) -> (u32, u32) {
    let v = turn.inverse() * (p - eye);
    let scale = 1.0 / (FOV / 2.0).tan();
    let ndc = (v.x / -v.z * scale, v.y / -v.z * scale);
    let x = (ndc.0 * 0.5 + 0.5) * SIZE as f32;
    let y = (0.5 - ndc.1 * 0.5) * SIZE as f32;
    (x as u32, y as u32)
}

#[test]
fn ambient_occlusion_darkens_a_floor_and_a_wall_where_a_ball_touches_them() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // A surface facing straight up and one facing straight along x: the two directions a
        // tangent frame built from a fixed axis can be parallel to. For each, the slab, the
        // camera, a point of the slab under the ball's overhang and one well clear of the ball.
        let down = glam::Quat::from_rotation_x(-(2.5f32 / 3.0).atan());
        let cases = [
            (
                "floor",
                (Vec3::new(0.0, -1.0, 0.0), Vec3::Y),
                (Vec3::new(0.0, 1.5, 3.0), down),
                Vec3::new(0.0, -1.0, 0.6),
                Vec3::new(2.4, -1.0, 0.5),
            ),
            (
                "wall",
                (Vec3::new(-1.0, 0.0, 0.0), Vec3::X),
                (Vec3::new(0.0, 0.0, 3.0), glam::Quat::IDENTITY),
                Vec3::new(-1.0, 0.0, 0.6),
                Vec3::new(-1.0, 1.2, 0.5),
            ),
        ];
        for (name, slab, camera, under, clear) in cases {
            let (Some(mut off), Some(mut on)) = (
                ball_and_slab(backend, SIZE, slab, camera, (0.0, 0.6)),
                ball_and_slab(backend, SIZE, slab, camera, (1.0, 0.6)),
            ) else {
                continue;
            };
            let (without, with) = (frame(&mut off), frame(&mut on));
            let lost = |p: Vec3| {
                let (x, y) = pixel_from(camera.0, camera.1, p);
                luminance(without.pixel(x, y)) as i32 - luminance(with.pixel(x, y)) as i32
            };
            let (near, far) = (lost(under), lost(clear));
            println!("{backend:?} {name}: lost {near} under the ball, {far} clear of it");
            assert!(
                near > 12,
                "{backend:?}: the {name} darkens under the ball, {near}"
            );
            assert!(
                far.abs() < 6,
                "{backend:?}: the open {name} keeps its light, {far}"
            );
        }
    }
}

#[test]
fn ambient_occlusion_ignores_a_ball_far_in_front_of_the_wall_behind_it() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // The ball hangs four meters in front of a wall, far outside the radius: on screen the
        // two are neighbours, in the world nothing is near anything.
        let wall = (Vec3::new(0.0, 0.0, -4.0), Vec3::Z);
        let camera = (Vec3::new(0.0, 0.0, 3.0), glam::Quat::IDENTITY);
        let (Some(mut off), Some(mut on)) = (
            ball_and_slab(backend, SIZE, wall, camera, (0.0, 1.0)),
            ball_and_slab(backend, SIZE, wall, camera, (1.0, 1.0)),
        ) else {
            continue;
        };
        let (without, with) = (frame(&mut off), frame(&mut on));
        let darker = (0..SIZE)
            .flat_map(|y| (0..SIZE).map(move |x| (x, y)))
            .filter(|&(x, y)| luminance(with.pixel(x, y)) + 4 < luminance(without.pixel(x, y)))
            .count();
        println!("{backend:?}: {darker} pixels darkened");
        // The ball's own outline may graze itself in a pixel or two; the wall must not darken.
        assert!(
            darker <= 3,
            "{backend:?}: nothing is occluded, {darker} pixels darkened"
        );
    }
}

#[test]
fn ambient_occlusion_on_a_flat_wall_changes_smoothly_from_pixel_to_pixel() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // The wall the ball touches, which takes no sun: all it loses to the occlusion is the sky's
        // light, and on a flat wall that loss changes only as the distance to the ball does.
        let wall = (Vec3::new(-1.0, 0.0, 0.0), Vec3::X);
        let camera = (Vec3::new(0.0, 0.0, 3.0), glam::Quat::IDENTITY);
        let (Some(mut off), Some(mut on)) = (
            ball_and_slab(backend, SIZE, wall, camera, (0.0, 0.6)),
            ball_and_slab(backend, SIZE, wall, camera, (1.0, 0.6)),
        ) else {
            continue;
        };
        let (without, with) = (frame(&mut off), frame(&mut on));
        let lost = |x: u32, y: u32| {
            luminance(without.pixel(x, y)) as f32 - luminance(with.pixel(x, y)) as f32
        };
        // A pixel shows the wall when its ray meets the plane x = -1 inside the slab and passes
        // the ball, which is given a margin so no pixel of its outline counts.
        let on_wall = |x: u32, y: u32| {
            let scale = 1.0 / (FOV / 2.0).tan();
            let ndc = (
                (x as f32 + 0.5) / SIZE as f32 * 2.0 - 1.0,
                1.0 - (y as f32 + 0.5) / SIZE as f32 * 2.0,
            );
            let dir = Vec3::new(ndc.0 / scale, ndc.1 / scale, -1.0);
            if dir.x >= 0.0 {
                return false;
            }
            let t = (-1.0 - camera.0.x) / dir.x;
            let p = camera.0 + dir * t;
            let (a, b) = (dir.dot(dir), camera.0.dot(dir));
            let c = camera.0.dot(camera.0) - 1.15 * 1.15;
            let ball_first = b * b - a * c > 0.0 && (-b - (b * b - a * c).sqrt()) / a < t;
            p.y.abs() < 7.0 && p.z.abs() < 7.0 && !ball_first
        };
        // What is left of each pixel's loss once the mean of the 3 x 3 pixels around it is taken
        // out: the grain, where the wall is partly occluded.
        let mut grain = vec![];
        for y in 1..SIZE - 1 {
            for x in 1..SIZE - 1 {
                let around: Vec<(u32, u32)> =
                    (0..9).map(|i| (x + i % 3 - 1, y + i / 3 - 1)).collect();
                if !around.iter().all(|&(x, y)| on_wall(x, y)) {
                    continue;
                }
                let mean = around.iter().map(|&(x, y)| lost(x, y)).sum::<f32>() / 9.0;
                if mean >= 4.0 {
                    grain.push(lost(x, y) - mean);
                }
            }
        }
        let variance = grain.iter().map(|g| g * g).sum::<f32>() / grain.len().max(1) as f32;
        println!(
            "{backend:?}: {} partly occluded wall pixels, grain variance {variance:.1}",
            grain.len()
        );
        assert!(
            grain.len() > 40,
            "{backend:?}: the wall is occluded around the ball, {} pixels",
            grain.len()
        );
        // In the luminance's units, the sum of three channels of 255: a spread of 3 a pixel.
        assert!(
            variance < 9.0,
            "{backend:?}: the occlusion is smooth across the wall, variance {variance:.1}"
        );
    }
}

#[test]
fn ambient_occlusion_reaches_no_further_across_the_frame_than_a_tenth_of_its_height() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // Four meters at three from the eye would span most of the frame; held to a tenth of the
        // frame's height it reaches about 0.65 m around the wall at the point below, which is
        // 1.1 m from the ball and keeps its light, while the wall under the ball still darkens.
        let wall = (Vec3::new(-1.0, 0.0, 0.0), Vec3::X);
        let camera = (Vec3::new(0.0, 0.0, 3.0), glam::Quat::IDENTITY);
        let (Some(mut off), Some(mut on)) = (
            ball_and_slab(backend, SIZE, wall, camera, (0.0, 4.0)),
            ball_and_slab(backend, SIZE, wall, camera, (1.0, 4.0)),
        ) else {
            continue;
        };
        let (without, with) = (frame(&mut off), frame(&mut on));
        let lost = |p: Vec3| {
            let (x, y) = pixel_from(camera.0, camera.1, p);
            luminance(without.pixel(x, y)) as i32 - luminance(with.pixel(x, y)) as i32
        };
        let (near, far) = (
            lost(Vec3::new(-1.0, 0.0, 0.6)),
            lost(Vec3::new(-1.0, 1.8, 0.5)),
        );
        println!("{backend:?}: lost {near} under the ball, {far} 1.1 m from it");
        assert!(
            near > 12,
            "{backend:?}: the wall darkens under the ball, {near}"
        );
        assert!(
            far.abs() < 6,
            "{backend:?}: the wall past a tenth of the frame keeps its light, {far}"
        );
    }
}

#[test]
fn ambient_occlusion_fades_out_where_its_radius_spans_under_a_hundredth_of_the_frame() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // A ball on a floor, seen from above and in front, looking at the point where the two
        // touch. Ten meters away the radius spans 2.9% of the frame's height and the crevice
        // around the ball's foot darkens; forty meters away it spans 0.7%, under the hundredth
        // where the occlusion is gone.
        const WIDE: u32 = 512;
        let floor = (Vec3::new(0.0, -1.0, 0.0), Vec3::Y);
        let down = glam::Quat::from_rotation_x(-(2.5f32 / 3.0).atan());
        let towards_eye = Vec3::new(0.0, 2.5, 3.0).normalize();
        for (distance, occluded) in [(10.0, true), (40.0, false)] {
            let camera = (Vec3::new(0.0, -1.0, 0.0) + towards_eye * distance, down);
            let (Some(mut off), Some(mut on)) = (
                ball_and_slab(backend, WIDE, floor, camera, (0.0, 0.6)),
                ball_and_slab(backend, WIDE, floor, camera, (1.0, 0.6)),
            ) else {
                continue;
            };
            let (without, with) = (frame(&mut off), frame(&mut on));
            let darker = (0..WIDE)
                .flat_map(|y| (0..WIDE).map(move |x| (x, y)))
                .filter(|&(x, y)| luminance(with.pixel(x, y)) + 4 < luminance(without.pixel(x, y)))
                .count();
            println!("{backend:?} at {distance} m: {darker} pixels darkened");
            if occluded {
                assert!(
                    darker > 40,
                    "{backend:?}: the crevice darkens at {distance} m, {darker}"
                );
            } else {
                assert!(
                    darker <= 3,
                    "{backend:?}: nothing darkens at {distance} m, {darker}"
                );
            }
        }
    }
}

#[test]
fn motion_vectors_are_zero_when_nothing_moves_and_point_backwards_when_the_camera_does() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // A still ball under a still camera: no surface went anywhere.
        let Some(mut still) = scene(backend, 3.0, [0.0, 0.0, -1.0]) else {
            continue;
        };
        set(&mut still, |s| s.debug_view = DebugView::Velocity as u32);
        still.update();
        still.update();
        let image = frame(&mut still);
        let (cx, cy) = (SIZE / 2, SIZE / 2);
        let centre = image.pixel(cx, cy);
        println!(
            "{backend:?}: still centre {centre:?}, sky {:?}",
            image.pixel(2, 2)
        );
        // Mid-grey through the tonemap: nothing moved.
        assert!(
            centre[0].abs_diff(188) < 6 && centre[1].abs_diff(188) < 6,
            "{backend:?}: a still scene reprojects onto itself, {centre:?}"
        );
        assert!(
            image.pixel(2, 2)[0].abs_diff(188) < 6,
            "{backend:?}: the sky did not move either, {:?}",
            image.pixel(2, 2)
        );

        // The same frame with the camera slid to the right: every surface moved left on screen.
        let Some(mut moved) = scene(backend, 3.0, [0.0, 0.0, -1.0]) else {
            continue;
        };
        set(&mut moved, |s| s.debug_view = DebugView::Velocity as u32);
        let mut cameras = vec![];
        moved
            .registry
            .query::<(luna_ecs::Entity, &Camera)>()
            .for_each(&mut moved.registry, |(e, _)| cameras.push(e));
        let camera = cameras.first().copied();
        let Some(camera) = camera else { continue };
        moved.update();
        moved
            .registry
            .get_mut::<Transform>(camera)
            .unwrap()
            .translation = [0.4, 0.0, 3.0];
        moved.update();
        let image = frame(&mut moved);
        let centre = image.pixel(cx, cy);
        println!("{backend:?}: moved centre {centre:?}");
        // The velocity is the current NDC minus the previous one, so a surface that went left on
        // screen has a negative x, and nothing moved vertically.
        assert!(
            centre[0] < 176 && centre[1].abs_diff(188) < 12,
            "{backend:?}: the surface moved left, {centre:?}"
        );
    }
}

#[test]
fn the_sky_moves_with_a_camera_that_turns_and_stays_where_it_is_under_one_that_slides() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // The sky is infinitely far away: turning the camera sweeps it across the frame like
        // anything else, and sliding the camera does not move it at all. Read at the left end of
        // the middle row, which a turn about the vertical moves sideways only.
        let sky_after = |pose: Transform| -> Option<[u8; 4]> {
            let mut app = scene(backend, 3.0, [0.0, 0.0, -1.0])?;
            set(&mut app, |s| s.debug_view = DebugView::Velocity as u32);
            let camera = camera_of(&mut app);
            app.update();
            *app.registry.get_mut::<Transform>(camera).unwrap() = pose;
            app.update();
            Some(frame(&mut app).pixel(2, SIZE / 2))
        };
        // Turned to the left, so everything in the frame went right.
        let turned = Transform {
            translation: [0.0, 0.0, 3.0],
            rotation: glam::Quat::from_rotation_y(0.1).to_array(),
            ..Transform::IDENTITY
        };
        let (Some(turned), Some(slid)) = (
            sky_after(turned),
            sky_after(Transform::from_translation([0.4, 0.0, 3.0])),
        ) else {
            continue;
        };
        println!("{backend:?}: the sky under a turn {turned:?}, under a slide {slid:?}");
        assert!(
            turned[0] > 200 && turned[1].abs_diff(188) < 12,
            "{backend:?}: the sky went right with everything else, {turned:?}"
        );
        assert!(
            slid[0].abs_diff(188) < 6 && slid[1].abs_diff(188) < 6,
            "{backend:?}: a slide moves nothing that is infinitely far, {slid:?}"
        );
    }
}

#[test]
fn the_motion_view_shows_a_surface_that_went_down_darker_in_green() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        let Some(mut app) = scene(backend, 3.0, [0.0, 0.0, -1.0]) else {
            continue;
        };
        set(&mut app, |s| s.debug_view = DebugView::Velocity as u32);
        let camera = camera_of(&mut app);
        app.update();
        // The camera rises, so every surface moved down on screen.
        app.registry
            .get_mut::<Transform>(camera)
            .unwrap()
            .translation = [0.0, 0.4, 3.0];
        app.update();
        let centre = frame(&mut app).pixel(SIZE / 2, SIZE / 2);
        println!("{backend:?}: centre {centre:?}");
        assert!(
            centre[1] < 176 && centre[0].abs_diff(188) < 12,
            "{backend:?}: green is upward motion, and the surface went down, {centre:?}"
        );
    }
}

#[test]
fn motion_vectors_follow_the_camera_with_occlusion_culling_off() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        let Some(mut app) = scene(backend, 3.0, [0.0, 0.0, -1.0]) else {
            continue;
        };
        set(&mut app, |s| {
            s.debug_view = DebugView::Velocity as u32;
            s.occlusion = false;
        });
        let camera = camera_of(&mut app);
        app.update();
        app.update();
        // The camera slides right, so every surface moved left on screen.
        app.registry
            .get_mut::<Transform>(camera)
            .unwrap()
            .translation = [0.4, 0.0, 3.0];
        app.update();
        let centre = frame(&mut app).pixel(SIZE / 2, SIZE / 2);
        println!("{backend:?}: centre {centre:?}");
        assert!(
            centre[0] < 176 && centre[1].abs_diff(188) < 12,
            "{backend:?}: the surface moved left, {centre:?}"
        );
    }
}

#[test]
fn a_still_dynamic_mesh_has_no_velocity_while_an_instance_beside_it_moves() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        let Some(mut app) = new_app(backend, SIZE) else {
            continue;
        };
        // A dynamic ball in the middle and a small instanced one up in a corner.
        let ((vertices, indices), material) = dynamic_sphere();
        let material = Some(app.registry.spawn((material,)));
        let dynamic = app.registry.spawn((DynamicMesh { material },));
        set_dynamic_mesh(&mut app.registry, dynamic, &vertices, &indices);
        let mesh = Some(spawn_mesh(&mut app.registry, &sphere_mesh()));
        let corner = Transform {
            translation: [-1.6, 1.4, 0.0],
            scale: [0.3; 3],
            ..Transform::IDENTITY
        };
        let small = app
            .registry
            .spawn((corner, MeshInstance { mesh, material }));
        app.registry.spawn((
            Transform::from_translation([0.0, 0.0, 3.0]),
            Camera {
                fov_y: FOV,
                near: NEAR,
                active: 1,
                target: None,
            },
        ));
        set(&mut app, |s| s.debug_view = DebugView::Velocity as u32);
        app.update();
        app.update();
        app.registry
            .get_mut::<Transform>(small)
            .unwrap()
            .translation = [-1.2, 1.4, 0.0];
        app.update();
        let image = frame(&mut app);
        let centre = image.pixel(SIZE / 2, SIZE / 2);
        let (sx, sy) = pixel_from(
            Vec3::new(0.0, 0.0, 3.0),
            glam::Quat::IDENTITY,
            Vec3::new(-1.2, 1.4, 0.0),
        );
        let moved = image.pixel(sx, sy);
        println!("{backend:?}: dynamic ball {centre:?}, moved instance {moved:?}");
        assert!(
            moved[0] > 200,
            "{backend:?}: the instance went right, {moved:?}"
        );
        assert!(
            centre[0].abs_diff(188) < 6 && centre[1].abs_diff(188) < 6,
            "{backend:?}: the dynamic ball did not move, {centre:?}"
        );
    }
}

/// `dynamic_sphere`'s vertices moved by `offset`.
fn dynamic_sphere_at(offset: Vec3) -> Dynamic {
    let ((mut vertices, indices), _) = dynamic_sphere();
    for v in &mut vertices {
        v.position = (Vec3::from(v.position) + offset).to_array();
    }
    (vertices, indices)
}

#[test]
fn a_dynamic_mesh_that_moves_writes_its_own_motion_and_one_that_stops_writes_none() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        let Some(mut app) = new_app(backend, SIZE) else {
            continue;
        };
        let (_, material) = dynamic_sphere();
        let material = Some(app.registry.spawn((material,)));
        let ball = app.registry.spawn((DynamicMesh { material },));
        let (vertices, indices) = dynamic_sphere_at(Vec3::ZERO);
        set_dynamic_mesh(&mut app.registry, ball, &vertices, &indices);
        app.registry.spawn((
            Transform::from_translation([0.0, 0.0, 3.0]),
            Camera {
                fov_y: FOV,
                near: NEAR,
                active: 1,
                target: None,
            },
        ));
        set(&mut app, |s| s.debug_view = DebugView::Velocity as u32);
        let (cx, cy) = (SIZE / 2, SIZE / 2);
        app.update();
        app.update();
        let still = frame(&mut app).pixel(cx, cy);
        // The owner writes the ball half a metre to the left: it went left on screen.
        let (vertices, indices) = dynamic_sphere_at(Vec3::new(-0.5, 0.0, 0.0));
        set_dynamic_mesh(&mut app.registry, ball, &vertices, &indices);
        app.update();
        let moving = frame(&mut app).pixel(cx, cy);
        // Then writes it where it is again: it stopped.
        set_dynamic_mesh(&mut app.registry, ball, &vertices, &indices);
        app.update();
        let stopped = frame(&mut app).pixel(cx, cy);
        println!("{backend:?}: still {still:?}, moving {moving:?}, stopped {stopped:?}");
        assert!(
            still[0].abs_diff(188) < 6,
            "{backend:?}: a still dynamic ball reprojects onto itself, {still:?}"
        );
        assert!(
            moving[0] < 176 && moving[1].abs_diff(188) < 12,
            "{backend:?}: the dynamic ball went left, so its x velocity is negative, {moving:?}"
        );
        assert!(
            stopped[0].abs_diff(188) < 6,
            "{backend:?}: a dynamic ball that stopped has no velocity, {stopped:?}"
        );
    }
}

/// A camera three meters in front of the origin showing the motion view, and the strand of
/// `spawn_strand` a metre wide.
fn strand_motion_scene(backend: Backend) -> Option<(App, luna_ecs::Entity)> {
    let mut app = new_app(backend, SIZE)?;
    let camera = app.registry.spawn((
        Transform::from_translation([0.0, 0.0, 3.0]),
        Camera {
            fov_y: FOV,
            near: NEAR,
            active: 1,
            target: None,
        },
    ));
    set(&mut app, |s| s.debug_view = DebugView::Velocity as u32);
    Some((app, camera))
}

#[test]
fn a_new_strand_writes_the_camera_s_motion_and_one_its_transform_moves_its_own() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        let Some((mut app, camera)) = strand_motion_scene(backend) else {
            continue;
        };
        app.update();
        // The strand comes as the camera slides right: at its depth that moves it left on
        // screen, where the sky behind it stays.
        spawn_strand(&mut app, Vec3::ZERO);
        each::<StrandSet>(&mut app, |s| s.width = 1.0);
        app.registry
            .get_mut::<Transform>(camera)
            .unwrap()
            .translation = [0.4, 0.0, 3.0];
        app.update();
        let first = center(&frame(&mut app));
        app.update();
        let still = center(&frame(&mut app));
        // Its transform takes it right.
        let at = glam::Mat4::from_translation(Vec3::new(0.3, 0.0, 0.0)).to_cols_array();
        each::<StrandSet>(&mut app, |s| s.world_from_local = at);
        app.update();
        let moving = center(&frame(&mut app));
        app.update();
        let stopped = center(&frame(&mut app));
        println!(
            "{backend:?}: first {first:?}, still {still:?}, moving {moving:?}, stopped {stopped:?}"
        );
        assert!(
            first[0] < 176 && first[1].abs_diff(188) < 12,
            "{backend:?}: the camera's slide moved the new strand left, {first:?}"
        );
        assert!(
            still[0].abs_diff(188) < 6,
            "{backend:?}: a still strand reprojects onto itself, {still:?}"
        );
        assert!(
            moving[0] > 200 && moving[1].abs_diff(188) < 12,
            "{backend:?}: the strand went right, {moving:?}"
        );
        assert!(
            stopped[0].abs_diff(188) < 6,
            "{backend:?}: a strand that stopped has no velocity, {stopped:?}"
        );
    }
}

/// A pass shader that writes the strand of `spawn_strand` moved `sway[0]` along x.
const SWAY: &str = "
@group(0) @binding(0) var<storage, read_write> positions: array<f32>;
@group(0) @binding(1) var<storage, read> sway: array<f32>;
@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id: vec3u) {
    let i = id.x;
    if 3u * i + 2u < arrayLength(&positions) {
        positions[3u * i] = sway[0];
        positions[3u * i + 1u] = -2.0 + 0.5 * f32(i);
        positions[3u * i + 2u] = 0.0;
    }
}";

/// Adds a `simulate` pass of `SWAY` writing the positions of `app`'s one strand set; returns the
/// buffer whose first word is how far it sways, which starts at 0.
fn sway_strand(app: &mut App) -> luna_ecs::Entity {
    let mut positions = None;
    app.registry
        .query::<(luna_ecs::Entity, &StrandSet)>()
        .for_each(&mut app.registry, |(_, s)| positions = s.positions);
    let sway = app.registry.spawn((GpuBuffer {
        size: 4,
        usage: GpuBuffer::STORAGE,
    },));
    set_sway(app, sway, 0.0);
    let bindings = [
        Binding::Resource(positions.unwrap()),
        Binding::Resource(sway),
    ];
    slot_pass(app, Slot::Simulate, RenderPass::COMPUTE, SWAY, &bindings);
    sway
}

fn set_sway(app: &mut App, sway: luna_ecs::Entity, x: f32) {
    let data = app.registry.register_blob(DATA_BLOB);
    app.registry.set_blob(sway, data, x.to_le_bytes());
}

#[test]
fn a_strand_its_pass_sways_writes_its_own_motion_and_none_while_the_pass_rests() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        let Some((mut app, _)) = strand_motion_scene(backend) else {
            continue;
        };
        spawn_strand(&mut app, Vec3::ZERO);
        each::<StrandSet>(&mut app, |s| s.width = 1.0);
        let sway = sway_strand(&mut app);
        app.update();
        app.update();
        let still = center(&frame(&mut app));
        // The pass sways the strand left.
        set_sway(&mut app, sway, -0.3);
        app.update();
        let moving = center(&frame(&mut app));
        // The pass dispatches nothing: the strand stays where it was last written.
        each::<RenderPass>(&mut app, |p| p.groups = [0; 3]);
        app.update();
        let resting = center(&frame(&mut app));
        // The pass writes it where it is again.
        each::<RenderPass>(&mut app, |p| p.groups = [1, 1, 1]);
        app.update();
        let rewritten = center(&frame(&mut app));
        println!(
            "{backend:?}: still {still:?}, moving {moving:?}, resting {resting:?}, rewritten \
             {rewritten:?}"
        );
        assert!(
            still[0].abs_diff(188) < 6,
            "{backend:?}: a strand written in place reprojects onto itself, {still:?}"
        );
        assert!(
            moving[0] < 176 && moving[1].abs_diff(188) < 12,
            "{backend:?}: the strand swayed left, {moving:?}"
        );
        assert!(
            resting[0].abs_diff(188) < 6,
            "{backend:?}: a strand no pass wrote has no velocity, {resting:?}"
        );
        assert!(
            rewritten[0].abs_diff(188) < 6,
            "{backend:?}: a strand written where it was has no velocity, {rewritten:?}"
        );
    }
}

#[test]
fn a_ball_that_moves_has_velocity_and_one_that_stops_does_not() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        let Some(mut app) = scene(backend, 3.0, [0.0, 0.0, -1.0]) else {
            continue;
        };
        set(&mut app, |s| s.debug_view = DebugView::Velocity as u32);
        let mut instances = vec![];
        app.registry
            .query::<(luna_ecs::Entity, &MeshInstance)>()
            .for_each(&mut app.registry, |(e, _)| instances.push(e));
        let ball = instances[0];
        let (cx, cy) = (SIZE / 2, SIZE / 2);

        // Still: nothing moved.
        app.update();
        app.update();
        let still = frame(&mut app).pixel(cx, cy);

        // The ball slides left, so it moved left on screen: the velocity is negative in x.
        app.registry.get_mut::<Transform>(ball).unwrap().translation = [-0.5, 0.0, 0.0];
        app.update();
        let moving = frame(&mut app).pixel(cx, cy);

        // Then it stops: the previous transform catches up and the velocity is zero again.
        app.update();
        app.update();
        let stopped = frame(&mut app).pixel(cx, cy);
        println!("{backend:?}: still {still:?}, moving {moving:?}, stopped {stopped:?}");
        assert!(
            still[0].abs_diff(188) < 6,
            "{backend:?}: a still ball reprojects onto itself, {still:?}"
        );
        assert!(
            moving[0] < 176,
            "{backend:?}: the ball went left, so its x velocity is negative, {moving:?}"
        );
        assert!(
            stopped[0].abs_diff(188) < 6,
            "{backend:?}: a ball that stopped has no velocity, {stopped:?}"
        );
    }
}

#[test]
fn motion_blur_smears_a_moving_ball_along_its_travel_and_leaves_a_still_frame_alone() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        let build = |blur: f32| -> Option<App> {
            let mut app = scene(backend, 3.0, [0.0, 0.0, -1.0])?;
            set_fx(&mut app, |fx| {
                fx.motion_blur.motion_blur = blur;
                fx.motion_blur.motion_blur_max = 40.0 / SIZE as f32;
                fx.bloom.bloom_intensity = 0.0;
            });
            // Under a black sky, so the ball's silhouette is a hard edge.
            black_sky(&mut app);
            app.update();
            Some(app)
        };
        // A still frame is the frame it was: no velocity, no smear.
        let (Some(mut off), Some(mut on)) = (build(0.0), build(1.0 / 60.0)) else {
            continue;
        };
        off.update();
        on.update();
        let (plain, blurred) = (frame(&mut off), frame(&mut on));
        let changed = (0..SIZE)
            .flat_map(|y| (0..SIZE).map(move |x| (x, y)))
            .filter(|&(x, y)| plain.pixel(x, y) != blurred.pixel(x, y))
            .count();
        assert_eq!(changed, 0, "{backend:?}: a still frame is untouched");

        // Now both balls slide left for one frame.
        let (mut sharp, mut smear) = (build(0.0).unwrap(), build(1.0 / 60.0).unwrap());
        for app in [&mut sharp, &mut smear] {
            let mut instances = vec![];
            app.registry
                .query::<(luna_ecs::Entity, &MeshInstance)>()
                .for_each(&mut app.registry, |(e, _)| instances.push(e));
            app.registry
                .get_mut::<Transform>(instances[0])
                .unwrap()
                .translation = [-0.45, 0.0, 0.0];
            app.update();
        }
        let (sharp, smear) = (frame(&mut sharp), frame(&mut smear));
        // The smear works along the direction of travel, so the horizontal edges of the ball get
        // softer while the vertical ones stay: count steps across the ball's row and its column.
        let row = SIZE / 2;
        let steps = |image: &Image, along_x: bool| {
            (1..SIZE as i32)
                .filter(|&i| {
                    let (a, b) = if along_x {
                        (image.pixel(i as u32 - 1, row), image.pixel(i as u32, row))
                    } else {
                        (image.pixel(row, i as u32 - 1), image.pixel(row, i as u32))
                    };
                    luminance(a).abs_diff(luminance(b)) > 60
                })
                .count()
        };
        let (sharp_x, smear_x) = (steps(&sharp, true), steps(&smear, true));
        let (sharp_y, smear_y) = (steps(&sharp, false), steps(&smear, false));
        let changed = (0..SIZE)
            .flat_map(|y| (0..SIZE).map(move |x| (x, y)))
            .filter(|&(x, y)| sharp.pixel(x, y) != smear.pixel(x, y))
            .count();
        println!(
            "{backend:?}: hard steps across {sharp_x} -> {smear_x}, down {sharp_y} -> {smear_y}, \
             {changed} pixels changed"
        );
        assert!(
            changed > 100,
            "{backend:?}: something moved, so something smeared, {changed} pixels"
        );
        // The silhouette's left edge is the one the smear blurs: the sharp ball keeps a hard jump
        // there that the smeared one turns into a ramp.
        assert!(
            smear_x < sharp_x,
            "{backend:?}: the smear softens the edges along its travel, {sharp_x} against {smear_x}"
        );
        assert_eq!(
            smear_y, sharp_y,
            "{backend:?}: the edges across its travel stay as hard, {sharp_y} against {smear_y}"
        );
        assert_eq!(
            sharp.pixel(2, 2),
            smear.pixel(2, 2),
            "{backend:?}: the sky did not move"
        );
    }
}

#[test]
fn the_longest_smear_is_a_share_of_the_frames_height_whatever_its_size() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // A ball that jumps a third of the frame, far more than the smear may reach, drawn into
        // a frame `size` square: how many pixels of the row through its middle the smear changes.
        let smeared = |size: u32| -> Option<u32> {
            let mut frames = vec![];
            for blur in [0.0, 1.0 / 60.0] {
                let mut app = scene_with(
                    backend,
                    size,
                    sphere_mesh(),
                    Transform::IDENTITY,
                    3.0,
                    [0.0, 0.0, -1.0],
                )?;
                set_fx(&mut app, |fx| {
                    fx.motion_blur.motion_blur = blur;
                    fx.motion_blur.motion_blur_max = 0.125;
                    fx.bloom.bloom_intensity = 0.0;
                });
                app.update();
                let mut instances = vec![];
                app.registry
                    .query::<(luna_ecs::Entity, &MeshInstance)>()
                    .for_each(&mut app.registry, |(e, _)| instances.push(e));
                app.registry
                    .get_mut::<Transform>(instances[0])
                    .unwrap()
                    .translation = [-1.0, 0.0, 0.0];
                app.update();
                frames.push(frame(&mut app));
            }
            let row = size / 2;
            let changed = (0..size).filter(|&x| frames[0].pixel(x, row) != frames[1].pixel(x, row));
            Some(changed.count() as u32)
        };
        let (Some(small), Some(large)) = (smeared(SIZE), smeared(2 * SIZE)) else {
            continue;
        };
        println!(
            "{backend:?}: the smear changes {small} pixels of a row at {SIZE}, {large} at twice that"
        );
        assert!(
            small >= 8,
            "{backend:?}: an eighth of {SIZE} rows is a smear of twelve pixels, {small} changed"
        );
        assert!(
            large * 10 >= small * 17 && large * 10 <= small * 23,
            "{backend:?}: twice the frame is twice the smear, {small} against {large}"
        );
    }
}

#[test]
fn motion_blur_is_as_long_at_thirty_frames_a_second_as_at_a_hundred_and_twenty() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // The ball crosses to the middle at thirty meters a second, its last frame `1 / fps`
        // seconds before this one, under a shutter open for `shutter` seconds.
        let shot = |fps: f64, shutter: f32| -> Option<Image> {
            let mut app = checker_ball(backend)?;
            set_fx(&mut app, |fx| {
                fx.motion_blur.motion_blur = shutter;
                fx.motion_blur.motion_blur_max = 0.5;
                fx.bloom.bloom_intensity = 0.0;
            });
            let core = app.registry.singleton(luna_ecs::CORE);
            let mut instances = vec![];
            app.registry
                .query::<(luna_ecs::Entity, &MeshInstance)>()
                .for_each(&mut app.registry, |(e, _)| instances.push(e));
            // The scene's clock stands still apart from its step, so nothing else moves with it.
            for (n, x) in [(1, -30.0 / fps as f32), (2, 0.0)] {
                let time = luna_ecs::Time {
                    delta: 1.0 / fps,
                    elapsed: 0.0,
                    frame: n,
                };
                app.registry.insert(core, (time,));
                app.registry
                    .get_mut::<Transform>(instances[0])
                    .unwrap()
                    .translation = [x, 0.0, 0.0];
                app.update();
            }
            Some(frame(&mut app))
        };
        let (Some(sharp), Some(slow), Some(fast)) = (
            shot(30.0, 0.0),
            shot(30.0, 1.0 / 60.0),
            shot(120.0, 1.0 / 60.0),
        ) else {
            continue;
        };
        // Half a meter of travel, some eight pixels: the smear is what it changes, and the two
        // frame rates must change the same.
        let (smear, apart) = (
            mean_difference(&sharp, &slow),
            mean_difference(&slow, &fast),
        );
        println!(
            "{backend:?}: the smear changes the frame by {smear:.2}, the two frame rates differ \
             by {apart:.2}, {:.2} at 120 frames a second",
            mean_difference(&sharp, &fast)
        );
        assert!(smear > 2.0, "{backend:?}: the ball smears, {smear:.2}");
        assert!(
            apart * 10.0 < smear,
            "{backend:?}: the smear depends on the frame rate, {apart:.2} against {smear:.2}"
        );
    }
}

#[test]
fn temporal_anti_aliasing_leaves_no_trail_behind_a_moving_ball_and_keeps_a_still_frame() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // A few frames, so the jitter sequence has covered the pixel.
        let settle = |app: &mut App| {
            for _ in 0..8 {
                app.update();
            }
        };
        let build = |mode: u32| -> Option<App> {
            let mut app = scene(backend, 3.0, [0.0, 0.0, -1.0])?;
            set_fx(&mut app, |fx| {
                fx.antialiasing.antialiasing = mode;
                fx.bloom.bloom_intensity = 0.0;
            });
            settle(&mut app);
            Some(app)
        };
        let (Some(mut off), Some(mut on)) = (build(0), build(2)) else {
            continue;
        };
        let (plain, smoothed) = (frame(&mut off), frame(&mut on));
        // The flat parts of the frame come through the resolve as they went in. That says nothing
        // of whether it antialiases, which the tests on a still and on a moving edge measure.
        let (ix, iy) = (SIZE / 2, SIZE / 2);
        let sky = (2, 2);
        let close = |a: [u8; 4], b: [u8; 4]| luminance(a).abs_diff(luminance(b)) < 20;
        assert!(
            close(plain.pixel(ix, iy), smoothed.pixel(ix, iy)),
            "{backend:?}: the middle of the ball is unchanged, {:?} against {:?}",
            plain.pixel(ix, iy),
            smoothed.pixel(ix, iy)
        );
        assert!(
            close(plain.pixel(sky.0, sky.1), smoothed.pixel(sky.0, sky.1)),
            "{backend:?}: the sky is unchanged, {:?} against {:?}",
            plain.pixel(sky.0, sky.1),
            smoothed.pixel(sky.0, sky.1)
        );

        // A ball that jumps left must not drag its old outline along. The same jump without
        // anti-aliasing is the reference for what "the old place" looks like once it has moved.
        let moved = |mode: u32| {
            let mut app = build(mode).unwrap();
            let mut instances = vec![];
            app.registry
                .query::<(luna_ecs::Entity, &MeshInstance)>()
                .for_each(&mut app.registry, |(e, _)| instances.push(e));
            app.registry
                .get_mut::<Transform>(instances[0])
                .unwrap()
                .translation = [-0.6, 0.0, 0.0];
            // The very next frame: the history still holds the ball where it was, and only the
            // clamp to this frame's neighbourhood keeps it out. Frames later it would have
            // faded whatever the resolve did.
            app.update();
            frame(&mut app)
        };
        let (moved_plain, moved_aa) = (moved(0), moved(2));
        let (ox, oy) = pixel_of(0.72, 0.5);
        let (reference, leftover) = (moved_plain.pixel(ox, oy), moved_aa.pixel(ox, oy));
        println!("{backend:?}: where it used to be {reference:?} without, {leftover:?} with");
        let drift = luminance(reference).abs_diff(luminance(leftover));
        assert!(
            drift < 40,
            "{backend:?}: no ghost is left behind, {reference:?} against {leftover:?}"
        );
    }
}

/// How wide the frames are that judge an antialiaser on a moving edge.
const EDGE_SIZE: u32 = 480;

/// A flat dark ball of radius one, four meters from the camera, under the flat sky, drawn
/// `EDGE_SIZE` square with `antialiasing`: one tone on each side of the silhouette, so a pixel
/// between the two is one an antialiaser made.
fn dark_ball(backend: Backend, antialiasing: u32) -> Option<App> {
    let mut app = scene_in(
        new_app(backend, EDGE_SIZE)?,
        sphere_mesh(),
        Material {
            base_color: [0.0, 0.0, 0.0, 1.0],
            emissive: [0.02, 0.02, 0.02],
            roughness: 0.9,
            ..Material::default()
        },
        Transform::IDENTITY,
        4.0,
        [0.0, 0.0, -1.0],
    );
    set_shadow_strength(&mut app, 0.0);
    set_fx(&mut app, |fx| {
        fx.antialiasing.antialiasing = antialiasing;
        fx.bloom.bloom_intensity = 0.0;
    });
    Some(app)
}

/// How many pixels of a `dark_ball` frame are neither the ball nor the sky.
fn in_between(image: &Image) -> u32 {
    let pixels = (0..image.height).flat_map(|y| (0..image.width).map(move |x| (x, y)));
    pixels
        .filter(|&(x, y)| (151..450).contains(&luminance(image.pixel(x, y))))
        .count() as u32
}

#[test]
fn temporal_anti_aliasing_puts_intermediate_values_along_a_still_edge() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // A resolve that only handed its input on would show this frame's jittered samples, every
        // one of them on one side of the silhouette or the other.
        let ramped = |mode: u32| -> Option<u32> {
            let mut app = dark_ball(backend, mode)?;
            for _ in 0..10 {
                app.update();
            }
            Some(in_between(&frame(&mut app)))
        };
        let (Some(off), Some(on)) = (ramped(0), ramped(2)) else {
            continue;
        };
        println!("{backend:?}: {off} in-between pixels without antialiasing, {on} with");
        assert!(
            on > off + 100,
            "{backend:?}: the resolve puts no ramp along a still edge, {on} against {off}"
        );
    }
}

#[test]
fn temporal_anti_aliasing_keeps_smoothing_an_edge_that_crosses_ten_pixels_a_frame() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // One meter across the ball's plane is 58 pixels here, so 0.17 m a frame is ten pixels.
        const STEP: f32 = 0.17;
        // The camera slides to the right past the ball, which is what an ordinary pan does to
        // every edge. Only the half of the ball that leads is counted: behind the other half lie
        // the pixels the ball has just left, where a resolve that follows nothing still blends
        // the sky with the ball that was there, and that is a ghost and not a ramp.
        let panned = |mode: u32| -> Option<u32> {
            let mut app = dark_ball(backend, mode)?;
            let camera = camera_of(&mut app);
            let mut x = -0.9;
            for _ in 0..10 {
                x += STEP;
                app.registry
                    .get_mut::<Transform>(camera)
                    .unwrap()
                    .translation = [x, 0.0, 4.0];
                app.update();
            }
            let half = EDGE_SIZE as f32 / 2.0;
            let middle = half - x / 4.0 / (FOV / 2.0).tan() * half;
            let leading = frame(&mut app).crop(0, 0, middle as u32, EDGE_SIZE);
            Some(in_between(&leading))
        };
        let (Some(off), Some(on)) = (panned(0), panned(2)) else {
            continue;
        };
        println!("{backend:?}: panning, {off} in-between pixels without antialiasing, {on} with");
        assert!(
            on > off + 100,
            "{backend:?}: the resolve puts no ramp along a moving edge, {on} against {off}"
        );

        // The ball itself crossing a still frame at the same speed: its history is kept now, and
        // must not show where the ball has been.
        let Some(mut app) = dark_ball(backend, 2) else {
            continue;
        };
        let ball = {
            let mut instances = vec![];
            app.registry
                .query::<(luna_ecs::Entity, &MeshInstance)>()
                .for_each(&mut app.registry, |(e, _)| instances.push(e));
            instances[0]
        };
        let mut x = 0.9;
        for _ in 0..10 {
            x -= STEP;
            app.registry.get_mut::<Transform>(ball).unwrap().translation = [x, 0.0, 0.0];
            app.update();
        }
        let image = frame(&mut app);
        let sky = luminance(image.pixel(2, 2));
        // Everything further from the ball's middle than its outline and a few pixels of ramp.
        let half = EDGE_SIZE as f32 / 2.0;
        let middle = half + x / 4.0 / (FOV / 2.0).tan() * half;
        let trail = (0..EDGE_SIZE)
            .flat_map(|y| (0..EDGE_SIZE).map(move |x| (x, y)))
            .filter(|&(px, py)| (px as f32 - middle).hypot(py as f32 - half) > 68.0)
            .filter(|&(px, py)| luminance(image.pixel(px, py)).abs_diff(sky) > 40)
            .count();
        println!("{backend:?}: {trail} pixels of trail behind the moving ball");
        assert_eq!(
            trail, 0,
            "{backend:?}: the ball leaves {trail} pixels of itself behind"
        );
    }
}

/// `scene` with the ball wearing wide diagonal stripes, for effects that are judged on detail.
fn striped_ball(backend: Backend, f: impl FnOnce(&mut PostFx)) -> Option<App> {
    let mut app = new_app(backend, SIZE)?;
    let mut rgba = Vec::with_capacity(64 * 64 * 4);
    for y in 0..64u32 {
        for x in 0..64u32 {
            let shade = if (x + y) / 8 % 2 == 0 { 235 } else { 20 };
            rgba.extend_from_slice(&[shade, shade, shade, 255]);
        }
    }
    let texture = spawn_texture(&mut app.registry, 64, 64, rgba);
    let material = Material {
        base_color: [1.0; 4],
        base_color_tex: Some(texture),
        ..Material::default()
    };
    let mut app = scene_in(
        app,
        sphere_mesh(),
        material,
        Transform::IDENTITY,
        3.0,
        [0.0, 0.0, -1.0],
    );
    set_fx(&mut app, |fx| {
        fx.bloom.bloom_intensity = 0.0;
        f(fx);
    });
    app.update();
    Some(app)
}

/// The mean difference in luminance between two frames.
fn mean_difference(a: &Image, b: &Image) -> f64 {
    let pixels = (0..SIZE).flat_map(|y| (0..SIZE).map(move |x| (x, y)));
    let total: u32 = pixels
        .map(|(x, y)| luminance(a.pixel(x, y)).abs_diff(luminance(b.pixel(x, y))))
        .sum();
    f64::from(total) / f64::from(SIZE * SIZE)
}

#[test]
fn temporal_anti_aliasing_follows_a_camera_moving_up_or_diagonally_as_well_as_sideways() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // How far the resolved frame is from the same frame without anti-aliasing, while the
        // camera drifts by `step` a frame: a history fetched from the wrong place blurs the
        // stripes, one fetched from the right place leaves them where they are.
        let error = |step: [f32; 2]| -> Option<f64> {
            let mut frames = vec![];
            for mode in [0, 2] {
                let mut app = striped_ball(backend, |fx| fx.antialiasing.antialiasing = mode)?;
                let camera = camera_of(&mut app);
                for i in 1..=10 {
                    let at = [step[0] * i as f32, step[1] * i as f32, 3.0];
                    app.registry
                        .get_mut::<Transform>(camera)
                        .unwrap()
                        .translation = at;
                    app.update();
                }
                frames.push(frame(&mut app));
            }
            Some(mean_difference(&frames[0], &frames[1]))
        };
        let (Some(sideways), Some(up), Some(diagonal)) = (
            error([0.06, 0.0]),
            error([0.0, 0.06]),
            error([0.045, 0.045]),
        ) else {
            continue;
        };
        println!(
            "{backend:?}: resolve error {sideways:.2} sideways, {up:.2} up, {diagonal:.2} diagonal"
        );
        assert!(
            up < sideways * 1.25 + 0.5 && diagonal < sideways * 1.25 + 0.5,
            "{backend:?}: every direction resolves alike: {sideways:.2} sideways, {up:.2} up, \
             {diagonal:.2} diagonal"
        );
    }
}

/// How wide the frames are that judge a scale-up on a grating.
const GRATING_SIZE: u32 = 192;
/// The grating's period in pixels of the target, a third of a cycle a pixel. A frame drawn at
/// half size has a pixel and a half to a period, fewer than the two a period needs, so no filter
/// over one such frame can show these bars; the target has three, which is enough.
const GRATING_PERIOD: u32 = 3;

/// Flat dark upright bars over the flat sky, three meters from the camera: one every
/// `GRATING_PERIOD` pixels of a `GRATING_SIZE` square target and half a period wide, across the
/// middle half of the frame, drawn at `render_scale` with `antialiasing`. One frame has been
/// drawn with those settings.
fn grating(backend: Backend, antialiasing: u32, render_scale: f32) -> Option<App> {
    let mut app = new_app(backend, GRATING_SIZE)?;
    let material = app.registry.spawn((Material {
        base_color: [0.0, 0.0, 0.0, 1.0],
        emissive: [0.02, 0.02, 0.02],
        ..Material::default()
    },));
    // One pixel of the target, in meters, in the bars' plane.
    let pixel = 3.0 * (FOV / 2.0).tan() / (GRATING_SIZE as f32 / 2.0);
    let (mut vertices, mut indices) = (vec![], vec![]);
    for bar in 0..GRATING_SIZE / 2 / GRATING_PERIOD {
        // Off the pixel grid, so no bar's edge runs along a column of sample points.
        let left = ((bar * GRATING_PERIOD) as f32 - GRATING_SIZE as f32 / 4.0 + 0.37) * pixel;
        let right = left + GRATING_PERIOD as f32 / 2.0 * pixel;
        let first = vertices.len() as u32;
        for (x, y) in [(left, -0.9), (right, -0.9), (left, 0.9), (right, 0.9)] {
            vertices.push(DynamicVertex {
                position: [x, y, 0.0],
                normal: [0.0, 0.0, 1.0],
            });
        }
        indices.extend([0, 1, 2, 1, 3, 2].map(|i| first + i));
    }
    let bars = app.registry.spawn((DynamicMesh {
        material: Some(material),
    },));
    set_dynamic_mesh(&mut app.registry, bars, &vertices, &indices);
    app.registry.spawn((
        Transform::from_translation([0.0, 0.0, 3.0]),
        Camera {
            fov_y: FOV,
            near: NEAR,
            active: 1,
            target: None,
        },
    ));
    set_fx(&mut app, |fx| {
        fx.antialiasing.antialiasing = antialiasing;
        fx.bloom.bloom_intensity = 0.0;
    });
    set(&mut app, |s| s.render_scale = render_scale);
    app.update();
    Some(app)
}

/// How strongly a `grating` frame shows a wave of `period` pixels across its bars: the amplitude
/// of that wave in the luminance of each row through the bars, averaged over those rows.
fn wave(image: &Image, period: u32) -> f64 {
    let columns = GRATING_SIZE / 4..GRATING_SIZE * 3 / 4;
    let rows = GRATING_SIZE / 2 - 16..GRATING_SIZE / 2 + 16;
    let mut total = 0.0;
    for y in rows.clone() {
        let (mut re, mut im) = (0.0f64, 0.0f64);
        for x in columns.clone() {
            let l = f64::from(luminance(image.pixel(x, y)));
            let phase = std::f64::consts::TAU * f64::from(x) / f64::from(period);
            re += l * phase.cos();
            im += l * phase.sin();
        }
        total += re.hypot(im) * 2.0 / columns.len() as f64;
    }
    total / rows.len() as f64
}

#[test]
fn a_grating_finer_than_the_frame_shows_once_the_temporal_resolve_has_scaled_the_frame_up() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // The bars after `frames` more frames, which is what lets a history settle.
        let shown = |antialiasing: u32, render_scale: f32, frames: u32| -> Option<Image> {
            let mut app = grating(backend, antialiasing, render_scale)?;
            for _ in 0..frames {
                app.update();
            }
            Some(frame(&mut app))
        };
        let (Some(full), Some(spatial), Some(first), Some(temporal)) = (
            shown(2, 1.0, 64),
            shown(0, 0.5, 1),
            shown(2, 0.5, 0),
            shown(2, 0.5, 64),
        ) else {
            continue;
        };
        // The bars themselves, and the wave of twice their period that a frame of half the size
        // shows in their place.
        let measure =
            |image: &Image| (wave(image, GRATING_PERIOD), wave(image, 2 * GRATING_PERIOD));
        let (full, spatial, first, temporal) = (
            measure(&full),
            measure(&spatial),
            measure(&first),
            measure(&temporal),
        );
        println!(
            "{backend:?}: contrast at a third of a cycle a pixel, and at a sixth: {full:.1?} at \
             full size, {spatial:.1?} scaled up by the filter, {first:.1?} by the resolve's first \
             frame, {temporal:.1?} by the resolve once settled"
        );
        assert!(
            temporal.0 > 2.0 * spatial.0,
            "{backend:?}: the resolve shows the bars the filter cannot, {:.1} against {:.1}",
            temporal.0,
            spatial.0
        );
        assert!(
            temporal.0 > 0.5 * full.0,
            "{backend:?}: and at half or more of their contrast at full size, {:.1} against {:.1}",
            temporal.0,
            full.0
        );
        assert!(
            temporal.1 < 0.5 * spatial.1,
            "{backend:?}: without the wave a half-size frame shows in their place, {:.1} against \
             {:.1}",
            temporal.1,
            spatial.1
        );
        assert!(
            first.0 < 0.5 * temporal.0,
            "{backend:?}: one frame alone cannot show them, {:.1} against {:.1}",
            first.0,
            temporal.0
        );

        // The history is the target's size whatever the frame's, so a change of scale keeps it:
        // the very next frame still shows the bars.
        let Some(mut app) = grating(backend, 2, 0.5) else {
            continue;
        };
        for _ in 0..64 {
            app.update();
        }
        set(&mut app, |s| s.render_scale = 0.75);
        app.update();
        let rescaled = wave(&frame(&mut app), GRATING_PERIOD);
        println!("{backend:?}: {rescaled:.1} in the frame after the scale changed");
        assert!(
            rescaled > 0.8 * temporal.0,
            "{backend:?}: a change of scale keeps the history, {rescaled:.1} against {:.1}",
            temporal.0
        );
    }
}

/// How many pixels of a `dark_ball` frame, drawn at `render_scale` and resolved over time, still
/// show the ball where it has been once it has crossed the frame at ten pixels a frame.
fn trail_behind_a_crossing_ball(backend: Backend, render_scale: f32) -> Option<usize> {
    Some(trail_behind_a_crossing(backend, render_scale, false)?.0)
}

/// `trail_behind_a_crossing_ball`, with the ball an instance or, when `dynamic`, a dynamic mesh its
/// owner writes where the ball is each frame; then how many pixels of the last frame lie between
/// the ball's tone and the sky's, which the resolve puts along the ball's outline.
fn trail_behind_a_crossing(
    backend: Backend,
    render_scale: f32,
    dynamic: bool,
) -> Option<(usize, u32)> {
    const STEP: f32 = 0.17;
    let mut app = dark_ball(backend, 2)?;
    set(&mut app, |s| s.render_scale = render_scale);
    let (ball, material) = {
        let mut instances = vec![];
        app.registry
            .query::<(luna_ecs::Entity, &MeshInstance)>()
            .for_each(&mut app.registry, |(e, m)| instances.push((e, m.material)));
        instances[0]
    };
    let soft = app.registry.spawn((DynamicMesh { material },));
    let place = |app: &mut App, x: f32| match dynamic {
        false => app.registry.get_mut::<Transform>(ball).unwrap().translation = [x, 0.0, 0.0],
        true => {
            let (vertices, indices) = dynamic_sphere_at(Vec3::new(x, 0.0, 0.0));
            set_dynamic_mesh(&mut app.registry, soft, &vertices, &indices);
        }
    };
    if dynamic {
        // The instance goes far out of view; the dynamic ball takes its place.
        app.registry.get_mut::<Transform>(ball).unwrap().translation = [100.0, 0.0, 0.0];
    }
    let mut x = 0.9;
    place(&mut app, x);
    // The history holds the ball where it starts before it sets off.
    for _ in 0..8 {
        app.update();
    }
    for _ in 0..10 {
        x -= STEP;
        place(&mut app, x);
        app.update();
    }
    let image = frame(&mut app);
    let sky = luminance(image.pixel(2, 2));
    // Everything further from the ball's middle than its outline and a few pixels of ramp.
    let half = EDGE_SIZE as f32 / 2.0;
    let middle = half + x / 4.0 / (FOV / 2.0).tan() * half;
    let trail = (0..EDGE_SIZE)
        .flat_map(|y| (0..EDGE_SIZE).map(move |x| (x, y)))
        .filter(|&(px, py)| (px as f32 - middle).hypot(py as f32 - half) > 68.0)
        .filter(|&(px, py)| luminance(image.pixel(px, py)).abs_diff(sky) > 40)
        .count();
    Some((trail, in_between(&image)))
}

#[test]
fn a_ball_crossing_a_frame_scaled_up_by_the_temporal_resolve_leaves_no_longer_a_trail() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        let (Some(full), Some(half)) = (
            trail_behind_a_crossing_ball(backend, 1.0),
            trail_behind_a_crossing_ball(backend, 0.5),
        ) else {
            continue;
        };
        println!(
            "{backend:?}: {full} pixels of trail at full size, {half} drawn at half and scaled up"
        );
        assert!(
            half <= full,
            "{backend:?}: the scaled-up frame leaves {half} pixels of the ball behind, {full} at \
             full size"
        );
    }
}

#[test]
fn a_dynamic_ball_crossing_the_frame_leaves_no_trail_and_stays_as_smooth_as_an_instance() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        let (Some(instance), Some(dynamic)) = (
            trail_behind_a_crossing(backend, 1.0, false),
            trail_behind_a_crossing(backend, 1.0, true),
        ) else {
            continue;
        };
        println!(
            "{backend:?}: trail and smoothed outline pixels {instance:?} behind an instance, \
             {dynamic:?} behind a dynamic ball"
        );
        assert!(
            dynamic.0 <= instance.0 + 20,
            "{backend:?}: the dynamic ball leaves {} pixels behind, the instance {}",
            dynamic.0,
            instance.0
        );
        // The history follows the ball only where the motion says it went: taken for still, the
        // dynamic ball's history is clamped away along its outline, which comes out with a fifth
        // fewer smoothed pixels than the instance's.
        assert!(
            dynamic.1 * 10 >= instance.1 * 9,
            "{backend:?}: the dynamic ball's outline keeps {} smoothed pixels, the instance's {}",
            dynamic.1,
            instance.1
        );
    }
}

/// How a strand in `strand_crossing` gets where it is.
#[derive(Clone, Copy, Debug)]
enum StrandMove {
    Still,
    Transform,
    Pass,
}

/// A dark strand 0.6 m wide in front of `dark_ball`'s sky (the ball out of view), resolved over
/// time: still, or crossing the frame at ten pixels a frame moved by its transform or by a pass
/// that writes its positions. Then how many pixels of the last frame lie further from the
/// strand's middle than its outline and a few pixels of ramp yet differ from the sky, and how
/// many lie between the strand's tone and the sky's.
fn strand_crossing(backend: Backend, moved: StrandMove) -> Option<(usize, u32)> {
    const STEP: f32 = 0.17;
    const WIDTH: f32 = 0.6;
    let mut app = dark_ball(backend, 2)?;
    let mut ball = None;
    app.registry
        .query::<(luna_ecs::Entity, &MeshInstance)>()
        .for_each(&mut app.registry, |(e, _)| ball = Some(e));
    app.registry
        .get_mut::<Transform>(ball?)
        .unwrap()
        .translation = [100.0, 0.0, 0.0];
    spawn_strand(&mut app, Vec3::ZERO);
    each::<StrandSet>(&mut app, |s| {
        s.width = WIDTH;
        s.color = [0.0; 3];
    });
    let sway = sway_strand(&mut app);
    let place = |app: &mut App, x: f32| match moved {
        StrandMove::Pass => set_sway(app, sway, x),
        _ => {
            let at = glam::Mat4::from_translation(Vec3::new(x, 0.0, 0.0)).to_cols_array();
            each::<StrandSet>(app, |s| s.world_from_local = at);
        }
    };
    let mut x = 0.9;
    place(&mut app, x);
    for _ in 0..8 {
        app.update();
    }
    for _ in 0..10 {
        if !matches!(moved, StrandMove::Still) {
            x -= STEP;
            place(&mut app, x);
        }
        app.update();
    }
    let image = frame(&mut app);
    let sky = luminance(image.pixel(2, 2));
    let half = EDGE_SIZE as f32 / 2.0;
    let per_meter = half / 4.0 / (FOV / 2.0).tan();
    let (middle, reach) = (half + x * per_meter, WIDTH / 2.0 * per_meter + 6.0);
    let tone = luminance(image.pixel(middle as u32, EDGE_SIZE / 2));
    let pixels = || (0..EDGE_SIZE).flat_map(|y| (0..EDGE_SIZE).map(move |x| (x, y)));
    let trail = pixels()
        .filter(|&(px, _)| (px as f32 - middle).abs() > reach)
        .filter(|&(px, py)| luminance(image.pixel(px, py)).abs_diff(sky) > 40)
        .count();
    let between = (tone.min(sky) + 40)..(tone.max(sky) - 40);
    let smoothed = pixels()
        .filter(|&(px, py)| between.contains(&luminance(image.pixel(px, py))))
        .count();
    Some((trail, smoothed as u32))
}

#[test]
fn a_strand_crossing_the_frame_leaves_no_trail_and_stays_as_smooth_as_a_still_one() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        let (Some(still), Some(moved), Some(swayed)) = (
            strand_crossing(backend, StrandMove::Still),
            strand_crossing(backend, StrandMove::Transform),
            strand_crossing(backend, StrandMove::Pass),
        ) else {
            continue;
        };
        println!(
            "{backend:?}: trail and smoothed outline pixels {still:?} still, {moved:?} moved by \
             its transform, {swayed:?} moved by a pass"
        );
        for (how, crossing) in [("transform", moved), ("pass", swayed)] {
            assert!(
                crossing.0 <= still.0 + 20,
                "{backend:?}: the strand its {how} moves leaves {} pixels behind, a still one {}",
                crossing.0,
                still.0
            );
            // Taken for still, the crossing strand's history is clamped away along its outline,
            // which then keeps next to no smoothed pixels.
            assert!(
                crossing.1 * 10 >= still.1 * 9,
                "{backend:?}: the outline of the strand its {how} moves keeps {} smoothed pixels, \
                 a still one's {}",
                crossing.1,
                still.1
            );
        }
    }
}

/// Texels of `striped_sheet`'s image across, and how many of them make one stripe.
const SHEET_TEXELS: u32 = 128;
const SHEET_STRIPE: u32 = 2;

/// `sheet_mesh` wearing upright light and dark stripes, square to a camera three meters off,
/// lit from the front and drawn into a `size` square target at `render_scale` with
/// `antialiasing`. The sheet is as large in the world whatever `size` is: on a `GRATING_SIZE`
/// target a stripe pair is `GRATING_PERIOD` pixels and the sheet the middle half of the frame.
fn striped_sheet(backend: Backend, size: u32, antialiasing: u32, render_scale: f32) -> Option<App> {
    let mut app = new_app(backend, size)?;
    let mut rgba = Vec::with_capacity((SHEET_TEXELS * SHEET_TEXELS * 4) as usize);
    for _ in 0..SHEET_TEXELS {
        for x in 0..SHEET_TEXELS {
            let shade = if (x / SHEET_STRIPE).is_multiple_of(2) {
                235
            } else {
                20
            };
            rgba.extend_from_slice(&[shade, shade, shade, 255]);
        }
    }
    let texture = spawn_texture(&mut app.registry, SHEET_TEXELS, SHEET_TEXELS, rgba);
    let material = Material {
        base_color: [1.0; 4],
        base_color_tex: Some(texture),
        roughness: 0.9,
        ..Material::default()
    };
    // One pixel of a `GRATING_SIZE` target in the sheet's plane, and the sheet's half width.
    let pixel = 3.0 * (FOV / 2.0).tan() / (GRATING_SIZE as f32 / 2.0);
    let texel = pixel * GRATING_PERIOD as f32 / (2 * SHEET_STRIPE) as f32;
    let half = texel * SHEET_TEXELS as f32 / 2.0;
    let mut app = scene_in(
        app,
        sheet_mesh(),
        material,
        Transform {
            scale: [half, half, 1.0],
            ..Transform::IDENTITY
        },
        3.0,
        [0.0, 0.0, -1.0],
    );
    set_shadow_strength(&mut app, 0.0);
    set_fx(&mut app, |fx| {
        fx.antialiasing.antialiasing = antialiasing;
        fx.bloom.bloom_intensity = 0.0;
    });
    set(&mut app, |s| s.render_scale = render_scale);
    app.update();
    Some(app)
}

/// How much the luminance of a `striped_sheet` frame spreads over the middle of the sheet: the
/// standard deviation, in levels of 765, over the sheet's middle third of each axis.
fn spread(image: &Image) -> f64 {
    let (from, to) = (image.width * 3 / 8, image.width * 5 / 8);
    let values: Vec<f64> = (from..to)
        .flat_map(|y| (from..to).map(move |x| (x, y)))
        .map(|(x, y)| f64::from(luminance(image.pixel(x, y))))
        .collect();
    let mean = values.iter().sum::<f64>() / values.len() as f64;
    (values.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / values.len() as f64).sqrt()
}

#[test]
fn a_texture_scaled_up_by_the_temporal_resolve_is_sampled_as_finely_as_the_target() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // The stripes after the history settled. Sampled at the mip a pixel of the half-size
        // frame selects, a texel pair is averaged with the next and the stripes are mostly gone
        // before the resolve sees them; sampled at the target's, they are there to gather.
        let settled = |render_scale: f32| -> Option<Image> {
            let mut app = striped_sheet(backend, GRATING_SIZE, 2, render_scale)?;
            for _ in 0..64 {
                app.update();
            }
            Some(frame(&mut app))
        };
        let (Some(full), Some(half)) = (settled(1.0), settled(0.5)) else {
            continue;
        };
        let (full, half) = (wave(&full, GRATING_PERIOD), wave(&half, GRATING_PERIOD));
        println!(
            "{backend:?}: the texture's stripes show at {half:.1} scaled up by the resolve, {full:.1} \
             at full size"
        );
        assert!(
            half > 0.7 * full,
            "{backend:?}: the texture is sampled for the target's pixels, {half:.1} against {full:.1}"
        );

        // Every other antialiasing samples at the frame's own mip: the frame drawn at half of
        // this target is the one a target of half the size draws, and its stripes spread as much.
        for mode in [0, 1] {
            let shown = |size: u32, render_scale: f32| -> Option<f64> {
                let mut app = striped_sheet(backend, size, mode, render_scale)?;
                app.update();
                Some(spread(&frame(&mut app)))
            };
            let (Some(scaled), Some(small)) =
                (shown(GRATING_SIZE, 0.5), shown(GRATING_SIZE / 2, 1.0))
            else {
                continue;
            };
            println!(
                "{backend:?}: mode {mode}, the stripes spread {scaled:.1} scaled up and {small:.1} \
                 drawn at that size"
            );
            assert!(
                scaled < 1.2 * small && scaled > 0.8 * small,
                "{backend:?}: mode {mode} samples at the frame's mip, {scaled:.1} against {small:.1}"
            );
        }
    }
}

#[test]
fn a_temporal_scale_up_with_no_history_shows_its_one_frame_scaled_up() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // The frame that starts a history and the one after a camera cut, which has none to use
        // either. The same two frames through the filter after the tonemap are what one frame
        // alone, scaled up, looks like.
        let run = |antialiasing: u32| -> Option<[Image; 2]> {
            let mut app = scene(backend, 3.0, [0.0, 0.0, -1.0])?;
            set_fx(&mut app, |fx| {
                fx.antialiasing.antialiasing = antialiasing;
                fx.bloom.bloom_intensity = 0.0;
            });
            // Under a black sky, so the ball's silhouette is a hard edge.
            black_sky(&mut app);
            set(&mut app, |s| s.render_scale = 0.5);
            app.update();
            let started = frame(&mut app);
            for _ in 0..16 {
                app.update();
            }
            // Another camera takes over, from where the ball is elsewhere in the frame.
            let old = camera_of(&mut app);
            app.registry.get_mut::<Camera>(old).unwrap().active = 0;
            app.registry.spawn((
                Transform::from_translation([1.2, 0.0, 3.0]),
                Camera {
                    fov_y: FOV,
                    near: NEAR,
                    active: 1,
                    target: None,
                },
            ));
            app.update();
            Some([started, frame(&mut app)])
        };
        let (Some(spatial), Some(temporal)) = (run(0), run(2)) else {
            continue;
        };
        let moved = mean_difference(&temporal[0], &temporal[1]);
        let (started, cut) = (
            mean_difference(&spatial[0], &temporal[0]),
            mean_difference(&spatial[1], &temporal[1]),
        );
        println!(
            "{backend:?}: from the filter's frame, the resolve's first is {started:.2} off and \
             its first after a cut {cut:.2}; the cut itself moved the image by {moved:.2}"
        );
        assert!(moved > 10.0, "{backend:?}: the cut has to move the ball");
        assert!(
            started < 4.0 && cut < 4.0,
            "{backend:?}: a frame with no history is that frame scaled up: {started:.2} off at \
             the start, {cut:.2} after a cut"
        );
    }
}

#[test]
fn a_camera_with_a_target_scales_up_in_its_own_resolve_and_an_overlay_pass_draws_at_full_size() {
    // Shows a texture over the output, texel for pixel.
    const SHOW: &str = "
@group(0) @binding(0) var image: texture_2d<f32>;
@fragment
fn fs_main(@builtin(position) p: vec4f) -> @location(0) vec4f {
    return textureLoad(image, vec2i(p.xy), 0);
}";
    let _gpu = one_at_a_time();
    for backend in backends() {
        let Some(mut app) = scene(backend, 3.0, [-0.3, -0.4, -1.0]) else {
            continue;
        };
        set_fx(&mut app, |fx| {
            fx.antialiasing.antialiasing = 2;
            fx.bloom.bloom_intensity = 0.0;
        });
        // A view into a texture this small holds cascade maps of 256 texels where the main view
        // holds the setting's: at that size both views draw the sun's shadow into the same maps.
        set(&mut app, |s| s.shadow_map_size = 256);
        for _ in 0..16 {
            app.update();
        }
        // The scene as the resolve shows it at the target's own size.
        let expected = frame(&mut app);
        // Every view now draws at half size. The main camera turns its back on the ball; a second
        // camera where it stood renders into a texture that an overlay pass shows.
        set(&mut app, |s| s.render_scale = 0.5);
        let main = camera_of(&mut app);
        let turned = glam::Quat::from_rotation_y(std::f32::consts::PI).to_array();
        app.registry.get_mut::<Transform>(main).unwrap().rotation = turned;
        let target = app.registry.spawn((GpuTexture {
            width: SIZE,
            height: SIZE,
            format: GpuTexture::RGBA8,
            usage: GpuTexture::RENDER_TARGET | GpuTexture::SAMPLED,
        },));
        app.registry.spawn((
            Transform::from_translation([0.0, 0.0, 3.0]),
            Camera {
                fov_y: FOV,
                near: NEAR,
                active: 1,
                target: Some(target),
            },
        ));
        let image = [Binding::Resource(target)];
        slot_pass(
            &mut app,
            Slot::Overlay,
            RenderPass::FULLSCREEN,
            SHOW,
            &image,
        );
        for _ in 0..64 {
            app.update();
        }
        let counted = stats(&mut app);
        assert_eq!(counted["views"], 2, "{backend:?}");
        assert_eq!(
            counted["history_images"], 4,
            "{backend:?}: each view resolves into a history of its own"
        );
        let shown = frame(&mut app);
        // The ball's outline is the one place a frame of half the size can differ.
        let off = (0..SIZE * SIZE)
            .filter(|i| {
                let (a, b) = (
                    shown.pixel(i % SIZE, i / SIZE),
                    expected.pixel(i % SIZE, i / SIZE),
                );
                a.iter().zip(b).any(|(x, y)| x.abs_diff(y) > 24)
            })
            .count();
        let mean = mean_difference(&shown, &expected);
        println!(
            "{backend:?}: the target view scaled up is {mean:.2} off the scene at full size, \
             {off} pixels by more than 24 levels"
        );
        assert!(
            mean < 3.0 && off < 200,
            "{backend:?}: the target view shows the scene at the texture's size: {mean:.2} off, \
             {off} pixels far off"
        );
    }
}

#[test]
fn the_debug_overlay_draws_at_the_targets_size_over_a_frame_the_temporal_resolve_scaled_up() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        let shot = |scale: f32| {
            let mut app = scene(backend, 3.0, [0.0, 0.0, -1.0])?;
            set_fx(&mut app, |fx| {
                fx.antialiasing.antialiasing = 2;
                fx.bloom.bloom_intensity = 0.0;
            });
            set(&mut app, |s| s.render_scale = scale);
            // A green quad behind the ball and a level red line in front of it, both tested
            // against the scene's depth.
            overlay(&mut app, |_, d| {
                quad(d, -2.0, 3.0, GREEN, true);
                d.line(
                    Vec3::new(-3.0, 0.52, 1.2),
                    Vec3::new(3.0, 0.52, 1.2),
                    RED,
                    true,
                );
            });
            for _ in 0..12 {
                app.update();
            }
            stats(&mut app);
            Some(frame(&mut app))
        };
        let (Some(full), Some(half)) = (shot(1.0), shot(0.5)) else {
            continue;
        };
        // The rows of a column the red line covers.
        let is_red = |p: [u8; 4]| p[0] > 200 && p[1] < 40 && p[2] < 40;
        let line = |image: &Image, x: u32| -> Vec<u32> {
            (0..SIZE).filter(|&y| is_red(image.pixel(x, y))).collect()
        };
        for (size, image) in [("full", &full), ("half", &half)] {
            let c = center(image);
            assert!(
                c[0] > c[1] + 20 && c[0] > c[2] + 20,
                "{backend:?}: at {size} size the ball hides the quad behind it, {c:?}"
            );
            assert!(
                is_green(image.pixel(25, SIZE / 2)),
                "{backend:?}: at {size} size the quad shows beside the ball"
            );
        }
        // Beside the ball and over it, the line is as thin as at full size and within a pixel of
        // the same row: the jitter moves it by less than a pixel of the frame.
        for x in [8, SIZE / 2] {
            let (a, b) = (line(&full, x), line(&half, x));
            println!(
                "{backend:?}: column {x}, the line covers rows {a:?} at full size, {b:?} at half"
            );
            assert_eq!(a.len(), 1, "{backend:?}: column {x} at full size");
            assert_eq!(
                b.len(),
                1,
                "{backend:?}: column {x}: a line drawn at the target's size is one pixel thick"
            );
            assert!(a[0].abs_diff(b[0]) <= 1, "{backend:?}: column {x}");
        }
    }
}

#[test]
fn motion_blur_smears_the_stripes_it_travels_across_and_keeps_the_ones_it_travels_along() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // The stripes' contrast inside the ball: the difference between pixels two apart on the
        // screen diagonal `(1, dy)`, over a patch around `centre`.
        let contrast = |image: &Image, centre: (u32, u32), dy: i32| -> f64 {
            let mut total = 0;
            for y in centre.1 as i32 - 7..=centre.1 as i32 + 7 {
                for x in centre.0 as i32 - 7..=centre.0 as i32 + 7 {
                    let a = image.pixel(x as u32, y as u32);
                    let b = image.pixel((x + 2) as u32, (y + 2 * dy) as u32);
                    total += luminance(a).abs_diff(luminance(b));
                }
            }
            f64::from(total)
        };
        // Which way the stripes run on screen: the diagonal along which nothing changes.
        let Some(mut still) = striped_ball(backend, |_| {}) else {
            continue;
        };
        let image = frame(&mut still);
        let middle = (SIZE / 2, SIZE / 2);
        let stripes = match contrast(&image, middle, 1) < contrast(&image, middle, -1) {
            true => 1,
            false => -1,
        };
        // How much of that contrast is left after the ball jumps along the screen diagonal
        // `(1, dy)`. On screen y points down, in the world it points up.
        let kept = |dy: i32| -> Option<f64> {
            let jump = [0.4, -0.4 * dy as f32, 0.0];
            let mut frames = vec![];
            for blur in [0.0, 1.0 / 60.0] {
                let mut app = striped_ball(backend, |fx| {
                    fx.motion_blur.motion_blur = blur;
                    fx.motion_blur.motion_blur_max = 40.0 / SIZE as f32;
                })?;
                let mut instances = vec![];
                app.registry
                    .query::<(luna_ecs::Entity, &MeshInstance)>()
                    .for_each(&mut app.registry, |(e, _)| instances.push(e));
                app.registry
                    .get_mut::<Transform>(instances[0])
                    .unwrap()
                    .translation = jump;
                app.update();
                frames.push(frame(&mut app));
            }
            let front = Vec3::new(jump[0], jump[1], 1.0);
            let centre = pixel_from(Vec3::new(0.0, 0.0, 3.0), glam::Quat::IDENTITY, front);
            Some(contrast(&frames[1], centre, -stripes) / contrast(&frames[0], centre, -stripes))
        };
        let (Some(along), Some(across)) = (kept(stripes), kept(-stripes)) else {
            continue;
        };
        println!(
            "{backend:?}: contrast kept {along:.2} travelling along the stripes, {across:.2} across"
        );
        assert!(
            across * 1.5 < along,
            "{backend:?}: the smear runs along the travel: {along:.2} kept along the stripes, \
             {across:.2} across them"
        );
    }
}

#[test]
fn a_shiny_ball_picks_up_the_colour_of_the_ball_beside_it() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        let build = |reflections: f32| -> Option<App> {
            let app = new_app(backend, SIZE)?;
            let shiny = Material {
                base_color: [0.9, 0.9, 0.9, 1.0],
                metallic: 1.0,
                roughness: 0.15,
                ..Material::default()
            };
            let red = Material {
                base_color: [0.9, 0.1, 0.1, 1.0],
                metallic: 0.0,
                roughness: 0.8,
                ..Material::default()
            };
            // The shiny ball on the left, the red one just behind and to its right, so the shiny
            // one's right shoulder faces the red ball.
            let mut app = scene_in(
                app,
                sphere_mesh(),
                shiny,
                Transform::from_translation([-0.7, 0.0, 0.0]),
                3.0,
                [0.0, 0.0, -1.0],
            );
            let mesh = spawn_mesh(&mut app.registry, &sphere_mesh());
            let material = app.registry.spawn((red,));
            app.registry.spawn((
                Transform::from_translation([0.55, -0.1, -1.1]),
                MeshInstance {
                    mesh: Some(mesh),
                    material: Some(material),
                },
            ));
            set_fx(&mut app, |fx| {
                fx.reflections.reflections = reflections;
                fx.reflections.reflection_roughness = 0.4;
                fx.reflections.reflection_distance = 12.0;
                fx.bloom.bloom_intensity = 0.0;
            });
            app.update();
            app.update();
            Some(app)
        };
        let (Some(mut off), Some(mut on)) = (build(0.0), build(1.0)) else {
            continue;
        };
        let (plain, shiny) = (frame(&mut off), frame(&mut on));
        // The shiny ball's right shoulder: the pixels that gained red.
        let mut gained_red = 0;
        for y in 0..SIZE {
            for x in 0..SIZE {
                let (a, b) = (plain.pixel(x, y), shiny.pixel(x, y));
                let (r0, r1, b1) = (i32::from(a[0]), i32::from(b[0]), i32::from(b[2]));
                if r1 > r0 + 12 && r1 > b1 + 8 {
                    gained_red += 1;
                }
            }
        }
        let max_red = (0..SIZE)
            .flat_map(|y| (0..SIZE).map(move |x| (x, y)))
            .map(|(x, y)| i32::from(shiny.pixel(x, y)[0]) - i32::from(plain.pixel(x, y)[0]))
            .max()
            .unwrap();
        let changed = (0..SIZE)
            .flat_map(|y| (0..SIZE).map(move |x| (x, y)))
            .filter(|&(x, y)| shiny.pixel(x, y) != plain.pixel(x, y))
            .count();
        println!("{backend:?}: {gained_red} pixels gained red, max +{max_red}, {changed} changed");
        // A ball is a mirror only near its silhouette, and the neighbour is small, so the reflection
        // is a handful of pixels — but they are strongly red.
        assert!(
            gained_red >= 4 && max_red > 40,
            "{backend:?}: the shiny ball reflects the red one, {gained_red} pixels, +{max_red}"
        );
        // The change stays on the reflector. The red ball is the nearest non-reflector.
        let (rx, ry) = pixel_of(0.68, 0.42);
        assert_eq!(
            plain.pixel(rx, ry),
            shiny.pixel(rx, ry),
            "{backend:?}: the red ball is not a reflector"
        );
        // All of what changed is on the shiny ball. The sky it reflects is the environment's,
        // which it shows with reflections off as well.
        let (bx, by) = pixel_from(
            Vec3::new(0.0, 0.0, 3.0),
            glam::Quat::IDENTITY,
            Vec3::new(-0.7, 0.0, 0.0),
        );
        let stray = (0..SIZE)
            .flat_map(|y| (0..SIZE).map(move |x| (x, y)))
            .filter(|&(x, y)| shiny.pixel(x, y) != plain.pixel(x, y))
            .filter(|&(x, y)| x.abs_diff(bx).pow(2) + y.abs_diff(by).pow(2) > 19 * 19)
            .count();
        assert_eq!(
            stray, 0,
            "{backend:?}: {stray} of the {changed} pixels that changed are off the shiny ball"
        );
        // The sky is not a reflector.
        assert_eq!(
            plain.pixel(2, 2),
            shiny.pixel(2, 2),
            "{backend:?}: the sky is untouched"
        );
    }
}

/// A glowing red ball of radius one standing on a metal floor of `roughness`, seen from three
/// meters away and a meter above the floor through the reflections debug view. The ball itself is
/// too rough to reflect, so the frame holds what the floor reflects and nothing else: the ball
/// where a ray meets it and the sky everywhere else.
fn ball_on_a_floor(
    backend: Backend,
    size: u32,
    roughness: f32,
    f: impl FnOnce(&mut PostFx),
) -> Option<App> {
    let ball = Material {
        base_color: [0.0, 0.0, 0.0, 1.0],
        emissive: [1.5, 0.1, 0.1],
        roughness: 1.0,
        ..Material::default()
    };
    let mut app = scene_in(
        new_app(backend, size)?,
        sphere_mesh(),
        ball,
        Transform::IDENTITY,
        3.0,
        [0.3, -1.0, -0.5],
    );
    let mesh = Some(spawn_mesh(&mut app.registry, &box_mesh()));
    let material = Some(app.registry.spawn((Material {
        base_color: GREY,
        metallic: 1.0,
        roughness,
        ..Material::default()
    },)));
    let floor = Transform {
        translation: [0.0, -1.05, 0.0],
        scale: [6.0, 0.05, 6.0],
        ..Transform::IDENTITY
    };
    app.registry.spawn((floor, MeshInstance { mesh, material }));
    set_fx(&mut app, |fx| {
        fx.reflections.reflections = 1.0;
        fx.reflections.reflection_roughness = 0.9;
        fx.bloom.bloom_intensity = 0.0;
        f(fx);
    });
    set(&mut app, |s| s.debug_view = DebugView::Reflections as u32);
    app.update();
    app.update();
    Some(app)
}

/// How much the reflection buffer moves from one frame to the next, over the pixels that reflect.
fn reflection_change(mut app: App) -> f64 {
    for _ in 0..4 {
        app.update();
    }
    let before = frame(&mut app);
    app.update();
    let after = frame(&mut app);
    let mut total = 0.0f64;
    let mut counted = 0.0f64;
    for y in 0..before.height {
        for x in 0..before.width {
            let (a, b) = (before.pixel(x, y), after.pixel(x, y));
            if luminance(a) < 8 && luminance(b) < 8 {
                continue;
            }
            total += (0..3).map(|c| f64::from(a[c].abs_diff(b[c]))).sum::<f64>();
            counted += 1.0;
        }
    }
    total / counted.max(1.0)
}

#[test]
fn averaging_frames_steadies_a_sampled_reflection() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // A rough metal floor reflects a lobe, one sample per pixel per frame: around the ball's
        // image some samples meet the ball and some pass it. With hardly any of the last frame
        // kept each frame shows a different sample; with most of it kept the frames average into
        // the lobe.
        let change = |temporal: f32| -> Option<f64> {
            let app = ball_on_a_floor(backend, SIZE, 0.5, |fx| {
                fx.reflections.reflection_temporal = temporal
            })?;
            Some(reflection_change(app))
        };
        // Keeping next to nothing of the last frame is one sample per frame; keeping nothing at
        // all is not sampling the lobe, since no frames would ever average it.
        let (Some(still), Some(sampled), Some(averaged)) = (change(0.0), change(0.01), change(0.9))
        else {
            continue;
        };
        println!(
            "{backend:?}: frame-to-frame reflection change {still:.3} with no history, \
             {sampled:.3} sampled, {averaged:.3} averaged"
        );
        assert_eq!(
            still, 0.0,
            "{backend:?}: a reflection with no history to average is the same every frame"
        );
        assert!(
            sampled > 0.3,
            "{backend:?}: one sample per frame is not still, {sampled:.3}"
        );
        assert!(
            averaged * 2.0 < sampled,
            "{backend:?}: averaging the frames steadies it, {averaged:.3} against {sampled:.3}"
        );
    }
}

#[test]
fn a_reflection_of_the_sky_alone_holds_still_however_the_lobe_is_sampled() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // A rough metal wall that fills the frame and faces the eye, under a sky that changes
        // with the direction: every ray comes back past the eye and misses, and what a miss reads
        // is the sky already blurred for the surface's roughness, along the mirror direction. The
        // sample of the lobe has no part in it, so the frames do not differ whether or not they
        // are averaged, once the history has run in: its first frame is filtered over the
        // neighbouring pixels, and that fades by a tenth a frame.
        let change = |temporal: f32| -> Option<f64> {
            let material = Material {
                base_color: GREY,
                metallic: 1.0,
                roughness: 0.5,
                ..Material::default()
            };
            let mut app = scene_in(
                new_app(backend, SIZE)?,
                sphere_mesh(),
                material,
                FACING_WALL,
                3.0,
                [0.3, -0.5, -1.0],
            );
            set_fx(&mut app, |fx| {
                fx.reflections.reflections = 1.0;
                fx.reflections.reflection_roughness = 0.9;
                fx.reflections.reflection_temporal = temporal;
                fx.bloom.bloom_intensity = 0.0;
            });
            set_sky(&mut app, |s| s.atmosphere = 1.0);
            set(&mut app, |s| s.debug_view = DebugView::Reflections as u32);
            for _ in 0..150 {
                app.update();
            }
            Some(reflection_change(app))
        };
        let (Some(still), Some(sampled), Some(averaged)) = (change(0.0), change(0.01), change(0.9))
        else {
            continue;
        };
        println!(
            "{backend:?}: frame-to-frame change of the sky's reflection {still:.3} with no \
             history, {sampled:.3} sampled, {averaged:.3} averaged"
        );
        assert_eq!(
            (still, sampled, averaged),
            (0.0, 0.0, 0.0),
            "{backend:?}: the sky's reflection carries the lobe's noise"
        );
    }
}

#[test]
fn a_lone_mirror_ball_reflects_the_sky_with_or_without_screen_space_reflections() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // A metallic ball alone: the march has nothing to hit, so what the ball reflects is the
        // environment, which the lighting pass gives every surface. The debug view shows what a
        // surface reflects on its own, so nothing here depends on the exposure or on the
        // mirror's other shading.
        let build = |reflections: f32, view: bool| -> Option<App> {
            let app = new_app(backend, SIZE)?;
            let material = Material {
                base_color: [0.9, 0.9, 0.9, 1.0],
                metallic: 1.0,
                roughness: 0.15,
                ..Material::default()
            };
            let mut app = scene_in(
                app,
                sphere_mesh(),
                material,
                Transform::IDENTITY,
                3.0,
                [0.0, 0.0, -1.0],
            );
            set_fx(&mut app, |fx| {
                fx.reflections.reflections = reflections;
                fx.reflections.reflection_roughness = 0.4;
                fx.reflections.reflection_distance = 12.0;
                fx.bloom.bloom_intensity = 0.0;
            });
            set(&mut app, |s| {
                s.debug_view = match view {
                    true => DebugView::Reflections as u32,
                    false => DebugView::Lit as u32,
                }
            });
            app.update();
            app.update();
            Some(app)
        };
        let (Some(mut off), Some(mut on)) = (build(0.0, true), build(1.0, true)) else {
            continue;
        };
        let (without, reflected) = (frame(&mut off), frame(&mut on));
        // Every pixel the ball covers reflects the sky, so it is blue and not black.
        let mut lit = 0;
        let mut blue = 0;
        for y in 0..SIZE {
            for x in 0..SIZE {
                let p = reflected.pixel(x, y);
                if luminance(p) > 20 {
                    lit += 1;
                    if p[2] > p[0] {
                        blue += 1;
                    }
                }
            }
        }
        println!("{backend:?}: {lit} pixels reflect something, {blue} of them sky-blue");
        assert!(
            lit > 200,
            "{backend:?}: the ball reflects where the march misses, {lit} pixels"
        );
        assert!(
            blue * 10 > lit * 9,
            "{backend:?}: what it reflects is the blue sky, {blue} of {lit}"
        );
        // Screen-space reflections find nothing to put in the environment's place, so turning
        // them off changes nothing inside the ball's outline. On the outline itself a ray can
        // pass behind the ball's own edge, which the depth buffer cannot tell from meeting it.
        let rim = |x: u32, y: u32| {
            [(0i32, 1i32), (0, -1), (1, 0), (-1, 0)]
                .iter()
                .any(|&(dx, dy)| {
                    let (nx, ny) = (x as i32 + dx, y as i32 + dy);
                    nx < 0
                        || ny < 0
                        || nx >= SIZE as i32
                        || ny >= SIZE as i32
                        || luminance(reflected.pixel(nx as u32, ny as u32)) <= 20
                })
        };
        let (mut changed, mut inside) = (0, 0);
        for y in 0..SIZE {
            for x in 0..SIZE {
                if without.pixel(x, y) != reflected.pixel(x, y) {
                    changed += 1;
                    inside += usize::from(!rim(x, y));
                }
            }
        }
        println!(
            "{backend:?}: {changed} pixels change with screen-space reflections, {inside} inside"
        );
        assert_eq!(
            inside, 0,
            "{backend:?}: {inside} pixels inside the outline reflect otherwise with screen-space \
             reflections off"
        );
    }
}

/// One metal reflector posed by `pose`, three meters from the camera, shown in the reflections
/// debug view so only what it reflects is in the frame.
fn reflector(
    backend: Backend,
    pose: Transform,
    base_color: [f32; 4],
    f: impl FnOnce(&mut PostFx),
) -> Option<App> {
    let app = new_app(backend, SIZE)?;
    let material = Material {
        base_color,
        metallic: 1.0,
        roughness: 0.15,
        ..Material::default()
    };
    let mut app = scene_in(app, sphere_mesh(), material, pose, 3.0, [0.0, 0.0, -1.0]);
    set_fx(&mut app, |fx| {
        fx.reflections.reflections = 1.0;
        fx.reflections.reflection_roughness = 0.4;
        fx.reflections.reflection_distance = 12.0;
        fx.bloom.bloom_intensity = 0.0;
        f(fx);
    });
    set(&mut app, |s| s.debug_view = DebugView::Reflections as u32);
    app.update();
    app.update();
    Some(app)
}

/// A slab facing the camera that fills the frame: a mirror looking straight back at the eye.
const FACING_WALL: Transform = Transform {
    translation: [0.0, 0.0, -0.05],
    rotation: [0.0, 0.0, 0.0, 1.0],
    scale: [6.0, 6.0, 0.05],
};

const GREY: [f32; 4] = [0.9, 0.9, 0.9, 1.0];

/// A metal floor of `roughness` a meter below the eye, and on it, three meters ahead, a wall that
/// glows red up to half a meter and green above, with `f` applied to the post-process block after
/// reflections are turned on. Neither part of the wall is smooth enough to reflect.
fn floor_and_wall(
    backend: Backend,
    size: u32,
    roughness: f32,
    f: impl FnOnce(&mut PostFx),
) -> Option<App> {
    let mirror = Material {
        base_color: GREY,
        metallic: 1.0,
        roughness,
        ..Material::default()
    };
    let floor = Transform {
        translation: [0.0, -1.05, 0.0],
        scale: [6.0, 0.05, 6.0],
        ..Transform::IDENTITY
    };
    let app = new_app(backend, size)?;
    let mut app = scene_in(app, box_mesh(), mirror, floor, 3.0, [0.3, -1.0, -0.5]);
    let mesh = Some(spawn_mesh(&mut app.registry, &box_mesh()));
    // The wall's two parts, each given as the height of its middle, half its height and what it
    // gives off.
    for (middle, half, emissive) in [
        (-0.75, 0.25, [1.0, 0.0, 0.0]),
        (0.75, 1.25, [0.0, 1.0, 0.0]),
    ] {
        let material = Some(app.registry.spawn((Material {
            base_color: [0.0, 0.0, 0.0, 1.0],
            emissive,
            roughness: 1.0,
            ..Material::default()
        },)));
        let part = Transform {
            translation: [0.0, middle, -0.05],
            scale: [4.0, half, 0.05],
            ..Transform::IDENTITY
        };
        app.registry.spawn((part, MeshInstance { mesh, material }));
    }
    set_shadow_strength(&mut app, 0.0);
    set_fx(&mut app, |fx| {
        fx.reflections.reflections = 1.0;
        fx.bloom.bloom_intensity = 0.0;
        f(fx);
    });
    app.update();
    Some(app)
}

/// The light, in linear values summed over the three channels, of the floor of `floor_and_wall`
/// where it shows the wall at the height of the eye: the middle columns of the row 2 meters under
/// the eye on the wall's plane, written without a tone curve. A ray reflected there travels 1.80
/// meters to the wall.
fn floor_under_the_eye(app: &mut App) -> [f32; 3] {
    set_fx(app, |fx| fx.tone_mapping.tonemap = 2);
    app.update();
    let image = frame(app);
    let row = ((0.5 + 2.0 / 3.0 / (FOV / 2.0).tan() * 0.5) * SIZE as f32) as u32;
    let linear = |c: u8| {
        let v = f32::from(c) / 255.0;
        match v <= 0.04045 {
            true => v / 12.92,
            false => ((v + 0.055) / 1.055).powf(2.4),
        }
    };
    let mut sum = [0.0; 3];
    for y in row - 2..=row + 2 {
        for x in SIZE / 2 - 4..SIZE / 2 + 4 {
            let p = image.pixel(x, y);
            for c in 0..3 {
                sum[c] += linear(p[c]) / 40.0;
            }
        }
    }
    sum
}

/// How far apart two readings of `floor_under_the_eye` are, over the three channels.
fn apart(a: [f32; 3], b: [f32; 3]) -> f32 {
    (0..3).map(|c| (a[c] - b[c]).abs()).sum()
}

#[test]
fn a_reflection_met_at_its_reach_reads_as_the_environment_beside_it() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // The floor under the eye reflects the wall 1.80 meters away. A reach a tenth short of it
        // finds nothing and shows the environment; a reach a tenth past it meets the wall at its
        // very end, and the reflection's confidence is spent there, so it shows nearly the same.
        // Four times the distance meets the wall a quarter of the way along, confidently.
        let at = |reach: f32| -> Option<[f32; 3]> {
            let mut app = floor_and_wall(backend, SIZE, 0.0, |fx| {
                fx.reflections.reflection_distance = reach
            })?;
            Some(floor_under_the_eye(&mut app))
        };
        let travel = 0.5 * 13.0f32.sqrt();
        let (Some(missed), Some(at_reach), Some(near)) =
            (at(travel * 0.9), at(travel * 1.1), at(travel * 4.0))
        else {
            continue;
        };
        let (edge, confident) = (apart(at_reach, missed), apart(near, missed));
        println!(
            "{backend:?}: missed {missed:?}, met at the reach {at_reach:?}, met near {near:?}: \
             {edge:.3} and {confident:.3} from the environment"
        );
        assert!(
            confident > 0.3,
            "{backend:?}: a confident reflection of the wall differs from the environment, {confident:.3}"
        );
        assert!(
            edge * 4.0 < confident,
            "{backend:?}: a reflection met at its reach steps away from the environment beside it \
             by {edge:.3}, where a confident one differs by {confident:.3}"
        );
    }
}

#[test]
fn a_reflection_fades_out_towards_the_roughness_limit_without_a_step() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // The limit is 0.3: a floor just under it and one just over it show nearly the same, and
        // one well under it the wall's reflection in full.
        let at = |roughness: f32| -> Option<[f32; 3]> {
            let mut app = floor_and_wall(backend, SIZE, roughness, |fx| {
                fx.reflections.reflection_roughness = 0.3
            })?;
            Some(floor_under_the_eye(&mut app))
        };
        let (Some(smooth), Some(under), Some(over)) = (at(0.1), at(0.29), at(0.31)) else {
            continue;
        };
        let (step, whole) = (apart(under, over), apart(smooth, over));
        println!(
            "{backend:?}: roughness 0.1 {smooth:?}, 0.29 {under:?}, 0.31 {over:?}: {step:.3} across \
             the limit of {whole:.3} in all"
        );
        assert!(
            whole > 0.3,
            "{backend:?}: a smooth floor reflects the wall, {whole:.3}"
        );
        assert!(
            step * 4.0 < whole,
            "{backend:?}: the reflection steps by {step:.3} across the limit, of {whole:.3} in all"
        );
    }
}

#[test]
fn an_unlit_surface_takes_no_screen_space_reflection() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // A mirror-smooth floor before a glowing wall, with the roughness limit at its most: lit,
        // the floor shows the wall; unlit, it shows its own colour with reflections on or off.
        let at = |shading: u32, reflections: f32| -> Option<[f32; 3]> {
            let mut app = floor_and_wall(backend, SIZE, 0.0, |fx| {
                fx.reflections.reflection_roughness = 1.0;
                fx.reflections.reflections = reflections;
            })?;
            let mut floor = None;
            app.registry
                .query::<(luna_ecs::Entity, &Material)>()
                .for_each(&mut app.registry, |(e, m)| {
                    if m.metallic == 1.0 {
                        floor = Some(e);
                    }
                });
            app.registry.get_mut::<Material>(floor?).unwrap().shading = shading;
            app.update();
            Some(floor_under_the_eye(&mut app))
        };
        let (Some(lit_on), Some(lit_off), Some(unlit_on), Some(unlit_off)) = (
            at(Material::LIT, 1.0),
            at(Material::LIT, 0.0),
            at(Material::UNLIT, 1.0),
            at(Material::UNLIT, 0.0),
        ) else {
            continue;
        };
        println!(
            "{backend:?}: lit {lit_on:?} with reflections and {lit_off:?} without; unlit \
             {unlit_on:?} and {unlit_off:?}"
        );
        assert!(
            apart(lit_on, lit_off) > 0.3,
            "{backend:?}: the lit floor reflects the wall, {lit_on:?} against {lit_off:?}"
        );
        assert!(
            apart(unlit_on, unlit_off) < 0.005,
            "{backend:?}: the unlit floor reflects nothing, {unlit_on:?} against {unlit_off:?}"
        );
    }
}

#[test]
fn a_reflection_shows_a_surface_where_the_mirror_ray_meets_it() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // A mirror floor a meter below the eye, and on it, three meters ahead, a wall that glows
        // red up to half a meter and green above. The floor shows the wall upside down, so the
        // line between the two colours lies in the reflection where its mirror image is: a meter
        // and a half below the eye, on one row of the frame. A ray taken to have met the wall
        // anywhere but where it meets it reads the wall at another height, and the line moves.
        let Some(mut app) = floor_and_wall(backend, WALL_SIZE, 0.0, |_| {}) else {
            continue;
        };
        set(&mut app, |s| s.debug_view = DebugView::Reflections as u32);
        app.update();
        let image = frame(&mut app);
        // The row a point of the wall's plane at height `y` shows on.
        let row = |y: f32| (0.5 - y / 3.0 / (FOV / 2.0).tan() * 0.5) * WALL_SIZE as f32;
        let (foot, line) = (row(-1.0), row(-1.5));
        // Down each column of the middle of the frame, from just under the wall's foot: the first
        // row whose reflection is the green part.
        let found: Vec<u32> = (WALL_SIZE / 2 - 40..WALL_SIZE / 2 + 40)
            .map(|x| {
                (foot as u32 + 3..WALL_SIZE)
                    .find(|&y| {
                        let p = image.pixel(x, y);
                        p[1] > 40 && p[1] > p[0]
                    })
                    .unwrap_or(WALL_SIZE)
            })
            .collect();
        let (first, last) = (*found.iter().min().unwrap(), *found.iter().max().unwrap());
        println!(
            "{backend:?}: the wall's foot is on row {foot:.1} and the line's image on {line:.1}; \
             the reflection turns green between rows {first} and {last}"
        );
        // A row of the floor here is two and a half centimeters of the wall's height.
        assert!(
            first as f32 >= line - 2.0 && last as f32 <= line + 2.0,
            "{backend:?}: the line shows on rows {first} to {last}, and its image is on {line:.1}"
        );
    }
}

#[test]
fn a_reflection_shows_nothing_of_a_ball_the_mirror_ray_passes_behind() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // A mirror floor under a ball. Beside the ball's image, the floor's mirror rays pass
        // behind the ball as the eye sees it and miss it. The depth buffer says only that they
        // went behind something, so a ray taken to have met whatever it went behind paints the
        // ball's edge along its whole way past it.
        let Some(mut app) = ball_on_a_floor(backend, WALL_SIZE, 0.05, |fx| {
            fx.reflections.reflection_temporal = 0.0
        }) else {
            continue;
        };
        let image = frame(&mut app);
        // How near the ball's middle the mirror ray of the floor under a pixel passes, with the
        // eye three meters from the ball and the floor a meter under both. None for a pixel that
        // shows no floor.
        let passes = |x: u32, y: u32| -> Option<f32> {
            let tan = (FOV / 2.0).tan();
            let to = |i: u32| ((i as f32 + 0.5) / WALL_SIZE as f32 * 2.0 - 1.0) * tan;
            let d = [to(x), -to(y), -1.0];
            if d[1] >= 0.0 {
                return None;
            }
            let t = -1.0 / d[1];
            let from = [d[0] * t, -1.0, 3.0 + d[2] * t];
            let ray = [d[0], -d[1], d[2]];
            let dot = |a: [f32; 3], b: [f32; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
            let along = (-dot(from, ray) / dot(ray, ray)).max(0.0);
            let nearest = [0, 1, 2].map(|i| from[i] + ray[i] * along);
            Some(dot(nearest, nearest).sqrt())
        };
        let (mut shown, mut stray) = (0, 0);
        for y in 0..WALL_SIZE {
            for x in 0..WALL_SIZE {
                let p = image.pixel(x, y);
                let Some(distance) = passes(x, y) else {
                    continue;
                };
                if p[0] > p[2].saturating_add(40) {
                    shown += 1;
                    // The ball's radius is one.
                    stray += usize::from(distance > 1.1);
                }
            }
        }
        println!(
            "{backend:?}: {shown} pixels of the floor show the ball, {stray} of them where the \
             ray passes it by more than a tenth of its radius"
        );
        assert!(
            shown > 500,
            "{backend:?}: the floor shows the ball, {shown}"
        );
        assert_eq!(
            stray, 0,
            "{backend:?}: the ball shows where no ray meets it"
        );
    }
}

#[test]
fn a_reflection_keeps_its_history_under_a_camera_moving_any_way() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // How many of the ball's pixels lose a quarter of their reflection to the history while
        // the camera drifts by `step` a frame: the history of a pixel is where its surface was,
        // and a fetch from anywhere else brings in the empty sky beside the ball.
        let darkened = |step: [f32; 2]| -> Option<usize> {
            let mut frames = vec![];
            for temporal in [0.0, 0.9] {
                let mut app = reflector(backend, Transform::IDENTITY, GREY, |fx| {
                    fx.reflections.reflection_temporal = temporal
                })?;
                let camera = camera_of(&mut app);
                for i in 1..=8 {
                    let at = [step[0] * i as f32, step[1] * i as f32, 3.0];
                    app.registry
                        .get_mut::<Transform>(camera)
                        .unwrap()
                        .translation = at;
                    app.update();
                }
                frames.push(frame(&mut app));
            }
            let pixels = (0..SIZE).flat_map(|y| (0..SIZE).map(move |x| (x, y)));
            Some(
                pixels
                    .filter(|&(x, y)| {
                        let plain = luminance(frames[0].pixel(x, y));
                        plain > 60 && luminance(frames[1].pixel(x, y)) * 4 < plain * 3
                    })
                    .count(),
            )
        };
        let (Some(sideways), Some(up), Some(diagonal)) = (
            darkened([0.06, 0.0]),
            darkened([0.0, 0.06]),
            darkened([0.045, 0.045]),
        ) else {
            continue;
        };
        println!("{backend:?}: pixels darkened: {sideways} sideways, {up} up, {diagonal} diagonal");
        // A few pixels at the ball's leading edge were not on the ball a frame ago.
        assert!(
            sideways <= 20 && up <= 20 && diagonal <= 20,
            "{backend:?}: the history follows the surface: {sideways} sideways, {up} up, \
             {diagonal} diagonal"
        );
    }
}

/// The ball of `ball_on_a_floor`.
fn ball_of(app: &mut App) -> luna_ecs::Entity {
    let mut balls = vec![];
    app.registry
        .query::<(luna_ecs::Entity, &MeshInstance, &Transform)>()
        .for_each(&mut app.registry, |(e, _, t)| {
            if t.scale == [1.0; 3] {
                balls.push(e)
            }
        });
    balls[0]
}

#[test]
fn a_reflection_leaves_no_trail_behind_a_reflected_object_that_moves() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // A still mirror floor and a ball rolling across it. The floor does not move, so each of
        // its pixels keeps its place in the history, and what the history holds there is the
        // ball's image from a frame ago: the frame itself has to say that image is gone.
        let rolled = |temporal: f32| -> Option<Image> {
            let mut app = ball_on_a_floor(backend, WALL_SIZE, 0.05, |fx| {
                fx.reflections.reflection_temporal = temporal
            })?;
            let ball = ball_of(&mut app);
            let mut x = -1.2;
            for _ in 0..6 {
                x += 0.3;
                app.registry.get_mut::<Transform>(ball).unwrap().translation = [x, 0.0, 0.0];
                app.update();
            }
            Some(frame(&mut app))
        };
        let (Some(plain), Some(averaged)) = (rolled(0.0), rolled(0.9)) else {
            continue;
        };
        // The ball's image as the frame with no history shows it, and the pixels outside it that
        // the averaged frame still paints red.
        let pixels = || (0..WALL_SIZE).flat_map(|y| (0..WALL_SIZE).map(move |x| (x, y)));
        let image = pixels()
            .filter(|&(x, y)| plain.pixel(x, y)[0] > plain.pixel(x, y)[2].saturating_add(40))
            .count();
        let trail = pixels()
            .filter(|&(x, y)| averaged.pixel(x, y)[0] > plain.pixel(x, y)[0].saturating_add(40))
            .count();
        println!("{backend:?}: the ball's image covers {image} pixels, its trail {trail}");
        assert!(
            image > 500,
            "{backend:?}: the floor shows the ball, {image}"
        );
        assert!(
            trail * 10 < image,
            "{backend:?}: {trail} pixels of trail behind an image of {image}"
        );
    }
}

/// How much a reflection buffer changes from one pixel to the next along its rows: its grain.
fn grain(image: &Image) -> f64 {
    let mut total = 0.0f64;
    for y in 0..image.height {
        for x in 1..image.width {
            let (a, b) = (image.pixel(x - 1, y), image.pixel(x, y));
            total += (0..3).map(|c| f64::from(a[c].abs_diff(b[c]))).sum::<f64>();
        }
    }
    total / f64::from(image.width * image.height)
}

#[test]
fn a_reflection_keeps_averaging_while_the_camera_crosses_ten_pixels_a_frame() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // A rough floor under a camera that slides a tenth of a meter a frame, which is ten
        // pixels of the floor here: an ordinary pan. The floor's pixels know where they were, so
        // the frames still average, and the reflection is far less grainy than one sample is.
        let panned = |temporal: f32| -> Option<f64> {
            let mut app = ball_on_a_floor(backend, EDGE_SIZE, 0.5, |fx| {
                fx.reflections.reflection_temporal = temporal
            })?;
            let camera = camera_of(&mut app);
            let mut x = -0.5;
            for _ in 0..10 {
                x += 0.1;
                app.registry
                    .get_mut::<Transform>(camera)
                    .unwrap()
                    .translation = [x, 0.0, 3.0];
                app.update();
            }
            Some(grain(&frame(&mut app)))
        };
        let (Some(sampled), Some(averaged)) = (panned(0.01), panned(0.9)) else {
            continue;
        };
        println!("{backend:?}: panning, grain {sampled:.2} sampled and {averaged:.2} averaged");
        assert!(
            averaged * 2.0 < sampled,
            "{backend:?}: the pan loses the average, {averaged:.2} against {sampled:.2}"
        );
    }
}

#[test]
fn a_reflection_with_no_history_to_lean_on_is_not_left_at_one_sample_of_grain() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // A rough floor in the first frame that reflects at all: there is no history yet, which
        // is what a pixel that has just come into view finds as well. `frames` more frames then
        // average, or do not when next to nothing of the history is kept.
        let grain_after = |temporal: f32, frames: u32| -> Option<f64> {
            let mut app = ball_on_a_floor(backend, WALL_SIZE, 0.5, |fx| {
                fx.reflections.reflections = 0.0;
                fx.reflections.reflection_temporal = temporal;
            })?;
            set_fx(&mut app, |fx| fx.reflections.reflections = 1.0);
            for _ in 0..=frames {
                app.update();
            }
            Some(grain(&frame(&mut app)))
        };
        let (Some(first), Some(one_sample), Some(settled)) = (
            grain_after(0.9, 0),
            grain_after(0.01, 12),
            grain_after(0.9, 12),
        ) else {
            continue;
        };
        println!(
            "{backend:?}: grain {first:.2} in the first frame, {one_sample:.2} with one sample \
             a frame, {settled:.2} once the frames have averaged"
        );
        assert!(
            first * 1.5 < one_sample,
            "{backend:?}: the first frame is one sample of grain, {first:.2} against {one_sample:.2}"
        );
    }
}

#[test]
fn a_reflection_that_comes_in_from_outside_the_frame_is_not_darkened_by_its_missing_history() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        let Some(mut app) = reflector(backend, FACING_WALL, GREY, |fx| {
            fx.reflections.reflection_temporal = 0.9
        }) else {
            continue;
        };
        // The camera slides right, so the wall comes in at the right edge.
        let camera = camera_of(&mut app);
        for i in 1..=8 {
            app.registry
                .get_mut::<Transform>(camera)
                .unwrap()
                .translation = [0.1 * i as f32, 0.0, 3.0];
            app.update();
        }
        let image = frame(&mut app);
        let column = |x: u32| -> u32 { (30..66).map(|y| luminance(image.pixel(x, y))).sum() };
        let (edge, inside) = (column(SIZE - 1), column(SIZE - 9));
        println!("{backend:?}: the edge column {edge}, eight pixels in {inside}");
        assert!(inside > 36 * 30, "{backend:?}: the wall reflects, {inside}");
        assert!(
            edge * 20 >= inside * 19,
            "{backend:?}: the edge reflects like the rest: {edge} against {inside}"
        );
    }
}

#[test]
fn a_mirror_facing_the_eye_reflects_what_is_behind_the_eye_and_not_itself() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // A red mirror: its rays come straight back past the eye, where nothing is on screen.
        // Followed behind the eye, they would project back onto the wall and find it red. What
        // it reflects is then what it reflects with screen-space reflections off: the sky, in the
        // mirror's red.
        let red = [0.9, 0.05, 0.05, 1.0];
        let (Some(mut app), Some(mut sky)) = (
            reflector(backend, FACING_WALL, red, |_| {}),
            reflector(backend, FACING_WALL, red, |fx| {
                fx.reflections.reflections = 0.0
            }),
        ) else {
            continue;
        };
        let (image, sky) = (frame(&mut app), frame(&mut sky));
        let middle = (SIZE / 2 - 16..SIZE / 2 + 16)
            .flat_map(|y| (SIZE / 2 - 16..SIZE / 2 + 16).map(move |x| (x, y)));
        let (mut itself, mut lit) = (0, 0);
        for (x, y) in middle {
            let p = image.pixel(x, y);
            lit += (luminance(p) > 20) as u32;
            itself += (luminance(p).abs_diff(luminance(sky.pixel(x, y))) > 6) as u32;
        }
        println!(
            "{backend:?}: {lit} pixels reflect something, {itself} of them other than the sky"
        );
        assert!(lit > 500, "{backend:?}: the mirror reflects the sky, {lit}");
        assert_eq!(itself, 0, "{backend:?}: and never itself, {itself} pixels");
    }
}

#[test]
fn a_reflection_ignores_what_only_stands_between_the_ray_and_the_eye() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // A mirror wall along the left, its rays running away from the eye, and a small glowing
        // red ball close to the eye: on screen the rays pass behind it, in the world they are
        // meters away from it, and its true image in the wall is far outside the frame.
        let wall = Transform {
            translation: [-1.02, 0.0, 0.0],
            scale: [0.02, 6.0, 6.0],
            ..Transform::IDENTITY
        };
        let Some(mut app) = reflector(backend, wall, GREY, |fx| {
            fx.reflections.reflection_distance = 8.0
        }) else {
            continue;
        };
        let mut mirror = None;
        app.registry
            .query::<&MeshInstance>()
            .for_each(&mut app.registry, |m| mirror = Some(*m));
        let glow = app.registry.spawn((Material {
            emissive: [20.0, 0.0, 0.0],
            roughness: 0.9,
            ..Material::default()
        },));
        app.registry.spawn((
            Transform {
                translation: [-0.15, 0.0, 2.2],
                scale: [0.1; 3],
                ..Transform::IDENTITY
            },
            MeshInstance {
                material: Some(glow),
                ..mirror.unwrap()
            },
        ));
        app.update();
        app.update();
        let image = frame(&mut app);
        // The part of the wall at least as far from the eye as the ball is from the wall: nearer
        // than that a ray is still within arm's reach of the ball when it passes behind it, and
        // a depth buffer cannot tell how thick the ball is.
        let pixels = (0..SIZE).flat_map(|y| (20..33).map(move |x| (x, y)));
        let (mut red, mut lit) = (0, 0);
        for (x, y) in pixels {
            let p = image.pixel(x, y);
            lit += (luminance(p) > 20) as u32;
            red += (p[0] > 60 && p[0] / 2 > p[2]) as u32;
        }
        println!("{backend:?}: {lit} pixels reflect something, {red} of them the red ball");
        assert!(lit > 200, "{backend:?}: the wall reflects, {lit}");
        assert_eq!(red, 0, "{backend:?}: the ball is in no reflection, {red}");
    }
}

#[test]
fn a_reflection_switched_back_on_does_not_bring_back_the_frame_it_was_switched_off_in() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        let Some(mut app) = reflector(backend, Transform::IDENTITY, GREY, |fx| {
            fx.reflections.reflection_temporal = 0.9
        }) else {
            continue;
        };
        for _ in 0..4 {
            app.update();
        }
        // Off, and the ball moves away while nothing is being averaged.
        set_fx(&mut app, |fx| fx.reflections.reflections = 0.0);
        let mut instances = vec![];
        app.registry
            .query::<(luna_ecs::Entity, &MeshInstance)>()
            .for_each(&mut app.registry, |(e, _)| instances.push(e));
        app.registry
            .get_mut::<Transform>(instances[0])
            .unwrap()
            .translation = [-1.5, 0.0, 0.0];
        app.update();
        app.update();
        set_fx(&mut app, |fx| fx.reflections.reflections = 1.0);
        app.update();
        // Where the ball used to be is sky now, and the sky reflects nothing.
        let old_place = frame(&mut app).pixel(SIZE / 2 + 6, SIZE / 2);
        println!("{backend:?}: where the ball was {old_place:?}");
        assert!(
            luminance(old_place) < 12,
            "{backend:?}: the old reflection is gone, {old_place:?}"
        );
    }
}

/// A red and a blue see-through ball on the camera's axis, each given as (z, radius), with the
/// camera at z = 4 and the sun alone lighting them. `None` when the backend has no device here.
/// A square two metres across in the XY plane with one face, towards +Z.
fn sheet_mesh() -> VgMesh {
    builder::build(&builder::SourceMesh {
        positions: vec![
            [-1.0, -1.0, 0.0],
            [1.0, -1.0, 0.0],
            [1.0, 1.0, 0.0],
            [-1.0, 1.0, 0.0],
        ],
        normals: vec![[0.0, 0.0, 1.0]; 4],
        uvs: vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]],
        indices: vec![0, 1, 2, 0, 2, 3],
        materials: vec![],
    })
}

#[test]
fn a_mirrors_reflection_is_dimmed_by_the_dark_glass_in_front_of_it() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // A mirror ball, and between it and the eye a black pane that lets a tenth through. What
        // the reflection of the environment adds to the middle of the ball, against a ball with
        // no indirect light to reflect, has to come through the pane as the ball itself does: a
        // tenth of it. The frame is written without a tone curve and two stops down, so a pixel
        // decodes to the light it stands for.
        let middle = |lit: bool, pane: bool| -> Option<f32> {
            let mirror = Material {
                base_color: [0.9, 0.9, 0.9, 1.0],
                metallic: 1.0,
                roughness: 0.05,
                ..Material::default()
            };
            let mut app = scene_in(
                new_app(backend, SIZE)?,
                sphere_mesh(),
                mirror,
                Transform::IDENTITY,
                3.0,
                [0.0, 0.0, -1.0],
            );
            if pane {
                let mesh = spawn_mesh(&mut app.registry, &sheet_mesh());
                let material = app.registry.spawn((Material {
                    base_color: [0.0, 0.0, 0.0, 0.9],
                    blend: Material::BLEND,
                    shading: Material::UNLIT,
                    ..Material::default()
                },));
                app.registry.spawn((
                    Transform::from_translation([0.0, 0.0, 2.0]),
                    MeshInstance {
                        mesh: Some(mesh),
                        material: Some(material),
                    },
                ));
            }
            set_fx(&mut app, |fx| {
                fx.reflections.reflections = 1.0;
                fx.reflections.reflection_roughness = 0.4;
                fx.bloom.bloom_intensity = 0.0;
                fx.tone_mapping.tonemap = 2;
                fx.exposure.exposure = -2.0;
            });
            if !lit {
                black_sky(&mut app);
            }
            app.update();
            app.update();
            let image = frame(&mut app);
            let patch = (SIZE / 2 - 4..SIZE / 2 + 4)
                .flat_map(|y| (SIZE / 2 - 4..SIZE / 2 + 4).map(move |x| (x, y)));
            let light = patch
                .map(|(x, y)| {
                    let c = f32::from(image.pixel(x, y)[1]) / 255.0;
                    match c <= 0.04045 {
                        true => c / 12.92,
                        false => ((c + 0.055) / 1.055).powf(2.4),
                    }
                })
                .sum::<f32>();
            Some(light / 64.0)
        };
        let (Some(bare_off), Some(bare_on), Some(pane_off), Some(pane_on)) = (
            middle(false, false),
            middle(true, false),
            middle(false, true),
            middle(true, true),
        ) else {
            continue;
        };
        let (bare, through) = (bare_on - bare_off, pane_on - pane_off);
        println!(
            "{backend:?}: the reflection adds {bare:.4} to the bare mirror ({bare_off:.4} to \
             {bare_on:.4}) and {through:.4} through the pane ({pane_off:.4} to {pane_on:.4})"
        );
        assert!(
            bare > 0.03 && bare_on < 0.95,
            "{backend:?}: the mirror reflects, inside the range the frame holds: {bare_off} to \
             {bare_on}"
        );
        assert!(
            through > 0.05 * bare && through < 0.2 * bare,
            "{backend:?}: the pane lets a tenth of the reflection through, {through} of {bare}"
        );
    }
}

fn red_and_blue_glass(backend: Backend, red: (f32, f32), blue: (f32, f32)) -> Option<App> {
    let glass = |r: f32, b: f32| Material {
        base_color: [r, 0.0, b, 0.8],
        blend: Material::BLEND,
        roughness: 1.0,
        ..Material::default()
    };
    let ball = |(z, radius): (f32, f32)| Transform {
        translation: [0.0, 0.0, z],
        rotation: [0.0, 0.0, 0.0, 1.0],
        scale: [radius; 3],
    };
    let mut app = scene_in(
        new_app(backend, SIZE)?,
        sphere_mesh(),
        glass(0.9, 0.0),
        ball(red),
        4.0,
        [0.0, 0.0, -1.0],
    );
    let mesh = spawn_mesh(&mut app.registry, &sphere_mesh());
    let material = app.registry.spawn((glass(0.0, 0.9),));
    app.registry.spawn((
        ball(blue),
        MeshInstance {
            mesh: Some(mesh),
            material: Some(material),
        },
    ));
    set_fx(&mut app, |fx| {
        fx.bloom.bloom_intensity = 0.0;
    });
    black_sky(&mut app);
    app.update();
    app.update();
    Some(app)
}

#[test]
fn the_nearer_transparent_surface_blends_over_the_farther_one() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // Balls of radius 2 and 1.2 whose centres are a metre apart, so the smaller one sits
        // mostly inside the larger and pokes out of it by two tenths: towards the camera in one
        // arrangement, away from it in the other. The last surface on the middle ray is the front
        // of whichever pokes out towards the camera, and only the depth of each triangle says
        // which that is: the middles of the balls and of their pieces are all inside the big one.
        let (Some(mut blue_near), Some(mut blue_far)) = (
            red_and_blue_glass(backend, (-0.5, 2.0), (0.5, 1.2)),
            red_and_blue_glass(backend, (0.5, 2.0), (-0.5, 1.2)),
        ) else {
            continue;
        };
        // With occlusion culling and without: the gather walks the clusters of two cull passes in
        // the one frame and of one in the other.
        for occlusion in [true, false] {
            for app in [&mut blue_near, &mut blue_far] {
                set(app, |s| s.occlusion = occlusion);
                app.update();
                app.update();
            }
            let near = center(&frame(&mut blue_near));
            let far = center(&frame(&mut blue_far));
            println!("{backend:?}, occlusion {occlusion}: blue near {near:?}, blue far {far:?}");
            assert!(
                i32::from(near[2]) > i32::from(far[2]) + 12 && near[2] > near[0],
                "{backend:?}: blue dominates when it is in front, {near:?} against {far:?}"
            );
            assert!(
                i32::from(far[0]) > i32::from(near[0]) + 12 && far[0] > far[2],
                "{backend:?}: red dominates when blue is behind, {far:?} against {near:?}"
            );
        }
    }
}

#[test]
fn surfaces_in_different_slices_blend_back_to_front() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        let build = |blue_z: f32, red_z: f32| -> Option<App> {
            let app = new_app(backend, SIZE)?;
            let blue = Material {
                base_color: [0.0, 0.0, 0.9, 0.8],
                blend: Material::BLEND,
                roughness: 1.0,
                ..Material::default()
            };
            let red = Material {
                base_color: [0.9, 0.0, 0.0, 0.8],
                blend: Material::BLEND,
                roughness: 1.0,
                ..Material::default()
            };
            let mut app = scene_in(
                app,
                sphere_mesh(),
                red,
                Transform {
                    translation: [0.0, 0.0, red_z],
                    rotation: [0.0, 0.0, 0.0, 1.0],
                    scale: [1.0, 1.0, 1.0],
                },
                4.0,
                [0.0, 0.0, -1.0],
            );
            let mesh = spawn_mesh(&mut app.registry, &sphere_mesh());
            let material = app.registry.spawn((blue,));
            app.registry.spawn((
                Transform {
                    translation: [0.0, 0.0, blue_z],
                    rotation: [0.0, 0.0, 0.0, 1.0],
                    scale: [0.45, 0.45, 0.45],
                },
                MeshInstance {
                    mesh: Some(mesh),
                    material: Some(material),
                },
            ));
            set_fx(&mut app, |fx| {
                fx.bloom.bloom_intensity = 0.0;
            });
            black_sky(&mut app);
            app.update();
            app.update();
            Some(app)
        };
        // Three meters and six meters from a camera at four: thousands of depth slices apart, and
        // the camera sits outside both balls.
        let (Some(mut blue_near), Some(mut blue_far)) = (build(1.0, -2.0), build(-2.0, 1.0)) else {
            continue;
        };
        let near = frame(&mut blue_near).pixel(SIZE / 2, SIZE / 2);
        let far = frame(&mut blue_far).pixel(SIZE / 2, SIZE / 2);
        println!("{backend:?}: blue near {near:?}, blue far {far:?}");
        assert!(
            i32::from(near[2]) > i32::from(far[2]) + 12,
            "{backend:?}: blue dominates when it is in front, {near:?} against {far:?}"
        );
        assert!(
            i32::from(far[0]) > i32::from(near[0]) + 12,
            "{backend:?}: red dominates when blue is behind, {far:?} against {near:?}"
        );
    }
}

#[test]
fn a_see_through_surface_takes_no_ambient_occlusion_from_the_opaque_geometry_behind_it() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // A glass bowl with an opaque ball resting in it. The occlusion is the opaque surfaces'
        // own, found in a depth that holds the ball and not the glass: taken through the glass,
        // it would darken the bowl by what lies behind it. Nothing else is near the ball, so
        // nothing in the frame darkens.
        let build = |strength: f32| -> Option<App> {
            let ball = Material {
                base_color: [0.85, 0.85, 0.85, 1.0],
                roughness: 0.8,
                ..Material::default()
            };
            let mut app = scene_in(
                new_app(backend, SIZE)?,
                sphere_mesh(),
                ball,
                Transform::IDENTITY,
                3.0,
                [0.0, 0.0, -1.0],
            );
            let bowl = spawn_mesh(&mut app.registry, &sphere_mesh());
            let mut first = None;
            app.registry
                .query::<&MeshInstance>()
                .for_each(&mut app.registry, |m| first = Some(*m));
            let mut instance = first.unwrap();
            instance.mesh = Some(bowl);
            let glass = Material {
                base_color: [0.85, 0.85, 0.85, 0.6],
                blend: Material::BLEND,
                roughness: 0.8,
                shading: Material::LIT,
                ..Material::default()
            };
            instance.material = Some(app.registry.spawn((glass,)));
            app.registry.spawn((
                Transform {
                    translation: [0.0, -1.05, 0.0],
                    rotation: [0.0, 0.0, 0.0, 1.0],
                    scale: [4.0, 0.55, 4.0],
                },
                instance,
            ));
            set_shadow_strength(&mut app, 0.0);
            set_fx(&mut app, |fx| {
                fx.ambient_occlusion.ambient_occlusion = strength;
                fx.ambient_occlusion.ao_radius = 1.2;
                fx.bloom.bloom_intensity = 0.0;
            });
            app.update();
            app.update();
            Some(app)
        };
        let (Some(mut off), Some(mut on)) = (build(0.0), build(1.0)) else {
            continue;
        };
        let (without, with) = (frame(&mut off), frame(&mut on));
        let darker = (0..SIZE)
            .flat_map(|y| (0..SIZE).map(move |x| (x, y)))
            .filter(|&(x, y)| luminance(with.pixel(x, y)) + 4 < luminance(without.pixel(x, y)))
            .count();
        println!("{backend:?}: occlusion darkens {darker} pixels of the bowl");
        // The ball's own outline may graze itself in a pixel or two.
        assert!(
            darker <= 3,
            "{backend:?}: the glass takes no occlusion from the ball in it, {darker} pixels"
        );
    }
}

#[test]
fn a_transmitting_surface_shows_the_sun_that_reached_its_far_side() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // A lit surface only shades the side facing the light; a transmitting one also shows what
        // came through from the far side, which is the difference between a wall and a lampshade.
        // So the two differ with the sun behind the ball, and not with the sun behind the camera,
        // however the surface blends: a cutout leaf transmits as glass does.
        let centre = |blend: u32, shading: u32, light: [f32; 3]| {
            let material = Material {
                // Dark, so what comes through is the difference rather than a bright value that
                // has already run out of range.
                base_color: [0.2, 0.2, 0.2, 0.95],
                blend,
                roughness: 0.8,
                shading,
                ..Material::default()
            };
            let mut app = scene_in(
                new_app(backend, SIZE)?,
                sphere_mesh(),
                material,
                Transform::IDENTITY,
                4.0,
                light,
            );
            // No shadows: a ball is two layers to the sun, and its far half would shade the near
            // one. This is about what one layer lets through.
            set_shadow_strength(&mut app, 0.0);
            set_fx(&mut app, |fx| {
                fx.bloom.bloom_intensity = 0.0;
            });
            app.update();
            app.update();
            let frame = frame(&mut app);
            let (x, y) = pixel_of(0.5, 0.5);
            Some(luminance(frame.pixel(x, y)))
        };
        // The camera looks down -Z, so a sun travelling along +Z shines at it through the ball.
        let (behind, front) = ([0.0, 0.0, 1.0], [0.0, 0.0, -1.0]);
        let (lit, through) = (Material::LIT, Material::TRANSMITTING);
        for (name, blend) in [
            ("blended", Material::BLEND),
            ("cutout", Material::CUTOUT),
            ("opaque", Material::OPAQUE),
        ] {
            let (Some(lit), Some(through), Some(lit_front), Some(through_front)) = (
                centre(blend, lit, behind),
                centre(blend, through, behind),
                centre(blend, lit, front),
                centre(blend, through, front),
            ) else {
                continue;
            };
            println!(
                "{backend:?}, {name}: sun behind the ball, lit {lit}, transmitting {through}; sun \
                 behind the camera, lit {lit_front}, transmitting {through_front}"
            );
            assert!(
                through > lit + 20,
                "{backend:?}, {name}: the sun does not reach the far side, {through} against {lit}"
            );
            assert_eq!(
                through_front, lit_front,
                "{backend:?}, {name}: light that fell on the near side is not counted again as \
                 coming through"
            );
        }
    }
}

/// The middle of a transmitting ball that lets next to nothing of the sky through, under `light`
/// alone: no ambient and no shadows, so the pixel is what that one light does to one layer.
fn transmitting_ball(
    backend: Backend,
    blend: u32,
    shading: u32,
    sun: [f32; 3],
    light: impl FnOnce(&mut App),
) -> Option<[u8; 4]> {
    let material = Material {
        base_color: [0.5, 0.5, 0.5, 0.999],
        blend,
        roughness: 0.8,
        shading,
        ..Material::default()
    };
    let mut app = scene_in(
        new_app(backend, SIZE)?,
        sphere_mesh(),
        material,
        Transform::IDENTITY,
        4.0,
        sun,
    );
    light(&mut app);
    set_shadow_strength(&mut app, 0.0);
    set_fx(&mut app, |fx| {
        fx.bloom.bloom_intensity = 0.0;
    });
    black_sky(&mut app);
    app.update();
    app.update();
    Some(center(&frame(&mut app)))
}

#[test]
fn a_backlit_transmitting_surface_is_no_brighter_than_the_same_surface_lit_from_the_front() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // What comes through a surface is at most what fell on its far side, spread as the lit
        // side spreads it; the lit side also has its highlight. So the same sun straight behind
        // the surface cannot make it brighter than straight in front of it.
        let (Some(backlit), Some(front)) = (
            transmitting_ball(
                backend,
                Material::BLEND,
                Material::TRANSMITTING,
                [0.0, 0.0, 1.0],
                |_| {},
            ),
            transmitting_ball(
                backend,
                Material::BLEND,
                Material::TRANSMITTING,
                [0.0, 0.0, -1.0],
                |_| {},
            ),
        ) else {
            continue;
        };
        println!("{backend:?}: the sun behind the surface {backlit:?}, in front of it {front:?}");
        assert!(
            luminance(backlit) > 30,
            "{backend:?}: the sun comes through, {backlit:?}"
        );
        assert!(
            luminance(backlit) <= luminance(front) + 3,
            "{backend:?}: more comes through than fell on it, {backlit:?} against {front:?}"
        );
    }
}

#[test]
fn a_lamp_behind_a_transmitting_surface_lights_its_near_side() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // A green lamp two metres behind the ball and a sun that gives off nothing: the side
        // facing the eye faces away from the lamp, so only what comes through the surface can
        // light it.
        let lamp = |app: &mut App| {
            let mut suns = vec![];
            app.registry
                .query::<(luna_ecs::Entity, &DirectionalLight)>()
                .for_each(&mut app.registry, |(e, _)| suns.push(e));
            for e in suns {
                app.registry
                    .get_mut::<DirectionalLight>(e)
                    .unwrap()
                    .illuminance = 0.0;
            }
            app.registry.spawn((
                // No shadow: an opaque ball's far half would shade its near one, and this is about
                // what one layer lets through.
                PointLight {
                    color: [0.1, 0.9, 0.1],
                    intensity: 24.0,
                    range: 8.0,
                    cast_shadows: false,
                    ..PointLight::default()
                },
                Transform::from_translation([0.0, 0.0, -2.0]),
            ));
        };
        // Blended, the forward pass shades it; opaque, the lighting pass.
        for (name, blend) in [("blended", Material::BLEND), ("opaque", Material::OPAQUE)] {
            let (Some(lit), Some(through)) = (
                transmitting_ball(backend, blend, Material::LIT, [0.0, 0.0, -1.0], lamp),
                transmitting_ball(
                    backend,
                    blend,
                    Material::TRANSMITTING,
                    [0.0, 0.0, -1.0],
                    lamp,
                ),
            ) else {
                continue;
            };
            println!(
                "{backend:?}, {name}: a lamp behind a lit surface {lit:?}, behind a transmitting \
                 one {through:?}"
            );
            assert!(
                through[1] > lit[1] + 20,
                "{backend:?}, {name}: the lamp does not come through, {through:?} against {lit:?}"
            );
        }
    }
}

#[test]
fn lens_flares_appear_only_while_the_sun_is_in_the_frame() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // The same scene with the lens flares off and on. With the sun in the frame the ghosts
        // change the picture; with the sun behind the camera there is no spot to string them from,
        // so almost nothing moves. That is the difference between the effect and a brightening.
        type Tweak = fn(&mut PostFx);
        let moved = |light: [f32; 3], also: Tweak| {
            let shot = |flare: f32| {
                let mut app = scene(backend, 4.0, light)?;
                set_fx(&mut app, |fx| {
                    fx.bloom.bloom_intensity = 0.0;
                    also(fx);
                });
                set_fx(&mut app, |fx| fx.artifacts.lens_flare = flare);
                app.update();
                app.update();
                Some(frame(&mut app))
            };
            let (off, on) = match (shot(0.0), shot(1.0)) {
                (Some(a), Some(b)) => (a, b),
                _ => return None,
            };
            let mut changed = 0u32;
            for y in 0..SIZE {
                for x in 0..SIZE {
                    if luminance(off.pixel(x, y)).abs_diff(luminance(on.pixel(x, y))) > 8 {
                        changed += 1;
                    }
                }
            }
            Some(changed)
        };
        // The sun is tilted off the middle of the frame: straight down the view it would sit behind
        // the ball, whose own pixel is solid, and the flare would be correctly suppressed -- the
        // test would then be measuring the suppression instead of the ghosts.
        let alone: Tweak = |_| {};
        let (in_frame, behind) = match (
            moved([0.55, 0.0, 1.0], alone),
            moved([0.55, 0.0, -1.0], alone),
        ) {
            (Some(a), Some(b)) => (a, b),
            _ => continue,
        };
        println!(
            "{backend:?}: flares move {in_frame} pixels with the sun in frame, {behind} without"
        );
        assert!(
            in_frame > 200,
            "{backend:?}: the flares are not drawn at all, {in_frame} pixels"
        );
        assert!(
            behind * 4 < in_frame,
            "{backend:?}: the flares are drawn with the sun off screen, {behind} against {in_frame}"
        );
        // The flare finds the sun by the sky's mark in the image, so every pass that rewrites the
        // image on the way to the tonemap has to hand that mark on.
        let passes: [(&str, Tweak); 4] = [
            ("reflections", |fx| fx.reflections.reflections = 1.0),
            ("temporal anti-aliasing", |fx| {
                fx.antialiasing.antialiasing = 2
            }),
            ("depth of field", |fx| {
                fx.depth_of_field.dof_blur = 4.0 / SIZE as f32
            }),
            ("motion blur", |fx| fx.motion_blur.motion_blur = 1.0 / 60.0),
        ];
        for (name, also) in passes {
            let Some(with) = moved([0.55, 0.0, 1.0], also) else {
                continue;
            };
            println!("{backend:?}: flares move {with} pixels with {name} on");
            assert!(
                with > 200,
                "{backend:?}: the flares are not drawn with {name} on, {with} pixels"
            );
        }
    }
}

#[test]
fn a_lens_flare_is_ghosts_on_the_line_from_the_sun_through_the_middle_of_the_frame() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // The sun is left of the middle at the frame's own height, so the line from it through
        // the middle is the middle row: the ghosts sit on that row and nowhere else.
        let shot = |flare: f32| {
            let mut app = scene(backend, 4.0, [0.55, 0.0, 1.0])?;
            set_fx(&mut app, |fx| fx.bloom.bloom_intensity = 0.0);
            set_fx(&mut app, |fx| fx.artifacts.lens_flare = flare);
            app.update();
            app.update();
            Some(frame(&mut app))
        };
        let (Some(off), Some(on)) = (shot(0.0), shot(1.0)) else {
            continue;
        };
        let changed = |x: u32, y: u32| off.pixel(x, y) != on.pixel(x, y);
        let rows = |from: u32, to: u32| {
            (from..to)
                .flat_map(|y| (0..SIZE).map(move |x| (x, y)))
                .filter(|&(x, y)| changed(x, y))
                .count() as u32
        };
        let (moved, away) = (
            rows(0, SIZE),
            rows(0, SIZE / 4) + rows(SIZE - SIZE / 4, SIZE),
        );
        println!(
            "{backend:?}: the flare moves {moved} pixels, {away} of them in the top and bottom \
             quarters; above the middle {:?} -> {:?}",
            off.pixel(SIZE / 2, SIZE / 8),
            on.pixel(SIZE / 2, SIZE / 8)
        );
        assert!(
            moved > 100,
            "{backend:?}: no ghost is drawn, {moved} pixels"
        );
        assert!(
            moved < SIZE * SIZE / 2,
            "{backend:?}: the flare is a brightening of the frame, {moved} pixels"
        );
        assert!(
            !changed(SIZE / 2, SIZE / 8),
            "{backend:?}: a pixel off the line is changed by the flare"
        );
        assert_eq!(away, 0, "{backend:?}: ghosts far off the line");
    }
}

#[test]
fn an_atmosphere_changes_the_skys_colour_from_the_zenith_to_the_horizon() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // The sky is drawn either as one colour or as light filtered through air. Air scatters the
        // short wavelengths most and there is far more of it along the horizon, so the two readings
        // are equal in the first case and differ in the second -- which a single flat colour cannot
        // produce however it is tuned.
        let sky = |atmosphere: bool| {
            // The sun stands ahead of the camera and above the horizon, behind the ball.
            let mut app = scene(backend, 4.0, [0.0, -0.3, 1.0])?;
            set_sky(&mut app, |s| s.atmosphere = atmosphere as u32 as f32);
            set_fx(&mut app, |fx| fx.bloom.bloom_intensity = 0.0);
            app.update();
            app.update();
            let frame = frame(&mut app);
            // Blue minus red: what scattering changes, in a form that survives the tonemap.
            let blueness = |x: u32, y: u32| {
                let p = frame.pixel(x, y);
                p[2] as i32 - p[0] as i32
            };
            Some((blueness(SIZE / 2, 2), blueness(SIZE / 2, SIZE - 3)))
        };
        let (Some((flat_top, flat_low)), Some((air_top, air_low))) = (sky(false), sky(true)) else {
            continue;
        };
        println!(
            "{backend:?}: flat sky blueness {flat_top} above and {flat_low} below, atmosphere {air_top} and {air_low}"
        );
        // What the atmosphere adds is a *steeper* gradient between the zenith and the horizon, so
        // the comparison is between the two spreads rather than against zero.
        let flat_spread = (flat_top - flat_low).abs();
        let air_spread = (air_top - air_low).abs();
        assert!(
            air_spread > flat_spread + 8,
            "{backend:?}: the atmosphere does not steepen the sky, {air_spread} against {flat_spread}"
        );
    }
}

#[test]
fn a_low_sun_reddens_the_atmosphere_and_a_set_sun_darkens_it() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // Only sky in view: a camera looking along -Z, the sun behind it at three heights. Its
        // light crosses more air the lower it stands, losing blue first, and none of it arrives
        // once it has set.
        let sky = |towards_sun: [f32; 3]| {
            let mut app = new_app(backend, SIZE)?;
            app.registry.spawn((
                Transform::from_translation([0.0, 0.0, 3.0]),
                Camera {
                    fov_y: FOV,
                    near: NEAR,
                    active: 1,
                    target: None,
                },
            ));
            let travel = (-Vec3::from_array(towards_sun)).to_array();
            app.registry.spawn((
                Transform::looking_along(travel),
                DirectionalLight {
                    illuminance: 3.0,
                    ..DirectionalLight::default()
                },
            ));
            set_sky(&mut app, |s| s.atmosphere = 1.0);
            app.update();
            app.update();
            // Just above the horizon in the middle of the frame.
            Some(frame(&mut app).pixel(SIZE / 2, SIZE / 2 - 6))
        };
        let (Some(high), Some(low), Some(set)) = (
            sky([0.0, 1.0, 0.3]),
            sky([0.0, 0.04, 1.0]),
            sky([0.0, -0.3, 1.0]),
        ) else {
            continue;
        };
        println!(
            "{backend:?}: the sky with a high sun {high:?}, a low one {low:?}, a set one {set:?}"
        );
        let redness = |p: [u8; 4]| p[0] as i32 - p[2] as i32;
        assert!(
            redness(low) > redness(high) + 20,
            "{backend:?}: a low sun reddens the sky, {low:?} against {high:?}"
        );
        assert!(
            luminance(set) * 3 < luminance(high) * 2,
            "{backend:?}: a set sun darkens it by more than a third, {set:?} against {high:?}"
        );
    }
}

#[test]
fn a_frame_drawn_below_the_target_scales_up_with_a_kept_edge() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // A hard edge drawn at a quarter of the target's size and scaled up, so the filter has four
        // times to reconstruct. Measured against the same scene with a bilinear filter -- which is
        // what this pass did before -- the steepest step across the edge is 89 against 69, so the
        // assertion sits between the two: a bilinear filter fails it.
        let shoot = || -> Option<Image> {
            let mut app = scene_in(
                new_app(backend, SIZE)?,
                sphere_mesh(),
                Material {
                    base_color: [0.9, 0.1, 0.1, 1.0],
                    roughness: 0.9,
                    ..Material::default()
                },
                Transform::IDENTITY,
                4.0,
                [0.0, 0.0, -1.0],
            );
            set(&mut app, |s| s.render_scale = 0.25);
            set_shadow_strength(&mut app, 0.0);
            set_fx(&mut app, |fx| {
                fx.bloom.bloom_intensity = 0.0;
            });
            // Under a black sky, so the ball's silhouette is a hard edge.
            black_sky(&mut app);
            app.update();
            app.update();
            Some(frame(&mut app))
        };
        let Some(frame) = shoot() else { continue };
        // The middle row crosses the ball, so it has to hold an edge: its own extremes say so,
        // whichever of the ball and the sky is the brighter.
        let row = SIZE / 2;
        let mut lo = u32::MAX;
        let mut hi = 0;
        for x in 0..SIZE {
            let l = luminance(frame.pixel(x, row));
            lo = lo.min(l);
            hi = hi.max(l);
        }
        assert!(hi > lo + 60, "the row has no edge to measure: {lo} to {hi}");
        // The steepest step between neighbouring pixels: a filter that reconstructs more of the
        // original edge makes that step larger, where a flatter one spreads the change out.
        let mut steepest = 0;
        for x in 2..SIZE - 3 {
            steepest = steepest
                .max(luminance(frame.pixel(x, row)).abs_diff(luminance(frame.pixel(x + 1, row))));
        }
        println!("{backend:?}: the steepest step at quarter size is {steepest}");
        assert!(
            steepest >= 78,
            "{backend:?}: the scale-up flattens the edge to {steepest}, where a cubic filter keeps it at 89"
        );
    }
}

#[test]
fn fog_glows_with_the_sun_in_the_eye_and_not_against_it() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // The fog is made opaque on purpose -- four metres at this density leaves nothing of the
        // surface in the mix -- so what the pixel shows is the fog and only the fog. Comparing a
        // dense fog with the sun in the eye against the same fog with it behind then reads the
        // scattering alone.
        //
        // Two earlier versions of this test were unsound and passed with the scattering removed:
        // the first used the default bright ball, whose own lighting differs hugely between the two
        // sun directions, and the second only made the ball dark, which left 85 luminance of that
        // difference in place.
        let fog = |light: [f32; 3]| {
            let mut app = scene(backend, 4.0, light)?;
            // With the sun in the eye the ball stands between it and the camera, and the air this
            // pixel looks through is in the ball's shadow, where the fog takes no sun. The sun
            // casts none here, so the reading is the scattering and not the shadow.
            each::<DirectionalLight>(&mut app, |l| l.cast_shadows = false);
            set_fog(
                &mut app,
                Fog {
                    density: 6.0,
                    ..Fog::default()
                },
            );
            app.update();
            app.update();
            let frame = frame(&mut app);
            let (x, y) = pixel_of(0.5, 0.5);
            Some(luminance(frame.pixel(x, y)))
        };
        // The camera looks down -Z, so a sun travelling +Z is the one in the eye.
        let (towards, away) = match (fog([0.0, 0.0, 1.0]), fog([0.0, 0.0, -1.0])) {
            (Some(a), Some(b)) => (a, b),
            _ => continue,
        };
        println!("{backend:?}: fog reads {towards} with the sun in the eye, {away} against it");
        assert!(
            towards > away + 2,
            "{backend:?}: the fog does not scatter towards the sun, {towards} against {away}"
        );
    }
}

#[test]
fn a_distorting_surface_bends_what_is_behind_it() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // An opaque ball with a hard edge against the sky, and a transparent one in front of it.
        // Turning the distortion up must move what shows through: the edge behind shifts, so the
        // pixels near it change by far more than a blend would move them.
        let shot = |distortion: f32| {
            let mut app = scene_in(
                new_app(backend, SIZE)?,
                sphere_mesh(),
                Material {
                    base_color: [0.9, 0.9, 0.9, 1.0],
                    ..Material::default()
                },
                Transform::IDENTITY,
                4.0,
                [0.0, 0.0, -1.0],
            );
            let mesh = sphere_mesh();
            let glass = spawn_mesh(&mut app.registry, &mesh);
            let mut instance = None;
            app.registry
                .query::<&MeshInstance>()
                .for_each(&mut app.registry, |m| instance = Some(*m));
            let mut front = instance.unwrap();
            front.mesh = Some(glass);
            // A material is an entity the instance names, not a component on the instance itself.
            let material = app.registry.spawn((Material {
                base_color: [1.0, 1.0, 1.0, 0.15],
                blend: Material::BLEND,
                distortion,
                ..Material::default()
            },));
            front.material = Some(material);
            app.registry.spawn((
                Transform {
                    translation: [0.0, 0.0, 1.5],
                    rotation: [0.0, 0.0, 0.0, 1.0],
                    scale: [1.0, 1.0, 1.0],
                },
                front,
            ));
            set_shadow_strength(&mut app, 0.0);
            set_fx(&mut app, |fx| {
                fx.bloom.bloom_intensity = 0.0;
            });
            app.update();
            app.update();
            Some(frame(&mut app))
        };
        let (flat, bent) = match (shot(0.0), shot(0.3)) {
            (Some(a), Some(b)) => (a, b),
            _ => continue,
        };
        let mut biggest = 0u32;
        let mut moved = 0;
        for y in 0..SIZE {
            for x in 0..SIZE {
                let d = luminance(flat.pixel(x, y)).abs_diff(luminance(bent.pixel(x, y)));
                if d > 8 {
                    moved += 1;
                }
                biggest = biggest.max(d);
            }
        }
        println!("{backend:?}: distortion moves {moved} pixels, the largest by {biggest}");
        assert!(
            biggest > 24,
            "{backend:?}: the surface does not bend what is behind it, largest change {biggest}"
        );
    }
}

/// A frame of a white ball behind a see-through one made of `glass`. From the `side` the whole
/// arrangement -- camera, glass and sun -- is turned a quarter round the white ball, so the camera
/// sees the same picture down the X axis instead of down the Z axis.
fn glass_before_a_ball(backend: Backend, glass: Material, side: bool) -> Option<Image> {
    let (out, sun) = match side {
        true => ([1.0, 0.0, 0.0], [-1.0, 0.0, 0.0]),
        false => ([0.0, 0.0, 1.0], [0.0, 0.0, -1.0]),
    };
    let mut app = scene_in(
        new_app(backend, SIZE)?,
        sphere_mesh(),
        Material {
            base_color: [0.9, 0.9, 0.9, 1.0],
            ..Material::default()
        },
        Transform::IDENTITY,
        4.0,
        sun,
    );
    let mesh = spawn_mesh(&mut app.registry, &sphere_mesh());
    let material = app.registry.spawn((glass,));
    app.registry.spawn((
        Transform::from_translation(out.map(|c| c * 1.5)),
        MeshInstance {
            mesh: Some(mesh),
            material: Some(material),
        },
    ));
    if side {
        let mut cameras = vec![];
        app.registry
            .query::<(luna_ecs::Entity, &Camera)>()
            .for_each(&mut app.registry, |(e, _)| cameras.push(e));
        for e in cameras {
            *app.registry.get_mut::<Transform>(e).unwrap() = Transform {
                translation: [4.0, 0.0, 0.0],
                // A quarter turn about Y, which is looking down -X.
                rotation: [
                    0.0,
                    std::f32::consts::FRAC_1_SQRT_2,
                    0.0,
                    std::f32::consts::FRAC_1_SQRT_2,
                ],
                scale: [1.0; 3],
            };
        }
    }
    set_shadow_strength(&mut app, 0.0);
    set_fx(&mut app, |fx| {
        fx.bloom.bloom_intensity = 0.0;
    });
    app.update();
    app.update();
    Some(frame(&mut app))
}

#[test]
fn a_distorting_surface_keeps_its_own_tint() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // Red glass that bends. The white ball behind it has to come through red, as it does
        // through red glass that does not bend: bending moves what is behind, it does not replace
        // the surface with it.
        let red = Material {
            base_color: [1.0, 0.0, 0.0, 0.6],
            blend: Material::BLEND,
            roughness: 1.0,
            distortion: 0.3,
            ..Material::default()
        };
        let Some(image) = glass_before_a_ball(backend, red, false) else {
            continue;
        };
        let c = center(&image);
        println!("{backend:?}: a white ball through red glass that bends reads {c:?}");
        assert!(
            i32::from(c[0]) > i32::from(c[2]) + 20,
            "{backend:?}: the glass tints what it bends, {c:?}"
        );
    }
}

#[test]
fn a_distorting_surface_bends_the_same_whichever_way_the_camera_faces() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // The bend is a shift across the screen, so it follows how the surface faces the eye. Seen
        // down the X axis the picture is the same picture and has to bend the same way; a shift
        // taken from the world's axes would push the whole of it sideways instead.
        let differing = |distortion: f32| -> Option<usize> {
            let glass = Material {
                base_color: [1.0, 1.0, 1.0, 0.15],
                blend: Material::BLEND,
                distortion,
                ..Material::default()
            };
            let front = glass_before_a_ball(backend, glass, false)?;
            let side = glass_before_a_ball(backend, glass, true)?;
            let count = (0..SIZE)
                .flat_map(|y| (0..SIZE).map(move |x| (x, y)))
                .filter(|&(x, y)| {
                    luminance(front.pixel(x, y)).abs_diff(luminance(side.pixel(x, y))) > 24
                })
                .count();
            Some(count)
        };
        let (Some(flat), Some(bent)) = (differing(0.0), differing(0.3)) else {
            continue;
        };
        println!(
            "{backend:?}: turning the camera moves {flat} pixels of flat glass and {bent} of glass \
             that bends"
        );
        assert!(
            bent < flat + 80,
            "{backend:?}: the bend follows the camera, {bent} pixels against {flat}"
        );
    }
}

#[test]
fn a_distorting_surface_keeps_the_see_through_surface_behind_it() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // A wall that gives off one white, a red see-through sheet before it, and before that a
        // small ball that bends and has next to no colour of its own. Wall and sheet are each one
        // colour all over, so shifting them shows the same thing: through the ball the frame
        // reads as it does when the ball does not bend, which is the wall through red.
        let shot = |distortion: f32| -> Option<Image> {
            let wall = Material {
                base_color: [0.0, 0.0, 0.0, 1.0],
                emissive: [0.8; 3],
                roughness: 1.0,
                ..Material::default()
            };
            let slab = |z: f32, depth: f32| Transform {
                translation: [0.0, 0.0, z],
                rotation: [0.0, 0.0, 0.0, 1.0],
                scale: [8.0, 8.0, depth],
            };
            let mut app = scene_in(
                new_app(backend, SIZE)?,
                box_mesh(),
                wall,
                slab(-3.0, 0.1),
                4.0,
                // From behind the wall, so nothing but what the wall gives off is in the frame.
                [0.0, 0.0, 1.0],
            );
            let sheet = spawn_mesh(&mut app.registry, &box_mesh());
            let red = app.registry.spawn((Material {
                base_color: [0.9, 0.1, 0.1, 0.75],
                blend: Material::BLEND,
                shading: Material::UNLIT,
                ..Material::default()
            },));
            app.registry.spawn((
                slab(-1.0, 0.02),
                MeshInstance {
                    mesh: Some(sheet),
                    material: Some(red),
                },
            ));
            let ball = spawn_mesh(&mut app.registry, &sphere_mesh());
            let bending = app.registry.spawn((Material {
                base_color: [1.0, 1.0, 1.0, 0.02],
                blend: Material::BLEND,
                shading: Material::UNLIT,
                distortion,
                ..Material::default()
            },));
            app.registry.spawn((
                Transform {
                    translation: [0.0, 0.0, 1.5],
                    rotation: [0.0, 0.0, 0.0, 1.0],
                    scale: [0.6; 3],
                },
                MeshInstance {
                    mesh: Some(ball),
                    material: Some(bending),
                },
            ));
            set_shadow_strength(&mut app, 0.0);
            set_fx(&mut app, |fx| {
                fx.bloom.bloom_intensity = 0.0;
            });
            black_sky(&mut app);
            app.update();
            app.update();
            Some(frame(&mut app))
        };
        let (Some(flat), Some(bent)) = (shot(0.0), shot(0.3)) else {
            continue;
        };
        // Off the ball's middle, where it faces the eye and shifts nothing, and inside its
        // silhouette, eleven pixels from its middle to its rim.
        for (x, y) in [
            (SIZE / 2 + 5, SIZE / 2),
            (SIZE / 2, SIZE / 2 + 5),
            (SIZE / 2 - 4, SIZE / 2 - 4),
        ] {
            let (a, b) = (flat.pixel(x, y), bent.pixel(x, y));
            println!("{backend:?}: at ({x}, {y}) {a:?} without the bend and {b:?} with it");
            assert!(
                i32::from(a[0]) > i32::from(a[1]) + 40,
                "{backend:?}: the wall shows through red, {a:?}"
            );
            assert!(
                (0..3).all(|c| a[c].abs_diff(b[c]) <= 4),
                "{backend:?}: the bend loses the red sheet behind it, {b:?} against {a:?}"
            );
        }
    }
}

#[test]
fn a_distorting_surface_at_the_frames_edge_reads_inside_the_frame() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // A bending ball wide enough to cross the frame's right and bottom edges, in front of
        // nothing but the sky. Its rim shifts what it shows outwards, past the frame: what is read
        // there has to be the frame's own last pixel, and the sky is bright wherever that is.
        let far_away = Transform {
            translation: [30.0, 0.0, -30.0],
            rotation: [0.0, 0.0, 0.0, 1.0],
            scale: [0.2, 0.2, 0.2],
        };
        let Some(app) = new_app(backend, SIZE) else {
            continue;
        };
        let mut app = scene_in(
            app,
            sphere_mesh(),
            Material::default(),
            far_away,
            4.0,
            [0.0, 0.0, -1.0],
        );
        let mesh = spawn_mesh(&mut app.registry, &sphere_mesh());
        let material = app.registry.spawn((Material {
            base_color: [1.0, 1.0, 1.0, 0.15],
            blend: Material::BLEND,
            distortion: 0.5,
            ..Material::default()
        },));
        app.registry.spawn((
            Transform {
                translation: [0.0, 0.0, 0.0],
                rotation: [0.0, 0.0, 0.0, 1.0],
                scale: [3.0, 3.0, 3.0],
            },
            MeshInstance {
                mesh: Some(mesh),
                material: Some(material),
            },
        ));
        set_shadow_strength(&mut app, 0.0);
        set_fx(&mut app, |fx| {
            fx.bloom.bloom_intensity = 0.0;
        });
        app.update();
        app.update();
        let image = frame(&mut app);
        let (right, bottom) = (
            image.pixel(SIZE - 1, SIZE / 2),
            image.pixel(SIZE / 2, SIZE - 1),
        );
        println!(
            "{backend:?}: the bending ball's right edge reads {right:?}, its bottom {bottom:?}"
        );
        assert!(
            luminance(right) > 300 && luminance(bottom) > 300,
            "{backend:?}: the rim shows the sky and not what lies past the frame, {right:?} and \
             {bottom:?}"
        );
    }
}

#[test]
fn a_mirror_ball_inside_a_probe_reflects_the_probe_rather_than_the_sky() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // The same mirror sphere twice, once with a red probe around it. A reflection that finds
        // the probe takes its radiance; one that finds nothing takes the sky, which is not red.
        let mean = |probe: Option<[f32; 4]>| {
            let material = Material {
                base_color: [0.1, 0.1, 0.1, 1.0],
                metallic: 1.0,
                roughness: 0.0,
                ..Material::default()
            };
            let mut app = scene_in(
                new_app(backend, SIZE)?,
                sphere_mesh(),
                material,
                Transform::IDENTITY,
                4.0,
                [0.0, 0.0, -1.0],
            );
            if let Some(color) = probe {
                let e = app.registry.spawn((Transform {
                    translation: [0.0, 0.0, 0.0],
                    rotation: [0.0, 0.0, 0.0, 1.0],
                    // Wide enough to hold the whole scene, with blend 1 so the middle is all probe.
                    scale: [30.0, 30.0, 30.0],
                },));
                app.registry.insert(
                    e,
                    (Probe {
                        color,
                        blend: 1.0,
                        ..Probe::default()
                    },),
                );
            }
            set_shadow_strength(&mut app, 0.0);
            set_fx(&mut app, |fx| {
                fx.reflections.reflections = 1.0;
                fx.bloom.bloom_intensity = 0.0;
            });
            // The reflection buffer itself, so the sky behind the ball is not in the reading.
            set(&mut app, |s| s.debug_view = 6);
            app.update();
            app.update();
            let frame = frame(&mut app);
            let (mut r, mut b, mut n) = (0u64, 0u64, 0u64);
            for y in 0..SIZE {
                for x in 0..SIZE {
                    let p = frame.pixel(x, y);
                    if p[0] as u32 + p[1] as u32 + p[2] as u32 == 0 {
                        continue;
                    }
                    r += p[0] as u64;
                    b += p[2] as u64;
                    n += 1;
                }
            }
            Some((r / n.max(1), b / n.max(1), n))
        };
        let (sky, probe) = match (mean(None), mean(Some([1.0, 0.0, 0.0, 1.0]))) {
            (Some(a), Some(b)) => (a, b),
            _ => continue,
        };
        println!(
            "{backend:?}: sky reflection is r{} b{} over {} pixels, probe is r{} b{}",
            sky.0, sky.1, sky.2, probe.0, probe.1
        );
        assert!(sky.2 > 0, "{backend:?}: nothing was reflected at all");
        assert!(
            probe.0 > sky.0 + 4 && probe.1 < probe.0,
            "{backend:?}: the probe's red does not reach the reflection"
        );
    }
}

#[test]
fn a_rough_reflection_of_the_sky_is_blunter_than_a_mirror() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // The reflection buffer itself, so the sky behind the ball is not part of the reading. The
        // atmosphere's glow around the sun is the spot, and the ball is dark on purpose: above the
        // clip point the tonemap maps every bright value to the same white, and a peak that has
        // clipped cannot show that a spot was spread out.
        let peak = |roughness: f32| {
            let app = new_app(backend, SIZE)?;
            let material = Material {
                base_color: [0.1, 0.1, 0.1, 1.0],
                metallic: 1.0,
                roughness,
                ..Material::default()
            };
            let mut app = scene_in(
                app,
                sphere_mesh(),
                material,
                Transform::IDENTITY,
                3.5,
                [0.0, 0.0, 1.0],
            );
            set_shadow_strength(&mut app, 0.0);
            set_fx(&mut app, |fx| {
                fx.reflections.reflections = 1.0;
                // Above its 0.3 default the pass does nothing at all, so a comparison at roughness
                // 1 would measure a reflection against no reflection.
                fx.reflections.reflection_roughness = 1.0;
                fx.bloom.bloom_intensity = 0.0;
            });
            set_sky(&mut app, |s| s.atmosphere = 1.0);
            set(&mut app, |s| s.debug_view = 6);
            app.update();
            app.update();
            let frame = frame(&mut app);
            let mut hi = 0u32;
            for y in 0..SIZE {
                for x in 0..SIZE {
                    hi = hi.max(luminance(frame.pixel(x, y)));
                }
            }
            Some(hi)
        };
        let (mirror, satin) = match (peak(0.0), peak(1.0)) {
            (Some(a), Some(b)) => (a, b),
            _ => continue,
        };
        println!("{backend:?}: mirror peaks at {mirror}, satin peaks at {satin}");
        assert!(
            mirror < 760,
            "{backend:?}: the reading clipped at {mirror}, so it cannot show a spread spot"
        );
        assert!(
            satin + 2 < mirror,
            "{backend:?}: a rough surface spreads the sun spot, {satin} against {mirror}"
        );
    }
}

#[test]
fn a_reflection_of_the_sky_blurs_a_little_more_with_every_bit_of_roughness() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // A polished ball alone under a clouded sky, so every ray misses and the reflection buffer
        // is the sky's work: how much the reflection varies across the ball, which falls as the
        // surface gets rougher and the clouds blur out.
        let variance = |roughness: f32| -> Option<f64> {
            let mut app = scene_in(
                new_app(backend, WALL_SIZE)?,
                sphere_mesh(),
                Material {
                    base_color: [0.5, 0.5, 0.5, 1.0],
                    roughness,
                    ..Material::default()
                },
                Transform::IDENTITY,
                2.5,
                [0.3, -0.5, -1.0],
            );
            set_sky(&mut app, |s| {
                s.atmosphere = 1.0;
                s.cloud_coverage = 0.4;
            });
            set(&mut app, |s| s.debug_view = DebugView::Reflections as u32);
            set_shadow_strength(&mut app, 0.0);
            set_fx(&mut app, |fx| {
                fx.reflections.reflections = 1.0;
                fx.reflections.reflection_roughness = 1.0;
                fx.bloom.bloom_intensity = 0.0;
            });
            app.update();
            app.update();
            let image = frame(&mut app);
            let lit: Vec<f64> = (0..WALL_SIZE)
                .flat_map(|y| (0..WALL_SIZE).map(move |x| (x, y)))
                .map(|(x, y)| f64::from(luminance(image.pixel(x, y))))
                .filter(|&l| l > 8.0)
                .collect();
            let mean = lit.iter().sum::<f64>() / lit.len() as f64;
            Some(lit.iter().map(|l| (l - mean) * (l - mean)).sum::<f64>() / lit.len() as f64)
        };
        let at: Option<Vec<f64>> = [0.0, 0.09, 0.11, 0.29, 0.31, 0.5]
            .into_iter()
            .map(variance)
            .collect();
        let Some(at) = at else { continue };
        println!(
            "{backend:?}: variance {:.0} at roughness 0, {:.0} at 0.09, {:.0} at 0.11, {:.0} at 0.29, \
             {:.0} at 0.31, {:.0} at 0.5",
            at[0], at[1], at[2], at[3], at[4], at[5]
        );
        let whole = at[0] - at[5];
        assert!(
            whole > 100.0,
            "{backend:?}: the clouds have to blur out between a mirror and a satin ball, {whole:.0}"
        );
        // A fiftieth of the roughness between the two ends: nowhere near a quarter of the change.
        for (lower, upper, roughness) in [(at[1], at[2], 0.1), (at[3], at[4], 0.3)] {
            assert!(
                (lower - upper).abs() * 4.0 < whole,
                "{backend:?}: the reflection steps at roughness {roughness}: {lower:.0} to \
                 {upper:.0} of a change of {whole:.0} from a mirror to roughness 0.5"
            );
        }
    }
}

#[test]
fn a_mirror_shows_the_sky_as_the_sky_is_with_or_without_screen_space_reflections() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // The sky under an overhead sun depends only on how high a direction points, and a mirror
        // wall facing the camera reflects each view ray to one just as high. So the wall shows, at
        // every pixel, the sky that pixel shows without the wall, at the share a mirror reflects
        // head on. The indirect light is at the sky's own strength, and the tonemap is off so the
        // two can be compared in linear light. Screen-space reflections find nothing here, so
        // the mirror is the same with them and without.
        let shoot = |wall: bool, reflections: f32| -> Option<Image> {
            let mut app = new_app(backend, SIZE)?;
            if wall {
                let material = app.registry.spawn((Material {
                    base_color: [1.0, 1.0, 1.0, 1.0],
                    metallic: 1.0,
                    roughness: 0.0,
                    ..Material::default()
                },));
                let vertex = |x: f32, y: f32| DynamicVertex {
                    position: [x * 8.0, y * 8.0, 0.0],
                    normal: [0.0, 0.0, 1.0],
                };
                let vertices = [
                    vertex(-1.0, -1.0),
                    vertex(1.0, -1.0),
                    vertex(-1.0, 1.0),
                    vertex(1.0, 1.0),
                ];
                let e = app.registry.spawn((DynamicMesh {
                    material: Some(material),
                },));
                set_dynamic_mesh(&mut app.registry, e, &vertices, &[0, 1, 2, 1, 3, 2]);
            }
            app.registry.spawn((
                Transform::from_translation([0.0, 0.0, 3.0]),
                Camera {
                    fov_y: FOV,
                    near: NEAR,
                    active: 1,
                    target: None,
                },
            ));
            app.registry.spawn((
                Transform::looking_along([0.0, -1.0, 0.0]),
                DirectionalLight {
                    color: [1.0; 3],
                    illuminance: 3.0,
                    ..DirectionalLight::default()
                },
            ));
            set_sky(&mut app, |s| s.atmosphere = 1.0);
            set_shadow_strength(&mut app, 0.0);
            set_fx(&mut app, |fx| {
                fx.reflections.reflections = reflections;
                // Shorter than the way to the camera, so no sample of the march lands behind it.
                fx.reflections.reflection_distance = 2.0;
                fx.tone_mapping.tonemap = 2;
                fx.bloom.bloom_intensity = 0.0;
            });
            app.update();
            app.update();
            Some(frame(&mut app))
        };
        let (Some(sky), Some(off), Some(on)) =
            (shoot(false, 0.0), shoot(true, 0.0), shoot(true, 1.0))
        else {
            continue;
        };
        // A white metal mirror seen head on reflects all of what reaches it.
        const HEAD_ON: f32 = 1.0;
        let linear = |c: u8| {
            let v = c as f32 / 255.0;
            match v <= 0.04045 {
                true => v / 12.92,
                false => ((v + 0.055) / 1.055).powf(2.4),
            }
        };
        let encoded = |v: f32| match v <= 0.0031308 {
            true => v * 12.92 * 255.0,
            false => (1.055 * v.powf(1.0 / 2.4) - 0.055) * 255.0,
        };
        for (mirror, ssr) in [(&off, "off"), (&on, "on")] {
            // The rows around the horizon, where the sky changes fastest from one row to the
            // next, and the columns near the middle, where the mirror is seen close to head on.
            let (mut total, mut worst, mut n, mut steepest) = (0.0f32, 0.0f32, 0, 0u8);
            for y in SIZE / 2 - 16..SIZE / 2 {
                for x in SIZE / 2 - 12..SIZE / 2 + 12 {
                    let (direct, below) = (sky.pixel(x, y), sky.pixel(x, y + 1));
                    let reflected = mirror.pixel(x, y);
                    // Red and green: the blue of a horizon under this sun is past what the image
                    // holds.
                    for c in 0..2 {
                        steepest = steepest.max(direct[c].abs_diff(below[c]));
                        let off =
                            (encoded(linear(direct[c]) * HEAD_ON) - reflected[c] as f32).abs();
                        total += off;
                        worst = worst.max(off);
                        n += 1;
                    }
                }
            }
            let mean = total / n as f32;
            println!(
                "{backend:?}, screen-space reflections {ssr}: the mirror is off the sky by \
                 {mean:.2} on average and {worst:.1} at most, where the sky steps by up to \
                 {steepest} a row"
            );
            assert!(
                steepest >= 3,
                "{backend:?}: the sky has to change from row to row to say anything, {steepest}"
            );
            // The mean and not the worst pixel: a mirror's lobe is narrow but it is not a line,
            // so the odd sample leaves the mirror direction by a fraction of a row. A sky looked
            // up in a small prefiltered copy is off at every pixel, by 1.86 on average here and
            // 7.2 at most.
            assert!(
                mean <= 0.8,
                "{backend:?}, screen-space reflections {ssr}: the mirror shows something other \
                 than the sky, off by {mean:.2} on average"
            );
        }
    }
}

#[test]
fn a_gold_balls_reflection_is_gold_and_a_chrome_balls_is_not() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // A gold ball and a chrome one under the sky, the sun behind them, so what the camera sees
        // of each is what it reflects. Gold reflects a third as much blue as red; chrome all of
        // both. Measured in linear light, with screen-space reflections off and on.
        let mean = |base: [f32; 3], reflections: f32| -> Option<[f32; 3]> {
            let mut app = scene_in(
                new_app(backend, SIZE)?,
                sphere_mesh(),
                Material {
                    base_color: [base[0], base[1], base[2], 1.0],
                    metallic: 1.0,
                    roughness: 0.2,
                    ..Material::default()
                },
                Transform::IDENTITY,
                3.0,
                [0.0, 0.0, 1.0],
            );
            set_fx(&mut app, |fx| {
                fx.reflections.reflections = reflections;
                fx.tone_mapping.tonemap = 2;
                fx.bloom.bloom_intensity = 0.0;
            });
            app.update();
            app.update();
            let image = frame(&mut app);
            let linear = |c: u8| {
                let v = f32::from(c) / 255.0;
                match v <= 0.04045 {
                    true => v / 12.92,
                    false => ((v + 0.055) / 1.055).powf(2.4),
                }
            };
            let mut sum = [0.0f32; 3];
            for y in SIZE / 2 - 6..SIZE / 2 + 6 {
                for x in SIZE / 2 - 6..SIZE / 2 + 6 {
                    let p = image.pixel(x, y);
                    for c in 0..3 {
                        sum[c] += linear(p[c]);
                    }
                }
            }
            Some(sum)
        };
        for reflections in [0.0, 1.0] {
            let (Some(gold), Some(chrome)) = (
                mean([1.0, 0.77, 0.34], reflections),
                mean([1.0, 1.0, 1.0], reflections),
            ) else {
                continue;
            };
            let tint = |m: [f32; 3]| m[2] / m[0].max(1e-6);
            println!(
                "{backend:?}, reflections {reflections}: gold {gold:?}, chrome {chrome:?}, blue over \
                 red {:.3} and {:.3}",
                tint(gold),
                tint(chrome)
            );
            assert!(
                chrome[0] > 1.0,
                "{backend:?}: the chrome ball reflects the sky, {chrome:?}"
            );
            assert!(
                tint(gold) < 0.5 * tint(chrome),
                "{backend:?}, reflections {reflections}: the gold ball's reflection is not gold: \
                 blue over red {:.3} against chrome's {:.3}",
                tint(gold),
                tint(chrome)
            );
        }
    }
}

#[test]
fn a_white_surface_gives_back_all_the_ambient_light_it_takes() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // A white ball that is not a metal, inside a probe that holds the same radiance in every
        // direction, the sun behind it: it scatters what it does not reflect, so wherever it is
        // seen, head on or at its rim, it shows the probe's radiance. Reflecting on top of
        // scattering everything would brighten it most at the rim.
        let Some(mut app) = scene(backend, 3.0, [0.0, 0.0, 1.0]) else {
            continue;
        };
        let mut material = None;
        app.registry
            .query::<(luna_ecs::Entity, &Material)>()
            .for_each(&mut app.registry, |(e, _)| material = Some(e));
        *app.registry.get_mut::<Material>(material.unwrap()).unwrap() = Material {
            base_color: [1.0, 1.0, 1.0, 1.0],
            roughness: 0.5,
            ..Material::default()
        };
        let probe = app.registry.spawn((Transform {
            scale: [30.0; 3],
            ..Transform::IDENTITY
        },));
        app.registry.insert(
            probe,
            (Probe {
                color: [0.5, 0.5, 0.5, 1.0],
                blend: 0.01,
                ..Probe::default()
            },),
        );
        // No tone curve and no exposure shift, so a pixel encodes the light it stands for.
        set_fx(&mut app, |fx| {
            fx.tone_mapping.tonemap = 2;
            fx.exposure.exposure = 0.0;
            fx.bloom.bloom_intensity = 0.0;
        });
        app.update();
        app.update();
        let image = frame(&mut app);
        // 0.5 in linear light, as the frame encodes it.
        let expected = 188u8;
        let mut worst = 0u8;
        let mut seen = 0;
        for y in 0..SIZE {
            for x in 0..SIZE {
                let p = image.pixel(x, y);
                // The ball's pixels: the sky around it is far from grey.
                if p[0].abs_diff(p[2]) > 12 {
                    continue;
                }
                seen += 1;
                worst = worst.max(p[0].abs_diff(expected));
            }
        }
        println!(
            "{backend:?}: {seen} pixels of the ball, at most {worst} off the probe's radiance"
        );
        assert!(seen > 400, "{backend:?}: the ball is in the frame, {seen}");
        assert!(
            worst <= 2,
            "{backend:?}: a white surface gives back more or less than it takes, by {worst}"
        );
    }
}

#[test]
fn indirect_light_follows_the_prefiltered_sky() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // The same scene twice, under the default sky and under one with a brighter zenith, with
        // the sun overhead so it does not light the face the ball looks at. Direct light is
        // identical between the runs, so the difference is the indirect term alone.
        let lit = |zenith: [f32; 3]| {
            let mut app = scene(backend, 4.0, [0.0, -1.0, 0.0])?;
            set_sky(&mut app, |s| s.zenith = zenith);
            app.update();
            app.update();
            let frame = frame(&mut app);
            Some(luminance(center(&frame)))
        };
        let (flat, bright) = match (lit(Sky::default().zenith), lit([1.5, 1.5, 1.5])) {
            (Some(a), Some(b)) => (a, b),
            _ => continue,
        };
        println!("{backend:?}: indirect under a flat sky {flat}, under a bright zenith {bright}");
        assert!(
            bright > flat + 2,
            "{backend:?}: the ball takes more indirect light from a brighter sky, {bright} against {flat}"
        );
    }
}

#[test]
fn the_prefiltered_sky_follows_a_setting_changed_while_the_scene_runs() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // The prefiltered sky is kept from frame to frame while nothing it is made of changes.
        // The sun is overhead, so the ball's middle takes only the sky's light: brightening the
        // zenith and dimming it again in one running scene has to reach the ball both times.
        let Some(mut app) = scene(backend, 4.0, [0.0, -1.0, 0.0]) else {
            continue;
        };
        let mut lit = |zenith: [f32; 3]| {
            set_sky(&mut app, |s| s.zenith = zenith);
            app.update();
            app.update();
            luminance(center(&frame(&mut app)))
        };
        let default = Sky::default().zenith;
        let (flat, bright, flat_again) = (lit(default), lit([1.5, 1.5, 1.5]), lit(default));
        println!(
            "{backend:?}: indirect light {flat}, {bright} with the bright zenith, {flat_again} \
             without"
        );
        assert!(
            bright > flat + 2,
            "{backend:?}: the bright zenith reaches the ball, {bright} against {flat}"
        );
        assert_eq!(flat_again, flat, "{backend:?}: and leaves it again");
    }
}

#[test]
fn indirect_light_changes_smoothly_across_a_ball() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // A ball lit by the sky alone, under a sky bright at the zenith and dim at the horizon.
        // The normals along the middle column turn from the ground through the camera to the
        // zenith, so the light they take changes all the way down -- and it has to change a little
        // at every pixel, not all at once where the normal passes from one side of a cube to the
        // next.
        let Some(app) = new_app(backend, WALL_SIZE) else {
            continue;
        };
        let mut app = scene_in(
            app,
            sphere_mesh(),
            Material {
                base_color: [0.9, 0.9, 0.9, 1.0],
                roughness: 0.9,
                ..Material::default()
            },
            Transform::IDENTITY,
            4.0,
            [0.0, 0.0, 1.0],
        );
        set_sky(&mut app, |s| {
            s.zenith = [1.0, 1.0, 1.0];
            s.horizon = [0.05, 0.05, 0.05];
        });
        each::<DirectionalLight>(&mut app, |l| l.illuminance = 0.0);
        set_shadow_strength(&mut app, 0.0);
        set_fx(&mut app, |fx| fx.bloom.bloom_intensity = 0.0);
        app.update();
        app.update();
        let frame = frame(&mut app);
        // The ball is 32 pixels in radius here, and the normal passes from the side of a cube that
        // faces the camera to the ones beside it 27 pixels from the middle: the walk covers both
        // places and stops short of the silhouette.
        let column = WALL_SIZE / 2;
        let walk: Vec<u32> = (WALL_SIZE / 2 - 29..WALL_SIZE / 2 + 29)
            .map(|y| luminance(frame.pixel(column, y)))
            .collect();
        let range = walk.iter().max().unwrap() - walk.iter().min().unwrap();
        let (step, at) = walk
            .windows(2)
            .enumerate()
            .map(|(i, w)| (w[0].abs_diff(w[1]), i))
            .max()
            .unwrap();
        println!(
            "{backend:?}: the column spans {range}, its largest step is {step} at {at}: {walk:?}"
        );
        assert!(
            range >= 24,
            "{backend:?}: the light has to change across the ball to say anything, {range}"
        );
        assert!(
            step * 4 <= range,
            "{backend:?}: the light across the ball steps by {step} of a range of {range}"
        );
    }
}

#[test]
fn the_sky_view_shows_the_irradiance_the_lighting_reads_and_not_one_tone_a_face() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // The sun stands to the right, so the sky is brighter that way. The light a surface takes
        // from the sky turns with its normal, mixing the faces the normal leans towards; one texel
        // of the nearest face is a single tone across almost all of this view, which looks down
        // one face.
        let Some(mut app) = scene(backend, 4.0, [-1.0, 0.0, 0.0]) else {
            continue;
        };
        set_sky(&mut app, |s| s.atmosphere = 1.0);
        set(&mut app, |s| s.debug_view = DebugView::Sky as u32);
        app.update();
        app.update();
        let image = frame(&mut app);
        // Along the middle row of the right half, which shows the irradiance.
        let row: Vec<u32> = (SIZE / 2 + 2..SIZE - 4)
            .map(|x| luminance(image.pixel(x, SIZE / 2)))
            .collect();
        let (first, last) = (row[0], row[row.len() - 1]);
        let steepest = row.windows(2).map(|w| w[0].abs_diff(w[1])).max().unwrap();
        println!(
            "{backend:?}: the irradiance runs from {first} to {last} across the right half, \
             {steepest} at its steepest"
        );
        assert!(
            last > first + 10,
            "{backend:?}: the irradiance does not turn towards the sun: {first} to {last}"
        );
        assert!(
            steepest <= 6,
            "{backend:?}: and it turns smoothly, not in steps of {steepest}"
        );
    }
}

#[test]
fn the_prefiltered_sky_is_sharper_at_its_first_mip_than_at_its_last() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // The sun is put in front of the camera and the sky scatters it through an atmosphere, so
        // the sky has a bright middle and dimmer edges. A flat sky is one colour at every mip and
        // the comparison would be vacuous.
        let Some(mut app) = scene(backend, 4.0, [0.0, 0.0, 1.0]) else {
            continue;
        };
        set_sky(&mut app, |s| s.atmosphere = 1.0);
        set(&mut app, |s| s.debug_view = 9);
        app.update();
        app.update();
        let frame = frame(&mut app);
        // The debug view puts the fine mip on the left half and the light read from the coarse one
        // on the right, so the two sides of the middle of the frame both look at the sun. The first
        // mip holds the sun's glow there; the last mip holds the mean of the half of the sky around
        // it, which is dimmer.
        let fine = luminance(frame.pixel(SIZE / 2 - 2, SIZE / 2));
        let coarse = luminance(frame.pixel(SIZE / 2 + 1, SIZE / 2));
        println!("{backend:?}: towards the sun the first mip is {fine}, the last {coarse}");
        assert!(
            coarse + 8 < fine,
            "{backend:?}: the coarse mip spreads the glow out, {coarse} against {fine}"
        );
    }
}

#[test]
fn a_transparent_surface_takes_the_suns_shadow() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // A caster between the sun and a see-through receiver, lit by the sun alone. The sun comes
        // from up and to the left of the camera, so the caster's shadow lands on the middle of the
        // side of the ball the camera sees, beside the caster and not behind it. With shadows on,
        // the sun's contribution to the receiver has to drop; with them off it must not.
        let build = |strength: f32| -> Option<App> {
            let glass = Material {
                base_color: [0.8, 0.8, 0.8, 0.6],
                blend: Material::BLEND,
                roughness: 0.9,
                ..Material::default()
            };
            let mut app = scene_in(
                new_app(backend, SIZE)?,
                sphere_mesh(),
                glass,
                Transform::IDENTITY,
                4.0,
                [1.0, -1.0, -1.0],
            );
            // A caster between the sun and the ball.
            let caster = Material {
                base_color: [0.5, 0.5, 0.5, 1.0],
                roughness: 0.9,
                ..Material::default()
            };
            let mesh = spawn_mesh(&mut app.registry, &sphere_mesh());
            let material = app.registry.spawn((caster,));
            app.registry.spawn((
                Transform {
                    translation: [-0.8, 0.8, 1.8],
                    rotation: [0.0, 0.0, 0.0, 1.0],
                    scale: [0.3, 0.3, 0.3],
                },
                MeshInstance {
                    mesh: Some(mesh),
                    material: Some(material),
                },
            ));
            set_shadow_strength(&mut app, strength);
            set_shadow_distance(&mut app, 12.0);
            set_fx(&mut app, |fx| {
                fx.bloom.bloom_intensity = 0.0;
            });
            app.update();
            app.update();
            Some(app)
        };
        let (Some(mut cut), Some(mut lit)) = (build(1.0), build(0.0)) else {
            continue;
        };
        let (a, b) = (frame(&mut cut), frame(&mut lit));
        let darkened = (0..SIZE)
            .flat_map(|y| (0..SIZE).map(move |x| (x, y)))
            .filter(|&(x, y)| luminance(a.pixel(x, y)) + 12 < luminance(b.pixel(x, y)))
            .count();
        println!("{backend:?}: {darkened} pixels on the glass are shadowed by the caster");
        assert!(
            darkened > 20,
            "{backend:?}: the sun's shadow reaches the see-through surface, {darkened} pixels"
        );
    }
}

#[test]
fn a_point_light_lights_a_transparent_surface_through_it() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // A green point light in front of a see-through ball, against the same light far away. No
        // sun and no ambient, so any green at all comes from the point light.
        let build = |light_z: f32| -> Option<App> {
            let glass = Material {
                base_color: [0.2, 0.2, 0.2, 0.6],
                blend: Material::BLEND,
                roughness: 0.9,
                ..Material::default()
            };
            let mut app = scene_in(
                new_app(backend, SIZE)?,
                sphere_mesh(),
                glass,
                Transform::IDENTITY,
                4.0,
                [0.0, 0.0, -1.0],
            );
            let mut suns = vec![];
            app.registry
                .query::<(luna_ecs::Entity, &DirectionalLight)>()
                .for_each(&mut app.registry, |(e, _)| suns.push(e));
            for e in suns {
                app.registry
                    .get_mut::<DirectionalLight>(e)
                    .unwrap()
                    .illuminance = 0.0;
            }
            app.registry.spawn((
                PointLight {
                    color: [0.1, 0.9, 0.1],
                    intensity: 24.0,
                    range: 6.0,
                    ..PointLight::default()
                },
                Transform::from_translation([0.0, 0.0, light_z]),
            ));
            set_fx(&mut app, |fx| {
                fx.bloom.bloom_intensity = 0.0;
            });
            black_sky(&mut app);
            app.update();
            app.update();
            Some(app)
        };
        let (Some(mut near), Some(mut far)) = (build(3.0), build(100.0)) else {
            continue;
        };
        let lamps = stats(&mut near)["lights"].clone();
        let (a, b) = (center(&frame(&mut near)), center(&frame(&mut far)));
        println!("{backend:?}: {lamps} lights, near lamp {a:?}, far lamp {b:?}");
        assert!(
            a[1] > b[1] + 20,
            "{backend:?}: the near lamp lights the glass green, {a:?} against {b:?}"
        );
    }
}

#[test]
fn a_second_directional_light_lights_a_transparent_surface() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // A see-through ball under two directional lights: the scene's own, which gives off
        // nothing here, and a red one beside it. No ambient, so any red the ball gains when the
        // second one is turned on is that light on the glass.
        let build = |second: f32| -> Option<[u8; 4]> {
            let glass = Material {
                base_color: [0.2, 0.2, 0.2, 0.6],
                blend: Material::BLEND,
                roughness: 0.9,
                ..Material::default()
            };
            let mut app = scene_in(
                new_app(backend, SIZE)?,
                sphere_mesh(),
                glass,
                Transform::IDENTITY,
                4.0,
                [0.0, 0.0, -1.0],
            );
            let mut suns = vec![];
            app.registry
                .query::<(luna_ecs::Entity, &DirectionalLight)>()
                .for_each(&mut app.registry, |(e, _)| suns.push(e));
            for e in suns {
                app.registry
                    .get_mut::<DirectionalLight>(e)
                    .unwrap()
                    .illuminance = 0.0;
            }
            app.registry.spawn((
                Transform::looking_along([0.0, 0.0, -1.0]),
                DirectionalLight {
                    color: [1.0, 0.1, 0.1],
                    illuminance: second,
                    ..DirectionalLight::default()
                },
            ));
            set_fx(&mut app, |fx| {
                fx.bloom.bloom_intensity = 0.0;
            });
            black_sky(&mut app);
            app.update();
            app.update();
            Some(center(&frame(&mut app)))
        };
        let (Some(off), Some(on)) = (build(0.0), build(3.0)) else {
            continue;
        };
        println!("{backend:?}: the glass with the second light off {off:?}, on {on:?}");
        assert!(
            on[0] > off[0] + 20,
            "{backend:?}: the second directional light lights the glass red, {on:?} against {off:?}"
        );
    }
}

#[test]
fn sharpening_steepens_the_edge_between_the_ball_and_the_sky() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        let build = |sharpen: f32| -> Option<App> {
            let material = Material {
                base_color: [0.9, 0.2, 0.2, 1.0],
                roughness: 0.6,
                ..Material::default()
            };
            let mut app = scene_in(
                new_app(backend, SIZE)?,
                sphere_mesh(),
                material,
                Transform::IDENTITY,
                4.0,
                [0.0, 0.0, -1.0],
            );
            set_fx(&mut app, |fx| fx.bloom.bloom_intensity = 0.0);
            set_fx(&mut app, |fx| fx.antialiasing.sharpen = sharpen);
            app.update();
            app.update();
            Some(app)
        };
        let (Some(mut plain), Some(mut crisp)) = (build(0.0), build(1.0)) else {
            continue;
        };
        let (a, b) = (frame(&mut plain), frame(&mut crisp));
        // The steepest step between neighbouring pixels along the row through the middle: an edge
        // that gets sharper makes that step larger.
        let steepest = |image: &Image| {
            (1..SIZE - 1)
                .map(|x| {
                    let l = luminance(image.pixel(x - 1, SIZE / 2));
                    let r = luminance(image.pixel(x + 1, SIZE / 2));
                    l.abs_diff(r)
                })
                .max()
                .unwrap_or(0)
        };
        let (before, after) = (steepest(&a), steepest(&b));
        println!("{backend:?}: the steepest step is {before} unsharpened and {after} sharpened");
        assert!(
            after > before,
            "{backend:?}: sharpening steepens the edge, {after} against {before}"
        );
    }
}

#[test]
fn sharpening_a_full_size_frame_is_limited_by_the_contrast_around_each_pixel() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        let amount = 2.0;
        let (Some(plain), Some(crisp)) = (
            scaled_up_ball(backend, 1.0, 0.0),
            scaled_up_ball(backend, 1.0, amount),
        ) else {
            continue;
        };
        // The filter a frame drawn smaller is sharpened with never moves a pixel by more than a
        // quarter of the spread among it and the four around it, times the amount: a frame drawn
        // at full size is sharpened by the same filter, so it keeps the same limit.
        let (mut moved, mut over, mut worst) = (0, 0, 0.0f32);
        for y in 1..SIZE - 1 {
            for x in 1..SIZE - 1 {
                let cross = [(x, y), (x - 1, y), (x + 1, y), (x, y - 1), (x, y + 1)];
                for c in 0..3 {
                    let around = cross.map(|(x, y)| plain.pixel(x, y)[c]);
                    let spread = around.iter().max().unwrap() - around.iter().min().unwrap();
                    let limit = 0.25 * amount * spread as f32 + 1.0;
                    let step = plain.pixel(x, y)[c].abs_diff(crisp.pixel(x, y)[c]) as f32;
                    moved += (step > 0.0) as u32;
                    over += (step > limit) as u32;
                    worst = worst.max(step - limit);
                }
            }
        }
        println!(
            "{backend:?}: sharpening moves {moved} values, {over} of them past the limit, the \
             worst by {worst}"
        );
        assert!(moved > 100, "{backend:?}: nothing was sharpened");
        assert_eq!(over, 0, "{backend:?}: the worst is {worst} past its limit");
    }
}

#[test]
fn a_data_view_is_not_sharpened_and_scales_up_without_mixing_its_values() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        let clusters = |render_scale: f32, sharpen: f32| {
            let mut app = scene(backend, 3.0, [0.0, 0.0, -1.0])?;
            set(&mut app, |s| {
                s.debug_view = DebugView::Clusters as u32;
                s.render_scale = render_scale;
            });
            set_fx(&mut app, |fx| fx.antialiasing.sharpen = sharpen);
            app.update();
            app.update();
            Some(frame(&mut app))
        };
        let (Some(plain), Some(sharpened), Some(half)) =
            (clusters(1.0, 0.0), clusters(1.0, 2.0), clusters(0.5, 2.0))
        else {
            continue;
        };
        assert_eq!(
            differing(&plain, &sharpened),
            0,
            "{backend:?}: sharpening changed a view that shows data"
        );
        // Drawn at half size, each pixel of the frame is a block of four of the image: a filter
        // that mixed neighbours would put colours between two clusters' that stand for neither.
        let mut mixed = 0;
        for y in (0..SIZE).step_by(2) {
            for x in (0..SIZE).step_by(2) {
                let block = [(x, y), (x + 1, y), (x, y + 1), (x + 1, y + 1)];
                mixed += block
                    .iter()
                    .any(|&(bx, by)| half.pixel(bx, by) != half.pixel(x, y))
                    as u32;
            }
        }
        // And the view still shows the ball against the sky.
        let colours: std::collections::BTreeSet<[u8; 4]> = (0..SIZE * SIZE)
            .map(|i| half.pixel(i % SIZE, i / SIZE))
            .collect();
        println!(
            "{backend:?}: {mixed} blocks hold a mixed colour, {} colours in all",
            colours.len()
        );
        assert!(colours.len() > 1, "{backend:?}: {colours:?}");
        assert_eq!(mixed, 0, "{backend:?}: the scale-up mixed cluster colours");
    }
}

#[test]
fn the_depth_view_tells_a_surface_forty_meters_away_from_the_sky() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // A ball large enough to cover the middle of the frame from forty meters.
        let Some(mut app) = scene_with(
            backend,
            SIZE,
            sphere_mesh(),
            Transform {
                scale: [10.0; 3],
                ..Transform::IDENTITY
            },
            50.0,
            [0.0, 0.0, -1.0],
        ) else {
            continue;
        };
        set(&mut app, |s| s.debug_view = DebugView::Depth as u32);
        app.update();
        app.update();
        let image = frame(&mut app);
        let (ball, sky) = (center(&image), image.pixel(2, 2));
        println!("{backend:?}: a ball forty meters away {ball:?}, the sky {sky:?}");
        assert!(sky[0] < 8, "{backend:?}: the sky is black, {sky:?}");
        // The fourth root of near / distance, 0.05 / 40, is 0.19: a grey of about 120.
        assert!(
            (100..=140).contains(&ball[0]),
            "{backend:?}: the ball stands out from the sky, {ball:?}"
        );
    }
}

#[test]
fn the_depth_view_shows_the_ball_brighter_nearer_and_the_sky_black() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        let build = |distance: f32| -> Option<App> {
            let material = Material {
                base_color: [0.8, 0.8, 0.8, 1.0],
                roughness: 0.6,
                ..Material::default()
            };
            let mut app = scene_in(
                new_app(backend, SIZE)?,
                sphere_mesh(),
                material,
                Transform::IDENTITY,
                distance,
                [0.0, 0.0, -1.0],
            );
            set(&mut app, |s| s.debug_view = DebugView::Depth as u32);
            app.update();
            app.update();
            Some(app)
        };
        let (Some(mut near), Some(mut far)) = (build(3.0), build(9.0)) else {
            continue;
        };
        let (a, b) = (frame(&mut near), frame(&mut far));
        let (close, distant) = (center(&a), center(&b));
        let sky = a.pixel(2, 2);
        println!("{backend:?}: near {close:?}, far {distant:?}, sky {sky:?}");
        // Reverse-Z holds 1 at the near plane, so the closer ball is the brighter one.
        assert!(
            close[0] > distant[0] + 20,
            "{backend:?}: the nearer ball is brighter, {close:?} against {distant:?}"
        );
        assert_eq!(
            (close[0], close[1], close[2]),
            (close[0], close[0], close[0]),
            "{backend:?}: the view is grey, {close:?}"
        );
        assert!(
            sky[0] < 8,
            "{backend:?}: nothing was drawn in the corner, {sky:?}"
        );
    }
}

#[test]
fn overlapping_see_through_surfaces_resolve_the_same_way_every_frame() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        let blue = Material {
            base_color: [0.0, 0.0, 0.9, 0.8],
            blend: Material::BLEND,
            roughness: 1.0,
            ..Material::default()
        };
        let red = Material {
            base_color: [0.9, 0.0, 0.0, 0.8],
            blend: Material::BLEND,
            roughness: 1.0,
            ..Material::default()
        };
        let Some(app) = new_app(backend, SIZE) else {
            continue;
        };
        let mut app = scene_in(
            app,
            sphere_mesh(),
            red,
            Transform {
                translation: [0.0, 0.0, 0.5],
                rotation: [0.0, 0.0, 0.0, 1.0],
                scale: [2.0, 2.0, 2.0],
            },
            4.0,
            [0.0, 0.0, -1.0],
        );
        let mesh = spawn_mesh(&mut app.registry, &sphere_mesh());
        let material = app.registry.spawn((blue,));
        app.registry.spawn((
            Transform {
                translation: [0.0, 0.0, -0.5],
                rotation: [0.0, 0.0, 0.0, 1.0],
                scale: [1.2, 1.2, 1.2],
            },
            MeshInstance {
                mesh: Some(mesh),
                material: Some(material),
            },
        ));
        set_fx(&mut app, |fx| {
            fx.bloom.bloom_intensity = 0.0;
        });
        black_sky(&mut app);
        app.update();
        app.update();
        let mut seen = vec![];
        for _ in 0..4 {
            seen.push(center(&frame(&mut app)));
        }
        println!("{backend:?}: four frames give {seen:?}");
        assert!(
            seen.windows(2).all(|w| w[0] == w[1]),
            "{backend:?}: the pair resolves the same way each frame, {seen:?}"
        );
    }
}

#[test]
fn a_half_size_render_antialiases_at_the_frames_own_size_before_scaling_up() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // FXAA reads by pixel index, so it has to run where the frame is, not where the target is;
        // the scale-up is the last pass. Both together are what a game with a low render scale and
        // antialiasing on actually runs.
        let material = Material {
            base_color: [0.9, 0.2, 0.2, 1.0],
            roughness: 0.6,
            ..Material::default()
        };
        let Some(app) = new_app(backend, SIZE) else {
            continue;
        };
        let mut app = scene_in(
            app,
            sphere_mesh(),
            material,
            Transform::IDENTITY,
            4.0,
            [0.0, 0.0, -1.0],
        );
        set(&mut app, |s| s.render_scale = 0.5);
        set_fx(&mut app, |fx| fx.antialiasing.antialiasing = 1);
        app.update();
        app.update();
        let image = frame(&mut app);
        let c = center(&image);
        println!(
            "{backend:?}: {:?} at half scale with FXAA, {}x{}",
            c, image.width, image.height
        );
        assert_eq!(
            (image.width, image.height),
            (SIZE, SIZE),
            "{backend:?}: the image keeps the target's size"
        );
        assert!(
            c[0] > c[1] + 20 && c[0] > c[2] + 20,
            "{backend:?}: the ball is still red, {c:?}"
        );
    }
}

#[test]
fn a_cascade_fades_into_the_next_a_pixel_at_a_time_and_never_outside_a_band() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // A floor of small balls running away from the camera, dense enough that some of them fall
        // in a cascade's fade band. The cascades view names those pixels, so the fade is asserted
        // where it is and not by guessing geometry: with the band off and on, those pixels change
        // and no other pixel may.
        let build = |blend: f32, view: DebugView| -> Option<App> {
            let material = Material {
                base_color: [0.8, 0.8, 0.8, 1.0],
                roughness: 0.7,
                ..Material::default()
            };
            let mut app = scene_in(
                new_app(backend, SIZE)?,
                sphere_mesh(),
                material,
                Transform::IDENTITY,
                2.0,
                [0.0, 0.0, -1.0],
            );
            let mesh = spawn_mesh(&mut app.registry, &sphere_mesh());
            let m = app.registry.spawn((material,));
            for i in 1..26 {
                let z = -0.5 * i as f32;
                app.registry.spawn((
                    Transform {
                        translation: [0.0, 0.0, z],
                        rotation: [0.0, 0.0, 0.0, 1.0],
                        scale: [0.35, 0.35, 0.35],
                    },
                    MeshInstance {
                        mesh: Some(mesh),
                        material: Some(m),
                    },
                ));
            }
            set_shadow_strength(&mut app, 1.0);
            set_shadow_distance(&mut app, 12.0);
            set_shadow_blend(&mut app, blend);
            set(&mut app, |s| {
                s.debug_view = view as u32;
            });
            app.update();
            app.update();
            Some(app)
        };
        let (Some(mut named), Some(mut cut), Some(mut faded)) = (
            build(0.1, DebugView::Cascades),
            build(0.0, DebugView::Lit),
            build(0.1, DebugView::Lit),
        ) else {
            continue;
        };
        let band = frame(&mut named);
        // Green is the share of the fade, shown as it was written, so any green above a few levels
        // is a pixel inside a band -- on a surface, which the view gives no blue; the sky has both.
        let in_band = |x: u32, y: u32| band.pixel(x, y)[1] > 40 && band.pixel(x, y)[2] < 10;
        let marked = (0..SIZE)
            .flat_map(|y| (0..SIZE).map(move |x| (x, y)))
            .filter(|&(x, y)| in_band(x, y))
            .count();
        let (a, b) = (frame(&mut cut), frame(&mut faded));
        let mut changed_in = 0;
        let mut changed_out = 0;
        for y in 0..SIZE {
            for x in 0..SIZE {
                if a.pixel(x, y) == b.pixel(x, y) {
                    continue;
                }
                match in_band(x, y) {
                    true => changed_in += 1,
                    false => changed_out += 1,
                }
            }
        }
        // The fade weight itself is graded, which is what makes the switch from one cascade to the
        // next a ramp: the bands hold many distinct values between 0 and full, not one. Where the two
        // cascades agree the fade changes no pixel -- on these scenes they agree almost everywhere,
        // because both maps hold the same casters and the filter hides the density difference -- so
        // this asserts the weight and the reach, not a difference in the image.
        let mut weights = std::collections::BTreeSet::new();
        for y in 0..SIZE {
            for x in 0..SIZE {
                if in_band(x, y) {
                    weights.insert(band.pixel(x, y)[1]);
                }
            }
        }
        println!(
            "{backend:?}: {marked} pixels in a band over {} weights, {changed_in} of them change \
             with the fade, {changed_out} outside it",
            weights.len()
        );
        assert!(
            marked > 40,
            "{backend:?}: some of the balls fall in a fade band, {marked} pixels"
        );
        assert!(
            weights.len() > 16,
            "{backend:?}: the fade is a ramp, {} weights",
            weights.len()
        );
        // Turning the fade on must not reach anything outside the bands: a cascade's own range is
        // what fades, so a pixel in no band is shaded exactly as it was.
        assert_eq!(
            changed_out, 0,
            "{backend:?}: and nothing outside the bands changes"
        );
    }
}

#[test]
fn the_fade_mixes_in_the_next_cascade_where_the_two_disagree() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // A wall five and a half meters ahead, facing the camera, with a ball's shadow thrown
        // across it from the side. A range of twelve meters ends the third cascade at six, and a
        // fade over half of that cascade's range reaches back to four and a half, so the middle of
        // the wall is inside the band. The next cascade is half as fine, so the edge of the shadow
        // is twice as soft in it: along that edge the two disagree, and the fade has to show it.
        let build = |blend: f32, view: DebugView| -> Option<App> {
            let mut app = new_app(backend, WALL_SIZE)?;
            let mesh = Some(spawn_mesh(&mut app.registry, &sphere_mesh()));
            let material = Some(app.registry.spawn((Material {
                base_color: [0.8, 0.8, 0.8, 1.0],
                roughness: 0.7,
                ..Material::default()
            },)));
            app.registry.spawn((
                Transform::IDENTITY,
                Camera {
                    fov_y: FOV,
                    near: NEAR,
                    active: 1,
                    target: None,
                },
            ));
            app.registry.spawn((
                Transform {
                    translation: [0.0, 0.0, -5.55],
                    rotation: [0.0, 0.0, 0.0, 1.0],
                    scale: [8.0, 8.0, 0.05],
                },
                MeshInstance { mesh, material },
            ));
            app.registry.spawn((
                Transform {
                    translation: [-0.6, 0.0, -4.5],
                    rotation: [0.0, 0.0, 0.0, 1.0],
                    scale: [0.5, 0.5, 0.5],
                },
                MeshInstance { mesh, material },
            ));
            app.registry.spawn((
                Transform::looking_along([1.0, 0.0, -1.0]),
                DirectionalLight {
                    color: [1.0; 3],
                    illuminance: 3.0,
                    ..DirectionalLight::default()
                },
            ));
            set_shadow_strength(&mut app, 1.0);
            set_shadow_distance(&mut app, 12.0);
            set_fx(&mut app, |fx| {
                fx.bloom.bloom_intensity = 0.0;
            });
            set_shadow_blend(&mut app, blend);
            set(&mut app, |s| {
                s.debug_view = view as u32;
            });
            app.update();
            app.update();
            Some(app)
        };
        let (Some(mut named), Some(mut cut), Some(mut faded)) = (
            build(0.5, DebugView::Cascades),
            build(0.0, DebugView::Lit),
            build(0.5, DebugView::Lit),
        ) else {
            continue;
        };
        let band = frame(&mut named);
        // The view writes the fade in green and nothing in blue; the sky has blue, so it is not
        // mistaken for a band.
        let in_band = |x: u32, y: u32| {
            let p = band.pixel(x, y);
            p[1] > 40 && p[2] < 10
        };
        let (a, b) = (frame(&mut cut), frame(&mut faded));
        let (mut marked, mut changed_in, mut changed_out) = (0, 0, 0);
        for y in 0..WALL_SIZE {
            for x in 0..WALL_SIZE {
                marked += u32::from(in_band(x, y));
                if a.pixel(x, y) == b.pixel(x, y) {
                    continue;
                }
                match in_band(x, y) {
                    true => changed_in += 1,
                    false => changed_out += 1,
                }
            }
        }
        println!(
            "{backend:?}: {marked} pixels of the wall in the band, {changed_in} of them change \
             with the fade, {changed_out} outside it"
        );
        assert!(
            marked > 1000,
            "{backend:?}: the middle of the wall is in the band, {marked} pixels"
        );
        assert!(
            changed_in > 20,
            "{backend:?}: the shadow's edge takes the next cascade's softness, {changed_in} pixels"
        );
        assert_eq!(
            changed_out, 0,
            "{backend:?}: and nothing outside the band changes"
        );
    }
}

#[test]
fn the_cascades_view_gives_the_nearest_cascade_a_colour_of_its_own() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        let Some(mut app) = scene(backend, 2.0, [0.0, 0.0, -1.0]) else {
            continue;
        };
        set_shadow_strength(&mut app, 1.0);
        set_shadow_distance(&mut app, 40.0);
        set_shadow_blend(&mut app, 0.0);
        set(&mut app, |s| {
            s.debug_view = DebugView::Cascades as u32;
        });
        app.update();
        app.update();
        let ball = center(&frame(&mut app));
        println!("{backend:?}: the ball, a meter off in the first of four cascades, is {ball:?}");
        // A quarter of full red, which is 137 once encoded, and no green outside a fade.
        assert!(
            (127..=147).contains(&ball[0]) && ball[1] == 0 && ball[2] == 0,
            "{backend:?}: the nearest cascade is a quarter red, {ball:?}"
        );
    }
}

#[test]
fn the_cascades_debug_view_paints_a_pixels_cascade_by_its_distance() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // A long floor of balls running away from the camera, with a range whose splits land between
        // them, so the view has to show more than one cascade.
        let Some(app) = new_app(backend, SIZE) else {
            continue;
        };
        let material = Material {
            base_color: [0.8, 0.8, 0.8, 1.0],
            roughness: 0.7,
            ..Material::default()
        };
        let mut app = scene_in(
            app,
            sphere_mesh(),
            material,
            Transform::IDENTITY,
            2.0,
            [0.0, 0.0, -1.0],
        );
        let mesh = spawn_mesh(&mut app.registry, &sphere_mesh());
        let material = app.registry.spawn((material,));
        for i in 1..6 {
            let z = -2.5 * i as f32;
            app.registry.spawn((
                Transform {
                    translation: [0.0, 0.0, z],
                    rotation: [0.0, 0.0, 0.0, 1.0],
                    scale: [0.6, 0.6, 0.6],
                },
                MeshInstance {
                    mesh: Some(mesh),
                    material: Some(material),
                },
            ));
        }
        set_shadow_strength(&mut app, 1.0);
        set_shadow_distance(&mut app, 12.0);
        set(&mut app, |s| s.debug_view = DebugView::Cascades as u32);
        app.update();
        app.update();
        let image = frame(&mut app);
        // Red rises with the cascade index, so a scene spanning more than one cascade shows more
        // than one red value. The fade rides in green and is 0 until a blend width is set, so this
        // measures the cascade and not the fade.
        let mut reds = std::collections::BTreeSet::new();
        for y in 0..SIZE {
            for x in 0..SIZE {
                reds.insert(image.pixel(x, y)[0]);
            }
        }
        println!("{backend:?}: cascades view shows red levels {reds:?}");
        assert!(
            reds.len() >= 2,
            "{backend:?}: the view distinguishes the cascades, {reds:?}"
        );
    }
}

/// A flat light grey wall facing the camera three meters away and filling the frame, lit by a sun
/// travelling along `light`, with no shadow and no bloom.
fn decal_wall(backend: Backend, wall: Material, light: [f32; 3]) -> Option<App> {
    let app = new_app(backend, SIZE)?;
    let mut app = scene_in(app, box_mesh(), wall, FACING_WALL, 3.0, light);
    set_shadow_strength(&mut app, 0.0);
    set_fx(&mut app, |fx| fx.bloom.bloom_intensity = 0.0);
    Some(app)
}

const WALL: Material = Material {
    base_color: [0.9, 0.9, 0.9, 1.0],
    roughness: 0.8,
    ..RED_MATERIAL
};

/// A decal of `material` in a box centred on `centre` with half extents `half`, facing the camera
/// of `decal_wall`.
fn decal_box(
    app: &mut App,
    centre: [f32; 3],
    half: [f32; 3],
    material: Material,
    decal: Decal,
) -> luna_ecs::Entity {
    let material = Some(app.registry.spawn((material,)));
    let pose = Transform {
        translation: centre,
        rotation: [0.0, 0.0, 0.0, 1.0],
        scale: half,
    };
    app.registry.spawn((pose, Decal { material, ..decal }))
}

/// The pixel that shows the point (`x`, `y`) of the plane of `decal_wall`'s wall.
fn wall_pixel(x: f32, y: f32) -> (u32, u32) {
    let scale = 1.0 / (FOV / 2.0).tan();
    let ndc = (x / 3.0 * scale, y / 3.0 * scale);
    let px = (ndc.0 * 0.5 + 0.5) * SIZE as f32;
    let py = (0.5 - ndc.1 * 0.5) * SIZE as f32;
    (px as u32, py as u32)
}

fn at(image: &Image, (x, y): (u32, u32)) -> [u8; 4] {
    image.pixel(x, y)
}

/// How much greener than red and blue a pixel is.
fn greener(p: [u8; 4]) -> i32 {
    i32::from(p[1]) - i32::from(p[0].max(p[2]))
}

#[test]
fn a_decal_paints_its_material_image_through_its_box_by_the_image_alpha() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // An image whose left half is green and whose right half has no alpha, laid over a two
        // meter square in the middle of the wall: the left half of the square turns green, the
        // right half and everything outside the box keep the wall's colour.
        let paint = |fade: f32, depth: f32| -> Option<Image> {
            let mut app = decal_wall(backend, WALL, [0.3, -0.4, -1.0])?;
            let texels: Vec<u8> = (0..16 * 16)
                .flat_map(|i| [20, 220, 20, if i % 16 < 8 { 255 } else { 0 }])
                .collect();
            let image = spawn_texture(&mut app.registry, 16, 16, texels);
            let material = Material {
                base_color: [1.0; 4],
                base_color_tex: Some(image),
                ..Material::default()
            };
            let decal = Decal {
                channels: Decal::ALBEDO,
                fade,
                ..Decal::default()
            };
            decal_box(
                &mut app,
                [0.0, 0.0, depth],
                [1.0, 1.0, 0.5],
                material,
                decal,
            );
            app.update();
            app.update();
            Some(frame(&mut app))
        };
        let Some(mut bare) = decal_wall(backend, WALL, [0.3, -0.4, -1.0]) else {
            continue;
        };
        bare.update();
        let bare = frame(&mut bare);
        let (full, faded) = (paint(0.0, 0.0).unwrap(), paint(1.0, 0.25).unwrap());
        let (left, right, outside) = (
            wall_pixel(-0.5, 0.2),
            wall_pixel(0.5, 0.2),
            wall_pixel(1.5, 0.2),
        );
        println!(
            "{backend:?}: left {:?} on {:?}, half faded {:?}; right {:?} on {:?}; outside {:?} on {:?}",
            at(&full, left),
            at(&bare, left),
            at(&faded, left),
            at(&full, right),
            at(&bare, right),
            at(&full, outside),
            at(&bare, outside),
        );
        assert!(
            greener(at(&full, left)) > greener(at(&bare, left)) + 100,
            "{backend:?}: the image's opaque half paints the wall"
        );
        assert_eq!(
            at(&full, right),
            at(&bare, right),
            "{backend:?}: where the image has no alpha the wall keeps its colour"
        );
        assert_eq!(
            at(&full, outside),
            at(&bare, outside),
            "{backend:?}: outside the box the wall keeps its colour"
        );
        // The wall lies half way from the box's middle to its end, and the whole half fades.
        let (g_bare, g_half, g_full) = (
            greener(at(&bare, left)),
            greener(at(&faded, left)),
            greener(at(&full, left)),
        );
        assert!(
            g_half > g_bare + 20 && g_half + 20 < g_full,
            "{backend:?}: half way into the fade the decal is half there, {g_half} between \
             {g_bare} and {g_full}"
        );
    }
}

#[test]
fn a_decal_normal_image_bends_the_light_of_a_flat_wall_and_its_roughness_moves_the_highlight() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // The sun comes from the right: a normal image tilted right turns the wall towards it and
        // one tilted left away from it. The decal writes the normal alone.
        let tilted = |texel: [u8; 4]| -> Option<[u8; 4]> {
            let mut app = decal_wall(backend, WALL, [-1.0, 0.0, -1.0])?;
            if texel[3] > 0 {
                let image = spawn_texture(&mut app.registry, 4, 4, texel.repeat(16));
                let material = Material {
                    base_color: [0.1, 0.9, 0.1, 1.0],
                    normal_tex: Some(image),
                    ..Material::default()
                };
                let decal = Decal {
                    channels: Decal::NORMAL,
                    ..Decal::default()
                };
                decal_box(&mut app, [0.0; 3], [1.0, 1.0, 0.5], material, decal);
            }
            Some(middle_after_two_frames(&mut app))
        };
        let Some(flat) = tilted([0; 4]) else {
            continue;
        };
        let (right, left) = (
            tilted([191, 128, 238, 255]).unwrap(),
            tilted([64, 128, 238, 255]).unwrap(),
        );
        println!("{backend:?}: flat {flat:?}, tilted right {right:?}, tilted left {left:?}");
        assert!(
            luminance(right) > luminance(flat) + 15,
            "{backend:?}: turned towards the sun the wall is brighter, {right:?} against {flat:?}"
        );
        assert!(
            luminance(left) + 15 < luminance(flat),
            "{backend:?}: turned away from it darker, {left:?} against {flat:?}"
        );
        assert!(
            greener(right) < 10,
            "{backend:?}: and the green base colour is not written, {right:?}"
        );

        // The sun comes from behind the eye, so the middle of the wall mirrors it: a smooth decal
        // there shows a highlight the rough wall spreads out.
        let smooth = |roughness: Option<f32>| -> Option<[u8; 4]> {
            let mut app = decal_wall(backend, WALL, [0.0, 0.0, -1.0])?;
            if let Some(roughness) = roughness {
                let material = Material {
                    base_color: [0.1, 0.9, 0.1, 1.0],
                    roughness,
                    ..Material::default()
                };
                let decal = Decal {
                    channels: Decal::ROUGHNESS_METALNESS,
                    ..Decal::default()
                };
                decal_box(&mut app, [0.0; 3], [1.0, 1.0, 0.5], material, decal);
            }
            Some(middle_after_two_frames(&mut app))
        };
        let (rough, shiny) = (smooth(None).unwrap(), smooth(Some(0.15)).unwrap());
        println!("{backend:?}: rough wall {rough:?}, smooth decal {shiny:?}");
        assert!(
            luminance(shiny) > luminance(rough) + 30,
            "{backend:?}: the smooth decal's highlight is brighter, {shiny:?} against {rough:?}"
        );
        assert!(
            greener(shiny) < 10,
            "{backend:?}: and its colour is not written, {shiny:?}"
        );
    }
}

#[test]
fn overlapping_decals_land_by_order_then_entity_and_a_removed_one_reorders_none() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        let Some(mut app) = decal_wall(backend, WALL, [0.3, -0.4, -1.0]) else {
            continue;
        };
        let bare = middle_after_two_frames(&mut app);
        let paint = |app: &mut App, base_color: [f32; 4], order: i32| {
            let material = Material {
                base_color,
                ..Material::default()
            };
            let decal = Decal {
                channels: Decal::ALBEDO,
                order,
                ..Decal::default()
            };
            decal_box(app, [0.0; 3], [1.0, 1.0, 0.5], material, decal)
        };
        // Three at the same order land by entity, green last.
        let red = paint(&mut app, [0.9, 0.1, 0.1, 1.0], 0);
        let blue = paint(&mut app, [0.1, 0.1, 0.9, 1.0], 0);
        let green = paint(&mut app, [0.1, 0.9, 0.1, 1.0], 0);
        let all = middle_after_two_frames(&mut app);
        // The first one goes, which moves the others in the Registry's storage, not in the order.
        app.registry.despawn(red);
        let two = middle_after_two_frames(&mut app);
        // A higher order lands over a later entity.
        app.registry.get_mut::<Decal>(blue).unwrap().order = 1;
        let raised = middle_after_two_frames(&mut app);
        app.registry.despawn(blue);
        app.registry.despawn(green);
        let none = middle_after_two_frames(&mut app);
        println!(
            "{backend:?}: bare {bare:?}, all three {all:?}, red gone {two:?}, blue raised \
             {raised:?}, none {none:?}"
        );
        assert!(
            greener(all) > 40,
            "{backend:?}: the last entity lands last, {all:?}"
        );
        assert!(
            greener(two) > 40,
            "{backend:?}: removing a third changes no order, {two:?}"
        );
        let blue_on_top = i32::from(raised[2]) - i32::from(raised[0].max(raised[1])) > 40;
        assert!(
            blue_on_top,
            "{backend:?}: raised above green, blue lands last, {raised:?}"
        );
        assert_eq!(
            none, bare,
            "{backend:?}: with the last decal gone the wall is its own colour again"
        );
    }
}

#[test]
fn a_receiver_that_opts_out_or_is_unlit_takes_no_decal_and_the_albedo_view_shows_decals() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        let green = Material {
            base_color: [0.1, 0.9, 0.1, 1.0],
            roughness: 0.2,
            ..Material::default()
        };
        let decal = Decal {
            channels: Decal::ALBEDO | Decal::ROUGHNESS_METALNESS,
            ..Decal::default()
        };
        let middle = |wall: Material, opt_out: bool, view: DebugView, painted: bool| {
            let mut app = decal_wall(backend, wall, [0.3, -0.4, -1.0])?;
            if opt_out {
                let mut walls = vec![];
                (app.registry.query::<(luna_ecs::Entity, &MeshInstance)>())
                    .for_each(&mut app.registry, |(e, _)| walls.push(e));
                app.registry.insert(walls[0], (NoDecals {},));
            }
            if painted {
                decal_box(&mut app, [0.0; 3], [1.0, 1.0, 0.5], green, decal);
            }
            set(&mut app, |s| s.debug_view = view as u32);
            Some(middle_after_two_frames(&mut app))
        };
        let Some(bare) = middle(WALL, false, DebugView::Lit, false) else {
            continue;
        };
        let lit = |opt_out, painted| middle(WALL, opt_out, DebugView::Lit, painted).unwrap();
        let unlit_wall = Material {
            shading: Material::UNLIT,
            ..WALL
        };
        let unlit = |painted| middle(unlit_wall, false, DebugView::Lit, painted).unwrap();
        let albedo = |painted| middle(WALL, false, DebugView::Albedo, painted).unwrap();
        let (painted, opted_out) = (lit(false, true), lit(true, true));
        let (unlit_bare, unlit_painted) = (unlit(false), unlit(true));
        let (albedo_bare, albedo_painted) = (albedo(false), albedo(true));
        println!(
            "{backend:?}: bare {bare:?}, painted {painted:?}, opted out {opted_out:?}; unlit \
             {unlit_bare:?} and painted {unlit_painted:?}; albedo {albedo_bare:?} and painted \
             {albedo_painted:?}"
        );
        assert!(greener(painted) > 40, "{backend:?}: {painted:?}");
        assert_eq!(
            opted_out, bare,
            "{backend:?}: an instance with no decals is not painted"
        );
        assert_eq!(
            unlit_painted, unlit_bare,
            "{backend:?}: an unlit surface takes no decal"
        );
        assert!(
            greener(albedo_painted) > greener(albedo_bare) + 100,
            "{backend:?}: the albedo view shows the decal, {albedo_painted:?}"
        );
    }
}

#[test]
fn a_decal_emission_adds_light_and_leaves_the_albedo_alone() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // In the dark a decal that writes its emission alone lights the wall red; its blue base
        // colour is not written.
        let middle = |painted: bool, view: DebugView| -> Option<[u8; 4]> {
            let mut app = decal_wall(backend, WALL, [0.3, -0.4, -1.0])?;
            each::<DirectionalLight>(&mut app, |l| l.illuminance = 0.0);
            if painted {
                let material = Material {
                    base_color: [0.1, 0.1, 0.9, 1.0],
                    emissive: [2.0, 0.0, 0.0],
                    ..Material::default()
                };
                let decal = Decal {
                    channels: Decal::EMISSION,
                    ..Decal::default()
                };
                decal_box(&mut app, [0.0; 3], [1.0, 1.0, 0.5], material, decal);
            }
            set(&mut app, |s| s.debug_view = view as u32);
            Some(middle_after_two_frames(&mut app))
        };
        let Some(dark) = middle(false, DebugView::Lit) else {
            continue;
        };
        let glowing = middle(true, DebugView::Lit).unwrap();
        let (albedo_bare, albedo_painted) = (
            middle(false, DebugView::Albedo).unwrap(),
            middle(true, DebugView::Albedo).unwrap(),
        );
        println!(
            "{backend:?}: dark {dark:?}, with the decal's emission {glowing:?}; albedo \
             {albedo_bare:?} and {albedo_painted:?}"
        );
        assert!(
            glowing[0] > dark[0] + 60 && glowing[2] <= dark[2] + 4,
            "{backend:?}: the emission adds red light, {glowing:?} against {dark:?}"
        );
        assert_eq!(
            albedo_painted, albedo_bare,
            "{backend:?}: and the albedo is the wall's"
        );
    }
}

#[test]
fn a_camera_s_target_view_shows_the_decals_the_main_view_shows() {
    // Shows a texture over the output, texel for pixel.
    const SHOW: &str = "
@group(0) @binding(0) var image: texture_2d<f32>;
@fragment
fn fs_main(@builtin(position) p: vec4f) -> @location(0) vec4f {
    return textureLoad(image, vec2i(p.xy), 0);
}";
    let _gpu = one_at_a_time();
    for backend in backends() {
        // An image decal that writes the colour and roughness, under a normal-only one of a
        // higher order: the second view has to paint both, in the same order.
        let Some(mut app) = decal_wall(backend, WALL, [-1.0, -0.4, -1.0]) else {
            continue;
        };
        let texels: Vec<u8> = (0..16 * 16)
            .flat_map(|i| [20, 220, 20, if i % 16 < 8 { 255 } else { 0 }])
            .collect();
        let image = spawn_texture(&mut app.registry, 16, 16, texels);
        let painted = Material {
            base_color: [1.0; 4],
            base_color_tex: Some(image),
            roughness: 0.2,
            ..Material::default()
        };
        let colour = Decal {
            channels: Decal::ALBEDO | Decal::ROUGHNESS_METALNESS,
            ..Decal::default()
        };
        decal_box(&mut app, [0.0; 3], [1.0, 1.0, 0.5], painted, colour);
        let bumps = spawn_texture(&mut app.registry, 4, 4, [191, 128, 238, 255].repeat(16));
        let bent = Material {
            normal_tex: Some(bumps),
            ..Material::default()
        };
        let normal = Decal {
            channels: Decal::NORMAL,
            order: 1,
            ..Decal::default()
        };
        decal_box(&mut app, [0.5, 0.0, 0.0], [1.0, 0.5, 0.5], bent, normal);
        app.update();
        app.update();
        let expected = frame(&mut app);
        // The main camera turns its back on the wall; a second camera where it stood renders into
        // a texture that an overlay pass shows.
        let mut main = None;
        app.registry
            .query::<(luna_ecs::Entity, &Camera)>()
            .for_each(&mut app.registry, |(e, _)| main = Some(e));
        let turned = glam::Quat::from_rotation_y(std::f32::consts::PI).to_array();
        app.registry
            .get_mut::<Transform>(main.unwrap())
            .unwrap()
            .rotation = turned;
        let target = app.registry.spawn((GpuTexture {
            width: SIZE,
            height: SIZE,
            format: GpuTexture::RGBA8,
            usage: GpuTexture::RENDER_TARGET | GpuTexture::SAMPLED,
        },));
        app.registry.spawn((
            Transform::from_translation([0.0, 0.0, 3.0]),
            Camera {
                fov_y: FOV,
                near: NEAR,
                active: 1,
                target: Some(target),
            },
        ));
        let image = [Binding::Resource(target)];
        slot_pass(
            &mut app,
            Slot::Overlay,
            RenderPass::FULLSCREEN,
            SHOW,
            &image,
        );
        app.update();
        app.update();
        assert_eq!(stats(&mut app)["views"], 2, "{backend:?}");
        let shown = frame(&mut app);
        let differing = (0..SIZE * SIZE)
            .filter(|i| {
                let (a, b) = (
                    shown.pixel(i % SIZE, i / SIZE),
                    expected.pixel(i % SIZE, i / SIZE),
                );
                a.iter().zip(b).any(|(x, y)| x.abs_diff(y) > 2)
            })
            .count();
        let (left, bare) = (wall_pixel(-0.5, 0.2), wall_pixel(-1.5, 0.2));
        println!(
            "{backend:?}: {differing} pixels differ; painted {:?} beside {:?}",
            at(&shown, left),
            at(&shown, bare)
        );
        assert!(
            greener(at(&expected, left)) > greener(at(&expected, bare)) + 100,
            "{backend:?}: the main view shows the decal"
        );
        assert_eq!(
            differing, 0,
            "{backend:?}: the target view shows what the main view showed"
        );
    }
}

/// A light grey ball four meters from the camera, lit from the front.
fn decal_ball(backend: Backend) -> Option<App> {
    let material = Material {
        base_color: [0.9, 0.9, 0.9, 1.0],
        roughness: 0.6,
        ..Material::default()
    };
    let mut app = scene_in(
        new_app(backend, SIZE)?,
        sphere_mesh(),
        material,
        Transform::IDENTITY,
        4.0,
        [0.0, 0.0, -1.0],
    );
    set_fx(&mut app, |fx| fx.bloom.bloom_intensity = 0.0);
    Some(app)
}

fn middle_after_two_frames(app: &mut App) -> [u8; 4] {
    app.update();
    app.update();
    center(&frame(app))
}

/// A decal box over the middle of `decal_ball`'s ball, turned by `rotation`.
fn spawn_decal(app: &mut App, rotation: [f32; 4], decal: Decal) -> luna_ecs::Entity {
    let e = app.registry.spawn((Transform {
        translation: [0.0, 0.0, 0.0],
        rotation,
        scale: [1.6, 1.6, 1.0],
    },));
    app.registry.insert(e, (decal,));
    e
}

#[test]
fn a_decal_reaches_a_surface_facing_away_only_as_far_as_its_threshold_allows() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // The box is turned half way round, so its axis points away from the camera and the part of
        // the ball the camera sees faces straight away from it.
        let middle = |normal_threshold: f32| -> Option<[u8; 4]> {
            let mut app = decal_ball(backend)?;
            let material = Some(app.registry.spawn((Material {
                base_color: [0.1, 0.9, 0.1, 1.0],
                ..Material::default()
            },)));
            let decal = Decal {
                material,
                normal_threshold,
                ..Decal::default()
            };
            spawn_decal(&mut app, [0.0, 1.0, 0.0, 0.0], decal);
            Some(middle_after_two_frames(&mut app))
        };
        let Some(mut bare) = decal_ball(backend) else {
            continue;
        };
        let bare = middle_after_two_frames(&mut bare);
        let (Some(strict), Some(through)) = (middle(0.0), middle(1.0)) else {
            continue;
        };
        println!("{backend:?}: bare {bare:?}, threshold 0 {strict:?}, threshold 1 {through:?}");
        assert_eq!(
            strict, bare,
            "{backend:?}: at 0 a surface facing away keeps its colour"
        );
        assert!(
            through[1].saturating_sub(through[0].max(through[2])) > 40,
            "{backend:?}: at 1 the decal paints whatever is inside the box, {through:?}"
        );
    }
}

#[test]
fn a_half_size_render_still_fills_the_target_and_shows_the_scene() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // The frame is drawn at a fraction of the target and the tonemap scales it back up, so the
        // image keeps the target's size while the buffers behind it shrink.
        let build = |scale: f32| -> Option<App> {
            let material = Material {
                base_color: [0.9, 0.2, 0.2, 1.0],
                roughness: 0.6,
                ..Material::default()
            };
            let mut app = scene_in(
                new_app(backend, SIZE)?,
                sphere_mesh(),
                material,
                Transform::IDENTITY,
                4.0,
                [0.0, 0.0, -1.0],
            );
            set(&mut app, |s| s.render_scale = scale);
            app.update();
            app.update();
            Some(app)
        };
        let (Some(full), Some(half)) = (build(1.0), build(0.5)) else {
            continue;
        };
        let (mut full, mut small) = (full, half);
        let (whole, smaller) = (frame(&mut full), frame(&mut small));
        let (a, b) = (center(&whole), center(&smaller));
        println!(
            "{backend:?}: {:?} at full scale and {:?} at half, both {}x{}",
            a, b, smaller.width, smaller.height
        );
        assert_eq!(
            (smaller.width, smaller.height),
            (SIZE, SIZE),
            "{backend:?}: the image keeps the target's size"
        );
        // The ball is still there and still red: scaling the frame down and back up does not empty
        // it, which is what a tonemap that wrote at the smaller size would do.
        assert!(
            b[0] > b[1] + 20 && b[0] > b[2] + 20,
            "{backend:?}: the ball is still red at half scale, {b:?} against {a:?}"
        );
        assert!(
            luminance(b) + 20 > luminance(a),
            "{backend:?}: and it is still lit, {b:?} against {a:?}"
        );
    }
}

#[test]
fn an_unlit_surface_ignores_the_scenes_light_and_a_lit_one_does_not() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // One ball against a black sky, so the centre pixel shows that ball's own shading and not
        // a lit surface behind it, and nothing but the sun lights anything. The scene's own
        // instance is a small ball far away.
        let build = |blend: u32, shading: u32, lit: bool| -> Option<App> {
            let app = new_app(backend, SIZE)?;
            let red = Material {
                base_color: [0.9, 0.1, 0.1, 1.0],
                roughness: 0.7,
                ..Material::default()
            };
            let mut app = scene_in(
                app,
                sphere_mesh(),
                red,
                Transform {
                    translation: [30.0, 0.0, -30.0],
                    rotation: [0.0, 0.0, 0.0, 1.0],
                    scale: [0.2, 0.2, 0.2],
                },
                4.0,
                [0.0, 0.0, -1.0],
            );
            let glass = Material {
                base_color: [0.1, 0.2, 0.9, 0.5],
                blend,
                roughness: 0.2,
                shading,
                ..Material::default()
            };
            let mesh = spawn_mesh(&mut app.registry, &sphere_mesh());
            let material = app.registry.spawn((glass,));
            app.registry.spawn((
                Transform {
                    translation: [0.0, 0.0, 0.0],
                    rotation: [0.0, 0.0, 0.0, 1.0],
                    scale: [1.6, 1.6, 1.6],
                },
                MeshInstance {
                    mesh: Some(mesh),
                    material: Some(material),
                },
            ));
            let mut suns = vec![];
            app.registry
                .query::<(luna_ecs::Entity, &DirectionalLight)>()
                .for_each(&mut app.registry, |(e, _)| suns.push(e));
            for e in suns {
                app.registry
                    .get_mut::<DirectionalLight>(e)
                    .unwrap()
                    .illuminance = match lit {
                    true => 6.0,
                    false => 0.0,
                };
            }
            black_sky(&mut app);
            set_fx(&mut app, |fx| fx.bloom.bloom_intensity = 0.0);
            app.update();
            app.update();
            Some(app)
        };
        let (unlit, lit) = (Material::UNLIT, Material::LIT);
        for (name, blend) in [
            ("blended", Material::BLEND),
            ("cutout", Material::CUTOUT),
            ("opaque", Material::OPAQUE),
        ] {
            let (Some(mut unlit_on), Some(mut unlit_off), Some(mut lit_on), Some(mut lit_off)) = (
                build(blend, unlit, true),
                build(blend, unlit, false),
                build(blend, lit, true),
                build(blend, lit, false),
            ) else {
                continue;
            };
            let (a, b) = (
                center(&frame(&mut unlit_on)),
                center(&frame(&mut unlit_off)),
            );
            let (c, d) = (center(&frame(&mut lit_on)), center(&frame(&mut lit_off)));
            println!(
                "{backend:?}, {name}: unlit {a:?} with the sun and {b:?} without; lit {c:?} and \
                 {d:?}"
            );
            assert_eq!(
                a, b,
                "{backend:?}, {name}: an unlit surface does not change with the light"
            );
            assert!(
                b[2] > 40,
                "{backend:?}, {name}: an unlit surface shows its base colour in the dark, {b:?}"
            );
            assert!(
                luminance(c) > luminance(d) + 8,
                "{backend:?}, {name}: a lit one does, {c:?} against {d:?}"
            );
        }
    }
}

#[test]
fn a_transparent_ball_tints_what_is_behind_it_and_an_opaque_one_hides_it() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        let build = |alpha: f32, z: f32, front: bool| -> Option<App> {
            let app = new_app(backend, SIZE)?;
            let red = Material {
                base_color: [0.9, 0.1, 0.1, 1.0],
                roughness: 0.7,
                ..Material::default()
            };
            // The opaque ball first, then a big ball in front of it.
            let mut app = scene_in(
                app,
                sphere_mesh(),
                red,
                Transform::IDENTITY,
                4.0,
                [0.0, 0.0, -1.0],
            );
            let glass = Material {
                base_color: [0.1, 0.2, 0.9, alpha],
                blend: if alpha < 1.0 {
                    Material::BLEND
                } else {
                    Material::OPAQUE
                },
                roughness: 0.2,
                ..Material::default()
            };
            if front {
                let mesh = spawn_mesh(&mut app.registry, &sphere_mesh());
                let material = app.registry.spawn((glass,));
                app.registry.spawn((
                    Transform {
                        translation: [0.0, 0.0, z],
                        rotation: [0.0, 0.0, 0.0, 1.0],
                        scale: [1.6, 1.6, 1.6],
                    },
                    MeshInstance {
                        mesh: Some(mesh),
                        material: Some(material),
                    },
                ));
            }
            set_fx(&mut app, |fx| fx.bloom.bloom_intensity = 0.0);
            app.update();
            app.update();
            Some(app)
        };
        // Opaque: the front ball hides the red one completely. Then no front ball at all, so the
        // glass's own contribution to the blend is measurable.
        let (Some(mut opaque), Some(mut clear), Some(mut behind), Some(mut alone), Some(mut zero)) = (
            build(1.0, 0.0, true),
            build(0.45, 0.0, true),
            build(0.45, -3.0, true),
            build(0.45, 0.0, false),
            build(0.0, 0.0, true),
        ) else {
            continue;
        };
        let (solid, glass, hidden, bare, invisible) = (
            frame(&mut opaque).pixel(SIZE / 2, SIZE / 2),
            frame(&mut clear).pixel(SIZE / 2, SIZE / 2),
            frame(&mut behind).pixel(SIZE / 2, SIZE / 2),
            frame(&mut alone).pixel(SIZE / 2, SIZE / 2),
            frame(&mut zero).pixel(SIZE / 2, SIZE / 2),
        );
        println!(
            "{backend:?}: opaque {solid:?}, transparent {glass:?}, behind {hidden:?}, bare \
             {bare:?}, zero {invisible:?}"
        );
        // Alpha 1 is the deferred pass's: the front ball covers the red one and none of it shows.
        assert!(
            i32::from(solid[1]) > i32::from(bare[1]) + 40,
            "{backend:?}: an opaque ball hides the one behind it, {solid:?} against {bare:?}"
        );
        // Alpha 0 is blended with nothing of its own, and it is not left in the deferred pass.
        assert_eq!(
            invisible, bare,
            "{backend:?}: a surface with no alpha at all leaves what is behind it as it was"
        );
        // Half-transparent blue over a red ball: red is still visible through it, and the glass
        // moves the colour towards blue.
        assert!(
            glass[0] > 40,
            "{backend:?}: the red ball shows through the glass, {glass:?}"
        );
        // Blending the blue glass over the red ball moves the result towards blue and away from
        // both the bare red ball and the opaque glass.
        assert!(
            i32::from(glass[2]) > i32::from(bare[2]) + 15,
            "{backend:?}: the glass adds its blue over the red ball, {glass:?} against {bare:?}"
        );
        assert_ne!(
            glass, solid,
            "{backend:?}: half transparent is not the same as opaque"
        );
        // The same glass behind the opaque ball is hidden by it.
        assert!(
            i32::from(hidden[2]) < i32::from(glass[2]) - 20,
            "{backend:?}: a transparent surface behind an opaque one is not drawn, {hidden:?}"
        );
    }
}

#[test]
fn an_additive_surface_brightens_what_is_behind_it_and_never_darkens_it() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // A grey ball, and in front of it a dark red one that adds its light or, for the
        // comparison, is laid over it.
        let build = |front: Option<u32>| -> Option<Image> {
            let mut app = scene_in(
                new_app(backend, SIZE)?,
                sphere_mesh(),
                Material {
                    base_color: [0.3, 0.3, 0.3, 1.0],
                    roughness: 0.7,
                    ..Material::default()
                },
                Transform::IDENTITY,
                4.0,
                [0.0, 0.0, -1.0],
            );
            if let Some(blend) = front {
                let mesh = spawn_mesh(&mut app.registry, &sphere_mesh());
                let material = app.registry.spawn((Material {
                    base_color: [0.4, 0.02, 0.02, 0.8],
                    blend,
                    roughness: 0.5,
                    ..Material::default()
                },));
                app.registry.spawn((
                    Transform {
                        translation: [0.0, 0.0, 1.5],
                        rotation: [0.0, 0.0, 0.0, 1.0],
                        scale: [0.8, 0.8, 0.8],
                    },
                    MeshInstance {
                        mesh: Some(mesh),
                        material: Some(material),
                    },
                ));
            }
            set_fx(&mut app, |fx| fx.bloom.bloom_intensity = 0.0);
            app.update();
            app.update();
            Some(frame(&mut app))
        };
        let (Some(bare), Some(added), Some(laid)) = (
            build(None),
            build(Some(Material::ADD)),
            build(Some(Material::BLEND)),
        ) else {
            continue;
        };
        // Pixels where some channel is darker than without the front ball.
        let darker = |image: &Image| {
            (0..SIZE * SIZE)
                .filter(|i| {
                    let (p, q) = (
                        image.pixel(i % SIZE, i / SIZE),
                        bare.pixel(i % SIZE, i / SIZE),
                    );
                    p.iter().zip(q).take(3).any(|(x, y)| x + 2 < y)
                })
                .count()
        };
        let (c, b) = (center(&added), center(&bare));
        println!(
            "{backend:?}: added {c:?} over {b:?}; darker pixels added {}, laid over {}",
            darker(&added),
            darker(&laid)
        );
        assert!(
            c[0] > b[0] + 10,
            "{backend:?}: the additive surface brightens what is behind it, {c:?} against {b:?}"
        );
        assert_eq!(
            darker(&added),
            0,
            "{backend:?}: an additive surface darkens nothing"
        );
        assert!(
            darker(&laid) > 100,
            "{backend:?}: the same surface laid over the ball darkens it"
        );
    }
}

/// A frame `size` pixels square of an unlit red surface of alpha 0.5 at the origin, seen from
/// 2.5 m, before a wall that gives off one white and takes no light. `None` for the surface
/// leaves the wall alone.
fn red_glass_before_a_white_wall(
    backend: Backend,
    size: u32,
    surface: Option<(VgMesh, Transform)>,
    backface_culling: bool,
) -> Option<Image> {
    let wall = Material {
        base_color: [0.0, 0.0, 0.0, 1.0],
        emissive: [0.8; 3],
        roughness: 1.0,
        ..Material::default()
    };
    let mut app = scene_in(
        new_app(backend, size)?,
        box_mesh(),
        wall,
        Transform {
            translation: [0.0, 0.0, -3.0],
            rotation: [0.0, 0.0, 0.0, 1.0],
            scale: [8.0, 8.0, 0.1],
        },
        2.5,
        // From behind the wall, so nothing but what the wall gives off is in the frame.
        [0.0, 0.0, 1.0],
    );
    if let Some((mesh, pose)) = surface {
        let mesh = spawn_mesh(&mut app.registry, &mesh);
        let material = app.registry.spawn((Material {
            base_color: [0.9, 0.1, 0.1, 0.5],
            blend: Material::BLEND,
            shading: Material::UNLIT,
            ..Material::default()
        },));
        app.registry.spawn((
            pose,
            MeshInstance {
                mesh: Some(mesh),
                material: Some(material),
            },
        ));
    }
    set(&mut app, |s| s.backface_culling = backface_culling);
    set_shadow_strength(&mut app, 0.0);
    set_fx(&mut app, |fx| {
        fx.bloom.bloom_intensity = 0.0;
    });
    black_sky(&mut app);
    app.update();
    app.update();
    Some(frame(&mut app))
}

/// The least and the greatest green inside the middle three quarters of a see-through ball's
/// silhouette: a ball a unit across its radius in `red_glass_before_a_white_wall`.
fn tint_inside_a_see_through_ball(backend: Backend, backface_culling: bool) -> Option<(u8, u8)> {
    const SIZE: u32 = 256;
    let ball = Some((sphere_mesh(), Transform::IDENTITY));
    let image = red_glass_before_a_white_wall(backend, SIZE, ball, backface_culling)?;
    // The silhouette of a unit ball 2.5 m away, in pixels.
    let rim = (1.0f32 / 2.5).asin().tan() / (FOV / 2.0).tan() * SIZE as f32 / 2.0;
    let inside = (0.75 * rim) as i32;
    let mut range = (u8::MAX, u8::MIN);
    for y in -inside..=inside {
        for x in -inside..=inside {
            if x * x + y * y <= inside * inside {
                let middle = (SIZE / 2) as i32;
                let green = image.pixel((middle + x) as u32, (middle + y) as u32)[1];
                range = (range.0.min(green), range.1.max(green));
            }
        }
    }
    Some(range)
}

#[test]
fn a_closed_see_through_ball_is_one_tint_inside_its_silhouette() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // The eye looks through the ball's near half and, where back faces are drawn, its far
        // half too. Either is a tint; some patches through one layer and others through two is
        // not. With back-face culling the far half is not drawn, so the ball is lighter than
        // without it, and each is one tint all over.
        let (Some(culled), Some(both)) = (
            tint_inside_a_see_through_ball(backend, true),
            tint_inside_a_see_through_ball(backend, false),
        ) else {
            continue;
        };
        println!(
            "{backend:?}: green inside the ball from {} to {} with back-face culling, from {} to \
             {} without",
            culled.0, culled.1, both.0, both.1
        );
        for (name, range) in [("with", culled), ("without", both)] {
            assert!(
                range.1 - range.0 <= 3,
                "{backend:?}: {name} back-face culling the ball is one tint, green from {} to {}",
                range.0,
                range.1
            );
        }
        assert!(
            culled.0 > both.1 + 20,
            "{backend:?}: one layer lets more of the wall through than two, {culled:?} against \
             {both:?}"
        );
    }
}

#[test]
fn a_one_sided_see_through_sheet_shows_from_behind_only_without_back_face_culling() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // A sheet with one face, as an opaque sheet has: from its front it tints the wall, and
        // from behind it is drawn only when back faces are.
        let half_turn = Transform {
            translation: [0.0; 3],
            rotation: [0.0, 1.0, 0.0, 0.0],
            scale: [1.0; 3],
        };
        let middle = |pose: Option<Transform>, backface_culling: bool| {
            let sheet = pose.map(|pose| (sheet_mesh(), pose));
            let image = red_glass_before_a_white_wall(backend, SIZE, sheet, backface_culling)?;
            Some(center(&image))
        };
        let (Some(wall), Some(front), Some(behind), Some(behind_drawn)) = (
            middle(None, true),
            middle(Some(Transform::IDENTITY), true),
            middle(Some(half_turn), true),
            middle(Some(half_turn), false),
        ) else {
            continue;
        };
        println!(
            "{backend:?}: the wall {wall:?}, through the sheet's front {front:?}, from behind \
             {behind:?}, from behind with back faces drawn {behind_drawn:?}"
        );
        assert!(
            wall[1] > front[1] + 15,
            "{backend:?}: the sheet tints the wall, {front:?} against {wall:?}"
        );
        assert_eq!(
            behind, wall,
            "{backend:?}: a culled back face draws nothing"
        );
        assert_eq!(
            behind_drawn, front,
            "{backend:?}: a back face that is drawn tints as the front does"
        );
    }
}

#[test]
fn fog_in_a_shadow_glows_less_than_fog_beside_it() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // One pixel, read twice, differing only in whether the glow is shadowed. Two earlier
        // attempts compared pixels across a row of the floor and their red checks did not fail: a
        // row spans a range of view directions, so the phase function changes along it by itself,
        // and that variation was the whole of what was being measured.
        let radiance = |shadows: bool| -> Option<Image> {
            let app = new_app(backend, SIZE)?;
            let mesh = sphere_mesh();
            let mut app = scene_in(
                app,
                mesh,
                Material {
                    base_color: [0.7, 0.7, 0.7, 1.0],
                    roughness: 0.9,
                    ..Material::default()
                },
                Transform::IDENTITY,
                5.0,
                [0.2, -0.8, 1.0],
            );
            let floor = spawn_mesh(&mut app.registry, &sphere_mesh());
            let mut instance = None;
            app.registry
                .query::<&MeshInstance>()
                .for_each(&mut app.registry, |m| instance = Some(*m));
            let mut ground = instance.unwrap();
            ground.mesh = Some(floor);
            app.registry.spawn((
                Transform {
                    translation: [0.0, -1.4, 0.0],
                    rotation: [0.0, 0.0, 0.0, 1.0],
                    scale: [8.0, 0.3, 8.0],
                },
                ground,
            ));
            set_shadow_strength(&mut app, 1.0);
            set_fog(
                &mut app,
                Fog {
                    density: 0.12,
                    // Almost black, so the sun's own scattering is what the fog carries.
                    color: [0.02, 0.02, 0.02],
                    shadows,
                    ..Fog::default()
                },
            );
            set(&mut app, |s| s.debug_view = 10);
            app.update();
            app.update();
            Some(frame(&mut app))
        };
        let (Some(open), Some(shadowed)) = (radiance(false), radiance(true)) else {
            continue;
        };
        // Where the shadow falls on the floor is the geometry's business, so the reading is the
        // largest difference anywhere in the frame rather than a guessed pixel. A glow that is not
        // shadowed at all gives zero here, wherever the shadow is.
        let (mut worst, mut here) = (0u32, (0u32, 0u32));
        for y in 2..SIZE - 2 {
            for x in 2..SIZE - 2 {
                let d = luminance(open.pixel(x, y)).abs_diff(luminance(shadowed.pixel(x, y)));
                if d > worst {
                    worst = d;
                    here = (x, y);
                }
            }
        }
        println!("{backend:?}: shadowing the glow changes it by up to {worst} at {here:?}");
        assert!(
            worst > 8,
            "{backend:?}: the glow is not shadowed anywhere ({worst})"
        );
    }
}

/// The fog's own radiance at pixel `at`, over a ball on a floor seen from five meters with the sun
/// high and a little ahead, and a small ball at `shade` casting a shadow through the air. The big
/// ball is see-through glass when `glass`, and its fog then the forward pass's.
fn fog_glow(
    backend: Backend,
    shade: ([f32; 3], f32),
    (density, fog_start, fog_height_falloff): (f32, f32, f32),
    at: (u32, u32),
    glass: bool,
) -> Option<u32> {
    let grey = Material {
        base_color: [0.7, 0.7, 0.7, 1.0],
        roughness: 0.9,
        ..Material::default()
    };
    let mut app = scene_in(
        new_app(backend, SIZE)?,
        sphere_mesh(),
        grey,
        Transform::IDENTITY,
        5.0,
        [0.0, -1.0, 0.5],
    );
    let mut ball = None;
    app.registry
        .query::<(luna_ecs::Entity, &MeshInstance)>()
        .for_each(&mut app.registry, |(e, m)| ball = Some((e, *m)));
    let (big, ball) = ball.unwrap();
    if glass {
        let material = app.registry.spawn((Material {
            base_color: [0.7, 0.7, 0.7, 0.5],
            blend: Material::BLEND,
            roughness: 0.9,
            ..Material::default()
        },));
        app.registry.get_mut::<MeshInstance>(big).unwrap().material = Some(material);
    }
    for (translation, scale) in [([0.0, -1.4, 0.0], [8.0, 0.3, 8.0]), (shade.0, [shade.1; 3])] {
        app.registry.spawn((
            Transform {
                translation,
                rotation: [0.0, 0.0, 0.0, 1.0],
                scale,
            },
            ball,
        ));
    }
    set_shadow_strength(&mut app, 1.0);
    set_shadow_distance(&mut app, 30.0);
    set_fog(
        &mut app,
        Fog {
            density,
            start_distance: fog_start,
            height_falloff: fog_height_falloff,
            // Almost black, so the sun's own scattering is what the fog carries.
            color: [0.02, 0.02, 0.02],
            ..Fog::default()
        },
    );
    set(&mut app, |s| s.debug_view = DebugView::Fog as u32);
    app.update();
    app.update();
    Some(luminance(frame(&mut app).pixel(at.0, at.1)))
}

#[test]
fn the_fogs_glow_is_shadowed_only_by_what_shades_the_fog_itself() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // The middle pixel looks level at the ball, four meters off. The small ball's shadow
        // crosses that ray between one and two meters out, and the fog starts past it: the air
        // that is shadowed holds no fog, so the glow is what it is with the small ball out of the
        // way.
        let middle = (SIZE / 2, SIZE / 2);
        let before_the_fog = |x: f32| {
            fog_glow(
                backend,
                ([x, 0.9, 3.15], 0.5),
                (0.12, 2.6, 0.0),
                middle,
                false,
            )
        };
        let (Some(shaded), Some(open)) = (before_the_fog(0.0), before_the_fog(3.0)) else {
            continue;
        };
        println!("{backend:?}: fog past a shadow glows {shaded}, with nothing in the way {open}");
        assert!(open > 60, "{backend:?}: the fog has to glow, {open}");
        assert!(
            shaded + 6 >= open,
            "{backend:?}: a shadow in clear air dims the fog behind it, {shaded} against {open}"
        );
        // A pixel that looks down at the floor, through fog that is thin at the eye's height and
        // thick near the ground. The small ball's shadow crosses the first meter of that ray,
        // where there is little fog to shade, so the glow loses little. The fog is thin enough to
        // hide little of itself, so the thick fog below counts in full: in fog thick enough to hide
        // the fog below, the near stretch is most of what the eye sees and its shadow shows.
        let floor = (SIZE / 2, 66);
        let in_thin_fog = |x: f32| {
            fog_glow(
                backend,
                ([x, 0.8, 4.2], 0.4),
                (0.005, 0.0, 4.0),
                floor,
                false,
            )
        };
        let (Some(shaded), Some(open)) = (in_thin_fog(0.0), in_thin_fog(3.0)) else {
            continue;
        };
        println!("{backend:?}: fog under a shadow in thin air glows {shaded}, in the open {open}");
        assert!(open > 60, "{backend:?}: the fog has to glow, {open}");
        assert!(
            shaded + 12 >= open,
            "{backend:?}: a shadow in thin fog dims the thick fog below it, {shaded} against {open}"
        );
    }
}

#[test]
fn the_fogs_glow_in_front_of_glass_is_shadowed_as_in_front_of_an_opaque_ball() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // The middle pixel looks level at the big ball, four meters off, through fog from the eye
        // on. The small ball's shadow crosses that ray between one and two meters out, so the
        // glow loses that stretch's sun, whether the ball is opaque (the lighting pass's fog) or
        // glass (the forward pass's).
        let middle = (SIZE / 2, SIZE / 2);
        for glass in [false, true] {
            let glow = |x: f32| {
                fog_glow(
                    backend,
                    ([x, 0.9, 3.15], 0.5),
                    (0.12, 0.0, 0.0),
                    middle,
                    glass,
                )
            };
            let (Some(shaded), Some(open)) = (glow(0.0), glow(3.0)) else {
                continue;
            };
            println!(
                "{backend:?}: glass {glass}: the fog glows {shaded} shaded, {open} in the open"
            );
            assert!(
                shaded + 30 < open,
                "{backend:?}: glass {glass}: the shadow does not dim the glow, {shaded} against {open}"
            );
        }
    }
}

#[test]
fn a_cloud_layer_gives_the_sky_structure_it_did_not_have() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // A row across the upper sky, away from the sun's own glow: without clouds the only
        // variation along it is the glow, which is smooth; a layer of noise gives it structure.
        let spread = |clouds: bool| -> Option<u32> {
            let mut app = scene(backend, 4.0, [0.5, -0.2, 1.0])?;
            set_sky(&mut app, |s| s.cloud_coverage = clouds as u32 as f32 * 0.4);
            set_fx(&mut app, |fx| fx.bloom.bloom_intensity = 0.0);
            app.update();
            app.update();
            let frame = frame(&mut app);
            let row = 4;
            let mut lo = u32::MAX;
            let mut hi = 0;
            for x in 2..SIZE - 2 {
                let l = luminance(frame.pixel(x, row));
                lo = lo.min(l);
                hi = hi.max(l);
            }
            Some(hi - lo)
        };
        let (Some(plain), Some(full)) = (spread(false), spread(true)) else {
            continue;
        };
        println!(
            "{backend:?}: the upper sky varies by {plain} without clouds and {full} with them"
        );
        assert!(
            full > plain + 20,
            "{backend:?}: the clouds give the sky no structure, {full} against {plain}"
        );
    }
}

#[test]
fn clouds_drift_between_two_frames_a_second_apart_and_hold_still_without_a_wind() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // The scene's clock moves one second between the two frames; the layer drifts with it at
        // its speed, so the upper sky changes with a wind and is the same without one.
        let changed = |speed: f32| -> Option<usize> {
            let mut app = scene(backend, 4.0, [0.5, -0.2, 1.0])?;
            set_sky(&mut app, |s| {
                s.cloud_coverage = 0.4;
                s.cloud_speed = speed;
            });
            set_fx(&mut app, |fx| fx.bloom.bloom_intensity = 0.0);
            let core = app.registry.singleton(luna_ecs::CORE);
            let mut at = |elapsed: f64| {
                let time = luna_ecs::Time {
                    delta: 1.0,
                    elapsed,
                    frame: elapsed as u64,
                };
                app.registry.insert(core, (time,));
                app.update();
                app.update();
                frame(&mut app)
            };
            let (before, after) = (at(10.0), at(11.0));
            Some(
                (0..SIZE)
                    .filter(|&x| before.pixel(x, 4) != after.pixel(x, 4))
                    .count(),
            )
        };
        let (Some(still), Some(windy)) = (changed(0.0), changed(0.5)) else {
            continue;
        };
        println!(
            "{backend:?}: {still} pixels of the upper sky changed without a wind, {windy} with one"
        );
        assert_eq!(
            still, 0,
            "{backend:?}: without a wind the clouds hold still"
        );
        assert!(
            windy > SIZE as usize / 4,
            "{backend:?}: the clouds drift with the clock, {windy} pixels changed"
        );
    }
}

#[test]
fn ambient_light_takes_the_probe_the_surface_stands_in() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // The same unlit-ish ball twice, once inside a red probe. The probe's radiance replaces the
        // sky's own ambient, so the ball reads red where it read blue.
        let mean = |probe: Option<[f32; 4]>| -> Option<(u32, u32)> {
            let app = new_app(backend, SIZE)?;
            let mut app = scene_in(
                app,
                sphere_mesh(),
                Material {
                    base_color: [0.8, 0.8, 0.8, 1.0],
                    roughness: 0.9,
                    ..Material::default()
                },
                Transform::IDENTITY,
                4.0,
                [0.0, 0.0, -1.0],
            );
            if let Some(color) = probe {
                let e = app.registry.spawn((Transform {
                    translation: [0.0, 0.0, 0.0],
                    rotation: [0.0, 0.0, 0.0, 1.0],
                    scale: [30.0, 30.0, 30.0],
                },));
                app.registry.insert(
                    e,
                    (Probe {
                        color,
                        blend: 1.0,
                        ..Probe::default()
                    },),
                );
            }
            set_shadow_strength(&mut app, 0.0);
            set_fx(&mut app, |fx| fx.bloom.bloom_intensity = 0.0);
            app.update();
            app.update();
            let frame = frame(&mut app);
            // The ball's own pixel: an average over the frame is mostly sky, which no probe lights.
            let (x, y) = pixel_of(0.5, 0.5);
            let p = frame.pixel(x, y);
            Some((p[0] as u32, p[2] as u32))
        };
        let (Some((sky_r, sky_b)), Some((red_r, red_b))) =
            (mean(None), mean(Some([1.0, 0.05, 0.05, 1.0])))
        else {
            continue;
        };
        println!(
            "{backend:?}: ambient reads r{sky_r} b{sky_b} without a probe, r{red_r} b{red_b} inside one"
        );
        // The probe carries red and next to no blue, so red rises and blue falls below what the
        // sky gave: that also says the probe is replacing the *ambient* rather than being added to
        // the whole frame.
        assert!(
            red_r > sky_r + 8,
            "{backend:?}: the probe's red does not reach the ambient, {red_r} against {sky_r}"
        );
        assert!(
            red_b < sky_b,
            "{backend:?}: the probe is added to the sky's light, blue {red_b} against {sky_b}"
        );
    }
}

/// A grey ball lit from behind, so the side the camera sees has only indirect light.
fn ball_in_ambient_light(backend: Backend) -> Option<App> {
    let material = Material {
        base_color: [0.8, 0.8, 0.8, 1.0],
        roughness: 0.9,
        ..Material::default()
    };
    let mut app = scene_in(
        new_app(backend, SIZE)?,
        sphere_mesh(),
        material,
        Transform::IDENTITY,
        4.0,
        [0.0, 0.0, 1.0],
    );
    set_shadow_strength(&mut app, 0.0);
    set_fx(&mut app, |fx| fx.bloom.bloom_intensity = 0.0);
    Some(app)
}

/// A probe carrying `color`, wide enough to hold the whole of `ball_in_ambient_light`.
fn spawn_probe(app: &mut App, color: [f32; 4]) -> luna_ecs::Entity {
    let e = app.registry.spawn((Transform {
        translation: [0.0, 0.0, 0.0],
        rotation: [0.0, 0.0, 0.0, 1.0],
        scale: [30.0, 30.0, 30.0],
    },));
    app.registry.insert(
        e,
        (Probe {
            color,
            blend: 1.0,
            ..Probe::default()
        },),
    );
    e
}

#[test]
fn a_despawned_probe_stops_lighting_the_surface() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // A red probe and a green one around the same ball, despawned one at a time: the list
        // shrinks to one and then to none, and the ambient light has to follow both.
        let Some(mut app) = ball_in_ambient_light(backend) else {
            continue;
        };
        let bare = middle_after_two_frames(&mut app);
        let red = spawn_probe(&mut app, [1.0, 0.0, 0.0, 1.0]);
        let green = spawn_probe(&mut app, [0.0, 1.0, 0.0, 1.0]);
        let both = middle_after_two_frames(&mut app);
        app.registry.despawn(green);
        let one = middle_after_two_frames(&mut app);
        app.registry.despawn(red);
        let none = middle_after_two_frames(&mut app);
        println!("{backend:?}: bare {bare:?}, both {both:?}, the red one {one:?}, none {none:?}");
        assert!(
            both[1].saturating_sub(both[2]) > 40,
            "{backend:?}: the green probe reaches the ball while it is there, {both:?}"
        );
        assert!(
            one[0].saturating_sub(one[1]) > 40 && both[1].saturating_sub(one[1]) > 40,
            "{backend:?}: with the green probe gone only the red one lights the ball, {one:?}"
        );
        assert_eq!(
            none, bare,
            "{backend:?}: with the last probe gone the ball takes the sky's light again"
        );
    }
}

/// No tone curve, no exposure shift, no bloom: a pixel encodes the radiance it stands for.
fn plain_light(app: &mut App) {
    set_fx(app, |fx| {
        fx.tone_mapping.tonemap = 2;
        fx.exposure.exposure = 0.0;
        fx.bloom.bloom_intensity = 0.0;
    });
}

/// A surface lit by nothing, showing only `emissive`: black and a metal, so it reflects nothing.
fn glowing(app: &mut App, emissive: [f32; 3]) -> Option<luna_ecs::Entity> {
    Some(app.registry.spawn((Material {
        base_color: [0.0, 0.0, 0.0, 1.0],
        metallic: 1.0,
        emissive,
        ..Material::default()
    },)))
}

/// The room the capture tests stand in, x from -3 to 3, y from -2 to 2, z from -6 to 2, under a
/// black sky and lit by nothing but its walls' own glow: red at x = -3, green at x = 3, blue at
/// z = 2, dim grey floor, ceiling and back. Returns the walls, in that order.
fn probe_room(app: &mut App) -> Vec<luna_ecs::Entity> {
    black_sky(app);
    plain_light(app);
    let mesh = Some(spawn_mesh(&mut app.registry, &box_mesh()));
    let grey = [0.15; 3];
    let walls = [
        ([-3.1, 0.0, -2.0], [0.1, 2.2, 4.2], [0.6, 0.0, 0.0]),
        ([3.1, 0.0, -2.0], [0.1, 2.2, 4.2], [0.0, 0.6, 0.0]),
        ([0.0, 0.0, 2.1], [3.2, 2.2, 0.1], [0.0, 0.0, 0.6]),
        ([0.0, -2.1, -2.0], [3.2, 0.1, 4.2], grey),
        ([0.0, 2.1, -2.0], [3.2, 0.1, 4.2], grey),
        ([0.0, 0.0, -6.1], [3.2, 2.2, 0.1], grey),
    ];
    let mut spawned = vec![];
    for (translation, scale, emissive) in walls {
        let material = glowing(app, emissive);
        spawned.push(app.registry.spawn((
            Transform {
                translation,
                scale,
                ..Transform::IDENTITY
            },
            MeshInstance { mesh, material },
        )));
    }
    spawned
}

/// A box probe filling `probe_room`, captured from the room's middle.
fn room_probe(app: &mut App) -> luna_ecs::Entity {
    app.registry.spawn((
        Transform {
            translation: [0.0, 0.0, -2.0],
            scale: [3.0, 2.0, 4.0],
            ..Transform::IDENTITY
        },
        Probe {
            shape: Probe::BOX,
            blend: 0.01,
            ..Probe::default()
        },
    ))
}

/// Which of `probe_room`'s walls a ray from `from` along `d` meets first, how far the place it
/// meets is from that wall's edges, and that place.
fn room_wall(from: Vec3, d: Vec3) -> (usize, f32, Vec3) {
    let (min, max) = (Vec3::new(-3.0, -2.0, -6.0), Vec3::new(3.0, 2.0, 2.0));
    let mut best = (f32::MAX, 0usize);
    for axis in 0..3 {
        if d[axis].abs() < 1e-6 {
            continue;
        }
        let plane = if d[axis] > 0.0 { max[axis] } else { min[axis] };
        let t = (plane - from[axis]) / d[axis];
        if t > 0.0 && t < best.0 {
            best = (t, axis * 2 + (d[axis] > 0.0) as usize);
        }
    }
    let hit = from + d * best.0;
    let margin = (0..3)
        .filter(|&a| a != best.1 / 2)
        .map(|a| (hit[a] - min[a]).min(max[a] - hit[a]))
        .fold(f32::MAX, f32::min);
    // Axis and sign to the wall's colour: red, green, blue, or grey for the other three.
    let wall = match best.1 {
        0 => 0,
        1 => 1,
        5 => 2,
        _ => 3,
    };
    (wall, margin, hit)
}

/// The colour a pixel shows, as `room_wall` names walls: red, green, blue, or 3 for none of them.
fn hue(p: [u8; 4]) -> usize {
    let [r, g, b, _] = p.map(i32::from);
    if r > g + 60 && r > b + 60 {
        0
    } else if g > r + 60 && g > b + 60 {
        1
    } else if b > r + 60 && b > g + 60 {
        2
    } else {
        3
    }
}

#[test]
fn a_mirror_ball_away_from_a_probes_centre_shows_each_wall_where_it_is() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // A mirror ball 2 m from the middle of the room, near the red wall, inside a probe that
        // captured the room from its middle. A reflection seen from the ball meets the walls where
        // they are; read in its own direction from the probe's centre, as if the walls were far
        // away, the red wall a meter from the ball looks as small as it does from the middle. The
        // pixels where the two disagree say which one the frame shows.
        const SIZE: u32 = 160;
        let Some(mut app) = new_app(backend, SIZE) else {
            continue;
        };
        probe_room(&mut app);
        room_probe(&mut app);
        let ball = Vec3::new(-2.0, 0.0, -1.5);
        let mesh = Some(spawn_mesh(&mut app.registry, &sphere_mesh()));
        let material = Some(app.registry.spawn((Material {
            base_color: [1.0, 1.0, 1.0, 1.0],
            metallic: 1.0,
            roughness: 0.0,
            ..Material::default()
        },)));
        app.registry.spawn((
            Transform {
                translation: ball.to_array(),
                scale: [0.6; 3],
                ..Transform::IDENTITY
            },
            MeshInstance { mesh, material },
        ));
        app.registry.spawn((
            Transform::from_translation([-2.0, 0.0, 1.0]),
            Camera {
                fov_y: 1.0,
                near: NEAR,
                active: 1,
                target: None,
            },
        ));
        // Six faces, one a frame, and a frame to light with them.
        for _ in 0..8 {
            app.update();
        }
        let image = frame(&mut app);
        let centre = Vec3::new(0.0, 0.0, -2.0);
        let (mut differing, mut as_seen, mut as_from_centre) = (0, 0, 0);
        for y in 0..SIZE {
            for x in 0..SIZE {
                let pixel = [x as f32 + 0.5, y as f32 + 0.5];
                let (o, d) = camera_ray(&mut app.registry, pixel, [SIZE, SIZE]).unwrap();
                let (o, d) = (Vec3::from(o), Vec3::from(d));
                // Where the ray meets the ball, away from its rim.
                let oc = o - ball;
                let b = oc.dot(d);
                let disc = b * b - (oc.length_squared() - 0.36);
                if disc <= 0.0 {
                    continue;
                }
                let hit = o + d * (-b - disc.sqrt());
                let n = (hit - ball).normalize();
                if n.dot(-d) < 0.3 {
                    continue;
                }
                let mirror = d - 2.0 * d.dot(n) * n;
                let (seen, seen_margin, wall_point) = room_wall(hit, mirror);
                let (far, far_margin, _) = room_wall(centre, mirror);
                if seen == far || seen_margin < 0.3 || far_margin < 0.3 {
                    continue;
                }
                // The capture holds the ball itself where the way from its centre to the wall
                // passes it.
                let along = (wall_point - centre).normalize();
                let closest = centre + along * (ball - centre).dot(along).max(0.0);
                if closest.distance(ball) < 0.8 {
                    continue;
                }
                differing += 1;
                let shown = hue(image.pixel(x, y));
                as_seen += (shown == seen) as u32;
                as_from_centre += (shown == far) as u32;
            }
        }
        println!(
            "{backend:?}: of {differing} pixels where the two disagree, {as_seen} show the wall \
             where it is and {as_from_centre} the wall in the reflection's own direction"
        );
        assert!(differing > 40, "{backend:?}: the ball shows the difference");
        assert!(
            as_seen * 10 >= differing * 8,
            "{backend:?}: the reflection shows the walls where they are on {as_seen} of \
             {differing} pixels"
        );
    }
}

/// A probe at `at` of radius `radius`, captured from inside a small ball that glows `colour`:
/// whatever its update, it holds that colour in every direction.
fn probe_in_a_shell(app: &mut App, at: [f32; 3], radius: f32, colour: [f32; 3], update: u32) {
    let mesh = Some(spawn_mesh(&mut app.registry, &sphere_mesh()));
    let material = glowing(app, colour);
    app.registry.spawn((
        Transform {
            translation: at,
            scale: [0.25; 3],
            ..Transform::IDENTITY
        },
        MeshInstance { mesh, material },
    ));
    app.registry.spawn((
        Transform {
            translation: at,
            scale: [radius; 3],
            ..Transform::IDENTITY
        },
        Probe {
            blend: 0.5,
            update,
            ..Probe::default()
        },
    ));
}

/// A white floor 16 m long along x at y = -1 under the default sky, seen from 6 m above, with no
/// light but the sky's, and backface culling off so a capture from inside a shell sees the shell.
fn floor_under_probes(backend: Backend) -> Option<App> {
    let mut app = new_app(backend, 160)?;
    set(&mut app, |s| s.backface_culling = false);
    plain_light(&mut app);
    let mesh = Some(spawn_mesh(&mut app.registry, &box_mesh()));
    let material = Some(app.registry.spawn((Material {
        base_color: [0.8, 0.8, 0.8, 1.0],
        roughness: 1.0,
        ..Material::default()
    },)));
    app.registry.spawn((
        Transform {
            translation: [0.0, -1.1, 0.0],
            scale: [8.0, 0.1, 3.0],
            ..Transform::IDENTITY
        },
        MeshInstance { mesh, material },
    ));
    app.registry.spawn((
        Transform {
            translation: [0.0, 6.0, 0.0],
            ..Transform::looking_along([0.0, -1.0, 0.0])
        },
        Camera {
            fov_y: 1.75,
            near: NEAR,
            active: 1,
            target: None,
        },
    ));
    Some(app)
}

/// The floor of `floor_under_probes` along z = 1, as (x, pixel) from one end to the other.
fn floor_row(app: &mut App) -> Vec<(f32, [u8; 4])> {
    let image = frame(app);
    let mut row = vec![];
    for x in 0..image.width {
        for y in 0..image.height {
            let pixel = [x as f32 + 0.5, y as f32 + 0.5];
            let (o, d) = camera_ray(&mut app.registry, pixel, [image.width, image.height]).unwrap();
            let t = (-1.0 - o[1]) / d[1];
            let (wx, wz) = (o[0] + d[0] * t, o[2] + d[2] * t);
            if (wz - 1.0).abs() < 0.05 && wx.abs() < 7.5 {
                row.push((wx, image.pixel(x, y)));
                break;
            }
        }
    }
    row
}

#[test]
fn two_probes_blend_across_their_boundary_and_past_both_the_floor_takes_the_sky() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // A red probe and a green one, 4 m in radius and 4 m apart, over a white floor that runs out
        // past both under a blue sky. The floor is red over the one, green over the other, a mix
        // between them and blue past both, with no step anywhere along the way.
        let Some(mut app) = floor_under_probes(backend) else {
            continue;
        };
        probe_in_a_shell(
            &mut app,
            [-2.0, 0.0, 0.0],
            4.0,
            [0.5, 0.0, 0.0],
            Probe::ONCE,
        );
        probe_in_a_shell(&mut app, [2.0, 0.0, 0.0], 4.0, [0.0, 0.5, 0.0], Probe::ONCE);
        // Two captures of six faces, and a frame to light with them.
        for _ in 0..14 {
            app.update();
        }
        let row = floor_row(&mut app);
        let at = |x: f32| {
            let p = row
                .iter()
                .min_by(|a, b| (a.0 - x).abs().total_cmp(&(b.0 - x).abs()));
            p.unwrap().1.map(i32::from)
        };
        let (red, middle, green, past) = (at(-2.0), at(0.0), at(2.0), at(7.0));
        println!("{backend:?}: red {red:?}, between {middle:?}, green {green:?}, past {past:?}");
        assert!(
            red[0] > red[1] + 60,
            "{backend:?}: over the red probe, {red:?}"
        );
        assert!(
            green[1] > green[0] + 60,
            "{backend:?}: over the green probe, {green:?}"
        );
        assert!(
            (middle[0] - middle[1]).abs() < 50 && middle[0] > 50,
            "{backend:?}: between them a mix, {middle:?}"
        );
        assert!(
            past[2] > past[0] + 20 && past[2] > past[1],
            "{backend:?}: past both the sky, {past:?}"
        );
        let step = (row.windows(2))
            .map(|w| (0..3).map(|c| w[0].1[c].abs_diff(w[1].1[c])).max().unwrap())
            .max()
            .unwrap();
        println!("{backend:?}: the largest step along the floor is {step}");
        assert!(step <= 24, "{backend:?}: the floor steps by {step}");
    }
}

#[test]
fn a_rough_ball_in_the_room_takes_the_walls_colour_as_ambient_by_its_normal() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // A rough white ball in the middle of the room, lit by nothing: the only light it gets is
        // the probe's, which holds the walls, so its side facing the red wall is red and the side
        // facing the green wall green. Without the capture the sky is black and so is the ball.
        let Some(mut app) = new_app(backend, SIZE) else {
            continue;
        };
        probe_room(&mut app);
        room_probe(&mut app);
        let mesh = Some(spawn_mesh(&mut app.registry, &sphere_mesh()));
        let material = Some(app.registry.spawn((Material {
            base_color: [0.9, 0.9, 0.9, 1.0],
            roughness: 1.0,
            ..Material::default()
        },)));
        app.registry.spawn((
            Transform {
                translation: [0.0, 0.0, -2.0],
                scale: [0.8; 3],
                ..Transform::IDENTITY
            },
            MeshInstance { mesh, material },
        ));
        app.registry.spawn((
            Transform::from_translation([0.0, 0.0, 1.0]),
            Camera {
                fov_y: 1.0,
                near: NEAR,
                active: 1,
                target: None,
            },
        ));
        for _ in 0..8 {
            app.update();
        }
        let image = frame(&mut app);
        // The ball spans about half the frame: its left and right flanks, near its rim, where the
        // normal faces the walls more than the eye.
        let left = image.pixel(SIZE / 2 - 20, SIZE / 2).map(i32::from);
        let right = image.pixel(SIZE / 2 + 20, SIZE / 2).map(i32::from);
        println!("{backend:?}: the ball's left {left:?}, its right {right:?}");
        assert!(
            left[0] > left[1] + 30,
            "{backend:?}: red on the left, {left:?}"
        );
        assert!(
            right[1] > right[0] + 30,
            "{backend:?}: green on the right, {right:?}"
        );
    }
}

#[test]
fn a_moved_wall_shows_in_a_probe_set_to_follow_and_not_in_one_captured_once() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // A probe inside a red shell inside a green one. Once the red shell is moved away, a probe
        // capturing every frame sees the green one, and a probe captured once keeps the red.
        let floor = |update: u32| -> Option<([i32; 4], [i32; 4], u64)> {
            let mut app = floor_under_probes(backend)?;
            let mesh = Some(spawn_mesh(&mut app.registry, &sphere_mesh()));
            let material = glowing(&mut app, [0.0, 0.5, 0.0]);
            app.registry.spawn((
                Transform {
                    scale: [0.5; 3],
                    ..Transform::IDENTITY
                },
                MeshInstance { mesh, material },
            ));
            probe_in_a_shell(&mut app, [0.0, 0.0, 0.0], 4.0, [0.5, 0.0, 0.0], update);
            for _ in 0..8 {
                app.update();
            }
            let at = |row: &[(f32, [u8; 4])]| {
                let p = row
                    .iter()
                    .min_by(|a, b| (a.0 - 1.5).abs().total_cmp(&(b.0 - 1.5).abs()));
                p.unwrap().1.map(i32::from)
            };
            let before = at(&floor_row(&mut app));
            let mut red = None;
            app.registry
                .query::<(luna_ecs::Entity, &Transform, &MeshInstance)>()
                .for_each(&mut app.registry, |(e, t, _)| {
                    if t.scale == [0.25; 3] {
                        red = Some(e);
                    }
                });
            app.registry
                .get_mut::<Transform>(red.unwrap())
                .unwrap()
                .translation = [0.0, -50.0, 0.0];
            for _ in 0..14 {
                app.update();
            }
            let after = at(&floor_row(&mut app));
            Some((before, after, count(&stats(&mut app), "probe_faces_drawn")))
        };
        let (Some(follows), Some(once)) = (floor(Probe::EVERY_FRAME), floor(Probe::ONCE)) else {
            continue;
        };
        println!("{backend:?}: following {follows:?}, captured once {once:?}");
        for (before, ..) in [follows, once] {
            assert!(
                before[0] > before[1] + 60,
                "{backend:?}: red at first, {before:?}"
            );
        }
        let after = follows.1;
        assert!(
            after[1] > after[0] + 60,
            "{backend:?}: the follower turns green, {after:?}"
        );
        assert_eq!(
            follows.2, 1,
            "{backend:?}: the follower draws a face every frame"
        );
        let after = once.1;
        assert!(
            after[0] > after[1] + 60,
            "{backend:?}: the other stays red, {after:?}"
        );
        assert_eq!(
            once.2, 0,
            "{backend:?}: a probe captured once draws no more"
        );
    }
}

#[test]
fn probes_past_the_capture_slots_and_past_a_pixels_bound_are_counted() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // Nine probes over one place: eight hold a capture slot and the ninth shows its colour,
        // and past the four a pixel takes, five may be left out.
        let Some(mut app) = scene(backend, 4.0, [0.0, 0.0, -1.0]) else {
            continue;
        };
        for i in 0..9 {
            app.registry.spawn((
                Transform {
                    translation: [i as f32 * 0.01, 0.0, 0.0],
                    scale: [5.0; 3],
                    ..Transform::IDENTITY
                },
                Probe::default(),
            ));
        }
        app.update();
        let s = stats(&mut app);
        for (key, n) in [
            ("probes", 9),
            ("probes_captured", 0),
            ("probes_left_out", 1),
            ("probe_overflow", 5),
            ("probe_faces_drawn", 1),
            ("views", 2),
        ] {
            assert_eq!(count(&s, key), n, "{backend:?}: {key}");
        }
        for _ in 0..6 {
            app.update();
        }
        assert_eq!(count(&stats(&mut app), "probes_captured"), 1, "{backend:?}");
    }
}

/// A flat dark slab filling the lower half of the frame under a flat sky, drawn at `render_scale`
/// of the target's size with `antialiasing`. Its top edge lies between the two middle rows of
/// pixels when `rise` is 0, and otherwise climbs `rise` meters to each side of the middle, which is
/// one row every sixteen pixels at 0.5.
fn slab_under_the_sky(
    backend: Backend,
    rise: f32,
    antialiasing: u32,
    render_scale: f32,
) -> Option<Image> {
    let mut app = new_app(backend, SIZE)?;
    // Emissive and black, so the slab is one tone and the only steps in the frame are its edge's.
    let material = app.registry.spawn((Material {
        base_color: [0.0, 0.0, 0.0, 1.0],
        emissive: [0.02, 0.02, 0.02],
        ..Material::default()
    },));
    let vertex = |x: f32, y: f32| DynamicVertex {
        position: [x, y, 0.0],
        normal: [0.0, 0.0, 1.0],
    };
    // Wider than the frame, so the top edge is the only one in it.
    let vertices = [
        vertex(-8.0, -8.0),
        vertex(8.0, -8.0),
        vertex(-8.0, -rise),
        vertex(8.0, rise),
    ];
    let slab = app.registry.spawn((DynamicMesh {
        material: Some(material),
    },));
    set_dynamic_mesh(&mut app.registry, slab, &vertices, &[0, 1, 2, 1, 3, 2]);
    app.registry.spawn((
        Transform::from_translation([0.0, 0.0, 3.0]),
        Camera {
            fov_y: FOV,
            near: NEAR,
            active: 1,
            target: None,
        },
    ));
    set_fx(&mut app, |fx| {
        fx.antialiasing.antialiasing = antialiasing;
        fx.bloom.bloom_intensity = 0.0;
    });
    set(&mut app, |s| s.render_scale = render_scale);
    app.update();
    app.update();
    Some(frame(&mut app))
}

#[test]
fn an_antialiasing_mode_past_the_last_one_draws_as_antialiasing_off() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // A sloped edge is a staircase, which any antialiasing pass would change.
        let (Some(off), Some(three), Some(nine)) = (
            slab_under_the_sky(backend, 0.5, 0, 1.0),
            slab_under_the_sky(backend, 0.5, 3, 1.0),
            slab_under_the_sky(backend, 0.5, 9, 1.0),
        ) else {
            continue;
        };
        let (sky, slab) = (
            luminance(off.pixel(SIZE / 2, 4)),
            luminance(off.pixel(SIZE / 2, SIZE - 4)),
        );
        assert!(
            sky > slab + 100,
            "the slab has to stand out: {slab} under {sky}"
        );
        assert_eq!(differing(&off, &three), 0, "{backend:?}: mode 3");
        assert_eq!(differing(&off, &nine), 0, "{backend:?}: mode 9");
    }
}

#[test]
fn a_frame_drawn_smaller_is_sharpened_as_it_scales_up() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // The frame is drawn at a quarter of the target's size, so the scale-up pass runs and it is
        // the pass that sharpens. Reading the same steepest step as the full-size test: if the
        // amount never reached that pass the two images are identical and this is the test that
        // says so.
        let build = |sharpen: f32| -> Option<App> {
            let material = Material {
                base_color: [0.9, 0.2, 0.2, 1.0],
                roughness: 0.6,
                ..Material::default()
            };
            let mut app = scene_in(
                new_app(backend, SIZE)?,
                sphere_mesh(),
                material,
                Transform::IDENTITY,
                4.0,
                [0.0, 0.0, -1.0],
            );
            set_fx(&mut app, |fx| {
                fx.bloom.bloom_intensity = 0.0;
                fx.antialiasing.sharpen = sharpen;
            });
            set(&mut app, |s| s.render_scale = 0.25);
            app.update();
            app.update();
            Some(app)
        };
        let (Some(mut plain), Some(mut crisp)) = (build(0.0), build(1.0)) else {
            continue;
        };
        let (a, b) = (frame(&mut plain), frame(&mut crisp));
        let steepest = |image: &Image| {
            (1..SIZE - 1)
                .map(|x| {
                    let l = luminance(image.pixel(x - 1, SIZE / 2));
                    let r = luminance(image.pixel(x + 1, SIZE / 2));
                    l.abs_diff(r)
                })
                .max()
                .unwrap_or(0)
        };
        let (before, after) = (steepest(&a), steepest(&b));
        println!(
            "{backend:?}: scaled up, the steepest step is {before} plain and {after} sharpened"
        );
        assert!(
            after > before,
            "{backend:?}: the scale-up sharpens the edge, {after} against {before}"
        );
    }
}

/// A red ball in the middle of the frame, lit from the front, drawn at `render_scale` of the
/// target's size and sharpened by `sharpen` as it scales up.
fn scaled_up_ball(backend: Backend, render_scale: f32, sharpen: f32) -> Option<Image> {
    let mut app = scene(backend, 4.0, [0.0, 0.0, -1.0])?;
    set_fx(&mut app, |fx| {
        fx.bloom.bloom_intensity = 0.0;
        fx.antialiasing.sharpen = sharpen;
    });
    set(&mut app, |s| s.render_scale = render_scale);
    app.update();
    app.update();
    Some(frame(&mut app))
}

#[test]
fn a_frame_scaled_up_stays_where_it_was_drawn() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // A level edge through the middle of the frame, drawn at a quarter of the target's size:
        // it lies between two rows of the small frame, so it belongs between the two middle rows
        // of the target. A filter centred there leaves those two rows as far above the darker
        // side as below the brighter one; one that samples half a pixel off puts the edge on a row.
        let Some(image) = slab_under_the_sky(backend, 0.0, 0, 0.25) else {
            continue;
        };
        let column = |y: u32| luminance(image.pixel(SIZE / 2, y));
        let (sky, slab) = (column(8), column(SIZE - 8));
        let (above, below) = (column(SIZE / 2 - 1), column(SIZE / 2));
        println!(
            "{backend:?}: the rows either side of the edge read {above} and {below}, between {sky} and {slab}"
        );
        assert!(
            sky > slab + 100,
            "the slab has to stand out: {slab} under {sky}"
        );
        assert!(
            (above + below).abs_diff(sky + slab) * 8 <= sky - slab,
            "{backend:?}: the edge moved off the middle, {above} and {below} between {sky} and {slab}"
        );
    }
}

#[test]
fn the_scale_up_sharpens_a_pixel_that_sits_on_the_middle_of_a_source_texel() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // At a third of the target's size every third pixel's centre is the centre of a source
        // texel, where the filtered colour is that texel's own: a limit taken from the difference
        // between the two is zero there, and those pixels are never sharpened.
        let (Some(plain), Some(crisp)) = (
            scaled_up_ball(backend, 1.0 / 3.0, 0.0),
            scaled_up_ball(backend, 1.0 / 3.0, 1.0),
        ) else {
            continue;
        };
        let centred = |n: u32| n % 3 == 1;
        let (mut on_centres, mut elsewhere) = (0, 0);
        for y in 0..SIZE {
            for x in 0..SIZE {
                if plain.pixel(x, y) != crisp.pixel(x, y) {
                    match centred(x) && centred(y) {
                        true => on_centres += 1,
                        false => elsewhere += 1,
                    }
                }
            }
        }
        println!(
            "{backend:?}: sharpening moved {on_centres} pixels on texel centres and {elsewhere} others"
        );
        assert!(elsewhere > 0, "{backend:?}: nothing was sharpened at all");
        assert!(
            on_centres > 0,
            "{backend:?}: the pixels on texel centres were left unsharpened"
        );
    }
}

#[test]
fn a_lightmap_lights_a_surface_the_lights_do_not_reach() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // A surface nothing illuminates: no sun, and the ambient turned off. With a baked image it
        // still shows the image, because light that was baked is not the lights' to compute.
        let build = |lightmap: bool| -> Option<App> {
            let mut app = new_app(backend, SIZE)?;
            let baked = match lightmap {
                true => Some(spawn_texture(
                    &mut app.registry,
                    8,
                    8,
                    vec![[0u8, 200, 0, 255]; 8 * 8].concat(),
                )),
                false => None,
            };
            let mut app = scene_in(
                app,
                sphere_mesh(),
                // White, so the baked image is the only thing that can light it.
                Material {
                    base_color: [1.0, 1.0, 1.0, 1.0],
                    lightmap_tex: baked,
                    ..Material::default()
                },
                Transform::IDENTITY,
                4.0,
                [0.0, 0.0, -1.0],
            );
            set_shadow_strength(&mut app, 0.0);
            set_fx(&mut app, |fx| {
                fx.bloom.bloom_intensity = 0.0;
                // Well below the tonemap's clip point, so added light reads as added light.
                fx.exposure.exposure = -4.0;
            });
            black_sky(&mut app);
            app.update();
            app.update();
            Some(app)
        };
        let (Some(mut plain), Some(mut lit)) = (build(false), build(true)) else {
            continue;
        };
        let (a, b) = (
            frame(&mut plain).pixel(SIZE / 2, SIZE / 2),
            frame(&mut lit).pixel(SIZE / 2, SIZE / 2),
        );
        println!("{backend:?}: without a lightmap {a:?}, with one {b:?}");
        assert!(
            b[1] > a[1] + 20,
            "{backend:?}: the baked image lights the surface, {b:?} against {a:?}"
        );
    }
}

#[test]
fn a_spot_light_lights_a_cone_and_a_point_light_the_whole_sphere() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // A lamp in front of a white ball, aimed either at it or well past it. A point light does
        // not care which way it points; a spot light does, and that is the whole difference.
        let build = |spot: bool, aimed: bool| -> Option<App> {
            let mut app = scene_in(
                new_app(backend, SIZE)?,
                sphere_mesh(),
                Material {
                    base_color: [0.9, 0.9, 0.9, 1.0],
                    roughness: 0.9,
                    ..Material::default()
                },
                Transform::IDENTITY,
                4.0,
                [0.0, 0.0, -1.0],
            );
            // Three metres in front of the ball, shining back towards it or off to one side.
            let direction = match aimed {
                true => [0.0, 0.0, -1.0],
                false => [1.0, 0.0, 0.0],
            };
            let pose = Transform {
                translation: [0.0, 0.0, 2.5],
                ..Transform::looking_along(direction)
            };
            let e = app.registry.spawn((pose,));
            let color = [1.0, 0.85, 0.6];
            if spot {
                app.registry.insert(
                    e,
                    (SpotLight {
                        color,
                        intensity: 40.0,
                        range: 12.0,
                        inner_angle: soft_edge(0.35),
                        outer_angle: 0.35,
                        ..SpotLight::default()
                    },),
                );
            } else {
                app.registry.insert(
                    e,
                    (PointLight {
                        color,
                        intensity: 40.0,
                        range: 12.0,
                        ..PointLight::default()
                    },),
                );
            }
            set_shadow_strength(&mut app, 0.0);
            set_fx(&mut app, |fx| {
                fx.bloom.bloom_intensity = 0.0;
            });
            app.update();
            app.update();
            Some(app)
        };
        let pick =
            |a: Option<App>| a.map(|mut app| luminance(frame(&mut app).pixel(SIZE / 2, SIZE / 2)));
        let (Some(point_at), Some(point_away)) =
            (pick(build(false, true)), pick(build(false, false)))
        else {
            continue;
        };
        let (Some(spot_at), Some(spot_away)) = (pick(build(true, true)), pick(build(true, false)))
        else {
            continue;
        };
        println!(
            "{backend:?}: point aimed {point_at} past {point_away}, spot aimed {spot_at} past {spot_away}"
        );
        // A point light lights the ball whichever way it is turned...
        assert!(
            point_away.abs_diff(point_at) < 30,
            "{backend:?}: a point light does not aim, {point_away} against {point_at}"
        );
        // ...and a spot light only while the ball is inside its cone.
        assert!(
            spot_away + 60 < spot_at,
            "{backend:?}: a spot light lights only inside its cone, {spot_away} against {spot_at}"
        );
    }
}

#[test]
fn turning_a_spot_lights_entity_turns_its_cone() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // The lamp of the test above. Its cone points down its entity's -Z, which is at the ball
        // while the entity is unturned; a quarter turn of the entity round Y takes -Z onto -X,
        // off to one side of the ball -- the entity's rotation is all that aims it.
        let build = |rotation: [f32; 4]| -> Option<u32> {
            let mut app = scene_in(
                new_app(backend, SIZE)?,
                sphere_mesh(),
                Material {
                    base_color: [0.9, 0.9, 0.9, 1.0],
                    roughness: 0.9,
                    ..Material::default()
                },
                Transform::IDENTITY,
                4.0,
                [0.0, 0.0, -1.0],
            );
            let e = app.registry.spawn((Transform {
                translation: [0.0, 0.0, 2.5],
                rotation,
                scale: [1.0; 3],
            },));
            app.registry.insert(
                e,
                (SpotLight {
                    color: [1.0, 0.85, 0.6],
                    intensity: 40.0,
                    range: 12.0,
                    inner_angle: soft_edge(0.35),
                    outer_angle: 0.35,
                    ..SpotLight::default()
                },),
            );
            set_fx(&mut app, |fx| fx.bloom.bloom_intensity = 0.0);
            app.update();
            app.update();
            Some(luminance(center(&frame(&mut app))))
        };
        let half = std::f32::consts::FRAC_1_SQRT_2;
        let (Some(aside), Some(turned)) =
            (build([0.0, half, 0.0, half]), build([0.0, 0.0, 0.0, 1.0]))
        else {
            continue;
        };
        println!(
            "{backend:?}: the ball reads {aside} with the cone aside, {turned} turned onto it"
        );
        assert!(
            aside + 60 < turned,
            "{backend:?}: turning the entity aims the cone at the ball, {aside} against {turned}"
        );
    }
}

#[test]
fn a_spot_with_no_inner_angle_falls_off_across_its_whole_cone() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // A wall three meters in front of the eye, lit by a spot at the eye aimed straight at it,
        // read on the cone's axis and half-way out to its edge. A cone that is whole up to nine
        // tenths of its angle is as bright half-way out as distance and slope leave it; one with
        // no inner angle has already lost light there, because it falls off from the axis on.
        let outer = 0.5f32;
        let build = |inner_angle: f32| -> Option<(u32, u32)> {
            let mut app = new_app(backend, SIZE)?;
            let mesh = Some(spawn_mesh(&mut app.registry, &box_mesh()));
            let material = Some(app.registry.spawn((Material {
                base_color: [0.9, 0.9, 0.9, 1.0],
                roughness: 0.9,
                ..Material::default()
            },)));
            let eye = Transform::from_translation([0.0, 0.0, 3.0]);
            app.registry.spawn((
                eye,
                Camera {
                    fov_y: FOV,
                    near: NEAR,
                    active: 1,
                    target: None,
                },
            ));
            app.registry.spawn((
                Transform {
                    translation: [0.0, 0.0, -0.1],
                    rotation: [0.0, 0.0, 0.0, 1.0],
                    scale: [6.0, 6.0, 0.1],
                },
                MeshInstance { mesh, material },
            ));
            app.registry.spawn((
                eye,
                SpotLight {
                    intensity: 5.0,
                    range: 12.0,
                    inner_angle,
                    outer_angle: outer,
                    ..SpotLight::default()
                },
            ));
            set_fx(&mut app, |fx| {
                fx.bloom.bloom_intensity = 0.0;
            });
            black_sky(&mut app);
            app.update();
            app.update();
            let image = frame(&mut app);
            let at = |angle: f32| {
                let p = Vec3::new(3.0 * angle.tan(), 0.0, 0.0);
                let (x, y) = pixel_from(Vec3::new(0.0, 0.0, 3.0), glam::Quat::IDENTITY, p);
                luminance(image.pixel(x, y))
            };
            Some((at(0.0), at(0.5 * outer)))
        };
        let (Some(whole), Some(falling)) = (build(0.9 * outer), build(0.0)) else {
            continue;
        };
        println!(
            "{backend:?}: on the axis and half-way out, {whole:?} whole to nine tenths and \
             {falling:?} with no inner angle"
        );
        assert!(
            whole.0.abs_diff(falling.0) <= 3 && falling.0 > 120,
            "{backend:?}: both are whole on the axis, {} and {}",
            whole.0,
            falling.0
        );
        assert!(
            falling.1 + 25 < whole.1,
            "{backend:?}: with no inner angle the light has fallen off half-way out, {} against {}",
            falling.1,
            whole.1
        );
        assert!(
            falling.1 > 40,
            "{backend:?}: and it still reaches there, {}",
            falling.1
        );
    }
}

#[test]
fn the_light_complexity_view_rises_where_more_lights_reach() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // The same scene with one lamp reaching the ball and with three. The view paints how many
        // lights reach each pixel, so the average over the ball rises with the count -- and it is
        // not the shading, because nothing about the lights themselves changes.
        let build = |lamps: usize| -> Option<App> {
            let mut app = scene_in(
                new_app(backend, SIZE)?,
                sphere_mesh(),
                Material {
                    base_color: [0.9, 0.9, 0.9, 1.0],
                    roughness: 0.9,
                    ..Material::default()
                },
                Transform::IDENTITY,
                4.0,
                [0.0, 0.0, -1.0],
            );
            for i in 0..lamps {
                let x = (i as f32 - 1.0) * 1.2;
                let e = app
                    .registry
                    .spawn((Transform::from_translation([x, 0.5, 2.5]),));
                app.registry.insert(
                    e,
                    (PointLight {
                        color: [1.0, 0.9, 0.8],
                        intensity: 12.0,
                        range: 8.0,
                        ..PointLight::default()
                    },),
                );
            }
            set(&mut app, |s| {
                s.debug_view = DebugView::LightComplexity as u32;
            });
            set_fx(&mut app, |fx| fx.bloom.bloom_intensity = 0.0);
            app.update();
            app.update();
            Some(app)
        };
        let brightness = |lamps: usize| -> Option<u32> {
            let mut app = build(lamps)?;
            let image = frame(&mut app);
            let mut sum = 0u32;
            for y in (SIZE / 3)..(2 * SIZE / 3) {
                for x in (SIZE / 3)..(2 * SIZE / 3) {
                    sum += luminance(image.pixel(x, y));
                }
            }
            Some(sum)
        };
        let (Some(one), Some(three)) = (brightness(1), brightness(3)) else {
            continue;
        };
        println!("{backend:?}: one lamp reads {one}, three read {three}");
        assert!(
            three > one,
            "{backend:?}: more lights reach the ball, {three} against {one}"
        );
        // The view is a count, so it is shown as written: the sun and one lamp are two lights
        // walked and two reaching, the sun and three lamps four of each. A tone curve would bend
        // that.
        let (Some(mut one), Some(mut three)) = (build(1), build(3)) else {
            continue;
        };
        let (two, four) = (center(&frame(&mut one)), center(&frame(&mut three)));
        println!("{backend:?}: two lights show {two:?}, four show {four:?}");
        assert_eq!(
            (lights_shown(two[0]), lights_shown(two[1]), two[2]),
            (2, 2, 0),
            "{backend:?}: two lights walked and two reaching, {two:?}"
        );
        assert_eq!(
            (lights_shown(four[0]), lights_shown(four[1]), four[2]),
            (4, 4, 0),
            "{backend:?}: four lights walked and four reaching, {four:?}"
        );
    }
}

/// The count one channel of the light complexity view shows: the view writes a count out of 32,
/// and the frame is sRGB-encoded.
fn lights_shown(channel: u8) -> u32 {
    let c = f32::from(channel) / 255.0;
    let linear = match c <= 0.04045 {
        true => c / 12.92,
        false => ((c + 0.055) / 1.055).powf(2.4),
    };
    (linear * 32.0).round() as u32
}

#[test]
fn the_light_complexity_view_tells_the_lights_a_pixel_walks_from_the_ones_that_reach_it() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // A sun and a spot whose cone points off to one side of the ball. The middle of the ball
        // is in the spot's range, so its loop walks both lights, and only the sun reaches it: red
        // is what the pixel pays for and green is what it is shaded by.
        let Some(app) = new_app(backend, SIZE) else {
            continue;
        };
        let mut app = scene_in(
            app,
            sphere_mesh(),
            Material {
                base_color: [0.9, 0.9, 0.9, 1.0],
                roughness: 0.9,
                ..Material::default()
            },
            Transform::IDENTITY,
            4.0,
            [0.0, 0.0, -1.0],
        );
        let e = app.registry.spawn((Transform {
            translation: [0.0, 0.0, 2.5],
            ..Transform::looking_along([1.0, 0.0, 0.0])
        },));
        app.registry.insert(
            e,
            (SpotLight {
                color: [1.0, 0.85, 0.6],
                intensity: 40.0,
                range: 12.0,
                inner_angle: soft_edge(0.35),
                outer_angle: 0.35,
                ..SpotLight::default()
            },),
        );
        set(&mut app, |s| {
            s.debug_view = DebugView::LightComplexity as u32;
        });
        set_fx(&mut app, |fx| fx.bloom.bloom_intensity = 0.0);
        app.update();
        app.update();
        let shown = center(&frame(&mut app));
        println!("{backend:?}: a sun and a spot turned away show {shown:?}");
        assert_eq!(
            (lights_shown(shown[0]), lights_shown(shown[1]), shown[2]),
            (2, 1, 0),
            "{backend:?}: two lights walked and one reaching, {shown:?}"
        );
    }
}

#[test]
fn an_emissive_image_varies_what_a_surface_gives_off() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // A surface with a dark emission and an image that is bright green on its left half and
        // black on its right. The emission is added after shading and is not lit, so the two halves
        // of the ball differ by exactly what the image carries.
        let build = |image: bool| -> Option<App> {
            let mut app = new_app(backend, SIZE)?;
            let half = |x: usize| -> [u8; 4] {
                match x < 4 {
                    true => [0, 255, 0, 255],
                    false => [0, 0, 0, 255],
                }
            };
            let texture = match image {
                true => {
                    let mut pixels = Vec::with_capacity(8 * 8 * 4);
                    for _ in 0..8 {
                        for x in 0..8 {
                            pixels.extend_from_slice(&half(x));
                        }
                    }
                    Some(spawn_texture(&mut app.registry, 8, 8, pixels))
                }
                false => None,
            };
            let mut app = scene_in(
                app,
                sphere_mesh(),
                Material {
                    base_color: [0.0, 0.0, 0.0, 1.0],
                    emissive: [0.4, 0.4, 0.4],
                    emissive_tex: texture,
                    ..Material::default()
                },
                Transform::IDENTITY,
                4.0,
                [0.0, 0.0, -1.0],
            );
            set_shadow_strength(&mut app, 0.0);
            set_fx(&mut app, |fx| {
                fx.bloom.bloom_intensity = 0.0;
            });
            black_sky(&mut app);
            app.update();
            app.update();
            Some(app)
        };
        let (Some(mut flat), Some(mut painted)) = (build(false), build(true)) else {
            continue;
        };
        let (fa, pa) = (frame(&mut flat), frame(&mut painted));
        // Which part of the ball the image's green lands on depends on the sphere's own texture
        // coordinates, so the reading is taken over the frame: the greenest pixel there is, with
        // the image and without it.
        let greenest = |image: &Image| -> i32 {
            (0..SIZE)
                .flat_map(|y| (0..SIZE).map(move |x| (x, y)))
                .map(|(x, y)| {
                    let p = image.pixel(x, y);
                    p[1] as i32 - (p[0] as i32 + p[2] as i32) / 2
                })
                .max()
                .unwrap_or(0)
        };
        let (before, after) = (greenest(&fa), greenest(&pa));
        println!(
            "{backend:?}: the greenest pixel is {before} without an image and {after} with one"
        );
        assert!(
            after > before + 60,
            "{backend:?}: the image's green shows on the surface, {after} against {before}"
        );
    }
}

#[test]
fn a_see_through_surface_shows_the_image_its_material_names() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // The same half-transparent ball with and without a red image. Until the forward pass could
        // sample materials at all, the two frames were identical to the digit.
        let build = |textured: bool| -> Option<App> {
            let mut app = new_app(backend, SIZE)?;
            let texture = match textured {
                true => Some(spawn_texture(
                    &mut app.registry,
                    8,
                    8,
                    vec![[240u8, 40, 40, 255]; 8 * 8].concat(),
                )),
                false => None,
            };
            let mut app = scene_in(
                app,
                sphere_mesh(),
                Material {
                    // One layer of it covers what the eye sees: the ball's far half is culled.
                    base_color: [0.1, 0.2, 0.9, 0.7],
                    blend: Material::BLEND,
                    // Rough, so the middle of the ball shows its colour and not the sun's
                    // highlight.
                    roughness: 0.9,
                    base_color_tex: texture,
                    ..Material::default()
                },
                Transform::IDENTITY,
                4.0,
                [0.0, 0.0, -1.0],
            );
            set_fx(&mut app, |fx| fx.bloom.bloom_intensity = 0.0);
            app.update();
            app.update();
            Some(app)
        };
        let (Some(mut plain), Some(mut mapped)) = (build(false), build(true)) else {
            continue;
        };
        let a = frame(&mut plain).pixel(SIZE / 2, SIZE / 2);
        let b = frame(&mut mapped).pixel(SIZE / 2, SIZE / 2);
        println!("{backend:?}: see-through without an image {a:?}, with one {b:?}");
        // A dark red image over a blue material pulls the blue out of what the surface
        // contributes, which is what a tinted image does to a tinted surface.
        assert!(
            b[2] + 15 < a[2],
            "{backend:?}: the image takes the blue out, {b:?} against {a:?}"
        );
    }
}

#[test]
fn a_see_through_surface_gives_off_the_emission_its_image_carries() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // An unlit see-through surface: what it shows is its base colour plus its emission, so an
        // emission image is the whole of the difference.
        let build = |textured: bool| -> Option<App> {
            let mut app = new_app(backend, SIZE)?;
            let texture = match textured {
                true => Some(spawn_texture(
                    &mut app.registry,
                    8,
                    8,
                    vec![[20u8, 235, 20, 255]; 8 * 8].concat(),
                )),
                false => None,
            };
            let mut app = scene_in(
                app,
                sphere_mesh(),
                Material {
                    // One layer of it covers what the eye sees: the ball's far half is culled.
                    base_color: [0.1, 0.1, 0.1, 0.84],
                    blend: Material::BLEND,
                    emissive: [0.5, 0.5, 0.5],
                    emissive_tex: texture,
                    shading: Material::UNLIT,
                    ..Material::default()
                },
                Transform::IDENTITY,
                4.0,
                [0.0, 0.0, -1.0],
            );
            set_fx(&mut app, |fx| fx.bloom.bloom_intensity = 0.0);
            app.update();
            app.update();
            Some(app)
        };
        let (Some(mut plain), Some(mut mapped)) = (build(false), build(true)) else {
            continue;
        };
        let (fa, pa) = (frame(&mut plain), frame(&mut mapped));
        let a = fa.pixel(SIZE / 2, SIZE / 2);
        let b = pa.pixel(SIZE / 2, SIZE / 2);
        println!("{backend:?}: emission without an image {a:?}, with one {b:?}");
        assert!(
            b[1] > b[0] + 30 && b[1] > b[2] + 30,
            "{backend:?}: the image's green is what it gives off, {b:?} against {a:?}"
        );
    }
}

#[test]
fn a_low_poly_see_through_ball_is_shaded_as_smoothly_as_the_same_ball_opaque() {
    let _gpu = one_at_a_time();
    const SIZE: u32 = 256;
    for backend in backends() {
        // A ball of 192 triangles whose vertices carry the sphere's own normals, lit from the
        // side. Shaded with those it is a smooth gradient; shaded with each triangle's own facing
        // it is facets, a step at every edge. The largest step between two neighbouring pixels,
        // well inside the ball, tells the two apart.
        let step = |alpha: f32| -> Option<u32> {
            let mut app = scene_in(
                new_app(backend, SIZE)?,
                builder::build(&builder::cube_sphere(4)),
                Material {
                    base_color: [0.8, 0.8, 0.8, alpha],
                    blend: if alpha < 1.0 {
                        Material::BLEND
                    } else {
                        Material::OPAQUE
                    },
                    roughness: 0.8,
                    ..Material::default()
                },
                Transform::IDENTITY,
                2.5,
                [-1.0, -0.3, -1.0],
            );
            set_shadow_strength(&mut app, 0.0);
            set_fx(&mut app, |fx| {
                fx.bloom.bloom_intensity = 0.0;
            });
            app.update();
            app.update();
            let image = frame(&mut app);
            // Seven tenths of the silhouette of a unit ball 2.5 m away, in pixels.
            let rim = (1.0f32 / 2.5).asin().tan() / (FOV / 2.0).tan() * SIZE as f32 / 2.0;
            let inside = (0.7 * rim) as i32;
            let middle = (SIZE / 2) as i32;
            let at =
                |x: i32, y: i32| luminance(image.pixel((middle + x) as u32, (middle + y) as u32));
            let mut largest = 0;
            for y in -inside..=inside {
                for x in -inside..inside {
                    if x * x + y * y <= inside * inside
                        && (x + 1) * (x + 1) + y * y <= inside * inside
                    {
                        largest = largest.max(at(x, y).abs_diff(at(x + 1, y)));
                    }
                }
            }
            Some(largest)
        };
        let (Some(opaque), Some(see_through)) = (step(1.0), step(0.95)) else {
            continue;
        };
        println!(
            "{backend:?}: the largest step between neighbours is {opaque} on the opaque ball and \
             {see_through} on the see-through one"
        );
        assert!(
            see_through <= opaque + 10,
            "{backend:?}: the see-through ball has edges the opaque one does not, a step of \
             {see_through} against {opaque}"
        );
    }
}

#[test]
fn a_ball_all_but_opaque_is_lit_as_the_same_ball_opaque() {
    let _gpu = one_at_a_time();
    const SIZE: u32 = 128;
    const EYE: f32 = 2.5;
    // A glossy grey ball, opaque and at alpha 0.999: the one is drawn by the deferred path and the
    // other by the forward pass, and a thousandth of what is behind is below what eight bits show.
    // Each place adds to a sunlit scene what puts the ball in it. Screen-space reflection and
    // ambient occlusion stay off: they read the opaque surfaces' depth, which a see-through surface
    // is not in.
    let solid = |app: &mut App, mesh: &VgMesh, at: [f32; 3], scale: [f32; 3]| {
        let mesh = Some(spawn_mesh(&mut app.registry, mesh));
        let material = Some(app.registry.spawn((Material::default(),)));
        app.registry.spawn((
            Transform {
                translation: at,
                rotation: [0.0, 0.0, 0.0, 1.0],
                scale,
            },
            MeshInstance { mesh, material },
        ));
    };
    // A place: its name, where the sun comes from, and what puts the ball in it.
    type Place<'a> = (&'a str, [f32; 3], &'a dyn Fn(&mut App));
    let places: [Place; 5] = [
        ("in the sun", [-1.0, -0.5, -1.0], &|_| {}),
        // A slab over the left half of the ball, the sun coming down past it.
        ("in a cascade shadow", [0.0, -1.0, -0.4], &|app| {
            solid(app, &box_mesh(), [-1.5, 2.0, 0.0], [1.5, 0.05, 1.5])
        }),
        ("inside a probe", [-1.0, -0.5, -1.0], &|app| {
            spawn_probe(app, [1.0, 0.1, 0.1, 1.0]);
        }),
        ("in fog", [-1.0, -0.5, -1.0], &|app| {
            set_fog(
                app,
                Fog {
                    density: 0.3,
                    color: [0.2, 0.5, 0.9],
                    ..Fog::default()
                },
            )
        }),
        // A dim sun and a spot over the front of the ball, with a small ball in its way whose
        // shadow lands on the big one from the spot's tile in the atlas.
        ("near a spot", [-1.0, -0.5, -1.0], &|app| {
            each::<DirectionalLight>(app, |l| l.illuminance = 0.2);
            app.registry.spawn((
                Transform {
                    translation: [0.0, 2.5, 1.5],
                    ..Transform::looking_along([0.0, -2.5, -1.5])
                },
                SpotLight {
                    intensity: 20.0,
                    outer_angle: 0.6,
                    inner_angle: soft_edge(0.6),
                    ..SpotLight::default()
                },
            ));
            solid(app, &sphere_mesh(), [0.25, 1.84, 1.1], [0.2; 3]);
        }),
    ];
    for backend in backends() {
        let mut lit_differently = vec![];
        for &(place, sun, add) in &places {
            let draw = |alpha: f32| -> Option<Image> {
                let mut app = scene_in(
                    new_app(backend, SIZE)?,
                    sphere_mesh(),
                    Material {
                        base_color: [0.8, 0.8, 0.8, alpha],
                        blend: if alpha < 1.0 {
                            Material::BLEND
                        } else {
                            Material::OPAQUE
                        },
                        roughness: 0.35,
                        ..Material::default()
                    },
                    Transform::IDENTITY,
                    EYE,
                    sun,
                );
                add(&mut app);
                set_fx(&mut app, |fx| {
                    fx.bloom.bloom_intensity = 0.0;
                    fx.reflections.reflections = 0.0;
                    fx.ambient_occlusion.ambient_occlusion = 0.0;
                });
                // The shadows the lit passes read are the frame before's.
                app.update();
                app.update();
                Some(frame(&mut app))
            };
            let (Some(opaque), Some(see_through)) = (draw(1.0), draw(0.999)) else {
                continue;
            };
            // The ball's pixels, short of its rim, where a pixel is all ball in both.
            let rim = (1.0f32 / EYE).asin().tan() / (FOV / 2.0).tan() * SIZE as f32 / 2.0;
            let inside = (0.85 * rim) as i32;
            let middle = (SIZE / 2) as i32;
            let mut ball = 0;
            let mut largest = 0;
            for y in -inside..=inside {
                for x in -inside..=inside {
                    if x * x + y * y > inside * inside {
                        continue;
                    }
                    let (px, py) = ((middle + x) as u32, (middle + y) as u32);
                    let (a, b) = (opaque.pixel(px, py), see_through.pixel(px, py));
                    ball += 1;
                    largest = (0..3).fold(largest, |m, c| m.max(a[c].abs_diff(b[c])));
                }
            }
            println!(
                "{backend:?} {place}: over {ball} pixels the largest difference is {largest}, \
                 the middle {:?} opaque and {:?} see-through",
                opaque.pixel(middle as u32, middle as u32),
                see_through.pixel(middle as u32, middle as u32)
            );
            // Every channel of every pixel within 2 of 255: the blend's rounding, and no more.
            if largest > 2 {
                lit_differently.push((place, largest));
            }
        }
        assert!(
            lit_differently.is_empty(),
            "{backend:?}: the see-through ball is lit differently, by up to {lit_differently:?}"
        );
    }
}

#[test]
fn a_see_through_surface_takes_the_normal_its_image_carries() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // An unlit surface would not show a normal at all, so this one is lit and the image tilts
        // every normal the same way: a surface whose normals lean towards the light takes more of it.
        let build = |textured: bool| -> Option<App> {
            let mut app = new_app(backend, SIZE)?;
            let texture = match textured {
                // A normal leaning hard to one side: x = 1 in tangent space.
                true => Some(spawn_texture(
                    &mut app.registry,
                    8,
                    8,
                    vec![[255u8, 128, 128, 255]; 8 * 8].concat(),
                )),
                false => None,
            };
            let mut app = scene_in(
                app,
                sphere_mesh(),
                Material {
                    base_color: [0.8, 0.8, 0.8, 0.6],
                    blend: Material::BLEND,
                    roughness: 0.9,
                    normal_tex: texture,
                    ..Material::default()
                },
                Transform::IDENTITY,
                4.0,
                [0.0, 0.0, -1.0],
            );
            set_shadow_strength(&mut app, 0.0);
            set_fx(&mut app, |fx| {
                fx.bloom.bloom_intensity = 0.0;
            });
            app.update();
            app.update();
            Some(app)
        };
        let (Some(mut plain), Some(mut bent)) = (build(false), build(true)) else {
            continue;
        };
        let (fa, pa) = (frame(&mut plain), frame(&mut bent));
        // The whole frame: the image tilts every normal, so the two differ wherever the surface is.
        let differing = fa
            .rgba
            .chunks(4)
            .zip(pa.rgba.chunks(4))
            .filter(|(p, q)| p.iter().zip(q.iter()).any(|(x, y)| x.abs_diff(*y) > 6))
            .count();
        println!("{backend:?}: {differing} pixels move when the normal image is applied");
        assert!(
            differing > 100,
            "{backend:?}: the normal image tilts the surface, {differing} pixels"
        );
    }
}

#[test]
fn a_see_through_surface_reads_roughness_from_green_and_metalness_from_blue() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // A material that is all metal and all rough, under an image that keeps the roughness
        // (green 255) and takes the metal away (blue 0): what is left is a rough surface that is no
        // metal, which a material can also say without an image. The two must draw the same. Read
        // the channels the other way round and the ball is a mirror-smooth metal instead.
        let build = |metallic: f32, textured: bool| -> Option<App> {
            let mut app = new_app(backend, SIZE)?;
            let texture = match textured {
                true => Some(spawn_texture(
                    &mut app.registry,
                    8,
                    8,
                    vec![[0u8, 255, 0, 255]; 8 * 8].concat(),
                )),
                false => None,
            };
            let mut app = scene_in(
                app,
                sphere_mesh(),
                Material {
                    base_color: [0.8, 0.8, 0.8, 0.6],
                    blend: Material::BLEND,
                    metallic,
                    roughness: 1.0,
                    metal_rough_tex: texture,
                    ..Material::default()
                },
                Transform::IDENTITY,
                4.0,
                [0.0, 0.0, -1.0],
            );
            set_fx(&mut app, |fx| fx.bloom.bloom_intensity = 0.0);
            app.update();
            app.update();
            Some(app)
        };
        let (Some(mut plain), Some(mut mapped)) = (build(0.0, false), build(1.0, true)) else {
            continue;
        };
        let (fa, pa) = (frame(&mut plain), frame(&mut mapped));
        let differing = fa
            .rgba
            .chunks(4)
            .zip(pa.rgba.chunks(4))
            .filter(|(p, q)| p.iter().zip(q.iter()).any(|(x, y)| x.abs_diff(*y) > 6))
            .count();
        println!(
            "{backend:?}: {differing} pixels differ between a rough non-metal and the image that \
             makes one, centres {:?} and {:?}",
            center(&fa),
            center(&pa)
        );
        assert_eq!(
            differing, 0,
            "{backend:?}: the image's green is the roughness and its blue the metalness"
        );
    }
}

/// An 8 x 8 render target a pass fills with `rgba` every frame, the bytes an image of that colour
/// would hold.
fn filled_target(app: &mut App, rgba: [u8; 4]) -> luna_ecs::Entity {
    let target = app.registry.spawn((GpuTexture {
        width: 8,
        height: 8,
        format: GpuTexture::RGBA8,
        usage: GpuTexture::RENDER_TARGET | GpuTexture::SAMPLED,
    },));
    let [r, g, b, a] = rgba.map(|c| f32::from(c) / 255.0);
    let wgsl = format!(
        "@fragment fn fs_main() -> @location(0) vec4f {{ return vec4f({r:.6}, {g:.6}, {b:.6}, {a:.6}); }}"
    );
    let shader = spawn_shader(&mut app.registry, &wgsl);
    let slot = Slot::Simulate.symbol(&mut app.registry);
    let pass = app.registry.spawn((RenderPass {
        slot,
        kind: RenderPass::FULLSCREEN,
        shader: Some(shader),
        target: Some(target),
        ..RenderPass::default()
    },));
    set_pass_bindings(&mut app.registry, pass, &[]);
    target
}

#[test]
fn an_image_with_transparent_texels_blends_only_when_its_material_says_so() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // A blue ball in front of a red one, its image a quarter opaque, as a file and as a render
        // target. The material's own alpha is 1, so only its blend can say what the image's alpha
        // means.
        let build = |target: bool, blend: Option<u32>| -> Option<[u8; 4]> {
            let mut app = new_app(backend, SIZE)?;
            let texel = [20u8, 20, 220, 60];
            let texture = match target {
                true => filled_target(&mut app, texel),
                false => spawn_texture(&mut app.registry, 8, 8, texel.repeat(8 * 8)),
            };
            let mut app = scene_in(
                app,
                sphere_mesh(),
                Material {
                    base_color: [0.9, 0.2, 0.2, 1.0],
                    roughness: 0.6,
                    ..Material::default()
                },
                Transform::IDENTITY,
                4.0,
                [0.0, 0.0, -1.0],
            );
            // Without a blend there is no front ball at all: what the red one reads alone.
            if let Some(blend) = blend {
                let mesh = spawn_mesh(&mut app.registry, &sphere_mesh());
                let material = app.registry.spawn((Material {
                    base_color: [1.0, 1.0, 1.0, 1.0],
                    roughness: 0.4,
                    base_color_tex: Some(texture),
                    blend,
                    ..Material::default()
                },));
                app.registry.spawn((
                    Transform {
                        translation: [0.0, 0.0, 1.5],
                        rotation: [0.0, 0.0, 0.0, 1.0],
                        scale: [1.6, 1.6, 1.6],
                    },
                    MeshInstance {
                        mesh: Some(mesh),
                        material: Some(material),
                    },
                ));
            }
            set_fx(&mut app, |fx| fx.bloom.bloom_intensity = 0.0);
            app.update();
            app.update();
            Some(frame(&mut app).pixel(SIZE / 2, SIZE / 2))
        };
        for (source, target) in [("a file", false), ("a render target", true)] {
            let (Some(a), Some(b), Some(bare)) = (
                build(target, Some(Material::OPAQUE)),
                build(target, Some(Material::BLEND)),
                build(target, None),
            ) else {
                continue;
            };
            println!("{backend:?}, {source}: opaque {a:?}, blended {b:?}, no front ball {bare:?}");
            // Opaque, the front ball hides the red one whatever its image's alpha. Blended, the red
            // behind shows through, and the front ball still adds its blue.
            assert!(
                a[0] + 40 < bare[0],
                "{backend:?}, {source}: an opaque surface hides what is behind it, {a:?} against \
                 {bare:?}"
            );
            assert!(
                b[0] > a[0] + 20,
                "{backend:?}, {source}: the red behind shows through the blended image, {b:?} \
                 against {a:?}"
            );
            assert!(
                b[2] > bare[2] + 20,
                "{backend:?}, {source}: the blended image adds its blue, {b:?} against {bare:?}"
            );
        }
    }
}

#[test]
fn a_cutout_drops_its_transparent_fragments_instead_of_blending_them() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // A blue ball in front of a red one, with an image whose alpha is 0.3: below the cutoff, so
        // a cutout drops every fragment, while blending would tint what is behind with 30% blue.
        let build = |cutoff: f32| -> Option<App> {
            let mut app = new_app(backend, SIZE)?;
            let texture = spawn_texture(
                &mut app.registry,
                8,
                8,
                vec![[20u8, 20, 220, 77]; 8 * 8].concat(),
            );
            let mut app = scene_in(
                app,
                sphere_mesh(),
                Material {
                    base_color: [0.9, 0.2, 0.2, 1.0],
                    roughness: 0.6,
                    ..Material::default()
                },
                Transform::IDENTITY,
                4.0,
                [0.0, 0.0, -1.0],
            );
            let mesh = spawn_mesh(&mut app.registry, &sphere_mesh());
            let material = app.registry.spawn((Material {
                base_color: [1.0, 1.0, 1.0, 1.0],
                roughness: 0.4,
                base_color_tex: Some(texture),
                blend: if cutoff > 0.0 {
                    Material::CUTOUT
                } else {
                    Material::BLEND
                },
                alpha_cutoff: cutoff,
                ..Material::default()
            },));
            app.registry.spawn((
                Transform {
                    translation: [0.0, 0.0, 1.5],
                    rotation: [0.0, 0.0, 0.0, 1.0],
                    scale: [1.6, 1.6, 1.6],
                },
                MeshInstance {
                    mesh: Some(mesh),
                    material: Some(material),
                },
            ));
            set_fx(&mut app, |fx| fx.bloom.bloom_intensity = 0.0);
            app.update();
            app.update();
            Some(app)
        };
        // What the red ball alone reads, for the cutout to match.
        let (Some(mut blended), Some(mut cut)) = (build(0.0), build(0.5)) else {
            continue;
        };
        let b = frame(&mut blended).pixel(SIZE / 2, SIZE / 2);
        let c = frame(&mut cut).pixel(SIZE / 2, SIZE / 2);
        println!("{backend:?}: blended {b:?}, cut out {c:?}");
        // Cut out, the blue cannot touch what is behind it.
        assert!(
            c[2] + 20 < b[2],
            "{backend:?}: a cutout does not blend, {c:?} against {b:?}"
        );
    }
}

#[test]
fn a_cutout_surface_is_part_of_the_deferred_frame() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // A cutout belongs to the deferred path: its surviving fragments claim a texel in the
        // visibility buffer, so the albedo view shows them. A blended surface belongs to the
        // forward pass and appears in no G-buffer at all, so this is the reading that tells the
        // two apart -- the colour of the frame cannot, because either path hides the same pixels.
        let build = |cutoff: f32, view: DebugView| -> Option<App> {
            let mut app = new_app(backend, SIZE)?;
            // An image with transparency: blended when nothing cuts it out, and kept whole by a
            // cutout whose threshold is below its alpha.
            let texture = spawn_texture(
                &mut app.registry,
                8,
                8,
                vec![[200u8, 200, 200, 200]; 8 * 8].concat(),
            );
            let mut app = scene_in(
                app,
                sphere_mesh(),
                Material {
                    base_color: [1.0, 1.0, 1.0, 1.0],
                    roughness: 0.5,
                    base_color_tex: Some(texture),
                    blend: if cutoff > 0.0 {
                        Material::CUTOUT
                    } else {
                        Material::BLEND
                    },
                    alpha_cutoff: cutoff,
                    ..Material::default()
                },
                Transform::IDENTITY,
                4.0,
                [0.0, 0.0, -1.0],
            );
            set(&mut app, |s| s.debug_view = view as u32);
            set_fx(&mut app, |fx| fx.bloom.bloom_intensity = 0.0);
            app.update();
            app.update();
            Some(app)
        };
        let centre = |a: Option<App>| a.map(|mut app| frame(&mut app).pixel(SIZE / 2, SIZE / 2));
        let (Some(cut), Some(blended)) = (
            centre(build(0.5, DebugView::Albedo)),
            centre(build(0.0, DebugView::Albedo)),
        ) else {
            continue;
        };
        println!("{backend:?}: albedo view of a cutout {cut:?}, of a blended surface {blended:?}");
        // The cutout claims a G-buffer texel, so the albedo view shows the surface's own grey there;
        // the blended one leaves the texel untouched and the view falls back to the sky.
        assert!(
            (cut[0] as i32 - 200).abs() < 20,
            "{backend:?}: the cutout writes its albedo, {cut:?}"
        );
        assert!(
            blended[0] > cut[0] + 10,
            "{backend:?}: a blended surface is in no G-buffer, {blended:?} against {cut:?}"
        );
    }
}

#[test]
fn a_cutout_is_drawn_once_and_never_blended_over_itself() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // A cutout whose fragments all survive, in front of a red ball. Its own alpha only decides
        // which fragments survive, so the frame is the same whether that alpha is 1 or 0.9. Unlit,
        // so a second, blended copy of the surface would be a flat colour over the lit one.
        let build = |alpha: f32| -> Option<App> {
            let mut app = new_app(backend, SIZE)?;
            let texture = spawn_texture(
                &mut app.registry,
                8,
                8,
                vec![[200u8, 200, 200, 200]; 8 * 8].concat(),
            );
            let mut app = scene_in(
                app,
                sphere_mesh(),
                Material {
                    base_color: [0.9, 0.2, 0.2, 1.0],
                    roughness: 0.6,
                    ..Material::default()
                },
                Transform::IDENTITY,
                4.0,
                [0.0, 0.0, -1.0],
            );
            let mesh = spawn_mesh(&mut app.registry, &sphere_mesh());
            let material = app.registry.spawn((Material {
                base_color: [1.0, 1.0, 1.0, alpha],
                roughness: 0.4,
                base_color_tex: Some(texture),
                blend: Material::CUTOUT,
                alpha_cutoff: 0.5,
                shading: Material::UNLIT,
                ..Material::default()
            },));
            app.registry.spawn((
                Transform {
                    translation: [0.0, 0.0, 1.5],
                    rotation: [0.0, 0.0, 0.0, 1.0],
                    scale: [1.6, 1.6, 1.6],
                },
                MeshInstance {
                    mesh: Some(mesh),
                    material: Some(material),
                },
            ));
            set_fx(&mut app, |fx| fx.bloom.bloom_intensity = 0.0);
            app.update();
            app.update();
            Some(app)
        };
        let (Some(mut whole), Some(mut faint)) = (build(1.0), build(0.9)) else {
            continue;
        };
        let (a, b) = (frame(&mut whole), frame(&mut faint));
        println!(
            "{backend:?}: a cutout with alpha 1 reads {:?}, with alpha 0.9 {:?}",
            center(&a),
            center(&b)
        );
        assert!(
            a.rgba == b.rgba,
            "{backend:?}: a cutout that keeps its fragments draws them once, {:?} against {:?}",
            center(&a),
            center(&b)
        );
    }
}

#[test]
fn a_cutout_without_an_image_is_kept_or_dropped_whole() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // With no image the material's own alpha is the only alpha there is: at or above the
        // cutoff the whole surface is kept and is part of the deferred frame, below it the whole
        // surface is gone. Neither is blended.
        let build = |alpha: f32, cutoff: f32, view: DebugView| -> Option<Image> {
            let mut app = scene_in(
                new_app(backend, SIZE)?,
                sphere_mesh(),
                Material {
                    base_color: [0.2, 0.2, 0.2, alpha],
                    blend: if cutoff > 0.0 {
                        Material::CUTOUT
                    } else {
                        Material::BLEND
                    },
                    alpha_cutoff: cutoff,
                    ..Material::default()
                },
                Transform::IDENTITY,
                4.0,
                [0.0, 0.0, -1.0],
            );
            set(&mut app, |s| s.debug_view = view as u32);
            set_fx(&mut app, |fx| fx.bloom.bloom_intensity = 0.0);
            app.update();
            app.update();
            Some(frame(&mut app))
        };
        let (Some(kept), Some(dropped), Some(dropped_lit), Some(nothing_lit)) = (
            build(0.6, 0.5, DebugView::Albedo),
            build(0.4, 0.5, DebugView::Albedo),
            build(0.4, 0.5, DebugView::Lit),
            // No cutoff and no alpha: blended with nothing of its own, which is an empty frame.
            build(0.0, 0.0, DebugView::Lit),
        ) else {
            continue;
        };
        let (kept, dropped) = (center(&kept), center(&dropped));
        println!("{backend:?}: albedo view of a cutout kept {kept:?}, of one dropped {dropped:?}");
        // The albedo view shows the sky where no surface claimed the texel.
        assert!(
            i32::from(dropped[0]) > i32::from(kept[0]) + 40,
            "{backend:?}: alpha above the cutoff writes its albedo and alpha below it does not, \
             {kept:?} against {dropped:?}"
        );
        assert!(
            dropped_lit.rgba == nothing_lit.rgba,
            "{backend:?}: a cutout below its cutoff is not drawn at all, {:?} against {:?}",
            center(&dropped_lit),
            center(&nothing_lit)
        );
    }
}

#[test]
fn an_opaque_material_is_part_of_the_deferred_frame_whatever_its_image_holds() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // An image with no alpha at all, as a file and as a render target, on a material marked
        // opaque: the surface is drawn whole, so the albedo view shows its grey.
        for (source, target) in [("a file", false), ("a render target", true)] {
            let Some(mut app) = new_app(backend, SIZE) else {
                continue;
            };
            let texel = [200u8, 200, 200, 0];
            let texture = match target {
                true => filled_target(&mut app, texel),
                false => spawn_texture(&mut app.registry, 8, 8, texel.repeat(8 * 8)),
            };
            let mut app = scene_in(
                app,
                sphere_mesh(),
                Material {
                    base_color: [1.0, 1.0, 1.0, 1.0],
                    base_color_tex: Some(texture),
                    ..Material::default()
                },
                Transform::IDENTITY,
                4.0,
                [0.0, 0.0, -1.0],
            );
            set(&mut app, |s| s.debug_view = DebugView::Albedo as u32);
            set_fx(&mut app, |fx| fx.bloom.bloom_intensity = 0.0);
            app.update();
            app.update();
            let whole = center(&frame(&mut app));
            println!("{backend:?}: albedo view of an opaque surface with {source} {whole:?}");
            assert!(
                (i32::from(whole[0]) - 200).abs() < 20,
                "{backend:?}, {source}: the surface writes its albedo, {whole:?}"
            );
        }
    }
}

/// A white ball at the origin seen from +Z and a spot at (2, 0, 2) travelling along `direction`.
/// With `blocker`, a small ball sits on the line from the spot to the big ball's visible front,
/// which is the middle of the frame. No sun unless `sun`, and a point light in front of the ball
/// when `lamp`.
struct SpotScene {
    direction: [f32; 3],
    outer_angle: f32,
    intensity: f32,
    blocker: bool,
    sun: bool,
    lamp: bool,
}

fn spot_scene(backend: Backend, strength: f32, scene: &SpotScene) -> Option<App> {
    let mut app = new_app(backend, SIZE)?;
    let mesh = Some(spawn_mesh(&mut app.registry, &sphere_mesh()));
    let material = Some(app.registry.spawn((Material {
        base_color: [0.9, 0.9, 0.9, 1.0],
        roughness: 0.6,
        ..Material::default()
    },)));
    app.registry.spawn((
        Transform::from_translation([0.0, 0.0, 4.0]),
        Camera {
            fov_y: FOV,
            near: NEAR,
            active: 1,
            target: None,
        },
    ));
    app.registry
        .spawn((Transform::IDENTITY, MeshInstance { mesh, material }));
    if scene.blocker {
        app.registry.spawn((
            Transform {
                translation: [1.0, 0.0, 1.5],
                rotation: [0.0, 0.0, 0.0, 1.0],
                scale: [0.4, 0.4, 0.4],
            },
            MeshInstance { mesh, material },
        ));
    }
    if scene.sun {
        // Travelling from the blocker away from the ball, so its sun shadow lands on nothing.
        app.registry.spawn((
            Transform::looking_along([1.0, 0.0, 1.5]),
            DirectionalLight {
                color: [1.0; 3],
                illuminance: 3.0,
                ..DirectionalLight::default()
            },
        ));
    }
    let light = app.registry.spawn((Transform {
        translation: [2.0, 0.0, 2.0],
        ..Transform::looking_along(scene.direction)
    },));
    app.registry.insert(
        light,
        (SpotLight {
            color: [1.0, 0.95, 0.9],
            intensity: scene.intensity,
            range: 20.0,
            inner_angle: soft_edge(scene.outer_angle),
            outer_angle: scene.outer_angle,
            ..SpotLight::default()
        },),
    );
    if scene.lamp {
        let lamp = app
            .registry
            .spawn((Transform::from_translation([0.0, 0.0, 3.0]),));
        app.registry.insert(
            lamp,
            (PointLight {
                color: [1.0; 3],
                intensity: 40.0,
                range: 20.0,
                ..PointLight::default()
            },),
        );
    }
    set_shadow_strength(&mut app, strength);
    set_shadow_distance(&mut app, 30.0);
    set_fx(&mut app, |fx| {
        fx.bloom.bloom_intensity = 0.0;
    });
    app.update();
    app.update();
    Some(app)
}

/// Pixels of `with` darker than the same pixel of `without` by more than a rounding step.
fn darkened(without: &Image, with: &Image) -> usize {
    (0..SIZE)
        .flat_map(|y| (0..SIZE).map(move |x| (x, y)))
        .filter(|&(x, y)| luminance(with.pixel(x, y)) + 25 < luminance(without.pixel(x, y)))
        .count()
}

/// What turning the shadows on does to a spot-lit ball: nothing with no blocker, and with one a
/// patch around the middle of the frame, where the line from the spot through the blocker lands.
fn check_spot_shadow(backend: Backend, direction: [f32; 3], outer_angle: f32, sun: bool) {
    let scene = |blocker| SpotScene {
        direction,
        outer_angle,
        intensity: 80.0,
        blocker,
        sun,
        lamp: false,
    };
    let frames = |blocker| {
        let mut open = spot_scene(backend, 0.0, &scene(blocker))?;
        let mut cast = spot_scene(backend, 1.0, &scene(blocker))?;
        Some((frame(&mut open), frame(&mut cast)))
    };
    let (Some((open, cast)), Some((bare, bare_cast))) = (frames(true), frames(false)) else {
        return;
    };
    let (shadowed, stray) = (darkened(&open, &cast), darkened(&bare, &bare_cast));
    let (was, is) = (luminance(center(&open)), luminance(center(&cast)));
    println!(
        "{backend:?}: {shadowed} pixels in the blocker's shadow, the middle {was} -> {is}, \
         {stray} darkened with nothing to block"
    );
    assert_eq!(
        stray, 0,
        "{backend:?}: with nothing between the spot and the ball, no pixel is shadowed"
    );
    assert!(
        is + 25 < was,
        "{backend:?}: the shadow falls behind the blocker, the middle went {was} -> {is}"
    );
    assert!(
        (20..600).contains(&shadowed),
        "{backend:?}: the shadow is a patch the size of the blocker, {shadowed} pixels"
    );
}

#[test]
fn a_spot_light_casts_a_shadow() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        check_spot_shadow(backend, [-2.0, 0.0, -1.0], 0.5, true);
    }
}

#[test]
fn a_spot_light_casts_a_shadow_in_a_scene_with_no_sun() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        check_spot_shadow(backend, [-2.0, 0.0, -1.0], 0.5, false);
    }
}

#[test]
fn a_spot_light_shadows_a_surface_away_from_the_middle_of_its_cone() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // Aimed above the ball, so the blocker and the surface behind it sit well off the cone's
        // axis: the lookup has to land where the map was drawn, perspective and all.
        check_spot_shadow(backend, [-2.0, 0.7, -1.0], 0.5, true);
    }
}

#[test]
fn a_spot_light_as_wide_as_a_half_space_casts_a_shadow() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // The widest cone there is: a quarter turn either side of its axis.
        check_spot_shadow(
            backend,
            [-2.0, 0.0, -1.0],
            std::f32::consts::FRAC_PI_2,
            true,
        );
    }
}

#[test]
fn a_thin_slab_near_a_spot_light_of_long_range_casts_its_shadow_beside_it() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // Two meters from the slab's edge and aimed at it, with a range of forty: what a texel of
        // its map covers at the slab is a twentieth of what it covers at the end of the range.
        let build = |strength: f32| {
            thin_slab(backend, strength, |app| {
                app.registry.spawn((
                    Transform {
                        translation: [-1.39, 1.03, 0.0],
                        ..Transform::looking_along([1.0, -0.6, 0.0])
                    },
                    SpotLight {
                        color: [1.0; 3],
                        intensity: 40.0,
                        range: 40.0,
                        inner_angle: soft_edge(0.35),
                        outer_angle: 0.35,
                        ..SpotLight::default()
                    },
                ));
            })
        };
        let (Some(without), Some(with)) = (build(0.0), build(1.0)) else {
            continue;
        };
        let (shadow, stray) = thin_slab_shadow(&without, &with);
        println!(
            "{backend:?}: {shadow} pixels of floor beside the slab in the spot's shadow, {stray} \
             darkened anywhere else"
        );
        assert!(
            shadow > 100,
            "{backend:?}: a slab 3 cm thick shadows the floor beside it, {shadow} pixels"
        );
        assert_eq!(
            stray, 0,
            "{backend:?}: the floor and the slab's top do not shadow themselves"
        );
    }
}

/// The way the sun of `two_shadows` travels.
const TWO_SHADOWS_SUN: Vec3 = Vec3::new(-0.4, -0.7, -0.59);

/// A white ball on a floor seen from +Z, under a sun and a spot that are as they come: no shadow
/// setting of either is touched. Each light has a small ball of its own in its way, so the sun's
/// shadow lands high on the big ball's right and the spot's in the middle of it, apart.
fn two_shadows(backend: Backend, size: u32) -> Option<App> {
    let mut app = new_app(backend, size)?;
    let ball = Some(spawn_mesh(&mut app.registry, &sphere_mesh()));
    let floor = Some(spawn_mesh(&mut app.registry, &box_mesh()));
    let material = Some(app.registry.spawn((Material {
        base_color: [0.9, 0.9, 0.9, 1.0],
        roughness: 0.6,
        ..Material::default()
    },)));
    app.registry.spawn((
        Transform::from_translation([0.0, 0.0, 4.0]),
        Camera {
            fov_y: FOV,
            near: NEAR,
            active: 1,
            target: None,
        },
    ));
    let sun = TWO_SHADOWS_SUN.normalize();
    for (mesh, translation, scale) in [
        (ball, [0.0; 3], [1.0; 3]),
        // In the spot's way, on the line from it to the big ball's front.
        (ball, [1.0, 0.0, 1.5], [0.25; 3]),
        // In the sun's way, a meter up the line that lands on the big ball where it faces the sun.
        (ball, (-2.0 * sun).to_array(), [0.25; 3]),
        (floor, [0.0, -1.5, 0.0], [8.0, 0.5, 8.0]),
    ] {
        app.registry.spawn((
            Transform {
                translation,
                rotation: [0.0, 0.0, 0.0, 1.0],
                scale,
            },
            MeshInstance { mesh, material },
        ));
    }
    app.registry.spawn((
        Transform::looking_along(sun.to_array()),
        DirectionalLight {
            illuminance: 2.0,
            ..DirectionalLight::default()
        },
    ));
    app.registry.spawn((
        Transform {
            translation: [2.0, 0.0, 2.0],
            ..Transform::looking_along([-2.0, 0.0, -1.0])
        },
        SpotLight {
            intensity: 20.0,
            range: 20.0,
            inner_angle: 0.4,
            outer_angle: 0.5,
            ..SpotLight::default()
        },
    ));
    set_fx(&mut app, |fx| fx.bloom.bloom_intensity = 0.0);
    app.update();
    app.update();
    Some(app)
}

/// The frame `app` draws once `sun` has changed its directional lights and `spot` its spots.
fn lit_by(
    app: &mut App,
    sun: impl Fn(&mut DirectionalLight),
    spot: impl Fn(&mut SpotLight),
) -> Image {
    each(app, sun);
    each(app, spot);
    app.update();
    app.update();
    frame(app)
}

/// Places in a frame, as column and row.
type Pixels = Vec<(u32, u32)>;

/// The pixels of `with` darker than the same pixel of `without` by more than a rounding step.
fn shadowed(without: &Image, with: &Image) -> Pixels {
    (0..without.height)
        .flat_map(|y| (0..without.width).map(move |x| (x, y)))
        .filter(|&(x, y)| luminance(with.pixel(x, y)) + 25 < luminance(without.pixel(x, y)))
        .collect()
}

/// Where each of two shadows falls with no part of the other: the pixels `first_only` darkens
/// that the second shadow leaves as they were, with the first shadow there and without it, and
/// the same the other way round. `both` is the frame with the two shadows.
fn shadows_apart(
    none: &Image,
    (first_only, second_only): (&Image, &Image),
    both: &Image,
) -> (Pixels, Pixels) {
    let same = |a: &Image, b: &Image, (x, y): (u32, u32)| {
        luminance(a.pixel(x, y)).abs_diff(luminance(b.pixel(x, y))) <= 2
    };
    let alone = |own: &Image, other: &Image| -> Pixels {
        (shadowed(none, own).into_iter())
            .filter(|&p| same(none, other, p) && same(own, both, p))
            .collect()
    };
    (
        alone(first_only, second_only),
        alone(second_only, first_only),
    )
}

/// The mean luminance of `image` over `pixels`.
fn mean_luminance(image: &Image, pixels: &[(u32, u32)]) -> f32 {
    let sum: u32 = pixels
        .iter()
        .map(|&(x, y)| luminance(image.pixel(x, y)))
        .sum();
    sum as f32 / pixels.len().max(1) as f32
}

#[test]
fn a_sun_and_a_spot_cast_shadows_as_they_come_and_none_with_cast_shadows_off() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        let Some(mut app) = two_shadows(backend, 2 * SIZE) else {
            continue;
        };
        // Nothing has set a shadow field of either light.
        let untouched = frame(&mut app);
        // A still frame redraws no cascade, so what tells that the sun casts is the maps it holds.
        let maps_untouched = stats(&mut app)["shadow_maps"].as_u64().unwrap();
        let none = lit_by(
            &mut app,
            |l| l.cast_shadows = false,
            |l| l.cast_shadows = false,
        );
        let s = stats(&mut app);
        assert_eq!(
            (s["shadow_passes"].as_u64(), s["shadow_maps"].as_u64()),
            (Some(0), Some(0)),
            "{backend:?}: no light casts, so no cascade is drawn or held"
        );
        assert_eq!(
            s["shadow_tiles"].as_u64(),
            Some(0),
            "{backend:?}: no spot casts, so it holds no atlas tile"
        );
        let sun_only = lit_by(&mut app, |l| l.cast_shadows = true, |_| {});
        let spot_only = lit_by(
            &mut app,
            |l| l.cast_shadows = false,
            |l| l.cast_shadows = true,
        );
        // As for the cascades, a still frame draws no tile: what tells that the spot casts is
        // the tile it holds.
        let tiles = stats(&mut app)["shadow_tiles"].as_u64();
        assert_eq!(tiles, Some(1), "{backend:?}: the spot casts");
        // A strength of nothing is the other way to cast none: the same frame.
        let zero = lit_by(
            &mut app,
            |l| {
                l.cast_shadows = true;
                l.shadow_strength = 0.0;
            },
            |l| l.shadow_strength = 0.0,
        );
        let (sun_alone, spot_alone) = shadows_apart(&none, (&sun_only, &spot_only), &untouched);
        let both = shadowed(&none, &untouched);
        let missing = (sun_alone.iter().chain(&spot_alone))
            .filter(|p| !both.contains(p))
            .count();
        println!(
            "{backend:?}: {} pixels in the sun's shadow alone, {} in the spot's alone, {} in \
             either as the lights come ({missing} of the first two missing), {maps_untouched} \
             cascade maps",
            sun_alone.len(),
            spot_alone.len(),
            both.len()
        );
        assert!(
            sun_alone.len() > 60 && spot_alone.len() > 60,
            "{backend:?}: each light casts a shadow of its own, {} and {} pixels",
            sun_alone.len(),
            spot_alone.len()
        );
        assert!(
            maps_untouched > 0 && missing == 0,
            "{backend:?}: both shadows are there with no setting touched, {missing} pixels are not"
        );
        // A light that does not cast adds no shadow, as one whose shadow has no strength.
        assert_eq!(
            (shadowed(&zero, &none).len(), shadowed(&none, &zero).len()),
            (0, 0),
            "{backend:?}: lights that do not cast shade as lights whose shadows have no strength"
        );
    }
}

#[test]
fn a_sun_and_a_spot_differ_in_shadow_strength_in_one_frame() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        let Some(mut app) = two_shadows(backend, 2 * SIZE) else {
            continue;
        };
        let strengths = |app: &mut App, sun: f32, spot: f32| {
            lit_by(
                app,
                move |l| l.shadow_strength = sun,
                move |l| l.shadow_strength = spot,
            )
        };
        let none = strengths(&mut app, 0.0, 0.0);
        let (sun_only, spot_only) = (strengths(&mut app, 1.0, 0.0), strengths(&mut app, 0.0, 1.0));
        let both = strengths(&mut app, 1.0, 1.0);
        let (sun_alone, spot_alone) = shadows_apart(&none, (&sun_only, &spot_only), &both);
        assert!(
            sun_alone.len() > 60 && spot_alone.len() > 60,
            "{backend:?}: {} and {} pixels",
            sun_alone.len(),
            spot_alone.len()
        );
        // One frame, the two lights set apart, each way round: the light at full strength shades
        // its shadow as it does alone, and the one at half strength leaves half its light there.
        for (name, sun, spot) in [("spot", 1.0, 0.5), ("sun", 0.5, 1.0)] {
            let mixed = strengths(&mut app, sun, spot);
            let (halved, whole, whole_alone) = match name {
                "spot" => (&spot_alone, &sun_alone, &sun_only),
                _ => (&sun_alone, &spot_alone, &spot_only),
            };
            let halved_alone = match name {
                "spot" => &spot_only,
                _ => &sun_only,
            };
            let (lit, dark, half) = (
                mean_luminance(&none, halved),
                mean_luminance(halved_alone, halved),
                mean_luminance(&mixed, halved),
            );
            let (full, full_alone) = (
                mean_luminance(&mixed, whole),
                mean_luminance(whole_alone, whole),
            );
            println!(
                "{backend:?}, the {name}'s shadow halved: {dark:.0} < {half:.0} < {lit:.0} in it, \
                 the other light's {full:.0} against {full_alone:.0} alone"
            );
            assert!(
                dark + 12.0 < half && half + 12.0 < lit,
                "{backend:?}: the {name}'s shadow at half strength is between none and all, \
                 {dark} < {half} < {lit}"
            );
            assert!(
                (full - full_alone).abs() < 3.0,
                "{backend:?}: the other light's shadow keeps its own strength, {full} against \
                 {full_alone}"
            );
        }
    }
}

#[test]
fn a_spot_lights_shadow_does_not_darken_a_point_light() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // The spot gives off nothing, so everything on the ball is the point light's, and nothing
        // in the frame casts a shadow from that: the spot's map must not touch it.
        let scene = SpotScene {
            direction: [-2.0, 0.0, -1.0],
            outer_angle: 0.5,
            intensity: 0.0,
            blocker: true,
            sun: false,
            lamp: true,
        };
        let build = |strength| spot_scene(backend, strength, &scene);
        let (Some(mut open), Some(mut cast)) = (build(0.0), build(1.0)) else {
            continue;
        };
        let (open, cast) = (frame(&mut open), frame(&mut cast));
        let lit = luminance(center(&open));
        let shadowed = darkened(&open, &cast);
        println!("{backend:?}: the middle {lit} under the point light, {shadowed} pixels darkened");
        assert!(
            lit > 100,
            "{backend:?}: the point light lights the ball, {lit}"
        );
        assert_eq!(
            shadowed, 0,
            "{backend:?}: the spot's shadow leaves the point light's surface as it was"
        );
    }
}

#[test]
fn a_blocker_that_has_just_come_into_view_already_casts_its_spot_shadow() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        let scene = SpotScene {
            direction: [-2.0, 0.0, -1.0],
            outer_angle: 0.5,
            intensity: 80.0,
            blocker: true,
            sun: false,
            lamp: false,
        };
        let Some(mut app) = spot_scene(backend, 1.0, &scene) else {
            continue;
        };
        // A flat screen right in front of the camera, off the spot's cone and off the middle of
        // the frame: it hides the blocker from the camera and nothing from the light.
        let mut ball = None;
        app.registry
            .query::<&MeshInstance>()
            .for_each(&mut app.registry, |m| ball = Some(*m));
        let hider = app.registry.spawn((
            Transform {
                translation: [0.246, 0.0, 3.9],
                rotation: [0.0, 0.0, 0.0, 1.0],
                scale: [0.25, 0.4, 0.01],
            },
            ball.unwrap(),
        ));
        app.update();
        app.update();
        let hidden = occluded(&stats(&mut app));
        assert!(
            hidden > 0,
            "{backend:?}: the blocker is culled behind the screen in front of it, {hidden}"
        );
        // The screen leaves. This frame culls against the depth it left behind, so the blocker is
        // only found by the second raster pass -- and has to reach the spot's map all the same.
        app.registry
            .insert(hider, (Transform::from_translation([0.0, 0.0, 50.0]),));
        // The spot is the only light, so its shadow leaves the ball dark.
        black_sky(&mut app);
        app.update();
        let middle = luminance(center(&frame(&mut app)));
        println!("{backend:?}: the middle of the ball reads {middle} behind the revealed blocker");
        assert!(
            middle < 200,
            "{backend:?}: the revealed blocker shadows the ball in its first frame, {middle}"
        );
    }
}

/// A floor seen from above and in front, three spots in a row over it, red, green and blue, each
/// with a small ball under it: the lights reach across one another's patches, and each colour is
/// one light's alone. No sun, no sky light and no tonemap curve, so a channel of a pixel moves only
/// with its own light. Returns the spots.
fn three_spots(backend: Backend, size: u32) -> Option<(App, Vec<luna_ecs::Entity>)> {
    let mut app = new_app(backend, size)?;
    let ball = Some(spawn_mesh(&mut app.registry, &sphere_mesh()));
    let floor = Some(spawn_mesh(&mut app.registry, &box_mesh()));
    let material = Some(app.registry.spawn((Material {
        base_color: [0.9, 0.9, 0.9, 1.0],
        roughness: 0.7,
        ..Material::default()
    },)));
    app.registry.spawn((
        Transform {
            translation: [0.0, 3.0, 3.0],
            ..Transform::looking_along([0.0, -3.0, -3.0])
        },
        Camera {
            fov_y: FOV,
            near: NEAR,
            active: 1,
            target: None,
        },
    ));
    app.registry.spawn((
        Transform {
            translation: [0.0, -0.5, 0.0],
            rotation: [0.0, 0.0, 0.0, 1.0],
            scale: [10.0, 0.5, 10.0],
        },
        MeshInstance {
            mesh: floor,
            material,
        },
    ));
    let mut spots = vec![];
    for (i, x) in [-1.2f32, 0.0, 1.2].into_iter().enumerate() {
        app.registry.spawn((
            Transform {
                translation: [x, 0.6, 0.0],
                rotation: [0.0, 0.0, 0.0, 1.0],
                scale: [0.2; 3],
            },
            MeshInstance {
                mesh: ball,
                material,
            },
        ));
        let mut color = [0.0; 3];
        color[i] = 1.0;
        spots.push(app.registry.spawn((
            Transform {
                translation: [x, 2.0, 0.0],
                ..Transform::looking_along([0.0, -1.0, 0.0])
            },
            SpotLight {
                color,
                intensity: 12.0,
                range: 10.0,
                inner_angle: soft_edge(0.9),
                outer_angle: 0.9,
                ..SpotLight::default()
            },
        )));
    }
    set_fx(&mut app, |fx| {
        fx.bloom.bloom_intensity = 0.0;
        fx.tone_mapping.tonemap = 2;
    });
    black_sky(&mut app);
    app.update();
    Some((app, spots))
}

/// Pixels whose channel `c` is darker in `with` than in `without` by more than a rounding step.
fn channel_darkened(without: &Image, with: &Image, c: usize) -> usize {
    (0..without.height)
        .flat_map(|y| (0..without.width).map(move |x| (x, y)))
        .filter(|&(x, y)| u32::from(with.pixel(x, y)[c]) + 8 < u32::from(without.pixel(x, y)[c]))
        .count()
}

/// Pixels whose channel `c` differs between `a` and `b` by more than a rounding step.
fn channel_changed(a: &Image, b: &Image, c: usize) -> usize {
    (0..a.height)
        .flat_map(|y| (0..a.width).map(move |x| (x, y)))
        .filter(|&(x, y)| a.pixel(x, y)[c].abs_diff(b.pixel(x, y)[c]) > 2)
        .count()
}

#[test]
fn three_spots_each_cast_their_own_shadow_in_one_frame_and_darken_only_their_own_light() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        let Some((mut app, spots)) = three_spots(backend, 2 * SIZE) else {
            continue;
        };
        // The frame with the shadows of the spots `on` and no other.
        let mut lit = |on: [bool; 3]| {
            for (spot, on) in spots.iter().zip(on) {
                let l = app.registry.get_mut::<SpotLight>(*spot).unwrap();
                l.shadow_strength = if on { 1.0 } else { 0.0 };
            }
            app.update();
            app.update();
            frame(&mut app)
        };
        let none = lit([false; 3]);
        let alone: Vec<Image> = (0..3)
            .map(|c| {
                let mut on = [false; 3];
                on[c] = true;
                lit(on)
            })
            .collect();
        let all = lit([true; 3]);
        let tiles = stats(&mut app)["shadow_tiles"].as_u64();
        for (c, alone) in alone.iter().enumerate() {
            let own = channel_darkened(&none, alone, c);
            let others: Vec<usize> = (0..3)
                .filter(|&o| o != c)
                .map(|o| channel_changed(&none, alone, o))
                .collect();
            let together = channel_changed(alone, &all, c);
            println!(
                "{backend:?}, light {c}: its shadow darkens {own} pixels of its light, changes \
                 {others:?} of the others', and {together} differ with every shadow on"
            );
            assert!(
                own > 100,
                "{backend:?}: light {c} casts its own shadow, {own} pixels"
            );
            assert_eq!(
                others,
                [0, 0],
                "{backend:?}: light {c}'s shadow darkens no other light"
            );
            assert_eq!(
                together, 0,
                "{backend:?}: with every shadow on, light {c}'s is as it is alone"
            );
        }
        assert_eq!(tiles, Some(3), "{backend:?}: a tile each");
    }
}

#[test]
fn a_see_through_pane_in_a_spots_shadow_is_darker_than_beside_it() {
    check_pane_in_shadow(|app, strength| {
        app.registry.spawn((
            Transform {
                translation: [0.5, 2.5, 0.0],
                ..Transform::looking_along([0.0, -1.0, 0.0])
            },
            SpotLight {
                color: [1.0; 3],
                intensity: 20.0,
                range: 10.0,
                inner_angle: soft_edge(0.8),
                outer_angle: 0.8,
                shadow_strength: strength,
                ..SpotLight::default()
            },
        ));
    });
}

#[test]
fn a_see_through_pane_in_a_point_lights_shadow_is_darker_than_beside_it() {
    check_pane_in_shadow(|app, strength| {
        app.registry.spawn((
            Transform::from_translation([0.5, 2.5, 0.0]),
            PointLight {
                color: [1.0; 3],
                intensity: 20.0,
                range: 10.0,
                shadow_strength: strength,
                ..PointLight::default()
            },
        ));
    });
}

/// A pane that lets half through, lying flat with nothing under it but the sky, a ball over part
/// of it and the light `light` spawns with its shadow at a strength over the ball: only the pane
/// can show the ball's shadow.
fn check_pane_in_shadow(light: impl Fn(&mut App, f32)) {
    let _gpu = one_at_a_time();
    for backend in backends() {
        let build = |strength: f32| {
            let mut app = new_app(backend, SIZE)?;
            let ball = Some(spawn_mesh(&mut app.registry, &sphere_mesh()));
            let slab = Some(spawn_mesh(&mut app.registry, &box_mesh()));
            let glass = Some(app.registry.spawn((Material {
                base_color: [0.9, 0.9, 0.9, 0.5],
                blend: Material::BLEND,
                roughness: 0.7,
                ..Material::default()
            },)));
            let solid = Some(app.registry.spawn((Material {
                base_color: [0.9, 0.9, 0.9, 1.0],
                roughness: 0.7,
                ..Material::default()
            },)));
            app.registry.spawn((
                Transform {
                    translation: [0.0, 2.5, 2.5],
                    ..Transform::looking_along([0.0, -2.5, -2.5])
                },
                Camera {
                    fov_y: FOV,
                    near: NEAR,
                    active: 1,
                    target: None,
                },
            ));
            for (translation, scale, mesh, material) in [
                ([0.0; 3], [1.5, 0.02, 1.5], slab, glass),
                ([0.5, 1.0, 0.0], [0.3; 3], ball, solid),
            ] {
                app.registry.spawn((
                    Transform {
                        translation,
                        rotation: [0.0, 0.0, 0.0, 1.0],
                        scale,
                    },
                    MeshInstance { mesh, material },
                ));
            }
            light(&mut app, strength);
            set_fx(&mut app, |fx| fx.bloom.bloom_intensity = 0.0);
            app.update();
            app.update();
            Some(frame(&mut app))
        };
        let (Some(open), Some(cast)) = (build(0.0), build(1.0)) else {
            continue;
        };
        let pane = (0..SIZE)
            .flat_map(|y| (0..SIZE).map(move |x| (x, y)))
            .filter(|&(x, y)| luminance(open.pixel(x, y)) > luminance(open.pixel(0, 0)) + 25)
            .count();
        let shadowed = darkened(&open, &cast);
        println!(
            "{backend:?}: {shadowed} pixels of the lit pane's {pane} are in the ball's shadow"
        );
        assert!(
            shadowed > 30,
            "{backend:?}: the pane darkens in the light's shadow, {shadowed} pixels"
        );
        assert!(
            shadowed * 2 < pane,
            "{backend:?}: and stays lit beside it, {shadowed} of {pane} pixels"
        );
    }
}

/// A point light at the origin, a wall facing it three meters `towards`, and a camera between the
/// two looking at the wall, with a ball between the light and the camera when `blocker`: the wall
/// as the light leaves it with no shadow, and with its shadow. `None` when the backend has no
/// device here.
fn point_light_wall(backend: Backend, towards: Vec3, blocker: bool) -> Option<(Image, Image)> {
    let mut app = new_app(backend, SIZE)?;
    let sphere = Some(spawn_mesh(&mut app.registry, &sphere_mesh()));
    let slab = Some(spawn_mesh(&mut app.registry, &box_mesh()));
    let material = Some(app.registry.spawn((Material {
        base_color: [0.85, 0.85, 0.85, 1.0],
        roughness: 0.7,
        ..Material::default()
    },)));
    app.registry.spawn((
        Transform {
            translation: (towards * 1.6).to_array(),
            ..Transform::looking_along(towards.to_array())
        },
        Camera {
            fov_y: FOV,
            near: NEAR,
            active: 1,
            target: None,
        },
    ));
    // Two meters either side of its middle, five centimetres thick.
    let thickness = Vec3::splat(2.0) - towards.abs() * 1.95;
    app.registry.spawn((
        Transform {
            translation: (towards * 3.0).to_array(),
            rotation: [0.0, 0.0, 0.0, 1.0],
            scale: thickness.to_array(),
        },
        MeshInstance {
            mesh: slab,
            material,
        },
    ));
    if blocker {
        app.registry.spawn((
            Transform {
                translation: (towards * 1.2).to_array(),
                rotation: [0.0, 0.0, 0.0, 1.0],
                scale: [0.25; 3],
            },
            MeshInstance {
                mesh: sphere,
                material,
            },
        ));
    }
    let lamp = app.registry.spawn((
        Transform::IDENTITY,
        PointLight {
            color: [1.0; 3],
            intensity: 12.0,
            range: 10.0,
            ..PointLight::default()
        },
    ));
    set_fx(&mut app, |fx| fx.bloom.bloom_intensity = 0.0);
    let mut lit = |strength: f32| {
        app.registry
            .get_mut::<PointLight>(lamp)
            .unwrap()
            .shadow_strength = strength;
        app.update();
        app.update();
        frame(&mut app)
    };
    Some((lit(0.0), lit(1.0)))
}

#[test]
fn a_point_light_shadows_the_wall_behind_a_blocker_in_each_of_the_six_directions() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        for towards in [
            Vec3::X,
            Vec3::NEG_X,
            Vec3::Y,
            Vec3::NEG_Y,
            Vec3::Z,
            Vec3::NEG_Z,
        ] {
            let (Some((open, cast)), Some((bare, bare_cast))) = (
                point_light_wall(backend, towards, true),
                point_light_wall(backend, towards, false),
            ) else {
                continue;
            };
            let (shadowed, stray) = (darkened(&open, &cast), darkened(&bare, &bare_cast));
            let (was, is) = (luminance(center(&open)), luminance(center(&cast)));
            println!(
                "{backend:?}, {towards}: {shadowed} pixels in the ball's shadow, the middle \
                 {was} -> {is}, {stray} darkened with nothing to block"
            );
            assert_eq!(
                stray, 0,
                "{backend:?}, {towards}: with nothing between the light and the wall, no pixel \
                 is shadowed"
            );
            assert!(
                is + 25 < was,
                "{backend:?}, {towards}: the middle of the wall is in the ball's shadow, {was} -> \
                 {is}"
            );
            assert!(
                (300..4000).contains(&shadowed),
                "{backend:?}, {towards}: the shadow is a disc the size of the ball's, {shadowed} \
                 pixels"
            );
        }
    }
}

#[test]
fn a_point_lights_shadow_edge_that_crosses_from_one_face_to_the_next_has_no_step_at_the_seam() {
    let _gpu = one_at_a_time();
    const SEAM: u32 = 256;
    for backend in backends() {
        // A point light a meter over a floor, and a plate half a meter over it whose straight edge
        // runs at 45 degrees across x = 0.5: the edge of its shadow runs at 45 degrees across
        // x = 1, which is where the faces looking down and along +X meet on the floor. The camera
        // looks straight down at that crossing from two meters, twelve centimetres across, so a
        // pixel is a quarter of a texel and the filter's soft edge is many pixels wide.
        let Some(mut app) = new_app(backend, SEAM) else {
            continue;
        };
        let slab = Some(spawn_mesh(&mut app.registry, &box_mesh()));
        let material = Some(app.registry.spawn((Material {
            base_color: [0.85, 0.85, 0.85, 1.0],
            roughness: 0.7,
            ..Material::default()
        },)));
        let half = std::f32::consts::FRAC_1_SQRT_2;
        app.registry.spawn((
            Transform {
                translation: [1.0, 1.0, 0.6],
                // Looking straight down, with +X to the right of the frame.
                rotation: [-half, 0.0, 0.0, half],
                scale: [1.0; 3],
            },
            Camera {
                fov_y: 0.06,
                near: NEAR,
                active: 1,
                target: None,
            },
        ));
        // An eighth of a turn about -Y takes the plate's long side along (1, 0, 1); its edge
        // passes (0.5, -0.5, 0.3).
        let turn = (-std::f32::consts::FRAC_PI_8).sin_cos();
        let across = Vec3::new(-half, 0.0, half);
        for (translation, rotation, scale) in [
            ([0.0, -1.05, 0.0], [0.0, 0.0, 0.0, 1.0], [5.0, 0.05, 5.0]),
            (
                (Vec3::new(0.5, -0.5, 0.3) + across * 0.5).to_array(),
                [0.0, turn.0, 0.0, turn.1],
                [1.5, 0.01, 0.5],
            ),
        ] {
            app.registry.spawn((
                Transform {
                    translation,
                    rotation,
                    scale,
                },
                MeshInstance {
                    mesh: slab,
                    material,
                },
            ));
        }
        app.registry.spawn((
            Transform::IDENTITY,
            PointLight {
                color: [1.0; 3],
                intensity: 3.0,
                range: 10.0,
                ..PointLight::default()
            },
        ));
        set_fx(&mut app, |fx| fx.bloom.bloom_intensity = 0.0);
        // The point light alone: the sky's light would fill the shadow and flatten its edge.
        black_sky(&mut app);
        app.update();
        app.update();
        let image = frame(&mut app);
        // The largest step between neighbours along each row, in the columns around the seam and
        // in those beside it on either side, where each face's own filter makes the steps: the
        // face looking along +X sees the edge at a shallower angle to its texels than the face
        // looking down, so its soft edge is narrower and its steps larger. The receiver is moved
        // 3.4 mm up off the floor before its face is chosen, which puts the seam seven pixels of
        // 0.47 mm left of the middle.
        let seam = SEAM as i64 / 2 - 7;
        let (mut at_seam, mut beside) = (0, 0);
        let (mut darkest, mut lightest) = (u32::MAX, 0);
        for y in 0..SEAM {
            for x in 0..SEAM - 1 {
                let (a, b) = (
                    luminance(image.pixel(x, y)),
                    luminance(image.pixel(x + 1, y)),
                );
                let step = a.abs_diff(b);
                match (x as i64 - seam).abs() {
                    0..4 => at_seam = at_seam.max(step),
                    8..32 => beside = beside.max(step),
                    _ => {}
                }
                darkest = darkest.min(a);
                lightest = lightest.max(a);
            }
        }
        println!(
            "{backend:?}: from {darkest} to {lightest}, the largest step along a row {at_seam} \
             at the seam and {beside} beside it"
        );
        assert!(
            lightest > darkest + 150,
            "{backend:?}: the frame holds the lit floor and its shadow, {darkest} to {lightest}"
        );
        // A level of rounding in each of the three channels.
        assert!(
            at_seam <= beside + 3,
            "{backend:?}: the edge crosses the seam with no step larger than the filter's own, \
             {at_seam} against {beside}"
        );
    }
}

#[test]
fn far_transparency_blends_in_the_right_order() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // Two see-through balls twenty metres out, the blue one nearer the camera: reverse-Z
        // depth changes little out there, and the order has to hold all the same. Four runs: the
        // answer has to be the same every time as well as right.
        let mut frames = vec![];
        for _ in 0..4 {
            let app = new_app(backend, SIZE).unwrap();
            let mut app = scene_in(
                app,
                sphere_mesh(),
                Material {
                    base_color: [1.0, 0.0, 0.0, 0.5],
                    blend: Material::BLEND,
                    roughness: 0.9,
                    ..Material::default()
                },
                Transform::from_translation([0.0, 0.0, -24.0]),
                4.0,
                [0.0, 0.0, -1.0],
            );
            // The same mesh again with its own see-through material, nearer and clear of the red
            // one: a ball that reached into it would put its back behind the red one's front.
            let blue = app.registry.spawn((Material {
                base_color: [0.0, 0.0, 1.0, 0.5],
                blend: Material::BLEND,
                roughness: 0.9,
                ..Material::default()
            },));
            let mesh = Some(spawn_mesh(&mut app.registry, &sphere_mesh()));
            app.registry.spawn((
                Transform::from_translation([0.0, 0.0, -21.5]),
                MeshInstance {
                    mesh,
                    material: Some(blue),
                },
            ));
            set_fx(&mut app, |fx| {
                fx.bloom.bloom_intensity = 0.0;
            });
            black_sky(&mut app);
            app.update();
            app.update();
            frames.push(frame(&mut app));
        }
        let readings: Vec<_> = frames.iter().map(center).collect();
        println!("{backend:?}: far pair {readings:?}");
        // The nearer ball is blue, so blue has to dominate: blending the other way would leave red
        // the brighter of the two. And every run has to agree.
        for r in &readings {
            assert!(
                r[2] > r[0] + 40,
                "{backend:?}: the nearer blue glass has the last word, {r:?}"
            );
        }
        // Every pixel, not the middle one: a ball this far away is a few pixels of silhouette, where
        // its near and far faces overlap, and that is where an order that changes shows.
        assert!(
            frames.windows(2).all(|w| w[0].rgba == w[1].rgba),
            "{backend:?}: the same scene draws the same frame twice, {readings:?}"
        );
    }
}

#[test]
fn see_through_surfaces_a_centimetre_apart_far_away_blend_in_order() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // Two see-through balls twenty metres out, the front of the red one a centimetre behind
        // the back of the blue one: a few depth slices apart, where one is two millimetres thick.
        // Four renders: the answer must be right and the same every time.
        let mut frames = vec![];
        for _ in 0..4 {
            let app = new_app(backend, SIZE).unwrap();
            let mut app = scene_in(
                app,
                sphere_mesh(),
                Material {
                    // One layer of each ball covers what the eye sees: their far halves are
                    // culled.
                    base_color: [1.0, 0.0, 0.0, 0.75],
                    blend: Material::BLEND,
                    roughness: 0.9,
                    ..Material::default()
                },
                Transform::from_translation([0.0, 0.0, -24.0]),
                4.0,
                [0.0, 0.0, -1.0],
            );
            let blue = app.registry.spawn((Material {
                base_color: [0.0, 0.0, 1.0, 0.75],
                blend: Material::BLEND,
                roughness: 0.9,
                ..Material::default()
            },));
            let mesh = Some(spawn_mesh(&mut app.registry, &sphere_mesh()));
            app.registry.spawn((
                Transform::from_translation([0.0, 0.0, -21.99]),
                MeshInstance {
                    mesh,
                    material: Some(blue),
                },
            ));
            set_fx(&mut app, |fx| {
                fx.bloom.bloom_intensity = 0.0;
            });
            black_sky(&mut app);
            app.update();
            app.update();
            frames.push(frame(&mut app));
        }
        let readings: Vec<_> = frames.iter().map(center).collect();
        println!("{backend:?}: one slice {readings:?}");
        // The glass is darker than the sky as well as bluer: "blue is brighter than red" alone is
        // true of the sky, so it would pass with nothing drawn at all. Both halves are needed.
        for r in &readings {
            assert!(
                i32::from(r[2]) > i32::from(r[0]) + 60 && r[0] < 170,
                "{backend:?}: the nearer blue glass has the last word, {r:?}"
            );
        }
        assert!(
            frames.windows(2).all(|w| w[0].rgba == w[1].rgba),
            "{backend:?}: the same scene draws the same frame twice, {readings:?}"
        );
    }
}

#[test]
fn a_detailed_see_through_ball_far_away_draws_whole_and_drops_no_triangle() {
    let _gpu = one_at_a_time();
    const SIZE: u32 = 256;
    for backend in backends() {
        // A see-through ball twenty-four metres out, drawn at full detail through a long lens:
        // thousands of triangles within two metres of depth. A triangle that is not drawn leaves
        // the sky showing through the ball, so every pixel well inside it has to be tinted, and
        // the count of dropped triangles has to be zero.
        let Some(mut app) = new_app(backend, SIZE) else {
            continue;
        };
        let mesh = Some(spawn_mesh(&mut app.registry, &sphere_mesh()));
        let material = Some(app.registry.spawn((Material {
            base_color: [0.9, 0.35, 0.1, 0.75],
            blend: Material::BLEND,
            ..Material::default()
        },)));
        app.registry.spawn((
            Transform::from_translation([0.0, 0.0, 4.0]),
            Camera {
                fov_y: 0.1,
                near: 0.1,
                active: 1,
                target: None,
            },
        ));
        app.registry.spawn((
            Transform::from_translation([0.0, 0.0, -20.0]),
            MeshInstance { mesh, material },
        ));
        set(&mut app, |s| s.lod_threshold_px = 0.01);
        app.update();
        app.update();
        let dropped = count(&stats(&mut app), "dropped_transparent_triangles");
        let image = frame(&mut app);
        let sky = image.pixel(2, 2);
        // The ball's radius is 0.83 of the half frame; the disc checked is well inside it.
        let (middle, reach) = (SIZE as i32 / 2, SIZE as i32 * 3 / 10);
        let mut holes = 0;
        for y in middle - reach..middle + reach {
            for x in middle - reach..middle + reach {
                let (dx, dy) = (x - middle, y - middle);
                if dx * dx + dy * dy < reach * reach && image.pixel(x as u32, y as u32) == sky {
                    holes += 1;
                }
            }
        }
        println!("{backend:?}: {dropped} triangles dropped, {holes} pixels of sky inside the ball");
        assert_eq!(
            dropped, 0,
            "{backend:?}: every triangle of the ball is drawn"
        );
        assert_eq!(holes, 0, "{backend:?}: no sky shows through the ball");
    }
}

/// See-through sheets tiling a square two metres across before a camera at z = 1.5: a red one and
/// a blue one at each place of a `side` x `side` grid, both at depth `z(place)`, four triangles a
/// place. The reds are spawned before the blues. `None` without a device.
fn sheets_at_one_depth(backend: Backend, side: u32, z: impl Fn(u32) -> f32) -> Option<App> {
    let glass = |r: f32, b: f32| Material {
        base_color: [r, 0.0, b, 0.75],
        blend: Material::BLEND,
        roughness: 1.0,
        ..Material::default()
    };
    let cell = 2.0 / side as f32;
    let place = |i: u32| Transform {
        translation: [
            ((i % side) as f32 + 0.5) * cell - 1.0,
            ((i / side) as f32 + 0.5) * cell - 1.0,
            z(i),
        ],
        rotation: [0.0, 0.0, 0.0, 1.0],
        scale: [cell / 2.0; 3],
    };
    let mut app = scene_in(
        new_app(backend, SIZE)?,
        sheet_mesh(),
        glass(0.9, 0.0),
        place(0),
        1.5,
        [0.0, 0.0, -1.0],
    );
    let mesh = Some(spawn_mesh(&mut app.registry, &sheet_mesh()));
    let red = Some(app.registry.spawn((glass(0.9, 0.0),)));
    let blue = Some(app.registry.spawn((glass(0.0, 0.9),)));
    for material in [red, blue] {
        // The first red sheet is the scene's own.
        for i in u32::from(material == red)..side * side {
            app.registry
                .spawn((place(i), MeshInstance { mesh, material }));
        }
    }
    set_fx(&mut app, |fx| {
        fx.bloom.bloom_intensity = 0.0;
    });
    black_sky(&mut app);
    app.update();
    app.update();
    Some(app)
}

#[test]
fn thousands_of_see_through_triangles_at_one_depth_all_draw_in_the_same_order_every_run() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // 2304 red sheets tiling a square and 2304 blue ones on the same places, all at one depth:
        // 9216 triangles no division by depth can tell apart. All of them draw, and at one depth
        // the order is the instances', so blue is laid over red everywhere. Four renders, each in
        // a new renderer: the frames have to be the same byte for byte.
        let mut frames = vec![];
        for _ in 0..4 {
            let Some(mut app) = sheets_at_one_depth(backend, 48, |_| 0.0) else {
                break;
            };
            let dropped = count(&stats(&mut app), "dropped_transparent_triangles");
            assert_eq!(dropped, 0, "{backend:?}: every sheet is drawn");
            frames.push(frame(&mut app));
        }
        let Some(first) = frames.first() else {
            continue;
        };
        // The square is 62 pixels across in the middle of the frame.
        let mut red_over_blue = 0;
        for y in SIZE / 2 - 28..SIZE / 2 + 28 {
            for x in SIZE / 2 - 28..SIZE / 2 + 28 {
                let p = first.pixel(x, y);
                if p[2] < p[0] + 60 {
                    red_over_blue += 1;
                }
            }
        }
        println!(
            "{backend:?}: the middle reads {:?}, {red_over_blue} pixels are not blue over red",
            center(first)
        );
        assert_eq!(
            red_over_blue, 0,
            "{backend:?}: the blue sheet is the last thing blended at every place"
        );
        assert!(
            frames.windows(2).all(|w| w[0].rgba == w[1].rgba),
            "{backend:?}: the same scene draws the same frame every run"
        );
    }
}

#[test]
fn render_stats_count_the_see_through_triangles_past_what_one_depth_can_order() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // Ordering the triangles of one depth compares each with every other, and a frame has
        // 2^28 of those comparisons: 16 384 triangles at one depth, or several depths whose
        // squares add up to it. What is past that is not drawn and is counted. 17 424 triangles
        // at one depth leave 1040 out. A near group of 10 000 and a far one of 14 336 cost more
        // together than the frame has: the near one is whole and the far one keeps the 12 978
        // the rest pays for.
        let dropped = |side: u32, z: &dyn Fn(u32) -> f32| -> Option<u64> {
            let mut app = sheets_at_one_depth(backend, side, z)?;
            Some(count(&stats(&mut app), "dropped_transparent_triangles"))
        };
        let (Some(one), Some(two)) = (
            dropped(66, &|_| 0.0),
            // The first 2500 places of 78 x 78 near, the other 3584 far.
            dropped(78, &|i| if i < 2500 { 0.5 } else { -0.5 }),
        ) else {
            continue;
        };
        println!("{backend:?}: {one} dropped at one depth, {two} at two");
        assert_eq!(
            one,
            4 * 66 * 66 - 16384,
            "{backend:?}: one depth past the bound"
        );
        assert_eq!(
            two,
            14336 - 12978,
            "{backend:?}: the nearer depth is whole and the farther keeps what is left"
        );
    }
}

#[test]
fn render_stats_count_the_see_through_triangles_past_the_views_total() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // Balls of 12 288 triangles at full detail, both faces drawn, twenty-four metres out and
        // spread over depth. A view blends 262 144 triangles: twenty-one balls fit and draw
        // whole, and the twenty-second is 8192 triangles too many.
        let dropped = |balls: u32| -> Option<u64> {
            let place = |i: u32| {
                let (x, y) = ((i % 6) as f32 - 2.5, (i / 6) as f32 - 1.5);
                Transform::from_translation([2.5 * x, 2.5 * y, -20.0 - 0.3 * i as f32])
            };
            let mut app = scene_in(
                new_app(backend, SIZE)?,
                sphere_mesh(),
                Material {
                    base_color: [0.2, 0.4, 0.9, 0.5],
                    blend: Material::BLEND,
                    ..Material::default()
                },
                place(0),
                4.0,
                [0.0, 0.0, -1.0],
            );
            let mesh = Some(spawn_mesh(&mut app.registry, &sphere_mesh()));
            let material = Some(app.registry.spawn((Material {
                base_color: [0.9, 0.4, 0.2, 0.5],
                blend: Material::BLEND,
                ..Material::default()
            },)));
            for i in 1..balls {
                app.registry
                    .spawn((place(i), MeshInstance { mesh, material }));
            }
            set(&mut app, |s| {
                s.lod_threshold_px = 0.0001;
                s.backface_culling = false;
            });
            app.update();
            app.update();
            Some(count(&stats(&mut app), "dropped_transparent_triangles"))
        };
        let (Some(fits), Some(over)) = (dropped(21), dropped(22)) else {
            continue;
        };
        println!("{backend:?}: {fits} dropped of 21 balls, {over} of 22");
        assert_eq!(
            fits, 0,
            "{backend:?}: 258 048 triangles are within the total"
        );
        assert_eq!(
            over,
            22 * 12288 - 262144,
            "{backend:?}: what is past the total is counted"
        );
    }
}

#[test]
fn a_view_lists_more_blended_clusters_than_one_dimension_of_a_dispatch_holds() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // Seventy thousand see-through sheets, each a cluster of two triangles and each at a
        // depth of its own: more clusters than a dispatch is long in one dimension, and well
        // within the triangles a view blends. Every one is listed and none is dropped.
        let Some(app) = new_app(backend, SIZE) else {
            continue;
        };
        let place = |i: u32| Transform {
            translation: [
                (i % 280) as f32 * 0.02 - 2.8,
                (i / 280) as f32 * 0.02 - 2.5,
                -0.0005 * i as f32,
            ],
            rotation: [0.0, 0.0, 0.0, 1.0],
            scale: [0.01; 3],
        };
        let glass = Material {
            base_color: [0.2, 0.4, 0.9, 0.5],
            blend: Material::BLEND,
            ..Material::default()
        };
        let mut app = scene_in(app, sheet_mesh(), glass, place(0), 4.0, [0.0, 0.0, -1.0]);
        let mesh = Some(spawn_mesh(&mut app.registry, &sheet_mesh()));
        let material = Some(app.registry.spawn((glass,)));
        for i in 1..70_000 {
            app.registry
                .spawn((place(i), MeshInstance { mesh, material }));
        }
        app.update();
        app.update();
        let s = stats(&mut app);
        let read = [
            "blended_clusters",
            "dropped_clusters",
            "dropped_transparent_triangles",
        ]
        .map(|key| count(&s, key));
        println!("{backend:?}: (blended clusters, dropped clusters, dropped triangles) {read:?}");
        assert_eq!(
            read,
            [70_000, 0, 0],
            "{backend:?}: every sheet is listed and drawn"
        );
    }
}

#[test]
fn a_see_through_instance_out_of_sight_changes_no_pixel_and_drops_nothing() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // A glass ball behind the camera: the frame records the passes that order and blend
        // see-through triangles, and they have nothing to do. The frame is the one drawn once the
        // ball is gone and those passes with it.
        let Some(app) = new_app(backend, SIZE) else {
            continue;
        };
        let mut app = scene_in(
            app,
            sphere_mesh(),
            Material::default(),
            Transform::IDENTITY,
            4.0,
            [0.0, 0.0, -1.0],
        );
        let mesh = Some(spawn_mesh(&mut app.registry, &sphere_mesh()));
        let material = Some(app.registry.spawn((Material {
            base_color: [0.2, 0.4, 0.9, 0.5],
            blend: Material::BLEND,
            ..Material::default()
        },)));
        let ball = app.registry.spawn((
            Transform::from_translation([0.0, 0.0, 50.0]),
            MeshInstance { mesh, material },
        ));
        app.update();
        app.update();
        let s = stats(&mut app);
        let read = ["blended_clusters", "dropped_transparent_triangles"].map(|key| count(&s, key));
        let with = frame(&mut app);
        app.registry.despawn(ball);
        app.update();
        app.update();
        let without = frame(&mut app);
        println!("{backend:?}: (blended clusters, dropped triangles) {read:?}");
        assert_eq!(read, [0, 0], "{backend:?}: nothing see-through is in sight");
        assert!(
            with.rgba == without.rgba,
            "{backend:?}: the frame is the same with the ball out of sight and without it"
        );
    }
}

#[test]
fn the_gather_runs_over_the_clusters_of_what_is_blended_and_no_others() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // A small glass ball, alone and then in front of a hundred opaque ones. The gather is
        // dispatched over the clusters the cull listed as blended, which is what is counted.
        let counts = |crowd: bool| -> Option<(u64, u64, u64)> {
            let mut app = scene_in(
                new_app(backend, SIZE)?,
                sphere_mesh(),
                Material {
                    base_color: [0.2, 0.4, 0.9, 0.5],
                    blend: Material::BLEND,
                    ..Material::default()
                },
                Transform {
                    translation: [0.0, 0.0, 2.0],
                    rotation: [0.0, 0.0, 0.0, 1.0],
                    scale: [0.3; 3],
                },
                4.0,
                [0.0, 0.0, -1.0],
            );
            if crowd {
                let mesh = Some(spawn_mesh(&mut app.registry, &sphere_mesh()));
                let material = Some(app.registry.spawn((Material::default(),)));
                for i in 0..100 {
                    let (x, y) = ((i % 10) as f32 - 4.5, (i / 10) as f32 - 4.5);
                    app.registry.spawn((
                        Transform {
                            translation: [x, y, -2.0],
                            rotation: [0.0, 0.0, 0.0, 1.0],
                            scale: [0.45; 3],
                        },
                        MeshInstance { mesh, material },
                    ));
                }
            }
            app.update();
            app.update();
            let s = stats(&mut app);
            Some((
                count(&s, "blended_clusters"),
                count(&s, "visible_clusters"),
                count(&s, "visible_triangles"),
            ))
        };
        let (Some(alone), Some(crowded)) = (counts(false), counts(true)) else {
            continue;
        };
        println!(
            "{backend:?}: (blended clusters, visible clusters, triangles of the visibility pass) \
             {alone:?} for the glass ball alone, {crowded:?} in front of a hundred opaque balls"
        );
        assert!(
            alone.0 > 0 && alone.0 == alone.1,
            "{backend:?}: every cluster of a glass ball alone is listed as blended, {alone:?}"
        );
        assert_eq!(
            alone.2, 0,
            "{backend:?}: a blended cluster puts no triangle in the visibility pass"
        );
        assert_eq!(
            crowded.0, alone.0,
            "{backend:?}: the opaque balls add nothing to the blended list"
        );
        assert!(
            crowded.1 >= crowded.0 + 100 && crowded.2 > 0,
            "{backend:?}: each opaque ball is at least a cluster of the frame, {crowded:?}"
        );
    }
}

#[test]
fn white_balance_warms_and_cools_a_neutral_surface() {
    // A grey ball under the sun, balanced for three whites. The neutral one must not move the
    // image at all. The setting is the white of the light the image is balanced for, as it is in
    // Flax and Unreal: balancing for a hotter, bluer light warms the image, for a cooler one
    // cools it, and for a greener one (a positive tint) leans it magenta.
    let _gpu = one_at_a_time();
    let shown = |backend: Backend, temp: f32, tint: f32| -> Option<[u8; 3]> {
        let app = new_app(backend, SIZE)?;
        let mut app = scene_in(
            app,
            sphere_mesh(),
            Material {
                base_color: [0.4, 0.4, 0.4, 1.0],
                roughness: 0.9,
                ..Material::default()
            },
            Transform::IDENTITY,
            4.0,
            [-0.3, -0.4, -1.0],
        );
        set_fx(&mut app, |fx| {
            fx.bloom.bloom_intensity = 0.0;
            fx.tone_mapping.white_temp = temp;
            fx.tone_mapping.white_tint = tint;
        });
        app.update();
        app.update();
        let image = frame(&mut app);
        let c = image.pixel(SIZE / 2, SIZE / 2);
        Some([c[0], c[1], c[2]])
    };
    for backend in backends() {
        let Some(neutral) = shown(backend, 6500.0, 0.0) else {
            continue;
        };
        let warm = shown(backend, 12000.0, 0.0).unwrap();
        let cool = shown(backend, 2500.0, 0.0).unwrap();
        let magenta = shown(backend, 6500.0, 1.0).unwrap();
        println!(
            "{backend:?}: neutral {neutral:?} warm {warm:?} cool {cool:?} magenta {magenta:?}"
        );
        // The default is the identity: it must read exactly as the shipped default block does.
        let base = shown(backend, 6500.0, 0.0).unwrap();
        assert_eq!(neutral, base, "6500 K is the neutral white point");
        // Warming lifts red against blue, cooling does the opposite.
        let n = neutral[0] as i32 - neutral[2] as i32;
        let w = warm[0] as i32 - warm[2] as i32;
        let c = cool[0] as i32 - cool[2] as i32;
        let ng = neutral[1] as i32 - (neutral[0] as i32 + neutral[2] as i32) / 2;
        let mg = magenta[1] as i32 - (magenta[0] as i32 + magenta[2] as i32) / 2;
        assert!(
            w > n,
            "{backend:?}: 12000 K should read warmer, {warm:?} against {neutral:?}"
        );
        assert!(
            c < n,
            "{backend:?}: 2500 K should read cooler, {cool:?} against {neutral:?}"
        );
        // The tint pushes red and blue together against green.
        assert!(
            mg < ng,
            "{backend:?}: a positive tint should lean magenta, {magenta:?} against {neutral:?}"
        );
    }
}

#[test]
fn a_caster_that_moves_takes_its_shadow_with_it() {
    // The cascade maps are kept between frames, so a frame that moves a caster has to redraw them.
    // A caster slides from one side of the ball to the other, and the frame that results has to be
    // the one a scene built with the caster already there gives: a stale map is a different image,
    // not merely a changed one.
    let _gpu = one_at_a_time();
    for backend in backends() {
        let build = |at: f32| -> Option<App> {
            let app = new_app(backend, SIZE)?;
            let mut app = scene_in(
                app,
                sphere_mesh(),
                Material {
                    base_color: [0.85, 0.85, 0.85, 1.0],
                    roughness: 0.7,
                    ..Material::default()
                },
                Transform::IDENTITY,
                3.0,
                [0.7, 0.0, -1.0],
            );
            let mut first = None;
            app.registry
                .query::<&MeshInstance>()
                .for_each(&mut app.registry, |m| first = Some(*m));
            app.registry.spawn((
                Transform {
                    translation: [at, 0.0, 1.5],
                    rotation: [0.0, 0.0, 0.0, 1.0],
                    scale: [0.4, 0.4, 0.4],
                },
                first.unwrap(),
            ));
            set_shadow_strength(&mut app, 1.0);
            set_shadow_distance(&mut app, 30.0);
            set_fx(&mut app, |fx| {
                fx.bloom.bloom_intensity = 0.0;
            });
            app.update();
            app.update();
            Some(app)
        };
        let (Some(mut moving), Some(mut fresh)) = (build(-0.9), build(0.9)) else {
            continue;
        };
        let caster = {
            let mut found = vec![];
            moving
                .registry
                .query::<(luna_ecs::Entity, &Transform)>()
                .for_each(&mut moving.registry, |(e, t)| {
                    if t.scale[0] < 0.5 {
                        found.push(e);
                    }
                });
            found[0]
        };
        moving
            .registry
            .get_mut::<Transform>(caster)
            .unwrap()
            .translation = [0.9, 0.0, 1.5];
        moving.update();
        moving.update();
        let moved = frame(&mut moving);
        let direct = frame(&mut fresh);
        let mut differing = 0;
        for y in 0..SIZE {
            for x in 0..SIZE {
                if moved.pixel(x, y) != direct.pixel(x, y) {
                    differing += 1;
                }
            }
        }
        println!("{backend:?}: {differing} pixels differ from a scene built with it already there");
        assert_eq!(
            differing, 0,
            "{backend:?}: the moved caster's shadow is not the one a fresh scene draws"
        );
    }
}

#[test]
fn a_still_scene_stops_redrawing_its_cascades() {
    // The cache has to hit, or it is dead code: a second frame with nothing moved must record no
    // cascade passes and draw the same image. Moving the caster must bring them back.
    let _gpu = one_at_a_time();
    for backend in backends() {
        let Some(app) = new_app(backend, SIZE) else {
            continue;
        };
        let mut app = scene_in(
            app,
            sphere_mesh(),
            Material {
                base_color: [0.85, 0.85, 0.85, 1.0],
                roughness: 0.7,
                ..Material::default()
            },
            Transform::IDENTITY,
            3.0,
            [0.7, 0.0, -1.0],
        );
        let mut first = None;
        app.registry
            .query::<&MeshInstance>()
            .for_each(&mut app.registry, |m| first = Some(*m));
        let caster = app.registry.spawn((
            Transform {
                translation: [-0.9, 0.0, 1.5],
                rotation: [0.0, 0.0, 0.0, 1.0],
                scale: [0.4, 0.4, 0.4],
            },
            first.unwrap(),
        ));
        set_shadow_strength(&mut app, 1.0);
        set_shadow_distance(&mut app, 30.0);
        set_fx(&mut app, |fx| {
            fx.bloom.bloom_intensity = 0.0;
        });
        app.update();
        let drawn = stats(&mut app)["shadow_passes"].as_u64().unwrap();
        let first_frame = frame(&mut app);
        app.update();
        let again = stats(&mut app)["shadow_passes"].as_u64().unwrap();
        let second_frame = frame(&mut app);
        app.registry
            .get_mut::<Transform>(caster)
            .unwrap()
            .translation = [0.9, 0.0, 1.5];
        app.update();
        let after_move = stats(&mut app)["shadow_passes"].as_u64().unwrap();
        println!(
            "{backend:?}: {drawn} cascade passes, then {again}, then {after_move} after moving"
        );
        assert!(drawn > 0, "{backend:?}: the first frame has to draw them");
        assert_eq!(again, 0, "{backend:?}: a still scene redrew its cascades");
        assert!(
            after_move > 0,
            "{backend:?}: a moved caster must redraw them"
        );
        let differing = (0..SIZE)
            .flat_map(|y| (0..SIZE).map(move |x| (x, y)))
            .filter(|&(x, y)| first_frame.pixel(x, y) != second_frame.pixel(x, y))
            .count();
        assert_eq!(
            differing, 0,
            "{backend:?}: reusing the maps changed {differing} pixels of the image"
        );
    }
}

#[test]
fn a_still_scene_keeps_its_cascades_and_its_light_grid_while_the_frame_is_jittered() {
    // Temporal anti-aliasing shifts the projection by a fraction of a pixel every frame. Nothing a
    // shadow or a light's tiles depend on has moved, so neither may be redone for it.
    let _gpu = one_at_a_time();
    for backend in backends() {
        let Some(app) = new_app(backend, SIZE) else {
            continue;
        };
        let mut app = scene_in(
            app,
            sphere_mesh(),
            Material {
                base_color: [0.85, 0.85, 0.85, 1.0],
                roughness: 0.7,
                ..Material::default()
            },
            Transform::IDENTITY,
            3.0,
            [0.7, 0.0, -1.0],
        );
        let lamp = app
            .registry
            .spawn((Transform::from_translation([0.0, 0.0, 2.0]),));
        app.registry.insert(
            lamp,
            (PointLight {
                color: [1.0; 3],
                intensity: 8.0,
                range: 2.0,
                ..PointLight::default()
            },),
        );
        set_shadow_strength(&mut app, 1.0);
        set_shadow_distance(&mut app, 30.0);
        set_fx(&mut app, |fx| {
            fx.bloom.bloom_intensity = 0.0;
            fx.antialiasing.antialiasing = 2;
        });
        app.update();
        let first = stats(&mut app);
        let mut later = vec![];
        for _ in 0..3 {
            app.update();
            let stats = stats(&mut app);
            later.push((
                stats["shadow_passes"].as_u64().unwrap(),
                stats["light_grid_writes"].as_u64().unwrap(),
            ));
        }
        println!(
            "{backend:?}: {} cascade passes and {} grid writes, then {later:?}",
            first["shadow_passes"], first["light_grid_writes"]
        );
        assert!(
            first["shadow_passes"].as_u64().unwrap() > 0,
            "{backend:?}: the first frame has to draw the cascades"
        );
        assert_eq!(
            first["light_grid_writes"].as_u64().unwrap(),
            1,
            "{backend:?}: the first frame builds the grid"
        );
        assert_eq!(
            later,
            [(0, 0); 3],
            "{backend:?}: a jittered frame of a still scene redid its cascades or its light grid"
        );
    }
}

#[test]
fn a_pixel_is_lit_by_the_lights_that_reach_it() {
    // Three point lights strung along the frame's left, middle and right, each out of the others'
    // range. What a pixel reads must be the same whether the shader walks every light or only the
    // ones whose range covers it, so these readings are pinned: a clustering that drops a light
    // that does reach, or keeps one that does not, changes them.
    let _gpu = one_at_a_time();
    for backend in backends() {
        let Some(app) = new_app(backend, SIZE) else {
            continue;
        };
        let mut app = scene_in(
            app,
            sphere_mesh(),
            Material {
                base_color: [0.8, 0.8, 0.8, 1.0],
                roughness: 0.5,
                ..Material::default()
            },
            Transform::IDENTITY,
            3.0,
            [0.0, 0.0, -1.0],
        );
        for x in [-2.4f32, 0.0, 2.4] {
            let light = app
                .registry
                .spawn((Transform::from_translation([x, 0.0, 1.2]),));
            app.registry.insert(
                light,
                (PointLight {
                    color: [1.0, 0.9, 0.8],
                    intensity: 24.0,
                    range: 1.6,
                    ..PointLight::default()
                },),
            );
        }
        set_fx(&mut app, |fx| fx.bloom.bloom_intensity = 0.0);
        app.update();
        app.update();
        let image = frame(&mut app);
        // Inside the ball's own silhouette, which fills the middle of the frame: SIZE/4 is
        // background, and a background pixel measures the sky rather than the shading.
        let (left, mid, right) = (
            luminance(image.pixel(SIZE / 2 - SIZE / 6, SIZE / 2)),
            luminance(image.pixel(SIZE / 2, SIZE / 2)),
            luminance(image.pixel(SIZE / 2 + SIZE / 6, SIZE / 2)),
        );
        println!("{backend:?}: left {left} middle {mid} right {right}");
        // Pinned, not merely ordered: walking every light and walking only the ones that reach it
        // are the same shading, so these numbers must not move by one.
        assert_eq!((left, mid, right), (610, 765, 542), "{backend:?}");
    }
}

#[test]
fn the_light_grid_holds_fewer_pairs_than_every_light_at_every_tile() {
    // Twenty small lights strung across the frame. Walking every light at every tile is
    // 20 x 256 pairs; a grid assigns each light only to the tiles its range projects onto, so the
    // count has to collapse -- and the image must still be the one the flat loop draws.
    let _gpu = one_at_a_time();
    for backend in backends() {
        let Some(app) = new_app(backend, SIZE) else {
            continue;
        };
        let mut app = scene_in(
            app,
            sphere_mesh(),
            Material {
                base_color: [0.8, 0.8, 0.8, 1.0],
                roughness: 0.5,
                ..Material::default()
            },
            Transform::IDENTITY,
            3.0,
            [0.0, 0.0, -1.0],
        );
        for i in 0..20 {
            let x = -4.0 + 8.0 * (i as f32) / 19.0;
            let light = app
                .registry
                .spawn((Transform::from_translation([x, 0.0, 1.0]),));
            app.registry.insert(
                light,
                (PointLight {
                    color: [1.0, 0.9, 0.8],
                    intensity: 8.0,
                    range: 0.6,
                    ..PointLight::default()
                },),
            );
        }
        set_fx(&mut app, |fx| fx.bloom.bloom_intensity = 0.0);
        app.update();
        app.update();
        let stats = stats(&mut app);
        let held = stats["light_entries"].as_u64().unwrap();
        let flat = stats["light_entries_flat"].as_u64().unwrap();
        println!(
            "{backend:?}: grid holds {held} pairs, walking every light at every tile is {flat}"
        );
        // The scene's sun counts too, and reaches every cluster. The grid is 16 x 16 tiles cut
        // into 8 depth slices.
        let lights = stats["lights"].as_u64().unwrap();
        assert_eq!(flat, lights * 16 * 16 * 8, "{backend:?}");
        assert!(
            held * 4 < flat,
            "{backend:?}: the grid should cost far less than walking every light, {held} against {flat}"
        );
    }
}

/// A vertical ribbon of strands 0.3 m wide through `at`, from 2 m below it to 2 m above.
fn spawn_strand(app: &mut App, at: Vec3) {
    spawn_strand_placed(app, glam::Mat4::from_translation(at));
}

/// The strand of `spawn_strand` with `world_from_local` placing it.
fn spawn_strand_placed(app: &mut App, world_from_local: glam::Mat4) {
    let data = app.registry.register_blob(DATA_BLOB);
    let mut buffer = |bytes: &[u8]| {
        let size = bytes.len() as u32;
        let usage = GpuBuffer::STORAGE;
        let e = app.registry.spawn((GpuBuffer { size, usage },));
        app.registry.set_blob(e, data, bytes);
        Some(e)
    };
    let points: Vec<[f32; 3]> = (0..9).map(|i| [0.0, -2.0 + 0.5 * i as f32, 0.0]).collect();
    let positions = buffer(bytemuck::cast_slice(&points));
    let segments = buffer(bytemuck::cast_slice(&(0..8u32).collect::<Vec<_>>()));
    app.registry.spawn((StrandSet {
        positions,
        segments,
        world_from_local: world_from_local.to_cols_array(),
        color: [0.6, 0.5, 0.4],
        width: 0.3,
    },));
}

#[test]
fn twenty_lights_overlapping_in_one_cluster_are_each_walked_once_there() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // Twenty lamps in front of the eye, all reaching the middle of the frame, and ten behind
        // the eye that reach nothing it sees. The middle pixel's cluster lists the sun and the
        // twenty, so its loop walks twenty-one lights and every one of them reaches it: walking
        // every light in the frame would show thirty-one. The same holds for an opaque ball, a
        // see-through one and a strand in front of the opaque one.
        let build = |surface: &str| -> Option<[u8; 4]> {
            let alpha = if surface == "see-through" { 0.6 } else { 1.0 };
            let mut app = scene_in(
                new_app(backend, SIZE)?,
                sphere_mesh(),
                Material {
                    base_color: [0.9, 0.9, 0.9, alpha],
                    blend: if alpha < 1.0 {
                        Material::BLEND
                    } else {
                        Material::OPAQUE
                    },
                    roughness: 0.9,
                    ..Material::default()
                },
                Transform::IDENTITY,
                4.0,
                [0.0, 0.0, -1.0],
            );
            if surface == "strand" {
                spawn_strand(&mut app, Vec3::new(0.0, 0.0, 2.0));
            }
            for i in 0..20 {
                let x = (i as f32 / 19.0 - 0.5) * 2.4;
                app.registry.spawn((
                    Transform::from_translation([x, 0.5, 3.0]),
                    PointLight {
                        color: [1.0, 0.9, 0.8],
                        intensity: 1.0,
                        range: 8.0,
                        ..PointLight::default()
                    },
                ));
            }
            for i in 0..10 {
                app.registry.spawn((
                    Transform::from_translation([i as f32, 0.0, 20.0]),
                    PointLight {
                        color: [1.0; 3],
                        intensity: 1.0,
                        range: 1.0,
                        ..PointLight::default()
                    },
                ));
            }
            set(&mut app, |s| {
                s.debug_view = DebugView::LightComplexity as u32;
            });
            set_fx(&mut app, |fx| fx.bloom.bloom_intensity = 0.0);
            app.update();
            app.update();
            let stats = stats(&mut app);
            assert_eq!(
                (&stats["lights"], &stats["light_overflow"]),
                (&json!(31), &json!(0)),
                "{backend:?}"
            );
            Some(center(&frame(&mut app)))
        };
        for surface in ["opaque", "see-through", "strand"] {
            let Some(shown) = build(surface) else {
                continue;
            };
            println!("{backend:?}: the {surface} middle shows {shown:?}");
            assert_eq!(
                (lights_shown(shown[0]), lights_shown(shown[1]), shown[2]),
                (21, 21, 0),
                "{backend:?}: on the {surface} surface the sun and the twenty lamps are walked \
                 and reach, {shown:?}"
            );
        }
    }
}

/// A wall, a see-through ball and a strand among 64 small lamps and a dim sun, seen from 4 m, in a
/// `size` square frame. `light_grid` false walks every light at every pixel.
fn among_small_lights(
    backend: Backend,
    size: u32,
    light_grid: bool,
    view: DebugView,
) -> Option<App> {
    let app = new_app(backend, size)?;
    if !light_grid {
        renderer(&app, |r| r.walk_every_light());
    }
    let mut app = scene_in(
        app,
        box_mesh(),
        Material {
            base_color: [0.9, 0.9, 0.9, 1.0],
            roughness: 0.8,
            ..Material::default()
        },
        Transform {
            translation: [0.0, 0.0, -1.1],
            rotation: [0.0, 0.0, 0.0, 1.0],
            scale: [8.0, 8.0, 0.1],
        },
        4.0,
        [0.2, -0.3, -1.0],
    );
    each::<DirectionalLight>(&mut app, |l| l.illuminance = 0.3);
    let ball = Some(spawn_mesh(&mut app.registry, &sphere_mesh()));
    let glass = Some(app.registry.spawn((Material {
        base_color: [0.8, 0.8, 0.8, 0.5],
        blend: Material::BLEND,
        roughness: 0.4,
        ..Material::default()
    },)));
    app.registry.spawn((
        Transform {
            scale: [0.8; 3],
            ..Transform::from_translation([-1.2, 0.0, 0.0])
        },
        MeshInstance {
            mesh: ball,
            material: glass,
        },
    ));
    spawn_strand(&mut app, Vec3::new(1.2, 0.0, 0.5));
    // Eight rows of eight, a metre apart: the even rows just in front of the wall, the odd ones in
    // front of the ball and the strand.
    for row in 0..8 {
        for column in 0..8 {
            let (x, y) = (column as f32 - 3.5, row as f32 - 3.5);
            let z = if row % 2 == 0 { -0.6 } else { 1.0 };
            app.registry.spawn((
                Transform::from_translation([x, y, z]),
                PointLight {
                    color: [0.3 + 0.1 * column as f32, 0.5, 1.0 - 0.1 * row as f32],
                    intensity: 2.0,
                    range: 0.7,
                    ..PointLight::default()
                },
            ));
        }
    }
    set(&mut app, |s| s.debug_view = view as u32);
    app.update();
    app.update();
    Some(app)
}

#[test]
fn among_many_small_lights_each_loop_walks_few_and_shades_as_walking_every_light() {
    let _gpu = one_at_a_time();
    for backend in backends() {
        // The light complexity view at a pixel of the wall, of the see-through ball and of the
        // strand: each loop walks only the few lamps around it and the sun, of 65 lights. Walking
        // every light shows a full 32, the most the view counts.
        let eye = Vec3::new(0.0, 0.0, 4.0);
        let points = [
            ("opaque", Vec3::new(-2.6, 2.4, -1.0)),
            ("see-through", Vec3::new(-1.2, 0.0, 0.8)),
            ("strand", Vec3::new(1.2, 0.3, 0.5)),
        ];
        let walked = |light_grid: bool| -> Option<Vec<(u32, u32, u8)>> {
            let mut app =
                among_small_lights(backend, SIZE, light_grid, DebugView::LightComplexity)?;
            assert_eq!(stats(&mut app)["lights"], 65, "{backend:?}");
            let image = frame(&mut app);
            Some(
                points
                    .iter()
                    .map(|&(_, p)| {
                        let (x, y) = pixel_from(eye, glam::Quat::IDENTITY, p);
                        let shown = image.pixel(x, y);
                        (lights_shown(shown[0]), lights_shown(shown[1]), shown[2])
                    })
                    .collect(),
            )
        };
        let (Some(grid), Some(every)) = (walked(true), walked(false)) else {
            continue;
        };
        for ((&(surface, _), &(walks, reach, blue)), &(all, _, _)) in
            points.iter().zip(&grid).zip(&every)
        {
            println!(
                "{backend:?}: the {surface} pixel walks {walks} with the grid ({reach} reach it) \
                 and {all} walking every light"
            );
            assert!(
                (1..12).contains(&walks) && reach <= walks && blue == 0,
                "{backend:?}: the {surface} pixel walks a few lights of 65, {walks} ({reach} reach)"
            );
            assert_eq!(
                all, 32,
                "{backend:?}: walking every light, the {surface} pixel shows all"
            );
        }
        // And the image is the one walking every light gives, to the bit: a light the grid leaves
        // out of a cluster adds exactly nothing there.
        let lit = |light_grid: bool| -> Option<Image> {
            Some(frame(&mut among_small_lights(
                backend,
                SIZE,
                light_grid,
                DebugView::Lit,
            )?))
        };
        let (grid, every) = (lit(true).unwrap(), lit(false).unwrap());
        let changed = differing(&grid, &every);
        // The wall behind a lamp of the first row, and where four lamps' ranges all stop short.
        let at = |p: Vec3| {
            let (x, y) = pixel_from(eye, glam::Quat::IDENTITY, p);
            luminance(grid.pixel(x, y))
        };
        let (lit_by, between) = (
            at(Vec3::new(-2.5, -3.5, -1.0)),
            at(Vec3::new(-3.0, -3.0, -1.0)),
        );
        println!(
            "{backend:?}: {changed} pixels differ from walking every light; the wall reads \
             {lit_by} behind a lamp and {between} between lamps"
        );
        assert_eq!(
            changed, 0,
            "{backend:?}: the grid's frame is the full walk's"
        );
        assert!(
            lit_by > between + 30,
            "{backend:?}: the lamps light the wall, {lit_by} against {between}"
        );
    }
}

#[test]
fn a_crowded_cluster_shades_with_all_of_its_lights_whichever_comes_first() {
    // Seventeen lights in one place, all in the same clusters. Sixteen of them give off nothing,
    // so the frame has to be exactly the one the seventeenth draws alone -- whether that one comes
    // first or last in the list, since a cluster that dropped what did not fit would drop one end
    // or the other.
    let _gpu = one_at_a_time();
    for backend in backends() {
        let build = |dark_before: usize, dark_after: usize| -> Option<Image> {
            let app = new_app(backend, SIZE)?;
            let mut app = scene_in(
                app,
                sphere_mesh(),
                Material {
                    base_color: [0.8, 0.8, 0.8, 1.0],
                    roughness: 0.5,
                    ..Material::default()
                },
                Transform::IDENTITY,
                3.0,
                [0.0, 0.0, -1.0],
            );
            let mut suns = vec![];
            app.registry
                .query::<(luna_ecs::Entity, &DirectionalLight)>()
                .for_each(&mut app.registry, |(e, _)| suns.push(e));
            for e in suns {
                app.registry.despawn(e);
            }
            let intensities = std::iter::repeat_n(0.0, dark_before)
                .chain([24.0])
                .chain(std::iter::repeat_n(0.0, dark_after));
            for intensity in intensities {
                let light = app
                    .registry
                    .spawn((Transform::from_translation([0.0, 0.0, 1.5]),));
                app.registry.insert(
                    light,
                    (PointLight {
                        color: [1.0, 0.9, 0.8],
                        intensity,
                        range: 1.2,
                        ..PointLight::default()
                    },),
                );
            }
            set_fx(&mut app, |fx| fx.bloom.bloom_intensity = 0.0);
            app.update();
            app.update();
            Some(frame(&mut app))
        };
        let (Some(alone), Some(last), Some(first)) = (build(0, 0), build(16, 0), build(0, 16))
        else {
            continue;
        };
        let lit = luminance(center(&alone));
        let differing = |other: &Image| {
            (0..SIZE)
                .flat_map(|y| (0..SIZE).map(move |x| (x, y)))
                .filter(|&(x, y)| alone.pixel(x, y) != other.pixel(x, y))
                .count()
        };
        let (last, first) = (differing(&last), differing(&first));
        println!(
            "{backend:?}: the middle reads {lit} under one light; with sixteen dark ones before \
             it {last} pixels differ, with sixteen after it {first}"
        );
        assert!(
            lit > 300,
            "{backend:?}: the one light lights the ball, {lit}"
        );
        assert_eq!(
            (last, first),
            (0, 0),
            "{backend:?}: a crowded cluster lost a light"
        );
    }
}

#[test]
fn the_sun_reaches_every_tile_of_the_light_grid() {
    // A sun has no position to project, so it goes into every tile. If it were left out, the tiles
    // would hold only the point lights and the frame would be lit by them alone -- which is what
    // this compares against, with the sun switched off.
    let _gpu = one_at_a_time();
    for backend in backends() {
        let build = |sun: f32| -> Option<u32> {
            let app = new_app(backend, SIZE)?;
            let mut app = scene_in(
                app,
                sphere_mesh(),
                Material {
                    base_color: [0.8, 0.8, 0.8, 1.0],
                    roughness: 0.5,
                    ..Material::default()
                },
                Transform::IDENTITY,
                3.0,
                [0.0, 0.0, -1.0],
            );
            let mut suns = vec![];
            app.registry
                .query::<(luna_ecs::Entity, &DirectionalLight)>()
                .for_each(&mut app.registry, |(e, _)| suns.push(e));
            for e in suns {
                app.registry
                    .get_mut::<DirectionalLight>(e)
                    .unwrap()
                    .illuminance = sun;
            }
            set_fx(&mut app, |fx| fx.bloom.bloom_intensity = 0.0);
            app.update();
            app.update();
            Some(luminance(
                frame(&mut app).pixel(SIZE / 2 - SIZE / 6, SIZE / 2),
            ))
        };
        let (Some(lit), Some(dark)) = (build(3.0), build(0.0)) else {
            continue;
        };
        println!("{backend:?}: sun on {lit}, sun off {dark}");
        assert!(
            lit > dark + 5,
            "{backend:?}: the sun has to light the surface, {lit} against {dark}"
        );
    }
}

#[test]
fn depth_slices_separate_lights_that_share_a_tile() {
    // Sixteen small lights strung along the view axis. With tiles alone each one is held by every
    // depth slice of the tiles it covers; the slices are what stop that, so the grid's own count
    // has to sit far under the same grid counted once per tile.
    let _gpu = one_at_a_time();
    let Some(app) = new_app(Backend::WebGpu, SIZE) else {
        return;
    };
    let mut app = scene_in(
        app,
        sphere_mesh(),
        Material {
            base_color: [0.8, 0.8, 0.8, 1.0],
            roughness: 0.5,
            ..Material::default()
        },
        Transform::IDENTITY,
        3.0,
        [0.0, 0.0, -1.0],
    );
    for i in 0..16 {
        let t = i as f32 / 15.0;
        // In front of the camera, which sits at z = 3. A light behind the eye cannot be projected
        // and is put in every cluster rather than risk missing one.
        let light = app
            .registry
            .spawn((Transform::from_translation([0.0, 0.0, 1.4 - 3.0 * t]),));
        app.registry.insert(
            light,
            (PointLight {
                color: [1.0, 0.9, 0.8],
                intensity: 8.0,
                range: 0.5,
                ..PointLight::default()
            },),
        );
    }
    set_fx(&mut app, |fx| fx.bloom.bloom_intensity = 0.0);
    app.update();
    app.update();
    let stats = stats(&mut app);
    // What a pixel walks is the pairs divided by the clusters that hold any: slices hold a light
    // in more clusters but each pixel reads only its own, so the per-cluster figure is the measure.
    // Sixteen lights strung over 3 m, so a cluster sees the ones at its own depth.
    let sliced = stats["light_entries"].as_u64().unwrap() as f32;
    let occupied = stats["light_occupied"].as_u64().unwrap() as f32;
    let per_cluster = sliced / occupied.max(1.0);
    println!(
        "a pixel walks {per_cluster:.2} lights on average ({sliced} pairs over {occupied} clusters)"
    );
    assert!(sliced > 0.0, "the lights have to be somewhere");
    // Lights that overlap on screen but not in depth are what the slices are for: with one slice
    // every one of them lands in the tiles it covers and a pixel walks the lot. Measured on this
    // scene, one slice gives 2.17 lights a pixel and eight give 1.22, so the bar is set between
    // them -- loose enough not to break on another backend, tight enough that removing the slices
    // fails it.
    assert!(
        per_cluster < 1.7,
        "the slices should cut what a pixel walks: {per_cluster:.2}"
    );
}

#[test]
fn fog_over_a_shadow_is_still_lit_by_the_air_in_front_of_it() {
    // A ball over a floor with the sun low behind it: the ball's shadow lands on the floor, and
    // almost all of the air between the eye and that shadow is in sun. Shadowing the glow with one
    // sample at the surface makes the air over the shadow black, because the floor it lies on is
    // shadowed; shadowing it along the ray leaves it lit, because most of the ray is not.
    //
    // The shadowed pixel is found rather than guessed: the scene is drawn lit with the shadows on
    // and off, and the pixel that darkens most is on the shadow.
    let _gpu = one_at_a_time();
    for backend in backends() {
        let Some(app) = new_app(backend, SIZE) else {
            continue;
        };
        let mut app = scene_in(
            app,
            sphere_mesh(),
            Material {
                base_color: [0.85, 0.85, 0.85, 1.0],
                roughness: 0.8,
                ..Material::default()
            },
            Transform::IDENTITY,
            5.0,
            [0.2, -0.8, 1.0],
        );
        let floor = spawn_mesh(&mut app.registry, &sphere_mesh());
        let mut instance = None;
        app.registry
            .query::<&MeshInstance>()
            .for_each(&mut app.registry, |m| instance = Some(*m));
        let mut ground = instance.unwrap();
        ground.mesh = Some(floor);
        app.registry.spawn((
            Transform {
                translation: [0.0, -1.4, 0.0],
                rotation: [0.0, 0.0, 0.0, 1.0],
                scale: [8.0, 0.3, 8.0],
            },
            ground,
        ));
        set_shadow_distance(&mut app, 30.0);
        set_fog(
            &mut app,
            Fog {
                density: 0.06,
                color: [0.01, 0.01, 0.01],
                ..Fog::default()
            },
        );
        let draw = |app: &mut App, view: u32, strength: f32| {
            set(app, |s| s.debug_view = view);
            set_shadow_strength(app, strength);
            app.update();
            app.update();
            frame(app)
        };
        let lit = draw(&mut app, DebugView::Lit as u32, 0.0);
        let shadowed = draw(&mut app, DebugView::Lit as u32, 1.0);
        // Where there is a surface at all: a ray to the sky ends on no shadow, so the shadow on
        // the floor says nothing about it.
        let depth = draw(&mut app, DebugView::Depth as u32, 1.0);
        let on_surface = |x: u32, y: u32| depth.pixel(x, y)[0] > 2;
        // The pixel the shadow lands on, and the one furthest from being shadowed.
        let (mut dark, mut dark_at) = (0i32, (0u32, 0u32));
        let (mut bright, mut bright_at) = (i32::MAX, (0u32, 0u32));
        for y in 0..SIZE {
            for x in 0..SIZE {
                let d = luminance(lit.pixel(x, y)) as i32 - luminance(shadowed.pixel(x, y)) as i32;
                if !on_surface(x, y) {
                    continue;
                }
                if d > dark {
                    dark = d;
                    dark_at = (x, y);
                }
                if d < bright {
                    bright = d;
                    bright_at = (x, y);
                }
            }
        }
        assert!(dark > 10, "{backend:?}: the ball has to shadow the floor");
        let fog = draw(&mut app, DebugView::Fog as u32, 1.0);
        let in_shadow = luminance(fog.pixel(dark_at.0, dark_at.1));
        let in_sun = luminance(fog.pixel(bright_at.0, bright_at.1));
        println!(
            "{backend:?}: fog over the shadow {in_shadow} at {dark_at:?}, fog in the sun {in_sun} at {bright_at:?}"
        );
        assert!(in_sun > 0, "{backend:?}: the sunlit fog has to carry light");
        // One sample at the surface gives the fog colour alone over the shadow -- near zero.
        // Along the ray most of it is sunlit, so it should be a good share of the sunlit reading.
        assert!(
            in_shadow * 2 > in_sun,
            "{backend:?}: the air in front of the shadow is still lit, {in_shadow} against {in_sun}"
        );
    }
}
