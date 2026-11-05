//! Rules for scaling shapes.

use crate::math::{Mat3A, Quat, Vec3A, is_close};
use crate::settings::DEFAULT_CONVEX_RADIUS;

/// Scale components below this are treated as zero.
pub const MIN_SCALE: f32 = 1.0e-6;
/// Squared tolerance when comparing scale components.
pub const SCALE_TOLERANCE_SQ: f32 = 1.0e-8;

pub fn is_not_scaled(scale: Vec3A) -> bool {
    is_close(scale, Vec3A::ONE, SCALE_TOLERANCE_SQ)
}

pub fn is_uniform_scale(scale: Vec3A) -> bool {
    is_close(
        Vec3A::new(scale.y, scale.z, scale.x),
        scale,
        SCALE_TOLERANCE_SQ,
    )
}

pub fn is_uniform_scale_xz(scale: Vec3A) -> bool {
    is_close(
        Vec3A::new(scale.z, scale.y, scale.x),
        scale,
        SCALE_TOLERANCE_SQ,
    )
}

/// Convex radius under scale; never grows beyond the default radius.
pub fn scale_convex_radius(convex_radius: f32, scale: Vec3A) -> f32 {
    (convex_radius * scale.abs().min_element()).min(DEFAULT_CONVEX_RADIUS)
}

/// True when an odd number of components is negative, which turns the shape inside out.
pub fn is_inside_out(scale: Vec3A) -> bool {
    scale.cmplt(Vec3A::ZERO).bitmask().count_ones() & 1 != 0
}

pub fn is_zero_scale(scale: Vec3A) -> bool {
    scale.abs().cmplt(Vec3A::splat(MIN_SCALE)).any()
}

/// Same signs, every magnitude at least `MIN_SCALE`.
pub fn make_non_zero_scale(scale: Vec3A) -> Vec3A {
    scale.signum() * scale.abs().max(Vec3A::splat(MIN_SCALE))
}

/// Average of the components, for shapes that only support uniform scale.
pub fn make_uniform_scale(scale: Vec3A) -> Vec3A {
    Vec3A::splat((scale.x + scale.y + scale.z) / 3.0)
}

/// Averages X and Z, for shapes that need uniform scale in the XZ plane.
pub fn make_uniform_scale_xz(scale: Vec3A) -> Vec3A {
    0.5 * (scale + Vec3A::new(scale.z, scale.y, scale.x))
}

/// True when `scale` (in parent space) can be passed to a child rotated by `rotation` without shear.
pub fn can_scale_be_rotated(rotation: Quat, scale: Vec3A) -> bool {
    let r = Mat3A::from_quat(rotation);
    let child = r.transpose() * Mat3A::from_diagonal(scale.into()) * r;
    let off_diagonal = [
        child.x_axis.y,
        child.x_axis.z,
        child.y_axis.x,
        child.y_axis.z,
        child.z_axis.x,
        child.z_axis.y,
    ];
    off_diagonal.iter().all(|v| v.abs() < 1.0e-6)
}

/// Scale in the space of a child rotated by `rotation`.
pub fn rotate_scale(rotation: Quat, scale: Vec3A) -> Vec3A {
    let r = Mat3A::from_quat(rotation);
    let child = r.transpose() * Mat3A::from_diagonal(scale.into()) * r;
    Vec3A::new(child.x_axis.x, child.y_axis.y, child.z_axis.z)
}
