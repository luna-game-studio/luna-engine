//! Keeps the distance between two points within a range (a rod, a rope, or a spring).

use crate::body::{Body, BodyId};
use crate::constraints::body::{ConstraintBody, to_world_point};
use crate::constraints::parts::AxisConstraintPart;
use crate::constraints::point::local_point;
use crate::constraints::{
    Constraint, ConstraintBase, ConstraintSettings, ConstraintSpace, SpringSettings,
    constraint_base, constraint_state, two_body_settings,
};
use crate::math::{Affine3A, RVec3, Vec3A, to_rvec3, to_vec3a};

#[derive(Clone, Debug, PartialEq)]
pub struct DistanceConstraintSettings {
    pub common: ConstraintSettings,
    pub space: ConstraintSpace,
    /// The attachment point on body 1.
    pub point1: RVec3,
    /// The attachment point on body 2.
    pub point2: RVec3,
    /// Minimum distance; negative takes the current distance (world space only).
    pub min_distance: f32,
    /// Maximum distance; negative takes the current distance (world space only).
    pub max_distance: f32,
    /// Makes the limits soft.
    pub limits_spring_settings: SpringSettings,
}

impl Default for DistanceConstraintSettings {
    fn default() -> Self {
        Self {
            common: ConstraintSettings::default(),
            space: ConstraintSpace::WorldSpace,
            point1: RVec3::ZERO,
            point2: RVec3::ZERO,
            min_distance: -1.0,
            max_distance: -1.0,
            limits_spring_settings: SpringSettings::default(),
        }
    }
}

/// Removes 1 degree of freedom: the distance between the points stays within the limits.
#[derive(Clone, Debug)]
pub struct DistanceConstraint {
    base: ConstraintBase,
    local_space_position1: Vec3A,
    local_space_position2: Vec3A,
    min_distance: f32,
    max_distance: f32,
    limits_spring_settings: SpringSettings,
    world_space_position1: RVec3,
    world_space_position2: RVec3,
    world_space_normal: Vec3A,
    min_lambda: f32,
    max_lambda: f32,
    axis_part: AxisConstraintPart,
}

two_body_settings!(DistanceConstraintSettings, DistanceConstraint);

impl DistanceConstraint {
    pub fn new(s: &DistanceConstraintSettings, body1: &Body, body2: &Body) -> Self {
        let local1 = local_point(s.space, body1, s.point1);
        let local2 = local_point(s.space, body2, s.point2);
        let (world1, world2) = match s.space {
            ConstraintSpace::WorldSpace => (s.point1, s.point2),
            ConstraintSpace::LocalToBodyCom => {
                (to_world_point(body1, local1), to_world_point(body2, local2))
            }
        };
        let distance = to_vec3a(world2 - world1).length();
        let (min, max) = if s.min_distance < 0.0 && s.max_distance < 0.0 {
            (distance, distance)
        } else {
            (
                if s.min_distance < 0.0 {
                    distance.min(s.max_distance)
                } else {
                    s.min_distance
                },
                if s.max_distance < 0.0 {
                    distance.max(s.min_distance)
                } else {
                    s.max_distance
                },
            )
        };
        let mut c = Self {
            base: ConstraintBase::new(&s.common, body1, body2),
            local_space_position1: local1,
            local_space_position2: local2,
            min_distance: 0.0,
            max_distance: 0.0,
            limits_spring_settings: s.limits_spring_settings,
            world_space_position1: world1,
            world_space_position2: world2,
            world_space_normal: Vec3A::Y,
            min_lambda: 0.0,
            max_lambda: 0.0,
            axis_part: AxisConstraintPart::default(),
        };
        c.set_distance(min, max);
        c
    }

    pub fn set_distance(&mut self, min_distance: f32, max_distance: f32) {
        debug_assert!(min_distance <= max_distance);
        self.min_distance = min_distance;
        self.max_distance = max_distance;
    }

    pub fn min_distance(&self) -> f32 {
        self.min_distance
    }

    pub fn max_distance(&self) -> f32 {
        self.max_distance
    }

    pub fn limits_spring_settings(&self) -> &SpringSettings {
        &self.limits_spring_settings
    }

    pub fn set_limits_spring_settings(&mut self, s: SpringSettings) {
        self.limits_spring_settings = s;
    }

    pub fn total_lambda_position(&self) -> f32 {
        self.axis_part.total_lambda()
    }

    pub fn settings(&self) -> DistanceConstraintSettings {
        DistanceConstraintSettings {
            common: self.constraint_settings(),
            space: ConstraintSpace::LocalToBodyCom,
            point1: to_rvec3(self.local_space_position1),
            point2: to_rvec3(self.local_space_position2),
            min_distance: self.min_distance,
            max_distance: self.max_distance,
            limits_spring_settings: self.limits_spring_settings,
        }
    }

    fn calculate_constraint_properties(&mut self, b1: &Body, b2: &Body, dt: f32) {
        self.world_space_position1 = to_world_point(b1, self.local_space_position1);
        self.world_space_position2 = to_world_point(b2, self.local_space_position2);
        let delta = to_vec3a(self.world_space_position2 - self.world_space_position1);
        let delta_len = delta.length();
        if delta_len > 0.0 {
            self.world_space_normal = delta / delta_len;
        }
        // The point on body 1 is taken where body 2's point is, so the constraint pulls along
        // the line between the points.
        let r1_plus_u = to_vec3a(self.world_space_position2 - b1.center_of_mass_position());
        let r2 = to_vec3a(self.world_space_position2 - b2.center_of_mass_position());
        let (limit, min_lambda, max_lambda) = if self.min_distance == self.max_distance {
            (self.min_distance, -f32::MAX, f32::MAX)
        } else if delta_len <= self.min_distance {
            (self.min_distance, 0.0, f32::MAX)
        } else if delta_len >= self.max_distance {
            (self.max_distance, -f32::MAX, 0.0)
        } else {
            self.axis_part.deactivate();
            return;
        };
        self.axis_part
            .calculate_constraint_properties_with_settings_for_limit(
                dt,
                b1,
                r1_plus_u,
                b2,
                r2,
                self.world_space_normal,
                0.0,
                delta_len - limit,
                &self.limits_spring_settings,
            );
        self.min_lambda = min_lambda;
        self.max_lambda = max_lambda;
    }
}

impl Constraint for DistanceConstraint {
    constraint_base!(Distance);
    constraint_state!(axis_part, world_space_normal);

    fn constraint_to_body1_matrix(&self) -> Affine3A {
        Affine3A::from_translation(self.local_space_position1.into())
    }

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
        self.axis_part.deactivate();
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
        self.axis_part
            .warm_start(b1, b2, self.world_space_normal, ratio);
    }

    fn solve_velocity_constraint(
        &mut self,
        b1: &mut ConstraintBody,
        b2: &mut ConstraintBody,
        _dt: f32,
    ) -> bool {
        self.axis_part.is_active()
            && self.axis_part.solve_velocity_constraint(
                b1,
                b2,
                self.world_space_normal,
                self.min_lambda,
                self.max_lambda,
            )
    }

    fn solve_position_constraint(
        &mut self,
        b1: &mut ConstraintBody,
        b2: &mut ConstraintBody,
        dt: f32,
        baumgarte: f32,
    ) -> bool {
        // A spring needs no position correction.
        if self.limits_spring_settings.frequency_or_stiffness > 0.0 {
            return false;
        }
        let distance = to_vec3a(self.world_space_position2 - self.world_space_position1)
            .dot(self.world_space_normal);
        let position_error = if distance < self.min_distance {
            distance - self.min_distance
        } else if distance > self.max_distance {
            distance - self.max_distance
        } else {
            0.0
        };
        if position_error == 0.0 {
            return false;
        }
        self.calculate_constraint_properties(b1, b2, dt);
        self.axis_part.solve_position_constraint(
            b1,
            b2,
            self.world_space_normal,
            position_error,
            baumgarte,
        )
    }
}
