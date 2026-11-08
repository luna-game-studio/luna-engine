//! `physics.vehicle.*`: a car, a motorcycle and a tank driven through capabilities.

use luna_app::App;
use luna_physics_module::PhysicsModule;
use serde_json::{Value, json};

fn app() -> App {
    let mut app = App::new();
    app.add_module(luna_scene::SceneModule).unwrap();
    app.add_module(PhysicsModule).unwrap();
    invoke(
        &mut app,
        "physics.create_body",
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
        "physics.vehicle.drive",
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
        "physics.vehicle.drive",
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
        "physics.vehicle.drive",
        json!({"entity": car, "forward": 0.5, "right": 1.0}),
    );
    run(&mut app, 180);
    let b = invoke(&mut app, "physics.get_body", json!({"entity": car}));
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
        "physics.vehicle.drive",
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
        "physics.vehicle.drive",
        json!({"entity": tank, "right": -1.0}),
    );
    run(&mut app, 180);
    let b = invoke(&mut app, "physics.get_body", json!({"entity": tank}));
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
            "physics.vehicle.drive",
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
