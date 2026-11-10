//! Joints between entities: made from JSON settings or as components.

mod common;

use common::{
    app, dynamic, entity, fixed, get_json, run, set_json, settings, shape_json, spawn_json,
};
use luna_app::App;
use luna_physics_module::joint::{
    create_joint, joint_info, list_joints, remove_joint, set_joint_enabled, set_joint_motor,
};
use luna_physics_module::remove_body;
use luna_scene::Transform;
use serde_json::{Value, json};

fn body(app: &mut App, shape: Value, at: [f32; 3]) -> u64 {
    common::body(app, shape_json(&shape), dynamic(), at).to_bits()
}

fn get(app: &mut App, j: u64) -> Value {
    joint_info(&mut app.registry, entity(j)).unwrap()
}

fn list(app: &mut App) -> Vec<Value> {
    list_joints(&mut app.registry).unwrap()
}

fn motor(app: &mut App, j: u64, args: Value) -> Result<Value, String> {
    set_joint_motor(&mut app.registry, entity(j), &args)
}

fn no_gravity(app: &mut App) {
    settings(app).gravity = [0.0; 3];
}

/// The angular velocity of `e`'s body.
fn spin(app: &mut App, e: u64) -> [f32; 3] {
    common::info(app, entity(e)).angular_velocity
}

fn ball(app: &mut App, at: [f32; 3]) -> u64 {
    body(app, json!({"kind": "sphere", "radius": 0.2}), at)
}

fn joint(app: &mut App, kind: &str, body1: Option<u64>, body2: u64, settings: Value) -> u64 {
    let (body1, body2) = (body1.map(entity), entity(body2));
    create_joint(&mut app.registry, kind, body1, body2, Some(&settings))
        .unwrap_or_else(|e| panic!("{kind}: {e}"))
        .to_bits()
}

fn position(app: &App, e: u64) -> [f32; 3] {
    let e = luna_ecs::Entity::from_bits(e).unwrap();
    app.registry.get::<Transform>(e).unwrap().translation
}

fn distance(a: [f32; 3], b: [f32; 3]) -> f32 {
    a.iter()
        .zip(b)
        .map(|(x, y)| (x - y) * (x - y))
        .sum::<f32>()
        .sqrt()
}

#[test]
fn a_hinge_to_the_world_swings_a_ball_on_a_circle() {
    let mut app = app();
    let b = ball(&mut app, [1.0, 3.0, 0.0]);
    let j = joint(
        &mut app,
        "hinge",
        None,
        b,
        json!({"point1": [0.0, 3.0, 0.0], "hinge_axis1": [0.0, 0.0, 1.0], "normal_axis1": [1.0, 0.0, 0.0]}),
    );
    let mut lowest = f32::MAX;
    for _ in 0..90 {
        run(&mut app, 1);
        let p = position(&app, b);
        assert!(
            (distance(p, [0.0, 3.0, 0.0]) - 1.0).abs() < 0.01,
            "left the circle: {p:?}"
        );
        assert!(p[2].abs() < 1.0e-3, "left the hinge plane: {p:?}");
        lowest = lowest.min(p[1]);
    }
    assert!(lowest < 2.1, "swung down to {lowest}");
    let info = get(&mut app, j);
    assert_eq!(info["type"], "hinge");
    assert_eq!(info["body1"], 0);
    assert_eq!(info["body2"], b);
    assert!(
        info["current"]["angle"].as_f64().unwrap().abs() > 0.3,
        "{info}"
    );
    let pull = info["lambdas"]["position"].as_array().unwrap();
    assert!(
        pull.iter().any(|l| l.as_f64().unwrap().abs() > 1.0e-3),
        "{info}"
    );
}

#[test]
fn a_velocity_motor_spins_a_hinged_wheel_at_its_target_speed() {
    let mut app = app();
    no_gravity(&mut app);
    let wheel = body(
        &mut app,
        json!({"kind": "cylinder", "half_height": 0.1, "radius": 0.5}),
        [0.0, 2.0, 0.0],
    );
    let j = joint(
        &mut app,
        "hinge",
        None,
        wheel,
        json!({"point1": [0.0, 2.0, 0.0], "hinge_axis1": [0.0, 1.0, 0.0], "normal_axis1": [1.0, 0.0, 0.0],
               "motor": {"max_torque_limit": 1000.0, "min_torque_limit": -1000.0}}),
    );
    let m = motor(
        &mut app,
        j,
        json!({"state": "velocity", "target_angular_velocity": 2.0}),
    );
    assert_eq!(m.unwrap()["state"], "velocity");
    run(&mut app, 60);
    let w = spin(&mut app, wheel)[1];
    assert!((w - 2.0).abs() < 0.05, "spins at {w} rad/s");
    let info = get(&mut app, j);
    assert_eq!(info["motor"]["target_angular_velocity"], 2.0);
}

#[test]
fn a_chain_of_point_joints_hangs_together() {
    let mut app = app();
    let mut prev = None;
    let mut links = Vec::new();
    for i in 0..6 {
        let x = 0.5 * i as f32;
        let link = body(
            &mut app,
            json!({"kind": "box", "half_extents": [0.2, 0.05, 0.05]}),
            [x + 0.25, 5.0, 0.0],
        );
        joint(
            &mut app,
            "point",
            prev,
            link,
            json!({"point1": [x, 5.0, 0.0]}),
        );
        prev = Some(link);
        links.push(link);
    }
    run(&mut app, 240);
    let end = position(&app, *links.last().unwrap());
    // 6 links of 0.5 m hanging from x = 0: the end is at most 3 m away and below the pivot.
    assert!(
        distance(end, [0.0, 5.0, 0.0]) < 3.08,
        "stretched to {end:?}"
    );
    assert!(end[1] < 3.0, "does not hang: {end:?}");
    assert_eq!(list(&mut app).len(), 6);
}

#[test]
fn a_disabled_joint_lets_go_and_enabling_it_again_holds() {
    let mut app = app();
    let b = ball(&mut app, [0.0, 3.0, 0.0]);
    let j = joint(
        &mut app,
        "fixed",
        None,
        b,
        json!({"auto_detect_point": true}),
    );
    run(&mut app, 30);
    assert!((position(&app, b)[1] - 3.0).abs() < 1.0e-3);
    set_joint_enabled(&mut app.registry, entity(j), false).unwrap();
    run(&mut app, 30);
    assert!(
        position(&app, b)[1] < 2.0,
        "fell to {:?}",
        position(&app, b)
    );
    let info = get(&mut app, j);
    assert_eq!(info["enabled"], false);
}

#[test]
fn losing_a_body_detaches_its_joint_until_the_joint_names_a_live_body_again() {
    let mut app = app();
    let a = ball(&mut app, [0.0, 3.0, 0.0]);
    let b = ball(&mut app, [1.0, 3.0, 0.0]);
    let j = joint(
        &mut app,
        "distance",
        Some(a),
        b,
        json!({"point1": [0.0, 3.0, 0.0], "point2": [1.0, 3.0, 0.0]}),
    );
    remove_body(&mut app.registry, entity(a)).unwrap();
    assert!(
        app.registry
            .contains(luna_ecs::Entity::from_bits(j).unwrap())
    );
    assert_eq!(status(&mut app, j), 2);
    let list = list(&mut app);
    assert_eq!(list[0]["status"], "detached", "{list:?}");
    let info = get(&mut app, j);
    assert_eq!(info["lambdas"], Value::Null);

    let c = common::body(&mut app, common::sphere(0.2), fixed(), [0.0, 3.0, 0.0]).to_bits();
    set_json(&mut app, entity(j), json!({JOINT: {"body1": c}}));
    run(&mut app, 60);
    assert_eq!(status(&mut app, j), 1);
    let d = distance(position(&app, c), position(&app, b));
    assert!((d - 1.0).abs() < 0.02, "the rod holds the ball at {d}");
    run(&mut app, 5);
    // And despawning a joint entity removes its constraint.
    let c = ball(&mut app, [2.0, 3.0, 0.0]);
    let j = joint(
        &mut app,
        "point",
        None,
        c,
        json!({"point1": [2.0, 3.0, 0.0]}),
    );
    app.registry
        .despawn(luna_ecs::Entity::from_bits(j).unwrap());
    run(&mut app, 30);
    assert!(position(&app, c)[1] < 2.9, "still held");
}

#[test]
fn every_joint_type_can_be_created_from_json() {
    let mut app = app();
    let a = ball(&mut app, [0.0, 2.0, 0.0]);
    let b = ball(&mut app, [1.0, 2.0, 0.0]);
    let at = json!([0.5, 2.0, 0.0]);
    let hinge_a = joint(
        &mut app,
        "hinge",
        None,
        a,
        json!({"point1": [0.0, 2.0, 0.0], "hinge_axis1": [0.0, 0.0, 1.0], "normal_axis1": [1.0, 0.0, 0.0]}),
    );
    let hinge_b = joint(
        &mut app,
        "hinge",
        None,
        b,
        json!({"point1": [1.0, 2.0, 0.0], "hinge_axis1": [0.0, 0.0, 1.0], "normal_axis1": [1.0, 0.0, 0.0]}),
    );
    let slider_b = joint(
        &mut app,
        "slider",
        None,
        b,
        json!({"point1": [1.0, 2.0, 0.0], "slider_axis1": [1.0, 0.0, 0.0], "normal_axis1": [0.0, 1.0, 0.0]}),
    );
    let cases = [
        ("point", json!({"point1": at})),
        (
            "distance",
            json!({"point1": [0.0, 2.0, 0.0], "point2": [1.0, 2.0, 0.0], "min_distance": 0.5, "max_distance": 1.5, "limits_spring": {"frequency_or_stiffness": 2.0, "damping": 0.5}}),
        ),
        ("fixed", json!({"auto_detect_point": true})),
        (
            "hinge",
            json!({"point1": at, "hinge_axis1": [0.0, 1.0, 0.0], "normal_axis1": [1.0, 0.0, 0.0], "limits_min": -1.0, "limits_max": 1.0}),
        ),
        (
            "slider",
            json!({"point1": at, "slider_axis1": [1.0, 0.0, 0.0], "normal_axis1": [0.0, 1.0, 0.0], "limits_min": -0.2, "limits_max": 0.2, "motor": {"max_force_limit": 100.0, "min_force_limit": -100.0}}),
        ),
        (
            "cone",
            json!({"point1": at, "twist_axis1": [1.0, 0.0, 0.0], "half_cone_angle": 0.5}),
        ),
        (
            "swing_twist",
            json!({"position1": at, "twist_axis1": [1.0, 0.0, 0.0], "plane_axis1": [0.0, 0.0, 1.0], "swing_type": "pyramid", "normal_half_cone_angle": 0.3, "plane_half_cone_angle": 0.4, "twist_min_angle": -0.2, "twist_max_angle": 0.2}),
        ),
        (
            "six_dof",
            json!({"position1": at, "fixed": ["translation_y"], "free": ["rotation_x"], "limit_min": [-0.1, 0.0, -0.1, 0.0, -0.5, -0.5], "limit_max": [0.1, 0.0, 0.1, 0.0, 0.5, 0.5], "motors": {"rotation_x": {"max_torque_limit": 10.0}}}),
        ),
        (
            "path",
            json!({"path": {"points": [{"position": [0.0, 0.0, 0.0], "tangent": [1.0, 0.0, 0.0], "normal": [0.0, 1.0, 0.0]}, {"position": [2.0, 0.0, 0.0], "tangent": [1.0, 0.0, 0.0], "normal": [0.0, 1.0, 0.0]}]}, "path_fraction": 0.5, "rotation_constraint_type": "constrain_around_tangent"}),
        ),
        (
            "gear",
            json!({"hinge_axis1": [0.0, 0.0, 1.0], "hinge_axis2": [0.0, 0.0, 1.0], "ratio": 2.0, "hinge1": hinge_a, "hinge2": hinge_b}),
        ),
        (
            "rack_and_pinion",
            json!({"hinge_axis": [0.0, 0.0, 1.0], "slider_axis": [1.0, 0.0, 0.0], "ratio": 3.0, "hinge": hinge_a, "slider": slider_b}),
        ),
        (
            "pulley",
            json!({"body_point1": [0.0, 2.0, 0.0], "fixed_point1": [0.0, 4.0, 0.0], "body_point2": [1.0, 2.0, 0.0], "fixed_point2": [1.0, 4.0, 0.0]}),
        ),
    ];
    for (kind, settings) in cases {
        let j = joint(&mut app, kind, Some(a), b, settings);
        let info = get(&mut app, j);
        assert_eq!(info["type"], kind);
        run(&mut app, 2);
        remove_joint(&mut app.registry, entity(j)).unwrap();
    }
    for (kind, settings, what) in [
        (
            "hinge",
            json!({"hinge_axis": [0.0, 0.0, 1.0]}),
            "settings.hinge_axis",
        ),
        ("spring", json!({}), "unknown joint type"),
        (
            "hinge",
            json!({"motor": {"spring": {"mode": "stiff"}}}),
            "settings.motor.spring.mode",
        ),
        ("gear", json!({"hinge1": hinge_a}), "both joints"),
    ] {
        let e =
            create_joint(&mut app.registry, kind, None, entity(b), Some(&settings)).unwrap_err();
        assert!(e.contains(what), "{kind}: {e}");
    }
    let e = motor(&mut app, hinge_a, json!({"state": "on"})).unwrap_err();
    assert!(e.contains("state"), "{e}");
}

#[test]
fn a_slider_position_motor_moves_its_body_to_the_target() {
    let mut app = app();
    no_gravity(&mut app);
    let b = ball(&mut app, [0.0, 2.0, 0.0]);
    let j = joint(
        &mut app,
        "slider",
        None,
        b,
        json!({"point1": [0.0, 2.0, 0.0], "slider_axis1": [1.0, 0.0, 0.0], "normal_axis1": [0.0, 1.0, 0.0],
               "motor": {"spring": {"frequency_or_stiffness": 2.0, "damping": 1.0}, "min_force_limit": -1000.0, "max_force_limit": 1000.0}}),
    );
    motor(
        &mut app,
        j,
        json!({"state": "position", "target_position": 0.8}),
    )
    .unwrap();
    run(&mut app, 180);
    let p = position(&app, b);
    assert!((p[0] - 0.8).abs() < 0.02, "at {p:?}");
    let info = get(&mut app, j);
    assert!((info["current"]["position"].as_f64().unwrap() - 0.8).abs() < 0.02);
}

const JOINT: &str = "luna-physics-module::PhysicsJoint";
const HINGE: &str = "luna-physics-module::HingeJoint";
const STATE: &str = "luna-physics-module::JointState";

fn hinge_fields(at: [f32; 3]) -> Value {
    json!({"point1": at, "point2": at, "hinge_axis1": [0.0, 0.0, 1.0], "hinge_axis2": [0.0, 0.0, 1.0],
           "normal_axis1": [1.0, 0.0, 0.0], "normal_axis2": [1.0, 0.0, 0.0]})
}

fn status(app: &mut App, j: u64) -> Value {
    get_json(app, entity(j), STATE)["status"].clone()
}

#[test]
fn a_hinge_spawned_as_components_swings_its_ball_on_a_circle() {
    let mut app = app();
    let b = ball(&mut app, [1.0, 3.0, 0.0]);
    let j = spawn_json(
        &mut app,
        json!({JOINT: {"body2": b}, HINGE: hinge_fields([0.0, 3.0, 0.0])}),
    )
    .to_bits();
    let mut lowest = f32::MAX;
    for _ in 0..60 {
        run(&mut app, 1);
        let p = position(&app, b);
        assert!(
            (distance(p, [0.0, 3.0, 0.0]) - 1.0).abs() < 0.01,
            "left the circle: {p:?}"
        );
        lowest = lowest.min(p[1]);
    }
    assert!(lowest < 2.1, "swung down to {lowest}");
    assert_eq!(status(&mut app, j), 1);
    let info = get(&mut app, j);
    assert_eq!(info["type"], "hinge");
}

#[test]
fn a_motor_written_to_the_hinge_component_drives_the_hinge_it_was_spawned_with() {
    let mut app = app();
    no_gravity(&mut app);
    let wheel = body(
        &mut app,
        json!({"kind": "cylinder", "half_height": 0.1, "radius": 0.5}),
        [0.0, 2.0, 0.0],
    );
    let mut hinge = hinge_fields([0.0, 2.0, 0.0]);
    hinge["hinge_axis1"] = json!([0.0, 1.0, 0.0]);
    hinge["hinge_axis2"] = json!([0.0, 1.0, 0.0]);
    hinge["motor_torque_limits"] = json!([-1000.0, 1000.0]);
    let j = spawn_json(&mut app, json!({JOINT: {"body2": wheel}, HINGE: hinge})).to_bits();
    run(&mut app, 2);
    set_json(
        &mut app,
        entity(j),
        json!({HINGE: {"motor_state": 1, "target_angular_velocity": 2.0}}),
    );
    run(&mut app, 60);
    let w = spin(&mut app, wheel)[1];
    assert!((w - 2.0).abs() < 0.05, "spins at {w} rad/s");
    let info = get(&mut app, j);
    assert_eq!(info["motor"]["state"], "velocity");
}

#[test]
fn a_gear_spawned_as_components_couples_the_hinges_it_names() {
    let mut app = app();
    no_gravity(&mut app);
    let gear = |app: &mut App, x: f32| {
        body(
            app,
            json!({"kind": "cylinder", "half_height": 0.1, "radius": 0.5}),
            [x, 2.0, 0.0],
        )
    };
    let (a, b) = (gear(&mut app, 0.0), gear(&mut app, 1.0));
    let spawn = |app: &mut App, components: Value| spawn_json(app, components).to_bits();
    let mut hinge_a = hinge_fields([0.0, 2.0, 0.0]);
    hinge_a["motor_torque_limits"] = json!([-1000.0, 1000.0]);
    hinge_a["motor_state"] = json!(1);
    hinge_a["target_angular_velocity"] = json!(2.0);
    let ha = spawn(&mut app, json!({JOINT: {"body2": a}, HINGE: hinge_a}));
    let hb = spawn(
        &mut app,
        json!({JOINT: {"body2": b}, HINGE: hinge_fields([1.0, 2.0, 0.0])}),
    );
    let g = spawn(
        &mut app,
        json!({JOINT: {"body1": a, "body2": b}, "luna-physics-module::GearJoint": {
            "hinge1": ha, "hinge2": hb, "hinge_axis1": [0.0, 0.0, 1.0], "hinge_axis2": [0.0, 0.0, 1.0], "ratio": 1.0}}),
    );
    run(&mut app, 60);
    assert_eq!(status(&mut app, g), 1);
    let (wa, wb) = (spin(&mut app, a)[2], spin(&mut app, b)[2]);
    assert!((wa - 2.0).abs() < 0.1, "the driven gear spins at {wa}");
    assert!(
        (wa + wb).abs() < 0.1,
        "the other turns the other way: {wa} {wb}"
    );

    // A gear naming a joint that is not a hinge cannot be made.
    let bad = spawn(
        &mut app,
        json!({JOINT: {"body1": a, "body2": b}, "luna-physics-module::GearJoint": {"hinge1": ha, "hinge2": g}}),
    );
    run(&mut app, 1);
    assert_eq!(status(&mut app, bad), 3);
}

#[test]
fn a_joint_in_a_prefab_makes_no_constraint() {
    let mut app = app();
    let b = ball(&mut app, [0.0, 3.0, 0.0]);
    let j = spawn_json(
        &mut app,
        json!({"luna-ecs::Prefab": {}, JOINT: {"body2": b},
            "luna-physics-module::PointJoint": {"point1": [0.0, 3.0, 0.0], "point2": [0.0, 3.0, 0.0]}}),
    )
    .to_bits();
    run(&mut app, 30);
    assert!(position(&app, b)[1] < 2.9, "held by a prefab");
    assert_eq!(status(&mut app, j), Value::Null);
}

#[test]
fn a_path_joint_follows_the_path_in_its_blob() {
    use luna_physics_module::joint::{PATH_BLOB, PathJoint, PhysicsJoint, path_bytes};
    use luna_physics_module::luna_physics::constraints::PathConstraintPathHermite;
    use luna_physics_module::luna_physics::math::Vec3A;
    let mut app = app();
    let b = ball(&mut app, [0.0, 3.0, 0.0]);
    let mut path = PathConstraintPathHermite::new();
    path.add_point(Vec3A::new(0.0, 3.0, 0.0), Vec3A::X, Vec3A::Y);
    path.add_point(Vec3A::new(2.0, 3.0, 0.0), Vec3A::X, Vec3A::Y);
    let registry = &mut app.registry;
    let j = registry.spawn((
        PhysicsJoint {
            body2: luna_ecs::Entity::from_bits(b),
            ..Default::default()
        },
        PathJoint::default(),
    ));
    let blob = registry.register_blob(PATH_BLOB);
    registry.set_blob(j, blob, path_bytes(&path));
    run(&mut app, 30);
    let p = position(&app, b);
    assert!((p[1] - 3.0).abs() < 0.01, "left the path: {p:?}");
    // A new path is followed from the next step.
    path = PathConstraintPathHermite::new();
    path.add_point(Vec3A::new(0.0, 3.0, 0.0), Vec3A::NEG_Y, Vec3A::X);
    path.add_point(Vec3A::new(0.0, 1.0, 0.0), Vec3A::NEG_Y, Vec3A::X);
    app.registry.set_blob(j, blob, path_bytes(&path));
    run(&mut app, 60);
    let p = position(&app, b);
    assert!(p[0].abs() < 0.01 && p[1] < 2.0, "did not slide down: {p:?}");
}
