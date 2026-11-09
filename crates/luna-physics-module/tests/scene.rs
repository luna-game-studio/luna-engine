//! Physics in scene files: shape and path blobs written as JSON through their codecs, joints as
//! components.

use luna_app::App;
use luna_ecs::Entity;
use luna_physics_module::PhysicsModule;
use luna_scene::{SceneModule, Transform};
use serde_json::{Value, json};

fn app() -> App {
    let mut app = App::new();
    app.add_module(SceneModule).unwrap();
    app.add_module(PhysicsModule::default()).unwrap();
    app
}

const SHAPE: &str = "luna-physics-module::shape";
const PATH: &str = "luna-physics-module::path";

/// A ball hanging from a hinge in the world, and a box riding a path: the bodies are roots of
/// their own scenes, their shapes and joints are children.
fn pendulum() -> Value {
    json!({ "entities": [
        { "id": 1, "components": {
            "luna-scene::Transform": { "translation": [1.0, 3.0, 0.0] },
            "luna-physics-module::RigidBody": { "shape": 2, "motion_type": 2, "layer": 1,
                "gravity_factor": 1.0, "allowed_dofs": 63, "group_filter": 4294967295u64 } } },
        { "id": 2, "parent": 1, "blobs": { SHAPE: { "kind": "sphere", "radius": 0.2 } } },
        { "id": 3, "parent": 1, "components": {
            "luna-physics-module::PhysicsJoint": { "body2": 1 },
            "luna-physics-module::HingeJoint": { "point1": [0.0, 3.0, 0.0], "point2": [0.0, 3.0, 0.0],
                "hinge_axis1": [0.0, 0.0, 1.0], "hinge_axis2": [0.0, 0.0, 1.0],
                "normal_axis1": [1.0, 0.0, 0.0], "normal_axis2": [1.0, 0.0, 0.0] } } }
    ] })
}

fn rider() -> Value {
    let path = json!({ "points": [
        { "position": [0.0, 5.0, 0.0], "tangent": [0.0, -1.0, 0.0], "normal": [1.0, 0.0, 0.0] },
        { "position": [0.0, 1.0, 0.0], "tangent": [0.0, -1.0, 0.0], "normal": [1.0, 0.0, 0.0] } ],
        "looping": false });
    json!({ "entities": [
        { "id": 1, "components": {
            "luna-scene::Transform": { "translation": [0.0, 5.0, 0.0] },
            "luna-physics-module::RigidBody": { "shape": 2, "motion_type": 2, "layer": 1,
                "gravity_factor": 1.0, "allowed_dofs": 63, "group_filter": 4294967295u64 } } },
        { "id": 2, "parent": 1, "blobs": { SHAPE: { "kind": "box", "half_extents": [0.2, 0.2, 0.2] } } },
        { "id": 3, "parent": 1,
          "components": { "luna-physics-module::PhysicsJoint": { "body2": 1 },
                          "luna-physics-module::PathJoint": { "path_rotation": [0.0, 0.0, 0.0, 1.0] } },
          "blobs": { PATH: path } }
    ] })
}

fn load(app: &mut App, scene: Value) -> Entity {
    let root = app.invoke("scene.load", json!({ "scene": scene })).unwrap();
    Entity::from_bits(root["root"].as_u64().unwrap()).unwrap()
}

fn y(app: &App, e: Entity) -> f32 {
    app.world.get::<Transform>(e).unwrap().translation[1]
}

#[test]
fn a_scene_with_a_hinged_ball_and_a_path_rider_loads_simulates_and_saves_its_blobs_as_json() {
    let mut app = app();
    let ball = load(&mut app, pendulum());
    let rider_root = load(&mut app, rider());
    for _ in 0..60 {
        app.update();
    }
    let t = app.world.get::<Transform>(ball).unwrap().translation;
    let r = ((t[0] * t[0]) + (t[1] - 3.0) * (t[1] - 3.0)).sqrt();
    assert!((r - 1.0).abs() < 0.01, "the hinge holds the ball: {t:?}");
    assert!(y(&app, ball) < 2.9, "the ball swings down");
    let rt = app.world.get::<Transform>(rider_root).unwrap().translation;
    assert!(
        rt[0].abs() < 0.01 && rt[1] < 4.0,
        "slides down its path: {rt:?}"
    );

    for (root, scene) in [(ball, pendulum()), (rider_root, rider())] {
        let saved = app
            .invoke("scene.save", json!({ "root": root.to_bits() }))
            .unwrap();
        let blob = |s: &Value, id: usize, name: &str| s["entities"][id]["blobs"][name].clone();
        assert_eq!(blob(&saved, 1, SHAPE), blob(&scene, 1, SHAPE), "{saved}");
        if scene["entities"][2]["blobs"].is_object() {
            assert_eq!(blob(&saved, 2, PATH), blob(&scene, 2, PATH), "{saved}");
        }
    }
}

#[test]
fn a_shape_the_codec_cannot_read_fails_the_load() {
    let mut app = app();
    let mut scene = pendulum();
    scene["entities"][1]["blobs"][SHAPE] = json!({ "kind": "cone" });
    let e = app
        .invoke("scene.load", json!({ "scene": scene }))
        .unwrap_err()
        .to_string();
    assert!(e.contains(SHAPE), "{e}");
}
