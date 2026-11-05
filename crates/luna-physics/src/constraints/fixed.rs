//! Welds two bodies together.

use crate::body::{Body, BodyId};
use crate::constraints::body::{ConstraintBody, rotation_matrix, to_local_point};
use crate::constraints::parts::{
    PointConstraintPart, RotationEulerConstraintPart, inv_initial_orientation_xy,
};
use crate::constraints::point::local_point;
use crate::constraints::{
    Constraint, ConstraintBase, ConstraintSettings, ConstraintSpace, constraint_base,
    constraint_state, two_body_settings,
};
use crate::math::{Affine3A, Quat, RVec3, Real, Vec3A, to_rvec3};

#[derive(Clone, Debug, PartialEq)]
pub struct FixedConstraintSettings {
    pub common: ConstraintSettings,
    pub space: ConstraintSpace,
    /// World space only: fix the bodies where they are now, at a point between their centers
    /// of mass weighted by mass (`point1`/`point2` are ignored).
    pub auto_detect_point: bool,
    pub point1: RVec3,
    /// Constraint frame on body 1 (X and Y axes).
    pub axis_x1: Vec3A,
    pub axis_y1: Vec3A,
    pub point2: RVec3,
    /// Constraint frame on body 2; the frames line up when the constraint is satisfied.
    pub axis_x2: Vec3A,
    pub axis_y2: Vec3A,
}

impl Default for FixedConstraintSettings {
    fn default() -> Self {
        Self {
            common: ConstraintSettings::default(),
            space: ConstraintSpace::WorldSpace,
            auto_detect_point: false,
            point1: RVec3::ZERO,
            axis_x1: Vec3A::X,
            axis_y1: Vec3A::Y,
            point2: RVec3::ZERO,
            axis_x2: Vec3A::X,
            axis_y2: Vec3A::Y,
        }
    }
}

/// Removes all 6 degrees of freedom.
#[derive(Clone, Debug)]
pub struct FixedConstraint {
    base: ConstraintBase,
    local_space_position1: Vec3A,
    local_space_position2: Vec3A,
    inv_initial_orientation: Quat,
    rotation_part: RotationEulerConstraintPart,
    point_part: PointConstraintPart,
}

two_body_settings!(FixedConstraintSettings, FixedConstraint);

/// The point between two bodies that a fixed or slider constraint with an auto detected point
/// uses: the mass weighted average of the centers of mass.
pub(crate) fn auto_detect_anchor(body1: &Body, body2: &Body) -> RVec3 {
    if body1.motion_properties().is_none() {
        body2.center_of_mass_position()
    } else if body2.motion_properties().is_none() {
        body1.center_of_mass_position()
    } else {
        // Raw inverse masses: a kinematic body counts like a dynamic one here.
        let m1 = body1.motion_properties().unwrap().inverse_mass() as Real;
        let m2 = body2.motion_properties().unwrap().inverse_mass() as Real;
        let total = m1 + m2;
        if total != 0.0 {
            (m1 * body1.center_of_mass_position() + m2 * body2.center_of_mass_position()) / total
        } else {
            body1.center_of_mass_position()
        }
    }
}

impl FixedConstraint {
    pub fn new(s: &FixedConstraintSettings, body1: &Body, body2: &Body) -> Self {
        let mut inv_initial_orientation =
            inv_initial_orientation_xy(s.axis_x1, s.axis_y1, s.axis_x2, s.axis_y2);
        let (local1, local2) = match s.space {
            ConstraintSpace::WorldSpace => {
                inv_initial_orientation =
                    body2.rotation().conjugate() * inv_initial_orientation * body1.rotation();
                if s.auto_detect_point {
                    let anchor = auto_detect_anchor(body1, body2);
                    (to_local_point(body1, anchor), to_local_point(body2, anchor))
                } else {
                    (
                        to_local_point(body1, s.point1),
                        to_local_point(body2, s.point2),
                    )
                }
            }
            ConstraintSpace::LocalToBodyCom => (
                local_point(s.space, body1, s.point1),
                local_point(s.space, body2, s.point2),
            ),
        };
        Self {
            base: ConstraintBase::new(&s.common, body1, body2),
            local_space_position1: local1,
            local_space_position2: local2,
            inv_initial_orientation,
            rotation_part: RotationEulerConstraintPart::default(),
            point_part: PointConstraintPart::default(),
        }
    }

    pub fn total_lambda_position(&self) -> Vec3A {
        self.point_part.total_lambda()
    }

    pub fn total_lambda_rotation(&self) -> Vec3A {
        self.rotation_part.total_lambda()
    }

    pub fn settings(&self) -> FixedConstraintSettings {
        FixedConstraintSettings {
            common: self.constraint_settings(),
            space: ConstraintSpace::LocalToBodyCom,
            auto_detect_point: false,
            point1: to_rvec3(self.local_space_position1),
            axis_x1: Vec3A::X,
            axis_y1: Vec3A::Y,
            point2: to_rvec3(self.local_space_position2),
            axis_x2: self.inv_initial_orientation * Vec3A::X,
            axis_y2: self.inv_initial_orientation * Vec3A::Y,
        }
    }
}

impl Constraint for FixedConstraint {
    constraint_base!(Fixed);
    constraint_state!(rotation_part, point_part);

    fn constraint_to_body1_matrix(&self) -> Affine3A {
        Affine3A::from_translation(self.local_space_position1.into())
    }

    fn constraint_to_body2_matrix(&self) -> Affine3A {
        Affine3A::from_rotation_translation(
            self.inv_initial_orientation,
            self.local_space_position2.into(),
        )
    }

    fn notify_shape_changed(&mut self, body: BodyId, delta_com: Vec3A) {
        if self.base.body1 == body {
            self.local_space_position1 -= delta_com;
        } else if self.base.body2 == body {
            self.local_space_position2 -= delta_com;
        }
    }

    fn reset_warm_start(&mut self) {
        self.rotation_part.deactivate();
        self.point_part.deactivate();
    }

    fn setup_velocity_constraint(&mut self, b1: &Body, b2: &Body, _dt: f32) {
        let (r1, r2) = (rotation_matrix(b1), rotation_matrix(b2));
        self.rotation_part
            .calculate_constraint_properties(b1, &r1, b2, &r2);
        self.point_part.calculate_constraint_properties(
            b1,
            &r1,
            self.local_space_position1,
            b2,
            &r2,
            self.local_space_position2,
        );
    }

    fn warm_start_velocity_constraint(
        &mut self,
        b1: &mut ConstraintBody,
        b2: &mut ConstraintBody,
        ratio: f32,
    ) {
        self.rotation_part.warm_start(b1, b2, ratio);
        self.point_part.warm_start(b1, b2, ratio);
    }

    fn solve_velocity_constraint(
        &mut self,
        b1: &mut ConstraintBody,
        b2: &mut ConstraintBody,
        _dt: f32,
    ) -> bool {
        let rot = self.rotation_part.solve_velocity_constraint(b1, b2);
        let pos = self.point_part.solve_velocity_constraint(b1, b2);
        rot || pos
    }

    fn solve_position_constraint(
        &mut self,
        b1: &mut ConstraintBody,
        b2: &mut ConstraintBody,
        _dt: f32,
        baumgarte: f32,
    ) -> bool {
        let (r1, r2) = (rotation_matrix(b1), rotation_matrix(b2));
        self.rotation_part
            .calculate_constraint_properties(b1, &r1, b2, &r2);
        let rot = self.rotation_part.solve_position_constraint(
            b1,
            b2,
            self.inv_initial_orientation,
            baumgarte,
        );
        let (r1, r2) = (rotation_matrix(b1), rotation_matrix(b2));
        self.point_part.calculate_constraint_properties(
            b1,
            &r1,
            self.local_space_position1,
            b2,
            &r2,
            self.local_space_position2,
        );
        let pos = self.point_part.solve_position_constraint(b1, b2, baumgarte);
        rot || pos
    }
}
