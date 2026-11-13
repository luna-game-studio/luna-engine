//! What reaches the GPU follows what changed in the Registry; cameras with a target texture render
//! views of their own. Null backend.

use luna_app::App;
use luna_ecs::Entity;
use luna_renderer::*;
use luna_scene::{SceneModule, Transform};
use serde_json::{Value, json};

fn app() -> App {
    let mut app = App::new();
    app.add_module(SceneModule).unwrap();
    let config = RendererConfig {
        target: Target::Offscreen {
            width: 64,
            height: 48,
        },
        backend: Backend::Null,
        ..RendererConfig::default()
    };
    app.add_module(RendererModule::new(config)).unwrap();
    app
}

fn stats(app: &mut App) -> Value {
    app.invoke("render.stats", json!({})).unwrap()
}

/// Bytes of the per-view light grid's runs: an offset and a count per cluster, a cluster being a
/// 16 x 16 tile cut into 8 depth slices.
const RUN_BYTES: u64 = 16 * 16 * 8 * 8;

fn uploaded(app: &mut App) -> u64 {
    stats(app)["uploaded_bytes"].as_u64().unwrap()
}

/// `uploaded`, without the light grid the frame wrote: a grid is rebuilt whole whenever a light or
/// the camera moves, and it is many times larger than what moved, so a bound that includes it says
/// nothing about the rest. The grid is the main view's runs and its list, one index per (cluster,
/// light) pair it holds.
fn uploaded_besides_the_light_grid(app: &mut App) -> u64 {
    let stats = stats(app);
    let grids = stats["light_grid_writes"].as_u64().unwrap();
    assert!(grids <= 1, "one view's grid");
    assert_eq!(stats["light_overflow"], 0);
    let list = 4 * stats["light_entries"].as_u64().unwrap();
    stats["uploaded_bytes"].as_u64().unwrap() - grids * (RUN_BYTES + list)
}

/// `instances` static instances of one mesh over a few materials, `lights` point lights, a sun
/// and a camera.
fn scene(instances: u32, lights: u32) -> (App, Scene) {
    let mut app = app();
    let api = app.api(PROCEDURAL).unwrap();
    let made = procedural_api::sphere(&api, &mut app.registry, &SphereMesh { subdivisions: 2 });
    let mesh = made.unwrap().mesh;
    let materials: Vec<Entity> = (0..4)
        .map(|i| {
            app.registry.spawn((Material {
                base_color: [0.2 * i as f32, 0.5, 0.5, 1.0],
                ..Material::default()
            },))
        })
        .collect();
    for i in 0..instances {
        app.registry.spawn((
            Transform::from_translation([(i % 100) as f32, (i / 100) as f32, -10.0]),
            MeshInstance {
                mesh,
                material: Some(materials[i as usize % 4]),
            },
        ));
    }
    let lamps = (0..lights)
        .map(|i| {
            app.registry.spawn((
                Transform::from_translation([i as f32, 3.0, 0.0]),
                PointLight {
                    color: [1.0; 3],
                    intensity: 5.0,
                    range: 4.0,
                    cast_shadows: false,
                    ..PointLight::default()
                },
            ))
        })
        .collect();
    app.registry.spawn((
        Transform::looking_along([0.0, -1.0, 0.0]),
        DirectionalLight {
            color: [1.0; 3],
            illuminance: 2.0,
            ..DirectionalLight::default()
        },
    ));
    let camera = app.registry.spawn((
        Transform::from_translation([50.0, 50.0, 20.0]),
        Camera::default(),
    ));
    for _ in 0..3 {
        app.update();
    }
    let scene = Scene {
        materials,
        lamps,
        camera,
    };
    (app, scene)
}

struct Scene {
    materials: Vec<Entity>,
    lamps: Vec<Entity>,
    camera: Entity,
}

#[test]
fn a_steady_frame_with_ten_thousand_static_instances_and_a_hundred_lights_uploads_nothing() {
    let (mut app, _) = scene(10_000, 100);
    let s = stats(&mut app);
    assert_eq!(
        (&s["instances"], &s["lights"]),
        (&json!(10_000), &json!(101))
    );
    app.update();
    assert_eq!(uploaded(&mut app), 0);
}

#[test]
fn moving_one_light_uploads_only_that_light() {
    let (mut app, scene) = scene(10, 20);
    let lamp = scene.lamps[7];
    app.registry.get_mut::<Transform>(lamp).unwrap().translation = [0.0, 9.0, 0.0];
    app.update();
    // One light's worth, not the exact byte count, which falls behind whenever a light grows a
    // field: two lights are already past the bound, so the other nineteen were not uploaded again.
    let one = uploaded_besides_the_light_grid(&mut app);
    assert!(one > 0 && one <= 64, "one light: {one}");
    app.update();
    assert_eq!(uploaded(&mut app), 0);
}

#[test]
fn lights_that_come_and_go_are_counted_and_uploaded_by_change() {
    let (mut app, scene) = scene(10, 20);
    app.registry.despawn(scene.lamps[3]);
    app.update();
    assert_eq!(stats(&mut app)["lights"], 20);
    app.update();
    assert_eq!(uploaded(&mut app), 0);
    app.registry.spawn((
        Transform::IDENTITY,
        PointLight {
            color: [1.0; 3],
            intensity: 1.0,
            range: 1.0,
            cast_shadows: false,
            ..PointLight::default()
        },
    ));
    app.update();
    assert_eq!(stats(&mut app)["lights"], 21);
    // A hidden light is not drawn.
    app.registry
        .insert(scene.lamps[4], (luna_scene::Visibility { visible: false },));
    app.update();
    app.update();
    assert_eq!(stats(&mut app)["lights"], 20);
}

#[test]
fn a_hidden_directional_light_is_not_drawn() {
    let (mut app, _) = scene(10, 2);
    let sun = app.registry.spawn((
        Transform::looking_along([1.0, -1.0, 0.0]),
        DirectionalLight {
            color: [1.0; 3],
            illuminance: 1.0,
            ..DirectionalLight::default()
        },
    ));
    app.update();
    assert_eq!(stats(&mut app)["lights"], 4);
    app.registry
        .insert(sun, (luna_scene::Visibility { visible: false },));
    app.update();
    app.update();
    assert_eq!(stats(&mut app)["lights"], 3);
    app.registry
        .get_mut::<luna_scene::Visibility>(sun)
        .unwrap()
        .visible = true;
    app.update();
    app.update();
    assert_eq!(stats(&mut app)["lights"], 4);
}

#[test]
fn editing_one_material_uploads_only_that_material() {
    let (mut app, scene) = scene(10, 2);
    app.registry
        .get_mut::<Material>(scene.materials[2])
        .unwrap()
        .roughness = 0.9;
    app.update();
    assert_eq!(uploaded(&mut app), 64, "one 64-byte material");
    let s = stats(&mut app);
    assert_eq!(s["materials"], 4);
}

#[test]
fn moving_the_camera_rewrites_only_its_view() {
    let (mut app, scene) = scene(10, 2);
    app.registry
        .get_mut::<Transform>(scene.camera)
        .unwrap()
        .translation = [0.0, 0.0, 30.0];
    app.update();
    let moved = uploaded_besides_the_light_grid(&mut app);
    // The view block alone, not the scene with it: a few hundred bytes, and not the exact number,
    // which falls behind whenever the view gains a field.
    assert!(moved > 0 && moved <= 2048, "the view uniform: {moved}");
    // The next frame's view still holds this frame's position as the previous one; then nothing.
    app.update();
    app.update();
    assert_eq!(uploaded(&mut app), 0);
}

fn render_target(app: &mut App, width: u32, height: u32) -> Entity {
    app.registry.spawn((GpuTexture {
        width,
        height,
        format: GpuTexture::RGBA8,
        usage: GpuTexture::RENDER_TARGET | GpuTexture::SAMPLED,
    },))
}

fn count(app: &App, pass: &str) -> usize {
    let json = luna_renderer::renderer_handle(&app.registry).unwrap();
    let frame = json.with(|r| r.describe_frame().unwrap()).unwrap();
    frame["passes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|p| p["name"] == pass && p["culled"] == false)
        .count()
}

#[test]
fn a_camera_with_a_target_texture_renders_a_view_of_its_own() {
    let (mut app, _) = scene(10, 2);
    assert_eq!((count(&app, "raster"), count(&app, "tonemap")), (1, 1));
    let target = render_target(&mut app, 32, 16);
    let second = app.registry.spawn((
        Transform::from_translation([0.0, 0.0, 5.0]),
        Camera {
            target: Some(target),
            ..Camera::default()
        },
    ));
    app.update();
    assert_eq!(stats(&mut app)["views"], 2);
    assert_eq!((count(&app, "raster"), count(&app, "tonemap")), (2, 2));
    // Steady again: neither view uploads anything.
    app.update();
    app.update();
    assert_eq!(uploaded(&mut app), 0);
    app.registry.despawn(second);
    app.update();
    assert_eq!(stats(&mut app)["views"], 1);
    assert_eq!(count(&app, "tonemap"), 1);
}

#[test]
fn a_camera_whose_target_is_no_render_target_renders_nothing() {
    let (mut app, _) = scene(10, 2);
    let sampled_only = app.registry.spawn((GpuTexture {
        width: 8,
        height: 8,
        format: GpuTexture::RGBA8,
        usage: GpuTexture::SAMPLED,
    },));
    let float = app.registry.spawn((GpuTexture {
        width: 8,
        height: 8,
        format: GpuTexture::RGBA16F,
        usage: GpuTexture::RENDER_TARGET,
    },));
    for target in [
        Some(sampled_only),
        Some(float),
        Entity::from_bits(12345 << 32),
    ] {
        app.registry.spawn((
            Transform::IDENTITY,
            Camera {
                target,
                ..Camera::default()
            },
        ));
    }
    app.update();
    assert_eq!(stats(&mut app)["views"], 1);
}
