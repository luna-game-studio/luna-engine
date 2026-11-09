//! `physics.vehicle.*`: a car, a motorcycle and a tank driven through capabilities.

use std::sync::Arc;

use luna_app::App;
use luna_ecs::Entity;
use luna_physics_module::luna_physics::math::Vec3A;
use luna_physics_module::luna_physics::shape::{BoxShape, OffsetCenterOfMassShape, ShapeRef};
use luna_physics_module::vehicle::{Vehicle, VehicleState, WheelState};
use luna_physics_module::{PhysicsModule, RigidBody, spawn_shape};
use luna_scene::Transform;
use serde_json::{Value, json};

fn app() -> App {
    let mut app = App::new();
    app.add_module(luna_scene::SceneModule).unwrap();
    app.add_module(PhysicsModule::default()).unwrap();
    invoke(
        &mut app,
        "physics.body.create",
        json!({"shape": {"kind": "box", "half_extents": [200.0, 1.0, 200.0]}, "motion_type": "static", "position": [0.0, -1.0, 0.0]}),
    );
    app
}

fn invoke(app: &mut App, id: &str, args: Value) -> Value {
    app.invoke(id, args)
        .unwrap_or_else(|e| panic!("{id} failed: {e}"))
}

fn run(app: &mut App, frames: u32) {
    for _ in 0..frames {
        app.update();
    }
}

fn vehicle(app: &mut App, kind: &str) -> u64 {
    invoke(
        app,
        "physics.vehicle.create",
        json!({"kind": kind, "position": [0.0, 2.0, 0.0]}),
    )["entity"]
        .as_u64()
        .unwrap()
}

fn get(app: &mut App, e: u64) -> Value {
    invoke(app, "physics.vehicle.get", json!({"entity": e}))
}

fn f(v: &Value) -> f64 {
    v.as_f64().unwrap()
}

#[test]
fn a_car_settles_on_its_wheels_accelerates_through_gears_and_brakes() {
    let mut app = app();
    let car = vehicle(&mut app, "car");
    run(&mut app, 120);
    let s = get(&mut app, car);
    assert_eq!(s["wheels_in_contact"], 4, "{s}");
    assert!(f(&s["speed"]).abs() < 0.05);
    invoke(
        &mut app,
        "physics.vehicle_input.set",
        json!({"entity": car, "forward": 1.0}),
    );
    run(&mut app, 240);
    let s = get(&mut app, car);
    assert!(f(&s["speed"]) > 5.0, "{s}");
    assert!(s["gear"].as_i64().unwrap() >= 1, "{s}");
    assert!(f(&s["engine_rpm"]) > 1000.0, "{s}");
    assert!(f(&s["position"][2]) > 10.0, "drives along +z: {s}");
    // The state component follows.
    let e = luna_ecs::Entity::from_bits(car).unwrap();
    let state = *app
        .world
        .get::<luna_physics_module::vehicle::VehicleState>(e)
        .unwrap();
    assert!((state.speed as f64 - f(&s["speed"])).abs() < 1.0e-6);

    invoke(
        &mut app,
        "physics.vehicle_input.set",
        json!({"entity": car, "brake": 1.0}),
    );
    run(&mut app, 240);
    assert!(f(&get(&mut app, car)["speed"]).abs() < 0.1);
}

#[test]
fn steering_right_turns_the_car_clockwise_seen_from_above() {
    let mut app = app();
    let car = vehicle(&mut app, "car");
    run(&mut app, 60);
    invoke(
        &mut app,
        "physics.vehicle_input.set",
        json!({"entity": car, "forward": 0.5, "right": 1.0}),
    );
    run(&mut app, 180);
    let b = invoke(&mut app, "physics.body.get", json!({"entity": car}));
    assert!(f(&b["angular_velocity"][1]) < -0.3, "{b}");
    let s = get(&mut app, car);
    // Heading +z and turning right goes towards -x.
    assert!(f(&s["position"][0]) < -1.0, "{s}");
}

#[test]
fn a_motorcycle_stays_upright_while_it_drives() {
    let mut app = app();
    let bike = vehicle(&mut app, "motorcycle");
    run(&mut app, 120);
    invoke(
        &mut app,
        "physics.vehicle_input.set",
        json!({"entity": bike, "forward": 1.0}),
    );
    run(&mut app, 180);
    let s = get(&mut app, bike);
    assert_eq!(s["wheels_in_contact"], 2, "{s}");
    assert!(f(&s["speed"]) > 4.0, "{s}");
    // The up axis of the rotation [x, y, z, w] stays near world up.
    let q: Vec<f64> = s["rotation"].as_array().unwrap().iter().map(f).collect();
    let up_y = 1.0 - 2.0 * (q[0] * q[0] + q[2] * q[2]);
    assert!(up_y > 0.98, "tipped: {s}");
}

#[test]
fn a_tank_turns_on_the_spot() {
    let mut app = app();
    let tank = vehicle(&mut app, "tank");
    run(&mut app, 120);
    let start = get(&mut app, tank)["position"].clone();
    invoke(
        &mut app,
        "physics.vehicle_input.set",
        json!({"entity": tank, "right": -1.0}),
    );
    run(&mut app, 180);
    let b = invoke(&mut app, "physics.body.get", json!({"entity": tank}));
    assert!(f(&b["angular_velocity"][1]) > 1.0, "turns left: {b}");
    let p = get(&mut app, tank)["position"].clone();
    let moved = (f(&p[0]) - f(&start[0])).hypot(f(&p[2]) - f(&start[2]));
    assert!(moved < 0.2, "moved {moved} m");
}

#[test]
fn removing_a_vehicle_takes_its_body_and_bad_input_is_rejected() {
    let mut app = app();
    let car = vehicle(&mut app, "car");
    let e = app
        .invoke(
            "physics.vehicle_input.set",
            json!({"entity": car, "forward": 3.0}),
        )
        .unwrap_err()
        .to_string();
    assert!(e.contains("-1..=1"), "{e}");
    let e = app
        .invoke(
            "physics.vehicle.create",
            json!({"kind": "car", "settings": {"wheel_count": 6}}),
        )
        .unwrap_err()
        .to_string();
    assert!(e.contains("wheel_count"), "{e}");
    invoke(&mut app, "physics.vehicle.remove", json!({"entity": car}));
    assert_eq!(invoke(&mut app, "physics.stats", json!({}))["bodies"], 1);
    run(&mut app, 10);
}

const VEHICLE: &str = "luna-physics-module::Vehicle";
const WHEEL: &str = "luna-physics-module::VehicleWheel";
const INPUT: &str = "luna-physics-module::VehicleInput";

fn entity(bits: u64) -> Entity {
    Entity::from_bits(bits).unwrap()
}

fn spawn(app: &mut App, components: Value) -> u64 {
    invoke(app, "ecs.spawn", json!({ "components": components }))["entity"]
        .as_u64()
        .unwrap()
}

fn state(app: &App, v: u64) -> VehicleState {
    *app.world.get::<VehicleState>(entity(v)).unwrap()
}

/// A 1500 kg car chassis built with `ecs.spawn`: a box with its center of mass at its bottom,
/// front wheels steering and driven by differential 1, back wheels with a hand brake.
fn spawned_car(app: &mut App) -> (u64, Vec<u64>) {
    let shape = Arc::new(OffsetCenterOfMassShape::new(
        Arc::new(BoxShape::new(Vec3A::new(0.9, 0.2, 2.0), 0.05)),
        Vec3A::new(0.0, -0.2, 0.0),
    ));
    let shape = spawn_shape(&mut app.world, &(shape as ShapeRef)).to_bits();
    let car = spawn(
        app,
        json!({
            "luna-scene::Transform": {"translation": [0.0, 2.0, 0.0]},
            "luna-physics-module::RigidBody": {"shape": shape, "motion_type": 2, "layer": 1,
                "mass": 1500.0, "friction": 0.2, "linear_damping": 0.05, "angular_damping": 0.05,
                "gravity_factor": 1.0, "allow_sleeping": true, "allowed_dofs": 63,
                "group_filter": 4294967295u64},
            VEHICLE: {"max_pitch_roll_angle": 1.0},
        }),
    );
    let mut wheels = Vec::new();
    for (x, z, side) in [
        (0.9, 1.4, 0),
        (-0.9, 1.4, 1),
        (0.9, -1.4, 0),
        (-0.9, -1.4, 1),
    ] {
        let front = z > 0.0;
        let w = spawn(
            app,
            json!({
                "luna-scene::Transform": {},
                WHEEL: {"position": [x, -0.18, z], "side": side,
                    "differential": if front { 1 } else { 0 },
                    "max_steer_angle": if front { 0.5 } else { 0.0 },
                    "max_hand_brake_torque": if front { 0.0 } else { 4000.0 }},
            }),
        );
        invoke(app, "ecs.attach", json!({"entity": w, "parent": car}));
        wheels.push(w);
    }
    (car, wheels)
}

#[test]
fn a_car_spawned_through_ecs_spawn_with_wheel_children_drives() {
    let mut app = app();
    let (car, wheels) = spawned_car(&mut app);
    run(&mut app, 90);
    let s = state(&app, car);
    assert_eq!(s.status, VehicleState::LIVE, "{s:?}");
    assert_eq!(s.wheels_in_contact, 4, "{s:?}");
    for &w in &wheels {
        let ws = *app.world.get::<WheelState>(entity(w)).unwrap();
        assert!(ws.contact, "{ws:?}");
        // The wheel's local pose hangs below its attachment point on the suspension.
        let t = app.world.get::<Transform>(entity(w)).unwrap();
        assert!(t.translation[1] < -0.3, "{t:?}");
    }
    invoke(
        &mut app,
        "ecs.set",
        json!({"entity": car, "components": {INPUT: {"forward": 1.0}}}),
    );
    run(&mut app, 120);
    let s = state(&app, car);
    assert!(s.speed > 2.0 && s.gear >= 1, "{s:?}");
    let spin = app.world.get::<WheelState>(entity(wheels[0])).unwrap();
    assert!(spin.angular_velocity > 5.0, "{spin:?}");
}

#[test]
fn a_car_that_loses_its_chassis_body_waits_detached_until_the_body_returns() {
    let mut app = app();
    let car = vehicle(&mut app, "car");
    run(&mut app, 30);
    let body = *app.world.get::<RigidBody>(entity(car)).unwrap();
    app.world.remove::<RigidBody>(entity(car));
    run(&mut app, 1);
    assert_eq!(state(&app, car).status, VehicleState::DETACHED);
    assert!(app.world.get::<Vehicle>(entity(car)).is_some(), "kept");
    app.world.insert(entity(car), (body,));
    run(&mut app, 60);
    assert_eq!(state(&app, car).status, VehicleState::LIVE);
    invoke(
        &mut app,
        "physics.vehicle_input.set",
        json!({"entity": car, "forward": 1.0}),
    );
    run(&mut app, 120);
    assert!(state(&app, car).speed > 2.0, "{:?}", state(&app, car));
}

#[test]
fn despawning_a_wheel_remakes_the_car_without_it() {
    let mut app = app();
    let (car, wheels) = spawned_car(&mut app);
    run(&mut app, 60);
    invoke(&mut app, "ecs.despawn", json!({"entity": wheels[3]}));
    run(&mut app, 1);
    assert_eq!(state(&app, car).status, VehicleState::LIVE);
    let left: Vec<u64> = get(&mut app, car)["wheels"]
        .as_array()
        .unwrap()
        .iter()
        .map(|w| w["entity"].as_u64().unwrap())
        .collect();
    assert_eq!(left, wheels[..3]);
}

#[test]
fn a_car_without_wheels_is_invalid() {
    let mut app = app();
    let (car, wheels) = spawned_car(&mut app);
    for w in wheels {
        invoke(&mut app, "ecs.despawn", json!({"entity": w}));
    }
    run(&mut app, 1);
    assert_eq!(state(&app, car).status, VehicleState::INVALID);
}

#[test]
fn a_parked_car_is_not_written_once_asleep() {
    let mut app = app();
    let car = vehicle(&mut app, "car");
    run(&mut app, 600);
    let b = invoke(&mut app, "physics.body.get", json!({"entity": car}));
    assert_eq!(b["active"], false, "{b}");
    let wheel = app
        .world
        .children(entity(car))
        .find(|&c| app.world.get::<WheelState>(c).is_some())
        .unwrap();
    let ids = (
        app.world.component_id::<VehicleState>().unwrap(),
        app.world.component_id::<Transform>().unwrap(),
        app.world.component_id::<WheelState>().unwrap(),
    );
    let ticks = |app: &App| {
        (
            app.world.changed_tick(entity(car), ids.0),
            app.world.changed_tick(wheel, ids.1),
            app.world.changed_tick(wheel, ids.2),
        )
    };
    let before = ticks(&app);
    run(&mut app, 10);
    assert_eq!(ticks(&app), before, "a sleeping car writes nothing");
}
