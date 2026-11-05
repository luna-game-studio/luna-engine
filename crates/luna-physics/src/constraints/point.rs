//! Ball joint: a point on body 1 and a point on body 2 stay together.

use crate::body::{Body, BodyId};
use crate::constraints::body::{ConstraintBody, rotation_matrix, to_local_point};
use crate::constraints::parts::PointConstraintPart;
use crate::constraints::{
    Constraint, ConstraintBase, ConstraintSettings, ConstraintSpace, constraint_base,
    constraint_state, two_body_settings,
};
use crate::math::{Affine3A, RVec3, Vec3A, to_rvec3, to_vec3a};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct PointConstraintSettings {
    pub common: ConstraintSettings,
    pub space: ConstraintSpace,
    /// The attachment point on body 1.
    pub point1: RVec3,
    /// The attachment point on body 2 (usually the same as `point1` in world space).
    pub point2: RVec3,
}

/// Removes the 3 translational degrees of freedom between the attachment points.
#[derive(Clone, Debug)]
pub struct PointConstraint {
    base: ConstraintBase,
    local_space_position1: Vec3A,
    local_space_position2: Vec3A,
    point_part: PointConstraintPart,
}

two_body_settings!(PointConstraintSettings, PointConstraint);

/// A point in the center of mass space of `body`, from settings in `space`.
pub(crate) fn local_point(space: ConstraintSpace, body: &Body, point: RVec3) -> Vec3A {
    match space {
        ConstraintSpace::WorldSpace => to_local_point(body, point),
        ConstraintSpace::LocalToBodyCom => to_vec3a(point),
    }
}

impl PointConstraint {
    pub fn new(s: &PointConstraintSettings, body1: &Body, body2: &Body) -> Self {
        Self {
            base: ConstraintBase::new(&s.common, body1, body2),
            local_space_position1: local_point(s.space, body1, s.point1),
            local_space_position2: local_point(s.space, body2, s.point2),
            point_part: PointConstraintPart::default(),
        }
    }

    /// Moves the attachment point on body 1 (`body1` must be that body).
    pub fn set_point1(&mut self, body1: &Body, space: ConstraintSpace, point: RVec3) {
        self.local_space_position1 = local_point(space, body1, point);
    }

    /// Moves the attachment point on body 2 (`body2` must be that body).
    pub fn set_point2(&mut self, body2: &Body, space: ConstraintSpace, point: RVec3) {
        self.local_space_position2 = local_point(space, body2, point);
    }

    pub fn local_space_point1(&self) -> Vec3A {
        self.local_space_position1
    }

    pub fn local_space_point2(&self) -> Vec3A {
        self.local_space_position2
    }

    pub fn total_lambda_position(&self) -> Vec3A {
        self.point_part.total_lambda()
    }

    /// The settings that recreate this constraint (in local space).
    pub fn settings(&self) -> PointConstraintSettings {
        PointConstraintSettings {
            common: self.constraint_settings(),
            space: ConstraintSpace::LocalToBodyCom,
            point1: to_rvec3(self.local_space_position1),
            point2: to_rvec3(self.local_space_position2),
        }
    }

    fn calculate_constraint_properties(&mut self, b1: &Body, b2: &Body) {
        self.point_part.calculate_constraint_properties(
            b1,
            &rotation_matrix(b1),
            self.local_space_position1,
            b2,
            &rotation_matrix(b2),
            self.local_space_position2,
        );
    }
}

impl Constraint for PointConstraint {
    constraint_base!(Point);
    constraint_state!(point_part);

    fn constraint_to_body1_matrix(&self) -> Affine3A {
        Affine3A::from_translation(self.local_space_position1.into())
    }

    fn constraint_to_body2_matrix(&self) -> Affine3A {
        // The rotation is not tracked, which does not matter: rotation is free.
        Affine3A::from_translation(self.local_space_position2.into())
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
    }

    fn setup_velocity_constraint(&mut self, b1: &Body, b2: &Body, _dt: f32) {
        self.calculate_constraint_properties(b1, b2);
    }

    fn warm_start_velocity_constraint(
        &mut self,
        b1: &mut ConstraintBody,
        b2: &mut ConstraintBody,
        ratio: f32,
    ) {
        self.point_part.warm_start(b1, b2, ratio);
    }

    fn solve_velocity_constraint(
        &mut self,
        b1: &mut ConstraintBody,
        b2: &mut ConstraintBody,
        _dt: f32,
    ) -> bool {
        self.point_part.solve_velocity_constraint(b1, b2)
    }

    fn solve_position_constraint(
        &mut self,
        b1: &mut ConstraintBody,
        b2: &mut ConstraintBody,
        _dt: f32,
        baumgarte: f32,
    ) -> bool {
        self.calculate_constraint_properties(b1, b2);
        self.point_part.solve_position_constraint(b1, b2, baumgarte)
    }
}
