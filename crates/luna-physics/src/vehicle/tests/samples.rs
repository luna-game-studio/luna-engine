//! The reference vehicle samples as scenarios: a car, a motorcycle, a tank, a car built from
//! six-DOF constraints and many cars at once. Pinned values were printed by a build of the
//! reference implementation running the same scenes.

use super::*;
use crate::body::{MotionQuality, MotionType};
use crate::constraints::{
    MotorSettings, MotorState, SixDofAxis, SixDofConstraint, SixDofConstraintSettings,
};
use crate::shape::{CylinderShapeSettings, ShapeSettings};
use crate::test_util::assert_approx;
use crate::vehicle::{
    MotorcycleController, MotorcycleControllerSettings, TrackedVehicleController,
    TrackedVehicleControllerSettings, VehicleCollisionTesterCastCylinder, WheelSettingsTv,
};

/// A static box floor with its top at y = 0.
fn floor(c: &mut Ctx, half_extent: f32) -> BodyId {
    c.create_shape_body(
        Arc::new(BoxShape::new(
            Vec3A::new(half_extent, 1.0, half_extent),
            0.0,
        )),
        Vec3A::new(0.0, -1.0, 0.0),
        Quat::IDENTITY,
        MotionType::Static,
        MotionQuality::Discrete,
        layers::NON_MOVING,
        Activation::DontActivate,
    )
}

/// Speed along the body's forward axis.
fn forward_speed(c: &mut Ctx, body: BodyId) -> f32 {
    let b = c.body(body);
    b.linear_velocity().dot(b.rotation() * Vec3A::Z)
}

/// The car sample: the reference tests' car with cylinder wheels and ten times the
/// longitudinal tire grip.
fn add_sample_car(c: &mut Ctx) -> (ConstraintId, BodyId) {
    let (id, body) = add_car(c, &CarSettings::default());
    vehicle(c, id).set_vehicle_collision_tester(Arc::new(
        VehicleCollisionTesterCastCylinder::with_layer(layers::MOVING),
    ));
    controller(c, id).set_tire_max_impulse_callback(Arc::new(
        |_, suspension, longitudinal, lateral, _, _, _| {
            (10.0 * longitudinal * suspension, lateral * suspension)
        },
    ));
    (id, body)
}

#[test]
fn car_rests_on_its_suspension_then_accelerates_through_every_gear_to_the_rpm_limit() {
    let mut c = Ctx::default();
    let ground = floor(&mut c, 2000.0);
    let (id, body) = add_sample_car(&mut c);

    c.simulate(2.0);
    // The body's bottom (its center of mass) sits a spring compression below the longest
    // suspension: wheel offset 0.18 + suspension + wheel radius 0.3.
    let y = c.position(body).y;
    assert!(
        y > 0.18 + 0.3 + 0.3 && y < 0.18 + 0.5 + 0.3,
        "rest height {y}"
    );
    assert_approx(y, 0.844650, 1.0e-3);
    assert!(
        vehicle(&mut c, id)
            .wheels()
            .iter()
            .all(|w| w.contact_body_id() == ground)
    );
    assert!(c.velocity(body).length() < 0.01);

    controller(&mut c, id).set_driver_input(1.0, 0.0, 0.0, 0.0);
    c.w.activate_body(body);
    let mut gears = vec![controller(&mut c, id).transmission().current_gear()];
    let mut speed = 0.0;
    for step in 1..=60 * 60 {
        c.simulate_single_step();
        // Settled in top gear; from here the engine runs up to its limit within seconds, so the
        // speed at a fixed later time depends on exactly when it gets there.
        if step == 55 * 60 {
            assert_approx(forward_speed(&mut c, body), 44.7039, 0.05);
        }
        let gear = controller(&mut c, id).transmission().current_gear();
        if gear != *gears.last().unwrap() {
            gears.push(gear);
        }
        let v = forward_speed(&mut c, body);
        assert!(
            v > speed - 0.1,
            "slowed down from {speed} to {v} in gear {gear}"
        );
        speed = v;
    }
    // Shifts up one gear at a time, never down.
    assert_eq!(gears, [0, 1, 2, 3, 4, 5]);
    // A minute in, the engine reaches its 6000 rpm limit in top gear.
    assert_approx(controller(&mut c, id).engine().current_rpm(), 6000.0, 1.0);
    // The sideways drift is chaotic with the tenfold grip: a sideways start velocity of 1e-7 m/s
    // moves it between -27 and 5 m, and the reference builds end at 4.3 m (with fused
    // multiply-adds) and -3.7 m (without). It stays well below 2% of the distance driven.
    let p = c.position(body);
    assert!(
        p.x.abs() < 0.02 * p.z,
        "drifted sideways to {} in {}",
        p.x,
        p.z
    );
}

#[test]
fn car_brakes_to_a_stop_and_falls_asleep() {
    let mut c = Ctx::default();
    floor(&mut c, 500.0);
    let (id, body) = add_sample_car(&mut c);
    c.simulate(1.0);
    controller(&mut c, id).set_driver_input(1.0, 0.0, 0.0, 0.0);
    c.w.activate_body(body);
    c.simulate(5.0);
    let speed = forward_speed(&mut c, body);
    assert_approx(speed, 21.8997, 0.2);

    controller(&mut c, id).set_driver_input(0.0, 0.0, 1.0, 0.0);
    let z = c.position(body).z;
    let mut steps = 0;
    while c.w.is_active(body) {
        c.simulate_single_step();
        steps += 1;
        assert!(steps < 10 * 60, "never stopped");
    }
    // Four 1500 N m brakes on 0.3 m wheels decelerate 1500 kg at most 13.3 m/s².
    let distance = c.position(body).z - z;
    assert!(distance > speed * speed / (2.0 * 4.0 * 1500.0 / 0.3 / 1500.0));
    assert_approx(distance, 19.7726, 0.3);
    assert!((240..=250).contains(&steps), "asleep after {steps} steps");
    assert!(c.velocity(body).length() < 1.0e-3);
}

#[test]
fn car_steering_right_turns_clockwise_around_a_center_on_its_right() {
    let mut c = Ctx::default();
    floor(&mut c, 500.0);
    let (id, body) = add_sample_car(&mut c);
    c.simulate(1.0);
    controller(&mut c, id).set_driver_input(0.3, 1.0, 0.0, 0.0);
    c.w.activate_body(body);
    c.simulate(4.0);
    let b = c.body(body);
    let (v, w) = (b.linear_velocity(), b.angular_velocity());
    // Seen from above, clockwise.
    assert!(w.y < -0.2, "yaw rate {}", w.y);
    assert_approx(w.y, -0.9191, 0.02);
    assert_approx(v.length(), 6.4694, 0.1);
    // Wider than the 4.85 m the 2.8 m wheel base and 30° steering give without tire slip.
    let radius = v.length() / -w.y;
    assert!(radius > 2.8 / 30.0f32.to_radians().tan());
    assert_approx(radius, 7.0391, 0.15);
}

/// The motorcycle sample.
fn add_motorcycle(c: &mut Ctx) -> (ConstraintId, BodyId) {
    let (half_width, half_height, half_length) = (0.2, 0.3, 0.4);
    let shape = Arc::new(OffsetCenterOfMassShape::new(
        Arc::new(BoxShape::new(
            Vec3A::new(half_width, half_height, half_length),
            0.05,
        )),
        Vec3A::new(0.0, -half_height, 0.0),
    ));
    let mut b = BodyCreationSettings::new(
        shape,
        RVec3::new(0.0, 2.0, 0.0),
        Quat::IDENTITY,
        MotionType::Dynamic,
        layers::MOVING,
    );
    b.override_mass_properties = OverrideMassProperties::CalculateInertia;
    b.mass_properties_override.mass = 240.0;
    let body = c.create_body(&b, Activation::Activate);

    let caster = 30.0f32.to_radians();
    let mut front = WheelSettingsWv {
        max_steer_angle: 30.0f32.to_radians(),
        max_brake_torque: 500.0,
        ..Default::default()
    };
    front.base.position = Vec3A::new(0.0, -0.9 * half_height, 0.75);
    front.base.suspension_direction = Vec3A::new(0.0, -1.0, caster.tan()).normalize();
    front.base.steering_axis = -front.base.suspension_direction;
    front.base.suspension_spring.frequency_or_stiffness = 1.5;
    let mut back = WheelSettingsWv {
        max_steer_angle: 0.0,
        max_brake_torque: 250.0,
        ..Default::default()
    };
    back.base.position = Vec3A::new(0.0, -0.9 * half_height, -0.75);
    back.base.suspension_spring.frequency_or_stiffness = 2.0;
    for w in [&mut front, &mut back] {
        w.base.radius = 0.31;
        w.base.width = 0.05;
        w.base.suspension_min_length = 0.3;
        w.base.suspension_max_length = 0.5;
    }

    let mut controller = MotorcycleControllerSettings::default();
    let wheeled = &mut controller.wheeled;
    wheeled.engine.max_torque = 150.0;
    wheeled.engine.min_rpm = 1000.0;
    wheeled.engine.max_rpm = 10000.0;
    wheeled.transmission.shift_down_rpm = 2000.0;
    wheeled.transmission.shift_up_rpm = 8000.0;
    wheeled.transmission.gear_ratios = vec![2.27, 1.63, 1.3, 1.09, 0.96, 0.88];
    wheeled.transmission.reverse_gear_ratios = vec![-4.0];
    wheeled.transmission.clutch_strength = 2.0;
    // Only the back wheel is driven.
    wheeled.differentials = vec![VehicleDifferentialSettings {
        left_wheel: None,
        right_wheel: Some(1),
        differential_ratio: 1.93 * 40.0 / 16.0,
        ..Default::default()
    }];
    let mut settings = VehicleConstraintSettings {
        max_pitch_roll_angle: 60.0f32.to_radians(),
        wheels: vec![front.into(), back.into()],
        controller: Arc::new(controller),
        ..Default::default()
    };
    settings.common.draw_constraint_size = 0.1;
    let mut v = VehicleConstraint::new(c.body(body), &settings);
    v.set_vehicle_collision_tester(Arc::new(VehicleCollisionTesterCastCylinder::new(
        layers::MOVING,
        1.0,
    )));
    let (id, _) = c.w.add_vehicle_constraint(v);
    (id, body)
}

fn motorcycle(c: &mut Ctx, id: ConstraintId) -> &mut MotorcycleController {
    vehicle(c, id).controller_as_mut().unwrap()
}

#[test]
fn motorcycle_stays_upright_and_leans_into_a_turn() {
    let mut c = Ctx::default();
    floor(&mut c, 500.0);
    let (id, body) = add_motorcycle(&mut c);
    let up = |c: &mut Ctx| c.body(body).rotation() * Vec3A::Y;

    c.simulate(2.0);
    assert!(up(&mut c).y > 0.99, "not upright at rest: {}", up(&mut c));

    motorcycle(&mut c, id).set_driver_input(1.0, 0.0, 0.0, 0.0);
    c.w.activate_body(body);
    c.simulate(3.0);
    assert!(
        up(&mut c).y > 0.99,
        "not upright driving straight: {}",
        up(&mut c)
    );
    assert_approx(forward_speed(&mut c, body), 7.2700, 0.1);

    motorcycle(&mut c, id).set_driver_input(0.5, 1.0, 0.0, 0.0);
    let (mut max_lean, mut min_up) = (0.0f32, 1.0f32);
    for _ in 0..3 * 60 {
        c.simulate_single_step();
        let b = c.body(body);
        let up = b.rotation() * Vec3A::Y;
        // Leaning right tips the up axis toward the horizontal right of the heading.
        let right = (b.rotation() * Vec3A::Z).cross(Vec3A::Y).normalize();
        max_lean = max_lean.max(up.dot(right).asin());
        min_up = min_up.min(up.y);
    }
    assert_approx(c.body(body).angular_velocity().y, -0.4043, 0.02);
    // Into the turn, within the 45° the lean controller allows.
    assert_approx(max_lean, 0.4263, 0.02);
    assert_approx(min_up, 0.9093, 0.01);
    assert_approx(forward_speed(&mut c, body), 13.3055, 0.2);
}

/// The tank sample, without its turret and barrel.
fn add_tank(c: &mut Ctx) -> (ConstraintId, BodyId) {
    let (half_width, half_height, half_length) = (1.7, 0.5, 3.2);
    let shape = Arc::new(OffsetCenterOfMassShape::new(
        Arc::new(BoxShape::new(
            Vec3A::new(half_width, half_height, half_length),
            0.05,
        )),
        Vec3A::new(0.0, -half_height, 0.0),
    ));
    let mut b = BodyCreationSettings::new(
        shape,
        RVec3::new(0.0, 2.0, 0.0),
        Quat::IDENTITY,
        MotionType::Dynamic,
        layers::MOVING,
    );
    b.override_mass_properties = OverrideMassProperties::CalculateInertia;
    b.mass_properties_override.mass = 4000.0;
    let body = c.create_body(&b, Activation::Activate);

    let wheel_pos = [
        (0.0, 2.95),
        (-0.3, 2.1),
        (-0.3, 1.4),
        (-0.3, 0.7),
        (-0.3, 0.0),
        (-0.3, -0.7),
        (-0.3, -1.4),
        (-0.3, -2.1),
        (0.0, -2.75),
    ];
    let mut controller = TrackedVehicleControllerSettings::default();
    let mut wheels = Vec::new();
    for (t, track) in controller.tracks.iter_mut().enumerate() {
        track.driven_wheel = wheels.len() + wheel_pos.len() - 1;
        track.wheels.clear();
        for (i, &(y, z)) in wheel_pos.iter().enumerate() {
            let mut w = WheelSettingsTv::default();
            w.base.position = Vec3A::new(if t == 0 { half_width } else { -half_width }, y, z);
            w.base.radius = 0.3;
            w.base.width = 0.1;
            w.base.suspension_min_length = 0.3;
            w.base.suspension_max_length = if i == 0 || i == wheel_pos.len() - 1 {
                0.3
            } else {
                0.5
            };
            w.base.suspension_spring.frequency_or_stiffness = 1.0;
            track.wheels.push(wheels.len());
            wheels.push(w.into());
        }
    }
    let mut settings = VehicleConstraintSettings {
        max_pitch_roll_angle: 60.0f32.to_radians(),
        wheels,
        controller: Arc::new(controller),
        ..Default::default()
    };
    settings.common.draw_constraint_size = 0.1;
    let mut v = VehicleConstraint::new(c.body(body), &settings);
    v.set_vehicle_collision_tester(Arc::new(VehicleCollisionTesterRay::with_layer(
        layers::MOVING,
    )));
    let (id, _) = c.w.add_vehicle_constraint(v);
    (id, body)
}

#[test]
fn tank_turns_on_the_spot_with_its_tracks_running_opposite_ways() {
    let mut c = Ctx::default();
    floor(&mut c, 500.0);
    let (id, body) = add_tank(&mut c);
    c.simulate(2.0);
    let start = c.position(body);

    // Left track backwards, right track forwards.
    vehicle(&mut c, id)
        .controller_as_mut::<TrackedVehicleController>()
        .unwrap()
        .set_driver_input(1.0, -1.0, 1.0, 0.0);
    c.w.activate_body(body);
    c.simulate(3.0);
    let b = c.body(body);
    // Seen from above, counterclockwise, in place.
    assert_approx(b.angular_velocity().y, 3.1362, 0.03);
    let moved = (c.position(body) - start).with_y(0.0).length();
    assert!(moved < 0.05, "moved {moved} m");
    let tracks = vehicle(&mut c, id)
        .controller_as::<TrackedVehicleController>()
        .unwrap()
        .tracks();
    assert_approx(tracks[0].angular_velocity, -24.6990, 0.1);
    assert_approx(tracks[1].angular_velocity, 24.6990, 0.1);

    // Both tracks forward drives it straight ahead.
    vehicle(&mut c, id)
        .controller_as_mut::<TrackedVehicleController>()
        .unwrap()
        .set_driver_input(1.0, 1.0, 1.0, 0.0);
    c.simulate(3.0);
    assert_approx(forward_speed(&mut c, body), 10.3002, 0.1);
}

#[test]
fn car_from_six_dof_constraints_drives_and_steers() {
    const MAX_STEER: f32 = 30.0 * std::f32::consts::PI / 180.0;
    let mut c = Ctx::default();
    floor(&mut c, 500.0);
    let (half_width, half_height, half_length) = (0.9, 0.2, 2.0);
    let (half_wheel_height, half_wheel_width, half_travel) = (0.3, 0.05, 0.5);
    let position = Vec3A::new(0.0, 2.0, 0.0);
    let dynamic = |c: &mut Ctx, shape, position, rotation| {
        let s = BodyCreationSettings::new(
            shape,
            crate::math::to_rvec3(position),
            rotation,
            MotionType::Dynamic,
            layers::MOVING,
        );
        c.create_body(&s, Activation::Activate)
    };
    let car = dynamic(
        &mut c,
        Arc::new(BoxShape::new(
            Vec3A::new(half_width, half_height, half_length),
            0.05,
        )),
        position,
        Quat::IDENTITY,
    );
    let wheel_shape = CylinderShapeSettings {
        density: 1.0e4,
        ..CylinderShapeSettings::new(half_wheel_width, half_wheel_height)
    }
    .create()
    .unwrap();
    let z = half_length - 2.0 * half_wheel_height;
    // Left front, right front, left rear, right rear.
    let wheel_offsets = [
        (-half_width, z),
        (half_width, z),
        (-half_width, -z),
        (half_width, -z),
    ];
    let mut bodies = vec![car];
    let mut wheels = Vec::new();
    for (i, &(x, z)) in wheel_offsets.iter().enumerate() {
        let (front, left) = (i < 2, i % 2 == 0);
        let p1 = position + Vec3A::new(x, -half_height, z);
        let p2 = p1 - Vec3A::new(0.0, half_travel, 0.0);
        let wheel = dynamic(
            &mut c,
            wheel_shape.clone(),
            p2,
            Quat::from_rotation_z(0.5 * std::f32::consts::PI),
        );
        c.body_mut(wheel).set_friction(1.0);
        bodies.push(wheel);

        let mut s = SixDofConstraintSettings {
            position1: crate::math::to_rvec3(p1),
            position2: crate::math::to_rvec3(p2),
            axis_x1: if left { -Vec3A::X } else { Vec3A::X },
            axis_y1: Vec3A::Y,
            ..Default::default()
        };
        s.axis_x2 = s.axis_x1;
        s.axis_y2 = s.axis_y1;
        s.make_fixed_axis(SixDofAxis::TranslationX);
        s.set_limited_axis(SixDofAxis::TranslationY, -half_travel, half_travel);
        s.make_fixed_axis(SixDofAxis::TranslationZ);
        s.motor_settings[SixDofAxis::TranslationY as usize] =
            MotorSettings::new(2.0, 1.0, 1.0e5, 0.0);
        if front {
            s.set_limited_axis(SixDofAxis::RotationY, -MAX_STEER, MAX_STEER);
        } else {
            s.make_fixed_axis(SixDofAxis::RotationY);
        }
        s.make_fixed_axis(SixDofAxis::RotationZ);
        s.make_free_axis(SixDofAxis::RotationX);
        s.motor_settings[SixDofAxis::RotationX as usize] = MotorSettings::new(2.0, 1.0, 0.0, 0.5e4);
        if front {
            s.motor_settings[SixDofAxis::RotationY as usize] =
                MotorSettings::new(10.0, 1.0, 0.0, 1.0e6);
            s.motor_settings[SixDofAxis::RotationZ as usize] =
                MotorSettings::new(10.0, 1.0, 0.0, 1.0e6);
        }
        let id = c.w.create_constraint(&s, car, wheel).unwrap();
        let joint = c.w.constraint_as_mut::<SixDofConstraint>(id).unwrap();
        joint.set_target_position_cs(Vec3A::new(0.0, -half_travel, 0.0));
        joint.set_motor_state(SixDofAxis::TranslationY, MotorState::Position);
        if front {
            joint.set_target_orientation_cs(Quat::IDENTITY);
            joint.set_motor_state(SixDofAxis::RotationY, MotorState::Position);
            joint.set_motor_state(SixDofAxis::RotationZ, MotorState::Position);
        }
        wheels.push(id);
    }
    // The car and its wheels share a sub group, which never collides with itself.
    let group = crate::layers::CollisionGroup {
        group_filter: Some(Arc::new(crate::layers::GroupFilterTable::new(0))),
        group_id: 1,
        sub_group_id: 0,
    };
    for &b in &bodies {
        c.body_mut(b).set_collision_group(group.clone());
    }

    // Front wheel drive at full speed, steering `steer` (positive is left).
    let drive = |c: &mut Ctx, steer: f32| {
        let speed = 10.0 * std::f32::consts::PI;
        for (i, &id) in wheels.iter().take(2).enumerate() {
            let joint = c.w.constraint_as_mut::<SixDofConstraint>(id).unwrap();
            joint.set_target_orientation_cs(Quat::from_rotation_y(steer));
            joint.set_target_angular_velocity_cs(Vec3A::new(
                if i % 2 == 0 { -speed } else { speed },
                0.0,
                0.0,
            ));
            joint.set_motor_state(SixDofAxis::RotationX, MotorState::Velocity);
        }
        c.w.activate_body(car);
    };

    c.simulate(1.0);
    drive(&mut c, 0.0);
    c.simulate(3.0);
    assert_approx(forward_speed(&mut c, car), 5.0530, 0.1);
    assert_approx(c.position(car).z, 7.6462, 0.15);
    assert_approx(c.position(car).x, 0.3547, 0.1);

    drive(&mut c, MAX_STEER);
    c.simulate(2.0);
    let b = c.body(car);
    assert_approx(b.angular_velocity().y, 0.5371, 0.02);
    assert_approx((b.rotation() * Vec3A::Y).y, 0.9912, 0.005);
}

#[test]
fn many_cars_drive_in_a_walled_arena_without_tipping_over() {
    let mut c = Ctx::default();
    let ground = floor(&mut c, 50.0);
    let wall = |c: &mut Ctx, half: Vec3A, at: Vec3A| {
        c.create_shape_body(
            Arc::new(BoxShape::new(half, 0.05)),
            at,
            Quat::IDENTITY,
            MotionType::Static,
            MotionQuality::Discrete,
            layers::NON_MOVING,
            Activation::DontActivate,
        )
    };
    wall(
        &mut c,
        Vec3A::new(50.0, 5.0, 0.5),
        Vec3A::new(0.0, 0.0, -50.0),
    );
    wall(
        &mut c,
        Vec3A::new(50.0, 5.0, 0.5),
        Vec3A::new(0.0, 0.0, 50.0),
    );
    wall(
        &mut c,
        Vec3A::new(0.5, 5.0, 50.0),
        Vec3A::new(-50.0, 0.0, 0.0),
    );
    wall(
        &mut c,
        Vec3A::new(0.5, 5.0, 50.0),
        Vec3A::new(50.0, 0.0, 0.0),
    );

    let s = CarSettings {
        anti_rollbar: false,
        ..Default::default()
    };
    let mut settings = car_settings(&s);
    settings.common.draw_constraint_size = 0.0;
    let shape = Arc::new(BoxShape::new(
        Vec3A::new(
            s.half_vehicle_width,
            s.half_vehicle_height,
            s.half_vehicle_length,
        ),
        0.05,
    ));
    let mut cars = Vec::new();
    for x in 0..15 {
        for y in 0..15 {
            let mut b = BodyCreationSettings::new(
                shape.clone(),
                crate::math::to_rvec3(Vec3A::new(
                    -28.0 + x as f32 * 4.0,
                    2.0,
                    -35.0 + y as f32 * 5.0,
                )),
                Quat::IDENTITY,
                MotionType::Dynamic,
                layers::MOVING,
            );
            b.override_mass_properties = OverrideMassProperties::CalculateInertia;
            b.mass_properties_override.mass = 1500.0;
            let body = c.create_body(&b, Activation::Activate);
            let mut v = VehicleConstraint::new(c.body(body), &settings);
            v.set_num_steps_between_collision_test_active(2);
            v.set_num_steps_between_collision_test_inactive(0);
            v.set_vehicle_collision_tester(Arc::new(VehicleCollisionTesterRay::with_layer(
                layers::MOVING,
            )));
            let (id, _) = c.w.add_vehicle_constraint(v);
            cars.push((id, body));
        }
    }

    c.simulate(1.0);
    for &(id, body) in &cars {
        assert!(
            vehicle(&mut c, id)
                .wheels()
                .iter()
                .all(|w| w.contact_body_id() == ground)
        );
        let y = c.position(body).y;
        assert!(y > 0.5 && y < 1.2, "rest height {y}");
    }
    for &(id, body) in &cars {
        controller(&mut c, id).set_driver_input(1.0, 1.0, 0.0, 0.0);
        c.w.activate_body(body);
    }
    c.simulate(3.0);
    for &(_, body) in &cars {
        let b = c.body(body);
        assert!((b.rotation() * Vec3A::Y).y > 0.5, "tipped over");
        let p = c.position(body);
        assert!(
            p.x.abs() < 50.0 && p.z.abs() < 50.0 && p.y > 0.0,
            "left the arena: {p}"
        );
    }
    // Without input they come to rest and stop testing for collisions.
    for &(id, _) in &cars {
        controller(&mut c, id).set_driver_input(0.0, 0.0, 1.0, 1.0);
    }
    c.simulate(10.0);
    let asleep = cars
        .iter()
        .filter(|&&(_, body)| !c.w.is_active(body))
        .count();
    assert!(asleep > cars.len() / 2, "{asleep} of {} asleep", cars.len());
}
