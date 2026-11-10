//! Physics in scene files: shape and path blobs written as value text through their codecs,
//! joints as components.

use luna_app::App;
use luna_ecs::Entity;
use luna_physics_module::PhysicsModule;
use luna_scene::{SceneModule, Transform};
use serde_json::json;

fn app() -> App {
    let mut app = App::new();
    app.add_module(SceneModule).unwrap();
    app.add_module(PhysicsModule::default()).unwrap();
    app
}

/// A ball hanging from a hinge in the world: the body is the root, its shape and joint are
/// children.
const PENDULUM: &str = "\
[scene]
RigidBody.shape = &ball_shape
Transform.translation = (1, 3, 0)

[entity ball_shape]
shape = {kind = sphere, radius = 0.2}

[entity hinge]
HingeJoint.point1 = (0, 3, 0)
HingeJoint.hinge_axis1 = (0, 0, 1)
HingeJoint.point2 = (0, 3, 0)
HingeJoint.hinge_axis2 = (0, 0, 1)
PhysicsJoint.body2 = &root
";

/// A box riding a path down from 5 m.
const RIDER: &str = "\
[scene]
RigidBody.shape = &box_shape
Transform.translation = (0, 5, 0)

[entity box_shape]
shape = {kind = box, half_extents = (0.2, 0.2, 0.2)}

[entity rail]
PathJoint
PhysicsJoint.body2 = &root
path = {
    looping = false,
    points = [{normal = (1, 0, 0), position = (0, 5, 0), tangent = (0, -1, 0)}, {normal = (1, 0, 0), position = (0, 1, 0), tangent = (0, -1, 0)}],
}
";

fn load(app: &mut App, scene: &str) -> Entity {
    let root = app.invoke("scene.load", json!({ "scene": scene })).unwrap();
    Entity::from_bits(root["root"].as_u64().unwrap()).unwrap()
}

fn y(app: &App, e: Entity) -> f32 {
    app.registry.get::<Transform>(e).unwrap().translation[1]
}

#[test]
fn a_scene_with_a_hinged_ball_and_a_path_rider_loads_simulates_and_saves_its_blobs_as_text() {
    let mut app = app();
    let ball = load(&mut app, PENDULUM);
    let rider_root = load(&mut app, RIDER);
    let saved: Vec<String> = [ball, rider_root]
        .map(|root| {
            let saved = app.invoke("scene.save", json!({ "root": root.to_bits() }));
            saved.unwrap().as_str().unwrap().to_string()
        })
        .into();
    assert_eq!(saved, [PENDULUM, RIDER]);

    for _ in 0..60 {
        app.update();
    }
    let t = app.registry.get::<Transform>(ball).unwrap().translation;
    let r = ((t[0] * t[0]) + (t[1] - 3.0) * (t[1] - 3.0)).sqrt();
    assert!((r - 1.0).abs() < 0.01, "the hinge holds the ball: {t:?}");
    assert!(y(&app, ball) < 2.9, "the ball swings down");
    let rt = app
        .registry
        .get::<Transform>(rider_root)
        .unwrap()
        .translation;
    assert!(
        rt[0].abs() < 0.01 && rt[1] < 4.0,
        "slides down its path: {rt:?}"
    );
}

#[test]
fn a_shape_the_codec_cannot_read_fails_the_load() {
    let mut app = app();
    let scene = PENDULUM.replace("{kind = sphere, radius = 0.2}", "{kind = cone}");
    let e = app
        .invoke("scene.load", json!({ "scene": scene }))
        .unwrap_err()
        .to_string();
    assert!(e.contains("luna-physics-module::shape"), "{e}");
}
