//! Global tolerances (same values as Jolt).

/// Distance below which objects are considered touching.
pub const DEFAULT_COLLISION_TOLERANCE: f32 = 1.0e-4;
/// Accuracy of penetration depth computation.
pub const DEFAULT_PENETRATION_TOLERANCE: f32 = 1.0e-4;
/// Default rounding radius of convex shapes (m).
pub const DEFAULT_CONVEX_RADIUS: f32 = 0.05;
/// A capsule axis within this of perpendicular to a direction returns a 2 point supporting face.
pub const CAPSULE_PROJECTION_SLOP: f32 = 0.02;
