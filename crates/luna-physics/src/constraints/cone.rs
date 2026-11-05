//! Cone joint: a ball joint whose twist axes stay within a cone of each other (twist is free).

use crate::body::{Body, BodyId};
use crate::constraints::body::{ConstraintBody, rotation_matrix, to_local_dir};
use crate::constraints::parts::{AngleConstraintPart, PointConstraintPart};
use crate::constraints::point::local_point;
use crate::constraints::{
    Constraint, ConstraintBase, ConstraintSettings, ConstraintSpace, constraint_base,
    constraint_state, two_body_settings,
};
use crate::math::{
    Affine3A, Mat3A, PI, RVec3, Vec3A, acos, cos, normalized_perpendicular, to_rvec3,
};

#[derive(Clone, Debug, PartialEq)]
pub struct ConeConstraintSettings {
    pub common: ConstraintSettings,
    pub space: ConstraintSpace,
    pub point1: RVec3,
    /// Axis of the cone on body 1.
    pub twist_axis1: Vec3A,
    pub point2: RVec3,
    /// The axis on body 2 that must stay within the cone.
    pub twist_axis2: Vec3A,
    /// Half the opening angle of the cone (radians, 0 to pi).
    pub half_cone_angle: f32,
}

impl Default for ConeConstraintSettings {
    fn default() -> Self {
        Self {
            common: ConstraintSettings::default(),
            space: ConstraintSpace::WorldSpace,
            point1: RVec3::ZERO,
            twist_axis1: Vec3A::X,
            point2: RVec3::ZERO,
            twist_axis2: Vec3A::X,
            half_cone_angle: 0.0,
        }
    }
}

/// Removes the 3 translational degrees of freedom and limits the angle between the twist axes.
#[derive(Clone, Debug)]
pub struct ConeConstraint {
    base: ConstraintBase,
    local_space_position1: Vec3A,
    local_space_position2: Vec3A,
    local_space_twist_axis1: Vec3A,
    local_space_twist_axis2: Vec3A,
    cos_half_cone_angle: f32,
    world_space_rotation_axis: Vec3A,
    cos_theta: f32,
    point_part: PointConstraintPart,
    angle_part: AngleConstraintPart,
}

two_body_settings!(ConeConstraintSettings, ConeConstraint);

impl ConeConstraint {
    pub fn new(s: &ConeConstraintSettings, body1: &Body, body2: &Body) -> Self {
        // A rotation axis to use until the axes first leave the cone.
        let mut axis = normalized_perpendicular(s.twist_axis1);
        let (t1, t2) = match s.space {
            ConstraintSpace::WorldSpace => (
                to_local_dir(body1, s.twist_axis1),
                to_local_dir(body2, s.twist_axis2),
            ),
            ConstraintSpace::LocalToBodyCom => {
                axis = body1.rotation() * axis;
                (s.twist_axis1, s.twist_axis2)
            }
        };
        let mut c = Self {
            base: ConstraintBase::new(&s.common, body1, body2),
            local_space_position1: local_point(s.space, body1, s.point1),
            local_space_position2: local_point(s.space, body2, s.point2),
            local_space_twist_axis1: t1,
            local_space_twist_axis2: t2,
            cos_half_cone_angle: 1.0,
            world_space_rotation_axis: axis,
            cos_theta: 1.0,
            point_part: PointConstraintPart::default(),
            angle_part: AngleConstraintPart::default(),
        };
        c.set_half_cone_angle(s.half_cone_angle);
        c
    }

    pub fn set_half_cone_angle(&mut self, angle: f32) {
        debug_assert!((0.0..=PI).contains(&angle));
        self.cos_half_cone_angle = cos(angle);
    }

    pub fn cos_half_cone_angle(&self) -> f32 {
        self.cos_half_cone_angle
    }

    pub fn total_lambda_position(&self) -> Vec3A {
        self.point_part.total_lambda()
    }

    pub fn total_lambda_rotation(&self) -> f32 {
        self.angle_part.total_lambda()
    }

    pub fn settings(&self) -> ConeConstraintSettings {
        ConeConstraintSettings {
            common: self.constraint_settings(),
            space: ConstraintSpace::LocalToBodyCom,
            point1: to_rvec3(self.local_space_position1),
            twist_axis1: self.local_space_twist_axis1,
            point2: to_rvec3(self.local_space_position2),
            twist_axis2: self.local_space_twist_axis2,
            half_cone_angle: acos(self.cos_half_cone_angle),
        }
    }

    fn calculate_rotation_constraint_properties(
        &mut self,
        b1: &Body,
        r1: &Mat3A,
        b2: &Body,
        r2: &Mat3A,
    ) {
        let twist1 = *r1 * self.local_space_twist_axis1;
        let twist2 = *r2 * self.local_space_twist_axis2;
        self.cos_theta = twist1.dot(twist2);
        if self.cos_theta < self.cos_half_cone_angle {
            let axis = twist2.cross(twist1);
            let len = axis.length();
            if len > 0.0 {
                self.world_space_rotation_axis = axis / len;
            }
            self.angle_part.calculate_constraint_properties(
                b1,
                b2,
                self.world_space_rotation_axis,
                0.0,
            );
        } else {
            self.angle_part.deactivate();
        }
    }

    fn calculate_point_part(&mut self, b1: &Body, r1: &Mat3A, b2: &Body, r2: &Mat3A) {
        self.point_part.calculate_constraint_properties(
            b1,
            r1,
            self.local_space_position1,
            b2,
            r2,
            self.local_space_position2,
        );
    }
}

/// A frame whose first column is `axis`.
fn frame(axis: Vec3A, position: Vec3A) -> Affine3A {
    let perp = normalized_perpendicular(axis);
    Affine3A::from_mat3_translation(
        Mat3A::from_cols(axis, perp, axis.cross(perp)).into(),
        position.into(),
    )
}

impl Constraint for ConeConstraint {
    constraint_base!(Cone);
    constraint_state!(point_part, angle_part, world_space_rotation_axis);

    fn constraint_to_body1_matrix(&self) -> Affine3A {
        frame(self.local_space_twist_axis1, self.local_space_position1)
    }

    fn constraint_to_body2_matrix(&self) -> Affine3A {
        frame(self.local_space_twist_axis2, self.local_space_position2)
    }

    fn notify_shape_changed(&mut self, body: BodyId, delta_com: Vec3A) {
        if self.base.body1 == body {
            self.local_space_position1 -= delta_com;
        } else if self.base.body2 == body {
            self.local_space_position2 -= delta_com;
        }
    }

    fn reset_warm_start(&mut self) {
        self.point_part.deactivate();
        self.angle_part.deactivate();
    }

    fn setup_velocity_constraint(&mut self, b1: &Body, b2: &Body, _dt: f32) {
        let (r1, r2) = (rotation_matrix(b1), rotation_matrix(b2));
        self.calculate_point_part(b1, &r1, b2, &r2);
        self.calculate_rotation_constraint_properties(b1, &r1, b2, &r2);
    }

    fn warm_start_velocity_constraint(
        &mut self,
        b1: &mut ConstraintBody,
        b2: &mut ConstraintBody,
        ratio: f32,
    ) {
        self.point_part.warm_start(b1, b2, ratio);
        self.angle_part.warm_start(b1, b2, ratio);
    }

    fn solve_velocity_constraint(
        &mut self,
        b1: &mut ConstraintBody,
        b2: &mut ConstraintBody,
        _dt: f32,
    ) -> bool {
        let pos = self.point_part.solve_velocity_constraint(b1, b2);
        let rot = self.angle_part.is_active()
            && self.angle_part.solve_velocity_constraint(
                b1,
                b2,
                self.world_space_rotation_axis,
                0.0,
                f32::MAX,
            );
        pos || rot
    }

    fn solve_position_constraint(
        &mut self,
        b1: &mut ConstraintBody,
        b2: &mut ConstraintBody,
        _dt: f32,
        baumgarte: f32,
    ) -> bool {
        let (r1, r2) = (rotation_matrix(b1), rotation_matrix(b2));
        self.calculate_point_part(b1, &r1, b2, &r2);
        let pos = self.point_part.solve_position_constraint(b1, b2, baumgarte);
        let (r1, r2) = (rotation_matrix(b1), rotation_matrix(b2));
        self.calculate_rotation_constraint_properties(b1, &r1, b2, &r2);
        let rot = self.angle_part.is_active()
            && self.angle_part.solve_position_constraint(
                b1,
                b2,
                self.cos_theta - self.cos_half_cone_angle,
                baumgarte,
            );
        pos || rot
    }
}
