//! Pulley joint: two bodies hang from fixed points by one rope,
//! `length1 + ratio * length2` stays between a minimum and maximum.

use crate::body::{Body, BodyId};
use crate::constraints::body::{ConstraintBody, to_local_point, to_world_point};
use crate::constraints::parts::IndependentAxisConstraintPart;
use crate::constraints::{
    Constraint, ConstraintBase, ConstraintSettings, ConstraintSpace, constraint_base,
    constraint_state, two_body_settings,
};
use crate::math::{Affine3A, RVec3, Vec3A, to_rvec3, to_vec3a};

#[derive(Clone, Debug, PartialEq)]
pub struct PulleyConstraintSettings {
    pub common: ConstraintSettings,
    pub space: ConstraintSpace,
    /// Where the rope attaches to body 1.
    pub body_point1: RVec3,
    /// Where the rope of body 1 runs over the pulley (world space).
    pub fixed_point1: RVec3,
    pub body_point2: RVec3,
    pub fixed_point2: RVec3,
    /// `length1 + ratio * length2` is the rope length (a block and tackle has ratio > 1).
    pub ratio: f32,
    /// Minimum rope length; negative takes the length at creation.
    pub min_length: f32,
    /// Maximum rope length; negative takes the length at creation.
    pub max_length: f32,
}

impl Default for PulleyConstraintSettings {
    fn default() -> Self {
        Self {
            common: ConstraintSettings::default(),
            space: ConstraintSpace::WorldSpace,
            body_point1: RVec3::ZERO,
            fixed_point1: RVec3::ZERO,
            body_point2: RVec3::ZERO,
            fixed_point2: RVec3::ZERO,
            ratio: 1.0,
            min_length: 0.0,
            max_length: -1.0,
        }
    }
}

/// Keeps the rope length `|p1 - fixed1| + ratio * |p2 - fixed2|` within limits.
#[derive(Clone, Debug)]
pub struct PulleyConstraint {
    base: ConstraintBase,
    local_space_position1: Vec3A,
    local_space_position2: Vec3A,
    fixed_position1: RVec3,
    fixed_position2: RVec3,
    ratio: f32,
    min_length: f32,
    max_length: f32,
    world_space_position1: RVec3,
    world_space_position2: RVec3,
    world_space_normal1: Vec3A,
    world_space_normal2: Vec3A,
    min_lambda: f32,
    max_lambda: f32,
    part: IndependentAxisConstraintPart,
}

two_body_settings!(PulleyConstraintSettings, PulleyConstraint);

impl PulleyConstraint {
    pub fn new(s: &PulleyConstraintSettings, body1: &Body, body2: &Body) -> Self {
        let (l1, l2, w1, w2) = match s.space {
            ConstraintSpace::WorldSpace => (
                to_local_point(body1, s.body_point1),
                to_local_point(body2, s.body_point2),
                s.body_point1,
                s.body_point2,
            ),
            ConstraintSpace::LocalToBodyCom => {
                let (l1, l2) = (to_vec3a(s.body_point1), to_vec3a(s.body_point2));
                (l1, l2, to_world_point(body1, l1), to_world_point(body2, l2))
            }
        };
        let mut c = Self {
            base: ConstraintBase::new(&s.common, body1, body2),
            local_space_position1: l1,
            local_space_position2: l2,
            fixed_position1: s.fixed_point1,
            fixed_position2: s.fixed_point2,
            ratio: s.ratio,
            min_length: s.min_length,
            max_length: s.max_length,
            world_space_position1: w1,
            world_space_position2: w2,
            world_space_normal1: -Vec3A::Y,
            world_space_normal2: -Vec3A::Y,
            min_lambda: 0.0,
            max_lambda: 0.0,
            part: IndependentAxisConstraintPart::default(),
        };
        let length = c.current_length();
        if c.min_length < 0.0 {
            c.min_length = length;
        }
        if c.max_length < 0.0 {
            c.max_length = length;
        }
        c
    }

    pub fn set_length(&mut self, min_length: f32, max_length: f32) {
        debug_assert!(min_length >= 0.0 && min_length <= max_length);
        self.min_length = min_length;
        self.max_length = max_length;
    }

    pub fn min_length(&self) -> f32 {
        self.min_length
    }

    pub fn max_length(&self) -> f32 {
        self.max_length
    }

    /// The rope length as of the last solve.
    pub fn current_length(&self) -> f32 {
        to_vec3a(self.world_space_position1 - self.fixed_position1).length()
            + self.ratio * to_vec3a(self.world_space_position2 - self.fixed_position2).length()
    }

    pub fn total_lambda_position(&self) -> f32 {
        self.part.total_lambda()
    }

    pub fn settings(&self) -> PulleyConstraintSettings {
        PulleyConstraintSettings {
            common: self.constraint_settings(),
            space: ConstraintSpace::LocalToBodyCom,
            body_point1: to_rvec3(self.local_space_position1),
            fixed_point1: self.fixed_position1,
            body_point2: to_rvec3(self.local_space_position2),
            fixed_point2: self.fixed_position2,
            ratio: self.ratio,
            min_length: self.min_length,
            max_length: self.max_length,
        }
    }

    /// Updates the attachment points and rope directions; returns the rope length.
    fn calculate_positions_normals_and_length(&mut self, b1: &Body, b2: &Body) -> f32 {
        self.world_space_position1 = to_world_point(b1, self.local_space_position1);
        self.world_space_position2 = to_world_point(b2, self.local_space_position2);
        let delta1 = to_vec3a(self.world_space_position1 - self.fixed_position1);
        let len1 = delta1.length();
        if len1 > 0.0 {
            self.world_space_normal1 = delta1 / len1;
        }
        let delta2 = to_vec3a(self.world_space_position2 - self.fixed_position2);
        let len2 = delta2.length();
        if len2 > 0.0 {
            self.world_space_normal2 = delta2 / len2;
        }
        len1 + self.ratio * len2
    }

    fn calculate_constraint_properties(&mut self, b1: &Body, b2: &Body) {
        let r1 = to_vec3a(self.world_space_position1 - b1.center_of_mass_position());
        let r2 = to_vec3a(self.world_space_position2 - b2.center_of_mass_position());
        self.part.calculate_constraint_properties(
            b1,
            b2,
            r1,
            self.world_space_normal1,
            r2,
            self.world_space_normal2,
            self.ratio,
        );
    }
}

impl Constraint for PulleyConstraint {
    constraint_base!(Pulley);
    constraint_state!(part, world_space_normal1, world_space_normal2);

    fn constraint_to_body1_matrix(&self) -> Affine3A {
        Affine3A::from_translation(self.local_space_position1.into())
    }

    // The rotation is not tracked: the rope does not limit rotation.
    fn constraint_to_body2_matrix(&self) -> Affine3A {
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
        self.part.deactivate();
    }

    fn setup_velocity_constraint(&mut self, b1: &Body, b2: &Body, _dt: f32) {
        let length = self.calculate_positions_normals_and_length(b1, b2);
        let too_short = length <= self.min_length;
        let too_long = length >= self.max_length;
        if too_short || too_long {
            self.min_lambda = if too_long { -f32::MAX } else { 0.0 };
            self.max_lambda = if too_short { f32::MAX } else { 0.0 };
            self.calculate_constraint_properties(b1, b2);
        } else {
            self.part.deactivate();
        }
    }

    fn warm_start_velocity_constraint(
        &mut self,
        b1: &mut ConstraintBody,
        b2: &mut ConstraintBody,
        ratio: f32,
    ) {
        self.part.warm_start(
            b1,
            b2,
            self.world_space_normal1,
            self.world_space_normal2,
            self.ratio,
            ratio,
        );
    }

    fn solve_velocity_constraint(
        &mut self,
        b1: &mut ConstraintBody,
        b2: &mut ConstraintBody,
        _dt: f32,
    ) -> bool {
        self.part.is_active()
            && self.part.solve_velocity_constraint(
                b1,
                b2,
                self.world_space_normal1,
                self.world_space_normal2,
                self.ratio,
                self.min_lambda,
                self.max_lambda,
            )
    }

    fn solve_position_constraint(
        &mut self,
        b1: &mut ConstraintBody,
        b2: &mut ConstraintBody,
        _dt: f32,
        baumgarte: f32,
    ) -> bool {
        let length = self.calculate_positions_normals_and_length(b1, b2);
        let error = if length < self.min_length {
            length - self.min_length
        } else if length > self.max_length {
            length - self.max_length
        } else {
            0.0
        };
        if error == 0.0 {
            return false;
        }
        self.calculate_constraint_properties(b1, b2);
        self.part.solve_position_constraint(
            b1,
            b2,
            self.world_space_normal1,
            self.world_space_normal2,
            self.ratio,
            error,
            baumgarte,
        )
    }
}
