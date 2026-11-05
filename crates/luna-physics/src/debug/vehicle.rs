//! Drawing vehicles: wheels, suspension and controller state.

use super::{CastShadow, Color, DebugRenderer, DrawMode};
use crate::body::Body;
use crate::constraints::Constraint;
use crate::math::{Affine3A, Mat3A, Quat, RVec3, Vec3A, to_rvec3, to_vec3a};
use crate::vehicle::{
    MotorcycleController, TrackedVehicleController, VehicleConstraint, VehicleEngine, Wheel,
    WheeledVehicleController,
};
use crate::world::PhysicsWorld;

/// Draws a vehicle constraint (called by `PhysicsWorld::draw_constraints`): the controller's RPM
/// meter and state text, and per wheel its suspension, basis, wheel and contact.
#[allow(dead_code)]
pub(crate) fn draw_vehicle_constraint(
    r: &mut dyn DebugRenderer,
    vehicle: &VehicleConstraint,
    world: &PhysicsWorld,
) {
    let Some(body) = world.body(vehicle.vehicle_body()) else {
        return;
    };
    if let Some(m) = vehicle.controller_as::<MotorcycleController>() {
        draw_wheeled(r, vehicle, body, m);
        let com = body.center_of_mass_position();
        let up = body.rotation() * vehicle.local_up();
        r.draw_arrow(com, com + to_rvec3(up), Color::YELLOW, 0.1);
        r.draw_arrow(com, com + to_rvec3(m.target_lean()), Color::RED, 0.1);
    } else if let Some(c) = vehicle.controller_as::<WheeledVehicleController>() {
        draw_wheeled(r, vehicle, body, c);
    } else if let Some(c) = vehicle.controller_as::<TrackedVehicleController>() {
        draw_tracked(r, vehicle, body, c);
    }
}

/// Where the RPM meter sits in the world: position, forward and up.
fn rpm_meter_frame(
    vehicle: &VehicleConstraint,
    body: &Body,
    position: Vec3A,
) -> (RVec3, Vec3A, Vec3A) {
    let q = body.rotation();
    (
        body.position() + to_rvec3(q * position),
        q * vehicle.local_forward(),
        q * vehicle.local_up(),
    )
}

/// The needle angle of `rpm` on the meter: from -135 degrees at 0 to 135 degrees at the maximum.
fn rpm_to_angle(engine: &VehicleEngine, rpm: f32) -> f32 {
    (-0.75 + 1.5 * rpm / engine.max_rpm) * crate::math::PI
}

/// The RPM meter: a pie around `forward` from `up`, grey below the minimum RPM, red until
/// shifting down, orange until shifting up and green above, bright up to the current RPM.
#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_rpm(
    r: &mut dyn DebugRenderer,
    engine: &VehicleEngine,
    position: RVec3,
    forward: Vec3A,
    up: Vec3A,
    size: f32,
    shift_down_rpm: f32,
    shift_up_rpm: f32,
) {
    let mut pie = |min: f32, max: f32, color: Color| {
        let (a, b) = (rpm_to_angle(engine, min), rpm_to_angle(engine, max));
        r.draw_pie(
            position,
            size,
            forward,
            up,
            a,
            b,
            color,
            CastShadow::Off,
            DrawMode::Solid,
        );
    };
    let rpm = engine.current_rpm();
    pie(0.0, engine.min_rpm, Color::GREY);
    if rpm < shift_down_rpm {
        pie(engine.min_rpm, rpm, Color::RED);
        pie(rpm, shift_down_rpm, Color::DARK_RED);
    } else {
        pie(engine.min_rpm, shift_down_rpm, Color::RED);
    }
    if rpm > shift_down_rpm && rpm < shift_up_rpm {
        pie(shift_down_rpm, rpm, Color::ORANGE);
        pie(rpm, shift_up_rpm, Color::DARK_ORANGE);
    } else {
        let c = if rpm <= shift_down_rpm {
            Color::DARK_ORANGE
        } else {
            Color::ORANGE
        };
        pie(shift_down_rpm, shift_up_rpm, c);
    }
    if rpm > shift_up_rpm {
        pie(shift_up_rpm, rpm, Color::GREEN);
        pie(rpm, engine.max_rpm, Color::DARK_GREEN);
    } else {
        pie(shift_up_rpm, engine.max_rpm, Color::DARK_GREEN);
    }
}

fn draw_wheeled(
    r: &mut dyn DebugRenderer,
    vehicle: &VehicleConstraint,
    body: &Body,
    c: &WheeledVehicleController,
) {
    let size = vehicle.draw_constraint_size();
    let (meter_position, meter_size) = c.rpm_meter();
    let (pos, fwd, up) = rpm_meter_frame(vehicle, body, meter_position);
    let t = c.transmission();
    let engine = c.engine();
    draw_rpm(
        r,
        engine,
        pos,
        fwd,
        up,
        meter_size,
        t.shift_down_rpm,
        t.shift_up_rpm,
    );
    if t.current_ratio() != 0.0 {
        // The wheels' speed at the clutch, to compare with the engine's.
        let angle = rpm_to_angle(engine, c.wheel_speed_at_clutch(vehicle));
        let needle = Quat::from_axis_angle(fwd.into(), angle) * (up * 1.1 * meter_size);
        r.draw_line(pos, pos + to_rvec3(needle), Color::YELLOW);
    }
    let status = format!(
        "Forward: {:.1}, Right: {:.1}\nBrake: {:.1}, HandBrake: {:.1}\nGear: {}, Clutch: {:.1}\nEngineRPM: {:.0}, V: {:.1} km/h",
        c.forward_input(),
        c.right_input(),
        c.brake_input(),
        c.hand_brake_input(),
        t.current_gear(),
        t.clutch_friction(),
        engine.current_rpm(),
        body.linear_velocity().length() * 3.6
    );
    r.draw_text_3d(body.position(), &status, Color::WHITE, size);
    for w in vehicle.wheels() {
        let wheel_pos = draw_wheel(r, vehicle, body, w);
        if w.has_contact() {
            let text = format!(
                "W: {:.1}, S: {:.2}\nSlipLateral: {:.1}, SlipLong: {:.2}\nFrLateral: {:.1}, FrLong: {:.1}",
                w.angular_velocity(),
                w.suspension_length(),
                w.lateral_slip.to_degrees(),
                w.longitudinal_slip,
                w.combined_lateral_friction,
                w.combined_longitudinal_friction
            );
            r.draw_text_3d(wheel_pos, &text, Color::WHITE, size);
        } else {
            let text = format!("W: {:.1}", w.angular_velocity());
            r.draw_text_3d(wheel_pos, &text, Color::RED, size);
        }
    }
}

fn draw_tracked(
    r: &mut dyn DebugRenderer,
    vehicle: &VehicleConstraint,
    body: &Body,
    c: &TrackedVehicleController,
) {
    let size = vehicle.draw_constraint_size();
    let (meter_position, meter_size) = c.rpm_meter();
    let (pos, fwd, up) = rpm_meter_frame(vehicle, body, meter_position);
    let t = c.transmission();
    let engine = c.engine();
    draw_rpm(
        r,
        engine,
        pos,
        fwd,
        up,
        meter_size,
        t.shift_down_rpm,
        t.shift_up_rpm,
    );
    let status = format!(
        "Forward: {:.1}, LRatio: {:.1}, RRatio: {:.1}, Brake: {:.1}\nGear: {}, Clutch: {:.1}, EngineRPM: {:.0}, V: {:.1} km/h",
        c.forward_input(),
        c.left_ratio(),
        c.right_ratio(),
        c.brake_input(),
        t.current_gear(),
        t.clutch_friction(),
        engine.current_rpm(),
        body.linear_velocity().length() * 3.6
    );
    r.draw_text_3d(body.position(), &status, Color::WHITE, size);
    for track in c.tracks() {
        let w = vehicle.wheel(track.settings().driven_wheel);
        let local = w.settings().position - body.shape().center_of_mass();
        let p = body.center_of_mass_position() + to_rvec3(body.rotation() * local);
        let text = format!("W: {:.1}", track.angular_velocity);
        r.draw_text_3d(p, &text, Color::WHITE, size);
    }
    for w in vehicle.wheels() {
        draw_wheel(r, vehicle, body, w);
        if w.has_contact() {
            let text = format!("S: {:.2}", w.suspension_length());
            r.draw_text_3d(w.contact_position(), &text, Color::WHITE, size);
        }
    }
}

/// A wheel's suspension (red up to its minimum length, green to its maximum), a marker at the
/// wheel, its basis and steering axis, the wheel as a wireframe cylinder and the contact frame.
/// Returns the wheel position.
fn draw_wheel(
    r: &mut dyn DebugRenderer,
    vehicle: &VehicleConstraint,
    body: &Body,
    w: &Wheel,
) -> RVec3 {
    let s = w.settings();
    let body_transform = body.world_transform();
    let ws_position = to_rvec3(body_transform.transform_point3a(s.position));
    let ws_direction = body_transform.matrix3 * s.suspension_direction;
    let at = |length: f32| ws_position + to_rvec3(ws_direction * length);
    let (min_pos, max_pos) = (at(s.suspension_min_length), at(s.suspension_max_length));
    r.draw_line(ws_position, min_pos, Color::RED);
    r.draw_line(min_pos, max_pos, Color::GREEN);
    let length = w.suspension_length();
    let wheel_pos = at(length);
    let bottomed = |out: bool| if out { Color::RED } else { Color::GREEN };
    r.draw_marker(
        wheel_pos,
        bottomed(length < s.suspension_min_length),
        vehicle.draw_constraint_size(),
    );
    let (forward, up, right) = vehicle.wheel_local_basis(w);
    let [forward, up, right, steering] =
        [forward, up, right, s.steering_axis].map(|v| body_transform.matrix3 * v);
    for (axis, color) in [
        (forward, Color::RED),
        (up, Color::GREEN),
        (right, Color::BLUE),
        (steering, Color::YELLOW),
    ] {
        r.draw_line(wheel_pos, wheel_pos + to_rvec3(axis), color);
    }
    // The cylinder's axis (Y) is the axle.
    let wheel_transform = Affine3A::from_mat3_translation(
        (Mat3A::from_cols(up, right, forward) * Mat3A::from_rotation_y(-w.rotation_angle())).into(),
        to_vec3a(wheel_pos).into(),
    );
    r.draw_cylinder(
        &wheel_transform,
        0.5 * s.width,
        s.radius,
        bottomed(length <= s.suspension_min_length),
        CastShadow::Off,
        DrawMode::Wireframe,
    );
    if w.has_contact() {
        let p = w.contact_position();
        r.draw_line(p, p + to_rvec3(w.contact_normal()), Color::YELLOW);
        r.draw_line(p, p + to_rvec3(w.contact_longitudinal()), Color::RED);
        r.draw_line(p, p + to_rvec3(w.contact_lateral()), Color::BLUE);
    }
    wheel_pos
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::debug::{DebugRendererRecorder, DebugRendererSimple, SimpleRenderer};
    use crate::step::tests::Ctx;
    use crate::vehicle::tests::{CarSettings, add_car};

    /// Counts lines and text, and remembers the text.
    #[derive(Default)]
    struct Count {
        lines: Vec<(RVec3, RVec3, Color)>,
        texts: Vec<(RVec3, String)>,
    }

    impl SimpleRenderer for Count {
        fn draw_line(&mut self, from: RVec3, to: RVec3, color: Color) {
            self.lines.push((from, to, color));
        }
        fn draw_text_3d(&mut self, position: RVec3, text: &str, _: Color, _: f32) {
            self.texts.push((position, text.to_owned()));
        }
    }

    #[test]
    fn a_resting_car_draws_its_wheels_at_the_wheel_world_positions() {
        let mut c = Ctx::default();
        c.create_floor();
        let (id, body) = add_car(&mut c, &CarSettings::default());
        c.simulate(1.0);
        let v = c.w.constraint_as::<VehicleConstraint>(id).unwrap();
        let mut rec = DebugRendererRecorder::new(Vec::new());
        draw_vehicle_constraint(&mut rec, v, &c.w);
        let f = rec.current_frame();
        // One text for the car, one per wheel; each wheel is one wireframe cylinder, the RPM
        // meter's pies are solid.
        assert_eq!(f.texts.len(), 5);
        let wheels: Vec<_> = f
            .geometries
            .iter()
            .filter(|g| g.mode == DrawMode::Wireframe)
            .collect();
        assert_eq!(wheels.len(), 4);
        assert!(f.geometries.len() >= 8);
        let b = c.body(body);
        for (i, g) in wheels.iter().enumerate() {
            let expected = v
                .wheel_world_transform(b, i, Vec3A::Y, Vec3A::X)
                .translation;
            let drawn = g.model.translation;
            assert!(
                (drawn - expected).length() < 1e-4,
                "wheel {i}: {drawn} vs {expected}"
            );
        }
        // Resting on the floor, every wheel reports its contact.
        assert!(
            f.texts[1..]
                .iter()
                .all(|t| t.text.starts_with("W: ") && t.text.contains("SlipLateral"))
        );
        assert!(f.texts[0].text.contains("Gear: "));
    }

    #[test]
    fn the_rpm_meter_covers_the_engine_range_in_four_segments_or_more() {
        let mut c = Ctx::default();
        let (id, _) = add_car(&mut c, &CarSettings::default());
        let v = c.w.constraint_as::<VehicleConstraint>(id).unwrap();
        let mut simple = DebugRendererSimple::new(Count::default());
        draw_vehicle_constraint(&mut simple, v, &c.w);
        // Pies are solid triangles that a line-only backend draws as outlines; the meter starts
        // at the RPM meter position one meter above the body origin.
        let b = c.body(
            c.w.constraint_as::<VehicleConstraint>(id)
                .unwrap()
                .vehicle_body(),
        );
        let meter = b.position() + to_rvec3(Vec3A::Y);
        let at_meter = simple
            .backend
            .lines
            .iter()
            .filter(|l| (l.0 - meter).length() < 1e-4)
            .count();
        assert!(at_meter >= 4, "{at_meter}");
        assert_eq!(simple.backend.texts[0].0, b.position());
    }
}
