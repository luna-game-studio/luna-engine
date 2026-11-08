//! The demo App on the null backend: scene contents and fly-camera controls, no window or GPU.

use std::time::Duration;

use glam::{Quat, Vec3};
use luna::luna_platform::Instant;
use luna::luna_renderer::{Backend, Camera, RendererConfig, Target};
use luna::luna_scene::Transform;
use luna::{App, Input, KeyCode, MouseButton, PlatformFrame, Time};
use serde_json::json;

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

/// Runs one frame with `input`, as the platform loop hands it over.
fn step(app: &mut App, input: &Input, time: &Time) -> bool {
    let input = Some(input.clone());
    luna::step(app, PlatformFrame { input, time: *time })
}

/// A frame clock whose last frame took `secs`.
fn time(secs: f32) -> Time {
    let start = Instant::now();
    let mut time = Time::new(start);
    time.tick(start + Duration::from_secs_f32(secs));
    time
}

fn camera(app: &mut App) -> Transform {
    let mut found = None;
    app.world
        .query::<(&Transform, &Camera)>()
        .for_each(&mut app.world, |(t, c)| {
            if c.active != 0 {
                found = Some(*t);
            }
        });
    found.expect("the demo has an active camera")
}

fn forward(t: &Transform) -> Vec3 {
    Quat::from_array(t.rotation) * Vec3::NEG_Z
}

fn up(t: &Transform) -> Vec3 {
    Quat::from_array(t.rotation) * Vec3::Y
}

fn translation(t: &Transform) -> Vec3 {
    Vec3::from_array(t.translation)
}

#[test]
fn the_scene_has_spheres_a_ground_and_lights_in_view() {
    let mut app = demo();
    step(&mut app, &Input::default(), &time(0.016));
    let stats = app.invoke("render.stats", json!({})).unwrap();
    assert_eq!(stats["error"], json!(null));
    assert_eq!(
        stats["instances"], 56,
        "25 spheres, the ground, a pyramid of 28 boxes and 2 thrown balls"
    );
    assert_eq!(stats["lights"], 5, "the sun and 4 point lights");
    // Visibility is counted on the GPU; the headless null backend reports no count.
    if let Some(visible) = stats["visible_instances"].as_u64() {
        assert!(
            visible >= 20,
            "most spheres face the camera ({visible} visible)"
        );
    }
    use luna::luna_renderer::{MESH_BLOB, Material, Mesh};
    let blob = app.world.blob_id(MESH_BLOB).unwrap();
    let mut meshes = vec![];
    app.world
        .query::<(luna::Entity, &Mesh)>()
        .for_each(&mut app.world, |(e, _)| meshes.push(e));
    let clusters: Vec<usize> = meshes
        .into_iter()
        .map(|e| {
            let bytes = app.world.blob(e, blob).unwrap();
            luna_vgeo::VgMesh::from_bytes(bytes).unwrap().clusters.len()
        })
        .collect();
    assert_eq!(clusters.len(), 2, "a sphere and a cube");
    let sphere_clusters = clusters.into_iter().max().unwrap();
    assert!(
        sphere_clusters > 1000,
        "the sphere is high-poly ({sphere_clusters} clusters)"
    );
    let mut textured = 0;
    app.world
        .query::<&Material>()
        .for_each(&mut app.world, |m| {
            textured += m.base_color_tex.is_some() as u32
        });
    assert_eq!(textured, 5, "the diagonal spheres wear the checker texture");
}

fn translation_of(app: &App, entity: u64) -> Vec3 {
    let e = luna::Entity::from_bits(entity).unwrap();
    translation(app.world.get::<Transform>(e).unwrap())
}

#[test]
fn every_scene_object_is_a_physics_body_and_the_thrown_balls_move() {
    let mut app = demo();
    step(&mut app, &Input::default(), &time(0.016));
    let stats = app.invoke("physics.stats", json!({})).unwrap();
    assert_eq!(stats["bodies"], 56);
    let before = stats["steps"].as_u64().unwrap();
    for _ in 0..30 {
        step(&mut app, &Input::default(), &time(1.0 / 60.0));
    }
    let after = app.invoke("physics.stats", json!({})).unwrap();
    assert!(after["steps"].as_u64().unwrap() >= before + 29, "{after}");
    assert!(
        after["active_bodies"].as_u64().unwrap() >= 2,
        "the balls fall"
    );
}

#[test]
fn a_box_dropped_through_physics_create_body_is_drawn_and_lands() {
    let mut app = demo();
    step(&mut app, &Input::default(), &time(0.016));
    let created = app
        .invoke(
            "physics.create_body",
            json!({"shape": {"kind": "box", "half_extents": [0.4, 0.4, 0.4]}, "position": [10.0, 3.0, 8.0]}),
        )
        .unwrap();
    let e = created["entity"].as_u64().unwrap();
    for _ in 0..120 {
        step(&mut app, &Input::default(), &time(1.0 / 60.0));
    }
    let stats = app.invoke("render.stats", json!({})).unwrap();
    assert_eq!(stats["instances"], 57, "the new box is drawn");
    let t = app
        .world
        .get::<Transform>(luna::Entity::from_bits(e).unwrap())
        .unwrap();
    assert_eq!(t.scale, [0.4; 3], "drawn at its size");
    assert!(
        (translation_of(&app, e).y - 0.4).abs() < 0.03,
        "resting on the ground"
    );
}

#[test]
fn the_demo_systems_live_in_the_demo_scene_module_which_keeps_the_module_contract() {
    luna::luna_app::testing::check_module(demo, "demo.scene").unwrap();
    let mut app = demo();
    let scene = app.module("demo.scene").unwrap();
    assert_eq!(scene.systems, ["demo.scene.fly_camera", "demo.scene.draw"]);
    let instances = |app: &mut App| {
        step(app, &Input::default(), &time(0.016));
        app.invoke("render.stats", json!({})).unwrap()["instances"].clone()
    };
    let before = instances(&mut app);
    app.reload_module("demo.scene").unwrap();
    assert_eq!(
        instances(&mut app),
        before,
        "a reload spawns no second scene"
    );
}

#[test]
fn the_platform_capabilities_are_available() {
    let mut app = demo();
    step(&mut app, &Input::default(), &time(0.016));
    let info = app.invoke("platform.info", json!({})).unwrap();
    assert_eq!(info["frame"], 1);
}

#[test]
fn holding_w_flies_forward_and_d_strafes_right() {
    let mut app = demo();
    let before = camera(&mut app);
    let mut input = Input::default();
    input.keys.press(KeyCode::KeyW);
    step(&mut app, &input, &time(0.5));
    let after = camera(&mut app);
    let moved = translation(&after) - translation(&before);
    assert!(moved.length() > 1.0, "moved {moved}");
    assert!(moved.normalize().dot(forward(&before)) > 0.999);

    let mut input = Input::default();
    input.keys.press(KeyCode::KeyD);
    step(&mut app, &input, &time(0.5));
    let strafed = translation(&camera(&mut app)) - translation(&after);
    let right = forward(&after).cross(up(&after)).normalize();
    assert!(strafed.normalize().dot(right) > 0.999);
}

#[test]
fn dragging_the_mouse_right_turns_the_view_right() {
    let mut app = demo();
    let before = camera(&mut app);
    let mut input = Input::default();
    input.mouse_buttons.press(MouseButton::Left);
    input.cursor = Some((100.0, 100.0));
    step(&mut app, &input, &time(0.016));
    input.cursor = Some((140.0, 100.0));
    step(&mut app, &input, &time(0.016));
    let after = camera(&mut app);
    assert_eq!(after.translation, before.translation);
    let right = forward(&before).cross(Vec3::Y).normalize();
    assert!(forward(&after).dot(right) > 0.05, "the view turned right");
}

#[test]
fn moving_the_cursor_without_a_button_held_does_not_turn() {
    let mut app = demo();
    let before = camera(&mut app);
    let mut input = Input {
        cursor: Some((100.0, 100.0)),
        ..Input::default()
    };
    step(&mut app, &input, &time(0.016));
    input.cursor = Some((300.0, 250.0));
    step(&mut app, &input, &time(0.016));
    assert_eq!(camera(&mut app).rotation, before.rotation);
}

#[test]
fn dragging_far_up_stops_short_of_looking_straight_up() {
    let mut app = demo();
    let mut input = Input::default();
    input.mouse_buttons.press(MouseButton::Right);
    input.cursor = Some((100.0, 5000.0));
    step(&mut app, &input, &time(0.016));
    input.cursor = Some((100.0, 0.0));
    step(&mut app, &input, &time(0.016));
    let after = camera(&mut app);
    assert!(forward(&after).y > 0.9, "looking up");
    assert!(up(&after).y > 0.0, "the view did not flip over");
}

#[test]
fn scrolling_the_wheel_moves_along_the_view() {
    let mut app = demo();
    let before = camera(&mut app);
    let input = Input {
        wheel: (0.0, 2.0),
        ..Input::default()
    };
    step(&mut app, &input, &time(0.016));
    let moved = translation(&camera(&mut app)) - translation(&before);
    assert!(moved.length() > 0.5);
    assert!(moved.normalize().dot(forward(&before)) > 0.999);
}

/// Runs the steps of `scripts/advanced_scene.json`; returns the named entities.
fn build_advanced_scene(app: &mut App) -> std::collections::BTreeMap<String, u64> {
    let scene: serde_json::Value =
        serde_json::from_str(include_str!("../scripts/advanced_scene.json")).unwrap();
    let mut named = std::collections::BTreeMap::<String, u64>::new();
    for step in scene["steps"].as_array().unwrap() {
        let mut args = step["args"].to_string();
        for (name, e) in &named {
            args = args.replace(&format!("\"${name}\""), &e.to_string());
        }
        let call = step["call"].as_str().unwrap();
        let result = app
            .invoke(call, serde_json::from_str(&args).unwrap())
            .unwrap_or_else(|e| panic!("{call}: {e}"));
        if let Some(name) = step["as"].as_str() {
            named.insert(name.to_string(), result["entity"].as_u64().unwrap());
        }
    }
    named
}

#[test]
fn the_advanced_scene_draws_chain_character_soft_bodies_car_ragdoll_and_hair() {
    let mut app = demo();
    step(&mut app, &Input::default(), &time(0.016));
    let named = build_advanced_scene(&mut app);
    for _ in 0..60 {
        step(&mut app, &Input::default(), &time(1.0 / 60.0));
    }
    let stats = app.invoke("render.stats", json!({})).unwrap();
    assert_eq!(stats["error"], json!(null));
    // 56 scene bodies, 5 links, the walker, the car body and its 4 wheels, 12 ragdoll parts and
    // the head (hair is not simulated on the null backend).
    let instances = stats["instances"].as_u64().unwrap();
    assert_eq!(instances, 56 + 5 + 1 + 1 + 4 + 12 + 1, "{stats}");
    // The cloth, the rope, the soft sphere and the soft cube are dynamic meshes: the 16 x 16
    // cloth's 450 triangles, 20 rope segments of 8 quads, the sphere's 320 and the cube's 6
    // faces of 4 x 4 quads.
    assert_eq!(stats["dynamic_meshes"], 4, "{stats}");
    assert_eq!(
        stats["dynamic_triangles"],
        450 + 20 * 16 + 320 + 6 * 32,
        "{stats}"
    );
    // The chain swung down from its pivot.
    assert!(translation_of(&app, named["link4"]).y < 3.5);
    let hair = app
        .invoke("physics.hair.get", json!({"entity": named["head"]}))
        .unwrap();
    assert_eq!(hair["strands"], 128);
}
