//! Bodies and settings for the tests, made as game code makes them: through components and the
//! module's Rust functions.
#![allow(dead_code)]

use luna_app::App;
use luna_ecs::Entity;
use luna_physics_module::{
    BodyInfo, MotionType, PHYSICS, PhysicsDebugSettings, PhysicsModule, PhysicsSettings, RigidBody,
    ShapeDesc, Velocity, body_info, spawn_body, sync_in,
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
        &mut app.registry,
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
    app.registry.get::<Transform>(e).unwrap().translation
}

/// The simulated body of `e`, after a sync-in.
pub fn info(app: &mut App, e: Entity) -> BodyInfo {
    sync_in(&mut app.registry);
    body_info(&app.registry, e).unwrap()
}

/// The `luna.physics` singleton's settings, for writing.
pub fn settings(app: &mut App) -> &mut PhysicsSettings {
    let single = app.registry.singleton(PHYSICS);
    app.registry.get_mut::<PhysicsSettings>(single).unwrap()
}

/// Writes the components named in `components` (`{name: {field: value}}`) into `e`: the given
/// fields over the component it has, or over the component's defaults.
pub fn set_json(app: &mut App, e: Entity, components: serde_json::Value) {
    let w = &mut app.registry;
    for (name, value) in components.as_object().unwrap() {
        let id = w
            .component_id_by_name(name)
            .unwrap_or_else(|| panic!("{name}"));
        let d = w.component_desc(id).unwrap().clone();
        let mut bytes = match w.get_raw(e, id) {
            // SAFETY: the column holds `size` bytes for this row.
            Some(p) => unsafe { std::slice::from_raw_parts(p, d.size as usize) }.to_vec(),
            None if d.default.is_empty() => vec![0; d.size as usize],
            None => d.default.clone(),
        };
        luna_app::reflect::write(w, &d, value, &mut bytes).unwrap();
        w.insert_raw(e, &[(id, &bytes)]).unwrap();
    }
}

/// Spawns an entity with the components of [`set_json`].
pub fn spawn_json(app: &mut App, components: serde_json::Value) -> Entity {
    let e = app.registry.spawn_empty();
    set_json(app, e, components);
    e
}

/// The JSON reading of component `name` on `e`, `Null` when it has none.
pub fn get_json(app: &App, e: Entity, name: &str) -> serde_json::Value {
    let w = &app.registry;
    let id = w.component_id_by_name(name).unwrap();
    let d = w.component_desc(id).unwrap();
    match w.get_raw(e, id) {
        // SAFETY: the column holds `size` bytes for this row.
        Some(p) => {
            let bytes = unsafe { std::slice::from_raw_parts(p, d.size as usize) };
            luna_app::reflect::read(w, d, bytes).unwrap()
        }
        None => serde_json::Value::Null,
    }
}

/// A primitive shape from its JSON form (`{kind, half_extents | radius | half_height}`).
pub fn shape_json(v: &serde_json::Value) -> ShapeDesc {
    let n = |k: &str| v[k].as_f64().unwrap() as f32;
    match v["kind"].as_str().unwrap() {
        "box" => {
            let h = v["half_extents"].as_array().unwrap();
            let h: Vec<f32> = h.iter().map(|x| x.as_f64().unwrap() as f32).collect();
            ShapeDesc::Box {
                half_extents: [h[0], h[1], h[2]],
            }
        }
        "sphere" => ShapeDesc::Sphere {
            radius: n("radius"),
        },
        "capsule" => ShapeDesc::Capsule {
            half_height: n("half_height"),
            radius: n("radius"),
        },
        "cylinder" => ShapeDesc::Cylinder {
            half_height: n("half_height"),
            radius: n("radius"),
        },
        k => panic!("no shape {k}"),
    }
}

pub fn entity(bits: u64) -> Entity {
    Entity::from_bits(bits).unwrap()
}

/// The `luna.physics` singleton's debug draw settings with the fields of `args` applied (see
/// `PhysicsDebugSettings::with_json`); returns them as JSON.
pub fn debug_draw(app: &mut App, args: serde_json::Value) -> serde_json::Value {
    let single = app.registry.singleton(PHYSICS);
    let s = app
        .registry
        .get_mut::<PhysicsDebugSettings>(single)
        .unwrap();
    *s = s.with_json(&args).unwrap();
    s.to_json()
}

/// The `luna.physics` singleton's debug draw settings.
pub fn debug_settings(app: &mut App) -> PhysicsDebugSettings {
    let single = app.registry.singleton(PHYSICS);
    *app.registry.get::<PhysicsDebugSettings>(single).unwrap()
}
