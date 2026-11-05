//! Swing and twist limits on a relative rotation (shoulder style joints).

use crate::body::Body;
use crate::constraints::body::{ConstraintBody, rotation_matrix};
use crate::constraints::parts::{AngleConstraintPart, RotationEulerConstraintPart};
use crate::constraints::util::swing_twist;
use crate::geometry::Ellipse;
use crate::math::{PI, Quat, Vec2, Vec3A, atan2, cos, sin, square};

/// The shape of the swing limit.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SwingType {
    /// An elliptic cone; only limits symmetric around 0. Deforms for large swing angles.
    #[default]
    Cone,
    /// A pyramid with independent (asymmetric) Y and Z limits. Deforms for large swing angles.
    Pyramid,
}

const TWIST_X_LOCKED: u8 = 1 << 0;
const SWING_Y_LOCKED: u8 = 1 << 1;
const SWING_Z_LOCKED: u8 = 1 << 2;
const TWIST_X_FREE: u8 = 1 << 3;
const SWING_Y_FREE: u8 = 1 << 4;
const SWING_Z_FREE: u8 = 1 << 5;
const SWING_YZ_FREE: u8 = SWING_Y_FREE | SWING_Z_FREE;

const CLAMPED_TWIST_MIN: u32 = 1 << 0;
const CLAMPED_TWIST_MAX: u32 = 1 << 1;
const CLAMPED_SWING_Y_MIN: u32 = 1 << 2;
const CLAMPED_SWING_Y_MAX: u32 = 1 << 3;
const CLAMPED_SWING_Z_MIN: u32 = 1 << 4;
const CLAMPED_SWING_Z_MAX: u32 = 1 << 5;
const CLAMPED_SWING: u32 =
    CLAMPED_SWING_Y_MIN | CLAMPED_SWING_Y_MAX | CLAMPED_SWING_Z_MIN | CLAMPED_SWING_Z_MAX;

/// Limits the relative rotation `q = swing * twist` of a constraint, where twist rotates around
/// the X axis of the constraint and swing around an axis in its YZ plane. Limits are stored as
/// sines and cosines of the half angles, so clamping works on the quaternion components.
#[derive(Clone, Copy, Debug)]
pub struct SwingTwistConstraintPart {
    rotation_flags: u8,
    swing_type: SwingType,
    sin_twist_half_min: f32,
    sin_twist_half_max: f32,
    cos_twist_half_min: f32,
    cos_twist_half_max: f32,
    swing_y_half_min: f32,
    swing_y_half_max: f32,
    swing_z_half_min: f32,
    swing_z_half_max: f32,
    sin_swing_y_half_min: f32,
    sin_swing_y_half_max: f32,
    sin_swing_z_half_min: f32,
    sin_swing_z_half_max: f32,
    cos_swing_y_half_min: f32,
    cos_swing_y_half_max: f32,
    cos_swing_z_half_min: f32,
    cos_swing_z_half_max: f32,
    world_space_swing_limit_y_rotation_axis: Vec3A,
    world_space_swing_limit_z_rotation_axis: Vec3A,
    world_space_twist_limit_rotation_axis: Vec3A,
    swing_limit_y_part: AngleConstraintPart,
    swing_limit_z_part: AngleConstraintPart,
    twist_limit_part: AngleConstraintPart,
}

impl Default for SwingTwistConstraintPart {
    fn default() -> Self {
        let mut p = Self {
            rotation_flags: 0,
            swing_type: SwingType::Cone,
            sin_twist_half_min: 0.0,
            sin_twist_half_max: 0.0,
            cos_twist_half_min: 1.0,
            cos_twist_half_max: 1.0,
            swing_y_half_min: 0.0,
            swing_y_half_max: 0.0,
            swing_z_half_min: 0.0,
            swing_z_half_max: 0.0,
            sin_swing_y_half_min: 0.0,
            sin_swing_y_half_max: 0.0,
            sin_swing_z_half_min: 0.0,
            sin_swing_z_half_max: 0.0,
            cos_swing_y_half_min: 1.0,
            cos_swing_y_half_max: 1.0,
            cos_swing_z_half_min: 1.0,
            cos_swing_z_half_max: 1.0,
            world_space_swing_limit_y_rotation_axis: Vec3A::ZERO,
            world_space_swing_limit_z_rotation_axis: Vec3A::ZERO,
            world_space_twist_limit_rotation_axis: Vec3A::ZERO,
            swing_limit_y_part: AngleConstraintPart::default(),
            swing_limit_z_part: AngleConstraintPart::default(),
            twist_limit_part: AngleConstraintPart::default(),
        };
        p.set_limits(0.0, 0.0, 0.0, 0.0, 0.0, 0.0);
        p
    }
}

/// True when going back to the min limit is shorter than going to the max limit (the deltas are
/// differences of half angle sines, so they wrap at 1).
fn distance_to_min_shorter(delta_min: f32, delta_max: f32) -> bool {
    let mut delta_min = delta_min.abs();
    if delta_min > 1.0 {
        delta_min = 2.0 - delta_min;
    }
    let mut delta_max = delta_max.abs();
    if delta_max > 1.0 {
        delta_max = 2.0 - delta_max;
    }
    delta_min < delta_max
}

/// Sine and cosine limits of one axis: (sin min, sin max, cos min, cos max) plus the flags.
fn axis_limits(min: f32, max: f32, locked: u8, free: u8) -> (u8, [f32; 4]) {
    let locked_angle = 0.5f32.to_radians();
    let free_angle = 179.5f32.to_radians();
    if min > -locked_angle && max < locked_angle {
        (locked, [0.0, 0.0, 1.0, 1.0])
    } else if min < -free_angle && max > free_angle {
        (free, [-1.0, 1.0, 0.0, 0.0])
    } else {
        let (h_min, h_max) = (0.5 * min, 0.5 * max);
        (0, [sin(h_min), sin(h_max), cos(h_min), cos(h_max)])
    }
}

impl SwingTwistConstraintPart {
    pub fn set_swing_type(&mut self, swing_type: SwingType) {
        self.swing_type = swing_type;
    }

    pub fn swing_type(&self) -> SwingType {
        self.swing_type
    }

    /// Sets the limits (radians). Angles within 0.5 degrees of 0 lock an axis, beyond 179.5
    /// degrees free it.
    pub fn set_limits(
        &mut self,
        twist_min: f32,
        twist_max: f32,
        swing_y_min: f32,
        swing_y_max: f32,
        swing_z_min: f32,
        swing_z_max: f32,
    ) {
        debug_assert!(twist_min <= twist_max);
        debug_assert!(swing_y_min <= swing_y_max && swing_z_min <= swing_z_max);
        debug_assert!(swing_y_min >= -PI && swing_y_max <= PI);
        debug_assert!(swing_z_min >= -PI && swing_z_max <= PI);
        self.swing_y_half_min = 0.5 * swing_y_min;
        self.swing_y_half_max = 0.5 * swing_y_max;
        self.swing_z_half_min = 0.5 * swing_z_min;
        self.swing_z_half_max = 0.5 * swing_z_max;
        let (t, [s0, s1, c0, c1]) = axis_limits(twist_min, twist_max, TWIST_X_LOCKED, TWIST_X_FREE);
        (self.sin_twist_half_min, self.sin_twist_half_max) = (s0, s1);
        (self.cos_twist_half_min, self.cos_twist_half_max) = (c0, c1);
        let (y, [s0, s1, c0, c1]) =
            axis_limits(swing_y_min, swing_y_max, SWING_Y_LOCKED, SWING_Y_FREE);
        (self.sin_swing_y_half_min, self.sin_swing_y_half_max) = (s0, s1);
        (self.cos_swing_y_half_min, self.cos_swing_y_half_max) = (c0, c1);
        let (z, [s0, s1, c0, c1]) =
            axis_limits(swing_z_min, swing_z_max, SWING_Z_LOCKED, SWING_Z_FREE);
        (self.sin_swing_z_half_min, self.sin_swing_z_half_max) = (s0, s1);
        (self.cos_swing_z_half_min, self.cos_swing_z_half_max) = (c0, c1);
        self.rotation_flags = t | y | z;
    }

    /// Clamps the swing and twist to the limits; returns which limits were hit.
    pub fn clamp_swing_twist(&self, swing: &mut Quat, twist: &mut Quat) -> u32 {
        let mut clamped = 0;
        debug_assert!(swing.x == 0.0 && twist.y == 0.0 && twist.z == 0.0);
        let negate_swing = swing.w < 0.0;
        if negate_swing {
            *swing = -*swing;
        }
        let negate_twist = twist.w < 0.0;
        if negate_twist {
            *twist = -*twist;
        }

        if self.rotation_flags & TWIST_X_LOCKED != 0 {
            if twist.x != 0.0 {
                clamped |= CLAMPED_TWIST_MIN | CLAMPED_TWIST_MAX;
            }
            *twist = Quat::IDENTITY;
        } else if self.rotation_flags & TWIST_X_FREE == 0 {
            let delta_min = self.sin_twist_half_min - twist.x;
            let delta_max = twist.x - self.sin_twist_half_max;
            if delta_min > 0.0 || delta_max > 0.0 {
                if distance_to_min_shorter(delta_min, delta_max) {
                    *twist =
                        Quat::from_xyzw(self.sin_twist_half_min, 0.0, 0.0, self.cos_twist_half_min);
                    clamped |= CLAMPED_TWIST_MIN;
                } else {
                    *twist =
                        Quat::from_xyzw(self.sin_twist_half_max, 0.0, 0.0, self.cos_twist_half_max);
                    clamped |= CLAMPED_TWIST_MAX;
                }
            }
        }

        if self.rotation_flags & SWING_Y_LOCKED != 0 {
            if self.rotation_flags & SWING_Z_LOCKED != 0 {
                if swing.y != 0.0 {
                    clamped |= CLAMPED_SWING_Y_MIN | CLAMPED_SWING_Y_MAX;
                }
                if swing.z != 0.0 {
                    clamped |= CLAMPED_SWING_Z_MIN | CLAMPED_SWING_Z_MAX;
                }
                *swing = Quat::IDENTITY;
            } else {
                if swing.y != 0.0 {
                    clamped |= CLAMPED_SWING_Y_MIN | CLAMPED_SWING_Y_MAX;
                }
                let delta_min = self.sin_swing_z_half_min - swing.z;
                let delta_max = swing.z - self.sin_swing_z_half_max;
                if delta_min > 0.0 || delta_max > 0.0 {
                    if distance_to_min_shorter(delta_min, delta_max) {
                        *swing = Quat::from_xyzw(
                            0.0,
                            0.0,
                            self.sin_swing_z_half_min,
                            self.cos_swing_z_half_min,
                        );
                        clamped |= CLAMPED_SWING_Z_MIN;
                    } else {
                        *swing = Quat::from_xyzw(
                            0.0,
                            0.0,
                            self.sin_swing_z_half_max,
                            self.cos_swing_z_half_max,
                        );
                        clamped |= CLAMPED_SWING_Z_MAX;
                    }
                } else if clamped & CLAMPED_SWING_Y_MIN != 0 {
                    let z = swing.z;
                    *swing = Quat::from_xyzw(0.0, 0.0, z, (1.0 - square(z)).sqrt());
                }
            }
        } else if self.rotation_flags & SWING_Z_LOCKED != 0 {
            if swing.z != 0.0 {
                clamped |= CLAMPED_SWING_Z_MIN | CLAMPED_SWING_Z_MAX;
            }
            let delta_min = self.sin_swing_y_half_min - swing.y;
            let delta_max = swing.y - self.sin_swing_y_half_max;
            if delta_min > 0.0 || delta_max > 0.0 {
                if distance_to_min_shorter(delta_min, delta_max) {
                    *swing = Quat::from_xyzw(
                        0.0,
                        self.sin_swing_y_half_min,
                        0.0,
                        self.cos_swing_y_half_min,
                    );
                    clamped |= CLAMPED_SWING_Y_MIN;
                } else {
                    *swing = Quat::from_xyzw(
                        0.0,
                        self.sin_swing_y_half_max,
                        0.0,
                        self.cos_swing_y_half_max,
                    );
                    clamped |= CLAMPED_SWING_Y_MAX;
                }
            } else if clamped & CLAMPED_SWING_Z_MIN != 0 {
                let y = swing.y;
                *swing = Quat::from_xyzw(0.0, y, 0.0, (1.0 - square(y)).sqrt());
            }
        } else if self.swing_type == SwingType::Cone {
            let ellipse = Ellipse::new(self.sin_swing_y_half_max, self.sin_swing_z_half_max);
            let point = Vec2::new(swing.y, swing.z);
            if !ellipse.is_inside(point) {
                let closest = ellipse.closest_point(point);
                *swing = Quat::from_xyzw(
                    0.0,
                    closest.x,
                    closest.y,
                    (1.0 - square(closest.x) - square(closest.y))
                        .max(0.0)
                        .sqrt(),
                );
                clamped |= CLAMPED_SWING;
            }
        } else {
            let half_y = atan2(swing.y, swing.w);
            let half_z = atan2(swing.z, swing.w);
            let clamped_y = half_y.max(self.swing_y_half_min).min(self.swing_y_half_max);
            let clamped_z = half_z.max(self.swing_z_half_min).min(self.swing_z_half_max);
            if clamped_y != half_y || clamped_z != half_z {
                let (sy, cy) = (sin(clamped_y), cos(clamped_y));
                let (sz, cz) = (sin(clamped_z), cos(clamped_z));
                *swing = Quat::from_xyzw(0.0, sy * cz, cy * sz, cy * cz).normalize();
                clamped |= CLAMPED_SWING;
            }
        }

        if negate_swing {
            *swing = -*swing;
        }
        if negate_twist {
            *twist = -*twist;
        }
        clamped
    }

    /// `constraint_rotation` is the rotation of body 2's constraint frame relative to body 1's,
    /// `constraint_to_world` the world rotation of body 1's constraint frame.
    pub fn calculate_constraint_properties(
        &mut self,
        b1: &Body,
        b2: &Body,
        constraint_rotation: Quat,
        constraint_to_world: Quat,
    ) {
        let (q_swing, q_twist) = swing_twist(constraint_rotation);
        let (mut clamped_swing, mut clamped_twist) = (q_swing, q_twist);
        let clamped = self.clamp_swing_twist(&mut clamped_swing, &mut clamped_twist);
        let flags = self.rotation_flags;

        if flags & SWING_Y_LOCKED != 0 {
            let twist_to_world = constraint_to_world * q_swing;
            self.world_space_swing_limit_y_rotation_axis = twist_to_world * Vec3A::Y;
            self.world_space_swing_limit_z_rotation_axis = twist_to_world * Vec3A::Z;
            if flags & SWING_Z_LOCKED != 0 {
                self.swing_limit_y_part.calculate_constraint_properties(
                    b1,
                    b2,
                    self.world_space_swing_limit_y_rotation_axis,
                    0.0,
                );
                self.swing_limit_z_part.calculate_constraint_properties(
                    b1,
                    b2,
                    self.world_space_swing_limit_z_rotation_axis,
                    0.0,
                );
            } else {
                self.swing_limit_y_part.calculate_constraint_properties(
                    b1,
                    b2,
                    self.world_space_swing_limit_y_rotation_axis,
                    0.0,
                );
                if clamped & (CLAMPED_SWING_Z_MIN | CLAMPED_SWING_Z_MAX) != 0 {
                    if clamped & CLAMPED_SWING_Z_MIN != 0 {
                        // The impulse range is [-inf, 0], so flip the axis at the min limit.
                        self.world_space_swing_limit_z_rotation_axis =
                            -self.world_space_swing_limit_z_rotation_axis;
                    }
                    self.swing_limit_z_part.calculate_constraint_properties(
                        b1,
                        b2,
                        self.world_space_swing_limit_z_rotation_axis,
                        0.0,
                    );
                } else {
                    self.swing_limit_z_part.deactivate();
                }
            }
        } else if flags & SWING_Z_LOCKED != 0 {
            let twist_to_world = constraint_to_world * q_swing;
            self.world_space_swing_limit_y_rotation_axis = twist_to_world * Vec3A::Y;
            self.world_space_swing_limit_z_rotation_axis = twist_to_world * Vec3A::Z;
            if clamped & (CLAMPED_SWING_Y_MIN | CLAMPED_SWING_Y_MAX) != 0 {
                if clamped & CLAMPED_SWING_Y_MIN != 0 {
                    self.world_space_swing_limit_y_rotation_axis =
                        -self.world_space_swing_limit_y_rotation_axis;
                }
                self.swing_limit_y_part.calculate_constraint_properties(
                    b1,
                    b2,
                    self.world_space_swing_limit_y_rotation_axis,
                    0.0,
                );
            } else {
                self.swing_limit_y_part.deactivate();
            }
            self.swing_limit_z_part.calculate_constraint_properties(
                b1,
                b2,
                self.world_space_swing_limit_z_rotation_axis,
                0.0,
            );
        } else if flags & SWING_YZ_FREE != SWING_YZ_FREE {
            if clamped & CLAMPED_SWING != 0 {
                // Rotate around the axis that takes the current twist axis to the clamped one.
                let current = (constraint_to_world * q_swing) * Vec3A::X;
                let desired = (constraint_to_world * clamped_swing) * Vec3A::X;
                let axis = desired.cross(current);
                let len = axis.length();
                if len != 0.0 {
                    self.world_space_swing_limit_y_rotation_axis = axis / len;
                    self.swing_limit_y_part.calculate_constraint_properties(
                        b1,
                        b2,
                        self.world_space_swing_limit_y_rotation_axis,
                        0.0,
                    );
                } else {
                    self.world_space_swing_limit_y_rotation_axis = axis;
                    self.swing_limit_y_part.deactivate();
                }
            } else {
                self.swing_limit_y_part.deactivate();
            }
            self.swing_limit_z_part.deactivate();
        } else {
            self.swing_limit_y_part.deactivate();
            self.swing_limit_z_part.deactivate();
        }

        if flags & TWIST_X_LOCKED != 0 {
            self.world_space_twist_limit_rotation_axis = (constraint_to_world * q_swing) * Vec3A::X;
            self.twist_limit_part.calculate_constraint_properties(
                b1,
                b2,
                self.world_space_twist_limit_rotation_axis,
                0.0,
            );
        } else if flags & TWIST_X_FREE == 0 {
            if clamped & (CLAMPED_TWIST_MIN | CLAMPED_TWIST_MAX) != 0 {
                self.world_space_twist_limit_rotation_axis =
                    (constraint_to_world * q_swing) * Vec3A::X;
                if clamped & CLAMPED_TWIST_MIN != 0 {
                    self.world_space_twist_limit_rotation_axis =
                        -self.world_space_twist_limit_rotation_axis;
                }
                self.twist_limit_part.calculate_constraint_properties(
                    b1,
                    b2,
                    self.world_space_twist_limit_rotation_axis,
                    0.0,
                );
            } else {
                self.twist_limit_part.deactivate();
            }
        } else {
            self.twist_limit_part.deactivate();
        }
    }

    pub fn deactivate(&mut self) {
        self.swing_limit_y_part.deactivate();
        self.swing_limit_z_part.deactivate();
        self.twist_limit_part.deactivate();
    }

    pub fn is_active(&self) -> bool {
        self.swing_limit_y_part.is_active()
            || self.swing_limit_z_part.is_active()
            || self.twist_limit_part.is_active()
    }

    pub fn warm_start(&mut self, b1: &mut ConstraintBody, b2: &mut ConstraintBody, ratio: f32) {
        self.swing_limit_y_part.warm_start(b1, b2, ratio);
        self.swing_limit_z_part.warm_start(b1, b2, ratio);
        self.twist_limit_part.warm_start(b1, b2, ratio);
    }

    pub fn solve_velocity_constraint(
        &mut self,
        b1: &mut ConstraintBody,
        b2: &mut ConstraintBody,
    ) -> bool {
        let mut impulse = false;
        // A locked axis (min == max) may push both ways, a limit only away from the limit.
        let max = |min: f32, max: f32| if min == max { f32::MAX } else { 0.0 };
        if self.swing_limit_y_part.is_active() {
            impulse |= self.swing_limit_y_part.solve_velocity_constraint(
                b1,
                b2,
                self.world_space_swing_limit_y_rotation_axis,
                -f32::MAX,
                max(self.sin_swing_y_half_min, self.sin_swing_y_half_max),
            );
        }
        if self.swing_limit_z_part.is_active() {
            impulse |= self.swing_limit_z_part.solve_velocity_constraint(
                b1,
                b2,
                self.world_space_swing_limit_z_rotation_axis,
                -f32::MAX,
                max(self.sin_swing_z_half_min, self.sin_swing_z_half_max),
            );
        }
        if self.twist_limit_part.is_active() {
            impulse |= self.twist_limit_part.solve_velocity_constraint(
                b1,
                b2,
                self.world_space_twist_limit_rotation_axis,
                -f32::MAX,
                max(self.sin_twist_half_min, self.sin_twist_half_max),
            );
        }
        impulse
    }

    /// Rotates the bodies back within the limits. `constraint_to_body1`/`constraint_to_body2`
    /// are the constraint frames in the body spaces.
    pub fn solve_position_constraint(
        &self,
        b1: &mut ConstraintBody,
        b2: &mut ConstraintBody,
        constraint_rotation: Quat,
        constraint_to_body1: Quat,
        constraint_to_body2: Quat,
        baumgarte: f32,
    ) -> bool {
        let (mut q_swing, mut q_twist) = swing_twist(constraint_rotation);
        if self.clamp_swing_twist(&mut q_swing, &mut q_twist) == 0 {
            return false;
        }
        let mut part = RotationEulerConstraintPart::default();
        let inv_initial_orientation =
            constraint_to_body2 * (constraint_to_body1 * q_swing * q_twist).conjugate();
        let (r1, r2) = (rotation_matrix(b1), rotation_matrix(b2));
        part.calculate_constraint_properties(b1, &r1, b2, &r2);
        part.solve_position_constraint(b1, b2, inv_initial_orientation, baumgarte)
    }

    pub fn total_swing_y_lambda(&self) -> f32 {
        self.swing_limit_y_part.total_lambda()
    }

    pub fn total_swing_z_lambda(&self) -> f32 {
        self.swing_limit_z_part.total_lambda()
    }

    pub fn total_twist_lambda(&self) -> f32 {
        self.twist_limit_part.total_lambda()
    }
}

impl crate::stream::StreamValue for SwingTwistConstraintPart {
    fn write_to(&self, out: &mut dyn crate::stream::StreamOut) {
        out.write(&self.swing_limit_y_part);
        out.write(&self.swing_limit_z_part);
        out.write(&self.twist_limit_part);
    }
    fn read_from(&mut self, inp: &mut dyn crate::stream::StreamIn) {
        inp.read(&mut self.swing_limit_y_part);
        inp.read(&mut self.swing_limit_z_part);
        inp.read(&mut self.twist_limit_part);
    }
}
