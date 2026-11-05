//! Path constraint: body 2 slides along a path that is attached to body 1, with friction, a
//! position motor and a choice of how the rotation follows the path.

use std::fmt::Debug;
use std::sync::Arc;

use crate::body::{Body, BodyId};
use crate::constraints::body::{ConstraintBody, rotation_matrix};
use crate::constraints::parts::{
    AxisConstraintPart, DualAxisConstraintPart, HingeRotationConstraintPart,
    RotationEulerConstraintPart,
};
use crate::constraints::util::quat_from_mat;
use crate::constraints::{
    Constraint, ConstraintBase, ConstraintSettings, MotorSettings, MotorState, constraint_base,
    constraint_state, two_body_settings,
};
use crate::math::{Affine3A, Mat3A, Quat, Vec3A, to_rvec3, to_vec3a};

/// A point on a path with the frame there: position, unit tangent (along the path), unit normal
/// and unit binormal (`tangent x binormal = normal`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PathPoint {
    pub position: Vec3A,
    pub tangent: Vec3A,
    pub normal: Vec3A,
    pub binormal: Vec3A,
}

/// A path in the space of body 1, parametrized by a fraction in `[0, max_fraction]`.
pub trait PathConstraintPath: std::any::Any + Send + Sync + Debug {
    /// The fraction at the end of the path.
    fn path_max_fraction(&self) -> f32;
    /// The fraction of the point on the path closest to `position`; `fraction_hint` is the
    /// fraction found last time.
    fn closest_point(&self, position: Vec3A, fraction_hint: f32) -> f32;
    fn point_on_path(&self, fraction: f32) -> PathPoint;
    /// A looping path continues from its end at its start.
    fn is_looping(&self) -> bool;

    /// Name the restore function is registered under (see `serialize`).
    fn type_name(&self) -> &'static str {
        std::any::type_name::<Self>()
    }

    /// Writes the data the registered restore function reads back. Nothing by default.
    fn save_binary_state(&self, _out: &mut dyn crate::stream::StreamOut) {}
}

/// A point of a Hermite spline path.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HermitePoint {
    pub position: Vec3A,
    /// Direction of the path (not normalized: its length shapes the curve).
    pub tangent: Vec3A,
    /// Normal of the path; with the tangent it forms the frame the constraint follows.
    pub normal: Vec3A,
}

/// A cubic Hermite spline through a list of points; fraction `i + t` lies between point `i`
/// and point `i + 1`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PathConstraintPathHermite {
    points: Vec<HermitePoint>,
    looping: bool,
}

/// Position and derivative of the Hermite curve from `p1` (tangent `m1`) to `p2` (tangent `m2`).
fn position_and_tangent(p1: Vec3A, m1: Vec3A, p2: Vec3A, m2: Vec3A, t: f32) -> (Vec3A, Vec3A) {
    let t2 = t * t;
    let t3 = t * t2;
    let h00 = 2.0 * t3 - 3.0 * t2 + 1.0;
    let h10 = t3 - 2.0 * t2 + t;
    let h01 = -2.0 * t3 + 3.0 * t2;
    let h11 = t3 - t2;
    let ddt_h00 = 6.0 * (t2 - t);
    let ddt_h10 = 3.0 * t2 - 4.0 * t + 1.0;
    let ddt_h01 = -ddt_h00;
    let ddt_h11 = 3.0 * t2 - 2.0 * t;
    (
        h00 * p1 + h10 * m1 + h01 * p2 + h11 * m2,
        ddt_h00 * p1 + ddt_h10 * m1 + ddt_h01 * p2 + ddt_h11 * m2,
    )
}

/// Narrows the root of `d/dt |p(t)|²` on a segment (positions relative to the query point) to
/// `[t_min, t_max]` with a few bisection steps. Equal bounds mean the root was found exactly or
/// lies on an end point; when both ends slope the same way the whole segment is returned.
fn closest_point_bisection(p1: Vec3A, m1: Vec3A, p2: Vec3A, m2: Vec3A) -> (f32, f32) {
    let (mut t_min, mut t_max) = (0.0, 1.0);
    let ddt_min = p1.dot(m1);
    if ddt_min.abs() < 1.0e-6 {
        return (0.0, 0.0);
    }
    let ddt_min_negative = ddt_min < 0.0;
    let ddt_max = p2.dot(m2);
    if ddt_max.abs() < 1.0e-6 {
        return (1.0, 1.0);
    }
    if ddt_min_negative == (ddt_max < 0.0) {
        return (t_min, t_max);
    }
    for _ in 0..4 {
        let t_mid = 0.5 * (t_min + t_max);
        let (position, tangent) = position_and_tangent(p1, m1, p2, m2, t_mid);
        let ddt_mid = position.dot(tangent);
        if ddt_mid.abs() < 1.0e-6 {
            return (t_mid, t_mid);
        }
        if (ddt_mid < 0.0) == ddt_min_negative {
            t_min = t_mid;
        } else {
            t_max = t_mid;
        }
    }
    (t_min, t_max)
}

/// Newton-Raphson on `d/dt |p(t)|²` starting in the middle of `[t_min, t_max]`; returns the
/// parameter and the squared distance there.
fn closest_point_newton_raphson(
    p1: Vec3A,
    m1: Vec3A,
    p2: Vec3A,
    m2: Vec3A,
    t_min: f32,
    t_max: f32,
) -> (f32, f32) {
    let interval = t_max - t_min;
    let mut t = 0.5 * (t_min + t_max);
    let mut position = Vec3A::ZERO;
    for _ in 0..10 {
        let (p, tangent) = position_and_tangent(p1, m1, p2, m2, t);
        position = p;
        let ddt = position.dot(tangent);
        let d2dt_h00 = 12.0 * t - 6.0;
        let d2dt_h10 = 6.0 * t - 4.0;
        let d2dt_h01 = -d2dt_h00;
        let d2dt_h11 = 6.0 * t - 2.0;
        let ddt_tangent = d2dt_h00 * p1 + d2dt_h10 * m1 + d2dt_h01 * p2 + d2dt_h11 * m2;
        let d2dt = tangent.dot(tangent) + position.dot(ddt_tangent);
        if d2dt == 0.0 {
            break;
        }
        let delta = (-ddt / d2dt).clamp(-interval, interval);
        // Stop when stepping further out of the interval.
        if (t > t_max && delta > 0.0) || (t < t_min && delta < 0.0) {
            break;
        }
        t += delta;
        if delta.abs() < 1.0e-4 {
            break;
        }
    }
    (t, position.length_squared())
}

impl PathConstraintPathHermite {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn add_point(&mut self, position: Vec3A, tangent: Vec3A, normal: Vec3A) {
        self.points.push(HermitePoint {
            position,
            tangent,
            normal,
        });
    }

    pub fn points(&self) -> &[HermitePoint] {
        &self.points
    }

    /// A looping path joins its last point to its first (which must differ).
    pub fn set_is_looping(&mut self, looping: bool) {
        self.looping = looping;
    }

    /// The segment and the parameter on it of a fraction (clamped to the ends unless looping).
    fn index_and_t(&self, fraction: f32) -> (usize, f32) {
        let num_points = self.points.len() as i32;
        let mut index = fraction.trunc() as i32;
        let mut t = fraction - index as f32;
        if self.looping {
            debug_assert!(
                self.points.first().map(|p| p.position) != self.points.last().map(|p| p.position),
                "a looping path needs different first and last points"
            );
            if index < 0 {
                index += (-index / num_points + 1) * num_points;
            }
            index %= num_points;
        } else if index < 0 {
            index = 0;
            t = 0.0;
        } else if index >= num_points - 1 {
            index = num_points - 2;
            t = 1.0;
        }
        (index as usize, t)
    }
}

impl PathConstraintPath for PathConstraintPathHermite {
    fn path_max_fraction(&self) -> f32 {
        let n = self.points.len();
        if self.looping {
            n as f32
        } else {
            n as f32 - 1.0
        }
    }

    fn closest_point(&self, position: Vec3A, _fraction_hint: f32) -> f32 {
        let n = self.points.len();
        let mut best_dist_sq = (self.points[n - 1].position - position).length_squared();
        let mut best_t = (n - 1) as f32;
        let segments = if self.looping { n } else { n - 1 };
        for i in 0..segments {
            let (a, b) = (&self.points[i], &self.points[(i + 1) % n]);
            let (p1, p2) = (a.position - position, b.position - position);
            let dist_sq = p1.length_squared();
            if dist_sq < best_dist_sq {
                best_t = i as f32;
                best_dist_sq = dist_sq;
            }
            // Bisection first: the distance can have a local minimum that would trap
            // Newton-Raphson.
            let (t_min, t_max) = closest_point_bisection(p1, a.tangent, p2, b.tangent);
            if t_min == t_max {
                let (p, _) = position_and_tangent(p1, a.tangent, p2, b.tangent, t_min);
                let dist_sq = p.length_squared();
                if dist_sq < best_dist_sq {
                    best_t = i as f32 + t_min;
                    best_dist_sq = dist_sq;
                }
            } else {
                let (t, dist_sq) =
                    closest_point_newton_raphson(p1, a.tangent, p2, b.tangent, t_min, t_max);
                if (0.0..=1.0).contains(&t) && dist_sq < best_dist_sq {
                    best_t = i as f32 + t;
                    best_dist_sq = dist_sq;
                }
            }
        }
        best_t
    }

    fn point_on_path(&self, fraction: f32) -> PathPoint {
        let (index, t) = self.index_and_t(fraction);
        let (a, b) = (
            &self.points[index],
            &self.points[(index + 1) % self.points.len()],
        );
        let (position, tangent) =
            position_and_tangent(a.position, a.tangent, b.position, b.tangent, t);
        let tangent = tangent.normalize();
        let normal = (1.0 - t) * a.normal + t * b.normal;
        let binormal = normal.cross(tangent).normalize();
        PathPoint {
            position,
            tangent,
            normal: tangent.cross(binormal),
            binormal,
        }
    }

    fn is_looping(&self) -> bool {
        self.looping
    }

    fn save_binary_state(&self, out: &mut dyn crate::stream::StreamOut) {
        out.write(&(self.points.len() as u32));
        for p in &self.points {
            out.write(&p.position);
            out.write(&p.tangent);
            out.write(&p.normal);
        }
        out.write(&self.looping);
    }
}

/// How the rotation of body 2 follows the path.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PathRotationConstraintType {
    /// The rotation is free.
    #[default]
    Free,
    /// Only rotation around the tangent of the path is free.
    ConstrainAroundTangent,
    /// Only rotation around the normal of the path is free.
    ConstrainAroundNormal,
    /// Only rotation around the binormal of the path is free.
    ConstrainAroundBinormal,
    /// Body 2 turns with the path frame (tangent and normal).
    ConstrainToPath,
    /// Body 2 keeps its rotation relative to body 1.
    FullyConstrained,
}

#[derive(Clone, Debug, Default)]
pub struct PathConstraintSettings {
    pub common: ConstraintSettings,
    /// The path; without one the constraint does nothing.
    pub path: Option<Arc<dyn PathConstraintPath>>,
    /// Where the path starts, relative to the origin of body 1.
    pub path_position: Vec3A,
    /// Rotation of the path relative to body 1.
    pub path_rotation: Quat,
    /// Where on the path body 2 starts; body 2 is attached where it is now.
    pub path_fraction: f32,
    /// Friction force along the path when the motor is off (N).
    pub max_friction_force: f32,
    /// Motor that drives body 2 along the path.
    pub position_motor_settings: MotorSettings,
    pub rotation_constraint_type: PathRotationConstraintType,
}

/// Removes 2 translational degrees of freedom (body 2 stays on the path) and 0 to 3 rotational
/// ones; the ends of a path that does not loop are limits.
#[derive(Clone, Debug)]
pub struct PathConstraint {
    base: ConstraintBase,
    path: Option<Arc<dyn PathConstraintPath>>,
    path_to_body1: Affine3A,
    path_to_body2: Affine3A,
    rotation_constraint_type: PathRotationConstraintType,
    max_friction_force: f32,
    position_motor_settings: MotorSettings,
    position_motor_state: MotorState,
    target_velocity: f32,
    target_path_fraction: f32,
    r1: Vec3A,
    r2: Vec3A,
    u: Vec3A,
    path_tangent: Vec3A,
    path_normal: Vec3A,
    path_binormal: Vec3A,
    inv_initial_orientation: Quat,
    path_fraction: f32,
    position_part: DualAxisConstraintPart,
    position_limits_part: AxisConstraintPart,
    position_motor_part: AxisConstraintPart,
    hinge_part: HingeRotationConstraintPart,
    rotation_part: RotationEulerConstraintPart,
}

two_body_settings!(PathConstraintSettings, PathConstraint);

/// The frame of a path point as a transform: columns tangent, binormal, normal.
fn path_frame(p: &PathPoint) -> Affine3A {
    Affine3A::from_mat3_translation(
        Mat3A::from_cols(p.tangent, p.binormal, p.normal).into(),
        p.position.into(),
    )
}

impl PathConstraint {
    pub fn new(s: &PathConstraintSettings, body1: &Body, body2: &Body) -> Self {
        let mut c = Self {
            base: ConstraintBase::new(&s.common, body1, body2),
            path: None,
            path_to_body1: Affine3A::from_rotation_translation(
                s.path_rotation,
                (s.path_position - body1.shape().center_of_mass()).into(),
            ),
            path_to_body2: Affine3A::IDENTITY,
            rotation_constraint_type: s.rotation_constraint_type,
            max_friction_force: s.max_friction_force,
            position_motor_settings: s.position_motor_settings,
            position_motor_state: MotorState::Off,
            target_velocity: 0.0,
            target_path_fraction: 0.0,
            r1: Vec3A::ZERO,
            r2: Vec3A::ZERO,
            u: Vec3A::ZERO,
            path_tangent: Vec3A::ZERO,
            path_normal: Vec3A::ZERO,
            path_binormal: Vec3A::ZERO,
            inv_initial_orientation: Quat::IDENTITY,
            path_fraction: 0.0,
            position_part: DualAxisConstraintPart::default(),
            position_limits_part: AxisConstraintPart::default(),
            position_motor_part: AxisConstraintPart::default(),
            hinge_part: HingeRotationConstraintPart::default(),
            rotation_part: RotationEulerConstraintPart::default(),
        };
        c.set_path(body1, body2, s.path.clone(), s.path_fraction);
        c
    }

    /// Replaces the path; body 2 is attached to it at `path_fraction` where it is now.
    /// `body1`/`body2` are the bodies of this constraint.
    pub fn set_path(
        &mut self,
        body1: &Body,
        body2: &Body,
        path: Option<Arc<dyn PathConstraintPath>>,
        path_fraction: f32,
    ) {
        self.path = path;
        self.path_fraction = path_fraction;
        let Some(path) = &self.path else {
            return;
        };
        let cp_to_body1 = self.path_to_body1 * path_frame(&path.point_on_path(path_fraction));
        // Body 1 center of mass space to body 2 center of mass space.
        let inv_r2 = body2.rotation().conjugate();
        let body1_to_body2 = Affine3A::from_rotation_translation(
            inv_r2 * body1.rotation(),
            (inv_r2 * to_vec3a(body1.center_of_mass_position() - body2.center_of_mass_position()))
                .into(),
        );
        self.path_to_body2 = body1_to_body2 * cp_to_body1;
        if self.rotation_constraint_type == PathRotationConstraintType::FullyConstrained {
            self.inv_initial_orientation =
                RotationEulerConstraintPart::inv_initial_orientation(body1, body2);
        }
    }

    pub fn path(&self) -> Option<&Arc<dyn PathConstraintPath>> {
        self.path.as_ref()
    }

    /// Fraction along the path where body 2 was at the last step.
    pub fn path_fraction(&self) -> f32 {
        self.path_fraction
    }

    pub fn set_max_friction_force(&mut self, force: f32) {
        self.max_friction_force = force;
    }

    pub fn max_friction_force(&self) -> f32 {
        self.max_friction_force
    }

    pub fn position_motor_settings(&self) -> &MotorSettings {
        &self.position_motor_settings
    }

    pub fn position_motor_settings_mut(&mut self) -> &mut MotorSettings {
        &mut self.position_motor_settings
    }

    pub fn set_position_motor_state(&mut self, state: MotorState) {
        debug_assert!(state == MotorState::Off || self.position_motor_settings.is_valid());
        self.position_motor_state = state;
    }

    pub fn position_motor_state(&self) -> MotorState {
        self.position_motor_state
    }

    /// Target of a velocity motor along the path (m/s).
    pub fn set_target_velocity(&mut self, v: f32) {
        self.target_velocity = v;
    }

    pub fn target_velocity(&self) -> f32 {
        self.target_velocity
    }

    /// Target of a position motor; within `[0, max_fraction]` unless the path loops.
    pub fn set_target_path_fraction(&mut self, fraction: f32) {
        debug_assert!(self.path.as_ref().is_some_and(|p| {
            p.is_looping() || (0.0..=p.path_max_fraction()).contains(&fraction)
        }));
        self.target_path_fraction = fraction;
    }

    pub fn target_path_fraction(&self) -> f32 {
        self.target_path_fraction
    }

    pub fn total_lambda_position(&self) -> [f32; 2] {
        self.position_part.total_lambda()
    }

    pub fn total_lambda_position_limits(&self) -> f32 {
        self.position_limits_part.total_lambda()
    }

    pub fn total_lambda_motor(&self) -> f32 {
        self.position_motor_part.total_lambda()
    }

    pub fn total_lambda_rotation_hinge(&self) -> [f32; 2] {
        self.hinge_part.total_lambda()
    }

    pub fn total_lambda_rotation(&self) -> Vec3A {
        self.rotation_part.total_lambda()
    }

    /// Distance to the target fraction, the short way around on a looping path.
    fn constraint_value(&self, path: &dyn PathConstraintPath) -> f32 {
        if path.is_looping() {
            let max_fraction = path.path_max_fraction();
            let mut c = (self.path_fraction - self.target_path_fraction) % max_fraction;
            let half = 0.5 * max_fraction;
            if c > half {
                c -= max_fraction;
            } else if c < -half {
                c += max_fraction;
            }
            c
        } else {
            self.path_fraction - self.target_path_fraction
        }
    }

    fn calculate_constraint_properties(&mut self, b1: &Body, b2: &Body, dt: f32) {
        let Some(path) = self.path.clone() else {
            return;
        };
        let (rotation1, rotation2) = (rotation_matrix(b1), rotation_matrix(b2));
        // Path space to world: rotation plus origin, the origin kept in world precision.
        let path_rotation1 = rotation1 * self.path_to_body1.matrix3;
        let path_origin1 =
            b1.center_of_mass_position() + to_rvec3(rotation1 * self.path_to_body1.translation);
        let path_rotation2 = rotation2 * self.path_to_body2.matrix3;
        let position2 =
            b2.center_of_mass_position() + to_rvec3(rotation2 * self.path_to_body2.translation);

        let position2_local_to_path =
            path_rotation1.transpose() * to_vec3a(position2 - path_origin1);
        self.path_fraction = path.closest_point(position2_local_to_path, self.path_fraction);
        let p = path.point_on_path(self.path_fraction);
        let path_point_ws = path_origin1 + to_rvec3(path_rotation1 * p.position);
        self.r1 = to_vec3a(path_point_ws - b1.center_of_mass_position());
        self.r2 = to_vec3a(position2 - b2.center_of_mass_position());
        self.u = to_vec3a(position2 - path_point_ws);
        self.path_normal = path_rotation1 * p.normal;
        self.path_binormal = path_rotation1 * p.binormal;
        self.path_tangent = path_rotation1 * p.tangent;

        let r1_plus_u = self.r1 + self.u;
        self.position_part.calculate_constraint_properties(
            b1,
            &rotation1,
            r1_plus_u,
            b2,
            &rotation2,
            self.r2,
            self.path_normal,
            self.path_binormal,
        );

        // The ends of an open path are limits.
        if !path.is_looping()
            && (self.path_fraction <= 0.0 || self.path_fraction >= path.path_max_fraction())
        {
            self.position_limits_part.calculate_constraint_properties(
                b1,
                r1_plus_u,
                b2,
                self.r2,
                self.path_tangent,
                0.0,
            );
        } else {
            self.position_limits_part.deactivate();
        }

        use PathRotationConstraintType::*;
        match self.rotation_constraint_type {
            Free => {}
            ConstrainAroundTangent => self.hinge_part.calculate_constraint_properties(
                b1,
                &rotation1,
                self.path_tangent,
                b2,
                &rotation2,
                path_rotation2.x_axis,
            ),
            ConstrainAroundNormal => self.hinge_part.calculate_constraint_properties(
                b1,
                &rotation1,
                self.path_normal,
                b2,
                &rotation2,
                path_rotation2.z_axis,
            ),
            ConstrainAroundBinormal => self.hinge_part.calculate_constraint_properties(
                b1,
                &rotation1,
                self.path_binormal,
                b2,
                &rotation2,
                path_rotation2.y_axis,
            ),
            ConstrainToPath | FullyConstrained => {
                if self.rotation_constraint_type == ConstrainToPath {
                    // The rotation that lines body 2's attachment frame up with the path frame
                    // at the current point.
                    let path_frame1 = self.path_to_body1.matrix3
                        * Mat3A::from_cols(p.tangent, p.binormal, p.normal);
                    self.inv_initial_orientation =
                        quat_from_mat(&(self.path_to_body2.matrix3 * path_frame1.transpose()));
                }
                self.rotation_part
                    .calculate_constraint_properties(b1, &rotation1, b2, &rotation2);
            }
        }

        let spring = self.position_motor_settings.spring_settings;
        let tangent = self.path_tangent;
        match self.position_motor_state {
            MotorState::Off => {
                if self.max_friction_force > 0.0 {
                    self.position_motor_part
                        .calculate_constraint_properties(b1, r1_plus_u, b2, self.r2, tangent, 0.0);
                } else {
                    self.position_motor_part.deactivate();
                }
            }
            MotorState::Velocity => self.position_motor_part.calculate_constraint_properties(
                b1,
                r1_plus_u,
                b2,
                self.r2,
                tangent,
                -self.target_velocity,
            ),
            MotorState::Position => {
                if spring.has_stiffness() {
                    let c = self.constraint_value(&*path);
                    self.position_motor_part
                        .calculate_constraint_properties_with_settings_for_motor(
                            dt, b1, r1_plus_u, b2, self.r2, tangent, 0.0, c, &spring,
                        );
                } else {
                    self.position_motor_part.deactivate();
                }
            }
            MotorState::PositionAndVelocity => {
                if spring.has_stiffness_or_damping() {
                    let c = self.constraint_value(&*path);
                    self.position_motor_part
                        .calculate_constraint_properties_with_settings_for_motor(
                            dt,
                            b1,
                            r1_plus_u,
                            b2,
                            self.r2,
                            tangent,
                            -self.target_velocity,
                            c,
                            &spring,
                        );
                } else {
                    self.position_motor_part.deactivate();
                }
            }
        }
    }
}

impl Constraint for PathConstraint {
    constraint_base!(Path);
    constraint_state!(
        position_part,
        position_limits_part,
        position_motor_part,
        hinge_part,
        rotation_part,
        max_friction_force,
        position_motor_settings,
        position_motor_state,
        target_velocity,
        target_path_fraction,
        path_fraction
    );

    fn is_active(&self) -> bool {
        self.enabled() && self.path.is_some()
    }

    fn constraint_to_body1_matrix(&self) -> Affine3A {
        self.path_to_body1
    }

    fn constraint_to_body2_matrix(&self) -> Affine3A {
        self.path_to_body2
    }

    fn notify_shape_changed(&mut self, body: BodyId, delta_com: Vec3A) {
        if self.base.body1 == body {
            self.path_to_body1.translation -= delta_com;
        } else if self.base.body2 == body {
            self.path_to_body2.translation -= delta_com;
        }
    }

    fn reset_warm_start(&mut self) {
        self.position_motor_part.deactivate();
        self.position_part.deactivate();
        self.position_limits_part.deactivate();
        self.hinge_part.deactivate();
        self.rotation_part.deactivate();
    }

    fn setup_velocity_constraint(&mut self, b1: &Body, b2: &Body, dt: f32) {
        self.calculate_constraint_properties(b1, b2, dt);
    }

    fn warm_start_velocity_constraint(
        &mut self,
        b1: &mut ConstraintBody,
        b2: &mut ConstraintBody,
        ratio: f32,
    ) {
        if self.path.is_none() {
            return;
        }
        // The motor first, so the other parts can correct for it.
        self.position_motor_part
            .warm_start(b1, b2, self.path_tangent, ratio);
        self.position_part
            .warm_start(b1, b2, self.path_normal, self.path_binormal, ratio);
        self.position_limits_part
            .warm_start(b1, b2, self.path_tangent, ratio);
        use PathRotationConstraintType::*;
        match self.rotation_constraint_type {
            Free => {}
            ConstrainAroundTangent | ConstrainAroundNormal | ConstrainAroundBinormal => {
                self.hinge_part.warm_start(b1, b2, ratio)
            }
            ConstrainToPath | FullyConstrained => self.rotation_part.warm_start(b1, b2, ratio),
        }
    }

    fn solve_velocity_constraint(
        &mut self,
        b1: &mut ConstraintBody,
        b2: &mut ConstraintBody,
        dt: f32,
    ) -> bool {
        if self.path.is_none() {
            return false;
        }
        let mut motor = false;
        if self.position_motor_part.is_active() {
            let (min, max) = match self.position_motor_state {
                MotorState::Off => {
                    let max = self.max_friction_force * dt;
                    (-max, max)
                }
                _ => (
                    dt * self.position_motor_settings.min_force_limit,
                    dt * self.position_motor_settings.max_force_limit,
                ),
            };
            motor = self.position_motor_part.solve_velocity_constraint(
                b1,
                b2,
                self.path_tangent,
                min,
                max,
            );
        }
        let pos = self.position_part.solve_velocity_constraint(
            b1,
            b2,
            self.path_normal,
            self.path_binormal,
        );
        let mut limit = false;
        if self.position_limits_part.is_active() {
            // At the start only push forward, at the end only push back.
            let (min, max) = if self.path_fraction <= 0.0 {
                (0.0, f32::MAX)
            } else {
                (-f32::MAX, 0.0)
            };
            limit = self.position_limits_part.solve_velocity_constraint(
                b1,
                b2,
                self.path_tangent,
                min,
                max,
            );
        }
        use PathRotationConstraintType::*;
        let rot = match self.rotation_constraint_type {
            Free => false,
            ConstrainAroundTangent | ConstrainAroundNormal | ConstrainAroundBinormal => {
                self.hinge_part.solve_velocity_constraint(b1, b2)
            }
            ConstrainToPath | FullyConstrained => {
                self.rotation_part.solve_velocity_constraint(b1, b2)
            }
        };
        motor || pos || limit || rot
    }

    fn solve_position_constraint(
        &mut self,
        b1: &mut ConstraintBody,
        b2: &mut ConstraintBody,
        dt: f32,
        baumgarte: f32,
    ) -> bool {
        if self.path.is_none() {
            return false;
        }
        self.calculate_constraint_properties(b1, b2, dt);
        let pos = self.position_part.solve_position_constraint(
            b1,
            b2,
            self.u,
            self.path_normal,
            self.path_binormal,
            baumgarte,
        );
        let mut limit = false;
        if self.position_limits_part.is_active() {
            limit = self.position_limits_part.solve_position_constraint(
                b1,
                b2,
                self.path_tangent,
                self.u.dot(self.path_tangent),
                baumgarte,
            );
        }
        use PathRotationConstraintType::*;
        let rot = match self.rotation_constraint_type {
            Free => false,
            ConstrainAroundTangent | ConstrainAroundNormal | ConstrainAroundBinormal => {
                self.hinge_part.solve_position_constraint(b1, b2, baumgarte)
            }
            ConstrainToPath | FullyConstrained => self.rotation_part.solve_position_constraint(
                b1,
                b2,
                self.inv_initial_orientation,
                baumgarte,
            ),
        };
        pos || limit || rot
    }
}

impl PathConstraint {
    /// What drawing needs from the last step: path to body 1 transform, the anchor offsets from
    /// both centers of mass, and the path tangent, normal and binormal at the closest point.
    pub(crate) fn draw_state(&self) -> (Affine3A, Vec3A, Vec3A, [Vec3A; 3]) {
        (
            self.path_to_body1,
            self.r1,
            self.r2,
            [self.path_tangent, self.path_normal, self.path_binormal],
        )
    }
}
