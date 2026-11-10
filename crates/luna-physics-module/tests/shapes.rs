//! Shapes are entities holding the shape blob: bodies name them, an edit of the blob reaches
//! every body that names the shape, and despawning the entity frees the shape.

use std::sync::Arc;

use luna_app::App;
use luna_ecs::Entity;
use luna_physics_module::luna_physics::body::{Body, BodyId};
use luna_physics_module::luna_physics::shape::{BoxShape, SphereShape};
use luna_physics_module::{
    MotionType, PhysicsBody, PhysicsModule, RigidBody, SHAPE_BLOB, ShapeDesc, Velocity,
    remove_body, shape_bytes, shape_of, spawn_body,
};
use luna_scene::Transform;

fn app() -> App {
    let mut app = App::new();
    app.add_module(luna_scene::SceneModule).unwrap();
    app.add_module(PhysicsModule::default()).unwrap();
    app
}

fn body_at(app: &mut App, shape: Entity, x: f32) -> Entity {
    app.registry.spawn((
        Transform::from_translation([x, 100.0, 0.0]),
        RigidBody::new(shape, MotionType::Dynamic),
    ))
}

fn with_body<R>(app: &App, e: Entity, f: impl FnOnce(&Body) -> R) -> R {
    let bits = app.registry.get::<PhysicsBody>(e).unwrap().id;
    let id = BodyId::new(bits as u32, (bits >> 32) as u32);
    f(luna_physics_module::physics_of(&app.registry)
        .unwrap()
        .registry
        .body(id)
        .unwrap())
}

#[test]
fn a_shared_shape_edited_once_reshapes_every_body_that_names_it() {
    let mut app = app();
    let ball = ShapeDesc::Sphere { radius: 0.5 }
        .spawn(&mut app.registry)
        .unwrap();
    let (a, b) = (body_at(&mut app, ball, 0.0), body_at(&mut app, ball, 5.0));
    app.update();
    for e in [a, b] {
        assert!(with_body(&app, e, |b| b
            .shape()
            .downcast_ref::<SphereShape>()
            .is_some()));
    }
    let cube = ShapeDesc::Box {
        half_extents: [1.0, 2.0, 3.0],
    }
    .create()
    .unwrap();
    let blob = app.registry.register_blob(SHAPE_BLOB);
    app.registry.set_blob(ball, blob, shape_bytes(&cube));
    app.update();
    for e in [a, b] {
        let half = with_body(&app, e, |b| {
            b.shape().downcast_ref::<BoxShape>().unwrap().half_extent()
        });
        assert_eq!(half.to_array(), [1.0, 2.0, 3.0]);
        // The mass follows the new shape: 2 x 4 x 6 m of density 1000.
        let mass = with_body(&app, e, |b| {
            1.0 / b.motion_properties().unwrap().inverse_mass()
        });
        assert!((mass - 48_000.0).abs() < 1.0, "mass {mass}");
    }
}

#[test]
fn despawning_a_shape_entity_frees_the_shape_once_no_body_uses_it() {
    let mut app = app();
    let ball = ShapeDesc::Sphere { radius: 0.5 }
        .spawn(&mut app.registry)
        .unwrap();
    let body = body_at(&mut app, ball, 0.0);
    app.update();
    let shape = Arc::downgrade(&with_body(&app, body, |b| b.shape().clone()));
    app.registry.despawn(ball);
    app.update();
    // The body keeps its shape after the entity is gone.
    assert!(shape.upgrade().is_some());
    with_body(&app, body, |_| ());
    app.registry.despawn(body);
    app.update();
    assert!(
        shape.upgrade().is_none(),
        "the module still holds the shape"
    );
}

#[test]
fn a_body_naming_an_entity_without_a_shape_gets_no_body() {
    let mut app = app();
    let empty = app.registry.spawn_empty();
    let body = body_at(&mut app, empty, 0.0);
    app.update();
    assert_eq!(app.registry.get::<PhysicsBody>(body).unwrap().id, 0);
}

#[test]
fn spawn_body_makes_a_shape_entity_that_goes_with_the_body() {
    let mut app = app();
    let sphere = ShapeDesc::Sphere { radius: 0.5 };
    let rb = RigidBody::new(None, MotionType::Dynamic);
    let body = spawn_body(
        &mut app.registry,
        sphere,
        rb,
        Transform::IDENTITY,
        Velocity::default(),
    )
    .unwrap();
    let shape = app.registry.get::<RigidBody>(body).unwrap().shape.unwrap();
    let s = shape_of(&app.registry, shape).unwrap();
    assert_eq!(s.downcast_ref::<SphereShape>().unwrap().radius(), 0.5);
    app.update();
    remove_body(&mut app.registry, body).unwrap();
    assert!(!app.registry.contains(shape));
}
