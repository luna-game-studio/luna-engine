//! Drawing constraints: their anchors and axes, their limits and their reference frames.

use super::{CastShadow, Color, DebugRenderer, DrawMode};
use crate::body::Body;
use crate::constraints::util::swing_twist;
use crate::constraints::{
    ConeConstraint, Constraint, ConstraintId, DistanceConstraint, FixedConstraint, GearConstraint,
    HingeConstraint, MotorState, PathConstraint, PointConstraint, PulleyConstraint,
    RackAndPinionConstraint, SixDofAxis, SixDofConstraint, SliderConstraint, SwingTwistConstraint,
    SwingType,
};
use crate::math::{Affine3A, Quat, RVec3, Vec3A, normalized_perpendicular, to_rvec3, to_vec3a};
use crate::vehicle::VehicleConstraint;
use crate::world::PhysicsWorld;

fn point(m: &Affine3A, local: Vec3A) -> RVec3 {
    to_rvec3(m.transform_point3a(local))
}

fn local(p: RVec3) -> Vec3A {
    to_vec3a(p)
}

/// Body 1 and body 2 of a constraint (the fixed world body for a world constraint).
fn bodies<'w>(world: &'w PhysicsWorld, c: &dyn Constraint) -> Option<(&'w Body, &'w Body)> {
    Some((
        world.body_or_world(c.body1())?,
        world.body_or_world(c.body2())?,
    ))
}

fn is_position_motor(s: MotorState) -> bool {
    s == MotorState::Position
}

fn is_velocity_motor(s: MotorState) -> bool {
    s == MotorState::Velocity
}

impl PhysicsWorld {
    /// Draws every constraint: anchors, axes, motor targets and current state.
    pub fn draw_constraints(&self, r: &mut dyn DebugRenderer) {
        for (_, c) in self.constraints().iter() {
            self.draw_constraint(r, c);
        }
    }

    /// Draws the limits of every constraint that has them.
    pub fn draw_constraint_limits(&self, r: &mut dyn DebugRenderer) {
        for (_, c) in self.constraints().iter() {
            self.draw_constraint_limit(r, c);
        }
    }

    /// Draws the constraint space of both bodies of every constraint (body 1's 10% larger).
    pub fn draw_constraint_reference_frame(&self, r: &mut dyn DebugRenderer) {
        for (_, c) in self.constraints().iter() {
            if c.downcast_ref::<VehicleConstraint>().is_some() {
                continue;
            }
            let Some((b1, b2)) = bodies(self, c) else {
                continue;
            };
            let size = c.draw_constraint_size();
            let t1 = b1.center_of_mass_transform() * c.constraint_to_body1_matrix();
            let t2 = b2.center_of_mass_transform() * c.constraint_to_body2_matrix();
            r.draw_coordinate_system(&t1, 1.1 * size);
            r.draw_coordinate_system(&t2, size);
        }
    }

    /// Draws the constraints with ids `ids` (and their limits when `limits` is set).
    pub fn draw_constraints_by_id(
        &self,
        r: &mut dyn DebugRenderer,
        ids: &[ConstraintId],
        limits: bool,
    ) {
        for &id in ids {
            if let Some(c) = self.constraint(id) {
                self.draw_constraint(r, c);
                if limits {
                    self.draw_constraint_limit(r, c);
                }
            }
        }
    }

    pub(super) fn draw_constraint(&self, r: &mut dyn DebugRenderer, c: &dyn Constraint) {
        if let Some(v) = c.downcast_ref::<VehicleConstraint>() {
            super::vehicle::draw_vehicle_constraint(r, v, self);
            return;
        }
        let Some((b1, b2)) = bodies(self, c) else {
            return;
        };
        let (t1, t2) = (b1.center_of_mass_transform(), b2.center_of_mass_transform());
        let size = c.draw_constraint_size();
        if let Some(p) = c.downcast_ref::<PointConstraint>() {
            r.draw_marker(point(&t1, p.local_space_point1()), Color::RED, 0.1);
            r.draw_marker(point(&t2, p.local_space_point2()), Color::GREEN, 0.1);
        } else if let Some(d) = c.downcast_ref::<DistanceConstraint>() {
            let s = d.settings();
            let p1 = point(&t1, local(s.point1));
            let p2 = point(&t2, local(s.point2));
            let delta = local(p2 - p1);
            let len = delta.length();
            let end = |distance: f32| {
                p1 + to_rvec3(if len > 0.0 {
                    delta * distance / len
                } else {
                    Vec3A::new(0.0, len, 0.0)
                })
            };
            if len < d.min_distance() {
                r.draw_line(p1, p2, Color::GREEN);
                r.draw_line(p2, end(d.min_distance()), Color::YELLOW);
            } else if len > d.max_distance() {
                let real_end = end(d.max_distance());
                r.draw_line(p1, real_end, Color::GREEN);
                r.draw_line(real_end, p2, Color::RED);
            } else {
                r.draw_line(p1, p2, Color::GREEN);
            }
            r.draw_marker(p1, Color::WHITE, 0.1);
            r.draw_marker(p2, Color::WHITE, 0.1);
            r.draw_text_3d((p1 + p2) * 0.5, &format!("{len:.2}"), Color::WHITE, 0.5);
        } else if let Some(f) = c.downcast_ref::<FixedConstraint>() {
            let s = f.settings();
            r.draw_line(
                to_rvec3(t1.translation),
                point(&t1, local(s.point1)),
                Color::GREEN,
            );
            r.draw_line(
                to_rvec3(t2.translation),
                point(&t2, local(s.point2)),
                Color::BLUE,
            );
        } else if let Some(h) = c.downcast_ref::<HingeConstraint>() {
            let p1 = h.local_space_point1();
            let p2 = h.local_space_point2();
            let c1 = point(&t1, p1);
            r.draw_marker(c1, Color::RED, 0.1);
            r.draw_line(
                c1,
                point(&t1, p1 + size * h.local_space_hinge_axis1()),
                Color::RED,
            );
            let c2 = point(&t2, p2);
            r.draw_marker(c2, Color::GREEN, 0.1);
            r.draw_line(
                c2,
                point(&t2, p2 + size * h.local_space_hinge_axis2()),
                Color::GREEN,
            );
            r.draw_line(
                c2,
                point(&t2, p2 + size * h.local_space_normal_axis2()),
                Color::WHITE,
            );
        } else if let Some(sl) = c.downcast_ref::<SliderConstraint>() {
            let s = sl.settings();
            let axis = t1.matrix3 * s.slider_axis1;
            let p1 = point(&t1, local(s.point1));
            let p2 = point(&t2, local(s.point2));
            r.draw_marker(p1, Color::RED, 0.1);
            r.draw_marker(p2, Color::GREEN, 0.1);
            r.draw_line(p1, p2, Color::GREEN);
            if is_position_motor(sl.motor_state()) {
                r.draw_marker(
                    p1 + to_rvec3(sl.target_position() * axis),
                    Color::YELLOW,
                    1.0,
                );
            }
            if is_velocity_motor(sl.motor_state()) {
                let v = (b2.linear_velocity() - b1.linear_velocity()).dot(axis) * axis;
                r.draw_line(p2, p2 + to_rvec3(v), Color::BLUE);
                r.draw_arrow(
                    p2 + to_rvec3(v),
                    p2 + to_rvec3(sl.target_velocity() * axis),
                    Color::RED,
                    0.1,
                );
            }
        } else if let Some(cone) = c.downcast_ref::<ConeConstraint>() {
            let s = cone.settings();
            let p1 = point(&t1, local(s.point1));
            let p2 = point(&t2, local(s.point2));
            r.draw_marker(p1, Color::RED, 0.1);
            r.draw_marker(p2, Color::GREEN, 0.1);
            r.draw_line(
                p1,
                p1 + to_rvec3(size * (t1.matrix3 * s.twist_axis1)),
                Color::RED,
            );
            r.draw_line(
                p2,
                p2 + to_rvec3(size * (t2.matrix3 * s.twist_axis2)),
                Color::GREEN,
            );
        } else if let Some(st) = c.downcast_ref::<SwingTwistConstraint>() {
            let frame = t1 * c.constraint_to_body1_matrix();
            let rotation2 = b2.rotation() * st.constraint_to_body2();
            let q = st.rotation_in_constraint_space(b1, b2);
            let swing_motor = st.swing_motor_state();
            let twist_motor = st.twist_motor_state();
            let velocity = (is_velocity_motor(swing_motor) || is_velocity_motor(twist_motor))
                .then(|| rotation2 * st.target_angular_velocity_cs());
            let target = (is_position_motor(swing_motor) || is_position_motor(twist_motor))
                .then(|| st.target_orientation_cs());
            draw_swing_twist_state(r, &frame, size, Some(q), velocity, target, target);
        } else if let Some(six) = c.downcast_ref::<SixDofConstraint>() {
            let frame = t1 * c.constraint_to_body1_matrix();
            let rotation2 =
                b2.rotation() * Quat::from_mat3a(&c.constraint_to_body2_matrix().matrix3);
            let rot = [
                SixDofAxis::RotationX,
                SixDofAxis::RotationY,
                SixDofAxis::RotationZ,
            ];
            let constrained = rot.iter().any(|&a| !six.is_free_axis(a));
            let fully = rot.iter().all(|&a| six.is_fixed_axis(a));
            let motor = |a| six.motor_state(a);
            let position_motor = rot.iter().any(|&a| is_position_motor(motor(a)));
            let q = ((constrained || position_motor) && !fully)
                .then(|| six.rotation_in_constraint_space(b1, b2));
            let mut w = Vec3A::ZERO;
            for (i, &a) in rot.iter().enumerate() {
                if is_velocity_motor(motor(a)) {
                    w[i] = six.target_angular_velocity_cs()[i];
                }
            }
            let velocity = (w != Vec3A::ZERO).then(|| rotation2 * w);
            let target = six.target_orientation_cs();
            let twist_target = is_position_motor(motor(SixDofAxis::RotationX)).then_some(target);
            let swing_target = (is_position_motor(motor(SixDofAxis::RotationY))
                || is_position_motor(motor(SixDofAxis::RotationZ)))
            .then_some(target);
            draw_swing_twist_state(r, &frame, size, q, velocity, twist_target, swing_target);
        } else if let Some(path) = c.downcast_ref::<PathConstraint>() {
            let Some(p) = path.path() else { return };
            let (path_to_body1, r1, r2, [tangent, normal, binormal]) = path.draw_state();
            let path_to_world = t1 * path_to_body1;
            draw_path(r, &**p, &path_to_world);
            let x1 = b1.center_of_mass_position() + to_rvec3(r1);
            let x2 = b2.center_of_mass_position() + to_rvec3(r2);
            r.draw_marker(x1, Color::YELLOW, 0.1);
            r.draw_marker(x2, Color::YELLOW, 0.1);
            r.draw_arrow(x1, x1 + to_rvec3(tangent), Color::BLUE, 0.1);
            r.draw_arrow(x1, x1 + to_rvec3(normal), Color::RED, 0.1);
            r.draw_arrow(x1, x1 + to_rvec3(binormal), Color::GREEN, 0.1);
            r.draw_text_3d(
                x1,
                &format!("{:.1}", path.path_fraction()),
                Color::WHITE,
                0.5,
            );
            if is_position_motor(path.position_motor_state()) {
                let target = p.point_on_path(path.target_path_fraction());
                r.draw_marker(point(&path_to_world, target.position), Color::YELLOW, 1.0);
            }
            if is_velocity_motor(path.position_motor_state()) {
                let v = to_rvec3(tangent * path.target_velocity());
                r.draw_arrow(x2, x2 + v, Color::RED, 0.1);
            }
        } else if let Some(g) = c.downcast_ref::<GearConstraint>() {
            let s = g.settings();
            r.draw_arrow(
                to_rvec3(t1.translation),
                point(&t1, s.hinge_axis1),
                Color::GREEN,
                0.01,
            );
            r.draw_arrow(
                to_rvec3(t2.translation),
                point(&t2, s.hinge_axis2),
                Color::BLUE,
                0.01,
            );
        } else if let Some(rp) = c.downcast_ref::<RackAndPinionConstraint>() {
            let s = rp.settings();
            r.draw_arrow(
                to_rvec3(t1.translation),
                point(&t1, s.hinge_axis),
                Color::GREEN,
                0.01,
            );
            r.draw_arrow(
                to_rvec3(t2.translation),
                point(&t2, s.slider_axis),
                Color::BLUE,
                0.01,
            );
        } else if let Some(pulley) = c.downcast_ref::<PulleyConstraint>() {
            let s = pulley.settings();
            let length = pulley.current_length();
            let color = if length < pulley.min_length() {
                Color::YELLOW
            } else if length > pulley.max_length() {
                Color::RED
            } else {
                Color::GREEN
            };
            let p1 = point(&t1, local(s.body_point1));
            let p2 = point(&t2, local(s.body_point2));
            r.draw_line(p1, s.fixed_point1, color);
            r.draw_line(s.fixed_point1, s.fixed_point2, color);
            r.draw_line(s.fixed_point2, p2, color);
            r.draw_text_3d(
                (s.fixed_point1 + s.fixed_point2) * 0.5,
                &format!("{length:.2}"),
                Color::WHITE,
                0.5,
            );
        }
    }

    pub(super) fn draw_constraint_limit(&self, r: &mut dyn DebugRenderer, c: &dyn Constraint) {
        let Some((b1, b2)) = bodies(self, c) else {
            return;
        };
        let (t1, t2) = (b1.center_of_mass_transform(), b2.center_of_mass_transform());
        let size = c.draw_constraint_size();
        let off = CastShadow::Off;
        let solid = DrawMode::Solid;
        if let Some(h) = c.downcast_ref::<HingeConstraint>() {
            if h.has_limits() && h.limits_max() > h.limits_min() {
                let p1 = point(&t1, h.local_space_point1());
                let axis = t1.matrix3 * h.local_space_hinge_axis1();
                let normal = t1.matrix3 * h.local_space_normal_axis1();
                r.draw_pie(
                    p1,
                    size,
                    axis,
                    normal,
                    h.limits_min(),
                    h.limits_max(),
                    Color::PURPLE,
                    off,
                    solid,
                );
            }
        } else if let Some(sl) = c.downcast_ref::<SliderConstraint>() {
            if sl.has_limits() {
                let s = sl.settings();
                let axis = t1.matrix3 * s.slider_axis1;
                let p1 = point(&t1, local(s.point1));
                let p2 = point(&t2, local(s.point2));
                let min = p1 + to_rvec3(sl.limits_min() * axis);
                let max = p1 + to_rvec3(sl.limits_max() * axis);
                r.draw_line(min, p1, Color::WHITE);
                r.draw_line(p2, max, Color::WHITE);
                r.draw_marker(min, Color::WHITE, 0.1);
                r.draw_marker(max, Color::WHITE, 0.1);
            }
        } else if let Some(cone) = c.downcast_ref::<ConeConstraint>() {
            let s = cone.settings();
            let p1 = point(&t1, local(s.point1));
            let twist = t1.matrix3 * s.twist_axis1;
            let normal = t1.matrix3 * normalized_perpendicular(s.twist_axis1);
            let cos_half = cone.cos_half_cone_angle();
            r.draw_open_cone(
                p1,
                twist,
                normal,
                crate::math::acos(cos_half),
                size * cos_half,
                Color::PURPLE,
                off,
                solid,
            );
        } else if let Some(st) = c.downcast_ref::<SwingTwistConstraint>() {
            let frame = t1 * c.constraint_to_body1_matrix();
            let (plane, normal) = (st.plane_half_cone_angle(), st.normal_half_cone_angle());
            if st.settings().swing_type == SwingType::Pyramid {
                r.draw_swing_pyramid_limits(
                    &frame,
                    -plane,
                    plane,
                    -normal,
                    normal,
                    size,
                    Color::GREEN,
                    off,
                    solid,
                );
            } else {
                r.draw_swing_cone_limits(&frame, plane, normal, size, Color::GREEN, off, solid);
            }
            let center = to_rvec3(frame.translation);
            let (x, y) = (frame.matrix3.x_axis, frame.matrix3.y_axis);
            r.draw_pie(
                center,
                size,
                x,
                y,
                st.twist_min_angle(),
                st.twist_max_angle(),
                Color::PURPLE,
                off,
                solid,
            );
        } else if let Some(six) = c.downcast_ref::<SixDofConstraint>() {
            let frame = t1 * c.constraint_to_body1_matrix();
            let (min, max) = (|a| six.limits_min(a), |a| six.limits_max(a));
            let (ry, rz, rx) = (
                SixDofAxis::RotationY,
                SixDofAxis::RotationZ,
                SixDofAxis::RotationX,
            );
            if six.settings().swing_type == SwingType::Pyramid {
                r.draw_swing_pyramid_limits(
                    &frame,
                    min(ry),
                    max(ry),
                    min(rz),
                    max(rz),
                    size,
                    Color::GREEN,
                    off,
                    solid,
                );
            } else {
                r.draw_swing_cone_limits(&frame, max(ry), max(rz), size, Color::GREEN, off, solid);
            }
            let center = to_rvec3(frame.translation);
            let (x, y) = (frame.matrix3.x_axis, frame.matrix3.y_axis);
            r.draw_pie(
                center,
                size,
                x,
                y,
                min(rx),
                max(rx),
                Color::PURPLE,
                off,
                solid,
            );
        }
    }
}

/// The constraint frame, the current swing and twist (white), the target angular velocity
/// (red) and the motor's target twist (yellow) and swing (cyan).
fn draw_swing_twist_state(
    r: &mut dyn DebugRenderer,
    frame: &Affine3A,
    size: f32,
    current: Option<Quat>,
    target_velocity: Option<Vec3A>,
    twist_target: Option<Quat>,
    swing_target: Option<Quat>,
) {
    r.draw_coordinate_system(frame, size);
    let p1 = to_rvec3(frame.translation);
    let rotation1 = Quat::from_mat3a(&frame.matrix3);
    let line = |r: &mut dyn DebugRenderer, q: Quat, axis: Vec3A, color| {
        r.draw_line(p1, p1 + to_rvec3(size * ((rotation1 * q) * axis)), color);
    };
    if let Some(q) = current {
        let (swing, twist) = swing_twist(q);
        line(r, twist, Vec3A::Y, Color::WHITE);
        line(r, swing, Vec3A::X, Color::WHITE);
    }
    if let Some(w) = target_velocity {
        r.draw_arrow(p1, p1 + to_rvec3(w), Color::RED, 0.1);
    }
    if let Some(q) = twist_target {
        line(r, swing_twist(q).1, Vec3A::Y, Color::YELLOW);
    }
    if let Some(q) = swing_target {
        line(r, swing_twist(q).0, Vec3A::X, Color::CYAN);
    }
}

/// A path as line segments every 0.1 of its fraction, with the normal (red) and binormal
/// (green) at each point.
pub fn draw_path(
    r: &mut dyn DebugRenderer,
    path: &dyn crate::constraints::PathConstraintPath,
    base: &Affine3A,
) {
    let at = |t: f32| {
        let p = path.point_on_path(t);
        (
            point(base, p.position),
            base.matrix3 * p.normal,
            base.matrix3 * p.binormal,
        )
    };
    let segment = |r: &mut dyn DebugRenderer, prev: RVec3, (pos, n, b): (RVec3, Vec3A, Vec3A)| {
        r.draw_line(prev, pos, Color::WHITE);
        r.draw_arrow(pos, pos + to_rvec3(0.1 * n), Color::RED, 0.02);
        r.draw_arrow(pos, pos + to_rvec3(0.1 * b), Color::GREEN, 0.02);
        pos
    };
    let t_max = path.path_max_fraction();
    let mut prev = at(0.0).0;
    let mut t = 0.1;
    while t < t_max {
        prev = segment(r, prev, at(t));
        t += 0.1;
    }
    segment(r, prev, at(t_max));
}
