//! Bodies and settings for the tests, made as game code makes them: through components and the
//! module's Rust functions.
#![allow(dead_code)]

use luna_app::App;
use luna_ecs::Entity;
use luna_physics_module::{
    BodyInfo, MotionType, PHYSICS, PhysicsModule, PhysicsSettings, RigidBody, ShapeDesc, Velocity,
    body_info, spawn_body, sync_in,
};
use luna_scene::Transform;

/// An App with the scene and physics modules.
pub fn app() -> App {
    let mut app = App::new();
    app.add_module(luna_scene::SceneModule).unwrap();
    app.add_module(PhysicsModule::default()).unwrap();
    app
}

pub fn at(translation: [f32; 3]) -> Transform {
    Transform {
        translation,
        ..Transform::IDENTITY
    }
}

/// A body of `shape` made from `rb` at `translation`, at rest.
pub fn body(app: &mut App, shape: ShapeDesc, rb: RigidBody, translation: [f32; 3]) -> Entity {
    spawn_body(
        &mut app.world,
        shape,
        rb,
        at(translation),
        Velocity::default(),
    )
    .unwrap()
}

pub fn sphere(radius: f32) -> ShapeDesc {
    ShapeDesc::Sphere { radius }
}

pub fn cube(half_extents: [f32; 3]) -> ShapeDesc {
    ShapeDesc::Box { half_extents }
}

pub fn dynamic() -> RigidBody {
    RigidBody::new(None, MotionType::Dynamic)
}

pub fn fixed() -> RigidBody {
    RigidBody::new(None, MotionType::Static)
}

/// A static ground box with its top at y = 0.
pub fn ground(app: &mut App) -> Entity {
    body(app, cube([20.0, 0.5, 20.0]), fixed(), [0.0, -0.5, 0.0])
}

/// A dynamic ball of radius 0.5.
pub fn ball(app: &mut App, translation: [f32; 3]) -> Entity {
    body(app, sphere(0.5), dynamic(), translation)
}

pub fn run(app: &mut App, frames: u32) {
    for _ in 0..frames {
        app.update();
    }
}

pub fn translation(app: &App, e: Entity) -> [f32; 3] {
    app.world.get::<Transform>(e).unwrap().translation
}

/// The simulated body of `e`, after a sync-in.
pub fn info(app: &mut App, e: Entity) -> BodyInfo {
    sync_in(&mut app.world);
    body_info(&app.world, e).unwrap()
}

/// The `luna.physics` singleton's settings, for writing.
pub fn settings(app: &mut App) -> &mut PhysicsSettings {
    let single = app.world.singleton(PHYSICS);
    app.world.get_mut::<PhysicsSettings>(single).unwrap()
}
