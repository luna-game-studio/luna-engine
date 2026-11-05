//! Drawing soft bodies: vertices, velocities, constraints and predicted bounds.

use super::{BodyDrawSettings, DebugRenderer};
use crate::math::Affine3A;
use crate::soft_body::SoftBodyMotionProperties;

/// Draws what `settings` asks for of a soft body whose center of mass transform is `com`.
pub(crate) fn draw_soft_body(
    _r: &mut dyn DebugRenderer,
    _soft: &SoftBodyMotionProperties,
    _com: &Affine3A,
    _settings: &BodyDrawSettings,
) {
}
