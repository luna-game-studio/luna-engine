//! Shapes across an unload and a reload: an unloaded shape leaves the shape cache, and a body
//! pointed at a shape that has no blob yet is made once the blob arrives. The shape is an import
//! in a mounted pack; the tests move the clock of `luna.resource` and never sleep.

use std::sync::Arc;

use luna_app::App;
use luna_ecs::{Entity, Registry};
use luna_physics_module::luna_physics::body::{Body, BodyId};
use luna_physics_module::luna_physics::shape::SphereShape;
use luna_physics_module::{
    MotionType, PhysicsBody, PhysicsModule, RigidBody, SHAPE_BLOB, ShapeDesc, shape_bytes,
};
use luna_resource::{ResourceModule, advance_clock};
use luna_scene::{Asset, AssetsModule, Pack, PackEntry, SceneModule, Transform};

/// An App with physics over a mounted pack holding one import, a ball shape; returns the App
/// and the ball's asset id.
fn app() -> (App, u64) {
    let id = luna_format::AssetId::parse("w84e430t70").unwrap().bits();
    let mut w = Registry::new();
    let blob = w.register_blob(SHAPE_BLOB);
    let ball = w.spawn_empty();
    let sphere = ShapeDesc::Sphere { radius: 0.5 }.create().unwrap();
    w.set_blob(ball, blob, shape_bytes(&sphere));
    let pack = luna_scene::write_pack(vec![PackEntry {
        id,
        kind: "import".into(),
        path: "ball.shape".into(),
        data: w.snapshot_tree(ball).unwrap(),
    }]);
    let mut app = App::new();
    app.add_module(ResourceModule::default()).unwrap();
    app.add_module(SceneModule).unwrap();
    let nowhere = concat!(env!("CARGO_TARGET_TMPDIR"), "/physics-residency");
    let packs = vec![Pack::read(pack).unwrap()];
    app.add_module(AssetsModule::new(nowhere).with_packs(packs))
        .unwrap();
    app.add_module(PhysicsModule::default()).unwrap();
    (app, id)
}

/// Moves the clock `ms` ahead and runs a frame, which sweeps once a second passed since the
/// last sweep; an import nothing used for 10 s goes then.
fn after(app: &mut App, ms: u64) {
    advance_clock(&app.registry, ms);
    app.update();
}

fn state(app: &App, asset: Entity) -> u32 {
    app.registry.get::<Asset>(asset).unwrap().state
}

fn body_at(app: &mut App, shape: Entity) -> Entity {
    app.registry.spawn((
        Transform::from_translation([0.0, 100.0, 0.0]),
        RigidBody::new(shape, MotionType::Dynamic),
    ))
}

fn with_body<R>(app: &App, e: Entity, f: impl FnOnce(&Body) -> R) -> R {
    let bits = app.registry.get::<PhysicsBody>(e).unwrap().id;
    let id = BodyId::new(bits as u32, (bits >> 32) as u32);
    let physics = luna_physics_module::physics_of(&app.registry).unwrap();
    f(physics.world.body(id).unwrap())
}

#[test]
fn a_body_naming_a_shape_without_its_blob_is_made_when_the_blob_arrives() {
    let (mut app, id) = app();
    let ball = luna_scene::load_asset(&mut app.registry, id, "").unwrap();
    after(&mut app, 11_000);
    assert_eq!(state(&app, ball), Asset::UNLOADED);
    // Code points a body at the stub without loading it.
    let body = body_at(&mut app, ball);
    app.update();
    let made = app.registry.get::<PhysicsBody>(body).unwrap().id;
    assert_eq!(made, 0, "no shape to make it from yet");

    after(&mut app, 1_000);
    assert_eq!(state(&app, ball), Asset::READY, "the body holds it");
    app.update();
    let radius = with_body(&app, body, |b| {
        b.shape().downcast_ref::<SphereShape>().map(|s| s.radius())
    });
    assert_eq!(radius, Some(0.5));
}

#[test]
fn an_unloaded_shape_leaves_the_shape_cache() {
    let (mut app, id) = app();
    let ball = luna_scene::load_asset(&mut app.registry, id, "").unwrap();
    let body = body_at(&mut app, ball);
    app.update();
    let shape = Arc::downgrade(&with_body(&app, body, |b| b.shape().clone()));
    app.registry.despawn(body);
    app.update();
    assert!(
        shape.upgrade().is_some(),
        "cached while the shape is loaded"
    );
    after(&mut app, 11_000);
    after(&mut app, 11_000);
    assert_eq!(state(&app, ball), Asset::UNLOADED);
    assert!(shape.upgrade().is_none(), "the shape cache still holds it");
}
