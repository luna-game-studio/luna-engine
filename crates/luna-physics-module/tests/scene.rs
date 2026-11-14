//! Physics in entity files: shape and path blobs written as values of the data model through
//! their codecs, joints as components.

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

/// A ball hanging from a hinge in the world: the body is the root, its shape and joint are
/// children.
const PENDULUM: &str = r#"[scene]
RigidBody = { shape = "&ball_shape" }
Transform = { translation = [1, 3, 0] }

[[entity]]
name = "ball_shape"
shape = { kind = "sphere", radius = 0.2 }

[[entity]]
name = "hinge"
HingeJoint = { point1 = [0, 3, 0], hinge_axis1 = [0, 0, 1], point2 = [0, 3, 0], hinge_axis2 = [0, 0, 1] }
PhysicsJoint = { body2 = "&root" }
"#;

/// A box riding a path down from 5 m.
const RIDER: &str = r#"[scene]
RigidBody = { shape = "&box_shape" }
Transform = { translation = [0, 5, 0] }

[[entity]]
name = "box_shape"
shape = { kind = "box", half_extents = [0.2, 0.2, 0.2] }

[[entity]]
name = "rail"
PathJoint = {}
PhysicsJoint = { body2 = "&root" }
path = { looping = false, points = [{ normal = [1, 0, 0], position = [0, 5, 0], tangent = [0, -1, 0] }, { normal = [1, 0, 0], position = [0, 1, 0], tangent = [0, -1, 0] }] }
"#;

fn json_of(text: &str) -> Value {
    luna_data::toml::parse(text).unwrap().to_json()
}

/// `v` with every number as a float: a float field written `1` reads back as `1.0`.
fn numbers(v: Value) -> Value {
    match v {
        Value::Number(n) => json!(n.as_f64().unwrap()),
        Value::Array(xs) => Value::Array(xs.into_iter().map(numbers).collect()),
        Value::Object(o) => Value::Object(o.into_iter().map(|(k, v)| (k, numbers(v))).collect()),
        v => v,
    }
}

fn load(app: &mut App, scene: &str) -> Entity {
    let scene = json_of(scene);
    let root = app.invoke("scene.load", json!({ "scene": scene })).unwrap();
    Entity::from_bits(root["root"].as_u64().unwrap()).unwrap()
}

fn y(app: &App, e: Entity) -> f32 {
    app.registry.get::<Transform>(e).unwrap().translation[1]
}

#[test]
fn the_shape_codec_v3_reads_and_writes_shapes_as_json() {
    let mut app = app();
    let ball = load(&mut app, PENDULUM);
    let rider_root = load(&mut app, RIDER);
    let saved = |app: &mut App, root: Entity| {
        app.invoke("scene.save", json!({ "root": root.to_bits() }))
            .unwrap()
    };
    assert_eq!(numbers(saved(&mut app, ball)), numbers(json_of(PENDULUM)));
    assert_eq!(
        numbers(saved(&mut app, rider_root)),
        numbers(json_of(RIDER))
    );
    assert_eq!(
        saved(&mut app, ball)["entity"][0]["shape"],
        json!({ "kind": "sphere", "radius": 0.2 }),
        "the shape as JSON, its f32 numbers as their shortest decimals"
    );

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
    let scene = PENDULUM.replace(
        r#"{ kind = "sphere", radius = 0.2 }"#,
        r#"{ kind = "cone" }"#,
    );
    let e = app
        .invoke("scene.load", json!({ "scene": json_of(&scene) }))
        .unwrap_err()
        .to_string();
    assert!(e.contains("luna-physics-module::shape"), "{e}");
    assert!(e.contains("/entity/0/shape"), "at its JSON Pointer: {e}");
}
