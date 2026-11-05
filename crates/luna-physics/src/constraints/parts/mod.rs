//! The building blocks of the joints. Each part removes one or more degrees of freedom with
//! sequential impulses: `calculate_constraint_properties` (effective mass and bias, once per step),
//! `warm_start` (last step's impulse), `solve_velocity_constraint` (one iteration, accumulating
//! and clamping the impulse) and `solve_position_constraint` (Baumgarte correction of the drift).
//!
//! The notation follows "Constraints Derivation for Rigid Body Simulation in 3D" by Daniel
//! Chappuis: `r1`, `r2` go from the centers of mass to the constraint points, `u` is the vector
//! between the points and `K^-1 = (J M^-1 J^T)^-1` is the effective mass.

mod swing_twist;

pub use swing_twist::{SwingTwistConstraintPart, SwingType};

use crate::body::Body;
use crate::constraints::body::{
    ConstraintBody, inverse_inertia, inverse_inertia_times, inverse_mass,
};
use crate::constraints::spring::{SpringMode, SpringSettings};
use crate::constraints::util::{
    Mat22, inverse_2x2, inverse_3x3, mul_2x2, quat_from_mat, quat_left_right_multiply,
};
use crate::math::{Mat3A, PI, Quat, Vec3A, square};

/// Turns a constraint into a spring (Erin Catto, "Soft Constraints: Reinventing The Spring"):
/// adds softness to the effective mass and a bias that pulls towards the rest position.
#[derive(Clone, Copy, Debug, Default)]
pub struct SpringPart {
    bias: f32,
    softness: f32,
}

impl SpringPart {
    /// No spring, only a velocity bias.
    pub fn calculate_spring_properties_with_bias(&mut self, bias: f32) {
        self.softness = 0.0;
        self.bias = bias;
    }

    /// Spring `F = -k x - c v` from stiffness `k` and damping `c`; returns the effective mass.
    /// `c` is the value of the constraint equation.
    pub fn calculate_spring_properties_with_stiffness_and_damping(
        &mut self,
        dt: f32,
        inv_effective_mass: f32,
        bias: f32,
        c: f32,
        stiffness: f32,
        damping: f32,
    ) -> f32 {
        debug_assert!(stiffness > 0.0 || damping > 0.0);
        // Implicit Euler: softness = 1 / (dt (c + dt k)), bias = dt k softness C.
        self.softness = 1.0 / (dt * (damping + dt * stiffness));
        self.bias = bias + dt * stiffness * self.softness * c;
        1.0 / (inv_effective_mass + self.softness)
    }

    /// Spring from an oscillation frequency (Hz) and damping ratio; returns the effective mass.
    pub fn calculate_spring_properties_with_frequency_and_damping(
        &mut self,
        dt: f32,
        inv_effective_mass: f32,
        bias: f32,
        c: f32,
        frequency: f32,
        damping: f32,
    ) -> f32 {
        debug_assert!(frequency > 0.0);
        let effective_mass = 1.0 / inv_effective_mass;
        let omega = 2.0 * PI * frequency;
        let k = effective_mass * square(omega);
        let damping_c = 2.0 * effective_mass * damping * omega;
        self.calculate_spring_properties_with_stiffness_and_damping(
            dt,
            inv_effective_mass,
            bias,
            c,
            k,
            damping_c,
        )
    }

    /// Spring whose stiffness and damping are scaled by the effective mass; returns the effective
    /// mass.
    pub fn calculate_spring_properties_with_mass_normalized_stiffness_and_damping(
        &mut self,
        dt: f32,
        inv_effective_mass: f32,
        bias: f32,
        c: f32,
        stiffness: f32,
        damping: f32,
    ) -> f32 {
        self.calculate_spring_properties_with_stiffness_and_damping(
            dt,
            inv_effective_mass,
            bias,
            c,
            stiffness / inv_effective_mass,
            damping / inv_effective_mass,
        )
    }

    /// Spring from settings that have stiffness or damping; returns the effective mass.
    pub fn calculate_spring_properties_with_settings(
        &mut self,
        dt: f32,
        inv_effective_mass: f32,
        bias: f32,
        c: f32,
        s: &SpringSettings,
    ) -> f32 {
        match s.mode {
            SpringMode::FrequencyAndDamping => self
                .calculate_spring_properties_with_frequency_and_damping(
                    dt,
                    inv_effective_mass,
                    bias,
                    c,
                    s.frequency_or_stiffness,
                    s.damping,
                ),
            SpringMode::StiffnessAndDamping => self
                .calculate_spring_properties_with_stiffness_and_damping(
                    dt,
                    inv_effective_mass,
                    bias,
                    c,
                    s.frequency_or_stiffness,
                    s.damping,
                ),
            SpringMode::MassNormalizedStiffnessAndDamping => self
                .calculate_spring_properties_with_mass_normalized_stiffness_and_damping(
                    dt,
                    inv_effective_mass,
                    bias,
                    c,
                    s.frequency_or_stiffness,
                    s.damping,
                ),
        }
    }

    /// The spring is soft (so the position solve leaves it alone).
    pub fn is_active(&self) -> bool {
        self.softness != 0.0
    }

    /// Bias of the next impulse given the impulse accumulated so far.
    pub fn bias(&self, total_lambda: f32) -> f32 {
        self.softness * total_lambda + self.bias
    }
}

/// How a one dimensional part sets up its effective mass: shared by the axis and angle parts.
fn soft_effective_mass(
    spring: &mut SpringPart,
    inv_effective_mass: f32,
    dt: f32,
    bias: f32,
    c: f32,
    mode: SoftMode,
) -> Option<f32> {
    if inv_effective_mass < f32::MIN_POSITIVE {
        return None;
    }
    let hard = |spring: &mut SpringPart| {
        spring.calculate_spring_properties_with_bias(bias);
        1.0 / inv_effective_mass
    };
    Some(match mode {
        SoftMode::Hard => hard(spring),
        SoftMode::FrequencyAndDamping(f, d) if f > 0.0 => spring
            .calculate_spring_properties_with_frequency_and_damping(
                dt,
                inv_effective_mass,
                bias,
                c,
                f,
                d,
            ),
        SoftMode::StiffnessAndDamping(k, d) if k > 0.0 || d > 0.0 => spring
            .calculate_spring_properties_with_stiffness_and_damping(
                dt,
                inv_effective_mass,
                bias,
                c,
                k,
                d,
            ),
        SoftMode::Limit(s) if s.has_stiffness() => {
            spring.calculate_spring_properties_with_settings(dt, inv_effective_mass, bias, c, &s)
        }
        SoftMode::Motor(s) => {
            debug_assert!(s.has_stiffness_or_damping());
            spring.calculate_spring_properties_with_settings(dt, inv_effective_mass, bias, c, &s)
        }
        _ => hard(spring),
    })
}

#[derive(Clone, Copy)]
enum SoftMode {
    Hard,
    FrequencyAndDamping(f32, f32),
    StiffnessAndDamping(f32, f32),
    /// Hard unless the settings have stiffness.
    Limit(SpringSettings),
    /// Settings that have stiffness or damping.
    Motor(SpringSettings),
}

macro_rules! soft_variants {
    ($calc:ident ( $($arg:ident : $ty:ty),* )) => {
        /// Hard constraint with a velocity bias.
        pub fn calculate_constraint_properties(&mut self, $($arg: $ty,)* bias: f32) {
            self.$calc($($arg,)* 0.0, bias, 0.0, SoftMode::Hard);
        }

        /// Spring from a frequency (soft when > 0) and damping ratio; `c` is the constraint error.
        #[allow(clippy::too_many_arguments)]
        pub fn calculate_constraint_properties_with_frequency_and_damping(
            &mut self, dt: f32, $($arg: $ty,)* bias: f32, c: f32, frequency: f32, damping: f32,
        ) {
            self.$calc($($arg,)* dt, bias, c, SoftMode::FrequencyAndDamping(frequency, damping));
        }

        /// Spring from a stiffness and damping (soft when either > 0).
        #[allow(clippy::too_many_arguments)]
        pub fn calculate_constraint_properties_with_stiffness_and_damping(
            &mut self, dt: f32, $($arg: $ty,)* bias: f32, c: f32, stiffness: f32, damping: f32,
        ) {
            self.$calc($($arg,)* dt, bias, c, SoftMode::StiffnessAndDamping(stiffness, damping));
        }

        /// A limit: hard unless the spring has stiffness.
        #[allow(clippy::too_many_arguments)]
        pub fn calculate_constraint_properties_with_settings_for_limit(
            &mut self, dt: f32, $($arg: $ty,)* bias: f32, c: f32, spring: &SpringSettings,
        ) {
            self.$calc($($arg,)* dt, bias, c, SoftMode::Limit(*spring));
        }

        /// A motor: the spring must have stiffness or damping.
        #[allow(clippy::too_many_arguments)]
        pub fn calculate_constraint_properties_with_settings_for_motor(
            &mut self, dt: f32, $($arg: $ty,)* bias: f32, c: f32, spring: &SpringSettings,
        ) {
            self.$calc($($arg,)* dt, bias, c, SoftMode::Motor(*spring));
        }
    };
}

/// One translational degree of freedom along a world space axis.
#[derive(Clone, Copy, Debug, Default)]
pub struct AxisConstraintPart {
    r1_plus_u_x_axis: Vec3A,
    r2_x_axis: Vec3A,
    inv_i1_r1_plus_u_x_axis: Vec3A,
    inv_i2_r2_x_axis: Vec3A,
    effective_mass: f32,
    spring: SpringPart,
    total_lambda: f32,
}

impl AxisConstraintPart {
    fn apply_velocity_step(
        &self,
        b1: &mut ConstraintBody,
        b2: &mut ConstraintBody,
        axis: Vec3A,
        lambda: f32,
    ) -> bool {
        if lambda == 0.0 {
            return false;
        }
        let impulse = lambda * axis;
        let (m1, m2) = (inverse_mass(b1), inverse_mass(b2));
        b1.sub_linear_velocity_step(m1 * impulse);
        b1.sub_angular_velocity_step(lambda * self.inv_i1_r1_plus_u_x_axis);
        b2.add_linear_velocity_step(m2 * impulse);
        b2.add_angular_velocity_step(lambda * self.inv_i2_r2_x_axis);
        true
    }

    fn inverse_effective_mass(
        &mut self,
        b1: &Body,
        r1_plus_u: Vec3A,
        b2: &Body,
        r2: Vec3A,
        axis: Vec3A,
    ) -> f32 {
        debug_assert!(axis.is_normalized());
        let mut inv_effective_mass = 0.0;
        if !b1.is_static() {
            self.r1_plus_u_x_axis = r1_plus_u.cross(axis);
            if b1.is_dynamic() {
                self.inv_i1_r1_plus_u_x_axis = inverse_inertia_times(b1, self.r1_plus_u_x_axis);
                inv_effective_mass =
                    inverse_mass(b1) + self.inv_i1_r1_plus_u_x_axis.dot(self.r1_plus_u_x_axis);
            } else {
                self.inv_i1_r1_plus_u_x_axis = Vec3A::ZERO;
            }
        } else {
            self.r1_plus_u_x_axis = Vec3A::ZERO;
            self.inv_i1_r1_plus_u_x_axis = Vec3A::ZERO;
        }
        if !b2.is_static() {
            self.r2_x_axis = r2.cross(axis);
            if b2.is_dynamic() {
                self.inv_i2_r2_x_axis = inverse_inertia_times(b2, self.r2_x_axis);
                inv_effective_mass += inverse_mass(b2) + self.inv_i2_r2_x_axis.dot(self.r2_x_axis);
            } else {
                self.inv_i2_r2_x_axis = Vec3A::ZERO;
            }
        } else {
            self.r2_x_axis = Vec3A::ZERO;
            self.inv_i2_r2_x_axis = Vec3A::ZERO;
        }
        inv_effective_mass
    }

    #[allow(clippy::too_many_arguments)]
    fn calculate(
        &mut self,
        b1: &Body,
        r1_plus_u: Vec3A,
        b2: &Body,
        r2: Vec3A,
        axis: Vec3A,
        dt: f32,
        bias: f32,
        c: f32,
        mode: SoftMode,
    ) {
        let inv = self.inverse_effective_mass(b1, r1_plus_u, b2, r2, axis);
        match soft_effective_mass(&mut self.spring, inv, dt, bias, c, mode) {
            Some(m) => self.effective_mass = m,
            None => self.deactivate(),
        }
    }

    soft_variants!(calculate(b1: &Body, r1_plus_u: Vec3A, b2: &Body, r2: Vec3A, axis: Vec3A));

    pub fn deactivate(&mut self) {
        self.effective_mass = 0.0;
        self.total_lambda = 0.0;
    }

    pub fn is_active(&self) -> bool {
        self.effective_mass != 0.0
    }

    pub fn warm_start(
        &mut self,
        b1: &mut ConstraintBody,
        b2: &mut ConstraintBody,
        axis: Vec3A,
        ratio: f32,
    ) {
        self.total_lambda *= ratio;
        self.apply_velocity_step(b1, b2, axis, self.total_lambda);
    }

    /// One iteration with the accumulated impulse clamped to `[min_lambda, max_lambda]`.
    pub fn solve_velocity_constraint(
        &mut self,
        b1: &mut ConstraintBody,
        b2: &mut ConstraintBody,
        axis: Vec3A,
        min_lambda: f32,
        max_lambda: f32,
    ) -> bool {
        let acc = if !b1.is_static() {
            let mut acc = if !b2.is_static() {
                axis * (b1.linear_velocity() - b2.linear_velocity())
                    - self.r2_x_axis * b2.angular_velocity()
            } else {
                axis * b1.linear_velocity()
            };
            acc += self.r1_plus_u_x_axis * b1.angular_velocity();
            acc
        } else {
            axis * -b2.linear_velocity() - self.r2_x_axis * b2.angular_velocity()
        };
        let jv = acc.x + acc.y + acc.z;
        let lambda = self.effective_mass * (jv - self.spring.bias(self.total_lambda));
        let new_lambda = (self.total_lambda + lambda).max(min_lambda).min(max_lambda);
        let lambda = new_lambda - self.total_lambda;
        self.total_lambda = new_lambda;
        self.apply_velocity_step(b1, b2, axis, lambda)
    }

    pub fn total_lambda(&self) -> f32 {
        self.total_lambda
    }

    /// Baumgarte correction of the error `c` (skipped for springs).
    pub fn solve_position_constraint(
        &self,
        b1: &mut ConstraintBody,
        b2: &mut ConstraintBody,
        axis: Vec3A,
        c: f32,
        baumgarte: f32,
    ) -> bool {
        if c == 0.0 || self.spring.is_active() {
            return false;
        }
        let lambda = -self.effective_mass * baumgarte * c;
        let impulse = lambda * axis;
        let (m1, m2) = (inverse_mass(b1), inverse_mass(b2));
        b1.sub_position_step(m1 * impulse);
        b1.sub_rotation_step(lambda * self.inv_i1_r1_plus_u_x_axis);
        b2.add_position_step(m2 * impulse);
        b2.add_rotation_step(lambda * self.inv_i2_r2_x_axis);
        true
    }
}

/// One rotational degree of freedom around a world space axis.
#[derive(Clone, Copy, Debug, Default)]
pub struct AngleConstraintPart {
    inv_i1_axis: Vec3A,
    inv_i2_axis: Vec3A,
    effective_mass: f32,
    spring: SpringPart,
    total_lambda: f32,
}

impl AngleConstraintPart {
    fn apply_velocity_step(
        &self,
        b1: &mut ConstraintBody,
        b2: &mut ConstraintBody,
        lambda: f32,
    ) -> bool {
        if lambda == 0.0 {
            return false;
        }
        b1.sub_angular_velocity_step(lambda * self.inv_i1_axis);
        b2.add_angular_velocity_step(lambda * self.inv_i2_axis);
        true
    }

    #[allow(clippy::too_many_arguments)]
    fn calculate(
        &mut self,
        b1: &Body,
        b2: &Body,
        axis: Vec3A,
        dt: f32,
        bias: f32,
        c: f32,
        mode: SoftMode,
    ) {
        debug_assert!(axis.is_normalized());
        self.inv_i1_axis = inverse_inertia_times(b1, axis);
        self.inv_i2_axis = inverse_inertia_times(b2, axis);
        let inv = axis.dot(self.inv_i1_axis + self.inv_i2_axis);
        match soft_effective_mass(&mut self.spring, inv, dt, bias, c, mode) {
            Some(m) => self.effective_mass = m,
            None => self.deactivate(),
        }
    }

    soft_variants!(calculate(b1: &Body, b2: &Body, axis: Vec3A));

    pub fn deactivate(&mut self) {
        self.effective_mass = 0.0;
        self.total_lambda = 0.0;
    }

    pub fn is_active(&self) -> bool {
        self.effective_mass != 0.0
    }

    pub fn warm_start(&mut self, b1: &mut ConstraintBody, b2: &mut ConstraintBody, ratio: f32) {
        self.total_lambda *= ratio;
        self.apply_velocity_step(b1, b2, self.total_lambda);
    }

    pub fn solve_velocity_constraint(
        &mut self,
        b1: &mut ConstraintBody,
        b2: &mut ConstraintBody,
        axis: Vec3A,
        min_lambda: f32,
        max_lambda: f32,
    ) -> bool {
        let lambda = self.effective_mass
            * (axis.dot(b1.angular_velocity() - b2.angular_velocity())
                - self.spring.bias(self.total_lambda));
        let new_lambda = (self.total_lambda + lambda).max(min_lambda).min(max_lambda);
        let lambda = new_lambda - self.total_lambda;
        self.total_lambda = new_lambda;
        self.apply_velocity_step(b1, b2, lambda)
    }

    pub fn total_lambda(&self) -> f32 {
        self.total_lambda
    }

    pub fn solve_position_constraint(
        &self,
        b1: &mut ConstraintBody,
        b2: &mut ConstraintBody,
        c: f32,
        baumgarte: f32,
    ) -> bool {
        if c == 0.0 || self.spring.is_active() {
            return false;
        }
        let lambda = -self.effective_mass * baumgarte * c;
        b1.sub_rotation_step(lambda * self.inv_i1_axis);
        b2.add_rotation_step(lambda * self.inv_i2_axis);
        true
    }
}

/// Skew symmetric matrix of `v`, so `cross(v) * w == v.cross(w)`.
fn cross_matrix(v: Vec3A) -> Mat3A {
    Mat3A::from_cols(
        Vec3A::new(0.0, v.z, -v.y),
        Vec3A::new(-v.z, 0.0, v.x),
        Vec3A::new(v.y, -v.x, 0.0),
    )
}

/// Three translational degrees of freedom: two points on the bodies stay together (ball joint).
#[derive(Clone, Copy, Debug, Default)]
pub struct PointConstraintPart {
    r1: Vec3A,
    r2: Vec3A,
    inv_i1_r1x: Mat3A,
    inv_i2_r2x: Mat3A,
    effective_mass: Option<Mat3A>,
    total_lambda: Vec3A,
}

impl PointConstraintPart {
    fn apply_velocity_step(
        &self,
        b1: &mut ConstraintBody,
        b2: &mut ConstraintBody,
        lambda: Vec3A,
    ) -> bool {
        if lambda == Vec3A::ZERO {
            return false;
        }
        let (m1, m2) = (inverse_mass(b1), inverse_mass(b2));
        b1.sub_linear_velocity_step(m1 * lambda);
        b1.sub_angular_velocity_step(self.inv_i1_r1x * lambda);
        b2.add_linear_velocity_step(m2 * lambda);
        b2.add_angular_velocity_step(self.inv_i2_r2x * lambda);
        true
    }

    /// `r1`/`r2` are the attachment points in the body spaces, `rotation1`/`rotation2` the body
    /// rotations.
    pub fn calculate_constraint_properties(
        &mut self,
        b1: &Body,
        rotation1: &Mat3A,
        r1: Vec3A,
        b2: &Body,
        rotation2: &Mat3A,
        r2: Vec3A,
    ) {
        self.r1 = *rotation1 * r1;
        self.r2 = *rotation2 * r2;
        let mut summed_inv_mass = 0.0;
        let mut inv_effective_mass = Mat3A::ZERO;
        if b1.is_dynamic() {
            let inv_i1 = inverse_inertia(b1, rotation1);
            summed_inv_mass = inverse_mass(b1);
            let r1x = cross_matrix(self.r1);
            self.inv_i1_r1x = inv_i1 * r1x;
            inv_effective_mass = r1x * inv_i1 * r1x.transpose();
        }
        if b2.is_dynamic() {
            let inv_i2 = inverse_inertia(b2, rotation2);
            summed_inv_mass += inverse_mass(b2);
            let r2x = cross_matrix(self.r2);
            self.inv_i2_r2x = inv_i2 * r2x;
            inv_effective_mass += r2x * inv_i2 * r2x.transpose();
        }
        inv_effective_mass += Mat3A::from_diagonal(glam::Vec3::splat(summed_inv_mass));
        self.effective_mass = inverse_3x3(&inv_effective_mass);
        if self.effective_mass.is_none() {
            self.deactivate();
        }
    }

    pub fn deactivate(&mut self) {
        self.effective_mass = None;
        self.total_lambda = Vec3A::ZERO;
    }

    pub fn is_active(&self) -> bool {
        self.effective_mass.is_some()
    }

    pub fn warm_start(&mut self, b1: &mut ConstraintBody, b2: &mut ConstraintBody, ratio: f32) {
        self.total_lambda *= ratio;
        self.apply_velocity_step(b1, b2, self.total_lambda);
    }

    pub fn solve_velocity_constraint(
        &mut self,
        b1: &mut ConstraintBody,
        b2: &mut ConstraintBody,
    ) -> bool {
        let Some(k) = self.effective_mass else {
            return false;
        };
        let lambda = k
            * (b1.linear_velocity() - self.r1.cross(b1.angular_velocity()) - b2.linear_velocity()
                + self.r2.cross(b2.angular_velocity()));
        self.total_lambda += lambda;
        self.apply_velocity_step(b1, b2, lambda)
    }

    pub fn solve_position_constraint(
        &self,
        b1: &mut ConstraintBody,
        b2: &mut ConstraintBody,
        baumgarte: f32,
    ) -> bool {
        let Some(k) = self.effective_mass else {
            return false;
        };
        let separation = crate::constraints::body::com_delta(b1, b2) + self.r2 - self.r1;
        if separation == Vec3A::ZERO {
            return false;
        }
        let lambda = k * (-baumgarte * separation);
        let (m1, m2) = (inverse_mass(b1), inverse_mass(b2));
        b1.sub_position_step(m1 * lambda);
        b1.sub_rotation_step(self.inv_i1_r1x * lambda);
        b2.add_position_step(m2 * lambda);
        b2.add_rotation_step(self.inv_i2_r2x * lambda);
        true
    }

    pub fn total_lambda(&self) -> Vec3A {
        self.total_lambda
    }
}

/// Two translational degrees of freedom: the points stay on a line along the free axis (the
/// constrained directions are `n1` and `n2`).
#[derive(Clone, Copy, Debug, Default)]
pub struct DualAxisConstraintPart {
    r1_plus_u_x_n1: Vec3A,
    r1_plus_u_x_n2: Vec3A,
    r2_x_n1: Vec3A,
    r2_x_n2: Vec3A,
    inv_i1_r1_plus_u_x_n1: Vec3A,
    inv_i1_r1_plus_u_x_n2: Vec3A,
    inv_i2_r2_x_n1: Vec3A,
    inv_i2_r2_x_n2: Vec3A,
    effective_mass: Mat22,
    total_lambda: [f32; 2],
}

impl DualAxisConstraintPart {
    fn apply_velocity_step(
        &self,
        b1: &mut ConstraintBody,
        b2: &mut ConstraintBody,
        n1: Vec3A,
        n2: Vec3A,
        lambda: [f32; 2],
    ) -> bool {
        if lambda == [0.0, 0.0] {
            return false;
        }
        let impulse = n1 * lambda[0] + n2 * lambda[1];
        let (m1, m2) = (inverse_mass(b1), inverse_mass(b2));
        b1.sub_linear_velocity_step(m1 * impulse);
        b1.sub_angular_velocity_step(
            self.inv_i1_r1_plus_u_x_n1 * lambda[0] + self.inv_i1_r1_plus_u_x_n2 * lambda[1],
        );
        b2.add_linear_velocity_step(m2 * impulse);
        b2.add_angular_velocity_step(
            self.inv_i2_r2_x_n1 * lambda[0] + self.inv_i2_r2_x_n2 * lambda[1],
        );
        true
    }

    #[allow(clippy::too_many_arguments)]
    pub fn calculate_constraint_properties(
        &mut self,
        b1: &Body,
        rotation1: &Mat3A,
        r1_plus_u: Vec3A,
        b2: &Body,
        rotation2: &Mat3A,
        r2: Vec3A,
        n1: Vec3A,
        n2: Vec3A,
    ) {
        debug_assert!(n1.is_normalized() && n2.is_normalized());
        self.r1_plus_u_x_n1 = r1_plus_u.cross(n1);
        self.r1_plus_u_x_n2 = r1_plus_u.cross(n2);
        self.r2_x_n1 = r2.cross(n1);
        self.r2_x_n2 = r2.cross(n2);
        let mut inv: Mat22 = [[0.0; 2]; 2];
        if b1.is_dynamic() {
            let inv_i1 = inverse_inertia(b1, rotation1);
            let m1 = inverse_mass(b1);
            self.inv_i1_r1_plus_u_x_n1 = inv_i1 * self.r1_plus_u_x_n1;
            self.inv_i1_r1_plus_u_x_n2 = inv_i1 * self.r1_plus_u_x_n2;
            inv[0][0] = m1 + self.r1_plus_u_x_n1.dot(self.inv_i1_r1_plus_u_x_n1);
            inv[0][1] = self.r1_plus_u_x_n1.dot(self.inv_i1_r1_plus_u_x_n2);
            inv[1][0] = self.r1_plus_u_x_n2.dot(self.inv_i1_r1_plus_u_x_n1);
            inv[1][1] = m1 + self.r1_plus_u_x_n2.dot(self.inv_i1_r1_plus_u_x_n2);
        }
        if b2.is_dynamic() {
            let inv_i2 = inverse_inertia(b2, rotation2);
            let m2 = inverse_mass(b2);
            self.inv_i2_r2_x_n1 = inv_i2 * self.r2_x_n1;
            self.inv_i2_r2_x_n2 = inv_i2 * self.r2_x_n2;
            inv[0][0] += m2 + self.r2_x_n1.dot(self.inv_i2_r2_x_n1);
            inv[0][1] += self.r2_x_n1.dot(self.inv_i2_r2_x_n2);
            inv[1][0] += self.r2_x_n2.dot(self.inv_i2_r2_x_n1);
            inv[1][1] += m2 + self.r2_x_n2.dot(self.inv_i2_r2_x_n2);
        }
        match inverse_2x2(&inv) {
            Some(m) => self.effective_mass = m,
            None => self.deactivate(),
        }
    }

    pub fn deactivate(&mut self) {
        self.effective_mass = [[0.0; 2]; 2];
        self.total_lambda = [0.0; 2];
    }

    pub fn is_active(&self) -> bool {
        self.effective_mass != [[0.0; 2]; 2]
    }

    pub fn warm_start(
        &mut self,
        b1: &mut ConstraintBody,
        b2: &mut ConstraintBody,
        n1: Vec3A,
        n2: Vec3A,
        ratio: f32,
    ) {
        self.total_lambda = self.total_lambda.map(|l| l * ratio);
        self.apply_velocity_step(b1, b2, n1, n2, self.total_lambda);
    }

    pub fn solve_velocity_constraint(
        &mut self,
        b1: &mut ConstraintBody,
        b2: &mut ConstraintBody,
        n1: Vec3A,
        n2: Vec3A,
    ) -> bool {
        let delta_lin = b1.linear_velocity() - b2.linear_velocity();
        let (w1, w2) = (b1.angular_velocity(), b2.angular_velocity());
        let jv = [
            n1.dot(delta_lin) + self.r1_plus_u_x_n1.dot(w1) - self.r2_x_n1.dot(w2),
            n2.dot(delta_lin) + self.r1_plus_u_x_n2.dot(w1) - self.r2_x_n2.dot(w2),
        ];
        let lambda = mul_2x2(&self.effective_mass, jv);
        self.total_lambda = [
            self.total_lambda[0] + lambda[0],
            self.total_lambda[1] + lambda[1],
        ];
        self.apply_velocity_step(b1, b2, n1, n2, lambda)
    }

    /// `u` is the vector between the constraint points.
    pub fn solve_position_constraint(
        &self,
        b1: &mut ConstraintBody,
        b2: &mut ConstraintBody,
        u: Vec3A,
        n1: Vec3A,
        n2: Vec3A,
        baumgarte: f32,
    ) -> bool {
        let c = [u.dot(n1), u.dot(n2)];
        if c == [0.0, 0.0] {
            return false;
        }
        let k = mul_2x2(&self.effective_mass, c);
        let lambda = [-baumgarte * k[0], -baumgarte * k[1]];
        let impulse = n1 * lambda[0] + n2 * lambda[1];
        let (m1, m2) = (inverse_mass(b1), inverse_mass(b2));
        b1.sub_position_step(m1 * impulse);
        b1.sub_rotation_step(
            self.inv_i1_r1_plus_u_x_n1 * lambda[0] + self.inv_i1_r1_plus_u_x_n2 * lambda[1],
        );
        b2.add_position_step(m2 * impulse);
        b2.add_rotation_step(self.inv_i2_r2_x_n1 * lambda[0] + self.inv_i2_r2_x_n2 * lambda[1]);
        true
    }

    pub fn set_total_lambda(&mut self, lambda: [f32; 2]) {
        self.total_lambda = lambda;
    }

    pub fn total_lambda(&self) -> [f32; 2] {
        self.total_lambda
    }
}

/// Two rotational degrees of freedom: only rotation around the hinge axis stays free.
#[derive(Clone, Copy, Debug, Default)]
pub struct HingeRotationConstraintPart {
    a1: Vec3A,
    b2: Vec3A,
    c2: Vec3A,
    inv_i1: Mat3A,
    inv_i2: Mat3A,
    b2_x_a1: Vec3A,
    c2_x_a1: Vec3A,
    effective_mass: Mat22,
    total_lambda: [f32; 2],
}

impl HingeRotationConstraintPart {
    fn apply_velocity_step(
        &self,
        b1: &mut ConstraintBody,
        b2: &mut ConstraintBody,
        lambda: [f32; 2],
    ) -> bool {
        if lambda == [0.0, 0.0] {
            return false;
        }
        let impulse = self.b2_x_a1 * lambda[0] + self.c2_x_a1 * lambda[1];
        b1.sub_angular_velocity_step(self.inv_i1 * impulse);
        b2.add_angular_velocity_step(self.inv_i2 * impulse);
        true
    }

    /// `hinge_axis1`/`hinge_axis2` are the world space hinge axes of the bodies.
    pub fn calculate_constraint_properties(
        &mut self,
        b1: &Body,
        rotation1: &Mat3A,
        hinge_axis1: Vec3A,
        b2: &Body,
        rotation2: &Mat3A,
        hinge_axis2: Vec3A,
    ) {
        debug_assert!(hinge_axis1.is_normalized() && hinge_axis2.is_normalized());
        self.a1 = hinge_axis1;
        let mut a2 = hinge_axis2;
        let dot = self.a1.dot(a2);
        if dot <= 1.0e-3 {
            // The axes are more than 90 degrees apart: move a2 back towards a1 so the
            // perpendiculars below do not flip.
            let mut perp = a2 - dot * self.a1;
            if perp.length_squared() < 1.0e-6 {
                perp = crate::math::normalized_perpendicular(self.a1);
            }
            a2 = (0.99 * perp.normalize() + 0.01 * self.a1).normalize();
        }
        self.b2 = crate::math::normalized_perpendicular(a2);
        self.c2 = a2.cross(self.b2);
        self.inv_i1 = inverse_inertia(b1, rotation1);
        self.inv_i2 = inverse_inertia(b2, rotation2);
        self.b2_x_a1 = self.b2.cross(self.a1);
        self.c2_x_a1 = self.c2.cross(self.a1);
        let sum = self.inv_i1 + self.inv_i2;
        let inv = [
            [
                self.b2_x_a1.dot(sum * self.b2_x_a1),
                self.b2_x_a1.dot(sum * self.c2_x_a1),
            ],
            [
                self.c2_x_a1.dot(sum * self.b2_x_a1),
                self.c2_x_a1.dot(sum * self.c2_x_a1),
            ],
        ];
        match inverse_2x2(&inv) {
            Some(m) => self.effective_mass = m,
            None => self.deactivate(),
        }
    }

    pub fn deactivate(&mut self) {
        self.effective_mass = [[0.0; 2]; 2];
        self.total_lambda = [0.0; 2];
    }

    pub fn is_active(&self) -> bool {
        self.effective_mass != [[0.0; 2]; 2]
    }

    pub fn warm_start(&mut self, b1: &mut ConstraintBody, b2: &mut ConstraintBody, ratio: f32) {
        self.total_lambda = self.total_lambda.map(|l| l * ratio);
        self.apply_velocity_step(b1, b2, self.total_lambda);
    }

    pub fn solve_velocity_constraint(
        &mut self,
        b1: &mut ConstraintBody,
        b2: &mut ConstraintBody,
    ) -> bool {
        let delta_ang = b1.angular_velocity() - b2.angular_velocity();
        let jv = [self.b2_x_a1.dot(delta_ang), self.c2_x_a1.dot(delta_ang)];
        let lambda = mul_2x2(&self.effective_mass, jv);
        self.total_lambda = [
            self.total_lambda[0] + lambda[0],
            self.total_lambda[1] + lambda[1],
        ];
        self.apply_velocity_step(b1, b2, lambda)
    }

    pub fn solve_position_constraint(
        &self,
        b1: &mut ConstraintBody,
        b2: &mut ConstraintBody,
        baumgarte: f32,
    ) -> bool {
        let c = [self.a1.dot(self.b2), self.a1.dot(self.c2)];
        if c == [0.0, 0.0] {
            return false;
        }
        let k = mul_2x2(&self.effective_mass, c);
        let lambda = [-baumgarte * k[0], -baumgarte * k[1]];
        let impulse = self.b2_x_a1 * lambda[0] + self.c2_x_a1 * lambda[1];
        b1.sub_rotation_step(self.inv_i1 * impulse);
        b2.add_rotation_step(self.inv_i2 * impulse);
        true
    }

    pub fn total_lambda(&self) -> [f32; 2] {
        self.total_lambda
    }
}

/// The world rotation of body 1 times the result, given the constraint frames (X and Y axes) in
/// both bodies, is the world rotation of body 2 when the constraint is satisfied: the inverse
/// initial orientation of the rotation parts.
pub fn inv_initial_orientation_xy(x1: Vec3A, y1: Vec3A, x2: Vec3A, y2: Vec3A) -> Quat {
    if x1 == x2 && y1 == y2 {
        return Quat::IDENTITY;
    }
    let c1 = Mat3A::from_cols(x1, y1, x1.cross(y1));
    let c2 = Mat3A::from_cols(x2, y2, x2.cross(y2));
    quat_from_mat(&c2) * quat_from_mat(&c1).conjugate()
}

/// As `inv_initial_orientation_xy` with the frames given by their X and Z axes.
pub fn inv_initial_orientation_xz(x1: Vec3A, z1: Vec3A, x2: Vec3A, z2: Vec3A) -> Quat {
    if x1 == x2 && z1 == z2 {
        return Quat::IDENTITY;
    }
    let c1 = Mat3A::from_cols(x1, z1.cross(x1), z1);
    let c2 = Mat3A::from_cols(x2, z2.cross(x2), z2);
    quat_from_mat(&c2) * quat_from_mat(&c1).conjugate()
}

/// Three rotational degrees of freedom: the relative rotation stays at its initial value (error
/// from the euler angles of the difference).
#[derive(Clone, Copy, Debug, Default)]
pub struct RotationEulerConstraintPart {
    inv_i1: Mat3A,
    inv_i2: Mat3A,
    effective_mass: Option<Mat3A>,
    total_lambda: Vec3A,
}

impl RotationEulerConstraintPart {
    fn apply_velocity_step(
        &self,
        b1: &mut ConstraintBody,
        b2: &mut ConstraintBody,
        lambda: Vec3A,
    ) -> bool {
        if lambda == Vec3A::ZERO {
            return false;
        }
        b1.sub_angular_velocity_step(self.inv_i1 * lambda);
        b2.add_angular_velocity_step(self.inv_i2 * lambda);
        true
    }

    /// The inverse initial orientation of two bodies in their current pose.
    pub fn inv_initial_orientation(b1: &Body, b2: &Body) -> Quat {
        b2.rotation().conjugate() * b1.rotation()
    }

    pub fn calculate_constraint_properties(
        &mut self,
        b1: &Body,
        rotation1: &Mat3A,
        b2: &Body,
        rotation2: &Mat3A,
    ) {
        self.inv_i1 = inverse_inertia(b1, rotation1);
        self.inv_i2 = inverse_inertia(b2, rotation2);
        let mut sum = self.inv_i1 + self.inv_i2;
        self.effective_mass = inverse_3x3(&sum);
        if self.effective_mass.is_none() {
            // Rotation is locked on some axes (allowed DOFs): fill in identity there.
            if sum.x_axis == Vec3A::ZERO {
                sum.x_axis = Vec3A::X;
            }
            if sum.y_axis == Vec3A::ZERO {
                sum.y_axis = Vec3A::Y;
            }
            if sum.z_axis == Vec3A::ZERO {
                sum.z_axis = Vec3A::Z;
            }
            self.effective_mass = inverse_3x3(&sum);
            if self.effective_mass.is_none() {
                self.deactivate();
            }
        }
    }

    pub fn deactivate(&mut self) {
        self.effective_mass = None;
        self.total_lambda = Vec3A::ZERO;
    }

    pub fn is_active(&self) -> bool {
        self.effective_mass.is_some()
    }

    pub fn warm_start(&mut self, b1: &mut ConstraintBody, b2: &mut ConstraintBody, ratio: f32) {
        self.total_lambda *= ratio;
        self.apply_velocity_step(b1, b2, self.total_lambda);
    }

    pub fn solve_velocity_constraint(
        &mut self,
        b1: &mut ConstraintBody,
        b2: &mut ConstraintBody,
    ) -> bool {
        let Some(k) = self.effective_mass else {
            return false;
        };
        let lambda = k * (b1.angular_velocity() - b2.angular_velocity());
        self.total_lambda += lambda;
        self.apply_velocity_step(b1, b2, lambda)
    }

    pub fn solve_position_constraint(
        &self,
        b1: &mut ConstraintBody,
        b2: &mut ConstraintBody,
        inv_initial_orientation: Quat,
        baumgarte: f32,
    ) -> bool {
        let Some(k) = self.effective_mass else {
            return false;
        };
        let diff = b2.rotation() * inv_initial_orientation * b1.rotation().conjugate();
        let d = crate::constraints::util::ensure_w_positive(diff);
        let error = 2.0 * Vec3A::new(d.x, d.y, d.z);
        if error == Vec3A::ZERO {
            return false;
        }
        let lambda = -baumgarte * (k * error);
        b1.sub_rotation_step(self.inv_i1 * lambda);
        b2.add_rotation_step(self.inv_i2 * lambda);
        true
    }

    pub fn total_lambda(&self) -> Vec3A {
        self.total_lambda
    }
}

/// Three rotational degrees of freedom with the quaternion based constraint of "Constraints
/// Derivation for Rigid Body Simulation in 3D" section 2.5.
#[derive(Clone, Copy, Debug, Default)]
pub struct RotationQuatConstraintPart {
    inv_i1_jpt: Mat3A,
    inv_i2_jpt: Mat3A,
    effective_mass: Option<Mat3A>,
    effective_mass_jp: Mat3A,
    total_lambda: Vec3A,
}

impl RotationQuatConstraintPart {
    fn apply_velocity_step(
        &self,
        b1: &mut ConstraintBody,
        b2: &mut ConstraintBody,
        lambda: Vec3A,
    ) -> bool {
        if lambda == Vec3A::ZERO {
            return false;
        }
        b1.sub_angular_velocity_step(self.inv_i1_jpt * lambda);
        b2.add_angular_velocity_step(self.inv_i2_jpt * lambda);
        true
    }

    pub fn inv_initial_orientation(b1: &Body, b2: &Body) -> Quat {
        b2.rotation().conjugate() * b1.rotation()
    }

    pub fn calculate_constraint_properties(
        &mut self,
        b1: &Body,
        rotation1: &Mat3A,
        b2: &Body,
        rotation2: &Mat3A,
        inv_initial_orientation: Quat,
    ) {
        let jp = quat_left_right_multiply(
            b1.rotation().conjugate() * 0.5,
            b2.rotation() * inv_initial_orientation,
        );
        let inv_i1 = inverse_inertia(b1, rotation1);
        let inv_i2 = inverse_inertia(b2, rotation2);
        self.inv_i1_jpt = inv_i1 * jp.transpose();
        self.inv_i2_jpt = inv_i2 * jp.transpose();
        self.effective_mass = inverse_3x3(&(jp * (inv_i1 + inv_i2) * jp.transpose()));
        match self.effective_mass {
            Some(k) => self.effective_mass_jp = k * jp,
            None => self.deactivate(),
        }
    }

    pub fn deactivate(&mut self) {
        self.effective_mass = None;
        self.effective_mass_jp = Mat3A::ZERO;
        self.total_lambda = Vec3A::ZERO;
    }

    pub fn is_active(&self) -> bool {
        self.effective_mass.is_some()
    }

    pub fn warm_start(&mut self, b1: &mut ConstraintBody, b2: &mut ConstraintBody, ratio: f32) {
        self.total_lambda *= ratio;
        self.apply_velocity_step(b1, b2, self.total_lambda);
    }

    pub fn solve_velocity_constraint(
        &mut self,
        b1: &mut ConstraintBody,
        b2: &mut ConstraintBody,
    ) -> bool {
        let lambda = self.effective_mass_jp * (b1.angular_velocity() - b2.angular_velocity());
        self.total_lambda += lambda;
        self.apply_velocity_step(b1, b2, lambda)
    }

    pub fn solve_position_constraint(
        &self,
        b1: &mut ConstraintBody,
        b2: &mut ConstraintBody,
        inv_initial_orientation: Quat,
        baumgarte: f32,
    ) -> bool {
        let Some(k) = self.effective_mass else {
            return false;
        };
        let q = b1.rotation().conjugate() * b2.rotation() * inv_initial_orientation;
        let c = Vec3A::new(q.x, q.y, q.z);
        if c == Vec3A::ZERO {
            return false;
        }
        let lambda = -baumgarte * (k * c);
        b1.sub_rotation_step(self.inv_i1_jpt * lambda);
        b2.add_rotation_step(self.inv_i2_jpt * lambda);
        true
    }

    pub fn total_lambda(&self) -> Vec3A {
        self.total_lambda
    }
}

/// One degree of freedom coupling a direction on body 1 with one on body 2:
/// `n1 . v1 + ratio * n2 . v2 = 0` (pulleys).
#[derive(Clone, Copy, Debug, Default)]
pub struct IndependentAxisConstraintPart {
    r1_x_n1: Vec3A,
    inv_i1_r1_x_n1: Vec3A,
    ratio_r2_x_n2: Vec3A,
    inv_i2_ratio_r2_x_n2: Vec3A,
    effective_mass: f32,
    total_lambda: f32,
}

impl IndependentAxisConstraintPart {
    fn apply_velocity_step(
        &self,
        b1: &mut ConstraintBody,
        b2: &mut ConstraintBody,
        n1: Vec3A,
        n2: Vec3A,
        ratio: f32,
        lambda: f32,
    ) -> bool {
        if lambda == 0.0 {
            return false;
        }
        let (m1, m2) = (inverse_mass(b1), inverse_mass(b2));
        b1.add_linear_velocity_step((m1 * lambda) * n1);
        b1.add_angular_velocity_step(self.inv_i1_r1_x_n1 * lambda);
        b2.add_linear_velocity_step((ratio * m2 * lambda) * n2);
        b2.add_angular_velocity_step(self.inv_i2_ratio_r2_x_n2 * lambda);
        true
    }

    #[allow(clippy::too_many_arguments)]
    pub fn calculate_constraint_properties(
        &mut self,
        b1: &Body,
        b2: &Body,
        r1: Vec3A,
        n1: Vec3A,
        r2: Vec3A,
        n2: Vec3A,
        ratio: f32,
    ) {
        debug_assert!(n1.is_normalized() && n2.is_normalized());
        let mut inv_effective_mass = 0.0;
        if !b1.is_static() {
            self.r1_x_n1 = r1.cross(n1);
            self.inv_i1_r1_x_n1 = inverse_inertia_times(b1, self.r1_x_n1);
            inv_effective_mass += inverse_mass(b1) + self.inv_i1_r1_x_n1.dot(self.r1_x_n1);
        }
        if !b2.is_static() {
            self.ratio_r2_x_n2 = ratio * r2.cross(n2);
            self.inv_i2_ratio_r2_x_n2 = inverse_inertia_times(b2, self.ratio_r2_x_n2);
            inv_effective_mass += square(ratio) * inverse_mass(b2)
                + self.inv_i2_ratio_r2_x_n2.dot(self.ratio_r2_x_n2);
        }
        if inv_effective_mass < f32::MIN_POSITIVE {
            self.deactivate();
        } else {
            self.effective_mass = 1.0 / inv_effective_mass;
        }
    }

    pub fn deactivate(&mut self) {
        self.effective_mass = 0.0;
        self.total_lambda = 0.0;
    }

    pub fn is_active(&self) -> bool {
        self.effective_mass != 0.0
    }

    pub fn warm_start(
        &mut self,
        b1: &mut ConstraintBody,
        b2: &mut ConstraintBody,
        n1: Vec3A,
        n2: Vec3A,
        ratio: f32,
        warm_start_ratio: f32,
    ) {
        self.total_lambda *= warm_start_ratio;
        self.apply_velocity_step(b1, b2, n1, n2, ratio, self.total_lambda);
    }

    #[allow(clippy::too_many_arguments)]
    pub fn solve_velocity_constraint(
        &mut self,
        b1: &mut ConstraintBody,
        b2: &mut ConstraintBody,
        n1: Vec3A,
        n2: Vec3A,
        ratio: f32,
        min_lambda: f32,
        max_lambda: f32,
    ) -> bool {
        let lambda = -self.effective_mass
            * (n1.dot(b1.linear_velocity())
                + self.r1_x_n1.dot(b1.angular_velocity())
                + ratio * n2.dot(b2.linear_velocity())
                + self.ratio_r2_x_n2.dot(b2.angular_velocity()));
        let new_lambda = (self.total_lambda + lambda).max(min_lambda).min(max_lambda);
        let lambda = new_lambda - self.total_lambda;
        self.total_lambda = new_lambda;
        self.apply_velocity_step(b1, b2, n1, n2, ratio, lambda)
    }

    pub fn total_lambda(&self) -> f32 {
        self.total_lambda
    }

    #[allow(clippy::too_many_arguments)]
    pub fn solve_position_constraint(
        &self,
        b1: &mut ConstraintBody,
        b2: &mut ConstraintBody,
        n1: Vec3A,
        n2: Vec3A,
        ratio: f32,
        c: f32,
        baumgarte: f32,
    ) -> bool {
        if c == 0.0 {
            return false;
        }
        let lambda = -self.effective_mass * baumgarte * c;
        let (m1, m2) = (inverse_mass(b1), inverse_mass(b2));
        b1.add_position_step((lambda * m1) * n1);
        b1.add_rotation_step(lambda * self.inv_i1_r1_x_n1);
        b2.add_position_step((lambda * ratio * m2) * n2);
        b2.add_rotation_step(lambda * self.inv_i2_ratio_r2_x_n2);
        true
    }
}

/// One rotational degree of freedom coupling two hinges: `a1 . w1 + ratio * a2 . w2 = 0`.
#[derive(Clone, Copy, Debug, Default)]
pub struct GearConstraintPart {
    inv_i1_a: Vec3A,
    ratio_inv_i2_b: Vec3A,
    effective_mass: f32,
    total_lambda: f32,
}

impl GearConstraintPart {
    fn apply_velocity_step(
        &self,
        b1: &mut ConstraintBody,
        b2: &mut ConstraintBody,
        lambda: f32,
    ) -> bool {
        if lambda == 0.0 {
            return false;
        }
        b1.add_angular_velocity_step(lambda * self.inv_i1_a);
        b2.add_angular_velocity_step(lambda * self.ratio_inv_i2_b);
        true
    }

    pub fn calculate_constraint_properties(
        &mut self,
        b1: &Body,
        hinge_axis1: Vec3A,
        b2: &Body,
        hinge_axis2: Vec3A,
        ratio: f32,
    ) {
        debug_assert!(hinge_axis1.is_normalized() && hinge_axis2.is_normalized());
        self.inv_i1_a = inverse_inertia_times(b1, hinge_axis1);
        self.ratio_inv_i2_b = ratio * inverse_inertia_times(b2, hinge_axis2);
        let inv = hinge_axis1.dot(self.inv_i1_a) + hinge_axis2.dot(self.ratio_inv_i2_b) * ratio;
        if inv < f32::MIN_POSITIVE {
            self.deactivate();
        } else {
            self.effective_mass = 1.0 / inv;
        }
    }

    pub fn deactivate(&mut self) {
        self.effective_mass = 0.0;
        self.total_lambda = 0.0;
    }

    pub fn is_active(&self) -> bool {
        self.effective_mass != 0.0
    }

    pub fn warm_start(&mut self, b1: &mut ConstraintBody, b2: &mut ConstraintBody, ratio: f32) {
        self.total_lambda *= ratio;
        self.apply_velocity_step(b1, b2, self.total_lambda);
    }

    pub fn solve_velocity_constraint(
        &mut self,
        b1: &mut ConstraintBody,
        hinge_axis1: Vec3A,
        b2: &mut ConstraintBody,
        hinge_axis2: Vec3A,
        ratio: f32,
    ) -> bool {
        let lambda = -self.effective_mass
            * (hinge_axis1.dot(b1.angular_velocity())
                + ratio * hinge_axis2.dot(b2.angular_velocity()));
        self.total_lambda += lambda;
        self.apply_velocity_step(b1, b2, lambda)
    }

    pub fn total_lambda(&self) -> f32 {
        self.total_lambda
    }

    pub fn solve_position_constraint(
        &self,
        b1: &mut ConstraintBody,
        b2: &mut ConstraintBody,
        c: f32,
        baumgarte: f32,
    ) -> bool {
        if c == 0.0 {
            return false;
        }
        let lambda = -self.effective_mass * baumgarte * c;
        b1.add_rotation_step(lambda * self.inv_i1_a);
        b2.add_rotation_step(lambda * self.ratio_inv_i2_b);
        true
    }
}

/// One degree of freedom coupling the rotation of a pinion (body 1) with the translation of a
/// rack (body 2): `ratio * slider_axis . v2 = hinge_axis . w1`.
#[derive(Clone, Copy, Debug, Default)]
pub struct RackAndPinionConstraintPart {
    inv_i1_a: Vec3A,
    ratio_inv_m2_b: Vec3A,
    effective_mass: f32,
    total_lambda: f32,
}

impl RackAndPinionConstraintPart {
    fn apply_velocity_step(
        &self,
        b1: &mut ConstraintBody,
        b2: &mut ConstraintBody,
        lambda: f32,
    ) -> bool {
        if lambda == 0.0 {
            return false;
        }
        b1.add_angular_velocity_step(lambda * self.inv_i1_a);
        b2.sub_linear_velocity_step(lambda * self.ratio_inv_m2_b);
        true
    }

    pub fn calculate_constraint_properties(
        &mut self,
        b1: &Body,
        hinge_axis: Vec3A,
        b2: &Body,
        slider_axis: Vec3A,
        ratio: f32,
    ) {
        debug_assert!(hinge_axis.is_normalized() && slider_axis.is_normalized());
        self.inv_i1_a = inverse_inertia_times(b1, hinge_axis);
        let ratio_inv_m2 = ratio * inverse_mass(b2);
        self.ratio_inv_m2_b = ratio_inv_m2 * slider_axis;
        let inv = hinge_axis.dot(self.inv_i1_a) + ratio_inv_m2 * ratio;
        if inv < f32::MIN_POSITIVE {
            self.deactivate();
        } else {
            self.effective_mass = 1.0 / inv;
        }
    }

    pub fn deactivate(&mut self) {
        self.effective_mass = 0.0;
        self.total_lambda = 0.0;
    }

    pub fn is_active(&self) -> bool {
        self.effective_mass != 0.0
    }

    pub fn warm_start(&mut self, b1: &mut ConstraintBody, b2: &mut ConstraintBody, ratio: f32) {
        self.total_lambda *= ratio;
        self.apply_velocity_step(b1, b2, self.total_lambda);
    }

    pub fn solve_velocity_constraint(
        &mut self,
        b1: &mut ConstraintBody,
        hinge_axis: Vec3A,
        b2: &mut ConstraintBody,
        slider_axis: Vec3A,
        ratio: f32,
    ) -> bool {
        let lambda = self.effective_mass
            * (ratio * slider_axis.dot(b2.linear_velocity())
                - hinge_axis.dot(b1.angular_velocity()));
        self.total_lambda += lambda;
        self.apply_velocity_step(b1, b2, lambda)
    }

    pub fn total_lambda(&self) -> f32 {
        self.total_lambda
    }

    pub fn solve_position_constraint(
        &self,
        b1: &mut ConstraintBody,
        b2: &mut ConstraintBody,
        c: f32,
        baumgarte: f32,
    ) -> bool {
        if c == 0.0 {
            return false;
        }
        let lambda = -self.effective_mass * baumgarte * c;
        b1.add_rotation_step(lambda * self.inv_i1_a);
        b2.sub_position_step(lambda * self.ratio_inv_m2_b);
        true
    }
}

/// Largest accumulated impulse a restored part or contact may warm start with: applied to the
/// lightest body a restore accepts, it still gives a velocity whose square fits a float.
pub(crate) const MAX_RESTORED_LAMBDA: f32 = 1.0e9;

/// The largest component of an accumulated impulse.
trait Lambda {
    fn max_abs(&self) -> f32;
}

impl Lambda for f32 {
    fn max_abs(&self) -> f32 {
        self.abs()
    }
}

impl Lambda for [f32; 2] {
    fn max_abs(&self) -> f32 {
        self[0].abs().max(self[1].abs())
    }
}

impl Lambda for Vec3A {
    fn max_abs(&self) -> f32 {
        self.abs().max_element()
    }
}

/// The state a part keeps between steps is its accumulated impulse (for warm starting). A
/// restored impulse above `MAX_RESTORED_LAMBDA` fails the stream.
macro_rules! part_state {
    ($($part:ty),*) => {$(
        impl crate::stream::StreamValue for $part {
            fn write_to(&self, out: &mut dyn crate::stream::StreamOut) {
                out.write(&self.total_lambda);
            }
            fn read_from(&mut self, inp: &mut dyn crate::stream::StreamIn) {
                inp.read(&mut self.total_lambda);
                if self.total_lambda.max_abs() > MAX_RESTORED_LAMBDA {
                    inp.fail();
                }
            }
        }
    )*};
}
part_state!(
    AxisConstraintPart,
    AngleConstraintPart,
    PointConstraintPart,
    DualAxisConstraintPart,
    HingeRotationConstraintPart,
    RotationEulerConstraintPart,
    RotationQuatConstraintPart,
    IndependentAxisConstraintPart,
    GearConstraintPart,
    RackAndPinionConstraintPart
);
