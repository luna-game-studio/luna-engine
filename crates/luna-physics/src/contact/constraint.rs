//! Contact constraint parts (sequential impulses), specialized by the motion types of the two
//! bodies: `M1`/`M2` are `STATIC`, `KINEMATIC` or `DYNAMIC`, so the math a static or kinematic
//! side never needs is compiled out.

use crate::body::{Body, MotionType};
use crate::math::{Mat3A, Vec3A};

pub(crate) const STATIC: u8 = 0;
pub(crate) const KINEMATIC: u8 = 1;
pub(crate) const DYNAMIC: u8 = 2;

pub(crate) const fn motion_code(m: MotionType) -> u8 {
    match m {
        MotionType::Static => STATIC,
        MotionType::Kinematic => KINEMATIC,
        MotionType::Dynamic => DYNAMIC,
    }
}

/// Velocities of the two bodies while a constraint is solved (zero for static bodies).
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Velocities {
    pub linear1: Vec3A,
    pub angular1: Vec3A,
    pub linear2: Vec3A,
    pub angular2: Vec3A,
}

/// One degree of freedom along an axis through a contact point (non-penetration or friction).
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct AxisPart {
    r1_plus_u_x_axis: Vec3A,
    inv_i1_r1_plus_u_x_axis: Vec3A,
    r2_x_axis: Vec3A,
    inv_i2_r2_x_axis: Vec3A,
    effective_mass: f32,
    total_lambda: f32,
    bias: f32,
}

impl AxisPart {
    pub fn deactivate(&mut self) {
        self.effective_mass = 0.0;
        self.total_lambda = 0.0;
    }

    pub fn is_active(&self) -> bool {
        self.effective_mass != 0.0
    }

    pub fn total_lambda(&self) -> f32 {
        self.total_lambda
    }

    pub fn set_total_lambda(&mut self, lambda: f32) {
        self.total_lambda = lambda;
    }

    /// `r1`/`r2` go from each center of mass to the contact point; `axis` is normalized.
    #[allow(clippy::too_many_arguments)]
    pub fn calculate<const M1: u8, const M2: u8>(
        &mut self,
        inv_m1: f32,
        inv_i1: &Mat3A,
        r1: Vec3A,
        inv_m2: f32,
        inv_i2: &Mat3A,
        r2: Vec3A,
        axis: Vec3A,
        bias: f32,
    ) {
        debug_assert!(axis.is_normalized());
        self.bias = bias;
        let mut inv_effective_mass = 0.0;
        if M1 != STATIC {
            self.r1_plus_u_x_axis = r1.cross(axis);
            if M1 == DYNAMIC {
                self.inv_i1_r1_plus_u_x_axis = *inv_i1 * self.r1_plus_u_x_axis;
                inv_effective_mass =
                    inv_m1 + self.inv_i1_r1_plus_u_x_axis.dot(self.r1_plus_u_x_axis);
            }
        }
        if M2 != STATIC {
            self.r2_x_axis = r2.cross(axis);
            if M2 == DYNAMIC {
                self.inv_i2_r2_x_axis = *inv_i2 * self.r2_x_axis;
                inv_effective_mass += inv_m2 + self.inv_i2_r2_x_axis.dot(self.r2_x_axis);
            }
        }
        if inv_effective_mass < f32::MIN_POSITIVE {
            self.deactivate();
        } else {
            self.effective_mass = 1.0 / inv_effective_mass;
        }
    }

    fn apply<const M1: u8, const M2: u8>(
        &self,
        v: &mut Velocities,
        inv_m1: f32,
        inv_m2: f32,
        axis: Vec3A,
        lambda: f32,
    ) -> bool {
        if lambda == 0.0 {
            return false;
        }
        if M1 == DYNAMIC {
            v.linear1 -= (lambda * inv_m1) * axis;
            v.angular1 -= lambda * self.inv_i1_r1_plus_u_x_axis;
        }
        if M2 == DYNAMIC {
            v.linear2 += (lambda * inv_m2) * axis;
            v.angular2 += lambda * self.inv_i2_r2_x_axis;
        }
        true
    }

    /// Applies last step's impulse scaled by `ratio`.
    pub fn warm_start<const M1: u8, const M2: u8>(
        &mut self,
        v: &mut Velocities,
        inv_m1: f32,
        inv_m2: f32,
        axis: Vec3A,
        ratio: f32,
    ) -> bool {
        self.total_lambda *= ratio;
        self.apply::<M1, M2>(v, inv_m1, inv_m2, axis, self.total_lambda)
    }

    /// The accumulated impulse that would remove the velocity error along `axis`.
    pub fn solve_total_lambda<const M1: u8, const M2: u8>(
        &self,
        v: &Velocities,
        axis: Vec3A,
    ) -> f32 {
        // Same operation order as the reference solver so results match to the last bit.
        let mut acc = if M1 != STATIC && M2 != STATIC {
            axis * (v.linear1 - v.linear2)
        } else if M1 != STATIC {
            axis * v.linear1
        } else {
            axis * -v.linear2
        };
        if M1 != STATIC {
            acc += self.r1_plus_u_x_axis * v.angular1;
        }
        if M2 != STATIC {
            acc -= self.r2_x_axis * v.angular2;
        }
        let jv = acc.x + acc.y + acc.z;
        self.total_lambda + self.effective_mass * (jv - self.bias)
    }

    /// Stores `total_lambda` and applies the difference to the velocities.
    pub fn apply_total_lambda<const M1: u8, const M2: u8>(
        &mut self,
        v: &mut Velocities,
        inv_m1: f32,
        inv_m2: f32,
        axis: Vec3A,
        total_lambda: f32,
    ) -> bool {
        let delta = total_lambda - self.total_lambda;
        self.total_lambda = total_lambda;
        self.apply::<M1, M2>(v, inv_m1, inv_m2, axis, delta)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn solve<const M1: u8, const M2: u8>(
        &mut self,
        v: &mut Velocities,
        inv_m1: f32,
        inv_m2: f32,
        axis: Vec3A,
        min_lambda: f32,
        max_lambda: f32,
    ) -> bool {
        // max then min, not clamp: a pulling CCD contact gives friction limits with min > max.
        let total = self
            .solve_total_lambda::<M1, M2>(v, axis)
            .max(min_lambda)
            .min(max_lambda);
        self.apply_total_lambda::<M1, M2>(v, inv_m1, inv_m2, axis, total)
    }

    /// Moves the bodies apart along `axis` by `baumgarte` of the position error `c` (Baumgarte
    /// stabilization applied to positions, the velocities are left alone).
    #[allow(clippy::too_many_arguments)]
    pub fn solve_position<const M1: u8, const M2: u8>(
        &self,
        body1: Option<&mut Body>,
        inv_m1: f32,
        body2: Option<&mut Body>,
        inv_m2: f32,
        axis: Vec3A,
        c: f32,
        baumgarte: f32,
    ) -> bool {
        if c == 0.0 {
            return false;
        }
        let lambda = -self.effective_mass * baumgarte * c;
        if let (DYNAMIC, Some(body1)) = (M1, body1) {
            body1.sub_position_step((lambda * inv_m1) * axis);
            body1.sub_rotation_step(lambda * self.inv_i1_r1_plus_u_x_axis);
        }
        if let (DYNAMIC, Some(body2)) = (M2, body2) {
            body2.add_position_step((lambda * inv_m2) * axis);
            body2.add_rotation_step(lambda * self.inv_i2_r2_x_axis);
        }
        true
    }
}

/// Friction against spinning around the contact normal.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct AngularFrictionPart {
    inv_i1_axis: Vec3A,
    inv_i2_axis: Vec3A,
    effective_mass: f32,
    total_lambda: f32,
    bias: f32,
}

impl AngularFrictionPart {
    pub fn deactivate(&mut self) {
        self.effective_mass = 0.0;
        self.total_lambda = 0.0;
    }

    pub fn is_active(&self) -> bool {
        self.effective_mass != 0.0
    }

    pub fn total_lambda(&self) -> f32 {
        self.total_lambda
    }

    pub fn set_total_lambda(&mut self, lambda: f32) {
        self.total_lambda = lambda;
    }

    pub fn calculate<const M1: u8, const M2: u8>(
        &mut self,
        inv_i1: &Mat3A,
        inv_i2: &Mat3A,
        axis: Vec3A,
        bias: f32,
    ) {
        self.bias = bias;
        let mut inv_effective_mass = 0.0;
        if M1 == DYNAMIC {
            self.inv_i1_axis = *inv_i1 * axis;
            inv_effective_mass += axis.dot(self.inv_i1_axis);
        }
        if M2 == DYNAMIC {
            self.inv_i2_axis = *inv_i2 * axis;
            inv_effective_mass += axis.dot(self.inv_i2_axis);
        }
        if inv_effective_mass < f32::MIN_POSITIVE {
            self.deactivate();
        } else {
            self.effective_mass = 1.0 / inv_effective_mass;
        }
    }

    fn apply<const M1: u8, const M2: u8>(&self, v: &mut Velocities, lambda: f32) -> bool {
        if lambda == 0.0 {
            return false;
        }
        if M1 == DYNAMIC {
            v.angular1 -= lambda * self.inv_i1_axis;
        }
        if M2 == DYNAMIC {
            v.angular2 += lambda * self.inv_i2_axis;
        }
        true
    }

    pub fn warm_start<const M1: u8, const M2: u8>(
        &mut self,
        v: &mut Velocities,
        ratio: f32,
    ) -> bool {
        self.total_lambda *= ratio;
        self.apply::<M1, M2>(v, self.total_lambda)
    }

    pub fn solve<const M1: u8, const M2: u8>(
        &mut self,
        v: &mut Velocities,
        axis: Vec3A,
        min_lambda: f32,
        max_lambda: f32,
    ) -> bool {
        let mut jv = 0.0;
        if M1 != STATIC {
            jv += axis.dot(v.angular1);
        }
        if M2 != STATIC {
            jv -= axis.dot(v.angular2);
        }
        let lambda = self.effective_mass * (jv - self.bias);
        let new_lambda = (self.total_lambda + lambda).max(min_lambda).min(max_lambda);
        let delta = new_lambda - self.total_lambda;
        self.total_lambda = new_lambda;
        self.apply::<M1, M2>(v, delta)
    }
}

/// Clamps the friction impulse pair to the friction cone `max_lambda`.
pub(crate) fn clamp_friction(lambda1: &mut f32, lambda2: &mut f32, max_lambda: f32) {
    let total_sq = *lambda1 * *lambda1 + *lambda2 * *lambda2;
    if total_sq > max_lambda * max_lambda + f32::MIN_POSITIVE {
        let scale = max_lambda / total_sq.sqrt();
        *lambda1 *= scale;
        *lambda2 *= scale;
    }
}
